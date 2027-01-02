//! One tree's Voxels from the generator, asked only in the bricks near its shapes (#695).
//!
//! Work is cut into pieces of a fixed size and put back in piece order, so the answer is the same
//! with any number of threads.

use brick_store::{BrickCoord, Material, VoxelMask};
use planet_gen::planet::ProtoTree;

/// Shapes in one piece of work.
const SHAPES: usize = 256;
/// Bricks in one piece of work.
pub const BRICKS: usize = 64;

pub type Claims = Vec<(Material, VoxelMask)>;

/// The bricks that a tree can have Voxels in, each with the shapes that can reach it.
pub struct Near {
    /// Sorted by z, then y, then x.
    pub coords: Vec<[i32; 3]>,
    start: Vec<u32>,
    shapes: Vec<u32>,
}

fn key(c: [i32; 3]) -> [i32; 3] {
    [c[2], c[1], c[0]]
}

impl Near {
    pub fn of(&self, i: usize) -> &[u32] {
        &self.shapes[self.start[i] as usize..self.start[i + 1] as usize]
    }

    pub fn find(&self, c: [i32; 3]) -> Option<usize> {
        self.coords.binary_search_by_key(&key(c), |&c| key(c)).ok()
    }

    /// Pairs of a brick and a shape.
    pub fn pairs(&self) -> usize {
        self.shapes.len()
    }
}

pub fn near(tree: &ProtoTree, threads: usize) -> Near {
    let total = tree.shapes();
    let found = machine::par_pieces(total.div_ceil(SHAPES), threads, |p| {
        let mut out: Vec<([i32; 3], u32)> = Vec::new();
        let mut bricks = Vec::new();
        for k in p * SHAPES..((p + 1) * SHAPES).min(total) {
            bricks.clear();
            tree.shape_bricks(k, &mut bricks);
            out.extend(bricks.iter().map(|&c| (key(c), k as u32)));
        }
        out
    });
    let mut pairs: Vec<([i32; 3], u32)> = Vec::with_capacity(found.iter().map(Vec::len).sum());
    for f in found {
        pairs.extend(f);
    }
    // Each pair is there once, so the order is fully fixed.
    pairs.sort_unstable();
    let mut out = Near {
        coords: Vec::new(),
        start: Vec::new(),
        shapes: Vec::with_capacity(pairs.len()),
    };
    let mut last = None;
    for (k, shape) in pairs {
        if last != Some(k) {
            out.coords.push(key(k));
            out.start.push(out.shapes.len() as u32);
            last = Some(k);
        }
        out.shapes.push(shape);
    }
    out.start.push(out.shapes.len() as u32);
    out
}

/// What the tree alone puts in every brick near it: only the bricks with Voxels, in the order of
/// [`Near::coords`].
pub fn claim_all(tree: &ProtoTree, near: &Near, threads: usize) -> Vec<([i32; 3], Claims)> {
    machine::par_pieces(near.coords.len().div_ceil(BRICKS), threads, |p| {
        (p * BRICKS..((p + 1) * BRICKS).min(near.coords.len()))
            .filter_map(|i| {
                let c = near.coords[i];
                let made = tree.claim_near(BrickCoord(c), near.of(i), &[0; 8]);
                (!made.is_empty()).then_some((c, made))
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

pub fn voxels(claims: &[([i32; 3], Claims)]) -> u64 {
    claims
        .iter()
        .flat_map(|(_, c)| c)
        .map(|(_, m)| crate::grid::count(m))
        .sum()
}

pub fn hash(claims: &[([i32; 3], Claims)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
    for (c, claim) in claims {
        c.iter().for_each(|&v| add(v as u32 as u64));
        for (m, mask) in claim {
            add(u64::from(m.0));
            mask.iter().for_each(|&w| add(w));
        }
    }
    h
}

pub struct Compare {
    /// Bricks that the old method asked.
    pub asked: u64,
    pub old: u64,
    pub new: u64,
    pub differing_bricks: u64,
}

/// `claims` against the generator's own method, which asks every brick of the tree's cube. One
/// slab of bricks at a time, so the memory stays small for a giant.
pub fn compare(tree: &ProtoTree, claims: &[([i32; 3], Claims)], threads: usize) -> Compare {
    let (low, high) = tree.brick_bounds();
    let mut out = Compare {
        asked: 0,
        old: 0,
        new: voxels(claims),
        differing_bricks: 0,
    };
    let below = claims.partition_point(|(c, _)| c[2] < low[2]);
    let above = claims.len() - claims.partition_point(|(c, _)| c[2] <= high[2]);
    out.differing_bricks += (below + above) as u64;
    for z in low[2]..=high[2] {
        let coords: Vec<[i32; 3]> = (low[1]..=high[1])
            .flat_map(|y| (low[0]..=high[0]).map(move |x| [x, y, z]))
            .collect();
        out.asked += coords.len() as u64;
        let old = machine::par_map(&coords, BRICKS, threads, |&c| {
            tree.claim(BrickCoord(c), false)
        });
        let from = claims.partition_point(|(c, _)| c[2] < z);
        let to = claims.partition_point(|(c, _)| c[2] <= z);
        let mut new = claims[from..to].iter().peekable();
        for (c, made) in coords.iter().zip(old) {
            out.old += made.iter().map(|(_, m)| crate::grid::count(m)).sum::<u64>();
            let same = match new.peek() {
                Some((n, claim)) if n == c => {
                    let same = *claim == made;
                    new.next();
                    same
                }
                _ => made.is_empty(),
            };
            out.differing_bricks += u64::from(!same);
        }
        out.differing_bricks += new.count() as u64;
    }
    out
}
