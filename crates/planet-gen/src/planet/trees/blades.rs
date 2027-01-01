//! **Grass fur and flowers** (#434): blades of grass on the grassy ground, one Voxel wide, as a
//! function of the column's ground and a hash. They are generated with the ground of a brick, not
//! as Plants: there are no sites. Only the columns whose line passes through the brick are asked,
//! and what a column's ground gives is kept for the bricks beside it (`blade_columns.rs`).
//!
//! **The columns** are a lattice on each face of a cube, in the face's Lambert azimuthal
//! equal-area projection, so that a column is one level-0 Voxel squared of the sea's sphere
//! wherever it is and the blades a square metre do not depend on the place. A column is owned by
//! the face of its direction's greatest axis. Its blade stands on the ground under its middle
//! (jittered by the hash) and goes up along the way from the Planet's centre.
//!
//! **A column has a blade** where its ground is the surface of its Biome (not water, a bank,
//! bedrock on a steep slope or snow), the Biome's `blades` chance is met, and it is not carved.
//! The chance is thinned by the Planet's share of the ground cover ([`Planet::cover_density`]) and
//! halved under a tree's crown. A thin Planet's blades are a subset of a full one's.
//!
//! **The levels.** 0: the blade, [`SHORTEST`] to [`BLADE_REACH`] Voxels high by a clumping field
//! and the hash, the top Voxel the tip's Material or a flower's, leaning by a Voxel in half of
//! them. 1: the same blade in Voxels twice as wide, so half as many. 2: no geometry; the ground's
//! surface Voxel under the column takes the top Voxel's Material. Above 2 the ground keeps its own.
//! With the far-view bushes on, levels 3 and 4 are painted as 2 is. With the grass texture trial A
//! on ([`brick_store::FarBricks`]), a painted Voxel of level 2 or 3 takes a darker Material, its own
//! or the tip's by the column's hash and the clumps, so that it keeps a grain.
//!
//! The floats are `+ - * /`, `sqrt` and comparisons only (ADR 0003).

use brick_store::{Material, VoxelMask};

use super::super::crystals::{dot, unit};
use super::super::*;
use super::blade_columns::{Columns, Eval, Key, TILE, Tile};
use super::mangrove::lowest_floor;
use super::{LAND_MIN, Layer, Tree, seagrass};
use crate::biomes;

/// How far above its column's ground a blade can be, in Voxels: the most that any shortcut for the
/// sky has to know of them.
pub const BLADE_REACH: f64 = 8.0;
/// The lowest blade, in Voxels.
pub(crate) const SHORTEST: u64 = 2;
/// The greatest chance of a column that a Biome may give.
pub(crate) const BLADE_CHANCE_MOST: f64 = 0.9;
/// Columns of level 0 along a cell of the clumping field: 1.6 m.
const CLUMP_CELL: i32 = 32;
/// How far from the middle of its column a blade stands at most, in columns.
const JITTER: f64 = 0.35;
/// What the box a column's line is tested against is widened by, for the rounding of the test, in
/// Voxels.
const MARGIN: f64 = 1e-3;
/// The share of the blade's chance left under a tree's crown, and the share of a crown's width that
/// counts as under it.
const UNDER_CROWN: (f64, f64) = (0.5, 0.8);
const BLADE_SALT: u64 = 0x626c_6164_6573_0434;

/// The blade greens of grass that is alive, and their tip: the quiet palette, picked over a
/// brighter one with its own tip colour.
const GREEN: ([Material; 3], Material) = ([GRASS_TUFT, GRASS_TUFT, DEEP_GRASS], BRIGHT_GRASS);
/// The blades of dry ground.
const DRY: ([Material; 3], Material) = ([DRY_GRASS_TUFT, STRAW_GRASS, DRY_GRASS_TUFT], STRAW_TIP);
const FLOWERS: [Material; 4] = [PINK_FLOWERS, YELLOW_FLOWERS, WHITE_FLOWERS, BLUE_FLOWERS];
/// Grass texture trial A: for levels 2 and 3, the shares of the painted ground that are darker and
/// that keep the ground's own Material (the rest takes the tip's). Level 4 keeps the tip's
/// everywhere: there, at low sun, today's picture has no more grain than that (at noon it has more).
/// These shares are guesses from a first try with other shares; no picture has been made with them.
const PAINT: [(f64, f64); 2] = [(0.3, 0.1), (0.08, 0.02)];
/// How far the clumps move those shares.
const PAINT_CLUMP: f64 = 0.5;

/// What a blade does to a Voxel.
#[derive(Clone, Copy)]
pub(in crate::planet) struct Mark {
    /// The Voxel of the box of `n` cubed, x fastest.
    pub(super) at: usize,
    pub(super) material: Material,
    /// `None` for a blade, which fills air; `Some` to take the place of that Material only, the
    /// ground's surface (level 2), or the water and the bed of the seagrass (#531).
    pub(super) on: Option<Material>,
}

/// Puts the `marks` of a box of 8 cubed Voxels into its brick, the first that a Voxel takes
/// winning: the same brick as setting them one by one, in one go (`Brick::set` moves every later
/// Voxel's index up for each Voxel that it adds).
pub(super) fn apply(marks: Vec<Mark>, brick: &mut Brick) {
    let solid = brick.solid_mask();
    // The Voxels a mark has taken, which are no longer air nor ground: no blade's Material is a
    // ground's surface.
    let mut taken: VoxelMask = [0; 8];
    // In the order of each Material's first mark, which is the order of the brick's palette.
    let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
    for mark in marks {
        let (word, bit) = (mark.at / 64, 1u64 << (mark.at % 64));
        let fits = taken[word] & bit == 0
            && match mark.on {
                None => solid[word] & bit == 0,
                on => {
                    brick
                        .get([mark.at % 8, mark.at / 8 % 8, mark.at / 64].map(|c| c as u8))
                        .map(brick_store::mix::plain)
                        == on
                }
            };
        if !fits {
            continue;
        }
        taken[word] |= bit;
        match masks.iter_mut().find(|(held, _)| *held == mark.material) {
            Some((_, mask)) => mask[word] |= bit,
            None => {
                let mut mask = [0; 8];
                mask[word] = bit;
                masks.push((mark.material, mask));
            }
        }
    }
    brick.fill_masks(&masks);
}

/// One column's blade.
pub(super) struct Blade {
    pub up: [f64; 3],
    /// The ground's distance from the centre.
    pub ground: f64,
    /// Voxels of level 0.
    pub height: u64,
    /// The way the tip leans, if it does.
    pub lean: Option<[f64; 3]>,
    pub body: Material,
    pub tip: Material,
    pub surface: Material,
}

/// The most Voxels a strand is high, of the blades and of the seagrass (#531).
const MOST_HIGH: usize = 12;
const _: () = assert!(BLADE_REACH as usize <= MOST_HIGH && seagrass::REACH as usize <= MOST_HIGH);

/// The number in `[0, 1)` of 16 of the bits of `h`, from `shift`.
pub(super) fn part(h: u64, shift: u32) -> f64 {
    ((h >> shift) & 0xffff) as f64 / 65536.0
}

/// A smooth value in `[0, 1]` over the columns of a face, the same at every level: the clumps.
fn clump(seed: u64, face: i32, i: i32, j: i32) -> f64 {
    let cell = [i.div_euclid(CLUMP_CELL), j.div_euclid(CLUMP_CELL)];
    let t = [i, j].map(|c| (f64::from(c.rem_euclid(CLUMP_CELL)) + 0.5) / f64::from(CLUMP_CELL));
    let at = |a: i32, b: i32| part(crate::hash(seed, [cell[0] + a, cell[1] + b, face]), 0);
    let near = at(0, 0) + (at(1, 0) - at(0, 0)) * t[0];
    let far = at(0, 1) + (at(1, 1) - at(0, 1)) * t[0];
    near + (far - near) * t[1]
}

impl Planet {
    /// Whether this Planet grows blades at all.
    pub(in crate::planet) fn blades_on(&self) -> bool {
        self.plants && self.blades && self.cover_density > 0.0
    }

    /// Makes the blades of `brick`, the brick at `coord` of mip `level`: air only at levels 0 and
    /// 1, and at level 2 the Material of the ground's surface Voxels. Does nothing above
    /// [`COVER_MAX_LEVEL`].
    pub(in crate::planet) fn grow_blades(
        &self,
        level: usize,
        coord: BrickCoord,
        open: Option<&OpenGround>,
        brick: &mut Brick,
    ) {
        self.grow_blades_with(Columns::of_machine(), level, coord, open, brick);
    }

    /// [`Planet::grow_blades`] through the cache of columns `columns`.
    fn grow_blades_with(
        &self,
        columns: &Columns,
        level: usize,
        coord: BrickCoord,
        open: Option<&OpenGround>,
        brick: &mut Brick,
    ) {
        if !self.blades_on() || level > self.cover_levels() {
            return;
        }
        // Blades fill air, and only paint exposed ground at level 2, which a brick of one Material
        // has where air is beside it: a brick with no air takes nothing below level 2.
        if level < COVER_MAX_LEVEL && brick.solid_mask() == [u64::MAX; 8] {
            return;
        }
        let samples = Samples::new(level, coord);
        let (near, far) = samples.radii();
        let sea = self.shape.sea;
        if near >= f64::from(self.shape.max) || far < sea {
            return;
        }
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        // The loose bound: it only prunes (here and in the carvers), and is much cheaper. The
        // terrain has found it for this brick already, but for the channels, which are asked here
        // of the box's own Voxels and not of the ones beside them too.
        let (low, high) = match open {
            Some(open) => {
                let near = Near::build(&self.map, &corners, samples.size);
                let found = open.channelled(&corners, near.as_ref());
                (found.low, found.high)
            }
            None => self.ground_range_loose(&corners, samples.size),
        };
        debug_assert_eq!(
            (low, high),
            self.ground_range_loose(&corners, samples.size),
            "the blades' ground over {coord:?} of level {level}"
        );
        // Wholly over the blades' tips, or wholly under the ground they stand on.
        let slack = BLADE_REACH + 2.0 * samples.size + SLACK;
        if near > sea + high + slack || far < sea + low - slack {
            return;
        }
        let marks = self.blade_marks(columns, level, samples.corner([0; 3]), 8, (low, high));
        apply(marks, brick);
    }

    /// The Material that the blades give the Voxel of `level` at `point`, where the terrain and the
    /// Plants leave `now`: `now` where no blade is.
    pub(in crate::planet) fn blade_at(
        &self,
        level: usize,
        point: [f64; 3],
        now: Option<Material>,
    ) -> Option<Material> {
        if !self.blades_on() || level > self.cover_levels() {
            return now;
        }
        let size = f64::from(1u32 << level);
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| point[a] + if i >> a & 1 == 0 { -0.5 } else { 0.5 } * size)
        });
        let (low, high) = self.ground_range_loose(&corners, size);
        let radius = distance(point);
        let slack = BLADE_REACH + 2.0 * size + SLACK;
        if radius > self.shape.sea + high + slack || radius < self.shape.sea + low - slack {
            return now;
        }
        self.blade_marks(Columns::of_machine(), level, point, 1, (low, high))
            .into_iter()
            .find(|mark| mark.on.map_or(now.is_none(), |on| now == Some(on)))
            .map_or(now, |mark| Some(mark.material))
    }

    /// What the columns that can reach the box do to it: `n` cubed Voxels of `level`, the middle of
    /// the first at `first`, over ground `bounds` above the sea. In the order of the columns, so
    /// that where two meet in a Voxel the first wins, in any box that holds it.
    fn blade_marks(
        &self,
        columns: &Columns,
        level: usize,
        first: [f64; 3],
        n: usize,
        bounds: (f64, f64),
    ) -> Vec<Mark> {
        let w = f64::from(1u32 << level);
        let sea = self.shape.sea;
        let seed = self.map.seed() ^ BLADE_SALT;
        // The least and the greatest middle of a Voxel of the level that the box takes (see
        // `draw`), along each axis.
        let offset = (w - 1.0) / 2.0;
        let least = first.map(|f| ((f - offset) / w).ceil() * w + offset);
        let most = first.map(|f| (((f + n as f64 * w - offset) / w).ceil() - 1.0) * w + offset);
        // What a column's line must pass through to mark a Voxel of the box.
        let holds = (
            least.map(|c| c - w / 2.0 - MARGIN),
            most.map(|c| c + w / 2.0 + MARGIN),
        );
        // What it must pass through for any lean to bring its tip in: a lean moves the tip by a
        // Voxel at most along an axis, and rounding it by half of one.
        let near = (
            least.map(|c| c - 2.0 - MARGIN),
            most.map(|c| c + 2.0 + MARGIN),
        );
        // How far from the centre the nearest and the farthest of those middles are.
        let radii = (
            distance(std::array::from_fn(|a| 0.0f64.max(least[a]).min(most[a]))),
            distance(std::array::from_fn(|a| least[a].abs().max(most[a].abs()))),
        );
        // What only the box asks, found when a column first needs it.
        let mut trees = None;
        let mut carvers = None;
        let mut tiles: Vec<([i32; 3], Arc<Tile>)> = Vec::new();
        let mut cache = detail::Cache::default();
        let mut marks = Vec::new();
        let lattice = (BLADE_SALT, BLADE_CHANCE_MOST);
        self.columns_near(level, first, n, lattice, |face, cell, column, h, up| {
            // A column whose line misses the box marks nothing in it, unless its tip leans in.
            let lean = || {
                (level == 0)
                    .then(|| lean_of(up, crate::hash(seed ^ 1, [column[0], column[1], face])))
                    .flatten()
            };
            if !meets(up, holds.0, holds.1)
                && !(level == 0
                    && meets(up, near.0, near.1)
                    && lean().is_some_and(|lean| {
                        // The tip is the Voxel of the line, moved by the lean and rounded again.
                        meets(
                            up,
                            std::array::from_fn(|a| least[a] - 1.0 - lean[a] - MARGIN),
                            std::array::from_fn(|a| most[a] + 1.0 - lean[a] + MARGIN),
                        )
                    }))
            {
                return;
            }
            let tile = [face, cell[0].div_euclid(TILE), cell[1].div_euclid(TILE)];
            let at = match tiles.iter().position(|(held, _)| *held == tile) {
                Some(at) => at,
                None => {
                    let key = Key {
                        planet: self.caves.id(),
                        density: self.cover_density.to_bits(),
                        level: level as u32,
                        face,
                        tile: [tile[1], tile[2]],
                    };
                    tiles.push((tile, columns.tile(key)));
                    tiles.len() - 1
                }
            };
            let eval = tiles[at]
                .1
                .column(cell, || self.blade(face, column, h, up, &mut cache));
            let Some(eval) = eval else {
                return;
            };
            let anchor = up.map(|u| u * eval.radius);
            let ground = distance(anchor);
            // `draw` marks nothing farther than the tip, nor three Voxels of the level under the
            // ground: a blade wholly to one side of the box's distances is not drawn.
            if ground + f64::from(eval.height) + w < radii.0 || ground - 3.0 * w - 1.0 > radii.1 {
                return;
            }
            let mut blade = Blade {
                up,
                ground,
                height: u64::from(eval.height),
                lean: lean(),
                body: eval.body,
                tip: eval.tip,
                surface: eval.surface,
            };
            let drawn = marks.len();
            let paint = (level >= COVER_MAX_LEVEL).then_some(0.5);
            let shares = paint.and_then(|_| PAINT.get(level - COVER_MAX_LEVEL));
            if let Some(&shares) =
                shares.filter(|_| self.far.grass && !FLOWERS.contains(&blade.tip))
            {
                blade.tip = self.painted(face, column, &blade, shares);
            }
            draw(&blade, level, paint, first, n, &mut marks);
            if marks.len() == drawn {
                return;
            }
            // Under a crown, only the hardy half stays.
            if !eval.hardy {
                let trees = trees.get_or_insert_with(|| self.crowns_over(level, first, n));
                if under_crown(trees, anchor, up) {
                    marks.truncate(drawn);
                    return;
                }
            }
            let carvers = carvers.get_or_insert_with(|| {
                let span = (n - 1) as f64 * w / 2.0;
                let radius = distance(first.map(|c| c + span));
                let half = (span + w / 2.0) * 3f64.sqrt();
                let shallowest = sea + bounds.0 - (radius + half) - SLACK;
                self.carvers_near(&Samples { size: w, first }, shallowest, bounds.1)
            });
            if !carvers.is_empty()
                && self.carved(
                    up.map(|u| u * (blade.ground - 1.0)),
                    (w - 1.0) / 2.0,
                    carvers,
                    &mut None,
                )
            {
                marks.truncate(drawn);
            }
        });
        marks
    }

    /// Grass texture trial A: what a column of grass paints its ground with.
    fn painted(
        &self,
        face: i32,
        column: [i32; 2],
        blade: &Blade,
        (dark, ground): (f64, f64),
    ) -> Material {
        let seed = self.map.seed() ^ BLADE_SALT;
        let own = part(crate::hash(seed ^ 2, [column[0], column[1], face]), 0);
        let at = own + (clump(seed, face, column[0], column[1]) - 0.5) * PAINT_CLUMP;
        if at < dark {
            if blade.tip == DRY.1 {
                DRY_GRASS_TUFT
            } else {
                DEEP_GRASS
            }
        } else if at < dark + ground {
            blade.surface
        } else {
            blade.tip
        }
    }

    /// The trees whose crown may stand over a blade of the box of [`Planet::blade_marks`].
    fn crowns_over(&self, level: usize, first: [f64; 3], n: usize) -> Vec<Arc<Vec<Tree>>> {
        let w = f64::from(1u32 << level);
        let span = (n - 1) as f64 * w / 2.0;
        let half = (span + w / 2.0) * 3f64.sqrt();
        let centre = first.map(|c| c + span);
        self.plants_reaching(
            Layer::Trees,
            0,
            centre.map(|c| c - half - BLADE_REACH),
            centre.map(|c| c + half + BLADE_REACH),
        )
    }

    /// Calls `each` with every column of `level` that could mark a Voxel of the box of
    /// [`Planet::blade_marks`], in the order of the marks: the face, the cell of the level's
    /// lattice on it, the column (the cell in Voxels of level 0, which its hash is of), the hash
    /// and the way up. The `lattice` is the salt of the hash and the greatest chance a column of
    /// it has: the blades' own, or the seagrass's.
    pub(super) fn columns_near(
        &self,
        level: usize,
        first: [f64; 3],
        n: usize,
        (salt, most_chance): (u64, f64),
        each: impl FnMut(i32, [i32; 2], [i32; 2], u64, [f64; 3]),
    ) {
        let w = f64::from(1u32 << level);
        let span = (n - 1) as f64 * w / 2.0;
        let centre = first.map(|c| c + span);
        // From the box's middle to the farthest point of its Voxels.
        let half = (span + w / 2.0) * 3f64.sqrt();
        let near = (half + 1.5 * w + 1.0, (half + 2.0 * BLADE_REACH + 4.0 * w));
        let lattice = (salt, most_chance * self.cover_density);
        self.lattice_near(level, centre, near, lattice, each);
    }

    /// [`Planet::columns_near`] for any lattice: every cell of `level` whose column passes within
    /// `reach` of `centre`, both in Voxels, on the faces that own a direction within `around` of
    /// it, and whose hash is under `below`.
    pub(super) fn lattice_near(
        &self,
        level: usize,
        centre: [f64; 3],
        (reach, around): (f64, f64),
        (salt, below): (u64, f64),
        mut each: impl FnMut(i32, [i32; 2], [i32; 2], u64, [f64; 3]),
    ) {
        let w = f64::from(1u32 << level);
        let sea = self.shape.sea;
        let radius = distance(centre);
        let Some(dir) = unit(centre) else {
            return;
        };
        let margin = around / radius;
        for axis in 0..3 {
            let others = [(axis + 1) % 3, (axis + 2) % 3];
            let most = dir[others[0]].abs().max(dir[others[1]].abs());
            if dir[axis].abs() + margin < most {
                continue;
            }
            let sign = if centre[axis] >= 0.0 { 1.0 } else { -1.0 };
            let face = (axis * 2) as i32 + i32::from(sign < 0.0);
            // The box's middle in the face's projection, in columns of this level.
            let scale = (2.0 / (1.0 + dir[axis].abs())).sqrt() * sea / w;
            let middle = others.map(|a| dir[a] * scale);
            // The projection stretches lengths by 1.3 at most where a face owns.
            let around = reach * 1.3 / w * (sea / radius) + 1.0;
            let low = middle.map(|c| (c - around).floor() as i32);
            let high = middle.map(|c| (c + around).floor() as i32);
            for j in low[1]..=high[1] {
                for i in low[0]..=high[0] {
                    let off = [
                        f64::from(i) + 0.5 - middle[0],
                        f64::from(j) + 0.5 - middle[1],
                    ];
                    if off[0] * off[0] + off[1] * off[1] > around * around {
                        continue;
                    }
                    let column = [i << level, j << level];
                    let h = crate::hash(self.map.seed() ^ salt, [column[0], column[1], face]);
                    // No Biome's chance is met: nothing else need be asked.
                    if part(h, 0) >= below {
                        continue;
                    }
                    let Some(up) = column_up(axis, sign, [i, j], w / sea, h) else {
                        continue;
                    };
                    // How far the column's line passes from the box's middle.
                    let along = dot(centre, up);
                    let apart = [0, 1, 2].map(|a| centre[a] - along * up[a]);
                    if dot(apart, apart) > reach * reach {
                        continue;
                    }
                    each(face, [i, j], column, h, up);
                }
            }
        }
    }

    /// What the ground gives the column whose way up is `up`, if it has a blade: a function of the
    /// column alone, whatever `cache` was asked before.
    fn blade(
        &self,
        face: i32,
        column: [i32; 2],
        h: u64,
        up: [f64; 3],
        cache: &mut detail::Cache,
    ) -> Option<Eval> {
        // The rivers kept from the last column would move this one's height in its last digits.
        cache.forget_near();
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        let chance_hit = part(h, 0);
        // The column's Biome is one of the blend's, at its own place or where the Biomes' own warp
        // moves it (#362): with none that would have a blade here, its ground need not be found.
        let table = biomes::table();
        let none = |blend: &crate::world_map::Blend| {
            blend
                .biomes
                .iter()
                .all(|&b| chance_hit >= table.get(b).blades.chance * self.cover_density)
        };
        if none(&blend) && none(&self.map.frayed_blend(up, 1.0, &mut cache.warp)) {
            return None;
        }
        let floor = lowest_floor(Layer::Undergrowth);
        let footing = self.footing(up, fields, &blend, floor, None, cache)?;
        if !footing.own || footing.bare || footing.snowy {
            return None;
        }
        let row = table.get(footing.biome);
        // Only a shore row's grass comes down to the water (#533).
        if !row.shore && footing.radius - self.shape.sea < LAND_MIN {
            return None;
        }
        let chance = row.blades.chance * self.cover_density;
        if chance_hit >= chance {
            return None;
        }
        let (height, body, tip) = self.looks(row, face, column, h);
        Some(Eval {
            radius: footing.radius,
            height,
            body,
            tip,
            surface: row.turf.map_or(row.surface, |turf| turf.material),
            hardy: chance_hit < chance * UNDER_CROWN.0,
        })
    }

    /// The height and the colours of the blade of a column of the Biome of `row`.
    fn looks(
        &self,
        row: &biomes::Biome,
        face: i32,
        column: [i32; 2],
        h: u64,
    ) -> (u8, Material, Material) {
        let seed = self.map.seed() ^ BLADE_SALT;
        let tall = 0.6 * clump(seed, face, column[0], column[1]) + 0.4 * part(h, 16);
        let height = SHORTEST + (tall * (BLADE_REACH as u64 - SHORTEST + 1) as f64) as u64;
        let more = crate::hash(seed ^ 1, [column[0], column[1], face]);
        let (shades, tip) = if row.blades.dry { DRY } else { GREEN };
        let body = shades[(more >> 16) as usize % shades.len()];
        let tip = if part(more, 0) < row.blades.flowers {
            FLOWERS[(more >> 24) as usize % FLOWERS.len()]
        } else {
            tip
        };
        (height.min(BLADE_REACH as u64) as u8, body, tip)
    }
}

/// The way the tip of the blade along `up` leans, of the hash `more` of its column: half of them
/// lean, one of four ways along the ground.
pub(super) fn lean_of(up: [f64; 3], more: u64) -> Option<[f64; 3]> {
    if more >> 32 & 1 != 0 {
        return None;
    }
    let axis = if up[0].abs() < 0.5 { 0 } else { 1 };
    let mut side = up.map(|u| -u * up[axis]);
    side[axis] += 1.0;
    let side = unit(side)?;
    let other = crate::planet::crystals::cross(up, side);
    let way = if more >> 33 & 1 == 0 { side } else { other };
    let turn = if more >> 34 & 1 == 0 { 1.0 } else { -1.0 };
    Some(way.map(|c| c * turn))
}

/// Whether the line from the centre along `up` passes through the box from `low` to `high`.
pub(super) fn meets(up: [f64; 3], low: [f64; 3], high: [f64; 3]) -> bool {
    let (mut near, mut far) = (0.0f64, f64::INFINITY);
    for a in 0..3 {
        if up[a] == 0.0 {
            if low[a] > 0.0 || high[a] < 0.0 {
                return false;
            }
            continue;
        }
        let (t0, t1) = (low[a] / up[a], high[a] / up[a]);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
    }
    near <= far
}

/// Whether the column that stands at `anchor`, whose way up is `up`, is under one of the crowns of
/// `trees`.
fn under_crown(trees: &[Arc<Vec<Tree>>], anchor: [f64; 3], up: [f64; 3]) -> bool {
    trees.iter().flat_map(|cube| cube.iter()).any(|tree| {
        let to = [0, 1, 2].map(|a| anchor[a] - tree.anchor[a]);
        let rise = dot(to, up);
        let aside = [0, 1, 2].map(|a| to[a] - rise * up[a]);
        let width = UNDER_CROWN.1 * tree.width;
        dot(aside, aside) < width * width
    })
}

/// The way up of the column `cell` of the face of `axis` and `sign`, whose cells are `wide` radians
/// wide, jittered by `h`: `None` if its direction's greatest axis is another one.
fn column_up(axis: usize, sign: f64, cell: [i32; 2], wide: f64, h: u64) -> Option<[f64; 3]> {
    let others = [(axis + 1) % 3, (axis + 2) % 3];
    let [x, y] = [(cell[0], 32), (cell[1], 48)]
        .map(|(c, bits)| (f64::from(c) + 0.5 + JITTER * (2.0 * part(h, bits) - 1.0)) * wide);
    let flat = x * x + y * y;
    if flat >= 2.0 {
        return None;
    }
    let stretch = (1.0 - flat / 4.0).sqrt();
    let mut up = [0.0; 3];
    up[axis] = sign * (1.0 - flat / 2.0);
    up[others[0]] = x * stretch;
    up[others[1]] = y * stretch;
    let owned = others
        .iter()
        .all(|&a| up[a].abs() < up[axis].abs() || (up[a].abs() == up[axis].abs() && axis < a));
    owned.then_some(up)
}

/// The marks of `blade` in the box of `n` cubed Voxels of `level` from `first`. With `paint`, no
/// shape: the ground's surface under the column takes the tip's Material, from that depth in
/// Voxels of level 0 (negative is above the ground) to two Voxels of the level under it.
pub(super) fn draw(
    blade: &Blade,
    level: usize,
    paint: Option<f64>,
    first: [f64; 3],
    n: usize,
    marks: &mut Vec<Mark>,
) {
    let w = f64::from(1u32 << level);
    // The middle of the Voxel of the level that `p` is in.
    let offset = (w - 1.0) / 2.0;
    // `w` is a power of two, so this is exactly the division by it.
    let per = 1.0 / w;
    let middle =
        |p: [f64; 3]| p.map(|c| f64::from(crate::round_i32((c - offset) * per)) * w + offset);
    let index = |v: [f64; 3]| {
        let mut at = 0;
        for a in (0..3).rev() {
            let c = (v[a] - first[a]) * per;
            if !(0.0..n as f64).contains(&c) {
                return None;
            }
            at = at * n + c as usize;
        }
        Some(at)
    };
    let line = |r: f64| blade.up.map(|u| u * r);
    if let Some(mut depth) = paint {
        // The surface Voxel is the one whose middle is just under the ground.
        while depth <= 2.0 * w {
            if let Some(at) = index(middle(line(blade.ground - depth))) {
                marks.push(Mark {
                    at,
                    material: blade.tip,
                    on: Some(blade.surface),
                });
            }
            depth += w / 2.0;
        }
        return;
    }
    // The Voxels of the line, from the one that holds the ground up to the tip's.
    let steps = blade.height.div_ceil(1 << level);
    let top = blade.ground + blade.height as f64;
    let mut voxels = [[0.0; 3]; MOST_HIGH + 1];
    let mut count = 0;
    for k in 0..=steps {
        let mut voxel = middle(line(blade.ground + (k as f64 - 0.5) * w));
        if k == steps
            && level == 0
            && let Some(lean) = blade.lean
        {
            voxel = middle([0, 1, 2].map(|a| voxel[a] + lean[a]));
        }
        if distance(voxel) <= top && (count == 0 || voxels[count - 1] != voxel) {
            voxels[count] = voxel;
            count += 1;
        }
    }
    for (k, &voxel) in voxels[..count].iter().enumerate() {
        if let Some(at) = index(voxel) {
            marks.push(Mark {
                at,
                material: if k + 1 == count {
                    blade.tip
                } else {
                    blade.body
                },
                on: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{box_is_biome, texels_of};
    use super::*;
    use crate::planet::tests::planet;
    use brick_store::VoxelCoord;
    use std::sync::OnceLock;

    /// The share of the ground cover that the low-end profile keeps.
    const FLOOR: f64 = 0.35;

    /// A place of each Biome with blades that the test Planet has: its name and the way up.
    fn places() -> &'static [(&'static str, [f64; 3])] {
        static PLACES: OnceLock<Vec<(&str, [f64; 3])>> = OnceLock::new();
        PLACES.get_or_init(|| {
            let rock_from = planet().map().drama().look().rock.0;
            let table = biomes::table();
            let mut places = Vec::new();
            for row in table
                .ids()
                .map(|id| table.get(id))
                .filter(|r| r.blades.chance > 0.0)
            {
                let name: &'static str = &row.name;
                let id = table.find(name).expect(name);
                let found = texels_of(name, 200).into_iter().find(|&up| {
                    let (fields, blend) = planet().map().fields_and_blend_at(up);
                    blend.slope < rock_from
                        && fields.elevation > 20.0 * VOXELS_PER_METRE
                        && box_is_biome(up, 320.0, id)
                });
                if let Some(up) = found {
                    places.push((name, up));
                }
            }
            places
        })
    }

    /// The blade of a column worked out the plain way, from nothing: the whole spot of its ground,
    /// as a Plant's, then the chance and the crowns over it.
    fn plain_blade(
        planet: &Planet,
        face: i32,
        column: [i32; 2],
        h: u64,
        up: [f64; 3],
        trees: &[Arc<Vec<Tree>>],
    ) -> Option<Blade> {
        let mut cache = crate::detail::Cache::default();
        let (fields, blend) = planet
            .map()
            .fields_and_blend_sized(up, 1.0, &mut cache.warp);
        let floor = lowest_floor(Layer::Undergrowth);
        let spot = planet.plant_spot_with(up, fields, &blend, floor, None, &mut cache)?;
        if !spot.own || spot.bare || spot.snowy {
            return None;
        }
        let row = biomes::table().get(spot.biome);
        if !row.shore && distance(spot.anchor) - planet.shape.sea < LAND_MIN {
            return None;
        }
        let mut chance = row.blades.chance * planet.cover_density;
        if under_crown(trees, spot.anchor, up) {
            chance *= UNDER_CROWN.0;
        }
        if part(h, 0) >= chance {
            return None;
        }
        let (height, body, tip) = planet.looks(row, face, column, h);
        let more = crate::hash(
            planet.map.seed() ^ BLADE_SALT ^ 1,
            [column[0], column[1], face],
        );
        Some(Blade {
            up,
            ground: distance(spot.anchor),
            height: u64::from(height),
            lean: lean_of(up, more),
            body,
            tip,
            surface: row.turf.map_or(row.surface, |turf| turf.material),
        })
    }

    /// The brick with its blades as a plain evaluation makes it: every column near it, with no
    /// test against its box and nothing kept.
    fn plain(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
        let (mut brick, _) = grown_bare(planet, level, coord);
        let samples = Samples::new(level, coord);
        let first = samples.corner([0; 3]);
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        let bounds = planet.ground_range(&corners, samples.size);
        let (w, span) = (samples.size, 3.5 * samples.size);
        let radius = distance(first.map(|c| c + span));
        let half = (span + w / 2.0) * 3f64.sqrt();
        let shallowest = planet.shape.sea + bounds.0 - (radius + half) - SLACK;
        let carvers = planet.carvers_near(&Samples { size: w, first }, shallowest, bounds.1);
        let trees = planet.crowns_over(level, first, 8);
        let mut marks = Vec::new();
        let lattice = (BLADE_SALT, BLADE_CHANCE_MOST);
        planet.columns_near(level, first, 8, lattice, |face, _, column, h, up| {
            let Some(blade) = plain_blade(planet, face, column, h, up, &trees) else {
                return;
            };
            let foot = up.map(|u| u * (blade.ground - 1.0));
            if carvers.is_empty() || !planet.carved(foot, (w - 1.0) / 2.0, &carvers, &mut None) {
                let paint = (level == COVER_MAX_LEVEL).then_some(0.5);
                draw(&blade, level, paint, first, 8, &mut marks);
            }
        });
        // One by one, the first to a Voxel winning: the reference for `apply`.
        for mark in marks {
            let local = [mark.at % 8, mark.at / 8 % 8, mark.at / 64].map(|c| c as u8);
            if mark.on.map_or(brick.get(local).is_none(), |on| {
                brick.get(local).map(brick_store::mix::plain) == Some(on)
            }) {
                brick.set(local, Some(mark.material));
            }
        }
        brick
    }

    /// The blades of a patch of 10 by 10 m round `up`: the columns on the surface of `name`, the
    /// blades on them and those with a flower on top.
    fn patch(planet: &Planet, name: &str, up: [f64; 3]) -> (u32, u32, u32) {
        let mut axis = 0;
        for a in 1..3 {
            if up[a].abs() > up[axis].abs() {
                axis = a;
            }
        }
        let sign = up[axis].signum();
        let face = (axis * 2) as i32 + i32::from(sign < 0.0);
        let sea = planet.shape.sea;
        let scale = (2.0 / (1.0 + up[axis].abs())).sqrt() * sea;
        let middle = [(axis + 1) % 3, (axis + 2) % 3].map(|a| crate::round_i32(up[a] * scale));
        let (mut ground, mut blades, mut flowers) = (0, 0, 0);
        for j in middle[1] - 100..middle[1] + 100 {
            for i in middle[0] - 100..middle[0] + 100 {
                let h = crate::hash(planet.map.seed() ^ BLADE_SALT, [i, j, face]);
                let Some(way) = column_up(axis, sign, [i, j], 1.0 / sea, h) else {
                    continue;
                };
                let Some(spot) = planet.plant_spot(way) else {
                    continue;
                };
                if !spot.own || spot.snowy || biomes::table().get(spot.biome).name != name {
                    continue;
                }
                ground += 1;
                let trees = planet.plants_reaching(
                    Layer::Trees,
                    0,
                    spot.anchor.map(|c| c - 16.0),
                    spot.anchor.map(|c| c + 16.0),
                );
                let blade = plain_blade(planet, face, [i, j], h, way, &trees);
                if let Some(blade) = blade {
                    blades += 1;
                    flowers += u32::from(FLOWERS.contains(&blade.tip));
                }
            }
        }
        (ground, blades, flowers)
    }

    #[test]
    fn the_blades_a_square_metre_are_the_biomes() {
        let full = planet().clone().with_cover_density(1.0);
        let thin = planet().clone().with_cover_density(FLOOR);
        let mut table = Vec::new();
        for &(name, up) in places() {
            let row = biomes::table().get(biomes::table().find(name).expect(name));
            let (ground, blades, flowers) = patch(&full, name, up);
            let (_, few, _) = patch(&thin, name, up);
            assert!(ground > 2000, "{name}: {ground} columns of ground");
            // A column is 5 cm square: 400 a square metre.
            let per_metre = |n: u32| 400.0 * f64::from(n) / f64::from(ground);
            let (most, least) = (per_metre(blades), per_metre(few));
            let share = f64::from(flowers) / f64::from(blades);
            table.push(format!(
                "{name}: {least:.0} at the floor, {most:.0} at the ceiling, {:.1}% flowers",
                100.0 * share
            ));
            // Under crowns the chance is halved.
            let chance = 400.0 * row.blades.chance;
            assert!(
                (0.45 * chance..=1.05 * chance).contains(&most),
                "{name} {most}"
            );
            assert!(
                (0.8 * FLOOR * most..=1.2 * FLOOR * most).contains(&least),
                "{name} {least} of {most}"
            );
            assert!(
                (row.blades.flowers - 0.008..=row.blades.flowers + 0.008).contains(&share),
                "{name} {share}"
            );
            assert!((0.005..=0.035).contains(&share), "{name} {share}");
            if name == "Meadow" {
                assert!((50.0..=250.0).contains(&most), "Meadow {most}");
            }
        }
        println!("blades a square metre:\n{}", table.join("\n"));
        assert!(
            table.iter().any(|line| line.starts_with("Meadow")),
            "{table:?}"
        );
    }

    fn plus(a: [f64; 3], b: [f64; 3], by: f64) -> [f64; 3] {
        [a[0] + b[0] * by, a[1] + b[1] * by, a[2] + b[2] * by]
    }

    /// The bricks of `level` over and round the ground at each place.
    fn bricks(level: usize) -> Vec<BrickCoord> {
        let mut found = Vec::new();
        for &(_, up) in places() {
            let spot = planet().plant_spot(up).expect("a place on land");
            let (ahead, aside) = tangents(up);
            for lift in [-4.0, 4.0, 10.0] {
                for (s, t) in [(0.0, 0.0), (24.0, 0.0), (0.0, 24.0), (-24.0, -24.0)] {
                    let point = plus(plus(plus(spot.anchor, up, lift), ahead, s), aside, t);
                    let mut coord = VoxelCoord(point.map(|c| c.round() as i32)).brick();
                    for _ in 0..level {
                        coord = coord.parent();
                    }
                    if !found.contains(&coord) {
                        found.push(coord);
                    }
                }
            }
        }
        found
    }

    /// A brick without its blades, and the samples of its Voxels.
    fn grown_bare(planet: &Planet, level: usize, coord: BrickCoord) -> (Brick, Samples) {
        let mut bare = planet.terrain(level, coord);
        if bare.is_air() || !bare.is_uniform() {
            planet.plant_crystals(level, coord, &mut bare);
            planet.plant_trees(level, coord, &mut bare);
        }
        (bare, Samples::new(level, coord))
    }

    /// A brick without and with its blades.
    fn grown(planet: &Planet, level: usize, coord: BrickCoord) -> (Brick, Brick) {
        let (bare, _) = grown_bare(planet, level, coord);
        let mut with = bare.clone();
        planet.grow_blades(level, coord, None, &mut with);
        (bare, with)
    }

    fn changed(planet: &Planet, level: usize) -> Vec<([f64; 3], Option<Material>, Material)> {
        let mut found = Vec::new();
        for coord in bricks(level) {
            let samples = Samples::new(level, coord);
            let (bare, with) = grown(planet, level, coord);
            for at in 0..512 {
                let local = [at % 8, at / 8 % 8, at / 64].map(|c| c as u8);
                let (was, is) = (bare.get(local), with.get(local));
                if was != is {
                    found.push((samples.at(local), was, is.expect("blades take no Voxel")));
                }
            }
        }
        found
    }

    fn blade_material(m: Material) -> bool {
        GREEN.0.contains(&m)
            || DRY.0.contains(&m)
            || FLOWERS.contains(&m)
            || m == GREEN.1
            || m == DRY.1
    }

    #[test]
    fn a_blade_fills_air_over_grassy_ground_and_stands_no_higher_than_its_reach() {
        let table = biomes::table();
        let grassy: Vec<Material> = table
            .ids()
            .map(|id| table.get(id))
            .filter(|row| row.blades.chance > 0.0)
            .map(|row| row.turf.map_or(row.surface, |turf| turf.material))
            .collect();
        let full = planet().clone().with_cover_density(1.0);
        let added = changed(&full, 0);
        assert!(added.len() > 500, "{} Voxels of blades", added.len());
        let mut flowers = 0;
        for &(point, was, is) in &added {
            assert_eq!(was, None, "{point:?}");
            assert!(blade_material(is), "{is:?} at {point:?}");
            flowers += u32::from(FLOWERS.contains(&is));
            let radius = distance(point);
            assert!(radius > full.shape.sea, "{point:?} is under the sea");
            // Under it, within the reach and the Voxel that a slope and a lean can add, is solid
            // ground that is some Biome's grass.
            let ground = (1..=BLADE_REACH as i32 + 2).find_map(|k| {
                full.terrain_sized(point.map(|c| c * (radius - f64::from(k)) / radius), 1.0)
            });
            assert!(
                ground.is_some_and(|m| grassy.contains(&m)),
                "{ground:?} under {is:?} at {point:?}"
            );
        }
        assert!(flowers > 0);
    }

    #[test]
    fn the_coarse_levels_have_half_the_voxels_and_then_the_tips_colour() {
        let full = planet().clone().with_cover_density(1.0);
        let one = changed(&full, 1);
        assert!(!one.is_empty());
        for &(point, was, is) in &one {
            assert_eq!(was, None, "{point:?}");
            assert!(blade_material(is), "{is:?}");
        }
        let two = changed(&full, 2);
        assert!(!two.is_empty());
        for &(point, was, is) in &two {
            // The top Voxel's Material: a tip or a flower, in place of the ground's surface.
            assert!(was.is_some(), "no geometry at level 2: {point:?}");
            assert!(
                is == GREEN.1 || is == DRY.1 || FLOWERS.contains(&is),
                "{is:?}"
            );
        }
        assert!(changed(&full, COVER_MAX_LEVEL + 1).is_empty());
        // And a blade stands at about half as many Voxels at level 1: in all, far fewer.
        let zero = changed(&full, 0).len() as f64 / bricks(0).len() as f64;
        let coarse = one.len() as f64 / bricks(1).len() as f64;
        assert!(coarse < 3.0 * zero, "{coarse} a brick against {zero}");
    }

    #[test]
    fn the_painted_grass_trial_changes_only_painted_ground_and_has_three_shades() {
        let full = planet().clone().with_cover_density(1.0);
        let painted = full.clone().with_far_bricks(FarBricks {
            grass: true,
            ..FarBricks::default()
        });
        for level in [0, 1] {
            assert_eq!(changed(&painted, level), changed(&full, level));
        }
        let (mut dark, mut ground, mut light) = (0, 0, 0);
        for &coord in &bricks(COVER_MAX_LEVEL) {
            let samples = Samples::new(COVER_MAX_LEVEL, coord);
            let (bare, with) = grown(&painted, COVER_MAX_LEVEL, coord);
            let (_, plain) = grown(&full, COVER_MAX_LEVEL, coord);
            for at in 0..512 {
                let local = [at % 8, at / 8 % 8, at / 64].map(|c| c as u8);
                let (was, is) = (plain.get(local), with.get(local));
                // The same Voxels are painted: only the shade of the grass is another.
                if was == bare.get(local) {
                    assert_eq!(is, was);
                } else if was == Some(GREEN.1) {
                    match is {
                        Some(DEEP_GRASS) => dark += 1,
                        is if is == bare.get(local) => ground += 1,
                        Some(m) if m == GREEN.1 => light += 1,
                        other => panic!("{other:?}"),
                    }
                }
                let point = samples.at(local);
                assert_eq!(
                    painted.blade_at(COVER_MAX_LEVEL, point, bare.get(local)),
                    is
                );
            }
        }
        let all = dark + ground + light;
        assert!(
            dark * 5 > all && ground * 20 > all && light * 2 > all,
            "{dark} dark, {ground} ground and {light} light"
        );
    }

    #[test]
    fn the_point_and_the_brick_agree_and_a_thin_planet_keeps_a_share_of_the_blades() {
        let full = planet().clone().with_cover_density(1.0);
        let thin = planet().clone().with_cover_density(FLOOR);
        for level in 0..=COVER_MAX_LEVEL {
            for &coord in bricks(level).iter().step_by(5) {
                let samples = Samples::new(level, coord);
                let (bare, with) = grown(&full, level, coord);
                let (_, few) = grown(&thin, level, coord);
                for at in 0..512 {
                    let local = [at % 8, at / 8 % 8, at / 64].map(|c| c as u8);
                    let point = samples.at(local);
                    assert_eq!(
                        full.blade_at(level, point, bare.get(local)),
                        with.get(local),
                        "level {level} at {point:?}"
                    );
                    if level == 0 && few.get(local) != bare.get(local) {
                        assert_ne!(with.get(local), bare.get(local), "{point:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_brick_with_blades_is_never_called_air_nor_is_a_brick_over_it() {
        let full = planet().clone().with_cover_density(1.0);
        let mut with_blades = 0;
        for level in 0..=COVER_MAX_LEVEL {
            for coord in bricks(level) {
                let (bare, with) = grown(&full, level, coord);
                if with == bare {
                    continue;
                }
                with_blades += 1;
                // The loader skips a whole subtree on this answer.
                let mut above = coord;
                for up in level..=12 {
                    assert!(
                        !full.air_below(up, above),
                        "a hole: level {up} {above:?} over {coord:?} of level {level}"
                    );
                    above = above.parent();
                }
            }
        }
        assert!(with_blades > 30, "{with_blades} bricks with blades");
    }

    #[test]
    fn the_blades_are_the_same_at_1_4_and_all_threads() {
        let full = planet().clone().with_cover_density(1.0);
        let coords: Vec<(usize, BrickCoord)> = (0..=COVER_MAX_LEVEL)
            .flat_map(|level| bricks(level).into_iter().map(move |c| (level, c)))
            .collect();
        let made = |threads: usize| {
            machine::par_map(&coords, 4, threads, |&(level, coord)| {
                grown(&full, level, coord).1
            })
        };
        let one = made(1);
        for threads in machine::thread_counts([4, machine::threads()]) {
            assert!(made(threads) == one, "{threads} threads");
        }
    }

    /// Two directions on a cube face's edge, where the columns of two faces meet, on ground that
    /// has blades.
    fn edges() -> Vec<[f64; 3]> {
        let table = biomes::table();
        let mut found = Vec::new();
        'faces: for axis in 0..6 {
            let (a, b, c) = (axis % 3, (axis + 1) % 3, (axis + 2) % 3);
            let sign = if axis < 3 { 1.0 } else { -1.0 };
            for k in -90..90 {
                let mut up = [0.0; 3];
                (up[a], up[b], up[c]) = (sign, 1.0, f64::from(k) / 100.0);
                let up = unit(up).expect("not the centre");
                let grassy = planet().plant_spot(up).is_some_and(|spot| {
                    spot.own && !spot.snowy && table.get(spot.biome).blades.chance > 0.2
                });
                if grassy {
                    found.push(up);
                    if found.len() == 2 {
                        break 'faces;
                    }
                    continue 'faces;
                }
            }
        }
        found
    }

    /// The bricks of level 0 that stand side by side over the ground at `up`, which share their
    /// columns' tiles.
    fn block(up: [f64; 3]) -> Vec<BrickCoord> {
        let spot = planet().plant_spot(up).expect("a place on land");
        let middle = VoxelCoord(spot.anchor.map(|c| c.round() as i32)).brick();
        let mut found = Vec::new();
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let [x, y, z] = middle.0;
                    found.push(BrickCoord([x + dx, y + dy, z + dz]));
                }
            }
        }
        found
    }

    #[test]
    fn the_blades_are_what_a_plain_evaluation_makes_whatever_is_kept() {
        let full = planet().clone().with_cover_density(1.0);
        let thin = planet().clone().with_cover_density(FLOOR);
        let edges = edges();
        assert!(!edges.is_empty(), "no grass on a face's edge");
        let mut coords: Vec<(usize, BrickCoord)> = (0..=COVER_MAX_LEVEL)
            .flat_map(|level| bricks(level).into_iter().map(move |c| (level, c)))
            .collect();
        for &up in places().iter().map(|(_, up)| up).take(2).chain(&edges) {
            coords.extend(block(up).into_iter().map(|c| (0, c)));
        }
        let expected: Vec<[Brick; 2]> =
            machine::par_map(&coords, 1, machine::threads(), |&(l, c)| {
                [plain(&full, l, c), plain(&thin, l, c)]
            });
        let bare = |&(level, coord): &(usize, BrickCoord)| grown_bare(&full, level, coord).0;
        let with_blades = coords
            .iter()
            .zip(&expected)
            .filter(|(at, brick)| bare(at) != brick[0])
            .count();
        assert!(with_blades > 50, "{with_blades} bricks with blades");
        // A cache of a tile a shard, which pushes columns out all the time, and one that keeps
        // them all; each cold at first and warm after, and shared by both Planets.
        for bytes in [0, 64 * machine::MIB] {
            for threads in machine::thread_counts([1, 4, machine::threads()]) {
                let columns = Columns::new(bytes);
                for pass in ["cold", "warm"] {
                    let made = machine::par_map(&coords, 1, threads, |&(level, coord)| {
                        [&full, &thin].map(|planet| {
                            let (mut brick, _) = grown_bare(planet, level, coord);
                            planet.grow_blades_with(&columns, level, coord, None, &mut brick);
                            brick
                        })
                    });
                    for ((made, expected), at) in made.iter().zip(&expected).zip(&coords) {
                        // The stored bytes too: the palette's order, its bits and the indices.
                        let stored =
                            |b: &[Brick; 2]| format!("{:?} {:?}", b[0].view(), b[1].view());
                        assert!(
                            made == expected && stored(made) == stored(expected),
                            "{at:?} at {threads} threads, {bytes} bytes, {pass}"
                        );
                    }
                }
            }
        }
    }
}
