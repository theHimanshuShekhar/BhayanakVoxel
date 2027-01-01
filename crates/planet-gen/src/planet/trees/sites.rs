//! The cache of sites, one for all the threads, sized from the machine.

use super::*;

// ---- The sites ----------------------------------------------------------------------------

/// Cubes of sites along an axis of a block: the cache knows a block's cubes empty in one word,
/// and has one ground range for the block, so that a brick's tall reach through the air and the
/// rock (which have no Plants) is a hundred lookups and not thousands.
pub(super) const BLOCK: i32 = 4;
/// A box of more blocks than this has the blocks that the ground cannot be in found a part at a
/// time (see [`Planet::trees_in_box_pruned`]).
pub(super) const PRUNE_FROM: usize = 64;
/// A part of the box of this many blocks or fewer is not cut further.
pub(super) const PRUNE_LEAF: i32 = 8;

/// What the cache of sites may hold in all, in bytes: a 128th of the machine's memory (see
/// [`SiteBudget::of`]), from the floor (32 MiB: a low-end machine's 5 GiB gives 40 MiB) to the
/// ceiling (512 MiB, which a machine with 64 GiB to use reaches). The cache is one for all the
/// threads, since a cube of sites is what every brick near it reads, and not one for each.
pub const SITE_MEMORY: (u64, u64) = (32 * machine::MIB, 512 * machine::MIB);

/// The nominal bytes a cube of sites with Plants is counted as in the byte budget of the trees'
/// cache ([`SiteBudget`]): 12 KiB. A cube's trees are packed `f32` shapes, about 48 bytes a prim;
/// the densest cube of the test Planet holds 31.8 KiB and the mean is 11.2 KiB. The cache keeps
/// `cubes * CUBE_BYTES` of **real** bytes (35 MiB on the low end) and drops whole shards when it
/// is over that.
pub const CUBE_BYTES: u64 = 12 * 1024;

/// How many slots a cache has for each cube of nominal size that its byte budget holds. A key has
/// only [`WAYS`] slots that it may be in, and most cubes are much smaller than the nominal size (a
/// far level reads tens of thousands of cubes of a tree or two), so as many slots as nominal cubes
/// would push cubes out with most of the budget unused, and the far levels would grow whole trees
/// over and over. The
/// slots take under 3% of the trees' byte budget and under 4% of the cover's, beside it, and
/// [`site_cache_bytes`] counts them.
pub(super) const SLOTS_PER_CUBE: usize = 8;

/// The slots of a set. Each of the three tables (cubes, blocks and coarse blocks) is cut into sets
/// of neighbouring slots, a key may be in either slot of its set, and the slot used last comes
/// first. With one slot a key, two cubes that hash alike pushed each other out, and every brick
/// that reads both grew them again.
pub(super) const WAYS: usize = 2;

/// What the cache of the ground cover's sites may hold in all: a 128th of the machine's memory from
/// 48 MiB to 512 MiB, its own cache beside the trees' (the cover is read by the bricks near the
/// ground only, and a cube of it has 8 candidates).
pub const COVER_SITE_MEMORY: (u64, u64) = (48 * machine::MIB, 512 * machine::MIB);

/// The nominal bytes a cube of the cover's sites is counted as: 8 KiB, over the largest of the
/// test Planet's cubes, which is 6 336 bytes (a test holds them to it).
pub const COVER_CUBE_BYTES: u64 = 8 * 1024;

/// The middle storey's own cache ([`SITE_MEMORY`]'s share of the machine, held between a floor
/// and a ceiling of its own: at most [`MIDDLE_SLOTS`] small Plants a cube).
pub const MIDDLE_SITE_MEMORY: (u64, u64) = (16 * machine::MIB, 192 * machine::MIB);

/// The nominal bytes a cube of the middle storey's sites is counted as (a test holds the test
/// Planet's cubes to it).
pub const MIDDLE_CUBE_BYTES: u64 = 64 * 1024;

/// What the cache of the giants' sites may hold in all: a 128th of the machine's memory from
/// 8 MiB to 64 MiB, its own cache beside the trees' (#528). A giants' cube is 25.6 m, so a brick
/// reads few of them, and only in the groves and the Jungle has any a Plant.
pub const GIANT_SITE_MEMORY: (u64, u64) = (8 * machine::MIB, 64 * machine::MIB);

/// The nominal bytes a cube of the giants' sites is counted as: 16 KiB, over two giants' shapes.
pub const GIANT_CUBE_BYTES: u64 = 16 * 1024;

/// What the coarse-level cache of a layer's blocks of sites may hold in all, in bytes: a 128th of
/// the machine's memory from the floor (16 MiB) to the ceiling (256 MiB), its own budget beside
/// the cubes ([`SITE_MEMORY`] and [`COVER_SITE_MEMORY`]). The cache holds, for each block of
/// [`BLOCK`] cubed cubes, the non-empty cubes' Plants in order (#431), shared by every coarse
/// brick that reads the block, so that a brick of level 7 or 8 and the bricks beside and under it
/// do not each make the same cubes again.
pub const COARSE_CACHE_MEMORY: (u64, u64) = (16 * machine::MIB, 256 * machine::MIB);

/// What one slot of the coarse cache is charged when its table is sized from the budget: the
/// table has a slot for each this many bytes of the budget. A block of compact far entries
/// ([`Tree::far`]) averages about 4.5 KiB on the test boxes, so the slot table has more slots
/// than the shard's byte room holds blocks and the budget, not collisions, limits a full cache.
/// A block whose entry holds more than the shard's room is not kept.
pub const COARSE_BLOCK_BYTES: u64 = 2 * 1024;

/// How many bytes the coarse cache of a layer may hold on a machine with `profile`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoarseBudget {
    pub bytes: u64,
}

impl CoarseBudget {
    /// The budget of a machine with `profile`: a 128th of its memory, held between
    /// [`COARSE_CACHE_MEMORY`]'s floor and ceiling.
    pub fn of(profile: &machine::Profile) -> CoarseBudget {
        CoarseBudget {
            bytes: (profile.memory / 128).clamp(COARSE_CACHE_MEMORY.0, COARSE_CACHE_MEMORY.1),
        }
    }

    /// No coarse cache: every box of cubes reads the cube cache and generates as it did before
    /// the coarse cache existed (for a test of what it saves).
    pub fn off() -> CoarseBudget {
        CoarseBudget { bytes: 0 }
    }
}

/// One block of the coarse cache: the non-empty cubes of the block of [`BLOCK`] cubed cubes,
/// with their Plants, in ascending [`bit_of`] order (which is the order of the cubes of a box
/// within a block: x fastest, then y, then z). Each cube's Plants are compact far copies
/// ([`Tree::far`]), which hold only the shapes that show at the far levels the coarse cache is
/// read for; their other fields are the whole tree's.
pub(super) struct CoarseEntry {
    pub(super) planet: u64,
    pub(super) at: [i32; 3],
    /// Bit `bit_of(cube)` is set for each cube in `lists`.
    pub(super) mask: u64,
    pub(super) lists: Vec<Arc<Vec<Tree>>>,
}

impl CoarseEntry {
    /// The bytes the entry holds: the entry and its list of cubes, and the cubes' Trees with
    /// their shapes.
    pub(super) fn bytes(&self) -> u64 {
        let trees: usize = self
            .lists
            .iter()
            .map(|cube| {
                (cube.capacity() * std::mem::size_of::<Tree>())
                    + cube.iter().map(Tree::heap_bytes).sum::<usize>()
            })
            .sum();
        (std::mem::size_of::<CoarseEntry>()
            + self.lists.capacity() * std::mem::size_of::<Arc<Vec<Tree>>>()
            + trees) as u64
    }
}

/// One shard of the coarse cache: its sets of slots and the bytes its entries hold now.
pub(super) struct CoarseShard {
    pub(super) slots: Vec<Option<Arc<CoarseEntry>>>,
    pub(super) bytes: u64,
}

/// How much the cache of a layer's sites keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteBudget {
    /// The byte budget of the cubes' Plants, as cubes of `cube_bytes` each. The cache has
    /// [`SLOTS_PER_CUBE`] slots for each, and holds what fits in `cubes * cube_bytes`.
    pub cubes: usize,
    /// The layer's nominal bytes a cube ([`CUBE_BYTES`], [`COVER_CUBE_BYTES`]).
    pub cube_bytes: u64,
    /// Blocks of [`BLOCK`] cubed cubes, each a word of what is known of them.
    pub blocks: usize,
}

impl SiteBudget {
    /// The budget of the cache of a layer on a machine with `profile`: the trees', or the ground
    /// cover's own (a clump is small and a cube has more of them, [`COVER_SITE_MEMORY`] and
    /// [`COVER_CUBE_BYTES`]).
    pub(in crate::planet) fn of_layer(layer: Layer, profile: &machine::Profile) -> SiteBudget {
        match layer {
            Layer::Trees => SiteBudget::of(profile),
            Layer::Undergrowth => SiteBudget::split(profile, COVER_SITE_MEMORY, COVER_CUBE_BYTES),
            Layer::Middle => SiteBudget::split(profile, MIDDLE_SITE_MEMORY, MIDDLE_CUBE_BYTES),
            Layer::Giants => SiteBudget::split(profile, GIANT_SITE_MEMORY, GIANT_CUBE_BYTES),
        }
    }

    /// The budget of the trees' cache on a machine with `profile`: a 128th of its memory, held
    /// between [`SITE_MEMORY`]'s floor and ceiling, seven eighths of it for the cubes' Plants and
    /// an eighth for the blocks.
    pub fn of(profile: &machine::Profile) -> SiteBudget {
        SiteBudget::split(profile, SITE_MEMORY, CUBE_BYTES)
    }

    pub(super) fn split(
        profile: &machine::Profile,
        memory: (u64, u64),
        cube_bytes: u64,
    ) -> SiteBudget {
        let total = (profile.memory / 128).clamp(memory.0, memory.1);
        SiteBudget {
            cubes: (total * 7 / 8 / cube_bytes) as usize,
            cube_bytes,
            blocks: (total / 8 / std::mem::size_of::<Option<Block>>() as u64) as usize,
        }
    }
}

/// What is known of the [`BLOCK`] cubed cubes of sites that start at `at` (in blocks): bit
/// `x + 4 y + 16 z` of `known` is set for a cube whose sites have been made, and of `empty` if it
/// has none.
#[derive(Clone, Copy)]
pub(super) struct Block {
    pub(super) planet: u64,
    pub(super) at: [i32; 3],
    pub(super) known: u64,
    pub(super) empty: u64,
}

pub(super) type Slot = Option<(u64, [i32; 3], usize, Arc<Vec<Tree>>)>;

/// How many parts the cache is cut into, each behind its own lock.
pub(super) const SHARDS: usize = 64;

/// The memory the site caches take now, in bytes: the trees' (Plants), the ground cover's and
/// the giants'.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SiteCacheMemory {
    pub trees: u64,
    pub cover: u64,
    pub middle: u64,
    pub giants: u64,
}

pub(super) static TREE_SITES: OnceLock<Sites> = OnceLock::new();
pub(super) static COVER_SITES: OnceLock<Sites> = OnceLock::new();
pub(super) static MIDDLE_SITES: OnceLock<Sites> = OnceLock::new();
pub(super) static GIANT_SITES: OnceLock<Sites> = OnceLock::new();

/// The memory the coarse caches of the layers hold now, in bytes (zero for a cache not made yet).
pub fn coarse_cache_bytes() -> SiteCacheMemory {
    SiteCacheMemory {
        trees: TREE_SITES.get().map_or(0, Sites::coarse_bytes),
        cover: COVER_SITES.get().map_or(0, Sites::coarse_bytes),
        middle: MIDDLE_SITES.get().map_or(0, Sites::coarse_bytes),
        giants: GIANT_SITES.get().map_or(0, Sites::coarse_bytes),
    }
}

/// The memory the process's site caches hold now, in bytes (zero for a cache not made yet),
/// including their coarse caches.
pub fn site_cache_bytes() -> SiteCacheMemory {
    let total =
        |sites: Option<&Sites>| sites.map_or((0, 0), |sites| (sites.bytes(), sites.coarse_bytes()));
    let (trees, coarse_trees) = total(TREE_SITES.get());
    let (cover, coarse_cover) = total(COVER_SITES.get());
    let (middle, coarse_middle) = total(MIDDLE_SITES.get());
    let (giants, coarse_giants) = total(GIANT_SITES.get());
    SiteCacheMemory {
        trees: trees + coarse_trees,
        cover: cover + coarse_cover,
        middle: middle + coarse_middle,
        giants: giants + coarse_giants,
    }
}

/// The cubes of sites with Plants, and what is known of the blocks, that every thread reads and
/// makes: only a saving of work, since a cube is the same however it is got. A set of [`WAYS`]
/// slots is picked by the hash of the Planet and the cube, and the key is compared whole.
pub(super) struct Sites {
    pub(super) cubes: Vec<Mutex<Vec<Slot>>>,
    pub(super) blocks: Vec<Mutex<Vec<Option<Block>>>>,
    /// The coarse-level cache of blocks of cubes (#431), by block coordinate, and the budget of
    /// each shard in bytes.
    pub(super) coarse: Vec<Mutex<CoarseShard>>,
    /// The slots in each shard of `cubes` and of `blocks`, the same for every shard, kept here so
    /// that a lookup does not take a lock to read it (shard 0's, on every thread, was a serial
    /// path).
    pub(super) cube_slots: usize,
    pub(super) block_slots: usize,
    /// The slots in each shard of `coarse` (zero when the coarse cache is off), and the most
    /// bytes of entries each shard may hold.
    pub(super) coarse_slots: usize,
    pub(super) coarse_shard_bytes: u64,
    /// The real bytes of the cubes held (a tree's prim capacity times `Prim` plus `Tree`), and the
    /// most that the cache may hold before it drops a shard's entries.
    pub(super) bytes: AtomicUsize,
    pub(super) budget_bytes: usize,
    pub(super) evict_shard: AtomicUsize,
}

/// The real bytes of a cube's Plants, as the budget counts them.
pub(super) fn cube_bytes(trees: &[Tree]) -> usize {
    trees
        .iter()
        .map(|t| t.heap_bytes() + std::mem::size_of::<Tree>())
        .sum()
}

impl Sites {
    #[cfg(test)]
    pub(super) fn new(budget: SiteBudget) -> Sites {
        Sites::with_coarse(budget, CoarseBudget::of(&machine::profile()))
    }

    pub(super) fn with_coarse(budget: SiteBudget, coarse: CoarseBudget) -> Sites {
        let part = |n: usize| (n / SHARDS).max(4);
        // A table holds whole sets.
        let whole = |slots: usize| slots / WAYS * WAYS;
        let (held, block_slots) = (part(budget.cubes), whole(part(budget.blocks)));
        let cube_slots = whole(held.saturating_mul(SLOTS_PER_CUBE));
        let coarse_slots = if coarse.bytes == 0 {
            0
        } else {
            whole((coarse.bytes / COARSE_BLOCK_BYTES) as usize / SHARDS).max(WAYS)
        };
        // The slots themselves are part of the cache's bytes, so the entries' room is what the
        // budget leaves after the table: the whole cache stays within the budget at both ends.
        let table =
            (coarse_slots * SHARDS * std::mem::size_of::<Option<Arc<CoarseEntry>>>()) as u64;
        let coarse_shard_bytes = coarse.bytes.saturating_sub(table) / SHARDS as u64;
        Sites {
            cubes: (0..SHARDS)
                .map(|_| Mutex::new(vec![None; cube_slots]))
                .collect(),
            blocks: (0..SHARDS)
                .map(|_| Mutex::new(vec![None; block_slots]))
                .collect(),
            coarse: (0..SHARDS)
                .map(|_| {
                    Mutex::new(CoarseShard {
                        slots: vec![None; coarse_slots],
                        bytes: 0,
                    })
                })
                .collect(),
            cube_slots,
            block_slots,
            coarse_slots,
            coarse_shard_bytes,
            bytes: AtomicUsize::new(0),
            budget_bytes: held
                .saturating_mul(SHARDS)
                .saturating_mul(budget.cube_bytes as usize),
            evict_shard: AtomicUsize::new(0),
        }
    }

    /// The cache of a layer in this process, sized from the machine's profile when it is first
    /// used.
    pub(super) fn of(layer: Layer) -> &'static Sites {
        let cell = match layer {
            Layer::Trees => &TREE_SITES,
            Layer::Undergrowth => &COVER_SITES,
            Layer::Middle => &MIDDLE_SITES,
            Layer::Giants => &GIANT_SITES,
        };
        cell.get_or_init(|| {
            let profile = machine::profile();
            let mut coarse = CoarseBudget::of(&profile);
            // Few blocks have a giant: a quarter of the others' (4 MiB to 64 MiB).
            if layer == Layer::Giants {
                coarse.bytes /= 4;
            }
            Sites::with_coarse(SiteBudget::of_layer(layer, &profile), coarse)
        })
    }

    /// Bytes this cache holds now: its slots and blocks, and the cubes of sites kept in them.
    pub(super) fn bytes(&self) -> u64 {
        let mut bytes = 0u64;
        for shard in &self.cubes {
            let slots = locked(shard);
            bytes += (slots.len() * std::mem::size_of::<Slot>()) as u64;
            for slot in slots.iter().flatten() {
                bytes += slot.2 as u64;
            }
        }
        for shard in &self.blocks {
            bytes += (locked(shard).len() * std::mem::size_of::<Option<Block>>()) as u64;
        }
        bytes
    }

    /// Bytes the coarse cache holds now: its slots, and the entries' lists and Plants.
    pub(super) fn coarse_bytes(&self) -> u64 {
        let mut bytes = 0u64;
        for shard in &self.coarse {
            let shard = locked(shard);
            bytes += (shard.slots.len() * std::mem::size_of::<Option<Arc<CoarseEntry>>>()) as u64;
            bytes += shard.bytes;
        }
        bytes
    }

    pub(super) fn coarse_enabled(&self) -> bool {
        self.coarse_slots > 0
    }

    /// The block's entry in the coarse cache, if it is there.
    pub(super) fn coarse(&self, id: u64, at: [i32; 3]) -> Option<Arc<CoarseEntry>> {
        if self.coarse_slots == 0 {
            return None;
        }
        let hash = crate::hash(id ^ COARSE_SALT, at);
        let (shard, first) = set_of(hash, self.coarse.len(), self.coarse_slots);
        let mut shard = locked(&self.coarse[shard]);
        used(&mut shard.slots[first..first + WAYS], |e| {
            e.planet == id && e.at == at
        })
        .cloned()
    }

    /// Keeps the block's entry if its shard has room for it; a block over the room is not kept
    /// (the caller still uses what it made). It takes, in this order: the slot of the same block;
    /// a free slot, if the room takes it as it is; the slot of an empty block; the slot of the
    /// block used longest ago. An empty block does not push out a block with Plants: it is kept
    /// only in a free slot or one that holds another empty block, so the cache does not lose a far
    /// block's work to air.
    pub(super) fn keep_coarse(&self, entry: Arc<CoarseEntry>) {
        if self.coarse_slots == 0 {
            return;
        }
        let bytes = entry.bytes();
        if bytes > self.coarse_shard_bytes {
            return;
        }
        let (id, at) = (entry.planet, entry.at);
        let hash = crate::hash(id ^ COARSE_SALT, at);
        let (shard, first) = set_of(hash, self.coarse.len(), self.coarse_slots);
        let mut shard = locked(&self.coarse[shard]);
        let room = self.coarse_shard_bytes;
        let free_fits = shard.bytes + bytes <= room;
        let set = &shard.slots[first..first + WAYS];
        let way = set
            .iter()
            .position(|s| s.as_ref().is_some_and(|e| e.planet == id && e.at == at))
            .or_else(|| set.iter().position(|s| s.is_none() && free_fits))
            .or_else(|| {
                set.iter()
                    .rposition(|s| s.as_ref().is_some_and(|e| e.mask == 0))
            })
            .or_else(|| {
                set.iter()
                    .rposition(Option::is_some)
                    .filter(|_| entry.mask != 0)
            });
        let Some(way) = way else {
            return;
        };
        let held = set[way].as_ref().map_or(0, |e| e.bytes());
        if shard.bytes - held + bytes > room {
            return;
        }
        shard.bytes = shard.bytes - held + bytes;
        let dropped = put_first(&mut shard.slots[first..first + WAYS], way, entry);
        drop(shard);
        drop(dropped);
    }

    /// The cube's Plants, if the cache has them.
    pub(super) fn cube(&self, id: u64, cube: [i32; 3]) -> Option<Arc<Vec<Tree>>> {
        let (shard, first) = set_of(crate::hash(id, cube), self.cubes.len(), self.cube_slots);
        let mut slots = locked(&self.cubes[shard]);
        used(&mut slots[first..first + WAYS], |(planet, held, _, _)| {
            *planet == id && *held == cube
        })
        .map(|(.., made)| made.clone())
    }

    pub(super) fn keep_cube(&self, id: u64, cube: [i32; 3], made: Arc<Vec<Tree>>) {
        let bytes = cube_bytes(&made);
        if bytes > self.budget_bytes {
            return;
        }
        let (shard, first) = set_of(crate::hash(id, cube), self.cubes.len(), self.cube_slots);
        let dropped = put(
            &mut locked(&self.cubes[shard])[first..first + WAYS],
            (id, cube, bytes, made),
            |(planet, held, _, _)| *planet == id && *held == cube,
        );
        let old = dropped.as_ref().map_or(0, |s| s.2);
        drop(dropped);
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        if old > 0 {
            self.bytes.fetch_sub(old, Ordering::Relaxed);
        }
        if self.bytes.load(Ordering::Relaxed) > self.budget_bytes {
            self.evict();
        }
    }

    /// Drops whole shards until the real bytes held fit the budget: a cache only saves work, so
    /// dropping entries never changes what is generated.
    pub(super) fn evict(&self) {
        let budget = self.budget_bytes;
        let mut empty = 0;
        while empty < SHARDS && self.bytes.load(Ordering::Relaxed) > budget {
            let shard = self.evict_shard.fetch_add(1, Ordering::Relaxed) % SHARDS;
            let mut slots = locked(&self.cubes[shard]);
            let mut freed = 0usize;
            for slot in slots.iter_mut() {
                if let Some((.., bytes, _)) = slot.take() {
                    freed += bytes;
                }
            }
            drop(slots);
            self.bytes.fetch_sub(
                freed.min(self.bytes.load(Ordering::Relaxed)),
                Ordering::Relaxed,
            );
            // A whole round of shards with no bytes: stop rather than spin if the count is off.
            empty = if freed == 0 { empty + 1 } else { 0 };
        }
    }

    /// The real bytes of the cubes the cache holds, for the tests.
    #[cfg(test)]
    pub(super) fn bytes_held(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
    }

    pub(super) fn block(&self, id: u64, at: [i32; 3]) -> Option<Block> {
        let (shard, first) = set_of(block_hash(id, at), self.blocks.len(), self.block_slots);
        let mut slots = locked(&self.blocks[shard]);
        used(&mut slots[first..first + WAYS], |b| {
            b.planet == id && b.at == at
        })
        .copied()
    }

    pub(super) fn keep_block(&self, block: Block) {
        let (shard, first) = set_of(
            block_hash(block.planet, block.at),
            self.blocks.len(),
            self.block_slots,
        );
        put(
            &mut locked(&self.blocks[shard])[first..first + WAYS],
            block,
            |b| b.planet == block.planet && b.at == block.at,
        );
    }
}

pub(super) fn block_hash(id: u64, at: [i32; 3]) -> u64 {
    crate::hash(id ^ BLOCK_SALT, at)
}

/// The lock of a shard, whether or not a thread that held it panicked: what it holds is only
/// ever whole entries.
pub(super) fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shard and the slot in it of `hash`.
pub(super) fn slot_of(hash: u64, shards: usize, slots: usize) -> (usize, usize) {
    (
        (hash % shards as u64) as usize,
        (hash / shards as u64 % slots as u64) as usize,
    )
}

/// The shard of `hash` and the first slot of its set of [`WAYS`] neighbouring slots.
pub(super) fn set_of(hash: u64, shards: usize, slots: usize) -> (usize, usize) {
    let (shard, set) = slot_of(hash, shards, slots / WAYS);
    (shard, set * WAYS)
}

/// The entry of a set that `same` takes, moved to the front as the one used last.
fn used<T>(set: &mut [Option<T>], same: impl Fn(&T) -> bool) -> Option<&T> {
    let way = set.iter().position(|s| s.as_ref().is_some_and(&same))?;
    set.swap(0, way);
    set[0].as_ref()
}

/// Puts `entry` first in a set, in place of the entry that `same` takes if the set has one, and
/// else of the one used longest ago. Returns what was there.
fn put<T>(set: &mut [Option<T>], entry: T, same: impl Fn(&T) -> bool) -> Option<T> {
    let way = set.iter().position(|s| s.as_ref().is_some_and(&same));
    put_first(set, way.unwrap_or(set.len() - 1), entry)
}

/// Puts `entry` in the slot `way` of a set, moves it to the front and returns what was there.
fn put_first<T>(set: &mut [Option<T>], way: usize, entry: T) -> Option<T> {
    set.swap(0, way);
    set[0].replace(entry)
}

pub(super) const BLOCK_SALT: u64 = 0x7a1c_d4e9_3b52_f608;
pub(super) const COARSE_SALT: u64 = 0x4f2b_8c17_d6a9_035e;
