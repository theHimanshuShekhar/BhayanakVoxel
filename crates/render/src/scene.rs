//! The Planet's bricks packed for the GPU: a shallow sparse tree over bricks.
//!
//! Three levels, each found from the one above:
//!
//! 1. **Regions** are 8×8×8 bricks (64³ Voxels). They are found by hashing the region's integer
//!    coordinate into `table`, an open-addressed hash table, so only regions that hold a brick
//!    cost anything and the Planet's extent never matters.
//! 2. **Bricks** (8³ Voxels). A region is 17 words in `regions`: a 512-bit mask of which of its
//!    bricks exist (bit `x | y << 3 | z << 6`), then the offset of its first entry in
//!    `brick_refs`. A brick's entry is at that offset plus the number of lower mask bits set.
//!    A region that is one Material throughout has `SOLID_FLAG | Material` there instead, with
//!    no entries and an all-ones mask: the Planet's core is such regions.
//! 3. **Voxels.** An entry in `brick_refs` is either `SOLID_FLAG | Material` for a brick that
//!    is one Material throughout, which needs no more storage, or the offset in `bricks` of a
//!    mixed brick:
//!
//!    | words      | content                                                              |
//!    |------------|----------------------------------------------------------------------|
//!    | 0..16      | 512-bit occupancy mask, Voxel `x \| y << 3 \| z << 6` is bit `i % 32` of word `i / 32` |
//!    | 16         | the brick's **header**, see below                                     |
//!    | 17..       | palette: two 16-bit Materials per word, low half first               |
//!    | after that | one `bits`-wide palette index per **set** Voxel, in mask order (#380) |
//!
//! The palette indices cover only the Voxels set in the mask: a set Voxel's slot is its rank among
//! the set Voxels before it (the popcount of the mask bits before its bit), packed little-endian
//! from the lowest bit into whole words (the unused high bits of the last word are zero). A brick
//! with one palette entry (one Material plus air, or a one-Material brick carrying a water entry)
//! has no index words at all: every set Voxel is that Material.
//!
//! The header word has the base 2 logarithm of `bits` (bits per palette index: 1, 2, 4, 8 or 16; 1
//! for a one-entry palette, which stores no indices) in bits 0 to 2, the palette's length in bits 3
//! to 11 (at most [`MAX_PALETTE`]), the brick's **tight box** (#50, [`pack_box`]) in bits 12 to
//! 27, and how many levels too coarse it is drawn in bits 28 to 30 (#432, [`MAX_TOO_COARSE`]).
//! The tight box is the lowest and highest Voxel its mask sets: each axis is one of the 36
//! `lo <= hi` pairs (0..=7), numbered with the pairs of lower `lo` first and then by `hi`, and
//! the three numbers are packed as `x + 36 * y + 1296 * z` (16 bits for the 18 the box would take
//! unpacked). Both backends
//! enter a brick through that box and no more of it: the compute walk (`hit_brick`) and the
//! ray-query boxes (`hw.rs`). A brick is packed whenever an Edit changes it, so the box is as new
//! as the mask, and a brick's levels-too-coarse the selection gives when its region is packed
//! (zero for a brick that is not waiting for its children, and for a scene that is not rings).
//!
//! **The water entry** (#366, ADR 0014). A brick with river or lake water or a fall has one word more,
//! at the end of its record, and bit 31 of its header is set ([`WATER_FLAG`]): the entry's four bytes,
//! as [`WaterEntry::pack`] makes them. A brick of one Material that has an entry is packed as a mixed
//! brick (a full mask, a palette of one) so that it has a record to hold it: only bricks that have
//! an entry, and some face of which the selection draws, cost that, which is the rare all-water brick
//! with air above. The tight box and the palette are where they were, since both are read through
//! masks that leave bit 31 alone. Both backends find the entry through the hit's brick entry
//! (`water_entry` in `trace.wgsl`). A brick that is one Material throughout is
//! `SOLID_FLAG | too_coarse << 16 | Material`, and a region that is one Material has the same word
//! in its record; a hit reads the count from whichever word its brick's entry is (`Hit`).
//!
//! `table` holds 4 words per slot: the region's coordinate (3 × i32 as u32), then its index in
//! `regions` plus one, or 0 for an empty slot.
//!
//! Voxel and region coordinates are absolute `i32` Planet-frame integers on both sides, so
//! nothing in the structure loses precision far from the origin. The box of a level bounds its
//! regions, so a ray from far away can jump straight to them.
//!
//! **Level of detail.** A scene is one or more *levels*, and level `n` is mip `n` of the brick
//! store (ADR 0002): bricks, and so Voxels, `2^n` times the size of level 0's. Every level has
//! its own part of `table`, and its regions are in the one `regions`; the bricks of all levels
//! share `brick_refs` and `bricks`, so that the GPU needs no more buffers for more levels. A
//! region of level `n` is 8×8×8 bricks of that level, and so `64 << n` Voxels across. The
//! coordinates in `table`, `regions` and in the walk are those of the level's own Voxels, bricks
//! and regions; only the boxes ([`Level`]) are in level 0 Voxels, so that all levels share one
//! frame.
//!
//! [`Scene::new`] makes the one level of an ordinary scene, which holds all of its bricks.
//! [`Scene::rings`] makes a level for each mip, each listing the bricks that the LOD bands (see
//! [`crate::lod`]) select for it; they are described at that function.

use std::collections::{BTreeMap, BTreeSet};

use brick_store::{Brick, BrickCoord, BrickStore, BrickView, Material, WaterEntry};

mod rings;
pub mod select;

pub use rings::{
    COPY_GAP, JUMP, Lengths, Part, PatchCopy, Rebuild, RingPatch, RingsFull, Room, UploadCost,
};

/// Bricks along each edge of a region.
pub const REGION_BRICKS: i32 = 8;
/// Voxels along each edge of a region.
pub const REGION_VOXELS: i32 = 64;
/// Words per region record: 16 mask words and the offset of its first brick entry.
pub const REGION_WORDS: usize = 17;
/// Where the offset of the first brick entry is in a region record, after the 16 words of the mask
/// (so also how many words the mask has).
pub const REGION_FIRST_REF: usize = REGION_WORDS - 1;
/// Where a mixed brick's header word is, in words from its start: after the 16 words of the mask.
pub const BRICK_HEADER_WORD: usize = 16;
/// Where a mixed brick's palette starts, in words from its start.
pub const BRICK_PALETTE_WORD: usize = 17;
/// The longest palette a mixed brick's header can say (9 bits). A brick's palette only grows (an
/// entry is not taken out when its Voxels are overwritten), so what bounds it is the number of
/// distinct Materials, which is the Material table's: about 65 now, and the server turns down an
/// id the table does not define. [`encode_mixed`] asserts it, and the test
/// `the_material_table_fits_a_bricks_palette` fails long before a table could break it.
pub const MAX_PALETTE: usize = 511;
/// The most levels too coarse a drawn brick's record says (3 bits): the veil is full from 5 (#432).
pub const MAX_TOO_COARSE: u32 = 7;
/// Set in a brick entry for a brick that is one Material throughout.
pub const SOLID_FLAG: u32 = 0x8000_0000;
/// Set in a mixed brick's header when the last word of its record is a water entry.
pub const WATER_FLAG: u32 = 0x8000_0000;
/// Most levels a scene can have. Level `n` has regions `64 << n` Voxels across, which must stay
/// within `i32` Voxel coordinates: that is about 22 levels, so 20 leaves room.
/// `MAX_LEVELS` in `trace.wgsl` is the same number.
pub const MAX_LEVELS: usize = 20;

/// A ball of one Material at the Planet's centre, standing in for the bricks inside it so that
/// they need not be stored. A brick the store holds wins over the ball.
///
/// A brick is in the ball when every Voxel of it is within `radius` (see
/// [`BrickCoord::within_ball`]).
#[derive(Clone, Copy, Debug)]
pub struct Core {
    pub radius: i32,
    pub material: Material,
}

/// The box of regions that a scene holds of one mip level, whose index in [`Scene::levels`] is
/// the level. The box is in level 0 Voxels, so that every level is in one frame; a region of
/// level `n` is `REGION_VOXELS << n` of them across.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Level {
    /// Level 0 Voxel coordinate of the box's minimum corner: a multiple of the level's region
    /// size.
    pub origin: [i32; 3],
    /// Extent of the box in regions of this level. The walk goes by the occupied box, which is
    /// inside it.
    pub dims: [u32; 3],
    /// The smallest box of regions of this level, from the first to the one after the last, that
    /// has every region the level lists: the walk goes no further than it, so a ray that is
    /// clear of it, or a level with nothing, costs no steps. The two are equal for a level that
    /// lists nothing.
    pub occupied_first: [i32; 3],
    pub occupied_end: [i32; 3],
    /// First slot of the level's part of [`Scene::table`], and its slot count minus one. Slots
    /// are a power of two.
    pub table_base: u32,
    pub table_mask: u32,
    /// The regions of the level that no brick of it can be in, because they are inside the ball
    /// about the camera that the level's band starts outside of: from the first up to, and not
    /// including, the end, in regions of this level. The walk skips them. None if the end is not
    /// past the first, and for a scene that is not rings.
    pub hole_first: [i32; 3],
    pub hole_end: [i32; 3],
}

impl Level {
    /// Coordinate, in regions of mip `level`, of the box's first region.
    pub fn first_region(&self, level: usize) -> [i32; 3] {
        self.origin.map(|o| o >> (6 + level))
    }
}

/// A ball that has the whole Planet in it: nothing is outside it. The walk goes no further than
/// where a ray is in the ball, which is exact for any Planet that is inside it.
///
/// The ball bounds the Voxels of level 0. A Voxel of a coarser level is drawn as a whole cube,
/// and is solid when half of its children are, so it can stick out of the ball by its diagonal;
/// [`Scene::clip_radius`] allows for that. An Edit that adds matter beyond the ball (building)
/// grows `radius` to hold it, which [`Scene::update`] does; digging only takes matter away, so it
/// never does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bound {
    /// The ball's centre, in Voxels.
    pub centre: [i32; 3],
    /// Its radius in Voxels: at least 1, and below 2^24 so that the GPU has it exactly. The
    /// Planet's mean radius plus the highest it goes (`planet_gen::MAX_RADIUS` for the test
    /// Planet, `planet_gen::planet::MAX_RADIUS` for the full-size one), worked out from the
    /// world, and not from the box of regions that it fills.
    pub radius: i32,
}

/// Largest radius a [`Bound`] can have: below 2^24, so that the GPU has it exactly.
const MAX_BOUND_RADIUS: i32 = (1 << 24) - 1;

/// Voxels added to the radius that rays are clipped to, which are more than the clip's rounding
/// can come to: a ray at the edge of the ball is a hair to either side of it in f32, never a
/// Voxel.
pub const BOUND_SLACK: f32 = 8.0;

/// How far from the centre of `ball` the far corner of the farthest solid Voxel of the brick at
/// `coord` is, rounded up, if that is beyond the ball's radius, and else 0.
fn farthest_matter(store: &BrickStore, coord: BrickCoord, ball: Bound) -> i32 {
    let Some(brick) = store.brick(coord).filter(|b| !b.is_air()) else {
        return 0;
    };
    let centre = ball.centre.map(i64::from);
    let origin = coord.origin().0.map(i64::from);
    // The far corner of a Voxel, along an axis: the farther of its two faces.
    let far = |voxel: [i64; 3]| -> i64 {
        (0..3)
            .map(|a| {
                let d = (voxel[a] - centre[a])
                    .abs()
                    .max((voxel[a] + 1 - centre[a]).abs());
                d * d
            })
            .sum()
    };
    let radius2 = i64::from(ball.radius) * i64::from(ball.radius);
    // Most bricks are well inside: look at the Voxels only if a corner of the brick is not.
    let corners = (0..8).map(|c| far(std::array::from_fn(|a| origin[a] + 7 * (c >> a & 1))));
    if corners.max().is_some_and(|f| f <= radius2) {
        return 0;
    }
    let mut farthest = 0;
    for i in 0..brick_store::BRICK_VOXELS {
        let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
        if brick.get(local).is_some() {
            let voxel: [i64; 3] = std::array::from_fn(|a| origin[a] + i64::from(local[a]));
            farthest = farthest.max(far(voxel));
        }
    }
    if farthest <= radius2 {
        return 0;
    }
    let root = farthest.isqrt();
    (root + i64::from(root * root < farthest)).min(i64::from(i32::MAX)) as i32
}

/// Packed bricks and the index over them. Built by [`Scene::new`] or [`Scene::rings`], uploaded
/// as-is.
#[derive(Debug, Default)]
pub struct Scene {
    /// The boxes of regions held, finest level first. Empty when there are no bricks.
    pub levels: Vec<Level>,
    pub table: Vec<u32>,
    pub regions: Vec<u32>,
    pub brick_refs: Vec<u32>,
    pub bricks: Vec<u32>,
    /// Where nothing is beyond, if that is known. Rebuilding a scene keeps it.
    pub bound: Option<Bound>,
    /// What [`Scene::update`] resolves bricks the store does not hold against. Rings ask the
    /// store instead, which has its own source (see [`brick_store::BrickSource`]).
    core: Option<Core>,
    /// Words of `brick_refs` and `bricks` that updates have replaced and nothing refers to.
    garbage: usize,
    /// What a scene of rings keeps besides the buffers; set if this is one.
    rings: Option<rings::Rings>,
    /// For a copy of a scene of rings ([`Scene::mirror`]): the coarsest level it draws a brick of.
    shown_coarsest: Option<usize>,
    /// Likewise, why the scene it is a copy of was last packed again.
    shown_rebuilt: Option<Rebuild>,
    /// For a copy of a scene of rings: how many words of `brick_refs` and `bricks` can hold
    /// anything (what the pools had in use, and what pastes have written since); the words after
    /// are zero ([`Scene::filled_words`]).
    shown_filled: Option<(usize, usize)>,
    /// Bricks drawn that changed (came or went) in the selections that packed the scene so far,
    /// which a scene made again keeps (see [`Scene::bricks_changed`]).
    changed: u64,
    /// The word interval at which the bricks' records are laid out not to straddle a page (#438):
    /// a power of two. None is [`DEFAULT_BRICKS_PAGE_WORDS`], 128 MiB in bytes, which every real
    /// device's page layout at or above the floor is a multiple of. A test's tiny page sets it
    /// through [`Scene::new_with_page_words`] or [`Scene::rings_with_page_words`].
    bricks_page_words: Option<usize>,
}

/// Bytes a [`Scene`] holds on the host: its packed buffers, and the selection if this is the
/// scene of rings that owns one (not a mirror copy).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SceneMemory {
    pub buffers: u64,
    pub selection: u64,
}

impl SceneMemory {
    pub fn total(&self) -> u64 {
        self.buffers + self.selection
    }
}

/// The word layout the scene's bricks are packed for by default: 128 MiB in bytes, the floor of
/// the brick page sizes ([`crate::paging::MIN_PAGE_BYTES`]), so every page layout a real device
/// has is a whole number of these and no brick record crosses a page boundary.
pub const DEFAULT_BRICKS_PAGE_WORDS: usize = crate::paging::DEFAULT_PAGE_WORDS;

/// Room to leave in a buffer of `len` words for it to grow by: a sixteenth, and some. The GPU
/// buffers are made this much bigger than the scene, and [`Scene::update`] packs the scene again
/// once its garbage passes this much.
pub(crate) fn spare_words(len: usize) -> usize {
    len / 16 + 4096
}

/// What [`Scene::update`] changed, for copying to a GPU copy of the scene.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SceneUpdate {
    /// `brick_refs` and `bricks` only grew: everything from these offsets (in words) to the end
    /// is new. The records in `regions` listed (by index, ascending) were rewritten in place.
    /// The header (`levels`) and the table are as before.
    Patched {
        regions: Vec<usize>,
        brick_refs_from: usize,
        bricks_from: usize,
    },
    /// A scene of rings was moved or edited. The patch lists what changed, wherever in the
    /// buffers it is.
    Rings(RingPatch),
    /// The scene was built again from scratch, so all of it is new.
    Rebuilt,
}

/// Mixes a region coordinate into a table slot. The WGSL `hash_region` is the same function.
pub fn hash_region(key: [i32; 3]) -> u32 {
    let [x, y, z] = key.map(|k| k as u32);
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ z.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^ (h >> 12)
}

/// What one region holds while the scene is being built.
#[derive(Default)]
struct Region<'a> {
    /// Set when the whole region is one Material and `bricks` is empty.
    uniform: Option<Material>,
    /// (mask bit, brick); a `None` brick is the core's.
    bricks: Vec<(usize, Option<&'a Brick>)>,
    /// Mask bits of bricks the store holds as air, which the core must not fill.
    air: Vec<usize>,
}

fn region_of(brick: BrickCoord) -> [i32; 3] {
    brick.0.map(|c| c.div_euclid(REGION_BRICKS))
}

/// A brick's bit in its region's mask.
fn bit_of(brick: BrickCoord) -> usize {
    let [x, y, z] = brick.0.map(|c| c.rem_euclid(REGION_BRICKS) as usize);
    x | y << 3 | z << 6
}

/// A tight box as the header keeps it (bits 12 to 27), in base 36: one number per axis for the
/// pair `lo <= hi` among the 36 pairs (lower `lo` first), `x + 36 * y + 1296 * z`.
pub fn pack_box((lo, hi): ([u8; 3], [u8; 3])) -> u32 {
    let axis = |a: usize| -> u32 {
        let (lo, hi) = (u32::from(lo[a]), u32::from(hi[a]));
        debug_assert!(lo <= hi && hi < 8, "the box of a brick's Voxels");
        // The pairs before `lo` start at `lo * (17 - lo) / 2` (0, 8, 15, 21, 26, 30, 33, 35).
        lo * (17 - lo) / 2 + (hi - lo)
    };
    axis(0) + 36 * axis(1) + 1296 * axis(2)
}

/// The lower end of a base-36 box axis `pair` (0..36).
fn box_pair_lo(pair: u32) -> u32 {
    match pair {
        0..=7 => 0,
        8..=14 => 1,
        15..=20 => 2,
        21..=25 => 3,
        26..=29 => 4,
        30..=32 => 5,
        33..=34 => 6,
        _ => 7,
    }
}

/// A mixed brick's header word: `bits` bits per index (1, 2, 4, 8 or 16), `palette_len` Materials,
/// the tight box and `too_coarse` levels too coarse (#432).
pub fn pack_header(
    bits: u32,
    palette_len: usize,
    tight: ([u8; 3], [u8; 3]),
    too_coarse: u32,
) -> u32 {
    debug_assert!(matches!(bits, 1 | 2 | 4 | 8 | 16), "{bits} bits an index");
    debug_assert!(palette_len <= MAX_PALETTE, "{palette_len} palette entries");
    debug_assert!(
        too_coarse <= MAX_TOO_COARSE,
        "{too_coarse} levels too coarse"
    );
    bits.trailing_zeros()
        | (palette_len as u32) << 3
        | pack_box(tight) << 12
        | (too_coarse & MAX_TOO_COARSE) << 28
}

/// Whether header word `header` says that the brick's record ends with a water entry.
pub fn header_has_water(header: u32) -> bool {
    header & WATER_FLAG != 0
}

/// Bits per palette index that header word `header` says.
pub fn header_bits(header: u32) -> u32 {
    1 << (header & 7)
}

/// The length of the palette that header word `header` says.
pub fn header_palette_len(header: u32) -> usize {
    (header >> 3 & 0x1ff) as usize
}

/// How many levels too coarse the brick with header word `header` is drawn (#432): 0 when it is
/// not a soft miss, at most [`MAX_TOO_COARSE`].
pub fn header_too_coarse(header: u32) -> u32 {
    header >> 28 & MAX_TOO_COARSE
}

/// The tight box (lowest and highest Voxel, as local coordinates) that header word `header` says.
pub fn header_box(header: u32) -> ([u8; 3], [u8; 3]) {
    let mut field = header >> 12 & 0xffff;
    let mut take = || {
        let pair = field % 36;
        field /= 36;
        let lo = box_pair_lo(pair);
        (lo as u8, (lo + pair - lo * (17 - lo) / 2) as u8)
    };
    let (x, y, z) = (take(), take(), take());
    ([x.0, y.0, z.0], [x.1, y.1, z.1])
}

/// The smallest and largest Voxel (as local coordinates 0..=7) that a brick's 512-bit occupancy
/// mask has set, as `[x, y, z]` corners, or `None` for an empty mask. `mask` is the 16 words of a
/// mixed brick (Voxel `x | y << 3 | z << 6` is bit `i % 32` of word `i / 32`).
pub fn tight_box(mask: &[u32]) -> Option<([u8; 3], [u8; 3])> {
    // One bit a coordinate: which x, y and z have a set Voxel. Word `w` is z = `w >> 1` and the
    // rows y = `(w & 1) * 4 + 0..4` (a byte each), whose bits are the x of the Voxels.
    let (mut xs, mut ys, mut zs) = (0u32, 0u32, 0u32);
    for (w, &bits) in mask.iter().take(16).enumerate() {
        if bits == 0 {
            continue;
        }
        zs |= 1 << (w >> 1);
        xs |= (bits | bits >> 8 | bits >> 16 | bits >> 24) & 0xff;
        for y in 0..4 {
            if (bits >> (y * 8)) & 0xff != 0 {
                ys |= 1 << ((w & 1) * 4 + y);
            }
        }
    }
    (xs != 0).then(|| {
        let lo = [xs, ys, zs].map(|m| m.trailing_zeros() as u8);
        let hi = [xs, ys, zs].map(|m| (31 - m.leading_zeros()) as u8);
        (lo, hi)
    })
}

/// Appends the words of a mixed brick to `out`, laid out as in the table in the module docs, with
/// the word of a water entry at the end if it has one and `too_coarse` levels too coarse (#432).
#[allow(clippy::too_many_arguments)]
fn encode_mixed(
    out: &mut Vec<u32>,
    occupancy: &[u64; 8],
    palette: &[Material],
    bits: u32,
    indices: &[u8],
    water: Option<WaterEntry>,
    too_coarse: u32,
) {
    let mask: [u32; 16] = std::array::from_fn(|i| (occupancy[i / 2] >> (32 * (i % 2))) as u32);
    out.extend(mask);
    assert!(
        palette.len() <= MAX_PALETTE,
        "a palette of {} Materials",
        palette.len()
    );
    let tight = tight_box(&mask).unwrap_or(([0; 3], [7; 3]));
    out.push(
        pack_header(bits, palette.len(), tight, too_coarse)
            | if water.is_some() { WATER_FLAG } else { 0 },
    );
    for pair in palette.chunks(2) {
        let low = u32::from(pair[0].0);
        let high = pair.get(1).map_or(0, |m| u32::from(m.0));
        out.push(low | high << 16);
    }
    // A one-entry palette has no indices: every set Voxel is its Material. Otherwise the indices
    // cover the set Voxels only, in mask order (rank by popcount), and the CPU packs them into
    // bytes from the lowest bit. Little-endian words keep that order; the last is zero-padded.
    if palette.len() > 1 {
        let count: usize = mask.iter().map(|w| w.count_ones() as usize).sum();
        let bytes = (count * bits as usize).div_ceil(8);
        debug_assert_eq!(indices.len(), bytes, "sparse index bytes");
        for chunk in indices[..bytes].chunks(4) {
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            out.push(u32::from_le_bytes(word));
        }
    }
    out.extend(water.map(|entry| entry.pack()));
}

/// Appends the record of a brick that is `material` throughout and has a water entry: a mixed
/// brick with every Voxel set and a palette of one (no index words).
fn encode_solid_with_water(
    out: &mut Vec<u32>,
    material: Material,
    entry: WaterEntry,
    too_coarse: u32,
) {
    encode_mixed(
        out,
        &[u64::MAX; 8],
        &[material],
        1,
        &[],
        Some(entry),
        too_coarse,
    );
}

/// The words that `brick` takes in `bricks` when it has the water entry `water` and is drawn
/// `too_coarse` levels too coarse (#432): none for a solid brick with none (it is its
/// `brick_refs` entry), and else a mixed brick's.
fn encode_view(
    out: &mut Vec<u32>,
    view: BrickView<'_>,
    water: Option<WaterEntry>,
    too_coarse: u32,
) -> Option<u32> {
    match (view, water) {
        (BrickView::Air, _) => unreachable!("air bricks are skipped"),
        (BrickView::Solid(material), None) => {
            Some(SOLID_FLAG | (too_coarse & MAX_TOO_COARSE) << 16 | u32::from(material.0))
        }
        (BrickView::Solid(material), Some(entry)) => {
            encode_solid_with_water(out, material, entry, too_coarse);
            None
        }
        (
            BrickView::Mixed {
                occupancy,
                palette,
                bits,
                indices,
            },
            water,
        ) => {
            encode_mixed(out, occupancy, palette, bits, indices, water, too_coarse);
            None
        }
    }
}

/// Words of the mixed brick record at `at` in `bricks` (see [`Scene::mixed_words`]).
fn mixed_words_in(bricks: &[u32], at: usize) -> usize {
    let header = bricks[at + BRICK_HEADER_WORD];
    let (bits, palette_len) = (header_bits(header) as usize, header_palette_len(header));
    // Occupancy and header, the palette, then one index per set Voxel of `bits` bits (none for a
    // one-entry palette), and the water entry.
    let index_words = if palette_len == 1 {
        0
    } else {
        let count: usize = bricks[at..at + 16]
            .iter()
            .map(|w| w.count_ones() as usize)
            .sum();
        (count * bits).div_ceil(32)
    };
    BRICK_PALETTE_WORD
        + palette_len.div_ceil(2)
        + index_words
        + usize::from(header_has_water(header))
}

/// Fills in the bricks of `core` that the store does not hold.
fn add_core<'a>(by_region: &mut BTreeMap<[i32; 3], Region<'a>>, core: Core) {
    // Regions that can touch the ball: its bounding cube, in regions, rounded out.
    let reach = core.radius.div_euclid(REGION_VOXELS) + 1;
    for x in -reach..=reach {
        for y in -reach..=reach {
            for z in -reach..=reach {
                let key = [x, y, z];
                let first = BrickCoord(key.map(|k| k * REGION_BRICKS));
                // The ball is convex, so a region is inside it when its eight corner bricks are.
                let corner = |i: usize| {
                    BrickCoord(std::array::from_fn(|a| {
                        first.0[a] + (i >> a & 1) as i32 * (REGION_BRICKS - 1)
                    }))
                };
                let inside = (0..8).all(|i| corner(i).within_ball(core.radius));
                // A region the ball does not touch has all eight corners beyond it by at least a
                // region's diagonal; skip those without testing every brick.
                if !inside
                    && !(0..8).any(|i| corner(i).within_ball(core.radius + 2 * REGION_VOXELS))
                {
                    continue;
                }
                let region = by_region.entry(key).or_default();
                if inside && region.bricks.is_empty() && region.air.is_empty() {
                    region.uniform = Some(core.material);
                    continue;
                }
                let held: Vec<usize> = region
                    .bricks
                    .iter()
                    .map(|&(bit, _)| bit)
                    .chain(region.air.iter().copied())
                    .collect();
                for bit in (0..512).filter(|bit| !held.contains(bit)) {
                    let brick = BrickCoord([
                        first.0[0] + (bit & 7) as i32,
                        first.0[1] + (bit >> 3 & 7) as i32,
                        first.0[2] + (bit >> 6) as i32,
                    ]);
                    if brick.within_ball(core.radius) {
                        region.bricks.push((bit, None));
                    }
                }
            }
        }
    }
}

impl Scene {
    /// Packs every brick in `store` and, if given, the `core`. The same input always gives the
    /// same buffers.
    pub fn new(store: &BrickStore, core: Option<Core>) -> Scene {
        Self::new_with_page_words(store, core, DEFAULT_BRICKS_PAGE_WORDS)
    }

    /// [`Scene::new`] with the bricks laid out not to straddle pages of `page_words` words (a power
    /// of two, for tests of paging and for a caller whose device's page is smaller than the
    /// default layout).
    pub fn new_with_page_words(store: &BrickStore, core: Option<Core>, page_words: usize) -> Scene {
        assert!(page_words.is_power_of_two() && page_words >= 1024);
        let mut scene = Self::pack_flat(store, core);
        scene.bricks_page_words = Some(page_words);
        // Repack the bricks of the flat scene so that no record crosses a page boundary of the
        // requested size. A scene that was built at the default layout and fits in one page is
        // already in order, and the loop is skipped.
        if page_words != DEFAULT_BRICKS_PAGE_WORDS {
            scene.repack_flat_bricks(page_words);
        }
        scene
    }

    /// The word interval the bricks' records do not cross: a power of two.
    pub fn bricks_page_words(&self) -> usize {
        self.bricks_page_words.unwrap_or(DEFAULT_BRICKS_PAGE_WORDS)
    }

    /// The flat scene packed without page padding, at the default layout.
    fn pack_flat(store: &BrickStore, core: Option<Core>) -> Scene {
        // Group bricks by region. BTreeMap and sorted coordinates keep the output deterministic.
        // A brick is `None` where the core stands in for it.
        let mut by_region: BTreeMap<[i32; 3], Region<'_>> = BTreeMap::new();
        for coord in store.sorted_coords() {
            let brick = store.brick(coord).expect("sorted_coords lists held bricks");
            let region = by_region.entry(region_of(coord)).or_default();
            if brick.is_air() {
                region.air.push(bit_of(coord));
            } else {
                region.bricks.push((bit_of(coord), Some(brick)));
            }
        }
        if let Some(core) = core {
            add_core(&mut by_region, core);
        }
        // Regions that ended up with nothing in them, such as one of only stored air.
        by_region.retain(|_, region| region.uniform.is_some() || !region.bricks.is_empty());
        let Some(first) = by_region.keys().next() else {
            return Scene {
                core,
                bricks_page_words: Some(DEFAULT_BRICKS_PAGE_WORDS),
                ..Scene::default()
            };
        };
        let (mut min, mut max) = (*first, *first);
        for region in by_region.keys() {
            for axis in 0..3 {
                min[axis] = min[axis].min(region[axis]);
                max[axis] = max[axis].max(region[axis]);
            }
        }

        let slots = (by_region.len() * 2).next_power_of_two().max(2);
        let mut scene = Scene {
            levels: vec![Level {
                origin: min.map(|m| m * REGION_VOXELS),
                dims: [0, 1, 2].map(|axis| (max[axis] - min[axis] + 1) as u32),
                occupied_first: min,
                occupied_end: max.map(|m| m + 1),
                table_base: 0,
                table_mask: slots as u32 - 1,
                ..Level::default()
            }],
            table: vec![0; slots * 4],
            core,
            bricks_page_words: Some(DEFAULT_BRICKS_PAGE_WORDS),
            ..Scene::default()
        };
        for (index, (key, region)) in by_region.into_iter().enumerate() {
            if let Some(material) = region.uniform {
                scene.regions.extend([u32::MAX; 16]);
                scene.regions.push(SOLID_FLAG | u32::from(material.0));
            } else {
                let mut bricks = region.bricks;
                bricks.sort_by_key(|&(bit, _)| bit);
                let mut mask = [0u32; 16];
                let first_ref = scene.brick_refs.len() as u32;
                for (bit, brick) in bricks {
                    mask[bit / 32] |= 1 << (bit % 32);
                    let water = brick.and_then(|_| {
                        store.water_at(
                            0,
                            BrickCoord(std::array::from_fn(|a| {
                                key[a] * REGION_BRICKS + (bit >> (3 * a) & 7) as i32
                            })),
                        )
                    });
                    let view = brick.map_or_else(
                        || {
                            BrickView::Solid(
                                core.expect("only the core adds absent bricks").material,
                            )
                        },
                        Brick::view,
                    );
                    let entry = scene.pack_brick(view, water);
                    scene.brick_refs.push(entry);
                }
                scene.regions.extend(mask);
                scene.regions.push(first_ref);
            }
            scene.insert_region(0, key, index as u32);
        }
        scene
    }

    /// Appends `view`'s data, with the word of its water entry if it has one, and returns its
    /// entry for `brick_refs`. A flat scene draws no brick too coarse: `too_coarse` is 0. A mixed
    /// record that would cross a page boundary is moved to the next page, leaving zeros in the
    /// rest of the old page.
    fn pack_brick(&mut self, view: BrickView<'_>, water: Option<WaterEntry>) -> u32 {
        let start = self.bricks.len();
        if let Some(entry) = encode_view(&mut self.bricks, view, water, 0) {
            return entry;
        }
        let len = self.bricks.len() - start;
        let page = self.bricks_page_words();
        let end = start + len;
        if len > 0 && start / page != (end - 1) / page {
            let record = self.bricks.split_off(start);
            let next = (start / page + 1) * page;
            self.bricks.resize(next, 0);
            let offset = self.bricks.len() as u32;
            self.bricks.extend_from_slice(&record);
            return offset;
        }
        start as u32
    }

    /// Re-lays the bricks of a flat scene at `page_words`, updating every live `brick_refs` entry.
    /// Used by [`Scene::new_with_page_words`] after packing; the scene has no free ranges or rings.
    fn repack_flat_bricks(&mut self, page_words: usize) {
        let old = std::mem::take(&mut self.bricks);
        let live = self.live_refs();
        let mut map: BTreeMap<usize, u32> = BTreeMap::new();
        let mut out: Vec<u32> = Vec::with_capacity(old.len());
        for index in live {
            let entry = self.brick_refs[index];
            if entry & SOLID_FLAG != 0 {
                continue;
            }
            let old_offset = entry as usize;
            if let Some(&new_offset) = map.get(&old_offset) {
                self.brick_refs[index] = new_offset;
                continue;
            }
            let len = mixed_words_in(&old, old_offset);
            let start = out.len();
            let end = start + len;
            if len > 0 && start / page_words != (end - 1) / page_words {
                let next = (start / page_words + 1) * page_words;
                out.resize(next, 0);
            }
            let new_offset = out.len() as u32;
            out.extend_from_slice(&old[old_offset..old_offset + len]);
            map.insert(old_offset, new_offset);
            self.brick_refs[index] = new_offset;
        }
        self.bricks = out;
        self.bricks_page_words = Some(page_words);
        self.garbage = 0;
    }

    /// The `brick_refs` indices the region masks refer to, ascending.
    fn live_refs(&self) -> Vec<usize> {
        let mut live = BTreeSet::new();
        for index in 0..self.regions.len() / REGION_WORDS {
            let base = index * REGION_WORDS;
            let first_ref = self.regions[base + REGION_FIRST_REF];
            if first_ref & SOLID_FLAG != 0 {
                continue;
            }
            let count: usize = self.regions[base..base + 16]
                .iter()
                .map(|w| w.count_ones() as usize)
                .sum();
            for rank in 0..count {
                live.insert(first_ref as usize + rank);
            }
        }
        live.into_iter().collect()
    }

    /// Lists the region at `key` of mip `level`, whose record in `regions` is `index`. Returns
    /// the slot of `table` that it took.
    fn insert_region(&mut self, level: usize, key: [i32; 3], index: u32) -> usize {
        let Level {
            table_base,
            table_mask: mask,
            ..
        } = self.levels[level];
        let mut slot = hash_region(key) & mask;
        while self.table[(table_base + slot) as usize * 4 + 3] != 0 {
            slot = (slot + 1) & mask;
        }
        let at = (table_base + slot) as usize * 4;
        self.table[at..at + 3].copy_from_slice(&key.map(|r| r as u32));
        self.table[at + 3] = index + 1;
        (table_base + slot) as usize
    }

    /// Unlists the region at `key` of mip `level` and returns its record's index in `regions`.
    /// The slots of `table` that changed are added to `touched`.
    ///
    /// A search for a region ends at an empty slot, and regions that collided with the one
    /// removed may sit after its slot, so those are moved back to close the gap.
    fn remove_region(
        &mut self,
        level: usize,
        key: [i32; 3],
        touched: &mut BTreeSet<usize>,
    ) -> Option<usize> {
        let Level {
            table_base,
            table_mask: mask,
            ..
        } = *self.levels.get(level)?;
        let at = |slot: u32| (table_base + slot) as usize * 4;
        let mut hole = hash_region(key) & mask;
        loop {
            if self.table[at(hole) + 3] == 0 {
                return None;
            }
            if self.table[at(hole)..at(hole) + 3] == key.map(|k| k as u32) {
                break;
            }
            hole = (hole + 1) & mask;
        }
        let index = self.table[at(hole) + 3] as usize - 1;
        let mut next = hole;
        loop {
            next = (next + 1) & mask;
            let entry: [u32; 4] = self.table[at(next)..at(next) + 4].try_into().unwrap();
            if entry[3] == 0 {
                break;
            }
            let home = hash_region([entry[0], entry[1], entry[2]].map(|k| k as i32)) & mask;
            // It stays if its home slot is after the hole and no later than itself, going round
            // the end of the table if need be: moving it to the hole would put it before home.
            let stays = if hole <= next {
                hole < home && home <= next
            } else {
                hole < home || home <= next
            };
            if !stays {
                self.table[at(hole)..at(hole) + 4].copy_from_slice(&entry);
                touched.insert((table_base + hole) as usize);
                hole = next;
            }
        }
        self.table[at(hole)..at(hole) + 4].fill(0);
        touched.insert((table_base + hole) as usize);
        Some(index)
    }

    /// Brings the scene up to date with `store` after the bricks `changed` (in any order, and
    /// possibly including ones that did not change) were edited, without packing all of it again.
    ///
    /// Each region holding a changed brick gets a new record in place. Its changed bricks are
    /// packed again at the end of `brick_refs` and `bricks`, and its other bricks are referred
    /// to where they already were. What was replaced stays behind as garbage, so that the
    /// buffers only ever grow, until there is more of it than [`spare_words`] of what is live.
    /// Then the scene is packed from scratch, which drops the garbage but takes about 1.6 s for
    /// the test Planet. The same happens if a changed brick is in a region that the scene lacks.
    /// Both are reported as [`SceneUpdate::Rebuilt`]. A region that Edits empty keeps a record
    /// with no bricks in it.
    ///
    /// `changed` are bricks of level 0. A scene of rings also takes in the coarser bricks over
    /// them, and can run out of room to do it even when packed again from scratch: that is
    /// [`RingsFull`], and then the scene is not to be used again. No other scene fails.
    pub fn update(
        &mut self,
        store: &BrickStore,
        changed: &[BrickCoord],
    ) -> Result<SceneUpdate, RingsFull> {
        self.grow_bound(store, changed);
        if self.rings.is_some() {
            return self.update_rings(store, changed);
        }
        Ok(self.update_flat(store, changed))
    }

    /// Grows the ball that rays are clipped to, and the one a scene made again starts from, to
    /// hold the matter in the `changed` bricks, which an Edit that places may have put beyond it.
    /// It only grows: matter dug out again leaves the ball as it was.
    fn grow_bound(&mut self, store: &BrickStore, changed: &[BrickCoord]) {
        let Some(ball) = self.rings_ball().or(self.bound) else {
            return;
        };
        let radius = changed
            .iter()
            .map(|&coord| farthest_matter(store, coord, ball))
            .fold(ball.radius, i32::max)
            .min(MAX_BOUND_RADIUS);
        if radius > ball.radius {
            let grown = Bound { radius, ..ball };
            self.set_rings_ball(grown);
            if self.bound.is_some() {
                self.bound = Some(grown);
            }
        }
    }

    /// [`Scene::update`] for a scene that is not rings.
    fn update_flat(&mut self, store: &BrickStore, changed: &[BrickCoord]) -> SceneUpdate {
        let mut by_region: BTreeMap<usize, Vec<BrickCoord>> = BTreeMap::new();
        for &brick in changed {
            let Some(index) = self.find_region(0, region_of(brick)) else {
                let (bound, page_words) = (self.bound, self.bricks_page_words());
                *self = Scene::new_with_page_words(store, self.core, page_words);
                self.bound = bound;
                return SceneUpdate::Rebuilt;
            };
            by_region.entry(index).or_default().push(brick);
        }
        let (brick_refs_from, bricks_from) = (self.brick_refs.len(), self.bricks.len());
        for (&index, changed) in &by_region {
            let origin = region_of(changed[0]).map(|r| r * REGION_BRICKS);
            let first_ref = self.brick_refs.len() as u32;
            let mut mask = [0u32; 16];
            self.garbage += self.region_refs(index);
            for bit in 0..512 {
                let coord = BrickCoord(std::array::from_fn(|a| {
                    origin[a] + (bit >> (3 * a) & 7) as i32
                }));
                let entry = if changed.contains(&coord) {
                    let old = self.entry(index, bit);
                    self.garbage += old.map_or(0, |entry| self.mixed_words(entry));
                    let water = store.water_at(0, coord);
                    self.resolve(store, coord)
                        .map(|view| self.pack_brick(view, water))
                } else {
                    self.entry(index, bit)
                };
                if let Some(entry) = entry {
                    mask[bit / 32] |= 1 << (bit % 32);
                    self.brick_refs.push(entry);
                }
            }
            let at = index * REGION_WORDS;
            self.regions[at..at + 16].copy_from_slice(&mask);
            self.regions[at + 16] = first_ref;
        }
        let live = self.brick_refs.len() + self.bricks.len() - self.garbage;
        if self.garbage > spare_words(live) {
            let (bound, page_words) = (self.bound, self.bricks_page_words());
            *self = Scene::new_with_page_words(store, self.core, page_words);
            self.bound = bound;
            return SceneUpdate::Rebuilt;
        }
        SceneUpdate::Patched {
            regions: by_region.into_keys().collect(),
            brick_refs_from,
            bricks_from,
        }
    }

    /// Entries that the region record at `index` has in `brick_refs`.
    fn region_refs(&self, index: usize) -> usize {
        let record = &self.regions[index * REGION_WORDS..][..REGION_WORDS];
        if record[16] & SOLID_FLAG != 0 {
            return 0;
        }
        record[..16].iter().map(|w| w.count_ones() as usize).sum()
    }

    /// Words that the brick with `brick_refs` entry `entry` has in `bricks`: none for a brick
    /// that is one Material throughout.
    fn mixed_words(&self, entry: u32) -> usize {
        if entry & SOLID_FLAG != 0 {
            return 0;
        }
        mixed_words_in(&self.bricks, entry as usize)
    }

    /// How the scene shows the brick at `coord`: as the store has it, else as the core, else air.
    fn resolve<'a>(&self, store: &'a BrickStore, coord: BrickCoord) -> Option<BrickView<'a>> {
        match store.brick(coord) {
            Some(brick) if brick.is_air() => None,
            Some(brick) => Some(brick.view()),
            None => self
                .core
                .filter(|core| coord.within_ball(core.radius))
                .map(|core| BrickView::Solid(core.material)),
        }
    }

    /// The `brick_refs` entry for mask bit `bit` of the region record at `index`, if the region
    /// has that brick.
    fn entry(&self, index: usize, bit: usize) -> Option<u32> {
        let record = &self.regions[index * REGION_WORDS..][..REGION_WORDS];
        let first_ref = record[16];
        if first_ref & SOLID_FLAG != 0 {
            return Some(first_ref);
        }
        let mask = &record[..16];
        if mask[bit / 32] >> (bit % 32) & 1 == 0 {
            return None;
        }
        let lower: u32 = mask[..bit / 32].iter().map(|w| w.count_ones()).sum::<u32>()
            + (mask[bit / 32] & ((1u32 << (bit % 32)) - 1)).count_ones();
        Some(self.brick_refs[(first_ref + lower) as usize])
    }

    /// The water entry of the brick at absolute brick coordinate `brick` of mip `level`, read from
    /// the words the GPU reads: `None` for a brick the scene does not list, one that is one Material
    /// with no entry, and one whose header says it has none. The CPU's `water_entry` of
    /// `trace.wgsl`, for the tests, the Reference's copy of the walk and the debug view's oracle.
    pub fn water_entry_of(&self, level: usize, brick: BrickCoord) -> Option<WaterEntry> {
        let index = self.find_region(level, region_of(brick))?;
        let entry = self.entry(index, bit_of(brick))?;
        self.water_entry_at(entry)
    }

    /// [`Scene::water_entry_of`] for a brick that has `brick_refs` entry `entry`.
    pub fn water_entry_at(&self, entry: u32) -> Option<WaterEntry> {
        if entry & SOLID_FLAG != 0 || !header_has_water(self.bricks[entry as usize + 16]) {
            return None;
        }
        let last = entry as usize + self.mixed_words(entry) - 1;
        Some(WaterEntry::unpack(self.bricks[last]))
    }

    /// The radius that rays are clipped to, if the scene has a [`Bound`]: its radius, and the
    /// diagonal of a Voxel of the coarsest level the scene draws (which is as far as such a Voxel
    /// can stick out), and [`BOUND_SLACK`].
    pub fn clip_radius(&self) -> Option<f32> {
        let bound = self.bound?;
        let coarsest_level = self
            .coarsest_drawn()
            .unwrap_or(self.levels.len().saturating_sub(1));
        let coarsest = (1u32 << coarsest_level) as f32;
        Some(bound.radius as f32 + coarsest * 3f32.sqrt() + BOUND_SLACK)
    }

    /// How many levels the walk goes through: those up to the coarsest that lists a region. The
    /// levels past it have nothing to find, so rays do not look at them.
    pub fn walked_levels(&self) -> usize {
        self.levels
            .iter()
            .rposition(|l| (0..3).all(|a| l.occupied_end[a] > l.occupied_first[a]))
            .map_or(0, |last| last + 1)
    }

    /// Index in `regions` of the region at absolute region coordinate `key` of mip `level`.
    pub fn find_region(&self, level: usize, key: [i32; 3]) -> Option<usize> {
        self.find_region_probes(level, key).0
    }

    /// [`Scene::find_region`], and how many slots of `table` it looked at.
    pub fn find_region_probes(&self, level: usize, key: [i32; 3]) -> (Option<usize>, u32) {
        let Some(&Level {
            table_base,
            table_mask: mask,
            ..
        }) = self.levels.get(level)
        else {
            return (None, 0);
        };
        let mut slot = hash_region(key) & mask;
        let mut probes = 0;
        for _ in 0..=mask {
            probes += 1;
            let at = (table_base + slot) as usize * 4;
            let Some(&index) = self.table.get(at + 3) else {
                return (None, probes);
            };
            if index == 0 {
                return (None, probes);
            }
            if self.table[at..at + 3] == key.map(|k| k as u32) {
                return (Some(index as usize - 1), probes);
            }
            slot = (slot + 1) & mask;
        }
        (None, probes)
    }
}

#[cfg(test)]
mod tests {
    use brick_store::{Brick, BrickCoord, Material, VoxelCoord};

    use super::*;

    const ROCK: Material = Material(1);
    const SOIL: Material = Material(2);

    #[test]
    fn no_bricks_make_an_empty_scene() {
        let scene = Scene::new(&BrickStore::new(), None);
        assert!(scene.levels.is_empty());
        assert_eq!(scene.find_region(0, [0, 0, 0]), None);
        // A scene that is not rings has no rings to pack again (#431).
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), Brick::solid(ROCK));
        let mut scene = Scene::new(&store, None);
        assert!(matches!(
            scene.rewrite(&store, &[(0, BrickCoord([0, 0, 0]))]),
            Ok(None)
        ));
    }

    #[test]
    fn origin_and_extent_cover_every_region_including_negative_ones() {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([-1, 0, 0]), Brick::solid(ROCK));
        store.insert(BrickCoord([17, 9, -30]), Brick::solid(ROCK));
        let scene = Scene::new(&store, None);
        // Bricks -1 and 17 are in regions -1 and 2; 0 and 9 in 0 and 1; -30 in -4 (floor).
        assert_eq!(scene.levels[0].origin, [-64, 0, -256]);
        assert_eq!(scene.levels[0].dims, [4, 2, 5]);
    }

    #[test]
    fn every_region_is_found_and_empty_places_are_not() {
        let mut store = BrickStore::new();
        let mut regions = Vec::new();
        for i in 0..200 {
            let coord = BrickCoord([i * 8, (i * 5) % 40 * 8, -i * 8 - 1]);
            store.insert(coord, Brick::solid(ROCK));
            regions.push(coord.0.map(|c| c.div_euclid(8)));
        }
        let scene = Scene::new(&store, None);
        let mut found: Vec<_> = regions
            .iter()
            .map(|&r| scene.find_region(0, r).unwrap())
            .collect();
        found.sort_unstable();
        found.dedup();
        assert_eq!(found.len(), regions.len(), "each region has its own record");
        assert_eq!(scene.find_region(0, [1000, 0, 0]), None);
        assert_eq!(scene.find_region(0, [0, 0, 0]), None);
    }

    #[test]
    fn a_core_is_uniform_regions_inside_and_solid_bricks_where_it_crosses_a_region() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let scene = Scene::new(&BrickStore::new(), Some(core));
        // Region (0, 0, 0) spans 0..64 on each axis: its far corner is 109 from the centre.
        let inner = scene.find_region(0, [0, 0, 0]).unwrap() * REGION_WORDS;
        assert_eq!(scene.regions[inner + 16], SOLID_FLAG | 1);
        assert_eq!(scene.regions[inner], u32::MAX);
        // Region (1, 0, 0) is cut by the ball: some of its bricks are the core's, others absent.
        let edge = scene.find_region(0, [1, 0, 0]).unwrap() * REGION_WORDS;
        assert_ne!(scene.regions[edge + 16] & SOLID_FLAG, SOLID_FLAG);
        let present: u32 = scene.regions[edge..edge + 16]
            .iter()
            .map(|w| w.count_ones())
            .sum();
        assert!(present > 0 && present < 512, "{present}");
        // A region the ball cannot reach is not there at all.
        assert_eq!(scene.find_region(0, [2, 2, 2]), None);
        assert_eq!(scene.find_region(0, [5, 0, 0]), None);
    }

    #[test]
    fn stored_bricks_win_over_the_core() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let mut store = BrickStore::new();
        store.insert(BrickCoord([1, 1, 1]), Brick::solid(SOIL));
        let scene = Scene::new(&store, Some(core));
        // The stored brick sits in a region that would otherwise be uniform: now it is a
        // normal region with the SOIL brick among core bricks.
        let region = scene.find_region(0, [0, 0, 0]).unwrap() * REGION_WORDS;
        assert_eq!(scene.regions[region + 16] & SOLID_FLAG, 0);
        let bit = 1 | 1 << 3 | 1 << 6;
        let (word, shift) = (bit / 32, bit % 32);
        let before: u32 = scene.regions[region..region + word]
            .iter()
            .map(|w| w.count_ones())
            .sum::<u32>()
            + (scene.regions[region + word] & ((1 << shift) - 1)).count_ones();
        let entry = scene.brick_refs[(scene.regions[region + 16] + before) as usize];
        assert_eq!(entry, SOLID_FLAG | 2);
    }

    #[test]
    fn a_stored_air_brick_inside_the_core_stays_air() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let mut store = BrickStore::new();
        store.insert(BrickCoord([1, 1, 1]), Brick::AIR);
        let scene = Scene::new(&store, Some(core));
        let region = scene.find_region(0, [0, 0, 0]).unwrap() * REGION_WORDS;
        assert_eq!(scene.regions[region + 16] & SOLID_FLAG, 0);
        let bit = 1 | 1 << 3 | 1 << 6;
        let mask = &scene.regions[region..region + 16];
        assert_eq!(
            mask[bit / 32] >> (bit % 32) & 1,
            0,
            "the air brick is not listed"
        );
        let present: u32 = mask.iter().map(|w| w.count_ones()).sum();
        assert_eq!(
            present, 511,
            "every other brick of the region is the core's"
        );
        // Stored air outside the core makes no region of its own.
        let mut store = BrickStore::new();
        store.insert(BrickCoord([500, 0, 0]), Brick::AIR);
        assert!(Scene::new(&store, None).levels.is_empty());
    }

    const WATER: Material = Material(27);

    fn river(calm: u8) -> WaterEntry {
        WaterEntry::new([0.0, 1.0, 0.0], [12, -5], calm, WaterEntry::RIVER)
    }

    /// A store with a mixed brick of water and air with an entry, a brick of water with an
    /// entry, a brick of water with none and a brick of rock, in one region.
    fn watery() -> (BrickStore, [BrickCoord; 4]) {
        let wet = [
            BrickCoord([0, 0, 0]),
            BrickCoord([1, 0, 0]),
            BrickCoord([2, 0, 0]),
            BrickCoord([3, 0, 0]),
        ];
        let mut store = BrickStore::new();
        let mut surface = Brick::solid(WATER);
        for i in 0..512usize {
            if i >> 3 & 7 >= 5 {
                surface.set([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8], None);
            }
        }
        store.insert(wet[0], surface);
        store.insert(wet[1], Brick::solid(WATER));
        store.insert(wet[2], Brick::solid(WATER));
        store.insert(wet[3], Brick::solid(ROCK));
        store.hold_water(0, wet[0], river(3));
        store.hold_water(0, wet[1], river(77));
        (store, wet)
    }

    #[test]
    fn a_brick_with_a_water_entry_carries_it_as_its_last_word_behind_a_header_flag() {
        let (store, wet) = watery();
        let scene = Scene::new(&store, None);
        assert_eq!(scene.water_entry_of(0, wet[0]), Some(river(3)));
        assert_eq!(scene.water_entry_of(0, wet[1]), Some(river(77)));
        assert_eq!(scene.water_entry_of(0, wet[2]), None);
        assert_eq!(scene.water_entry_of(0, wet[3]), None);
        assert_eq!(scene.water_entry_of(0, BrickCoord([9, 9, 9])), None);
        let region = scene.find_region(0, [0, 0, 0]).unwrap();
        let entries: Vec<u32> = (0..4).map(|b| scene.entry(region, b).unwrap()).collect();
        // A brick of one Material that has an entry is a mixed brick, one with none is a flag.
        assert_eq!(entries[2], SOLID_FLAG | 27);
        assert_eq!(entries[3], SOLID_FLAG | 1);
        for e in &entries[..2] {
            assert_eq!(e & SOLID_FLAG, 0);
            assert!(header_has_water(scene.bricks[*e as usize + 16]));
        }
        // The all-water brick is 16 mask words, the header, a palette word and the entry: 19
        // words of 4 bytes, with no index words for its one palette entry.
        assert_eq!(scene.mixed_words(entries[1]), 19);
        let words = &scene.bricks[entries[1] as usize..][..19];
        assert!(words[..16].iter().all(|&w| w == u32::MAX));
        assert_eq!(header_bits(words[16]), 1);
        assert_eq!(header_palette_len(words[16]), 1);
        assert_eq!(header_box(words[16]), ([0; 3], [7; 3]));
        assert_eq!(words[17], 27);
        assert_eq!(words[18], river(77).pack());
    }

    #[test]
    fn the_entry_changes_no_voxel_the_scene_has_and_only_the_bricks_with_one_grow() {
        let (store, wet) = watery();
        let with = Scene::new(&store, None);
        let mut plain = BrickStore::new();
        for &c in &wet {
            plain.insert(c, store.brick(c).unwrap().clone());
        }
        let without = Scene::new(&plain, None);
        assert_same_voxels(&with, &without, [0, 0, 0], [32, 8, 8]);
        // One entry word on the mixed brick, a 19-word record for the water brick that was one
        // flag, none else.
        assert_eq!(with.bricks.len() - without.bricks.len(), 1 + 19);
        assert_eq!(with.brick_refs.len(), without.brick_refs.len());
    }

    #[test]
    fn an_update_that_changes_nothing_in_a_water_brick_leaves_its_entry_and_a_dug_one_keeps_it() {
        let (mut store, wet) = watery();
        let mut scene = Scene::new(&store, None);
        // Digging the water out of the mixed brick: it is repacked with its entry.
        store.set(VoxelCoord([3, 1, 1]), None);
        scene.update(&store, &[wet[0]]).unwrap();
        assert_eq!(scene.water_entry_of(0, wet[0]), Some(river(3)));
        // A new entry is picked up by the next update of that brick.
        store.hold_water(0, wet[2], river(9));
        scene.update(&store, &[wet[2]]).unwrap();
        assert_eq!(scene.water_entry_of(0, wet[2]), Some(river(9)));
        assert_eq!(scene.water_entry_of(0, wet[1]), Some(river(77)));
        let fresh = Scene::new(&store, None);
        for &c in &wet {
            assert_eq!(scene.water_entry_of(0, c), fresh.water_entry_of(0, c));
        }
    }

    #[test]
    fn a_solid_brick_is_a_flagged_entry_with_no_voxel_data() {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([9, 0, 0]), Brick::solid(SOIL));
        let scene = Scene::new(&store, None);
        assert_eq!(scene.brick_refs, [SOLID_FLAG | 2]);
        assert!(scene.bricks.is_empty());
        // Region (1, 0, 0), brick (1, 0, 0) inside it is mask bit 1.
        let region = scene.find_region(0, [1, 0, 0]).unwrap() * REGION_WORDS;
        assert_eq!(scene.regions[region], 0b10);
        assert_eq!(scene.regions[region + 16], 0);
    }

    #[test]
    fn a_mixed_brick_packs_occupancy_palette_and_indices() {
        let mut brick = Brick::AIR;
        brick.set([1, 0, 0], Some(ROCK));
        brick.set([2, 0, 0], Some(SOIL));
        brick.set([0, 0, 4], Some(SOIL)); // Voxel 256: word 8, bit 0.
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), brick);
        let scene = Scene::new(&store, None);
        assert_eq!(scene.brick_refs, [0]);
        let b = &scene.bricks;
        assert_eq!(b[0], 0b110);
        assert_eq!(b[8], 1);
        assert_eq!(
            b[16],
            pack_header(1, 2, ([0, 0, 0], [2, 0, 4]), 0),
            "1 bit per index, two palette entries, the box of Voxels (1, 0, 0), (2, 0, 0) and (0, 0, 4)"
        );
        assert_eq!(header_bits(b[16]), 1);
        assert_eq!(header_palette_len(b[16]), 2);
        assert_eq!(header_box(b[16]), ([0, 0, 0], [2, 0, 4]));
        assert_eq!(b[17], 1 | 2 << 16, "ROCK then SOIL in one word");
        // Three set Voxels have three one-bit indices: one word, padded with zeros. Voxel 1 is
        // rank 0 (index 0), Voxel 2 rank 1 (index 1) and Voxel 256 rank 2 (index 1).
        assert_eq!(b.len(), 17 + 1 + 1);
        assert_eq!(b[18], 0b110);
    }

    #[test]
    fn the_base_36_box_says_every_pair_of_voxels_and_keeps_the_other_header_fields() {
        let pairs: Vec<(u8, u8)> = (0..8u8)
            .flat_map(|lo| (lo..8u8).map(move |hi| (lo, hi)))
            .collect();
        assert_eq!(pairs.len(), 36);
        for &(xlo, xhi) in &pairs {
            for &(ylo, yhi) in &pairs {
                for &(zlo, zhi) in &pairs {
                    let tight = ([xlo, ylo, zlo], [xhi, yhi, zhi]);
                    let header = pack_header(4, 300, tight, 5);
                    assert_eq!(header_bits(header), 4);
                    assert_eq!(header_palette_len(header), 300);
                    assert_eq!(header_box(header), tight, "{tight:?}");
                    assert_eq!(header_too_coarse(header), 5);
                    assert!(!header_has_water(header));
                    assert_eq!(header_box(header | WATER_FLAG), tight);
                    assert_eq!(header_too_coarse(header | WATER_FLAG), 5);
                }
            }
        }
        // Each axis alone fills its range of pairs, in the order of the base-36 numbers.
        for (i, &(lo, hi)) in pairs.iter().enumerate() {
            let tight = ([lo, 0, 0], [hi, 7, 7]);
            assert_eq!(pack_box(tight) % 36, i as u32);
            assert_eq!(header_box(pack_header(1, 2, tight, 0)), tight);
        }
        // The top of the palette and of the count meet without touching.
        let full = pack_header(8, MAX_PALETTE, ([1, 4, 7], [6, 5, 7]), MAX_TOO_COARSE);
        assert_eq!(full & 0xfff, 3 | (MAX_PALETTE as u32) << 3);
        assert_eq!(header_box(full), ([1, 4, 7], [6, 5, 7]));
        assert_eq!(header_too_coarse(full), MAX_TOO_COARSE);
        assert_eq!(full >> 31, 0);
    }

    #[test]
    fn a_brick_record_carries_its_levels_too_coarse_in_solid_mixed_and_watered_bricks() {
        // Solid without water: the count is in the brick_refs entry, bits 16 to 18.
        let mut words = Vec::new();
        let solid = encode_view(&mut words, Brick::solid(ROCK).view(), None, 4).unwrap();
        assert_eq!(solid, SOLID_FLAG | 4 << 16 | u32::from(ROCK.0));
        assert_eq!((solid >> 16) & 7, 4);
        assert!(words.is_empty());
        // Solid with water: a mixed brick whose header has the count, and the entry last.
        let mut words = Vec::new();
        assert_eq!(
            encode_view(&mut words, Brick::solid(WATER).view(), Some(river(3)), 5),
            None
        );
        assert_eq!(words.len(), 19);
        assert!(header_has_water(words[16]));
        assert_eq!(header_too_coarse(words[16]), 5);
        assert_eq!(header_box(words[16]), ([0; 3], [7; 3]));
        assert_eq!(words[17], u32::from(WATER.0));
        assert_eq!(words[18], river(3).pack());
        // Mixed brick without and with water.
        let mut mixed = Brick::AIR;
        mixed.set([1, 0, 0], Some(ROCK));
        mixed.set([2, 1, 3], Some(SOIL));
        let tight = ([1, 0, 0], [2, 1, 3]);
        let mut words = Vec::new();
        assert_eq!(encode_view(&mut words, mixed.view(), None, 6), None);
        assert_eq!(words.len(), 19);
        assert!(!header_has_water(words[16]));
        assert_eq!(header_too_coarse(words[16]), 6);
        assert_eq!(header_box(words[16]), tight);
        assert_eq!(header_palette_len(words[16]), 2);
        let mut words = Vec::new();
        assert_eq!(
            encode_view(&mut words, mixed.view(), Some(river(77)), 2),
            None
        );
        assert_eq!(words.len(), 20);
        assert!(header_has_water(words[16]));
        assert_eq!(header_too_coarse(words[16]), 2);
        assert_eq!(header_box(words[16]), tight);
        assert_eq!(words[19], river(77).pack());
    }

    #[test]
    fn a_scene_that_is_not_rings_marks_no_brick_too_coarse() {
        let (mut store, wet) = watery();
        let mut scene = Scene::new(&store, None);
        assert_eq!(scene.brick_refs[2], SOLID_FLAG | 27);
        assert_eq!(scene.brick_refs[3], SOLID_FLAG | 1);
        for entry in [scene.brick_refs[0], scene.brick_refs[1]] {
            assert_eq!(entry & SOLID_FLAG, 0);
            assert_eq!(
                header_too_coarse(scene.bricks[entry as usize + BRICK_HEADER_WORD]),
                0
            );
        }
        // An Edit repacks the brick with no count too.
        store.set(VoxelCoord([3, 2, 3]), Some(ROCK));
        scene.update(&store, &[wet[0]]).unwrap();
        for c in wet {
            let region = scene.find_region(0, region_of(c)).unwrap();
            let entry = scene.entry(region, bit_of(c)).unwrap();
            let count = if entry & SOLID_FLAG != 0 {
                (entry >> 16) & 7
            } else {
                header_too_coarse(scene.bricks[entry as usize + BRICK_HEADER_WORD])
            };
            assert_eq!(count, 0, "{c:?}");
        }
    }

    #[test]
    fn a_region_lists_its_bricks_in_mask_bit_order() {
        let mut store = BrickStore::new();
        // Inserted out of order: bits 3, 8 (y = 1) and 64 (z = 1) of region (0, 0, 0).
        for (c, m) in [([0, 0, 1], 30), ([3, 0, 0], 10), ([0, 1, 0], 20)] {
            store.insert(BrickCoord(c), Brick::solid(Material(m)));
        }
        let scene = Scene::new(&store, None);
        assert_eq!(
            scene.brick_refs,
            [SOLID_FLAG | 10, SOLID_FLAG | 20, SOLID_FLAG | 30]
        );
        let mask = &scene.regions[..16];
        assert_eq!((mask[0], mask[2]), (1 << 3 | 1 << 8, 1));
    }

    /// The Material at `voxel` as the reference tracer sees it: a ray that starts inside a
    /// solid Voxel hits that Voxel at once.
    fn material_at(scene: &Scene, voxel: [i32; 3]) -> Option<u16> {
        let ray = crate::reference::Ray {
            cell: voxel,
            origin: [0.5; 3],
            dir: [1.0, 0.0, 0.0],
        };
        crate::reference::trace(scene, &ray)
            .filter(|hit| hit.voxel == voxel)
            .map(|hit| hit.material)
    }

    /// Digs a ball like an Edit does: a core brick is stored as the rock it is before it is dug.
    fn dig(store: &mut BrickStore, core: Core, centre: [i32; 3], radius: i32) -> Vec<BrickCoord> {
        let mut changed = std::collections::BTreeSet::new();
        for x in -radius..=radius {
            for y in -radius..=radius {
                for z in -radius..=radius {
                    if x * x + y * y + z * z > radius * radius {
                        continue;
                    }
                    let voxel = VoxelCoord([centre[0] + x, centre[1] + y, centre[2] + z]);
                    let brick = voxel.brick();
                    if store.brick(brick).is_none() && brick.within_ball(core.radius) {
                        store.insert(brick, Brick::solid(core.material));
                    }
                    if store.get(voxel).is_some() {
                        changed.insert(brick);
                    }
                    store.set(voxel, None);
                }
            }
        }
        changed.into_iter().collect()
    }

    fn assert_same_voxels(a: &Scene, b: &Scene, lo: [i32; 3], hi: [i32; 3]) {
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let at = [x, y, z];
                    assert_eq!(material_at(a, at), material_at(b, at), "{at:?}");
                }
            }
        }
    }

    #[test]
    fn an_updated_scene_shows_the_same_voxels_as_one_built_from_scratch() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let mut store = BrickStore::new();
        // A mixed brick and a solid one outside the core, in a region of their own.
        store.set(VoxelCoord([200, 3, 3]), Some(SOIL));
        store.insert(BrickCoord([26, 0, 0]), Brick::solid(SOIL));
        let mut scene = Scene::new(&store, Some(core));

        // Digs inside the core's uniform region, across a region boundary into negative
        // coordinates, through the mixed brick, and out of a whole solid brick.
        let mut changed = dig(&mut store, core, [8, 8, 8], 6);
        changed.extend(dig(&mut store, core, [-2, 3, -60], 9));
        changed.extend(dig(&mut store, core, [200, 3, 3], 1));
        changed.extend(dig(&mut store, core, [212, 3, 3], 8));
        let patch = scene.update(&store, &changed).unwrap();
        let SceneUpdate::Patched { regions, .. } = patch else {
            panic!("a dig needs no new region: {patch:?}");
        };
        assert!(regions.len() >= 3 && regions.is_sorted());

        let fresh = Scene::new(&store, Some(core));
        assert_same_voxels(&scene, &fresh, [-14, -4, -72], [22, 20, 20]);
        assert_same_voxels(&scene, &fresh, [190, 0, 0], [225, 12, 12]);
        // Beyond what was edited nothing differs either.
        assert_same_voxels(&scene, &fresh, [60, 60, 60], [70, 70, 70]);
    }

    /// The box of a mask Voxel by Voxel: the oracle of [`tight_box`], which works a word at a time.
    fn tight_box_per_voxel(mask: &[u32; 16]) -> Option<([u8; 3], [u8; 3])> {
        let mut found: Option<([u8; 3], [u8; 3])> = None;
        for i in 0..512usize {
            if mask[i / 32] >> (i % 32) & 1 == 0 {
                continue;
            }
            let v = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
            found = Some(match found {
                None => (v, v),
                Some((lo, hi)) => (
                    std::array::from_fn(|a| lo[a].min(v[a])),
                    std::array::from_fn(|a| hi[a].max(v[a])),
                ),
            });
        }
        found
    }

    #[test]
    fn the_material_table_fits_a_bricks_palette() {
        let defined = materials::MaterialTable::built_in().defs().len();
        assert!(
            defined * 4 <= MAX_PALETTE,
            "{defined} Materials: a brick's palette may hold them all, and its header says {MAX_PALETTE}"
        );
    }

    #[test]
    fn the_tight_box_of_a_mask_is_what_looking_at_every_voxel_finds() {
        // A small generator of our own (xorshift): masks that are empty, sparse (a few Voxels,
        // which is where the corners are), dense, and one Voxel of each of the 512.
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        assert_eq!(tight_box(&[0; 16]), None);
        for i in 0..512usize {
            let mut mask = [0u32; 16];
            mask[i / 32] = 1 << (i % 32);
            let v = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
            assert_eq!(tight_box(&mask), Some((v, v)), "Voxel {i}");
        }
        for round in 0..4000 {
            let mut mask = [0u32; 16];
            match round % 4 {
                0 => mask.iter_mut().for_each(|w| *w = next() as u32),
                1 => mask
                    .iter_mut()
                    .for_each(|w| *w = (next() & next() & next()) as u32),
                _ => {
                    for _ in 0..1 + next() % 6 {
                        let i = (next() % 512) as usize;
                        mask[i / 32] |= 1 << (i % 32);
                    }
                }
            }
            assert_eq!(tight_box(&mask), tight_box_per_voxel(&mask), "{mask:08x?}");
        }
    }

    /// Fails unless the header of every mixed brick that `scene` lists says the tight box of the
    /// brick's own mask (so that the box is as new as the mask): returns how many bricks it checked.
    fn assert_header_boxes_are_tight(scene: &Scene) -> usize {
        let mut checked = 0;
        for record in scene.regions.chunks(REGION_WORDS) {
            if record[REGION_FIRST_REF] & SOLID_FLAG != 0 {
                continue;
            }
            let count: u32 = record[..16].iter().map(|w| w.count_ones()).sum();
            for rank in 0..count {
                let entry = scene.brick_refs[(record[REGION_FIRST_REF] + rank) as usize];
                if entry & SOLID_FLAG != 0 {
                    continue;
                }
                let at = entry as usize;
                let tight = tight_box(&scene.bricks[at..at + 16]).unwrap_or(([0; 3], [7; 3]));
                let header = scene.bricks[at + BRICK_HEADER_WORD];
                assert_eq!(header_box(header), tight, "the brick at word {at}");
                assert_eq!(header_bits(header), 1 << (header & 7));
                checked += 1;
            }
        }
        checked
    }

    #[test]
    fn every_mixed_bricks_header_has_the_tight_box_of_its_mask_and_an_edit_makes_it_again() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let mut store = BrickStore::new();
        // Mixed bricks of one Voxel, of two far apart, and of a slab.
        store.set(VoxelCoord([203, 5, 6]), Some(SOIL));
        store.set(VoxelCoord([258, 1, 1]), Some(SOIL));
        store.set(VoxelCoord([263, 7, 7]), Some(ROCK));
        for x in 2..6 {
            store.set(VoxelCoord([x, 200, 3]), Some(ROCK));
        }
        let mut scene = Scene::new(&store, Some(core));
        let checked = assert_header_boxes_are_tight(&scene);
        assert!(checked >= 3, "{checked} mixed bricks");
        let single = scene.brick_refs.iter().copied().find(|&e| {
            e & SOLID_FLAG == 0
                && header_box(scene.bricks[e as usize + BRICK_HEADER_WORD]).0 == [3, 5, 6]
        });
        assert!(
            single.is_some(),
            "the lone Voxel (203, 5, 6) is the box [3, 5, 6] to [3, 5, 6]"
        );

        // Digs, which the scene packs again as the Edits come in: the boxes of the bricks they
        // changed are those of their new masks (a dig that takes a brick's last Voxel away takes
        // the brick away, and one that takes its Voxels from a corner makes the box smaller).
        let mut changed = dig(&mut store, core, [8, 8, 8], 6);
        changed.extend(dig(&mut store, core, [-2, 3, -60], 9));
        changed.extend(dig(&mut store, core, [260, 4, 4], 2));
        changed.extend(dig(&mut store, core, [3, 200, 3], 1));
        scene.update(&store, &changed).unwrap();
        assert!(assert_header_boxes_are_tight(&scene) >= 3);
        let fresh = Scene::new(&store, Some(core));
        assert_header_boxes_are_tight(&fresh);
    }

    #[test]
    fn an_update_only_appends_to_the_buffers() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let mut store = BrickStore::new();
        let mut scene = Scene::new(&store, Some(core));
        let before = (
            scene.regions.clone(),
            scene.brick_refs.clone(),
            scene.bricks.clone(),
        );
        let changed = dig(&mut store, core, [8, 8, 8], 3);
        let SceneUpdate::Patched {
            brick_refs_from,
            bricks_from,
            ..
        } = scene.update(&store, &changed).unwrap()
        else {
            panic!("a patch");
        };
        assert_eq!(
            (brick_refs_from, bricks_from),
            (before.1.len(), before.2.len())
        );
        assert_eq!(scene.regions.len(), before.0.len());
        assert_eq!(scene.brick_refs[..brick_refs_from], before.1[..]);
        assert_eq!(scene.bricks[..bricks_from], before.2[..]);
        assert!(scene.bricks.len() > bricks_from, "the dug bricks are mixed");
    }

    #[test]
    fn replaced_records_are_counted_and_too_many_pack_the_scene_again() {
        let core = Core {
            radius: 120,
            material: ROCK,
        };
        let mut store = BrickStore::new();
        let mut scene = Scene::new(&store, Some(core));
        let mut rebuilt = 0;
        for i in 0..40 {
            // Digs that overlap, so that bricks are replaced again and again.
            let changed = dig(&mut store, core, [i % 5 * 3, i % 3 * 4, 10], 9);
            let update = scene.update(&store, &changed).unwrap();
            let fresh = Scene::new(&store, Some(core));
            if update == SceneUpdate::Rebuilt {
                rebuilt += 1;
                assert_eq!(scene.garbage, 0);
                assert_eq!(
                    (&scene.brick_refs, &scene.bricks),
                    (&fresh.brick_refs, &fresh.bricks)
                );
            } else {
                let live = fresh.brick_refs.len() + fresh.bricks.len();
                let all = scene.brick_refs.len() + scene.bricks.len();
                assert_eq!(all - scene.garbage, live, "update {i}");
                assert!(scene.garbage <= spare_words(live));
            }
        }
        assert!(rebuilt > 0, "the garbage was cleared at some point");
        assert_same_voxels(
            &scene,
            &Scene::new(&store, Some(core)),
            [-2, -2, 0],
            [20, 20, 24],
        );
    }

    #[test]
    fn a_region_dug_out_completely_stays_in_the_table_and_reads_as_air() {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), Brick::solid(SOIL));
        let mut scene = Scene::new(&store, None);
        assert_eq!(material_at(&scene, [3, 3, 3]), Some(2));
        store.insert(BrickCoord([0, 0, 0]), Brick::AIR);
        scene.update(&store, &[BrickCoord([0, 0, 0])]).unwrap();
        assert_eq!(material_at(&scene, [3, 3, 3]), None);
        assert!(scene.find_region(0, [0, 0, 0]).is_some());
    }

    #[test]
    fn a_change_outside_every_region_rebuilds_the_scene() {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), Brick::solid(SOIL));
        let mut scene = Scene::new(&store, None);
        store.insert(BrickCoord([100, 0, 0]), Brick::solid(SOIL));
        let patch = scene.update(&store, &[BrickCoord([100, 0, 0])]).unwrap();
        assert_eq!(patch, SceneUpdate::Rebuilt);
        assert_eq!(material_at(&scene, [800, 3, 3]), Some(2));
    }

    #[test]
    fn matter_placed_beyond_the_bound_grows_it_in_a_flat_scene_too() {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), Brick::solid(SOIL));
        let mut scene = Scene::new(&store, None);
        let bound = Bound {
            centre: [0; 3],
            radius: 20,
        };
        scene.bound = Some(bound);
        // Within the bound: in a region the scene has, which is patched.
        store.set(VoxelCoord([4, 4, 4]), Some(ROCK));
        scene.update(&store, &[BrickCoord([0, 0, 0])]).unwrap();
        assert_eq!(scene.bound, Some(bound));
        // Past it, in a region the scene lacks, which makes the scene again. 300 along x, and the
        // Voxel is 1 wide, so the far corner of it is at a distance of at least 301.
        store.set(VoxelCoord([300, 0, 0]), Some(ROCK));
        let patch = scene.update(&store, &[VoxelCoord([300, 0, 0]).brick()]);
        assert_eq!(patch, Ok(SceneUpdate::Rebuilt));
        let grown = scene.bound.unwrap();
        assert!((301..310).contains(&grown.radius), "{grown:?}");
        assert!(scene.clip_radius().unwrap() > 301.0);
        // A Voxel dug out again does not shrink it.
        store.set(VoxelCoord([300, 0, 0]), None);
        scene
            .update(&store, &[VoxelCoord([300, 0, 0]).brick()])
            .unwrap();
        assert_eq!(scene.bound, Some(grown));
    }

    #[test]
    fn building_twice_gives_identical_buffers() {
        let mut store = BrickStore::new();
        for i in 0..50 {
            store.set(VoxelCoord([i * 13, -i * 7, i * 3]), Some(ROCK));
        }
        let (a, b) = (Scene::new(&store, None), Scene::new(&store, None));
        assert_eq!(
            (a.table, a.regions, a.brick_refs, a.bricks),
            (b.table, b.regions, b.brick_refs, b.bricks)
        );
    }

    /// A store of `count` mixed bricks, each 26 words (two Materials, 256 set Voxels).
    fn mixed_store(count: usize) -> BrickStore {
        let mut store = BrickStore::new();
        let mut placed = 0;
        'grid: for x in 0..8 {
            for y in 0..8 {
                for z in 0..8 {
                    if placed >= count {
                        break 'grid;
                    }
                    let mut brick = Brick::AIR;
                    for vx in 0..8u8 {
                        for vy in 0..8u8 {
                            for vz in 0..8u8 {
                                if (vx + vy + vz) % 2 == 0 {
                                    let material = if (vx / 3 + vy / 3 + vz / 3) % 2 == 0 {
                                        Material(1)
                                    } else {
                                        Material(2)
                                    };
                                    brick.set([vx, vy, vz], Some(material));
                                }
                            }
                        }
                    }
                    store.insert(BrickCoord([x, y, z]), brick);
                    placed += 1;
                }
            }
        }
        assert_eq!(placed, count);
        store
    }

    #[test]
    fn bricks_never_straddle_a_page_boundary_and_the_page_count_is_the_length_rounded_up() {
        let page = 1024;
        let scene = Scene::new_with_page_words(&mixed_store(120), None, page);
        // Each mixed brick record is 26 words; 120 of them fill 3120 words plus the padding at
        // page boundaries, so the scene spans 4 pages of 1024 words.
        assert_eq!(scene.bricks_page_words(), page);
        assert_eq!(scene.bricks.len(), 3150);
        assert_eq!(scene.bricks.len().div_ceil(page), 4);
        let mut records = 0;
        for index in scene.live_refs() {
            let entry = scene.brick_refs[index];
            if entry & SOLID_FLAG != 0 {
                continue;
            }
            let start = entry as usize;
            let len = mixed_words_in(&scene.bricks, start);
            assert!(len > 0);
            assert_eq!(
                start / page,
                (start + len - 1) / page,
                "brick {index} at {start}..{} straddles a page of {page}",
                start + len
            );
            records += 1;
        }
        assert_eq!(records, 120);
        // A brick that would end exactly at a page boundary is kept there, and the next starts at
        // the next page if it does not fit: check the exact edge with one more brick.
        let mut one_page_store = mixed_store(39);
        let at_edge = Scene::new_with_page_words(&one_page_store, None, page);
        assert_eq!(at_edge.bricks.len(), 39 * 26);
        assert_eq!(at_edge.bricks.len(), 1014);
        assert_eq!(at_edge.bricks.len().div_ceil(page), 1);
        let extra = mixed_store(1).brick(BrickCoord([0, 0, 0])).unwrap().clone();
        one_page_store.insert(BrickCoord([100, 0, 0]), extra);
        let past = Scene::new_with_page_words(&one_page_store, None, page);
        assert_eq!(past.bricks.len(), page + 26);
        assert_eq!(past.bricks.len().div_ceil(page), 2);
    }
}
