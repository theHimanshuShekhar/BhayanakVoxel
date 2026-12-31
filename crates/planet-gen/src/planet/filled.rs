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
use super::tiles::{self, Kept, of_tile};
use super::{DEEP_ROCK, Planet, SLACK, Samples, WATER};
use crate::fill::{self, Column, Filled, Ground, Place, SIDE};
#[cfg(test)]
use crate::heights::HeightMaker;
use crate::heights::{TILE, TileKey};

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
    /// Plain but that a Cave may carve it.
    Cave,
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
    pub(super) fn fills(&self, level: usize) -> bool {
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
            // The first reason found: the ones after a Cave are asked here.
            Err(NotPlain::Cave) if !self.region_may_vine(region) => Kind::Cave,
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
            self.fill_brick(level as u8, coord).brick()
        };
        let [low, high] = [least, most].map(|h| f64::from(h) / 256.0);
        if plan.kind == Kind::Cave && !brick.is_air() {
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

    /// The level and the Voxel of its grid whose middle `point` is, if the fill makes the level.
    fn fill_grid(&self, point: [f64; 3], size: f64) -> Option<(u8, [i32; 3])> {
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
        let place = Place::new(self.shape.sea, level, coord);
        let tiles = self.brick_tiles(&place);
        let under = Under {
            planet: self,
            tiles: &tiles,
        };
        let beds = self.filled.beds.get_or_init(|| self.fill_beds());
        fill::fill(&self.filled.rows, beds, &place, &under)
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
        if plan.kind == Kind::Other {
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

    use brick_store::{
        BrickView, KELP_BLADE_MATERIAL, KELP_MATERIAL, KELP_WATER_MATERIAL, Material,
        SEAGRASS_MATERIAL,
    };

    use super::*;
    use crate::biomes;
    use crate::planet::split_ground_budget;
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

    /// Plain ground has one definition: `Planet::terrain` gives the bytes of #781's fill, at
    /// every level, in the air, at the ground and deep, on any number of threads.
    #[test]
    fn plain_ground_has_the_bytes_of_the_fill_on_any_threads() {
        let mut planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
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
                planet.dress(coord, &mut brick);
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
                planet.dress(coord, &mut brick);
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

    /// The two paths give one ground: a brick of plain ground worked out Voxel by Voxel has the
    /// fill's bytes, at every level that fills, on faces, edges and corners of the cube, and so
    /// has a brick beside one that is not plain only for what lies elsewhere in its region. A
    /// level above 3 is compared where a plain region of it is found near one of the places.
    #[test]
    fn the_voxel_by_voxel_ground_has_the_bytes_of_the_fill() {
        let planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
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
        for level in 0..5u8 {
            if !planet.fills(usize::from(level)) {
                continue;
            }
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
        let mut coarse = Vec::new();
        for level in (4..).take_while(|&level| planet.fills(usize::from(level))) {
            let region = match plain_region_near(&planet, &places, level) {
                Ok(region) => region,
                Err(why) => {
                    println!("level {level}: no plain region near any of the places: {why:?}");
                    continue;
                }
            };
            coarse.push(level);
            // Every third brick: all heights of the region, in a third of the time.
            bricks.extend(region.coords().step_by(3).map(|c| ((level, c.0), true)));
        }
        println!("plain regions above level 3 at the levels {coarse:?}");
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
        for level in 0..4 {
            assert!(
                tally.contains_key(&(level, true)),
                "no plain brick at {level}"
            );
        }
        assert!(pairs.is_empty(), "differences: {pairs:?}");
    }
}
