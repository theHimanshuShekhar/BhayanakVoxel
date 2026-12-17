//! The cloud shadows' plan and schedule (#336, slice 1b of `docs/clouds.md`; ADR 0013): the Beer
//! shadow map's size and cascades by machine, the geometry of one generation of it, and the
//! schedule that fills it over frames. No GPU here: the pass that fills and reads the map is
//! `clouds.rs` and `shaders/clouds.wgsl`, and this is what they agree on.
//!
//! **The map** is a plane across the key light's direction (the sun, or the Moon: the key light of
//! `KeyLight`), through the Planet's centre, seen along the light. Each texel is a line along the
//! light, and holds what the clouds on that line do to the light: the **front** (where along the
//! line the first cloud is, the line's coordinate `dot(p, light)` in metres from the plane), the
//! **mean extinction** between the front and the last cloud, and the **maximum optical depth**
//! through all of it. A place `p` is lit through `exp(-min(max_od, mean * max(front - dot(p, light),
//! 0)))` of the light ([`beer_od`]): a place above the front is lit, one below the whole cloud has
//! the whole optical depth over it, and one inside has its share.
//!
//! **Cascades** are squares of that plane about the camera, each [`CASCADE_RATIO`] wider than the
//! one inside it, so that the ground near the camera has fine shadows and the ground towards the
//! horizon of the 320 km Planet still has some. The floor has one, of [`FLOOR_SIZE`]² texels.
//!
//! **The fill** never happens at once, on any machine (#324): a generation of the map is filled a
//! few rows a frame ([`ShadowPlan::rows_per_frame`]) into the texture that nothing reads, centred
//! where the camera and the light are when it starts, and it is read from the frame after its last
//! row. So the map scrolls with the camera by a new generation every `fill_frames` frames, whose
//! texel grid is snapped to its own texel size, so a still camera's map does not shimmer. How many
//! frames a generation takes comes from the machine ([`ShadowPlan::for_machine`]) and then from the
//! measured time of the fill ([`ShadowPlan::with_measured`]).

use std::ops::Range;

/// The most cascades there are: a [`ShadowPlan`] has at most this many.
pub const MAX_CASCADES: usize = 4;

/// The floor's map: 256² texels, one cascade (`docs/clouds.md`, "Scaling").
pub const FLOOR_SIZE: u32 = 256;

/// The half side of the floor's one cascade, in metres: the ground that has a cloud shadow at the
/// floor, about the camera. A cloud's own size is a kilometre or more, so a texel of 94 m is a
/// soft edge.
pub const FLOOR_HALF_M: f32 = 12_000.0;

/// How much wider each cascade is than the one inside it.
pub const CASCADE_RATIO: f32 = 4.0;

/// The half sides of the cascades of a plan that has more than one, finest first: 3, 12 and 48 km.
const CASCADE_HALVES_M: [f32; 3] = [3_000.0, 12_000.0, 48_000.0];

/// Bytes of a texel of the map: front, mean extinction, maximum optical depth, and a flag, as f32.
pub const TEXEL_BYTES: u64 = 16;

/// Fewest frames a generation takes: the map is never filled at once.
pub const MIN_FILL_FRAMES: u32 = 4;
/// Most frames a generation takes, so that the shadows do not trail the clouds by more than a
/// second or so at 60 frames a second.
pub const MAX_FILL_FRAMES: u32 = 64;

/// The share of a frame's time that the fill may take, in milliseconds: the fill's measured time
/// over this is how many frames a generation takes ([`ShadowPlan::with_measured`]). The spike's
/// worst full fill of a 1024² map was 0.44 ms on the 4090 (#323), which this spreads over five frames.
pub const FILL_SHARE_MS: f64 = 0.1;

/// The Beer shadow map of a tier: its size, its cascades and how many frames a generation takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShadowPlan {
    /// Texels on a side of a cascade.
    pub size: u32,
    /// Cascades, 1 to [`MAX_CASCADES`].
    pub cascades: u32,
    /// Frames that a whole generation of the map is filled over, at least [`MIN_FILL_FRAMES`].
    pub fill_frames: u32,
}

impl ShadowPlan {
    /// The floor (`docs/clouds.md`, "Scaling"): 256², one cascade, a generation over 8 frames.
    pub const FLOOR: ShadowPlan = ShadowPlan {
        size: FLOOR_SIZE,
        cascades: 1,
        fill_frames: 8,
    };

    /// The ceiling: three cascades of 512², a generation over 8 frames.
    pub const CEILING: ShadowPlan = ShadowPlan {
        size: 512,
        cascades: 3,
        fill_frames: 8,
    };

    /// The plan for a machine: the floor on the low end (the low-end profile, or a machine with
    /// no ray queries, the compute tracer's class of GPU, or an adapter without them), and
    /// otherwise 512² cascades, as many as the threads and the memory carry (two on 8 threads or
    /// 16 GiB, three above), up to [`ShadowPlan::CEILING`]. The size never goes under the floor's
    /// or over the ceiling's, and the cascades never under the floor's one or over the ceiling's
    /// three.
    pub fn for_machine(profile: &machine::Profile, adapter_ray_queries: bool) -> ShadowPlan {
        if profile.is_low_end() || !profile.ray_queries || !adapter_ray_queries {
            return Self::FLOOR;
        }
        let big = profile.threads >= 12 && profile.memory >= 24 * machine::GIB;
        ShadowPlan {
            cascades: if big { 3 } else { 2 },
            ..Self::CEILING
        }
    }

    /// The same map with a generation spread over the frames its measured fill needs: `full_ms` is
    /// the time of a whole generation's rows (a frame's time of the fill, over its rows' share of
    /// the generation), and it is held to [`FILL_SHARE_MS`] a frame. Never under
    /// [`MIN_FILL_FRAMES`] (not at once) or over [`MAX_FILL_FRAMES`].
    pub fn with_measured(self, full_ms: f64) -> ShadowPlan {
        let frames = if full_ms.is_finite() && full_ms > 0.0 {
            (full_ms / FILL_SHARE_MS)
                .ceil()
                .min(f64::from(MAX_FILL_FRAMES)) as u32
        } else {
            self.fill_frames
        };
        ShadowPlan {
            fill_frames: frames.clamp(MIN_FILL_FRAMES, MAX_FILL_FRAMES),
            ..self
        }
    }

    /// Rows of the whole map: a row is one line of `size` texels of one cascade.
    pub fn total_rows(&self) -> u32 {
        self.size * self.cascades
    }

    /// Rows filled in a frame: a generation's rows over its frames, rounded up, and always fewer
    /// than all of them.
    pub fn rows_per_frame(&self) -> u32 {
        self.total_rows()
            .div_ceil(self.fill_frames.max(MIN_FILL_FRAMES))
            .min(self.total_rows().saturating_sub(1).max(1))
    }

    /// Bytes of GPU memory of the map: two generations (the one being filled and the one that is
    /// read) of every cascade.
    pub fn bytes(&self) -> u64 {
        2 * u64::from(self.size) * u64::from(self.size) * u64::from(self.cascades) * TEXEL_BYTES
    }

    /// The half sides of the cascades, in metres, finest first (0 past the last).
    pub fn halves(&self) -> [f32; MAX_CASCADES] {
        let mut halves = [0.0; MAX_CASCADES];
        if self.cascades <= 1 {
            halves[0] = FLOOR_HALF_M;
        } else {
            for (k, half) in halves.iter_mut().take(self.cascades as usize).enumerate() {
                *half = CASCADE_HALVES_M[k.min(CASCADE_HALVES_M.len() - 1)];
            }
        }
        halves
    }

    /// A texel's side in the finest cascade, in metres.
    pub fn finest_texel_m(&self) -> f32 {
        2.0 * self.halves()[0] / self.size as f32
    }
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

/// The optical depth over a place at `depth` (its coordinate `dot(p, light)`) from a texel's
/// `front`, `mean` extinction and `max_od`: the clouds between the place and the light.
pub fn beer_od(front: f32, mean: f32, max_od: f32, depth: f32) -> f32 {
    max_od.min(mean * (front - depth).max(0.0))
}

/// Whether the Planet is between the place `p` (metres from the Planet's centre) and the key light
/// `light` (a unit vector): the place is behind the plane through the centre, and the line to the
/// light passes inside `radius`. The map's fill stores the clouds on the light's side of that plane
/// only, so for such a place it holds the far hemisphere's clouds, which are nothing to it: a place
/// there is lit as if nothing were over it (`cloud_shadow.wgsl`, `cloud_light_is_behind_planet`,
/// which this mirrors).
pub fn light_is_behind_planet(p: [f32; 3], light: [f32; 3], radius: f32) -> bool {
    let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let depth = dot(p, light);
    depth < 0.0 && dot(p, p) - depth * depth < radius * radius
}

/// One generation of the map: where its planes are. All of it is in the Planet's frame, in metres
/// from its centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// The unit vector towards the key light.
    pub light: [f32; 3],
    /// The plane's two axes, unit vectors across the light (`light`, `right`, `up` are a frame).
    pub right: [f32; 3],
    pub up: [f32; 3],
    pub size: u32,
    pub cascades: u32,
    /// Each cascade's half side in metres, and the centre of its square in the plane's two
    /// coordinates (`dot(p, right)`, `dot(p, up)`), snapped to the cascade's own texel.
    pub halves: [f32; MAX_CASCADES],
    pub centres: [[f32; 2]; MAX_CASCADES],
}

/// Where a place is in a generation: the finest cascade that holds it and its place in the square,
/// each from -1 to 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Located {
    pub cascade: u32,
    pub u: f32,
    pub v: f32,
}

impl Geometry {
    /// The generation for a camera at `camera` (metres from the Planet's centre) and a key light in
    /// the direction `light` (any length).
    pub fn new(plan: &ShadowPlan, camera: [f64; 3], light: [f64; 3]) -> Self {
        Self::with_halves(plan, plan.halves(), camera, light)
    }

    /// [`Geometry::new`] with the cascades' half sides given (the plan's are the game's: tests of a
    /// shadow's edge at the scale of a patch of floor make them small).
    pub fn with_halves(
        plan: &ShadowPlan,
        halves: [f32; MAX_CASCADES],
        camera: [f64; 3],
        light: [f64; 3],
    ) -> Self {
        let l = unit(light);
        // The Planet's pole axis is the plane's reference: it keeps the plane's turn steady as the
        // light moves, and any axis does at the pole.
        let pole = if l[1].abs() > 0.999 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let right = unit(cross(pole, l));
        let up = cross(l, right);
        let (a, b) = (dot(camera, right), dot(camera, up));
        let mut centres = [[0.0; 2]; MAX_CASCADES];
        for (k, centre) in centres.iter_mut().enumerate().take(plan.cascades as usize) {
            let texel = 2.0 * f64::from(halves[k]) / f64::from(plan.size);
            *centre = [
                ((a / texel).round() * texel) as f32,
                ((b / texel).round() * texel) as f32,
            ];
        }
        Self {
            light: f32s(l),
            right: f32s(right),
            up: f32s(up),
            size: plan.size,
            cascades: plan.cascades,
            halves,
            centres,
        }
    }

    /// The finest cascade that holds `p`, and the place in it. The shader's lookup chooses the same
    /// (it blends towards the next cascade near the edge).
    pub fn locate(&self, p: [f64; 3]) -> Option<Located> {
        let a = dot(p, self.right.map(f64::from));
        let b = dot(p, self.up.map(f64::from));
        (0..self.cascades as usize).find_map(|k| {
            let half = f64::from(self.halves[k]);
            let u = (a - f64::from(self.centres[k][0])) / half;
            let v = (b - f64::from(self.centres[k][1])) / half;
            (u.abs() < 1.0 && v.abs() < 1.0).then_some(Located {
                cascade: k as u32,
                u: u as f32,
                v: v as f32,
            })
        })
    }
}

/// What a frame fills of the map.
#[derive(Clone, Debug, PartialEq)]
pub struct FillStep {
    /// The rows of the generation being filled that this frame fills: the cascade of row `r` is
    /// `r / size` and its line in the cascade `r % size`.
    pub rows: Range<u32>,
    /// The generation being filled, and the texture slot (0 or 1) it is in.
    pub building: Geometry,
    pub build_slot: usize,
    /// The generation that is read this frame and its slot, if one has been filled.
    pub live: Option<(Geometry, usize)>,
}

/// The schedule of the fill: one generation filled over `fill_frames` frames and read from the
/// frame after its last row, while the next is begun.
#[derive(Debug, Default)]
pub struct FillSchedule {
    plan: Option<ShadowPlan>,
    row: u32,
    building: Option<Geometry>,
    build_slot: usize,
    live: Option<(Geometry, usize)>,
    /// The generation filled by the last frame is the live one from the next.
    complete: bool,
    /// Half sides in place of the plan's, for tests (see [`Geometry::with_halves`]).
    halves: Option<[f32; MAX_CASCADES]>,
    /// The next step fills the whole generation and reads it in the same frame (see
    /// [`FillSchedule::reset_whole`]).
    whole: bool,
}

impl FillSchedule {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets every generation (the clouds are off, or the plan changed). The half sides that a
    /// test set are kept.
    pub fn reset(&mut self) {
        *self = Self {
            halves: self.halves,
            ..Self::default()
        };
    }

    /// Forgets every generation and has the next frame fill a whole one and read it at once (the
    /// map is filled before the lit image reads it, in the frame's own commands): a frame after
    /// this one is of its own time and place, and of no frames before it.
    pub fn reset_whole(&mut self) {
        self.reset();
        self.whole = true;
    }

    /// Has the next generations' cascades cover `halves` (metres, half a side) in place of the
    /// plan's: for tests of the map at the scale of a patch of floor. `None` is the plan's.
    pub fn set_halves(&mut self, halves: Option<[f32; MAX_CASCADES]>) {
        if self.halves != halves {
            self.halves = halves;
            self.reset();
        }
    }

    /// Plans a frame: the rows to fill and the generations to fill and to read, for the camera at
    /// `camera` and the key light towards `light`.
    pub fn step(&mut self, plan: ShadowPlan, camera: [f64; 3], light: [f64; 3]) -> FillStep {
        // Another size or number of cascades is another map; a generation spread over more or fewer
        // frames (the measured fill, `ShadowPlan::with_measured`) goes on with the rows it has.
        if self
            .plan
            .is_none_or(|p| (p.size, p.cascades) != (plan.size, plan.cascades))
        {
            let whole = self.whole;
            self.reset();
            self.whole = whole;
        }
        self.plan = Some(plan);
        if self.complete {
            self.live = self.building.take().map(|g| (g, self.build_slot));
            self.build_slot = 1 - self.build_slot;
            self.row = 0;
            self.complete = false;
        }
        let building = *self.building.get_or_insert_with(|| match self.halves {
            Some(halves) => Geometry::with_halves(&plan, halves, camera, light),
            None => Geometry::new(&plan, camera, light),
        });
        if std::mem::take(&mut self.whole) {
            // The whole generation in this frame, read in it (the fill's pass comes before the reads).
            self.row = plan.total_rows();
            self.complete = true;
            return FillStep {
                rows: 0..plan.total_rows(),
                building,
                build_slot: self.build_slot,
                live: Some((building, self.build_slot)),
            };
        }
        let start = self.row;
        let end = (start + plan.rows_per_frame()).min(plan.total_rows());
        self.row = end;
        self.complete = end >= plan.total_rows();
        FillStep {
            rows: start..end,
            building,
            build_slot: self.build_slot,
            live: self.live,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_with_the_planet_between_it_and_the_light_is_behind_it() {
        let r = 6.4e6_f32;
        let up = [0.0, 0.0, 1.0];
        let on_the_surface = [0.0, 0.0, r + 100.0];
        // The light overhead, on the horizon, a little below it, and straight below.
        assert!(!light_is_behind_planet(on_the_surface, up, r));
        assert!(!light_is_behind_planet(on_the_surface, [1.0, 0.0, 0.0], r));
        let below = |deg: f32| [deg.to_radians().cos(), 0.0, -deg.to_radians().sin()];
        assert!(!light_is_behind_planet(on_the_surface, below(0.0), r));
        assert!(light_is_behind_planet(on_the_surface, below(0.5), r));
        assert!(light_is_behind_planet(on_the_surface, below(20.0), r));
        assert!(light_is_behind_planet(on_the_surface, [0.0, 0.0, -1.0], r));
        // A place high over the Planet, off to the side of the line through its centre, sees the
        // light past the limb even from behind the plane.
        assert!(!light_is_behind_planet(
            [2.0 * r, 0.0, -0.1 * r],
            [0.0, 0.0, -1.0],
            r
        ));
    }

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
    fn the_floor_is_one_256_squared_cascade() {
        let floor = ShadowPlan::FLOOR;
        assert_eq!((floor.size, floor.cascades), (256, 1));
        assert_eq!(floor.halves()[0], FLOOR_HALF_M);
        assert_eq!(floor.halves()[1], 0.0);
        // 256² texels of 16 bytes, two generations: 2 MiB.
        assert_eq!(floor.bytes(), 2 * 256 * 256 * 16);
    }

    #[test]
    fn the_plan_scales_with_the_machine_between_a_floor_and_a_ceiling() {
        // The low end, a big machine held to it, one with ray queries off and an adapter with none
        // are at the floor.
        assert_eq!(
            ShadowPlan::for_machine(&machine::Profile::LOW_END, true),
            ShadowPlan::FLOOR
        );
        assert_eq!(
            ShadowPlan::for_machine(&big().limited_to(machine::Profile::LOW_END), true),
            ShadowPlan::FLOOR
        );
        assert_eq!(
            ShadowPlan::for_machine(
                &machine::Profile {
                    ray_queries: false,
                    ..big()
                },
                true
            ),
            ShadowPlan::FLOOR
        );
        assert_eq!(ShadowPlan::for_machine(&big(), false), ShadowPlan::FLOOR);
        // A big machine is at the ceiling, a middling one in between: more than the floor, less
        // than the ceiling, and never past either.
        assert_eq!(ShadowPlan::for_machine(&big(), true), ShadowPlan::CEILING);
        let between = ShadowPlan::for_machine(&mid(), true);
        assert!(between.cascades > ShadowPlan::FLOOR.cascades);
        assert!(between.cascades < ShadowPlan::CEILING.cascades);
        for p in [ShadowPlan::FLOOR, between, ShadowPlan::CEILING] {
            assert!(p.size >= FLOOR_SIZE && p.size <= ShadowPlan::CEILING.size);
            assert!((1..=MAX_CASCADES as u32).contains(&p.cascades));
        }
    }

    #[test]
    fn the_ceiling_has_cascades_that_widen_and_a_finer_texel_than_the_floor() {
        let ceiling = ShadowPlan::CEILING;
        assert!(ceiling.cascades >= 2);
        let halves = ceiling.halves();
        for k in 1..ceiling.cascades as usize {
            assert_eq!(halves[k] / halves[k - 1], CASCADE_RATIO, "cascade {k}");
        }
        // Near the camera the ceiling's texel is a fraction of the floor's...
        assert!(ceiling.finest_texel_m() * 4.0 <= ShadowPlan::FLOOR.finest_texel_m());
        // ... and its outermost cascade reaches further.
        assert!(halves[ceiling.cascades as usize - 1] > FLOOR_HALF_M);
        // Memory at the ceiling: 3 cascades of 512², two generations, 24 MiB.
        assert_eq!(ceiling.bytes(), 2 * 512 * 512 * 3 * 16);
        assert!(ceiling.bytes() < 64 << 20);
    }

    #[test]
    fn a_generation_is_never_filled_at_once_on_any_plan() {
        for plan in [
            ShadowPlan::FLOOR,
            ShadowPlan::CEILING,
            ShadowPlan::for_machine(&mid(), true),
            ShadowPlan::FLOOR.with_measured(0.0),
            ShadowPlan::CEILING.with_measured(1e-9),
        ] {
            assert!(plan.fill_frames >= MIN_FILL_FRAMES, "{plan:?}");
            assert!(plan.rows_per_frame() > 0, "{plan:?}");
            assert!(plan.rows_per_frame() < plan.total_rows(), "{plan:?}");
            let frames = plan.total_rows().div_ceil(plan.rows_per_frame());
            assert!(frames >= MIN_FILL_FRAMES, "{plan:?}: {frames} frames");
        }
    }

    #[test]
    fn the_measured_fill_sets_the_frames_between_the_least_and_the_most() {
        let plan = ShadowPlan::CEILING;
        // A fill that fits the share takes the least frames; one of 1 ms takes ten; an absurd one
        // takes the most.
        assert_eq!(plan.with_measured(0.01).fill_frames, MIN_FILL_FRAMES);
        assert_eq!(plan.with_measured(1.0).fill_frames, 10);
        assert_eq!(plan.with_measured(1.0e6).fill_frames, MAX_FILL_FRAMES);
        // No measurement (not there yet, or not a number): the plan's own.
        assert_eq!(plan.with_measured(f64::NAN), plan);
        assert_eq!(plan.with_measured(-1.0), plan);
        // A slower machine spreads the same map over more frames, so each frame fills fewer rows.
        assert!(
            plan.with_measured(2.0).rows_per_frame() < plan.with_measured(0.5).rows_per_frame()
        );
    }

    #[test]
    fn the_rows_of_a_generation_are_each_filled_once() {
        let plan = ShadowPlan::CEILING;
        let mut schedule = FillSchedule::new();
        let mut covered = 0;
        let mut frames = 0;
        loop {
            let step = schedule.step(plan, [0.0, 320_000.0, 0.0], [0.3, 0.8, 0.5]);
            assert_eq!(step.rows.start, covered, "rows follow one another");
            covered = step.rows.end;
            frames += 1;
            if covered == plan.total_rows() {
                break;
            }
            assert!(frames < 100);
        }
        assert_eq!(frames, plan.total_rows().div_ceil(plan.rows_per_frame()));
    }

    #[test]
    fn after_a_whole_reset_the_first_step_fills_every_row_and_reads_what_it_filled() {
        let plan = ShadowPlan::FLOOR;
        let (at, light) = ([0.0, 320_000.0, 0.0], [0.3, 0.8, 0.5]);
        let mut schedule = FillSchedule::new();
        // Some frames of an old generation first.
        for _ in 0..3 {
            schedule.step(plan, at, light);
        }
        schedule.reset_whole();
        let first = schedule.step(plan, at, light);
        assert_eq!(first.rows, 0..plan.total_rows());
        assert_eq!(first.live, Some((first.building, first.build_slot)));
        // The next frames go on as ever: the generation just filled is read, the other is begun.
        let second = schedule.step(plan, at, light);
        assert_eq!(second.live.map(|(_, slot)| slot), Some(first.build_slot));
        assert_ne!(second.build_slot, first.build_slot);
        assert_eq!(second.rows.start, 0);
        assert!(second.rows.end < plan.total_rows());
        // And the whole fill is once.
        let mut again = FillSchedule::new();
        again.reset_whole();
        again.step(plan, at, light);
        again.step(plan, at, light);
        assert!(again.step(plan, at, light).rows.end < plan.total_rows());
    }

    #[test]
    fn a_change_of_the_frames_a_generation_takes_goes_on_with_its_rows_and_a_change_of_size_starts_over()
     {
        let at = [0.0, 320_000.0, 0.0];
        let light = [0.3, 0.8, 0.5];
        let plan = ShadowPlan::FLOOR;
        let mut schedule = FillSchedule::new();
        let first = schedule.step(plan, at, light);
        // The measured fill asks for more frames: the next rows follow the ones filled.
        let slower = plan.with_measured(2.0);
        assert!(slower.fill_frames > plan.fill_frames);
        let second = schedule.step(slower, at, light);
        assert_eq!(second.rows.start, first.rows.end);
        assert_eq!(second.building, first.building);
        // Another size is another map: the rows start again.
        let third = schedule.step(ShadowPlan::CEILING, at, light);
        assert_eq!(third.rows.start, 0);
        assert!(third.live.is_none());
    }

    #[test]
    fn a_generation_is_read_from_the_frame_after_its_last_row_and_the_slots_alternate() {
        let plan = ShadowPlan::FLOOR;
        let mut schedule = FillSchedule::new();
        let frames = plan.total_rows().div_ceil(plan.rows_per_frame());
        let mut slots = Vec::new();
        for n in 0..3 * frames {
            let step = schedule.step(plan, [0.0, 320_000.0, 0.0], [0.3, 0.8, 0.5]);
            if n < frames {
                assert!(step.live.is_none(), "frame {n}: nothing to read yet");
            } else {
                let (_, live_slot) = step.live.expect("a generation is live");
                assert_ne!(live_slot, step.build_slot, "never read what is written");
                slots.push((n, live_slot));
            }
        }
        // The slot read flips each generation.
        let first = slots[0].1;
        assert!(slots.iter().any(|&(_, s)| s != first));
    }

    #[test]
    fn the_map_scrolls_with_the_camera_a_generation_at_a_time_on_the_texel_grid() {
        let plan = ShadowPlan::FLOOR;
        let light = [0.3, 0.8, 0.5];
        let frames = plan.total_rows().div_ceil(plan.rows_per_frame());
        let mut schedule = FillSchedule::new();
        // The camera flies 2 km sideways while the generations are filled.
        let mut camera = [0.0, 320_000.0, 0.0];
        let mut last = None;
        for _ in 0..4 * frames {
            camera[0] += 2_000.0 / (4 * frames) as f64;
            let step = schedule.step(plan, camera, light);
            last = step.live.map(|(g, _)| g);
        }
        let live = last.expect("live");
        let home = Geometry::new(&plan, [0.0, 320_000.0, 0.0], light);
        // The live map's centre has followed (by up to two generations' flight), and sits on its
        // own texel grid.
        assert_ne!(live.centres[0], home.centres[0]);
        let texel = 2.0 * f64::from(live.halves[0]) / f64::from(plan.size);
        let on_grid = |c: f32| (f64::from(c) / texel - (f64::from(c) / texel).round()).abs() < 1e-3;
        assert!(on_grid(live.centres[0][0]) && on_grid(live.centres[0][1]));
        // The camera is inside the live map's finest cascade.
        assert_eq!(live.locate(camera).map(|l| l.cascade), Some(0));
    }

    #[test]
    fn a_still_camera_keeps_the_same_texel_grid_so_the_shadows_do_not_shimmer() {
        let plan = ShadowPlan::CEILING;
        let light = [0.3, 0.8, 0.5];
        let first = Geometry::new(&plan, [100.0, 320_000.0, 50.0], light);
        // A camera on the grid's own point, and one a fraction of a texel from it along the plane's
        // axis, get the same generation; one a texel and a half away gets the next.
        let texel = f64::from(plan.finest_texel_m());
        let at = |da: f64| {
            let [a, b] = first.centres[0].map(f64::from);
            let (r, u, l) = (
                first.right.map(f64::from),
                first.up.map(f64::from),
                first.light.map(f64::from),
            );
            [0, 1, 2].map(|i| r[i] * (a + da) + u[i] * b + l[i] * 1_000.0)
        };
        let same = Geometry::new(&plan, at(0.3 * texel), light);
        assert_eq!(first.centres[0], same.centres[0]);
        let next = Geometry::new(&plan, at(1.5 * texel), light);
        assert_ne!(first.centres[0], next.centres[0]);
    }

    #[test]
    fn the_planes_axes_are_a_frame_across_the_light_for_any_light() {
        let plan = ShadowPlan::CEILING;
        for light in [
            [0.3, 0.8, 0.5],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.0, 0.9999, 0.0141],
            [-0.7, 0.1, -0.7],
        ] {
            let g = Geometry::new(&plan, [0.0, 320_000.0, 0.0], light);
            let d = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| f64::from(a[i] * b[i])).sum::<f64>();
            assert!(d(g.light, g.right).abs() < 1e-5, "{light:?}");
            assert!(d(g.light, g.up).abs() < 1e-5, "{light:?}");
            assert!(d(g.right, g.up).abs() < 1e-5, "{light:?}");
            for v in [g.light, g.right, g.up] {
                assert!((d(v, v) - 1.0).abs() < 1e-5, "{light:?}: {v:?}");
            }
        }
    }

    #[test]
    fn a_place_is_in_the_finest_cascade_that_holds_it() {
        let plan = ShadowPlan::CEILING;
        let camera = [0.0, 320_000.0, 0.0];
        let g = Geometry::new(&plan, camera, [0.0, 1.0, 0.0]);
        // Straight overhead light: the plane is the ground's own, so offsets along the ground are
        // offsets in the plane.
        let at = |d: f64| [d, 320_000.0, 0.0];
        assert_eq!(g.locate(at(0.0)).map(|l| l.cascade), Some(0));
        assert_eq!(g.locate(at(2_900.0)).map(|l| l.cascade), Some(0));
        assert_eq!(g.locate(at(3_200.0)).map(|l| l.cascade), Some(1));
        assert_eq!(g.locate(at(13_000.0)).map(|l| l.cascade), Some(2));
        assert_eq!(g.locate(at(60_000.0)), None);
    }

    #[test]
    fn the_beer_depth_is_zero_above_the_front_and_grows_to_the_maximum_below_it() {
        let (front, mean, max) = (2_000.0, 0.01, 6.0);
        // Above the front (closer to the light): lit.
        assert_eq!(beer_od(front, mean, max, 2_500.0), 0.0);
        assert_eq!(beer_od(front, mean, max, front), 0.0);
        // Below it: the mean extinction over the way down...
        assert!((beer_od(front, mean, max, 1_800.0) - 2.0).abs() < 1e-5);
        // ... up to the optical depth of the whole cloud, however far down the ground is.
        assert_eq!(beer_od(front, mean, max, -10_000.0), max);
        // No cloud on the line: nothing at any depth.
        assert_eq!(beer_od(0.0, 0.0, 0.0, -5_000.0), 0.0);
    }
}
