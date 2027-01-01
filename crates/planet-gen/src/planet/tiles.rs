//! Ground tiles (#562): what the ground is at every point of a tile, shared by all the bricks and
//! all the threads.
//!
//! A tile is [`TILE`] by [`TILE`] points of one face of the cube-sphere, `2^L` Voxels apart at sea
//! level (see [`crate::heights`]): the columns of 8 by 8 bricks of level `L`, 3.2 m a side at full
//! detail, which is the region that ground is made in (#768). A point between tile points is
//! blended from the four round it, in whole numbers.
//!
//! A point is a function of its level, face and place alone. So a whole tile and a lone point
//! give the same bytes, on any number of threads and in any order, and what the cache holds or
//! has dropped changes nothing.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::detail;
use crate::heights::{HeightMaker, NO_ICE, POINTS, Prepared, Scratch, TILE, TileKey};
use crate::rivers;
use crate::strata::Strata;
use crate::world_map::WorldMap;

/// No river or lake at a point.
const NO_WATER: i32 = i32::MIN;
/// Steps of a height in a Voxel.
const UNIT: f64 = crate::heights::STEPS_PER_VOXEL as f64;
/// Whole numbers to a tile cell, for a place among the points.
const CELL: i64 = 1 << 16;

/// The most, in Voxels, that a tile's height is taken to differ from the `f64` formulas that the
/// bounds of a box are worked out with. **Measured, not proved**: the most seen is 2.3 Voxels (11
/// cm, PR #774), and the margin is over three times that.
pub(crate) const MARGIN: f64 = 8.0;

/// One point of a tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Node {
    /// The ground, with the strata step and the channels of rivers and lakes, in 1/256 Voxel over
    /// the sea.
    height: i32,
    /// The river's or lake's water, [`NO_WATER`] without.
    water: i32,
    /// How many times as steep as the map's slope the beds' step makes the ground, in 1/256.
    steepening: u16,
    /// The share of the detail that the rivers leave, in 1/255.
    kept: u8,
    /// Whether the ground's top is a river's bank.
    bank: bool,
}

/// What [`Tiles::sample`] found at a point, in Voxels over the sea.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sample {
    pub height: f64,
    /// Negative infinity without water.
    pub water: f64,
    pub bank: bool,
    pub kept: f64,
    pub steepening: f64,
}

/// The place of a point among the tile points of a level: the face, and along its two axes in
/// [`CELL`]s of a point's spacing.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub(super) level: u8,
    pub(super) face: u8,
    pub(super) at: [i64; 2],
}

type Key = (u8, u8, i32, i32);

/// A tile's points, row by row.
pub(crate) type Tile = Arc<[Node]>;

/// A tile a brick's cache holds on to, since nearly all of a brick's points are in one.
pub(crate) type Held = Option<(Key, Tile)>;

/// Locks, so that threads do not queue for one.
const SHARDS: usize = 16;

struct Shard<K, V> {
    held: BTreeMap<K, V>,
    /// The keys, oldest first.
    order: VecDeque<K>,
}

/// A map of values that are functions of their keys, shared by all the threads and bounded in
/// size: when it is full, the oldest goes. What it holds changes no answer.
pub(super) struct Kept<K, V> {
    /// The most a shard holds.
    most: usize,
    shards: [Mutex<Shard<K, V>>; SHARDS],
}

impl<K: Ord + Copy, V: Clone> Kept<K, V> {
    /// Room for `budget` bytes of entries of about `each` bytes.
    pub(super) fn new(budget: u64, each: usize) -> Kept<K, V> {
        Kept {
            most: ((budget / each as u64) as usize / SHARDS).max(4),
            shards: std::array::from_fn(|_| {
                Mutex::new(Shard {
                    held: BTreeMap::new(),
                    order: VecDeque::new(),
                })
            }),
        }
    }

    /// `n` picks the shard: any number that is the same for the same key.
    fn shard(&self, n: u32) -> std::sync::MutexGuard<'_, Shard<K, V>> {
        self.shards[n as usize % SHARDS]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(super) fn get(&self, n: u32, key: &K) -> Option<V> {
        self.shard(n).held.get(key).cloned()
    }

    pub(super) fn insert(&self, n: u32, key: K, value: V) {
        let mut shard = self.shard(n);
        if shard.held.insert(key, value).is_none() {
            shard.order.push_back(key);
            while shard.order.len() > self.most {
                if let Some(old) = shard.order.pop_front() {
                    shard.held.remove(&old);
                }
            }
        }
    }

    /// The most entries it holds.
    #[cfg(test)]
    pub(super) fn room(&self) -> usize {
        self.most * SHARDS
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        (0..SHARDS).map(|n| self.shard(n as u32).held.len()).sum()
    }
}

/// The shard of a tile.
pub(super) fn of_tile((level, face, x, y): Key) -> u32 {
    (x as u32)
        .wrapping_mul(5)
        .wrapping_add(y as u32)
        .wrapping_add(u32::from(face) * 3 + u32::from(level) * 7)
}

/// A point of a level: `(level, face, along the first axis, along the second)`.
type PointKey = (u8, u8, i32, i32);

/// The shard of a lone point: points beside one another share one.
fn of_point((level, face, x, y): PointKey) -> u32 {
    of_tile((level, face, x >> 3, y >> 3))
}

/// The shard of a strata cell.
fn of_cell(index: [i32; 3]) -> u32 {
    index
        .iter()
        .fold(0_u32, |sum, &c| sum.wrapping_mul(31).wrapping_add(c as u32))
}

/// The tile that holds the point `global` of a level and face, and the point's place in it.
fn in_tile(level: u8, face: u8, global: [i32; 2]) -> (Key, [usize; 2]) {
    let [x, y] = global.map(|g| g.div_euclid(TILE as i32));
    let at = global.map(|g| g.rem_euclid(TILE as i32) as usize);
    ((level, face, x, y), at)
}

/// The tiles of one Planet.
pub(crate) struct Tiles {
    /// `None` on a Planet too small for tile heights.
    prepared: Option<Arc<Prepared>>,
    /// The coarsest level with tiles: a coarser tile would reach too far off its face.
    levels: u8,
    tiles: Kept<Key, Tile>,
    /// The points that lone questions have asked for, so that their neighbours reuse them.
    points: Kept<PointKey, Node>,
    /// The strata step's records of Province cells.
    cells: Kept<[i32; 3], Arc<[i32]>>,
    /// The height maker's caches, one for each thread that has been making points at once.
    scratch: Mutex<Vec<Scratch>>,
}

impl std::fmt::Debug for Tiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tiles({} a shard)", self.tiles.most)
    }
}

/// `atan(x)` from IEEE basic operations only, so that it is the same everywhere (ADR 0003): the
/// angle is halved twice, then the series.
fn atan(x: f64) -> f64 {
    let half = |x: f64| x / (1.0 + (1.0 + x * x).sqrt());
    let t = half(half(x));
    let square = t * t;
    let series = (0..11)
        .rev()
        .fold(0.0, |sum, k| 1.0 / f64::from(2 * k + 1) - square * sum);
    4.0 * t * series
}

impl Tiles {
    /// Tiles for `map`'s Planet, held in at most `budget` bytes.
    pub(crate) fn new(map: &WorldMap, budget: u64) -> Tiles {
        Tiles::of(Prepared::new(map), map, budget)
    }

    /// [`Tiles::new`] for a Planet whose strata are not the map's own: the tiles' heights have
    /// their steps, and nothing is shared with other tiles.
    pub(crate) fn with_strata(map: &WorldMap, budget: u64, strata: Strata) -> Tiles {
        Tiles::of(Prepared::with(map, strata), map, budget)
    }

    fn of(prepared: Option<Prepared>, map: &WorldMap, budget: u64) -> Tiles {
        let prepared = prepared.map(Arc::new);
        // A face's points reach an angle of π/4 from its middle, and tiles must stay within a
        // radian, with a tile to spare: 64 · 2^L ≤ 0.21 radius.
        let levels = (map.radius() / 300).checked_ilog2().unwrap_or(0) as u8;
        // Lone points and strata cells are small: a thirty-second and a sixty-fourth of the
        // budget hold many, with what the maps spend on their own entries.
        let (points, cells) = (budget / 32, budget / 64);
        Tiles {
            prepared,
            levels,
            tiles: Kept::new(budget - points - cells, POINTS * size_of::<Node>()),
            points: Kept::new(points, 64),
            cells: Kept::new(cells, 256),
            scratch: Mutex::default(),
        }
    }

    /// The coarsest level with tiles.
    pub(super) fn levels(&self) -> u8 {
        self.levels
    }

    /// The raw ground of the tile `key`, without rivers, lakes or ice: what
    /// [`crate::heights::TileHeights::ground`] holds. The strata records are the ones that the
    /// other points use.
    pub(super) fn ground_of(&self, map: &WorldMap, key: TileKey) -> Vec<i32> {
        let prepared = self.prepared.as_ref().expect("a Planet with tiles");
        let maker = HeightMaker::with(map, prepared);
        let mut scratch = self
            .scratch
            .lock()
            .expect("no panic in the pool")
            .pop()
            .unwrap_or_default();
        let all = (0..POINTS).map(|n| [n % TILE, n / TILE]);
        let raws = maker.points(key, all, |index| self.record(&maker, index), &mut scratch);
        self.scratch
            .lock()
            .expect("no panic in the pool")
            .push(scratch);
        raws.into_iter().map(|raw| raw.ground).collect()
    }

    /// Whether this Planet has tiles.
    pub(crate) fn any(&self) -> bool {
        self.prepared.is_some()
    }

    /// Where `point`, in Voxels from the centre, is among the tile points for Voxels `size` apart
    /// on a sea sphere of radius `sea`, or `None` if there are no tiles for that.
    pub(crate) fn place(&self, sea: f64, point: [f64; 3], size: f64) -> Option<Place> {
        self.prepared.as_ref()?;
        // Sizes are powers of two, so the level is the float's exponent.
        let level = ((size.to_bits() >> 52) as i64 - 1023).clamp(0, 63) as u8;
        if size != (1u64 << level) as f64 || level > self.levels {
            return None;
        }
        let major = (0..3).fold(0, |m, a| {
            if point[a].abs() > point[m].abs() {
                a
            } else {
                m
            }
        });
        let across = point[major].abs();
        if across == 0.0 {
            return None;
        }
        let scale = sea / size * CELL as f64;
        Some(Place {
            level,
            face: (2 * major + usize::from(point[major] < 0.0)) as u8,
            at: std::array::from_fn(|a| {
                (atan(point[(major + 1 + a) % 3] / across) * scale).round() as i64
            }),
        })
    }

    /// The ground at `place`. A brick's cache (`held`) makes and keeps whole tiles, which its
    /// next points share; a lone question (`held` is `None`) is answered by [`Tiles::lone`].
    pub(crate) fn sample(
        &self,
        map: &WorldMap,
        sea: f64,
        place: Place,
        held: Option<&mut Held>,
    ) -> Sample {
        let cell = place.at.map(|a| a.div_euclid(CELL) as i32);
        let [u, v] = place.at.map(|a| a.rem_euclid(CELL));
        let global: [[i32; 2]; 4] =
            std::array::from_fn(|n| [cell[0] + (n & 1) as i32, cell[1] + (n >> 1) as i32]);
        let four: [Node; 4] = match held {
            Some(held) => global.map(|global| {
                let (key, [i, j]) = in_tile(place.level, place.face, global);
                let at = i + TILE * j;
                match held {
                    Some((k, tile)) if *k == key => tile[at],
                    _ => {
                        let tile = self.tile(map, sea, key);
                        let node = tile[at];
                        *held = Some((key, tile));
                        node
                    }
                }
            }),
            None => self.lone(map, sea, place.level, place.face, global),
        };
        let blend = |of: [i32; 4]| {
            let of = of.map(i64::from);
            let low = of[0] * (CELL - u) + of[1] * u;
            let high = of[2] * (CELL - u) + of[3] * u;
            ((low * (CELL - v) + high * v) >> 32) as i32
        };
        let near = four[usize::from(u >= CELL / 2) + 2 * usize::from(v >= CELL / 2)];
        let height = blend(four.map(|n| n.height));
        // The highest water of the four points; [`NO_WATER`] is below every level.
        let wet = four.map(|n| n.water).into_iter().fold(NO_WATER, i32::max);
        // A dry point stands for water at its own ground, or at that level if the ground is
        // higher: the water meets the blended ground between a wet point and a dry one, and
        // there is no air between it and its bed.
        let water = if wet == NO_WATER {
            NO_WATER
        } else {
            blend(four.map(|n| {
                if n.water == NO_WATER {
                    n.height.min(wet)
                } else {
                    n.water
                }
            }))
        };
        // The rule of the rivers: water only where the ground is under its surface, and there
        // [`rivers::BED_UNDER`] under it at least, or the dry steps show through (#621).
        let water = if water == NO_WATER || water <= height {
            f64::NEG_INFINITY
        } else {
            f64::from(water) / UNIT
        };
        Sample {
            height: if water == f64::NEG_INFINITY {
                f64::from(height) / UNIT
            } else {
                (f64::from(height) / UNIT).min(water - rivers::BED_UNDER)
            },
            water,
            bank: near.bank,
            kept: f64::from(near.kept) / 255.0,
            steepening: f64::from(near.steepening) / 256.0,
        }
    }

    /// Four points beside one another, for a lone question: each from a tile or from the lone
    /// points that are there already, and only the rest worked out.
    fn lone(
        &self,
        map: &WorldMap,
        sea: f64,
        level: u8,
        face: u8,
        global: [[i32; 2]; 4],
    ) -> [Node; 4] {
        let point = |n: usize| (level, face, global[n][0], global[n][1]);
        let tile = |n: usize| in_tile(level, face, global[n]);
        let mut four: [Option<Node>; 4] = std::array::from_fn(|n| {
            let (key, [i, j]) = tile(n);
            match self.tiles.get(of_tile(key), &key) {
                Some(tile) => Some(tile[i + TILE * j]),
                None => self.points.get(of_point(point(n)), &point(n)),
            }
        });
        // The points that are missing, a tile's at a time.
        while let Some(first) = four.iter().position(Option::is_none) {
            let key = tile(first).0;
            let wanted: Vec<usize> = (first..4)
                .filter(|&n| four[n].is_none() && tile(n).0 == key)
                .collect();
            let made = self.make(map, sea, key, wanted.iter().map(|&n| tile(n).1));
            for (&n, node) in wanted.iter().zip(made) {
                self.points.insert(of_point(point(n)), point(n), node);
                four[n] = Some(node);
            }
        }
        four.map(|node| node.expect("all four made"))
    }

    /// The tile `key`, from the cache or made now. Made outside the lock: two threads may make
    /// the same tile once each, with the same bytes.
    fn tile(&self, map: &WorldMap, sea: f64, key: Key) -> Tile {
        if let Some(tile) = self.tiles.get(of_tile(key), &key) {
            return tile;
        }
        let all = (0..POINTS).map(|n| [n % TILE, n / TILE]);
        let tile: Tile = self.make(map, sea, key, all).into();
        self.tiles.insert(of_tile(key), key, tile.clone());
        tile
    }

    /// The strata step's record of the cell `index`, from the cache or made now.
    fn record(&self, maker: &HeightMaker, index: [i32; 3]) -> Arc<[i32]> {
        if let Some(record) = self.cells.get(of_cell(index), &index) {
            return record;
        }
        let record: Arc<[i32]> = maker.record(index).into();
        self.cells.insert(of_cell(index), index, record.clone());
        record
    }

    /// The points `steps` of the tile `key`.
    fn make(
        &self,
        map: &WorldMap,
        sea: f64,
        (level, face, x, y): Key,
        steps: impl Iterator<Item = [usize; 2]>,
    ) -> Vec<Node> {
        let prepared = self.prepared.as_ref().expect("a Planet with tiles");
        let maker = HeightMaker::with(map, prepared);
        let key = TileKey {
            face,
            level,
            at: [x, y],
        };
        let size = (1u64 << level) as f64;
        let strata = prepared.strata();
        let mut cache = detail::Cache::default();
        let mut scratch = self
            .scratch
            .lock()
            .expect("no panic in the pool")
            .pop()
            .unwrap_or_default();
        let raws = maker.points(key, steps, |index| self.record(&maker, index), &mut scratch);
        self.scratch
            .lock()
            .expect("no panic in the pool")
            .push(scratch);
        raws.into_iter()
            .map(|raw| {
                let direction = raw.fine.map(f64::from);
                let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
                let up = direction.map(|c| c / length);
                let point = up.map(|c| c * sea);
                let fields = map.fields_at_sized(point, size, &mut cache.warp);
                let elevation = f64::from(raw.elevation) / UNIT;
                let relief = f64::from(raw.ground - raw.elevation) / UNIT;
                let ice = if raw.ice == NO_ICE {
                    f64::NEG_INFINITY
                } else {
                    f64::from(raw.ice) / UNIT
                };
                // The tile's height has the step already: only how steep it makes the ground.
                let (_, steepening) = strata.step(
                    map,
                    up,
                    fields.rough,
                    elevation + relief,
                    size,
                    &mut cache.strata,
                );
                // The rivers kept from the last point would move this one in its last digits.
                cache.forget_near();
                let shaped = match cache.near_rc(map, point, size) {
                    Some(near) => {
                        near.shape_cached(point, elevation, relief, size, &mut cache.warp)
                    }
                    None => rivers::Shaped {
                        offset: relief,
                        water: f64::NEG_INFINITY,
                        bank: false,
                        kept: 1.0,
                        beneath_curtain: None,
                    },
                }
                .under_ice(ice, elevation);
                Node {
                    height: ((elevation + shaped.offset) * UNIT).round() as i32,
                    water: if shaped.water.is_finite() {
                        (shaped.water * UNIT).round() as i32
                    } else {
                        NO_WATER
                    },
                    steepening: ((1.0 + (steepening - 1.0) * shaped.kept) * 256.0).round() as u16,
                    kept: (shaped.kept * 255.0).round() as u8,
                    bank: shaped.bank,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests;
