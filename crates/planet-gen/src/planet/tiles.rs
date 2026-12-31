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
use crate::heights::{HeightMaker, NO_ICE, POINTS, Prepared, TILE, TileKey};
use crate::rivers;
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
    level: u8,
    face: u8,
    at: [i64; 2],
}

type Key = (u8, u8, i32, i32);

/// A tile's points, row by row.
pub(crate) type Tile = Arc<[Node]>;

/// A tile a brick's cache holds on to, since nearly all of a brick's points are in one.
pub(crate) type Held = Option<(Key, Tile)>;

#[derive(Default)]
struct Shard {
    tiles: BTreeMap<Key, Tile>,
    /// The keys, oldest first.
    order: VecDeque<Key>,
}

/// Locks, so that threads do not queue for one.
const SHARDS: usize = 16;

/// The tiles of one Planet.
pub(crate) struct Tiles {
    /// `None` on a Planet too small for tile heights.
    prepared: Option<Arc<Prepared>>,
    /// The coarsest level with tiles: a coarser tile would reach too far off its face.
    levels: u8,
    /// The most tiles a shard holds.
    most: usize,
    shards: [Mutex<Shard>; SHARDS],
}

impl std::fmt::Debug for Tiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Tiles({} a shard)", self.most)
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
        let prepared = Prepared::new(map).map(Arc::new);
        // A face's points reach an angle of π/4 from its middle, and tiles must stay within a
        // radian, with a tile to spare: 64 · 2^L ≤ 0.21 radius.
        let levels = (map.radius() / 300).checked_ilog2().unwrap_or(0) as u8;
        let tile = (POINTS * size_of::<Node>()) as u64;
        Tiles {
            prepared,
            levels,
            most: ((budget / tile) as usize / SHARDS).max(4),
            shards: Default::default(),
        }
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
    /// next points share; a lone question (`held` is `None`) takes the points it needs from a
    /// tile that is there, or works out just those four.
    pub(crate) fn sample(
        &self,
        map: &WorldMap,
        sea: f64,
        place: Place,
        mut held: Option<&mut Held>,
    ) -> Sample {
        let cell = place.at.map(|a| a.div_euclid(CELL) as i32);
        let [u, v] = place.at.map(|a| a.rem_euclid(CELL));
        let four: [Node; 4] = std::array::from_fn(|n| {
            let global = [cell[0] + (n & 1) as i32, cell[1] + (n >> 1) as i32];
            let key = (
                place.level,
                place.face,
                global[0].div_euclid(TILE as i32),
                global[1].div_euclid(TILE as i32),
            );
            let step = global.map(|g| g.rem_euclid(TILE as i32) as usize);
            let at = step[0] + TILE * step[1];
            match held.as_deref_mut() {
                Some(held) => match held {
                    Some((k, tile)) if *k == key => tile[at],
                    _ => {
                        let tile = self.tile(map, sea, key);
                        let node = tile[at];
                        *held = Some((key, tile));
                        node
                    }
                },
                None => match self.cached(key) {
                    Some(tile) => tile[at],
                    None => self.make(map, sea, key, std::iter::once(step))[0],
                },
            }
        });
        let blend = |of: [i32; 4]| {
            let of = of.map(i64::from);
            let low = of[0] * (CELL - u) + of[1] * u;
            let high = of[2] * (CELL - u) + of[3] * u;
            ((low * (CELL - v) + high * v) >> 32) as i32
        };
        let near = four[usize::from(u >= CELL / 2) + 2 * usize::from(v >= CELL / 2)];
        let water = if four.iter().all(|n| n.water != NO_WATER) {
            blend(four.map(|n| n.water))
        } else {
            near.water
        };
        Sample {
            height: f64::from(blend(four.map(|n| n.height))) / UNIT,
            water: if water == NO_WATER {
                f64::NEG_INFINITY
            } else {
                f64::from(water) / UNIT
            },
            bank: near.bank,
            kept: f64::from(near.kept) / 255.0,
            steepening: f64::from(near.steepening) / 256.0,
        }
    }

    fn shard(&self, key: Key) -> std::sync::MutexGuard<'_, Shard> {
        let n = (key.2 as u32)
            .wrapping_mul(5)
            .wrapping_add(key.3 as u32)
            .wrapping_add(u32::from(key.1) * 3 + u32::from(key.0) * 7);
        self.shards[n as usize % SHARDS]
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn cached(&self, key: Key) -> Option<Tile> {
        self.shard(key).tiles.get(&key).cloned()
    }

    /// The tile `key`, from the cache or made now. Made outside the lock: two threads may make
    /// the same tile once each, with the same bytes.
    fn tile(&self, map: &WorldMap, sea: f64, key: Key) -> Tile {
        if let Some(tile) = self.cached(key) {
            return tile;
        }
        let all = (0..POINTS).map(|n| [n % TILE, n / TILE]);
        let tile: Tile = self.make(map, sea, key, all).into();
        let mut shard = self.shard(key);
        if shard.tiles.insert(key, tile.clone()).is_none() {
            shard.order.push_back(key);
            while shard.order.len() > self.most {
                if let Some(old) = shard.order.pop_front() {
                    shard.tiles.remove(&old);
                }
            }
        }
        tile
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
        maker
            .points(key, steps)
            .into_iter()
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
