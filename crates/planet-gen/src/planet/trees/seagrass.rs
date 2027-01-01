//! **Seagrass** (#531): strands in the sea's water over warm sand, 1 to 5 m deep, on the same
//! lattice of columns as the blades of grass (`blades.rs`) and in the same cache of columns, so it
//! adds no budget of its own. Like the blades it is written with the ground of a brick, not as
//! Plants: there are no sites. A strand takes the place of water only.
//!
//! **A column has a strand** where its ground is sand between [`SHALLOWEST`] and [`DEEPEST`] under
//! the sea, the sea is warm ([`WARM_FROM`]), it is in a bed (a smooth field of the columns,
//! [`meadow`]) and its hash meets the bed's chance, thinned by the Planet's share of ground cover
//! ([`Planet::cover_density`]).
//!
//! **The levels.** 0 to [`SEA_PLANT_SHAPE_LEVELS`]: the strand, [`SHORTEST`] to [`REACH`] Voxels
//! of level 0 high, in Voxels of the level: a coarser level has fewer and wider ones over the same
//! share of the bed. Up to [`TINT_LEVEL`]: no geometry, the top of the bed takes the Material
//! [`SEAGRASS_BED`], a sand with the meadow's green in it. Above that the bed is its own.
//!
//! The floats are `+ - * /`, `sqrt` and comparisons only (ADR 0003).

use brick_store::{BrickView, Material, SEA_PLANT_SHAPE_LEVELS, SEAGRASS_MATERIAL};

use super::super::*;
use super::blade_columns::{Columns, Eval, Key, TILE, Tile};
use super::blades::{Blade, Mark, apply, draw, lean_of, meets, part};
use crate::biomes;

/// The Material of the bed of a meadow too far to have its strands (`materials.toml`).
pub const SEAGRASS_BED: Material = Material(209);

/// The depths of sea that seagrass stands in, in Voxels: 1 m to 5 m.
pub(in crate::planet) const SHALLOWEST: f64 = VOXELS_PER_METRE;
pub(in crate::planet) const DEEPEST: f64 = 5.0 * VOXELS_PER_METRE;
/// The shortest and the tallest strand, in Voxels: 20 to 60 cm, under the shallowest water.
const SHORTEST: u64 = 4;
pub(in crate::planet) const REACH: f64 = 12.0;
const _: () = assert!(REACH < SHALLOWEST);
/// The coldest sea that has seagrass, in degrees Celsius.
const WARM_FROM: f64 = 18.0;
/// The share of the columns in the middle of a bed that have a strand.
const CHANCE: f64 = 0.3;
/// The beds: the cells of the field's two octaves, in columns (12.8 m and 3.2 m), the value from
/// which a column is in a bed and the one from which the bed is full.
const BED_CELLS: (i32, i32) = (256, 64);
const BED_FROM: f64 = 0.55;
const BED_FULL: f64 = 0.65;
/// The value of the field from which a far column's bed is tinted: the middle of the thinning.
const TINT_FROM: f64 = 0.58;
/// The coarsest level whose bed is tinted: Voxels of 3.2 m, as wide as the finer octave.
const TINT_LEVEL: usize = 6;
const SALT: u64 = 0x7365_6167_7261_0531;

/// A smooth value in `[0, 1]` over the columns of a face, of cells `cell` columns wide.
pub(super) fn value(seed: u64, face: i32, column: [i32; 2], cell: i32) -> f64 {
    let at = column.map(|c| c.div_euclid(cell));
    let t = column.map(|c| (f64::from(c.rem_euclid(cell)) + 0.5) / f64::from(cell));
    let corner = |a: i32, b: i32| part(crate::hash(seed, [at[0] + a, at[1] + b, face]), 0);
    let near = corner(0, 0) + (corner(1, 0) - corner(0, 0)) * t[0];
    let far = corner(0, 1) + (corner(1, 1) - corner(0, 1)) * t[0];
    near + (far - near) * t[1]
}

/// The field of the beds at `column` (in columns of level 0) of `face`: the same at every level.
fn meadow(seed: u64, face: i32, column: [i32; 2]) -> f64 {
    0.65 * value(seed ^ 2, face, column, BED_CELLS.0)
        + 0.35 * value(seed ^ 3, face, column, BED_CELLS.1)
}

impl Planet {
    /// Writes the seagrass of the brick at `coord` of mip `level` into `brick`: strands in its
    /// water up to [`SEA_PLANT_SHAPE_LEVELS`], the bed's tint in its ground up to [`TINT_LEVEL`].
    pub(in crate::planet) fn grow_seagrass(
        &self,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        if !self.blades_on() || level > TINT_LEVEL {
            return;
        }
        // Strands take water and the tint takes ground: a brick all of the other has nothing.
        match brick.view() {
            BrickView::Air => return,
            BrickView::Solid(m) if (m == WATER) != (level <= SEA_PLANT_SHAPE_LEVELS) => return,
            _ => {}
        }
        let samples = Samples::new(level, coord);
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        // A Voxel of the tint may be two of its widths from the ground its column stands on.
        let slack = if level <= SEA_PLANT_SHAPE_LEVELS {
            0.0
        } else {
            2.0 * samples.size
        };
        if !self.seagrass_in_box(&corners, samples.radii(), slack) {
            return;
        }
        let _clock = super::count::scope(None, super::count::FIND);
        let marks = self.seagrass_marks(Columns::of_machine(), level, samples.corner([0; 3]), 8);
        apply(marks, brick);
    }

    /// Whether seagrass can be in the box of `corners`, between `near` and `far` from the centre,
    /// with `slack` Voxels more either way: never `false` where a strand is.
    pub(in crate::planet) fn seagrass_in_box(
        &self,
        corners: &[[f64; 3]; 8],
        (near, far): (f64, f64),
        slack: f64,
    ) -> bool {
        if !self.blades_on() {
            return false;
        }
        let sea = self.shape.sea;
        // A strand's height, and the widest Voxel that holds a part of one.
        let slack = slack + REACH + 8.0 + SLACK;
        if far < sea - DEEPEST - slack || near > sea - SHALLOWEST + slack {
            return false;
        }
        let (low, high) = self.ground_range_loose(corners, 1.0);
        if low > -SHALLOWEST || high < -DEEPEST {
            return false;
        }
        if near > sea + high.min(-SHALLOWEST) + slack || far < sea + low.max(-DEEPEST) - slack {
            return false;
        }
        // Where the map says which Biomes the box has, one of them must have sand.
        let table = biomes::table();
        self.map
            .ground_over_sized(corners, 1.0)
            .is_none_or(|set| set.biomes().iter().any(|&id| table.get(id).surface == SAND))
    }

    /// The Material that the seagrass gives the Voxel of `level` at `point`, where the rest leaves
    /// `now`: `now` where there is none.
    pub(in crate::planet) fn seagrass_at(
        &self,
        level: usize,
        point: [f64; 3],
        now: Option<Material>,
    ) -> Option<Material> {
        if !self.blades_on() || level > TINT_LEVEL || now.is_none() {
            return now;
        }
        let size = f64::from(1u32 << level);
        let sea = self.shape.sea;
        let radius = distance(point);
        let slack = REACH + 4.0 * size + SLACK;
        if radius > sea - SHALLOWEST + slack || radius < sea - DEEPEST - slack {
            return now;
        }
        self.seagrass_marks(Columns::of_machine(), level, point, 1)
            .into_iter()
            .find(|mark| now == mark.on)
            .map_or(now, |mark| Some(mark.material))
    }

    /// What the columns of seagrass do to the box of `n` cubed Voxels of `level`, the middle of
    /// the first at `first`, in the order of the columns.
    fn seagrass_marks(
        &self,
        columns: &Columns,
        level: usize,
        first: [f64; 3],
        n: usize,
    ) -> Vec<Mark> {
        let w = f64::from(1u32 << level);
        let tint = level > SEA_PLANT_SHAPE_LEVELS;
        let seed = self.map.seed() ^ SALT;
        let offset = (w - 1.0) / 2.0;
        let least = first.map(|f| ((f - offset) / w).ceil() * w + offset);
        let most = first.map(|f| (((f + n as f64 * w - offset) / w).ceil() - 1.0) * w + offset);
        // What a column's line must pass through to mark a Voxel of the box: a leaning tip is a
        // Voxel to one side of it.
        let by = if level == 0 { 2.0 } else { w / 2.0 } + 1e-3;
        let holds = (least.map(|c| c - by), most.map(|c| c + by));
        let mut tiles: Vec<([i32; 3], Arc<Tile>)> = Vec::new();
        let mut cache = detail::Cache::default();
        let mut carvers = None;
        let mut marks = Vec::new();
        // A tinted bed has every column of it, a strand only those of its chance.
        let lattice = (SALT, if tint { f64::INFINITY } else { CHANCE });
        self.columns_near(level, first, n, lattice, |face, cell, column, h, up| {
            if !meets(up, holds.0, holds.1) {
                return;
            }
            let tile = [face, cell[0].div_euclid(TILE), cell[1].div_euclid(TILE)];
            let at = match tiles.iter().position(|(held, _)| *held == tile) {
                Some(at) => at,
                None => {
                    let key = Key {
                        planet: self.caves.id() ^ SALT,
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
                .column(cell, || self.strand(tint, face, column, h, up, &mut cache));
            let Some(eval) = eval else {
                return;
            };
            let blade = Blade {
                up,
                ground: eval.radius,
                height: u64::from(eval.height),
                lean: (level == 0)
                    .then(|| lean_of(up, crate::hash(seed ^ 1, [column[0], column[1], face])))
                    .flatten(),
                body: eval.body,
                tip: eval.tip,
                surface: eval.surface,
            };
            let drawn = marks.len();
            draw(&blade, level, tint.then_some(0.5 - w), first, n, &mut marks);
            if marks.len() == drawn {
                return;
            }
            // A strand fills water; the tint takes the sand or the subsoil under it, whichever a
            // coarse Voxel there has.
            if tint {
                let under: Vec<Mark> = marks[drawn..]
                    .iter()
                    .map(|&mark| Mark {
                        on: Some(eval.body),
                        ..mark
                    })
                    .collect();
                marks.extend(under);
            } else {
                for mark in &mut marks[drawn..] {
                    mark.on = Some(WATER);
                }
            }
            let carvers = carvers.get_or_insert_with(|| {
                let span = (n - 1) as f64 * w / 2.0;
                let radius = distance(first.map(|c| c + span));
                let half = (span + w / 2.0) * 3f64.sqrt();
                let top = -SHALLOWEST;
                let shallowest = self.shape.sea - DEEPEST - (radius + half) - SLACK;
                self.carvers_near(&Samples { size: w, first }, shallowest, top)
            });
            if !carvers.is_empty()
                && self.carved(
                    up.map(|u| u * (eval.radius - 1.0)),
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

    /// What the ground gives the column whose way up is `up`, if seagrass stands on it (or, with
    /// `tint`, if its far bed is tinted): a function of the column alone.
    fn strand(
        &self,
        tint: bool,
        face: i32,
        column: [i32; 2],
        h: u64,
        up: [f64; 3],
        cache: &mut detail::Cache,
    ) -> Option<Eval> {
        // The field first: most columns are in no bed, and need not find their ground.
        let seed = self.map.seed() ^ SALT;
        let bed = meadow(seed, face, column);
        let chance_hit = part(h, 0);
        let kept = if tint {
            bed > TINT_FROM
        } else {
            let full = ((bed - BED_FROM) / (BED_FULL - BED_FROM)).clamp(0.0, 1.0);
            chance_hit < CHANCE * full * self.cover_density
        };
        if !kept {
            return None;
        }
        // The rivers kept from the last column would move this one's height in its last digits.
        cache.forget_near();
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        // The column's Biome is one of the blend's, at its own place or where the Biomes' own warp
        // moves it (#362): with no sand in either, its ground need not be found.
        let table = biomes::table();
        let no_sand = |blend: &crate::world_map::Blend| {
            blend.biomes.iter().all(|&b| table.get(b).surface != SAND)
        };
        if blend.temperature < WARM_FROM
            || (no_sand(&blend) && no_sand(&self.map.frayed_blend(up, 1.0, &mut cache.warp)))
        {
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
        let row = table.get(ground.biome());
        // Not on a reef, nor on rock, nor where the column's Biome has no sand.
        if ground.material(0.5) != SAND {
            return None;
        }
        let tall = 0.6 * value(seed ^ 4, face, column, BED_CELLS.1) + 0.4 * part(h, 16);
        let strand = SHORTEST + (tall * (REACH as u64 - SHORTEST + 1) as f64) as u64;
        Some(Eval {
            radius,
            height: strand.min(REACH as u64) as u8,
            // A strand is one Material; the tint's `body` is the subsoil it may also take.
            body: if tint {
                row.strata[1].1
            } else {
                SEAGRASS_MATERIAL
            },
            tip: if tint {
                SEAGRASS_BED
            } else {
                SEAGRASS_MATERIAL
            },
            surface: SAND,
            hardy: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planet::tests::planet;
    use brick_store::VoxelCoord;
    use std::sync::OnceLock;

    /// A dense Planet, whatever the machine that runs the tests.
    fn full() -> Planet {
        planet().clone().with_cover_density(1.0)
    }

    /// Ways up to meadows of the test Planet: warm sand under 2.5 m of sea with grass on it, found
    /// between a land texel of a warm coast and the sea texel beside it.
    fn meadows() -> &'static [[f64; 3]] {
        static MEADOWS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
        MEADOWS.get_or_init(|| {
            let full = full();
            let map = full.map();
            let unit = |d: [f64; 3]| {
                let length = distance(d);
                d.map(|c| c / length)
            };
            let height = |up: [f64; 3]| full.ground_height(up.map(|u| u * full.shape.sea));
            let mut found: Vec<[f64; 3]> = Vec::new();
            for face in 0..6 {
                for j in 1..map.size() - 1 {
                    for i in 1..map.size() - 1 {
                        let (here, next) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                        if (here.elevation < 0) == (next.elevation < 0) {
                            continue;
                        }
                        let mut a = unit(map.texel_direction(face, i, j));
                        let mut b = unit(map.texel_direction(face, i + 1, j));
                        if map.fields_and_blend_at(a).1.temperature < WARM_FROM {
                            continue;
                        }
                        if here.elevation < 0 {
                            std::mem::swap(&mut a, &mut b);
                        }
                        for _ in 0..30 {
                            let middle = unit(std::array::from_fn(|k| (a[k] + b[k]) / 2.0));
                            if height(middle) > -2.5 * VOXELS_PER_METRE {
                                a = middle;
                            } else {
                                b = middle;
                            }
                        }
                        if block(&full, 0, b)
                            .iter()
                            .any(|&c| strands(&full.brick(c)) > 20)
                        {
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

    /// The bricks of `level` that hold the box of 3.2 m around the bed under `up`, to the strands'
    /// tips.
    fn block(planet: &Planet, level: usize, up: [f64; 3]) -> Vec<BrickCoord> {
        let sea = planet.shape.sea;
        let ground = sea + planet.ground_height(up.map(|u| u * sea));
        let at = up.map(|u| u * (ground + REACH / 2.0));
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = at.map(|c| ((c - 32.0) / width).floor() as i32);
        let high = at.map(|c| ((c + 32.0) / width).floor() as i32);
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

    fn voxels(brick: &Brick) -> impl Iterator<Item = ([u8; 3], Option<Material>)> {
        (0..512usize).map(|k| {
            let local = [k & 7, k >> 3 & 7, k >> 6].map(|v| v as u8);
            (local, brick.get(local))
        })
    }

    fn strands(brick: &Brick) -> usize {
        voxels(brick)
            .filter(|(_, m)| *m == Some(SEAGRASS_MATERIAL))
            .count()
    }

    fn make(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            planet.brick(coord)
        } else {
            planet.coarse_brick(level, coord)
        }
    }

    #[test]
    fn strands_take_the_place_of_water_over_sand_one_to_five_metres_deep() {
        let full = full();
        let bare = full.clone().without_blades();
        assert_eq!(meadows().len(), 3, "the test Planet has meadows");
        let mut count = 0;
        for &up in meadows() {
            for coord in block(&full, 0, up) {
                let (with, without) = (full.brick(coord), bare.brick(coord));
                let samples = Samples::new(0, coord);
                for (local, material) in voxels(&with) {
                    let was = without.get(local);
                    if material == was {
                        continue;
                    }
                    count += 1;
                    assert_eq!((was, material), (Some(WATER), Some(SEAGRASS_MATERIAL)));
                    let at = samples.at(local);
                    let radius = distance(at);
                    let under = -full.ground_height(at.map(|c| c * full.shape.sea / radius));
                    // Within a Voxel's slack of the column the strand stands on, which may lean.
                    assert!(
                        (SHALLOWEST - 3.0..=DEEPEST + 3.0).contains(&under),
                        "{under} Voxels of sea"
                    );
                    let above = radius - (full.shape.sea - under);
                    assert!(
                        (-3.0..=REACH + 3.0).contains(&above),
                        "{above} over the bed"
                    );
                }
            }
        }
        assert!(count > 100, "{count} Voxels of seagrass");
    }

    #[test]
    fn a_brick_of_strands_keeps_within_its_shape_budget() {
        // Every strand is at most REACH high and a column in CHANCE has one: no brick is half
        // seagrass, and a strand never breaks the surface.
        let full = full();
        let mut most = 0;
        for &up in meadows() {
            for coord in block(&full, 0, up) {
                most = most.max(strands(&full.brick(coord)));
            }
        }
        assert!((1..=256).contains(&most), "{most} Voxels in one brick");
    }

    #[test]
    fn strands_to_level_2_then_a_tinted_bed_to_level_6_then_the_bed_alone() {
        let full = full();
        let bare = full.clone().without_blades();
        let up = meadows()[0];
        for level in 0..=8 {
            let (mut shapes, mut tinted, mut changed) = (0, 0, 0);
            for coord in block(&full, level, up) {
                let with = make(&full, level, coord);
                shapes += strands(&with);
                tinted += voxels(&with)
                    .filter(|(_, m)| *m == Some(SEAGRASS_BED))
                    .count();
                changed += usize::from(with != make(&bare, level, coord));
            }
            match level {
                0..=SEA_PLANT_SHAPE_LEVELS => assert!(shapes > 0 && tinted == 0, "{level}"),
                _ if level <= TINT_LEVEL => assert!(shapes == 0, "{level}"),
                _ => assert_eq!(changed, 0, "level {level}"),
            }
            if level == 3 || level == 4 {
                assert!(tinted > 0, "no tinted bed at level {level}");
            }
        }
    }

    #[test]
    fn a_coarse_level_keeps_the_volume_of_the_strands() {
        let full = full();
        // The bricks of level 2 and their children, so every level covers the same space.
        let mut volume = [0u64; 3];
        for &up in meadows() {
            for coord in block(&full, 2, up) {
                let mut at = vec![coord];
                for level in (0..3).rev() {
                    for &c in &at {
                        volume[level] += (strands(&make(&full, level, c)) as u64) << (3 * level);
                    }
                    at = at
                        .iter()
                        .flat_map(|c| {
                            (0..8).map(move |k| {
                                BrickCoord(std::array::from_fn(|a| 2 * c.0[a] + (k >> a & 1)))
                            })
                        })
                        .collect();
                }
            }
        }
        for level in 1..3 {
            let share = volume[level] as f64 / volume[0] as f64;
            assert!(
                (0.6..1.7).contains(&share),
                "level {level}: {share}, {volume:?}"
            );
        }
    }

    #[test]
    fn the_point_and_the_brick_agree_and_a_thin_planet_keeps_a_share_of_the_strands() {
        let full = full();
        let thin = planet().clone().with_cover_density(0.35);
        let (mut all, mut kept) = (0, 0);
        for &up in meadows() {
            for level in [0, 1, 2, 3] {
                for coord in block(&full, level, up).into_iter().take(12) {
                    let brick = make(&full, level, coord);
                    let samples = Samples::new(level, coord);
                    for (local, material) in voxels(&brick).step_by(7) {
                        let at = samples.at(local);
                        if level == 0 {
                            let coord = VoxelCoord(at.map(|c| c as i32));
                            assert_eq!(full.voxel(coord), material, "{coord:?}");
                        }
                        if matches!(material, Some(SEAGRASS_MATERIAL | SEAGRASS_BED)) {
                            assert_eq!(
                                full.seagrass_at(level, at, Some(WATER))
                                    .filter(|&m| m != WATER)
                                    .or_else(|| full.seagrass_at(level, at, Some(SAND)))
                                    .filter(|&m| m != SAND),
                                material,
                                "level {level} {at:?}"
                            );
                        }
                    }
                    if level == 0 {
                        all += strands(&brick);
                        let few = thin.brick(coord);
                        kept += strands(&few);
                        for (local, m) in voxels(&few) {
                            if m == Some(SEAGRASS_MATERIAL) {
                                assert_eq!(brick.get(local), m, "a strand of the thin one alone");
                            }
                        }
                    }
                }
            }
        }
        assert!(kept > 0 && kept < all, "{kept} of {all}");
    }

    #[test]
    fn a_brick_with_strands_and_every_brick_over_it_may_have_sea_plants() {
        let full = full();
        let mut with = 0;
        for &up in meadows() {
            for coord in block(&full, 0, up) {
                if strands(&full.brick(coord)) == 0 {
                    continue;
                }
                with += 1;
                let mut above = coord;
                for level in 0..=12 {
                    assert!(full.sea_plants_may_stand(level, above), "{level} {above:?}");
                    assert!(!full.clear_water(level, above), "{level} {above:?}");
                    above = above.parent();
                }
            }
        }
        assert!(with > 10, "{with} bricks");
        // And not where the sea is deep, or there is none.
        let bare = full.clone().without_blades();
        for &up in meadows() {
            for coord in block(&full, 0, up) {
                // Without the blades only the mangroves of a shore near by (#533) may.
                let low = coord.0.map(|c| f64::from(c) * f64::from(BRICK_SIZE));
                let high = low.map(|l| l + f64::from(BRICK_SIZE));
                let corners = std::array::from_fn(|i| {
                    std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] })
                });
                let mangroves = bare.mangroves_in_box(&corners, radii_of_box(low, high));
                assert_eq!(bare.sea_plants_may_stand(0, coord), mangroves);
            }
            let deep = up.map(|u| u * (full.shape.sea - 20.0 * VOXELS_PER_METRE));
            let high = up.map(|u| u * (full.shape.sea + 2.0 * VOXELS_PER_METRE));
            for at in [deep, high] {
                let brick = BrickCoord(VoxelCoord(at.map(|c| c as i32)).brick().0);
                assert!(!full.sea_plants_may_stand(0, brick), "{at:?}");
            }
        }
    }

    #[test]
    fn the_seagrass_is_the_same_at_1_4_and_all_threads() {
        let full = full();
        let coords: Vec<(usize, BrickCoord)> = [0, 1, 2, 3]
            .into_iter()
            .flat_map(|level| {
                block(&full, level, meadows()[0])
                    .into_iter()
                    .map(move |c| (level, c))
            })
            .collect();
        let made = |threads: usize| {
            machine::par_map(&coords, 4, threads, |&(level, coord)| {
                make(&full, level, coord)
            })
        };
        let one = made(1);
        for threads in machine::thread_counts([4, machine::threads()]) {
            assert!(made(threads) == one, "{threads} threads");
        }
    }
}
