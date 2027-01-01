//! Sparse 8³ brick store for the Planet (ADR 0002). CPU-only: no GPU types live here.

mod brick;
mod coord;
mod far;
mod lod;
mod memo;
pub mod mix;
mod region;
mod store;
mod water;

pub use brick::{
    BRICK_VOXELS, Brick, BrickDecodeError, BrickView, Material, SNAPSHOT_VERSION, VoxelMask,
    is_small_plant,
};
pub use coord::{BRICK_SIZE, BrickCoord, LocalCoord, VOXELS_PER_METRE, VoxelCoord};
pub use far::{FarBricks, Trunks, VARIABLE as FAR_BRICKS_VARIABLE};
pub use lod::{
    BrickSource, ChildAnswers, Interior, SEA_PLANT_SHAPE_LEVELS, children_from, children_generated,
    children_generated_plants, children_to_generate, children_water, children_with_solid,
    guard_water,
};
pub use memo::{Memoized, slots_for};
pub use region::{
    Family, FamilyAsk, MakerPoll, Region, RegionAsk, RegionDone, RegionMaker, Withdraw,
};
pub use store::{BrickStore, Budget, Candidate, LodRefresh, LodWork, StoreMemory, TableSize};
pub use water::{
    FALLS_CEILING, FALLS_FLOOR, FALLS_NEAR_M, FLOW_MAX, FLOW_STEP, FallFoot, GREAT_FALL_DROP_M,
    KELP_BLADE_MATERIAL, KELP_MATERIAL, KELP_WATER_MATERIAL, MANGROVE_ROOT_MATERIAL, MAX_FALLS,
    MIST_FALL_DROP_M, MIST_SIZE, SEA_BAND_M, SEAGRASS_MATERIAL, WATER_MATERIAL, WaterEntry,
    falls_limit, great_fall_foot, great_falls_near_m, is_sea_plant_shape, is_waterlogged, is_wet,
    nearest_fall_feet, water_hash,
};
