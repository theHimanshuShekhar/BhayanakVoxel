//! Sparse 8³ brick store for the Planet (ADR 0002). CPU-only: no GPU types live here.

mod brick;
mod coord;
mod lod;
mod memo;
mod store;
mod water;

pub use brick::{BRICK_VOXELS, Brick, BrickView, Material, VoxelMask};
pub use coord::{BRICK_SIZE, BrickCoord, LocalCoord, VOXELS_PER_METRE, VoxelCoord};
pub use lod::{
    BrickSource, ChildAnswers, Interior, children_from, children_generated,
    children_generated_plants, children_to_generate, children_water, children_with_solid,
    guard_water,
};
pub use memo::{Memoized, slots_for};
pub use store::{
    BrickStore, Budget, Candidate, LodRefresh, LodWork, StoreMemory, TRIAL_ASK_NS, TRIAL_ASKS,
    TRIAL_MADE, TRIAL_MADE_NS, TableSize,
};
pub use water::{
    FLOW_MAX, FLOW_STEP, SEA_BAND_M, SEAGRASS_MATERIAL, WATER_MATERIAL, WaterEntry, is_waterlogged,
    is_wet, water_hash,
};
