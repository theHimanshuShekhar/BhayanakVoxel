//! Trial #562 part 2b, not for main: what the GPU trial's CPU side and its "today" comparisons
//! read from the generator. It only reads; it changes no output.
use std::cell::RefCell;
use std::time::Instant;

use crate::world_map::{FACES, WorldMap};

/// Trial #562 part 3: where the time inside the Plants passes went, for the split probe.
pub const TT_SELECT: usize = 0;
pub const TT_RASTER: usize = 1;
pub const TT_CRYSTALS: usize = 2;
pub const TT_OTHER: usize = 3;
pub const TT_HAS_PLANTS: usize = 4;
pub const TT_TERRAIN: usize = 5;
pub const TT_FILTER: usize = 6;
pub const TT_MAY: usize = 7;
pub const TT_CURTAINS: usize = 8;
pub const TT_MANGROVES: usize = 9;
pub const TT_BLADES: usize = 10;
pub const TT_SEAGRASS: usize = 11;
pub const TT_KELP: usize = 12;
pub const TT_NEAR: usize = 13;
pub const TT_OPEN: usize = 14;
pub const TT_FORMS: usize = 15;
pub const TT_CARVERS: usize = 16;
pub const TT_FILL: usize = 17;
pub const TT_CARVE: usize = 18;
pub const TT_EXPOSE: usize = 19;
pub const TT_SLOTS: usize = 20;

thread_local! {
    static TIMES: RefCell<[u64; TT_SLOTS]> = const { RefCell::new([0; TT_SLOTS]) };
}

/// Runs `f` and adds its wall time to slot `slot` of this thread's trial timers.
pub fn timed_ns<R>(slot: usize, f: impl FnOnce() -> R) -> R {
    let started = Instant::now();
    let out = f();
    let took = started.elapsed().as_nanos() as u64;
    TIMES.with(|times| times.borrow_mut()[slot] += took);
    out
}

/// This thread's trial timers, in ns, reset to zero.
pub fn take_times() -> [u64; TT_SLOTS] {
    TIMES.with(|times| std::mem::take(&mut *times.borrow_mut()))
}

pub const FACE_AXES: [[[i8; 3]; 3]; 6] = FACES;

/// The fields `[elevation in Voxels above the sea, roughness, drainage]` of the texel that
/// `(i, j)` of `face` stands for, `i` and `j` from -1 to `size`.
pub fn texel_fields(map: &WorldMap, face: usize, i: i32, j: i32) -> [f64; 3] {
    map.fields_beyond(face, i, j)
}

/// Today's warped unit direction of `point` (Voxels), for Voxels 1 wide.
pub fn warped_today(map: &WorldMap, point: [f64; 3]) -> [f64; 3] {
    map.warped_direction(point, 1.0, &mut Default::default())
}

/// Today's `[elevation, roughness]` on the map at `direction`, with no warp.
pub fn fields_unwarped_today(map: &WorldMap, direction: [f64; 3]) -> [f64; 2] {
    let f = map.fields_at_map(direction);
    [f.elevation, f.rough]
}

/// The warp's seed, as `world_map::warp::Warp::new` makes it.
pub fn warp_seed(map: &WorldMap) -> u64 {
    map.seed() ^ 0x0b0d_e362_5eed_0001
}

/// Today's map elevation plus detail (with the ridged layer) at `point` (Voxels): the height
/// without strata steps, rivers and Glaciers.
pub fn height_today(map: &WorldMap, point: [f64; 3], cache: &mut Caches) -> f64 {
    let radius = (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt();
    let fields = map.fields_at_sized(point, 1.0, &mut cache.0.warp);
    fields.elevation
        + cache
            .1
            .get_or_insert_with(|| crate::detail::Detail::new(map.seed(), map.radius()))
            .height(map, point, radius, fields, 1.0, &mut cache.0)
}

#[derive(Default)]
pub struct Caches(crate::detail::Cache, Option<crate::detail::Detail>);

/// The seed of the ridged layer's octave `k` (0..5).
pub fn ridged_seed(map: &WorldMap, k: usize) -> u64 {
    (map.seed() ^ 0x51ed_270b_4e5c_9a3d) ^ (k as u64 + 1)
}

/// Today's ridged corner vector at the lattice corner `corner`.
pub fn ridged_corner(map: &WorldMap, k: usize, corner: [i32; 3]) -> [f64; 3] {
    crate::detail::ridged::corner_vector(ridged_seed(map, k), corner, map, 1.0)
}

/// The ridged layer's share of each cell, for this map's Relief strength.
pub fn ridged_share(map: &WorldMap) -> [f64; 5] {
    map.drama().look().ridged_share
}

/// Where the ridged layer's strength starts and is full, for this map's Relief: the steepness
/// (rise over run), then the height in metres.
pub fn ridged_limits(map: &WorldMap) -> [(f64, f64); 2] {
    let look = map.drama().look();
    [look.ridged_slope, look.ridged_height_m]
}

/// The top of the Glacier's ice at `point`, in Voxels over the sea (negative infinity where
/// there is none), as the game reads it.
pub fn ice_today(map: &WorldMap, point: [f64; 3], cache: &mut Caches) -> f64 {
    map.fields_at_sized(point, 1.0, &mut cache.0.warp).ice
}
