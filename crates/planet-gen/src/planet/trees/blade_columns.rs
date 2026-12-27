//! The columns of blades that have been evaluated (#434), kept by tile and shared by every thread:
//! the bricks beside and over each other ask the same columns, and a column's ground costs far
//! more than the lock that fetches its tile. It only saves work: a column is evaluated the same
//! whatever the cache holds (`blades.rs` starts each one from nothing that another column left).
//!
//! A brick locks a shard once for each tile it reads, for as long as it takes to find it, and
//! evaluates outside the lock: two threads that ask the same column together each evaluate it and
//! the first to finish keeps it.

use std::sync::{Arc, Mutex, OnceLock};

use brick_store::Material;

use super::sites::{locked, slot_of};

/// Columns along an edge of a tile: 40 cm at level 0, a brick's width.
pub(super) const TILE: i32 = 8;
const COLUMNS: usize = (TILE * TILE) as usize;

/// What the cache may hold in all, in bytes: a 256th of the machine's memory from 8 MiB (a brick's
/// neighbours and the ones over it are still there) to 256 MiB (some ten million columns, the
/// ground within 100 m at level 0), 20 MiB on the low-end reference.
pub(super) const COLUMN_MEMORY: (u64, u64) = (8 * machine::MIB, 256 * machine::MIB);

/// How many parts the cache is cut into, each behind its own lock: far more than a machine has
/// threads, so that two seldom ask for the same one.
const SHARDS: usize = 256;

/// The blade a column's ground gives it, whatever the box asked and the trees over it. Its way up
/// and its lean are the column's own and cheap, and are not kept.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Eval {
    /// The ground's distance from the centre along the way up.
    pub radius: f64,
    /// Voxels of level 0.
    pub height: u8,
    pub body: Material,
    pub tip: Material,
    pub surface: Material,
    /// Whether the blade is there under a tree's crown too.
    pub hardy: bool,
}

/// The columns of a tile, each evaluated when first asked for: `Some(None)` has no blade.
pub(super) struct Tile([OnceLock<Option<Eval>>; COLUMNS]);

impl Tile {
    /// The column of the cell `cell` of a face, which is in this tile: kept, or made by `make`.
    pub(super) fn column(
        &self,
        cell: [i32; 2],
        make: impl FnOnce() -> Option<Eval>,
    ) -> Option<Eval> {
        let [x, y] = cell.map(|c| c.rem_euclid(TILE) as usize);
        let slot = &self.0[y * TILE as usize + x];
        if let Some(&kept) = slot.get() {
            return kept;
        }
        let made = make();
        // Another thread may have made it meanwhile, the same.
        let _ = slot.set(made);
        made
    }
}

/// Which tile: the Planet's (its caves' id, and the share of the blades it keeps), the level, the
/// face and the tile on the face.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Key {
    pub planet: u64,
    pub density: u64,
    pub level: u32,
    pub face: i32,
    pub tile: [i32; 2],
}

impl Key {
    fn hash(&self) -> u64 {
        let planet = crate::hash(
            self.planet ^ self.density,
            [self.level as i32, self.face, 0],
        );
        crate::hash(planet, [self.tile[0], self.tile[1], 0])
    }
}

type Slot = Option<(Key, Arc<Tile>)>;

/// The cache: direct-mapped by the hash of the key, which is compared whole.
pub(super) struct Columns {
    shards: Vec<Mutex<Vec<Slot>>>,
    slots: usize,
}

/// The bytes a tile costs: its slot, the tile and the counts of its handle.
const TILE_BYTES: u64 = (size_of::<Slot>() + size_of::<Tile>() + 2 * size_of::<usize>()) as u64;

/// The bytes the cache of a machine with `profile` may hold.
pub(super) fn budget(profile: &machine::Profile) -> u64 {
    (profile.memory / 256).clamp(COLUMN_MEMORY.0, COLUMN_MEMORY.1)
}

impl Columns {
    /// A cache that holds up to `bytes`, and at least a tile in each shard.
    pub(super) fn new(bytes: u64) -> Columns {
        let slots = (bytes / TILE_BYTES / SHARDS as u64).max(1) as usize;
        Columns {
            shards: (0..SHARDS).map(|_| Mutex::new(vec![None; slots])).collect(),
            slots,
        }
    }

    /// The process's cache, sized from the machine when first used.
    pub(super) fn of_machine() -> &'static Columns {
        static COLUMNS_KEPT: OnceLock<Columns> = OnceLock::new();
        COLUMNS_KEPT.get_or_init(|| Columns::new(budget(&machine::profile())))
    }

    /// The most bytes the cache can come to hold.
    #[cfg(test)]
    pub(super) fn capacity(&self) -> u64 {
        (self.slots * SHARDS) as u64 * TILE_BYTES
    }

    /// The tile of `key`: the one kept, or an empty one, which takes the place of what its slot
    /// held.
    pub(super) fn tile(&self, key: Key) -> Arc<Tile> {
        let (shard, slot) = slot_of(key.hash(), SHARDS, self.slots);
        let mut shard = locked(&self.shards[shard]);
        if let Some((held, tile)) = &shard[slot]
            && *held == key
        {
            return tile.clone();
        }
        let tile = Arc::new(Tile(std::array::from_fn(|_| OnceLock::new())));
        let dropped = shard[slot].replace((key, tile.clone()));
        drop(shard);
        drop(dropped);
        tile
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(memory: u64) -> machine::Profile {
        machine::Profile {
            memory,
            ..machine::profile()
        }
    }

    #[test]
    fn the_budget_is_the_machines_from_its_floor_to_its_ceiling() {
        let gib = 1024 * machine::MIB;
        assert_eq!(budget(&profile(gib)), COLUMN_MEMORY.0);
        assert_eq!(budget(&profile(5 * gib)), 20 * machine::MIB);
        assert_eq!(budget(&profile(512 * gib)), COLUMN_MEMORY.1);
        for bytes in [COLUMN_MEMORY.0, COLUMN_MEMORY.1] {
            let held = Columns::new(bytes).capacity();
            assert!(
                held <= bytes && held > bytes - bytes / 4,
                "{held} of {bytes}"
            );
        }
        // And one too small to hold anything still holds a tile a shard.
        assert_eq!(Columns::new(0).capacity(), SHARDS as u64 * TILE_BYTES);
    }

    #[test]
    fn a_column_is_made_once_while_its_tile_is_kept() {
        let columns = Columns::new(COLUMN_MEMORY.0);
        let key = Key {
            planet: 1,
            density: 2,
            level: 0,
            face: 3,
            tile: [-1, 4],
        };
        let eval = Eval {
            radius: 5.0,
            height: 6,
            body: Material(1),
            tip: Material(2),
            surface: Material(3),
            hardy: true,
        };
        assert_eq!(
            columns.tile(key).column([-3, 33], || Some(eval)),
            Some(eval)
        );
        let again = columns.tile(key).column([-3, 33], || panic!("made twice"));
        assert_eq!(again, Some(eval));
        assert_eq!(columns.tile(key).column([-4, 33], || None), None);
        let other = Key { level: 1, ..key };
        assert_eq!(columns.tile(other).column([-3, 33], || None), None);
    }
}
