//! The world map: the precomputed, per-seed shape of the whole Planet, which per-brick
//! generation (#45) samples instead of working out continents and climate itself.
//!
//! It is a cube-sphere: six faces of `size` x `size` texels (2048 for the real Planet, about
//! 240 m a texel at the 320 km radius of ADR 0008). Each texel holds its elevation, how much
//! erosion changed it, its biome, its landform [`Family`] and variant, and its fantasy-region
//! masks, and where the water goes: the receiver it drains to, its flow direction, its drainage area
//! and the level of the lake it is under (#291, `world_map/routing.rs`). Sea level is the constant
//! [`SEA_LEVEL`].
//! It keeps what is large: continents, ranges, climate and biomes. What is finer than a texel
//! is made per brick, from the map's height (`crate::detail`).
//!
//! The land is shaped in two stages (#290, `docs/terrain.md`): plates (`plates.rs`: plates
//! with motions, continents, coasts and the plate edges' fields) and shape (`landform.rs`: the
//! fields ranked, the giants, splines, ridges, hills, canyons, valleys and plateaus, and the
//! family), then the sea is normalised to about 55% of the area, and the erosion, drainage and
//! texels follow.
//!
//! The Planet's radius is a value, not a constant read from inside: [`WorldMap::with_radius`]
//! makes the map of a Planet of any radius, and everything that depends on the radius is derived
//! from the map's. [`WORLD_RADIUS`] is the default, that of the one Planet of the Vertical
//! slice, and the only radius constant in this crate.
//!
//! The map is the same whatever the size of a Voxel (ADR 0007): sizes are in metres, and the
//! noise is sampled on a lattice of fixed 10 cm spacing ([`LATTICE_POINTS_PER_METRE`]), not on
//! Voxels. Elevations are stored in units of 25 cm ([`ELEVATION_UNITS_PER_METRE`]), which an `i16`
//! holds to 8.19 km (a 5 cm Voxel would not hold the 8 km peak); [`WorldMap::elevation_at`] and
//! [`WorldMap::elevation_range`] give them in Voxels. The two are separate constants (#287), so
//! that the noise does not move when the storage unit does.
//!
//! It follows the crate's rules. Randomness is `value_noise` of an integer point on the sphere,
//! so the six faces meet without a seam, and the floats used are only `+ - * /`, `sqrt` and
//! conversions. Every texel is computed from read-only inputs, and the sums and the median are
//! over integers, so the map does not depend on the thread count. **Every stage is parallel**
//! (#264) and none of them splits its work by thread: the work is cut into pieces of a fixed
//! size ([`PIECE`] texels, a fixed number of rows), the threads take the next piece as they
//! finish one, and what a piece makes does not depend on which thread made it. Where pieces are
//! combined (the histogram of the heights, the area that drains through a texel) the combination
//! is an integer sum, which is the same in any order. A change to the map's output
//! must bump [`GENERATOR_VERSION`](crate::GENERATOR_VERSION), which also keys the map's cache on
//! disk (with saves), and update the golden hash in `tests/golden.rs`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use brick_store::VOXELS_PER_METRE;
use machine::{par_chunks, par_fill};

mod blocks;
pub mod cache;
pub mod climate;
pub mod climate_grid;
pub mod drama;
mod erosion;
mod fray;
pub(crate) mod glacier;
mod grid;
mod ice;
mod landform;
mod plates;
mod province_map;
mod province_numbers;
pub mod routing;
pub(crate) mod warp;

pub mod scaling;
pub use scaling::{MAX_RADIUS_KM, MIN_DRAWN_RADIUS_KM, MIN_RADIUS_KM, Scaling};

pub use crate::biomes::BiomeId;
pub use crate::planet::spawn::{SafetyRule, Spawn, SpawnStep, View};
pub use climate_grid::{ClimateCell, ClimateGrid, ClimateGridPlan};
pub use drama::Strength;
pub use erosion::{Change, ErosionMode, StreamParts};
pub use fray::BAND as BIOME_BAND;
pub use glacier::{GlacierReport, Glaciers};
pub use ice::FjordReport;
pub use province_map::{PROVINCE_BLEND_KM, PlateSetting, ProvinceSample, ProvinceSite, Provinces};
pub use province_numbers::{LandNumbers, ProvinceNumbers, VALLEY_CATCHMENT_KM2};
pub use routing::{NO_LAKE, NO_RECEIVER};

use super::{noise, value_noise};
use crate::biomes;
use crate::planet::Planet;

/// Elevations in the map's texels are whole numbers of this many to the metre: 25 cm, whatever
/// the size of a Voxel (#287; it was 10 cm). An `i16` holds 8.19 km of them, enough for the 8 km
/// peak, and far finer than a texel of 245 m needs.
pub const ELEVATION_UNITS_PER_METRE: i32 = 4;

/// The noise's lattice has this many points to the metre: 10 cm, whatever the size of a Voxel and
/// the unit that elevations are stored in. The cells of the noise are powers of two of its spacing
/// (see [`ELEVATION_CELL`]), so changing it moves every feature of the map.
pub const LATTICE_POINTS_PER_METRE: i32 = 10;

/// Voxels in one elevation unit: 5 for 5 cm Voxels, a whole number so that converting is exact.
const VOXELS_PER_UNIT: f64 = VOXELS_PER_METRE / ELEVATION_UNITS_PER_METRE as f64;

/// Voxels in one point of the noise's lattice: 2 for 5 cm Voxels.
pub(crate) const VOXELS_PER_POINT: f64 = VOXELS_PER_METRE / LATTICE_POINTS_PER_METRE as f64;

/// Whole Voxels in `metres`, rounded to the nearest: the way the generator turns a size in metres
/// into the integer it works with.
pub(crate) const fn voxels(metres: f64) -> i32 {
    (metres * VOXELS_PER_METRE + 0.5) as i32
}

/// Whole elevation units in `metres`.
pub(crate) const fn units(metres: f64) -> i32 {
    (metres * ELEVATION_UNITS_PER_METRE as f64 + 0.5) as i32
}

/// Texels along one face's edge for the real Planet.
pub const WORLD_MAP_SIZE: u32 = 4096;

/// Distance of sea level from the Planet's centre, in Voxels: the home Planet's 100 km on the
/// pinned seed (ADR 0015; it was 320 km, ADR 0008). The default radius of a [`WorldMap`]. The
/// radius is a value passed to the generator ([`WorldMap::with_radius`]): a launch draws one
/// between 50 and 200 km, or the pinned seed's [`radius_from_seed`].
pub const WORLD_RADIUS: i32 = voxels(100_000.0);

/// The radius of the test Planet: 40 km, its own constant and not a fraction of the home radius
/// (ADR 0015's note, #397), so that a change to the home Planet does not silently move every
/// test-planet golden. Tests of this and the other crates that need a Planet's ground but not its
/// size use it with a world map of [`TEST_MAP_SIZE`] texels a face (an eighth of the real map's),
/// so that a texel is about 245 m as the old 320 km map's was: the same detail at the same sizes
/// in metres, the same erosion limit, and a map made in a fraction of a second. At 200 km the
/// Guard alone (levels 9 to 13) is millions of bricks.
///
/// This exact radius is the fixture's alone, with every [`Scaling`] at 1: a Planet a player sets to
/// 40 km is one Voxel bigger ([`scaling::radius_voxels`], #543).
pub const TEST_RADIUS: i32 = voxels(40_000.0);

/// The salt of [`radius_from_seed`]: chosen so that the pinned seed (`0xB4A7A9AC`) draws the home
/// Planet's 100 km, and so that the draw is otherwise the splitmix64 hash of the seed.
const RADIUS_SALT: u64 = 0x9e37_79b9_7f4a_7c43;

/// The radius in whole kilometres that `seed` draws, between [`MIN_DRAWN_RADIUS_KM`] and
/// [`MAX_RADIUS_KM`] (ADR 0015; a player can set down to [`MIN_RADIUS_KM`], #543): a launch with
/// a seed and no radius, or a save, draws it this way. Splitmix64's finaliser of the seed and [`RADIUS_SALT`], then the range, so it is the same
/// everywhere and the pinned seed draws 100 km.
pub fn radius_km_from_seed(seed: u64) -> u32 {
    let mut z = seed ^ RADIUS_SALT;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;
    MIN_DRAWN_RADIUS_KM + (z % u64::from(MAX_RADIUS_KM - MIN_DRAWN_RADIUS_KM + 1)) as u32
}

/// The radius in Voxels that `seed` draws ([`radius_km_from_seed`]).
pub fn radius_from_seed(seed: u64) -> i32 {
    scaling::radius_voxels(radius_km_from_seed(seed))
}

/// Texels along a face of a test Planet's world map: a sixteenth of [`WORLD_MAP_SIZE`], 256, so
/// that a 40 km test Planet's texel is about 245 m as before the real map grew to 4096 (#417).
pub const TEST_MAP_SIZE: u32 = 256;

/// Elevation of the sea surface. Texel elevations are in units of 25 cm above or below it.
pub const SEA_LEVEL: i16 = 0;

/// Height of the highest peak above sea level, in Voxels (8 km, #287; it was 2 km). With
/// [`TRENCH`] it makes a ground column about 12 km tall.
pub const PEAK: i32 = voxels(8_000.0);

/// Depth of the deepest trench below sea level, in Voxels (4 km, #287; it was 1 km).
pub const TRENCH: i32 = voxels(4_000.0);

/// The extent of the ground above and below sea level, in Voxels: [`PEAK`] and [`TRENCH`] for the
/// map the Planet is made with, and what the bench's `--peak-m` and `--trench-m` make of them (#242,
/// [`WorldMap::with_relief`]). Everything that is derived from the range (the Planet's highest and
/// lowest radius, the bounds of the shortcuts) reads it from the map, and not from the constants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Relief {
    /// The highest the ground is above sea level, in Voxels.
    pub peak: i32,
    /// The lowest it is below sea level, in Voxels.
    pub trench: i32,
}

impl Relief {
    /// [`PEAK`] and [`TRENCH`]: what every map has unless it was asked for another.
    pub const DEFAULT: Relief = Relief {
        peak: PEAK,
        trench: TRENCH,
    };

    /// A relief of a `peak` metres high and a `trench` metres deep.
    pub fn of_metres(peak: f64, trench: f64) -> Relief {
        Relief {
            peak: voxels(peak),
            trench: voxels(trench),
        }
    }
}

impl Default for Relief {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// [`PEAK`] and [`TRENCH`] in the map's elevation units.
const PEAK_UNITS: i32 = units(8_000.0);
const TRENCH_UNITS: i32 = units(4_000.0);

/// Radius of the sphere that the noise is sampled on, in lattice points, for a Planet of
/// `radius` Voxels: the radius in the lattice's 10 cm spacing. The cells of the noise are powers
/// of two of that spacing, so the map does not change with the size of a Voxel, and they are a
/// fixed size in metres, not a share of the radius: a bigger Planet has more continents, not
/// bigger ones.
const fn lattice_radius(radius: i32) -> i32 {
    (radius as f64 / VOXELS_PER_POINT + 0.5) as i32
}

/// The radius of sea level for a Planet of `radius` Voxels in elevation units (25 cm): what the
/// erosion's slope limit and the roughness's slope are measured against, as they are of heights
/// in the same units.
const fn unit_radius(radius: i32) -> i32 {
    (radius as f64 / VOXELS_PER_UNIT + 0.5) as i32
}

/// Faces as (normal, u axis, v axis), each a signed unit vector along one of x, y and z. A face
/// is the set of cube points `normal + a * u + b * v` for `a` and `b` in `[-1, 1]`. The order
/// is +x, -x, +y, -y, +z, -z, so `2 * axis + (is negative)` is the face of a direction.
pub(crate) const FACES: [[[i8; 3]; 3]; 6] = [
    [[1, 0, 0], [0, 0, -1], [0, 1, 0]],
    [[-1, 0, 0], [0, 0, 1], [0, 1, 0]],
    [[0, 1, 0], [1, 0, 0], [0, 0, -1]],
    [[0, -1, 0], [1, 0, 0], [0, 0, 1]],
    [[0, 0, 1], [1, 0, 0], [0, 1, 0]],
    [[0, 0, -1], [-1, 0, 0], [0, 1, 0]],
];

/// The Formation allowances that the Biome table does not give (#297, `docs/terrain.md`, "Scale and
/// storage"): the one byte a texel keeps of them. A kind's allowance is read from its Biome row
/// (`formation::Ground`); what is here is only what no row gives yet. Today that is the crystal
/// country, a stand-in until #300 and #304 add the crystal and cave rows (see
/// `formation::crystal_allowance`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Extra(u8);

impl Extra {
    /// The texel is crystal country: where crystal clusters grow, from the same noise that made it
    /// `Regions::CRYSTAL_CAVES`.
    pub const CRYSTALS: Extra = Extra(1);

    /// The stored byte.
    pub fn bits(self) -> u8 {
        self.0
    }

    /// This set from a stored byte: only the bits that mean something are kept.
    pub fn from_bits(bits: u8) -> Extra {
        Extra(bits & Self::CRYSTALS.0)
    }

    /// Whether every allowance in `other` is set.
    pub fn contains(self, other: Extra) -> bool {
        self.0 & other.0 == other.0
    }
}

/// The kind of shape the land takes at a texel (a Landform family, `CONTEXT.md`), chosen by the
/// landform model from the same values that made the land (#290), so that the shape seen from orbit
/// is the family on the ground. Volcanic land comes with #299.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Family {
    /// The belt of a collision and the ranges the ridges make there.
    Range,
    /// A raised tableland behind a range, with a steep rim.
    Plateau,
    /// A narrow cut through a tableland or upland. #291's erosion refines it.
    Canyon,
    /// A broad cut along the foot of a range. #291's erosion refines it.
    Valley,
    /// Lowland, and the plains of the continents' middles.
    Plains,
    /// Land within the lowest few percent of the continentalness: the shore.
    Coast,
    /// Below sea level.
    Ocean,
}

impl Family {
    /// Every family, in the order of their stored numbers.
    pub const ALL: [Family; 7] = [
        Family::Range,
        Family::Plateau,
        Family::Canyon,
        Family::Valley,
        Family::Plains,
        Family::Coast,
        Family::Ocean,
    ];

    /// The family stored as `n`, or `None` if there is none.
    pub fn from_number(n: u8) -> Option<Family> {
        Self::ALL.get(usize::from(n)).copied()
    }

    /// The number the family is stored as.
    pub fn number(self) -> u8 {
        self as u8
    }
}

/// One texel of the world map.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Texel {
    /// Height above [`SEA_LEVEL`] after erosion, in units of 25 cm
    /// ([`ELEVATION_UNITS_PER_METRE`]); negative on the sea floor.
    pub elevation: i16,
    /// Height lost to erosion, in the same units: negative where eroded material settled.
    pub erosion: i16,
    /// The Biome of the texel's centre (#293): a row of the Biome table (`crate::biomes`), chosen
    /// by the Landform family and the Climate below.
    pub biome: BiomeId,
    /// The temperature, a byte from -50 °C to 50 °C ([`crate::biomes::temperature_byte`]): by
    /// latitude and height, with noise (`climate`). Ocean texels have the sea's.
    pub temperature: u8,
    /// The moisture, a byte from 0 (dry) to 1 (wet) ([`crate::biomes::moisture_byte`]): the rain
    /// that the winds bring (`climate`). Every ocean texel has 0.5.
    pub moisture: u8,
    /// The Formation allowances that the Biome does not give (#297).
    pub extra: Extra,
    /// The Landform family of the texel (#290): the shape fields' choice for land, and
    /// [`Family::Ocean`] below the sea.
    pub family: Family,
    /// The variant field, from 0 to 255: a low-frequency noise that tells two stretches of one
    /// family apart (Terralith's "weirdness"), which the Biome table uses for its rare Biomes.
    pub variant: u8,
    /// How rough the ground is made between the texels, as a share of 255 of the roughest: from
    /// the slope here (steeper is rougher), the Biome's roughness (jagged rock against smooth
    /// sand and snow) and the drainage (smoother in a valley). See `detail`.
    pub rough: u8,
    /// How much water drains through this texel: 16 times the log base 2 of the texels that drain
    /// into it (itself included; each texel splits its water among all its lower neighbours by
    /// slope to the fourth power, MFD, #291), 0 on the sea and where nothing drains in, at most 255
    /// (about 60,000 texels). The ground is cut into gullies where it is high. See `detail`.
    pub drainage: u8,
    /// The dominant receiver (#291): which of the eight neighbours the most water leaves toward,
    /// 0 to 3 for `i - 1`, `i + 1`, `j - 1` and `j + 1` and 4 to 7 for the diagonals (see
    /// [`WorldMap::neighbour8`]), or [`NO_RECEIVER`] on the sea and at a sink. Following it from any
    /// land texel reaches the sea.
    pub receiver: u8,
    /// The mean direction the water leaves the texel in, quantised to 256 steps round the compass
    /// of `(i, j)` (a pseudo-angle: 0 to 63 is `+i` turning to `+j`, then `-i`, then `-j`), 0 where
    /// nothing flows. The direction of the stream's tangent for the channels (#292).
    pub flow: u8,
    /// The level of the lake that covers the texel, in the units of [`Texel::elevation`], or
    /// [`NO_LAKE`]: a closed basin deeper than 1 m and larger than a few texels fills to its spill
    /// height (#291).
    pub lake: i16,
}

/// The fields of the map that the detail is shaped by, at a point: interpolated between the
/// texels' centres like the elevation is, so that they are continuous.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fields {
    /// [`WorldMap::elevation_at`], in Voxels.
    pub elevation: f64,
    /// [`Texel::rough`], in `[0, 1]`.
    pub rough: f64,
    /// [`Texel::drainage`], in `[0, 1]`.
    pub drainage: f64,
    /// The top of a Glacier's ice over the sea, in Voxels (as `elevation`): negative infinity
    /// where there is none. The ice is what lies between the ground and it ([`Glaciers`]).
    pub ice: f64,
}

/// What the ridged detail layer reads of the ground at a place (#295): see [`WorldMap::grain_at`].
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grain {
    /// The map's elevation there, in Voxels (as [`WorldMap::elevation_at`]).
    pub elevation: f64,
    /// The slope: the gradient of the elevation along the ground, uphill, in Voxels of rise over
    /// Voxels of run, so its length is the steepness.
    pub slope: [f64; 3],
}

/// Bounds on [`Fields`] over a box.
#[derive(Clone, Copy, Debug)]
pub struct FieldRange {
    pub elevation: (f64, f64),
    pub rough: (f64, f64),
    pub drainage: (f64, f64),
    /// The highest [`Fields::ice`] may be over the box: negative infinity with no Glacier there.
    pub ice: f64,
}

impl Texel {
    /// The texel's elevation in Voxels.
    pub fn elevation_voxels(&self) -> f64 {
        f64::from(self.elevation) * VOXELS_PER_UNIT
    }

    /// Whether the texel is below the sea surface. A texel exactly at [`SEA_LEVEL`] is land: it
    /// does not flood.
    pub fn is_ocean(&self) -> bool {
        self.elevation < SEA_LEVEL
    }
}

/// The four texels that the elevation is interpolated between, over the square of the map
/// between their centres: see [`WorldMap::elevation_cell`].
#[derive(Clone, Copy, Debug)]
pub struct ElevationCell {
    size: u32,
    face: usize,
    i: i32,
    j: i32,
    /// The fields at `(i, j)`, `(i + 1, j)`, `(i, j + 1)` and `(i + 1, j + 1)`.
    a: [[f64; 3]; 4],
    /// The Biome and temperature byte of the same four texels (#294).
    biomes: [(BiomeId, u8); 4],
    /// The corners in the order of their Biomes' rows ([`Blend::biomes`]).
    order: [usize; 4],
    /// The slope of the same four texels ([`WorldMap::texel_steepness`]).
    steepness: [f64; 4],
}

/// What the ground of a point of the map is made of (#294): the Biomes of the four texels whose
/// centres surround it, each weighed by the bilinear weight that the elevation has of that texel
/// less [`BLEND_FLOOR`] (and scaled to sum to 1), so that the weights are continuous across the
/// map (and across the cube's edges, as the elevation is) and a texel's own Biome weighs 1 at its
/// centre and about it; and the temperature there. See `planet::surface`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blend {
    /// The Biomes of the four texels whose centres surround the place, in the order that the
    /// mixing noise picks them in, [`biomes::Biome::blend_order`] (two of them may be one Biome).
    /// The order must not depend on which corner of the cell a Biome's texel is: picked in
    /// corner order, a border stepped from each cell to the next (#362, a sawtooth of 40 m).
    pub biomes: [BiomeId; 4],
    /// The weights of the four, which sum to 1.
    pub weights: [f64; 4],
    /// The temperature at the point, in degrees Celsius: the four texels' interpolated.
    pub temperature: f64,
    /// The slope of the map's elevation at the point: the four texels' central-difference slope
    /// ([`WorldMap::texel_steepness`]) blended bilinearly, so it is continuous across the texels'
    /// borders (the gradient of the bilinear elevation jumps at them: a rule that reads it, the
    /// bare rock of #383, drew the texel grid as squares).
    pub slope: f64,
}

/// What can be at any point of a block of the map (#294): the distinct Biomes that can weigh
/// there (those of the texels that the points are interpolated between), the coldest the
/// temperature can be and the steepest that [`Blend::slope`] can be. At most 16 Biomes
/// ([`WorldMap::ground_over`]).
#[derive(Clone, Copy, Debug)]
pub struct GroundSet {
    ids: [BiomeId; 16],
    len: usize,
    /// The least temperature of the texels, in degrees Celsius.
    pub coldest: f64,
    /// The greatest slope: that of the steepest cell.
    pub steepest: f64,
    /// What the four Biomes of the cell weigh over the box, if the box is in one cell.
    pub cell: Option<CellBox>,
}

impl GroundSet {
    /// The Biomes, each once.
    pub fn biomes(&self) -> &[BiomeId] {
        &self.ids[..self.len]
    }

    /// This set with the Biomes `ids` (some of its own) in place of them.
    pub fn narrowed(&self, ids: &[BiomeId]) -> GroundSet {
        let mut set = *self;
        set.ids[..ids.len()].copy_from_slice(ids);
        set.len = ids.len();
        set
    }

    /// This set with the Biomes of `other` that it does not have, `None` if they are more than a
    /// set holds.
    pub(crate) fn and(mut self, other: &GroundSet) -> Option<GroundSet> {
        for &id in other.biomes() {
            if !self.biomes().contains(&id) {
                *self.ids.get_mut(self.len)? = id;
                self.len += 1;
            }
        }
        self.cell = None;
        Some(self)
    }

    /// The Biomes a column over a box can take, of those it weighs at its own place (`own`) and
    /// at the place the Biomes' own warp moves it to (`frayed`): the moved place's, unless that
    /// or its own place's [keeps its own place](keeps_own_place), when its own place's
    /// (`Column::biome`). The rest of the
    /// set is `own`'s. `None` if they are more than a set holds.
    pub(crate) fn with_frayed(own: GroundSet, frayed: Option<&GroundSet>) -> Option<GroundSet> {
        let Some(frayed) = frayed else {
            return Some(own);
        };
        let held_moved = frayed.biomes().iter().any(|&id| keeps_own_place(id));
        let mut set = GroundSet {
            ids: [BiomeId(0); 16],
            len: 0,
            cell: None,
            ..own
        };
        let own_ids = own
            .biomes()
            .iter()
            .filter(|&&id| held_moved || keeps_own_place(id));
        let moved_ids = frayed.biomes().iter().filter(|&&id| !keeps_own_place(id));
        for &id in own_ids.chain(moved_ids) {
            if !set.biomes().contains(&id) {
                *set.ids.get_mut(set.len)? = id;
                set.len += 1;
            }
        }
        Some(set)
    }
}

/// What the four texels of a cell weigh over a box in the cell ([`GroundSet::cell`]), in the
/// order of [`Blend::biomes`]: for each,
/// the least and the greatest of what it keeps of its bilinear weight ([`BLEND_FLOOR`]) at the
/// corners of the box, which bound it over all of the box (it is bilinear in the cell, and the
/// floor is monotone). The weights [`Blend::weights`] are these scaled to sum to 1.
#[derive(Clone, Copy, Debug)]
pub struct CellBox {
    pub biomes: [BiomeId; 4],
    kept_least: [f64; 4],
    kept_most: [f64; 4],
}

impl CellBox {
    /// The widest a box is for [`GroundSet::cell`], in cells: a level-0 brick plus the warp's
    /// range bound is about 7% of a cell (#362, #417).
    pub const MAX_EXTENT: f64 = 0.25;

    /// The Biomes that a column over the box can take if the mixing noise it picks by (see
    /// `planet::surface`) is in `[low, high]` everywhere over the box, and how many: a Biome with
    /// a weight is taken where the noise is from the sum of the weights before it to the sum with
    /// its own, and the last one with a weight takes the noise above the whole sum. A Biome that
    /// cannot be taken is left out, and one that perhaps can is in.
    pub fn picked(&self, low: f64, high: f64) -> ([BiomeId; 4], usize) {
        // A weight is what is kept over the total kept: at least the least kept over the greatest
        // total, and at most the greatest kept over the least total (which is above 0: the
        // bilinear weights sum to 1, so one is over a quarter, and the floor is a tenth).
        let total_most: f64 = self.kept_most.iter().sum();
        let total_least: f64 = self.kept_least.iter().sum();
        let least = self.kept_least.map(|k| k / total_most);
        let most = self.kept_most.map(|k| (k / total_least).min(1.0));
        let mut found = ([BiomeId(0); 4], 0);
        let (mut start_least, mut end_most) = (0.0, 0.0);
        for k in 0..4 {
            end_most += most[k];
            if self.kept_most[k] > 0.0 {
                // The last Biome with a weight has no end: it takes all above the sum.
                let last = self.kept_least[k + 1..].iter().all(|&l| l <= 0.0);
                let end = if last { f64::INFINITY } else { end_most };
                // Two corners of one Biome are one after the other: it is named once.
                if high >= start_least - 1e-9
                    && low < end + 1e-9
                    && !found.0[..found.1].contains(&self.biomes[k])
                {
                    found.0[found.1] = self.biomes[k];
                    found.1 += 1;
                }
            }
            start_least += least[k];
        }
        found
    }
}

/// A texel as the ground blend reads it: its fields, Biome and temperature byte.
/// and the slope of the ground there.
type Corner = ([f64; 3], BiomeId, u8, f64);

/// A box of cells on one face of the map, in cells' coordinates (a texel's centre is a whole
/// number): the face, and the box along its two axes.
struct FaceBox {
    face: usize,
    x: (f64, f64),
    y: (f64, f64),
}

/// What the bilinear weight of a texel falls short by before it counts in the mix of Biomes: a
/// texel weighs `max(0, w - BLEND_FLOOR)` (then the four are scaled to sum to 1). The Biomes
/// then mix in a band across the middle of the cell, 80% of its width at most (between two
/// centres, from 0.1 to 0.9 of the way: 30 m of a texel's 38 m at 100 km on the 4096-texel map,
/// 196 m on the 245 m test map; #362 raised the band from 60%), and a Biome has no say over
/// the rest, which is what lets a brick of ground away from a border be decided by the
/// bounds ([`WorldMap::ground_over`]). It is below a quarter, the weight of each of four texels at
/// the middle of a cell, so a sum of the four is never zero.
pub const BLEND_FLOOR: f64 = 0.1;

/// The bilinear weights of the four texels of a cell at `(fx, fy)` in it, in the order of
/// [`Blend::biomes`].
fn bilinear_weights(fx: f64, fy: f64) -> [f64; 4] {
    [
        (1.0 - fx) * (1.0 - fy),
        fx * (1.0 - fy),
        (1.0 - fx) * fy,
        fx * fy,
    ]
}

/// The four corners of a cell in the order of their Biomes' rows ([`Blend::biomes`],
/// [`biomes::Biome::blend_order`]).
fn by_biome(biomes: [BiomeId; 4]) -> [usize; 4] {
    let mut order = [0, 1, 2, 3];
    let table = biomes::table();
    let keys = biomes.map(|b| table.get(b).blend_order);
    order.sort_unstable_by_key(|&k| keys[k]);
    order
}

/// Whether `biome` is a row that the Biomes' own warp leaves alone: the sea floor's, the
/// valleys' (which the canyons take too) and a shore row's. A valley is a strip along its channel,
/// most of the time under 60 m wide, and a mangrove fringe is a strip along its shore, both of
/// which a shift of hundreds of metres would break into crumbs.
pub(crate) fn keeps_own_place(biome: BiomeId) -> bool {
    let row = biomes::table().get(biome);
    row.shore || matches!(row.family, Family::Ocean | Family::Valley)
}

/// What each texel weighs at `(fx, fy)` before the four are scaled to sum to 1: the bilinear
/// weight less [`BLEND_FLOOR`], not below 0.
fn kept_weights(fx: f64, fy: f64) -> [f64; 4] {
    bilinear_weights(fx, fy).map(|w| (w - BLEND_FLOOR).max(0.0))
}

/// The per-thread cache of the shared map warp (#417, generalising #362): the last lattice cells
/// of the warp's octaves and, for a level-0 brick, the displacement at each lattice point its
/// Voxels are on. It only saves work; the result is the same with any cache.
#[derive(Default)]
pub struct WarpCache {
    inner: warp::Cache,
    /// The same for the Biomes' own warp (`fray`).
    fray: fray::Cache,
}

impl WarpCache {
    /// A cache for the Voxels of one brick `size` Voxels apart.
    pub(crate) fn for_brick(size: f64) -> WarpCache {
        WarpCache {
            inner: warp::Cache::for_brick(size),
            fray: fray::Cache::for_brick(size),
        }
    }

    /// The unit direction that `point` is moved to by `warp`, for Voxels `size` wide, using this
    /// cache.
    pub(crate) fn warped_direction(
        &mut self,
        warp: &warp::Warp,
        point: [f64; 3],
        size: f64,
    ) -> [f64; 3] {
        warp.warped_direction(point, size, &mut self.inner)
    }

    /// [`WarpCache::warped_direction`] with the point's distance from the centre given.
    pub(crate) fn warped_direction_with_radius(
        &mut self,
        warp: &warp::Warp,
        point: [f64; 3],
        radius: f64,
        size: f64,
    ) -> [f64; 3] {
        warp.warped_direction_with_radius(point, radius, size, &mut self.inner)
    }
}

impl Blend {
    fn new(corners: [Corner; 4], fx: f64, fy: f64) -> Blend {
        Self::with_order(corners, by_biome(corners.map(|c| c.1)), fx, fy)
    }

    /// [`Blend::new`] with the corners' order by Biome row found already.
    fn with_order(corners: [Corner; 4], order: [usize; 4], fx: f64, fy: f64) -> Blend {
        let bilinear = bilinear_weights(fx, fy);
        let byte: f64 = bilinear
            .iter()
            .zip(&corners)
            .map(|(w, c)| w * f64::from(c.2))
            .sum();
        let kept = bilinear.map(|w| (w - BLEND_FLOOR).max(0.0));
        let total: f64 = kept.iter().sum();
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let [s00, s10, s01, s11] = corners.map(|c| c.3);
        Blend {
            biomes: order.map(|k| corners[k].1),
            weights: order.map(|k| kept[k] / total),
            temperature: biomes::TEMPERATURE_MIN
                + byte * (biomes::TEMPERATURE_MAX - biomes::TEMPERATURE_MIN) / 255.0,
            slope: lerp(lerp(s00, s10, fx), lerp(s01, s11, fx), fy),
        }
    }
}

impl ElevationCell {
    /// What [`WorldMap::fields_at`] says of `direction`, by the same sums, if it is in this cell;
    /// else `None`. `size` is the Voxel width of the query (see [`WorldMap::fields_at_sized`]).
    pub fn fields_at(
        &self,
        map: &WorldMap,
        direction: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> Option<Fields> {
        self.fields_and_blend_sized(map, direction, size, cache)
            .map(|(fields, _)| fields)
    }

    /// [`ElevationCell::fields_at`] and what [`WorldMap::fields_and_blend_sized`] says of the
    /// ground there, if the warped place of `direction` is in this cell.
    pub fn fields_and_blend_sized(
        &self,
        map: &WorldMap,
        direction: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> Option<(Fields, Blend)> {
        self.fields_and_blend_or_moved(map, direction, crate::distance(direction), size, cache)
            .ok()
    }

    /// [`ElevationCell::fields_and_blend_sized`] where the caller has already found the point's
    /// distance from the centre; `Err` with the warped direction if the point is outside this
    /// cell, so that the fallback does not move the point a second time.
    pub(crate) fn fields_and_blend_or_moved(
        &self,
        map: &WorldMap,
        direction: [f64; 3],
        radius: f64,
        size: f64,
        cache: &mut WarpCache,
    ) -> Result<(Fields, Blend), [f64; 3]> {
        let moved = map.warped_direction_with_radius(direction, radius, size, cache);
        let (face, x, y) = position(self.size, moved);
        let (x, y) = (x - 0.5, y - 0.5);
        let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
        if (face, i, j) != (self.face, self.i, self.j) {
            return Err(moved);
        }
        let (fx, fy) = (x - f64::from(i), y - f64::from(j));
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let [a00, a10, a01, a11] = self.a;
        let [elevation, rough, drainage] =
            std::array::from_fn(|k| lerp(lerp(a00[k], a10[k], fx), lerp(a01[k], a11[k], fx), fy));
        let corners = std::array::from_fn(|k| {
            (
                self.a[k],
                self.biomes[k].0,
                self.biomes[k].1,
                self.steepness[k],
            )
        });
        Ok((
            Fields {
                elevation,
                rough,
                drainage,
                ice: map.ice_in_cell(face, i, j, fx, fy),
            },
            Blend::with_order(corners, self.order, fx, fy),
        ))
    }
}

/// Texels in a piece of a stage that fills the map: a fixed number, never a share of the threads,
/// so that any number of threads cuts the work the same way. A piece takes about a millisecond
/// at the dearest stage.
pub const PIECE: usize = 1 << 13;

/// A stage of a world map's build and how far through the whole build it is, from 0 to 1, for
/// the client's progress screen (#417). Reported on the thread that builds the map, at stage
/// boundaries and after each erosion step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BuildProgress {
    pub stage: &'static str,
    pub fraction: f64,
}

/// How long each stage of a build took, and on how many threads (the audit of #264, and what
/// `client map-build` prints).
#[derive(Clone, Debug, Default)]
pub struct BuildTimes {
    /// The plates, and what they and the noise make of every texel (#290).
    pub plates: Duration,
    /// The shape fields' ranks and the elevation and family of every texel (#290).
    pub shape: Duration,
    /// Placing sea level so that about 55% of the area is ocean, and the summit and the trench at
    /// the map's peak and trench.
    pub normalise: Duration,
    /// Stream-power erosion (#291).
    pub stream: Duration,
    /// What the stream stage's steps spent on each part (summed over the steps).
    pub stream_parts: erosion::StreamParts,
    /// The past ice age's carved valleys (#418).
    pub ice: Duration,
    /// The texels the ice lowered by more than 2 m, and the cirques it cut.
    pub ice_carved: u64,
    pub ice_cirques: u64,
    /// The fjords it cut.
    pub fjords: Vec<FjordReport>,
    /// The Glaciers it laid.
    pub glaciers: GlacierReport,
    /// Thermal erosion, the slope limit that follows it.
    pub erode: Duration,
    /// The lakes: the basin graph and the fill (#291).
    pub lakes: Duration,
    /// The receivers and the MFD area that drains through each texel (#291).
    pub drainage: Duration,
    /// The wind pass of the Climate: the moisture grid (#293).
    pub climate: Duration,
    /// Climate, Biome, allowances and roughness of every texel.
    pub texels: Duration,
    /// Baking the coarse Climate grid that the Weather is worked out from (#320, #321).
    pub climate_grid: Duration,
    /// Laying the Glaciers (#418).
    pub glaciers_laid: Duration,
    /// The derived water: the river and wet bitmasks.
    pub water: Duration,
    /// The blocks of texels that the Planet reads its ground from, and their rivers.
    pub blocks: Duration,
    /// The Spawn search (#262): the tries, their scoring and the line-of-sight tests.
    pub spawn: Duration,
    /// The whole build.
    pub total: Duration,
    /// The threads it was run on at the most.
    pub threads: usize,
}

/// The memory a [`WorldMap`] takes, in bytes: the texels and the derived water bitmasks it keeps
/// (its in-memory cache).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MapMemory {
    pub texels: u64,
    pub cache: u64,
}

impl MapMemory {
    pub fn total(&self) -> u64 {
        self.texels + self.cache
    }
}

/// Where a map's texels are kept: a fresh build's own vector, or the memory-mapped cache file
/// (#417), decoded on access (16 bytes a texel, little-endian, see `cache`). A mapped map holds
/// no second copy of the fields: the operating system keeps resident only the pages read.
pub enum MapTexels {
    Owned(Vec<Texel>),
    Mapped {
        mmap: memmap2::Mmap,
        offset: usize,
        count: usize,
    },
}

impl MapTexels {
    pub fn len(&self) -> usize {
        match self {
            MapTexels::Owned(texels) => texels.len(),
            MapTexels::Mapped { count, .. } => *count,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The texel at `index` in the map's order (face, row, column): from the vector, or decoded
    /// from the mapped file. A mapped map was checked texel for texel when it was loaded.
    pub fn get(&self, index: usize) -> Texel {
        match self {
            MapTexels::Owned(texels) => texels[index],
            MapTexels::Mapped {
                mmap,
                offset,
                count,
            } => {
                assert!(index < *count);
                let at = offset + index * cache::TEXEL_BYTES;
                cache::decode_unchecked(&mmap[at..at + cache::TEXEL_BYTES])
            }
        }
    }

    /// The texel at `index`, if there is one.
    pub fn try_get(&self, index: usize) -> Option<Texel> {
        (index < self.len()).then(|| self.get(index))
    }

    /// Every texel in order.
    pub fn iter(&self) -> impl Iterator<Item = Texel> + '_ {
        (0..self.len()).map(|i| self.get(i))
    }

    /// Whether this map's texels are mapped from a cache file.
    pub fn is_mapped(&self) -> bool {
        matches!(self, MapTexels::Mapped { .. })
    }

    /// Tells the operating system that the mapped pages are not needed now, so a process that
    /// will read the map again only near the player does not keep the whole file resident after
    /// loading it (#417). Best effort; no-op for owned texels. On Unix it is `madvise(DONTNEED)`;
    /// on Windows `VirtualUnlock` on pages that are not locked, which takes them out of the
    /// process's working set (the pages stay in the file cache and are read back if touched).
    pub fn advise_dontneed(&self) {
        if let MapTexels::Mapped { mmap, .. } = self {
            #[cfg(unix)]
            {
                // SAFETY: the mapping is of the cache file, whose pages are read back unchanged
                // if they are accessed again; no live reference into the mapping is held here.
                let _ = unsafe { mmap.unchecked_advise(memmap2::UncheckedAdvice::DontNeed) };
            }
            #[cfg(windows)]
            {
                // SAFETY: the range is the mapping's own; unlocking pages that were never locked
                // only drops them from the working set (the call itself "fails" with
                // ERROR_NOT_LOCKED, which is the documented way to do this).
                let _ = unsafe {
                    windows_sys::Win32::System::Memory::VirtualUnlock(
                        mmap.as_ptr().cast(),
                        mmap.len(),
                    )
                };
            }
            #[cfg(not(any(unix, windows)))]
            let _ = mmap;
        }
    }

    /// How many bytes of the mapped file are in this process's memory now, estimated from
    /// [`residency::SAMPLES`] pages spread over it. `None` for owned texels, and where the
    /// operating system cannot say.
    pub fn resident_bytes(&self) -> Option<u64> {
        match self {
            MapTexels::Owned(_) => None,
            MapTexels::Mapped { mmap, .. } => residency::sampled(mmap.as_ptr(), mmap.len()),
        }
    }

    /// Gives the mapped pages back ([`MapTexels::advise_dontneed`]) if more than `budget` bytes of
    /// them are resident, or if the operating system cannot say how many are; whether it did.
    /// Nothing is looked at where the whole file fits in the budget. What the map reads is the
    /// same either way.
    pub fn trim_to(&self, budget: u64) -> bool {
        let MapTexels::Mapped { mmap, .. } = self else {
            return false;
        };
        if mmap.len() as u64 <= budget
            || self
                .resident_bytes()
                .is_some_and(|resident| resident <= budget)
        {
            return false;
        }
        self.advise_dontneed();
        true
    }
}

/// How much of a mapping is resident, from a sample of its pages: the question costs the same
/// whatever the size of the map.
mod residency {
    /// How many pages are looked at: the estimate is within a few percent of the mapping.
    pub const SAMPLES: usize = 1024;

    /// The address of each sample, the golden-ratio sequence over the mapping: spread evenly,
    /// and with no stride that could keep step with the map's rows.
    #[cfg(any(windows, target_os = "linux"))]
    fn addresses(base: *const u8, len: usize) -> impl Iterator<Item = usize> {
        (1..=SAMPLES as u64).map(move |i| {
            let at = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            base as usize + ((u128::from(at) * len as u128) >> 64) as usize
        })
    }

    #[cfg(any(windows, target_os = "linux"))]
    fn bytes(len: usize, present: usize) -> u64 {
        (len as u128 * present as u128 / SAMPLES as u128) as u64
    }

    /// From `/proc/self/pagemap`, whose bit 63 says that the page is mapped in this process
    /// (what resident memory counts), not merely in the file cache as `mincore` would.
    #[cfg(target_os = "linux")]
    pub fn sampled(base: *const u8, len: usize) -> Option<u64> {
        use std::os::unix::fs::FileExt;
        // SAFETY: `sysconf` reads a constant of the system.
        let page = usize::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
        let pagemap = std::fs::File::open("/proc/self/pagemap").ok()?;
        let mut present = 0;
        for address in addresses(base, len) {
            let mut entry = [0; 8];
            pagemap
                .read_exact_at(&mut entry, (address / page) as u64 * 8)
                .ok()?;
            present += (u64::from_ne_bytes(entry) >> 63) as usize;
        }
        Some(bytes(len, present))
    }

    /// From `QueryWorkingSetEx`, whose `Valid` bit says that the page is in the working set.
    #[cfg(windows)]
    pub fn sampled(base: *const u8, len: usize) -> Option<u64> {
        use windows_sys::Win32::System::ProcessStatus::{
            K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;

        let mut pages: Vec<PSAPI_WORKING_SET_EX_INFORMATION> = addresses(base, len)
            .map(|address| PSAPI_WORKING_SET_EX_INFORMATION {
                VirtualAddress: address as *mut _,
                ..Default::default()
            })
            .collect();
        let size = u32::try_from(std::mem::size_of_val(pages.as_slice())).ok()?;
        // SAFETY: the buffer is `size` bytes of the structure the call fills, and the handle is
        // the current process's own.
        let ok =
            unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), pages.as_mut_ptr().cast(), size) };
        if ok == 0 {
            return None;
        }
        let present = pages
            .iter()
            // SAFETY: every member of the union is plain bits; `Valid` is the lowest of them.
            .filter(|page| unsafe { page.VirtualAttributes.Flags } & 1 == 1)
            .count();
        Some(bytes(len, present))
    }

    #[cfg(not(any(windows, target_os = "linux")))]
    pub fn sampled(_base: *const u8, _len: usize) -> Option<u64> {
        None
    }
}

impl PartialEq for MapTexels {
    fn eq(&self, other: &MapTexels) -> bool {
        self.len() == other.len() && (0..self.len()).all(|i| self.get(i) == other.get(i))
    }
}

impl std::fmt::Debug for MapTexels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MapTexels::Owned(texels) => f.debug_tuple("Owned").field(&texels.len()).finish(),
            MapTexels::Mapped { count, .. } => f.debug_tuple("Mapped").field(count).finish(),
        }
    }
}

/// The world map of one seed. See the module documentation.
pub struct WorldMap {
    /// Which map this is in the process (made when it is, and again when it is stretched), so
    /// that what a thread keeps of the channels of a map's texels is known to be of this one
    /// ([`WorldMap::uid`]). Not stored, not hashed.
    uid: u64,
    seed: u64,
    size: u32,
    /// Distance of sea level from the Planet's centre, in Voxels.
    radius: i32,
    /// How far above and below sea level the ground goes: [`Relief::DEFAULT`], or what
    /// [`WorldMap::with_relief`] stretched it to. The texels are those of the default relief
    /// either way; the stretch is applied where they are read.
    relief: Relief,
    /// The factors by which a texel above sea level and one below it are read (the relief's peak
    /// and trench over [`PEAK`] and [`TRENCH`]): both exactly 1.0 for the default relief, so that
    /// reading is bit for bit what it was.
    stretch: (f64, f64),
    /// The preset of the relief's drama this map was built with (#383): its talus is in the
    /// texels, and the ridged layer and the bare rock read the rest from here. Not stored: the
    /// cache's key holds the process's (`drama::key`), so a loaded map is the process's.
    drama: Strength,
    /// The band over which the Biomes' ground interleaves, in metres ([`BIOME_BAND`]).
    band: (f64, f64),
    /// Face by face, each row by row (`i` fastest): owned for a fresh build, or memory-mapped
    /// from the cache file (#417).
    texels: MapTexels,
    /// The texels with a river or a lake within [`wet_reach`] texels: derived from the texels
    /// (not stored, not hashed), so that a brick far from any water is known to be in one lookup
    /// (#292).
    wet: Vec<u64>,
    /// The texels a river runs through: every texel that drains enough to start one, and every
    /// texel downstream of one along the receivers to the sea (derived, not stored, not hashed).
    river: Vec<u64>,
    /// Where the rivers of tall falls go in place of their texel's receiver (derived, not stored,
    /// not hashed): made on first use (#370).
    falls: OnceLock<crate::rivers::FallRoutes>,
    mist_falls: OnceLock<Vec<brick_store::FallFoot>>,
    /// What each square of texels holds (derived, not stored, not hashed): made with the map,
    /// and made again on first use where a test edited the texels.
    blocks: OnceLock<blocks::Blocks>,
    /// The Climate grid baked with the map (#320, #321): what the Weather is worked out from.
    climate: ClimateGrid,
    /// The Spawn (#262): chosen from the seed and the map's texels, kept on the map and in its
    /// cache file. Not part of [`WorldMap::content_hash`], which is of the texels.
    spawn: Spawn,
    /// The Provinces the land was shaped under (#417): their sites and blended fields, not
    /// stored in the cache file (a pure function of the seed and radius, rebuilt on load).
    /// The Glaciers' ice, beside the texels (they have no room for it).
    glaciers: Glaciers,
    provinces: Provinces,
}

/// A number no other map of this process has had.
pub(crate) fn next_uid() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl WorldMap {
    /// This map's number: no other map of the process has it, and a map that is stretched
    /// ([`WorldMap::with_relief`]) takes a new one, so it names the channels that the texels
    /// make, which what a stretch changes the heights of.
    pub(crate) fn uid(&self) -> u64 {
        self.uid
    }

    /// Computes the map of `seed` with `size` x `size` texels a face, on all available cores, for
    /// a Planet of [`WORLD_RADIUS`]. The Planet uses [`WORLD_MAP_SIZE`]; tests use a coarser map.
    /// Panics if `size` is 0.
    pub fn generate(seed: u64, size: u32) -> WorldMap {
        Self::with_radius(seed, size, WORLD_RADIUS)
    }

    /// The map of the test Planet of `seed`: [`TEST_MAP_SIZE`] texels a face, [`TEST_RADIUS`]
    /// Voxels from the centre to sea level.
    pub fn for_tests(seed: u64) -> WorldMap {
        Self::with_radius(seed, TEST_MAP_SIZE, TEST_RADIUS)
    }

    /// [`WorldMap::generate`] for a Planet of `radius` Voxels from the centre to sea level, which
    /// is a value passed to the generator, so that there can be Planets of different radii in one
    /// process. The size in metres of continents, peaks and everything else is the same
    /// whatever the radius; the climate's latitude bands and the erosion's slope limit are what
    /// scale with it. Panics if `size` is 0 or `radius` is too small to hold the 8 km peak and the
    /// 4 km trench or too big for the coordinates (`i32` Voxels, and 10 cm lattice points).
    pub fn with_radius(seed: u64, size: u32, radius: i32) -> WorldMap {
        Self::with_threads(seed, size, radius, machine::threads()).0
    }

    /// [`WorldMap::with_radius`] on at most `threads` threads, with the time each stage took. The
    /// map is the same whatever the number of threads (the tests hold it to 1, 4 and all).
    pub fn with_threads(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on(
            seed,
            size,
            radius,
            threads,
            ErosionMode::DEFAULT,
            drama::current(),
            ClimateGridPlan::for_radius(radius),
        )
    }

    /// [`WorldMap::with_threads`], calling `progress` with each stage and the fraction of the
    /// build done (#417): the client's loading screen while a new map is built.
    pub fn with_threads_progress(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
        progress: &(dyn Fn(BuildProgress) + Send + Sync),
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on_with_progress(
            seed,
            size,
            radius,
            threads,
            ErosionMode::DEFAULT,
            drama::current(),
            ClimateGridPlan::for_radius(radius),
            true,
            true,
            Some(progress),
        )
    }

    /// [`WorldMap::with_threads`] with the Climate grid's extent pinned to `plan`: for the tests
    /// and tools that hold the grid to a fixed size (the 2 km grid is the default for every
    /// machine, #320, #321).
    pub fn with_climate_plan(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
        plan: ClimateGridPlan,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on(
            seed,
            size,
            radius,
            threads,
            ErosionMode::DEFAULT,
            drama::current(),
            plan,
        )
    }

    /// [`WorldMap::with_threads`] with another preset of the relief's drama (#383) than the
    /// process's (`BHAYANAK_RELIEF`): for the tests that hold every preset to its bounds (the
    /// `world_map` example reads the process's, and says it). The map carries it ([`WorldMap::drama`]) and everything made from
    /// it reads it there.
    pub fn with_drama(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
        strength: Strength,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on(
            seed,
            size,
            radius,
            threads,
            ErosionMode::DEFAULT,
            strength,
            ClimateGridPlan::for_radius(radius),
        )
    }

    /// [`WorldMap::with_threads`] with another way to run the stream-power erosion (#291): for
    /// the example that measures the modes against each other. The map is not the Planet's.
    pub fn with_erosion(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
        mode: ErosionMode,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on(
            seed,
            size,
            radius,
            threads,
            mode,
            drama::current(),
            ClimateGridPlan::for_radius(radius),
        )
    }

    /// [`WorldMap::with_threads`] without the past ice age's carving (#418): the map to compare
    /// against, for the lake counts and the pictures. The map is not the Planet's.
    pub fn without_past_ice(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on_with_progress(
            seed,
            size,
            radius,
            threads,
            ErosionMode::DEFAULT,
            drama::current(),
            ClimateGridPlan::for_radius(radius),
            false,
            true,
            None,
        )
    }

    /// [`WorldMap::with_threads`] without the thermal pass of #383 (and so without its slope
    /// limit, or the carved walls'): the map that #420 measures it against. The map is not the
    /// Planet's.
    pub fn without_thermal(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on_with_progress(
            seed,
            size,
            radius,
            threads,
            ErosionMode::DEFAULT,
            drama::current(),
            ClimateGridPlan::for_radius(radius),
            true,
            false,
            None,
        )
    }

    fn generate_on(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
        mode: ErosionMode,
        strength: Strength,
        climate_plan: ClimateGridPlan,
    ) -> (WorldMap, BuildTimes) {
        Self::generate_on_with_progress(
            seed,
            size,
            radius,
            threads,
            mode,
            strength,
            climate_plan,
            true,
            true,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)] // the stages and what they read, one flat list
    fn generate_on_with_progress(
        seed: u64,
        size: u32,
        radius: i32,
        threads: usize,
        mode: ErosionMode,
        strength: Strength,
        climate_plan: ClimateGridPlan,
        past_ice: bool,
        thermal: bool,
        progress: Option<&(dyn Fn(BuildProgress) + Send + Sync)>,
    ) -> (WorldMap, BuildTimes) {
        let report = |stage: &'static str, fraction: f64| {
            if let Some(progress) = progress {
                progress(BuildProgress { stage, fraction });
            }
        };
        report("Starting the world map", 0.0);
        assert!(size > 0, "a world map needs at least one texel");
        assert!(
            radius > PEAK + TRENCH && i64::from(radius) < i64::from(i32::MAX) / 2,
            "a Planet of {radius} Voxels does not fit its relief or the coordinates"
        );
        let started = Instant::now();
        let mut lap = {
            let mut last = started;
            move || {
                let now = Instant::now();
                let took = now - last;
                last = now;
                took
            }
        };
        let scaling_now = Scaling::of(radius);
        let wall_reach = wall_reach(radius, size);
        let noise = lattice_radius(radius);
        let units = unit_radius(radius);
        let count = 6 * (size as usize).pow(2);
        let land_progress = |stage: &'static str, local: f64| {
            let stage = match stage {
                "Shaping the land" => "Shaping the land",
                "Placing sea level" => "Placing sea level",
                _ => "Raising the plates",
            };
            report(stage, 0.02 + 0.38 * local);
        };
        let (
            landform::Landform {
                elevation: base,
                family,
                variant,
                uplift,
                hardness,
                provinces,
            },
            shaped,
        ) = landform::build_with_progress(seed, size, radius, threads, Some(&land_progress));
        lap();
        let weights = area_weights(size, threads);
        report("Eroding the land", 0.40);
        let erosion_progress = |local: f64| {
            report("Eroding the land", 0.40 + 0.30 * local);
        };
        let (mut eroded, stream_parts) = erosion::run_with_progress(
            &base,
            &uplift,
            &hardness,
            size,
            radius,
            &weights,
            threads,
            mode,
            routing::Share::DEFAULT,
            Some(&erosion_progress),
        );
        drop(hardness);
        let stream_took = lap();
        report("Carving the ice age's valleys", 0.70);
        let carved = if past_ice {
            ice::carve(
                &mut eroded,
                ice::Setting {
                    seed,
                    size,
                    radius_voxels: radius,
                    noise_radius: noise,
                    band_scale: scaling_now.climate,
                    provinces: &provinces,
                    threads,
                },
            )
        } else {
            ice::Carved::default()
        };
        let ice_took = lap();
        report("Thermal erosion and the slope limit", 0.71);
        if thermal {
            let young = youth(&eroded, &uplift, threads);
            erode(
                &mut eroded,
                size,
                units,
                threads,
                &young,
                strength.look(),
                &carved.mask,
            );
        }
        drop(uplift);
        let (ice_carved, ice_cirques) = (carved.texels, carved.cirques);
        let fjords = carved.fjords.clone();
        let erode_took = lap();
        report("Draining the rivers", 0.77);
        let blank = Texel {
            elevation: 0,
            erosion: 0,
            biome: BiomeId(0),
            temperature: 0,
            moisture: 0,
            extra: Extra::default(),
            family: Family::Plains,
            variant: 0,
            rough: 0,
            drainage: 0,
            receiver: NO_RECEIVER,
            flow: 0,
            lake: NO_LAKE,
        };
        let mut routed = routing::route(&eroded, size, &weights, threads);
        drop(weights);
        ice::dry_slivers(&mut eroded, &mut routed.lake, &carved.mask, size, threads);
        let glaciated = glacier::carved_cells(&carved.mask, size, threads);
        let heads = carved.heads;
        drop(carved.mask);
        lap();
        // The Climate runs once, on the land that is left (#293): the winds' moisture on a grid
        // of the sphere, then every texel's temperature, moisture and Biome.
        report("Modelling the climate", 0.82);
        let wind = climate::Grid::build(&|i| eroded[i], size, radius, threads, scaling_now.climate);
        let climate_took = lap();
        report("Choosing Biomes and strata", 0.87);
        let biomes = biomes::table();
        let mut texels = vec![blank; count];
        par_fill(&mut texels, PIECE, threads, |index| {
            let (face, i, j) = split(size, index);
            let direction = centre(size, face, i, j);
            let elevation = eroded[index];
            let family = if elevation < SEA_LEVEL {
                Family::Ocean
            } else {
                reclassify(
                    &eroded,
                    size,
                    index,
                    Family::from_number(family[index]).unwrap_or(Family::Plains),
                    routed.drainage[index],
                    wall_reach,
                )
            };
            let patch = |tag: u64| fractal(seed ^ tag, noise, direction, CLIMATE_CELL, 3);
            let metres = f64::from(elevation) / f64::from(ELEVATION_UNITS_PER_METRE);
            let temperature = biomes::temperature_byte(
                climate::temperature_scaled(direction[1], metres, scaling_now.climate)
                    + climate::TEMPERATURE_NOISE * patch(WARMTH),
            );
            let moisture = if elevation < SEA_LEVEL {
                biomes::moisture_byte(0.5)
            } else {
                biomes::moisture_byte(wind.at(direction) + climate::MOISTURE_NOISE * patch(ARIDITY))
            };
            let steep = slope(&eroded, size, units, index);
            let by_sea = (0..4).any(|side| {
                let (f, a, b) = step(size, face, i, j, side);
                eroded[join(size, f, a, b)] < SEA_LEVEL
            });
            let chosen = biomes.choose(family, -i32::from(elevation), temperature, moisture);
            let biome = biomes.on_shore(
                chosen,
                family,
                i32::from(elevation),
                temperature,
                moisture,
                steep,
                by_sea,
            );
            Texel {
                elevation,
                erosion: (i32::from(base[index]) - i32::from(elevation)) as i16,
                biome,
                temperature,
                moisture,
                extra: extra(seed, noise, direction),
                family,
                variant: variant[index],
                rough: roughness(
                    steep,
                    biomes.get(biome).roughness,
                    family,
                    routed.drainage[index],
                ),
                drainage: routed.drainage[index],
                receiver: routed.receiver[index],
                flow: routed.flow[index],
                lake: routed.lake[index],
            }
        });
        let texels_took = lap();
        report("Baking the weather grid", 0.93);
        let climate_cells = ClimateGrid::bake(&|i| texels[i], size, &wind, climate_plan, threads);
        let climate_grid_took = lap();
        report("Running the rivers", 0.96);
        drop(wind);
        let (glaciers, glacier_report) = glacier::build(&glacier::Land {
            texel: &|i| texels[i],
            carved: &glaciated,
            size,
            radius: f64::from(radius) / VOXELS_PER_METRE,
            band_scale: scaling_now.climate,
            threads,
            heads: &heads,
            seed: noise::salt(seed, 0x676c_6163_6965),
        });
        drop(glaciated);
        let glaciers_took = lap();
        let (river, wet) = derived_water(size, radius, &|i| texels[i], threads);
        let water_took = lap();
        let mut blocks = blocks::Blocks::build(size, &|i| Some(texels[i]), threads)
            .expect("every texel of a fresh map is one");
        blocks.mark_rivers(&river, &|i| texels[i], threads);
        let blocks_took = lap();
        let map = WorldMap {
            uid: next_uid(),
            seed,
            size,
            radius,
            relief: Relief::DEFAULT,
            stretch: (1.0, 1.0),
            drama: strength,
            glaciers,
            band: fray::BAND,
            river,
            blocks: OnceLock::from(blocks),
            falls: OnceLock::new(),
            mist_falls: OnceLock::new(),
            wet,
            texels: MapTexels::Owned(texels),
            climate: climate_cells,
            spawn: Spawn::placeholder(),
            provinces,
        };
        report("Finding the Spawn", 0.98);
        let spawn_started = Instant::now();
        let map = install_spawn(map, threads);
        let spawn_took = spawn_started.elapsed();
        report("The world map is ready", 1.0);
        let times = BuildTimes {
            plates: shaped.plates,
            shape: shaped.shape,
            normalise: shaped.normalise,
            stream: stream_took,
            stream_parts,
            ice: ice_took,
            ice_carved,
            ice_cirques,
            fjords,
            glaciers: glacier_report,
            erode: erode_took,
            lakes: routed.lakes,
            drainage: routed.drainage_took,
            climate: climate_took,
            texels: texels_took,
            climate_grid: climate_grid_took,
            glaciers_laid: glaciers_took,
            water: water_took,
            blocks: blocks_took,
            spawn: spawn_took,
            total: started.elapsed(),
            threads,
        };
        (map, times)
    }

    /// This map with the band over which two Biomes' ground interleaves from `narrowest` to
    /// `widest` metres in place of [`BIOME_BAND`]: for the tools that show one against another
    /// (`examples/border_view.rs`). The game's Planet has the default.
    #[doc(hidden)]
    pub fn with_biome_band(mut self, narrowest: f64, widest: f64) -> WorldMap {
        assert!(0.0 <= narrowest && narrowest <= widest);
        self.uid = next_uid();
        self.band = (narrowest, widest);
        self
    }

    /// This map with the ground stretched to `relief` (#242, the bench's cost proxy for a taller
    /// ground column): every elevation above sea level is read `relief.peak / PEAK` times as high
    /// and every one below it `relief.trench / TRENCH` times as deep, as the map's texels are
    /// interpolated, so the highest peak is `relief.peak` and the deepest trench `relief.trench`.
    /// The texels (and so [`WorldMap::content_hash`], the biomes, the roughness and the drainage)
    /// are those of the default relief: only the heights of the ground are stretched, linearly
    /// about sea level, and nothing that is horizontal is. Panics if the Planet is not bigger than
    /// the relief, or the relief is not at least a Voxel each way.
    pub fn with_relief(mut self, relief: Relief) -> WorldMap {
        self.falls = OnceLock::new();
        self.mist_falls = OnceLock::new();
        self.uid = next_uid();
        assert!(
            relief.peak > 0 && relief.trench > 0,
            "a relief needs a peak and a trench of at least a Voxel"
        );
        assert!(
            i64::from(self.radius) > i64::from(relief.peak) + i64::from(relief.trench),
            "a Planet of {} Voxels does not fit a relief of {} and {} Voxels",
            self.radius,
            relief.peak,
            relief.trench
        );
        self.relief = relief;
        self.stretch = (
            f64::from(relief.peak) / f64::from(PEAK),
            f64::from(relief.trench) / f64::from(TRENCH),
        );
        // A stretched map picks its own Spawn from the stretched ground (#242, #262): the Spawn
        // search reads heights, and the bench's relief hook changes them.
        install_spawn(self, machine::threads())
    }

    /// The preset of the relief's drama this map was built with (#383).
    pub fn drama(&self) -> Strength {
        self.drama
    }

    /// How far above and below sea level the ground of this map goes.
    pub fn relief(&self) -> Relief {
        self.relief
    }

    /// The factors [`WorldMap::with_relief`] stretched the ground with, over and under the sea.
    pub(crate) fn stretch(&self) -> (f64, f64) {
        self.stretch
    }

    /// The Spawn of this map (#262): where it is, its facing and view, its score and its fallback
    /// step. Kept in the map's cache file.
    pub fn spawn(&self) -> &Spawn {
        &self.spawn
    }

    /// The directions of the active volcanoes on this map (none until #299), for the Spawn's
    /// 30 km clearance rule.
    pub fn active_volcanoes(&self) -> &[[f64; 3]] {
        &[]
    }

    /// The seed the map was made from, which per-brick generation draws its own randomness from
    /// (it is not part of [`WorldMap::content_hash`]: the texels are).
    pub fn seed(&self) -> u64 {
        self.seed
    }

    /// Texels along one face's edge.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// The memory the map takes: its texels and what is derived from them (the wet and river
    /// bitmasks and the blocks).
    pub fn memory_bytes(&self) -> MapMemory {
        MapMemory {
            // A mapped map owns no Texel vector: its pages belong to the operating system's page
            // cache (and are counted in the process's resident set only while in use).
            texels: match &self.texels {
                MapTexels::Owned(texels) => {
                    (texels.capacity() * std::mem::size_of::<Texel>()) as u64
                }
                MapTexels::Mapped { .. } => 0,
            },
            cache: ((self.wet.capacity() + self.river.capacity()) * std::mem::size_of::<u64>()
                + self.blocks.get().map_or(0, blocks::Blocks::memory_bytes))
                as u64,
        }
    }

    /// Whether the texels are mapped from a cache file rather than held in a vector (#417).
    pub fn texels_are_mapped(&self) -> bool {
        self.texels.is_mapped()
    }

    /// The texel at `index` in the map's own order (face by face, row by row, `i` fastest).
    pub fn texel_at(&self, index: usize) -> Texel {
        self.texels.get(index)
    }

    /// Gives the mapped texels' pages back if more than `budget` bytes of them are resident (see
    /// [`MapTexels::trim_to`]); whether it did.
    pub fn trim_pages(&self, budget: u64) -> bool {
        self.texels.trim_to(budget)
    }

    /// Every texel in the map's order (for tools and tests).
    pub fn texels(&self) -> impl Iterator<Item = Texel> + '_ {
        self.texels.iter()
    }

    /// The owned vector of texels, for tests that edit a map before it is cached.
    #[cfg(test)]
    pub(crate) fn owned_texels_mut(&mut self) -> &mut Vec<Texel> {
        // What the blocks say of the texels, and what a thread keeps of them, is of the texels
        // before the edit.
        self.blocks = OnceLock::new();
        self.falls = OnceLock::new();
        self.mist_falls = OnceLock::new();
        self.uid = next_uid();
        match &mut self.texels {
            MapTexels::Owned(texels) => texels,
            MapTexels::Mapped { .. } => panic!("a mapped map's texels cannot be edited"),
        }
    }

    #[cfg(test)]
    pub(crate) fn texels_len(&self) -> usize {
        self.texels.len()
    }

    /// The Provinces this map was shaped under (#417).
    pub fn provinces(&self) -> &Provinces {
        &self.provinces
    }

    /// The Province kind at the unit direction `up`: the nearest site (#417).
    pub fn province_at(&self, up: [f64; 3]) -> crate::provinces::ProvinceKind {
        self.provinces.kind_at(up)
    }

    /// The blended Province values at the unit direction `up` (#417).
    pub fn province_sample(&self, up: [f64; 3]) -> ProvinceSample {
        self.provinces.sample(up)
    }

    /// The Province hardness at the unit direction `up`, 0 (soft) to 1 (hard) (#417).
    pub fn hardness_at(&self, up: [f64; 3]) -> f64 {
        self.provinces.sample(up).hardness
    }

    /// The coarse Climate grid baked with this map (#320, #321).
    pub fn climate_grid(&self) -> &ClimateGrid {
        &self.climate
    }

    /// The distance of sea level from the Planet's centre, in Voxels.
    pub fn radius(&self) -> i32 {
        self.radius
    }

    /// The texel `(i, j)` of `face`: 0 to 5 in the order +x, -x, +y, -y, +z, -z, with `i`
    /// and `j` below [`WorldMap::size`]. Panics if one is out of range.
    pub fn texel(&self, face: usize, i: u32, j: u32) -> Texel {
        assert!(face < 6 && i < self.size && j < self.size);
        self.texels.get(join(self.size, face, i, j))
    }

    /// The face and texel coordinates `(face, i, j)` containing the ray from the Planet's centre
    /// along `direction`, which need not be a unit vector but must not be zero. A direction on
    /// the edge between texels belongs to one of them.
    pub fn locate(&self, direction: [f64; 3]) -> (usize, u32, u32) {
        locate(self.size, direction)
    }

    /// The texel containing the ray from the Planet's centre along `direction`. Use it for the
    /// categorical layers (biome, allowances); [`WorldMap::elevation_at`] is smooth.
    pub fn sample(&self, direction: [f64; 3]) -> Texel {
        let (face, i, j) = self.locate(direction);
        self.texel(face, i, j)
    }

    /// The shared map warp (#417): one warp for every map lookup, see [`warp`].
    pub(crate) fn warp(&self) -> warp::Warp {
        warp::Warp::new(self.seed, self.radius)
    }

    /// The box of face `face` that holds the positions that the shared warp can move any point of
    /// the box `x` by `y` to, in texels of the face, for Voxels `size` wide (#417): see
    /// [`warp::Warp::warp_box`].
    pub(crate) fn warp_box_sized(
        &self,
        face: usize,
        x: (f64, f64),
        y: (f64, f64),
        size: f64,
    ) -> ((f64, f64), (f64, f64)) {
        self.warp().warp_box(self.size, face, x, y, size)
    }

    /// [`WorldMap::warp_box_sized`] for Voxels 1 wide.
    pub(crate) fn warp_box(
        &self,
        face: usize,
        x: (f64, f64),
        y: (f64, f64),
    ) -> ((f64, f64), (f64, f64)) {
        self.warp_box_sized(face, x, y, 1.0)
    }

    /// The unit direction that `direction` is moved to by the shared map warp for Voxels `size`
    /// wide (#417): the direction itself displaced by the warp's noise, in radians on the unit
    /// sphere. `cache` keeps the warp's lattice cells and per-brick lattice points; it only saves
    /// work.
    pub(crate) fn warped_direction(
        &self,
        direction: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> [f64; 3] {
        cache.warped_direction(&self.warp(), direction, size)
    }

    /// [`WorldMap::warped_direction`] where the caller already has the point's distance from the
    /// centre: the same direction, without the square root taken again.
    pub(crate) fn warped_direction_with_radius(
        &self,
        direction: [f64; 3],
        radius: f64,
        size: f64,
        cache: &mut WarpCache,
    ) -> [f64; 3] {
        cache.warped_direction_with_radius(&self.warp(), direction, radius, size)
    }

    /// [`WorldMap::warped_direction`] with a fresh cache, for a lookup of the finest level.
    ///
    /// The lattice cells of the octaves are kept per thread (for this map: a cache only saves
    /// work, and the cells are the same whatever the Voxels' size), because the lookups of a
    /// ridged corner vector are made a few lattice points from the last one, in the same cells.
    fn warped_direction_uncached(&self, direction: [f64; 3], size: f64) -> [f64; 3] {
        thread_local! {
            static KEPT: std::cell::RefCell<(u64, WarpCache)> =
                std::cell::RefCell::new((0, WarpCache::default()));
        }
        KEPT.with(|kept| {
            let mut kept = kept.borrow_mut();
            if kept.0 != self.uid {
                *kept = (self.uid, WarpCache::default());
            }
            self.warped_direction(direction, size, &mut kept.1)
        })
    }

    /// The elevation in Voxels of the ray from the Planet's centre along `direction`, bilinearly
    /// interpolated between the four nearest texel centres, so that terrain made from it has no
    /// plateaus at texel edges. It is continuous across face edges and corners: beyond a
    /// face's edge the texels of the adjacent face are used, and at a cube corner, where there
    /// is no fourth texel, the mean of the three around it. The map is read at the place the
    /// shared warp moves `direction` to (#417).
    pub fn elevation_at(&self, direction: [f64; 3]) -> f64 {
        self.fields_at(direction).elevation
    }

    /// The fields and the slope of the map at `direction` after the shared warp (#417), for
    /// Voxels `size` wide: the elevation and slope of the map near the warped place. Used by the
    /// ridged detail layer's corner vectors, which must be the same at every Voxel of a brick.
    pub(crate) fn grain_at_sized(&self, direction: [f64; 3], size: f64) -> Grain {
        let moved = self.warped_direction_uncached(direction, size);
        self.grain_at_unwarped(moved)
    }

    /// The elevation and the slope of the ground along `direction`: the elevation bilinear between
    /// the texel centres, as [`WorldMap::elevation_at`], and the slope as a vector along the ground
    /// that is the bilinear blend of the four texel centres' around the point, each made in its own
    /// texel's frame ([`WorldMap::texel_slope`]). So the direction of the slope is continuous
    /// across the texels' borders (a stored direction per texel, or the gradient of the bilinear
    /// elevation, jumps at them), and across the faces' edges, where a texel centre has the same
    /// slope from either face. Pure `+ - * /` and `sqrt`, so the same on every machine (#295).
    /// The map is read at the shared warp's place (#417).
    pub(crate) fn grain_at(&self, direction: [f64; 3]) -> Grain {
        self.grain_at_sized(direction, 1.0)
    }

    /// [`WorldMap::grain_at`] on the map at `direction` itself (no warp): the map's own square
    /// cells' gradient.
    pub(crate) fn grain_at_unwarped(&self, direction: [f64; 3]) -> Grain {
        let (face, x, y) = position(self.size, direction);
        let (x, y) = (x - 0.5, y - 0.5);
        let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
        let (fx, fy) = (x - f64::from(i), y - f64::from(j));
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let elevation = |di, dj| self.elevation_beyond(face, i + di, j + dj);
        let slope = |di, dj| self.slope_beyond(face, i + di, j + dj);
        let (s00, s10, s01, s11) = (slope(0, 0), slope(1, 0), slope(0, 1), slope(1, 1));
        Grain {
            elevation: lerp(
                lerp(elevation(0, 0), elevation(1, 0), fx),
                lerp(elevation(0, 1), elevation(1, 1), fx),
                fy,
            ),
            slope: std::array::from_fn(|k| {
                lerp(lerp(s00[k], s10[k], fx), lerp(s01[k], s11[k], fx), fy)
            }),
        }
    }

    /// The greatest steepness (the length of [`WorldMap::grain_at`]'s slope) that any point of the
    /// texel that contains `direction` can have: the steepest of the texel and its eight neighbours,
    /// since the slope at a point is a blend of the four texel centres nearest to it, which are
    /// among them, and a blend is no steeper than its steepest part. What an allowance of a kind
    /// that stands on steep ground is read from, so that it is a property of the texel (#302).
    /// Here `direction` is the map's own direction of a texel (formation allowances are stored
    /// per texel), so this is not warped.
    pub(crate) fn steepest_near(&self, direction: [f64; 3]) -> f64 {
        let (face, i, j) = self.locate(direction);
        let (i, j) = (i as i32, j as i32);
        (-1..=1)
            .flat_map(|dj| (-1..=1).map(move |di| (di, dj)))
            .map(|(di, dj)| self.steepness_beyond(face, i + di, j + dj))
            .fold(0.0, f64::max)
    }

    /// The steepness at texel `(i, j)` of `face`, where either may be one beyond the face's edge:
    /// one of the nine that [`WorldMap::steepest_near`] takes the greatest of.
    pub(crate) fn steepness_beyond(&self, face: usize, i: i32, j: i32) -> f64 {
        crate::distance(self.slope_beyond(face, i, j))
    }

    /// The slope of the ground at texel `(i, j)` of `face` as [`WorldMap::fields_beyond`] reads the
    /// texel, where either may be one beyond the face's edge: the texel across it, and at a cube
    /// corner the mean of the three around it.
    fn slope_beyond(&self, face: usize, i: i32, j: i32) -> [f64; 3] {
        let last = self.size as i32 - 1;
        let (inner_i, inner_j) = (i.clamp(0, last), j.clamp(0, last));
        let (ci, cj) = (inner_i as u32, inner_j as u32);
        let inner = self.texel_slope(face, ci, cj);
        let across = |side: usize| {
            let (f, a, b) = step(self.size, face, ci, cj, side);
            self.texel_slope(f, a, b)
        };
        match (i != inner_i, j != inner_j) {
            (false, false) => inner,
            (true, false) => across(usize::from(i > 0)),
            (false, true) => across(2 + usize::from(j > 0)),
            (true, true) => {
                let (a, b) = (across(usize::from(i > 0)), across(2 + usize::from(j > 0)));
                std::array::from_fn(|k| (inner[k] + a[k] + b[k]) / 3.0)
            }
        }
    }

    /// The slope of the ground at the centre of texel `(i, j)` of `face`, as a vector along the
    /// ground in Voxels of rise per Voxel: from the central differences of the elevation one texel
    /// either way along the face's axes (reaching across the face's edge to the texel there, which
    /// is the one the plane continued puts there), turned into a vector by the metric of the face's
    /// mapping at the centre (the tangents are central differences too). It is made in the texel's
    /// own face, so it is the same from every face that reads the texel.
    fn texel_slope(&self, face: usize, i: u32, j: u32) -> [f64; 3] {
        /// The slopes of the texels this thread read last (direct-mapped): the lookups of the
        /// ridged corners are made a few texels from each other, and each reads the slopes of the
        /// four texels around it. A cache only saves work.
        const KEPT: usize = 512;
        type Entry = Option<(u64, u8, u32, u32, [f64; 3])>;
        thread_local! {
            static SLOPES: std::cell::RefCell<Vec<Entry>> =
                std::cell::RefCell::new(vec![None; KEPT]);
        }
        let slot =
            (i.wrapping_mul(73_856_093) ^ j.wrapping_mul(19_349_663) ^ face as u32) as usize % KEPT;
        let uid = self.uid;
        SLOPES.with(|slopes| {
            let mut slopes = slopes.borrow_mut();
            if let Some((u, f, a, b, slope)) = slopes[slot]
                && u == uid
                && usize::from(f) == face
                && (a, b) == (i, j)
            {
                return slope;
            }
            let slope = self.texel_slope_made(face, i, j);
            slopes[slot] = Some((uid, face as u8, i, j, slope));
            slope
        })
    }

    /// [`WorldMap::texel_slope`] worked out.
    fn texel_slope_made(&self, face: usize, i: u32, j: u32) -> [f64; 3] {
        let (fi, fj) = (f64::from(i), f64::from(j));
        let at = |di: i32, dj: i32| self.elevation_beyond(face, i as i32 + di, j as i32 + dj);
        let (dx, dy) = ((at(1, 0) - at(-1, 0)) * 0.5, (at(0, 1) - at(0, -1)) * 0.5);
        // The tangent vectors of the face's mapping at the centre, per texel along each axis, in
        // Voxels at sea level.
        let radius = f64::from(self.radius);
        let tangent = |a: [f64; 3], b: [f64; 3]| {
            std::array::from_fn::<f64, 3, _>(|k| (a[k] - b[k]) * 0.5 * radius)
        };
        let ex = tangent(
            node(self.size, face, fi + 1.0, fj),
            node(self.size, face, fi - 1.0, fj),
        );
        let ey = tangent(
            node(self.size, face, fi, fj + 1.0),
            node(self.size, face, fi, fj - 1.0),
        );
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let (a11, a12, a22) = (dot(ex, ex), dot(ex, ey), dot(ey, ey));
        let det = a11 * a22 - a12 * a12;
        if det.abs() < 1e-12 {
            return [0.0; 3];
        }
        // The vector in the span of `ex` and `ey` whose dot with each is the elevation's change
        // along it.
        let (u, w) = ((dx * a22 - dy * a12) / det, (dy * a11 - dx * a12) / det);
        std::array::from_fn(|k| u * ex[k] + w * ey[k])
    }

    /// The elevation of texel `(i, j)` of `face`, where either may be one beyond the face's edge.
    fn elevation_beyond(&self, face: usize, i: i32, j: i32) -> f64 {
        self.fields_beyond(face, i, j)[0]
    }

    /// The elevation (in Voxels), roughness and drainage of texel `(i, j)` of `face`, where
    /// either may be one beyond the face's edge: across it, or at a cube corner the mean of the
    /// three around it.
    pub(crate) fn fields_beyond(&self, face: usize, i: i32, j: i32) -> [f64; 3] {
        let last = self.size as i32 - 1;
        let (inner_i, inner_j) = (i.clamp(0, last), j.clamp(0, last));
        let read = |(face, i, j): (usize, u32, u32)| {
            let texel = self.texel(face, i, j);
            self.sampled(texel.elevation, texel.rough, texel.drainage)
        };
        let (ci, cj) = (inner_i as u32, inner_j as u32);
        let inner = read((face, ci, cj));
        let across_i = || read(step(self.size, face, ci, cj, usize::from(i > 0)));
        let across_j = || read(step(self.size, face, ci, cj, 2 + usize::from(j > 0)));
        match (i != inner_i, j != inner_j) {
            (false, false) => inner,
            (true, false) => across_i(),
            (false, true) => across_j(),
            (true, true) => {
                let (a, b) = (across_i(), across_j());
                std::array::from_fn(|k| (inner[k] + a[k] + b[k]) / 3.0)
            }
        }
    }

    /// A texel's fields as they are sampled: the elevation in Voxels, stretched by the Relief,
    /// and the roughness and drainage in `[0, 1]`. Each keeps the order of its own integers (the
    /// stretches are not negative), which is what lets [`blocks`] keep the integers' extremes.
    fn sampled(&self, elevation: i16, rough: u8, drainage: u8) -> [f64; 3] {
        let elevation = f64::from(elevation) * VOXELS_PER_UNIT;
        [
            elevation
                * if elevation >= 0.0 {
                    self.stretch.0
                } else {
                    self.stretch.1
                },
            f64::from(rough) / 255.0,
            f64::from(drainage) / 255.0,
        ]
    }

    /// The routes of the rivers on tall falls (#370), made by the first caller.
    pub(crate) fn falls(&self) -> &crate::rivers::FallRoutes {
        self.falls
            .get_or_init(|| crate::rivers::FallRoutes::build(self, machine::threads()))
    }

    /// The feet of the Planet's falls, for their spray (#370, #371), made by the first
    /// caller: call it where the Planet loads, not on the frame thread.
    pub fn mist_falls(&self) -> &[brick_store::FallFoot] {
        self.mist_falls
            .get_or_init(|| crate::rivers::mist_falls(self, machine::threads()))
    }

    /// The river bits (see [`WorldMap::is_river`]), 64 texels a word in the order of [`join`].
    pub(crate) fn river_bits(&self) -> &[u64] {
        &self.river
    }

    /// The number of texel `(face, i, j)` in the map's order, and the texel of a number.
    pub(crate) fn index_of(&self, face: usize, i: u32, j: u32) -> u32 {
        join(self.size, face, i, j) as u32
    }

    pub(crate) fn texel_of(&self, index: u32) -> (usize, u32, u32) {
        split(self.size, index as usize)
    }

    fn blocks(&self) -> &blocks::Blocks {
        self.blocks.get_or_init(|| {
            let threads = machine::threads();
            let mut blocks = blocks::Blocks::build(self.size, &|i| Some(self.texel_at(i)), threads)
                .expect("every texel of a map is one");
            blocks.mark_rivers(&self.river, &|i| self.texel_at(i), threads);
            blocks
        })
    }

    /// The least and greatest of [`WorldMap::fields_beyond`] over the texels `i0..=i1` by
    /// `j0..=j1` of `face`, which may reach beyond its edges: the part on the face from the
    /// [`blocks`], and what is beyond an edge once for each value it has.
    fn fields_extremes(
        &self,
        face: usize,
        (i0, i1): (i32, i32),
        (j0, j1): (i32, i32),
    ) -> ([f64; 3], [f64; 3]) {
        let n = self.size as i32;
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        let mut take = |e: [f64; 3]| {
            for k in 0..3 {
                low[k] = low[k].min(e[k]);
                high[k] = high[k].max(e[k]);
            }
        };
        let on_face = |a: i32, b: i32| {
            let (a, b) = (a.max(0), b.min(n - 1));
            (a <= b).then_some((a as u32, b as u32))
        };
        let (inner_i, inner_j) = (on_face(i0, i1), on_face(j0, j1));
        if let (Some(i), Some(j)) = (inner_i, inner_j) {
            let out = self
                .blocks()
                .range(face, i, j, |i, j| self.texel(face, i, j));
            for k in 0..2 {
                take(self.sampled(out.elevation[k], out.rough[k], out.drainage[k]));
            }
        }
        // Beyond one edge a texel is the one a single step across it, however far beyond, and
        // beyond two it is the corner's: one place beyond each side gives them all.
        let beyond_i = [(i0 < 0, -1), (i1 >= n, n)];
        let beyond_j = [(j0 < 0, -1), (j1 >= n, n)];
        for (beyond, i) in beyond_i {
            if let (true, Some((a, b))) = (beyond, inner_j) {
                for j in a..=b {
                    take(self.fields_beyond(face, i, j as i32));
                }
            }
        }
        for (beyond, j) in beyond_j {
            if let (true, Some((a, b))) = (beyond, inner_i) {
                for i in a..=b {
                    take(self.fields_beyond(face, i as i32, j));
                }
            }
        }
        for (beyond_i, i) in beyond_i {
            for (beyond_j, j) in beyond_j {
                if beyond_i && beyond_j {
                    take(self.fields_beyond(face, i, j));
                }
            }
        }
        (low, high)
    }

    /// [`WorldMap::fields_extremes`] texel by texel: what the blocks are held to.
    #[cfg(test)]
    fn fields_extremes_walked(
        &self,
        face: usize,
        (i0, i1): (i32, i32),
        (j0, j1): (i32, i32),
    ) -> ([f64; 3], [f64; 3]) {
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for j in j0..=j1 {
            for i in i0..=i1 {
                let e = self.fields_beyond(face, i, j);
                for k in 0..3 {
                    low[k] = low[k].min(e[k]);
                    high[k] = high[k].max(e[k]);
                }
            }
        }
        (low, high)
    }

    /// Calls `f` with each texel `(i, j)` of `face` among `i` by `j` (both ends included, on the
    /// face) that may be a lake's (if `lakes`) or start a river's edge whose drainage, or whose
    /// receiver's, is at least `wide` (`None`: none is wide enough): every such texel, and some
    /// others, which the caller checks as it would every texel.
    pub(crate) fn water_texels(
        &self,
        face: usize,
        i: (u32, u32),
        j: (u32, u32),
        lakes: bool,
        wide: Option<u8>,
        f: &mut impl FnMut(u32, u32),
    ) {
        self.blocks()
            .visit(face, i, j, &mut |block, is, js, _, leaf| {
                let lake = lakes && block.has_lake();
                let river = block.has_river() && wide.is_some_and(|d| block.reach >= d);
                if leaf && (lake || river) {
                    for j in js.0..=js.1 {
                        if lake {
                            for i in is.0..=is.1 {
                                f(i, j);
                            }
                            continue;
                        }
                        // The row's river bits, a block's row at most: in two words or one.
                        let at = join(self.size, face, is.0, j);
                        let count = is.1 - is.0 + 1;
                        let mut bits = self.river[at / 64] >> (at % 64);
                        if at % 64 + count as usize > 64 {
                            bits |= self.river[at / 64 + 1] << (64 - at % 64);
                        }
                        bits &= u64::MAX >> (64 - count);
                        while bits != 0 {
                            f(is.0 + bits.trailing_zeros(), j);
                            bits &= bits - 1;
                        }
                    }
                }
                lake || river
            });
    }

    /// The fields at the ray from the Planet's centre along `direction`, at the finest detail:
    /// [`WorldMap::fields_at_sized`] with Voxels 1 wide and a fresh warp cache.
    pub fn fields_at(&self, direction: [f64; 3]) -> Fields {
        self.fields_at_sized(direction, 1.0, &mut WarpCache::default())
    }

    /// The fields at the ray from the Planet's centre along `direction` after the shared map warp
    /// (#417), for Voxels `size` wide: the elevation of [`WorldMap::elevation_at`], and the
    /// roughness and drainage, interpolated the same way at the warped place.
    pub(crate) fn fields_at_sized(
        &self,
        direction: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> Fields {
        let moved = self.warped_direction(direction, size, cache);
        self.fields_at_map(moved)
    }

    /// The fields at `direction` on the map itself, bilinear between texel centres with no warp.
    /// For the map's own build and for tests of channels in the map's coordinates.
    pub(crate) fn fields_at_map(&self, direction: [f64; 3]) -> Fields {
        let (face, x, y) = position(self.size, direction);
        let (x, y) = (x - 0.5, y - 0.5);
        let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
        let (fx, fy) = (x - f64::from(i), y - f64::from(j));
        let at = |di, dj| self.fields_beyond(face, i + di, j + dj);
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let (a00, a10, a01, a11) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        let [elevation, rough, drainage] =
            std::array::from_fn(|k| lerp(lerp(a00[k], a10[k], fx), lerp(a01[k], a11[k], fx), fy));
        Fields {
            elevation,
            rough,
            drainage,
            ice: self.ice_in_cell(face, i, j, fx, fy),
        }
    }

    /// [`Fields::ice`] at `(fx, fy)` in the cell `(i, j)` of `face`.
    #[inline]
    fn ice_in_cell(&self, face: usize, i: i32, j: i32, fx: f64, fy: f64) -> f64 {
        self.glaciers
            .sample(face, i, j, fx, fy)
            .map_or(f64::NEG_INFINITY, |units| self.ice_height(units))
    }

    /// A height of ice in the map's units as Voxels over the sea, stretched with the Relief.
    fn ice_height(&self, units: f64) -> f64 {
        let voxels = units * VOXELS_PER_UNIT;
        voxels
            * if voxels >= 0.0 {
                self.stretch.0
            } else {
                self.stretch.1
            }
    }

    /// The Glaciers' surface (#418) at the Voxel sampled at `point`: the place of the map where
    /// its ice's height is read.
    pub(crate) fn glacier_surface(
        &self,
        point: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> glacier::Surface<'_> {
        let moved = self.warped_direction(point, size, cache);
        self.glaciers.surface(moved)
    }

    /// The snow line at `surface`, in Voxels over the sea.
    pub(crate) fn snow_line(&self, surface: &glacier::Surface<'_>) -> Option<f64> {
        surface.firn().map(|units| self.ice_height(units))
    }

    /// The Glaciers' ice.
    pub fn glaciers(&self) -> &Glaciers {
        &self.glaciers
    }

    /// A texel's nominal width in Voxels: a quarter of a great circle over a face's texels, as the
    /// build's `slope` takes it, the run of a [`Blend::slope`].
    pub(crate) fn chord(&self) -> f64 {
        f64::from(self.radius) * std::f64::consts::FRAC_PI_2 / f64::from(self.size)
    }

    /// The fields, Biome and temperature byte of texel `(i, j)` of `face`, where either may be one
    /// beyond the face's edge: across it, and at a cube corner the fields' mean of the three
    /// around it (as [`WorldMap::fields_beyond`]) and the Biome and temperature of the texel
    /// that is inside.
    fn corner_beyond(&self, face: usize, i: i32, j: i32) -> Corner {
        let texel = self.texel_beyond(face, i, j);
        (
            self.fields_beyond(face, i, j),
            texel.biome,
            texel.temperature,
            self.texel_steepness(face, i, j),
        )
    }

    /// The texel that `(i, j)` of `face` stands for, where either may be one beyond the face's edge:
    /// across it, and at a cube corner the texel that is inside.
    fn texel_beyond(&self, face: usize, i: i32, j: i32) -> Texel {
        let last = self.size as i32 - 1;
        let (inner_i, inner_j) = (i.clamp(0, last), j.clamp(0, last));
        let (ci, cj) = (inner_i as u32, inner_j as u32);
        let at = match (i != inner_i, j != inner_j) {
            (false, false) | (true, true) => (face, ci, cj),
            (true, false) => step(self.size, face, ci, cj, usize::from(i > 0)),
            (false, true) => step(self.size, face, ci, cj, 2 + usize::from(j > 0)),
        };
        self.texel(at.0, at.1, at.2)
    }

    /// The Biome of the texel that `(i, j)` of `face` stands for, where either may be one beyond
    /// the face's edge: across it, and at a cube corner the texel that is inside. Reads only the
    /// Biome byte where the texel is inside the face (the hot path of the border lookup).
    fn biome_beyond(&self, face: usize, i: i32, j: i32) -> BiomeId {
        let last = self.size as i32 - 1;
        if (0..=last).contains(&i) && (0..=last).contains(&j) {
            return self.texel(face, i as u32, j as u32).biome;
        }
        self.texel_beyond(face, i, j).biome
    }

    /// The slope at the centre of texel `(i, j)` of `face` (either may be one beyond its edge): the
    /// central differences of the elevation along the face's axes over a texel's nominal width,
    /// rise over run. The corners of a [`Blend`] carry it, so the slope that rules read is
    /// continuous across a texel's border (#383).
    fn texel_steepness(&self, face: usize, i: i32, j: i32) -> f64 {
        let last = self.size as i32 - 1;
        let inside = (1..last).contains(&i) && (1..last).contains(&j);
        // Well inside the face the four neighbours are read straight: the elevation as
        // `fields_beyond` has it, without its roughness and drainage.
        let at = |di: i32, dj: i32| {
            if inside {
                let elevation = self
                    .texel(face, (i + di) as u32, (j + dj) as u32)
                    .elevation_voxels();
                elevation
                    * if elevation >= 0.0 {
                        self.stretch.0
                    } else {
                        self.stretch.1
                    }
            } else {
                self.fields_beyond(face, i + di, j + dj)[0]
            }
        };
        let (dx, dy) = ((at(1, 0) - at(-1, 0)) * 0.5, (at(0, 1) - at(0, -1)) * 0.5);
        (dx * dx + dy * dy).sqrt() / self.chord()
    }

    /// What the ground of the ray from the Planet's centre along `direction` is made of, and the
    /// fields there: [`WorldMap::fields_at`] and [`Blend`] with one lookup of the position. The
    /// map is read at the shared warp's place for Voxels 1 wide.
    pub fn fields_and_blend_at(&self, direction: [f64; 3]) -> (Fields, Blend) {
        self.fields_and_blend_sized(direction, 1.0, &mut WarpCache::default())
    }

    /// [`WorldMap::fields_and_blend_at`] for Voxels `size` wide (#417): the map's fields, Biome,
    /// temperature and slope are all read at the place the shared warp moves `direction` to, for
    /// the warp's octaves that are as wide as four of those Voxels. `cache` keeps the warp's
    /// lattice cells and per-brick lattice points; it only saves work.
    pub fn fields_and_blend_sized(
        &self,
        direction: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> (Fields, Blend) {
        let moved = self.warped_direction(direction, size, cache);
        self.fields_and_blend_on_map(moved)
    }

    /// The fields and blend at `direction` on the map itself, with no warp: for tests of the
    /// bilinear weights between the texels' own centres. The column's Biome is weighed at the
    /// shared warp's place, [`WorldMap::fields_and_blend_sized`], which has the same weights
    /// between its own four texels.
    #[cfg(test)]
    pub(crate) fn fields_and_blend_map(&self, direction: [f64; 3]) -> (Fields, Blend) {
        self.fields_and_blend_on_map(direction)
    }

    pub(crate) fn fields_and_blend_on_map(&self, direction: [f64; 3]) -> (Fields, Blend) {
        let (face, x, y) = position(self.size, direction);
        let (x, y) = (x - 0.5, y - 0.5);
        let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
        let (fx, fy) = (x - f64::from(i), y - f64::from(j));
        let (mut fields, blend) = Self::blended(self.cell_corners(face, i, j), fx, fy);
        fields.ice = self.ice_in_cell(face, i, j, fx, fy);
        (fields, blend)
    }

    /// The four corners of the cell `(i, j)` of `face`: at `(i, j)`, `(i + 1, j)`, `(i, j + 1)`
    /// and `(i + 1, j + 1)`. A thread keeps the cells it read last, because the points of a brick
    /// are in a few cells and a corner's slope alone reads four texels. It only saves work.
    fn cell_corners(&self, face: usize, i: i32, j: i32) -> [Corner; 4] {
        /// A power of 2: the cells of a square 16 a side each have their own slot, 45 KiB a
        /// thread.
        const KEPT: usize = 256;
        type Entry = Option<(u64, usize, i32, i32, [Corner; 4])>;
        thread_local! {
            static CELLS: std::cell::RefCell<Vec<Entry>> =
                std::cell::RefCell::new(vec![None; KEPT]);
        }
        let slot = ((i as usize & 15) | (j as usize & 15) << 4) ^ (face << 2);
        let uid = self.uid;
        CELLS.with(|cells| {
            let mut cells = cells.borrow_mut();
            if let Some((u, f, a, b, corners)) = &cells[slot]
                && (*u, *f, *a, *b) == (uid, face, i, j)
            {
                return *corners;
            }
            let corners = self.cell_corners_made(face, i, j);
            cells[slot] = Some((uid, face, i, j, corners));
            corners
        })
    }

    /// [`WorldMap::cell_corners`] read from the texels.
    fn cell_corners_made(&self, face: usize, i: i32, j: i32) -> [Corner; 4] {
        let at = |di, dj| self.corner_beyond(face, i + di, j + dj);
        [at(0, 0), at(1, 0), at(0, 1), at(1, 1)]
    }

    /// The fields and blend at `(fx, fy)` in the cell of the corners `corners`.
    fn blended(corners: [Corner; 4], fx: f64, fy: f64) -> (Fields, Blend) {
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let [a00, a10, a01, a11] = corners.map(|c| c.0);
        let [elevation, rough, drainage] =
            std::array::from_fn(|k| lerp(lerp(a00[k], a10[k], fx), lerp(a01[k], a11[k], fx), fy));
        (
            Fields {
                elevation,
                rough,
                drainage,
                ice: f64::NEG_INFINITY,
            },
            Blend::new(corners, fx, fy),
        )
    }

    /// The Biomes' own warp (#362): see [`fray`].
    fn fray(&self) -> fray::Fray {
        fray::Fray::new(self.seed, self.radius, self.band)
    }

    /// The blend at the place that the Biomes' own warp moves `point` to, on top of the shared
    /// warp (#362), for Voxels `size` wide: its Biomes and weights are what a column's Biome is
    /// picked from (`planet::surface`). The ground's height, slope and temperature are not read
    /// here but at the shared warp's place, [`WorldMap::fields_and_blend_sized`].
    pub(crate) fn frayed_blend(&self, point: [f64; 3], size: f64, cache: &mut WarpCache) -> Blend {
        let moved = self.warped_direction(point, size, cache);
        let fray = self.fray().displacement(point, size, &mut cache.fray);
        self.fields_and_blend_on_map(std::array::from_fn(|a| moved[a] + fray[a]))
            .1
    }

    /// The face and texel coordinates that `direction` is over after the shared map warp (#417):
    /// the categorical layers that follow the Relief and the Biome (a Formation's allowance, the
    /// crystals, the Plants) read this, not the unwarped [`WorldMap::locate`].
    pub fn warped_locate(&self, direction: [f64; 3]) -> (usize, u32, u32) {
        let moved = self.warped_direction_uncached(direction, 1.0);
        self.locate(moved)
    }

    /// The texel that `direction` is in after the shared map warp (#417).
    pub fn warped_texel(&self, direction: [f64; 3]) -> Texel {
        let (face, i, j) = self.warped_locate(direction);
        self.texel(face, i, j)
    }

    /// What can be at any point in the hull of `directions` ([`GroundSet`]), at the finest level:
    /// [`WorldMap::ground_over_sized`] with Voxels 1 wide.
    pub fn ground_over(&self, directions: &[[f64; 3]]) -> Option<GroundSet> {
        self.ground_over_sized(directions, 1.0)
    }

    /// [`WorldMap::ground_over`] for Voxels `size` Voxels wide (#417): the Biomes of the texels
    /// that the points' warped places (the shared warp, and the Biomes' own on top of it) can be
    /// between, bounded by the warps' ranges over the box; its temperature and slope are those of
    /// the shared warp's places.
    pub fn ground_over_sized(&self, directions: &[[f64; 3]], size: f64) -> Option<GroundSet> {
        let (own, frayed) = self.ground_parts_over(directions, size, true)?;
        let set = GroundSet::with_frayed(own, frayed.as_ref())?;
        // Below the top of the ground a column keeps its own place's Biome.
        set.and(&own)
    }

    /// The two sets that [`WorldMap::ground_over_sized`] is made of, for a caller that narrows
    /// each by its own cell ([`GroundSet::cell`]): what the points weigh at their own places, and
    /// at the places the Biomes' own warp moves them to (`None` where that cannot matter, or if
    /// `moved` is not asked for).
    pub(crate) fn ground_parts_over(
        &self,
        directions: &[[f64; 3]],
        size: f64,
        moved: bool,
    ) -> Option<(GroundSet, Option<GroundSet>)> {
        let (unit_low, unit_high) = warp::direction_box(directions)?;
        let warp = self.warp();
        // The texels it finds are a window of the map's, not a bound to the Voxel: a bound that is
        // a Voxel or two wide of the tightest takes in a neighbour only where a Voxel is at an edge.
        let (warped_low, warped_high) = warp.warped_box_quick(unit_low, unit_high, size);
        let FaceBox { face, x, y } = self.hull_of_box((warped_low, warped_high))?;
        let mut set = self.set_over(face, x, y, true)?;
        // A window of texels round everything the warp can move the box to is of one Biome: the
        // ground is that Biome's wherever the points are warped to.
        if self.one_biome_in(face, x, y) {
            set.cell = None;
        }
        // A column of the sea floor or of a valley keeps its own place's Biome.
        if !moved || set.biomes().iter().all(|&id| keeps_own_place(id)) {
            return Some((set, None));
        }
        let (least, most) = self.fray().range(unit_low, unit_high, size);
        let FaceBox { face, x, y } = self.hull_of_box((
            std::array::from_fn(|a| warped_low[a] + least[a]),
            std::array::from_fn(|a| warped_high[a] + most[a]),
        ))?;
        let mut frayed = self.set_over(face, x, y, false)?;
        if self.one_biome_in(face, x, y) {
            frayed.cell = None;
        }
        Some((set, Some(frayed)))
    }

    /// The face and the box in it, in cells' coordinates (a texel's centre is a whole number), that
    /// the box of points `(low, high)` of the unit sphere's coordinates is over: `None` if the box's
    /// corners are not all on one face. A projection from the centre onto a face's plane takes
    /// a box to the box of its corners' images.
    fn hull_of_box(&self, (low, high): ([f64; 3], [f64; 3])) -> Option<FaceBox> {
        let mut places = (0..8usize).map(|k| {
            let corner = std::array::from_fn(|a| if k >> a & 1 == 0 { low[a] } else { high[a] });
            position(self.size, corner)
        });
        let (face, x, y) = places.next()?;
        let (mut xs, mut ys) = ((x - 0.5, x - 0.5), (y - 0.5, y - 0.5));
        for (f, x, y) in places {
            if f != face {
                return None;
            }
            xs = (xs.0.min(x - 0.5), xs.1.max(x - 0.5));
            ys = (ys.0.min(y - 0.5), ys.1.max(y - 0.5));
        }
        Some(FaceBox { face, x: xs, y: ys })
    }

    /// Whether the texels that the cells over the box `x` by `y` read are all of one Biome. A box
    /// over more than sixteen texels along a side is not looked at: it is said not to be.
    fn one_biome_in(&self, face: usize, x: (f64, f64), y: (f64, f64)) -> bool {
        let (i0, i1) = (x.0.floor() as i32, x.1.floor() as i32 + 1);
        let (j0, j1) = (y.0.floor() as i32, y.1.floor() as i32 + 1);
        if i1 - i0 >= 16 || j1 - j0 >= 16 {
            return false;
        }
        let first = self.biome_beyond(face, i0, j0);
        (j0..=j1).all(|j| (i0..=i1).all(|i| self.biome_beyond(face, i, j) == first))
    }

    /// What can be at any point of the box `x` by `y` of `face`, in cells' coordinates: the
    /// Biomes of the texels it is between. With `ground`, the coldest and the steepest of them too
    /// (else they are not looked up: 0 and infinity). `None` if the box is more than three cells
    /// across.
    fn set_over(
        &self,
        face: usize,
        (x0, x1): (f64, f64),
        (y0, y1): (f64, f64),
        ground: bool,
    ) -> Option<GroundSet> {
        let (i0, i1, j0, j1) = (
            x0.floor() as i32,
            x1.floor() as i32,
            y0.floor() as i32,
            y1.floor() as i32,
        );
        // The cells from `i0` to `i1` read the texels from `i0` to `i1 + 1`.
        if i1 + 1 - i0 > 3 || j1 + 1 - j0 > 3 {
            return None;
        }
        let mut set = GroundSet {
            ids: [BiomeId(0); 16],
            len: 0,
            coldest: f64::INFINITY,
            steepest: 0.0,
            cell: None,
        };
        // The Biome, temperature byte and slope of a texel; the slope costs more than the others,
        // so it is only looked up for the points' own set.
        let corner = |i, j| -> Corner {
            if ground {
                self.corner_beyond(face, i, j)
            } else {
                let texel = self.texel_beyond(face, i, j);
                ([0.0; 3], texel.biome, texel.temperature, 0.0)
            }
        };
        for j in j0..=j1 {
            for i in i0..=i1 {
                let [c00, c10, c01, c11] =
                    [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| corner(i + di, j + dj));
                // Where the box is in the cell, and so the greatest weight each texel has in it:
                // the bilinear weight at the point of the box nearest the texel.
                let (fx0, fx1) = (
                    (x0 - f64::from(i)).clamp(0.0, 1.0),
                    (x1 - f64::from(i)).clamp(0.0, 1.0),
                );
                let (fy0, fy1) = (
                    (y0 - f64::from(j)).clamp(0.0, 1.0),
                    (y1 - f64::from(j)).clamp(0.0, 1.0),
                );
                let nearest = [
                    (fx0, fy0),
                    (1.0 - fx1, fy0),
                    (fx0, 1.0 - fy1),
                    (1.0 - fx1, 1.0 - fy1),
                ];
                for (c, (ax, ay)) in [c00, c10, c01, c11].into_iter().zip(nearest) {
                    // A slack for the sums of the weights that the points of the box are
                    // read with.
                    if (1.0 - ax) * (1.0 - ay) > BLEND_FLOOR - 1e-6 && !set.biomes().contains(&c.1)
                    {
                        set.ids[set.len] = c.1;
                        set.len += 1;
                    }
                    set.coldest = set.coldest.min(biomes::temperature_celsius(c.2));
                }
                // The blended slope is at most the greatest of the four corners'.
                set.steepest = set.steepest.max(c00.3.max(c10.3).max(c01.3).max(c11.3));
            }
        }
        // In one cell and small in it, the weights of its Biomes are bounded by those at the
        // corners of the box (a bilinear weight is least and greatest at a corner).
        if i0 == i1 && j0 == j1 && x1 - x0 <= CellBox::MAX_EXTENT && y1 - y0 <= CellBox::MAX_EXTENT
        {
            let [c00, c10, c01, c11] =
                [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| corner(i0 + di, j0 + dj));
            let (fx0, fx1) = (x0 - f64::from(i0), x1 - f64::from(i0));
            let (fy0, fy1) = (y0 - f64::from(j0), y1 - f64::from(j0));
            let at =
                [(fx0, fy0), (fx1, fy0), (fx0, fy1), (fx1, fy1)].map(|(x, y)| kept_weights(x, y));
            let biomes = [c00.1, c10.1, c01.1, c11.1];
            let order = by_biome(biomes);
            let at = at.map(|w| order.map(|k| w[k]));
            set.cell = Some(CellBox {
                biomes: order.map(|k| biomes[k]),
                kept_least: std::array::from_fn(|k| {
                    at.iter().map(|w| w[k]).fold(f64::INFINITY, f64::min)
                }),
                kept_most: std::array::from_fn(|k| {
                    at.iter().map(|w| w[k]).fold(f64::NEG_INFINITY, f64::max)
                }),
            });
        }
        Some(set)
    }

    /// The texel one step from `(face, i, j)`: `side` 0 and 1 are `i - 1` and `i + 1`, 2 and 3 are
    /// `j - 1` and `j + 1`, across a face's edge onto the adjacent face. For tools that walk the map
    /// (the debug images and the statistics of `examples/world_map.rs`).
    pub fn neighbour(&self, face: usize, i: u32, j: u32, side: usize) -> (usize, u32, u32) {
        assert!(face < 6 && i < self.size && j < self.size && side < 4);
        step(self.size, face, i, j, side)
    }

    /// The neighbour of `(face, i, j)` in `slot` 0 to 7, as [`Texel::receiver`] says: 0 to 3 are
    /// [`WorldMap::neighbour`]'s sides, 4 to 7 the diagonals `(-1, -1)`, `(+1, -1)`, `(-1, +1)`
    /// and `(+1, +1)`. `None` where the texel has no such neighbour (a diagonal of a texel on the
    /// outermost ring of its face: the routing runs on four neighbours there).
    pub fn neighbour8(
        &self,
        face: usize,
        i: u32,
        j: u32,
        slot: usize,
    ) -> Option<(usize, u32, u32)> {
        assert!(face < 6 && i < self.size && j < self.size && slot < 8);
        let n = grid::Grid::new(self.size).neighbours(join(self.size, face, i, j))[slot];
        (n != grid::NONE).then(|| {
            let (f, a, b) = split(self.size, n as usize);
            (f, a, b)
        })
    }

    /// Whether `is` holds for one of the eight texels round `(face, i, j)`
    /// ([`WorldMap::neighbour8`], the eight found once).
    pub(crate) fn any_neighbour(
        &self,
        face: usize,
        i: u32,
        j: u32,
        is: impl Fn(&Texel) -> bool,
    ) -> bool {
        assert!(face < 6 && i < self.size && j < self.size);
        (grid::Grid::new(self.size).neighbours(join(self.size, face, i, j)))
            .into_iter()
            .any(|n| n != grid::NONE && is(&self.texels.get(n as usize)))
    }

    /// The share of the Planet's area that texel `(i, j)` of any face covers, in `[0, 1]`: the
    /// texels' areas differ by up to a factor of two, and the map's totals are weighted by them.
    pub fn texel_area(&self, i: u32, j: u32) -> f64 {
        assert!(i < self.size && j < self.size);
        let slope = |t: f64| (2.0 + 2.0 * t.abs()) / 3.0;
        let (ti, tj) = (coordinate(self.size, i), coordinate(self.size, j));
        let (a, b) = (warp(ti), warp(tj));
        let r = 1.0 + a * a + b * b;
        slope(ti) * slope(tj) / (r * r.sqrt())
    }

    /// The mean area of a texel of this map, in square kilometres: the sphere's area over six
    /// faces of `size` texels a side. Drainage counts texels, so this is what turns a drainage
    /// area into km² at any radius or map size (#397).
    pub fn texel_area_km2(&self) -> f64 {
        crate::rivers::mean_texel_area_km2(self.radius, self.size)
    }

    /// The drainage code at or above which a texel's catchment starts a river
    /// ([`crate::rivers::THRESHOLD_KM2`]), in this map's texels (#397).
    pub fn river_threshold(&self) -> u8 {
        crate::rivers::threshold_for(self.radius, self.size)
    }

    /// The width in metres of the river at a texel of drainage code `drainage` on this map (#397):
    /// the physical catchment's square root times [`crate::rivers::WIDTH_PER_SQRT_KM2`], at least a
    /// starting river's width.
    pub fn river_width_metres(&self, drainage: u8) -> f64 {
        crate::rivers::width(drainage.max(self.river_threshold()), self.texel_area_km2())
    }

    /// The plate of every texel (face by face, row by row) and whether it is continental, as the
    /// landform model finds them for `seed` on a Planet of `radius` Voxels: for the debug images
    /// (#290).
    pub fn plate_ids(seed: u64, size: u32, radius: i32) -> Vec<(u8, bool)> {
        landform::plate_ids(seed, size, radius, machine::threads())
    }

    /// The unit vector from the Planet's centre through the middle of texel `(i, j)` of `face`.
    /// Panics if one is out of range.
    pub fn texel_direction(&self, face: usize, i: u32, j: u32) -> [f64; 3] {
        assert!(face < 6 && i < self.size && j < self.size);
        centre(self.size, face, i, j)
    }

    /// Bounds `(lowest, highest)` on [`WorldMap::elevation_at`] over every direction in the hull
    /// of `directions`, as rays from the Planet's centre, which must not be empty.
    ///
    /// A face's cube coordinates map straight to its texels, so the hull is within the box of
    /// them that the directions are in. Elevation is interpolated between texel centres: if the
    /// box is in one cell, between four, the interpolation is bilinear there and so the extremes
    /// are at the box's corners, and the bounds are tight. If it is not, they are the extremes
    /// of all the texels the cells use. Directions on different faces give the whole map's
    /// bounds, since the hull is then not known to be on one face. Cheap, if they are near each
    /// other.
    pub fn elevation_range(&self, directions: &[[f64; 3]]) -> (f64, f64) {
        self.field_range(directions).elevation
    }

    /// [`WorldMap::elevation_range`] for all of the [`Fields`] at once: each is interpolated the
    /// same way, so each has its extremes where the elevation does. At the finest level; for a
    /// brick sampled coarsely see [`WorldMap::field_range_sized`].
    pub fn field_range(&self, directions: &[[f64; 3]]) -> FieldRange {
        self.field_range_sized(directions, 1.0)
    }

    /// [`WorldMap::field_range`] for Voxels `size` wide (#417): the fields over the places the
    /// shared map warp moves the hull of `directions` to, bounded with the warp's range over the
    /// box.
    pub(crate) fn field_range_sized(&self, directions: &[[f64; 3]], size: f64) -> FieldRange {
        self.field_range_with(directions, size, true)
    }

    /// The least that [`Fields::ice`] can be over the box of `directions` for Voxels `size` wide:
    /// `None` where some of it may have no ice, or where the box is over more than a few texels.
    pub(crate) fn ice_floor(&self, directions: &[[f64; 3]], size: f64) -> Option<f64> {
        /// The most cells of the map along a side that are read, so that a coarse brick's box
        /// costs no scan.
        const CELLS: i32 = 4;
        if self.glaciers.is_empty() {
            return None;
        }
        let (low, high) = warp::direction_box(directions)?;
        let warped = self.warp().warped_box_quick(low, high, size);
        let FaceBox { face, x, y } = self.hull_of_box(warped)?;
        // The hull is in cells' coordinates: a cell is read between its texel and the next.
        let span = |(lo, hi): (f64, f64)| (crate::floor_i32(lo), crate::floor_i32(hi) + 1);
        let (i, j) = (span(x), span(y));
        if i.1 - i.0 > CELLS || j.1 - j.0 > CELLS {
            return None;
        }
        let least = self.glaciers.lowest(face, i, j)?;
        Some(self.ice_height(f64::from(least)))
    }

    /// [`WorldMap::field_range_sized`] with the warp's range over the box not worked out lattice
    /// point by lattice point: looser by a few Voxels, and a good deal cheaper.
    pub(crate) fn field_range_loose(&self, directions: &[[f64; 3]], size: f64) -> FieldRange {
        self.field_range_with(directions, size, false)
    }

    fn field_range_with(&self, directions: &[[f64; 3]], size: f64, exact: bool) -> FieldRange {
        let full = FieldRange {
            elevation: (-f64::from(self.relief.trench), f64::from(self.relief.peak)),
            rough: (0.0, 1.0),
            drainage: (0.0, 1.0),
            ice: if self.glaciers.is_empty() {
                f64::NEG_INFINITY
            } else {
                f64::from(self.relief.peak)
            },
        };
        let Some((unit_low, unit_high)) = warp::direction_box(directions) else {
            return full;
        };
        let warp = self.warp();
        let warped = if exact {
            warp.warped_box(unit_low, unit_high, size)
        } else {
            warp.warped_box_quick(unit_low, unit_high, size)
        };
        let Some(FaceBox { face, x, y }) = self.hull_of_box(warped) else {
            return full;
        };
        // Texel centres are at whole numbers, half a texel in from the edges of `position`; the
        // hull is in cells' coordinates, so add the half back to `position` coordinates.
        let (xs, ys) = ((x.0 + 0.5, x.1 + 0.5), (y.0 + 0.5, y.1 + 0.5));
        // A point is interpolated between the texels from (floor(x), floor(y)) to one more along
        // each.
        let span = |(lo, hi): (f64, f64)| {
            let (lo, hi) = (lo - 0.5, hi - 0.5);
            (lo, hi, lo.floor() as i32, hi.floor() as i32 + 1)
        };
        let ((x0, x1, i0, i1), (y0, y1, j0, j1)) = (span(xs), span(ys));
        let texel = |i, j| self.fields_beyond(face, i, j);
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        let mut take = |e: [f64; 3]| {
            for k in 0..3 {
                low[k] = low[k].min(e[k]);
                high[k] = high[k].max(e[k]);
            }
        };
        // Between the texels the fields are bilinear, so a rectangle of the face has its extremes
        // where the lines of the texels cut it, and at its corners. A rectangle across a few
        // texels is bounded that way, and not by all the texels that it is over, which would be
        // the whole range of a few hundred metres for a brick that only has a texel's edge in it.
        if i1 - i0 <= 4 && j1 - j0 <= 4 {
            let breaks = |lo: f64, hi: f64| {
                let mut at = vec![lo];
                at.extend(
                    ((lo.floor() as i32 + 1)..=(hi.floor() as i32))
                        .map(f64::from)
                        .filter(|&b| b < hi),
                );
                at.push(hi);
                at
            };
            let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
            for &y in &breaks(y0, y1) {
                for &x in &breaks(x0, x1) {
                    let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
                    let (fx, fy) = (x - f64::from(i), y - f64::from(j));
                    let [a00, a10, a01, a11] =
                        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| texel(i + di, j + dj));
                    take(std::array::from_fn(|k| {
                        lerp(lerp(a00[k], a10[k], fx), lerp(a01[k], a11[k], fx), fy)
                    }));
                }
            }
        } else {
            let (least, most) = self.fields_extremes(face, (i0, i1), (j0, j1));
            take(least);
            take(most);
        }
        FieldRange {
            elevation: (low[0], high[0]),
            rough: (low[1], high[1]),
            drainage: (low[2], high[2]),
            // The ice's height is a spline over a texel more on each side than the fields.
            ice: self
                .glaciers
                .highest(face, (i0 - 1, i1 + 1), (j0 - 1, j1 + 1))
                .map_or(f64::NEG_INFINITY, |top| self.ice_height(f64::from(top))),
        }
    }

    /// [`WorldMap::field_range`] on the map itself, with no warp: the fields over the hull of
    /// `directions` as the map's own bilinear elevation has them. For tests of channels in the
    /// map's coordinates.
    #[cfg(test)]
    pub(crate) fn field_range_map(&self, directions: &[[f64; 3]]) -> FieldRange {
        let full = FieldRange {
            elevation: (-f64::from(self.relief.trench), f64::from(self.relief.peak)),
            rough: (0.0, 1.0),
            drainage: (0.0, 1.0),
            ice: f64::NEG_INFINITY,
        };
        let mut places = directions.iter().map(|&d| position(self.size, d));
        let (face, x, y) = places.next().expect("directions must not be empty");
        let (mut xs, mut ys) = ((x, x), (y, y));
        for (f, x, y) in places {
            if f != face {
                return full;
            }
            xs = (xs.0.min(x), xs.1.max(x));
            ys = (ys.0.min(y), ys.1.max(y));
        }
        let span = |(lo, hi): (f64, f64)| {
            let (lo, hi) = (lo - 0.5, hi - 0.5);
            (lo, hi, lo.floor() as i32, hi.floor() as i32 + 1)
        };
        let ((x0, x1, i0, i1), (y0, y1, j0, j1)) = (span(xs), span(ys));
        let texel = |i, j| self.fields_beyond(face, i, j);
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        let mut take = |e: [f64; 3]| {
            for k in 0..3 {
                low[k] = low[k].min(e[k]);
                high[k] = high[k].max(e[k]);
            }
        };
        if i1 - i0 <= 4 && j1 - j0 <= 4 {
            let breaks = |lo: f64, hi: f64| {
                let mut at = vec![lo];
                at.extend(
                    ((lo.floor() as i32 + 1)..=(hi.floor() as i32))
                        .map(f64::from)
                        .filter(|&b| b < hi),
                );
                at.push(hi);
                at
            };
            let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
            for &y in &breaks(y0, y1) {
                for &x in &breaks(x0, x1) {
                    let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
                    let (fx, fy) = (x - f64::from(i), y - f64::from(j));
                    let [a00, a10, a01, a11] =
                        [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| texel(i + di, j + dj));
                    take(std::array::from_fn(|k| {
                        lerp(lerp(a00[k], a10[k], fx), lerp(a01[k], a11[k], fx), fy)
                    }));
                }
            }
        } else {
            for j in j0..=j1 {
                for i in i0..=i1 {
                    take(texel(i, j));
                }
            }
        }
        FieldRange {
            elevation: (low[0], high[0]),
            rough: (low[1], high[1]),
            drainage: (low[2], high[2]),
            ice: f64::NEG_INFINITY,
        }
    }

    /// The one cell of the bilinear interpolation of [`WorldMap::elevation_at`] that all of
    /// `directions` are in, if they are in one: so that the elevation in any direction between
    /// them can be had without reading the four texels again. At the finest level.
    pub fn elevation_cell(&self, directions: &[[f64; 3]]) -> Option<ElevationCell> {
        self.elevation_cell_sized(directions, 1.0)
    }

    /// [`WorldMap::elevation_cell`] for Voxels `size` wide (#417): the cell that holds the
    /// warped places of every point of the hull of `directions`, bounded with the warp's range
    /// over the box.
    pub(crate) fn elevation_cell_sized(
        &self,
        directions: &[[f64; 3]],
        size: f64,
    ) -> Option<ElevationCell> {
        let (unit_low, unit_high) = warp::direction_box(directions)?;
        let (warped_low, warped_high) = self.warp().warped_box_quick(unit_low, unit_high, size);
        let FaceBox { face, x, y } = self.hull_of_box((warped_low, warped_high))?;
        let (i0, i1) = (x.0.floor() as i32, x.1.floor() as i32);
        let (j0, j1) = (y.0.floor() as i32, y.1.floor() as i32);
        (i0 == i1 && j0 == j1).then(|| {
            let [a00, a10, a01, a11] = [(0, 0), (1, 0), (0, 1), (1, 1)]
                .map(|(di, dj)| self.fields_beyond(face, i0 + di, j0 + dj));
            let biomes = [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(di, dj)| {
                let (_, biome, temperature, _) = self.corner_beyond(face, i0 + di, j0 + dj);
                (biome, temperature)
            });
            ElevationCell {
                size: self.size,
                face,
                i: i0,
                j: j0,
                a: [a00, a10, a01, a11],
                order: by_biome(biomes.map(|b| b.0)),
                biomes,
                steepness: [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .map(|(di, dj)| self.texel_steepness(face, i0 + di, j0 + dj)),
            }
        })
    }

    /// Whether a river runs through the texel `(face, i, j)`: it drains enough to start one
    /// (see [`WorldMap::river_threshold`]), or is downstream of a texel that does along the
    /// receivers (where the dominant receiver of a river's texel drains less, the river goes on).
    pub(crate) fn is_river(&self, face: usize, i: u32, j: u32) -> bool {
        let at = join(self.size, face, i, j);
        self.river[at / 64] >> (at % 64) & 1 != 0
    }

    /// Whether a river or a lake may be within [`wet_reach`] texels of the texel `(face, i, j)`:
    /// false is exact for a texel that is not within [`wet_reach`] of a face's edge.
    pub(crate) fn wet_near(&self, face: usize, i: u32, j: u32) -> bool {
        let at = join(self.size, face, i, j);
        self.wet[at / 64] >> (at % 64) & 1 != 0
    }

    /// What the river channels read of the map's geometry (#292, `rivers.rs`): the face and
    /// position in texels, `(face, x, y)`, of the ray along `direction`. See [`position`].
    pub(crate) fn position_of(&self, direction: [f64; 3]) -> (usize, f64, f64) {
        position(self.size, direction)
    }

    /// The unit direction at the fractional texel coordinates `(fi, fj)` of `face`, texel centres
    /// at whole numbers. The face's plane is continued beyond its edge, so a coordinate a little
    /// outside the face is still a place on the sphere, which the channels need for the nodes of
    /// texels across a seam.
    pub(crate) fn node_of(&self, face: usize, fi: f64, fj: f64) -> [f64; 3] {
        node(self.size, face, fi, fj)
    }

    /// The texel `(i, j)` of `face`, where either may be a few beyond the face's edge: the texel
    /// that the face's plane continued puts there, on the adjacent face. Inside the face it is
    /// `(face, i, j)`.
    pub(crate) fn resolve(&self, face: usize, i: i32, j: i32) -> (usize, u32, u32) {
        resolve(self.size, face, i, j)
    }

    /// A texel's elevation in Voxels as the map reads it, stretched to the relief (see
    /// [`WorldMap::with_relief`]).
    pub(crate) fn elevation_of(&self, texel: &Texel) -> f64 {
        self.stretched(texel.elevation_voxels())
    }

    /// The level of a lake of `units` elevation units, in Voxels above sea level, stretched as
    /// the elevations are.
    pub(crate) fn lake_level(&self, units: i16) -> f64 {
        self.stretched(f64::from(units) * VOXELS_PER_UNIT)
    }

    fn stretched(&self, voxels: f64) -> f64 {
        voxels
            * if voxels >= 0.0 {
                self.stretch.0
            } else {
                self.stretch.1
            }
    }

    /// A hash of the map and the settings that the Planet's bricks depend on, for the test
    /// Planet cache (`crate::test_cache`). The map's `uid` is a process-local identity and is not
    /// in it.
    pub(crate) fn cache_key(&self) -> u64 {
        let mut hash = crate::test_cache::FNV_OFFSET;
        hash = crate::test_cache::mix_bytes(hash, b"world-map-v1");
        hash = crate::test_cache::mix(hash, self.seed);
        hash = crate::test_cache::mix(hash, u64::from(self.size));
        hash = crate::test_cache::mix(hash, self.radius as i64 as u64);
        hash = crate::test_cache::mix(hash, u64::from(self.relief.peak as u32));
        hash = crate::test_cache::mix(hash, u64::from(self.relief.trench as u32));
        hash = crate::test_cache::mix(hash, self.stretch.0.to_bits());
        hash = crate::test_cache::mix(hash, self.stretch.1.to_bits());
        hash = crate::test_cache::mix(hash, self.band.0.to_bits());
        hash = crate::test_cache::mix(hash, self.band.1.to_bits());
        hash = crate::test_cache::mix(hash, self.drama as u64);
        hash = crate::test_cache::mix(hash, drama::key_of(self.drama));
        hash = crate::test_cache::mix(hash, self.content_hash());
        hash
    }

    /// FNV-1a hash of the size and every texel, face by face, row by row. The Spawn is not in it
    /// (the cache file keeps it beside the texels, and `golden_spawn` holds it).
    pub fn content_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let texels = self.texels.iter().flat_map(|texel| {
            let [e0, e1] = texel.elevation.to_le_bytes();
            let [r0, r1] = texel.erosion.to_le_bytes();
            let [l0, l1] = texel.lake.to_le_bytes();
            [
                e0,
                e1,
                r0,
                r1,
                texel.biome.0,
                texel.temperature,
                texel.moisture,
                texel.extra.bits(),
                texel.rough,
                texel.drainage,
                texel.family as u8,
                texel.variant,
                texel.receiver,
                texel.flow,
                l0,
                l1,
            ]
        });
        // The Glaciers' ice (#418), where there is any.
        let ice = (!self.glaciers.is_empty()).then(|| self.glaciers.content_hash().to_le_bytes());
        let bytes = self.size.to_le_bytes().into_iter().chain(texels);
        for byte in bytes.chain(ice.into_iter().flatten()) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    }
}

/// Runs the Spawn search (#262) on `map` and stores the result in it. The search needs a Planet
/// for its detail and caves; the temporary one is dropped before the map is unwrapped, so the map
/// keeps its one owner.
fn install_spawn(mut map: WorldMap, threads: usize) -> WorldMap {
    map.spawn = Spawn::placeholder();
    let shared = Arc::new(map);
    let spawn = {
        let planet = Planet::from_shared_map(Arc::clone(&shared));
        crate::planet::spawn::find(&planet, threads)
    };
    let mut map = Arc::try_unwrap(shared)
        .ok()
        .expect("the temporary Planet was the map's only other owner");
    map.spawn = spawn;
    map
}

/// Runs the Spawn search on `map` alone, as the build does, and returns the Spawn it found with
/// the time to make the Planet it reads and the time of the search: for the tools that measure the
/// search (`examples/spawn_search.rs`) and the tests that hold its answers.
#[doc(hidden)]
pub fn search_spawn(map: &Arc<WorldMap>, threads: usize) -> (Spawn, Duration, Duration) {
    let started = Instant::now();
    let planet = Planet::from_shared_map(Arc::clone(map));
    let made = started.elapsed();
    let spawn = crate::planet::spawn::find(&planet, threads);
    (spawn, made, started.elapsed() - made)
}

/// Splits a texel's index into (face, i, j).
fn split(size: u32, index: usize) -> (usize, u32, u32) {
    let size = size as usize;
    let (face, rest) = (index / (size * size), index % (size * size));
    (face, (rest % size) as u32, (rest / size) as u32)
}

/// The inverse of [`split`].
fn join(size: u32, face: usize, i: u32, j: u32) -> usize {
    (face * size as usize + j as usize) * size as usize + i as usize
}

/// Stretches a coordinate in `[-1, 1]` across a face so that texels cover nearly equal areas
/// of the sphere: the largest is about twice the smallest, where a plain cube projection has
/// five times.
/// A quadratic stands in for the equal-angle `tan`, which would need a transcendental.
fn warp(t: f64) -> f64 {
    t * (2.0 + t.abs()) / 3.0
}

/// The inverse of [`warp`].
fn unwarp(a: f64) -> f64 {
    ((1.0 + 3.0 * a.abs()).sqrt() - 1.0).copysign(a)
}

/// The cube coordinate in `[-1, 1]` of the centre of texel `k` along an axis.
fn coordinate(size: u32, k: u32) -> f64 {
    f64::from(2 * k + 1) / f64::from(size) - 1.0
}

/// The unit direction of the centre of cell `(i, j)` of `face` of a cube-sphere grid of `size`
/// cells a face: the Weather's coarse Planet map uses the same unwarped grid as the world map.
pub(crate) fn cube_direction(size: u32, face: usize, i: u32, j: u32) -> [f64; 3] {
    centre(size, face, i, j)
}

/// The point of the unit sphere at the centre of a texel.
fn centre(size: u32, face: usize, i: u32, j: u32) -> [f64; 3] {
    let [n, u, v] = FACES[face].map(|axis| axis.map(f64::from));
    let (a, b) = (warp(coordinate(size, i)), warp(coordinate(size, j)));
    let cube: [f64; 3] = std::array::from_fn(|k| n[k] + a * u[k] + b * v[k]);
    let length = (cube[0] * cube[0] + cube[1] * cube[1] + cube[2] * cube[2]).sqrt();
    cube.map(|c| c / length)
}

/// The face containing `direction` and the position in it in texels, `(x, y)` in `[0, size]`:
/// texel `(i, j)` covers `i <= x < i + 1` and `j <= y < j + 1`.
fn position(size: u32, direction: [f64; 3]) -> (usize, f64, f64) {
    let abs = direction.map(f64::abs);
    let axis = if abs[0] >= abs[1] && abs[0] >= abs[2] {
        0
    } else if abs[1] >= abs[2] {
        1
    } else {
        2
    };
    let face = 2 * axis + usize::from(direction[axis] < 0.0);
    let [n, u, v] = FACES[face].map(|axis| axis.map(f64::from));
    let dot = |w: [f64; 3]| direction[0] * w[0] + direction[1] * w[1] + direction[2] * w[2];
    let depth = dot(n);
    let along = |axis: [f64; 3]| (unwarp(dot(axis) / depth) + 1.0) / 2.0 * f64::from(size);
    (face, along(u), along(v))
}

/// The unit direction at the fractional texel coordinates `(fi, fj)` of `face`
/// (see [`WorldMap::node_of`]).
fn node(size: u32, face: usize, fi: f64, fj: f64) -> [f64; 3] {
    let [n, u, v] = FACES[face].map(|axis| axis.map(f64::from));
    let c = |k: f64| (2.0 * k + 1.0) / f64::from(size) - 1.0;
    let (a, b) = (warp(c(fi)), warp(c(fj)));
    let cube: [f64; 3] = std::array::from_fn(|k| n[k] + a * u[k] + b * v[k]);
    let length = (cube[0] * cube[0] + cube[1] * cube[1] + cube[2] * cube[2]).sqrt();
    cube.map(|c| c / length)
}

/// See [`WorldMap::resolve`].
fn resolve(size: u32, face: usize, i: i32, j: i32) -> (usize, u32, u32) {
    let n = size as i32;
    if (0..n).contains(&i) && (0..n).contains(&j) {
        return (face, i as u32, j as u32);
    }
    locate(size, node(size, face, f64::from(i), f64::from(j)))
}

/// How many texels from a texel a river or a lake is looked for by [`WorldMap::wet_near`]: the
/// river scan's padding in texels plus one for the brick's own span. In metres it follows
/// [`crate::rivers::REACH`] (and one channel step plus a texel): at the test map's 245 m texels
/// it is 3, and on the 4096-texel 100 km map 7 (#397, #417).
pub(crate) fn wet_reach(radius_voxels: i32, size: u32) -> i32 {
    let chord_m =
        f64::from(radius_voxels) / VOXELS_PER_METRE * std::f64::consts::FRAC_PI_2 / f64::from(size);
    (crate::rivers::REACH / chord_m).ceil() as i32 + 2
}

/// The river bits and the wet bits of the texels (see [`WorldMap::is_river`] and
/// [`WorldMap::wet_near`]), one bit each, in the order of [`join`]. Both are the same at any
/// thread count.
fn derived_water(
    size: u32,
    radius: i32,
    texels: &(dyn Fn(usize) -> Texel + Sync),
    threads: usize,
) -> (Vec<u64>, Vec<u64>) {
    let river = river_mask(size, radius, texels, threads);
    let wet = wet_mask(size, wet_reach(radius, size), texels, &river, threads);
    (river, wet)
}

/// The texels a river runs through: each texel that drains enough to start one, and the texels
/// downstream of it along the receivers, to the sea. The starts are cut into pieces of [`PIECE`]
/// texels that the threads take as they come; a walk marks each texel with one `fetch_or` and stops
/// at one that was already marked (by it, or by another walk, which goes on downstream from there
/// itself), so each texel is walked once and the union is the same set whatever the order or the
/// number of threads (ADR 0003: bits, no float or id handed out).
fn river_mask(
    size: u32,
    radius: i32,
    texels: &(dyn Fn(usize) -> Texel + Sync),
    threads: usize,
) -> Vec<u64> {
    use std::sync::atomic::{AtomicU64, Ordering};
    let count = 6 * (size as usize).pow(2);
    let bits: Vec<AtomicU64> = (0..count.div_ceil(64)).map(|_| AtomicU64::new(0)).collect();
    let grid = grid::Grid::new(size);
    let threshold = crate::rivers::threshold_for(radius, size);
    machine::par_pieces(count.div_ceil(PIECE), threads, |piece| {
        for start in piece * PIECE..((piece + 1) * PIECE).min(count) {
            let texel = texels(start);
            if texel.drainage < threshold || texel.receiver == NO_RECEIVER {
                continue;
            }
            let mut at = start;
            loop {
                let here = texels(at);
                if here.is_ocean() {
                    break;
                }
                let bit = 1u64 << (at % 64);
                if bits[at / 64].fetch_or(bit, Ordering::Relaxed) & bit != 0 {
                    break;
                }
                let next = if here.receiver == NO_RECEIVER {
                    grid::NONE
                } else {
                    grid.neighbours(at)[usize::from(here.receiver)]
                };
                if next == grid::NONE {
                    break;
                }
                at = next as usize;
            }
        }
    });
    bits.into_iter().map(AtomicU64::into_inner).collect()
}

/// The texels that have a river (a texel of `river`) or a lake within `reach` texels (see
/// [`WorldMap::wet_near`]), one bit each, in the order of [`join`]. The same at any thread count:
/// bits are only ever set.
fn wet_mask(
    size: u32,
    reach: i32,
    texels: &(dyn Fn(usize) -> Texel + Sync),
    river: &[u64],
    threads: usize,
) -> Vec<u64> {
    use std::sync::atomic::{AtomicU64, Ordering};
    let count = 6 * (size as usize).pow(2);
    let bits: Vec<AtomicU64> = (0..count.div_ceil(64)).map(|_| AtomicU64::new(0)).collect();
    let rows = 6 * size as usize;
    machine::par_pieces(rows, threads, |row| {
        let (face, j) = (row / size as usize, (row % size as usize) as i32);
        for i in 0..size as i32 {
            let at = join(size, face, i as u32, j as u32);
            if texels(at).lake == NO_LAKE && river[at / 64] >> (at % 64) & 1 == 0 {
                continue;
            }
            for dj in -reach..=reach {
                for di in -reach..=reach {
                    let (f, a, b) = resolve(size, face, i + di, j + dj);
                    let at = join(size, f, a, b);
                    bits[at / 64].fetch_or(1 << (at % 64), Ordering::Relaxed);
                }
            }
        }
    });
    bits.into_iter().map(AtomicU64::into_inner).collect()
}

fn locate(size: u32, direction: [f64; 3]) -> (usize, u32, u32) {
    let (face, x, y) = position(size, direction);
    // The conversion floors a non-negative number, and gives 0 for a hair below zero.
    (face, (x as u32).min(size - 1), (y as u32).min(size - 1))
}

/// The texel one step from `(face, i, j)`: `side` 0 and 1 are `i - 1` and `i + 1`, 2 and 3 are
/// `j - 1` and `j + 1`. A step off a face's edge lands on the adjacent face, next to the same
/// point of the shared edge, and a step back returns to where it started.
fn step(size: u32, face: usize, i: u32, j: u32, side: usize) -> (usize, u32, u32) {
    let (along, kept_index) = if side < 2 { (i, j) } else { (j, i) };
    let delta = if side.is_multiple_of(2) { -1 } else { 1 };
    if let Some(m) = along.checked_add_signed(delta).filter(|&m| m < size) {
        return if side < 2 { (face, m, j) } else { (face, i, m) };
    }
    let [n, u, v] = FACES[face];
    // The way across the edge is the next face's normal; the other tangent runs along the edge.
    let (across, kept) = if side < 2 { (u, v) } else { (v, u) };
    let across = across.map(|a| a * delta as i8);
    let next = FACES.iter().position(|f| f[0] == across).unwrap();
    let dot = |a: [i8; 3], b: [i8; 3]| (0..3).map(|k| i32::from(a[k] * b[k])).sum::<i32>();
    // On the next face, the point keeps its place along the edge, and is at the end of the
    // tangent that points the way this face's normal does.
    let coord = |axis: [i8; 3]| match dot(axis, kept) {
        0 if dot(axis, n) > 0 => size - 1,
        0 => 0,
        d if d > 0 => kept_index,
        _ => size - 1 - kept_index,
    };
    (next, coord(FACES[next][1]), coord(FACES[next][2]))
}

/// Value noise summed over `octaves` octaves, from cells `1 << first` lattice points wide down,
/// each half the weight of the one before; in `[-1, 1)`. The noise is sampled at the lattice
/// point of the sphere of `noise` lattice points in radius (see [`lattice_radius`]) in
/// `direction`.
fn fractal(seed: u64, noise: i32, direction: [f64; 3], first: u32, octaves: u32) -> f64 {
    let point = direction.map(|d| (d * f64::from(noise)).round() as i32);
    let (mut total, mut weight, mut sum) = (0.0, 1.0, 0.0);
    for octave in 0..octaves {
        let salt = u64::from(octave).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        total += weight * value_noise(seed ^ salt, point, 1 << (first - octave), &mut None);
        sum += weight;
        weight /= 2.0;
    }
    total / sum
}

const WARMTH: u64 = 0x5be0_cd19_137e_2179;
const ARIDITY: u64 = 0xcbbb_9d5d_c105_9ed8;
/// The salt of the crystal country's noise (the first of the four regions' it was, so the country
/// is where it always was).
const CRYSTAL_COUNTRY: u64 = 0x9159_015a_3070_dd17;

/// Where the climate's and the crystal country's noise cells start, as the power of two of lattice
/// points (10 cm) of the widest: the sizes of what the map shows, fixed in kilometres whatever the
/// radius. The Climate's noise: 13 km patches. The crystal country: 6.5 km patches.
/// (The land's shape is the landform model's, `landform.rs`, in km: #290.)
const CLIMATE_CELL: u32 = 17;
const PATCH_CELL: u32 = 16;

/// The weight of each texel of a face, proportional to the area of sphere it covers.
fn area_weights(size: u32, threads: usize) -> Vec<u32> {
    let slope = |t: f64| (2.0 + 2.0 * t.abs()) / 3.0;
    let mut weights = vec![0u32; (size as usize).pow(2)];
    par_fill(&mut weights, PIECE, threads, |k| {
        let k = k as u32;
        let (ti, tj) = (coordinate(size, k % size), coordinate(size, k / size));
        let (a, b) = (warp(ti), warp(tj));
        let r = 1.0 + a * a + b * b;
        (slope(ti) * slope(tj) / (r * r.sqrt()) * 1_048_576.0) as u32
    });
    weights
}

/// How young the ground of each texel is (`drama::young`, 0 to 255), from its height after the
/// stream power erosion and the plates' uplift there (#383): high ground is young, most of all in a
/// collision belt, and the thermal pass lets it stand steeper.
fn youth(eroded: &[i16], uplift: &[u8], threads: usize) -> Vec<u8> {
    let per_metre = ELEVATION_UNITS_PER_METRE;
    let mut young = vec![0u8; eroded.len()];
    par_fill(&mut young, PIECE, threads, |index| {
        drama::young(uplift[index], i32::from(eroded[index]) / per_metre)
    });
    young
}

/// Thermal erosion: each texel sheds an eighth of its height over the talus to each lower
/// neighbour, and gains the same from each higher one, so material only moves. Every step reads
/// the last step's heights and writes new ones, so the order of texels does not matter. The
/// number of steps and the talus scale with the texel size, so the slope limit is the same at
/// every size, but a coarse map is not a small copy of a fine one: material spreads about
/// `sqrt(size / 16)` texels, and the amounts moved differ.
///
/// **The talus follows the land** (#383): a texel has the talus of its youth (`young`, from
/// `drama::young`): today's 0.2 on the plains and the lowland, and the preset's (`look`: 0.45, 0.7
/// or 1.0) on the high ground, most of all in a collision belt. Two
/// neighbours trade at the greater of their two talus, the same from either side, so that what one
/// sheds the other gains and material still only moves, and a range's face stands down to its foot.
///
/// A step is `size / 16` of them over the whole map, 128 at the real size, so it is most of the
/// build: the texels away from a face's edge, which are nearly all, read their neighbours by
/// index (#264: 14.6 s of the 23.7 s of the build at eight threads, in a kernel of 28 ns a texel
/// that split the index and walked the cube's edges for each of four neighbours).
///
/// It is the slope limit after the stream power erosion of #291 (`world_map/erosion.rs`), which
/// carves the valleys: this pass only keeps what that left from standing steeper than the talus.
fn erode(
    heights: &mut Vec<i16>,
    size: u32,
    radius_units: i32,
    threads: usize,
    young: &[u8],
    look: &drama::Look,
    carved: &[u8],
) {
    // A slope of 1 across one texel, which is a quarter of the circumference of sea level (pi / 2
    // of the radius, in the heights' own units) divided by `size`, wide. The talus of each youth
    // is its slope in thousandths of that: 0.2 (11 degrees) is today's.
    let quarter = i64::from(radius_units) * 1_570_796 / 1_000_000;
    let run = quarter / i64::from(size);
    let talus_of: [i32; 256] =
        std::array::from_fn(|y| (run * look.talus_milli_of(y as u8) / 1000) as i32);
    // The walls that the ice carved (`ice::carve`'s mask, empty without it) hold their own slope.
    let wall = (run * i64::from(ice::WALL_TALUS_MILLI) / 1000) as i32;
    let carved_at = |t: usize| carved.get(t).is_some_and(|&c| c != 0);
    let moved = |from: i32, to: i32, talus: i32| (from - to - talus).max(0) / 8;
    let width = size as usize;
    let mut next = vec![0i16; heights.len()];
    // Most of the land comes to rest within a few steps, and a texel's height after a step depends
    // only on it and its four neighbours before it. So a tile whose texels, and those next to it,
    // did not change in the last step is not worked out again: the buffer it would be written to
    // still holds it, from two steps back, when it did not change either.
    let tiles = ErodeTiles::new(size);
    let changed: Vec<AtomicBool> = (0..tiles.count()).map(|_| AtomicBool::new(false)).collect();
    let mut active = vec![true; tiles.count()];
    for _ in 0..size / 16 {
        let last: &[i16] = heights;
        // Pieces are runs of rows, so that a piece is a fixed number of whole rows of a face
        // (a face is `size` rows, and a piece never starts in the middle of one).
        par_chunks(&mut next, width * ERODE_ROWS, threads, |from, chunk| {
            let (mut face, mut i, mut j) = split(size, from);
            let mut k = 0;
            while k < chunk.len() {
                // The run of one row in one tile.
                let tile = tiles.of(face, i, j);
                let run = (ERODE_TILE - i % ERODE_TILE).min(size - i) as usize;
                let run = run.min(chunk.len() - k);
                if !active[tile] {
                    k += run;
                    i += run as u32;
                } else {
                    let mut moving = false;
                    for slot in chunk[k..k + run].iter_mut() {
                        let index = from + k;
                        k += 1;
                        let here = i32::from(last[index]);
                        let talus_here = talus_of[usize::from(young[index])];
                        let around = if i > 0 && j > 0 && i + 1 < size && j + 1 < size {
                            [index - 1, index + 1, index - width, index + width]
                        } else {
                            [0, 1, 2, 3].map(|side| {
                                let (f, i, j) = step(size, face, i, j, side);
                                join(size, f, i, j)
                            })
                        };
                        let (mut shed, mut gained) = (0, 0);
                        for n in around {
                            let mut talus = talus_here.max(talus_of[usize::from(young[n])]);
                            let height = i32::from(last[n]);
                            // The mask is read only where the ground would move without it (a wall's talus
                            // is no smaller): most texels do not move, and the pass is over all of them.
                            if (here - height).abs() > talus && (carved_at(index) || carved_at(n)) {
                                talus = talus.max(wall);
                            }
                            shed += moved(here, height, talus);
                            gained += moved(height, here, talus);
                        }
                        let after = (here - shed + gained) as i16;
                        moving |= after != last[index];
                        *slot = after;
                        i += 1;
                    }
                    if moving {
                        changed[tile].store(true, Ordering::Relaxed);
                    }
                }
                if i == size {
                    (i, j) = (0, j + 1);
                    if j == size {
                        (j, face) = (0, face + 1);
                    }
                }
            }
        });
        std::mem::swap(heights, &mut next);
        par_fill(&mut active, PIECE, threads, |tile| {
            std::iter::once(tile as u32)
                .chain(tiles.around(tile))
                .any(|t| changed[t as usize].load(Ordering::Relaxed))
        });
        if !active.contains(&true) {
            break;
        }
        for flag in &changed {
            flag.store(false, Ordering::Relaxed);
        }
    }
}

/// Rows of texels in a piece of the erosion's step, and in a tile.
const ERODE_ROWS: usize = 8;
/// Texels of a tile of the erosion's step along a row.
const ERODE_TILE: u32 = 32;

/// The tiles of the thermal erosion, [`ERODE_TILE`] texels along a row by [`ERODE_ROWS`] rows, and
/// which tiles each one reads the heights of: the ones next to it on its face and, on a face's
/// edge, on the adjacent face.
struct ErodeTiles {
    across: u32,
    down: u32,
    /// The tiles each tile reads, `starts[t]..starts[t + 1]` of `next`.
    starts: Vec<u32>,
    next: Vec<u32>,
}

impl ErodeTiles {
    fn new(size: u32) -> ErodeTiles {
        let rows = ERODE_ROWS as u32;
        let (across, down) = (size.div_ceil(ERODE_TILE), size.div_ceil(rows));
        let mut tiles = ErodeTiles {
            across,
            down,
            starts: vec![0],
            next: Vec::new(),
        };
        let mut found = Vec::new();
        for face in 0..6 {
            for y in 0..down {
                for x in 0..across {
                    let (i0, i1) = (x * ERODE_TILE, ((x + 1) * ERODE_TILE).min(size));
                    let (j0, j1) = (y * rows, ((y + 1) * rows).min(size));
                    found.clear();
                    // Across each of the tile's four sides: the texels on the other side of it.
                    let sides = (j0..j1)
                        .flat_map(|j| [(i0, j, 0), (i1 - 1, j, 1)])
                        .chain((i0..i1).flat_map(|i| [(i, j0, 2), (i, j1 - 1, 3)]));
                    for (i, j, side) in sides {
                        let (f, i, j) = step(size, face, i, j, side);
                        found.push(tiles.of(f, i, j) as u32);
                    }
                    found.sort_unstable();
                    found.dedup();
                    tiles.next.extend_from_slice(&found);
                    tiles.starts.push(tiles.next.len() as u32);
                }
            }
        }
        tiles
    }

    fn count(&self) -> usize {
        6 * (self.across * self.down) as usize
    }

    fn of(&self, face: usize, i: u32, j: u32) -> usize {
        let tile = (j / ERODE_ROWS as u32) * self.across + i / ERODE_TILE;
        face * (self.across * self.down) as usize + tile as usize
    }

    fn around(&self, tile: usize) -> impl Iterator<Item = u32> {
        self.next[self.starts[tile] as usize..self.starts[tile + 1] as usize]
            .iter()
            .copied()
    }
}

/// The steepest slope from texel `index` to one of its four neighbours: the rise over the run,
/// where a texel is `radius_units * pi / 2 / size` elevation units wide (25 cm, as the heights').
fn slope(heights: &[i16], size: u32, radius_units: i32, index: usize) -> f64 {
    let (face, i, j) = split(size, index);
    let here = i32::from(heights[index]);
    let rise = (0..4)
        .map(|side| {
            let (f, i, j) = step(size, face, i, j, side);
            (here - i32::from(heights[join(size, f, i, j)])).abs()
        })
        .max()
        .unwrap_or(0);
    let run = f64::from(radius_units) * std::f64::consts::FRAC_PI_2 / f64::from(size);
    f64::from(rise) / run
}

/// How rough the ground between the texels is made, from the slope, the Biome's roughness
/// (`biome`, from the Biome table, 0 to 1) and the drainage:
/// `[0, 255]` for `[0, 1]`. A slope of 0.2 is the steepest (#290: the landform model's land has a
/// slope of 0.005, 0.035, 0.09, 0.23 and 0.34 at its 5th, 50th, 75th, 90th and 95th percentile
/// at the full size, so a tenth of it is at the top; the old terrain, on the 12 km column, was
/// over 0.12 nearly everywhere, and this one is over it on a fifth of the land). Only sums,
/// products and quotients, so the same on every machine.
fn roughness(slope: f64, biome: f64, family: Family, drainage: u8) -> u8 {
    let steep = (slope / 0.2).min(1.0);
    let valley = 1.0 - 0.5 * f64::from(drainage) / 255.0;
    // The families that the erosion and the landform model make smooth (#291): a valley's floor
    // and a tableland's top; a canyon's walls are as rough as the slope says.
    let family = match family {
        Family::Valley | Family::Plateau => 0.85,
        Family::Plains | Family::Coast => 0.92,
        _ => 1.0,
    };
    ((0.3 + 0.7 * steep) * biome * valley * family * 255.0 + 0.5) as u8
}

/// How far a texel is looked at from either side to find the walls of a channel, in metres:
/// 2.454 km, which was 10 texels of the old 320 km, 2048-texel map (#397). A wall is the ground's
/// rise at exactly this distance from the channel, on both sides, along one of four axes (the two
/// of the grid and its two diagonals), the greatest of the four lesser rises: not the greatest
/// rise within the reach. In metres the same channel is looked at the same distance across the
/// Planet, rather than a distance in texels that halves with the radius and resolution.
pub const WALL_REACH_M: f64 = 2_454.369_019_289_480_5;

/// The wall reach in texels on a map of `radius_voxels` and `size` (#397): [`WALL_REACH_M`]
/// over the map's nominal texel chord, rounded, at least one.
pub fn wall_reach(radius_voxels: i32, size: u32) -> usize {
    let chord_m = f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE
        * std::f64::consts::FRAC_PI_2
        / f64::from(size);
    (WALL_REACH_M / chord_m).round().max(1.0) as usize
}
/// The drainage (16 x log2 of the texels) at which a texel is in a channel that a valley or a canyon
/// can be: 96 is 64 texels and 112 is 128.
const VALLEY_DRAINAGE: u8 = 96;
const CANYON_DRAINAGE: u8 = 112;
/// How far the ground rises on both sides of a channel at the wall reach: 60 m for a valley,
/// 120 m for a canyon (twice a valley's: the owner's decision on #292, 2026-12-04; 250 m made the
/// canyon family 0.30% of the land, 120 m makes it 0.78% and leaves the valleys 0.84%).
const VALLEY_WALLS: i32 = units(60.0);
const CANYON_WALLS: i32 = units(120.0);

/// The family of a land texel once the land is eroded (#291): a canyon is a channel (where much
/// drains) with walls that rise `CANYON_WALLS` on both sides, a valley one with walls of
/// `VALLEY_WALLS`, so they follow the carved land and not the noise lines of the shape stage. The
/// other families are the landform model's, but for the model's own canyons and valleys that the
/// eroded land does not bear out, which are what their height says: a range high up, a coast at the
/// sea, plains between. Texels near a face's edge keep the model's family.
fn reclassify(
    heights: &[i16],
    size: u32,
    index: usize,
    model: Family,
    drainage: u8,
    wall_reach: usize,
) -> Family {
    let (_, i, j) = split(size, index);
    let (i, j, s) = (i as usize, j as usize, size as usize);
    let here = i32::from(heights[index]);
    let carved = matches!(model, Family::Canyon | Family::Valley);
    if i >= wall_reach && j >= wall_reach && i + wall_reach < s && j + wall_reach < s {
        // The rise on both sides, along the axes and the diagonals: the greatest of the lesser.
        let reach = wall_reach as isize;
        let at = |di: isize, dj: isize| {
            i32::from(heights[(index as isize + dj * s as isize + di) as usize])
        };
        let walls = [(reach, 0), (0, reach), (reach, reach), (reach, -reach)]
            .into_iter()
            .map(|(a, b)| (at(a, b) - here).min(at(-a, -b) - here))
            .max()
            .unwrap_or(0);
        if drainage >= CANYON_DRAINAGE && walls >= CANYON_WALLS {
            return Family::Canyon;
        }
        if drainage >= VALLEY_DRAINAGE && walls >= VALLEY_WALLS {
            return Family::Valley;
        }
    } else if !carved {
        return model;
    }
    if carved {
        if here >= units(1200.0) {
            Family::Range
        } else if here < units(30.0) {
            Family::Coast
        } else {
            Family::Plains
        }
    } else {
        model
    }
}

/// The allowances at a texel that its Biome does not give: the crystal country, a rare patch of its
/// own noise (a stand-in until the Biome rows give it, #297).
fn extra(seed: u64, noise: i32, direction: [f64; 3]) -> Extra {
    if fractal(seed ^ CRYSTAL_COUNTRY, noise, direction, PATCH_CELL, 3) > 0.35 {
        Extra::CRYSTALS
    } else {
        Extra::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brick_store::Material;
    use std::sync::OnceLock;

    const SEED: u64 = 0xB4A7_A9AC;
    /// Texels along a face of the map the tests share: 6 x 256^2 = 393,216 texels.
    const SIZE: u32 = 256;

    fn map() -> &'static WorldMap {
        static MAP: OnceLock<WorldMap> = OnceLock::new();
        MAP.get_or_init(|| WorldMap::with_radius(SEED, SIZE, TEST_RADIUS))
    }

    /// The cells a thread keeps give what reading the texels gives, bit for bit: over walks
    /// that stay in a few cells and jump away, over the faces' edges and corners, and with three
    /// maps read in turn, which share the slots.
    #[test]
    fn a_kept_cell_of_corners_is_the_cell_read_from_the_texels() {
        let small = WorldMap::with_radius(SEED + 1, 64, TEST_RADIUS);
        let taller = Relief {
            peak: Relief::DEFAULT.peak * 2,
            trench: Relief::DEFAULT.trench,
        };
        let stretched = WorldMap::with_radius(SEED, 64, TEST_RADIUS).with_relief(taller);
        let maps = [map(), &small, &stretched];
        let plain = |map: &WorldMap, direction: [f64; 3]| {
            let (face, x, y) = position(map.size, direction);
            let (x, y) = (x - 0.5, y - 0.5);
            let (i, j) = (crate::floor_i32(x), crate::floor_i32(y));
            let (fx, fy) = (x - f64::from(i), y - f64::from(j));
            WorldMap::blended(map.cell_corners_made(face, i, j), fx, fy)
        };
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut unit = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
        };
        let mut starts: Vec<[f64; 3]> = (0..600).map(|_| [unit(), unit(), unit()]).collect();
        for x in [-1.0, 0.0, 1.0] {
            for y in [-1.0, 0.0, 1.0] {
                for z in [-1.0, 1.0] {
                    starts.extend([[x, y, z], [z, x, y], [y, z, x]]);
                }
            }
        }
        for start in starts {
            for step in 0..40 {
                let near = start.map(|c| c + unit() * 0.02);
                let direction = if step == 0 { start } else { near };
                let map = maps[step % 7 % 3];
                let (fields, blend) = map.fields_and_blend_on_map(direction);
                let (want_fields, want_blend) = plain(map, direction);
                let bits = |f: Fields, b: Blend| {
                    let numbers = [f.elevation, f.rough, f.drainage, b.temperature, b.slope];
                    (
                        numbers.map(f64::to_bits),
                        b.weights.map(f64::to_bits),
                        b.biomes,
                    )
                };
                assert_eq!(
                    bits(fields, blend),
                    bits(want_fields, want_blend),
                    "at {direction:?}"
                );
            }
        }
    }

    fn all_texels(map: &WorldMap) -> impl Iterator<Item = (usize, u32, u32, Texel)> + '_ {
        (0..6).flat_map(move |face| {
            (0..map.size()).flat_map(move |j| {
                (0..map.size()).map(move |i| (face, i, j, map.texel(face, i, j)))
            })
        })
    }

    /// The slope of the ground (#295) is along the ground, agrees with the elevation's change
    /// along it to the smoothing of a central difference, and does not jump across a texel's
    /// border, where the elevation's own gradient does.
    #[test]
    fn the_grain_is_along_the_ground_follows_the_elevation_and_is_continuous() {
        let map = map();
        let (mut steep, mut checked, mut worst_jump) = (0, 0, 0.0f64);
        for face in 0..6 {
            for j in (2..map.size() - 2).step_by(5) {
                for i in (2..map.size() - 2).step_by(5) {
                    let d = map.texel_direction(face, i, j);
                    let grain = map.grain_at(d);
                    assert!((grain.elevation - map.elevation_at(d)).abs() < 1e-6);
                    // Along the ground: the part of it along the vertical is the chord's against
                    // the arc of a texel, a few thousandths to about 1.3% of its length at the
                    // test radius where the four texel centres' tangent planes blend, and on flat
                    // ground (a slope of 2%) the chord of a texel (a texel over the radius, about
                    // 6e-4) and a tangent plane's tilt to the warped place are all that is left,
                    // under 2e-3. The map is read at the warped place (#417), so the ground is
                    // the warped direction's.
                    let moved = map.warped_direction(d, 1.0, &mut WarpCache::default());
                    let up_part: f64 = (0..3).map(|k| grain.slope[k] * moved[k]).sum();
                    let length = crate::distance(grain.slope);
                    assert!(
                        up_part.abs() <= 2e-2 * length + 2e-3 + 1e-9,
                        "{up_part} {length}"
                    );
                    // Across the border of the texel (a hair either side) it is the same.
                    for (di, dj) in [(0.5, 0.0), (0.0, 0.5)] {
                        let at = |eps: f64| {
                            let (fi, fj) = (
                                f64::from(i) + di + eps * di * 2.0,
                                f64::from(j) + dj + eps * dj * 2.0,
                            );
                            map.grain_at(node(map.size(), face, fi, fj))
                        };
                        let (a, b) = (at(-1e-7), at(1e-7));
                        let jump = (0..3)
                            .map(|k| (a.slope[k] - b.slope[k]).abs())
                            .fold(0.0, f64::max);
                        worst_jump = worst_jump.max(jump);
                    }
                    steep += i32::from(length > 0.1);
                    checked += 1;
                }
            }
        }
        assert!(steep > 20 && checked > 1000, "{steep} {checked}");
        assert!(worst_jump < 1e-4, "{worst_jump}");
    }

    /// The pairs of directions a hair either side of every face's edges, at `along` positions
    /// along each, and at the cube corners: the edge is at `-0.5` and `size - 0.5` in texels.
    fn across_the_edges(map: &WorldMap, along: usize) -> Vec<([f64; 3], [f64; 3])> {
        let size = f64::from(map.size());
        let edges = [-0.5, size - 0.5];
        let mut pairs = Vec::new();
        for face in 0..6 {
            for &edge in &edges {
                for k in 0..=along {
                    let t = -0.5 + size * k as f64 / along as f64;
                    let eps = 1e-9;
                    // Across an edge in `i` (and `j` along it), and in `j`.
                    pairs.push((
                        node(map.size(), face, edge - eps, t),
                        node(map.size(), face, edge + eps, t),
                    ));
                    pairs.push((
                        node(map.size(), face, t, edge - eps),
                        node(map.size(), face, t, edge + eps),
                    ));
                }
            }
        }
        pairs
    }

    /// The slope does not jump across the edges of the cube's faces (#295): where a texel centre
    /// is read from either face it has one slope, and the blend of four of them is continuous. It
    /// is as continuous as inside a face, which it is held to.
    #[test]
    fn the_grain_is_continuous_across_the_edges_of_the_cube_and_at_its_corners() {
        let map = map();
        let (mut worst, mut checked, mut steep) = (0.0f64, 0, 0);
        for (a, b) in across_the_edges(map, 300) {
            let (ga, gb) = (map.grain_at(a), map.grain_at(b));
            let length = crate::distance(ga.slope).max(crate::distance(gb.slope));
            let jump = crate::distance(std::array::from_fn(|k| ga.slope[k] - gb.slope[k]));
            // Relative to the slope where there is one, else (a flat texel) to 0.1.
            worst = worst.max(jump / length.max(0.1));
            assert!((ga.elevation - gb.elevation).abs() < 1e-3, "{ga:?} {gb:?}");
            steep += i32::from(length > 0.1);
            checked += 1;
        }
        assert!(steep > 100 && checked > 3_000, "{steep} {checked}");
        assert!(worst < 1e-3, "{worst}");
    }

    #[test]
    fn the_same_seed_gives_the_same_map_and_another_seed_does_not() {
        let other = WorldMap::generate(SEED + 1, 32);
        let again = WorldMap::generate(SEED, 32);
        assert_eq!(
            again.content_hash(),
            WorldMap::generate(SEED, 32).content_hash()
        );
        assert_ne!(again.content_hash(), other.content_hash());
    }

    /// The hashes of the maps of generator version 13 (#293: the climate and the Biome table, whose
    /// texels hold a Biome, a temperature and a moisture; version 12's (#292) had the canyon's
    /// walls at 120 m, and version 10's (#291: the stream-power erosion, the basin graph's lakes
    /// and the MFD routing) stood through version 11, which had the walls at 250 m; version 9's
    /// were #290's landform model, with its plates and splines, in place of the old noise
    /// continents). Version 8's (#287: the 12 km column and
    /// 25 cm elevation units) were the hashes of the build before its stages were parallel (#264),
    /// until the column changed every height: the parallel build is the serial one's, bit for
    /// bit, and these are what both make now. The last three are at #397's 100 km home radius, 50
    /// and 200 km, where the radius scales the continents, relief and Climate bands; the first four
    /// are the 40 km test Planet. A size that is not a multiple of a piece's rows is in the table so
    /// that pieces start inside a face. The Glaciers (#418, generator 37) moved them all. The Mangrove
    /// coast's shore row (#533, generator 38) moved them all.
    const HASHES: [(u64, u32, i32, u64); 7] = [
        (SEED, 64, TEST_RADIUS, 0x83f7_3357_026d_aae5),
        (SEED, 128, TEST_RADIUS, 0x36bc_11cf_9671_648d),
        (SEED, 256, TEST_RADIUS, 0xa6f4_78ff_301a_d114),
        (7, 100, TEST_RADIUS, 0x014d_d487_3325_37c2),
        (SEED, 100, WORLD_RADIUS, 0x91bc_40e3_d6f2_0040),
        (7, 64, WORLD_RADIUS / 2, 0x1000_2b59_5b62_4e2d),
        (SEED, 64, 2 * WORLD_RADIUS, 0xc05b_307f_f795_16a5),
    ];

    /// The bits of the texels with water near them are the same at any thread count, and are
    /// set exactly where a river's start or a lake is within [`wet_reach`] texels (inside a face).
    #[test]
    fn the_wet_bits_are_the_same_at_1_4_and_all_threads_and_are_where_the_water_is() {
        let m = map();
        let (river, alone) = derived_water(m.size, m.radius, &|i| m.texel_at(i), 1);
        for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
            assert_eq!(
                derived_water(m.size, m.radius, &|i| m.texel_at(i), threads),
                (river.clone(), alone.clone()),
                "{threads} threads"
            );
        }
        assert_eq!(alone, m.wet);
        assert_eq!(river, m.river);
        let n = m.size as i32;
        let wet = |i: i32, j: i32, f: usize| {
            let t = m.texel(f, i as u32, j as u32);
            t.lake != NO_LAKE || m.is_river(f, i as u32, j as u32)
        };
        let (mut set, mut clear) = (0, 0);
        for f in 0..6 {
            let reach = wet_reach(map().radius(), map().size());
            for j in reach..n - reach {
                for i in reach..n - reach {
                    let near = (-reach..=reach)
                        .any(|dj| (-reach..=reach).any(|di| wet(i + di, j + dj, f)));
                    // A texel with water within reach in its face has the bit; one with none in
                    // its face may have it from the next face over.
                    if near {
                        assert!(m.wet_near(f, i as u32, j as u32), "{f} {i} {j}");
                        set += 1;
                    } else {
                        clear += usize::from(!m.wet_near(f, i as u32, j as u32));
                    }
                }
            }
        }
        assert!(set > 100 && clear > 100, "{set} set, {clear} clear");
    }

    /// A river does not stop on dry land: every texel that starts one, and everything downstream
    /// of it along the receivers, is a river texel until the sea, a lake's outlet included (the
    /// dominant receiver of a texel can drain less than the texel does).
    #[test]
    fn a_river_runs_on_from_its_start_along_the_receivers_to_the_sea() {
        let m = map();
        let (mut starts, mut downstream, mut shortfall) = (0, 0, 0);
        for f in 0..6 {
            for j in 0..m.size {
                for i in 0..m.size {
                    let t = m.texel(f, i, j);
                    let river = m.is_river(f, i, j);
                    let start = t.drainage >= m.river_threshold()
                        && t.receiver != NO_RECEIVER
                        && !t.is_ocean();
                    assert!(!start || river, "{f} {i} {j} starts a river and is not one");
                    starts += usize::from(start);
                    downstream += usize::from(river && !start);
                    if river {
                        // Its receiver is a river's texel too, or the sea, or there is none.
                        if let Some((rf, ri, rj)) = (t.receiver != NO_RECEIVER)
                            .then(|| m.neighbour8(f, i, j, usize::from(t.receiver)))
                            .flatten()
                        {
                            let next = m.texel(rf, ri, rj);
                            assert!(
                                m.is_river(rf, ri, rj) || next.is_ocean(),
                                "{f} {i} {j} runs into dry land at {rf} {ri} {rj}"
                            );
                            shortfall += usize::from(next.drainage < t.drainage);
                        }
                    }
                }
            }
        }
        assert!(
            starts > 100 && downstream > 0,
            "{starts} starts, {downstream} downstream"
        );
        eprintln!(
            "{starts} starts, {downstream} texels downstream of one that do not start, {shortfall} edges to a texel that drains less"
        );
    }

    /// The thermal pass's talus follows the land (#383): a cliff in ground that is young stands
    /// where the same cliff in ground that is not is cut down, the heights' sum is the same
    /// (material only moves), and the pass is the same at 1, 4 and all threads.
    #[test]
    fn the_talus_follows_the_land_and_material_only_moves() {
        let size = 64u32;
        let units = unit_radius(TEST_RADIUS);
        let run = (i64::from(units) * 1_570_796 / 1_000_000 / i64::from(size)) as i32;
        // A cliff of 6 runs along the middle of every face (a slope of 6), over a plain.
        let cliff: Vec<i16> = (0..6 * (size as usize).pow(2))
            .map(|k| {
                let (_, i, _) = split(size, k);
                if i >= size / 2 { (6 * run) as i16 } else { 0 }
            })
            .collect();
        let look = Strength::Strong.look();
        let sum = |h: &[i16]| h.iter().map(|&x| i64::from(x)).sum::<i64>();
        let steepest = |h: &[i16]| {
            (0..h.len())
                .map(|k| {
                    let (f, i, j) = split(size, k);
                    let (g, a, b) = step(size, f, i, j, 1);
                    (i32::from(h[k]) - i32::from(h[join(size, g, a, b)])).abs()
                })
                .max()
                .unwrap()
        };
        let run_on = |young: u8, threads: usize| {
            let mut h = cliff.clone();
            let ages = vec![young; h.len()];
            erode(&mut h, size, units, threads, &ages, look, &[]);
            h
        };
        let (plain, young) = (run_on(0, 4), run_on(255, 4));
        assert_eq!(sum(&plain), sum(&cliff));
        assert_eq!(sum(&young), sum(&cliff));
        // The plain's cliff is cut down further than the young ground's, which keeps more of it.
        assert!(
            steepest(&plain) < steepest(&young),
            "{} {}",
            steepest(&plain),
            steepest(&young)
        );
        assert!(steepest(&young) <= 6 * run);
        // Where the two meet, material moves at the greater talus, from either side: the sum holds.
        let mixed: Vec<u8> = (0..cliff.len())
            .map(|k| if split(size, k).2 < size / 2 { 0 } else { 255 })
            .collect();
        let mut h = cliff.clone();
        erode(&mut h, size, units, 4, &mixed, look, &[]);
        assert_eq!(sum(&h), sum(&cliff));
        for threads in [1, machine::threads()] {
            let mut again = cliff.clone();
            erode(&mut again, size, units, threads, &mixed, look, &[]);
            assert_eq!(again, h, "{threads} threads");
        }
    }

    /// The presets are three maps of the one land, with the
    /// young ground steeper the stronger the preset, and each is its own map in the cache's key.
    #[test]
    fn the_presets_steepen_the_land_and_stay_the_same_map_otherwise() {
        let maps = Strength::ALL.map(|s| WorldMap::with_drama(SEED, 128, TEST_RADIUS, 4, s).0);
        let slope_share = |m: &WorldMap, over: f64| {
            let units =
                f64::from(m.radius()) * f64::from(ELEVATION_UNITS_PER_METRE) / VOXELS_PER_METRE;
            let run = units * std::f64::consts::FRAC_PI_2 / f64::from(m.size());
            let (mut land, mut steep) = (0usize, 0usize);
            for (f, i, j, t) in all_texels(m) {
                if t.is_ocean() {
                    continue;
                }
                let rise = (0..4)
                    .map(|side| {
                        let (g, a, b) = m.neighbour(f, i, j, side);
                        (i32::from(t.elevation) - i32::from(m.texel(g, a, b).elevation)).abs()
                    })
                    .max()
                    .unwrap();
                land += 1;
                steep += usize::from(f64::from(rise) / run > over);
            }
            steep as f64 / land as f64
        };
        let shares = maps.each_ref().map(|m| slope_share(m, 0.7));
        assert!(
            shares[0] < shares[1] && shares[1] < shares[2],
            "steeper with each preset: {shares:?}"
        );
        // The sea is the same to within the coast, which the pass moves a few texels.
        let ocean = |m: &WorldMap| all_texels(m).filter(|t| t.3.is_ocean()).count() as i64;
        assert!((ocean(&maps[0]) - ocean(&maps[2])).abs() < 200);
        let hashes = maps.each_ref().map(WorldMap::content_hash);
        assert!(hashes[0] != hashes[1] && hashes[1] != hashes[2]);
        assert_eq!(maps[1].drama(), Strength::Medium);
        // The map every other test makes is the process's (`strong` unless it is set).
        assert_eq!(map().drama(), drama::current());
    }

    /// The slope that the ground's rules read (the bare rock of #383 is cut by it) does not step
    /// across a texel's border: on the steepest ground, the two sides of a line through texel
    /// centres, a thousandth of a texel (a few Voxels at the real map's texel, and under one
    /// at 245 m) apart, differ by what the slope changes in that distance and no more. It was the
    /// gradient of the bilinear elevation, which steps there by what the land rises more in the
    /// next texel than in this one (up to 0.5 on the strong ground), and the rock showed the grid
    /// as squares of a texel. The test also reads that old measure at the same places, so that it
    /// is known to see the step it is about.
    #[test]
    fn the_slope_the_rock_reads_does_not_step_across_a_texel_border() {
        let map = map();
        let size = map.size();
        let mut steep: Vec<(f64, usize, u32, u32)> = all_texels(map)
            .filter(|t| !t.3.is_ocean() && t.1 > 2 && t.2 > 2 && t.1 + 3 < size && t.2 + 3 < size)
            .map(|(f, i, j, _)| {
                let d = map.texel_direction(f, i, j);
                (map.fields_and_blend_at(d).1.slope, f, i, j)
            })
            .collect();
        steep.sort_by(|a, b| {
            b.0.total_cmp(&a.0)
                .then((a.1, a.2, a.3).cmp(&(b.1, b.2, b.3)))
        });
        assert!(
            steep[0].0 > 0.5,
            "the steepest texel has a slope of {}",
            steep[0].0
        );
        let eps = 0.001;
        let chord = f64::from(map.radius()) * std::f64::consts::FRAC_PI_2 / f64::from(size);
        let (mut worst, mut old_worst) = (0.0_f64, 0.0_f64);
        for &(_, f, i, j) in steep.iter().take(300) {
            let (fi, fj) = (f64::from(i), f64::from(j));
            for (a, b) in [
                ((fi - eps, fj + 0.5), (fi + eps, fj + 0.5)),
                ((fi + 0.5, fj - eps), (fi + 0.5, fj + eps)),
                ((fi - eps, fj), (fi + eps, fj)),
                ((fi, fj - eps), (fi, fj + eps)),
            ] {
                let slope =
                    |(x, y): (f64, f64)| map.fields_and_blend_at(map.node_of(f, x, y)).1.slope;
                worst = worst.max((slope(a) - slope(b)).abs());
                // The old measure: the gradient of the bilinear elevation in the cell.
                let gradient = |(x, y): (f64, f64)| {
                    let (x, y) = (x.max(0.0), y.max(0.0));
                    let (ci, cj) = (x.floor() as i32, y.floor() as i32);
                    let (fx, fy) = (x - f64::from(ci), y - f64::from(cj));
                    let e = |di: i32, dj: i32| map.fields_beyond(f, ci + di, cj + dj)[0];
                    let (dx, dy) = (
                        (e(1, 0) - e(0, 0)) * (1.0 - fy) + (e(1, 1) - e(0, 1)) * fy,
                        (e(0, 1) - e(0, 0)) * (1.0 - fx) + (e(1, 1) - e(1, 0)) * fx,
                    );
                    (dx * dx + dy * dy).sqrt() / chord
                };
                old_worst = old_worst.max((gradient(a) - gradient(b)).abs());
            }
        }
        assert!(
            old_worst > 0.05,
            "the old measure steps by {old_worst} at the places: they do not test the step"
        );
        assert!(
            worst < 0.005,
            "the slope steps by {worst} across a texel's border"
        );
    }

    #[test]
    fn the_map_is_the_same_at_1_4_and_all_threads_and_as_the_hashes_hold() {
        let all = machine::threads().max(8);
        let mut report = String::new();
        let mut failed = false;
        for (seed, size, radius, expected) in HASHES {
            let mut alone = None;
            for threads in [1, 4, all] {
                let (map, times) = WorldMap::with_threads(seed, size, radius, threads);
                let actual = map.content_hash();
                if let Some(want) = alone {
                    assert_eq!(actual, want, "threads changed the map at {threads}");
                }
                alone = Some(actual);
                assert_eq!(times.threads, threads);
            }
            let actual = alone.expect("threads ran");
            let mark = if actual == expected {
                ""
            } else {
                " (mismatch)"
            };
            report += &format!("        (0x{seed:x}, {size}, {radius}, {actual:#018x}),{mark}\n");
            failed |= expected != actual;
        }
        assert!(!failed, "map hashes:\n{report}");
    }

    /// The Glaciers on a map fine enough to hold many: the same at 1, 4 and all threads. The maps
    /// of the pinned hashes are too coarse to show much of the stage.
    #[test]
    fn the_glaciers_are_the_same_at_1_4_and_all_threads() {
        let all = machine::threads().max(8);
        let hashes: Vec<(u64, u64)> = [1, 4, all]
            .map(|threads| {
                let (map, _) = WorldMap::with_threads(0x2a, 512, 1_000_000, threads);
                assert!(!map.glaciers().is_empty(), "no Glaciers to compare");
                (map.content_hash(), map.glaciers().content_hash())
            })
            .into();
        assert_eq!(hashes, [hashes[0]; 3], "threads changed the Glaciers");
    }

    /// The past ice age's carving (#418) on the test map: it carves, the same at 1, 4 and all
    /// threads; it only lowers land, never below its floor; more lakes come of it, the routing
    /// keeps its promises on the carved ground, and the build is the same at any thread count.
    #[test]
    fn the_past_ice_only_lowers_land_holds_lakes_and_is_the_same_at_any_thread_count() {
        let all = machine::threads().max(8);
        let (size, radius) = (TEST_MAP_SIZE, TEST_RADIUS);
        let (before, times) = WorldMap::without_past_ice(SEED, size, radius, all);
        assert_eq!((times.ice_carved, times.ice_cirques), (0, 0));
        let heights: Vec<i16> = (0..6 * (size as usize).pow(2))
            .map(|k| before.texel_at(k).elevation)
            .collect();
        let carve = |threads| {
            let mut carved = heights.clone();
            let told = ice::carve(
                &mut carved,
                ice::Setting {
                    seed: SEED,
                    size,
                    radius_voxels: radius,
                    noise_radius: lattice_radius(radius),
                    band_scale: Scaling::of(radius).climate,
                    provinces: before.provinces(),
                    threads,
                },
            );
            assert_eq!(told.heads.len() as u64, told.cirques);
            (carved, told.mask, told.texels, told.heads, told.fjords)
        };
        let alone = carve(1);
        assert_eq!(carve(4), alone, "4 threads");
        assert_eq!(carve(all), alone, "{all} threads");
        let (carved, mask, texels, heads, fjords) = alone;
        let cirques = heads.len();
        println!("{} fjords", fjords.len());
        assert!(
            texels > 0 && cirques > 0,
            "{texels} texels, {cirques} cirques"
        );
        let floor = (ice::FLOOR_METRES * f64::from(ELEVATION_UNITS_PER_METRE)) as i16;
        for (k, (&was, &is)) in heights.iter().zip(&carved).enumerate() {
            assert!(is <= was, "texel {k} rose from {was} to {is}");
            // Only a fjord cuts below the floor or moves the sea.
            if mask[k] != ice::FJORD_MASK {
                assert!(was >= 0 || is == was, "sea texel {k} moved");
                assert!(is >= was.min(floor), "texel {k} carved from {was} to {is}");
            }
            assert!(mask[k] == 0 || is < was, "texel {k} marked and not lowered");
        }
        // A carved wall stands no steeper than its limit towards any of its eight neighbours.
        let metres = |k: usize| {
            let (face, i, j) = split(size, k);
            let at = centre(size, face, i, j);
            at.map(|c| c * f64::from(radius) / brick_store::VOXELS_PER_METRE)
        };
        for k in (0..carved.len()).filter(|&k| mask[k] != 0) {
            for n in ice::around(size, k)
                .into_iter()
                .filter(|&n| n != usize::MAX)
            {
                let (p, q) = (metres(k), metres(n));
                let apart: [f64; 3] = std::array::from_fn(|a| p[a] - q[a]);
                let run = apart.iter().map(|a| a * a).sum::<f64>().sqrt();
                let rise = f64::from(carved[k] - carved[n].max(floor))
                    / f64::from(ELEVATION_UNITS_PER_METRE);
                assert!(
                    rise <= ice::WALL_LIMIT * run,
                    "texel {k}: {rise} m over {run} m"
                );
            }
        }

        let (after, times) = WorldMap::with_threads(SEED, size, radius, all);
        assert!(times.ice_carved > 0);
        // Today's Glaciers on the carved land (#418, slice 3a): some, the same at any threads.
        assert!(times.glaciers.count > 0, "{:?}", times.glaciers);
        println!("{:?}, {} bytes", times.glaciers, after.glaciers().bytes());
        for threads in [1, 4] {
            let (other, told) = WorldMap::with_threads(SEED, size, radius, threads);
            assert_eq!(told.glaciers, times.glaciers, "{threads} threads");
            assert_eq!(other.glaciers(), after.glaciers(), "{threads} threads");
        }
        let without = check_the_routing(&before);
        let with = check_the_routing(&after);
        println!("lakes and lake texels: {without:?} without the ice, {with:?} with it");
        assert!(
            with.0 > without.0,
            "the ice made no lakes: {} without it, {} with it",
            without.0,
            with.0
        );
    }

    /// The blocks give a rectangle of texels the extremes that reading every texel of it gives,
    /// bit for bit: on a face, over its edges and corners, on the blocks' borders, and as wide as
    /// a Guard brick's, which is over a whole face and beyond it.
    #[test]
    fn the_blocks_give_the_extremes_of_every_texel_of_a_rectangle() {
        let map = map();
        let n = map.size() as i32;
        let block = blocks::BLOCK as i32;
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = |below: i32| {
            state = state.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(1);
            ((state >> 33) % below as u64) as i32
        };
        for case in 0..1200 {
            let face = next(6) as usize;
            let mut span = || {
                let (a, b) = match case % 5 {
                    // Anywhere, the edges crossed or not.
                    0 => (next(n + 40) - 20, next(n + 40) - 20),
                    // Small, often across an edge or about a corner.
                    1 => {
                        let a = [-6, n - 6, next(n)][next(3) as usize] + next(8);
                        (a, a + next(12))
                    }
                    // On the blocks' borders, and a texel to each side of them.
                    2 => {
                        let a = next(n / block) * block + next(3) - 1;
                        let b = (next(n / block) + 1) * block + next(3) - 2;
                        (a, b)
                    }
                    // The whole face and its rim.
                    3 => (-next(4), n - 1 + next(4)),
                    // Entirely beyond an edge.
                    _ => {
                        let a = [-9, n + 1][next(2) as usize];
                        (a, a + next(5))
                    }
                };
                (a.min(b), a.max(b))
            };
            let (i, j) = (span(), span());
            let bits = |(low, high): ([f64; 3], [f64; 3])| [low, high].map(|e| e.map(f64::to_bits));
            assert_eq!(
                bits(map.fields_extremes(face, i, j)),
                bits(map.fields_extremes_walked(face, i, j)),
                "face {face}, {i:?} by {j:?}"
            );
        }
    }

    /// The blocks are the same whatever the threads that make them.
    #[test]
    fn the_blocks_are_the_same_at_1_4_and_all_threads() {
        let map = map();
        for threads in [1, 4, machine::threads().max(8)] {
            let mut built = blocks::Blocks::build(map.size(), &|i| Some(map.texel_at(i)), threads)
                .expect("every texel of a map is one");
            built.mark_rivers(&map.river, &|i| map.texel_at(i), threads);
            assert_eq!(&built, map.blocks(), "{threads} threads");
        }
    }

    /// What the routing promises of `map` (#291), checked from its texels alone: every land texel's
    /// receivers lead to the sea, with no cycle, and the water surface never rises along them;
    /// every lake is under a level that is higher than its ground, whose rim is at least that high
    /// all round, and at which it spills over a rim texel. Returns the
    /// lake bodies (of equal level, joined by their eight neighbours) and the texels under them.
    fn check_the_routing(map: &WorldMap) -> (usize, usize) {
        let size = map.size();
        let count = 6 * (size as usize).pow(2);
        let index = |f: usize, i: u32, j: u32| {
            (f * size as usize + j as usize) * size as usize + i as usize
        };
        let texel_of = |k: usize| {
            let (f, rest) = (k / (size as usize).pow(2), k % (size as usize).pow(2));
            (
                f,
                (rest % size as usize) as u32,
                (rest / size as usize) as u32,
            )
        };
        let texels: Vec<Texel> = (0..count)
            .map(|k| {
                let (f, i, j) = texel_of(k);
                map.texel(f, i, j)
            })
            .collect();
        let step = |k: usize, slot: usize| {
            let (f, i, j) = texel_of(k);
            map.neighbour8(f, i, j, slot)
                .map(|(f, i, j)| index(f, i, j))
        };
        // The height of the water or the ground of every texel once the basins are filled to their
        // spill heights, the pits that are no lake (a puddle, or a few texels) included.
        let heights: Vec<i32> = texels.iter().map(|t| i32::from(t.elevation)).collect();
        let surface = {
            let mut surface = vec![0; count];
            let scratch = routing::Scratch::new(count);
            routing::fill(
                &heights,
                grid::Grid::new(size),
                4,
                &scratch,
                &mut surface,
                false,
            );
            surface
        };
        let water = |k: usize| surface[k];
        for (k, t) in texels.iter().enumerate() {
            if t.lake != NO_LAKE {
                assert_eq!(
                    i32::from(t.lake),
                    surface[k],
                    "the lake is at the water's height"
                );
            }
        }
        // Every land texel reaches the sea: 0 not seen, 1 on the path being walked, 2 reaches it.
        let mut state = vec![0u8; count];
        for start in 0..count {
            if texels[start].is_ocean() || state[start] == 2 {
                continue;
            }
            let mut path = vec![start];
            state[start] = 1;
            loop {
                let here = *path.last().unwrap();
                let slot = texels[here].receiver;
                assert_ne!(slot, NO_RECEIVER, "texel {here} is a sink");
                let next = step(here, usize::from(slot)).expect("a receiver is a neighbour");
                assert!(
                    water(next) <= water(here),
                    "the water rises from {} to {} (texel {:?} slot {slot}, ground {} to {}, lakes {} {}, {} drainage, {} to {} neighbours)",
                    water(here),
                    water(next),
                    texel_of(here),
                    texels[here].elevation,
                    texels[next].elevation,
                    texels[here].lake,
                    texels[next].lake,
                    texels[here].drainage,
                    (0..8).filter(|&s| step(here, s).is_some()).count(),
                    (0..8).filter(|&s| step(next, s).is_some()).count()
                );
                if texels[next].is_ocean() || state[next] == 2 {
                    break;
                }
                assert_eq!(state[next], 0, "the receivers cycle at texel {next}");
                state[next] = 1;
                path.push(next);
            }
            for k in path {
                state[k] = 2;
            }
        }
        // The lakes.
        let mut seen = vec![false; count];
        let (mut bodies, mut wet) = (0, 0);
        for start in 0..count {
            let level = texels[start].lake;
            if level == NO_LAKE || seen[start] {
                continue;
            }
            bodies += 1;
            seen[start] = true;
            let mut stack = vec![start];
            let mut spills = false;
            while let Some(k) = stack.pop() {
                wet += 1;
                assert!(
                    level > texels[k].elevation,
                    "the lake is not over its ground"
                );
                for slot in 0..8 {
                    let Some(n) = step(k, slot) else { continue };
                    if texels[n].lake == level {
                        if !seen[n] {
                            seen[n] = true;
                            stack.push(n);
                        }
                    } else {
                        assert_eq!(texels[n].lake, NO_LAKE, "two lake levels touch");
                        assert!(
                            texels[n].elevation >= level,
                            "the lake of level {level} has a rim of {}",
                            texels[n].elevation
                        );
                        spills |= texels[n].elevation == level;
                    }
                }
            }
            assert!(
                spills,
                "the lake of level {level} has no spill texel at its level"
            );
        }
        (bodies, wet)
    }

    #[test]
    fn every_land_texel_drains_to_the_sea_and_every_lake_is_at_its_spill_height() {
        let (bodies, wet) = check_the_routing(map());
        assert!(bodies > 0 && wet > 0, "{bodies} lakes of {wet} texels");
    }

    #[test]
    fn the_routing_holds_on_a_512_map_at_the_real_radius() {
        let map = WorldMap::with_radius(SEED, 512, WORLD_RADIUS);
        let (bodies, wet) = check_the_routing(&map);
        assert!(bodies > 10 && wet > 100, "{bodies} lakes of {wet} texels");
    }

    #[test]
    fn the_routing_and_its_integer_drainage_areas_are_the_same_at_1_4_and_all_threads() {
        let map = map();
        let elevation: Vec<i16> = all_texels(map).map(|(.., t)| t.elevation).collect();
        let all = machine::threads().max(8);
        let first = routing::route(&elevation, SIZE, &area_weights(SIZE, 1), 1);
        for threads in [4, all] {
            let again = routing::route(&elevation, SIZE, &area_weights(SIZE, threads), threads);
            assert_eq!(first.stats, again.stats, "{threads} threads");
            assert_eq!(first.receiver, again.receiver, "{threads} threads");
            assert_eq!(first.flow, again.flow, "{threads} threads");
            assert_eq!(first.drainage, again.drainage, "{threads} threads");
            assert_eq!(first.lake, again.lake, "{threads} threads");
        }
        // And they are what the map holds.
        for (k, (.., t)) in all_texels(map).enumerate() {
            let index = k;
            assert_eq!(
                (t.receiver, t.flow, t.drainage, t.lake),
                (
                    first.receiver[index],
                    first.flow[index],
                    first.drainage[index],
                    first.lake[index]
                )
            );
        }
        assert!(
            first.stats.lakes > 0 && first.stats.sinks == 0,
            "{:?}",
            first.stats
        );
    }

    #[test]
    fn both_erosion_modes_make_the_same_map_at_1_and_4_threads() {
        for mode in [
            ErosionMode::Amplify { steps: 3 },
            ErosionMode::CoarseToFine { coarse: 4, fine: 2 },
        ] {
            let one = WorldMap::with_erosion(SEED, 64, TEST_RADIUS, 1, mode).0;
            let four = WorldMap::with_erosion(SEED, 64, TEST_RADIUS, 4, mode).0;
            assert_eq!(one.content_hash(), four.content_hash(), "{mode:?}");
        }
    }

    #[test]
    fn the_erosion_is_the_same_at_1_2_and_64_threads_with_every_round_shared() {
        // Rounds of two texels or more take the crew, in pieces of three: the parallel branch of
        // the area and the solve on a map that is small.
        let size = 64;
        let landform = landform::build(SEED, size, TEST_RADIUS, 2).0;
        let weights = area_weights(size, 2);
        for mode in [
            ErosionMode::Amplify { steps: 3 },
            ErosionMode::CoarseToFine { coarse: 3, fine: 2 },
        ] {
            let (want, _) = erosion::run(
                &landform.elevation,
                &landform.uplift,
                &landform.hardness,
                size,
                TEST_RADIUS,
                &weights,
                1,
                mode,
            );
            for threads in [1, 2, 64] {
                for share in [
                    routing::Share::DEFAULT,
                    routing::Share { from: 2, piece: 3 },
                    routing::Share { from: 1, piece: 1 },
                ] {
                    let (got, _) = erosion::run_with(
                        &landform.elevation,
                        &landform.uplift,
                        &landform.hardness,
                        size,
                        TEST_RADIUS,
                        &weights,
                        threads,
                        mode,
                        share,
                    );
                    assert!(got == want, "{mode:?}, {threads} threads, {share:?}");
                }
            }
        }
    }

    #[test]
    fn a_canyon_is_found_in_every_direction_at_the_steepest_slope_the_thermal_pass_leaves() {
        // A channel with walls of slope 0.2 (49 m a texel, the thermal pass's limit): along an
        // axis its walls reach `CANYON_WALLS` 3 texels away, and no axis wall of 2 texels could
        // (#291 review: the first reach found canyons along the diagonals only).
        let size = 64u32;
        let wall = units(49.0);
        let channel = |across: &dyn Fn(i32, i32) -> i32| -> Vec<i16> {
            let mut heights = vec![0i16; 6 * (size as usize).pow(2)];
            for j in 0..size as i32 {
                for i in 0..size as i32 {
                    heights[(j as usize) * size as usize + i as usize] =
                        (across(i - 32, j - 32) * wall).clamp(0, 30_000) as i16;
                }
            }
            heights
        };
        let at = (32 * size + 32) as usize;
        for (name, heights) in [
            ("along j", channel(&|di, _| di.abs())),
            ("along i", channel(&|_, dj| dj.abs())),
            ("along the diagonal", channel(&|di, dj| (di - dj).abs() / 2)),
            (
                "along the other diagonal",
                channel(&|di, dj| (di + dj).abs() / 2),
            ),
        ] {
            assert_eq!(
                reclassify(&heights, size, at, Family::Plains, CANYON_DRAINAGE, 10),
                Family::Canyon,
                "a channel {name}"
            );
            assert_eq!(
                reclassify(&heights, size, at, Family::Plains, VALLEY_DRAINAGE, 10),
                Family::Valley,
                "a channel {name}, with less drained"
            );
            assert_eq!(
                reclassify(&heights, size, at, Family::Plains, 0, 10),
                Family::Plains,
                "a channel {name}, with nothing drained"
            );
        }
        // Walls of 2 texels (98 m), at the steepest slope, are not a canyon.
        let shallow = channel(&|di, _| di.abs().min(2));
        assert_ne!(
            reclassify(&shallow, size, at, Family::Plains, CANYON_DRAINAGE, 10),
            Family::Canyon
        );
    }

    #[test]
    fn about_half_the_planets_area_is_ocean() {
        let map = map();
        let weights = area_weights(SIZE, 4);
        let (mut ocean, mut all) = (0u64, 0u64);
        for (_, i, j, texel) in all_texels(map) {
            let weight = u64::from(weights[(j * SIZE + i) as usize]);
            all += weight;
            if texel.is_ocean() {
                ocean += weight;
            }
        }
        let percent = ocean as f64 * 100.0 / all as f64;
        assert!((50.0..=60.0).contains(&percent), "{percent}% ocean");
    }

    #[test]
    fn peaks_reach_about_eight_kilometres_and_trenches_about_four() {
        let elevations: Vec<i16> = all_texels(map()).map(|(.., t)| t.elevation).collect();
        let (low, high) = (
            *elevations.iter().min().unwrap(),
            *elevations.iter().max().unwrap(),
        );
        // Units of 25 cm: 32,000 is 8 km. Erosion may shave the highest peak a little. The test
        // Planet's two giants are the prototype's 4.7 km (a Planet of 320 km reaches 6.7 to 8 km,
        // `docs/terrain.md`), so it is 24,808 here, 6.2 km.
        assert!((22_400..=32_000).contains(&high), "highest {high}");
        // The test Planet (a eighth of the radius) has few trenches: its deepest is -13,409 here.
        assert!((-16_000..=-13_000).contains(&low), "lowest {low}");
    }

    #[test]
    fn erosion_cuts_the_slopes_and_the_collision_belts_raise_the_high_ground() {
        // Stream power carries the land to the sea, so the Planet's total height is not kept (the
        // thermal erosion alone kept it, before #291); what it does is cut the slopes and the
        // valleys' walls, and raise the belts where plates collide.
        let map = map();
        let (mut cut, mut raised) = (Vec::new(), Vec::new());
        for (.., t) in all_texels(map) {
            if t.is_ocean() {
                continue;
            }
            match t.erosion.cmp(&0) {
                std::cmp::Ordering::Greater => cut.push(i32::from(t.elevation)),
                std::cmp::Ordering::Less => raised.push(i32::from(t.elevation)),
                std::cmp::Ordering::Equal => {}
            }
        }
        // The belts raise 278 texels of this map above where the plates put them on the
        // 4096-texel wave 1 map (#417; 376 before): the bound is that less a quarter.
        assert!(
            cut.len() > 1000 && raised.len() > 200,
            "{} cut, {} raised",
            cut.len(),
            raised.len()
        );
        let mean = |v: &[i32]| v.iter().map(|&h| i64::from(h)).sum::<i64>() / v.len() as i64;
        // The raised land is the belts' high ground, and the cut land the lower slopes round it.
        assert!(
            mean(&raised) > mean(&cut),
            "cut land averages {}, raised {}",
            mean(&cut),
            mean(&raised)
        );
    }

    /// The area of the map (by the texels' weights) that each Biome covers, and of the land and the
    /// sea.
    fn biome_areas(map: &WorldMap) -> (Vec<f64>, f64, f64) {
        let mut area = vec![0.0; biomes::table().len()];
        let (mut land, mut sea) = (0.0, 0.0);
        for (_, i, j, t) in all_texels(map) {
            let w = map.texel_area(i, j);
            area[usize::from(t.biome.0)] += w;
            if t.is_ocean() {
                sea += w;
            } else {
                land += w;
            }
        }
        (area, land, sea)
    }

    #[test]
    fn every_biome_occurs_and_none_takes_over_a_quarter_of_the_land() {
        let map = map();
        let table = biomes::table();
        let (area, land, sea) = biome_areas(map);
        for id in table.ids() {
            let row = table.get(id);
            let ocean = row.family == Family::Ocean;
            let share = area[usize::from(id.0)] / if ocean { sea } else { land };
            assert!(share > 0.0, "{} does not occur", row.name);
            assert!(
                ocean || share <= 0.25,
                "{} is {:.1}% of the land",
                row.name,
                100.0 * share
            );
        }
    }

    #[test]
    fn a_texel_has_the_biome_its_family_and_climate_choose_and_the_climate_follows_latitude() {
        let map = map();
        let table = biomes::table();
        for (face, i, j, texel) in all_texels(map) {
            let row = table.get(texel.biome);
            assert_eq!(texel.is_ocean(), row.family == Family::Ocean);
            assert_eq!(
                biomes::stand_in(texel.family),
                row.family,
                "{:?} {}",
                texel.family,
                row.name
            );
            assert_eq!(
                texel.biome,
                table.choose(
                    texel.family,
                    -i32::from(texel.elevation),
                    texel.temperature,
                    texel.moisture
                )
            );
            if texel.is_ocean() {
                assert_eq!(texel.moisture, biomes::moisture_byte(0.5));
                // Sea ice only on a polar sea.
                if row.sea_ice {
                    assert!(centre(SIZE, face, i, j)[1].abs() > 0.6, "{}", row.name);
                }
            }
        }
        // The equator is hot and the poles are cold: the sea's temperature, which has no height in
        // it, is the latitude's up to the noise (15% of 60 degrees each way at the most).
        let slack = climate::TEMPERATURE_NOISE + 1.0;
        for (face, i, j, texel) in all_texels(map).filter(|(.., t)| t.is_ocean()) {
            let sine = centre(SIZE, face, i, j)[1];
            let t = biomes::temperature_celsius(texel.temperature);
            assert!((t - climate::sea_level_temperature(sine)).abs() <= slack);
        }
    }

    #[test]
    fn a_range_that_crosses_climates_changes_biome_along_its_length_and_a_tropical_summit_is_snow()
    {
        let table = biomes::table();
        // On the map: the range's land holds all the range Biomes that the climate allows, from the
        // jungle at the foot of the equatorial range to the snow of its top.
        let map = map();
        let range: std::collections::BTreeSet<BiomeId> = all_texels(map)
            .filter(|(.., t)| t.family == Family::Range)
            .map(|(.., t)| t.biome)
            .collect();
        assert!(range.len() >= 2, "{range:?}");
        // Along one range the Biome changes with the latitude: the same ground height at the
        // equator and at 60 degrees falls in different Biomes, and so does the same place high and
        // low (the lapse rate), at a moisture where nothing else decides.
        let with = |sine: f64, metres: f64, moisture: f64| {
            let t = biomes::temperature_byte(climate::temperature(sine, metres));
            table.choose(Family::Range, 0, t, biomes::moisture_byte(moisture))
        };
        let at = |sine: f64, metres: f64| with(sine, metres, 0.7);
        let along: std::collections::BTreeSet<BiomeId> =
            (0..=10).map(|k| at(f64::from(k) / 10.0, 1500.0)).collect();
        assert!(along.len() >= 3, "{along:?}");
        assert_ne!(at(0.0, 500.0), at(0.0, 3500.0));
        // The snowline is about 5 km at the equator: an 8 km tropical summit is above it and is
        // the cold range Biome, snow over ice; its foot is not.
        let glacial = table.find("Glacial peaks").unwrap();
        assert_eq!(with(0.0, 8000.0, 0.4), glacial);
        assert_ne!(with(0.0, 300.0, 0.4), glacial);
        assert_eq!(table.get(glacial).surface, Material(14));
    }

    #[test]
    fn the_climate_is_the_same_at_1_4_and_all_threads() {
        let heights: Vec<i16> = all_texels(map()).map(|(.., t)| t.elevation).collect();
        let sum = |threads: usize| {
            let grid = climate::Grid::build(&|i| heights[i], SIZE, TEST_RADIUS, threads, 1.0);
            let (rows, cols) = grid.shape();
            // Every cell's moisture, bit for bit.
            (0..rows * cols)
                .map(|k| {
                    let (r, c) = (k / cols, k % cols);
                    let sine = -1.0 + (r as f64 + 0.5) * 2.0 / rows as f64;
                    let t = (c as f64 + 0.5) * 4.0 / cols as f64;
                    grid.at(climate::direction(sine, t)).to_bits()
                })
                .fold(0u64, |h, b| h.rotate_left(7) ^ b)
        };
        assert_eq!(sum(1), sum(4));
        assert_eq!(sum(1), sum(machine::threads().max(16)));
    }

    #[test]
    fn the_crystal_country_is_rare_but_present() {
        let map = map();
        let total = 6 * (SIZE * SIZE) as usize;
        let count = all_texels(map)
            .filter(|(.., t)| t.extra.contains(Extra::CRYSTALS))
            .count();
        assert!((total / 200..total / 5).contains(&count), "{count}");
    }

    #[test]
    fn a_texel_centre_is_located_in_its_own_texel() {
        let size = 64;
        for face in 0..6 {
            for (i, j) in [(0, 0), (63, 0), (0, 63), (63, 63), (7, 40), (32, 31)] {
                let direction = centre(size, face, i, j);
                assert_eq!(locate(size, direction), (face, i, j));
                // Any length of the same ray is the same texel.
                assert_eq!(locate(size, direction.map(|d| d * 37.5)), (face, i, j));
            }
        }
    }

    #[test]
    fn a_direction_is_sampled_whatever_its_length_and_a_cube_corner_lands_on_a_face_corner() {
        let map = map();
        assert_eq!(map.sample([0.2, 0.9, -0.1]), map.sample([2.0, 9.0, -1.0]));
        assert_eq!(map.locate([0.2, 0.9, -0.1]).0, 2);
        // Ties go to the lowest face, which is +x, and the corner is its (0, size - 1) texel.
        let last = SIZE - 1;
        assert_eq!(map.locate([1.0, 1.0, 1.0]), (0, 0, last));
        // The two faces meeting it there each hold a corner texel as well.
        let beside = [0, 3].map(|side| step(SIZE, 0, 0, last, side));
        assert_ne!(beside[0].0, beside[1].0);
        for (face, i, j) in beside {
            assert!(face != 0 && [0, last].contains(&i) && [0, last].contains(&j));
        }
    }

    #[test]
    fn elevation_is_continuous_across_face_edges_and_cube_corners() {
        let map = map();
        // Pairs of cube points a hair either side of an edge between two faces, and of the
        // corner (1, 1, -1) where three faces meet, which are 1e-7 of a face apart.
        let e = 1e-7;
        let pairs = [
            ([1.0, 0.3, -1.0 + e], [1.0 - e, 0.3, -1.0]),
            ([1.0, -0.77, -1.0 + e], [1.0 - e, -0.77, -1.0]),
            ([0.4, 1.0, 1.0 - e], [0.4, 1.0 - e, 1.0]),
            ([1.0, 1.0 - e, -1.0 + e], [1.0 - e, 1.0, -1.0 + e]),
            ([1.0 - e, 1.0, -1.0 + e], [1.0 - e, 1.0 - e, -1.0]),
            ([1.0, 1.0 - e, -1.0 + e], [1.0 - e, 1.0 - e, -1.0]),
        ];
        for (a, b) in pairs {
            assert_ne!(map.locate(a).0, map.locate(b).0, "{a:?} {b:?} share a face");
            let (a, b) = (map.elevation_at(a), map.elevation_at(b));
            assert!((a - b).abs() < 0.5, "{a} {b}");
        }
    }

    #[test]
    fn interpolated_elevation_is_the_texel_elevation_at_its_centre_and_between_at_an_edge() {
        let map = map();
        let warp = map.warp();
        let (face, i, j) = (2, 100, 37);
        let here = map.texel(face, i, j).elevation_voxels();
        // The map is read at the place the shared warp moves a direction to (#417): a place
        // that the warp moves to the texel's centre reads that texel's elevation.
        let centre_at = centre(SIZE, face, i, j);
        let place = warp.inverse_direction(centre_at, 1.0);
        assert!((map.elevation_at(place) - here).abs() < 0.01);
        // The point halfway between two texel centres, in the cube coordinates the texels
        // are evenly spaced in, is their mean.
        let cube = map.node_of(face, f64::from(i) + 0.5, f64::from(j));
        let mean = (here + map.texel(face, i + 1, j).elevation_voxels()) / 2.0;
        let place = warp.inverse_direction(cube, 1.0);
        assert!((map.elevation_at(place) - mean).abs() < 0.01);
    }

    #[test]
    fn an_elevation_cell_gives_the_bits_elevation_at_does_and_nothing_outside_it() {
        let map = map();
        let e = 1e-4;
        // Around a texel centre (its cell's corner), a face edge and a cube corner.
        for around in [
            map.texel_direction(1, 100, 60),
            map.texel_direction(2, 255, 3),
            map.texel_direction(4, 0, 0),
            [1.0, 1.0, 1.0],
        ] {
            let at = |s: f64, t: f64| [around[0] + e * s, around[1] + e * t, around[2] - e * s];
            let steps = [-3.0, -1.0, 0.0, 0.5, 2.0, 3.0];
            let mut inside = 0;
            for &(s, t) in &[(0.1, 0.1), (0.2, 0.3), (0.7, 0.1)] {
                let Some(cell) = map.elevation_cell(&[at(s, t), at(s + 0.01, t + 0.01)]) else {
                    continue;
                };
                for &a in &steps {
                    for &b in &steps {
                        let direction = at(a, b);
                        let mut cache = WarpCache::default();
                        if let Some(fields) = cell.fields_at(map, direction, 1.0, &mut cache) {
                            inside += 1;
                            assert_eq!(fields, map.fields_at_sized(direction, 1.0, &mut cache));
                            assert_eq!(
                                fields.elevation.to_bits(),
                                map.elevation_at(direction).to_bits()
                            );
                        }
                    }
                }
            }
            assert!(inside > 0, "{around:?}");
        }
        // Directions in different cells have no cell.
        assert!(
            map.elevation_cell(&[
                map.texel_direction(1, 100, 60),
                map.texel_direction(1, 103, 60)
            ])
            .is_none()
        );
    }

    #[test]
    fn a_texel_direction_is_in_its_own_texel() {
        let map = map();
        for (face, i, j) in [(0, 0, 0), (3, 255, 0), (5, 17, 200), (2, 128, 128)] {
            assert_eq!(map.locate(map.texel_direction(face, i, j)), (face, i, j));
        }
    }

    #[test]
    fn the_elevation_range_of_some_directions_holds_the_elevation_of_every_direction_between() {
        let map = map();
        let e = 1e-3;
        // Directions scattered around a texel centre, a face edge and a cube corner.
        for around in [
            map.texel_direction(1, 100, 60),
            map.texel_direction(2, 255, 3),
            map.texel_direction(4, 0, 0),
            [1.0, 1.0, 1.0],
        ] {
            let at = |s: f64, t: f64| [around[0] + e * s, around[1] + e * t, around[2] - e * s];
            let corners = [at(-2.0, -2.0), at(2.0, -2.0), at(-2.0, 2.0), at(2.0, 2.0)];
            let (low, high) = map.elevation_range(&corners);
            assert!(low <= high);
            for k in 0..25 {
                let p = at(f64::from(k % 5) - 2.0, f64::from(k / 5) - 2.0);
                let elevation = map.elevation_at(p);
                assert!(
                    (low..=high).contains(&elevation),
                    "{low} {elevation} {high}"
                );
            }
        }
        // Directions on different faces say nothing about where, and so cover the whole map.
        let (low, high) = map.elevation_range(&[[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0]]);
        assert!(low <= -f64::from(TRENCH) && high >= f64::from(PEAK));
        // Within one cell the bounds are tight: a hair's breadth of directions is a hair's
        // breadth of elevations, though the texels around differ by much more.
        let near = |s: f64| {
            // The middle of the cell between four texel centres.
            let (p, q) = (
                map.texel_direction(3, 40, 40),
                map.texel_direction(3, 41, 41),
            );
            let c = [0, 1, 2].map(|k| p[k] + q[k]);
            [c[0] + 1e-7 * s, c[1], c[2] - 1e-7 * s]
        };
        let (low, high) = map.elevation_range(&[near(-1.0), near(1.0)]);
        assert!(high - low < 0.02, "{low} {high}");
        assert!(low <= map.elevation_at(near(0.0)) && map.elevation_at(near(0.0)) <= high);
        // At a texel's centre the range is that of a cell, which is among the texels around it.
        let centre = map.texel_direction(0, 100, 100);
        let (low, high) = map.elevation_range(&[centre]);
        let here = map.elevation_at(centre);
        assert!(low <= here + 1e-9 && here <= high + 1e-9);
        let all: Vec<f64> = (0..9)
            .map(|k| map.texel(0, 99 + k % 3, 99 + k / 3).elevation_voxels())
            .collect();
        assert!(low >= all.iter().copied().fold(f64::INFINITY, f64::min) - 1e-9);
        assert!(high <= all.iter().copied().fold(f64::NEG_INFINITY, f64::max) + 1e-9);
    }

    #[test]
    fn texels_are_within_a_factor_of_two_of_each_other_in_area() {
        let weights = area_weights(SIZE, 4);
        let (min, max) = (weights.iter().min().unwrap(), weights.iter().max().unwrap());
        assert!(f64::from(*max) / f64::from(*min) < 2.2, "{min} {max}");
    }

    #[test]
    fn the_spawn_falls_back_step_by_step_and_always_exists() {
        // Every land texel forced to the Range family at 100 m: no valley or plains land is
        // in the height band, so step 2 (no Biome) is used and the Spawn is still on land.
        let mut map = WorldMap::with_radius(SEED, 64, TEST_RADIUS);
        for texel in map.owned_texels_mut() {
            if texel.elevation >= SEA_LEVEL {
                texel.family = Family::Range;
                texel.elevation = units(100.0) as i16;
            }
        }
        let map = install_spawn(map, 4);
        assert_eq!(map.spawn().step, SpawnStep::NoBiome);
        assert!(map.elevation_at(map.spawn().direction) >= 0.0);

        // Every land texel at 500 m, above the height band: step 3 (no height band), on land.
        let mut map = WorldMap::with_radius(SEED, 64, TEST_RADIUS);
        for texel in map.owned_texels_mut() {
            if texel.elevation >= SEA_LEVEL {
                texel.elevation = units(500.0) as i16;
            }
        }
        let map = install_spawn(map, 4);
        assert_eq!(map.spawn().step, SpawnStep::NoHeight);
        assert!(map.elevation_at(map.spawn().direction) >= 0.0);

        // A map with no land at all: the highest ground (step 5).
        let mut map = WorldMap::with_radius(SEED, 64, TEST_RADIUS);
        for texel in map.owned_texels_mut() {
            texel.elevation = -units(100.0) as i16;
        }
        let map = install_spawn(map, 4);
        assert_eq!(map.spawn().step, SpawnStep::Highest);
        assert!(map.spawn().direction.iter().all(|c| c.is_finite()));
    }

    #[test]
    fn stepping_across_a_cube_edge_lands_beside_the_texel_and_can_be_undone() {
        let size = 16;
        let spacing = 2.0 / f64::from(size);
        for face in 0..6 {
            for i in 0..size {
                for j in 0..size {
                    for side in 0..4 {
                        let (f, a, b) = step(size, face, i, j, side);
                        let here = centre(size, face, i, j);
                        let there = centre(size, f, a, b);
                        let distance = (0..3)
                            .map(|k| {
                                let d = here[k] - there[k];
                                d * d
                            })
                            .sum::<f64>();
                        assert!(
                            distance.sqrt() < 2.0 * spacing,
                            "{face} {i},{j} side {side}: {f} {a},{b}"
                        );
                        assert!(
                            (0..4).any(|back| step(size, f, a, b, back) == (face, i, j)),
                            "{face} {i},{j} side {side} is not undone"
                        );
                    }
                }
            }
        }
    }
}
