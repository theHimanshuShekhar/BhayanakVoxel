//! One 8×8×8 brick: a 512-bit occupancy mask plus palette-compressed Material IDs (ADR 0002).

use crate::coord::{BRICK_SIZE, LocalCoord};
use crate::water::{SEAGRASS_MATERIAL, WATER_MATERIAL};
use std::collections::BTreeMap;

/// Voxels per brick.
pub const BRICK_VOXELS: usize = (BRICK_SIZE * BRICK_SIZE * BRICK_SIZE) as usize;

/// The kind of matter a solid Voxel is made of. An air Voxel is `None` wherever a Voxel is read
/// or written, so no Material ID is reserved for air.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Material(pub u16);

/// A set of the Voxels of a brick: one word for each layer of z, and in it bit `x + 8 y`, which is
/// the order of the brick's Voxels.
pub type VoxelMask = [u64; 8];

/// Version of the bytes [`Brick::encode`] writes, stored with each diverged brick in a Save (#62).
pub const SNAPSHOT_VERSION: u32 = 1;

/// Why [`Brick::decode`] could not read a brick snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrickDecodeError(&'static str);

impl std::fmt::Display for BrickDecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for BrickDecodeError {}

/// Sparse 8×8×8 block of Voxels.
///
/// A brick that is all air or all one Material is stored as a flag only. Anything else keeps an
/// occupancy mask and a palette of the Materials used, with a packed palette index per set Voxel
/// (1, 2, 4, 8 or 16 bits, growing with the palette), in mask order (#380). A mixed brick whose
/// palette has one entry stores no index bits.
#[derive(Clone, Debug)]
pub struct Brick(Repr);

#[derive(Clone, Debug)]
enum Repr {
    Air,
    Solid(Material),
    Mixed(Box<Mixed>),
}

#[derive(Clone, Debug)]
struct Mixed {
    /// Bit `i` is set when Voxel `i` is solid.
    occupancy: [u64; 8],
    /// Materials used in this brick, in first-use order. Entries are never removed, so after
    /// Voxels are overwritten some may be unused until the brick collapses to a flag. It can thus
    /// hold every Material of the table: the renderer's packing says at most 1023 (the 10 bits of
    /// its header, `render::scene::MAX_PALETTE`) and asserts it, which the table, of about 65,
    /// stays far below (a test in `render` checks it).
    palette: Vec<Material>,
    /// Bits per palette index (for a brick of one Material, 1 even though no index is stored).
    bits: u32,
    /// One packed palette index per set Voxel, in Voxel order (the rank of a set Voxel is the
    /// number of set Voxels before it in the occupancy mask), packed little-endian from the
    /// lowest bit. Empty when the palette has one entry: every index is 0.
    indices: Vec<u8>,
}

/// Bricks are equal when every Voxel is, whatever their palette layout. A mixed brick is never
/// uniform, since `set` collapses one that is, so a mixed brick is never equal to a flag.
impl PartialEq for Brick {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Repr::Air, Repr::Air) => true,
            (Repr::Solid(a), Repr::Solid(b)) => a == b,
            (Repr::Mixed(a), Repr::Mixed(b)) => {
                a.occupancy == b.occupancy && (0..BRICK_VOXELS).all(|i| a.get(i) == b.get(i))
            }
            _ => false,
        }
    }
}

impl Eq for Brick {}

/// Read-only view of how a brick is stored, for uploading it elsewhere (e.g. to the GPU).
#[derive(Clone, Copy, Debug)]
pub enum BrickView<'a> {
    Air,
    Solid(Material),
    Mixed {
        /// Bit `i % 64` of word `i / 64` is set when Voxel `i` is solid. Voxel `i` is
        /// `x | y << 3 | z << 6`.
        occupancy: &'a [u64; 8],
        /// Materials that the packed indices point into.
        palette: &'a [Material],
        /// Bits per palette index: 1, 2, 4, 8 or 16.
        bits: u32,
        /// One `bits`-wide palette index per set Voxel, in Voxel order (rank by the occupancy
        /// mask's popcount), packed little-endian from the lowest bit. Empty when the palette
        /// has one entry: every index is 0 (#380).
        indices: &'a [u8],
    },
}

/// Position of a Voxel in occupancy and index order: x fastest, then y, then z.
fn voxel_index(local: LocalCoord) -> usize {
    let [x, y, z] = local.map(usize::from);
    debug_assert!(x < 8 && y < 8 && z < 8);
    x | y << 3 | z << 6
}

/// Smallest index width that can address `palette_len` entries. 16 bits only occurs when a
/// brick holds more than 256 distinct Materials.
fn bits_for(palette_len: usize) -> u32 {
    match palette_len {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        17..=256 => 8,
        _ => 16,
    }
}

/// Bytes that `count` indices of `bits` bits take when packed.
fn packed_len(count: usize, bits: u32) -> usize {
    (count * bits as usize).div_ceil(8)
}

/// Reads the `bits`-wide index at slot `rank` from packed indices.
fn read_packed(indices: &[u8], bits: u32, rank: usize) -> usize {
    match bits {
        16 => usize::from(u16::from_le_bytes([
            indices[2 * rank],
            indices[2 * rank + 1],
        ])),
        8 => usize::from(indices[rank]),
        bits => {
            let bit = rank * bits as usize;
            usize::from(indices[bit / 8] >> (bit % 8)) & ((1usize << bits) - 1)
        }
    }
}

/// Writes `index` into slot `rank` of packed indices.
fn write_packed(indices: &mut [u8], bits: u32, rank: usize, index: usize) {
    match bits {
        16 => {
            let [lo, hi] = (index as u16).to_le_bytes();
            indices[2 * rank] = lo;
            indices[2 * rank + 1] = hi;
        }
        8 => indices[rank] = index as u8,
        bits => {
            let bit = rank * bits as usize;
            let mask = ((1u8 << bits) - 1) << (bit % 8);
            let byte = &mut indices[bit / 8];
            *byte = *byte & !mask | (index as u8) << (bit % 8);
        }
    }
}

impl Mixed {
    fn empty() -> Self {
        Self {
            occupancy: [0; 8],
            palette: Vec::new(),
            bits: 1,
            indices: Vec::new(),
        }
    }

    fn filled(material: Material) -> Self {
        Self {
            occupancy: [u64::MAX; 8],
            palette: vec![material],
            ..Self::empty()
        }
    }

    fn is_solid(&self, i: usize) -> bool {
        self.occupancy[i / 64] >> (i % 64) & 1 == 1
    }

    fn count(&self) -> usize {
        self.occupancy
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum()
    }

    /// How many set Voxels come before `i` in Voxel order: the slot of `i` if it is set.
    fn rank_below(&self, i: usize) -> usize {
        let (word, bit) = (i / 64, i % 64);
        let mut rank: usize = self.occupancy[..word]
            .iter()
            .map(|word| word.count_ones() as usize)
            .sum();
        if bit > 0 {
            rank += (self.occupancy[word] & ((1u64 << bit) - 1)).count_ones() as usize;
        }
        rank
    }

    fn index_len(&self) -> usize {
        if self.palette.len() <= 1 {
            0
        } else {
            packed_len(self.count(), self.bits)
        }
    }

    fn read_at_rank(&self, rank: usize) -> usize {
        if self.palette.len() <= 1 {
            0
        } else {
            read_packed(&self.indices, self.bits, rank)
        }
    }

    fn write_at_rank(&mut self, rank: usize, index: usize) {
        if self.palette.len() > 1 {
            write_packed(&mut self.indices, self.bits, rank, index);
        }
    }

    fn read_index(&self, i: usize) -> usize {
        self.read_at_rank(self.rank_below(i))
    }

    fn write_index(&mut self, i: usize, index: usize) {
        if self.palette.len() <= 1 {
            debug_assert_eq!(index, 0);
            return;
        }
        let rank = self.rank_below(i);
        self.write_at_rank(rank, index);
    }

    /// Makes room at `rank` for a new set Voxel's index, moving the later ones up. `count` is
    /// the number of set Voxels before the new one.
    fn insert_index(&mut self, rank: usize, count: usize, index: usize) {
        if self.palette.len() <= 1 {
            debug_assert_eq!(index, 0);
            return;
        }
        let new_len = packed_len(count + 1, self.bits);
        if new_len > self.indices.len() {
            self.indices.reserve_exact(new_len - self.indices.len());
            self.indices.resize(new_len, 0);
        }
        for r in (rank..count).rev() {
            let value = read_packed(&self.indices, self.bits, r);
            write_packed(&mut self.indices, self.bits, r + 1, value);
        }
        write_packed(&mut self.indices, self.bits, rank, index);
    }

    /// Removes the index at `rank`, moving the later ones down. `count` is the number of set
    /// Voxels before the removal.
    fn remove_index(&mut self, rank: usize, count: usize) {
        if self.palette.len() <= 1 {
            return;
        }
        let new_count = count - 1;
        for r in rank..new_count {
            let value = read_packed(&self.indices, self.bits, r + 1);
            write_packed(&mut self.indices, self.bits, r, value);
        }
        let new_len = packed_len(new_count, self.bits);
        self.indices.truncate(new_len);
        let used = new_count * self.bits as usize;
        if !used.is_multiple_of(8)
            && let Some(last) = self.indices.last_mut()
        {
            *last &= (1u8 << (used % 8)) - 1;
        }
    }

    /// Repacks every index at `bits` wide.
    fn widen(&mut self, bits: u32) {
        let old = self.clone();
        self.bits = bits;
        self.indices = if self.palette.len() <= 1 {
            Vec::new()
        } else {
            vec![0; packed_len(old.count(), bits)]
        };
        if self.palette.len() > 1 {
            let mut rank = 0;
            for i in 0..BRICK_VOXELS {
                if old.is_solid(i) {
                    let value = old.read_at_rank(rank);
                    write_packed(&mut self.indices, bits, rank, value);
                    rank += 1;
                }
            }
        }
    }

    fn get(&self, i: usize) -> Option<Material> {
        self.is_solid(i).then(|| self.palette[self.read_index(i)])
    }

    fn set(&mut self, i: usize, voxel: Option<Material>) {
        let Some(material) = voxel else {
            if !self.is_solid(i) {
                return;
            }
            if self.palette.len() > 1 {
                let count = self.count();
                let rank = self.rank_below(i);
                self.remove_index(rank, count);
            }
            self.occupancy[i / 64] &= !(1 << (i % 64));
            return;
        };
        let was_solid = self.is_solid(i);
        let index = self.palette_index(material);
        if was_solid {
            self.write_index(i, index);
        } else {
            if self.palette.len() > 1 {
                let count = self.count();
                let rank = self.rank_below(i);
                self.insert_index(rank, count, index);
            }
            self.occupancy[i / 64] |= 1 << (i % 64);
        }
    }

    /// Makes the Voxels of `mask` air, keeping the indices of the rest.
    fn clear_mask(&mut self, mask: &VoxelMask) {
        let old = self.occupancy;
        let occupancy = std::array::from_fn(|w| old[w] & !mask[w]);
        if occupancy == old {
            return;
        }
        if self.palette.len() <= 1 {
            self.occupancy = occupancy;
            return;
        }
        let old_indices = std::mem::take(&mut self.indices);
        let new_count = occupancy.iter().map(|w| w.count_ones() as usize).sum();
        let mut indices = vec![0; packed_len(new_count, self.bits)];
        let (mut old_rank, mut new_rank) = (0, 0);
        for w in 0..8 {
            let mut bits = old[w];
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                let value = read_packed(&old_indices, self.bits, old_rank);
                old_rank += 1;
                if mask[w] >> b & 1 == 0 {
                    write_packed(&mut indices, self.bits, new_rank, value);
                    new_rank += 1;
                }
                bits &= bits - 1;
            }
        }
        self.occupancy = occupancy;
        self.indices = indices;
    }

    /// Makes the Voxels of `mask` `material`, keeping the indices of the rest.
    fn fill_mask(&mut self, mask: &VoxelMask, material: Material) {
        let index = self.palette_index(material);
        let old = self.occupancy;
        let occupancy = std::array::from_fn(|w| old[w] | mask[w]);
        if self.palette.len() <= 1 {
            debug_assert_eq!(index, 0);
            self.occupancy = occupancy;
            return;
        }
        // Overwriting Voxels that are already set leaves every rank unchanged: write their
        // slots directly instead of rebuilding the sparse indices.
        if occupancy == old {
            for (w, &mask_word) in mask.iter().enumerate() {
                let mut bits = mask_word & old[w];
                while bits != 0 {
                    let b = bits.trailing_zeros() as usize;
                    let at = w * 64 + b;
                    let rank = self.rank_below(at);
                    self.write_at_rank(rank, index);
                    bits &= bits - 1;
                }
            }
            return;
        }
        let old_indices = std::mem::take(&mut self.indices);
        let new_count = occupancy.iter().map(|w| w.count_ones() as usize).sum();
        let mut indices = vec![0; packed_len(new_count, self.bits)];
        let (mut old_rank, mut new_rank) = (0, 0);
        for w in 0..8 {
            let mut bits = occupancy[w];
            while bits != 0 {
                let b = bits.trailing_zeros() as usize;
                let bit = 1u64 << b;
                let old_solid = old[w] & bit != 0;
                let old_value = old_solid.then(|| {
                    let value = read_packed(&old_indices, self.bits, old_rank);
                    old_rank += 1;
                    value
                });
                let value = if mask[w] & bit != 0 {
                    index
                } else {
                    old_value.expect("a set Voxel that is not filled was set before")
                };
                write_packed(&mut indices, self.bits, new_rank, value);
                new_rank += 1;
                bits &= bits - 1;
            }
        }
        self.occupancy = occupancy;
        self.indices = indices;
    }

    /// The place of `material` in the palette, which it is added to if it is not there.
    fn palette_index(&mut self, material: Material) -> usize {
        self.palette
            .iter()
            .position(|&m| m == material)
            .unwrap_or_else(|| {
                let old_len = self.palette.len();
                self.palette.push(material);
                let bits = bits_for(self.palette.len());
                if old_len < 2 {
                    self.bits = bits;
                    if self.palette.len() <= 1 {
                        self.indices.clear();
                    } else {
                        // The first index slot of each set Voxel is 0 (the old material).
                        self.indices = vec![0; self.index_len()];
                    }
                } else if bits != self.bits {
                    self.widen(bits);
                }
                self.palette.len() - 1
            })
    }

    /// The flag this brick can be stored as, if it is uniform.
    fn uniform(&self) -> Option<Repr> {
        if self.occupancy == [0; 8] {
            return Some(Repr::Air);
        }
        if self.occupancy != [u64::MAX; 8] {
            return None;
        }
        let first = self.get(0)?;
        (1..BRICK_VOXELS)
            .all(|i| self.get(i) == Some(first))
            .then_some(Repr::Solid(first))
    }
}
impl Brick {
    /// A brick of only air.
    pub const AIR: Brick = Brick(Repr::Air);

    /// A brick filled with one Material.
    pub fn solid(material: Material) -> Brick {
        Brick(Repr::Solid(material))
    }

    /// Bytes this brick holds on the heap, beyond its value in the store's table: a mixed brick's
    /// `Box<Mixed>` and its palette and packed indices. A flag (`Air`, `Solid`) holds none.
    pub fn heap_bytes(&self) -> u64 {
        match &self.0 {
            Repr::Air | Repr::Solid(_) => 0,
            Repr::Mixed(mixed) => {
                std::mem::size_of::<Mixed>() as u64
                    + (mixed.palette.capacity() * std::mem::size_of::<Material>()) as u64
                    + mixed.indices.capacity() as u64
            }
        }
    }

    /// Makes a brick whose Voxels are the union of `masks`, each `material` for its mask, in one
    /// pass (the generator's occupied Voxels are collected as a mask per Material). Materials are
    /// kept in first-use order.
    pub fn from_masks(masks: &[(Material, VoxelMask)]) -> Brick {
        let mut occupancy = [0u64; 8];
        for (_, mask) in masks {
            for (word, bits) in occupancy.iter_mut().zip(mask) {
                *word |= *bits;
            }
        }
        if occupancy == [0; 8] {
            return Brick::AIR;
        }
        let mut palette: Vec<Material> = Vec::new();
        for &(material, _) in masks {
            if !palette.contains(&material) {
                palette.push(material);
            }
        }
        if occupancy == [u64::MAX; 8] && palette.len() == 1 {
            return Brick::solid(palette[0]);
        }
        let bits = bits_for(palette.len());
        let count = occupancy.iter().map(|w| w.count_ones() as usize).sum();
        let mut indices = if palette.len() <= 1 {
            Vec::new()
        } else {
            vec![0; packed_len(count, bits)]
        };
        if palette.len() > 1 {
            let mut rank = 0;
            for (w, &word) in occupancy.iter().enumerate() {
                let mut left = word;
                while left != 0 {
                    let b = left.trailing_zeros() as usize;
                    let material = masks
                        .iter()
                        .find(|(_, mask)| mask[w] >> b & 1 != 0)
                        .map(|&(m, _)| m)
                        .expect("every set Voxel is in a mask");
                    let index = palette
                        .iter()
                        .position(|&m| m == material)
                        .expect("the Material is in the palette");
                    write_packed(&mut indices, bits, rank, index);
                    rank += 1;
                    left &= left - 1;
                }
            }
        }
        Brick(Repr::Mixed(Box::new(Mixed {
            occupancy,
            palette,
            bits,
            indices,
        })))
    }

    /// The Voxel at `local`: `None` for air.
    pub fn get(&self, local: LocalCoord) -> Option<Material> {
        match &self.0 {
            Repr::Air => None,
            Repr::Solid(material) => Some(*material),
            Repr::Mixed(mixed) => mixed.get(voxel_index(local)),
        }
    }

    /// Sets the Voxel at `local`. A brick that becomes uniform collapses back to a flag.
    pub fn set(&mut self, local: LocalCoord, voxel: Option<Material>) {
        if self.get(local) == voxel {
            return;
        }
        let mut mixed = match std::mem::replace(&mut self.0, Repr::Air) {
            Repr::Mixed(mixed) => mixed,
            Repr::Air => Box::new(Mixed::empty()),
            Repr::Solid(material) => Box::new(Mixed::filled(material)),
        };
        mixed.set(voxel_index(local), voxel);
        self.0 = mixed.uniform().unwrap_or(Repr::Mixed(mixed));
    }

    /// The solid Voxels of the brick, as a [`VoxelMask`].
    pub fn solid_mask(&self) -> VoxelMask {
        match &self.0 {
            Repr::Air => [0; 8],
            Repr::Solid(_) => [u64::MAX; 8],
            Repr::Mixed(mixed) => mixed.occupancy,
        }
    }

    /// Adds to `counts`, for each Material, how many solid Voxels of `mask` are of it.
    pub fn count_materials(&self, mask: &VoxelMask, counts: &mut BTreeMap<Material, u64>) {
        let solid = self.solid_mask();
        let wanted: VoxelMask = std::array::from_fn(|w| solid[w] & mask[w]);
        let total: u64 = wanted.iter().map(|w| u64::from(w.count_ones())).sum();
        if total == 0 {
            return;
        }
        match &self.0 {
            Repr::Air => {}
            Repr::Solid(material) => *counts.entry(*material).or_default() += total,
            Repr::Mixed(mixed) if mixed.palette.len() == 1 => {
                *counts.entry(mixed.palette[0]).or_default() += total;
            }
            Repr::Mixed(mixed) => {
                let mut by_entry = vec![0u64; mixed.palette.len()];
                // The solid Voxels before the word: a Voxel's index is at its rank among them.
                let mut before = 0;
                for (&occupancy, &wanted) in mixed.occupancy.iter().zip(&wanted) {
                    let mut left = wanted;
                    while left != 0 {
                        let below = (left & left.wrapping_neg()) - 1;
                        let rank = before + (occupancy & below).count_ones() as usize;
                        by_entry[read_packed(&mixed.indices, mixed.bits, rank)] += 1;
                        left &= left - 1;
                    }
                    before += occupancy.count_ones() as usize;
                }
                for (&material, count) in mixed.palette.iter().zip(by_entry) {
                    if count > 0 {
                        *counts.entry(material).or_default() += count;
                    }
                }
            }
        }
    }

    /// Makes the Voxels of `mask` air, and the brick uniform if that leaves it so. The same as
    /// [`Brick::set`] of each of them, in one go.
    pub fn clear(&mut self, mask: &VoxelMask) {
        if *mask == [0; 8] || self.is_air() {
            return;
        }
        if *mask == [u64::MAX; 8] {
            self.0 = Repr::Air;
            return;
        }
        let mut mixed = match std::mem::replace(&mut self.0, Repr::Air) {
            Repr::Mixed(mixed) => mixed,
            Repr::Air => unreachable!("an air brick has returned"),
            Repr::Solid(material) => Box::new(Mixed::filled(material)),
        };
        mixed.clear_mask(mask);
        self.0 = mixed.uniform().unwrap_or(Repr::Mixed(mixed));
    }

    /// Makes the Voxels of `mask` solid, of `material`, and the brick uniform if that leaves it
    /// so. The same as [`Brick::set`] of each of them, in one go.
    pub fn fill(&mut self, mask: &VoxelMask, material: Material) {
        if *mask == [0; 8] || matches!(self.0, Repr::Solid(m) if m == material) {
            return;
        }
        if *mask == [u64::MAX; 8] {
            self.0 = Repr::Solid(material);
            return;
        }
        let mut mixed = match std::mem::replace(&mut self.0, Repr::Air) {
            Repr::Mixed(mixed) => mixed,
            Repr::Air => Box::new(Mixed::empty()),
            Repr::Solid(material) => Box::new(Mixed::filled(material)),
        };
        mixed.fill_mask(mask, material);
        self.0 = mixed.uniform().unwrap_or(Repr::Mixed(mixed));
    }

    /// Makes the Voxels of each `(material, mask)` solid, applying the masks in one pass (the
    /// generator's Voxels are collected as a mask per Material). The same as calling
    /// [`Brick::fill`] for each pair in order, with the masks disjoint.
    pub fn fill_masks(&mut self, masks: &[(Material, VoxelMask)]) {
        if masks.is_empty() {
            return;
        }
        let mut new_occ = self.solid_mask();
        for (_, mask) in masks {
            for (word, bits) in new_occ.iter_mut().zip(mask) {
                *word |= *bits;
            }
        }
        if new_occ == [0; 8] {
            self.0 = Repr::Air;
            return;
        }
        let old_palette: Vec<Material> = match &self.0 {
            Repr::Air => Vec::new(),
            Repr::Solid(material) => vec![*material],
            Repr::Mixed(mixed) => mixed.palette.clone(),
        };
        let old = match &self.0 {
            Repr::Mixed(mixed) => Some(mixed),
            _ => None,
        };
        let mut palette = old_palette;
        for &(material, _) in masks {
            if !palette.contains(&material) {
                palette.push(material);
            }
        }
        let bits = bits_for(palette.len());
        let count = new_occ.iter().map(|w| w.count_ones() as usize).sum();
        let mut indices = if palette.len() <= 1 {
            Vec::new()
        } else {
            vec![0; packed_len(count, bits)]
        };
        if palette.len() > 1 {
            let mask_index = |w: usize, b: usize| -> Option<usize> {
                masks
                    .iter()
                    .rev()
                    .find(|(_, mask)| mask[w] >> b & 1 != 0)
                    .map(|&(material, _)| {
                        palette
                            .iter()
                            .position(|&m| m == material)
                            .expect("the Material is in the palette")
                    })
            };
            let old_count_bits = old.map_or(1, |mixed| mixed.bits);
            let (mut old_rank, mut new_rank) = (0, 0);
            for (w, &new_word) in new_occ.iter().enumerate() {
                let mut left = new_word;
                while left != 0 {
                    let b = left.trailing_zeros() as usize;
                    let bit = 1u64 << b;
                    let old_solid = old.is_some_and(|mixed| mixed.occupancy[w] & bit != 0)
                        || matches!(self.0, Repr::Solid(_));
                    let old_value = if old_solid {
                        let value = if let Some(mixed) = old {
                            if mixed.palette.len() <= 1 {
                                0
                            } else {
                                read_packed(&mixed.indices, old_count_bits, old_rank)
                            }
                        } else {
                            0
                        };
                        old_rank += 1;
                        Some(value)
                    } else {
                        None
                    };
                    let value = mask_index(w, b).unwrap_or_else(|| {
                        old_value.expect("a set Voxel that is not filled was set before")
                    });
                    write_packed(&mut indices, bits, new_rank, value);
                    new_rank += 1;
                    left &= left - 1;
                }
            }
        }
        let mixed = Mixed {
            occupancy: new_occ,
            palette,
            bits,
            indices,
        };
        self.0 = mixed.uniform().unwrap_or(Repr::Mixed(Box::new(mixed)));
    }

    /// The brick's bytes for a Save's diverged-brick snapshot (#62), in version
    /// [`SNAPSHOT_VERSION`]: a tag byte, then Air's nothing, Solid's Material, or Mixed's
    /// occupancy, palette, index width and packed indices, all little-endian.
    ///
    /// The encoding is canonical enough for a round trip to the same Voxels, and [`Brick::decode`]
    /// refuses anything malformed.
    pub fn encode(&self) -> Vec<u8> {
        match self.view() {
            BrickView::Air => vec![0],
            BrickView::Solid(Material(id)) => {
                let mut out = Vec::with_capacity(3);
                out.push(1);
                out.extend_from_slice(&id.to_le_bytes());
                out
            }
            BrickView::Mixed {
                occupancy,
                palette,
                bits,
                indices,
            } => {
                let mut out =
                    Vec::with_capacity(1 + 64 + 2 + palette.len() * 2 + 1 + indices.len());
                out.push(2);
                for word in occupancy {
                    out.extend_from_slice(&word.to_le_bytes());
                }
                out.extend_from_slice(&(palette.len() as u16).to_le_bytes());
                for Material(id) in palette {
                    out.extend_from_slice(&id.to_le_bytes());
                }
                out.push(bits as u8);
                out.extend_from_slice(indices);
                out
            }
        }
    }

    /// Reads the bytes [`Brick::encode`] wrote, refusing a malformed snapshot.
    pub fn decode(bytes: &[u8]) -> Result<Brick, BrickDecodeError> {
        let Some((&tag, rest)) = bytes.split_first() else {
            return Err(BrickDecodeError("empty brick snapshot"));
        };
        match tag {
            0 => {
                if !rest.is_empty() {
                    return Err(BrickDecodeError("trailing bytes after an air brick"));
                }
                Ok(Brick::AIR)
            }
            1 => {
                if rest.len() != 2 {
                    return Err(BrickDecodeError("a solid brick is three bytes"));
                }
                Ok(Brick::solid(Material(u16::from_le_bytes([
                    rest[0], rest[1],
                ]))))
            }
            2 => {
                if rest.len() < 64 + 2 {
                    return Err(BrickDecodeError("a mixed brick is cut short"));
                }
                let mut occupancy = [0u64; 8];
                for (i, word) in occupancy.iter_mut().enumerate() {
                    let at = i * 8;
                    *word = u64::from_le_bytes(rest[at..at + 8].try_into().expect("eight bytes"));
                }
                let mut cursor = 64;
                let palette_len = usize::from(u16::from_le_bytes([rest[cursor], rest[cursor + 1]]));
                cursor += 2;
                let palette_bytes = palette_len
                    .checked_mul(2)
                    .ok_or(BrickDecodeError("palette is too long"))?;
                if rest.len() < cursor + palette_bytes + 1 {
                    return Err(BrickDecodeError("a mixed brick is cut short"));
                }
                let mut palette = Vec::with_capacity(palette_len);
                for _ in 0..palette_len {
                    let id = u16::from_le_bytes([rest[cursor], rest[cursor + 1]]);
                    palette.push(Material(id));
                    cursor += 2;
                }
                let bits = u32::from(rest[cursor]);
                cursor += 1;
                if !matches!(bits, 1 | 2 | 4 | 8 | 16) {
                    return Err(BrickDecodeError("unknown index width"));
                }
                let count: usize = occupancy.iter().map(|w| w.count_ones() as usize).sum();
                if count == 0 {
                    return Err(BrickDecodeError("a mixed brick has no solid voxels"));
                }
                if palette.is_empty() {
                    return Err(BrickDecodeError("a mixed brick has no palette"));
                }
                let expected = if palette.len() <= 1 {
                    0
                } else {
                    packed_len(count, bits)
                };
                if rest.len() - cursor != expected {
                    return Err(BrickDecodeError("indices have the wrong length"));
                }
                let indices = rest[cursor..].to_vec();
                if palette.len() > 1 {
                    for rank in 0..count {
                        if read_packed(&indices, bits, rank) >= palette.len() {
                            return Err(BrickDecodeError("an index is past the palette"));
                        }
                    }
                }
                let mixed = Mixed {
                    occupancy,
                    palette,
                    bits,
                    indices,
                };
                Ok(Brick(
                    mixed.uniform().unwrap_or(Repr::Mixed(Box::new(mixed))),
                ))
            }
            _ => Err(BrickDecodeError("unknown brick snapshot tag")),
        }
    }

    /// The brick's stored representation.
    pub fn view(&self) -> BrickView<'_> {
        match &self.0 {
            Repr::Air => BrickView::Air,
            Repr::Solid(material) => BrickView::Solid(*material),
            Repr::Mixed(mixed) => BrickView::Mixed {
                occupancy: &mixed.occupancy,
                palette: &mixed.palette,
                bits: mixed.bits,
                indices: &mixed.indices,
            },
        }
    }

    /// Writes this brick's stored representation into `out`: its tag, and for a mixed brick its
    /// occupancy, palette, index width and packed indices. For the test Planet cache only
    /// (`planet_gen::test_cache`); the exact storage is kept so a loaded brick is the one the
    /// generator made, layout and all.
    #[doc(hidden)]
    pub fn encode_cache(&self, out: &mut Vec<u8>) {
        match &self.0 {
            Repr::Air => out.push(0),
            Repr::Solid(material) => {
                out.push(1);
                out.extend_from_slice(&material.0.to_le_bytes());
            }
            Repr::Mixed(mixed) => {
                out.push(2);
                for word in mixed.occupancy {
                    out.extend_from_slice(&word.to_le_bytes());
                }
                out.extend_from_slice(&(mixed.palette.len() as u32).to_le_bytes());
                for material in &mixed.palette {
                    out.extend_from_slice(&material.0.to_le_bytes());
                }
                out.push(mixed.bits as u8);
                out.extend_from_slice(&(mixed.indices.len() as u32).to_le_bytes());
                out.extend_from_slice(&mixed.indices);
            }
        }
    }

    /// Reads a brick written by [`Brick::encode_cache`] from the start of `bytes` and returns it
    /// with the bytes it took. Returns `None` for a tag that is not one, a short buffer, or a
    /// stored representation that cannot be a brick, so a corrupt cache file cannot make a brick
    /// that panics when read.
    #[doc(hidden)]
    pub fn decode_cache(bytes: &[u8]) -> Option<(Brick, usize)> {
        let tag = *bytes.first()?;
        match tag {
            0 => Some((Brick::AIR, 1)),
            1 => {
                let material = Material(u16::from_le_bytes(*bytes.get(1..3)?.first_chunk()?));
                Some((Brick::solid(material), 3))
            }
            2 => {
                let mut at = 1;
                let mut occupancy = [0u64; 8];
                for word in &mut occupancy {
                    *word = u64::from_le_bytes(*bytes.get(at..at + 8)?.first_chunk()?);
                    at += 8;
                }
                if occupancy == [0; 8] {
                    return None;
                }
                let palette_len =
                    u32::from_le_bytes(*bytes.get(at..at + 4)?.first_chunk()?) as usize;
                at += 4;
                if palette_len == 0 || palette_len > usize::from(u16::MAX) + 1 {
                    return None;
                }
                let palette_bytes = palette_len.checked_mul(2)?;
                let palette_end = at.checked_add(palette_bytes)?;
                let palette_raw = bytes.get(at..palette_end)?;
                let palette: Vec<Material> = palette_raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| Material(u16::from_le_bytes(*pair)))
                    .collect();
                at = palette_end;
                let bits = u32::from(*bytes.get(at)?);
                at += 1;
                if bits != bits_for(palette_len) {
                    return None;
                }
                let indices_len =
                    u32::from_le_bytes(*bytes.get(at..at + 4)?.first_chunk()?) as usize;
                at += 4;
                let count: usize = occupancy
                    .iter()
                    .map(|word| word.count_ones() as usize)
                    .sum();
                let want = if palette_len <= 1 {
                    0
                } else {
                    packed_len(count, bits)
                };
                if indices_len != want {
                    return None;
                }
                let indices_end = at.checked_add(indices_len)?;
                let indices = bytes.get(at..indices_end)?.to_vec();
                at = indices_end;
                if palette_len > 1 {
                    for rank in 0..count {
                        if read_packed(&indices, bits, rank) >= palette_len {
                            return None;
                        }
                    }
                }
                let mixed = Mixed {
                    occupancy,
                    palette,
                    bits,
                    indices,
                };
                Some((Brick(Repr::Mixed(Box::new(mixed))), at))
            }
            _ => None,
        }
    }

    /// True when every Voxel of the brick is solid.
    pub fn is_full(&self) -> bool {
        match &self.0 {
            Repr::Air => false,
            Repr::Solid(_) => true,
            Repr::Mixed(mixed) => mixed.occupancy.iter().all(|&w| w == u64::MAX),
        }
    }

    /// True when the brick is all air.
    pub fn is_air(&self) -> bool {
        matches!(self.0, Repr::Air)
    }

    /// True when the brick is all air or all one Material, and so has no per-Voxel storage.
    pub fn is_uniform(&self) -> bool {
        !matches!(self.0, Repr::Mixed(_))
    }

    /// Bits per palette index: 0 for a uniform brick, otherwise 1, 2, 4, 8 or 16.
    pub fn index_bits(&self) -> u32 {
        match &self.0 {
            Repr::Mixed(mixed) => mixed.bits,
            _ => 0,
        }
    }

    /// Heap bytes held for per-Voxel data: 0 for a uniform brick.
    pub fn storage_bytes(&self) -> usize {
        match &self.0 {
            Repr::Mixed(mixed) => mixed.indices.len() + mixed.palette.len() * size_of::<Material>(),
            _ => 0,
        }
    }

    /// FNV-1a hash of the canonical content: occupancy and Material of every Voxel in index
    /// order (x fastest). It ignores palette layout, so equal content always hashes equal and
    /// storage refactors do not change it.
    pub fn content_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut eat =
            |byte: u8| hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        for i in 0..BRICK_VOXELS {
            match self.get([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8]) {
                None => [0, 0, 0],
                Some(Material(id)) => {
                    let [lo, hi] = id.to_le_bytes();
                    [1, lo, hi]
                }
            }
            .into_iter()
            .for_each(&mut eat);
        }
        hash
    }

    /// The hash that two machines compare (ADR 0003): [`Brick::content_hash`] with the small
    /// Plants a character walks through ([`is_small_plant`]) left out, because a weak machine may
    /// draw fewer of them. Seagrass, which stands in water, counts as water.
    pub fn fingerprint(&self) -> u64 {
        let mut kept = self.clone();
        for i in 0..BRICK_VOXELS {
            let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
            match self.get(local) {
                Some(m) if m == SEAGRASS_MATERIAL => kept.set(local, Some(WATER_MATERIAL)),
                Some(m) if is_small_plant(m) => kept.set(local, None),
                _ => {}
            }
        }
        kept.content_hash()
    }
}

/// Whether `material` is one of the small Plants a character walks through, which a weak machine
/// may have fewer of (`docs/plants.md` §9): flowers, grass, ferns, mushrooms, seagrass and the
/// curtains of vines and beards, a cliff's too. Leaves are a tree's and are not: every machine has
/// its trees.
pub fn is_small_plant(material: Material) -> bool {
    matches!(material.0, 23 | 71..=79 | 83..=88 | 215..=217 | 248)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROCK: Material = Material(7);

    fn local(i: usize) -> LocalCoord {
        [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8]
    }

    #[test]
    fn a_new_brick_is_all_air() {
        let b = Brick::AIR;
        assert!((0..BRICK_VOXELS).all(|i| b.get(local(i)).is_none()));
    }

    #[test]
    fn a_solid_brick_reads_its_material_everywhere() {
        let b = Brick::solid(ROCK);
        assert!((0..BRICK_VOXELS).all(|i| b.get(local(i)) == Some(ROCK)));
    }

    #[test]
    fn set_then_get_round_trips_without_disturbing_neighbours() {
        let mut b = Brick::AIR;
        b.set([3, 4, 5], Some(ROCK));
        assert_eq!(b.get([3, 4, 5]), Some(ROCK));
        assert_eq!(b.get([4, 4, 5]), None);
        assert_eq!(b.get([3, 5, 5]), None);
        assert_eq!(b.get([3, 4, 6]), None);
        b.set([3, 4, 5], None);
        assert_eq!(b.get([3, 4, 5]), None);
    }

    #[test]
    fn digging_one_voxel_out_of_a_solid_brick_keeps_the_rest() {
        let mut b = Brick::solid(ROCK);
        b.set([7, 7, 7], None);
        assert_eq!(b.get([7, 7, 7]), None);
        assert_eq!(b.get([0, 0, 0]), Some(ROCK));
        assert_eq!(b.get([7, 7, 6]), Some(ROCK));
    }

    #[test]
    fn uniform_bricks_have_no_per_voxel_storage() {
        assert!(Brick::AIR.is_air() && !Brick::solid(ROCK).is_air());
        for b in [Brick::AIR, Brick::solid(ROCK)] {
            assert!(b.is_uniform());
            assert_eq!(b.storage_bytes(), 0);
            assert_eq!(b.index_bits(), 0);
        }
    }

    /// A brick of bits of two Materials and air, the same each time.
    fn patchy() -> Brick {
        let mut b = Brick::solid(ROCK);
        for i in (0..BRICK_VOXELS).step_by(3) {
            b.set(local(i), (i % 2 == 0).then_some(Material(9)));
        }
        b
    }

    /// A mask of the Voxels `pick` says, in the order of the brick's.
    fn mask_of(pick: impl Fn(usize) -> bool) -> VoxelMask {
        let mut mask = [0; 8];
        for i in (0..BRICK_VOXELS).filter(|&i| pick(i)) {
            mask[i / 64] |= 1 << (i % 64);
        }
        mask
    }

    #[test]
    fn clearing_and_filling_by_mask_are_setting_each_voxel_and_collapse_what_becomes_uniform() {
        let brick = |kind: usize| match kind {
            0 => Brick::AIR,
            1 => Brick::solid(ROCK),
            2 => Brick::solid(Material(9)),
            _ => patchy(),
        };
        let masks = [
            mask_of(|_| false),
            mask_of(|_| true),
            mask_of(|i| i % 5 == 0),
            mask_of(|i| i < 256),
        ];
        for kind in 0..4 {
            for mask in &masks {
                let in_mask = |i: usize| mask[i / 64] >> (i % 64) & 1 == 1;
                let mut by_mask = brick(kind);
                by_mask.clear(mask);
                let mut by_voxel = brick(kind);
                for i in (0..BRICK_VOXELS).filter(|&i| in_mask(i)) {
                    by_voxel.set(local(i), None);
                }
                assert_eq!(by_mask, by_voxel, "clear, brick {kind}");
                assert_eq!(by_mask.is_uniform(), by_voxel.is_uniform());
                assert_eq!(by_mask.solid_mask(), by_voxel.solid_mask());

                for material in [ROCK, Material(4)] {
                    let mut by_mask = brick(kind);
                    by_mask.fill(mask, material);
                    let mut by_voxel = brick(kind);
                    for i in (0..BRICK_VOXELS).filter(|&i| in_mask(i)) {
                        by_voxel.set(local(i), Some(material));
                    }
                    assert_eq!(by_mask, by_voxel, "fill, brick {kind}");
                    assert_eq!(by_mask.is_uniform(), by_voxel.is_uniform());
                    assert_eq!(by_mask.content_hash(), by_voxel.content_hash());
                }
            }
        }
    }

    #[test]
    fn from_masks_and_fill_masks_match_setting_and_filling_each_voxel() {
        let (a, b) = (Material(11), Material(12));
        let mut mask_a = [0u64; 8];
        let mut mask_b = [0u64; 8];
        for i in 0..BRICK_VOXELS {
            if i % 5 == 0 && i % 3 != 1 {
                mask_a[i / 64] |= 1 << (i % 64);
            } else if i % 7 == 2 {
                mask_b[i / 64] |= 1 << (i % 64);
            }
        }
        // from_masks is setting each mask's Voxels in mask order.
        let mut by_voxel = Brick::AIR;
        for i in 0..BRICK_VOXELS {
            if mask_a[i / 64] >> (i % 64) & 1 != 0 {
                by_voxel.set(local(i), Some(a));
            } else if mask_b[i / 64] >> (i % 64) & 1 != 0 {
                by_voxel.set(local(i), Some(b));
            }
        }
        assert_eq!(Brick::from_masks(&[(a, mask_a), (b, mask_b)]), by_voxel);
        // fill_masks applies them in one pass, the same as filling each in turn.
        let mut together = patchy();
        together.fill_masks(&[(a, mask_a), (b, mask_b)]);
        let mut one_by_one = patchy();
        one_by_one.fill(&mask_a, a);
        one_by_one.fill(&mask_b, b);
        assert_eq!(together, one_by_one);
        for i in 0..BRICK_VOXELS {
            assert_eq!(
                together.get(local(i)),
                one_by_one.get(local(i)),
                "voxel {i}"
            );
        }
    }

    #[test]
    fn writing_the_value_already_there_keeps_a_brick_uniform() {
        let mut b = Brick::solid(ROCK);
        b.set([1, 2, 3], Some(ROCK));
        assert!(b.is_uniform());
        let mut b = Brick::AIR;
        b.set([1, 2, 3], None);
        assert!(b.is_uniform());
    }

    #[test]
    fn bricks_with_the_same_voxels_are_equal_whatever_order_they_were_written_in() {
        // Different palette order, and so different index layout, for the same content.
        let voxels = [
            ([0, 0, 0], 5),
            ([1, 0, 0], 6),
            ([2, 0, 0], 7),
            ([3, 3, 3], 5),
        ];
        let (mut forwards, mut backwards) = (Brick::AIR, Brick::AIR);
        for &(at, id) in &voxels {
            forwards.set(at, Some(Material(id)));
        }
        for &(at, id) in voxels.iter().rev() {
            backwards.set(at, Some(Material(id)));
        }
        let palette = |b: &Brick| match b.view() {
            BrickView::Mixed { palette, .. } => palette.to_vec(),
            _ => unreachable!("the brick is mixed"),
        };
        assert_ne!(palette(&forwards), palette(&backwards));
        assert_eq!(forwards, backwards);
        // Overwriting leaves an unused palette entry behind, which does not matter either.
        let mut overwritten = forwards.clone();
        overwritten.set([1, 0, 0], Some(Material(9)));
        overwritten.set([1, 0, 0], Some(Material(6)));
        assert_eq!(overwritten, forwards);
    }

    #[test]
    fn bricks_with_different_voxels_are_not_equal() {
        let mut base = Brick::AIR;
        base.set([1, 2, 3], Some(ROCK));
        let mut other_material = Brick::AIR;
        other_material.set([1, 2, 3], Some(Material(8)));
        let mut other_place = Brick::AIR;
        other_place.set([1, 2, 4], Some(ROCK));
        let mut extra = base.clone();
        extra.set([5, 5, 5], Some(ROCK));
        for other in [&other_material, &other_place, &extra, &Brick::AIR] {
            assert_ne!(&base, other);
        }
        // A flag is never equal to a mixed brick, nor air to a solid one.
        assert_ne!(Brick::AIR, Brick::solid(ROCK));
        assert_ne!(Brick::solid(ROCK), Brick::solid(Material(8)));
        assert_eq!(Brick::solid(ROCK), Brick::solid(ROCK));
        assert_ne!(Brick::solid(ROCK), base);
    }

    #[test]
    fn a_mixed_brick_is_not_uniform_and_has_storage() {
        let mut b = Brick::AIR;
        b.set([0, 0, 0], Some(ROCK));
        assert!(!b.is_uniform());
        assert!(b.storage_bytes() > 0);
    }

    #[test]
    fn clearing_the_last_solid_voxel_collapses_to_air() {
        let mut b = Brick::AIR;
        b.set([0, 0, 0], Some(ROCK));
        b.set([0, 0, 0], None);
        assert!(b.is_uniform());
        assert_eq!(b.storage_bytes(), 0);
    }

    #[test]
    fn filling_the_last_air_voxel_collapses_to_solid() {
        let mut b = Brick::solid(ROCK);
        b.set([2, 2, 2], None);
        assert!(!b.is_uniform());
        b.set([2, 2, 2], Some(ROCK));
        assert!(b.is_uniform());
        assert_eq!(b.storage_bytes(), 0);
        assert_eq!(b.get([5, 5, 5]), Some(ROCK));
    }

    #[test]
    fn a_full_brick_of_one_material_collapses_even_after_a_second_material_was_used() {
        let mut b = Brick::solid(ROCK);
        b.set([0, 0, 0], Some(Material(9)));
        b.set([0, 0, 0], Some(ROCK));
        assert!(b.is_uniform());
    }

    /// Fills the first `n` Voxels with `n` distinct Materials.
    fn with_distinct_materials(n: usize) -> Brick {
        let mut b = Brick::AIR;
        for i in 0..n {
            b.set(local(i), Some(Material(1000 + i as u16)));
        }
        b
    }

    #[test]
    fn palette_index_width_grows_with_the_palette() {
        for (distinct, bits) in [
            (1, 1),
            (2, 1),
            (3, 2),
            (4, 2),
            (5, 4),
            (16, 4),
            (17, 8),
            (256, 8),
            (257, 16),
            (512, 16),
        ] {
            let b = with_distinct_materials(distinct);
            assert_eq!(b.index_bits(), bits, "{distinct} Materials");
        }
    }

    #[test]
    fn growing_the_palette_preserves_every_voxel() {
        let b = with_distinct_materials(512);
        for i in 0..512 {
            assert_eq!(
                b.get(local(i)),
                Some(Material(1000 + i as u16)),
                "voxel {i}"
            );
        }
    }

    #[test]
    fn mixed_air_and_materials_survive_each_width() {
        for distinct in [2, 3, 9, 100, 300] {
            let mut b = with_distinct_materials(distinct);
            // Punch air into every third Voxel and check the rest are untouched.
            for i in (0..distinct).step_by(3) {
                b.set(local(i), None);
            }
            for i in 0..distinct {
                let want = (i % 3 != 0).then_some(Material(1000 + i as u16));
                assert_eq!(b.get(local(i)), want, "{distinct} Materials, voxel {i}");
            }
            assert_eq!(b.get(local(distinct)), None);
        }
    }

    #[test]
    fn content_hash_of_air_matches_an_independent_fnv1a() {
        // FNV-1a 64 over 512 Voxels of [0, 0, 0] (air), computed outside this crate.
        assert_eq!(Brick::AIR.content_hash(), 0x6ab0_5ef9_aa8b_9b25);
    }

    #[test]
    fn content_hash_ignores_how_the_content_was_built() {
        // A mixed brick that collapsed after using a second Material equals the plain flag.
        let mut built = Brick::solid(ROCK);
        built.set([0, 0, 0], Some(Material(1)));
        built.set([0, 0, 0], Some(ROCK));
        assert_eq!(built.content_hash(), Brick::solid(ROCK).content_hash());
        let mut dug = Brick::solid(ROCK);
        dug.set([0, 0, 0], None);
        assert_ne!(dug.content_hash(), Brick::solid(ROCK).content_hash());
    }

    #[test]
    fn the_view_exposes_the_packed_representation() {
        assert!(matches!(Brick::AIR.view(), BrickView::Air));
        assert!(matches!(Brick::solid(ROCK).view(), BrickView::Solid(m) if m == ROCK));
        let mut b = Brick::AIR;
        b.set([1, 0, 0], Some(ROCK));
        b.set([2, 0, 0], Some(Material(9)));
        let BrickView::Mixed {
            occupancy,
            palette,
            bits,
            indices,
        } = b.view()
        else {
            panic!("expected a mixed brick");
        };
        assert_eq!(occupancy[0], 0b110);
        assert_eq!(palette, [ROCK, Material(9)]);
        assert_eq!(bits, 1);
        // Voxel 1 uses palette index 0 and voxel 2 uses index 1: rank 0 and rank 1, so bit 1
        // of byte 0.
        assert_eq!(indices[0], 0b10);
    }

    #[test]
    fn storage_grows_with_index_width() {
        let small = with_distinct_materials(2).storage_bytes();
        let large = with_distinct_materials(17).storage_bytes();
        assert!(large > small);
    }

    #[test]
    fn indices_cover_only_set_voxels_and_one_material_stores_none() {
        // One Material plus air has no index bytes.
        let mut partial = Brick::solid(ROCK);
        partial.set([3, 3, 3], None);
        let BrickView::Mixed {
            palette, indices, ..
        } = partial.view()
        else {
            panic!("expected a mixed brick");
        };
        assert_eq!(palette, [ROCK]);
        assert!(indices.is_empty());

        // Three set Voxels of two Materials: three one-bit indices in rank order.
        let mut b = Brick::AIR;
        b.set(local(2), Some(Material(9)));
        b.set(local(65), Some(ROCK));
        b.set(local(500), Some(Material(9)));
        let BrickView::Mixed {
            occupancy,
            palette,
            bits,
            indices,
        } = b.view()
        else {
            panic!("expected a mixed brick");
        };
        let count: u32 = occupancy.iter().map(|w| w.count_ones()).sum();
        assert_eq!(count, 3);
        assert_eq!(palette, [Material(9), ROCK]);
        assert_eq!(bits, 1);
        assert_eq!(indices.len(), 1);
        // rank 0 -> index 0, rank 1 -> index 1, rank 2 -> index 0.
        assert_eq!(indices[0], 0b010);

        // Clearing a lower Voxel moves the later slots down.
        b.set(local(2), None);
        assert_eq!(b.get(local(65)), Some(ROCK));
        assert_eq!(b.get(local(500)), Some(Material(9)));
        let BrickView::Mixed { indices, .. } = b.view() else {
            panic!("expected a mixed brick");
        };
        assert_eq!(indices[0] & 0b11, 0b01);

        // A third Material widens every slot to two bits and keeps every Voxel.
        b.set(local(1), Some(Material(5)));
        assert_eq!(b.index_bits(), 2);
        for (i, want) in [
            (1, Some(Material(5))),
            (2, None),
            (65, Some(ROCK)),
            (500, Some(Material(9))),
        ] {
            assert_eq!(b.get(local(i)), want, "voxel {i}");
        }
    }

    #[test]
    fn random_edits_keep_every_voxel_and_match_a_voxel_grid() {
        let mut brick = Brick::AIR;
        let mut grid = [None; BRICK_VOXELS];
        fn next(state: &mut u64) -> u64 {
            *state ^= *state << 13;
            *state ^= *state >> 7;
            *state ^= *state << 17;
            *state
        }
        fn mask(state: &mut u64) -> [u64; 8] {
            let mut m = [0u64; 8];
            for _ in 0..1 + (next(state) % 8) as usize {
                let i = (next(state) % BRICK_VOXELS as u64) as usize;
                m[i / 64] |= 1 << (i % 64);
            }
            m
        }
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for step in 0..400 {
            match next(&mut state) % 4 {
                0 => {
                    let i = (next(&mut state) % BRICK_VOXELS as u64) as usize;
                    let material = Some(Material(1 + (next(&mut state) % 7) as u16));
                    brick.set(local(i), material);
                    grid[i] = material;
                }
                1 => {
                    let i = (next(&mut state) % BRICK_VOXELS as u64) as usize;
                    brick.set(local(i), None);
                    grid[i] = None;
                }
                2 => {
                    let m = mask(&mut state);
                    let material = Material(1 + (next(&mut state) % 7) as u16);
                    brick.fill(&m, material);
                    for (i, cell) in grid.iter_mut().enumerate() {
                        if m[i / 64] >> (i % 64) & 1 != 0 {
                            *cell = Some(material);
                        }
                    }
                }
                _ => {
                    let m = mask(&mut state);
                    brick.clear(&m);
                    for (i, cell) in grid.iter_mut().enumerate() {
                        if m[i / 64] >> (i % 64) & 1 != 0 {
                            *cell = None;
                        }
                    }
                }
            }
            for (i, &want) in grid.iter().enumerate() {
                assert_eq!(brick.get(local(i)), want, "step {step}, voxel {i}");
            }
        }
    }

    /// Raw bytes of a mixed brick's cache encoding, for building malformed files in the tests.
    fn raw_mixed(occupancy: [u64; 8], palette: &[Material], bits: u8, indices: &[u8]) -> Vec<u8> {
        let mut out = vec![2u8];
        for word in occupancy {
            out.extend_from_slice(&word.to_le_bytes());
        }
        out.extend_from_slice(&(palette.len() as u32).to_le_bytes());
        for material in palette {
            out.extend_from_slice(&material.0.to_le_bytes());
        }
        out.push(bits);
        out.extend_from_slice(&(indices.len() as u32).to_le_bytes());
        out.extend_from_slice(indices);
        out
    }

    #[test]
    fn the_cache_encoding_round_trips_every_kind_of_brick_and_its_exact_storage() {
        let mut bricks = vec![Brick::AIR, Brick::solid(Material(u16::MAX)), patchy()];
        // A sparse brick with one Material (no index bytes), then palettes across every width.
        let mut sparse = Brick::AIR;
        sparse.set([4, 5, 6], Some(ROCK));
        bricks.push(sparse);
        for n in [2usize, 3, 5, 17, 257, 512] {
            let mut brick = Brick::AIR;
            for i in 0..n {
                brick.set(local(i), Some(Material(i as u16 + 1)));
            }
            bricks.push(brick);
        }
        let mut seen_bits = std::collections::BTreeSet::new();
        for brick in bricks {
            if let BrickView::Mixed { bits, .. } = brick.view() {
                seen_bits.insert(bits);
            }
            let mut encoded = Vec::new();
            brick.encode_cache(&mut encoded);
            let (decoded, used) =
                Brick::decode_cache(&encoded).expect("a written brick must decode");
            assert_eq!(used, encoded.len());
            assert_eq!(decoded, brick, "every Voxel");
            let mut again = Vec::new();
            decoded.encode_cache(&mut again);
            assert_eq!(again, encoded, "the exact stored representation");
        }
        assert_eq!(
            seen_bits.into_iter().collect::<Vec<_>>(),
            vec![1, 2, 4, 8, 16],
            "the test covered every palette index width"
        );
    }

    #[test]
    fn the_cache_decoding_rejects_bytes_that_cannot_be_a_brick() {
        assert!(Brick::decode_cache(&[]).is_none());
        assert!(Brick::decode_cache(&[3, 0]).is_none(), "an unknown tag");
        assert!(
            Brick::decode_cache(&[1, 7]).is_none(),
            "a short solid brick"
        );
        assert!(Brick::decode_cache(&[2]).is_none(), "a short mixed brick");
        assert_eq!(
            Brick::decode_cache(&[0, 99]),
            Some((Brick::AIR, 1)),
            "air takes one byte and leaves the rest to the caller"
        );

        let one = [1u64, 0, 0, 0, 0, 0, 0, 0];
        let rock = Material(7);
        assert!(
            Brick::decode_cache(&raw_mixed([0; 8], &[rock], 1, &[])).is_none(),
            "empty occupancy is not a mixed brick"
        );
        assert!(
            Brick::decode_cache(&raw_mixed(one, &[], 1, &[])).is_none(),
            "an empty palette"
        );
        assert!(
            Brick::decode_cache(&raw_mixed(one, &[rock], 2, &[])).is_none(),
            "index width does not match the palette"
        );
        assert!(
            Brick::decode_cache(&raw_mixed(one, &[rock, Material(9)], 1, &[])).is_none(),
            "one bit for one set Voxel is one byte, not none"
        );
        assert!(
            Brick::decode_cache(&raw_mixed(one, &[rock, Material(9)], 1, &[0, 0])).is_none(),
            "too many index bytes"
        );
        assert!(
            Brick::decode_cache(&raw_mixed(one, &[rock, Material(9), Material(11)], 2, &[3]))
                .is_none(),
            "an index outside the palette"
        );
        let valid = raw_mixed(one, &[rock, Material(9), Material(11)], 2, &[2]);
        let (brick, used) = Brick::decode_cache(&valid).expect("a valid hand-made brick");
        assert_eq!(used, valid.len());
        assert_eq!(brick.get([0, 0, 0]), Some(Material(11)));

        let mut huge_palette = vec![2u8];
        huge_palette.extend_from_slice(&[1u8; 64]);
        huge_palette.extend_from_slice(&65537u32.to_le_bytes());
        assert!(
            Brick::decode_cache(&huge_palette).is_none(),
            "a palette larger than every Material"
        );
    }
}

#[cfg(test)]
mod snapshot_tests {
    use super::*;

    fn mixed() -> Brick {
        let mut a = [0u64; 8];
        let mut b = [0u64; 8];
        a[0] = 0b1011;
        a[3] = 0xff00;
        b[0] = 0b0100;
        b[5] = 1 << 17;
        Brick::from_masks(&[(Material(7), a), (Material(12), b)])
    }

    #[test]
    fn a_brick_snapshot_round_trips_air_solid_and_mixed() {
        let mut one_mask = [0u64; 8];
        one_mask[0] = 0b1011;
        one_mask[4] = 1 << 60;
        let one_material = Brick::from_masks(&[(Material(7), one_mask)]);
        for brick in [Brick::AIR, Brick::solid(Material(7)), mixed(), one_material] {
            let bytes = brick.encode();
            let back = Brick::decode(&bytes).unwrap();
            assert_eq!(back, brick);
            assert_eq!(back.content_hash(), brick.content_hash());
            assert_eq!(back.encode(), bytes);
        }
    }

    #[test]
    fn a_malformed_brick_snapshot_is_refused() {
        assert!(Brick::decode(&[]).is_err());
        assert!(Brick::decode(&[9]).is_err());
        assert!(Brick::decode(&[1, 7]).is_err());
        let good = mixed().encode();
        assert!(Brick::decode(&good[..good.len() - 1]).is_err());
        let mut trailing = good.clone();
        trailing.push(0);
        assert!(Brick::decode(&trailing).is_err());
        let mut bad_bits = good.clone();
        bad_bits[1 + 64 + 2 + 4] = 3;
        assert!(Brick::decode(&bad_bits).is_err());
    }
}
