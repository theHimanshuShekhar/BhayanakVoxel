//! **Kelp** (#532): tall strands from the bed to the surface of a cool sea over a rocky bed, 3 to
//! 8 m deep, their tops trailing along the surface. It is planted the way the seagrass is
//! (`seagrass.rs`): no sites, written with the ground of a brick into its water, and the columns'
//! ground is kept in the same cache (`blade_columns.rs`), so it adds no budget of its own.
//!
//! **A site** is a cell of the columns' lattice at [`SITE_LEVEL`] (1.6 m). It has a strand where
//! its ground is rock or gravel between [`SHALLOWEST`] and [`DEEPEST`] under the sea, the sea is
//! cool ([`COOL`]), it is in a bed (a smooth field of the columns, [`bed`]) and its hash meets the
//! bed's chance. A site is a clump of two strands from one holdfast; a strand is a stipe that
//! leans with the bed's current, blades from it, and a trail of fronds along the surface.
//!
//! **The levels.** 0: the whole strand. 1 and 2: the stipe and a thin trail, in Voxels of the
//! level, of fewer sites ([`KEEP`]), so that a coarse level holds about the volume of the fine
//! one. Up to [`TINT_LEVEL`]: no strands, the sea's surface over a bed takes [`KELP_WATER`] in
//! patches. Above that the sea is its own.
//!
//! **A weak machine draws less** at levels 1 and 2 only ([`Planet::with_kelp_share`]): level 0,
//! which is what a player digs, is the same everywhere.
//!
//! The floats are `+ - * /`, `sqrt` and comparisons only (ADR 0003).

use brick_store::{
    BrickView, KELP_BLADE_MATERIAL, KELP_MATERIAL, KELP_WATER_MATERIAL, Material,
    SEA_PLANT_SHAPE_LEVELS,
};

use super::super::crystals::{cross, unit};
use super::super::*;
use super::blade_columns::{Columns, Eval, Key, TILE, Tile};
use super::blades::{Mark, apply, meets, part};
use super::seagrass::value;

/// The Material of the sea over a kelp bed too far to have its strands (`materials.toml`).
pub const KELP_WATER: Material = KELP_WATER_MATERIAL;

/// The depths of sea that kelp stands in, in Voxels: 3 m to 8 m.
pub(in crate::planet) const SHALLOWEST: f64 = 3.0 * VOXELS_PER_METRE;
pub(in crate::planet) const DEEPEST: f64 = 8.0 * VOXELS_PER_METRE;
/// The sea that has kelp, coldest and warmest, in degrees Celsius: colder has ice, warmer has the
/// seagrass.
const COOL: (f64, f64) = (2.0, 16.0);
/// The lattice of the sites: cells of 2^5 Voxels, 1.6 m.
const SITE_LEVEL: usize = 5;
/// The share of the sites in the middle of a bed that have a strand.
const CHANCE: f64 = 0.55;
/// The beds: the cells of the field's two octaves, in columns (25.6 m and 6.4 m), the value from
/// which a column is in a bed and the one from which the bed is full.
const BED_CELLS: (i32, i32) = (512, 128);
const BED_FROM: f64 = 0.53;
const BED_FULL: f64 = 0.66;
/// The value of the field from which a far column's sea is tinted, and the share of the patches
/// (cells of 1.6 m) within it that are.
const TINT_FROM: f64 = 0.57;
const PATCH_CELL: i32 = 32;
const PATCH_FROM: f64 = 0.5;
/// The coarsest level whose sea is tinted: Voxels of 3.2 m.
const TINT_LEVEL: usize = 6;
/// The share of the strands that levels 0, 1 and 2 have, on a machine that has the whole share.
const KEEP: [f64; SEA_PLANT_SHAPE_LEVELS + 1] = [1.0, 0.85, 0.2];
/// How far a stipe leans with the current at the surface, and wavers about its line, in Voxels.
const DRIFT: f64 = 24.0;
const WAVER: f64 = 1.5;
/// Voxels of height between two turns of a stipe's waver.
const KNOT: f64 = 16.0;
/// Voxels of height between two blades of a stipe.
const BLADE_EVERY: f64 = 4.0;
/// The shortest and the longest blade, and trail along the surface, in Voxels.
const BLADE: (u64, u64) = (8, 14);
const TRAIL: (u64, u64) = (20, 36);
/// The stipes of a site: a clump from one holdfast, the second this far from the first at most
/// along each axis, in Voxels. It stands on the first's ground, so it starts [`FOOT`] under it, for
/// where the bed falls away (what is in the ground is not drawn).
const STIPES: u64 = 2;
const CLUMP: f64 = 9.0;
const FOOT: f64 = 2.0;
/// How far to the side of its site's line a strand can be, in Voxels.
pub(in crate::planet) const ACROSS: f64 = DRIFT + WAVER + TRAIL.1 as f64 + 1.5 * CLUMP + 4.0;
/// The cells of the current's direction, in columns: 51 m.
const FLOW_CELL: i32 = 1024;
const SALT: u64 = 0x6b65_6c70_5f73_0532;

/// The Materials of a bed that holds kelp: rock and gravel.
const HARD: [Material; 8] = [
    Material(1),
    GRAVEL,
    SANDSTONE,
    LIMESTONE,
    SHALE,
    GRANITE,
    BASALT,
    DEEP_ROCK,
];

/// The scene memory that kelp may take, floor and ceiling, in bytes (#532's worst case on the
/// low-end reference and on a 24 GB card).
pub const KELP_MEMORY: (u64, u64) = (75 * machine::MIB, 175 * machine::MIB);

/// The field of the beds at `column` (in columns of level 0) of `face`: the same at every level.
fn bed(seed: u64, face: i32, column: [i32; 2]) -> f64 {
    0.65 * value(seed ^ 2, face, column, BED_CELLS.0)
        + 0.35 * value(seed ^ 3, face, column, BED_CELLS.1)
}

/// The Voxels of one level of the box of `n` cubed of them whose first middle is `first`.
struct Canvas {
    first: [f64; 3],
    n: usize,
    w: f64,
    marks: Vec<Mark>,
}

impl Canvas {
    /// Marks the Voxel that `point` is in, if it is in the box: it takes the place of water.
    fn plot(&mut self, point: [f64; 3], material: Material) {
        let offset = (self.w - 1.0) / 2.0;
        // `w` is a power of two, so this is exactly the division by it.
        let per = 1.0 / self.w;
        let mut at = 0;
        for a in (0..3).rev() {
            let middle = f64::from(crate::round_i32((point[a] - offset) * per)) * self.w + offset;
            let c = (middle - self.first[a]) * per;
            if !(0.0..self.n as f64).contains(&c) {
                return;
            }
            at = at * self.n + c as usize;
        }
        self.marks.push(Mark {
            at,
            material,
            on: Some(WATER),
        });
    }
}

/// One strand: its site's way up, the radius of its bed, its hash, the flat axes across it and the
/// way the current takes it.
struct Strand {
    up: [f64; 3],
    bed: f64,
    hash: u64,
    east: [f64; 3],
    north: [f64; 3],
    flow: [f64; 2],
    /// Where its foot is from its site's line, east and north.
    foot: [f64; 2],
    /// How far under the site's ground it starts.
    under: f64,
}

/// How far `at` is from the segment from `from` along the unit `way` for `long`, squared.
fn off_segment(at: [f64; 2], from: [f64; 2], way: [f64; 2], long: f64) -> f64 {
    let d = [at[0] - from[0], at[1] - from[1]];
    let t = (d[0] * way[0] + d[1] * way[1]).clamp(0.0, long);
    let off = [d[0] - way[0] * t, d[1] - way[1] * t];
    off[0] * off[0] + off[1] * off[1]
}

impl Strand {
    /// A random word of the strand's part `k`.
    fn word(&self, k: u64) -> u64 {
        crate::hash(self.hash ^ SALT, [k as i32, (k >> 32) as i32, 0])
    }

    /// The point `z` Voxels over the bed on the stipe's line, moved `east` and `north` Voxels,
    /// at the radius `radius`.
    fn point(&self, radius: f64, [east, north]: [f64; 2]) -> [f64; 3] {
        let (east, north) = (self.foot[0] + east, self.foot[1] + north);
        [0, 1, 2].map(|a| self.up[a] * radius + self.east[a] * east + self.north[a] * north)
    }

    /// Where the stipe of height `height` is across its site's line, `z` Voxels over the bed.
    fn stipe(&self, z: f64, height: f64) -> [f64; 2] {
        let knot = (z / KNOT).floor();
        let t = z / KNOT - knot;
        let turn = |k: f64| {
            let h = self.word(k as u64);
            [part(h, 0), part(h, 16)].map(|p| (2.0 * p - 1.0) * WAVER)
        };
        let (from, to) = (turn(knot), turn(knot + 1.0));
        let lean = DRIFT * (z / height) * (z / height);
        [0, 1].map(|a| from[a] + (to[a] - from[a]) * t + self.flow[a] * lean)
    }

    /// Draws the strand into `canvas`, whose box is within `half` of `centre` and reaches from
    /// radius `low` to `high`, under the sea of radius `sea`: at level 0 (`fine`) the stipe, its
    /// blades and the trail, above it the stipe and a narrow trail.
    fn draw(
        &self,
        canvas: &mut Canvas,
        sea: f64,
        (centre, half): ([f64; 3], f64),
        (low, high): (f64, f64),
        fine: bool,
    ) {
        let w = canvas.w;
        let height = sea - 1.0 - self.bed;
        // The box's middle across the strand's axes, from its foot: a part of the strand that is
        // farther off than this marks nothing, and is not walked.
        let flat = |axis: [f64; 3]| (0..3).map(|a| centre[a] * axis[a]).sum::<f64>();
        let middle = [
            flat(self.east) - self.foot[0],
            flat(self.north) - self.foot[1],
        ];
        let near = |from: [f64; 2], long: f64, width: f64| {
            let reach = half + width + w + 2.0;
            off_segment(middle, from, self.flow, long) <= reach * reach
        };
        let side_of = if fine { BLADE.1 as f64 + 1.0 } else { 0.0 };
        if near([0.0, 0.0], DRIFT, WAVER + side_of) {
            self.draw_stipe(canvas, height, (low, high), fine);
        }
        // The trail lies in the top of the water.
        if high < sea - 2.0 * w - 2.0 || low > sea + w {
            return;
        }
        let top = self.stipe(height, height);
        let h = self.word(2 << 32);
        let long = TRAIL.0 + h % (TRAIL.1 - TRAIL.0 + 1);
        // A frond goes out 6 and along 3.6.
        if !near(top, long as f64, 7.0) {
            return;
        }
        let side = [-self.flow[1], self.flow[0]];
        let mut s = 0.0;
        while s <= long as f64 {
            let h = self.word((3 << 32) + (s / w) as u64);
            let weave = (2.0 * part(h, 32) - 1.0) * 0.7;
            let at = [0, 1].map(|a| top[a] + self.flow[a] * s + side[a] * weave);
            // Two radii: the top water Voxel is under one of them wherever the sea's staircase is.
            for depth in [0.3, 1.1] {
                let radius = sea - depth * w.max(1.0);
                canvas.plot(self.point(radius, at), KELP_BLADE_MATERIAL);
                if !fine {
                    // Level 1 is two Voxels wide, about the fine trail's middle.
                    if w < 4.0 {
                        let beside = [0, 1].map(|a| at[a] + side[a] * w);
                        canvas.plot(self.point(radius, beside), KELP_BLADE_MATERIAL);
                    }
                    continue;
                }
                for (j, way) in [-1.0, 1.0].into_iter().enumerate() {
                    let beside = [0, 1].map(|a| at[a] + side[a] * way);
                    canvas.plot(self.point(radius, beside), KELP_BLADE_MATERIAL);
                    // A ragged edge, and a frond out to the side now and then.
                    if part(h, 16 * j as u32) < 0.5 {
                        let edge = [0, 1].map(|a| at[a] + side[a] * 2.0 * way);
                        canvas.plot(self.point(radius, edge), KELP_BLADE_MATERIAL);
                    }
                    if (s as u64 + 3 * j as u64).is_multiple_of(5) {
                        for out in 2..7 {
                            let out = f64::from(out);
                            for along in [0.0, 1.0] {
                                let frond = [0, 1].map(|a| {
                                    at[a] + side[a] * way * out + self.flow[a] * (0.6 * out + along)
                                });
                                canvas.plot(self.point(radius, frond), KELP_BLADE_MATERIAL);
                            }
                        }
                    }
                }
            }
            s += w;
        }
    }

    /// The stipe of height `height` and, at level 0, its blades, in the radii `low` to `high`.
    fn draw_stipe(&self, canvas: &mut Canvas, height: f64, (low, high): (f64, f64), fine: bool) {
        let w = canvas.w;
        // Only the part of the stipe whose Voxels can be the box's (a blade rises 6 over its root).
        let from = ((low - self.bed - 8.0 - w) / w)
            .floor()
            .max(-(self.under / w).floor());
        let to = ((high - self.bed + w) / w).ceil().min((height / w).ceil());
        let mut k = from;
        while k <= to {
            let z = (k * w).min(height);
            let at = self.stipe(z.max(0.0), height);
            canvas.plot(self.point(self.bed + z, at), KELP_MATERIAL);
            k += 1.0;
        }
        if !fine {
            return;
        }
        const WAYS: [[f64; 2]; 8] = [
            [1.0, 0.0],
            [0.7, 0.7],
            [0.0, 1.0],
            [-0.7, 0.7],
            [-1.0, 0.0],
            [-0.7, -0.7],
            [0.0, -1.0],
            [0.7, -0.7],
        ];
        let first = ((low - self.bed - 8.0) / BLADE_EVERY).floor().max(1.0);
        let mut k = first;
        loop {
            let z = k * BLADE_EVERY;
            if z > height - 4.0 || self.bed + z > high + 1.0 {
                break;
            }
            let h = self.word((1 << 32) + k as u64);
            let way = WAYS[(h % 8) as usize];
            let long = BLADE.0 + (h >> 8) % (BLADE.1 - BLADE.0 + 1);
            let root = self.stipe(z, height);
            for s in 1..=long {
                let s_f = s as f64;
                let at = [0, 1].map(|a| root[a] + way[a] * s_f);
                let radius = self.bed + z + 0.4 * s_f;
                canvas.plot(self.point(radius, at), KELP_BLADE_MATERIAL);
                // Narrow at the root and the tip, three wide between.
                if s > 2 && s < long - 1 {
                    for edge in [-1.0, 1.0] {
                        let beside = [at[0] - way[1] * edge, at[1] + way[0] * edge];
                        canvas.plot(self.point(radius, beside), KELP_BLADE_MATERIAL);
                    }
                }
            }
            k += 1.0;
        }
    }
}

impl Planet {
    /// The scene memory that a machine with `profile` gives kelp, from [`KELP_MEMORY`]'s floor on
    /// the low-end reference to its ceiling: a 64th of the video memory where it is known.
    pub fn kelp_memory_for(profile: &machine::Profile) -> u64 {
        let (floor, ceiling) = KELP_MEMORY;
        match profile.video_memory {
            Some(video) => (video / 64).clamp(floor, ceiling),
            None if profile.is_low_end() => floor,
            None => ceiling,
        }
    }

    /// The share of the far strands (levels 1 and 2) that a machine with `profile` draws.
    pub fn kelp_share_for(profile: &machine::Profile) -> f64 {
        Planet::kelp_memory_for(profile) as f64 / KELP_MEMORY.1 as f64
    }

    /// This Planet with `share` of the far strands of kelp (levels 1 and 2): the client sizes it
    /// from its machine ([`Planet::kelp_share_for`]); the default is all of them.
    pub fn with_kelp_share(mut self, share: f64) -> Planet {
        self.kelp_share = share.clamp(0.0, 1.0);
        self
    }

    /// Writes the kelp of the brick at `coord` of mip `level` into `brick`: strands in its water
    /// up to [`SEA_PLANT_SHAPE_LEVELS`], the tint of the sea's surface up to [`TINT_LEVEL`].
    pub(in crate::planet) fn grow_kelp(&self, level: usize, coord: BrickCoord, brick: &mut Brick) {
        if !self.blades_on() || level > TINT_LEVEL {
            return;
        }
        // Kelp takes water only.
        match brick.view() {
            BrickView::Air => return,
            BrickView::Solid(m) if m != WATER => return,
            _ => {}
        }
        let samples = Samples::new(level, coord);
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        if !self.kelp_in_box(level, &corners, samples.radii()) {
            return;
        }
        let marks = self.kelp_marks(Columns::of_machine(), level, samples.corner([0; 3]), 8);
        apply(marks, brick);
    }

    /// Whether kelp of `level` can be in the box of `corners`, between `near` and `far` from the
    /// centre: never `false` where a Voxel of it is.
    pub(in crate::planet) fn kelp_in_box(
        &self,
        level: usize,
        corners: &[[f64; 3]; 8],
        (near, far): (f64, f64),
    ) -> bool {
        if !self.blades_on() {
            return false;
        }
        let sea = self.shape.sea;
        let w = f64::from(1u32 << level);
        let slack = 2.0 * w + SLACK;
        if far < sea - DEEPEST - slack || near > sea + slack {
            return false;
        }
        // A strand lies to the side of its site: the ground that can plant one here is wider than
        // the box.
        let wide: [[f64; 3]; 8] = std::array::from_fn(|i| {
            let side = [i & 1, i >> 1 & 1, i >> 2];
            std::array::from_fn(|a| corners[i][a] + if side[a] == 0 { -ACROSS } else { ACROSS })
        });
        let (low, high) = self.ground_range_loose(&wide, 1.0);
        if low > -SHALLOWEST || high < -DEEPEST {
            return false;
        }
        let middle: [f64; 3] = std::array::from_fn(|a| (corners[0][a] + corners[7][a]) / 2.0);
        let Some(up) = unit(middle) else {
            return false;
        };
        // The temperature changes by less than this over a brick.
        let temperature = self.map.fields_and_blend_at(up).1.temperature;
        (COOL.0 - 2.0..=COOL.1 + 2.0).contains(&temperature)
    }

    /// The Material that the kelp gives the Voxel of `level` at `point`, where the rest leaves
    /// `now`: `now` where there is none.
    pub(in crate::planet) fn kelp_at(
        &self,
        level: usize,
        point: [f64; 3],
        now: Option<Material>,
    ) -> Option<Material> {
        if !self.blades_on() || level > TINT_LEVEL || now != Some(WATER) {
            return now;
        }
        let size = f64::from(1u32 << level);
        let sea = self.shape.sea;
        let radius = distance(point);
        if radius > sea + size || radius < sea - DEEPEST - 2.0 * size {
            return now;
        }
        self.kelp_marks(Columns::of_machine(), level, point, 1)
            .first()
            .map_or(now, |mark| Some(mark.material))
    }

    /// What the kelp does to the box of `n` cubed Voxels of `level`, the middle of the first at
    /// `first`, in the order of the sites.
    fn kelp_marks(&self, columns: &Columns, level: usize, first: [f64; 3], n: usize) -> Vec<Mark> {
        let w = f64::from(1u32 << level);
        let span = (n - 1) as f64 * w / 2.0;
        let centre = first.map(|c| c + span);
        let half = (span + w / 2.0) * 3f64.sqrt();
        let radius = distance(centre);
        let mut canvas = Canvas {
            first,
            n,
            w,
            marks: Vec::new(),
        };
        let seed = self.map.seed() ^ SALT;
        let sea = self.shape.sea;
        let tint = level > SEA_PLANT_SHAPE_LEVELS;
        // The sites of the strands, or the columns of the level for the tint.
        let lattice = if tint { level } else { SITE_LEVEL };
        let cell = f64::from(1u32 << lattice);
        // How far a site's line may be from the box's middle and still mark it.
        let reach = half + if tint { 1.5 * w + 1.0 } else { ACROSS + w };
        let keep = if tint {
            2.0
        } else {
            let share = if level == 0 { 1.0 } else { self.kelp_share };
            CHANCE * KEEP[level] * share
        };
        let mut tiles: Vec<([i32; 3], Arc<Tile>)> = Vec::new();
        let mut cache = detail::Cache::default();
        let near = (reach, reach + 2.0 * cell);
        self.lattice_near(
            lattice,
            centre,
            near,
            (SALT, keep),
            |face, at, column, h, up| {
                // The fields first: most sites are in no bed, and need not find their ground.
                let field = bed(seed, face, column);
                if tint {
                    if field <= TINT_FROM
                        || value(seed ^ 7, face, column, PATCH_CELL) <= PATCH_FROM
                        || !meets(
                            up,
                            centre.map(|c| c - span - w / 2.0),
                            centre.map(|c| c + span + w / 2.0),
                        )
                    {
                        return;
                    }
                } else {
                    let full = ((field - BED_FROM) / (BED_FULL - BED_FROM)).clamp(0.0, 1.0);
                    if part(h, 0) >= keep * full {
                        return;
                    }
                }
                let tile = [face, at[0].div_euclid(TILE), at[1].div_euclid(TILE)];
                let held = match tiles.iter().position(|(held, _)| *held == tile) {
                    Some(held) => held,
                    None => {
                        let key = Key {
                            planet: self.caves.id() ^ SALT,
                            density: 0,
                            level: lattice as u32,
                            face,
                            tile: [tile[1], tile[2]],
                        };
                        tiles.push((tile, columns.tile(key)));
                        tiles.len() - 1
                    }
                };
                let eval = tiles[held]
                    .1
                    .column(at, || self.kelp_ground(up, &mut cache));
                let Some(eval) = eval else {
                    return;
                };
                if tint {
                    for depth in [0.25, 0.75] {
                        canvas.plot(up.map(|u| u * (sea - depth * w)), KELP_WATER);
                    }
                    return;
                }
                let across = if up[0].abs() < 0.5 {
                    [1.0, 0.0, 0.0]
                } else {
                    [0.0, 1.0, 0.0]
                };
                let Some(east) = unit(cross(up, across)) else {
                    return;
                };
                // The current is one over tens of metres, each strand a little off it.
                let flow = [4, 5].map(|k| {
                    value(seed ^ k, face, column, FLOW_CELL) - 0.5
                        + 0.15 * (part(h, 8 * k as u32) - 0.5)
                });
                let long = (flow[0] * flow[0] + flow[1] * flow[1]).sqrt();
                let flow = if long > 1e-6 {
                    flow.map(|f| f / long)
                } else {
                    [1.0, 0.0]
                };
                let north = cross(up, east);
                for stipe in 0..STIPES {
                    let hash = match stipe {
                        0 => h,
                        _ => crate::hash(h ^ SALT, [stipe as i32, 1, 0]),
                    };
                    let (foot, under) = match stipe {
                        0 => ([0.0, 0.0], 0.0),
                        _ => ([8, 24].map(|k| (2.0 * part(hash, k) - 1.0) * CLUMP), FOOT),
                    };
                    let strand = Strand {
                        up,
                        bed: eval.radius,
                        hash,
                        east,
                        north,
                        flow,
                        foot,
                        under,
                    };
                    strand.draw(
                        &mut canvas,
                        sea,
                        (centre, half),
                        (radius - half, radius + half),
                        level == 0,
                    );
                }
            },
        );
        canvas.marks
    }

    /// What the ground gives the site whose way up is `up`, if kelp can hold to it: a function of
    /// the site alone.
    fn kelp_ground(&self, up: [f64; 3], cache: &mut detail::Cache) -> Option<Eval> {
        // The rivers kept from the last column would move this one's height in its last digits.
        cache.forget_near();
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        if !(COOL.0..=COOL.1).contains(&blend.temperature) {
            return None;
        }
        let (relief, steepening) = self.relief_and_steepening(up, 1.0, fields, 1.0, cache);
        let height = fields.elevation + relief.offset;
        if !(-DEEPEST..=-SHALLOWEST).contains(&height) || relief.water > height {
            return None;
        }
        let radius = self.shape.sea + height;
        let mut ground = Column::new(
            &blend,
            &self.mixer,
            self,
            up.map(|u| u * radius),
            radius,
            1.0,
            height,
            relief.bank,
            None,
            cache,
        );
        ground.steepening = steepening;
        let held = ground.material(0.5);
        HARD.contains(&held).then_some(Eval {
            radius,
            height: 0,
            body: KELP_MATERIAL,
            tip: KELP_BLADE_MATERIAL,
            surface: held,
            hardy: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planet::tests::planet;
    use std::sync::OnceLock;

    /// A dense Planet, whatever the machine that runs the tests.
    fn full() -> Planet {
        planet().clone().with_cover_density(1.0)
    }

    fn unit_of(d: [f64; 3]) -> [f64; 3] {
        unit(d).expect("a direction")
    }

    fn strand_voxels(brick: &Brick) -> usize {
        voxels(brick).filter(|&(_, m)| is_strand(m)).count()
    }

    fn is_strand(material: Option<Material>) -> bool {
        matches!(material, Some(KELP_MATERIAL | KELP_BLADE_MATERIAL))
    }

    fn voxels(brick: &Brick) -> impl Iterator<Item = ([u8; 3], Option<Material>)> {
        (0..512usize).map(|k| {
            let local = [k & 7, k >> 3 & 7, k >> 6].map(|v| v as u8);
            (local, brick.get(local))
        })
    }

    fn make(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            planet.brick(coord)
        } else {
            planet.coarse_brick(level, coord)
        }
    }

    /// The bricks of `level` that hold the box of `side` Voxels around the water over `up`, from
    /// the bed to the surface.
    fn block(planet: &Planet, level: usize, up: [f64; 3], side: f64) -> Vec<BrickCoord> {
        let sea = planet.shape.sea;
        let ground = sea + planet.ground_height(up.map(|u| u * sea));
        let at = up.map(|u| u * (ground + sea) / 2.0);
        let half = side.max(sea - ground) / 2.0;
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = at.map(|c| ((c - half) / width).floor() as i32);
        let high = at.map(|c| ((c + half) / width).floor() as i32);
        let mut out = Vec::new();
        for z in low[2]..=high[2] {
            for y in low[1]..=high[1] {
                for x in low[0]..=high[0] {
                    out.push(BrickCoord([x, y, z]));
                }
            }
        }
        out
    }

    /// Ways up to kelp beds of the test Planet: found between a land texel and the sea texel
    /// beside it, 5 m down.
    fn beds() -> &'static [[f64; 3]] {
        static BEDS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
        BEDS.get_or_init(|| {
            let full = full();
            let map = full.map();
            let height = |up: [f64; 3]| full.ground_height(up.map(|u| u * full.shape.sea));
            let mut found: Vec<[f64; 3]> = Vec::new();
            let mut cache = detail::Cache::default();
            for face in 0..6 {
                for j in 1..map.size() - 1 {
                    for i in 1..map.size() - 1 {
                        let (here, next) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                        if (here.elevation < 0) == (next.elevation < 0) {
                            continue;
                        }
                        let mut a = unit_of(map.texel_direction(face, i, j));
                        let mut b = unit_of(map.texel_direction(face, i + 1, j));
                        let temperature = map.fields_and_blend_at(a).1.temperature;
                        if !(COOL.0 + 1.0..COOL.1 - 1.0).contains(&temperature) {
                            continue;
                        }
                        if here.elevation < 0 {
                            std::mem::swap(&mut a, &mut b);
                        }
                        for _ in 0..30 {
                            let middle = unit_of(std::array::from_fn(|k| (a[k] + b[k]) / 2.0));
                            if height(middle) > -5.0 * VOXELS_PER_METRE {
                                a = middle;
                            } else {
                                b = middle;
                            }
                        }
                        if full.kelp_ground(b, &mut cache).is_none() {
                            continue;
                        }
                        let count: usize = block(&full, 0, b, 64.0)
                            .iter()
                            .map(|&c| strand_voxels(&full.brick(c)))
                            .sum();
                        if count > 100 {
                            found.push(b);
                            if found.len() == 3 {
                                return found;
                            }
                        }
                    }
                }
            }
            found
        })
    }

    #[test]
    fn strands_take_the_place_of_water_over_rock_three_to_eight_metres_deep() {
        let full = full();
        let bare = full.clone().without_blades();
        let sea = full.shape.sea;
        assert_eq!(beds().len(), 3, "the test Planet has kelp beds");
        let (mut count, mut tops) = (0, 0);
        for &up in beds() {
            for coord in block(&full, 0, up, 64.0) {
                let (with, without) = (full.brick(coord), bare.brick(coord));
                let samples = Samples::new(0, coord);
                for (local, material) in voxels(&with) {
                    let was = without.get(local);
                    if material == was {
                        continue;
                    }
                    count += 1;
                    assert_eq!(was, Some(WATER));
                    assert!(is_strand(material), "{material:?}");
                    let radius = distance(samples.at(local));
                    // Under the sea, and not deeper than the deepest bed.
                    assert!(radius <= sea + 1.0, "{} over the sea", radius - sea);
                    assert!(radius >= sea - DEEPEST - 3.0, "{} down", sea - radius);
                    tops += usize::from(radius > sea - 3.0);
                }
            }
        }
        assert!(count > 500, "{count} Voxels of kelp");
        assert!(tops > 30, "{tops} Voxels at the surface");
    }

    #[test]
    fn a_strand_rises_from_the_bed_to_the_surface() {
        // Every Voxel of level 0 that a stipe takes, from bed to surface, at one bed.
        let full = full();
        let sea = full.shape.sea;
        let up = beds()[0];
        let ground = sea + full.ground_height(up.map(|u| u * sea));
        let mut lowest = f64::INFINITY;
        let mut highest = f64::NEG_INFINITY;
        for coord in block(&full, 0, up, 96.0) {
            let brick = full.brick(coord);
            let samples = Samples::new(0, coord);
            for (local, material) in voxels(&brick) {
                if material == Some(KELP_MATERIAL) {
                    let radius = distance(samples.at(local));
                    lowest = lowest.min(radius);
                    highest = highest.max(radius);
                }
            }
        }
        assert!(lowest < ground + 20.0, "{} over the bed", lowest - ground);
        assert!(highest > sea - 4.0, "{} under the sea", sea - highest);
    }

    #[test]
    fn a_brick_of_strands_keeps_within_its_shape_budget() {
        // Kelp is cheap in Voxels and dear in bricks (docs/plants/kinds.md, section 8): no brick
        // of it is more than a quarter full.
        let full = full();
        let mut bricks = 0;
        for &up in beds() {
            for coord in block(&full, 0, up, 64.0) {
                let count = strand_voxels(&full.brick(coord));
                assert!(count <= 128, "{count} Voxels in a brick");
                bricks += usize::from(count > 0);
            }
        }
        assert!(bricks > 20, "{bricks}");
    }

    #[test]
    fn strands_to_level_2_then_tinted_water_to_level_6_then_the_water_alone() {
        let full = full();
        let up = beds()[0];
        for level in 0..=TINT_LEVEL + 2 {
            let side = 64.0 * f64::from(1u32 << level.min(6));
            let (mut strands, mut tint) = (0, 0);
            for coord in block(&full, level, up, side) {
                let brick = make(&full, level, coord);
                strands += strand_voxels(&brick);
                tint += voxels(&brick)
                    .filter(|&(_, m)| m == Some(KELP_WATER))
                    .count();
            }
            assert_eq!(
                strands > 0,
                level <= SEA_PLANT_SHAPE_LEVELS,
                "level {level}"
            );
            assert_eq!(
                tint > 0,
                level > SEA_PLANT_SHAPE_LEVELS && level <= TINT_LEVEL,
                "level {level}: {tint}"
            );
        }
    }

    #[test]
    fn a_coarse_level_keeps_about_the_volume_of_the_strands() {
        let full = full();
        let mut volume = [0.0; 3];
        for &up in beds() {
            // Over 12.8 m, past the sides of which a strand crosses as often in as out.
            for (level, total) in volume.iter_mut().enumerate() {
                let count: usize = block(&full, level, up, 256.0)
                    .iter()
                    .map(|&c| strand_voxels(&make(&full, level, c)))
                    .sum();
                *total += count as f64 * f64::from(1u32 << (3 * level));
            }
        }
        println!("kelp volume in level-0 Voxels, levels 0 to 2: {volume:?}");
        for level in [1, 2] {
            let share = volume[level] / volume[0];
            assert!((0.5..=2.0).contains(&share), "level {level}: {share}");
        }
    }

    #[test]
    fn the_point_and_the_brick_agree_and_a_small_machine_draws_fewer_far_strands() {
        let full = full();
        let thin = full.clone().with_kelp_share(0.4);
        let up = beds()[0];
        for level in [0, 1, 3] {
            let mut kelp = 0;
            for coord in block(&full, level, up, 48.0 * f64::from(1u32 << level)) {
                let brick = make(&full, level, coord);
                let samples = Samples::new(level, coord);
                for (local, material) in voxels(&brick) {
                    if is_strand(material) || material == Some(KELP_WATER) {
                        kelp += 1;
                        if kelp % 7 == 0 {
                            let point = samples.at(local);
                            assert_eq!(
                                full.kelp_at(level, point, Some(WATER)),
                                material,
                                "level {level} at {point:?}"
                            );
                        }
                    }
                }
                // Level 0 is the same on every machine, and the far levels are a subset.
                let less = make(&thin, level, coord);
                if level == 0 || level > SEA_PLANT_SHAPE_LEVELS {
                    assert_eq!(brick, less, "level {level}");
                } else {
                    for (local, material) in voxels(&less) {
                        assert!(!is_strand(material) || is_strand(brick.get(local)));
                    }
                }
            }
            assert!(kelp > 0, "level {level}");
        }
    }

    #[test]
    fn a_brick_with_kelp_may_have_sea_plants() {
        let full = full();
        let mut strands = 0;
        for &up in beds() {
            for level in [0, 1, 2] {
                for coord in block(&full, level, up, 64.0 * f64::from(1u32 << level)) {
                    if strand_voxels(&make(&full, level, coord)) > 0 {
                        strands += 1;
                        assert!(full.sea_plants_may_stand(level, coord), "{level} {coord:?}");
                        assert!(!full.clear_water(level, coord));
                    }
                }
            }
        }
        assert!(strands > 20, "{strands}");
    }

    #[test]
    fn the_memory_for_kelp_runs_from_the_floor_to_the_ceiling() {
        let floor = machine::Profile::LOW_END;
        assert_eq!(Planet::kelp_memory_for(&floor), KELP_MEMORY.0);
        assert!((Planet::kelp_share_for(&floor) - 75.0 / 175.0).abs() < 1e-12);
        let big = machine::Profile {
            threads: 32,
            memory: 64 * machine::GIB,
            video_memory: Some(24 * machine::GIB),
            ray_queries: true,
        };
        assert_eq!(Planet::kelp_memory_for(&big), KELP_MEMORY.1);
        assert_eq!(Planet::kelp_share_for(&big), 1.0);
        let unknown = machine::Profile {
            video_memory: None,
            ..big
        };
        assert_eq!(Planet::kelp_memory_for(&unknown), KELP_MEMORY.1);
        let middle = machine::Profile {
            video_memory: Some(8 * machine::GIB),
            ..big
        };
        assert_eq!(Planet::kelp_memory_for(&middle), 128 * machine::MIB);
    }

    #[test]
    fn the_kelp_is_the_same_at_1_4_and_all_threads() {
        let full = full();
        let up = beds()[0];
        let columns = Columns::new(0);
        for level in [0, 1, 2, 4] {
            let coords = block(&full, level, up, 64.0 * f64::from(1u32 << level));
            let brick = |&coord: &BrickCoord| {
                let samples = Samples::new(level, coord);
                let marks = full.kelp_marks(&columns, level, samples.corner([0; 3]), 8);
                marks.iter().map(|m| (m.at, m.material)).collect::<Vec<_>>()
            };
            let one = machine::par_map(&coords, 4, 1, brick);
            assert!(one.iter().any(|m| !m.is_empty()), "level {level}");
            for threads in [4, machine::threads()] {
                assert_eq!(one, machine::par_map(&coords, 4, threads, brick));
            }
        }
    }
}
