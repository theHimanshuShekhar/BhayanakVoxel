//! PROTOTYPE (issue #172, Debris): throwaway access to one tree's Voxels and limbs, to measure
//! felling. Not for merging.

use super::*;
use brick_store::{BrickCoord, Material, VoxelMask};

/// `dead::LIP_OUT` and `tree::RELIEF_OUT`: how far the wood of a trunk can stand out past its
/// radius.
const LIP_OUT: f64 = 1.6;
const RELIEF_OUT: f64 = 1.9;
const ROUNDING: f64 = 0.01;

/// One grown tree, worked out again from the seed.
pub struct ProtoTree(Tree);

/// A limb of a tree's wood in world Voxels: a capsule whose radius goes from `ra` to `rb`.
pub struct ProtoLimb {
    pub a: [f64; 3],
    pub b: [f64; 3],
    pub ra: f64,
    pub rb: f64,
}

impl Planet {
    /// The tree (or giant) whose anchor is `anchor`, as the generator grows it.
    pub fn proto_tree(&self, giant: bool, anchor: [f64; 3]) -> Option<ProtoTree> {
        let layer = if giant { Layer::Giants } else { Layer::Trees };
        self.plants_in_box(layer, anchor.map(|c| c - 0.5), anchor.map(|c| c + 0.5))
            .iter()
            .flat_map(|cube| cube.iter())
            .find(|t| t.anchor == anchor)
            .map(|t| ProtoTree(t.clone()))
    }
}

impl ProtoTree {
    pub fn site(&self) -> PlantSite {
        self.0.site()
    }

    /// The bricks (lowest and highest coordinate) that the tree's bound touches.
    pub fn brick_bounds(&self) -> ([i32; 3], [i32; 3]) {
        let reach = self.0.bound + 2.0;
        (
            self.0.anchor.map(|c| ((c - reach) / 8.0).floor() as i32),
            self.0.anchor.map(|c| ((c + reach) / 8.0).floor() as i32),
        )
    }

    /// What this tree alone puts in the brick at `coord`: a mask of each Material. No terrain,
    /// neighbours or hanging vines. With `wood` the leaves are left out.
    pub fn claim(&self, coord: BrickCoord, wood: bool) -> Vec<(Material, VoxelMask)> {
        place::claim_plants(&[&self.0], &Samples::new(0, coord), [0; 8], [0; 8], wood)
    }

    /// How many shapes the tree is made of.
    pub fn shapes(&self) -> usize {
        self.0.prims.len()
    }

    /// Adds to `out` the bricks in which shape `k` can have a Voxel: never fewer than it has, and
    /// far fewer than the cube of [`ProtoTree::brick_bounds`] (#695).
    pub fn shape_bricks(&self, k: usize, out: &mut Vec<[i32; 3]>) {
        let t = &self.0;
        let prim = &t.prims[k];
        // A brick's samples are at `8c ..= 8c + 7` along each axis.
        let bricks = |low: [f64; 3], high: [f64; 3], out: &mut Vec<[i32; 3]>| {
            let first = low.map(|v| ((v - 7.0) / 8.0).ceil() as i32);
            let last = high.map(|v| (v / 8.0).floor() as i32);
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    for x in first[0]..=last[0] {
                        out.push([x, y, z]);
                    }
                }
            }
        };
        match prim.shape {
            Shape::Limb { a, ab, ra, rb, .. } | Shape::Snapped { a, ab, ra, rb } => {
                let (a, ab) = (a.map(f64::from), ab.map(f64::from));
                let mut reach = f64::from(ra).max(f64::from(rb)).max(0.5) + ROUNDING;
                if prim.trunk {
                    // The bark's relief, and the lip of a hollow.
                    reach += RELIEF_OUT + if t.hollow.is_some() { LIP_OUT } else { 0.0 };
                }
                let (from, to) = (t.world_of_local(a), t.world_of_local(plus(a, ab, 1.0)));
                let along = minus(to, from);
                let len2 = dot(along, along);
                let parts = (len2.sqrt() / 8.0).ceil().max(1.0) as usize;
                let mut near = Vec::new();
                for i in 0..parts {
                    let p = plus(from, along, i as f64 / parts as f64);
                    let q = plus(from, along, (i + 1) as f64 / parts as f64);
                    bricks(
                        std::array::from_fn(|a| p[a].min(q[a]) - reach),
                        std::array::from_fn(|a| p[a].max(q[a]) + reach),
                        &mut near,
                    );
                }
                near.sort_unstable();
                near.dedup();
                // The half diagonal of the box of a brick's samples.
                let half = 3.5 * 3f64.sqrt();
                out.extend(near.into_iter().filter(|c| {
                    let middle = c.map(|v| f64::from(v) * 8.0 + 3.5);
                    let s = if len2 > 0.0 {
                        (dot(minus(middle, from), along) / len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    distance(minus(middle, plus(from, along, s))) <= reach + half
                }));
            }
            Shape::Blob { c, r } => {
                let (c, mut r) = (c.map(f64::from), r.map(f64::from));
                if !prim.leaf {
                    r = r.map(|v| v.max(0.5));
                }
                let middle = t.world_of_local(c);
                let half: [f64; 3] = std::array::from_fn(|i| {
                    (0..3)
                        .map(|j| (t.frame[j][i] * r[j]) * (t.frame[j][i] * r[j]))
                        .sum::<f64>()
                        .sqrt()
                        + ROUNDING
                });
                bricks(
                    std::array::from_fn(|a| middle[a] - half[a]),
                    std::array::from_fn(|a| middle[a] + half[a]),
                    out,
                );
            }
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                let (base, height, mut radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                if !prim.leaf {
                    radius = radius.max(0.5);
                }
                let foot = t.world_of_local(base);
                let apex = t.world_of_local(plus(base, [0.0, 0.0, 1.0], height));
                let half: [f64; 3] = std::array::from_fn(|i| {
                    radius * (t.frame[0][i] * t.frame[0][i] + t.frame[1][i] * t.frame[1][i]).sqrt()
                        + ROUNDING
                });
                bricks(
                    std::array::from_fn(|a| (foot[a] - half[a]).min(apex[a] - ROUNDING)),
                    std::array::from_fn(|a| (foot[a] + half[a]).max(apex[a] + ROUNDING)),
                    out,
                );
            }
            Shape::Fin { .. } | Shape::Snag(_) => {
                let (c, r) = prim.sphere();
                let middle = t.world_of_local(c);
                let within = r + prim.margin(1.0);
                bricks(middle.map(|v| v - within), middle.map(|v| v + within), out);
            }
        }
    }

    /// [`ProtoTree::claim`] for a caller that knows the shapes that can be in the brick
    /// (`shapes`, in rising order, from [`ProtoTree::shape_bricks`]) and wants no answer for the
    /// Voxels in `skip`: each Voxel is the first shape's that has it, as the generator does it.
    pub fn claim_near(
        &self,
        coord: BrickCoord,
        shapes: &[u32],
        skip: &VoxelMask,
    ) -> Vec<(Material, VoxelMask)> {
        let tree = &self.0;
        let samples = Samples::new(0, coord);
        let size = samples.size;
        let reach = tree.bound + 1.5 * size;
        let range = |c: f64, margin: f64, a: usize| {
            let first = ((c - margin - samples.first[a]) / size).ceil();
            let last = ((c + margin - samples.first[a]) / size).floor();
            (first.max(0.0) as i32, last.clamp(-1.0, 7.0) as i32)
        };
        let bound = [0, 1, 2].map(|a| range(tree.anchor[a], reach, a));
        let mut claimed = [None; 512];
        for &k in shapes {
            let prim = &tree.prims[k as usize];
            let (local_c, r) = prim.sphere();
            let c = tree.world_of_local(local_c);
            let within = r + prim.margin(size);
            let [sx, sy, sz] = [0, 1, 2].map(|a| {
                let own = range(c[a], within, a);
                (own.0.max(bound[a].0), own.1.min(bound[a].1))
            });
            for z in sz.0..=sz.1 {
                for y in sy.0..=sy.1 {
                    for x in sx.0..=sx.1 {
                        let at = (x + 8 * y + 64 * z) as usize;
                        if claimed[at].is_some() || skip[at / 64] >> (at % 64) & 1 != 0 {
                            continue;
                        }
                        let p = samples.at([x as u8, y as u8, z as u8]);
                        let off = minus(p, c);
                        if dot(off, off) > within * within {
                            continue;
                        }
                        let d = minus(p, tree.anchor);
                        if dot(d, d) > reach * reach {
                            continue;
                        }
                        if tree.prim_has(prim, p, size) {
                            let material = tree.painted(prim, tree.local_of(p), p, size);
                            claimed[at] = Some((material, prim.leaf));
                        }
                    }
                }
            }
        }
        // Snow on a leaf asks what is above it.
        let mut live = Vec::new();
        if tree.snowy {
            let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
            tree.shapes_in(low, high, size, &mut live);
        }
        let mut masks = Vec::new();
        for (at, claim) in claimed.iter().enumerate() {
            let Some(claim) = *claim else { continue };
            let local = [(at & 7) as u8, (at >> 3 & 7) as u8, (at >> 6) as u8];
            let material = tree.with_snow(&live, samples.at(local), size, claim, &|_| false);
            add_mask(&mut masks, at, material);
        }
        masks
    }

    /// The limbs of its wood.
    pub fn limbs(&self) -> Vec<ProtoLimb> {
        let t = &self.0;
        t.prims
            .iter()
            .filter(|p| !p.leaf)
            .filter_map(|p| match p.shape {
                Shape::Limb { a, ab, ra, rb, .. } => {
                    let a = a.map(f64::from);
                    let b = std::array::from_fn(|i| a[i] + f64::from(ab[i]));
                    Some(ProtoLimb {
                        a: t.world_of_local(a),
                        b: t.world_of_local(b),
                        ra: f64::from(ra),
                        rb: f64::from(rb),
                    })
                }
                _ => None,
            })
            .collect()
    }
}
