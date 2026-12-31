//! Trial #562 part 2b, not for main: what the GPU trial's CPU side and its "today" comparisons
//! read from the generator. It only reads; it changes no output.
use std::cell::RefCell;
use std::time::Instant;

use crate::world_map::{FACES, WorldMap};

/// Trial #562 part 4: the strata step in whole numbers.
pub use crate::strata::whole;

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

/// Trial #562 part 3: one Plant shape in its tree's local frame, for the GPU shape trial.
#[derive(Clone, Copy, Debug)]
pub enum TrialPrimKind {
    /// A capsule from `a` to `a + ab`, radius `ra` there to `rb` at its far end, and at least
    /// `min_r` anywhere.
    Capsule {
        a: [f64; 3],
        ab: [f64; 3],
        ra: f64,
        rb: f64,
        min_r: f64,
        leaf: bool,
    },
    /// An ellipsoid of leaves, along the tree's local axes.
    Blob {
        c: [f64; 3],
        r: [f64; 3],
        leaf: bool,
    },
    /// A cone of leaves, apex up along the local z.
    Cone {
        base: [f64; 3],
        height: f64,
        radius: f64,
        leaf: bool,
    },
    /// A fin or a snag: the trial counts it and leaves it out.
    Other,
}

/// Trial #562 part 3: one shape of a Plant, as the tree holds it.
#[derive(Clone, Copy, Debug)]
pub struct TrialPrim {
    pub kind: TrialPrimKind,
    /// `Material.0` of the shape.
    pub material: u16,
    pub leaf: bool,
}

/// Trial #562 part 3: one Plant that reaches a brick.
#[derive(Clone, Debug)]
pub struct TrialTree {
    pub anchor: [f64; 3],
    pub frame: [[f64; 3]; 3],
    /// How far any shape of the tree is from its anchor, in Voxels (`Tree::bound`).
    pub bound: f64,
    pub prims: Vec<TrialPrim>,
}

/// Trial #562 part 3: the plants of the Giants and Trees layers that reach one brick, and the
/// Voxels today's Plant pass claims in it (on an air brick).
#[derive(Clone, Debug, Default)]
pub struct TrialTreeBrick {
    pub trees: Vec<TrialTree>,
    /// Live shapes, in order (tree by tree, then shapes in order).
    pub prims: Vec<TrialPrim>,
    /// Per voxel, `0` air or `Material.0 + 1`: today's shape result for the Trees and Giants
    /// layers alone, on an air brick.
    pub claim: Vec<u32>,
    /// Live shapes of each kind: limb, snapped, blob, cone, fin, snag.
    pub kinds: [u32; 6],
    /// Live shapes the trial leaves out: fin and snag.
    pub skipped: u32,
    /// Time today's shape pass (`put_plants`) took for this brick, on one thread, in ns.
    pub today_raster_ns: u64,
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

/// Trial #562 part 6: today's ground (or ice) surface at `point`, in Voxels above the sea, for
/// Voxels `size` wide, as a game column has it but without rivers and lakes: the map's fields
/// once, the detail, the strata step and the Glaciers' ice, with every cache the game keeps.
pub fn column_today(
    map: &WorldMap,
    strata: &whole::Tables,
    point: [f64; 3],
    size: f64,
    cache: &mut Caches,
) -> f64 {
    let [ground, ice, _] = column_parts_today(map, strata, point, size, cache);
    if ice > ground && (ground >= 0.0 || ice > 0.0) {
        ice
    } else {
        ground
    }
}

/// [`column_today`] before the cover: `[ground, ice top, height before the strata step]`,
/// the ice negative infinity where there is none.
pub fn column_parts_today(
    map: &WorldMap,
    strata: &whole::Tables,
    point: [f64; 3],
    size: f64,
    cache: &mut Caches,
) -> [f64; 3] {
    let radius = (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt();
    let fields = map.fields_at_sized(point, size, &mut cache.0.warp);
    let detail = cache
        .1
        .get_or_insert_with(|| crate::detail::Detail::new(map.seed(), map.radius()))
        .height(map, point, radius, fields, size, &mut cache.0);
    let height = fields.elevation + detail;
    let ground = height
        + strata.today_cached(
            point.map(|c| c / radius),
            fields.rough,
            height,
            size,
            &mut cache.0.strata,
        );
    [ground, fields.ice, height]
}
