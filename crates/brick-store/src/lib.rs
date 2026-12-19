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
    BrickSource, Interior, children_from, children_generated, children_to_generate, children_water,
    children_with_solid, guard_water,
};
pub use memo::{Memoized, slots_for};
pub use store::{BrickStore, Budget, Candidate, LodRefresh, LodWork, StoreMemory, TableSize};
pub use water::{
    FALLS_CEILING, FALLS_FLOOR, FALLS_NEAR_M, FLOW_MAX, FLOW_STEP, FallFoot, MAX_FALLS, SEA_BAND_M,
    WATER_MATERIAL, WaterEntry, falls_limit, gather_fall_feet, water_hash,
};
