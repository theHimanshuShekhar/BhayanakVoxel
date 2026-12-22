//! What a square of texels holds, worked out once: the least and greatest of each field, and
//! whether it has a lake or a river and how large the river is. A coarse brick is over millions of
//! texels; these answer for the squares wholly inside it, so only the texels round its rim are
//! read (#417).
//!
//! Every answer is exact: the same bits as reading every texel. The fields are kept as the
//! texels' own integers, which the conversion to the sampled values keeps in order. The data is
//! derived from the texels (not stored in the cache file, not hashed), lives on the heap, and is
//! about 4 MB for a 4096-texel face.

use super::{Texel, grid};
use crate::world_map::{NO_LAKE, NO_RECEIVER};

/// Texels a side of a block.
pub(crate) const BLOCK: u32 = 16;
/// Blocks a side of a wide block, the level above.
const WIDE: u32 = 16;

/// A river starts in the block.
const RIVER: u8 = 1;
/// The block has a lake's texel.
const LAKE: u8 = 2;

/// What the texels of a square hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Block {
    /// The least and greatest [`Texel::elevation`].
    pub elevation: [i16; 2],
    /// The least and greatest [`Texel::rough`].
    pub rough: [u8; 2],
    /// The least and greatest [`Texel::drainage`].
    pub drainage: [u8; 2],
    /// The greatest drainage code of a texel that starts a river's edge, or of that edge's
    /// receiver.
    pub reach: u8,
    flags: u8,
}

impl Block {
    const EMPTY: Block = Block {
        elevation: [i16::MAX, i16::MIN],
        rough: [u8::MAX, 0],
        drainage: [u8::MAX, 0],
        reach: 0,
        flags: 0,
    };

    pub(crate) fn has_river(&self) -> bool {
        self.flags & RIVER != 0
    }

    pub(crate) fn has_lake(&self) -> bool {
        self.flags & LAKE != 0
    }

    /// Adds a texel's fields (not its river, see [`Blocks::mark_rivers`]).
    fn add(&mut self, t: &Texel) {
        self.elevation = [
            self.elevation[0].min(t.elevation),
            self.elevation[1].max(t.elevation),
        ];
        self.rough = [self.rough[0].min(t.rough), self.rough[1].max(t.rough)];
        self.drainage = [
            self.drainage[0].min(t.drainage),
            self.drainage[1].max(t.drainage),
        ];
        if t.lake != NO_LAKE {
            self.flags |= LAKE;
        }
    }

    fn join(&mut self, other: &Block) {
        self.elevation = [
            self.elevation[0].min(other.elevation[0]),
            self.elevation[1].max(other.elevation[1]),
        ];
        self.rough = [
            self.rough[0].min(other.rough[0]),
            self.rough[1].max(other.rough[1]),
        ];
        self.drainage = [
            self.drainage[0].min(other.drainage[0]),
            self.drainage[1].max(other.drainage[1]),
        ];
        self.reach = self.reach.max(other.reach);
        self.flags |= other.flags;
    }

    /// Whether some texel of `other` may lie outside the fields' ranges here.
    fn widened_by(&self, other: &Block) -> bool {
        other.elevation[0] < self.elevation[0]
            || other.elevation[1] > self.elevation[1]
            || other.rough[0] < self.rough[0]
            || other.rough[1] > self.rough[1]
            || other.drainage[0] < self.drainage[0]
            || other.drainage[1] > self.drainage[1]
    }
}

/// The blocks of a map's six faces, row by row, and the wide blocks over them.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Blocks {
    size: u32,
    blocks: Vec<Block>,
    wide: Vec<Block>,
}

/// The texels `lo..=hi` along one axis of a block `side` texels wide, the `k`th, on a face of
/// `size`, that are also in `within`; and whether that is all of the block's.
fn clip(side: u32, k: u32, size: u32, within: (u32, u32)) -> ((u32, u32), bool) {
    let (first, last) = (k * side, ((k + 1) * side).min(size) - 1);
    let cut = (first.max(within.0), last.min(within.1));
    (cut, cut == (first, last))
}

impl Blocks {
    /// The fields' ranges and the lakes of the texels of a map of `size`, by index ((face, row,
    /// column) order); `None` if `texel` has none for some index. The rivers are added by
    /// [`Blocks::mark_rivers`]. Cut into rows of blocks, whatever the threads.
    pub(crate) fn build(
        size: u32,
        texel: &(dyn Fn(usize) -> Option<Texel> + Sync),
        threads: usize,
    ) -> Option<Blocks> {
        let side = size as usize;
        let rows = size.div_ceil(BLOCK) as usize;
        let block = BLOCK as usize;
        let made = machine::par_pieces(6 * rows, threads, |p| {
            let (face, row) = (p / rows, p % rows);
            let mut out = vec![Block::EMPTY; rows];
            for j in row * block..((row + 1) * block).min(side) {
                let start = (face * side + j) * side;
                for (bi, into) in out.iter_mut().enumerate() {
                    for i in bi * block..((bi + 1) * block).min(side) {
                        into.add(&texel(start + i)?);
                    }
                }
            }
            Some(out)
        });
        let mut blocks = Vec::with_capacity(6 * rows * rows);
        for row in made {
            blocks.extend(row?);
        }
        let mut built = Blocks {
            size,
            blocks,
            wide: Vec::new(),
        };
        built.widen();
        Some(built)
    }

    /// Records where the edges of rivers start: the texels of `river` (a bit each, as the map
    /// keeps them) that have a receiver, but not those between two lake texels, which make no edge.
    pub(crate) fn mark_rivers(
        &mut self,
        river: &[u64],
        texel: &(dyn Fn(usize) -> Texel + Sync),
        threads: usize,
    ) {
        let side = self.size as usize;
        let rows = self.size.div_ceil(BLOCK) as usize;
        let block = BLOCK as usize;
        let grid = grid::Grid::new(self.size);
        let marks = machine::par_pieces(6 * rows, threads, |p| {
            let (face, row) = (p / rows, p % rows);
            let mut out: Vec<Option<u8>> = vec![None; rows];
            for j in row * block..((row + 1) * block).min(side) {
                let start = (face * side + j) * side;
                let mut i = 0;
                while i < side {
                    let at = start + i;
                    // The bits of the word from here on: none set, and the word is passed over.
                    let word = river[at / 64] >> (at % 64);
                    if word == 0 {
                        i += 64 - at % 64;
                        continue;
                    }
                    let skip = word.trailing_zeros() as usize;
                    let (i_river, at) = (i + skip, at + skip);
                    i = i_river + 1;
                    if i_river >= side {
                        break;
                    }
                    let a = texel(at);
                    if a.receiver == NO_RECEIVER {
                        continue;
                    }
                    let next = grid.neighbours(at)[usize::from(a.receiver)];
                    if next == grid::NONE {
                        continue;
                    }
                    let b = texel(next as usize);
                    if a.lake != NO_LAKE && b.lake != NO_LAKE {
                        continue;
                    }
                    let reach = a.drainage.max(b.drainage);
                    let into = &mut out[i_river / block];
                    *into = Some(into.map_or(reach, |r| r.max(reach)));
                }
            }
            out
        });
        for (block, mark) in self.blocks.iter_mut().zip(marks.into_iter().flatten()) {
            block.flags &= !RIVER;
            block.reach = 0;
            if let Some(reach) = mark {
                block.flags |= RIVER;
                block.reach = reach;
            }
        }
        self.widen();
    }

    /// Makes the wide blocks from the blocks.
    fn widen(&mut self) {
        let rows = self.size.div_ceil(BLOCK);
        let wide_rows = rows.div_ceil(WIDE);
        self.wide = vec![Block::EMPTY; (6 * wide_rows * wide_rows) as usize];
        for (at, block) in self.blocks.iter().enumerate() {
            let at = at as u32;
            let (face, bi, bj) = (at / (rows * rows), at % rows, at / rows % rows);
            let into = (face * wide_rows + bj / WIDE) * wide_rows + bi / WIDE;
            self.wide[into as usize].join(block);
        }
    }

    pub(crate) fn memory_bytes(&self) -> usize {
        (self.blocks.capacity() + self.wide.capacity()) * size_of::<Block>()
    }

    /// Calls `look` with each wide block over the texels `i` by `j` (both ends included) of
    /// `face`: the block, the part of the rectangle that is in it, whether that part is all of
    /// it, and `false`; and, where it answers `true`, with each block of it that is over the
    /// rectangle, the same way with `true` (and what it answers then is not used).
    pub(crate) fn visit(
        &self,
        face: usize,
        i: (u32, u32),
        j: (u32, u32),
        look: &mut impl FnMut(&Block, (u32, u32), (u32, u32), bool, bool) -> bool,
    ) {
        let size = self.size;
        let rows = size.div_ceil(BLOCK);
        let wide_rows = rows.div_ceil(WIDE);
        let side = BLOCK * WIDE;
        for wj in j.0 / side..=j.1 / side {
            for wi in i.0 / side..=i.1 / side {
                let (is, whole_i) = clip(side, wi, size, i);
                let (js, whole_j) = clip(side, wj, size, j);
                let wide = (face as u32 * wide_rows + wj) * wide_rows + wi;
                if !look(&self.wide[wide as usize], is, js, whole_i && whole_j, false) {
                    continue;
                }
                for bj in js.0 / BLOCK..=js.1 / BLOCK {
                    for bi in is.0 / BLOCK..=is.1 / BLOCK {
                        let (is, whole_i) = clip(BLOCK, bi, size, i);
                        let (js, whole_j) = clip(BLOCK, bj, size, j);
                        let at = (face as u32 * rows + bj) * rows + bi;
                        look(&self.blocks[at as usize], is, js, whole_i && whole_j, true);
                    }
                }
            }
        }
    }

    /// The least and greatest fields over the texels `i` by `j` (both ends included) of `face`,
    /// reading with `texel(i, j)` only the texels of blocks cut by the rectangle's rim that could
    /// widen what the whole blocks inside it give.
    pub(crate) fn range(
        &self,
        face: usize,
        i: (u32, u32),
        j: (u32, u32),
        texel: impl Fn(u32, u32) -> Texel,
    ) -> Block {
        let mut out = Block::EMPTY;
        // The whole blocks first: what they give rules out most of the rim.
        self.visit(face, i, j, &mut |block, _, _, whole, _| {
            if whole {
                out.join(block);
            }
            !whole
        });
        self.visit(face, i, j, &mut |block, is, js, whole, leaf| {
            if whole || !out.widened_by(block) {
                return false;
            }
            if leaf {
                for j in js.0..=js.1 {
                    for i in is.0..=is.1 {
                        out.add(&texel(i, j));
                    }
                }
            }
            true
        });
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::biomes::BiomeId;
    use crate::world_map::{Extra, Family};

    /// SplitMix64, for made-up fields that are the same on every run.
    struct Draws(u64);

    impl Draws {
        fn below(&mut self, n: u32) -> u32 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            ((z ^ (z >> 31)) % u64::from(n)) as u32
        }
    }

    /// A texel of made-up fields, mostly calm so that a rectangle's extremes are often its own.
    fn texel(index: usize) -> Texel {
        let mut draws = Draws(index as u64 * 0x1000);
        let rare = draws.below(97) == 0;
        let spread = if rare { 20_000 } else { 200 };
        Texel {
            elevation: (draws.below(2 * spread) as i32 - spread as i32) as i16,
            erosion: 0,
            biome: BiomeId(0),
            temperature: 0,
            moisture: 0,
            extra: Extra::default(),
            family: Family::Ocean,
            variant: 0,
            rough: draws.below(if rare { 256 } else { 40 }) as u8,
            drainage: draws.below(if rare { 256 } else { 90 }) as u8,
            lake: if draws.below(500) == 0 { 1 } else { NO_LAKE },
            receiver: NO_RECEIVER,
            flow: 0,
        }
    }

    /// A face of several wide blocks, not a whole number of blocks a side: every rectangle's
    /// ranges are those of its texels, and the blocks are the same whatever the threads.
    #[test]
    fn a_rectangles_range_is_that_of_its_texels() {
        const SIZE: u32 = 600;
        let side = SIZE as usize;
        let texels: Vec<Texel> = (0..6 * side * side).map(texel).collect();
        let build = |threads| {
            Blocks::build(SIZE, &|i| Some(texels[i]), threads).expect("every texel is one")
        };
        let blocks = build(1);
        for threads in [4, machine::threads().max(8)] {
            assert_eq!(blocks, build(threads), "{threads} threads");
        }
        let mut draws = Draws(17);
        for n in 0..600 {
            let face = draws.below(6) as usize;
            let mut span = || {
                // Any rectangle, a small one, one on the blocks' borders, or the whole face.
                let (a, b) = match n % 4 {
                    0 => (draws.below(SIZE), draws.below(SIZE)),
                    1 => {
                        let a = draws.below(SIZE - 40);
                        (a, a + draws.below(40))
                    }
                    2 => {
                        let a = draws.below(SIZE / BLOCK) * BLOCK;
                        let b = (draws.below(SIZE / BLOCK) + 1) * BLOCK - 1;
                        (a + draws.below(3), b - draws.below(3))
                    }
                    _ => (0, SIZE - 1),
                };
                (a.min(b), a.max(b))
            };
            let (i, j) = (span(), span());
            let at = |i: u32, j: u32| texels[(face * side + j as usize) * side + i as usize];
            let mut walked = Block::EMPTY;
            let mut lake = false;
            for y in j.0..=j.1 {
                for x in i.0..=i.1 {
                    walked.add(&at(x, y));
                    lake |= at(x, y).lake != NO_LAKE;
                }
            }
            let found = blocks.range(face, i, j, at);
            assert_eq!(found.elevation, walked.elevation, "{face} {i:?} {j:?}");
            assert_eq!(found.rough, walked.rough, "{face} {i:?} {j:?}");
            assert_eq!(found.drainage, walked.drainage, "{face} {i:?} {j:?}");
            // The lakes of the blocks visited cover every lake's texel of the rectangle.
            let mut seen = false;
            blocks.visit(face, i, j, &mut |block, is, js, _, leaf| {
                if leaf && block.has_lake() {
                    seen |= (js.0..=js.1).any(|y| (is.0..=is.1).any(|x| at(x, y).lake != NO_LAKE));
                }
                block.has_lake()
            });
            assert_eq!(seen, lake, "{face} {i:?} {j:?}");
        }
    }
}
