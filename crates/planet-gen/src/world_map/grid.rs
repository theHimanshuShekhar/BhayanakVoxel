//! The graph of the world map's texels that the erosion and the routing run on (#291): every
//! texel and its eight neighbours over the whole cube, with no seam at the faces' edges.
//!
//! The four sides of a texel are [`step`](super::step)'s (`i - 1`, `i + 1`, `j - 1`, `j + 1`, across
//! a face's edge onto the adjacent face). The four diagonals are the neighbours of a texel in the
//! middle of a face, and not those of a texel on a face's outermost ring of texels: a diagonal
//! joins two texels that are both inside that ring, so the relation is symmetric (if `b` is a
//! neighbour of `a`, `a` is one of `b`'s, which the routing needs so that a texel's donors can be
//! found from its receiver) and a diagonal never has to be made across an edge or a cube corner.
//! The ring is one texel wide, along the 12 edges of the cube: its texels route on four
//! neighbours, so the channels that cross a seam are a little straighter than elsewhere.

use super::{join, split, step};

/// The index that is no texel.
pub(super) const NONE: u32 = u32::MAX;

/// The neighbours of the texels of a map of `size` texels a face.
#[derive(Clone, Copy, Debug)]
pub(super) struct Grid {
    pub size: u32,
    /// `Some(log2 size)` when the size is a power of two, which splits an index with shifts.
    shift: Option<u32>,
}

/// How far each of the eight slots is, as `1000 / distance` for the integer slope comparison: a
/// side is one texel away, a diagonal 1.414 (so a drop is worth 0.707 of a side's).
pub(super) const SLOPE_WEIGHT: [i64; 8] = [1000, 1000, 1000, 1000, 707, 707, 707, 707];

/// The offset of each slot in `(i, j)`, for the mean direction of the flow.
pub(super) const SLOT_OFFSET: [(f64, f64); 8] = [
    (-1.0, 0.0),
    (1.0, 0.0),
    (0.0, -1.0),
    (0.0, 1.0),
    (-0.707_106_781_186_547_5, -0.707_106_781_186_547_5),
    (0.707_106_781_186_547_5, -0.707_106_781_186_547_5),
    (-0.707_106_781_186_547_5, 0.707_106_781_186_547_5),
    (0.707_106_781_186_547_5, 0.707_106_781_186_547_5),
];

impl Grid {
    pub fn new(size: u32) -> Grid {
        assert!(size > 0);
        Grid {
            size,
            shift: size.is_power_of_two().then(|| size.trailing_zeros()),
        }
    }

    pub fn count(&self) -> usize {
        6 * (self.size as usize).pow(2)
    }

    /// `(face, i, j)` of a texel.
    #[inline]
    pub fn coords(&self, index: usize) -> (usize, usize, usize) {
        match self.shift {
            Some(shift) => {
                let mask = (1usize << shift) - 1;
                (index >> (2 * shift), index & mask, (index >> shift) & mask)
            }
            None => {
                let (face, i, j) = split(self.size, index);
                (face, i as usize, j as usize)
            }
        }
    }

    /// The eight neighbours of `index`: slots 0 to 3 are `i - 1`, `i + 1`, `j - 1` and `j + 1`,
    /// slots 4 to 7 the diagonals `(-1, -1)`, `(+1, -1)`, `(-1, +1)` and `(+1, +1)`. A slot that
    /// has no neighbour is [`NONE`].
    #[inline]
    pub fn neighbours(&self, index: usize) -> [u32; 8] {
        let (face, i, j) = self.coords(index);
        let width = self.size as usize;
        let last = width - 1;
        let mut out = [NONE; 8];
        if i > 0 && i < last && j > 0 && j < last {
            out[0] = (index - 1) as u32;
            out[1] = (index + 1) as u32;
            out[2] = (index - width) as u32;
            out[3] = (index + width) as u32;
            let (west, east) = (i > 1, i + 1 < last);
            let (north, south) = (j > 1, j + 1 < last);
            if west && north {
                out[4] = (index - width - 1) as u32;
            }
            if east && north {
                out[5] = (index - width + 1) as u32;
            }
            if west && south {
                out[6] = (index + width - 1) as u32;
            }
            if east && south {
                out[7] = (index + width + 1) as u32;
            }
        } else {
            for (side, slot) in out.iter_mut().enumerate().take(4) {
                let (f, a, b) = step(self.size, face, i as u32, j as u32, side);
                *slot = join(self.size, f, a, b) as u32;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_neighbours_are_symmetric_and_the_middle_of_a_face_has_eight() {
        for size in [4u32, 5, 16, 33] {
            let grid = Grid::new(size);
            let mut eight = 0;
            for index in 0..grid.count() {
                let around = grid.neighbours(index);
                eight += usize::from(around.iter().all(|&n| n != NONE));
                for &n in around.iter().filter(|&&n| n != NONE) {
                    assert_ne!(n as usize, index);
                    assert!(
                        grid.neighbours(n as usize).contains(&(index as u32)),
                        "size {size}: {index} has {n}, which does not have it"
                    );
                }
            }
            let inner = (size as usize).saturating_sub(4);
            assert_eq!(eight, 6 * inner * inner, "size {size}");
        }
    }

    #[test]
    fn coordinates_split_as_the_maps_do() {
        for size in [16u32, 20] {
            let grid = Grid::new(size);
            for index in (0..grid.count()).step_by(7) {
                let (face, i, j) = split(size, index);
                assert_eq!(grid.coords(index), (face, i as usize, j as usize));
            }
        }
    }
}
