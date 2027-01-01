//! The real Planet: 320 km in radius, made brick by brick from the [`WorldMap`] (the radius is the
//! map's, a value, and [`WORLD_RADIUS`] its default).
//!
//! The world map gives the surface (an elevation and a biome per texel); this module gives what
//! lies above and below it, and the detail of the surface itself, which is finer than a texel
//! (`crate::detail`: the ground is the map's elevation plus the detail, up to 20 m). From the
//! sky down, a Voxel is:
//! - **air**, or **water** if it is below sea level (static until Fluids), frozen to a thin
//!   sea ice at the top in polar seas;
//! - one of the **strata** of the Biome of the column for [`STRATA_DEPTH`] Voxels below the
//!   ground, the topmost being the Biome's surface Material (the sea floor has strata of its
//!   own), where the Biomes of the map's texels blend at their borders, and steep ground shows
//!   its bedrock, the snowline its snow, a river's banks their Material and a warm shelf its reef
//!   (`surface`, #294);
//! - **deep rock**, below the strata, and
//! - the glowing **molten core**, within a fifth of the radius of the centre.
//!
//! **Caves** (see `crate::caves`) are carved out of the strata and the deep rock under land,
//! less than 300 m below the ground: tunnels and chambers at most 8 m across, in systems that
//! reach 1 km, some of which open to the surface. They are made on demand from the seed, cube by
//! cube. They are a carving **Formation** kind (`crate::formation`, ADR 0012: a place is solid when
//! it is under the Relief or inside an added Formation, and not inside a carved one), and the one
//! thing that makes a Voxel air that the ground does not, so the ground's bounds on a brick
//! (below) decide a brick only where the Formations have no shape near it: the standing kinds of
//! #302 add and carve, and the caves' tubes carve.
//!
//! The lowest the ground gets is [`TRENCH`] and the detail below sea level, so everything within
//! [`Planet::interior_radius`] of the centre is core or deep rock whatever the world map says. That is
//! most of the Planet, and its bricks are uniform: one flag each, not memory. Only the bricks
//! near the ground need their Voxels evaluated, and most of those are decided by bounds on the
//! ground's height under them (see [`Planet::brick`]).
//!
//! Materials are named here by id constant, and a test checks each against the data file, which
//! is never read at run time: the output depends on these numbers and `GENERATOR_VERSION`, not
//! on what the data file calls a Material.

use crate::parts::{self, Part};
use std::cell::OnceCell;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

mod cliff_vines;
mod columns;
mod crystals;
mod far_mix;
#[cfg(test)]
mod far_tests;
mod filled;
use filled::fill_fixed;
pub mod levers;
pub mod plain;
pub(crate) mod spawn;
mod surface;
mod tiles;
mod trees;
mod water;

pub use crystals::{
    ACCENT_SHARE, CAVE_CHANCE, CAVE_SPACING, CrystalSite, GROUND_CHANCE, HUE_NAMES, HUES,
    MAX_LEVEL as CRYSTAL_MAX_LEVEL, MAX_PRISM_LENGTH, MIN_PRISM_LENGTH, Place,
    REACH as CRYSTAL_REACH, Room, SITE_CELL, SUN_FACING_MIN, SUN_OPENNESS_MIN, SUN_SLOPE, Sunlit,
    Wall,
};
pub(crate) use filled::Stand as GroundStand;
pub use spawn::{
    SCORE_LANDMARK, SCORE_RANGE, SCORE_WATER, SPAWN_BIOMES, SafetyRule, Spawn, SpawnStep, View,
};
pub(crate) use tiles::Held as GroundTile;

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickSource, BrickStore, Material, VOXELS_PER_METRE, VoxelCoord,
    VoxelMask, WaterEntry,
};
use brick_store::{FarBricks, mix};

/// Adds Voxel `at` (its index in the brick) to `material`'s mask in `masks`, keeping the
/// Materials in first-use order so that filling them preserves the brick's palette order.
fn add_mask(masks: &mut Vec<(Material, VoxelMask)>, at: usize, material: Material) {
    let mask = match masks.iter_mut().find(|(m, _)| *m == material) {
        Some((_, mask)) => mask,
        None => {
            masks.push((material, [0; 8]));
            &mut masks.last_mut().expect("just pushed").1
        }
    };
    mask[at / 64] |= 1 << (at % 64);
}

pub use crate::SOIL;
use crate::biomes::{self, BiomeId, SNOW_DEPTH};
use crate::caves::{self, Caves, Tube};
use crate::cost::ExtraCost;
use crate::detail::{self, Detail};
use crate::formation::{self, Carver, Effect, Formations, Kind};
use crate::rivers::{self, Near};
use crate::strata::{self, Strata};
use crate::world_map::glacier;
use crate::world_map::{
    Blend, ElevationCell, FieldRange, Fields, GroundSet, Relief, SEA_LEVEL, WORLD_RADIUS, WorldMap,
    voxels,
};
use crate::{Corners, distance, par_bricks};
use surface::{Column, Cover, Mixer};
pub use surface::{REEF, SNOWLINE};
pub use trees::{
    BAND as RIPARIAN_BAND, BARK, BARK_MATERIALS, BLADE_REACH, BLUE_FLOWERS, BRIGHT_GRASS,
    BROWN_CAP, BUSH_MAX_LEVEL, CACTUS, COARSE_CACHE_MEMORY, CONIFER_NEEDLES, COVER_DENSITY,
    COVER_DOWN_REACH, COVER_KINDS, COVER_MATERIALS, COVER_MAX_LEVEL, COVER_SIDE_REACH,
    COVER_UP_REACH, CoarseBudget, DEEP_GRASS, DOWN_REACH as PLANT_DOWN_REACH, DRY_GRASS_TUFT,
    DRY_LEAVES, FERN, GIANT_DOWN_REACH, GIANT_SIDE_REACH, GIANT_UP_REACH, GRASS_TIP, GRASS_TUFT,
    Grove, HollowRoom, JUNGLE_LEAVES, KELP_MEMORY, KELP_WATER, KIND_NAMES as PLANT_KINDS,
    Kind as PlantKind, LEAF_MATERIALS, LEAVES, MAX_LEVEL as PLANT_MAX_LEVEL, MIDDLE_MAX_LEVEL,
    MIDDLE_UP_REACH, MUSHROOM_STEM, PINK_FLOWERS, PlantSite, RED_CAP, SAVANNA_LEAVES, SEAGRASS_BED,
    SIDE_REACH as PLANT_SIDE_REACH, SITE_CELL as PLANT_SITE_CELL, STRAW_GRASS, STRAW_TIP,
    SiteCacheMemory, UP_REACH as PLANT_UP_REACH, WHITE_FLOWERS, WOOD, YELLOW_FLOWERS,
    coarse_cache_bytes, site_cache_bytes,
};
pub(crate) use trees::{Mode, is_plant_kind};

/// The last level with the Plants' shapes on the smallest machine (see
/// [`levers::Levers`]): levels 0 to 2, Voxels up to 4 times the finest. Measured on the
/// low-end profile: 4 is 431 s for the cold fill and does not settle after a flight, 2 is 265 s and
/// settles (`docs/perf/resource-audit.md`).
pub const PLANT_LEVELS_FLOOR: usize = 2;

/// The lowest mip level whose bricks are made in two passes (#431): the ground ([`Planet::terrain`])
/// first, which the loader holds and draws, and then the Plants ([`Planet::plant_layer`]) as a
/// second job which rewrites the brick, and is bit-identical to the one-pass brick. From the warm
/// `plant_level_cost` numbers (with/without Plants): level 5 is 645/569 µs (1.13×), level 6
/// 560/405 (1.38×), level 7 999/418 (2.39×), level 8 3050/340 (8.97×), and the share of the brick
/// that is Plants only pays back where the ground is cheap and the Plants are most of the cost.
pub const PLANT_PASS_FROM: usize = 7;

pub const GRASSY_SOIL: Material = Material(3);
pub const CLAY: Material = Material(4);
pub const GRAVEL: Material = Material(5);
pub const SAND: Material = Material(6);
pub const SANDSTONE: Material = Material(7);
pub const LIMESTONE: Material = Material(8);
pub const SHALE: Material = Material(9);
pub const GRANITE: Material = Material(10);
pub const BASALT: Material = Material(11);
pub const OBSIDIAN: Material = Material(12);
pub const DEEP_ROCK: Material = Material(13);
pub const SNOW: Material = Material(14);
pub const ICE: Material = Material(15);
/// The ice of a Glacier (#418): packed ice, which is not seen through.
pub const GLACIER_ICE: Material = Material(65);
/// A Glacier's blue ice under its surface, and the dark rubble that lies on it.
pub const BLUE_ICE: Material = Material(214);
pub const MORAINE: Material = Material(213);
/// How far under the ground no Formation hollows the ground beneath a Glacier, in metres.
const UNDER_ICE_M: f64 = 4.0;
/// The metres under a Glacier's top where the ice turns blue, the depth of the rubble on it, and
/// the thickness under which the ice at its edge is covered in rubble, and how far noise moves
/// that.
const ICE_SKIN_M: f64 = 1.2;
const RUBBLE_DEPTH_M: f64 = 0.5;
const RUBBLE_THICK_M: [f64; 2] = [7.0, 3.0];
/// The same on a cirque's Glacier, which is thin all over: only under about 3 m.
const BOWL_RUBBLE_THICK_M: [f64; 2] = [2.5, 1.0];
/// The one Material of the terrain that gives off light.
pub const MOLTEN_CORE: Material = Material(16);
pub const WATER: Material = brick_store::WATER_MATERIAL;

/// The molten core's share of the radius: a fifth (3.2 km of 16 km, 64 km of 320 km). It scales
/// with the Planet, as the core of a bigger one would.
const MOLTEN_SHARE: i32 = 5;
/// Thickness of the strata, in Voxels: 48 m. Deep rock lies below.
pub const STRATA_DEPTH: i32 = voxels(48.0);

/// The Relief's reach, in Voxels, rounded up: how far it moves the ground from the map's, the
/// detail and the beds' step on it (#418).
const DETAIL_REACH: i32 = detail::REACH as i32 + 1 + strata::STEP_REACH as i32;
/// The most the Relief lowers the ground, in Voxels: without the ridged layer, which only raises it.
const DETAIL_REACH_DOWN: i32 = detail::REACH_DOWN as i32 + 1 + strata::STEP_REACH as i32;

/// Radius of the molten core of a Planet of `radius` Voxels, in Voxels.
pub const fn molten_radius(radius: i32) -> i32 {
    radius / MOLTEN_SHARE
}

/// Radius inside which a Voxel of a Planet of `radius` Voxels is core or deep rock whatever the
/// world map says: below even the lowest ground's strata.
pub const fn interior_radius(radius: i32) -> i32 {
    interior_radius_for(radius, Relief::DEFAULT)
}

/// [`interior_radius`] for a ground that goes as low as `relief` says (#242).
pub const fn interior_radius_for(radius: i32, relief: Relief) -> i32 {
    radius - relief.trench - DETAIL_REACH_DOWN - STRATA_DEPTH
}

/// Every Voxel of a Planet of `radius` Voxels is within this many Voxels of its centre: sea
/// level's radius plus the highest its ground goes, and the crystals that can stand on it (#204).
/// Nothing is generated beyond it, so a ray need not be walked further.
pub const fn max_radius(radius: i32) -> i32 {
    max_radius_for(radius, Relief::DEFAULT)
}

/// [`max_radius`] for a ground that goes as high as `relief` says (#242).
pub const fn max_radius_for(radius: i32, relief: Relief) -> i32 {
    let reach = if crystals::REACH > trees::GIANT_UP_REACH {
        crystals::REACH
    } else {
        trees::GIANT_UP_REACH
    };
    radius + relief.peak + DETAIL_REACH + reach as i32 + 1
}

/// The default Planet's [`max_radius`].
pub const MAX_RADIUS: i32 = max_radius(WORLD_RADIUS);

/// What a Planet's radius says of it, in Voxels from the centre.
#[derive(Clone, Copy, Debug)]
struct Shape {
    /// Sea level.
    sea: f64,
    molten: i32,
    interior: i32,
    max: i32,
}

impl Shape {
    fn new(radius: i32, relief: Relief) -> Shape {
        Shape {
            sea: f64::from(radius) + f64::from(SEA_LEVEL),
            molten: molten_radius(radius),
            interior: interior_radius_for(radius, relief),
            max: max_radius_for(radius, relief),
        }
    }

    /// The interior's layers, innermost first, as (outer radius in Voxels, Material).
    fn layers(&self) -> [(i32, Material); 2] {
        [(self.molten, MOLTEN_CORE), (self.interior, DEEP_ROCK)]
    }

    /// The interior's Material at `radius` Voxels from the centre, if it is within the interior.
    fn interior(&self, radius: f64) -> Option<Material> {
        (self.layers().iter())
            .find(|&&(outer, _)| radius <= f64::from(outer))
            .map(|&(_, material)| material)
    }

    /// Whether the brick at `coord` of mip `level` is wholly in the interior, which is solid all
    /// the way down.
    fn inside_interior(&self, level: usize, coord: BrickCoord) -> bool {
        coord.within_ball_at(level, self.interior)
    }
}

/// Thickness of the ice on the top of polar seas, those whose Biome row has `sea_ice`, in Voxels:
/// 60 cm.
const ICE_THICKNESS: f64 = voxels(0.6) as f64;

/// An upper bound on how far a Voxel of a brick is from the middle of its Voxels: the Voxels are
/// at their minimum corners, 0 to 7 from the brick's origin, so the true figure is
/// 3.5 * sqrt(3) = 6.06.
const REACH: f64 = 6.5;

/// Slack, in Voxels, so that rounding in the bounds on a brick's depths cannot flip a decision.
const SLACK: f64 = 1e-6;
/// A Voxel to spare where a height at one point stands for bounds over a box, for the rounding of
/// the two.
const ROUNDING: f64 = 1.0;
/// The coarsest level at which [`Planet::air_below`] asks whether a Formation's shape comes to
/// the brick (#562): bricks up to 205 m wide. A wider box is over thousands of the kinds' cubes,
/// and its children are asked anyway.
const SHAPES_ASKED_TO: usize = 8;

/// Two unit vectors along the ground where `up`, a unit vector away from the centre, points: the
/// way ahead, which is towards the +x axis (towards +y at the poles of x), and the way across it.
pub fn tangents(up: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let axis = if up[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let along: f64 = (0..3).map(|a| axis[a] * up[a]).sum();
    let ahead: [f64; 3] = std::array::from_fn(|a| axis[a] - up[a] * along);
    let ahead = ahead.map(|c| c / distance(ahead));
    let aside = [
        ahead[1] * up[2] - ahead[2] * up[1],
        ahead[2] * up[0] - ahead[0] * up[2],
        ahead[0] * up[1] - ahead[1] * up[0],
    ];
    (ahead, aside)
}

thread_local! {
    /// How many times this thread has been through [`Planet::generate`]; tests count them.
    #[cfg(test)]
    static BRICKS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };

    /// How many bricks this thread has had to work out Voxel by Voxel ([`Planet::evaluate`]).
    static EVALUATED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many bricks this thread has worked out Voxel by Voxel, and not decided by the shortcuts
/// (#294): the generation cost measure reads the share of the bricks it made that these are.
pub fn bricks_worked_out() -> usize {
    EVALUATED.with(std::cell::Cell::get)
}

/// Where the Voxels of a brick of some mip level are sampled. A Voxel of mip `level` is
/// `2^level` Voxels of level 0 along each edge, and is sampled where those Voxels' middle is:
/// at level 0 a Voxel is sampled at its own coordinate, as a Voxel is measured at its minimum
/// corner.
#[derive(Clone, Copy)]
struct Samples {
    /// The point sampled for the brick's Voxel at (0, 0, 0).
    first: [f64; 3],
    /// How far apart the points are along an axis: the edge of a Voxel, in Voxels of level 0.
    size: f64,
}

impl Samples {
    /// The samples of the brick at `coord` of mip `level`, which is below 32.
    fn new(level: usize, coord: BrickCoord) -> Samples {
        debug_assert!(level < 32);
        let size = f64::from(1u32 << level);
        let width = f64::from(BRICK_SIZE) * size;
        Samples {
            first: coord.0.map(|c| f64::from(c) * width + (size - 1.0) / 2.0),
            size,
        }
    }

    /// The point sampled for the Voxel at `local`.
    fn at(&self, local: [u8; 3]) -> [f64; 3] {
        std::array::from_fn(|a| self.first[a] + f64::from(local[a]) * self.size)
    }

    /// The point sampled for the corner of the brick that is `far` (0 or 1) along each axis.
    fn corner(&self, far: [usize; 3]) -> [f64; 3] {
        std::array::from_fn(|a| self.first[a] + (far[a] * 7) as f64 * self.size)
    }

    /// The least and the greatest distance from the centre of any point in the box that holds the
    /// points sampled. They are exact, not rounded off: the distance only grows with each
    /// coordinate's size, so it is least at the point of the box nearest the centre, and greatest
    /// at a corner.
    fn radii(&self) -> (f64, f64) {
        radii_of_box(self.corner([0; 3]), self.corner([1; 3]))
    }

    /// A box that holds the points beside the brick's Voxels and the tops of them, with a Voxel
    /// to spare: two Voxels' width round the points sampled.
    fn around(&self) -> detail::Around {
        detail::Around {
            low: self.first.map(|f| f - 2.0 * self.size),
            high: self.first.map(|f| f + 9.0 * self.size),
            size: self.size,
            bare: None,
        }
    }

    /// The corners of the box that holds the points sampled and the ones beside them, which are
    /// one Voxel further out along an axis: those of the Voxels around the brick, and the ones
    /// in it.
    fn corners_with_neighbours(&self) -> [[f64; 3]; 8] {
        let low = self.first.map(|f| f - self.size);
        let high = self.first.map(|f| f + 8.0 * self.size);
        std::array::from_fn(|i| {
            std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] })
        })
    }
}

/// The least and the greatest distance from the centre of any point in the box between `low`
/// and `high`.
fn radii_of_box(low: [f64; 3], high: [f64; 3]) -> (f64, f64) {
    let near = distance(std::array::from_fn(|a| 0f64.clamp(low[a], high[a])));
    let far = distance(std::array::from_fn(|a| low[a].abs().max(high[a].abs())));
    (near, far)
}

/// The Biomes over a brick and whether its rock may take the beds' layers (#418).
#[derive(Clone, Copy, Debug)]
struct BrickLayers {
    set: GroundSet,
    layered: surface::Layered,
    /// Whether some of the ground can be stripped to bare rock: it is steep, or a beds' step can
    /// make it so.
    bare: bool,
}

/// What [`GroundBounds`] keeps of a brick's layers: its Biomes, how deep the top rules reach and
/// whether its rock takes the beds' layers.
#[derive(Clone, Copy, Debug)]
struct GroundLayers {
    set: GroundSet,
    top: f64,
    layered: surface::Layered,
}

/// What [`Planet::open_ground`] finds over a box.
#[derive(Clone, Copy)]
pub(in crate::planet) struct OpenGround {
    /// How far the box was widened and how much the bounds are, for the tiles.
    wider: f64,
    margin: f64,
    fields: FieldRange,
    /// The least and the greatest of the detail.
    below: f64,
    above: f64,
    stepped: strata::Stepped,
}

impl OpenGround {
    /// The bounds with the rivers and lakes `near` that can reach the box of `corners`, the box
    /// that this was found over.
    pub(in crate::planet) fn channelled(
        &self,
        corners: &[[f64; 3]],
        near: Option<&Near>,
    ) -> rivers::Bounds {
        let fields = self.fields;
        let stepped = self.stepped;
        let widened = (self.wider > 0.0).then(|| widened(corners, self.wider));
        let corners = widened.as_deref().unwrap_or(corners);
        // The channels damp the detail and the step together.
        let detail = (self.below + stepped.down, self.above + stepped.up);
        let mut bounds = match near.map(|near| near.bounds(corners, fields.elevation, detail)) {
            Some(b) if b.reached => rivers::Bounds {
                ice: fields.ice,
                ..b
            },
            _ => rivers::Bounds {
                ice: fields.ice,
                reached: false,
                low: stepped.low,
                high: stepped.high,
                water: f64::NEG_INFINITY,
                water_low: f64::INFINITY,
            },
        };
        // What the tiles' heights may differ by from the formulas these bounds are of (#562).
        bounds.low -= self.margin;
        bounds.high += self.margin;
        bounds.water += self.margin;
        bounds.water_low -= self.margin;
        bounds
    }
}

/// `corners` moved `by` Voxels away from their middle on each axis: a box that holds the tile
/// points (#562) that the points of the box of `corners` are blended from.
fn widened(corners: &[[f64; 3]], by: f64) -> Vec<[f64; 3]> {
    let count = corners.len().max(1) as f64;
    let middle: [f64; 3] =
        std::array::from_fn(|a| corners.iter().map(|c| c[a]).sum::<f64>() / count);
    corners
        .iter()
        .map(|c| {
            std::array::from_fn(|a| {
                if c[a] < middle[a] {
                    c[a] - by
                } else {
                    c[a] + by
                }
            })
        })
        .collect()
}

/// What is known of the ground under a brick's Voxels, from the corners of the box that holds
/// the points sampled (see [`Planet::generate`]): the ground there, with its detail, is between
/// `low` and `high` above sea level and of the Biomes of `set`, so that most of the Voxels are
/// told from these, and the rest from the one interpolation cell that the map's fields are read
/// from, if it is in one.
struct GroundBounds {
    low: f64,
    high: f64,
    /// The highest the water of a river or lake near the brick is, above sea level (negative
    /// infinity with none): air is above it as well as above the ground.
    water: f64,
    cell: Option<ElevationCell>,
    /// The Biomes that can weigh over the brick, how deep the rules for the top of the ground
    /// can reach and whether its rock takes the beds' layers, if the ground is all land or all sea
    /// floor and in a few texels.
    layers: Option<GroundLayers>,
    /// The added Formation shapes that can cover the brick's Voxels, none for nearly every brick
    /// (see [`Planet::adds_near`]).
    adds: Vec<Arc<dyn formation::Shape>>,
}

/// Whether a Glacier whose top is `ice` covers the column whose ground is `height` and whose
/// river or lake, if any, stands at `water`, all in Voxels above the sea: the top is over all of
/// them, and over the sea where the ground is under it.
pub(crate) fn glacier_covers(ice: f64, height: f64, water: f64) -> bool {
    ice > height && ice > water && (height >= 0.0 || ice > 0.0)
}

/// A Glacier's Material `below` Voxels under its top, where it is `thick` Voxels over the ground
/// whose yearly temperature is `temperature` °C: snow on top where the top is above the snowline,
/// else ice.
impl GroundBounds {
    /// What [`Planet::ground_at`] says of `point`, one of the points sampled `size` apart, with
    /// what is known: in the interior, in the air above the ground, or below the ground in one
    /// layer of its strata from the shallowest it can be to the deepest, without working out the
    /// height under it. Only the Voxels near the ground or a boundary between layers need that.
    fn ground_at(
        &self,
        planet: &Planet,
        point: [f64; 3],
        size: f64,
        cache: &mut detail::Cache,
    ) -> Option<Material> {
        let radius = distance(point);
        let sea = planet.shape.sea;
        if let Some(material) = planet.shape.interior(radius) {
            return Some(material);
        }
        let shallow = sea + self.low - radius - SLACK;
        let deep = sea + self.high - radius + SLACK;
        if deep <= 0.0
            && radius >= sea + self.water.max(0.0)
            && !planet.added_at(&self.adds, point, size)
        {
            return None;
        }
        // The fill takes each Voxel's column from the points round it, so the Biomes over the
        // brick do not say what it is made of.
        let filled = planet.fills_size(size);
        if filled && shallow >= f64::from(STRATA_DEPTH) {
            return Some(DEEP_ROCK);
        }
        if !filled
            && let Some(layers) = &self.layers
            && shallow > layers.top
            && let Some(material) = surface::one_layer_in(
                Cover {
                    biomes: layers.set.biomes(),
                    top: layers.top,
                    layered: layers.layered,
                },
                shallow,
                deep,
            )
        {
            return Some(material);
        }
        let (fields, blend) = match self.cell {
            Some(cell) => match cell.fields_and_blend_or_moved(
                &planet.map,
                point,
                radius,
                size,
                &mut cache.warp,
            ) {
                Ok(found) => found,
                Err(moved) => planet.map.fields_and_blend_on_map(moved),
            },
            None => {
                let moved =
                    planet
                        .map
                        .warped_direction_with_radius(point, radius, size, &mut cache.warp);
                planet.map.fields_and_blend_on_map(moved)
            }
        };
        // Where one Biome can weigh over the whole brick, every column of it is that one's.
        // (Not with an added Formation, whose Voxels are not as deep as the set was made for.)
        let only = self
            .layers
            .as_ref()
            .filter(|_| self.adds.is_empty())
            .and_then(|layers| <[BiomeId; 1]>::try_from(layers.set.biomes()).ok())
            .map(|[id]| id);
        planet.ground_below(point, radius, fields, &blend, only, size, &self.adds, cache)
    }
}

/// Picture-only: caches kept between the points of one piece of a picture tool
/// ([`Planet::ground_height_cached`]).
#[doc(hidden)]
pub struct PictureGround(detail::Cache);

impl Default for PictureGround {
    fn default() -> Self {
        PictureGround(detail::Cache::for_brick(1.0))
    }
}

/// The Planet, as bricks. Cloning shares the world map, which carries the seed, and the caves
/// made from it.
#[derive(Clone)]
pub struct Planet {
    map: Arc<WorldMap>,
    /// The tubes of the caves, the first of the Formations' kinds. Read as tubes by what grows
    /// along them (crystal clusters, the Spawn), as a Formation kind by everything else.
    caves: Arc<Caves>,
    /// What adds to the Relief or carves from it: the caves, and the kinds that
    /// [`Planet::with_formations`] adds (#297).
    formations: Arc<Formations>,
    shape: Shape,
    detail: Detail,
    strata: Strata,
    /// The ground's tiles (#562), shared with every clone of this Planet.
    tiles: Arc<tiles::Tiles>,
    /// What the fill of plain ground keeps (#777), shared with every clone of this Planet.
    filled: Arc<filled::Caches>,
    /// The noises that mix the Biomes where they meet (#294).
    mixer: Mixer,
    /// The bench's artificial cost of each brick generated (#242); none for the game's Planet.
    extra_cost: Option<Arc<ExtraCost>>,
    /// Whether Plants (#205) grow: always, but in the tests of the terrain, which they would
    /// hide (see `tests::terrain_planet`).
    plants: bool,
    /// The redwood groves (#528), found the first time they are asked for.
    groves: std::sync::OnceLock<Vec<Grove>>,
    /// Whether the giants (#528) are made: off only for the generator bench's comparison.
    giants: bool,
    /// Whether the grassy ground has its blades (#434); see [`Planet::without_blades`].
    blades: bool,
    /// The coarsest mip level whose bricks have the Plants' shapes: [`PLANT_MAX_LEVEL`] (8), or
    /// fewer on a machine that is too small for the coarse Plants (see
    /// [`levers::Levers`]); above it a coarse ground Voxel takes the canopy's tint.
    plant_levels: usize,
    /// The share of the ground cover's candidates (#273) that this Planet keeps, from 0 to 1: 1 for a
    /// Planet that a test makes, and a machine's (see [`levers::Levers`]) for the
    /// game's. The clumps a thin Planet keeps are a subset of the full Planet's, bit for bit.
    cover_density: f64,
    /// The share of the trees' vines, beards and ropes (#529) that this Planet keeps, from 0 to 1,
    /// as [`Planet::cover_density`] is of the ground cover's.
    curtain_density: f64,
    /// The share of the far strands of kelp (levels 1 and 2, #532) that this Planet draws, from 0
    /// to 1: 1 for a test's, and a machine's (see [`levers::Levers`]) for the game's.
    kelp_share: f64,
    /// The levers of [`Planet::with_levers`] that a tree is built with.
    mass_from: u8,
    carve_up_to: f64,
    far_forest: f64,
    /// Throwaway: how far bricks are made (#791, #793).
    far: FarBricks,
    /// How far under the surface of its water the bed is drawn, in Voxels (the tier's D, ADR 0014);
    /// 0 for a Planet that has no reach, which is every Planet but the game's and the tests that pin
    /// one (see [`Planet::water_surface_in_reach`]).
    water_reach: f64,
}

/// The bytes for the ground's tiles and for what the fill keeps: the machine's tile budget, a
/// quarter of it for the fill, whose tiles are a third of the size.
fn ground_budgets() -> (u64, u64) {
    split_ground_budget(machine::profile().tile_cache_budget())
}

fn split_ground_budget(budget: u64) -> (u64, u64) {
    (budget - budget / 4, budget / 4)
}

impl fmt::Debug for Planet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Planet (radius {}, {1}x{1} world map)",
            self.shape.sea,
            self.map.size()
        )
    }
}

/// The square that holds a region's ring (see [`Planet::ring_corners`]).
struct RingSquare {
    point: [f64; 3],
    ahead: [f64; 3],
    aside: [f64; 3],
    half: f64,
}

impl RingSquare {
    /// The point `s` ahead and `t` aside of the ring's centre, in the tangent plane.
    fn at(&self, s: f64, t: f64) -> [f64; 3] {
        std::array::from_fn(|a| self.point[a] + self.ahead[a] * s + self.aside[a] * t)
    }
}

/// The tiles along an axis of the ring's square that its height bounds are taken over
/// ([`Planet::heights_near`]): 100 evaluations once per region, 10 by 10, so each tile's box is
/// small enough for the detail bounds to stay tight under the shared map warp (#417).
const RING_TILES: usize = 10;

impl Planet {
    /// The Planet of `map`, whose seed and radius are the Planet's: the radius is the map's, a
    /// value, so Planets of different radii can be made in one process. The caves its seed grows
    /// under it are made as they are asked for.
    pub fn new(map: WorldMap) -> Planet {
        Planet::from_shared_map(Arc::new(map))
    }

    /// [`Planet::new`] for a map that is already shared: a second Planet on the same map (a reader
    /// that looks the ground up while another is moved into a loader) costs no copy of it.
    pub fn from_shared_map(map: Arc<WorldMap>) -> Planet {
        Planet::made(map, formation::standing_kinds())
    }

    /// [`Planet::new`] without the standing Formations (#302), for the fixtures that are about the
    /// loader or the body and not the ground's Formations. The Spawn is the world map's, found
    /// when the map was built with the standing kinds, so removing them here does not move it; the
    /// map is not scanned for where they are allowed, which `.with_formations(Vec::new())` on
    /// [`Planet::new`] does first.
    pub fn without_standing_kinds(map: impl Into<Arc<WorldMap>>) -> Planet {
        Planet::made(map.into(), Vec::new())
    }

    fn made(map: Arc<WorldMap>, kinds: Vec<Arc<dyn Kind>>) -> Planet {
        let caves = Arc::new(Caves::new(map.clone()));
        let tubes: Arc<dyn Kind> = caves.clone();
        let formations = Formations::new(&map, std::iter::once(tubes).chain(kinds).collect());
        // The allowance scan read every texel of the map; the game reads only the pages near the
        // player from here on (#417). A machine with room for the whole map keeps it.
        map.trim_pages(machine::profile().map_pages_budget());
        let mut shape = Shape::new(map.radius(), map.relief());
        // The highest ground widens by the greatest reach of a kind that is allowed anywhere.
        shape.max += formations.largest_reach().ceil() as i32;
        let strata = Strata::new(&map);
        let (tile_budget, fill_budget) = ground_budgets();
        let tiles = Arc::new(tiles::Tiles::new(&map, tile_budget));
        Planet {
            groves: Default::default(),
            giants: true,
            strata,
            tiles,
            filled: Arc::new(filled::Caches::new(fill_budget)),
            plants: true,
            blades: true,
            plant_levels: PLANT_MAX_LEVEL,
            cover_density: 1.0,
            curtain_density: 1.0,
            kelp_share: 1.0,
            mass_from: levers::Levers::FULL.mass_from,
            carve_up_to: levers::Levers::FULL.carve_up_to,
            far_forest: levers::Levers::FULL.far_forest,
            far: FarBricks::get(),
            shape,
            detail: Detail::new(map.seed(), map.radius()),
            mixer: Mixer::new(map.seed(), map.radius(), map.drama().look().rock),
            formations: Arc::new(formations),
            caves,
            extra_cost: None,
            water_reach: 0.0,
            map,
        }
    }

    /// This Planet with the Formation `kinds` besides the caves' tubes (#297, `formation.rs`): the
    /// highest ground widens by the greatest reach of an added kind that the world map allows
    /// anywhere ([`Planet::max_radius`]), and a brick widens its own bound by a kind's reach only
    /// where the kind is allowed. This is how tests put other kinds in or replace the standing
    /// ones with none (`Planet::without_standing_kinds`). The Spawn is the world map's and does not
    /// change: it is found when the map is built.
    pub fn with_formations(mut self, kinds: Vec<Arc<dyn Kind>>) -> Planet {
        let tubes: Arc<dyn Kind> = self.caves.clone();
        let all = std::iter::once(tubes).chain(kinds).collect();
        let formations = Formations::new(&self.map, all);
        self.map.trim_pages(machine::profile().map_pages_budget());
        self.shape = Shape::new(self.map.radius(), self.map.relief());
        self.shape.max += formations.largest_reach().ceil() as i32;
        self.formations = Arc::new(formations);
        // Which regions are plain depends on the Formations.
        self.filled = Arc::new(filled::Caches::new(ground_budgets().1));
        self
    }

    /// Throwaway (#791, #793): this Planet with the far bricks `far`, whatever the environment
    /// says, so that a test can make each variant in one process.
    pub fn with_far_bricks(mut self, far: FarBricks) -> Planet {
        self.far = far;
        self
    }

    /// This Planet with the Plants' shapes at the levels up to `levels` (at most
    /// [`PLANT_MAX_LEVEL`]): the client sizes it from its machine ([`Planet::with_levers`]);
    /// the default is all of them, whatever the machine, so that the Planet that a test reads is
    /// the same on every machine.
    pub fn with_plant_levels(mut self, levels: usize) -> Planet {
        self.plant_levels = levels.min(PLANT_MAX_LEVEL);
        self
    }

    /// This Planet with `share` (0 to 1) of the ground cover's candidates: the client sizes it from
    /// its machine ([`Planet::with_levers`]); the default is all of them, whatever the
    /// machine, so that the Planet that a test reads is the same on every machine.
    pub fn with_cover_density(mut self, share: f64) -> Planet {
        self.cover_density = share.clamp(0.0, 1.0);
        self
    }

    /// This Planet with `share` (0 to 1) of its trees' vines, beards and ropes (#529): the client
    /// gives it its machine's share of the small Plants you walk through
    /// ([`Planet::with_levers`]). The curtains a thin Planet keeps are a subset of a full
    /// Planet's, bit for bit.
    pub fn with_curtain_density(mut self, share: f64) -> Planet {
        self.curtain_density = share.clamp(0.0, 1.0);
        self
    }

    /// The Planet without the giants (#528) and their groves' shade: the generator bench's
    /// comparison (`gen_cost --ab`). Nothing a player sees calls it.
    #[doc(hidden)]
    pub fn without_giants(mut self) -> Planet {
        self.giants = false;
        self
    }

    /// This Planet without the blades of grass (#434), with its ground cover and every other
    /// Plant: for the tests that hold the coarse levels to a downsample of level 0, which the
    /// blades' own forms (half as tall a count at level 1, paint at level 2) are not.
    pub fn without_blades(mut self) -> Planet {
        self.blades = false;
        self
    }

    /// This Planet without Plants: its terrain and crystals only, for the tests that read the
    /// ground through them, and those whose character runs a kilometre along it, which a trunk
    /// would stop.
    pub fn without_plants(mut self) -> Planet {
        self.plants = false;
        self
    }

    /// This Planet with the bed drawn to `metres` under the surface of its water (ADR 0014,
    /// ticket 3a): the see-through depth D of the tier (2 m on the floor, 8 m at the ceiling),
    /// which only [`Planet::water_surface_in_reach`], and so what the loader makes and the scene draws,
    /// reads. No Voxel changes and the generator's version does not. The default is none, which
    /// is the Planet as it was before the reach.
    pub fn with_water_reach(mut self, metres: f64) -> Planet {
        self.water_reach = (metres * VOXELS_PER_METRE).max(0.0);
        self
    }

    /// The reach under the surface of water that the bed is drawn to, in metres (0 for none).
    pub fn water_reach_metres(&self) -> f64 {
        self.water_reach / VOXELS_PER_METRE
    }

    /// This Planet with an artificial cost for each brick it generates, a hook for the bench
    /// (#242, see [`crate::cost`]). It spends CPU time as a brick's generation starts and changes
    /// nothing that is generated. Clones of the Planet share it.
    pub fn with_extra_cost(mut self, cost: Arc<ExtraCost>) -> Planet {
        self.extra_cost = Some(cost);
        self
    }

    /// Picture-only: this Planet with every Province's bed step multiplied by `scale`, clamped
    /// so that no bed exceeds [`crate::MOST_STRENGTH`] or moves the ground further than
    /// [`crate::STEP_REACH_M`]. It is for the comparison pictures of #418 and is never
    /// generator output; the default is 1.
    #[doc(hidden)]
    pub fn with_strata_scale(mut self, scale: f64) -> Planet {
        self.strata = self.strata.scaled(scale);
        // The tiles have the steps in their heights: these are other tiles.
        let (tile_budget, fill_budget) = ground_budgets();
        self.tiles = Arc::new(tiles::Tiles::with_strata(
            &self.map,
            tile_budget,
            self.strata.clone(),
        ));
        self.filled = Arc::new(filled::Caches::new(fill_budget));
        self
    }

    /// A hash of everything this Planet's Guard bricks and `solid_below` flags depend on, for
    /// the test Planet cache (`crate::test_cache`); `None` when the Planet must be built fresh
    /// (an artificial cost, or a Formation kind whose configuration the cache cannot key).
    /// `water_reach` is left out: no Guard brick reads it, and water entries are worked out
    /// fresh from the loaded bricks each time.
    pub(crate) fn test_cache_recipe(
        &self,
        levels: &std::ops::RangeInclusive<usize>,
    ) -> Option<u64> {
        if self.extra_cost.is_some() {
            return None;
        }
        let formations = self.formations.cache_key()?;
        let mut hash = crate::test_cache::FNV_OFFSET;
        hash = crate::test_cache::mix_bytes(hash, b"planet-guard-recipe-v1");
        hash = crate::test_cache::mix(hash, u64::from(crate::GENERATOR_VERSION));
        hash = crate::test_cache::mix(hash, self.map.cache_key());
        hash = crate::test_cache::mix(hash, formations);
        hash = crate::test_cache::mix(hash, self.strata.cache_key());
        for word in [
            self.shape.sea.to_bits(),
            self.shape.molten as i64 as u64,
            self.shape.interior as i64 as u64,
            self.shape.max as i64 as u64,
        ] {
            hash = crate::test_cache::mix(hash, word);
        }
        for word in [
            u64::from(self.plants),
            u64::from(self.giants),
            u64::from(self.blades),
            self.plant_levels as u64,
            self.cover_density.to_bits(),
            self.curtain_density.to_bits(),
            self.kelp_share.to_bits(),
            u64::from(self.mass_from),
            self.carve_up_to.to_bits(),
            self.far_forest.to_bits(),
        ] {
            hash = crate::test_cache::mix(hash, word);
        }
        // Throwaway: today's Planet keeps its key.
        if self.far != FarBricks::default() {
            hash = crate::test_cache::mix_bytes(hash, b"far-bricks-v1");
            hash = crate::test_cache::mix(hash, u64::from(self.far.mix));
            hash = crate::test_cache::mix(hash, u64::from(self.far.canopy));
            hash = crate::test_cache::mix(hash, u64::from(self.far.cover));
            hash = crate::test_cache::mix(hash, self.far.trunks as u64);
        }
        hash = crate::test_cache::mix(hash, *levels.start() as u64);
        hash = crate::test_cache::mix(hash, *levels.end() as u64);
        Some(hash)
    }
    /// FNV-1a hash of the tubes of the caves of the cubes in the box from `low` to `high`, bit for
    /// bit, in the order of the cubes: what the golden test holds the walk that grows them to,
    /// on every platform.
    pub fn caves_hash(&self, low: [f64; 3], high: [f64; 3]) -> u64 {
        self.caves.content_hash(low, high)
    }

    pub fn map(&self) -> &WorldMap {
        &self.map
    }

    /// The Formations of the Planet: where each kind is allowed, and the shapes near a box (the
    /// generator bench's per-kind cost, #302).
    pub fn formations(&self) -> &Formations {
        &self.formations
    }

    /// The world map, shared: for a reader that outlives the Planet's move into a loader (the
    /// bench's report of its ground, #309).
    pub fn shared_map(&self) -> Arc<WorldMap> {
        self.map.clone()
    }

    /// Distance of sea level from the centre, in Voxels: the radius the Planet was made with.
    pub fn radius(&self) -> i32 {
        self.map.radius()
    }

    /// Distance of sea level from the centre, in Voxels, as a float.
    pub fn sea_radius(&self) -> f64 {
        self.shape.sea
    }

    /// The radius of the molten core, in Voxels.
    pub fn molten_radius(&self) -> i32 {
        self.shape.molten
    }

    /// The radius inside which a Voxel is core or deep rock whatever the world map says.
    pub fn interior_radius(&self) -> i32 {
        self.shape.interior
    }

    /// Every Voxel of the Planet is within this many Voxels of its centre: the highest ground, the
    /// crystals and the Plants that stand on it, and the greatest reach of an added Formation kind
    /// that the world map allows anywhere (#297, #302).
    pub fn max_radius(&self) -> i32 {
        self.shape.max
    }

    /// The Biome that the column at `point` (which is not the centre) takes, as a Voxel `size`
    /// Voxels wide samples it: the Biome whose ground the Material there is made of (#294), the
    /// border's warp and mixing and all. 1 for the finest level. For tools and tests that look at
    /// where the Biomes meet.
    pub fn biome_at(&self, point: [f64; 3], size: f64) -> BiomeId {
        let mut cache = detail::Cache::default();
        let (_, blend) = self
            .map
            .fields_and_blend_sized(point, size, &mut cache.warp);
        Column::new(
            &blend,
            &self.mixer,
            self,
            point,
            distance(point),
            size,
            0.0,
            false,
            None,
            &mut cache,
        )
        .biome()
    }

    /// The height of the ground above sea level at `point` (which is not the centre), in Voxels
    /// and as a float: the map's elevation there, bilinear between texel centres, and the detail
    /// that the generator adds to it. The Voxels it makes solid are those below it.
    pub fn ground_height(&self, point: [f64; 3]) -> f64 {
        self.ground_height_with(point, &mut detail::Cache::default())
    }

    /// [`Planet::ground_height`] with a `cache` of the caller's, which may hold the rivers of a
    /// place near by.
    fn ground_height_with(&self, point: [f64; 3], cache: &mut detail::Cache) -> f64 {
        let fields = self.map.fields_at_sized(point, 1.0, &mut cache.warp);
        fields.elevation
            + self
                .relief_at(point, distance(point), fields, 1.0, cache)
                .offset
    }

    /// Picture-only: [`Planet::ground_height`], keeping the caches between the points of one
    /// piece of a picture tool. The value at every point is the same as [`Planet::ground_height`]'s.
    #[doc(hidden)]
    pub fn ground_height_cached(&self, point: [f64; 3], cache: &mut PictureGround) -> f64 {
        let cache = &mut cache.0;
        let fields = self.map.fields_at_sized(point, 1.0, &mut cache.warp);
        fields.elevation
            + self
                .relief_at(point, distance(point), fields, 1.0, cache)
                .offset
    }

    /// Picture-only: the ground's height and the river's or lake's water above the sea at `point`
    /// (negative infinity where there is none), in Voxels, as the Voxels of a level 0 brick have
    /// them (but for caves, Formations and Plants).
    #[doc(hidden)]
    pub fn ground_and_water_cached(
        &self,
        point: [f64; 3],
        cache: &mut PictureGround,
    ) -> (f64, f64) {
        let cache = &mut cache.0;
        let fields = self.map.fields_at_sized(point, 1.0, &mut cache.warp);
        let shaped = self.relief_at(point, distance(point), fields, 1.0, cache);
        (fields.elevation + shaped.offset, shaped.water)
    }

    /// What the ground is at `point`, `radius` from the centre, where the map's fields are
    /// `fields`, in a brick sampled `size` Voxels apart: the detail, and the channels of the
    /// rivers and lakes near it cut through that (#292). The ground's height is the map's
    /// elevation and the `offset`.
    fn relief_at(
        &self,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        size: f64,
        cache: &mut detail::Cache,
    ) -> rivers::Shaped {
        self.relief_and_steepening(point, radius, fields, size, cache)
            .0
    }

    /// [`Planet::relief_at`], and how many times as steep as the map's slope the beds' step makes
    /// the ground there: 1 but on the face of a step (#418).
    fn relief_and_steepening(
        &self,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        size: f64,
        cache: &mut detail::Cache,
    ) -> (rivers::Shaped, f64) {
        self.shaped_at(point, radius, fields, size, cache, None)
    }

    /// [`Planet::relief_and_steepening`], with the tiles read at `at` where it is given: the
    /// place that the fill has for a Voxel.
    fn shaped_at(
        &self,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        size: f64,
        cache: &mut detail::Cache,
        at: Option<tiles::Place>,
    ) -> (rivers::Shaped, f64) {
        // The ground's tiles (#562) say what the height is, so that bricks, trees and everything
        // else that asks have one answer. The formulas below are for a Planet or a level with no
        // tiles.
        if let Some(place) = at.or_else(|| self.tiles.place(self.shape.sea, point, size)) {
            let held = cache.for_brick.then_some(&mut cache.tile);
            let ground = self.tiles.sample(&self.map, self.shape.sea, place, held);
            let shaped = rivers::Shaped {
                offset: ground.height - fields.elevation,
                water: ground.water,
                bank: ground.bank,
                kept: ground.kept,
                beneath_curtain: None,
            };
            return (shaped, ground.steepening);
        }
        let detail = self
            .detail
            .height(&self.map, point, radius, fields, size, cache);
        // The beds step the Relief before the channels are cut through it, which damp the step
        // as they damp the detail (#418).
        let (shift, steepening) = self.strata.step(
            &self.map,
            point.map(|c| c / radius),
            fields.rough,
            fields.elevation + detail,
            size,
            &mut cache.strata,
        );
        let detail = detail + shift;
        let shaped = match cache.near_rc(&self.map, point, size) {
            Some(near) => near.shape_cached(point, fields.elevation, detail, size, &mut cache.warp),
            None => rivers::Shaped {
                offset: detail,
                water: f64::NEG_INFINITY,
                bank: false,
                kept: 1.0,
                beneath_curtain: None,
            },
        }
        .under_ice(fields.ice, fields.elevation);
        (shaped, 1.0 + (steepening - 1.0) * shaped.kept)
    }

    /// Bounds `(lowest, highest)` on [`Planet::ground_height`] over every point in the hull of
    /// `corners`, for a brick sampled `size` Voxels apart: the map's bounds (see
    /// [`WorldMap::elevation_range`]), the detail's, and the channels' of the rivers and lakes
    /// that can reach the box (#292).
    fn ground_range(&self, corners: &[[f64; 3]], size: f64) -> (f64, f64) {
        let near = Near::build(&self.map, corners, size);
        self.ground_range_near(corners, size, near.as_ref())
    }

    /// The beds' step over the box of `corners` (#418), where the map's fields are within
    /// `fields` and the detail within `detail`.
    fn stepped_range(
        &self,
        corners: &[[f64; 3]],
        size: f64,
        fields: FieldRange,
        detail: (f64, f64),
    ) -> strata::Stepped {
        self.strata.range(
            &self.map,
            corners,
            size,
            fields.rough,
            (fields.elevation.0 + detail.0, fields.elevation.1 + detail.1),
            &mut strata::Cache::default(),
        )
    }

    /// [`Planet::ground_range`] with the loose bound on the shared warp (a few Voxels wider than
    /// the tight one, and much cheaper): for what only prunes work, as the Plants' blocks that the
    /// ground cannot be in, which a looser bound only sends to be looked at and found empty.
    pub(crate) fn ground_range_loose(&self, corners: &[[f64; 3]], size: f64) -> (f64, f64) {
        let near = Near::build(&self.map, corners, size);
        let b = self.ground_range_water_with(corners, size, near.as_ref(), false);
        (b.low, b.high)
    }

    /// [`Planet::ground_range`] with the rivers and lakes `near` that can reach the box already
    /// found. A river damps the detail towards its channel, which moves the ground to the map's
    /// elevation from where the detail put it, and cuts the channel below, and a lip raises it
    /// beside the channel to the water: so the detail's bounds take in 0, the lowest the ground
    /// is is the lowest bed, and the highest the lip.
    fn ground_range_near(
        &self,
        corners: &[[f64; 3]],
        size: f64,
        near: Option<&Near>,
    ) -> (f64, f64) {
        let b = self.ground_range_water(corners, size, near);
        // A Glacier's ice is ground to whatever asks how high the ground can be.
        (b.low, b.high.max(b.ice))
    }

    /// [`Planet::ground_range_near`], and the highest the water of a river or lake can be over
    /// the box, from the bounds of the channels that can reach this box in particular
    /// ([`Near::bounds`]), not of everything near the brick: negative infinity if there is none.
    fn ground_range_water(
        &self,
        corners: &[[f64; 3]],
        size: f64,
        near: Option<&Near>,
    ) -> rivers::Bounds {
        self.ground_range_water_with(corners, size, near, true)
    }

    /// [`Planet::ground_range_water`] for the shortcuts of a brick's own generation, with the
    /// loose bound on where the shared warp moves it to: the tight one reads every lattice point
    /// of the box, which costs more than the few bricks it saves. A looser bound only sends a
    /// brick to be worked out Voxel by Voxel, with the same Voxels. Not for the bounds that size a
    /// region or a tree's reach, which the tight ones set (the region's hash is pinned).
    fn brick_range_water(
        &self,
        corners: &[[f64; 3]],
        size: f64,
        near: Option<&Near>,
    ) -> rivers::Bounds {
        self.ground_range_water_with(corners, size, near, false)
    }

    fn ground_range_water_with(
        &self,
        corners: &[[f64; 3]],
        size: f64,
        near: Option<&Near>,
        exact: bool,
    ) -> rivers::Bounds {
        self.open_ground(corners, size, exact)
            .channelled(corners, near)
    }

    /// The bounds on the ground over the box of `corners` before the rivers and lakes that can
    /// reach it: the dear part of [`Planet::ground_range_water_with`]. It is the same whatever
    /// channels are near, so a brick's shortcuts, its Voxels and its blades of grass, which ask
    /// with different ones, work it out once between them.
    fn open_ground(&self, corners: &[[f64; 3]], size: f64, exact: bool) -> OpenGround {
        // A tile's point is up to a point's spacing from where its height is blended in.
        let (wider, margin) = if self.tiles.any() {
            (1.5 * size, tiles::MARGIN)
        } else {
            (0.0, 0.0)
        };
        let around = (wider > 0.0).then(|| widened(corners, wider));
        let corners = around.as_deref().unwrap_or(corners);
        let fields = if exact {
            self.map.field_range_sized(corners, size)
        } else {
            self.map.field_range_loose(corners, size)
        };
        let (below, above) = self.detail.bounds(&self.map, corners, size, fields);
        let stepped = self.stepped_range(corners, size, fields, (below, above));
        OpenGround {
            wider,
            margin,
            fields,
            below,
            above,
            stepped,
        }
    }

    /// The Voxel at `coord`: `None` for air.
    pub fn voxel(&self, coord: VoxelCoord) -> Option<Material> {
        self.material_at(coord.0.map(f64::from))
    }

    /// The Material at `point`, in Voxels from the centre, caves and all: `None` for air.
    fn material_at(&self, point: [f64; 3]) -> Option<Material> {
        self.material_sized(point, 1.0)
    }

    /// [`Planet::material_at`] for a Voxel `size` Voxels wide (see [`Samples`]): the Material that
    /// a brick sampled so far apart has at `point`, with the detail and the caves that it has.
    fn material_sized(&self, point: [f64; 3], size: f64) -> Option<Material> {
        // Only air can be a crystal's or a Plant's (see `crystals`, `trees`): the terrain first.
        // The blades of grass (#434) come last: they fill the air left, or paint the ground.
        let now = self
            .terrain_sized(point, size)
            .or_else(|| self.crystal_at(point, size))
            .or_else(|| self.plant_at(point, size));
        let level = (size as u32).trailing_zeros() as usize;
        let now = self.curtain_at(level, point, now);
        let now = self.mangrove_at(level, point, now);
        let now = self.blade_at(level, point, now);
        let now = self.seagrass_at(level, point, now);
        self.kelp_at(level, point, now)
    }

    /// Whether the Voxel sampled at `point`, a solid one (of the ground or of an added Formation),
    /// is carved: inside one of `carvers` (see [`formation::Shape::covers`], where `half` is
    /// explained) within the depths its kind carves between ([`Kind::band`]: the caves' tubes are
    /// under the ground, less than [`caves::MAX_DEPTH`] below it). **The sea rule** (ADR 0012):
    /// carving never goes below sea level under water, so where the Relief is under the sea a
    /// Voxel below the sea's surface is not carved, and the Voxels of an added Formation that
    /// stands in the sea are, above it.
    fn carved(
        &self,
        point: [f64; 3],
        half: f64,
        carvers: &[Carver],
        cache: &mut Option<Corners>,
    ) -> bool {
        let seed = self.map.seed();
        let shrink = Effect::Carve.shrink(half);
        // Where the Voxel is against the Relief, worked out for the first carver that holds it,
        // and whether it is in a Glacier or just under one, where none hollows.
        let mut ground = None;
        carvers.iter().any(|carver| {
            if !carver.shape.covers(seed, point, shrink, cache) {
                return false;
            }
            let (height, depth, radius, iced) = *ground.get_or_insert_with(|| {
                let radius = distance(point);
                let size = 2.0 * half + 1.0;
                let mut cache = detail::Cache::for_brick(size);
                let fields = self.map.fields_at_sized(point, size, &mut cache.warp);
                let relief = self.relief_at(point, radius, fields, size, &mut cache);
                let height = fields.elevation + relief.offset;
                let depth = self.shape.sea + height - radius;
                let iced = glacier_covers(fields.ice, height, relief.water)
                    && depth < UNDER_ICE_M * VOXELS_PER_METRE;
                (height, depth, radius, iced)
            });
            let (above, below) = carver.band;
            !iced
                && (height >= f64::from(SEA_LEVEL) || radius >= self.shape.sea)
                && depth > -above
                && depth < below
        })
    }

    /// The shapes that may carve a Voxel of the brick sampled at `samples`, given bounds on the
    /// ground there (see [`Planet::generate`]): none for the many bricks that are above the
    /// carving bands, under the sea, or have none near.
    fn carvers_near(&self, samples: &Samples, shallowest: f64, highest: f64) -> Vec<Carver> {
        let half = (samples.size - 1.0) / 2.0;
        if !self
            .formations
            .may_carve(half, shallowest, highest, f64::from(SEA_LEVEL))
        {
            return Vec::new();
        }
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        self.formations
            .carvers_near(&self.map, low, high, 1.0, samples.size)
    }

    /// The added shapes that may cover a Voxel of the brick sampled at `samples`, or one beside
    /// it: none for the many bricks where no added kind is allowed in reach.
    fn adds_near(&self, samples: &Samples) -> Vec<Arc<dyn formation::Shape>> {
        if !self.formations.adds() {
            return Vec::new();
        }
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        // A margin of the Voxel's size holds the thickening of the thin kinds at a coarse level
        // (`Shape::covers_sized`).
        self.formations
            .adds_near(&self.map, low, high, samples.size.max(1.0))
    }

    /// How far above the map's elevation an added shape can reach into the box from `low` to
    /// `high`: the greatest reach of the kinds that the map allows near it, 0 if none.
    fn formation_reach(&self, low: [f64; 3], high: [f64; 3]) -> f64 {
        if self.formations.adds() {
            self.formations.reach_over(&self.map, low, high)
        } else {
            0.0
        }
    }

    /// The Material of the ground at `point`, in Voxels from the centre, which is the Planet's
    /// without its caves: `None` for air. `size` is how far apart the points of the brick sampled
    /// are (see [`Samples`]), which says which octaves of the detail it has.
    fn ground_at(&self, point: [f64; 3], size: f64, cache: &mut detail::Cache) -> Option<Material> {
        let radius = distance(point);
        if let Some(material) = self.shape.interior(radius) {
            return Some(material);
        }
        let (fields, blend) = self
            .map
            .fields_and_blend_sized(point, size, &mut cache.warp);
        let adds = self.adds_at(point, size, cache);
        self.ground_below(point, radius, fields, &blend, None, size, &adds, cache)
    }

    /// The Voxel of a Glacier's ice (#418) sampled at `point`, `below` Voxels under its top, in
    /// a column `thick` Voxels thick over the ground, the top `top` Voxels over the sea: `None`
    /// in a crevasse. On top, snow above the Glacier's snow line, and under it bare ice with
    /// rubble where the ice is thin, at its edges, and in its stripes; blue ice inside.
    fn glacier_voxel(
        &self,
        point: [f64; 3],
        size: f64,
        below: f64,
        thick: f64,
        top: f64,
        cache: &mut detail::Cache,
    ) -> Option<Material> {
        let metres = |voxels: f64| voxels / VOXELS_PER_METRE;
        if metres(below) >= glacier::DEEPEST {
            return Some(BLUE_ICE);
        }
        let surface = self.map.glacier_surface(point, size, &mut cache.warp);
        let half = (size - 1.0) / 2.0;
        if metres(thick) >= glacier::THICK_UNDER
            && surface.crevassed(
                metres(below),
                metres(thick),
                metres(formation::Effect::Carve.shrink(half)),
            )
        {
            return None;
        }
        if metres(below) >= ICE_SKIN_M {
            return Some(BLUE_ICE);
        }
        let lattice = surface.at.map(|c| (c * VOXELS_PER_METRE) as i32);
        let seed = self.map.seed();
        let bowl = surface.in_bowl();
        let share = if bowl { glacier::BOWL_SNOW_NOISE } else { 1.0 };
        let snowy = self
            .map
            .snow_line(&surface)
            .is_none_or(|line| metres(top - line) > share * glacier::snow_noise(seed, lattice));
        if !snowy && metres(below) < RUBBLE_DEPTH_M {
            let ragged = glacier::rubble_noise(seed, lattice);
            // The rubble of the edges: where the ice is thin.
            let [under, more] = if bowl {
                BOWL_RUBBLE_THICK_M
            } else {
                RUBBLE_THICK_M
            };
            if metres(thick) < under + more * ragged
                || surface.striped(ragged, glacier::grit_noise(seed, lattice))
            {
                return Some(MORAINE);
            }
        }
        Some(if snowy && below < f64::from(SNOW_DEPTH) {
            SNOW
        } else {
            GLACIER_ICE
        })
    }

    /// The added shapes that may cover the one Voxel sampled at `point`, which only a Planet with
    /// kinds that add pays for. A brick's cache may hold a box round the brick
    /// ([`detail::Around`]): where no added kind is allowed in reach of that, which is asked once
    /// for the brick, there is none at any point in it, and the point is not asked for itself.
    fn adds_at(
        &self,
        point: [f64; 3],
        size: f64,
        cache: &mut detail::Cache,
    ) -> Vec<Arc<dyn formation::Shape>> {
        if !self.formations.adds() {
            return Vec::new();
        }
        let margin = size.max(1.0);
        if let Some(around) = &mut cache.around
            && around.size == size
            && (0..3).all(|k| point[k] >= around.low[k] && point[k] <= around.high[k])
            && *around.bare.get_or_insert_with(|| {
                self.formations
                    .none_added_near(&self.map, around.low, around.high, margin)
            })
        {
            return Vec::new();
        }
        self.formations.adds_near(&self.map, point, point, margin)
    }

    /// Whether the Voxel sampled at `point` is inside one of the added shapes `adds`, which are
    /// from [`Planet::adds_near`] for a box that holds it.
    fn added_at(&self, adds: &[Arc<dyn formation::Shape>], point: [f64; 3], size: f64) -> bool {
        self.added_in(adds, point, size).is_some()
    }

    /// The first of the added shapes `adds` that holds the Voxel sampled at `point`, if one does:
    /// what a Formation's Material is picked by (ADR 0012: an added Formation takes its Biome's
    /// strata by depth below its own top, [`formation::Shape::depth`]).
    fn added_in<'a>(
        &self,
        adds: &'a [Arc<dyn formation::Shape>],
        point: [f64; 3],
        size: f64,
    ) -> Option<&'a Arc<dyn formation::Shape>> {
        let seed = self.map.seed();
        (adds.iter()).find(|shape| shape.covers_sized(seed, point, size, &mut None))
    }

    /// [`Planet::ground_at`] outside the interior, where the map's fields are `fields` and its
    /// Biomes `blend`: the Material of the Biome that the point's column takes (`surface`), and
    /// that of the added Formation `adds` that the point is in, by its depth below the
    /// Formation's top, if it is in one above the Relief.
    #[allow(clippy::too_many_arguments)]
    fn ground_below(
        &self,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        blend: &Blend,
        only: Option<BiomeId>,
        size: f64,
        adds: &[Arc<dyn formation::Shape>],
        cache: &mut detail::Cache,
    ) -> Option<Material> {
        let sea = self.shape.sea;
        // The Voxel as the fill has it: its ground, its altitude and its column.
        let filled = self.fill_at(point, size, &mut cache.stand);
        let at = filled.map(|voxel| voxel.place);
        let (relief, steepening) = self.shaped_at(point, radius, fields, size, cache, at);
        let height = fields.elevation + relief.offset;
        let depth = match filled {
            Some(voxel) => f64::from(fill_fixed(height) - voxel.alt) / 256.0,
            None => sea + height - radius,
        };
        // Above the Relief, solid only inside an added Formation.
        let added = if depth <= 0.0 {
            self.added_in(adds, point, size)
        } else {
            None
        };
        // A Glacier's ice (#418) stands on the ground up to its top, over whatever water would be
        // there: no water is on it, in it or under it.
        if depth <= 0.0
            && added.is_none()
            && glacier_covers(fields.ice, height, relief.water)
            && radius <= sea + fields.ice
        {
            let below = sea + fields.ice - radius;
            return self.glacier_voxel(point, size, below, fields.ice - height, fields.ice, cache);
        }
        if depth <= 0.0 && radius >= sea && added.is_none() {
            // Above the ground and the sea: air, or the water that a river or lake holds above
            // the ground, up to its surface.
            return (radius <= sea + relief.water).then_some(WATER);
        }
        let mut column = Column::new(
            blend,
            &self.mixer,
            self,
            point,
            radius,
            size,
            height,
            relief.bank,
            only,
            cache,
        );
        if let Some(shape) = added {
            if shape.holds_snow() && biomes::table().get(column.biome()).snowy {
                // Snow on a ledge: the same shape has air a snow's depth above, or half a Voxel
                // of a coarse level.
                let rise = f64::from(biomes::SNOW_DEPTH).max(size / 2.0) / radius;
                let above = point.map(|c| c + c * rise);
                if !shape.covers_sized(self.map.seed(), above, size, &mut None) {
                    return Some(SNOW);
                }
            }
            if shape.vines() > 0.0
                && let Some(material) = self.vined_shape(&**shape, point, radius, size, &mut column)
            {
                return Some(material);
            }
            return Some(column.material_added(shape.depth(point).max(0.0)));
        }
        if depth <= 0.0 {
            // Below sea level: water, and ice on a polar sea.
            let frozen =
                radius >= sea - ICE_THICKNESS && biomes::table().get(column.biome()).sea_ice;
            return Some(if frozen { ICE } else { WATER });
        }
        column.steepening = steepening;
        Some(match filled {
            Some(voxel) => {
                let (rows, beds) = self.fill_words();
                column.material_filled(rows, beds, &voxel, fill_fixed(height))
            }
            None => column.material(depth),
        })
    }

    /// Whether a river or a lake can reach the brick at `coord` of mip `level`, or the Voxels
    /// beside it: the bricks that pay for the channels (#292). For the generation cost measure
    /// (`examples/gen_cost.rs`), which says what share of its bricks they are.
    pub fn water_near(&self, level: usize, coord: BrickCoord) -> bool {
        let samples = Samples::new(level, coord);
        Near::build(&self.map, &samples.corners_with_neighbours(), samples.size).is_some()
    }

    /// The width in metres of the river channel at `direction` (a unit direction on the surface),
    /// from the generator's own channels (#397): `None` where there is no river there. For the
    /// metric checks and the look-dev, not the game's frame path.
    pub fn river_width_at(&self, direction: [f64; 3]) -> Option<f64> {
        let near = Near::build(&self.map, &[direction], 1.0)?;
        match near.water_at(direction, 1.0)? {
            rivers::WaterAt::River { width, .. } => Some(width),
            rivers::WaterAt::Lake { .. } => None,
        }
    }

    /// Generates the brick at `coord`, from nothing but the world map and the coordinate.
    ///
    /// Most bricks are decided without looking at their Voxels: those in the interior by their
    /// distance from the centre, those above the highest peak, and the rest by bounds on the
    /// ground's height under the brick, from the few texels of the world map that it is over.
    /// Those say whether the brick is wholly sky, sea, deep rock or one stratum, unless a tube
    /// of the caves is near it (see `crate::caves`), which is a lookup in a table and only a
    /// brick within 300 m of the ground has any. A test checks that this agrees with
    /// [`Planet::voxel`] for every Voxel, which only a brick over a boundary between layers, or
    /// over the ground itself, or by a cave, needs.
    pub fn brick(&self, coord: BrickCoord) -> Brick {
        self.generate(0, coord)
    }

    /// Generates the brick at `coord` of mip `level` (at least 1) directly, not from the 8 to the
    /// power of `level` bricks of level 0 under it: each of its Voxels is the Planet at the
    /// middle of the `2^level` cubed Voxels it stands for (see [`Samples`]), except the exposed
    /// ones. A solid Voxel with air at the middle of the Voxel next to it, on a face, takes the
    /// Material at the top of the ground within it instead, as the pyramid's coarse Voxel takes
    /// that of its exposed children: otherwise the Voxel with the ground in it reads as what is
    /// deep under it. Whether a Voxel is solid does not change, and level 0 is not affected.
    ///
    /// That is approximately what downsampling those makes of the Planet (ADR 0002), and what
    /// the pyramid of a store reads where it holds nothing, in the cost of a level 0 brick: tests
    /// measure how closely, level by level. The two are the same where the Planet is uniform,
    /// which is nearly everywhere; they differ in the Voxels that a boundary between layers, or
    /// the ground itself, passes through. Like [`Planet::brick`] it is a function of the world
    /// map and the coordinate alone, and decides most bricks, the sky and the interior's,
    /// without looking at their Voxels.
    ///
    /// Caves are in the bricks of levels 1 to 7: a Voxel is a cave if a tube holds most of it
    /// (see `Caves::carves`), and from level 8, whose Voxels are 12.8 m across, none is, since no
    /// tube is as wide as that. So the Guard has no caves, and the levels that the horizon cap
    /// (#81) applies to, 8 and up, never show one.
    pub fn coarse_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        debug_assert!(level > 0);
        self.generate(level, coord)
    }

    /// Whether the bricks of mip `level` are made in two passes (#431), their ground first and
    /// their Plants second: a pure function of the level (and the Planet's Plant settings), true
    /// at the coarse levels where the Plants dominate the brick's cost and the Planet has Plants
    /// at that level (never on the low-end profile, whose `plant_levels` is
    /// [`PLANT_LEVELS_FLOOR`]).
    pub fn two_pass(&self, level: usize) -> bool {
        self.plants
            && (PLANT_PASS_FROM..=PLANT_MAX_LEVEL).contains(&level)
            && level <= self.plant_levels
            // A canopy is cheap enough to make with its ground (#793).
            && !self.canopy_at(level)
    }

    /// The ground of the brick at `coord` of mip `level` without its Plants, for a level where
    /// [`Planet::two_pass`] is true: here the terrain alone, as only the trees grow at these
    /// levels ([`PLANT_PASS_FROM`] is above [`CRYSTAL_MAX_LEVEL`] and [`BUSH_MAX_LEVEL`]).
    pub fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        debug_assert!(self.two_pass(level));
        self.terrain(level, coord)
    }

    /// The brick at `coord` of mip `level` with its Plants, for the second pass of a level where
    /// [`Planet::two_pass`] is true: what [`Planet::generate`] gives, bit for bit.
    pub fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.generate(level, coord)
    }

    /// Whether the brick at `coord` of mip `level`, whose ground is `ground`, has any Plant that
    /// the second pass can write into it: true when a tree reaches its Voxels, which includes a
    /// brick of air whose ground is air (so that it is queued for the Plant pass although its
    /// ground is not held).
    pub fn has_plants(&self, level: usize, coord: BrickCoord, _ground: &Brick) -> bool {
        let _part = parts::scope(Part::Plants);
        if !self.two_pass(level) {
            return false;
        }
        let samples = Samples::new(level, coord);
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let (near, far) = samples.radii();
        if near >= f64::from(self.shape.max) || far < f64::from(self.shape.interior) {
            return false;
        }
        self.tree_reach(level, low, high) > 0.0
            || self.plant_reach(trees::Layer::Giants, level, low, high) > 0.0
    }

    /// The brick at `coord` of mip `level`: [`Planet::brick`] and [`Planet::coarse_brick`]. The
    /// terrain, and the crystal clusters (#204) in the air of it, which are in levels up to
    /// [`CRYSTAL_MAX_LEVEL`] only: a brick that is all one solid Material has no air for them.
    fn generate(&self, level: usize, coord: BrickCoord) -> Brick {
        #[cfg(test)]
        BRICKS_MADE.with(|made| made.set(made.get() + 1));
        if let Some(cost) = &self.extra_cost {
            cost.burn();
        }
        let mut open = None;
        let mut top = f64::INFINITY;
        let mut brick = self.terrain_over(level, coord, &mut open, &mut top);
        self.dress_over(level, coord, open.as_ref(), top, &mut brick);
        if self.mixes(level) {
            mix::cap_palette(&mut brick);
        }
        brick
    }

    /// What grows on the terrain of a brick of mip `level`: its Plants, ground cover and
    /// crystals, written into `brick`. For where the terrain is the GPU fill's (#562).
    pub fn dress(&self, level: usize, coord: BrickCoord, brick: &mut Brick) {
        self.dress_over(level, coord, None, f64::INFINITY, brick);
    }

    /// [`Planet::dress`] at any level, with the bounds on the ground if they are known and the
    /// highest ground of the brick's region (#777), which is infinite if it is not known.
    fn dress_over(
        &self,
        level: usize,
        coord: BrickCoord,
        open: Option<&OpenGround>,
        top: f64,
        brick: &mut Brick,
    ) {
        if level <= CRYSTAL_MAX_LEVEL && (brick.is_air() || !brick.is_uniform()) {
            let _part = parts::scope(Part::Formations);
            self.plant_crystals(level, coord, brick);
        }
        let _part = parts::scope(Part::Plants);
        if level <= PLANT_MAX_LEVEL && (brick.is_air() || !brick.is_uniform()) {
            // The giants (#528) first, so that they have the air that the other trees' crowns
            // would take.
            if self.canopy_at(level) {
                self.grow_canopy(level, coord, brick);
            } else {
                self.plant_layer(trees::Layer::Giants, level, coord, brick);
                self.plant_trees(level, coord, brick);
            }
        }
        if level <= MIDDLE_MAX_LEVEL && (brick.is_air() || !brick.is_uniform()) {
            self.plant_layer(trees::Layer::Middle, level, coord, brick);
        }
        if level <= self.cover_levels() && (brick.is_air() || !brick.is_uniform()) {
            self.plant_layer(trees::Layer::Undergrowth, level, coord, brick);
        }
        self.grow_curtains(level, coord, brick);
        self.grow_mangroves(level, coord, brick);
        if !Self::over_blades(level, coord, top) {
            self.grow_blades(level, coord, open, brick);
        }
        self.grow_seagrass(level, coord, brick);
        self.grow_kelp(level, coord, brick);
    }

    /// The terrain of the brick at `coord` of mip `level`, without clusters.
    fn terrain(&self, level: usize, coord: BrickCoord) -> Brick {
        let mut top = f64::INFINITY;
        self.terrain_over(level, coord, &mut None, &mut top)
    }

    /// [`Planet::terrain`], which leaves in `open` the bounds on the ground over the brick if it
    /// had to find them, and lowers `top` to the highest ground of the brick's region, in Voxels
    /// from the centre, if it knows it (#777).
    fn terrain_over(
        &self,
        level: usize,
        coord: BrickCoord,
        open: &mut Option<OpenGround>,
        top: &mut f64,
    ) -> Brick {
        // #787: a proof, until it is seen that the Voxels have to be worked out.
        let mut part = parts::scope(Part::Proof);
        let samples = Samples::new(level, coord);
        let (near, far) = samples.radii();
        let shape = self.shape;
        let sea = shape.sea;
        if near >= f64::from(shape.max) {
            return Brick::AIR;
        }
        // A Voxel of a coarse brick with air beside it takes the Material at the ground's surface
        // (see [`Planet::evaluate`]), which no shortcut that gives a whole brick the Material of
        // one layer knows. Those hold where no Voxel has air beside it. The sky and the sea
        // below are no layer, and have nothing to expose.
        if far <= f64::from(shape.interior)
            && (level == 0 || self.sealed(&samples, None))
            && let Some(brick) = self.interior_brick(&samples)
        {
            return brick;
        }
        // Plain ground, which the fill of #781 defines: the same bytes as the GPU's.
        if let Some(made) = self.filled_terrain(level, coord, &samples) {
            *top = made.top;
            return made.brick;
        }
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        // The Biomes over the brick and whether its rock takes the beds' layers, found once if
        // the shortcuts or the Voxels ask for them.
        let layers: OnceCell<Option<BrickLayers>> = OnceCell::new();
        // The rivers and lakes that can reach the brick's Voxels, and the ones beside them (#292),
        // found once: a brick with none near costs the scan of the texels.
        let river = {
            let _part = parts::scope(Part::Water);
            Near::build(&self.map, &samples.corners_with_neighbours(), samples.size).map(Rc::new)
        };
        let sealed = || level == 0 || self.sealed(&samples, river.as_deref());
        // Every Voxel is in the hull of the corners, so the ground under it is within these.
        let found = *open.insert(self.open_ground(&corners, samples.size, false));
        let ground = found.channelled(&corners, river.as_deref());
        let rivers::Bounds {
            low,
            high,
            water: river_water,
            ice,
            ..
        } = ground;
        // The brick's Voxels are between these many Voxels below the ground.
        let shallowest = sea + low - far - SLACK;
        let deepest = sea + high - near + SLACK;
        // The Formations are what the bounds on the ground know nothing of. Where a carving shape
        // is near (the caves' tubes, which are under the ground), or an added one, the brick is not
        // what they say, so the shortcuts below are not for it.
        let formations = parts::scope(Part::Formations);
        let adds = self.adds_near(&samples);
        // A brick that is wholly above the ground has nothing to be carved but an added shape (a
        // window of an arch): the caves' tubes are under it, and the search is not made for it.
        let carvers =
            if deepest > -self.formations.carve_above() && (deepest > 0.0 || !adds.is_empty()) {
                self.carvers_near(&samples, shallowest, high)
            } else {
                Vec::new()
            };
        drop(formations);
        if deepest <= 0.0 {
            // All above the ground: sky, or sea if it is below sea level, or the water of a river
            // or lake that is near; unless an added Formation is.
            if adds.is_empty() {
                if (low >= 0.0 || near >= sea) && near > sea + river_water.max(ice) + SLACK {
                    return Brick::AIR;
                }
                // All water, unless it reaches the ice on a polar sea. A coarse brick near the
                // surface can have all its sample points below the ice yet still be the exposed
                // top of the sea, so leave it to `expose` (#392); at level 0 `margin` is 0 and
                // the rule is unchanged.
                let margin = samples.size - 1.0;
                if far < sea
                    && ice == f64::NEG_INFINITY
                    && (far + margin < sea - ICE_THICKNESS
                        || self
                            .map
                            .ground_over_sized(&corners, samples.size)
                            .is_some_and(|set| {
                                set.biomes()
                                    .iter()
                                    .all(|&id| !biomes::table().get(id).sea_ice)
                            }))
                {
                    // The sea Plants (#531) are written into it afterwards.
                    return Brick::solid(WATER);
                }
                if self.deep_in_ice(&samples, river_water, ice) {
                    return Brick::solid(BLUE_ICE);
                }
            }
        } else if carvers.is_empty() && sealed() {
            if shallowest >= f64::from(STRATA_DEPTH) {
                return Brick::solid(DEEP_ROCK);
            }
            if self.fills_size(samples.size) {
                // The fill takes each Voxel's column from the points round it, so its columns
                // say whether the brick is all one stratum, not the Biomes over it.
                if let Some(material) = self.filled_stratum(level as u8, coord, (low, high)) {
                    return Brick::solid(Material(material));
                }
            } else if low >= 0.0 || high < 0.0 {
                // Below the ground, all land or all sea floor, and one stratum if every Biome
                // that can weigh over the brick has the same one there, below what the rules for
                // the top of the ground (the banks, snow, reef and bare rock) can reach.
                if let Some(layers) = layers.get_or_init(|| {
                    self.brick_layers(&corners, samples.size, (shallowest, deepest))
                }) {
                    let cover = Cover {
                        layered: layers.layered,
                        ..Cover::new(&layers.set, river.is_some(), low, high, layers.bare)
                    };
                    if let Some(material) = surface::one_layer_in(cover, shallowest, deepest) {
                        return Brick::solid(material);
                    }
                }
            }
        }
        // A brick with a Formation, a Cave or water near is booked to that: a surface skin would
        // keep it as Voxels.
        part.book(if !carvers.is_empty() || !adds.is_empty() {
            Part::Formations
        } else if river.is_some() {
            Part::Water
        } else {
            Part::Ground
        });
        self.evaluate_with(&samples, &carvers, adds, river, &layers, Some(ground))
    }

    /// Whether every Voxel of the brick sampled at `samples`, and every point beside them that
    /// [`Planet::evaluate`] looks at, is in a Glacier's ice (#418) under its crevasses, where all
    /// of it is blue ice ([`Planet::glacier_voxel`]). For a brick wholly above the ground with no
    /// added Formation near; `water` and `ice` are the highest of the rivers' and lakes' water and
    /// of the ice's top over it, in Voxels above the sea.
    fn deep_in_ice(&self, samples: &Samples, water: f64, ice: f64) -> bool {
        // A coarse Voxel with air beside it takes the Material at the ground's surface, so the
        // points beside the brick's must be in the ice too.
        let beside = if samples.size > 1.0 {
            samples.size
        } else {
            0.0
        };
        let least = samples.radii().1 + beside + glacier::DEEPEST * VOXELS_PER_METRE + SLACK
            - self.shape.sea;
        // The greatest ice says no for most bricks, before the least is looked for.
        ice >= least
            && self
                .map
                .ice_floor(&samples.corners_with_neighbours(), samples.size)
                .is_some_and(|floor| floor >= least && floor > water.max(0.0) + SLACK)
    }

    /// Whether no Voxel of the brick sampled at `samples` can have air beside it, on one of its
    /// six faces. See [`Planet::air_floor`].
    fn sealed(&self, samples: &Samples, near: Option<&Near>) -> bool {
        self.air_floor(samples, near).is_none()
    }

    /// The least distance from the centre that air beside a Voxel of the brick sampled at
    /// `samples` can be at, or `None` if there is none because the brick is too far in. Air is at
    /// least the sea's radius from the centre, and above the ground, which is at least the lowest
    /// of it under the box that holds the brick and the points one Voxel's width beyond it. So
    /// there is none beside a Voxel if every one of those points is nearer than that.
    fn air_floor(&self, samples: &Samples, near: Option<&Near>) -> Option<f64> {
        // A point beside a Voxel is a Voxel's width from it.
        let far = samples.radii().1 + samples.size;
        if far + SLACK < self.shape.sea {
            return None;
        }
        let (lowest, _) =
            self.ground_range_near(&samples.corners_with_neighbours(), samples.size, near);
        let floor = self.shape.sea + lowest.max(0.0);
        (far + SLACK >= floor).then_some(floor)
    }

    /// The brick sampled at `samples` if it lies within the interior, where it takes no more than
    /// its distance from the centre to say what it is (and 512 of them at the edge of the core).
    fn interior_brick(&self, samples: &Samples) -> Option<Brick> {
        let (near, far) = samples.radii();
        if far > f64::from(self.shape.interior) {
            return None;
        }
        let mut inner = f64::NEG_INFINITY;
        for (outer, material) in self.shape.layers() {
            if near > inner && far <= f64::from(outer) {
                return Some(Brick::solid(material));
            }
            inner = f64::from(outer);
        }
        // No carving shape is in the interior: it is deeper than any cave goes, and no river, and
        // no added Formation reaches down into it.
        Some(self.evaluate_with(samples, &[], Vec::new(), None, &OnceCell::new(), None))
    }

    /// The brick sampled at `samples`, every Voxel worked out.
    ///
    /// A Voxel of a coarse brick is the Planet at its middle, except where it is exposed: solid,
    /// with air beside it on a face, at the middle of the Voxel next to it. Then the middle may
    /// be deep in the strata, with the ground in the upper part of the Voxel that is what is seen
    /// of it, so it takes the Material at the shallowest depth the Voxel reaches. That is the
    /// choice the pyramid makes (ADR 0002). Whether a Voxel is solid is not changed.
    ///
    /// Caves are made after all that, and do not take part in it: a Voxel with a cave beside it
    /// is not exposed, as the surface is (see [`Planet::carve`]).
    #[cfg(test)]
    fn evaluate(&self, samples: &Samples) -> Brick {
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        let (low, high) = self.ground_range(&corners, samples.size);
        let shallowest = self.shape.sea + low - samples.radii().1 - SLACK;
        let carvers = self.carvers_near(samples, shallowest, high);
        let river =
            Near::build(&self.map, &samples.corners_with_neighbours(), samples.size).map(Rc::new);
        self.evaluate_with(
            samples,
            &carvers,
            self.adds_near(samples),
            river,
            &OnceCell::new(),
            None,
        )
    }

    /// [`Planet::evaluate`] with no carving shape, for the tests of the caves.
    #[cfg(test)]
    fn evaluate_without_tubes(&self, samples: &Samples) -> Brick {
        let river =
            Near::build(&self.map, &samples.corners_with_neighbours(), samples.size).map(Rc::new);
        self.evaluate_with(
            samples,
            &[],
            self.adds_near(samples),
            river,
            &OnceCell::new(),
            None,
        )
    }

    /// [`Planet::evaluate`], with the `carvers` that may carve its Voxels, the added shapes `adds`
    /// that may be in them, the rivers and lakes `river` that can reach them and the Voxels
    /// beside them, the Biomes over the brick `layers` if they are known, and the bounds on the
    /// ground over the brick `ground` (with `river`) if they are.
    fn evaluate_with(
        &self,
        samples: &Samples,
        carvers: &[Carver],
        adds: Vec<Arc<dyn formation::Shape>>,
        river: Option<Rc<Near>>,
        layers: &OnceCell<Option<BrickLayers>>,
        ground: Option<rivers::Bounds>,
    ) -> Brick {
        EVALUATED.with(|made| made.set(made.get() + 1));
        let bounds = self.ground_bounds(samples, river.as_deref(), layers, adds, ground);
        let mut voxels = [None; 512];
        let mut cache = detail::Cache::for_brick(samples.size).with_near(river);
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let point = samples.at([x, y, z]);
                    voxels[usize::from(x) | usize::from(y) << 3 | usize::from(z) << 6] =
                        bounds.ground_at(self, point, samples.size, &mut cache);
                }
            }
        }
        // Most bricks it works out are one Material or air: no need to store them Voxel by Voxel.
        let mut brick = match voxels[0] {
            Some(material) if voxels.iter().all(|&v| v == Some(material)) => Brick::solid(material),
            None if voxels.iter().all(Option::is_none) => Brick::AIR,
            _ => {
                let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
                for (i, &voxel) in voxels.iter().enumerate() {
                    if let Some(material) = voxel {
                        add_mask(&mut masks, i, material);
                    }
                }
                Brick::from_masks(&masks)
            }
        };
        if samples.size > 1.0
            && let Some(floor) = self.air_floor(samples, cache.current_near())
        {
            // A sea-surface Voxel takes the sea's ice Material only over a polar sea (#392): warm
            // seas have only water there, so they keep main's cost and bytes. `ground_bounds`
            // usually asks the map for the Biomes already; a brick across a coast that it left to
            // the point path is asked here, and a brick too large for the map's `ground_over`
            // (the very coarse levels) takes the sea branch so the point's own Biome decides.
            // Only water and ice Voxels take the sea branch: a sea stack's rock in a polar sea
            // keeps its own Material (#392 with #302).
            let (near, far) = samples.radii();
            let spans_sea = near < self.shape.sea && far + samples.size >= self.shape.sea;
            let over = match layers.get() {
                Some(layers) => layers.map(|layers| layers.set),
                None if spans_sea => {
                    let corners: [[f64; 3]; 8] =
                        std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
                    self.map.ground_over_sized(&corners, samples.size)
                }
                None => None,
            };
            let sea_ice = over.map_or(spans_sea, |set| {
                set.biomes()
                    .iter()
                    .any(|&id| biomes::table().get(id).sea_ice)
            });
            self.expose(samples, floor, &mut brick, &mut cache, sea_ice);
            if self.mixes((samples.size as u32).trailing_zeros() as usize) {
                mix::cap_palette(&mut brick);
            }
        }
        if !carvers.is_empty() {
            self.carve(samples, carvers, &mut brick);
        }
        brick
    }

    /// The Biomes over a brick whose corners are `corners`, if the map says: those of the
    /// texels it is between, the least that a column of it can take, where the brick is Voxels
    /// (not coarse) in one cell of the map.
    ///
    /// The mixing noise that picks the Biome is smooth, so over a brick it is within a small
    /// range, and the weights at the brick say which Biomes it can pick in that range
    /// (`CellBox::picked`). In the band where Biomes mix that is mostly one, and the brick is
    /// decided like any other.
    ///
    /// The brick's Voxels are from `shallow` to `deep` Voxels below the ground, which says whose
    /// Biomes they take ([`surface::frayed_depth`]): those of the Biomes' own warp at the top,
    /// their own places' below it, either where the brick is across the depth between them.
    fn layers_over(
        &self,
        corners: &[[f64; 3]; 8],
        size: f64,
        (shallow, deep): (f64, f64),
    ) -> Option<GroundSet> {
        let cut = surface::frayed_depth(size);
        let (own, frayed) = self.map.ground_parts_over(corners, size, shallow < cut)?;
        let mut range = None;
        let mut narrow = |set: GroundSet| match set.cell {
            Some(cell) if size == 1.0 && set.biomes().len() >= 2 => {
                let (low, high) =
                    *range.get_or_insert_with(|| self.mixer.mixing_range(corners, size));
                let (ids, n) = cell.picked(low, high);
                if n == 0 { set } else { set.narrowed(&ids[..n]) }
            }
            _ => set,
        };
        let own = narrow(own);
        if shallow >= cut {
            return Some(own);
        }
        let frayed = frayed.map(&mut narrow);
        let top = GroundSet::with_frayed(own, frayed.as_ref())?;
        // A column that shows rock is its own place's at any depth, so steep bricks have both.
        if deep < cut && own.steepest <= self.mixer.rock().0 {
            Some(top)
        } else {
            top.and(&own)
        }
    }

    /// The Biomes over the brick and whether its rock may take the beds' layers (#418), or `None`
    /// if the map says nothing of them.
    fn brick_layers(
        &self,
        corners: &[[f64; 3]; 8],
        size: f64,
        depths: (f64, f64),
    ) -> Option<BrickLayers> {
        let set = self.layers_over(corners, size, depths)?;
        let layered = self.layered_over(corners, size, &set);
        let bare = self.may_be_bare(corners, size, &set);
        Some(BrickLayers { set, layered, bare })
    }

    /// Whether steep ground can be stripped to bare rock somewhere over the box of `corners`,
    /// whose Biomes and steepest slope are `set`: by the map's slope, or by that of the face of a
    /// beds' step (#418). The map's `rough` is only asked where the steps could decide it.
    fn may_be_bare(&self, corners: &[[f64; 3]; 8], size: f64, set: &GroundSet) -> bool {
        let from = self.mixer.rock().0;
        let steps = |rough| set.steepest * self.strata.most_steepening(rough, size) > from;
        set.steepest > from || (steps(1.0) && self.rough_could_step(corners, size, steps))
    }

    /// Whether `steps` holds for the greatest `rough` of the exact field range over the box of
    /// `corners`, for a `steps` that stays true as `rough` rises. The exact range reads the warp
    /// lattice point by lattice point, so it is only asked where neither the box's middle (which
    /// it holds) nor the loose range (which holds it) can tell.
    fn rough_could_step(
        &self,
        corners: &[[f64; 3]; 8],
        size: f64,
        steps: impl Fn(f64) -> bool,
    ) -> bool {
        // More than rounding can put a bound on the wrong side of what it bounds.
        const ROUNDING: f64 = 1e-9;
        // With no box of directions to bound, the exact range is the whole map's.
        let middle = std::array::from_fn(|k| corners.iter().map(|c| c[k]).sum::<f64>() / 8.0);
        let rough = self
            .map
            .fields_at_sized(middle, size, &mut crate::world_map::WarpCache::default())
            .rough;
        steps(rough - ROUNDING)
            || (steps(self.map.field_range_loose(corners, size).rough.1 + ROUNDING)
                && steps(self.map.field_range_sized(corners, size).rough.1))
    }

    /// Whether the brick's rock can take the beds' colour bands (#418) over the box of `corners`,
    /// for the Biomes `set`: none if the layers are too thin anywhere, or no candidate Biome has
    /// bands, so most bricks pay only two comparisons.
    fn layered_over(
        &self,
        corners: &[[f64; 3]; 8],
        size: f64,
        set: &GroundSet,
    ) -> surface::Layered {
        if !self.strata.bands_visible(size)
            || !set
                .biomes()
                .iter()
                .any(|&id| !biomes::table().get(id).bands.is_empty())
        {
            return surface::Layered::NONE;
        }
        let over = self.strata.layered_over(
            &self.map,
            corners,
            size,
            || self.mixer.fade_range(corners, size),
            &mut strata::Cache::default(),
        );
        surface::Layered::from_over(&over, &self.strata, set.biomes())
    }

    /// What is known of the ground under every Voxel of the brick sampled at `samples`.
    fn ground_bounds(
        &self,
        samples: &Samples,
        near: Option<&Near>,
        layers: &OnceCell<Option<BrickLayers>>,
        adds: Vec<Arc<dyn formation::Shape>>,
        ground: Option<rivers::Bounds>,
    ) -> GroundBounds {
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        let rivers::Bounds {
            reached,
            low,
            high,
            water,
            ice,
            ..
        } = ground.unwrap_or_else(|| self.brick_range_water(&corners, samples.size, near));
        let (near_radius, far_radius) = samples.radii();
        let depths = (
            self.shape.sea + low - far_radius - SLACK,
            self.shape.sea + high - near_radius + SLACK,
        );
        let layers = (low >= 0.0 || high < 0.0)
            .then(|| *layers.get_or_init(|| self.brick_layers(&corners, samples.size, depths)))
            .flatten()
            .map(|layers| {
                let top = Cover::new(&layers.set, reached, low, high, layers.bare).top;
                GroundLayers {
                    set: layers.set,
                    top,
                    layered: layers.layered,
                }
            });
        GroundBounds {
            low,
            high,
            water: water.max(ice),
            cell: self.map.elevation_cell_sized(&corners, samples.size),
            layers,
            adds,
        }
    }

    /// Makes air of the Voxels of `brick`, sampled at `samples`, that the `carvers` carve.
    fn carve(&self, samples: &Samples, carvers: &[Carver], brick: &mut Brick) {
        let half = (samples.size - 1.0) / 2.0;
        let mut cache = None;
        let solid = brick.solid_mask();
        let mut clear = [0u64; 8];
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let at = usize::from(x) | usize::from(y) << 3 | usize::from(z) << 6;
                    if solid[at / 64] >> (at % 64) & 1 != 0
                        && self.carved(samples.at([x, y, z]), half, carvers, &mut cache)
                    {
                        clear[at / 64] |= 1 << (at % 64);
                    }
                }
            }
        }
        brick.clear(&clear);
    }

    /// Gives the Voxels of `brick`, sampled at `samples`, that are exposed the Material at the
    /// ground's surface within them (see [`Planet::evaluate`]). `floor` is the [`Planet::air_floor`].
    fn expose(
        &self,
        samples: &Samples,
        floor: f64,
        brick: &mut Brick,
        cache: &mut detail::Cache,
        sea_ice: bool,
    ) {
        let size = samples.size;
        // The points asked below are a Voxel out from the brick's, or up to a Voxel above them.
        cache.around = Some(samples.around());
        // Solidity as sampled, which the Materials set below leave as it is.
        let solid = brick.solid_mask();
        let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
        for z in 0..8 {
            for y in 0..8 {
                for x in 0..8 {
                    let local = [x, y, z];
                    let at = usize::from(x) | usize::from(y) << 3 | usize::from(z) << 6;
                    if solid[at / 64] >> (at % 64) & 1 == 0 {
                        continue;
                    }
                    let point = samples.at(local);
                    // A Voxel's neighbour is a Voxel's width away.
                    if distance(point) + size + SLACK < floor {
                        continue;
                    }
                    let exposed = (0..6).any(|face| {
                        let step = if face % 2 == 0 { -1 } else { 1 };
                        let mut next = local.map(i32::from);
                        next[face / 2] += step;
                        match next[face / 2] {
                            // Within the brick, as sampled.
                            0..8 => {
                                let next = next.map(|c| c as usize);
                                let bit = next[0] | next[1] << 3 | next[2] << 6;
                                solid[bit / 64] >> (bit % 64) & 1 == 0
                            }
                            // In the next brick over.
                            _ => {
                                let mut beside = point;
                                beside[face / 2] += f64::from(step) * size;
                                self.ground_at(beside, size, cache).is_none()
                            }
                        }
                    });
                    if exposed
                        && let Some(surface) = self.top_within(
                            point,
                            size,
                            cache,
                            sea_ice
                                && matches!(brick.get(local), Some(m) if m == WATER || m == ICE),
                        )
                    {
                        let at = usize::from(x) | usize::from(y) << 3 | usize::from(z) << 6;
                        add_mask(&mut masks, at, surface);
                    }
                }
            }
        }
        brick.fill_masks(&masks);
    }

    /// The Material at the top of a Voxel whose middle at `point` is below the ground or below the
    /// sea's surface, which is what is seen of it from above: the Voxel is `size` Voxels wide, and
    /// reaches half of that towards the sky along the way the ground faces, which is away from the
    /// centre. That is half its width only if it faces along an axis, and up to sqrt(3) times more
    /// across the corner of a cube. If it reaches into the air, the top is the surface: the
    /// ground's, or the sea's if the ground is under it (and over a polar sea a coarse Voxel takes
    /// the sea surface's ice Material even where its top face sits below the sea's surface, #392).
    /// `None` if the middle is not below the ground and not below the sea, or not over a polar sea.
    fn top_within(
        &self,
        point: [f64; 3],
        size: f64,
        cache: &mut detail::Cache,
        sea_ice: bool,
    ) -> Option<Material> {
        let radius = distance(point);
        if radius == 0.0 {
            return None;
        }
        let fields = self.map.fields_at_sized(point, size, &mut cache.warp);
        let sea = self.shape.sea;
        let filled = self.fill_at(point, size, &mut cache.stand);
        if let Some(voxel) = filled
            && self.keeps_fill(point, radius, fields, size, voxel, cache)
        {
            return None;
        }
        let ground =
            sea + fields.elevation + self.relief_at(point, radius, fields, size, cache).offset;
        // A Glacier's top is the ground where it is over it.
        let ground = ground.max(sea + fields.ice);
        let below_ground = ground > radius;
        if !below_ground && (!sea_ice || radius >= sea) {
            return None;
        }
        let lean = (point[0].abs() + point[1].abs() + point[2].abs()) / radius;
        // The point of the Voxel's axis at `r` from the centre.
        let on_axis = |r: f64| point.map(|c| c * r / radius);
        let top = on_axis(radius + size / 2.0 * lean);
        // In the air, a little below the highest ground or sea there.
        let surface = if below_ground {
            self.ground_at(top, size, cache)
                .or_else(|| self.ground_at(on_axis(ground.max(sea) - 0.5), size, cache))?
        } else {
            // The middle is in a polar sea: the top of the Voxel is the sea's surface, a little
            // below it, whether or not the Voxel's top face is above the water.
            self.ground_at(on_axis(sea - 0.5), size, cache)?
        };
        // Throwaway (#791): the Voxel as a mix, with the tints by their share of it.
        if self.mixes((size as u32).trailing_zeros() as usize) {
            return Some(self.mixed_top(point, radius, size, surface, cache));
        }
        // A coarse Voxel that a river crosses takes the water Material, and its shape does not
        // change (#266, ADR 0002).
        let tinted = cache
            .near(&self.map, point, size)
            .is_some_and(|near| near.crosses(point, radius - sea, size));
        Some(if tinted {
            WATER
        } else {
            // A forest's coarse ground reads as forest (#205, ADR 0002).
            self.canopy_tint(point, radius, size, surface, cache)
                .unwrap_or(surface)
        })
    }

    /// Whether the Voxel at `point` keeps the Material that the fill's rules gave it, its own
    /// coarse rule among them: it is ground, with no water through it, no ice over it and no
    /// added Formation at its top.
    fn keeps_fill(
        &self,
        point: [f64; 3],
        radius: f64,
        fields: Fields,
        size: f64,
        voxel: filled::FillVoxel,
        cache: &mut detail::Cache,
    ) -> bool {
        let at = Some(voxel.place);
        let relief = self.shaped_at(point, radius, fields, size, cache, at);
        let height = fields.elevation + relief.0.offset;
        if fill_fixed(height) <= voxel.alt || fields.ice > height {
            return false;
        }
        if cache
            .near(&self.map, point, size)
            .is_some_and(|near| near.crosses(point, radius - self.shape.sea, size))
        {
            return false;
        }
        let lean = (point[0].abs() + point[1].abs() + point[2].abs()) / radius;
        let top = point.map(|c| c * (radius + size / 2.0 * lean) / radius);
        let adds = self.adds_at(top, size, cache);
        !self.added_at(&adds, top, size)
    }

    /// Bounds `(lowest, highest)` on the ground's height above sea level within `reach` Voxels
    /// of the line from the centre through `point`, which is near the ground, detail and all. The
    /// whole Planet's bounds if that is not over one face of the world map.
    ///
    /// It is the union of the bounds over [`RING_TILES`] squared tiles of the ring's square, not
    /// the bounds over the one wide box: the detail's bounds over a box hundreds of lattice points
    /// wide are the sum of the octaves' own worst cases, many times the ground's own variation
    /// (the range's was 60.9 m for 6.9 m of ground, against `main`'s 24.1 for 10.6), and that
    /// slack is the brick sets' excess: it sets how high and how deep the region's bricks go
    /// (#295). A tile is two or three lattice points wide, which the detail bounds tightly.
    fn heights_near(&self, point: [f64; 3], reach: i32) -> (f64, f64) {
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for tile in Self::ring_tiles(point, reach) {
            let (l, h) = self.ground_range(&tile, 1.0);
            low = low.min(l);
            high = high.max(h);
        }
        (low, high)
    }

    /// The corners of a square that holds the circle of `reach` Voxels round `point`, with room
    /// for a brick, at the top of the ground. The region is a straight cylinder, so its directions
    /// fan out a little with height, but the ground's top is only about 1.003 times as far out as
    /// the bottom of the strata, so the factor of 1.1 is generous slack.
    fn ring_corners(point: [f64; 3], reach: i32) -> [[f64; 3]; 4] {
        let square = Self::ring_square(point, reach);
        let half = square.half;
        [(-half, -half), (half, -half), (-half, half), (half, half)].map(|(s, t)| square.at(s, t))
    }

    /// The ring's square: the point, the two tangent directions and the half-side.
    fn ring_square(point: [f64; 3], reach: i32) -> RingSquare {
        let up = point.map(|c| c / distance(point));
        let (ahead, aside) = tangents(up);
        let half = f64::from(reach + 2 * BRICK_SIZE) * 1.1;
        RingSquare {
            point,
            ahead,
            aside,
            half,
        }
    }

    /// [`Planet::ring_corners`] cut into [`RING_TILES`] by [`RING_TILES`] squares, each as its
    /// own four corners, in a fixed order.
    fn ring_tiles(point: [f64; 3], reach: i32) -> Vec<[[f64; 3]; 4]> {
        let square = Self::ring_square(point, reach);
        let n = RING_TILES;
        let half = square.half;
        let at = |i: usize| -half + 2.0 * half * i as f64 / n as f64;
        let mut tiles = Vec::with_capacity(n * n);
        for i in 0..n {
            for j in 0..n {
                let (sa, sb, ta, tb) = (at(i), at(i + 1), at(j), at(j + 1));
                tiles.push([(sa, ta), (sb, ta), (sa, tb), (sb, tb)].map(|(s, t)| square.at(s, t)));
            }
        }
        tiles
    }

    /// Whether a river or a lake can reach the ring of `reach` Voxels round `point`: a ring that
    /// it can reach has the channels' bricks, which cost three times the others (#292, #293).
    fn water_in_reach(&self, point: [f64; 3], reach: i32) -> bool {
        Near::build(&self.map, &Self::ring_corners(point, reach), 1.0).is_some()
    }

    /// The Spawn (`CONTEXT.md`): the one place on this Planet where every character starts, chosen
    /// from the seed and kept on the world map (#262). It is the ground point; [`Planet::spawn_info`]
    /// gives its facing, view, score and fallback step too.
    pub fn spawn(&self) -> [f64; 3] {
        self.map.spawn().point
    }

    /// The Spawn of this Planet, with its facing, view, score and the fallback step that chose it.
    pub fn spawn_info(&self) -> &Spawn {
        self.map.spawn()
    }

    /// The unit direction along the ground the character starts facing: toward the Spawn's best
    /// view, or the default way ahead if it has none.
    pub fn spawn_facing(&self) -> [f64; 3] {
        self.map.spawn().facing
    }

    /// The point of the ground in the direction `direction`: on the ray from the centre, at the
    /// height that [`Planet::ground_height`] says.
    fn ground_point(&self, direction: [f64; 3]) -> [f64; 3] {
        let up = direction.map(|d| d / distance(direction));
        let radius = self.shape.sea + self.ground_height(up);
        up.map(|u| u * radius)
    }

    /// The tubes of the caves of the cubes in the box from `low` to `high` (see
    /// [`Planet::cave_mouths`] for how big a box to ask for): the generator's own, for a camera
    /// that goes into a cave and for the tests that check where one is.
    pub fn cave_tubes(&self, low: [f64; 3], high: [f64; 3]) -> Vec<crate::Tube> {
        self.caves.tubes_in(low, high)
    }

    /// Points on the ground, in Voxels from the centre, where a cave opens to the surface: one
    /// for each tube of the caves of the cubes in the box from `low` to `high` that comes within
    /// four fifths of its radius of the ground from below, at the first such place along it. For a
    /// debug camera to go to, and for tests. The caves are made as they are asked for, so the box
    /// is a few cubes (1 km) of ground and not the Planet: it takes a few milliseconds each.
    pub fn cave_mouths(&self, low: [f64; 3], high: [f64; 3]) -> Vec<[f64; 3]> {
        let mut mouths = Vec::new();
        for tube in self.caves.tubes_in(low, high) {
            let length = distance(std::array::from_fn(|a| tube.b[a] - tube.a[a]));
            // A step is 2 m, which no tube is narrower than.
            let steps = (length / f64::from(voxels(2.0))).ceil().max(1.0) as u32;
            let mouth = (0..=steps).find_map(|k| {
                let along = f64::from(k) / f64::from(steps);
                let at: [f64; 3] =
                    std::array::from_fn(|a| tube.a[a] + (tube.b[a] - tube.a[a]) * along);
                let radius = tube.ra + (tube.rb - tube.ra) * along;
                let height = distance(at);
                let ground = self.ground_height(at);
                let depth = self.shape.sea + ground - height;
                (ground >= f64::from(SEA_LEVEL) && (0.0..=0.8 * radius).contains(&depth))
                    .then(|| at.map(|c| c / height * (self.shape.sea + ground)))
            });
            mouths.extend(mouth);
        }
        mouths
    }

    /// Whether no cave is within `reach` Voxels and two bricks of the line from the centre through
    /// `ground`, a point on the ground, from the bottom of the caves under the lowest ground
    /// within `reach` to a brick over the highest (the ground rises and falls across the ring,
    /// and a tube is as far under the ground as the ground there is).
    #[cfg(test)]
    fn clear_of_caves(&self, ground: [f64; 3], reach: i32) -> bool {
        let _part = parts::scope(Part::Formations);
        let (lowest, highest) = self.heights_near(ground, reach);
        self.clear_of_caves_with_bounds(ground, reach, lowest, highest)
    }

    /// [`Planet::clear_of_caves`] with the ring's height bounds already found.
    fn clear_of_caves_with_bounds(
        &self,
        ground: [f64; 3],
        reach: i32,
        lowest: f64,
        highest: f64,
    ) -> bool {
        let up = ground.map(|c| c / distance(ground));
        let at = |height: f64| -> [f64; 3] { up.map(|u| u * (self.shape.sea + height)) };
        self.caves.clear_of(
            at(lowest - (caves::MAX_DEPTH + 2.0 * caves::MAX_TUBE_RADIUS)),
            at(highest + f64::from(BRICK_SIZE)),
            f64::from(reach + 2 * BRICK_SIZE),
        )
    }

    /// Whether no Formation that adds to the Relief is allowed overhead of the ring of `reach`
    /// Voxels round `ground`, a point on the ground: no kind that the world map allows at the ring,
    /// or within a kind's reach of it (the Spawn's "no Formation allowed overhead" test, #297).
    /// The Spawn is not set down under a sky island, nor a spire that a coarse view of it would
    /// hide. True wherever no added kind is allowed within reach of the ring.
    fn clear_of_formations(&self, ground: [f64; 3], reach: i32) -> bool {
        if !self.formations.adds() {
            return true;
        }
        let mut places = Self::ring_corners(ground, reach).to_vec();
        places.push(ground);
        self.formations
            .none_allowed_over(&self.map, &places, f64::from(reach))
    }

    /// A store of the ground within `reach` Voxels of the line from the centre through `spawn`
    /// (see [`Planet::spawn`]): every brick that is not air, from the bottom of the strata
    /// there to above the highest ground or the sea. Where it holds no brick it reads as the
    /// Planet's own at level 0 inside and below the region, and as air elsewhere, in constant
    /// time (see [`RegionSource`]): so the deep rock under the region costs a flag, not memory,
    /// and the ground just outside it is not there until it is streamed (#49).
    pub fn region_around(&self, spawn: [f64; 3], reach: i32) -> BrickStore {
        self.region_around_on(machine::threads(), spawn, reach)
    }

    /// [`Planet::region_around`] on `threads` threads (the tests make the region on 1, 4 and more
    /// than the machine has, #397).
    pub fn region_around_on(&self, threads: usize, spawn: [f64; 3], reach: i32) -> BrickStore {
        let (source, found) = self.region_bricks_on(threads, spawn, reach);
        let mut store = BrickStore::new();
        store.set_source(source);
        for (coord, brick) in found {
            store.insert(coord, brick);
        }
        store
    }

    /// Distance along the region's axis of the top of a region round `spawn`, `across` wide, whose
    /// ground is at most `high` above the sea: a brick above that, and the crystal clusters that
    /// stand on the ground below it where the region is in or near crystal country (#204): the
    /// country test is of the corners and middle of the cube that holds the region's width.
    fn region_top(&self, high: f64, spawn: [f64; 3], across: f64) -> f64 {
        let top = self.shape.sea + high.max(0.0) + f64::from(BRICK_SIZE);
        let low = spawn.map(|c| c - across);
        let high_corner = spawn.map(|c| c + across);
        top + self
            .crystal_reach(0, low, high_corner)
            .max(self.tree_reach(0, low, high_corner))
            .max(self.plant_reach(trees::Layer::Middle, 0, low, high_corner))
            .max(self.plant_reach(trees::Layer::Undergrowth, 0, low, high_corner))
            .max(self.plant_reach(trees::Layer::Giants, 0, low, high_corner))
            .max(self.formation_reach(low, high_corner))
    }

    /// The region round `spawn`: the cylinder of bricks that [`Planet::region_bricks`] makes and
    /// the box of brick coordinates that holds it.
    fn region(&self, spawn: [f64; 3], reach: i32) -> Region {
        let (low, high) = self.heights_near(spawn, reach);
        let up = spawn.map(|c| c / distance(spawn));
        // Along `up`, from two bricks below the lowest strata (the sphere curves up at the sides
        // of the cylinder, by a few Voxels) to a brick above the highest ground or the sea;
        // across it, `reach` and a brick.
        let bottom = self.shape.sea + low - f64::from(STRATA_DEPTH + 2 * BRICK_SIZE);
        let across = f64::from(reach + BRICK_SIZE) + REACH;
        let top = self.region_top(high, spawn, across);
        let ends = [bottom, top].map(|a| up.map(|u| u * a));
        let corner = |pick: fn(f64, f64) -> f64, margin: f64| {
            BrickCoord(std::array::from_fn(|a| {
                ((pick(ends[0][a], ends[1][a]) + margin) / f64::from(BRICK_SIZE)).floor() as i32
            }))
        };
        let (min, max) = (corner(f64::min, -across), corner(f64::max, across));
        Region {
            source: RegionSource {
                planet: self.clone(),
                up,
                bottom,
                across,
            },
            top,
            min,
            max,
        }
    }

    /// The bricks of [`Planet::region_around`] and what that store reads where it holds none.
    fn region_bricks_on(
        &self,
        threads: usize,
        spawn: [f64; 3],
        reach: i32,
    ) -> (RegionSource, Vec<(BrickCoord, Brick)>) {
        let region = self.region(spawn, reach);
        // The cylinder's axis-aligned box can be huge at a face corner where all three of its
        // directions are large, so each column of constant x and y is cut to the z range that can
        // be inside the cylinder before its bricks are tested (#397).
        let (min, max) = (region.min.0, region.max.0);
        let rows = (max[1] - min[1] + 1).max(0) as usize;
        let columns = (max[0] - min[0] + 1).max(0) as usize * rows;
        let found = machine::par_pieces(columns, threads, |n| {
            let x = min[0] + (n / rows) as i32;
            let y = min[1] + (n % rows) as i32;
            let mut kept = Vec::new();
            if let Some((lo, hi)) = region.z_span(x, y) {
                for z in lo..=hi {
                    let coord = BrickCoord([x, y, z]);
                    if region.contains(coord) {
                        let brick = self.brick(coord);
                        if !brick.is_air() {
                            kept.push((coord, brick));
                        }
                    }
                }
            }
            kept
        })
        .into_iter()
        .flatten()
        .collect();
        (region.source, found)
    }

    /// The coordinates of the bricks that [`Planet::crust_around`] asks the generator for, in
    /// the order of its pieces: every brick of the region round `spawn`, air included (a brick
    /// that comes out as air is not stored, but it was generated). Nothing is generated here. The
    /// generator bench times [`Planet::brick`] over them on one thread: the ring is the work that
    /// start-up waits for, and its cost per brick is the budget of the terrain (#247).
    pub fn crust_coords(&self, spawn: [f64; 3], reach: i32) -> Vec<BrickCoord> {
        let region = self.region(spawn, reach);
        let (min, max) = (region.min.0, region.max.0);
        let mut coords = Vec::new();
        for x in min[0]..=max[0] {
            for y in min[1]..=max[1] {
                let Some((lo, hi)) = region.z_span(x, y) else {
                    continue;
                };
                for z in lo..=hi {
                    let coord = BrickCoord([x, y, z]);
                    if region.contains(coord) {
                        coords.push(coord);
                    }
                }
            }
        }
        coords
    }

    /// The spawn ring: the full crust at level 0 within `reach` Voxels of the line from the
    /// centre through `spawn`, as [`Planet::region_around`] has it, in a store that reads the
    /// Planet itself ([`PlanetSource`]) where it holds nothing, instead of the region's cheap
    /// stand-ins. So the store is the Planet everywhere, the ring is the part of it that is
    /// already generated, and a brick outside the ring costs a generation to read. It has a
    /// pyramid of `levels` levels above level 0 that holds no brick yet.
    pub fn crust_around(&self, spawn: [f64; 3], reach: i32, levels: usize) -> BrickStore {
        let (_, found) = self.region_bricks_on(machine::threads(), spawn, reach);
        let mut store = BrickStore::new();
        store.set_source(PlanetSource::new(self.clone()));
        // The pyramid is made of nothing: its bricks are generated and held as they are wanted.
        store.build_lod(levels);
        // Room for all of them first: the table doubled and moved its entries a dozen times over
        // a million bricks, on one thread, in the time the player waits (#269).
        store.reserve(&[found.len()]);
        // The water entries of the ring's bricks (#366), worked out on all the threads in pieces of
        // a fixed size: a brick with no water costs a scan of its palette, so the million bricks
        // of the ring must not be one thread's loop.
        let entries = machine::par_map(&found, 512, machine::threads(), |(coord, brick)| {
            self.water_entry(0, *coord, brick)
        });
        for ((coord, brick), entry) in found.into_iter().zip(entries) {
            store.insert(coord, brick);
            if let Some(entry) = entry {
                store.hold_water(0, coord, entry);
            }
        }
        store
    }

    /// Whether every Voxel of level 0 under the brick at `coord` of mip `level` is solid, for
    /// certain: it is wholly in the interior, or wholly below the lowest the ground can be
    /// within its box (from the few texels of the world map that the box is over, as
    /// [`Planet::brick`] decides most bricks), and no cave can be in it: it is deeper than the
    /// caves go, under the sea, or has no tube of the caves near it. `false` means that it is
    /// not known, not that it has air. The strata and everything below them are solid, so this
    /// holds for every brick that is a brick or so under the ground and not near a cave, which
    /// is nearly all of the crust. So does a brick wholly in the sea, above the ground and below
    /// sea level, which is all water.
    /// At level 0, near the ground, the ground that the fill reads decides most bricks instead, at
    /// about a tenth of the cost (#562).
    pub fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = parts::scope(Part::Proof);
        let told = (level == 0 && !self.shape.inside_interior(level, coord))
            .then(|| self.filled_solid_below(coord))
            .flatten();
        told.unwrap_or_else(|| self.solid_below_with(level, coord, true))
    }

    /// [`Planet::solid_below`], with or without the caves: without, it is what the ground alone
    /// proves.
    fn solid_below_with(&self, level: usize, coord: BrickCoord, caves: bool) -> bool {
        if self.shape.inside_interior(level, coord) {
            return true;
        }
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, far) = radii_of_box(low, high);
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] })
        });
        let sea = self.shape.sea;
        // A box that reaches above the sea is not solid where the ground at one point of it is
        // under its top, since the lowest ground of the box is no higher than that: one column,
        // where the bounds over the whole box cost ten times as much (#544). Nearly every brick
        // that is not solid is told so here.
        if far >= sea
            && near > sea / 2.0
            && sea + self.height_in(low, high) + ROUNDING - far - SLACK <= 0.0
        {
            return false;
        }
        let (lowest, highest) = self.ground_range(&corners, 1.0);
        // Wholly above the ground and below the sea: water, or ice on a polar sea, which are
        // solid, and no cave is there (the deep sea is most of the bricks that no ground proves).
        if far < sea && sea + highest - near + SLACK <= 0.0 {
            return true;
        }
        let mut shallowest = sea + lowest - far - SLACK;
        if shallowest <= 0.0 {
            // The bounds are [`tiles::MARGIN`] wide of the tiles' ground, which kept a whole
            // layer of buried bricks more than it need (#562). For a level-0 brick whose
            // middle is under the ground, plain ground is read itself. The margin is little
            // beside a wider brick, and the tiles under one cost too much to read.
            if level > 0 || sea + self.height_in(low, high) + ROUNDING - far - SLACK <= 0.0 {
                return false;
            }
            match self.least_plain_ground(coord) {
                Some(least) if sea + least - far - SLACK > 0.0 => {
                    shallowest = sea + least - far - SLACK;
                }
                _ => return false,
            }
        }
        // The Voxels are at `low` to `high` less one, so the box holds them all. A carving shape
        // near the box (a tube of the caves) may be in it, however wide the Voxels, since this is
        // about Voxels of level 0. An added Formation takes nothing from what is solid. The
        // shapes are made as they are asked for, cube by cube: a kind that cannot be asked for a
        // brick this wide says it may touch it (`Kind::touches`), and it is not known to be solid.
        !caves
            || !self.formations.may_carve_box(
                &self.map,
                (low, high),
                1.0,
                (shallowest, highest, f64::from(SEA_LEVEL)),
            )
    }

    /// The height of the ground above sea level at the middle of the box from `low` to `high`,
    /// which is away from the Planet's centre, with the rivers and lakes there: what
    /// [`Planet::ground_range`] of the box holds between its ends. So a proof that fails for this
    /// height alone fails for the box's bounds too, without working them out.
    fn height_in(&self, low: [f64; 3], high: [f64; 3]) -> f64 {
        let point: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
        let mut cache = detail::Cache::default();
        let fields = self.map.fields_at_sized(point, 1.0, &mut cache.warp);
        fields.elevation
            + self
                .relief_at(point, distance(point), fields, 1.0, &mut cache)
                .offset
    }

    /// Whether a box of `corners`, whose nearest point is `near` from the centre, is `reach` or
    /// more above the highest ground under it and `over_water` or more above the highest river
    /// and lake.
    fn clears_ground_and_water(
        &self,
        corners: &[[f64; 3]],
        near: f64,
        reach: f64,
        over_water: f64,
    ) -> bool {
        let river = Near::build(&self.map, corners, 1.0);
        let bounds = self.ground_range_water(corners, 1.0, river.as_ref());
        // A lake's or a river's surface can sit above the ground under it, so the highest
        // surface under the box is the higher of the ground and the water.
        // A Glacier's ice (#418) stands on the ground, so it is a surface of its own.
        let highest = (bounds.high + reach)
            .max(bounds.water + over_water)
            .max(bounds.ice + reach);
        near >= self.shape.sea + highest + SLACK
    }

    /// Whether every Voxel of level 0 under the brick at `coord` of mip `level` is air, for
    /// certain: it is wholly above the highest ground that its box is over (from the few texels of
    /// the world map that the box is over, as [`Planet::solid_below`] has it) and the surface of
    /// any lake or river water over it, and above the crystals on it where there may be some,
    /// and above the sea. Water and ice below sea level are solid, so the box must be out of the
    /// sea, and caves only carve, so they do not matter. `false` means that it is not known, not
    /// that there is ground: a coarse brick over a slope reads as air where the ground pokes up
    /// half a Voxel into it, and this is `false` for it. Most bricks are decided by a distance or
    /// two: the sky high above the ground by one.
    pub fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = parts::scope(Part::Proof);
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, _) = radii_of_box(low, high);
        // Nothing on the Planet is this far out, and nothing below the sea is air.
        if near >= f64::from(self.shape.max) {
            return true;
        }
        if near < self.shape.sea {
            return false;
        }
        // Whether the box reaches into `reach` over the ground at its middle: then it is not that
        // far above the highest ground under it, whose bounds need not be worked out (#544).
        let height = self.height_in(low, high);
        let into = |reach: f64| near < self.shape.sea + height + reach + SLACK - ROUNDING;
        // In the ground or on it: no reach is above it, so the reaches need not be found.
        if into(0.0) {
            return false;
        }
        // A crystal cluster (#204) stands up to its reach above the ground, in the air of a brick
        // of its levels, and grows on ground that is up to its reach to the side. A Plant (#205)
        // stands up to `PLANT_UP_REACH`.
        // The test is harder the further a reach is, so the box is decided without asking where the
        // Plants are (the dear part, with the Plants of every cube the box can be reached from)
        // when the crystals alone leave it not above the ground, or when the longest reach of a
        // Plant still leaves it above: only the bricks in the band of air that a Plant can
        // reach need to know whether one does.
        let above = |reach: f64, over_water: f64| {
            if into(reach) {
                return false;
            }
            let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                std::array::from_fn(|a| {
                    if i >> a & 1 == 0 {
                        low[a] - reach
                    } else {
                        high[a] + reach
                    }
                })
            });
            // A coarse brick is over thousands of channels' stretches, which are dear to find. Its
            // highest ground is no lower for any of them (see [`rivers::too_wide_to_cut`]), so
            // one that the ground alone already reaches into, by more than a Voxel of rounding,
            // is not above it.
            if rivers::too_wide_to_cut(&corners, f64::from(self.map.radius()))
                && near
                    < self.shape.sea
                        + self.ground_range_water(&corners, 1.0, None).high
                        + reach
                        + SLACK
                        - 1.0
            {
                return false;
            }
            self.clears_ground_and_water(&corners, near, reach, over_water)
        };
        // An added Formation (#297, #302) stands up to the reach of the kinds that the map allows
        // near the box, as a cluster does, but only where one of their shapes comes to the box
        // (#562): a kind may be allowed over a whole coast and stand in a few places of it. A box
        // above the whole reach needs no shape asked. This turns no `true` into `false`: a reach
        // is longer than the cover's and the crystals', so a box that is not above it is not
        // proven air by any test below.
        let mut formations = self.formation_reach(low, high);
        if formations != 0.0
            && level <= SHAPES_ASKED_TO
            && !above(formations, formations)
            && !self
                .formations
                .comes_to(&self.map, low, high, f64::from(1u32 << level))
        {
            formations = 0.0;
        }
        let crystals = self.crystal_reach(level, low, high).max(formations);
        if !self.plants {
            return above(crystals, crystals);
        }
        // A box that far above the ground as a Plant reaches is as far above it as anything
        // shorter reaches: the sky is told so by one bound over a box, not three (#544).
        let tallest = crystals.max(GIANT_UP_REACH);
        if above(tallest, tallest) {
            return true;
        }
        // Under a giant's reach (#528) but above every other Plant's, only a giant can be there.
        let giants = || {
            let level = level.min(self.plant_levels);
            self.plant_reach(trees::Layer::Giants, level, low, high) != 0.0
        };
        let longest = crystals.max(PLANT_UP_REACH);
        if above(longest, longest) {
            return !giants();
        }
        // Likewise the ground cover's reach and the crystals' on their own.
        let cover = crystals.max(COVER_UP_REACH);
        let clear_of_cover = above(cover, cover);
        if !clear_of_cover && !above(crystals, crystals) {
            return false;
        }
        // Each layer of Plants asks at its own levels: above the last level with its shapes the
        // layer has no Voxels in the brick itself, but the bricks under it do (the loader skips a
        // whole subtree on this answer), so the box is asked at the layer's last level, not
        // answered `true` for it. (A box above the layer's own reach is air at once, whatever its
        // level.)
        if self.tree_reach(level.min(self.plant_levels), low, high) != 0.0 || giants() {
            return false;
        }
        // The middle storey (#435) stands higher than the cover.
        let storey = crystals.max(MIDDLE_UP_REACH);
        if !(clear_of_cover && above(storey, storey))
            && self.plant_reach(trees::Layer::Middle, level.min(MIDDLE_MAX_LEVEL), low, high) != 0.0
        {
            return false;
        }
        // Blades of grass (#434) stand on any grassy ground, with no sites to ask, and never on
        // water (which the crystals' answer above has already cleared). Their reach is shorter
        // than the cover's.
        if !clear_of_cover && self.blades_on() && !above(BLADE_REACH, 0.0) {
            return false;
        }
        // The ground cover (#273) stands a few metres above the ground at most: only the bricks in
        // that band of air ask where its clumps are.
        clear_of_cover
            || self.plant_reach(
                trees::Layer::Undergrowth,
                level.min(self.cover_levels()),
                low,
                high,
            ) == 0.0
    }

    /// A brick of the Guard, if `coord` of `level` is one: as [`Planet::coarse_brick`] makes it,
    /// with whether it is solid all the way down; `None` for air, for a brick out of the ball the
    /// Planet is in, and for one wholly in the interior (a source gives those).
    fn guard_brick(&self, level: usize, coord: BrickCoord) -> Option<(Brick, bool)> {
        let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * size);
        let high = low.map(|l| l + size);
        if radii_of_box(low, high).0 >= f64::from(self.shape.max)
            || self.shape.inside_interior(level, coord)
        {
            return None;
        }
        let brick = self.coarse_brick(level, coord);
        (!brick.is_air()).then(|| (brick, self.solid_below(level, coord)))
    }

    /// The Guard: the bricks of the whole Planet at the mip levels `levels` (8 to 12, the top of
    /// the pyramid, in the client), each as [`Planet::coarse_brick`] makes it, except air and the
    /// bricks wholly in the interior (a source gives those; see [`PlanetSource`]). Generated on
    /// all the cores. Returned as `(level, coordinate, brick, solid_below)`, coarsest level first,
    /// where `solid_below` is [`Planet::solid_below`] of the brick, worked out on those cores too.
    pub fn guard(
        &self,
        levels: std::ops::RangeInclusive<usize>,
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        let mut out = Vec::new();
        for level in levels.rev() {
            assert!(level > 0, "level 0 is not coarse");
            // The bricks of this level that the ball the Planet is in touches.
            let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let reach = (f64::from(self.shape.max) / size).floor() as i32 + 1;
            let found = par_bricks(BrickCoord([-reach; 3]), BrickCoord([reach; 3]), |coord| {
                self.guard_brick(level, coord)
            });
            out.extend(
                found
                    .into_iter()
                    .map(|(coord, (brick, solid))| (level, coord, brick, solid)),
            );
        }
        out
    }

    /// The cells of the Guard (#220): the bricks of the pyramid's top level `top` that the ball
    /// the Planet is in touches, in coordinate order. The Guard is made a cell at a time, a cell
    /// being the bricks of its levels that lie under one of these ([`Planet::guard_cell`]): the
    /// cells together are [`Planet::guard`] and nothing else, and one that holds no brick (all
    /// air, or all interior) is still a cell.
    pub fn guard_cells(&self, top: usize) -> Vec<BrickCoord> {
        let size = f64::from(BRICK_SIZE) * f64::from(1u32 << top);
        let reach = (f64::from(self.shape.max) / size).floor() as i32 + 1;
        let mut cells = Vec::new();
        for x in -reach..=reach {
            for y in -reach..=reach {
                for z in -reach..=reach {
                    let low = [x, y, z].map(|c| f64::from(c) * size);
                    let high = low.map(|l| l + size);
                    if radii_of_box(low, high).0 < f64::from(self.shape.max) {
                        cells.push(BrickCoord([x, y, z]));
                    }
                }
            }
        }
        cells
    }

    /// The part of [`Planet::guard`] that lies under `cell`, a brick of level `top`: the bricks of
    /// `levels` (the levels up to `top`) whose ancestor at `top` is `cell`, as `(level,
    /// coordinate, brick, solid_below)`, coarsest level first. On the calling thread alone: the
    /// loader's workers each make a cell, and [`Planet::guard_in`] shares cells among the cores.
    pub fn guard_cell(
        &self,
        levels: std::ops::RangeInclusive<usize>,
        top: usize,
        cell: BrickCoord,
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        let mut out = Vec::new();
        for level in levels.rev() {
            assert!(
                level > 0 && level <= top,
                "level {level} of a Guard to {top}"
            );
            let span = 1i32 << (top - level);
            let low = cell.0.map(|c| c * span);
            for x in low[0]..low[0] + span {
                for y in low[1]..low[1] + span {
                    for z in low[2]..low[2] + span {
                        let coord = BrickCoord([x, y, z]);
                        if let Some((brick, solid)) = self.guard_brick(level, coord) {
                            out.push((level, coord, brick, solid));
                        }
                    }
                }
            }
        }
        out
    }

    /// [`Planet::guard_cell`] of each of `cells`, worked out on all the cores a cell at a time,
    /// and returned in the order of `cells`.
    pub fn guard_in(
        &self,
        levels: std::ops::RangeInclusive<usize>,
        top: usize,
        cells: &[BrickCoord],
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        self.guard_in_on(machine::threads(), levels, top, cells)
    }

    /// [`Planet::guard_in`] on `threads` threads (the tests make the same Guard on one, four and
    /// all).
    fn guard_in_on(
        &self,
        threads: usize,
        levels: std::ops::RangeInclusive<usize>,
        top: usize,
        cells: &[BrickCoord],
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        // A cell a piece, taken by the next free thread (a cell is thousands of bricks and costs
        // what its ground costs, so a share a thread would leave all but one waiting at the end),
        // and the cells come back in order.
        machine::par_pieces(cells.len(), threads, |at| {
            self.guard_cell(levels.clone(), top, cells[at])
        })
        .into_iter()
        .flatten()
        .collect()
    }
}

/// What a store reads where it holds no brick, when the Planet is to be drawn at every distance
/// (the LOD bands, #84): the Planet itself, generated on demand at the level asked for. A brick
/// of level 0 is [`Planet::brick`] and a coarse one is [`Planet::coarse_brick`], so the ground
/// far from where the store holds bricks is drawn at the level its distance asks for, and
/// costs a brick's worth of Voxels for each brick that holds ground. Measured on the client's
/// first view of the full-size Planet (#84): 3.0 million bricks, 228 s on eight cores, so a frame
/// must not wait on it: the client's store streams (`BrickStore::stream_from`), and the ring
/// loader (#86) reads the bricks of the first view on worker threads, a brick's children at a time, before
/// the scene asks the store for them. What reads this on the frame thread is an Edit, which
/// remakes the bricks over it, and the ones beside them, from their children.
///
/// A store holds the bricks that Edits changed and the region around the spawn; everything else
/// is this. Unedited bricks are a cache that can be regenerated from the seed (ADR 0002).
#[derive(Clone, Debug)]
pub struct PlanetSource {
    planet: Planet,
}

impl PlanetSource {
    pub fn new(planet: Planet) -> Self {
        Self { planet }
    }
}

impl BrickSource for PlanetSource {
    fn mix_from(&self) -> usize {
        if self.planet.far.mix {
            mix::FROM_LEVEL
        } else {
            usize::MAX
        }
    }

    /// The world map's pages (#417): a 1.5 GiB mapped file that the Guard and a long flight read
    /// all over, and that the game then reads near the player only.
    fn trim_pages(&self) {
        self.planet
            .map()
            .trim_pages(machine::profile().map_pages_budget());
    }

    /// Asking [`Planet::air_below`] of a level 0 brick took longer than building it (31 µs
    /// against 17 µs for one it says yes to), and it says yes to one in twenty (#544).
    fn builds_to_find_air(&self) -> bool {
        true
    }

    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            self.planet.brick(coord)
        } else {
            self.planet.coarse_brick(level, coord)
        }
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.solid_below(level, coord)
    }

    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.air_below(level, coord)
    }

    fn two_pass(&self, level: usize) -> bool {
        self.planet.two_pass(level)
    }

    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.planet.ground_brick(level, coord)
    }

    fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.planet.plant_brick(level, coord)
    }

    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        self.planet.has_plants(level, coord, ground)
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.clear_water(level, coord)
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.see_through(level, coord)
    }

    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.water_surface_in_reach(level, coord)
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.planet.water_entry(level, coord, brick)
    }

    fn guard_cell(
        &self,
        first: usize,
        top: usize,
        cell: BrickCoord,
    ) -> Vec<(usize, BrickCoord, Brick, bool)> {
        self.planet.guard_cell(first..=top, top, cell)
    }
}

/// The region round a point of the ground ([`Planet::region`]): its source, the distance of its top
/// along the axis, and the box of brick coordinates that holds it.
struct Region {
    source: RegionSource,
    top: f64,
    min: BrickCoord,
    max: BrickCoord,
}

impl Region {
    /// Whether the brick at `coord` is in the region's cylinder, which is what is generated.
    fn contains(&self, coord: BrickCoord) -> bool {
        let (along, sideways) = self.source.place(coord);
        !(along < self.source.bottom
            || along > self.top
            || sideways > self.source.across * self.source.across)
    }

    /// The brick z coordinates at `(x, y)` that can be in the region's cylinder: a conservative
    /// superset of the column's bricks in the box, so that the caller tests each with
    /// [`Region::contains`]. It solves the two inequalities of [`RegionSource::place`] for the
    /// z coordinate of the brick's centre directly, instead of scanning the box's whole z extent.
    fn z_span(&self, x: i32, y: i32) -> Option<(i32, i32)> {
        let source = &self.source;
        let up = source.up;
        let half = 3.5;
        let (cx, cy) = (
            f64::from(x) * f64::from(BRICK_SIZE) + half,
            f64::from(y) * f64::from(BRICK_SIZE) + half,
        );
        let along_xy = up[0] * cx + up[1] * cy;
        // The along-axis interval for cz = 8 z + 3.5.
        let (mut lo, mut hi) = (f64::NEG_INFINITY, f64::INFINITY);
        if up[2].abs() > 1e-12 {
            let a = (source.bottom - along_xy) / up[2];
            let b = (self.top - along_xy) / up[2];
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
        } else if along_xy < source.bottom || along_xy > self.top {
            return None;
        }
        // The sideways distance is |v + cz w| with v = (cx, cy, 0) - along_xy * up and
        // w = +z - up[2] * up. Its square is a quadratic in cz, and the cylinder needs it at
        // most `across`.
        let v = [
            cx - along_xy * up[0],
            cy - along_xy * up[1],
            -along_xy * up[2],
        ];
        let w = [-up[2] * up[0], -up[2] * up[1], 1.0 - up[2] * up[2]];
        let qa = w[0] * w[0] + w[1] * w[1] + w[2] * w[2];
        let qb = 2.0 * (v[0] * w[0] + v[1] * w[1] + v[2] * w[2]);
        let qc = v[0] * v[0] + v[1] * v[1] + v[2] * v[2] - source.across * source.across;
        if qa <= 1e-15 {
            if qc > 0.0 {
                return None;
            }
        } else {
            let disc = qb * qb - 4.0 * qa * qc;
            if disc < 0.0 {
                return None;
            }
            let root = disc.max(0.0).sqrt();
            let r0 = (-qb - root) / (2.0 * qa);
            let r1 = (-qb + root) / (2.0 * qa);
            lo = lo.max(r0);
            hi = hi.min(r1);
            if lo > hi {
                return None;
            }
        }
        let (zmin, zmax) = (self.min.0[2], self.max.0[2]);
        let (zmin_f, zmax_f) = (f64::from(zmin), f64::from(zmax));
        let to_lo = ((lo - half) / f64::from(BRICK_SIZE)).floor() - 1.0;
        let to_hi = ((hi - half) / f64::from(BRICK_SIZE)).ceil() + 1.0;
        let lo = if lo.is_finite() {
            to_lo.clamp(zmin_f, zmax_f) as i32
        } else {
            zmin
        };
        let hi = if hi.is_finite() {
            to_hi.clamp(zmin_f, zmax_f) as i32
        } else {
            zmax
        };
        (lo <= hi).then_some((lo, hi))
    }
}

/// What the store of [`Planet::region_around`] reads where it holds no brick. The store holds
/// every brick of the region that is not air, so a brick it does not hold is one of these, each
/// answered by a distance or two and never by generating anything (walking moves the renderer's
/// rings over hundreds of thousands of them at a time):
/// - at level 0, a brick that lies within the interior is the Planet's own, which is a flag
///   except where it is over the edge of the core;
/// - at level 0, a brick below the region (along the cylinder, under its bottom) is deep rock,
///   as the Planet's strata end above it (but the caves go 300 m down: under a spawn that is
///   so only where there are none, which [`Planet::spawn`] sees to);
/// - any other brick is air, though the Planet has ground beyond the region;
/// - at the coarse levels, a brick wholly within one layer of the interior is that layer, and
///   every other brick is air.
///
/// So only level 0 and level 1 are right within the region. From level 2 up, a coarse brick is
/// made from level 1 bricks that the store does not hold wherever the region has no brick under
/// them, and this reads them as air where the Planet has ground (the region's sides and bottom
/// edge, for instance), so such a brick downsamples air in place of ground. The Planet's ground
/// at the coarse levels exists as [`Planet::coarse_brick`], but costs a brick's worth of Voxels
/// for each brick that holds ground, far too much for the rings to pay as they move: streaming
/// it in on worker threads (#49) is what gives the coarse rings real terrain.
#[derive(Debug)]
struct RegionSource {
    planet: Planet,
    /// The unit vector along the cylinder of the region, away from the centre.
    up: [f64; 3],
    /// Distance along `up` of the bottom of the region.
    bottom: f64,
    /// Distance from the axis of the edge of the region, counting the reach of a brick.
    across: f64,
}

impl RegionSource {
    /// The distance of the middle of the brick at `coord` along the axis, and the square of its
    /// distance from it.
    fn place(&self, coord: BrickCoord) -> (f64, f64) {
        let centre = coord.origin().0.map(|o| f64::from(o) + 3.5);
        let along: f64 = (0..3).map(|a| centre[a] * self.up[a]).sum();
        (
            along,
            centre.iter().map(|c| c * c).sum::<f64>() - along * along,
        )
    }
}

impl BrickSource for RegionSource {
    fn mix_from(&self) -> usize {
        if self.planet.far.mix {
            mix::FROM_LEVEL
        } else {
            usize::MAX
        }
    }

    fn trim_pages(&self) {
        self.planet
            .map()
            .trim_pages(machine::profile().map_pages_budget());
    }

    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            if let Some(brick) = self.planet.interior_brick(&Samples::new(0, coord)) {
                return brick;
            }
            let (along, sideways) = self.place(coord);
            return if along < self.bottom && sideways <= self.across * self.across {
                Brick::solid(DEEP_ROCK)
            } else {
                Brick::AIR
            };
        }
        (self.planet.shape.layers().iter())
            .find(|&&(outer, _)| coord.within_ball_at(level, outer))
            .map_or(Brick::AIR, |&(_, material)| Brick::solid(material))
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.shape.inside_interior(level, coord)
    }

    /// What the Planet says: where it proves that all is air, this store reads air too, as it
    /// reads everything that the Planet does not have ground or sea in as air or rock.
    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.planet.air_below(level, coord)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::biomes::BiomeId;
    use crate::world_map::{NO_LAKE, PEAK, SEA_LEVEL, TEST_MAP_SIZE, TEST_RADIUS, Texel};
    use brick_store::VOXELS_PER_METRE;
    use std::sync::OnceLock;
    use surface::strata;

    const SEED: u64 = 0xB4A7_A9AC;
    /// Texels along a face of the world map the tests share.
    const SIZE: u32 = TEST_MAP_SIZE;
    /// Voxels around the spawn the tests take: the world map of the tests is too coarse for more.
    const SPAWN_REACH: i32 = 100;

    /// The id of the Biome called `name` in the table.
    fn named(name: &str) -> BiomeId {
        biomes::table().find(name).expect(name)
    }

    pub(super) fn planet() -> &'static Planet {
        static PLANET: OnceLock<Planet> = OnceLock::new();
        PLANET.get_or_init(|| Planet::new(WorldMap::with_radius(SEED, SIZE, TEST_RADIUS)))
    }

    /// [`planet`] without the blades of grass (#434): see [`Planet::without_blades`].
    fn unbladed_planet() -> &'static Planet {
        static PLANET: OnceLock<Planet> = OnceLock::new();
        PLANET.get_or_init(|| Planet::from_shared_map(planet().shared_map()).without_blades())
    }

    /// [`planet`] without Plants (#205): for the tests that hold the ground to what its Biomes
    /// and strata say, which a tree standing on it would hide.
    pub(super) fn terrain_planet() -> &'static Planet {
        static PLANET: OnceLock<Planet> = OnceLock::new();
        PLANET.get_or_init(|| Planet::from_shared_map(planet().shared_map()).without_plants())
    }

    /// The Voxel `radius` Voxels from the centre along `direction`.
    fn along(direction: [f64; 3], radius: f64) -> VoxelCoord {
        let length = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
        VoxelCoord(direction.map(|d| (d / length * radius).round() as i32))
    }

    /// [`Planet::may_be_bare`] asks the box's middle and the loose field range before the exact
    /// one: they must lie below and above it, and the answer must be the one the exact range
    /// alone gives.
    #[test]
    fn the_middle_and_the_loose_range_give_the_exact_answer_on_bare_ground() {
        let planet = terrain_planet();
        let from = planet.mixer.rock().0;
        let (mut boxes, mut sets, mut stepping) = (0, 0, 0);
        // The golden angle as a turn (its cosine and sine), stepped once a box.
        let (cos, sin) = (-0.737_368_878_078_320_4, 0.675_490_294_261_523_8);
        let mut turn: (f64, f64) = (1.0, 0.0);
        for n in 0..6000 {
            // A golden spiral over the sphere, so that every face and its edges are taken.
            let z = 1.0 - 2.0 * (f64::from(n) + 0.5) / 6000.0;
            turn = (turn.0 * cos - turn.1 * sin, turn.0 * sin + turn.1 * cos);
            let across = (1.0 - z * z).sqrt();
            let radius = planet.shape.sea;
            let centre = [across * turn.0, across * turn.1, z].map(|d| d * radius);
            let size = f64::from(1u32 << (n % 10));
            let corners: [[f64; 3]; 8] = std::array::from_fn(|c| {
                std::array::from_fn(|k| centre[k] + if c >> k & 1 == 0 { -4.0 } else { 4.0 } * size)
            });
            let exact = planet.map.field_range_sized(&corners, size).rough.1;
            let loose = planet.map.field_range_loose(&corners, size).rough.1;
            assert!(loose + 1e-9 >= exact, "box {n}: {loose} < {exact}");
            let middle = std::array::from_fn(|k| corners.iter().map(|c| c[k]).sum::<f64>() / 8.0);
            let cache = &mut crate::world_map::WarpCache::default();
            let rough = planet.map.fields_at_sized(middle, size, cache).rough;
            assert!(rough - 1e-9 <= exact, "box {n}: {rough} > {exact}");
            boxes += 1;
            let Some(set) = planet.layers_over(&corners, size, (0.0, 8.0 * size)) else {
                continue;
            };
            sets += 1;
            let old = set.steepest > from
                || set.steepest * planet.strata.most_steepening(exact, size) > from;
            assert_eq!(planet.may_be_bare(&corners, size, &set), old, "box {n}");
            stepping += u32::from(planet.strata.most_steepening(exact, size) > 1.0);
        }
        assert!(
            boxes == 6000 && sets > 1000 && stepping > 100,
            "{sets} {stepping}"
        );
    }

    /// The direction of the middle of the first texel for which `pick` holds, with no river or
    /// lake near it (a bank is its Biome's bank Material, and the tests of the strata want the Biome's own surface).
    /// Whether the Biome of the texel `(face, i, j)` holds for all texels within `reach` of it.
    pub(in crate::planet) fn biome_holds_round(face: usize, i: u32, j: u32, reach: i32) -> bool {
        let map = planet().map();
        let (i, j, last) = (i as i32, j as i32, map.size() as i32 - 1);
        if i < reach || j < reach || i + reach > last || j + reach > last {
            return false;
        }
        let here = map.texel(face, i as u32, j as u32).biome;
        (-reach..=reach).all(|dj| {
            (-reach..=reach)
                .all(|di| map.texel(face, (i + di) as u32, (j + dj) as u32).biome == here)
        })
    }

    fn find(pick: impl Fn(&Texel) -> bool) -> [f64; 3] {
        find_where(pick, |_| true)
    }

    /// [`find`], of a direction that `at` holds of as well.
    fn find_where(pick: impl Fn(&Texel) -> bool, at: impl Fn([f64; 3]) -> bool) -> [f64; 3] {
        let map = planet().map();
        (0..6)
            .flat_map(|f| {
                (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j)))
            })
            .filter(|&(f, i, j)| pick(&map.texel(f, i, j)))
            .map(|(f, i, j)| map.texel_direction(f, i, j))
            .find(|&d| Near::build(map, &[d], 1.0).is_none() && at(d) && !under_ice(d))
            .expect("the test map has such a texel")
    }

    /// Whether a Glacier (#418) stands on the column of `direction`, so its own ground is not
    /// the top of it.
    fn under_ice(direction: [f64; 3]) -> bool {
        planet().map().fields_at(direction).ice > planet().ground_height(direction)
    }

    /// The ice of a Glacier (#418): solid from the ground to its top with no hole in it and air
    /// over it (so no Plant on it), its Bricks as its Voxels, and the bounds knowing it.
    #[test]
    fn a_glacier_stands_on_its_ground_with_no_hole_and_air_over_it() {
        let planet = planet();
        let map = planet.map();
        let sea = planet.sea_radius();
        let mut cache = PictureGround::default();
        let (mut columns, mut thickest) = (0, 0.0f64);
        for (f, i, j, top) in map.glaciers().texels().step_by(7) {
            let texel = map.texel(f, i, j);
            if texel.elevation <= 0 || texel.lake != NO_LAKE || top <= texel.elevation {
                continue;
            }
            let d = map.texel_direction(f, i, j);
            let ice = map.fields_at(d).ice;
            let ground = planet.ground_height_cached(d, &mut cache);
            if ice - ground < 8.0 {
                continue;
            }
            let at = |height: f64| planet.voxel(along(d, sea + height));
            // An added Formation stands out of the ice as it does out of the ground: its Voxels
            // are its own.
            let formation = |height: f64| {
                let point = along(d, sea + height).0.map(f64::from);
                let adds = planet.adds_at(point, 1.0, &mut detail::Cache::default());
                planet.added_at(&adds, point, 1.0)
            };
            // Air from just over the top to well over it.
            for k in 0..40 {
                let over = ice + 2.0 + f64::from(k) * 4.0;
                assert!(
                    at(over).is_none() || formation(over),
                    "{:?} over the ice at {f} {i} {j}, {over} of {ground}..{ice}",
                    at(over)
                );
            }
            // Ice, or the snow or rubble on it, all the way down to the ground, and solid under
            // it; air only as a crevasse may be: near the top, well over the ground.
            let mut height = ice - 2.0;
            while height > ground + 4.0 {
                let voxel = at(height);
                let crevasse = voxel.is_none()
                    && ice - height <= glacier::DEEPEST * VOXELS_PER_METRE + 1.0
                    && height - ground >= glacier::KEEP_UNDER * VOXELS_PER_METRE - 4.0;
                assert!(
                    matches!(voxel, Some(m) if [GLACIER_ICE, BLUE_ICE, MORAINE, SNOW].contains(&m))
                        || crevasse
                        || formation(height),
                    "{voxel:?} in the ice at {f} {i} {j}, {height} of {ground}..{ice}"
                );
                height -= 1.0;
            }
            assert!(
                at(ground - 3.0).is_some(),
                "air under the ice at {f} {i} {j}"
            );
            // The Brick at the top says what the Voxels say, and the bounds do not take it for
            // air.
            let coord = along(d, sea + ice - 2.0).brick();
            assert!(!planet.air_below(0, coord), "{f} {i} {j}");
            if columns % 16 == 0 {
                let brick = planet.brick(coord);
                for k in 0..(BRICK_SIZE * BRICK_SIZE * BRICK_SIZE) {
                    let local = [
                        k % BRICK_SIZE,
                        k / BRICK_SIZE % BRICK_SIZE,
                        k / BRICK_SIZE / BRICK_SIZE,
                    ]
                    .map(|c| c as u8);
                    assert_eq!(
                        brick.get(local),
                        planet.voxel(coord.voxel(local)),
                        "{coord:?}"
                    );
                }
            }
            columns += 1;
            thickest = thickest.max(ice - ground);
        }
        println!("{columns} columns of ice, the thickest {thickest} Voxels");
        assert!(
            columns > 20,
            "only {columns} columns of ice on the test map"
        );
    }

    /// Rubble lies on a cirque's Glacier only where its ice is thin, under about 3 m.
    #[test]
    fn a_cirques_thicker_ice_has_no_rubble_on_it() {
        let planet = planet();
        let map = planet.map();
        let sea = planet.sea_radius();
        let mut cache = PictureGround::default();
        let most = (BOWL_RUBBLE_THICK_M[0] + BOWL_RUBBLE_THICK_M[1]) * VOXELS_PER_METRE;
        let mut columns = 0;
        for (f, i, j, top) in map.glaciers().texels() {
            if top <= map.texel(f, i, j).elevation {
                continue;
            }
            let d = map.texel_direction(f, i, j);
            let ice = map.fields_at(d).ice;
            let ground = planet.ground_height_cached(d, &mut cache);
            let point = along(d, sea + ice - 1.0).0.map(f64::from);
            let mut warp = crate::world_map::WarpCache::default();
            let surface = map.glacier_surface(point, 1.0, &mut warp);
            // Well thicker than the edge, and not near the 7 m and more of a valley's.
            if !surface.in_bowl() || !(most + 8.0..1.0e9).contains(&(ice - ground)) {
                continue;
            }
            columns += 1;
            let voxel = planet.voxel(along(d, sea + ice - 1.0));
            assert_ne!(voxel, Some(MORAINE), "rubble at {f} {i} {j}");
        }
        assert!(columns > 0, "no cirque with ice thicker than its edge");
    }

    /// A shape that holds everything, for a Formation that would hollow any place.
    struct Everything;

    impl formation::Shape for Everything {
        fn value(&self, _point: [f64; 3]) -> f64 {
            1e9
        }

        fn slope(&self) -> f64 {
            0.0
        }
    }

    #[test]
    fn no_formation_hollows_a_glacier_or_the_ground_just_under_it() {
        let planet = planet();
        let map = planet.map();
        let sea = planet.sea_radius();
        let carvers = [formation::Carver {
            shape: Arc::new(Everything),
            band: (1000.0 * VOXELS_PER_METRE, 1000.0 * VOXELS_PER_METRE),
        }];
        let mut cache = PictureGround::default();
        let (mut columns, mut deep) = (0, 0);
        for (f, i, j, _) in map.glaciers().texels().step_by(23) {
            let d = map.texel_direction(f, i, j);
            let ice = map.fields_at(d).ice;
            let ground = planet.ground_height_cached(d, &mut cache);
            if ground < 0.0 || ice - ground < 8.0 {
                continue;
            }
            let carved = |height: f64| {
                let point = along(d, sea + height).0.map(f64::from);
                planet.carved(point, 0.0, &carvers, &mut None)
            };
            assert!(!carved(ice - 4.0), "in the ice at {f} {i} {j}");
            assert!(
                !carved(ground + 2.0),
                "at the foot of the ice at {f} {i} {j}"
            );
            assert!(
                !carved(ground - 2.0 * VOXELS_PER_METRE),
                "under the ice at {f} {i} {j}"
            );
            deep += usize::from(carved(ground - 8.0 * VOXELS_PER_METRE));
            columns += 1;
        }
        // Deep under it a cave is as anywhere.
        assert!(columns > 20 && deep == columns, "{deep} of {columns}");
    }

    /// A brick decided as blue ice from the least ice over it ([`Planet::deep_in_ice`]) is the
    /// brick that working out each of its Voxels makes, at every level.
    #[test]
    fn a_brick_decided_as_deep_ice_is_the_brick_that_its_voxels_make() {
        let planet = planet();
        let (map, sea) = (planet.map(), planet.sea_radius());
        let ice_brick = Brick::solid(BLUE_ICE);
        let mut decided = [0; 6];
        for (f, i, j, _) in map.glaciers().texels().step_by(211) {
            let d = unwarped(map.texel_direction(f, i, j));
            let ice = map.fields_at(d).ice;
            if !ice.is_finite() {
                continue;
            }
            for (level, decided) in decided.iter_mut().enumerate() {
                // Down from where the crevasses end, a brick or 4 m at a time: the least ice over
                // the brick can be tens of metres under the ice right here.
                let step = f64::from(8u32 << level).max(4.0 * VOXELS_PER_METRE);
                for k in 0..24 {
                    let at = ice - glacier::DEEPEST * VOXELS_PER_METRE - f64::from(k - 2) * step;
                    let voxel = along(d, sea + at);
                    let coord = BrickCoord(voxel.0.map(|v| v >> (level + 3)));
                    let before = bricks_worked_out();
                    let brick = planet.terrain(level, coord);
                    if brick != ice_brick || bricks_worked_out() != before {
                        continue;
                    }
                    *decided += 1;
                    assert_eq!(
                        planet.evaluate(&Samples::new(level, coord)),
                        ice_brick,
                        "level {level} {coord:?}"
                    );
                }
            }
        }
        println!("decided as deep ice, by level: {decided:?}");
        assert!(decided.iter().all(|&count| count >= 10), "{decided:?}");
    }

    /// The direction from the centre to the place that the map's warp takes to `at`, a place on
    /// the map's sphere in metres.
    fn unwarped(at: [f64; 3]) -> [f64; 3] {
        let planet = planet();
        let unit = |v: [f64; 3]| {
            let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
            v.map(|c| c / length)
        };
        let want = unit(at);
        let mut direction = want;
        let mut cache = crate::world_map::WarpCache::default();
        for _ in 0..8 {
            let point = direction.map(|c| c * planet.sea_radius());
            let got = unit(planet.map().glacier_surface(point, 1.0, &mut cache).at);
            direction = unit(std::array::from_fn(|k| direction[k] + want[k] - got[k]));
        }
        direction
    }

    #[test]
    fn a_crevasse_is_a_gap_in_the_ice_that_never_reaches_the_ground() {
        let planet = planet();
        let map = planet.map();
        let sea = planet.sea_radius();
        let crevasses = &map.glaciers().marks().crevasses.items;
        let mut cache = PictureGround::default();
        let (mut tried, mut open, mut deepest, mut walls) = (0, 0, 0.0f64, 0);
        let mut holes = Vec::new();
        for c in crevasses
            .iter()
            .step_by(crevasses.len().div_ceil(300).max(1))
        {
            let d = unwarped(c.at.map(f64::from));
            let ice = map.fields_at(d).ice;
            let ground = planet.ground_height_cached(d, &mut cache);
            if ice - ground < (glacier::THICK_UNDER + 1.0) * VOXELS_PER_METRE {
                continue;
            }
            tried += 1;
            let mut found = false;
            let mut height = ice - 2.0;
            while height > ground + 4.0 {
                let coord = along(d, sea + height);
                if planet.voxel(coord).is_none() {
                    let below = (ice - height) / VOXELS_PER_METRE;
                    // Never down to the ground, never deeper than the deepest.
                    assert!(below <= glacier::DEEPEST + 0.1, "{below} m at {d:?}");
                    assert!(
                        (height - ground) / VOXELS_PER_METRE >= glacier::KEEP_UNDER - 0.2,
                        "{height} over {ground} at {d:?}"
                    );
                    // The bounds that skip bricks do not take it for rock or ice.
                    assert!(!planet.solid_below(0, coord.brick()), "{d:?} {height}");
                    deepest = deepest.max(below);
                    if !found {
                        holes.push(coord);
                    }
                    found = true;
                    // Deep in it, the wall beside is blue ice.
                    if below > 2.0 && walls < 50 {
                        let step = |n: i32| {
                            let mut next = coord;
                            next.0[0] += n;
                            next.0[1] += n;
                            next
                        };
                        let wall = (1..80)
                            .flat_map(|n| [step(n), step(-n)])
                            .find_map(|next| planet.voxel(next));
                        if let Some(wall) = wall {
                            assert_eq!(wall, BLUE_ICE, "{d:?} {height}");
                            walls += 1;
                        }
                    }
                }
                height -= 1.0;
            }
            open += usize::from(found);
        }
        println!("{open} of {tried} crevasses open, the deepest {deepest:.1} m, {walls} walls");
        assert!(tried >= 20 && open * 2 >= tried, "{open} of {tried}");
        assert!(
            (2.5..=glacier::DEEPEST + 0.1).contains(&deepest),
            "{deepest}"
        );
        assert!(walls >= 10, "{walls}");

        // The same Voxels from bricks made in any order, and as `voxel` says.
        let holes: Vec<_> = holes.into_iter().take(12).collect();
        let fresh = Planet::from_shared_map(planet.shared_map());
        let forward: Vec<_> = holes.iter().map(|v| planet.brick(v.brick())).collect();
        let mut back: Vec<_> = holes.iter().rev().map(|v| fresh.brick(v.brick())).collect();
        back.reverse();
        assert_eq!(forward, back);
        for (hole, brick) in holes.iter().zip(&forward) {
            let coord = hole.brick();
            for k in 0..(BRICK_SIZE * BRICK_SIZE * BRICK_SIZE) {
                let local = [
                    k % BRICK_SIZE,
                    k / BRICK_SIZE % BRICK_SIZE,
                    k / BRICK_SIZE / BRICK_SIZE,
                ]
                .map(|c| c as u8);
                assert_eq!(brick.get(local), planet.voxel(coord.voxel(local)));
            }
        }

        // A coarse Voxel is open only where some of the Voxels it stands for are: a crevasse
        // closes at a coarse level, and is never wider than it is.
        let mut coarse_air = 0;
        for level in 1..=3usize {
            let size = 1i32 << level;
            for hole in &holes {
                let coord = BrickCoord(hole.0.map(|c| c >> (3 + level)));
                let brick = planet.coarse_brick(level, coord);
                for k in 0..(BRICK_SIZE * BRICK_SIZE * BRICK_SIZE) {
                    let local = [
                        k % BRICK_SIZE,
                        k / BRICK_SIZE % BRICK_SIZE,
                        k / BRICK_SIZE / BRICK_SIZE,
                    ];
                    if brick.get(local.map(|c| c as u8)).is_some() {
                        continue;
                    }
                    let low: [i32; 3] =
                        std::array::from_fn(|a| coord.0[a] * BRICK_SIZE * size + local[a] * size);
                    let middle = low.map(|c| f64::from(c + size / 2));
                    let length = middle.iter().map(|c| c * c).sum::<f64>().sqrt();
                    let d = middle.map(|c| c / length);
                    let ice = map.fields_at(d).ice;
                    // Air inside the ice, not over it.
                    if ice - (length - sea) < f64::from(size) + VOXELS_PER_METRE * 0.5 {
                        continue;
                    }
                    coarse_air += 1;
                    let fine = (0..size * size * size).any(|n| {
                        let v = [n % size, n / size % size, n / size / size];
                        planet
                            .voxel(VoxelCoord(std::array::from_fn(|a| low[a] + v[a])))
                            .is_none()
                    });
                    assert!(fine, "level {level}: air at {low:?} and none under it");
                }
            }
        }
        assert!(coarse_air > 0, "no crevasse at a coarse level");
    }

    /// The Voxels of a column along `direction`, from `from` to `to` Voxels above sea level, as
    /// runs of equal ones, bottom first, with the height where each starts. Rounding a point to
    /// a Voxel moves it up to a Voxel off the column, which can flip a Voxel next to a boundary
    /// between layers, so a single Voxel unlike both its neighbours is taken to be like them.
    fn column(direction: [f64; 3], from: f64, to: f64) -> Vec<(f64, Option<Material>)> {
        let heights: Vec<f64> = (0..)
            .map(|k| from + f64::from(k))
            .take_while(|&h| h <= to)
            .collect();
        let mut voxels: Vec<_> = heights
            .iter()
            .map(|&h| planet().voxel(along(direction, planet().sea_radius() + h)))
            .collect();
        for k in 1..voxels.len() - 1 {
            if voxels[k - 1] == voxels[k + 1] {
                voxels[k] = voxels[k - 1];
            }
        }
        let mut runs: Vec<(f64, Option<Material>)> = Vec::new();
        for (h, voxel) in heights.into_iter().zip(voxels) {
            if runs.last().map(|r| r.1) != Some(voxel) {
                runs.push((h, voxel));
            }
        }
        runs
    }

    fn voxels_of(coord: BrickCoord) -> impl Iterator<Item = ([u8; 3], VoxelCoord)> {
        (0..512usize).map(move |i| {
            let local = [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8];
            (local, coord.voxel(local))
        })
    }

    /// Worlds already generated hold these ids; changing what they mean needs a
    /// `GENERATOR_VERSION` bump and new golden hashes.
    #[test]
    fn the_planet_constants_are_materials_of_the_shared_table() {
        let table = materials::MaterialTable::built_in();
        for (material, name) in [
            (SOIL, "soil"),
            (GRASSY_SOIL, "grassy soil"),
            (CLAY, "clay"),
            (GRAVEL, "gravel"),
            (SAND, "sand"),
            (SANDSTONE, "sandstone"),
            (LIMESTONE, "limestone"),
            (SHALE, "shale"),
            (GRANITE, "granite"),
            (BASALT, "basalt"),
            (OBSIDIAN, "obsidian"),
            (DEEP_ROCK, "deep rock"),
            (SNOW, "snow"),
            (ICE, "ice"),
            (MOLTEN_CORE, "molten core"),
            (WATER, "water"),
        ] {
            assert_eq!(table.get(material).map(|d| d.name.as_str()), Some(name));
        }
    }

    #[test]
    fn the_core_glows_and_the_ocean_is_water() {
        let table = materials::MaterialTable::built_in();
        assert!(table.get(MOLTEN_CORE).unwrap().emissive_intensity > 1.0);
        assert_eq!(table.get(WATER).unwrap().fluid, materials::FluidKind::Water);
    }

    #[test]
    fn every_biome_has_strata_that_end_where_the_deep_rock_begins() {
        for id in biomes::table().ids() {
            let strata = strata(id);
            assert!(strata.windows(2).all(|w| w[0].0 < w[1].0));
            assert_eq!(strata.last().unwrap().0, STRATA_DEPTH);
        }
        // Nothing the world map decides is inside the interior.
        // The test Planet's: 40 km, less the 4 km trench, the detail's 500 Voxels (the octaves'
        // reach down, 21.95 m, and the channels' 3 m), the beds' step (40 m, 800 Voxels) and the
        // strata. Slice 1 added the step to `DETAIL_REACH_DOWN` and missed this number.
        let down = 500 + strata::STEP_REACH as i32;
        assert_eq!(planet().interior_radius(), 800_000 - 80_000 - down - 960);
        assert_eq!(
            interior_radius(WORLD_RADIUS),
            2_000_000 - 80_000 - down - 960
        );
        assert_eq!(planet().molten_radius(), 160_000);
        assert!(planet().molten_radius() < planet().interior_radius());
    }

    #[test]
    fn the_centre_is_molten_then_deep_rock_going_out() {
        let at = |x: i32| planet().voxel(VoxelCoord([x, 0, 0]));
        assert_eq!(at(0), Some(MOLTEN_CORE));
        assert_eq!(at(planet().molten_radius()), Some(MOLTEN_CORE));
        assert_eq!(at(planet().molten_radius() + 1), Some(DEEP_ROCK));
        assert_eq!(at(planet().interior_radius()), Some(DEEP_ROCK));
    }

    #[test]
    fn deep_bricks_are_uniform_and_cost_a_flag() {
        for (c, want) in [
            ([0, 0, 0], MOLTEN_CORE),
            ([-1, -1, -1], MOLTEN_CORE),
            ([2000, 0, 0], MOLTEN_CORE),
            ([0, -30_000, 0], DEEP_ROCK),
            ([30_000, 30_000, 30_000], DEEP_ROCK),
            ([0, 0, 60_000], DEEP_ROCK),
        ] {
            let brick = planet().brick(BrickCoord(c));
            assert!(brick.is_uniform(), "{c:?}");
            assert_eq!(brick.get([3, 3, 3]), Some(want), "{c:?}");
            assert_eq!(brick.storage_bytes(), 0, "{c:?}");
        }
    }

    #[test]
    fn a_column_on_temperate_land_goes_deep_rock_limestone_clay_soil_grass_then_air() {
        let meadow = named("Meadow");
        // Well inside the Meadow: near a border the column can be a neighbour's (#362).
        let inside = |d: [f64; 3]| {
            let map = planet().map();
            let point = d.map(|c| c * planet().sea_radius());
            let (_, own) = map.fields_and_blend_sized(point, 1.0, &mut Default::default());
            let frayed = map.frayed_blend(point, 1.0, &mut Default::default());
            own.biomes
                .into_iter()
                .chain(frayed.biomes)
                .all(|b| b == meadow)
        };
        let d = find_where(
            |t| t.biome == meadow && (120..240).contains(&t.elevation),
            inside,
        );
        let surface = planet().ground_height(d);
        let runs = column(d, surface - 1040.0, surface + 40.0);
        // A grass tuft may stand on the ground; it is not a layer of it.
        let found: Vec<_> = runs
            .iter()
            .map(|r| r.1)
            .filter(|&material| material != Some(GRASS_TUFT))
            .collect();
        // The Meadow's limestone band and its bedrock, sediment's (#294), are one run.
        let want = [DEEP_ROCK, LIMESTONE, CLAY, SOIL, GRASSY_SOIL].map(Some);
        assert_eq!(found, [want.as_slice(), &[None]].concat());
        // Where each begins, in Voxels below the surface.
        for (run, metres) in runs[1..].iter().zip([48.0, 12.0, 4.0, 0.4, 0.0]) {
            let depth = metres * VOXELS_PER_METRE;
            assert!((surface - run.0 - depth).abs() <= 2.0, "{run:?} {depth}");
        }
    }

    #[test]
    fn the_surface_follows_the_biome() {
        let top = |pick: fn(&Texel) -> bool| {
            // On gentle ground: steep ground shows bedrock (#294).
            let d = find(|t| pick(t) && t.rough < 100);
            let surface = planet().ground_height(d);
            column(d, surface - 2.0, surface + 3.0)[0].1
        };
        assert_eq!(
            top(|t| t.biome == named("Meadow") && t.elevation >= 40),
            Some(GRASSY_SOIL)
        );
        assert_eq!(
            top(|t| t.biome == named("Desert dunes") && t.elevation >= 40),
            Some(SAND)
        );
        assert_eq!(
            top(|t| t.biome == named("Snowy plains") && t.elevation >= 40),
            Some(SNOW)
        );
        assert_eq!(
            top(|t| t.biome == named("Savanna") && t.elevation >= 40),
            Some(Material(21))
        );
    }

    #[test]
    fn the_strata_below_the_surface_differ_by_biome() {
        // The first texel of the biome whose column is solid down to 260 m: a cave or a lake's
        // basin can be under the first.
        let below = |biome| {
            let map = planet().map();
            (0..6)
                .flat_map(|f| {
                    (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j)))
                })
                .filter(|&(f, i, j)| {
                    let t = map.texel(f, i, j);
                    t.biome == biome && t.elevation >= 40
                })
                .find_map(|(f, i, j)| {
                    let d = map.texel_direction(f, i, j);
                    let surface = planet().ground_height(d);
                    column(d, surface - 1040.0, surface - 1.0)
                        .iter()
                        .map(|r| r.1)
                        .collect::<Option<Vec<_>>>()
                })
                .expect("the test map has such a column")
        };
        let all = ["Meadow", "Desert dunes", "Snowy plains", "Savanna"]
            .map(named)
            .map(below);
        for (k, a) in all.iter().enumerate() {
            assert_eq!(a[0], DEEP_ROCK);
            assert!(a.len() >= 5, "{a:?}");
            assert!(all[k + 1..].iter().all(|b| b != a), "{a:?}");
        }
    }

    #[test]
    fn an_ocean_column_is_seabed_then_water_up_to_sea_level_then_air() {
        let d = find(|t| t.biome == named("Warm shelf") && t.elevation < -160 && t.rough < 80);
        let surface = planet().ground_height(d);
        let runs = column(d, surface - 6.0, 60.0);
        let found: Vec<_> = runs.iter().map(|r| r.1).collect();
        assert_eq!(found, [Some(SAND), Some(WATER), None]);
        // The water reaches sea level: the first air is there.
        assert!((runs[2].0 - f64::from(SEA_LEVEL)).abs() <= 2.0, "{runs:?}");
    }

    #[test]
    fn land_is_not_flooded_and_the_sea_floor_is_under_water() {
        let map = planet().map();
        for face in 0..6 {
            for j in (0..map.size()).step_by(5) {
                for i in (0..map.size()).step_by(5) {
                    let texel = map.texel(face, i, j);
                    let d = map.texel_direction(face, i, j);
                    // The ground is the map's and the detail on it, which can dip a few metres
                    // under the sea by a coast or rise over it.
                    let ground = planet().ground_height(d);
                    if texel.elevation >= 0 && ground >= 2.0 {
                        // Just under the surface, and at sea level itself where it is higher.
                        for h in [ground - 2.0, -2.0, 0.0] {
                            let voxel = planet().voxel(along(d, planet().sea_radius() + h));
                            assert!(voxel != Some(WATER), "{face} {i} {j} {h}");
                        }
                    } else if ground < -20.0 {
                        let sea = planet().voxel(along(d, planet().sea_radius() - 18.0));
                        // A Glacier that reaches the sea (#418) stands on its floor, in place
                        // of the water.
                        let glacier = map.fields_at(d).ice > 0.0;
                        // Seagrass stands in the water too, up to 60 cm (12 Voxels) from the floor.
                        let want: &[Material] = if glacier {
                            &[GLACIER_ICE, BLUE_ICE]
                        } else if ground > -30.0 {
                            &[WATER, brick_store::SEAGRASS_MATERIAL]
                        } else {
                            &[WATER]
                        };
                        assert!(
                            sea.is_some_and(|m| want.contains(&m)),
                            "{sea:?} at {face} {i} {j}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn ocean_bricks_below_sea_level_are_water() {
        let d = find(|t| t.elevation < -160);
        let coord = along(d, planet().sea_radius() - 200.0).brick();
        let brick = planet().brick(coord);
        assert!(brick.is_uniform());
        assert_eq!(brick.get([0, 0, 0]), Some(WATER));
    }

    /// Directions from the centre through every kind of country, to take radial lines down.
    fn lines() -> Vec<[f64; 3]> {
        let mut lines = vec![[1.0, 0.0, 0.0], [0.3, -0.5, 0.8], [-0.2, -0.9, -0.4]];
        for pick in [
            (|t: &Texel| t.biome == named("Desert dunes")) as fn(&Texel) -> bool,
            |t| t.biome == named("Snowy plains") && t.elevation > 0,
            |t| t.biome == named("Glacial peaks"),
            |t| t.elevation < -120,
            |t| (0..16).contains(&t.elevation),
            |t| t.elevation > 3200,
        ] {
            lines.push(find(pick));
        }
        lines
    }

    #[test]
    fn a_brick_is_what_its_voxels_are_wherever_it_is() {
        // Down radial lines, to the granite below the strata.
        for d in lines() {
            let surface = planet().ground_height(d);
            let mut h = surface - 1120.0;
            while h < surface.max(0.0) + 80.0 {
                let coord = along(d, planet().sea_radius() + h).brick();
                let brick = planet().brick(coord);
                for (local, voxel) in voxels_of(coord) {
                    assert_eq!(
                        brick.get(local),
                        planet().voxel(voxel),
                        "{d:?} {coord:?} {local:?}"
                    );
                }
                h += 5.0;
            }
        }
    }

    #[test]
    fn bricks_over_the_steepest_ground_and_a_texel_edge_are_what_their_voxels_are() {
        // The pair of neighbouring texels with the largest rise between them, and the middle of
        // them, which is where one texel's biome ends and the next begins.
        let map = planet().map();
        let (mut steepest, mut at) = (0, [0.0; 3]);
        for face in 0..6 {
            for j in 0..map.size() - 1 {
                for i in 0..map.size() - 1 {
                    let (a, b) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                    let rise = (a.elevation - b.elevation).abs();
                    if rise > steepest {
                        let (da, db) = (
                            map.texel_direction(face, i, j),
                            map.texel_direction(face, i + 1, j),
                        );
                        (steepest, at) = (rise, [0, 1, 2].map(|k| da[k] + db[k]));
                    }
                }
            }
        }
        assert!(steepest > 100, "{steepest}");
        let ground = planet().ground_height(at);
        let middle = along(at, planet().sea_radius() + ground).brick();
        for dx in -3..=3 {
            for dy in -3..=3 {
                for dz in -24..=24 {
                    let coord = BrickCoord([middle.0[0] + dx, middle.0[1] + dy, middle.0[2] + dz]);
                    let brick = planet().brick(coord);
                    for (local, voxel) in voxels_of(coord) {
                        assert_eq!(brick.get(local), planet().voxel(voxel), "{coord:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn bricks_across_the_interiors_boundaries_are_what_their_voxels_are() {
        for r in [planet().molten_radius(), planet().interior_radius(), 5] {
            for d in [[1.0, 0.0, 0.0], [1.0, 1.0, 1.0], [-0.3, 0.2, -1.0]] {
                for k in -12..=12 {
                    let coord = along(d, f64::from(r + k)).brick();
                    let brick = planet().brick(coord);
                    for (local, voxel) in voxels_of(coord) {
                        assert_eq!(brick.get(local), planet().voxel(voxel), "{coord:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_brick_is_generated_alone_and_the_same_every_time() {
        let d = find(|t| t.elevation > 40);
        let coord = along(d, planet().sea_radius() + planet().ground_height(d)).brick();
        let a = planet().brick(coord);
        let again = Planet::new(WorldMap::with_radius(SEED, SIZE, TEST_RADIUS)).brick(coord);
        assert_eq!(a.content_hash(), again.content_hash());
        assert!(!a.is_uniform());
        let other = Planet::new(WorldMap::with_radius(SEED + 1, SIZE, TEST_RADIUS)).brick(coord);
        assert_ne!(a.content_hash(), other.content_hash());
    }

    #[test]
    fn far_space_is_air() {
        assert!(planet().brick(BrickCoord([150_000, 0, 0])).is_air());
        assert!(
            planet()
                .brick(BrickCoord([i32::MIN / 8, i32::MAX / 8, 5]))
                .is_air()
        );
    }

    #[test]
    fn the_spawn_is_on_land_with_air_above_it() {
        let spawn = planet().spawn();
        assert!(planet().ground_height(spawn) >= 0.0);
        let radius = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        let voxel = |dr| planet().voxel(along(spawn, radius + dr));
        assert!(voxel(-3.0).is_some_and(|m| m != WATER));
        assert_eq!(voxel(3.0), None);
    }

    #[test]
    fn a_spawn_that_used_a_safety_keeping_step_is_safe() {
        for seed in [SEED, SEED + 1, SEED + 2, SEED + 3] {
            let planet = Planet::new(WorldMap::with_radius(seed, SIZE, TEST_RADIUS));
            let spawn = planet.spawn_info();
            if spawn.step.number() < 4 {
                assert!(
                    !planet.water_in_reach(spawn.point, SPAWN_REACH),
                    "the Spawn of seed {seed} has water in reach"
                );
                assert!(
                    planet.clear_of_caves(spawn.point, SPAWN_REACH),
                    "the Spawn of seed {seed} is over a cave"
                );
                assert!(
                    planet.clear_of_formations(spawn.point, SPAWN_REACH),
                    "the Spawn of seed {seed} is under a Formation"
                );
            }
        }
    }

    /// The bounds of the ring's heights (`heights_near`, which sets how high and how deep the
    /// region's bricks go) hold the ground at every sampled point of its square, are not wider
    /// than the one wide box's, and are within twice the ground's own variation (and 12 m: the
    /// shared warp (#417) moves each tile's box by up to 403 m, so a flat Spawn that varies 5 m
    /// is bounded 19 m; the sites on slopes are 1.1 to 1.6 times the variation): the bound over
    /// the one wide box was 2 to 9 times it (#295: the sets' excess bricks were that slack).
    #[test]
    fn the_rings_height_bounds_hold_the_ground_and_are_near_its_variation() {
        let planet = planet();
        let mut sites = vec![planet.spawn()];
        // A low, a middling and a high site of the land (the test map's elevations are bytes).
        for from in [SEA_LEVEL + 2, SEA_LEVEL + 30, SEA_LEVEL + 70] {
            let direction = find(|t| (from..from + 25).contains(&t.elevation));
            sites.push(planet.ground_point(direction));
        }
        let mut report = String::new();
        for site in sites {
            let (low, high) = planet.heights_near(site, SPAWN_REACH);
            let (wide_low, wide_high) =
                planet.ground_range(&Planet::ring_corners(site, SPAWN_REACH), 1.0);
            assert!(
                wide_low <= low && high <= wide_high,
                "{site:?}: tiles are tighter"
            );
            let square = Planet::ring_square(site, SPAWN_REACH);
            let (s0, t0, s1, t1) = (-square.half, -square.half, square.half, square.half);
            let (mut least, mut greatest) = (f64::INFINITY, f64::NEG_INFINITY);
            for i in 0..=40 {
                for j in 0..=40 {
                    let at = square.at(
                        s0 + (s1 - s0) * f64::from(i) / 40.0,
                        t0 + (t1 - t0) * f64::from(j) / 40.0,
                    );
                    let height = planet.ground_height(at);
                    assert!(
                        low <= height && height <= high,
                        "{site:?}: {low} {height} {high}"
                    );
                    least = least.min(height);
                    greatest = greatest.max(height);
                }
            }
            report += &format!(
                "{:.1} Voxels of bound over {:.1} of ground, the wide box {:.1}\n",
                high - low,
                greatest - least,
                wide_high - wide_low
            );
            assert!(
                high - low <= 2.0 * (greatest - least) + 12.0 * VOXELS_PER_METRE,
                "{report}"
            );
        }
        eprintln!("{report}");
    }

    #[test]
    fn a_region_is_as_tall_as_its_clusters_only_in_and_near_crystal_country() {
        use crate::planet::crystals::tests::scan;
        // Without the standing Formations, which stand up round the region too (#302).
        let planet =
            &Planet::without_standing_kinds(terrain_planet().shared_map()).without_plants();
        let across = f64::from(SPAWN_REACH + BRICK_SIZE) + REACH;
        let plain = planet.shape.sea + 30.0 + f64::from(BRICK_SIZE);
        // Round a cluster of the country: a brick above the ground and what a cluster stands up.
        for site in scan().ground.iter().take(5) {
            assert_eq!(
                planet.region_top(30.0, site.anchor, across),
                plain + crystals::REACH
            );
        }
        // Where the country is not near, it is the brick: the sea's side of every texel that is
        // not the country and has none within the region's width and the reach of a cluster.
        let map = planet.map();
        let mut clear = 0;
        for face in 0..6 {
            for j in (0..map.size()).step_by(7) {
                for i in (0..map.size()).step_by(7) {
                    let up = map.texel_direction(face, i, j);
                    let spawn = up.map(|c| c * (planet.shape.sea + 100.0));
                    // Every point of a grid of the region's width, and twice that.
                    let near = (0..125).any(|n| {
                        let p: [f64; 3] = std::array::from_fn(|a| {
                            let step = (n / 5usize.pow(a as u32) % 5) as f64 - 2.0;
                            spawn[a] + step * across
                        });
                        map.sample(p)
                            .extra
                            .contains(crate::world_map::Extra::CRYSTALS)
                    });
                    if !near {
                        clear += 1;
                        assert_eq!(planet.region_top(30.0, spawn, across), plain);
                    }
                }
            }
        }
        assert!(clear > 10, "{clear} places away from the country");
    }

    #[test]
    fn a_region_in_crystal_country_has_the_bricks_of_the_tops_of_its_clusters() {
        use crate::planet::crystals::tests::{brick_of, scan};
        let planet = planet();
        let mut checked = 0;
        for site in scan().ground.iter().take(3) {
            let store = planet.region_around(site.anchor, SPAWN_REACH);
            let point: [f64; 3] = std::array::from_fn(|a| {
                site.anchor[a] + site.normal[a] * (site.length - 3.0) * 0.9
            });
            let coord = brick_of(point, 0);
            let brick = planet.brick(coord);
            if !brick.is_air() {
                checked += 1;
                assert_eq!(store.brick(coord), Some(&brick), "{coord:?}");
            }
        }
        assert!(checked > 0);
    }

    #[test]
    fn the_region_around_the_spawn_is_the_same_at_1_4_and_all_threads_at_50_100_and_200_km() {
        let all = 3 * machine::threads();
        for (km, size) in [(50u32, 64u32), (100, 128), (200, 64)] {
            let radius = crate::world_map::scaling::radius_voxels(km);
            let map = WorldMap::with_radius(SEED, size, radius);
            let planet = Planet::without_standing_kinds(map);
            let spawn = planet.spawn();
            let mut first = None;
            for threads in [1, 4, all] {
                let hash = planet
                    .region_around_on(threads, spawn, SPAWN_REACH)
                    .content_hash();
                if let Some(want) = first {
                    assert_eq!(hash, want, "{km} km, {threads} threads");
                } else {
                    first = Some(hash);
                }
                eprintln!("{km} km, {threads} threads: region 0x{hash:016x}");
            }
        }
    }

    fn region() -> &'static BrickStore {
        static REGION: OnceLock<BrickStore> = OnceLock::new();
        REGION.get_or_init(|| {
            let spawn = planet().spawn();
            planet().region_around(spawn, SPAWN_REACH)
        })
    }

    #[test]
    fn every_map_has_a_spawn_on_land() {
        let spawn = planet().spawn();
        let info = planet().spawn_info();
        assert_eq!(spawn, info.point);
        assert!(planet().ground_height(spawn) >= 0.0);
        let radius = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        let voxel = |dr| planet().voxel(along(spawn, radius + dr));
        assert!(voxel(-3.0).is_some_and(|m| m != WATER));
        assert_eq!(voxel(3.0), None);
    }

    #[test]
    fn the_region_around_the_spawn_holds_the_ground_and_reads_the_rest_as_the_planet() {
        let spawn = planet().spawn();
        let store = region();
        assert!(!store.is_empty());
        for coord in store.sorted_coords() {
            let brick = store.brick(coord).unwrap();
            assert!(!brick.is_air());
            assert_eq!(brick.content_hash(), planet().brick(coord).content_hash());
        }
        // Down the line through the spawn, and down lines at the edge of the region either side
        // of it, from above the ground to the centre, every brick reads as the Planet's own,
        // held or not.
        let radius = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = spawn.map(|c| c / radius);
        let (_, aside) = tangents(up);
        let reach = f64::from(SPAWN_REACH);
        for offset in [0.0, 60.0, -60.0, reach, -reach] {
            for r in (0..=radius as i32 + 60).rev().step_by(37) {
                let point: [f64; 3] =
                    std::array::from_fn(|a| up[a] * f64::from(r) + aside[a] * offset);
                let coord = VoxelCoord(point.map(|c| c.round() as i32)).brick();
                assert_eq!(
                    store.brick_at(0, coord).content_hash(),
                    planet().brick(coord).content_hash(),
                    "{coord:?} at {r}, {offset} across"
                );
            }
        }
        // Deep bricks under the region are not held: they cost a source, not memory.
        let deep = along(spawn, radius - 12_000.0).brick();
        assert!(store.brick(deep).is_none());
        assert_eq!(*store.brick_at(0, deep), Brick::solid(DEEP_ROCK));
        assert_eq!(
            *store.brick_at(0, BrickCoord([0; 3])),
            Brick::solid(MOLTEN_CORE)
        );
        // Beside the region the Planet has ground, but the store does not, until it is streamed.
        let beside: [f64; 3] = std::array::from_fn(|a| spawn[a] + aside[a] * 160.0);
        let ground = planet().ground_height(beside);
        let far = along(beside, planet().sea_radius() + ground - 4.0).brick();
        assert!(store.brick_at(0, far).is_air());
        assert!(!planet().brick(far).is_air());
    }

    #[test]
    fn reading_bricks_the_region_does_not_hold_generates_nothing() {
        // Walking makes the renderer read hundreds of thousands of them at a time, around the
        // camera, so none may be worked out from the world map.
        let spawn = planet().spawn();
        let store = region();
        let at = along(spawn, f64::from(planet().radius())).brick().0;
        let before = BRICKS_MADE.with(|made| made.get());
        let mut read = 0;
        for x in -40..=40 {
            for y in -40..=40 {
                for z in -40..=40 {
                    let coord = BrickCoord([at[0] + x, at[1] + y, at[2] + z]);
                    if store.brick(coord).is_none() {
                        std::hint::black_box(store.brick_at(0, coord));
                        read += 1;
                    }
                }
            }
        }
        assert!(read > 100_000, "{read}");
        assert_eq!(BRICKS_MADE.with(|made| made.get()), before);
    }

    #[test]
    fn coarse_bricks_are_the_interiors_layers_where_they_lie_wholly_in_one() {
        let mut store = region().clone();
        store.build_lod(3);
        let at = |level, c| store.brick_at(level, BrickCoord(c)).into_owned();
        // Level 2 bricks are 32 Voxels across.
        assert_eq!(at(2, [100, 0, 0]), Brick::solid(MOLTEN_CORE));
        assert_eq!(at(2, [7000, 0, 0]), Brick::solid(DEEP_ROCK));
        // Over the core's edge (x = 160000 is brick 5000) it is the layer outside; over the
        // interior's edge, and beyond, it is air until coarse bricks are generated directly.
        assert_eq!(at(2, [5000, 0, 0]), Brick::solid(DEEP_ROCK));
        assert!(at(2, [24_346, 0, 0]).is_air());
        assert!(at(2, [100_000, 0, 0]).is_air());
        assert_eq!(at(0, [0, 0, 0]), planet().brick(BrickCoord([0, 0, 0])));
    }

    /// The coarse brick above `coord`, `levels` levels up.
    fn ancestor(coord: BrickCoord, levels: usize) -> BrickCoord {
        (0..levels).fold(coord, |c, _| c.parent())
    }

    /// The Voxels of a brick, by position in it.
    fn locals() -> impl Iterator<Item = [u8; 3]> {
        (0..512usize).map(|i| [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8])
    }

    /// Directions spread over the Planet, to take more radial lines than `lines` has.
    fn spread() -> impl Iterator<Item = [f64; 3]> {
        (1..=16).filter_map(|k: i32| {
            let d = [k * 37 % 17 - 8, k * 53 % 19 - 9, k * 71 % 23 - 11].map(f64::from);
            (d != [0.0; 3]).then_some(d)
        })
    }

    /// What a store reads where it holds no brick, for the tests of the pyramid: the Planet's
    /// bricks, at the mip level `above` levels over the store's own. The pyramid reads the Voxels
    /// beside the bricks that it makes a coarse brick from, to tell the ones that are exposed.
    #[derive(Debug)]
    struct Ground {
        planet: &'static Planet,
        above: usize,
    }

    impl BrickSource for Ground {
        fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
            planet_brick(self.planet, self.above + level, coord)
        }
    }

    /// The Planet's brick at `coord` of mip `level`, which may be 0.
    fn planet_brick(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
        match level {
            0 => planet.brick(coord),
            n => planet.coarse_brick(n, coord),
        }
    }

    /// The brick at `coord` of mip `level` as the pyramid's downsampling makes it from the Planet's
    /// bricks of level 0 under it, which are 8 to the power of `level`: the real thing.
    fn downsampled(planet: &'static Planet, level: usize, coord: BrickCoord) -> Brick {
        let side = 1 << level;
        let mut store = BrickStore::new();
        store.set_source(Ground { planet, above: 0 });
        for i in 0..side * side * side {
            let child = BrickCoord(std::array::from_fn(|a| {
                coord.0[a] * side + (i >> (level * a) & (side - 1))
            }));
            let brick = planet.brick(child);
            if !brick.is_air() {
                store.insert(child, brick);
            }
        }
        store.build_lod(level);
        store
            .level(level)
            .and_then(|held| held.brick(coord))
            .cloned()
            .unwrap_or(Brick::AIR)
    }

    /// Most Voxels of the coarse bricks that hold ground that may differ from the majority
    /// downsample of the Planet, as a fraction, at levels 1, 2, ...: the numbers measured (printed
    /// by the tests below) with a margin. The ground is not a boundary between layers that a
    /// Voxel can sit on either side of with the same majority, so the fraction grows with the
    /// Voxel's size, from under 1% at 10 cm to about 4% at 12.8 m.
    const TOLERANCE: [f64; 7] = [0.010, 0.028, 0.032, 0.022, 0.023, 0.040, 0.050];

    /// The fraction of the Voxels of the coarse bricks of mip `level` that hold ground that
    /// differ between [`Planet::coarse_brick`] and [`downsampled`]. Takes 8 times as long for
    /// each level.
    fn differing(level: usize) -> f64 {
        let (mut differ, mut total) = (0, 0);
        // The lines through every kind of country are enough where a brick costs this much.
        let more = if level < 2 {
            spread().collect()
        } else {
            Vec::new()
        };
        for d in lines().into_iter().chain(more) {
            let surface = planet().ground_height(d);
            let step = f64::from(BRICK_SIZE << level);
            let mut h = surface - 1120.0;
            while h < surface.max(0.0) + 80.0 {
                let coord = ancestor(along(d, planet().sea_radius() + h).brick(), level);
                h += step;
                let made = unbladed_planet().coarse_brick(level, coord);
                let real = downsampled(unbladed_planet(), level, coord);
                if made.is_uniform() && made == real {
                    continue;
                }
                differ += locals().filter(|&l| made.get(l) != real.get(l)).count();
                total += 512;
            }
        }
        let fraction = differ as f64 / total as f64;
        eprintln!("level {level}: {differ} of {total} Voxels differ, {fraction:.4}");
        assert!(
            total > 10_000,
            "level {level}: only {total} Voxels compared"
        );
        fraction
    }

    #[test]
    fn a_coarse_brick_over_the_ground_is_the_planets_downsampled_but_for_a_few_voxels() {
        for level in 1..=3 {
            assert!(differing(level) <= TOLERANCE[level - 1], "level {level}");
        }
    }

    /// Most of the Voxels with a crystal in them, in either brick, that may differ between
    /// [`Planet::coarse_brick`] and [`downsampled`], as a fraction, at levels 1 to
    /// [`CRYSTAL_MAX_LEVEL`], in the bricks of the longest clusters on the ground and, apart, in
    /// caves: the numbers measured (printed by the test below) with a margin. A cluster is made of
    /// thin prisms, so most of its Voxels are at an edge, which is more than the ground has and
    /// why these are higher than [`TOLERANCE`]. The test also bounds the amount of crystal (the
    /// larger count at most 1.5 times the smaller plus 20 Voxels, so a loose bound where counts are small): sampling a coarse Voxel only when a ball of 0.55 of its half-width fits
    /// in a prism (the first try) made 10% to 55% of the pyramid's crystal at levels 1 to 3 and
    /// differed in 27% to 60% of the Voxels.
    ///
    /// Caves at level 2 were 0.2998 on the ground of generator 9 after #290's second pass (0.26 held
    /// before; measured plus a quarter).
    ///
    /// Caves at level 3 have none, by the owner's decision of 2026-11-25: at 80 cm Voxels a cave
    /// cluster is 1 to 4 Voxels across, so per-Voxel agreement there is edge noise (58% of 124
    /// Voxels differ, nearly all of them the edge of a prism that one makes and the other does
    /// not). Only the amount of crystal is bounded there, by the larger count being at most 1.5
    /// times the smaller plus 20 Voxels (94 made, 82 downsampled; at 82 downsampled that accepts
    /// 42 to 143 made). Ground clusters keep the whole check at every level, and caves at 1 and 2.
    const CRYSTAL_TOLERANCE: [(&str, [Option<f64>; 3]); 2] = [
        ("ground", [Some(0.12), Some(0.26), Some(0.65)]),
        ("cave", [Some(0.16), Some(0.375), None]),
    ];

    /// How the crystal Voxels of the coarse bricks at `coords` of mip `level` differ from the
    /// pyramid's: (differ, compared, crystal Voxels made, crystal Voxels downsampled).
    fn crystal_difference(level: usize, coords: &[BrickCoord]) -> (usize, usize, usize, usize) {
        let is_crystal = |m: Option<Material>| m.is_some_and(|m| crystals::HUES.contains(&m));
        let (mut differ, mut total, mut made_crystal, mut real_crystal) = (0, 0, 0, 0);
        for coord in coords {
            let made = planet().coarse_brick(level, *coord);
            let real = downsampled(planet(), level, *coord);
            for l in locals() {
                let (m, r) = (made.get(l), real.get(l));
                made_crystal += usize::from(is_crystal(m));
                real_crystal += usize::from(is_crystal(r));
                if is_crystal(m) || is_crystal(r) {
                    total += 1;
                    differ += usize::from(m != r);
                }
            }
        }
        (differ, total, made_crystal, real_crystal)
    }

    #[test]
    fn a_coarse_brick_with_crystals_is_the_planets_downsampled_but_for_the_edges_of_the_clusters() {
        use crate::planet::crystals::tests::{along_prism, brick_of, scan};
        let scan = scan();
        for (set, (name, tolerance)) in [&scan.ground, &scan.cave]
            .into_iter()
            .zip(CRYSTAL_TOLERANCE)
        {
            let mut sites: Vec<_> = set.iter().collect();
            // The longest clusters first: at level 3 only they are more than a Voxel or two.
            sites.sort_by(|a, b| b.length.total_cmp(&a.length));
            for level in 1..=CRYSTAL_MAX_LEVEL {
                let mut coords: Vec<BrickCoord> = Vec::new();
                for site in &sites {
                    let coord = brick_of(along_prism(site), level);
                    if !coords.contains(&coord) {
                        coords.push(coord);
                    }
                }
                // A brick of level 3 is 512 bricks of level 0 to downsample.
                coords.truncate([60, 160, 160][level - 1]);
                let (differ, total, made, real) = crystal_difference(level, &coords);
                let fraction = differ as f64 / total.max(1) as f64;
                eprintln!(
                    "{name} level {level}: {differ} of {total} crystal Voxels differ, {fraction:.4} \
                     ({} bricks, {made} made, {real} downsampled)",
                    coords.len()
                );
                // Enough crystal Voxels to measure the fraction reliably, with the cave sites
                // of this map (cave level 2 had 241 in 60 bricks before #417's map, so take more).
                assert!(
                    total >= [1000, 500, 80][level - 1],
                    "{name} level {level}: only {total} Voxels compared"
                );
                if let Some(tolerance) = tolerance[level - 1] {
                    assert!(fraction <= tolerance, "{name} level {level}: {fraction}");
                }
                // The volume agrees too, loosely: the larger count is at most 1.5 times the smaller plus 20
                // Voxels (the 20 is what keeps the few Voxels of a coarse level from failing it).
                let (low, high) = (made.min(real), made.max(real));
                assert!(
                    high as f64 <= low as f64 * 1.5 + 20.0,
                    "{name} level {level}: {made} made and {real} downsampled"
                );
            }
        }
    }

    #[test]
    #[ignore = "takes minutes: it downsamples 8^4 to 8^7 bricks for each coarse brick"]
    fn a_coarser_brick_over_the_ground_is_the_planets_downsampled_but_for_a_few_voxels() {
        for level in 4..=TOLERANCE.len() {
            assert!(differing(level) <= TOLERANCE[level - 1], "level {level}");
        }
    }

    /// Most Voxels of the coarse bricks that hold ground that may differ from the majority
    /// downsample of the eight bricks one level finer that [`Planet::coarse_brick`] makes, as a
    /// fraction, at levels 9, 10, ...: the numbers measured (printed by the test below, 2.5% at
    /// level 9, 2.7% at level 10 and 1.9% to 2.4% from level 12) with a quarter more. These are
    /// the orbit levels, where the bricks under one are too many to make from the Planet, so this
    /// is the agreement that can be checked there. It is one step, not the whole way down: each
    /// finer brick is already a sample and not the Planet's majority.
    ///
    /// Level 9 is 0.034: since level 8 is made by the fill (#562), 3.29% of its Voxels differ
    /// (3.15% before). The level 9 bricks are the same bytes as before. The new differences are
    /// one rock shown for another (gravel and granite, limestone and sandstone), not air or
    /// water. The fill's coarse rule above level 8 does not change this count, and takes levels
    /// 13 to 15 to 3.0% to 4.0%, over their limits.
    const ORBIT_TOLERANCE: [f64; 7] = [0.034, 0.034, 0.033, 0.025, 0.026, 0.024, 0.031];

    /// The brick at `coord` of mip `level` as the pyramid's downsampling makes it from the eight
    /// bricks one level finer that [`Planet::coarse_brick`] generates, by the pyramid's own rule.
    fn downsampled_from_finer(planet: &'static Planet, level: usize, coord: BrickCoord) -> Brick {
        let mut store = BrickStore::new();
        store.set_source(Ground {
            planet,
            above: level - 1,
        });
        for child in coord.children() {
            let brick = planet_brick(planet, level - 1, child);
            if !brick.is_air() {
                store.insert(child, brick);
            }
        }
        store.build_lod(1);
        store.brick_at(1, coord).into_owned()
    }

    /// The bricks of mip `level` over the ground along each of `directions`: the brick over it,
    /// and the six that touch it, which hold the rest of it.
    fn bricks_over_the_ground(level: usize, directions: Vec<[f64; 3]>) -> Vec<BrickCoord> {
        let mut bricks = Vec::new();
        for d in directions {
            let surface = planet().ground_height(d);
            let over = ancestor(
                along(d, planet().sea_radius() + surface.max(0.0)).brick(),
                level,
            )
            .0;
            for i in 0..7_i32 {
                bricks.push(BrickCoord(std::array::from_fn(|a| {
                    over[a]
                        + if i > 0 && (i - 1) / 2 == a as i32 {
                            i % 2 * 2 - 1
                        } else {
                            0
                        }
                })));
            }
        }
        bricks
    }

    #[test]
    fn an_orbit_level_brick_is_its_eight_finer_bricks_downsampled_but_for_a_few_voxels() {
        for (n, tolerance) in ORBIT_TOLERANCE.into_iter().enumerate() {
            let level = 9 + n;
            let (mut differ, mut total) = (0, 0);
            let directions = lines().into_iter().chain(spread()).collect();
            for coord in bricks_over_the_ground(level, directions) {
                let made = planet().coarse_brick(level, coord);
                let real = downsampled_from_finer(planet(), level, coord);
                if made.is_uniform() && made == real {
                    continue;
                }
                differ += locals().filter(|&l| made.get(l) != real.get(l)).count();
                total += 512;
            }
            let fraction = differ as f64 / total as f64;
            eprintln!("level {level}: {differ} of {total} Voxels differ, {fraction:.4}");
            assert!(
                total >= 4_000,
                "level {level}: only {total} Voxels compared"
            );
            assert!(fraction <= tolerance, "level {level}: {fraction}");
        }
    }

    /// Most of the exposed Voxels of the coarse bricks that hold ground whose Material may differ
    /// from the pyramid's for the eight bricks one level finer that [`Planet::coarse_brick`]
    /// makes, as a fraction, at levels 1, 2, ...: the limits the pyramid had before the 12 km
    /// column (#287), which the numbers measured now (printed by the test below) are inside, but
    /// at levels 7 and 8, where the measured 4.4% and 4.9% are over the old 3.1% and 3.0%: the
    /// limits there are those numbers with a quarter more. The Voxels that are not exposed take
    /// the Material at their middles, as the pyramid's buried ones take the most common of theirs,
    /// and are not what this is about. It is one step from the finer level, as `ORBIT_TOLERANCE`
    /// is, and a Voxel that is air in the pyramid and solid in the Planet counts against it.
    ///
    /// The fraction grows with the level, from under 0.7% at levels 1 to 3 (1.2% and 0.7% at levels 1
    /// and 2 on the steeper ground of the default preset of #383, whose limits are those and a
    /// quarter more) to 11% at
    /// level 15 (its limit is 28%), because a Voxel then is wider than the ground's relief and
    /// the strata, and the two choices differ in what they look at: the Voxel's top for one, and
    /// for the other the Voxels of the finer level that have air beside them, which are lower
    /// where the ground slopes or is under the Voxel's top (a coarse Voxel's neighbour is far
    /// off). Without the surface rule it was 9% to 48% from level 4 to level 12, and 13% at
    /// level 15, where the Voxel's middle is in the deep rock.
    ///
    /// The Voxels that are a Plant's are not counted (#273): those the ground alone leaves air
    /// (the snow on a crown and its bark among them, #403) and those whose real Material is a
    /// ground cover's, a leaf or wood. A tuft or a stem is a part of a Voxel at level 0 and at
    /// least half a Voxel in radius at levels 1 and 2, as the rule for every Plant has it, so the
    /// Voxel is solid where the pyramid's mean of the finer Voxels is air, and that is a Plant's
    /// shape (which the tests of `trees` and `cover` hold to its clumps) and not the ground's
    /// Material. The tolerances are those the ground had before the cover, `main`'s (0.62% and
    /// 0.64% measured at levels 1 and 2 against 0.65%).
    const EXPOSED_TOLERANCE: [f64; 15] = [
        0.013, 0.008, 0.0088, 0.038, 0.117, 0.107, 0.109, 0.120, 0.113, 0.126, 0.141, 0.141, 0.155,
        0.191, 0.277,
    ];

    #[test]
    fn an_exposed_voxel_is_what_the_pyramid_makes_of_its_eight_finer_voxels_but_for_a_few() {
        for (n, tolerance) in EXPOSED_TOLERANCE.into_iter().enumerate() {
            let level = n + 1;
            let size = f64::from(1 << level);
            let (mut differ, mut solidity, mut total) = (0, 0, 0);
            let directions = lines().into_iter().chain(spread().step_by(2)).collect();
            for coord in bricks_over_the_ground(level, directions) {
                let made = unbladed_planet().coarse_brick(level, coord);
                if made.is_air() {
                    continue;
                }
                let real = downsampled_from_finer(unbladed_planet(), level, coord);
                let ground = unbladed_planet().terrain(level, coord);
                for local in locals().filter(|&l| made.get(l).is_some()) {
                    let exposed = (0..6).any(|face| {
                        let step = if face % 2 == 0 { -1 } else { 1 };
                        let mut next = local.map(i32::from);
                        next[face / 2] += step;
                        if (0..8).contains(&next[face / 2]) {
                            return made.get(next.map(|c| c as u8)).is_none();
                        }
                        let mut beside = middle(level, coord, local);
                        beside[face / 2] += f64::from(step) * size;
                        unbladed_planet().material_sized(beside, size).is_none()
                    });
                    // A Plant's own Voxels (see above) are not the ground's Material.
                    let plant = |m: Option<Material>| {
                        m.is_some_and(|m| {
                            COVER_MATERIALS.contains(&m) || LEAF_MATERIALS.contains(&m) || m == WOOD
                        })
                    };
                    if exposed && ground.get(local).is_some() && !plant(real.get(local)) {
                        total += 1;
                        differ += usize::from(real.get(local) != made.get(local));
                        solidity += usize::from(real.get(local).is_none());
                    }
                }
            }
            let fraction = differ as f64 / total as f64;
            eprintln!(
                "level {level}: {differ} of {total} exposed Voxels differ, {fraction:.4} \
                 ({solidity} are air in the pyramid)"
            );
            assert!(total >= 500, "level {level}: only {total} Voxels compared");
            assert!(fraction <= tolerance, "level {level}: {fraction}");
        }
    }

    /// Bricks of mip `level` down lines through every kind of country, and across the interior's
    /// boundaries.
    fn coarse_bricks_to_check(level: usize) -> Vec<BrickCoord> {
        let size = f64::from(1 << level);
        let mut coords = Vec::new();
        for d in lines() {
            let surface = planet().ground_height(d);
            let mut h = surface - 1120.0 - 8.0 * size;
            while h < surface.max(0.0) + 80.0 + 8.0 * size {
                coords.push(ancestor(along(d, planet().sea_radius() + h).brick(), level));
                h += 8.0 * size;
            }
        }
        for r in [planet().molten_radius(), planet().interior_radius(), 5] {
            for d in [[1.0, 0.0, 0.0], [1.0, 1.0, 1.0], [-0.3, 0.2, -1.0]] {
                for k in -3..=3 {
                    let at = along(d, f64::from(r) + f64::from(k) * 8.0 * size);
                    coords.push(ancestor(at.brick(), level));
                }
            }
        }
        coords
    }

    /// The point the Voxel at `local` of the brick `coord` of mip `level` is sampled at, worked
    /// out here from the Voxel's own size and not by [`Samples`]: the middle of the `2^level`
    /// Voxels it stands for.
    fn middle(level: usize, coord: BrickCoord, local: [u8; 3]) -> [f64; 3] {
        let size = f64::from(1 << level);
        let origin = coord.0.map(|c| f64::from(c) * 8.0 * size);
        [0, 1, 2].map(|a| origin[a] + f64::from(local[a]) * size + (size - 1.0) / 2.0)
    }

    /// Whether the Planet has air at the middle of one of the Voxels next to the one sampled at
    /// `point` in mip `level`, on a face of it.
    fn air_beside(level: usize, point: [f64; 3]) -> bool {
        let size = f64::from(1 << level);
        (0..6).any(|face| {
            let mut next = point;
            next[face / 2] += if face % 2 == 0 { -size } else { size };
            terrain_planet().material_sized(next, size).is_none()
        })
    }

    #[test]
    fn a_coarse_brick_is_what_the_planet_is_at_the_middle_of_each_of_its_voxels_but_for_the_surface()
     {
        // The Voxels of a brick of mip `level` are 2^level wide. A Voxel that is solid with air
        // beside it can take another Material than the one at its middle; any other is exact,
        // and the exposed ones are solid at the middle all the same.
        let (mut exact, mut exposed) = (0, 0);
        for level in [1, 3, 8, 13] {
            for coord in coarse_bricks_to_check(level) {
                let brick = planet().coarse_brick(level, coord);
                for local in locals() {
                    let middle = middle(level, coord, local);
                    let at_middle = planet().material_sized(middle, f64::from(1 << level));
                    if brick.get(local) == at_middle {
                        exact += 1;
                        continue;
                    }
                    exposed += 1;
                    assert!(at_middle.is_some(), "level {level} {coord:?} {local:?}");
                    assert!(
                        brick.get(local).is_some() && air_beside(level, middle),
                        "level {level} {coord:?} {local:?}"
                    );
                }
            }
        }
        // And there are some of both: the surface changes some Voxels, and not most.
        assert!(exposed > 100 && exact > 100 * exposed, "{exact} {exposed}");
    }

    /// The Material of the topmost solid Voxel, going down a radial line from above the ground,
    /// in the bricks of mip `level`: the first Voxel that a ray down it enters. The steps are
    /// short enough not to miss a corner of a Voxel that the line only clips.
    fn top_of_the_ground(direction: [f64; 3], level: usize) -> Option<Material> {
        let size = 1 << level;
        let surface = terrain_planet().ground_height(direction);
        let mut h = surface + 3.0 * f64::from(size);
        while h > surface - 3.0 * f64::from(size) {
            let at = along(direction, terrain_planet().sea_radius() + h);
            let voxel = at.0.map(|c| c.div_euclid(size));
            let brick = BrickCoord(voxel.map(|v| v.div_euclid(8)));
            let local = voxel.map(|v| v.rem_euclid(8) as u8);
            if let Some(material) = terrain_planet().coarse_brick(level, brick).get(local) {
                return Some(material);
            }
            h -= f64::from(size) / 16.0;
        }
        None
    }

    #[test]
    fn the_top_layer_of_the_ground_is_what_a_coarse_voxel_over_it_is_at_every_level() {
        // Temperate land has eight Voxels of grassy soil over the soil, clay and rock under them,
        // and snow, sand and basalt are 12 to 20 thick. A coarse Voxel is wider than all of it
        // from level 3 or 4, and the middle of one with ground in it is deep in the strata, but
        // the top of the ground is what is seen of it. This holds up to the level at which the
        // Voxels are wider than the country that the line goes down: beyond it, the Voxel at
        // the top is another biome's (the first Meadow and the first Snowy plains of the test map, where the choice
        // weighs the moisture at 0.3 and has a snowline, #293's review, are in smaller country:
        // 5 and 6 levels; they were 9 and 9, and the Meadow's 8 before #417's Provinces moved the first Meadow
        // texel into smaller country; the Desert's was 7 until the erosion's receivers were jittered).
        let flat = |t: &Texel| t.rough < 100;
        let temperate =
            find(|t| t.biome == named("Meadow") && (120..240).contains(&t.elevation) && flat(t));
        // On lowland and not on a peak, and flat (the eroded land has no steep texel under 70
        // of 255 rough, #291): the detail roughens the ground with its height
        // (see `detail`), and a line down a steep slope enters a Voxel at its edge, which is not
        // its top.
        let low =
            |t: &Texel, name| t.biome == named(name) && (40..400).contains(&t.elevation) && flat(t);
        let snow = find(|t| low(t, "Snowy plains"));
        let desert = find(|t| low(t, "Desert dunes"));
        let savanna = find(|t| low(t, "Savanna"));
        for (direction, top, levels) in [
            (temperate, GRASSY_SOIL, 5),
            (snow, SNOW, 6),
            (desert, SAND, 6),
            (savanna, Material(21), 6),
        ] {
            for level in 1..=levels {
                assert_eq!(
                    top_of_the_ground(direction, level),
                    Some(top),
                    "{top:?} at level {level}"
                );
            }
        }
    }

    #[test]
    fn the_shortcuts_make_the_brick_that_working_out_every_voxel_does() {
        // `coarse_brick` decides a brick without its Voxels when it can. That must be the
        // brick its Voxels make, and it is not just by the Material at their middles: the
        // Voxels beside the air are the surface. Over the ground, the sea and the sky, and the
        // interior, at every level there is.
        let mut compared = 0;
        for level in 1..=15 {
            // The bricks around the ground are the ones a shortcut can get wrong: a brick that is
            // all one layer, with the air one Voxel beyond its edge.
            let around =
                bricks_over_the_ground(level, lines().into_iter().chain(spread()).collect());
            for coord in coarse_bricks_to_check(level).into_iter().chain(around) {
                let brick = terrain_planet().coarse_brick(level, coord);
                let all = terrain_planet().evaluate(&Samples::new(level, coord));
                assert_eq!(brick, all, "level {level} {coord:?}");
                compared += 1;
            }
        }
        assert!(compared > 3_000, "{compared}");
    }

    #[test]
    fn a_coarse_brick_far_from_the_ground_costs_no_voxels() {
        // The rings read every coarse brick of the regions that they move over, most of them sky
        // or deep rock, so those are decided by their distance from the centre alone.
        let spawn = planet().spawn();
        for (radius, level) in [
            (200_000.0, 1),
            (200_000.0, 5),
            (520_000.0, 3),
            (520_000.0, 9),
        ] {
            let at = ancestor(along(spawn, radius).brick(), level).0;
            let before = EVALUATED.with(|made| made.get());
            for x in -8..=8 {
                for y in -8..=8 {
                    for z in -8..=8 {
                        let coord = BrickCoord([at[0] + x, at[1] + y, at[2] + z]);
                        std::hint::black_box(planet().coarse_brick(level, coord));
                    }
                }
            }
            assert_eq!(
                EVALUATED.with(|made| made.get()),
                before,
                "{radius} {level}"
            );
        }
    }

    /// The Voxels of the brick `coord` of mip `level` that the brick `inner` of the finer mip
    /// `inner_level` covers.
    fn covered(
        level: usize,
        coord: BrickCoord,
        inner_level: usize,
        inner: BrickCoord,
    ) -> impl Iterator<Item = [u8; 3]> {
        let across = 1 << (level - inner_level);
        let width = BRICK_SIZE / across;
        locals().filter(move |local| {
            (0..3).all(|a| {
                let first = (inner.0[a] - coord.0[a] * across) * width;
                (first..first + width).contains(&i32::from(local[a]))
            })
        })
    }

    #[test]
    fn digging_the_region_shows_in_the_coarse_bricks_over_it_and_not_the_ground_generated() {
        let spawn = planet().spawn();
        // A little under the ground: a Voxel of level 3 is 40 cm across and a brick at the top of
        // the ground may be air at its middle, with the detail it has at that level.
        let ground = along(spawn, distance(spawn) - 100.0).brick();
        let mut store = region().clone();
        store.build_lod(3);
        let dug = ground.parent();
        assert!(!store.brick_at(1, dug).is_air());
        assert!(!planet().coarse_brick(1, dug).is_air());
        // The ground of the level 1 brick, dug out whole: it reads as air, and so do the Voxels
        // of the levels above it that it makes up, though the Planet has ground there.
        for child in dug.children() {
            store.insert(child, Brick::AIR);
        }
        store.refresh_lod(dug.children());
        assert!(store.brick_at(1, dug).is_air());
        for level in [2, 3] {
            let above = ancestor(dug, level - 1);
            let made = planet().coarse_brick(level, above);
            let read = store.brick_at(level, above);
            let mut ground_there = 0;
            for local in covered(level, above, 1, dug) {
                assert_eq!(read.get(local), None, "level {level} {local:?}");
                ground_there += usize::from(made.get(local).is_some());
            }
            assert!(ground_there > 0, "level {level}");
        }
    }

    #[test]
    fn a_polar_sea_surface_level_zero_brick_is_byte_identical() {
        // The coarse sea-surface rule (#392) is only for levels above 0: a level-0 polar sea
        // surface brick keeps its hash. The carved map of #418 (generator 37) moved it.
        let d = find(|t| t.biome == named("Frozen sea") && t.elevation < -120);
        let coord = along(d, planet().sea_radius()).brick();
        let brick = planet().brick(coord);
        assert_eq!(brick.content_hash(), 0xe1df_aafe_27aa_1705);
    }

    /// The Material of the topmost solid Voxel around sea level along `direction`, at `level`.
    fn top_of_the_sea(direction: [f64; 3], level: usize) -> Option<Material> {
        let size = 1i32 << level;
        let size_f = f64::from(size);
        let mut h = 3.0 * size_f;
        while h > -3.0 * size_f {
            let at = along(direction, planet().sea_radius() + h);
            let voxel = at.0.map(|c| c.div_euclid(size));
            let brick = BrickCoord(voxel.map(|v| v.div_euclid(8)));
            let local = voxel.map(|v| v.rem_euclid(8) as u8);
            if let Some(material) = planet().coarse_brick(level, brick).get(local) {
                return Some(material);
            }
            h -= size_f / 16.0;
        }
        None
    }

    #[test]
    fn a_coarse_polar_sea_surface_is_ice_at_every_level() {
        // A coarse sea-surface Voxel takes the sea's surface Material (#392): ice on a polar sea
        // and water elsewhere, not sparse ice specks where a Voxel's middle happens to land within
        // 60 cm of sea level.
        let frozen = find(|t| t.biome == named("Frozen sea") && t.elevation < -120);
        let warm = find(|t| t.biome == named("Warm shelf") && t.elevation < -120);
        for level in 1..=8 {
            assert_eq!(
                top_of_the_sea(frozen, level),
                Some(ICE),
                "frozen level {level}"
            );
            assert_eq!(
                top_of_the_sea(warm, level),
                Some(WATER),
                "warm level {level}"
            );
        }
        // The same bricks, hash for hash, at one, four and every thread.
        let mut coords = Vec::new();
        for level in 1..=8 {
            let across = 8 * (1i32 << level);
            for direction in [frozen, warm] {
                let base = along(direction, planet().sea_radius())
                    .0
                    .map(|c| c.div_euclid(across));
                for dy in -1..=1 {
                    coords.push((level, BrickCoord([base[0], base[1] + dy, base[2]])));
                }
            }
        }
        let hashes = |threads: usize| {
            machine::par_map(&coords, 4, threads, |&(level, coord)| {
                planet().coarse_brick(level, coord).content_hash()
            })
        };
        let alone = hashes(1);
        for threads in machine::thread_counts([4, machine::threads()]) {
            assert_eq!(hashes(threads), alone, "{threads} threads");
        }
    }

    #[test]
    fn a_polar_sea_is_ice_on_water_on_the_sea_floor() {
        // Where the floor is too flat to be bared: a steep one is its bedrock under the sea too,
        // as on land, and the fjords of #418 cut such walls into polar sea floors.
        let flat = |d: [f64; 3]| {
            let map = planet().map();
            let point = d.map(|c| c * planet().sea_radius());
            let (_, own) = map.fields_and_blend_sized(point, 1.0, &mut Default::default());
            own.slope
                <= Mixer::new(map.seed(), map.radius(), map.drama().look().rock)
                    .rock()
                    .0
        };
        let d = find_where(
            |t| t.biome == named("Frozen sea") && t.elevation < -120,
            flat,
        );
        let surface = planet().ground_height(d);
        let runs = column(d, surface - 6.0, 60.0);
        let found: Vec<_> = runs.iter().map(|r| r.1).collect();
        assert_eq!(found, [Some(GRAVEL), Some(WATER), Some(ICE), None]);
        // The ice is a thin sheet at sea level: the sea's top 60 cm.
        assert!((runs[2].0 + ICE_THICKNESS).abs() <= 2.0, "{runs:?}");
        assert!(runs[3].0.abs() <= 2.0, "{runs:?}");
        // Whole bricks agree, including the ones that are all ice and the ones that are water
        // below it.
        for dr in (-80..=20).step_by(4) {
            let coord = along(d, planet().sea_radius() + f64::from(dr)).brick();
            let brick = planet().brick(coord);
            for (local, voxel) in voxels_of(coord) {
                assert_eq!(brick.get(local), planet().voxel(voxel), "{coord:?}");
            }
        }
        // A sea that is not polar has no ice.
        let warm = find(|t| t.biome == named("Warm shelf") && t.elevation < -120);
        let found: Vec<_> = column(warm, -60.0, 60.0).iter().map(|r| r.1).collect();
        assert_eq!(found, [Some(WATER), None]);
    }

    #[test]
    fn tangents_are_unit_vectors_along_the_ground() {
        for up in [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [0.6, 0.0, 0.8],
            [-0.48, 0.6, -0.64],
        ] {
            let (ahead, aside) = tangents(up);
            let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
            assert!((dot(ahead, ahead) - 1.0).abs() < 1e-12);
            assert!((dot(aside, aside) - 1.0).abs() < 1e-12);
            assert!(dot(ahead, up).abs() < 1e-12 && dot(aside, up).abs() < 1e-12);
            assert!(dot(ahead, aside).abs() < 1e-12);
        }
    }

    #[test]
    fn the_planet_source_gives_the_planets_own_bricks_at_every_level() {
        let source = PlanetSource::new(planet().clone());
        // On the ground, in the sky and deep inside, at level 0 and at coarse levels.
        for radius in [
            f64::from(planet().radius()) + 30.0,
            f64::from(planet().radius()) + 400_000.0,
            1000.0,
        ] {
            let coord = along([0.3, 0.8, 0.5], radius).brick();
            assert_eq!(source.brick(0, coord), planet().brick(coord));
            for level in 1..5 {
                let coarse = BrickCoord(coord.0.map(|c| c >> level));
                assert_eq!(
                    source.brick(level, coarse),
                    planet().coarse_brick(level, coarse)
                );
            }
        }
    }

    /// [`Planet::solid_below`] and [`Planet::air_below`] answer "no" early from the height at the
    /// middle of the box, which the bounds over the whole box hold between their ends: over rivers
    /// and lakes too, at every level.
    #[test]
    fn the_height_at_a_boxs_middle_is_between_the_boxs_bounds() {
        let planet = planet();
        let map = planet.map();
        let size = map.size();
        let water: Vec<[f64; 3]> = (0..6)
            .flat_map(|f| (0..size).flat_map(move |j| (0..size).map(move |i| (f, i, j))))
            .filter(|&(f, i, j)| {
                let t = map.texel(f, i, j);
                t.lake != NO_LAKE || (t.drainage >= 112 && t.elevation >= 0)
            })
            .step_by(97)
            .map(|(f, i, j)| map.texel_direction(f, i, j))
            .collect();
        assert!(water.len() > 50);
        let mut watered = 0;
        for &direction in &water {
            let radius = planet.sea_radius() + planet.ground_height(direction);
            for level in 0..=17usize {
                let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let low = direction.map(|c| (c * radius / width).floor() * width);
                let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                    std::array::from_fn(|a| low[a] + if i >> a & 1 == 0 { 0.0 } else { width })
                });
                let near = Near::build(&planet.map, &corners, 1.0);
                watered += usize::from(near.is_some());
                let bounds = planet.ground_range_water(&corners, 1.0, near.as_ref());
                let height = planet.height_in(low, low.map(|l| l + width));
                let highest = bounds.high.max(bounds.water);
                assert!(
                    bounds.low <= height + ROUNDING && height <= highest + ROUNDING,
                    "level {level} at {direction:?}: {height} out of {} to {highest}",
                    bounds.low
                );
            }
        }
        assert!(watered > 500, "{watered}");
    }

    /// Directions where the beds step the ground: the middle of each Province that steps it, a
    /// point halfway to its nearest neighbour (the border), and a river, a lake and a coast.
    fn stepped_places() -> Vec<[f64; 3]> {
        let map = planet().map();
        let sites = map.provinces().sites();
        let unit = |d: [f64; 3]| d.map(|c| c / distance(d));
        let mut places = Vec::new();
        for site in sites {
            if crate::provinces::table().get(site.kind).step == 0.0 {
                continue;
            }
            places.push(site.direction);
            let away = |d: [f64; 3]| distance(std::array::from_fn(|a| d[a] - site.direction[a]));
            let next = sites
                .iter()
                .filter(|other| other.direction != site.direction)
                .map(|other| other.direction)
                .min_by(|&a, &b| away(a).total_cmp(&away(b)))
                .expect("two Provinces");
            places.push(unit(std::array::from_fn(|a| site.direction[a] + next[a])));
        }
        let first = |pick: &dyn Fn(&Texel) -> bool| {
            (0..6)
                .flat_map(|f| {
                    (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j)))
                })
                .filter(|&(f, i, j)| pick(&map.texel(f, i, j)))
                .map(|(f, i, j)| map.texel_direction(f, i, j))
                .step_by(211)
                .take(4)
                .collect::<Vec<_>>()
        };
        places.extend(first(&|t| t.drainage >= 112 && t.elevation > 0));
        places.extend(first(&|t| t.lake != NO_LAKE));
        places.extend(first(&|t| (1..20).contains(&t.elevation)));
        places
    }

    #[test]
    fn the_bounds_on_the_ground_hold_where_the_beds_step_it_at_every_level() {
        let planet = terrain_planet();
        let (mut stepped, mut points) = (0, 0);
        let places = stepped_places();
        for &direction in &places {
            let radius = planet.sea_radius() + planet.ground_height(direction);
            let point = direction.map(|c| c * radius);
            for level in 0..=13usize {
                let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let coord = BrickCoord(point.map(|c| (c / width).floor() as i32));
                let samples = Samples::new(level, coord);
                let corners: [[f64; 3]; 8] =
                    std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
                let (low, high) = planet.ground_range(&corners, samples.size);
                let (loose_low, loose_high) = planet.ground_range_loose(&corners, samples.size);
                let mut cache = detail::Cache::for_brick(samples.size);
                for k in (0..512).step_by(5) {
                    let at = samples.at([k & 7, k >> 3 & 7, k >> 6 & 7].map(|v| v as u8));
                    if distance(at) < 1.0 {
                        continue;
                    }
                    let fields = planet
                        .map
                        .fields_at_sized(at, samples.size, &mut cache.warp);
                    let offset = planet
                        .relief_at(at, distance(at), fields, samples.size, &mut cache)
                        .offset;
                    let h = fields.elevation + offset;
                    assert!(
                        low <= h && h <= high,
                        "level {level} at {direction:?}: {h} not in {low}..{high}"
                    );
                    assert!(loose_low <= h && h <= loose_high);
                    // What a Plant's own window adds to the detail holds the step too.
                    if level == 0 {
                        let up = at.map(|c| c / distance(at));
                        let detail = planet.detail.height(
                            &planet.map,
                            at,
                            distance(at),
                            fields,
                            1.0,
                            &mut cache,
                        );
                        let shift = planet.strata.shift(
                            &planet.map,
                            up,
                            fields.rough,
                            fields.elevation + detail,
                            1.0,
                            &mut cache.strata,
                        );
                        let steps =
                            planet
                                .strata
                                .at(&planet.map, up, fields.rough, 1.0, &mut cache.strata);
                        let moved = steps.map_or(0.0, |s| s.shift(fields.elevation + detail));
                        assert!((shift - moved).abs() < 1e-9);
                        assert!(shift.abs() <= planet.strata.most());
                        stepped += usize::from(shift.abs() > 1.0);
                        points += 1;
                    }
                }
            }
        }
        // The places are not all flat sea or steep: the step moves a good share of them.
        assert!(stepped * 20 > points, "{stepped} of {points} stepped");
    }

    #[test]
    fn solid_below_is_never_claimed_for_a_brick_with_air_under_it_and_holds_a_little_under_the_ground()
     {
        let spawn = planet().spawn();
        let ground = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        let mut proven = 0;
        for direction in [spawn, [0.3, 0.8, 0.5], [-1.0, 0.2, -0.4], [0.1, -0.9, 0.2]] {
            for level in 0..5 {
                // From deep in the strata up to the sky, a brick at a time along the radial.
                let step = 4.0 * f64::from(BRICK_SIZE << level);
                let mut radius = ground - 12_000.0;
                while radius < ground + 6000.0 {
                    let coord = BrickCoord(along(direction, radius).brick().0.map(|c| c >> level));
                    if planet().solid_below(level, coord) {
                        proven += 1;
                        // Every Voxel of level 0 under it, or a lattice of them for the big ones.
                        let stride = 1 << level.saturating_sub(1);
                        let first = coord.0.map(|c| c * (BRICK_SIZE << level));
                        for z in (0..BRICK_SIZE << level).step_by(stride as usize) {
                            for y in (0..BRICK_SIZE << level).step_by(stride as usize) {
                                for x in (0..BRICK_SIZE << level).step_by(stride as usize) {
                                    let at = VoxelCoord([first[0] + x, first[1] + y, first[2] + z]);
                                    assert!(
                                        planet().voxel(at).is_some(),
                                        "level {level} {coord:?} has air at {at:?}"
                                    );
                                }
                            }
                        }
                    }
                    radius += step;
                }
            }
        }
        assert!(proven > 100, "{proven}");
        // A brick well under the ground is proven, one that has the ground in it is not. (Not at
        // the spawn, which is the middle of a texel of the map, where the bounds are the widest.)
        let direction = [0.3, 0.8, 0.5];
        let radius = planet().sea_radius() + planet().ground_height(direction);
        let at = |dr: f64, level: usize| {
            BrickCoord(along(direction, radius + dr).brick().0.map(|c| c >> level))
        };
        assert!(planet().solid_below(0, at(-800.0, 0)));
        assert!(planet().solid_below(3, at(-1600.0, 3)));
        assert!(!planet().solid_below(0, at(0.0, 0)));
        assert!(!planet().solid_below(3, at(0.0, 3)));
        // Above the ground and the sea (over open sea, the water is solid up to its surface).
        let sky = 200.0 + (planet().sea_radius() - radius).max(0.0);
        assert!(!planet().solid_below(0, at(sky, 0)));
    }

    #[test]
    fn solid_below_holds_for_the_water_of_the_sea_and_is_never_claimed_with_air_in_it() {
        // Over deep sea (the elevation is in units of 10 cm), a brick at a time from the sea
        // floor to above the surface.
        let direction = find(|t| t.elevation < -1200);
        let floor = planet()
            .map()
            .elevation_at(along(direction, planet().sea_radius()).0.map(f64::from));
        let brick_at = |radius: f64, level: usize| {
            BrickCoord(along(direction, radius).brick().0.map(|c| c >> level))
        };
        let (mut proven, mut water) = (0, 0);
        for level in 0..5 {
            let step = 3.0 * f64::from(BRICK_SIZE << level);
            let mut radius = planet().sea_radius() + floor - 40.0;
            while radius < planet().sea_radius() + 60.0 {
                let coord = brick_at(radius, level);
                if planet().solid_below(level, coord) {
                    proven += 1;
                    // Every Voxel of level 0 under it, or a lattice of them for the big ones.
                    let stride = 1 << level.saturating_sub(1);
                    let first = coord.0.map(|c| c * (BRICK_SIZE << level));
                    for z in (0..BRICK_SIZE << level).step_by(stride as usize) {
                        for y in (0..BRICK_SIZE << level).step_by(stride as usize) {
                            for x in (0..BRICK_SIZE << level).step_by(stride as usize) {
                                let at = VoxelCoord([first[0] + x, first[1] + y, first[2] + z]);
                                let voxel = planet().voxel(at);
                                assert!(
                                    voxel.is_some(),
                                    "level {level} {coord:?} has air at {at:?}"
                                );
                                water += usize::from(voxel == Some(WATER));
                            }
                        }
                    }
                }
                radius += step;
            }
        }
        assert!(
            proven > 20 && water > 0,
            "{proven} proven, {water} water Voxels"
        );
        // A brick in the middle of the water is proven, and the one across the surface is not.
        assert!(planet().solid_below(2, brick_at(planet().sea_radius() - 300.0, 2)));
        assert!(!planet().solid_below(2, brick_at(planet().sea_radius(), 2)));
        assert!(!planet().solid_below(0, brick_at(planet().sea_radius() + 20.0, 0)));
    }

    /// Panics if a Voxel of level 0 under the brick at `coord` of `level` is not air: every one
    /// of them for the bricks up to level 2, and every second one on each axis at level 3 (a
    /// quarter of a million Voxels under each).
    fn assert_air_under(level: usize, coord: BrickCoord) {
        let stride = 1usize << level.saturating_sub(2);
        let first = coord.0.map(|c| c * (BRICK_SIZE << level));
        for z in (0..BRICK_SIZE << level).step_by(stride) {
            for y in (0..BRICK_SIZE << level).step_by(stride) {
                for x in (0..BRICK_SIZE << level).step_by(stride) {
                    let at = VoxelCoord([first[0] + x, first[1] + y, first[2] + z]);
                    assert_eq!(
                        planet().voxel(at),
                        None,
                        "level {level} {coord:?} is air below, but {at:?} is not air"
                    );
                }
            }
        }
    }

    #[test]
    fn air_below_is_never_claimed_for_a_brick_with_ground_or_sea_under_it() {
        // Over the ground, the sea and the peaks, a brick at a time along the radial from a little
        // under the ground, or the sea, to well over it: wherever the Planet says that a brick is
        // air all the way down, every Voxel of level 0 under it is air.
        let mut proven = 0;
        for direction in lines() {
            let surface = planet().ground_height(direction).max(0.0);
            for level in 0..=3 {
                let size = f64::from(BRICK_SIZE << level);
                let mut height = surface - 3.0 * size;
                while height < surface + 12.0 * size {
                    let coord = ancestor(
                        along(direction, planet().sea_radius() + height).brick(),
                        level,
                    );
                    if planet().air_below(level, coord) {
                        proven += 1;
                        assert_air_under(level, coord);
                    }
                    height += size;
                }
            }
        }
        assert!(proven > 100, "{proven}");
    }

    /// [`air_below_is_never_claimed_for_a_brick_with_ground_or_sea_under_it`] near the lakes and
    /// rivers, where the lines almost never go: every brick `bricks_near_water` gives at levels 0
    /// to 3 that `air_below` proves air is air all the way down (#382 review). About 95 s on this
    /// box in release, under two minutes; the sampled sibling below is a quicker guard.
    #[test]
    fn air_below_is_never_claimed_for_a_brick_near_water() {
        let mut proven = 0;
        for level in 0..=3 {
            for coord in river_tests::bricks_near_water(level, 4000, 2000 + level as i32) {
                if planet().air_below(level, coord) {
                    proven += 1;
                    assert_air_under(level, coord);
                }
            }
        }
        assert!(proven > 100, "{proven}");
    }

    /// The sampled sibling of [`air_below_is_never_claimed_for_a_brick_near_water`]: a few bricks
    /// near water at every level 0 to 3, a quick guard. 160 bricks of each level: the blades of
    /// grass (#434) keep the bricks just over grassy ground from being proven air, and 120 left
    /// too few proven ones.
    #[test]
    fn air_below_is_never_claimed_for_a_sampled_brick_near_water() {
        let mut proven = 0;
        for level in 0..=3 {
            for coord in river_tests::bricks_near_water(level, 160, 2200 + level as i32) {
                if planet().air_below(level, coord) {
                    proven += 1;
                    assert_air_under(level, coord);
                }
            }
        }
        assert!(proven > 20, "{proven}");
    }

    /// The reach that [`Planet::air_below`] takes for the Formations (#562), without the answer
    /// that it has from the bounds for a box above the whole reach.
    fn reach_of_shapes(planet: &Planet, level: usize, low: [f64; 3], high: [f64; 3]) -> f64 {
        let allowed = planet.formation_reach(low, high);
        let size = f64::from(1u32 << level);
        if level <= SHAPES_ASKED_TO && !planet.formations.comes_to(&planet.map, low, high, size) {
            0.0
        } else {
            allowed
        }
    }

    /// [`Planet::air_below`] as it was worked out with the reach of the crystals and of the Plants
    /// first, then the ground: the one answer that the faster order must give.
    fn air_below_by_the_reach_first(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
        air_below_with_the_reach(planet, level, coord, reach_of_shapes)
    }

    /// [`air_below_by_the_reach_first`] with the Formations' reach over the box from `formations`.
    fn air_below_with_the_reach(
        planet: &Planet,
        level: usize,
        coord: BrickCoord,
        formations: fn(&Planet, usize, [f64; 3], [f64; 3]) -> f64,
    ) -> bool {
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, _) = radii_of_box(low, high);
        if near >= f64::from(planet.shape.max) {
            return true;
        }
        if near < planet.shape.sea {
            return false;
        }
        let reach = planet
            .crystal_reach(level, low, high)
            .max(formations(planet, level, low, high))
            .max(planet.tree_reach_of_every_tree(level, low, high))
            // The giants (#528), at their last level for a coarser brick.
            .max(planet.plant_reach(
                trees::Layer::Giants,
                level.min(planet.plant_levels),
                low,
                high,
            ));
        let bounds = |reach: f64| {
            let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                std::array::from_fn(|a| {
                    if i >> a & 1 == 0 {
                        low[a] - reach
                    } else {
                        high[a] + reach
                    }
                })
            });
            let river = Near::build(&planet.map, &corners, 1.0);
            planet.ground_range_water(&corners, 1.0, river.as_ref())
        };
        let all = bounds(reach);
        let highest = all.high.max(all.water);
        // The blades of grass (#434) stand over ground only.
        near >= planet.shape.sea + highest + reach + SLACK
            && (!planet.blades_on()
                || near >= planet.shape.sea + bounds(BLADE_REACH).high + BLADE_REACH + SLACK)
    }

    #[test]
    fn air_below_is_the_same_whichever_of_the_reach_and_the_ground_is_asked_first() {
        let (mut proven, mut not, mut in_band) = (0, 0, 0);
        for direction in lines() {
            let surface = planet().ground_height(direction).max(0.0);
            for level in 0..=9 {
                let size = f64::from(BRICK_SIZE << level);
                let mut height = surface - 2.0 * size;
                let top = surface + (60.0 + 3.0 * size).min(4000.0);
                while height < top {
                    let coord = ancestor(
                        along(direction, planet().sea_radius() + height).brick(),
                        level,
                    );
                    let now = planet().air_below(level, coord);
                    assert_eq!(
                        now,
                        air_below_by_the_reach_first(planet(), level, coord),
                        "level {level} {coord:?}"
                    );
                    if now {
                        proven += 1;
                    } else {
                        not += 1;
                    }
                    if height > surface && height < surface + 60.0 {
                        in_band += 1;
                    }
                    height += (size / 2.0).max(4.0);
                }
            }
        }
        assert!(
            proven > 100 && not > 100 && in_band > 100,
            "{proven} {not} {in_band}"
        );
    }

    /// [`Planet::solid_below`] by the bounds over the whole box alone, with no answer from the
    /// height at its middle (#544).
    fn solid_below_by_the_bounds(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
        if planet.shape.inside_interior(level, coord) {
            return true;
        }
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, far) = radii_of_box(low, high);
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] })
        });
        let sea = planet.shape.sea;
        let (lowest, highest) = planet.ground_range(&corners, 1.0);
        if far < sea && sea + highest - near + SLACK <= 0.0 {
            return true;
        }
        let mut shallowest = sea + lowest - far - SLACK;
        if shallowest <= 0.0
            && level == 0
            && let Some(least) = planet.least_plain_ground(coord)
        {
            shallowest = sea + least - far - SLACK;
        }
        shallowest > 0.0
            && !planet.formations.may_carve_box(
                &planet.map,
                (low, high),
                1.0,
                (shallowest, highest, f64::from(SEA_LEVEL)),
            )
    }

    /// [`Planet::air_below`] by the bounds over a box for each reach, with no answer from the
    /// height at the brick's middle and none from a longer reach for a shorter one (#544).
    fn air_below_by_the_bounds(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, _) = radii_of_box(low, high);
        if near >= f64::from(planet.shape.max) {
            return true;
        }
        if near < planet.shape.sea {
            return false;
        }
        let above = |reach: f64, over_water: f64| {
            let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                std::array::from_fn(|a| {
                    if i >> a & 1 == 0 {
                        low[a] - reach
                    } else {
                        high[a] + reach
                    }
                })
            });
            planet.clears_ground_and_water(&corners, near, reach, over_water)
        };
        let crystals = planet
            .crystal_reach(level, low, high)
            .max(reach_of_shapes(planet, level, low, high));
        if !above(crystals, crystals) {
            return false;
        }
        if !planet.plants {
            return true;
        }
        let tallest = crystals.max(GIANT_UP_REACH);
        let giant_level = level.min(planet.plant_levels);
        if !above(tallest, tallest)
            && planet.plant_reach(trees::Layer::Giants, giant_level, low, high) != 0.0
        {
            return false;
        }
        let longest = crystals.max(PLANT_UP_REACH);
        if !above(longest, longest)
            && planet.tree_reach(level.min(planet.plant_levels), low, high) != 0.0
        {
            return false;
        }
        if planet.blades_on() && !above(BLADE_REACH, 0.0) {
            return false;
        }
        let cover = crystals.max(COVER_UP_REACH);
        let storey = crystals.max(MIDDLE_UP_REACH);
        if !(above(cover, cover) && above(storey, storey))
            && planet.plant_reach(trees::Layer::Middle, level.min(MIDDLE_MAX_LEVEL), low, high)
                != 0.0
        {
            return false;
        }
        above(cover, cover)
            || planet.plant_reach(
                trees::Layer::Undergrowth,
                level.min(planet.cover_levels()),
                low,
                high,
            ) == 0.0
    }

    /// The answers from one height and from the longest reach are the ones of every bound, brick
    /// by brick: in every Biome and by the water, from under the ground to over the crowns, at
    /// every level a loader asks.
    #[test]
    fn the_proofs_from_one_height_are_the_ones_from_the_boxs_bounds() {
        let planet = planet();
        let map = planet.map();
        let size = map.size();
        let mut places = lines().to_vec();
        let mut of_biome = std::collections::BTreeMap::new();
        let mut water = 0;
        for (f, j, i) in
            (0..6).flat_map(|f| (0..size).flat_map(move |j| (0..size).map(move |i| (f, j, i))))
        {
            let texel = map.texel(f, i, j);
            let found = of_biome.entry(format!("{:?}", texel.biome)).or_insert(0);
            let wet = texel.lake != NO_LAKE || (texel.drainage >= 112 && texel.elevation >= 0);
            water += usize::from(wet);
            if *found < 3 || (wet && water % 97 == 0) {
                *found += 1;
                places.push(map.texel_direction(f, i, j));
            }
        }
        assert!(of_biome.len() > 5, "{of_biome:?}");
        // [solid, not solid, air, not air]
        let mut counts = [0; 4];
        for &direction in &places {
            let surface = planet.ground_height(direction).max(0.0);
            for level in 0..=9 {
                let width = f64::from(BRICK_SIZE << level);
                let near_it = (-6..=8).map(|step| f64::from(step) * width / 2.0);
                let crowns = [3.0, 12.0, 25.0, 38.0, 45.0, 70.0, 400.0].map(|m| m * trees::M);
                for over in near_it.chain(crowns) {
                    let coord = ancestor(
                        along(direction, planet.sea_radius() + surface + over).brick(),
                        level,
                    );
                    // The bounds' own answer: the fill's ground may tell more at level 0, never less.
                    let solid = planet.solid_below_with(level, coord, true);
                    assert_eq!(
                        solid,
                        solid_below_by_the_bounds(planet, level, coord),
                        "solid, level {level} {coord:?}"
                    );
                    assert!(
                        !solid || planet.solid_below(level, coord),
                        "told less, level {level} {coord:?}"
                    );
                    let air = planet.air_below(level, coord);
                    assert_eq!(
                        air,
                        air_below_by_the_bounds(planet, level, coord),
                        "air, level {level} {coord:?}"
                    );
                    counts[usize::from(!solid)] += 1;
                    counts[2 + usize::from(!air)] += 1;
                }
            }
        }
        assert!(counts.iter().all(|&n| n > 1000), "{counts:?}");
    }

    /// The wide boxes that are answered from the ground alone get the answer that looking for
    /// their rivers and lakes gives.
    #[test]
    fn a_wide_box_the_ground_reaches_into_is_answered_without_its_rivers() {
        let (mut short, mut clear, mut not) = (0, 0, 0);
        for seed in [SEED, 1, 7] {
            let planet = Planet::new(WorldMap::with_radius(seed, SIZE, TEST_RADIUS));
            for direction in lines() {
                let surface = planet.ground_height(direction).max(0.0);
                for level in 10..=14 {
                    let size = f64::from(BRICK_SIZE << level);
                    for step in -8..=16 {
                        let height = surface + f64::from(step) * size / 4.0;
                        let coord = ancestor(
                            along(direction, planet.sea_radius() + height).brick(),
                            level,
                        );
                        let low = coord.0.map(|c| f64::from(c) * size);
                        let high = low.map(|l| l + size);
                        let (near, _) = radii_of_box(low, high);
                        if near < planet.shape.sea || near >= f64::from(planet.shape.max) {
                            continue;
                        }
                        for reach in [0.0, PLANT_UP_REACH] {
                            let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                                std::array::from_fn(|a| {
                                    if i >> a & 1 == 0 {
                                        low[a] - reach
                                    } else {
                                        high[a] + reach
                                    }
                                })
                            });
                            let plain =
                                planet.clears_ground_and_water(&corners, near, reach, reach);
                            let ground = planet.ground_range_water(&corners, 1.0, None).high;
                            if rivers::too_wide_to_cut(&corners, f64::from(planet.map.radius()))
                                && near < planet.shape.sea + ground + reach + SLACK - 1.0
                            {
                                short += 1;
                                assert!(!plain, "seed {seed} level {level} {coord:?} {reach}");
                            }
                            if plain {
                                clear += 1;
                            } else {
                                not += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            short > 100 && clear > 100 && not > short,
            "{short} {clear} {not}"
        );
    }

    #[test]
    fn air_below_holds_high_in_the_sky_and_not_in_or_under_the_ground_or_the_sea() {
        let sea = find(|t| t.elevation < -160);
        let land = find(|t| (40..120).contains(&t.elevation));
        for level in [0, 1, 4, 8, 12] {
            let at = |d: [f64; 3], height: f64| {
                ancestor(along(d, planet().sea_radius() + height).brick(), level)
            };
            for d in [sea, land, [1.0, 0.0, 0.0], [0.3, -0.5, 0.8]] {
                // Over the highest peak, by more than the brick is wide.
                let height = f64::from(PEAK)
                    + planet().formations().largest_reach()
                    + 5_000.0
                    + 2.0 * f64::from(BRICK_SIZE << level);
                assert!(planet().air_below(level, at(d, height)), "{d:?} {level}");
                assert!(!planet().air_below(level, at(d, -200.0)), "{d:?} {level}");
            }
            // Under the sea, which is solid, and on the sea floor.
            assert!(!planet().air_below(level, at(sea, -100.0)), "{level}");
            assert!(!planet().air_below(level, at(sea, -900.0)), "{level}");
            // In the ground.
            let ground = planet().ground_height(land);
            assert!(
                !planet().air_below(level, at(land, ground - 10.0)),
                "{level}"
            );
        }
        // The centre of the Planet and the coarsest bricks over it are not air.
        assert!(!planet().air_below(0, BrickCoord([0, 0, 0])));
        assert!(!planet().air_below(12, BrickCoord([0, 0, 0])));
    }

    #[test]
    fn air_below_is_never_claimed_for_a_brick_at_the_mouth_of_a_cave() {
        // A cave only carves ground, so the air in it is not a reason to prove a brick air, and a
        // brick over a mouth is air below only where it is clear of the ground.
        // Around the Spawn: the caves are made as they are asked for, a few milliseconds a cube.
        let spawn = planet().spawn();
        let mouths =
            planet().cave_mouths(spawn.map(|c| c - 100_000.0), spawn.map(|c| c + 100_000.0));
        assert!(mouths.len() > 20, "{} mouths", mouths.len());
        let mut proven = 0;
        for mouth in mouths.into_iter().take(25) {
            // At the mouth and over it: the bounds on the ground have the detail's reach in them
            // (20 m), so a brick is clear of the ground only that far above it.
            for rise in [0.0, 1000.0] {
                let height = distance(mouth) + rise;
                let at = along(mouth, height).brick();
                for level in 0..=2 {
                    let centre = ancestor(at, level);
                    for (dx, dy, dz) in (0..27).map(|i| (i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1)) {
                        let [x, y, z] = centre.0;
                        let coord = BrickCoord([x + dx, y + dy, z + dz]);
                        if planet().air_below(level, coord) {
                            proven += 1;
                            assert_air_under(level, coord);
                        }
                    }
                }
            }
        }
        assert!(proven > 50, "{proven}");
    }

    #[test]
    fn the_planet_source_and_the_store_say_what_the_planet_does_about_air_below() {
        let spawn = planet().spawn();
        let crust = planet().crust_around(spawn, SPAWN_REACH, 3);
        let radius = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        for (dr, level) in [(4000.0, 0), (4000.0, 2), (-500.0, 0), (20.0, 1)] {
            let coord = ancestor(along(spawn, radius + dr).brick(), level);
            assert_eq!(
                crust.may_have_ground_below(level, coord),
                !planet().air_below(level, coord),
                "{dr} {level}"
            );
        }
        assert!(
            !crust.may_have_ground_below(0, ancestor(along(spawn, radius + 4000.0).brick(), 0))
        );
        // Without a source, a brick that is not held has nothing under it.
        assert!(!BrickStore::new().may_have_ground_below(1, BrickCoord([0; 3])));
    }

    #[test]
    fn the_crust_around_the_spawn_is_the_region_with_the_planet_for_a_source() {
        let spawn = planet().spawn();
        let crust = planet().crust_around(spawn, SPAWN_REACH, 3);
        assert_eq!(crust.content_hash(), region().content_hash());
        // Under the ring and beside it, a brick reads as the Planet's own.
        let radius = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        for dr in [-3000.0, -700.0, 20.0, 500.0] {
            let coord = along(spawn, radius + dr).brick();
            assert_eq!(*crust.brick_at(0, coord), planet().brick(coord), "{dr}");
        }
        let far = along([0.3, 0.8, 0.5], radius).brick();
        assert_eq!(*crust.brick_at(0, far), planet().brick(far));
        assert!(crust.source_solid_below(0, along(spawn, radius - 600.0).brick()));
    }

    #[test]
    fn the_crust_coords_are_the_bricks_the_ring_asks_for_and_the_ring_keeps_those_that_are_not_air()
    {
        let spawn = planet().spawn();
        let coords = planet().crust_coords(spawn, SPAWN_REACH);
        // No brick twice, in the order of the pieces (a column at a time, `z` fastest).
        assert!(coords.windows(2).all(|w| w[0].0 < w[1].0), "x, y, z order");
        let kept: Vec<BrickCoord> = coords
            .iter()
            .copied()
            .filter(|&c| !planet().brick(c).is_air())
            .collect();
        let region = planet().region_around(spawn, SPAWN_REACH);
        // The ring holds exactly the bricks of the coordinates that are not air, and asked for
        // more than it holds (the air above the ground, and what the shortcuts said is air).
        assert_eq!(region.len(), kept.len());
        assert!(coords.len() > kept.len());
        for &coord in kept.iter().step_by(37) {
            assert_eq!(*region.brick_at(0, coord), planet().brick(coord));
        }
        // Another ring is another set.
        let elsewhere = planet().crust_coords(spawn.map(|c| -c), SPAWN_REACH);
        assert_ne!(coords, elsewhere);
        assert!(!elsewhere.is_empty());
    }

    #[test]
    fn the_guard_is_every_brick_of_its_levels_that_is_not_air_and_not_the_interior() {
        let guard = planet().guard(11..=12);
        assert!(guard.windows(2).all(|w| w[0].0 >= w[1].0), "coarsest first");
        let found: std::collections::BTreeMap<_, _> = guard
            .into_iter()
            .map(|(level, coord, brick, solid)| {
                assert_eq!(solid, planet().solid_below(level, coord));
                ((level, coord), brick)
            })
            .collect();
        for level in 11..=12 {
            let reach = planet().max_radius() / (BRICK_SIZE << level) + 2;
            let mut expected = 0;
            for x in -reach..=reach {
                for y in -reach..=reach {
                    for z in -reach..=reach {
                        let coord = BrickCoord([x, y, z]);
                        let brick = planet().coarse_brick(level, coord);
                        let wanted =
                            !brick.is_air() && !planet().shape.inside_interior(level, coord);
                        assert_eq!(
                            found.contains_key(&(level, coord)),
                            wanted,
                            "{level} {coord:?}"
                        );
                        if let Some(held) = found.get(&(level, coord)) {
                            assert_eq!(*held, brick);
                            expected += 1;
                        }
                    }
                }
            }
            assert!(expected > 100, "level {level} has {expected}");
        }
    }

    #[test]
    fn the_guard_made_a_cell_at_a_time_is_the_guard_made_whole() {
        let top = 14;
        let whole: std::collections::BTreeMap<_, _> = planet()
            .guard(12..=top)
            .into_iter()
            .map(|(level, coord, brick, solid)| ((level, coord), (brick, solid)))
            .collect();
        let cells = planet().guard_cells(top);
        assert!(cells.windows(2).all(|w| w[0] < w[1]), "in coordinate order");
        let mut by_cell = std::collections::BTreeMap::new();
        let mut with_bricks = 0;
        for &cell in &cells {
            let made = planet().guard_cell(12..=top, top, cell);
            with_bricks += usize::from(!made.is_empty());
            for (level, coord, brick, solid) in made {
                // The brick is under the cell it was made for, and in no other.
                let up = top - level;
                assert_eq!(BrickCoord(coord.0.map(|c| c >> up)), cell);
                assert!(by_cell.insert((level, coord), (brick, solid)).is_none());
            }
        }
        assert_eq!(by_cell, whole, "the cells' bricks are the Guard's");
        assert!(with_bricks > 1 && with_bricks <= cells.len());
        // Sharing the cells among the cores is the same, in the order of the cells.
        let shared = planet().guard_in(12..=top, top, &cells);
        let alone: Vec<_> = cells
            .iter()
            .flat_map(|&cell| planet().guard_cell(12..=top, top, cell))
            .collect();
        assert_eq!(shared, alone);
        // And the same on one, four and three times all the threads.
        for threads in [1, 4, 3 * machine::threads()] {
            assert_eq!(
                planet().guard_in_on(threads, 12..=top, top, &cells),
                alone,
                "{threads} threads"
            );
        }
        // A cell that is the ball's: every brick of the top level that the ball touches is one,
        // and the others are not.
        let size = f64::from(BRICK_SIZE << top);
        let reach = (f64::from(planet().max_radius()) / size).floor() as i32 + 3;
        for x in -reach..=reach {
            for y in -reach..=reach {
                for z in -reach..=reach {
                    let low = [x, y, z].map(|c| f64::from(c) * size);
                    let near = radii_of_box(low, low.map(|l| l + size)).0;
                    assert_eq!(
                        cells.contains(&BrickCoord([x, y, z])),
                        near < f64::from(planet().max_radius())
                    );
                }
            }
        }
    }

    /// Every Voxel of the brick at `coord` is what [`Planet::voxel`] says: the fast paths of
    /// [`Planet::brick`] (the bounds on the ground under a brick, and the interpolation cell the
    /// elevation is read from) give no other answer than working out each Voxel.
    fn assert_brick_is_its_voxels(planet: &Planet, coord: BrickCoord) {
        let brick = planet.brick(coord);
        let origin = coord.origin().0;
        for i in 0..512i32 {
            let local = [i % 8, i / 8 % 8, i / 64];
            let voxel = VoxelCoord(std::array::from_fn(|a| origin[a] + local[a]));
            assert_eq!(
                brick.get(local.map(|c| c as u8)),
                planet.voxel(voxel),
                "{coord:?} at {local:?}"
            );
        }
    }

    #[test]
    fn bricks_over_the_ground_of_every_biome_and_across_its_strata_and_cells_are_their_voxels() {
        let map = planet().map();
        let mut places = vec![
            find(|t| t.biome == named("Meadow")),
            find(|t| t.biome == named("Desert dunes")),
            find(|t| t.biome == named("Snowy plains")),
            find(|t| t.biome == named("Arid peaks")),
            find(|t| t.is_ocean()),
            find(|t| t.biome == named("Frozen sea")),
        ];
        // On texel centres, where the cells of the elevation's interpolation meet (so that a
        // brick there is across the edge of a cell and reads its elevation as `elevation_at`
        // does), at a face's edge and at a cube corner.
        places.extend([
            map.texel_direction(0, 200, 100),
            map.texel_direction(2, 255, 3),
            map.texel_direction(4, 0, 0),
            map.texel_direction(1, 255, 255),
        ]);
        let mut bricks = std::collections::BTreeSet::new();
        for direction in places {
            let (ahead, aside) = tangents(direction);
            let ground = planet().sea_radius() + planet().ground_height(direction);
            // From above the ground to below the strata's deepest layer (48 m), in steps that are
            // not a brick's, so that bricks lie across each boundary between layers.
            for depth in (-24..=1000).step_by(7).chain(0..=24) {
                for (s, t) in [
                    (0.0, 0.0),
                    (8.0, 0.0),
                    (0.0, -8.0),
                    (-5.0, 11.0),
                    (30.0, 30.0),
                ] {
                    let point: [f64; 3] = std::array::from_fn(|a| {
                        direction[a] * (ground - f64::from(depth)) + ahead[a] * s + aside[a] * t
                    });
                    bricks.insert(VoxelCoord(point.map(|c| c.round() as i32)).brick());
                }
            }
        }
        assert!(bricks.len() > 1500, "{} bricks", bricks.len());
        for coord in bricks {
            assert_brick_is_its_voxels(planet(), coord);
        }
    }

    /// The same for every brick of a ball of 20 bricks around the spawn (33,000 of them, about a
    /// minute in debug). Run it with `cargo t -p planet-gen -- --ignored a_ball_of_bricks`.
    #[test]
    #[ignore = "slow: every Voxel of 33,000 bricks"]
    fn a_ball_of_bricks_around_the_spawn_is_its_voxels() {
        let planet = planet();
        let spawn = planet.spawn();
        let centre = VoxelCoord(spawn.map(|c| c.floor() as i32)).brick();
        for x in -20..=20 {
            for y in -20..=20 {
                for z in -20..=20 {
                    if x * x + y * y + z * z <= 400 {
                        let coord = BrickCoord([centre.0[0] + x, centre.0[1] + y, centre.0[2] + z]);
                        assert_brick_is_its_voxels(planet, coord);
                    }
                }
            }
        }
    }

    mod air_shape_tests;
    mod bands_tests;
    mod border_tests;
    mod cave_tests;
    mod formation_tests;
    mod reach_tests;
    mod relief_tests;
    mod river_tests;
    mod standing_tests;
    mod vine_tests;

    /// The bounds on the ground over a brick (what the shortcuts of `generate` rest on) hold at
    /// every Voxel of it, and are not far from what the Voxels have: the detail's bounds are the
    /// noise's extremes over the box, from its corners, and not a Lipschitz bound at its middle,
    /// which was ten Voxels loose each way, so that most bricks near the ground had to be worked
    /// out Voxel by Voxel.
    #[test]
    fn the_bounds_on_the_ground_over_a_brick_hold_and_are_tight() {
        let spawn = planet().spawn();
        let up = spawn.map(|c| c / distance(spawn));
        let axis = (0..3)
            .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
            .unwrap();
        let sign = if up[axis] < 0.0 { -1 } else { 1 };
        let centre = spawn.map(|c| (c / 8.0).floor() as i32);
        let (mut bricks, mut loose) = (0, 0.0);
        for dx in -12..12 {
            for dy in -12..12 {
                for dz in -8..8 {
                    let mut c = centre;
                    c[axis] += dz * sign;
                    c[(axis + 1) % 3] += dx;
                    c[(axis + 2) % 3] += dy;
                    let samples = Samples::new(0, BrickCoord(c));
                    let corners: [[f64; 3]; 8] =
                        std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
                    let (low, high) = planet().ground_range(&corners, 1.0);
                    let heights = (0..512).map(|k| {
                        let local = [k & 7, k >> 3 & 7, k >> 6 & 7].map(|v| v as u8);
                        planet().ground_height(samples.at(local))
                    });
                    let (mut lowest, mut highest) = (f64::MAX, f64::MIN);
                    for h in heights {
                        assert!(low <= h && h <= high, "{c:?}: {h} not in {low}..{high}");
                        lowest = lowest.min(h);
                        highest = highest.max(h);
                    }
                    loose += (lowest - low) + (high - highest);
                    bricks += 1;
                }
            }
        }
        // Measured: 27.5 Voxels in all, at both ends of a brick, of its 512 Voxels' heights: the
        // tiles' margin at each end (16), a Voxel and a half more at each end for the points that
        // a brick's Voxels ask about beside it (3), and about 8.5 of the bounds' own width. The
        // margin is measured and not proved (see `tiles::MARGIN`). With it taken off, no height
        // of 3969 bricks at each of levels 0 to 13, on three seeds, left the bounds (#562).
        let mean = loose / f64::from(bricks);
        assert!(
            mean < 12.0 + 2.0 * tiles::MARGIN,
            "{mean} Voxels loose in all"
        );
    }

    /// `Planet::adds_at` through a brick's box finds what each point finds alone, in that box
    /// and out of it, so the ground is the same: where added kinds are allowed and where none are.
    #[test]
    fn a_point_asked_through_its_bricks_box_has_the_ground_it_has_alone() {
        let planet = terrain_planet();
        let map = planet.map();
        // A shape of each added kind of the map, the Spawn and a corner of the cube.
        let mut sites = Vec::new();
        for name in ["arches", "leaning cliffs", "sea stacks"] {
            let allowed = planet.formations().allowed(name).expect("a standing kind");
            let texels = (0..6).flat_map(|f| {
                (0..SIZE).flat_map(move |j| (0..SIZE).map(move |i| map.texel_direction(f, i, j)))
            });
            // Up the field of a shape near one of them, to a point that it covers, so that the
            // test has sites with shapes and not only ground that allows them.
            let shape_at = texels
                .filter(|&up| allowed.near(map, &[up], 0.0))
                .find_map(|up| {
                    let radius = planet.sea_radius() + planet.ground_height(up);
                    let at = up.map(|c| c * radius);
                    let (low, high) = (at.map(|c| c - 4000.0), at.map(|c| c + 4000.0));
                    let shapes = planet.formations.adds_near(map, low, high, 1.0);
                    shapes.iter().find_map(|shape| {
                        let mut point = at;
                        for _ in 0..64 {
                            if shape.covers_sized(map.seed(), point, 1.0, &mut None) {
                                return Some(point);
                            }
                            let value = shape.value(point);
                            let rise: [f64; 3] = std::array::from_fn(|a| {
                                let mut beside = point;
                                beside[a] += 1.0;
                                shape.value(beside) - value
                            });
                            let length = distance(rise);
                            let step = (1.0 - value).max(4.0);
                            point = std::array::from_fn(|a| point[a] + rise[a] / length * step);
                        }
                        None
                    })
                });
            sites.push(shape_at.unwrap_or_else(|| panic!("no {name}")));
        }
        let spawn = planet.spawn();
        let corner = [1.0f64, 1.0, -1.0].map(|c| c / 3.0f64.sqrt());
        sites.push(spawn);
        sites.push(corner.map(|c| c * (planet.sea_radius() + planet.ground_height(corner))));
        let (mut bare, mut near, mut with_shapes) = (0, 0, 0);
        for (site, at) in sites.into_iter().enumerate() {
            for level in 0..=13usize {
                let edge = f64::from(8u32 << level);
                let coord = BrickCoord(at.map(|c| (c / edge).floor() as i32));
                let samples = Samples::new(level, coord);
                let size = samples.size;
                let (mut through, mut alone) = (
                    detail::Cache::for_brick(size),
                    detail::Cache::for_brick(size),
                );
                through.around = Some(samples.around());
                let detail::Around { low, high, .. } = samples.around();
                for k in 0..48 {
                    // The box's corners, points all over it, and some a little out of it.
                    let point: [f64; 3] = std::array::from_fn(|a| {
                        let t = if k < 8 {
                            f64::from(k >> a & 1)
                        } else {
                            let at = [k, level as i32, (site * 3 + a) as i32];
                            let draw = (crate::hash(SEED, at) >> 11) as f64;
                            let t = draw / 9_007_199_254_740_992.0;
                            if k < 40 { t } else { t * 1.6 - 0.3 }
                        };
                        low[a] + (high[a] - low[a]) * t
                    });
                    let each = planet
                        .formations
                        .adds_near(map, point, point, size.max(1.0));
                    let got = planet.adds_at(point, size, &mut through);
                    assert_eq!(got.len(), each.len(), "level {level} at {point:?}");
                    with_shapes += usize::from(!got.is_empty());
                    assert_eq!(
                        planet.ground_at(point, size, &mut through),
                        planet.ground_at(point, size, &mut alone),
                        "level {level} at {point:?}"
                    );
                }
                match through.around.and_then(|a| a.bare) {
                    Some(true) => bare += 1,
                    Some(false) => near += 1,
                    None => {}
                }
            }
        }
        assert!(
            bare > 20 && near > 20 && with_shapes > 0,
            "{bare} bare, {near} near, {with_shapes} points with shapes"
        );
    }

    #[test]
    fn the_coarse_plant_levels_are_made_in_two_passes_and_end_as_the_one_pass_brick() {
        use brick_store::BrickSource;
        use std::collections::BTreeMap;

        let planet = planet();
        for level in 0..=10 {
            assert_eq!(
                planet.two_pass(level),
                (PLANT_PASS_FROM..=PLANT_MAX_LEVEL).contains(&level),
                "level {level}"
            );
        }
        let low = planet.clone().with_plant_levels(PLANT_LEVELS_FLOOR);
        assert!(
            (0..=PLANT_MAX_LEVEL).all(|level| !low.two_pass(level)),
            "a low-end Planet has no two-pass level"
        );
        let no_plants = planet.clone().without_plants();
        assert!((0..=PLANT_MAX_LEVEL).all(|level| !no_plants.two_pass(level)));

        // Children of bricks at levels 8 and 9 around the spawn, where the Planet has Plants.
        let source = PlanetSource::new(planet.clone());
        let start = VoxelCoord(planet.spawn().map(|c| c.floor() as i32)).brick();
        let mut two_pass_children = 0;
        for parent_level in [PLANT_PASS_FROM + 1, PLANT_MAX_LEVEL + 1] {
            let mut parent = start;
            for _ in 0..parent_level {
                parent = parent.parent();
            }
            for dx in -1..=1 {
                for dy in -1..=1 {
                    let at = BrickCoord([parent.0[0] + dx, parent.0[1] + dy, parent.0[2]]);
                    let below = parent_level - 1;
                    assert!(source.two_pass(below));
                    let (one, _) =
                        brick_store::children_generated(&source, parent_level, at, |_| false);
                    let (ground, plants, _) =
                        brick_store::children_generated_plants(&source, parent_level, at, |_| {
                            false
                        });
                    let mut got: BTreeMap<BrickCoord, Brick> = ground
                        .iter()
                        .map(|(c, brick, _)| (*c, brick.clone()))
                        .collect();
                    for &child in &plants {
                        two_pass_children += 1;
                        let ground_brick = source.ground_brick(below, child);
                        let full = source.brick(below, child);
                        assert_eq!(source.plant_brick(below, child), full);
                        // Plants only fill air: nothing the ground has changes.
                        for z in 0..8u8 {
                            for y in 0..8u8 {
                                for x in 0..8u8 {
                                    let local = [x, y, z];
                                    if let Some(solid) = ground_brick.get(local) {
                                        assert_eq!(full.get(local), Some(solid));
                                    }
                                }
                            }
                        }
                        if full.is_air() {
                            got.remove(&child);
                        } else {
                            got.insert(child, full);
                        }
                    }
                    let one: BTreeMap<BrickCoord, Brick> =
                        one.into_iter().map(|(c, brick, _)| (c, brick)).collect();
                    assert_eq!(got, one, "parent {at:?} at level {parent_level}");
                }
            }
        }
        assert!(
            two_pass_children > 0,
            "no Plant pass was asked for around the spawn"
        );
    }
}
