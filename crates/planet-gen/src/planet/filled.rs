//! The bricks of plain ground on the CPU (#777): the whole-number fill of [`crate::fill`] (#781),
//! so that the CPU and the GPU have one definition of that ground. Each region of bricks is asked
//! once whether it is plain ([`Planet::plain`]); the heights and columns of each tile are kept for
//! all the bricks and threads; and a brick that is wholly over or wholly deep under the ground of
//! its region is told from the region's least and greatest height, with none of its Voxels.
//!
//! Everything kept is a function of its key alone, so what is held or dropped changes no byte.

use std::sync::{Arc, OnceLock};

use brick_store::{Brick, BrickCoord};

use super::plain::{NotPlain, Region};
use super::surface::{skin_reach, skinned, subsoil_end};
use super::tiles::{self, Kept, of_tile};
use super::{DEEP_ROCK, Planet, ROUNDING, SLACK, Samples, WATER, distance, radii_of_box};
use crate::biomes::{self, BiomeId};
use crate::fill::{self, Column, Filled, Ground, Place, SIDE};
#[cfg(test)]
use crate::heights::HeightMaker;
use crate::heights::{TILE, TileKey};
use crate::{detail, rivers, vines};

/// Points along a side of the square whose least and greatest height a tile keeps.
const BLOCK: usize = 8;
/// Blocks along a tile's side.
const BLOCKS: usize = TILE / BLOCK;
/// About the bytes of a kept tile: its heights, blocks and columns.
const TILE_BYTES: usize = TILE * TILE * 4 + BLOCKS * BLOCKS * 8 + SIDE * SIDE * 16;
/// About the bytes of a kept region.
const REGION_BYTES: usize = 128;

/// What the fill reads of one tile.
pub(crate) struct FillTile {
    /// The heights, asked for by the first brick that reads them.
    heights: OnceLock<Heights>,
    /// The columns, asked for by the first Voxel that needs them.
    columns: OnceLock<Box<[Column]>>,
}

struct Heights {
    /// The ground at each point, row by row, in 1/256 Voxel over the sea.
    ground: Box<[i32]>,
    /// The least and the greatest ground of each block of points, row by row.
    blocks: [(i32, i32); BLOCKS * BLOCKS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Plain,
    /// Plain but that the skin of vines may paint it ([`Planet::lay_skin`]).
    Skin,
    /// Plain but that a Cave may carve it.
    Cave,
    /// Both: the skin, then the Cave.
    SkinCave,
    /// Made Voxel by Voxel.
    Other,
}

/// What is known of one region of bricks.
struct Plan {
    kind: Kind,
    /// The least and the greatest ground under the region on each face of the cube.
    bounds: [OnceLock<(i32, i32)>; 6],
}

type RegionKey = (u8, [i32; 3]);

/// What is kept for the fill of one Planet.
pub(super) struct Caches {
    tiles: Kept<TileKey, Arc<FillTile>>,
    regions: Kept<RegionKey, Arc<Plan>>,
    rows: Vec<i32>,
    beds: OnceLock<Vec<i32>>,
    /// Set by a test, to work plain bricks out Voxel by Voxel.
    #[cfg(test)]
    off: std::sync::atomic::AtomicBool,
}

impl Caches {
    /// Room for `budget` bytes.
    pub(super) fn new(budget: u64) -> Caches {
        let regions = budget / 32;
        Caches {
            tiles: Kept::new(budget - regions, TILE_BYTES),
            regions: Kept::new(regions, REGION_BYTES),
            rows: fill::rows(),
            beds: OnceLock::new(),
            #[cfg(test)]
            off: Default::default(),
        }
    }
}

/// The tiles that one brick reads.
struct Under<'a> {
    planet: &'a Planet,
    tiles: &'a [(TileKey, Arc<FillTile>)],
}

fn of_brick(tiles: &[(TileKey, Arc<FillTile>)], key: TileKey) -> &FillTile {
    let found = tiles.iter().find(|(k, _)| *k == key);
    &found.expect("a tile of the brick").1
}

impl Ground for Under<'_> {
    fn height(&self, tile: TileKey, i: usize, j: usize) -> i32 {
        self.planet.heights(tile, of_brick(self.tiles, tile)).ground[j * TILE + i]
    }

    fn column(&self, tile: TileKey, i: usize, j: usize) -> Column {
        let columns = of_brick(self.tiles, tile)
            .columns
            .get_or_init(|| self.planet.fill_columns(tile).into());
        columns[j * SIDE + i]
    }
}

/// What the fill knows of one brick: where it is among the tile points and the tiles it reads,
/// kept while the brick's Voxels, and those beside it, are asked one at a time.
pub(crate) struct Stand {
    key: (u8, [i32; 3]),
    place: Place,
    tiles: Vec<(TileKey, Arc<FillTile>)>,
}

/// The fill's Voxel at a point: where its ground's height is read, its altitude and its column.
/// The same for the fill and for the path that works Voxels out one by one.
#[derive(Clone, Copy)]
pub(super) struct FillVoxel {
    /// Where the Voxel is among the tile points.
    pub(super) place: tiles::Place,
    /// Its altitude over the sea, in 1/256 Voxel.
    pub(super) alt: i32,
    pub(super) column: Column,
}

/// How far over the sea a single Voxel is still the fill's, in Voxels (210 km): far above any
/// ground, and half of what the fill's altitudes hold, which are i32s of 1/256 Voxel (419 km).
const FILL_CEILING: f64 = 4_194_304.0;

/// A height in Voxels over the sea in the fill's whole numbers, 1/256 Voxel.
pub(super) fn fill_fixed(height: f64) -> i32 {
    (height * 256.0).round() as i32
}

/// A brick made by the fill, and the highest ground of its region, in Voxels from the centre.
pub(super) struct FilledBrick {
    pub(super) brick: Brick,
    pub(super) top: f64,
}

impl Planet {
    /// Whether the bricks of mip `level` can be the fill's: the level has tiles, none of which
    /// reaches too far off its face, and no canopy tints its ground.
    /// True of every level from 0 up to some level, and false above it.
    pub fn fills(&self, level: usize) -> bool {
        self.tiles.any()
            && level + 2 <= usize::from(self.tiles.levels())
            && level <= self.plant_levels
    }

    fn fill_plan(&self, level: u8, coord: BrickCoord) -> (Region, Arc<Plan>) {
        let region = Region::holding(level, coord);
        let key = (level, region.first);
        let shard = region.first.iter().fold(u32::from(level), |sum, &c| {
            sum.wrapping_mul(31)
                .wrapping_add(c.div_euclid(Region::BRICKS as i32) as u32)
        });
        if let Some(plan) = self.filled.regions.get(shard, &key) {
            return (region, plan);
        }
        // Made outside the lock: two threads may ask once each, with the same answer.
        let kind = match self.plain(region) {
            Ok(()) => Kind::Plain,
            // The last reason asked, so the only one.
            Err(NotPlain::Vines) => Kind::Skin,
            // The first reason found: the ones after a Cave are asked here.
            Err(NotPlain::Cave) if self.region_may_vine(region) => Kind::SkinCave,
            Err(NotPlain::Cave) => Kind::Cave,
            Err(_) => Kind::Other,
        };
        let plan = Arc::new(Plan {
            kind,
            bounds: Default::default(),
        });
        self.filled.regions.insert(shard, key, plan.clone());
        (region, plan)
    }

    fn fill_tile(&self, key: TileKey) -> Arc<FillTile> {
        let shard = of_tile((key.level, key.face, key.at[0], key.at[1]));
        if let Some(tile) = self.filled.tiles.get(shard, &key) {
            return tile;
        }
        let tile = Arc::new(FillTile {
            heights: OnceLock::new(),
            columns: OnceLock::new(),
        });
        self.filled.tiles.insert(shard, key, tile.clone());
        tile
    }

    /// The heights of the tile `key`, made now if no brick has read them.
    fn heights<'a>(&self, key: TileKey, tile: &'a FillTile) -> &'a Heights {
        tile.heights.get_or_init(|| self.made_heights(key))
    }

    fn made_heights(&self, key: TileKey) -> Heights {
        let ground: Box<[i32]> = self.tiles.ground_of(&self.map, key).into();
        let blocks = std::array::from_fn(|n| {
            let (bx, by) = (n % BLOCKS, n / BLOCKS);
            let mut range = (i32::MAX, i32::MIN);
            for y in by * BLOCK..(by + 1) * BLOCK {
                for &height in &ground[y * TILE + bx * BLOCK..][..BLOCK] {
                    range = (range.0.min(height), range.1.max(height));
                }
            }
            range
        });
        Heights { ground, blocks }
    }

    /// The least and the greatest ground at the points that the bricks of `region` over `face` can
    /// read.
    fn region_ground(&self, region: Region, face: usize) -> (i32, i32) {
        let size = f64::from(1u32 << region.level);
        let voxels = f64::from(region.bricks) * f64::from(brick_store::BRICK_SIZE);
        let low: [f64; 3] = region
            .first
            .map(|c| f64::from(c) * f64::from(brick_store::BRICK_SIZE) * size + (size - 1.0) / 2.0);
        let high = low.map(|c| c + (voxels - 1.0) * size);
        let cells = fill::cells_over(self.shape.sea, region.level, face, low, high);
        // The point before, for rounding, and the two after, for the blend and rounding.
        let [across, up] = cells.map(|[a, b]| (a - 1, b + 2));
        let tile = TILE as i64;
        let block = BLOCK as i64;
        let (mut least, mut most) = (i32::MAX, i32::MIN);
        for ty in up.0.div_euclid(tile)..=up.1.div_euclid(tile) {
            for tx in across.0.div_euclid(tile)..=across.1.div_euclid(tile) {
                let key = TileKey {
                    face: face as u8,
                    level: region.level,
                    at: [tx as i32, ty as i32],
                };
                let tile_here = self.fill_tile(key);
                let held = self.heights(key, &tile_here);
                // The blocks of this tile that the range reaches.
                let reach = |(a, b): (i64, i64), t: i64| {
                    let first = (a - t * tile).clamp(0, tile - 1) / block;
                    let last = (b - t * tile).clamp(0, tile - 1) / block;
                    first as usize..=last as usize
                };
                for by in reach(up, ty) {
                    for bx in reach(across, tx) {
                        let (low, high) = held.blocks[by * BLOCKS + bx];
                        (least, most) = (least.min(low), most.max(high));
                    }
                }
            }
        }
        (least, most)
    }

    /// [`Planet::solid_below`] of the brick at `coord` of level 0, where the ground that the fill
    /// reads for it decides (#562): `None` where it does not. In a plain region, and one that is
    /// plain but for a Cave, the ground is the fill's, with no river, Glacier or added Formation.
    /// So a brick that reaches over sea level and the highest ground under it is not solid below,
    /// and one wholly under the lowest ground is, unless a Cave may carve it. The second is told
    /// of more bricks than the Planet's looser bounds prove, each of them solid all the same. A
    /// brick of the sea's water is left to the Planet.
    pub(super) fn filled_solid_below(&self, coord: BrickCoord) -> Option<bool> {
        #[cfg(test)]
        if self.filled.off.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        if !self.fills(0) {
            return None;
        }
        let (_, plan) = self.fill_plan(0, coord);
        if plan.kind == Kind::Other {
            return None;
        }
        let low = coord
            .0
            .map(|c| f64::from(c) * f64::from(brick_store::BRICK_SIZE));
        let high = low.map(|l| l + f64::from(brick_store::BRICK_SIZE));
        let (near, far) = radii_of_box(low, high);
        let sea = self.shape.sea;
        // The brick's own ground, which is closer than its region's and read from the same tiles.
        let own = Region {
            level: 0,
            first: coord.0,
            bricks: 1,
        };
        let (least, most) = self.region_ground(own, fill::face(0, coord));
        let [least, most] = [least, most].map(|h| sea + f64::from(h) / 256.0);
        // A Voxel to spare each way, for the rounding of the two.
        if far >= sea && far > most + ROUNDING {
            return Some(false);
        }
        let carved = matches!(plan.kind, Kind::Cave | Kind::SkinCave);
        // Deep under, the middle of the Planet is no face's: left to the Planet.
        (!carved && near > sea / 2.0 && far + ROUNDING < least).then_some(true)
    }

    /// The least ground, in Voxels over the sea, under the Voxels of the level-0 brick at
    /// `coord`, from the very tile points the fill reads. So it needs no [`tiles::MARGIN`].
    /// `None` where the fill does not make that ground.
    pub(super) fn least_plain_ground(&self, coord: BrickCoord) -> Option<f64> {
        #[cfg(test)]
        if self.filled.off.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        if !self.fills(0) {
            return None;
        }
        let (_, plan) = self.fill_plan(0, coord);
        if plan.kind == Kind::Other {
            return None;
        }
        let brick = Region {
            level: 0,
            first: coord.0,
            bricks: 1,
        };
        let (least, _) = self.region_ground(brick, fill::face(0, coord));
        // Room for the fill's rounding, as in [`Planet::filled_terrain`].
        Some(f64::from(least.saturating_sub(2)) / 256.0)
    }

    /// The terrain of the brick at `coord` of mip `level`, sampled at `samples`, if it is plain
    /// ground, or plain ground that only a Cave may change.
    pub(super) fn filled_terrain(
        &self,
        level: usize,
        coord: BrickCoord,
        samples: &Samples,
    ) -> Option<FilledBrick> {
        #[cfg(test)]
        if self.filled.off.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        if !self.fills(level) {
            return None;
        }
        let (region, plan) = self.fill_plan(level as u8, coord);
        if plan.kind == Kind::Other {
            return None;
        }
        let face = fill::face(level as u8, coord);
        let (least, most) = *plan.bounds[face].get_or_init(|| self.region_ground(region, face));
        let (near, far) = samples.radii();
        let sea = self.shape.sea;
        // The Voxels' altitudes in 1/256 Voxel, with room for the fill's rounding.
        let bottom = ((near - sea) * 256.0).floor() as i64 - 2;
        let top = ((far - sea) * 256.0).ceil() as i64 + 2;
        // Over all the ground: air over the sea, and all water under its ice.
        let ice = i64::from(fill::ice_depth(level as u32));
        let mut brick = if bottom >= i64::from(most.max(0)) {
            Brick::AIR
        } else if bottom >= i64::from(most) && top < -ice {
            Brick::solid(WATER)
        } else if i64::from(least) - top >= i64::from(fill::deep_from(level as u32)) {
            Brick::solid(DEEP_ROCK)
        } else {
            let mut brick = self.fill_brick(level as u8, coord).brick();
            // Not for a brick all too deep for the skin.
            let deepest_skinned = (skin_reach(samples.size) * 256.0) as i64;
            if matches!(plan.kind, Kind::Skin | Kind::SkinCave)
                && i64::from(most) - bottom > 0
                && i64::from(least) - top < deepest_skinned
            {
                self.lay_skin(level, coord, &mut brick);
            }
            brick
        };
        let [low, high] = [least, most].map(|h| f64::from(h) / 256.0);
        if matches!(plan.kind, Kind::Cave | Kind::SkinCave) && !brick.is_air() {
            let shallowest = sea + low - far - SLACK;
            let carvers = self.carvers_near(samples, shallowest, high);
            if !carvers.is_empty() {
                self.carve(samples, &carvers, &mut brick);
            }
        }
        Some(FilledBrick {
            brick,
            top: sea + high,
        })
    }

    /// Lays the skin of vines (#530) on the brick at `coord` of mip `level`, as the fill made it:
    /// with it, the fill's brick has the bytes of the Voxel-by-Voxel path, on ground that only the
    /// skin keeps from being plain ([`NotPlain::Vines`]). Call it before anything grows on the
    /// brick. Where no column round the brick is bare rock of a Biome with vines, it costs a read
    /// of those columns, so it may be called on any brick of plain ground.
    pub fn lay_skin(&self, level: usize, coord: BrickCoord, brick: &mut Brick) {
        if brick.is_air() {
            return;
        }
        let place = Place::new(self.shape.sea, level as u8, coord);
        let tiles = self.brick_tiles(&place);
        let under = Under {
            planet: self,
            tiles: &tiles,
        };
        // The Biome of a column whose bare rock can wear the skin: its own.
        let bare = |column: &Column| {
            let row = biomes::table().get(BiomeId((column.flags & 255) as u8));
            (column.flags >> 16 & fill::ROCKY != 0 && row.vines > 0.0).then_some(row)
        };
        if !fill::any_column(&place, &under, |column| bare(column).is_some()) {
            return;
        }
        let samples = Samples::new(level, coord);
        let size = samples.size;
        let solid = brick.solid_mask();
        let mut stand = Some(Stand {
            key: (level as u8, coord.0),
            place,
            tiles,
        });
        let mut cache = detail::Cache::for_brick(size);
        cache.for_brick = true;
        let mut painted = [false; 512];
        for (i, paint) in painted.iter_mut().enumerate() {
            if solid[i / 64] >> (i % 64) & 1 == 0 {
                continue;
            }
            let local = [i & 7, i >> 3 & 7, i >> 6].map(|c| c as u8);
            let point = samples.at(local);
            let voxel = self.fill_at(point, size, &mut stand);
            let voxel = voxel.expect("a Voxel of a level that the fill makes");
            let Some(row) = bare(&voxel.column) else {
                continue;
            };
            let below = |height: f64| {
                let depth = fill_fixed(height) - voxel.alt;
                f64::from(fill::seen_depth(level as u32, depth)) / 256.0
            };
            let deepest = subsoil_end(row).min(skin_reach(size));
            // The height first: it is cheap, and most of a brick is too deep.
            let ground = (self.tiles).sample(
                &self.map,
                self.shape.sea,
                voxel.place,
                Some(&mut cache.tile),
            );
            if below(ground.height) >= deepest {
                continue;
            }
            // As `Planet::ground_below` works them out, to the last bit.
            let (fields, blend) = self
                .map
                .fields_and_blend_sized(point, size, &mut cache.warp);
            let radius = distance(point);
            let (relief, steepening) =
                self.shaped_at(point, radius, fields, size, &mut cache, Some(voxel.place));
            let height = fields.elevation + relief.offset;
            let depth = below(height);
            *paint = depth < subsoil_end(row)
                && !(relief.bank && depth < rivers::BANK_DEPTH)
                && skinned(
                    self,
                    row.vines,
                    depth,
                    height,
                    blend.slope * steepening,
                    point,
                    size,
                );
        }
        if !painted.contains(&true) {
            return;
        }
        let voxels: [u16; 512] = std::array::from_fn(|i| {
            if painted[i] {
                return vines::CLIFF_VINE.0;
            }
            let local = [i & 7, i >> 3 & 7, i >> 6].map(|c| c as u8);
            brick.get(local).map_or(0, |material| material.0)
        });
        // The palette in the order the Voxels first take them, as the Voxel-by-Voxel path's.
        *brick = Filled::of(&voxels).brick();
    }

    /// The fill's Voxel whose middle is `point`, `size` Voxels wide, if the fill makes its level
    /// and the point is such a middle, whatever its region holds. `held` keeps the last brick's.
    pub(super) fn fill_at(
        &self,
        point: [f64; 3],
        size: f64,
        held: &mut Option<Stand>,
    ) -> Option<FillVoxel> {
        let (level, grid) = self.fill_grid(point, size)?;
        let coord = BrickCoord(grid.map(|c| c.div_euclid(8)));
        let key = (level, coord.0);
        if held.as_ref().is_none_or(|stand| stand.key != key) {
            let place = Place::new(self.shape.sea, level, coord);
            let tiles = self.brick_tiles(&place);
            *held = Some(Stand { key, place, tiles });
        }
        let stand = held.as_ref().expect("held above");
        let place = &stand.place;
        let at = fill::voxel_at(place, grid.map(|c| c.rem_euclid(8)));
        let under = Under {
            planet: self,
            tiles: &stand.tiles,
        };
        Some(FillVoxel {
            place: tiles::Place {
                level,
                face: place.face as u8,
                at: std::array::from_fn(|a| {
                    i64::from(place.origin[a]) * fill::CELL + i64::from(at[a])
                }),
            },
            alt: at[2],
            column: fill::column_at(place, &under, at),
        })
    }

    /// The level and the Voxel of its grid whose middle `point` is, if the fill makes the level
    /// and its whole numbers hold the point's altitude ([`FILL_CEILING`]).
    fn fill_grid(&self, point: [f64; 3], size: f64) -> Option<(u8, [i32; 3])> {
        if distance(point) > self.shape.sea + FILL_CEILING {
            return None;
        }
        let level = (size as u32).trailing_zeros();
        if !self.fills(level as usize) || size != f64::from(1u32 << level) {
            return None;
        }
        let grid = point.map(|c| (c - (size - 1.0) / 2.0) / size);
        if grid.iter().any(|c| c.fract() != 0.0) {
            return None;
        }
        Some((level as u8, grid.map(|c| c as i32)))
    }

    /// Whether the fill says what the Voxels `size` wide are made of.
    pub(super) fn fills_size(&self, size: f64) -> bool {
        self.fills((size as u32).trailing_zeros() as usize) && (size as u32).is_power_of_two()
    }

    /// The fill's Biome rows and the beds' words.
    pub(super) fn fill_words(&self) -> (&[i32], &[i32]) {
        let beds = self.filled.beds.get_or_init(|| self.fill_beds());
        (&self.filled.rows, beds)
    }

    fn brick_tiles(&self, place: &Place) -> Vec<(TileKey, Arc<FillTile>)> {
        let keys = place.tiles().into_iter();
        keys.map(|key| (key, self.fill_tile(key))).collect()
    }

    fn fill_brick(&self, level: u8, coord: BrickCoord) -> Filled {
        self.fill_at_place(&Place::new(self.shape.sea, level, coord))
    }

    /// The fill's brick at `place`, whatever its region holds, from the tiles, rows and beds the
    /// Planet keeps: the bytes that the GPU's pass must make.
    ///
    /// # Panics
    ///
    /// If the Planet has no tiles ([`Planet::plain`] refuses every region of such a Planet), or
    /// none that reach the brick.
    pub fn fill_at_place(&self, place: &Place) -> Filled {
        let tiles = self.brick_tiles(place);
        let under = Under {
            planet: self,
            tiles: &tiles,
        };
        let beds = self.filled.beds.get_or_init(|| self.fill_beds());
        fill::fill(&self.filled.rows, beds, place, &under)
    }

    /// The one Material of the brick at `coord` of mip `level`, all of it in the ground, whatever
    /// its region holds, if the fill's columns prove it for any ground from `low` to `high`
    /// Voxels above the sea. See [`fill::one_material`].
    pub(super) fn filled_stratum(
        &self,
        level: u8,
        coord: BrickCoord,
        (low, high): (f64, f64),
    ) -> Option<u16> {
        let place = Place::new(self.shape.sea, level, coord);
        let tiles = self.brick_tiles(&place);
        let under = Under {
            planet: self,
            tiles: &tiles,
        };
        let beds = self.filled.beds.get_or_init(|| self.fill_beds());
        // 1/256 Voxel of room each way for the rounding of the bounds.
        let ground = (
            fill_fixed(low).saturating_sub(1),
            fill_fixed(high).saturating_add(1),
        );
        fill::one_material(&self.filled.rows, beds, &place, &under, ground)
    }

    /// The fill's Material at `point`, a Voxel `size` Voxels wide, if the point is the middle of
    /// a Voxel of its level and its region is plain: `Some(None)` for air. A Cave is not carved
    /// here.
    pub(super) fn filled_voxel(&self, point: [f64; 3], size: f64) -> Option<Option<u16>> {
        let (level, grid) = self.fill_grid(point, size)?;
        let coord = BrickCoord(grid.map(|c| c.div_euclid(8)));
        let (_, plan) = self.fill_plan(level, coord);
        // Where the skin may be, the Voxel is asked in full.
        if !matches!(plan.kind, Kind::Plain | Kind::Cave) {
            return None;
        }
        let place = Place::new(self.shape.sea, level, coord);
        let tiles = self.brick_tiles(&place);
        let under = Under {
            planet: self,
            tiles: &tiles,
        };
        let beds = self.filled.beds.get_or_init(|| self.fill_beds());
        let local = grid.map(|c| c.rem_euclid(8));
        let material = fill::voxel(&self.filled.rows, beds, &place, &under, local);
        Some((material != 0).then_some(material))
    }

    /// Makes a tile's ground for the tests, without keeping it.
    #[cfg(test)]
    pub(super) fn made_ground(&self, keys: &[TileKey]) -> fill::Made {
        let maker = HeightMaker::new(&self.map);
        let made = machine::par_map(keys, 1, machine::threads(), |&key| {
            (key, (maker.tile(key), self.fill_columns(key)))
        });
        fill::Made(made.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::sync::atomic::Ordering;

    use brick_store::{
        BrickStore, BrickView, KELP_BLADE_MATERIAL, KELP_MATERIAL, KELP_WATER_MATERIAL, Material,
        SEAGRASS_MATERIAL, VoxelCoord, children_with_solid,
    };

    use super::*;
    use crate::biomes;
    use crate::planet::plain::tests::{Border, borders};
    use crate::planet::trees::BARK_MATERIALS;
    use crate::planet::{ICE, PlanetSource, split_ground_budget};
    use crate::vines::CLIFF_VINE;
    use crate::world_map::{WORLD_MAP_SIZE, WorldMap};

    /// The bricks, Voxel by Voxel from the fill's definition on ground made for them.
    fn defined(planet: &Planet, bricks: &[(u8, BrickCoord)]) -> Vec<Brick> {
        let place = |&(level, coord): &(u8, BrickCoord)| Place::new(planet.shape.sea, level, coord);
        // Each tile once, however many bricks read it.
        let keys: BTreeSet<TileKey> = bricks.iter().flat_map(|b| place(b).tiles()).collect();
        let made = planet.made_ground(&keys.into_iter().collect::<Vec<_>>());
        let (rows, beds) = (fill::rows(), planet.fill_beds());
        machine::par_map(bricks, 8, machine::threads(), |brick| {
            let place = place(brick);
            Filled::Mixed(Box::new(std::array::from_fn(|i| {
                let local = [i & 7, i >> 3 & 7, i >> 6].map(|c| c as i32);
                fill::voxel(&rows, &beds, &place, &made, local)
            })))
            .brick()
        })
    }

    /// The machine's tile budget, at its floor and at its ceiling, is shared out whole, and the
    /// fill's caches hold no more than their share of it.
    #[test]
    fn the_fills_caches_keep_within_their_share_at_the_floor_and_the_ceiling() {
        for budget in [machine::TILE_CACHE_FLOOR, machine::TILE_CACHE_CEILING] {
            let (tiles, fill) = split_ground_budget(budget);
            assert_eq!(tiles + fill, budget);
            let caches = Caches::new(fill);
            let tiles = caches.tiles.room() as u64 * TILE_BYTES as u64;
            let regions = caches.regions.room() as u64 * REGION_BYTES as u64;
            assert!(tiles + regions <= fill, "{tiles} + {regions} in {fill}");
            // At the floor there is still room for the tiles of the ground near by.
            assert!(caches.tiles.room() >= 1000, "{}", caches.tiles.room());
        }
    }

    /// A Voxel far over the sea is air at any height, also where its altitude does not fit in the
    /// fill's whole numbers any more (419 km up it was once rock).
    #[test]
    fn a_voxel_is_air_however_far_it_is_over_the_ground() {
        let planet = Planet::new(WorldMap::for_tests(1));
        let ways = [
            [1.0, 0.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.3, 0.5, -0.8],
            [-0.6, 0.6, 0.5],
        ];
        // 100, 209, 210, 400, 420, 800 and 2,000 km.
        for km in [100.0, 209.0, 210.0, 400.0, 420.0, 800.0, 2000.0] {
            for way in ways {
                let length = distance(way);
                let out = planet.shape.sea + km * 20_000.0;
                let at = VoxelCoord(way.map(|c| (c / length * out).round() as i32));
                assert_eq!(planet.voxel(at), None, "{km} km over the sea, {way:?}");
            }
        }
    }

    /// Plain ground has one definition: `Planet::terrain` gives the bytes of #781's fill, at
    /// every level, in the air, at the ground and deep, on any number of threads.
    #[test]
    fn plain_ground_has_the_bytes_of_the_fill_on_any_threads() {
        let mut planet = Planet::new(WorldMap::for_tests(1));
        let spawn = planet.spawn();
        // The axis nearest to up at the Spawn.
        let up = (0..3).fold(0, |a, b| {
            if spawn[b].abs() > spawn[a].abs() {
                b
            } else {
                a
            }
        });
        let mut bricks = Vec::new();
        for level in 0..4u8 {
            let width = f64::from(8u32 << level);
            let home = BrickCoord(spawn.map(|c| (c / width).floor() as i32));
            let home = Region::holding(level, home);
            let (mut found, mut why) = (0, BTreeMap::new());
            // Out from the Spawn's region, ring by ring over the ground, until enough are plain.
            'out: for ring in 0..24_i32 {
                for x in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(z.abs()) != ring {
                            continue;
                        }
                        for y in [0, -1, 1] {
                            let mut region = home;
                            region.first[(up + 1) % 3] += x * 8;
                            region.first[(up + 2) % 3] += z * 8;
                            region.first[up] += y * 8 * spawn[up].signum() as i32;
                            match planet.plain(region) {
                                Ok(()) => found += 1,
                                Err(e) => {
                                    *why.entry(format!("{e:?}")).or_insert(0) += 1;
                                    continue;
                                }
                            }
                            // Every third brick: all heights of the region, in a third of the time.
                            bricks.extend(region.coords().step_by(3).map(|c| (level, c)));
                        }
                        if found >= 8 {
                            break 'out;
                        }
                    }
                }
            }
            println!("level {level}: {found} plain, passed over {why:?}");
            assert!(found > 0, "no plain region near the Spawn at level {level}");
        }
        let expected = defined(&planet, &bricks);
        let mixed = expected
            .iter()
            .filter(|b| !b.is_air() && !matches!(b.view(), BrickView::Solid(_)));
        println!("{} bricks, {} mixed", bricks.len(), mixed.count());
        // Room for almost nothing too: what is dropped changes no byte.
        let most = split_ground_budget(machine::TILE_CACHE_CEILING).1;
        for (threads, budget) in [(1, most), (4, 0), (machine::threads(), most)] {
            // Nothing kept from the run before.
            planet.filled = Arc::new(Caches::new(budget));
            let made = machine::par_map(&bricks, 8, threads, |&(level, coord)| {
                planet.terrain(usize::from(level), coord)
            });
            for ((&(level, coord), made), expected) in bricks.iter().zip(&made).zip(&expected) {
                assert!(
                    made == expected,
                    "level {level} {coord:?} on {threads} threads"
                );
            }
        }
    }

    /// Where `planet`'s bricks of `level` near `up` lie: the brick at the ground there.
    fn home(planet: &Planet, up: [f64; 3], level: u8) -> BrickCoord {
        let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = up.map(|c| c / length);
        let width = f64::from(8u32 << level);
        let height = planet.ground_height(up);
        BrickCoord(up.map(|c| (c * (planet.shape.sea + height) / width).floor() as i32))
    }

    /// Directions spread evenly over the sphere: a spiral by the golden angle.
    // The points only choose where to look: nothing of the ground follows from their last bit.
    #[allow(clippy::disallowed_methods)]
    fn directions() -> impl Iterator<Item = [f64; 3]> {
        const N: u32 = 20_000;
        (0..N).map(|n| {
            let z = 1.0 - (2.0 * f64::from(n) + 1.0) / f64::from(N);
            let round = f64::from(n) * 2.399_963_229_728_653;
            let flat = (1.0 - z * z).sqrt();
            [flat * round.cos(), flat * round.sin(), z]
        })
    }

    /// The first direction whose ground `wanted` takes: its height in Voxels over the sea, and the
    /// Biome there.
    fn sea_place(planet: &Planet, wanted: impl Fn(f64, &biomes::Biome) -> bool) -> [f64; 3] {
        directions()
            .find(|up| {
                let at = up.map(|c| c * planet.shape.sea);
                let biome = biomes::table().get(planet.biome_at(at, 1.0));
                wanted(planet.ground_height(at), biome)
            })
            .expect("such a sea")
    }

    const SEA_PLANTS: [Material; 4] = [
        SEAGRASS_MATERIAL,
        KELP_MATERIAL,
        KELP_BLADE_MATERIAL,
        KELP_WATER_MATERIAL,
    ];

    /// Whether the brick holds seagrass or kelp.
    fn sea_plants(brick: &Brick) -> bool {
        let plant = |m: &Material| SEA_PLANTS.contains(m);
        match brick.view() {
            BrickView::Air => false,
            BrickView::Solid(material) => plant(&material),
            BrickView::Mixed { palette, .. } => palette.iter().any(plant),
        }
    }

    /// Seagrass and kelp stand beside the reefs that the fill makes, never on a Voxel of one.
    #[test]
    fn no_sea_plant_stands_on_a_reef_voxel() {
        let planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
        let (mut plants, mut reefs, mut places) = (0, 0, 0);
        for up in directions() {
            let at = up.map(|c| c * planet.shape.sea);
            let height = planet.ground_height(at);
            let depth = f64::from(biomes::table().get(planet.biome_at(at, 1.0)).reef_depth);
            if !(height < -20.0 && height > -depth + 20.0) {
                continue;
            }
            let home = home(&planet, up, 0);
            if planet.plain(Region::holding(0, home)).is_err() {
                continue;
            }
            places += 1;
            let major = (0..3).fold(0, |a, b| if up[b].abs() > up[a].abs() { b } else { a });
            let rise = up[major].signum() as i32;
            let dressed = |coord: BrickCoord| {
                let mut brick = planet.terrain(0, coord);
                planet.dress(0, coord, &mut brick);
                brick
            };
            for i in 0..81 {
                let mut coord = home;
                coord.0[(major + 1) % 3] += i % 9 - 4;
                coord.0[(major + 2) % 3] += i / 9 - 4;
                coord.0[major] -= 3 * rise;
                let mut under = dressed(coord);
                for _ in 0..7 {
                    coord.0[major] += rise;
                    let brick = dressed(coord);
                    for at in 0..512u32 {
                        let local = [at & 7, at >> 3 & 7, at >> 6].map(|c| c as u8);
                        let here = brick.get(local);
                        reefs += usize::from(here.map(|m| m.0) == Some(fill::REEF));
                        if !here.is_some_and(|m| SEA_PLANTS.contains(&m)) {
                            continue;
                        }
                        plants += 1;
                        // The Voxel under it, towards the centre along the nearest axis.
                        let mut low = local;
                        let step = i32::from(local[major]) - rise;
                        low[major] = step.rem_euclid(8) as u8;
                        let below = if (0..8).contains(&step) {
                            brick.get(low)
                        } else {
                            under.get(low)
                        };
                        assert_ne!(
                            below.map(|m| m.0),
                            Some(fill::REEF),
                            "a plant on a reef at {coord:?} {local:?}"
                        );
                    }
                    under = brick;
                }
            }
            if plants > 0 && reefs > 0 && places >= 3 {
                break;
            }
            if places >= 40 {
                break;
            }
        }
        assert!(
            plants > 0 && reefs > 0,
            "{plants} plant and {reefs} reef Voxels at {places} places"
        );
    }

    /// Points of sea level where a sea that freezes meets one that does not, for Voxels `size`
    /// wide: found between pairs of near directions, and halved down to the border.
    fn freezing_borders(planet: &Planet, size: f64, most: usize) -> Vec<[f64; 3]> {
        let unit = |d: [f64; 3]| {
            let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
            d.map(|c| c / length)
        };
        let sea_there = |up: [f64; 3]| {
            let at = up.map(|c| c * planet.shape.sea);
            let biome = biomes::table().get(planet.biome_at(at, size));
            (planet.ground_height(at) < -4.0 * size).then_some(biome.sea_ice)
        };
        let mut found = Vec::new();
        for up in directions() {
            let other = unit([up[0] + 0.02, up[1] - 0.015, up[2] + 0.01]);
            let (Some(a), Some(b)) = (sea_there(up), sea_there(other)) else {
                continue;
            };
            if a == b {
                continue;
            }
            let [mut from, mut to] = if a { [up, other] } else { [other, up] };
            for _ in 0..30 {
                let middle = unit(std::array::from_fn(|k| from[k] + to[k]));
                match sea_there(middle) {
                    Some(true) => from = middle,
                    Some(false) => to = middle,
                    None => break,
                }
            }
            if sea_there(to) == Some(false) {
                found.push(to.map(|c| c * planet.shape.sea));
                if found.len() == most {
                    break;
                }
            }
        }
        found
    }

    /// At a border between a sea that freezes and one that does not, a brick just outside the
    /// freezing Biome can still take ice from a column of the fill beside it. No shortcut may
    /// call such a brick all water, and no water proof may pass it (#562).
    #[test]
    fn the_ice_at_a_freezing_border_is_the_same_by_every_path() {
        let planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
        for level in 5..=7u8 {
            let size = f64::from(1u32 << level);
            let width = 8.0 * size;
            let borders = freezing_borders(&planet, size, 60);
            assert!(!borders.is_empty(), "level {level}: no freezing border");
            let mut bricks = BTreeSet::new();
            for at in borders {
                let under = 1.0 - size / planet.shape.sea;
                let home = at.map(|c| (c * under / width).floor() as i32);
                for i in 0..27 {
                    let step = [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1];
                    bricks.insert(std::array::from_fn::<i32, 3, _>(|a| home[a] + step[a]));
                }
            }
            let bricks: Vec<BrickCoord> = bricks.into_iter().map(BrickCoord).collect();
            let made = |off: bool| {
                planet.filled.off.store(off, Ordering::Relaxed);
                machine::par_map(&bricks, 1, machine::threads(), |&coord| {
                    planet.terrain(usize::from(level), coord)
                })
            };
            let (slow, fast) = (made(true), made(false));
            let (mut ice, mut proved, mut differ, mut wrong) = (0, 0, 0, 0);
            for (i, &coord) in bricks.iter().enumerate() {
                let has_ice = (0..512u32).any(|n| {
                    let local = [n & 7, n >> 3 & 7, n >> 6].map(|c| c as u8);
                    fast[i].get(local) == Some(ICE)
                });
                let see_through = planet.see_through(usize::from(level), coord);
                ice += usize::from(has_ice);
                proved += usize::from(see_through);
                differ += usize::from(slow[i] != fast[i]);
                // The proof is about the Voxels of level 0, which are water under the ice's
                // thickness whatever the sea: a coarse brick's thicker ice is no fault there.
                let low = coord.0.map(|c| f64::from(c) * width);
                let (_, far) = radii_of_box(low, low.map(|l| l + width));
                let shell = far >= planet.shape.sea - f64::from(fill::ICE_THICKNESS);
                wrong += usize::from(see_through && has_ice && shell);
            }
            println!(
                "level {level}: {} bricks, {ice} with ice, {proved} proved see-through",
                bricks.len()
            );
            assert!(
                ice > 0 && proved > 0,
                "level {level}: {ice} ice, {proved} proved"
            );
            assert_eq!(
                (differ, wrong),
                (0, 0),
                "level {level}: bricks that differ by path, and iced bricks proved see-through"
            );
        }
    }

    /// A sea brick is proved see-through and clear water only if the fill makes it all water, and
    /// sea plants are written into filled water as into any.
    #[test]
    fn filled_water_is_as_proved_and_holds_the_sea_plants() {
        let planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
        let (mut planted, mut clear, mut places) = (0, 0, 0);
        for up in directions() {
            let height = planet.ground_height(up.map(|c| c * planet.shape.sea));
            // From 1 to 8 m of water.
            if !(-160.0..-20.0).contains(&height) {
                continue;
            }
            let home = home(&planet, up, 0);
            if planet.plain(Region::holding(0, home)).is_err() {
                continue;
            }
            places += 1;
            // Up from the floor to the surface, along the axis nearest to up.
            let major = (0..3).fold(0, |a, b| if up[b].abs() > up[a].abs() { b } else { a });
            for rise in 0..21 {
                let mut coord = home;
                coord.0[major] += rise * up[major].signum() as i32;
                let mut brick = planet.terrain(0, coord);
                if planet.clear_water(0, coord) {
                    assert_eq!(brick, Brick::solid(WATER), "{coord:?}");
                    clear += 1;
                }
                let bare = brick.clone();
                planet.dress(0, coord, &mut brick);
                if brick != bare && sea_plants(&brick) {
                    planted += 1;
                    assert!(!planet.clear_water(0, coord), "{coord:?} has plants");
                }
            }
            if places >= 200 && planted > 0 && clear > 0 {
                break;
            }
        }
        assert!(
            planted > 0 && clear > 0,
            "{planted} planted and {clear} clear bricks at {places} places"
        );
    }

    /// Whether the GPU maker takes the region: plain, or refused only for the vines, whose skin it
    /// lays on the fill.
    fn taken(planet: &Planet, region: Region) -> bool {
        matches!(planet.plain(region), Ok(()) | Err(NotPlain::Vines))
    }

    /// A region of `level` that the GPU maker takes where `wanted` takes the sea's place: the one
    /// that holds sea level there, or the ground there with `at_ground`. The first of the first 200
    /// such directions whose brick there holds `with`, if one is asked for.
    fn sea_region(
        planet: &Planet,
        level: u8,
        at_ground: bool,
        with: Option<Material>,
        wanted: impl Fn(f64, &biomes::Biome) -> bool,
    ) -> Option<(Region, BrickCoord)> {
        let width = f64::from(8u32 << level);
        directions()
            .filter(|up| {
                let at = up.map(|c| c * planet.shape.sea);
                let biome = biomes::table().get(planet.biome_at(at, 1.0));
                wanted(planet.ground_height(at), biome)
            })
            .take(200)
            .map(|up| {
                let coord = if at_ground {
                    home(planet, up, level)
                } else {
                    BrickCoord(up.map(|c| (c * planet.shape.sea / width).floor() as i32))
                };
                (Region::holding(level, coord), coord)
            })
            .find(|&(region, coord)| {
                taken(planet, region)
                    && with.is_none_or(|material| {
                        let brick = planet.terrain(usize::from(level), coord);
                        (0..512u32).any(|n| {
                            let local = [n & 7, n >> 3 & 7, n >> 6].map(|c| c as u8);
                            brick.get(local) == Some(material)
                        })
                    })
            })
    }

    /// The sea, its ice and its reefs are the same by every path at every level: `terrain` on 1, 4
    /// and all threads, the fill's definition, and Voxel by Voxel. A region beside a refused
    /// one is compared on both sides of the face too.
    #[test]
    fn the_sea_is_the_same_by_every_path_at_every_level() {
        let mut planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
        let most = split_ground_budget(machine::TILE_CACHE_CEILING).1;
        let mut faces = 0;
        for level in 0..=8u8 {
            let reef = |h: f64, b: &biomes::Biome| h < -10.0 && h > -f64::from(b.reef_depth) + 10.0;
            let found = [
                (
                    "open",
                    sea_region(&planet, level, false, None, |h, _| {
                        (-160.0..-20.0).contains(&h)
                    }),
                ),
                (
                    "floor",
                    sea_region(&planet, level, true, None, |h, _| {
                        (-160.0..-20.0).contains(&h)
                    }),
                ),
                (
                    "shore",
                    sea_region(&planet, level, false, None, |h, _| h.abs() < 4.0),
                ),
                (
                    "ice",
                    sea_region(&planet, level, false, None, |h, b| b.sea_ice && h < -10.0),
                ),
                (
                    "reef",
                    sea_region(&planet, level, true, Some(Material(fill::REEF)), reef),
                ),
            ];
            // The 27 bricks round each place, in its region.
            let mut bricks = BTreeSet::new();
            let mut beside = BTreeSet::new();
            for (name, found) in found {
                let Some((region, coord)) = found else {
                    println!("level {level}: the maker takes no {name} region");
                    continue;
                };
                for c in region.coords() {
                    if (0..3).all(|a| (c.0[a] - coord.0[a]).abs() <= 1) {
                        bricks.insert(c.0);
                    }
                }
                // Both sides of a face to a refused region, if this one has such a neighbour.
                let face = (0..6).find_map(|face| {
                    let (axis, up) = (face / 2, face % 2 == 1);
                    let mut other = region;
                    other.first[axis] += if up { 8 } else { -8 };
                    let why = planet.plain(other).err()?;
                    (why != NotPlain::Vines).then_some((axis, up, why))
                });
                if let Some((axis, up, why)) = face {
                    faces += 1;
                    println!("level {level}: {name} lies beside a region refused for {why:?}");
                    let edge = region.first[axis] + if up { 7 } else { 0 };
                    for c in region.coords().filter(|c| c.0[axis] == edge) {
                        let mut over = c;
                        over.0[axis] += if up { 1 } else { -1 };
                        // A quarter of the face is enough to find a seam.
                        if (c.0[(axis + 1) % 3] + c.0[(axis + 2) % 3]) % 4 == 0 {
                            beside.extend([c.0, over.0]);
                        }
                    }
                }
            }
            bricks.extend(beside);
            let at: Vec<(u8, BrickCoord)> =
                bricks.into_iter().map(|c| (level, BrickCoord(c))).collect();
            let made = |planet: &Planet, threads: usize| {
                machine::par_map(&at, 1, threads, |&(level, coord)| {
                    planet.terrain(usize::from(level), coord)
                })
            };
            planet
                .filled
                .off
                .store(true, std::sync::atomic::Ordering::Relaxed);
            let slow = made(&planet, machine::threads());
            let fill = defined(&planet, &at);
            for (threads, budget) in [(1, most), (4, 0), (machine::threads(), most)] {
                // Nothing kept from the run before.
                planet.filled = Arc::new(Caches::new(budget));
                for (i, brick) in made(&planet, threads).iter().enumerate() {
                    let coord = at[i].1;
                    if brick != &slow[i] {
                        let mut pairs: BTreeMap<(u16, u16), u32> = BTreeMap::new();
                        for n in 0..512u32 {
                            let local = [n & 7, n >> 3 & 7, n >> 6].map(|c| c as u8);
                            let [a, b] = [&slow[i], brick].map(|b| b.get(local).map_or(0, |m| m.0));
                            if a != b {
                                *pairs.entry((a, b)).or_default() += 1;
                            }
                        }
                        let why = planet.plain(Region::holding(level, coord));
                        panic!(
                            "level {level} {coord:?} on {threads} threads, plain {why:?}: \
                             (Voxel by Voxel, fill path) {pairs:?}, the fill's definition is \
                             Voxel by Voxel: {}",
                            fill[i] == slow[i]
                        );
                    }
                }
            }
            let (mut water, mut ice, mut reefs, mut clear) = (0, 0, 0, 0);
            let sea = planet.shape.sea;
            // The fill's altitude is blended from a brick's corners, 7 Voxels apart, so on the
            // round sea it lies a little off the Voxel's own.
            let across = f64::from(7u32 << level);
            let slack = 3.0 * across * across / (8.0 * sea) + fill::ALT_ROUNDING;
            for (i, &(_, coord)) in at.iter().enumerate() {
                // The fill's definition holds for what the maker takes: a region refused for a
                // river, ice or a Cave is not the fill's.
                let region = Region::holding(level, coord);
                if taken(&planet, region) {
                    let mut made = fill[i].clone();
                    if planet.plain(region).is_err() {
                        planet.lay_skin(usize::from(level), coord, &mut made);
                    }
                    assert!(
                        made == slow[i],
                        "level {level} {coord:?}: the fill is not the Voxel-by-Voxel ground"
                    );
                }
                if planet.clear_water(usize::from(level), coord) {
                    assert_eq!(slow[i], Brick::solid(WATER), "level {level} {coord:?}");
                    clear += 1;
                }
                let samples = Samples::new(usize::from(level), coord);
                let open = taken(&planet, region);
                for n in 0..512u32 {
                    let local = [n & 7, n >> 3 & 7, n >> 6].map(|c| c as u8);
                    // The sea is where sea level says, whatever the paths agree on.
                    if open {
                        let height = distance(samples.at(local)) - sea;
                        match slow[i].get(local).map(|m| m.0) {
                            None => assert!(height >= -slack, "air at {height} at {coord:?}"),
                            Some(m) if m == WATER.0 || m == ICE.0 => {
                                assert!(height < slack, "water at {height} at {coord:?}");
                            }
                            _ => {}
                        }
                    }
                    match slow[i].get(local).map(|m| m.0) {
                        Some(m) if m == WATER.0 => water += 1,
                        Some(m) if m == ICE.0 => ice += 1,
                        Some(m) if m == fill::REEF => reefs += 1,
                        _ => {}
                    }
                }
            }
            println!(
                "level {level}: {} bricks, {water} water, {ice} ice, {reefs} reef Voxels, {clear} clear",
                at.len()
            );
            assert!(water > 0, "no water at level {level}");
            assert!(ice > 0, "no sea ice at level {level}");
            assert!(reefs > 0, "no reef at level {level}");
        }
        assert!(faces > 0, "no face to a refused region compared");
    }

    /// The first plain region of `level` found near one of `places`, out from it ring by ring
    /// over the ground; if there is none, why the regions passed over are not plain.
    fn plain_region_near(
        planet: &Planet,
        places: &[[f64; 3]],
        level: u8,
    ) -> Result<Region, BTreeMap<String, u32>> {
        let mut why = BTreeMap::new();
        for &up in places {
            // The axis nearest to up at the place.
            let major = (0..3).fold(0, |a, b| if up[b].abs() > up[a].abs() { b } else { a });
            let home = Region::holding(level, home(planet, up, level));
            for ring in 0..6_i32 {
                for x in -ring..=ring {
                    for z in -ring..=ring {
                        if x.abs().max(z.abs()) != ring {
                            continue;
                        }
                        for y in [0, -1, 1] {
                            let mut region = home;
                            region.first[(major + 1) % 3] += x * 8;
                            region.first[(major + 2) % 3] += z * 8;
                            region.first[major] += y * 8 * up[major].signum() as i32;
                            match planet.plain(region) {
                                Ok(()) => return Ok(region),
                                Err(e) => *why.entry(format!("{e:?}")).or_insert(0) += 1,
                            }
                        }
                    }
                }
            }
        }
        Err(why)
    }

    /// The first region of `level` that `wanted` takes among those holding the ground under
    /// points spread evenly over the whole of `planet`, in the order of the points.
    // The points only choose where to look: nothing of the ground follows from their last bit.
    #[allow(clippy::disallowed_methods)]
    fn region_anywhere(
        planet: &Planet,
        level: u8,
        wanted: impl Fn(Region) -> bool + Sync,
    ) -> Option<Region> {
        const POINTS: u32 = 400_000;
        (0..POINTS).step_by(1000).find_map(|from| {
            let points: Vec<u32> = (from..from + 1000).collect();
            let found = machine::par_map(&points, 50, machine::threads(), |&k| {
                let y = 1.0 - 2.0 * (f64::from(k) + 0.5) / f64::from(POINTS);
                let turn = f64::from(k) * 2.399_963_229_728_653;
                let across = (1.0 - y * y).sqrt();
                let up = [across * turn.cos(), y, across * turn.sin()];
                // The one that holds the ground: those above it are all air.
                let region = Region::holding(level, home(planet, up, level));
                wanted(region).then_some(region)
            });
            found.into_iter().flatten().next()
        })
    }

    /// A buried brick is left out only if [`Planet::solid_below`] proves it and its neighbours
    /// solid. With bounds [`tiles::MARGIN`] wide, a whole layer of full bricks under the ground
    /// was kept (#562). Plain ground is read itself, so a brick 2 to 6 Voxels under it is proven.
    #[test]
    fn a_brick_a_little_under_plain_ground_is_proven_solid() {
        let planet = Planet::new(WorldMap::for_tests(1));
        let up = planet.spawn();
        let region = plain_region_near(&planet, &[up], 0).expect("plain ground near the Spawn");
        let (sea, side) = (planet.shape.sea, Region::BRICKS as i32);
        let (mut under, mut proven) = (0, 0);
        for n in 0..side * side * side {
            let coord = BrickCoord(std::array::from_fn(|a| {
                region.first[a] + (n / side.pow(a as u32)) % side
            }));
            let low = coord.0.map(|c| f64::from(c) * 8.0);
            let far = crate::planet::radii_of_box(low, low.map(|c| c + 8.0)).1;
            // The least ground at the brick's own Voxels, asked one by one.
            let least = (0..512)
                .map(|v| {
                    let at = [v % 8, v / 8 % 8, v / 64];
                    planet.ground_height(std::array::from_fn(|a| low[a] + f64::from(at[a])))
                })
                .fold(f64::INFINITY, f64::min);
            let clear = sea + least - far;
            let solid = planet.solid_below(0, coord);
            if solid {
                let brick = planet.brick(coord);
                for v in 0..512_u32 {
                    let at = [(v % 8) as u8, (v / 8 % 8) as u8, (v / 64) as u8];
                    assert!(brick.get(at).is_some(), "{coord:?} is not full");
                }
            }
            if (2.0..6.0).contains(&clear) {
                under += 1;
                proven += u32::from(solid);
            }
        }
        assert!(under >= 8, "only {under} bricks a little under the ground");
        assert!(
            proven * 10 >= under * 8,
            "{proven} of {under} bricks a little under the ground are proven solid"
        );
    }

    /// The two paths give one ground: a brick of plain ground worked out Voxel by Voxel has the
    /// fill's bytes, at every level that fills, on faces, edges and corners of the cube, and so
    /// has a brick beside one that is not plain only for what lies elsewhere in its region. A
    /// level above 3 is compared in a plain region of it too, with ground in the bricks compared.
    ///
    /// At level 8 the fill makes no ground on this Planet, only sky. Its regions are 1.6 km
    /// wide, and each that holds ground has sea, water, ice, a Cave or vines somewhere: of
    /// 42,632 found under 2,000,000 points, not one was plain (1,072 were refused for a Cave
    /// first, 6,194 for ice, 16,011 for the sea, 19,027 for water, 328 for vines). A region
    /// refused for a Cave alone would still be filled and then carved, but here those may have
    /// vines too. The test looks for one each time, and compares it if there is one.
    #[test]
    fn the_voxel_by_voxel_ground_has_the_bytes_of_the_fill() {
        let planet = Planet::new(WorldMap::for_tests(1));
        // The fill makes the levels up to 8, those of the Plants' shapes.
        let filled: Vec<u8> = (0..)
            .take_while(|&level| planet.fills(level))
            .map(|l| l as u8)
            .collect();
        assert_eq!(filled, (0..=8).collect::<Vec<u8>>(), "the levels that fill");
        let mut places = vec![planet.spawn()];
        // Faces, edges (two of them on each side), and corners of the cube.
        places.extend([
            [1.0, 0.1, 0.2],
            [-0.1, -1.0, 0.3],
            [0.2, 0.3, -1.0],
            [1.0, 1.0, 0.2],
            [0.4, -1.0, 1.0],
            [-1.0, 0.1, -1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, -1.0],
        ]);
        // The shore, a sea that freezes and a reef.
        places.extend([
            sea_place(&planet, |h, _| h.abs() < 4.0),
            sea_place(&planet, |h, b| b.sea_ice && h < -10.0),
            sea_place(&planet, |h, b| {
                h < -10.0 && h > -f64::from(b.reef_depth) + 10.0
            }),
        ]);
        let mut bricks: BTreeMap<(u8, [i32; 3]), bool> = BTreeMap::new();
        for &level in filled.iter().filter(|&&level| level < 5) {
            for &up in &places {
                let home = home(&planet, up, level);
                for i in 0..27 {
                    let step = [i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1];
                    let coord = BrickCoord(std::array::from_fn(|a| home.0[a] + step[a]));
                    let plain = planet.plain(Region::holding(level, coord)).is_ok();
                    bricks.insert((level, coord.0), plain);
                }
            }
        }
        // Above level 3 a region is 100 m wide or more and seldom plain near a place's middle:
        // look further out for one.
        for &level in filled.iter().filter(|&&level| level >= 4) {
            let region = if level < 8 {
                plain_region_near(&planet, &places, level)
                    .or_else(|why| {
                        region_anywhere(&planet, level, |r| planet.plain(r).is_ok()).ok_or(why)
                    })
                    .unwrap_or_else(|why| panic!("level {level}: no plain region, by them {why:?}"))
            } else {
                let made = |r: Region| {
                    planet.fill_plan(r.level, BrickCoord(r.first)).1.kind != Kind::Other
                };
                let Some(region) = region_anywhere(&planet, level, made) else {
                    println!("level {level}: the fill makes no region that holds ground");
                    continue;
                };
                region
            };
            let plain = planet.plain(region).is_ok();
            // Every third brick: all heights of the region, in a third of the time.
            bricks.extend(region.coords().step_by(3).map(|c| ((level, c.0), plain)));
        }
        let bricks: Vec<_> = bricks.into_iter().collect();
        let made = |off: bool| {
            planet
                .filled
                .off
                .store(off, std::sync::atomic::Ordering::Relaxed);
            machine::par_map(&bricks, 1, machine::threads(), |&((level, coord), _)| {
                planet.terrain(usize::from(level), BrickCoord(coord))
            })
        };
        let slow = made(true);
        let at: Vec<_> = bricks
            .iter()
            .map(|&((level, coord), _)| (level, BrickCoord(coord)))
            .collect();
        let fill = defined(&planet, &at);
        // Level and plain or not to the bricks, the differing bricks, the differing Voxels and
        // the pairs of Materials.
        let mut tally: BTreeMap<(u8, bool), (u32, u32, u32)> = BTreeMap::new();
        let mut pairs: BTreeMap<(u8, bool, u16, u16), u32> = BTreeMap::new();
        for ((&((level, coord), plain), slow), fill) in bricks.iter().zip(&slow).zip(&fill) {
            let count = tally.entry((level, plain)).or_default();
            count.0 += 1;
            let mut differ = 0;
            for i in 0..512 {
                let local = [i % 8, i / 8 % 8, i / 64].map(|c| c as u8);
                let [a, b] = [slow, fill].map(|b| b.get(local).map_or(0, |m| m.0));
                if a != b {
                    differ += 1;
                    *pairs.entry((level, plain, a, b)).or_default() += 1;
                }
            }
            if differ > 0 {
                count.1 += 1;
                count.2 += differ;
                if plain && count.1 < 4 {
                    println!("level {level} {coord:?}: {differ} differ");
                }
            }
        }
        println!("(level, plain): (bricks, differing bricks, Voxels) {tally:?}");
        println!("(level, plain, Voxel by Voxel, fill): Voxels {pairs:?}");
        // Not one Voxel of difference, plain or not: the sea and its ice are the fill's too.
        for &level in &filled {
            if level == 8 && bricks.iter().all(|&((of, _), _)| of != level) {
                continue;
            }
            // Air against air says nothing: some brick compared at the level has ground, and is
            // plain where a level has plain ground.
            let ground = bricks
                .iter()
                .zip(&slow)
                .filter(|&(&((of, _), plain), brick)| {
                    of == level && (plain || level == 8) && !brick.is_air()
                })
                .count();
            println!("level {level}: {ground} bricks with ground compared");
            assert!(ground > 0, "no ground compared at level {level}");
        }
        assert!(pairs.is_empty(), "differences: {pairs:?}");
    }

    /// Places with steep rock in a Biome with vines, by the map alone, in the order of points
    /// spread evenly over `planet`. (Test Planet 1's vined ground is too gentle for any skin of
    /// its own.)
    // The points only choose where to look: nothing of the ground follows from their last bit.
    #[allow(clippy::disallowed_methods)]
    fn vined_places(planet: &Planet) -> Vec<[f64; 3]> {
        const POINTS: u32 = 400_000;
        let table = crate::biomes::table();
        let points: Vec<u32> = (0..POINTS).collect();
        let found = machine::par_map(&points, 1000, machine::threads(), |&k| {
            let y = 1.0 - 2.0 * (f64::from(k) + 0.5) / f64::from(POINTS);
            let turn = f64::from(k) * 2.399_963_229_728_653;
            let across = (1.0 - y * y).sqrt();
            let up = [across * turn.cos(), y, across * turn.sin()];
            let point = up.map(|c| c * planet.sea_radius());
            let mut warp = Default::default();
            let (fields, blend) = planet.map.fields_and_blend_sized(point, 1.0, &mut warp);
            let vines = blend.biomes.iter().zip(blend.weights);
            let vines = vines.fold(0.0, |all, (&b, w)| all + w * table.get(b).vines);
            (fields.elevation > 20.0 && blend.slope >= 0.6 && vines > 0.2).then_some(up)
        });
        found.into_iter().flatten().collect()
    }

    /// The Voxels of the vines in the brick.
    fn skin(brick: &Brick) -> usize {
        (0..512)
            .map(|i| [i % 8, i / 8 % 8, i / 64].map(|c: u32| c as u8))
            .filter(|&local| brick.get(local) == Some(CLIFF_VINE))
            .count()
    }

    /// The bricks of `level`, by the fill or, if `off`, Voxel by Voxel.
    fn ground_of(
        planet: &Planet,
        level: u8,
        bricks: &[BrickCoord],
        off: bool,
        threads: usize,
    ) -> Vec<Brick> {
        planet
            .filled
            .off
            .store(off, std::sync::atomic::Ordering::Relaxed);
        machine::par_map(bricks, 1, threads, |&coord| {
            planet.terrain(usize::from(level), coord)
        })
    }

    /// The vines' skin laid on the fill gives the bytes of the Voxel-by-Voxel ground: on steep
    /// ground in a Biome with vines, at every level that has skin, on any number of threads.
    /// Level 8 has none: the noise of the vines' patches never reaches its threshold there.
    #[test]
    fn the_skin_laid_on_the_fill_has_the_bytes_of_the_voxel_by_voxel_ground() {
        let planet = Planet::new(WorldMap::for_tests(3));
        let places = vined_places(&planet);
        for level in 0..8u8 {
            let made = |bricks: &[BrickCoord], off, threads| {
                ground_of(&planet, level, bricks, off, threads)
            };
            // The first two regions, in the order of the places, whose ground has skin.
            let (mut bricks, mut slow) = (Vec::new(), Vec::new());
            let (mut tried, mut kept) = (BTreeSet::new(), 0);
            for &up in &places {
                let region = Region::holding(level, home(&planet, up, level));
                if !tried.insert(region.first) || planet.plain(region) != Err(NotPlain::Vines) {
                    continue;
                }
                let some: Vec<BrickCoord> = region.coords().step_by(3).collect();
                let ground = made(&some, true, machine::threads());
                if ground.iter().map(skin).sum::<usize>() == 0 {
                    continue;
                }
                bricks.extend(some);
                slow.extend(ground);
                kept += 1;
                if kept == 2 {
                    break;
                }
            }
            let painted: usize = slow.iter().map(skin).sum();
            println!(
                "level {level}: {kept} regions, {painted} skin, {} tried",
                tried.len()
            );
            assert!(painted > 0, "no skin compared at level {level}");
            for threads in [1, 4, machine::threads()] {
                let fast = made(&bricks, false, threads);
                for ((a, b), &coord) in fast.iter().zip(&slow).zip(&bricks) {
                    assert!(a == b, "level {level} {coord:?} on {threads} threads");
                }
            }
        }
    }

    /// Where a region may have both vines and a Cave, the skin laid on the fill, and the Cave
    /// carved from that, give the bytes of the Voxel-by-Voxel ground.
    #[test]
    fn a_region_with_vines_and_a_cave_has_the_bytes_of_the_voxel_by_voxel_ground() {
        let planet = Planet::new(WorldMap::for_tests(3));
        let places = vined_places(&planet);
        // None of the regions round these places has both at level 0.
        for level in [2, 3u8] {
            // The region of each place and the ones that touch it, in the order of the places.
            let step = Region::BRICKS as i32;
            let mut seen = BTreeSet::new();
            let near: Vec<BrickCoord> = places
                .iter()
                .flat_map(|&up| {
                    let first = Region::holding(level, home(&planet, up, level)).first;
                    (0..27).map(move |i| {
                        let by = [i % 3, i / 3 % 3, i / 9].map(|c: i32| (c - 1) * step);
                        std::array::from_fn(|a| first[a] + by[a])
                    })
                })
                .filter(|&first| seen.insert(first))
                .map(BrickCoord)
                .collect();
            let both: Vec<bool> = machine::par_map(&near, 16, machine::threads(), |&first| {
                planet.fill_plan(level, first).1.kind == Kind::SkinCave
            });
            // The first of them that has both on show.
            let mut both = near.iter().zip(both).filter(|(_, both)| *both);
            let (bricks, slow, painted, carved) = both
                .find_map(|(&first, _)| {
                    let bricks: Vec<BrickCoord> = Region::holding(level, first).coords().collect();
                    let slow = ground_of(&planet, level, &bricks, true, machine::threads());
                    let painted: usize = slow.iter().map(skin).sum();
                    // Voxels of the fill's ground, with its skin, that the Cave took away.
                    let at: Vec<usize> = (0..bricks.len()).collect();
                    let taken = machine::par_map(&at, 8, machine::threads(), |&at| {
                        let mut whole = planet.fill_brick(level, bricks[at]).brick();
                        planet.lay_skin(usize::from(level), bricks[at], &mut whole);
                        (0..512)
                            .map(|i| [i % 8, i / 8 % 8, i / 64].map(|c: u32| c as u8))
                            .filter(|&v| whole.get(v).is_some() && slow[at].get(v).is_none())
                            .count()
                    });
                    let carved: usize = taken.into_iter().sum();
                    (painted > 0 && carved > 0).then_some((bricks, slow, painted, carved))
                })
                .unwrap_or_else(|| panic!("level {level}: no region with both"));
            println!("level {level}: {painted} Voxels of skin, {carved} carved");
            for threads in [1, 4, machine::threads()] {
                let fast = ground_of(&planet, level, &bricks, false, threads);
                for ((a, b), &coord) in fast.iter().zip(&slow).zip(&bricks) {
                    assert!(a == b, "level {level} {coord:?} on {threads} threads");
                }
            }
        }
    }

    /// Where a region that the fill makes meets one that the processor makes, no face between
    /// solid and air is there that neither maker alone has: no thin gap, and no solid Voxel over
    /// air (#562). Beside every reason to refuse a region, and on a cube edge.
    #[test]
    fn borders_of_plain_and_refused_regions_have_no_gap_of_their_own() {
        let planet = Planet::new(WorldMap::for_tests(1));
        let borders = borders(&planet);
        // A border that once had such a gap: Vines refuse the region over or under a plain one.
        assert!(borders["Vines"].stacked, "{borders:?}");
        for (name, border) in borders {
            let Border {
                plain,
                refused,
                axis,
                ..
            } = border;
            // The bricks on each side of the face, the lower side of the axis first.
            let (low, high) = if plain.first[axis] < refused.first[axis] {
                (plain, refused)
            } else {
                (refused, plain)
            };
            let below: Vec<BrickCoord> = low
                .coords()
                .filter(|c| c.0[axis] == high.first[axis] - 1)
                .collect();
            let above: Vec<BrickCoord> = below
                .iter()
                .map(|&c| {
                    let mut c = c;
                    c.0[axis] += 1;
                    c
                })
                .collect();
            let bricks: Vec<BrickCoord> = below.iter().chain(&above).copied().collect();
            let made = |off: bool| {
                planet
                    .filled
                    .off
                    .store(off, std::sync::atomic::Ordering::Relaxed);
                machine::par_map(&bricks, 1, machine::threads(), |&c| planet.terrain(0, c))
            };
            // Each region by its own maker, and the processor's Voxel by Voxel for both.
            let mixed = made(false);
            let processor = made(true);
            let fill = machine::par_map(&bricks, 1, machine::threads(), |&c| {
                planet
                    .fill_at_place(&Place::new(planet.shape.sea, 0, c))
                    .brick()
            });
            let n = below.len();
            let solid = |bricks: &[Brick], i: usize, local: [u8; 3]| bricks[i].get(local).is_some();
            let mut own = 0;
            for i in 0..n {
                for j in 0..64 {
                    let at = |end: u8| {
                        let mut local = [0; 3];
                        local[axis] = end;
                        local[(axis + 1) % 3] = j as u8 % 8;
                        local[(axis + 2) % 3] = j as u8 / 8;
                        local
                    };
                    let face =
                        |bricks: &[Brick]| (solid(bricks, i, at(7)), solid(bricks, i + n, at(0)));
                    let seen = face(&mixed);
                    own += u32::from(
                        seen.0 != seen.1 && seen != face(&processor) && seen != face(&fill),
                    );
                }
            }
            assert_eq!(own, 0, "{name}: {border:?}");
        }
    }

    /// Level-0 bricks round every kind of border of a plain region (water, ice, the sea, Caves,
    /// added Formations, vines and a cube edge), round the Spawn and in a grove: both regions of
    /// each border, whole.
    fn bricks_at_borders(planet: &Planet) -> Vec<BrickCoord> {
        let grove = planet.groves().first().expect("a grove").up;
        let mut regions = [planet.spawn(), grove]
            .map(|up| Region::holding(0, home(planet, up, 0)))
            .to_vec();
        for border in borders(planet).values() {
            regions.extend([border.plain, border.refused]);
        }
        let bricks: BTreeSet<[i32; 3]> = regions
            .iter()
            .flat_map(|region| region.coords().map(|c| c.0))
            .collect();
        bricks.into_iter().map(BrickCoord).collect()
    }

    /// The answers that the fill's ground gives (#562) are the Planet's own, or else it says
    /// solid of a brick that is solid, worked out Voxel by Voxel: on any number of threads.
    #[test]
    fn solid_below_told_by_the_fills_ground_is_true_of_the_voxels() {
        let mut planet = Planet::new(WorldMap::for_tests(1));
        let bricks = bricks_at_borders(&planet);
        // Off: the bounds alone, without the fill's ground.
        planet.filled.off.store(true, Ordering::Relaxed);
        let bounds = machine::par_map(&bricks, 64, machine::threads(), |&c| {
            planet.solid_below_with(0, c, true)
        });
        let mut first: Option<Vec<bool>> = None;
        for threads in [1, 4, machine::threads()] {
            planet.filled = Arc::new(Caches::new(
                split_ground_budget(machine::TILE_CACHE_CEILING).1,
            ));
            let told = machine::par_map(&bricks, 64, threads, |&c| planet.solid_below(0, c));
            assert_eq!(*first.get_or_insert_with(|| told.clone()), told);
        }
        let told = first.unwrap();
        let mut more = Vec::new();
        for ((&coord, &told), &bounds) in bricks.iter().zip(&told).zip(&bounds) {
            assert!(
                told || !bounds,
                "{coord:?} is solid below, and was not told so"
            );
            if told && !bounds {
                more.push(coord);
            }
        }
        let carved = |&c: &&BrickCoord| {
            matches!(planet.fill_plan(0, *c).1.kind, Kind::Cave | Kind::SkinCave)
        };
        let (solid, caves) = (
            told.iter().filter(|&&t| t).count(),
            bricks.iter().filter(carved).count(),
        );
        println!(
            "{} bricks, {solid} solid below, {} more than the bounds prove, {caves} by Caves",
            bricks.len(),
            more.len()
        );
        assert!(!more.is_empty() && solid < told.len() && caves > 0);
        // The grove's trees are among the bricks.
        let trees = machine::par_map(&bricks, 8, machine::threads(), |&c| {
            let brick = planet.brick(c);
            let mut held = BTreeMap::new();
            brick.count_materials(&brick.solid_mask(), &mut held);
            held.keys().any(|m| BARK_MATERIALS.contains(m))
        });
        assert!(trees.contains(&true), "no brick holds a tree's bark");
        // The Voxels as the processor works them out one by one, with their Plants.
        planet.filled.off.store(true, Ordering::Relaxed);
        let solid = machine::par_map(&more, 8, machine::threads(), |&c| {
            planet.brick(c).solid_mask() == [u64::MAX; 8]
        });
        for (coord, solid) in more.iter().zip(solid) {
            assert!(solid, "{coord:?} has air, and was told solid below");
        }
    }

    /// A store loaded with the fill's answers reads as one loaded without them (#562): the same
    /// ground under every brick of level 1, though more of its children are left out as buried.
    #[test]
    fn a_store_reads_the_same_ground_with_the_fills_answers_and_without() {
        let mut planet = Planet::new(WorldMap::for_tests(1));
        let parents: Vec<BrickCoord> = bricks_at_borders(&planet)
            .into_iter()
            .filter(|c| c.0.iter().all(|c| c % 2 == 0))
            .map(|c| c.parent())
            .collect();
        let children: Vec<BrickCoord> = parents.iter().flat_map(|p| p.children()).collect();
        let mut load = |off: bool, threads: usize| {
            planet.filled = Arc::new(Caches::new(
                split_ground_budget(machine::TILE_CACHE_CEILING).1,
            ));
            planet.filled.off.store(off, Ordering::Relaxed);
            let source = PlanetSource::new(planet.clone());
            let mut store = BrickStore::new();
            store.set_source(source.clone());
            store.build_lod(1);
            store.stream_from(0);
            let made = machine::par_map(&parents, 1, threads, |&parent| {
                children_with_solid(&source, 1, parent, |_| false)
            });
            for (&parent, made) in parents.iter().zip(made) {
                store.hold_children_solid(1, parent, made);
            }
            let read: Vec<Brick> = children
                .iter()
                .map(|&c| store.brick_at(0, c).into_owned())
                .collect();
            (read, store.len())
        };
        let (without, held_without) = load(true, machine::threads());
        for threads in [1, 4, machine::threads()] {
            let (with, held_with) = load(false, threads);
            println!("{held_with} bricks held with the answers, {held_without} without");
            assert!(held_with < held_without, "nothing was left out");
            for ((coord, with), without) in children.iter().zip(&with).zip(&without) {
                assert!(with == without, "{coord:?} reads otherwise");
            }
        }
    }
}
