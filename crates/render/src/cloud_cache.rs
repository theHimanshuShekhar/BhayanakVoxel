//! The cloud density cache's plan and schedule (#337, slice 1c of `docs/clouds.md`; ADR 0013): the
//! camera-following grid in clipmap levels that the light marches (and the shadow map's fill) read
//! in place of the density function. No GPU here: the pass that fills and reads the grid is
//! `clouds.rs` and `shaders/clouds.wgsl`, and this is what they agree on.
//!
//! **The grid** is a stack of levels, each of [`SIZE_XY`] x [`SIZE_XY`] x [`SIZE_Z`] cells, the cells
//! of a level [`CELL_RATIO`] times the one inside it: 128, 32 and 8 m (`docs/clouds.md`'s example),
//! so the levels are 8 km, 2 km and 512 m across. They are in the camera's own frame: the camera's
//! direction from the Planet's centre is the middle of the grid, its horizontal coordinates are the
//! gnomonic ones about it (metres at sea level), and its vertical one is the height over sea level,
//! from a floor that follows the camera's height. A level holds the density's extinction a metre at
//! the lattice's points; a lookup takes the finest level that holds a place and blends the eight
//! cells about it.
//!
//! **Levels are ordered coarse first**, so a machine with `n` levels has the `n` coarsest: the fine
//! ones are the first to go (`docs/clouds.md`, "Scaling": the cache's levels degrade as the fourth
//! step), because the coarse level serves most of the light march's steps (five of its eight are
//! 350 m or more).
//!
//! **The fill** is the shadow map's (`cloud_shadow.rs`): never at once, a few slabs a frame
//! ([`CachePlan::slabs_per_frame`]) into the generation that nothing reads, which is read from the
//! frame after its last slab while the next is begun. A generation is centred where the camera is
//! when it starts. A camera that is far above or below every cloud has no use for it: the
//! generation has nothing to fill ([`Geometry::is_useful`]).

use std::ops::Range;

/// The most levels there are.
pub const MAX_LEVELS: usize = 3;

/// Cells on a side of a level, horizontally.
pub const SIZE_XY: u32 = 64;

/// Cells of a level, vertically.
pub const SIZE_Z: u32 = 32;

/// How much bigger each level's cell is than the next finer one's.
pub const CELL_RATIO: f32 = 4.0;

/// The cell of each level in metres, coarse first: 128, 32 and 8.
pub const CELL_M: [f32; MAX_LEVELS] = [128.0, 32.0, 8.0];

/// Bytes of a cell: the texture is four half floats (the density in the first), the one format that
/// the 3D storage texture and the filtering sampler both take everywhere.
pub const CELL_BYTES: u64 = 8;

/// Fewest frames a generation takes: the grid is never filled at once.
pub const MIN_FILL_FRAMES: u32 = 4;
/// Most frames a generation takes: the cache trails the clouds' drift by at most a second or so at
/// 60 frames a second, and a cell of the finest level is 8 m, a breeze of 7 m/s.
pub const MAX_FILL_FRAMES: u32 = 64;
/// The share of a frame's time that the fill may take, in milliseconds (as the shadow map's).
pub const FILL_SHARE_MS: f64 = 0.1;

/// What a machine is, for what scales with it: the clouds' shadow map's cascades follow the class
/// (`cloud_shadow.rs`), and so does whether there is a density cache at all; Primary's bounce reach
/// (`crate::GiReach`, #406) follows the same class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MachineClass {
    /// The low-end profile, a profile that holds ray queries off, or an adapter that has none (the
    /// compute tracer's class of GPU): the floor.
    Floor,
    /// A machine with ray queries that is not big: 8 threads or 16 GiB.
    Mid,
    /// 12 threads and 24 GiB or more.
    Big,
}

impl MachineClass {
    /// The class of a machine: its profile and whether the **adapter** has ray queries (as
    /// [`crate::cloud_shadow::ShadowPlan::for_machine`] reads them).
    pub fn of(profile: &machine::Profile, adapter_ray_queries: bool) -> Self {
        if profile.is_low_end() || !profile.ray_queries || !adapter_ray_queries {
            Self::Floor
        } else if profile.threads >= 12 && profile.memory >= 24 * machine::GIB {
            Self::Big
        } else {
            Self::Mid
        }
    }

    /// The levels of the density cache that the class carries: none at the floor, and all three on
    /// every machine above it. The cache is 6 MiB of video memory and a fill of a few tenths of a
    /// millisecond spread over frames, which no machine with ray queries is short of; what a weak
    /// GPU cannot afford is for the controller to take away (it drops the cache's levels as the
    /// fourth step of the order of degrading), and a machine is not held under what it can use because
    /// of the memory that happens to be free in its RAM.
    pub fn cache_levels(self) -> u32 {
        match self {
            Self::Floor => 0,
            Self::Mid | Self::Big => MAX_LEVELS as u32,
        }
    }
}

/// The cache of a tier: how many levels, and the frames a generation takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CachePlan {
    /// Levels, 1 to [`MAX_LEVELS`], the coarse ones.
    pub levels: u32,
    /// Frames that a whole generation is filled over.
    pub fill_frames: u32,
}

impl CachePlan {
    /// A generation over 8 frames, as the shadow map's.
    pub const FILL_FRAMES: u32 = 8;

    /// The plan of `levels` levels, or none for 0.
    pub fn of(levels: u32) -> Option<CachePlan> {
        (levels > 0).then_some(CachePlan {
            levels: levels.min(MAX_LEVELS as u32),
            fill_frames: Self::FILL_FRAMES,
        })
    }

    /// Slabs of the whole grid: a slab is one horizontal layer of one level, `SIZE_XY`² cells.
    pub fn total_slabs(&self) -> u32 {
        self.levels * SIZE_Z
    }

    /// Slabs filled in a frame: a generation's slabs over its frames, rounded up, and always fewer
    /// than all of them.
    pub fn slabs_per_frame(&self) -> u32 {
        self.total_slabs()
            .div_ceil(self.fill_frames.max(MIN_FILL_FRAMES))
            .min(self.total_slabs().saturating_sub(1).max(1))
    }

    /// The same grid with a generation spread over the frames its measured fill needs: `full_ms` is
    /// the time of a whole generation's slabs, held to [`FILL_SHARE_MS`] a frame, never under
    /// [`MIN_FILL_FRAMES`] (not at once) or over [`MAX_FILL_FRAMES`].
    pub fn with_measured(self, full_ms: f64) -> CachePlan {
        let frames = if full_ms.is_finite() && full_ms > 0.0 {
            (full_ms / FILL_SHARE_MS)
                .ceil()
                .min(f64::from(MAX_FILL_FRAMES)) as u32
        } else {
            self.fill_frames
        };
        CachePlan {
            fill_frames: frames.clamp(MIN_FILL_FRAMES, MAX_FILL_FRAMES),
            ..self
        }
    }

    /// Bytes of GPU memory: two generations (the one being filled and the one that is read) of every
    /// level.
    pub fn bytes(&self) -> u64 {
        2 * u64::from(self.levels)
            * u64::from(SIZE_XY)
            * u64::from(SIZE_XY)
            * u64::from(SIZE_Z)
            * CELL_BYTES
    }

    /// The vertical cells of the texture that holds the levels one above another.
    pub fn depth(&self) -> u32 {
        self.levels * SIZE_Z
    }
}

/// The extent of a level in metres: horizontally, and vertically.
pub fn extent_m(level: usize) -> (f32, f32) {
    (
        SIZE_XY as f32 * CELL_M[level],
        SIZE_Z as f32 * CELL_M[level],
    )
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let n = dot(a, a).sqrt();
    [a[0] / n, a[1] / n, a[2] / n]
}

fn f32s(a: [f64; 3]) -> [f32; 3] {
    [a[0] as f32, a[1] as f32, a[2] as f32]
}

/// One generation of the grid: where its levels are. All of it is in the Planet's frame, in metres
/// from its centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// The unit vector from the Planet's centre through the middle of the grid (the camera's).
    pub up: [f32; 3],
    /// Two unit vectors across it (`up`, `east`, `north` are a frame): the horizontal axes.
    pub east: [f32; 3],
    pub north: [f32; 3],
    /// The Planet's radius at sea level, in metres.
    pub radius: f32,
    pub levels: u32,
    /// Each level's floor, in metres over sea level (coarse first).
    pub floors: [f32; MAX_LEVELS],
}

impl Geometry {
    /// The generation for a camera at `camera` (metres from the Planet's centre) over a Planet of
    /// `radius` metres. A level's floor is the camera's height less half its depth, held to
    /// `lowest` (the clouds never go below it: sea level, or the lowest layer's base) and snapped
    /// to the level's own cell, so that a camera that is still has the same lattice.
    pub fn new(levels: u32, camera: [f64; 3], radius: f64, lowest: f64) -> Self {
        let up = unit(camera);
        let pole = if up[1].abs() > 0.999 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let east = unit(cross(pole, up));
        let north = cross(up, east);
        let height = dot(camera, camera).sqrt() - radius;
        let mut floors = [0.0; MAX_LEVELS];
        for (level, floor) in floors.iter_mut().enumerate().take(levels as usize) {
            let (_, depth) = extent_m(level);
            let cell = f64::from(CELL_M[level]);
            let want = (height - f64::from(depth) * 0.5).max(lowest);
            *floor = ((want / cell).floor() * cell) as f32;
        }
        Self {
            up: f32s(up),
            east: f32s(east),
            north: f32s(north),
            radius: radius as f32,
            levels,
            floors,
        }
    }

    /// The vertical range a level covers, in metres over sea level.
    pub fn span(&self, level: usize) -> (f32, f32) {
        (self.floors[level], self.floors[level] + extent_m(level).1)
    }

    /// Whether any level overlaps the heights `lo` to `hi` (a layer's): a grid none of whose levels
    /// touches a cloud has nothing to cache.
    pub fn is_useful(&self, lo: f32, hi: f32) -> bool {
        (0..self.levels as usize).any(|k| {
            let (a, b) = self.span(k);
            a < hi && b > lo
        })
    }

    /// The finest level that holds the place `p` (metres from the Planet's centre), with a cell of
    /// margin so that the blend of the eight cells about it is of cells that were filled, and the
    /// place's coordinates in the level, each from 0 to 1. The shader's lookup does the same.
    pub fn locate(&self, p: [f64; 3]) -> Option<(usize, [f32; 3])> {
        let r = dot(p, p).sqrt();
        let dir = [p[0] / r, p[1] / r, p[2] / r];
        let c = dot(dir, self.up.map(f64::from));
        if c < 0.5 {
            return None;
        }
        let x = dot(dir, self.east.map(f64::from)) / c * f64::from(self.radius);
        let y = dot(dir, self.north.map(f64::from)) / c * f64::from(self.radius);
        let h = r - f64::from(self.radius);
        (0..self.levels as usize).rev().find_map(|k| {
            let cell = f64::from(CELL_M[k]);
            let (width, depth) = (f64::from(SIZE_XY) * cell, f64::from(SIZE_Z) * cell);
            let (u, v) = (x / width + 0.5, y / width + 0.5);
            let w = (h - f64::from(self.floors[k])) / depth;
            let margin = |size: f64| 1.0 / size;
            let inside = |t: f64, size: f64| t > margin(size) && t < 1.0 - margin(size);
            (inside(u, f64::from(SIZE_XY))
                && inside(v, f64::from(SIZE_XY))
                && inside(w, f64::from(SIZE_Z)))
            .then_some((k, [u as f32, v as f32, w as f32]))
        })
    }
}

/// What a frame fills of the grid.
#[derive(Clone, Debug, PartialEq)]
pub struct FillStep {
    /// The slabs of the generation being filled that this frame fills: slab `s` is the level
    /// `s / SIZE_Z` (coarse first) and its layer `s % SIZE_Z`. Empty when the generation has nothing
    /// to fill.
    pub slabs: Range<u32>,
    /// The generation being filled, and the texture slot (0 or 1) it is in.
    pub building: Geometry,
    pub build_slot: usize,
    /// The generation that is read this frame and its slot, if one has been filled.
    pub live: Option<(Geometry, usize)>,
}

/// The schedule of the fill: one generation filled over `fill_frames` frames and read from the
/// frame after its last slab, while the next is begun.
#[derive(Debug, Default)]
pub struct FillSchedule {
    plan: Option<CachePlan>,
    slab: u32,
    building: Option<Geometry>,
    build_slot: usize,
    live: Option<(Geometry, usize)>,
    /// The generation filled by the last frame is the live one from the next.
    complete: bool,
    /// The next step fills the whole generation and reads it in the same frame.
    whole: bool,
}

impl FillSchedule {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets every generation (the clouds are off, or the plan changed).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Forgets every generation and has the next frame fill a whole one and read it at once (the grid
    /// is filled before the march reads it, in the frame's own commands).
    pub fn reset_whole(&mut self) {
        self.reset();
        self.whole = true;
    }

    /// Plans a frame for the camera at `camera`, over a Planet of `radius` metres whose clouds are
    /// between `lowest` and `highest` metres over sea level. A generation that the camera cannot use
    /// (no level overlaps a cloud) is not filled and is not live: a lookup falls back to the density
    /// function.
    pub fn step(
        &mut self,
        plan: CachePlan,
        camera: [f64; 3],
        radius: f64,
        clouds: (f32, f32),
    ) -> FillStep {
        // Another number of levels is another grid; a generation spread over more or fewer frames
        // goes on with the slabs it has.
        if self.plan.is_none_or(|p| p.levels != plan.levels) {
            let whole = self.whole;
            self.reset();
            self.whole = whole;
        }
        self.plan = Some(plan);
        if self.complete {
            self.live = self.building.take().map(|g| (g, self.build_slot));
            self.build_slot = 1 - self.build_slot;
            self.slab = 0;
            self.complete = false;
        }
        let building = *self
            .building
            .get_or_insert_with(|| Geometry::new(plan.levels, camera, radius, f64::from(clouds.0)));
        if !building.is_useful(clouds.0, clouds.1) {
            // Nothing here is cloud: no work, and nothing to read from the next generation on
            // either. It is tried again from the camera as it is then.
            self.building = None;
            self.live = None;
            self.slab = 0;
            return FillStep {
                slabs: 0..0,
                building,
                build_slot: self.build_slot,
                live: None,
            };
        }
        if std::mem::take(&mut self.whole) {
            self.slab = plan.total_slabs();
            self.complete = true;
            return FillStep {
                slabs: 0..plan.total_slabs(),
                building,
                build_slot: self.build_slot,
                live: Some((building, self.build_slot)),
            };
        }
        let start = self.slab;
        let end = (start + plan.slabs_per_frame()).min(plan.total_slabs());
        self.slab = end;
        self.complete = end >= plan.total_slabs();
        FillStep {
            slabs: start..end,
            building,
            build_slot: self.build_slot,
            live: self.live,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RADIUS: f64 = 320_000.0;

    fn big() -> machine::Profile {
        machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    fn mid() -> machine::Profile {
        machine::Profile {
            threads: 8,
            memory: 16 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        }
    }

    #[test]
    fn the_levels_are_coarse_first_and_a_cell_a_quarter_of_the_one_before() {
        assert_eq!(CELL_M, [128.0, 32.0, 8.0]);
        for k in 1..MAX_LEVELS {
            assert_eq!(CELL_M[k - 1] / CELL_M[k], CELL_RATIO);
        }
        // 8 km, 2 km and 512 m across; 4 km, 1 km and 256 m deep.
        assert_eq!(extent_m(0), (8192.0, 4096.0));
        assert_eq!(extent_m(2), (512.0, 256.0));
    }

    #[test]
    fn the_cache_has_no_levels_at_the_floor_and_all_of_them_above_it() {
        // The low end, a big machine held to it, a profile with ray queries held off and an adapter
        // with none are at the floor and have no cache.
        let floor = |profile: &machine::Profile, rq| MachineClass::of(profile, rq).cache_levels();
        assert_eq!(floor(&machine::Profile::LOW_END, true), 0);
        assert_eq!(floor(&big().limited_to(machine::Profile::LOW_END), true), 0);
        assert_eq!(
            floor(
                &machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true
            ),
            0
        );
        assert_eq!(floor(&big(), false), 0);
        assert_eq!(CachePlan::of(0), None);
        // A machine above the floor has the full set (the 4090 PC, whose free RAM is 21 GiB, is a middling
        // one by the shadow map's thresholds), and none is past it.
        assert_eq!(floor(&big(), true), MAX_LEVELS as u32);
        assert_eq!(floor(&mid(), true), MAX_LEVELS as u32);
        assert_eq!(CachePlan::of(99).unwrap().levels, MAX_LEVELS as u32);
    }

    #[test]
    fn the_cache_is_where_the_shadow_map_is_more_than_its_floor() {
        // The two have the same floor: a floor has one cascade and no cache, and a machine above it has
        // cascades and a cache.
        use crate::cloud_shadow::ShadowPlan;
        for profile in [machine::Profile::LOW_END, mid(), big()] {
            for rq in [false, true] {
                let class = MachineClass::of(&profile, rq);
                let plan = ShadowPlan::for_machine(&profile, rq);
                assert_eq!(
                    class.cache_levels() > 0,
                    plan.cascades > 1,
                    "{profile:?}, ray queries {rq}"
                );
            }
        }
    }

    #[test]
    fn a_generation_is_never_filled_at_once_and_its_memory_is_what_the_plan_says() {
        for levels in 1..=MAX_LEVELS as u32 {
            for plan in [
                CachePlan::of(levels).unwrap(),
                CachePlan::of(levels).unwrap().with_measured(0.0),
                CachePlan::of(levels).unwrap().with_measured(1e-9),
                CachePlan::of(levels).unwrap().with_measured(1e6),
            ] {
                assert!(plan.fill_frames >= MIN_FILL_FRAMES && plan.fill_frames <= MAX_FILL_FRAMES);
                assert!(plan.slabs_per_frame() > 0 && plan.slabs_per_frame() < plan.total_slabs());
                let frames = plan.total_slabs().div_ceil(plan.slabs_per_frame());
                assert!(frames >= MIN_FILL_FRAMES, "{plan:?}: {frames} frames");
            }
        }
        // Three 64 x 64 x 32 levels of 8-byte cells, two generations: 6 MiB.
        assert_eq!(CachePlan::of(3).unwrap().bytes(), 2 * 3 * 64 * 64 * 32 * 8);
        assert!(CachePlan::of(3).unwrap().bytes() < 16 << 20);
        assert_eq!(CachePlan::of(2).unwrap().depth(), 64);
    }

    #[test]
    fn the_measured_fill_sets_the_frames_between_the_least_and_the_most() {
        let plan = CachePlan::of(3).unwrap();
        assert_eq!(plan.with_measured(0.01).fill_frames, MIN_FILL_FRAMES);
        assert_eq!(plan.with_measured(1.0).fill_frames, 10);
        assert_eq!(plan.with_measured(1.0e6).fill_frames, MAX_FILL_FRAMES);
        assert_eq!(plan.with_measured(f64::NAN), plan);
        assert_eq!(plan.with_measured(-1.0), plan);
    }

    #[test]
    fn a_levels_floor_follows_the_camera_never_goes_under_the_lowest_cloud_and_is_on_its_cell() {
        let at = |h: f64| [0.0, RADIUS + h, 0.0];
        // On the ground: every level starts at the lowest cloud's base (here, sea level).
        let ground = Geometry::new(3, at(2.0), RADIUS, 0.0);
        assert_eq!(ground.floors, [0.0, 0.0, 0.0]);
        // At a kilometre up the fine levels' floors have come up to about half their depth under it.
        let high = Geometry::new(3, at(1_000.0), RADIUS, 0.0);
        assert_eq!(high.floors[0], 0.0); // 1 000 - 2 048 is under the lowest
        assert_eq!(high.floors[1], 480.0); // 1 000 - 512, on 32 m
        assert_eq!(high.floors[2], 872.0); // 1 000 - 128, on 8 m
        for (floor, cell) in high.floors.iter().zip(CELL_M) {
            assert_eq!(f64::from(*floor) % f64::from(cell), 0.0);
        }
        // A level over the lowest cloud's base never starts under it, and holds the camera.
        let sea = Geometry::new(3, at(2.0), RADIUS, 450.0);
        for (k, (floor, cell)) in sea.floors.iter().zip(CELL_M).enumerate() {
            assert!(floor + cell > 450.0, "level {k} reaches the lowest cloud");
        }
        // The camera is inside every level it is in the height range of.
        let (a, b) = high.span(2);
        assert!(a < 1_000.0 && b > 1_000.0);
    }

    #[test]
    fn the_axes_are_a_frame_for_any_camera() {
        for camera in [
            [0.0, RADIUS, 0.0],
            [0.0, -RADIUS, 0.0],
            [RADIUS, 0.0, 0.0],
            [123.0, RADIUS, -456.0],
            [3.0e5, 1.0e5, 2.0e4],
        ] {
            let g = Geometry::new(3, camera, RADIUS, 0.0);
            let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| f64::from(a[i] * b[i])).sum::<f64>();
            assert!(d(g.up, g.east).abs() < 1e-5, "{camera:?}");
            assert!(d(g.up, g.north).abs() < 1e-5, "{camera:?}");
            assert!(d(g.east, g.north).abs() < 1e-5, "{camera:?}");
            for v in [g.up, g.east, g.north] {
                assert!((d(v, v) - 1.0).abs() < 1e-5, "{camera:?}: {v:?}");
            }
        }
    }

    #[test]
    fn a_place_is_in_the_finest_level_that_holds_it_with_a_cell_of_margin() {
        let camera = [0.0, RADIUS + 1_000.0, 0.0];
        let g = Geometry::new(3, camera, RADIUS, 0.0);
        // The camera itself is in the middle of the finest level horizontally.
        let (level, uvw) = g.locate(camera).expect("the camera is in the grid");
        assert_eq!(level, 2);
        assert!((uvw[0] - 0.5).abs() < 1e-3 && (uvw[1] - 0.5).abs() < 1e-3);
        // 300 m to a side is out of the finest (256 m a side, either way of the middle) and in the
        // next; 3 km is in the coarsest only; 6 km is in none.
        let along = |d: f64| {
            // A place `d` metres from the camera across the ground (the Planet curves under it).
            let angle = d / RADIUS;
            [
                (RADIUS + 1_000.0) * angle.sin(),
                (RADIUS + 1_000.0) * angle.cos(),
                0.0,
            ]
        };
        let level_of = |d: f64| g.locate(along(d)).map(|(k, _)| k);
        assert_eq!(level_of(100.0), Some(2));
        assert_eq!(level_of(300.0), Some(1));
        assert_eq!(level_of(3_000.0), Some(0));
        assert_eq!(level_of(6_000.0), None);
        // A place far above the camera is in no level of a grid that is about it.
        assert_eq!(g.locate([0.0, RADIUS + 9_000.0, 0.0]), None);
        // Behind the Planet: none.
        assert_eq!(g.locate([0.0, -RADIUS, 0.0]), None);
    }

    #[test]
    fn a_grid_that_no_cloud_is_in_reach_of_has_nothing_to_fill() {
        // Layers 600 to 1 800 m. From the ground the levels reach them; from 40 km up they do not.
        let near = Geometry::new(3, [0.0, RADIUS + 2.0, 0.0], RADIUS, 600.0);
        assert!(near.is_useful(600.0, 1_800.0));
        let orbit = Geometry::new(3, [0.0, RADIUS + 40_000.0, 0.0], RADIUS, 600.0);
        assert!(!orbit.is_useful(600.0, 1_800.0));
        // A camera over the layers but within the coarsest level's depth still has some.
        let above = Geometry::new(3, [0.0, RADIUS + 3_000.0, 0.0], RADIUS, 600.0);
        assert!(above.is_useful(600.0, 1_800.0));
    }

    #[test]
    fn the_slabs_of_a_generation_are_each_filled_once_and_it_is_read_from_the_next_frame() {
        let plan = CachePlan::of(3).unwrap();
        let camera = [0.0, RADIUS + 2.0, 0.0];
        let mut schedule = FillSchedule::new();
        let frames = plan.total_slabs().div_ceil(plan.slabs_per_frame());
        let mut covered = 0;
        let mut slots = Vec::new();
        for n in 0..3 * frames {
            let step = schedule.step(plan, camera, RADIUS, (600.0, 1_800.0));
            if n < frames {
                assert_eq!(step.slabs.start, covered, "slabs follow one another");
                covered = step.slabs.end;
                assert!(step.live.is_none(), "frame {n}: nothing to read yet");
            } else {
                let (_, live_slot) = step.live.expect("a generation is live");
                assert_ne!(live_slot, step.build_slot, "never read what is written");
                slots.push(live_slot);
            }
            if n + 1 == frames {
                assert_eq!(covered, plan.total_slabs());
            }
        }
        assert!(slots.iter().any(|&s| s != slots[0]), "the slots alternate");
    }

    #[test]
    fn after_a_whole_reset_the_first_step_fills_every_slab_and_reads_what_it_filled() {
        let plan = CachePlan::of(3).unwrap();
        let camera = [0.0, RADIUS + 2.0, 0.0];
        let clouds = (600.0, 1_800.0);
        let mut schedule = FillSchedule::new();
        for _ in 0..3 {
            schedule.step(plan, camera, RADIUS, clouds);
        }
        schedule.reset_whole();
        let first = schedule.step(plan, camera, RADIUS, clouds);
        assert_eq!(first.slabs, 0..plan.total_slabs());
        assert_eq!(first.live, Some((first.building, first.build_slot)));
        let second = schedule.step(plan, camera, RADIUS, clouds);
        assert_eq!(second.live.map(|(_, slot)| slot), Some(first.build_slot));
        assert_ne!(second.build_slot, first.build_slot);
        assert_eq!(second.slabs.start, 0);
        assert!(second.slabs.end < plan.total_slabs());
    }

    #[test]
    fn a_change_of_the_levels_starts_over_and_a_change_of_the_frames_goes_on() {
        let camera = [0.0, RADIUS + 2.0, 0.0];
        let clouds = (600.0, 1_800.0);
        let plan = CachePlan::of(3).unwrap();
        let mut schedule = FillSchedule::new();
        let first = schedule.step(plan, camera, RADIUS, clouds);
        let slower = plan.with_measured(2.0);
        assert!(slower.fill_frames > plan.fill_frames);
        let second = schedule.step(slower, camera, RADIUS, clouds);
        assert_eq!(second.slabs.start, first.slabs.end);
        assert_eq!(second.building, first.building);
        // Another number of levels is another grid.
        let third = schedule.step(CachePlan::of(2).unwrap(), camera, RADIUS, clouds);
        assert_eq!(third.slabs.start, 0);
        assert!(third.live.is_none());
    }

    #[test]
    fn a_camera_out_of_reach_of_the_clouds_fills_nothing_and_reads_nothing() {
        let plan = CachePlan::of(3).unwrap();
        let mut schedule = FillSchedule::new();
        for _ in 0..40 {
            let step = schedule.step(
                plan,
                [0.0, RADIUS + 400_000.0, 0.0],
                RADIUS,
                (600.0, 1_800.0),
            );
            assert!(step.slabs.is_empty());
            assert!(step.live.is_none());
        }
        // Back down: it fills again from the first slab.
        let step = schedule.step(plan, [0.0, RADIUS + 2.0, 0.0], RADIUS, (600.0, 1_800.0));
        assert_eq!(step.slabs.start, 0);
        assert!(!step.slabs.is_empty());
    }

    #[test]
    fn a_still_camera_keeps_the_same_lattice_generation_after_generation() {
        let plan = CachePlan::of(3).unwrap();
        let camera = [0.0, RADIUS + 1_234.0, 0.0];
        let first = Geometry::new(plan.levels, camera, RADIUS, 0.0);
        let mut schedule = FillSchedule::new();
        let frames = plan.total_slabs().div_ceil(plan.slabs_per_frame());
        let mut last = None;
        for _ in 0..4 * frames {
            last = schedule
                .step(plan, camera, RADIUS, (0.0, 6_500.0))
                .live
                .map(|(g, _)| g);
        }
        assert_eq!(last, Some(first));
    }
}
