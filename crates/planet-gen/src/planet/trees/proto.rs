//! PROTOTYPE (issue #172, Debris): throwaway access to one tree's Voxels and limbs, to measure
//! felling. Not for merging.

use super::*;
use brick_store::{BrickCoord, Material, VoxelMask};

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
