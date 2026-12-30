//! The emissive Voxels of a scene as lights both views sample directly (#54, #405, ADR 0005,
//! "Emissive Voxels"): a list of boxes, and a light tree over them, sampled by importance.
//!
//! An **emitter** is an axis-aligned box of Voxels of level 0 that are all one Material that gives
//! off light (`emissive_intensity` above 0): the emissive Voxels of a brick, merged greedily into as
//! few boxes as it takes, so that a lamp of 4 x 4 x 4 Voxels is one light and not 64. A point of
//! the box's surface is seen from a shaded point over a **solid angle**, and the shaders sample
//! that solid angle (`emitters.wgsl`) so that an emitter close to a surface cannot make a bright
//! speckle: the density of a direction is the same wherever in the solid angle it points.
//!
//! **The light tree (#405).** A bounded list of the eight nearest boxes per cell and its 26
//! neighbours reached only a few metres and lost the ninth lamp: a lamp beyond that was found only by
//! a bounce ray. The boxes are now built into a balanced binary bounding-volume tree, and a surface
//! importance-samples the tree: from the root, at every node it chooses a child in proportion to
//! the child's emitted power over its squared distance to the shaded point (its own area keeps a
//! close or enclosing node finite), and at the leaf it chooses a face and point over the box's solid
//! angle exactly as before. The tree reaches every emitter in the scene, in O(log N) node reads,
//! and its probability is exact, so `emitter_hit_pdf` multiplies the same probabilities down the
//! path to the box a bounce ray hit (multiple importance sampling stays unbiased, ADR 0005).
//!
//! **Building it.** The tree is a pure function of the boxes, so it is the same whatever thread builds
//! it and however many help: each node splits at the median of a total order, in pieces of a fixed
//! size (`build_tree`), and a parent's power and area are its children's sums. A scene of more than
//! [`INLINE_BOXES`] boxes is built off the frame thread from an [`EmitterSnapshot`] and swapped in
//! when it is done. Until then the views sample the tree before it, which stays unbiased: a lamp
//! that it lacks is found by bounce rays at full weight, and a sample towards a lamp that is gone
//! finds no Voxel of its Material and counts nothing.
//!
//! The scan reads the packed scene, level 0 only (a coarser level shows far Voxels at a size the
//! tree does not describe): the emissive Voxels of mixed bricks, bricks that are one Material, and
//! regions that are one Material. The number of boxes is the machine's budget
//! ([`EmitterBudget`]): when a scene has more, the boxes with the most power over squared distance to
//! the camera are kept, deterministically, and ranked again as the camera moves on.
//!
//! The buffer is one array of words, read by the shaders as `emitters` (keep the layout in step with
//! `emitters.wgsl`):
//!
//! | words                          | content                                                      |
//! |--------------------------------|--------------------------------------------------------------|
//! | 0                              | the root node's index (0)                                    |
//! | 1                              | the number of boxes                                          |
//! | 2                              | where the boxes start, in words                              |
//! | 3                              | the number of tree nodes                                     |
//! | 4 ..                           | the nodes, 10 words each: box min (3 x i32), box max (3 x i32), left child or leaf's box (u32), right child (`0xffffffff` for a leaf), power (f32 bits), area (f32 bits) |
//! | `nodes` ..                     | the boxes, 8 words each: its first Voxel (3 x i32), its Material, one past its last Voxel (3 x i32), and a pad |

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use crate::scene::{
    BRICK_HEADER_WORD, BRICK_PALETTE_WORD, REGION_FIRST_REF, REGION_VOXELS, REGION_WORDS,
    SOLID_FLAG, Scene, SceneUpdate, hash_region, header_bits, header_palette_len,
};

/// The words of a node in the tree.
pub const NODE_WORDS: usize = 10;
/// Words of a box in the buffer.
pub const BOX_WORDS: usize = 8;
/// The words before the nodes.
const HEADER_WORDS: usize = 4;
/// Right child of a leaf node.
const LEAF_FLAG: u32 = 0xffff_ffff;
/// The most boxes whose tree is built on the frame thread: well under a millisecond of it. A scene
/// of more is built beside it.
pub const INLINE_BOXES: usize = 4096;
/// Leaves of a subtree that one thread builds on its own: a fixed size, so that the work is cut the
/// same way whatever the machine.
const SUBTREE_LEAVES: usize = 2048;
/// Boxes, or nodes, that a thread takes at a time where each is a few instructions.
const PACK_PIECE: usize = 4096;
/// How far the camera moves, in Voxels (10 m), before a scene over its budget ranks its boxes
/// again: the boxes near enough for this to matter are kept either way.
const RANK_AGAIN_VOXELS: f64 = 200.0;

/// The most emitter boxes the light tree holds, sized from the machine's threads (#405), which is
/// what its builds cost: a floor that holds ten thousand emitters on the low end and a ceiling for a
/// big machine. The tree is 28 words a box (10 for each of two nodes, 8 for the box): 112 bytes,
/// 1.8 MiB at the floor and 14 MiB at the ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmitterBudget {
    pub boxes: usize,
}

impl EmitterBudget {
    /// The low end's budget (4 threads): 16 384 boxes, under 2 MiB.
    pub const FLOOR: EmitterBudget = EmitterBudget { boxes: 16_384 };
    /// The ceiling (16 threads and more): 131 072 boxes, 14 MiB.
    pub const CEILING: EmitterBudget = EmitterBudget { boxes: 131_072 };

    /// The budget for `profile`: the floor at 4 threads and fewer, the ceiling at 16 and more,
    /// in proportion between. Over it a machine drops the boxes that matter least to the camera,
    /// which bounce rays still find.
    pub fn for_machine(profile: &machine::Profile) -> EmitterBudget {
        let more = profile.threads.clamp(4, 16) - 4;
        let span = Self::CEILING.boxes - Self::FLOOR.boxes;
        EmitterBudget {
            boxes: Self::FLOOR.boxes + span * more / 12,
        }
    }
}

/// A box of Voxels of one Material that gives off light.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EmitterBox {
    /// The first Voxel, and one past the last, in Voxels of level 0.
    pub min: [i32; 3],
    pub max: [i32; 3],
    pub material: u16,
}

impl EmitterBox {
    fn centre2(&self) -> [i64; 3] {
        std::array::from_fn(|a| i64::from(self.min[a]) + i64::from(self.max[a]))
    }

    fn surface_area(&self) -> f32 {
        let s = [
            (self.max[0] - self.min[0]) as f32,
            (self.max[1] - self.min[1]) as f32,
            (self.max[2] - self.min[2]) as f32,
        ];
        2.0 * (s[0] * s[1] + s[1] * s[2] + s[2] * s[0])
    }
}

/// The emitters of a scene, packed for the GPU.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Emitters {
    /// The buffer's words (see the module's table).
    pub words: Vec<u32>,
    /// The boxes in it.
    pub boxes: usize,
    /// The light tree's nodes.
    pub nodes: usize,
}

/// One node of the light tree, before it is packed.
#[derive(Clone, Copy)]
struct TreeNode {
    min: [i32; 3],
    max: [i32; 3],
    left: u32,
    right: u32,
    power: f32,
    area: f32,
}

impl Emitters {
    /// No emitters: a buffer a shader can read, whose tree and boxes are empty.
    pub fn none() -> Self {
        Self {
            words: vec![0u32; 8],
            boxes: 0,
            nodes: 0,
        }
    }

    /// The emitters of `scene` (level 0), for the Materials whose emission weight in `emissive` is
    /// above 0, within the machine's budget.
    pub fn of(scene: &Scene, emissive: &[f32]) -> Self {
        EmitterIndex::scan(scene, emissive).emitters()
    }

    /// The buffer for `boxes`, each weighed by its own area (for tests and tools without a
    /// Material table).
    pub fn pack(boxes: &[EmitterBox]) -> Self {
        let weights = vec![1.0f32; boxes.len()];
        Self::pack_with_weights(
            boxes,
            &weights,
            EmitterBudget::for_machine(&machine::profile()),
            None,
        )
    }

    /// The buffer for `boxes` with their emission weights and `budget`, in the light tree. Over
    /// the budget the boxes kept are those with the most emitted power (weight times surface area)
    /// over their squared distance to `camera` (in Voxels of level 0), or with the most power if
    /// there is no camera yet.
    fn pack_with_weights(
        boxes: &[EmitterBox],
        weights: &[f32],
        budget: EmitterBudget,
        camera: Option<[f64; 3]>,
    ) -> Self {
        if boxes.is_empty() || budget.boxes == 0 {
            return Self::none();
        }
        let threads = machine::bulk_threads();
        let (boxes, weights) = keep_within(boxes, weights, budget, camera, threads);
        let nodes = build_tree(&boxes, &weights, threads);
        let boxes_base = HEADER_WORDS + nodes.len() * NODE_WORDS;
        let mut words = vec![0u32; boxes_base + boxes.len() * BOX_WORDS];
        words[0] = 0;
        words[1] = boxes.len() as u32;
        words[2] = boxes_base as u32;
        words[3] = nodes.len() as u32;
        let (node_words, box_words) = words[HEADER_WORDS..].split_at_mut(nodes.len() * NODE_WORDS);
        machine::par_chunks(
            node_words,
            PACK_PIECE * NODE_WORDS,
            threads,
            |from, chunk| {
                let first = from / NODE_WORDS;
                for (words, n) in chunk
                    .as_chunks_mut::<NODE_WORDS>()
                    .0
                    .iter_mut()
                    .zip(&nodes[first..])
                {
                    for a in 0..3 {
                        words[a] = n.min[a] as u32;
                        words[3 + a] = n.max[a] as u32;
                    }
                    words[6] = n.left;
                    words[7] = n.right;
                    words[8] = n.power.to_bits();
                    words[9] = n.area.to_bits();
                }
            },
        );
        machine::par_chunks(box_words, PACK_PIECE * BOX_WORDS, threads, |from, chunk| {
            let first = from / BOX_WORDS;
            for (words, b) in chunk
                .as_chunks_mut::<BOX_WORDS>()
                .0
                .iter_mut()
                .zip(&boxes[first..])
            {
                for a in 0..3 {
                    words[a] = b.min[a] as u32;
                    words[4 + a] = b.max[a] as u32;
                }
                words[3] = u32::from(b.material);
            }
        });
        Self {
            words,
            boxes: boxes.len(),
            nodes: nodes.len(),
        }
    }

    /// The boxes in the buffer, in order.
    pub fn boxes(&self) -> Vec<EmitterBox> {
        if self.boxes == 0 {
            return Vec::new();
        }
        let base = self.words[2] as usize;
        (0..self.boxes)
            .map(|i| {
                let at = base + i * BOX_WORDS;
                let w = &self.words[at..at + BOX_WORDS];
                EmitterBox {
                    min: [w[0] as i32, w[1] as i32, w[2] as i32],
                    max: [w[4] as i32, w[5] as i32, w[6] as i32],
                    material: w[3] as u16,
                }
            })
            .collect()
    }

    /// The tree's node count.
    pub fn tree_nodes(&self) -> usize {
        self.nodes
    }

    /// The tree's depth, in nodes from the root to the deepest leaf (0 for no box).
    pub fn tree_depth(&self) -> u32 {
        if self.nodes == 0 {
            return 0;
        }
        let mut max_depth = 0u32;
        let mut stack = vec![(0u32, 0u32)];
        while let Some((node, depth)) = stack.pop() {
            max_depth = max_depth.max(depth + 1);
            let at = HEADER_WORDS + node as usize * NODE_WORDS;
            let left = self.words[at + 6];
            let right = self.words[at + 7];
            if right != LEAF_FLAG {
                stack.push((left, depth + 1));
                stack.push((right, depth + 1));
            }
        }
        max_depth
    }

    /// Bytes of GPU memory the buffer takes.
    pub fn bytes(&self) -> usize {
        self.words.len() * 4
    }
}

/// The boxes and weights that the tree holds, in their order: all of them, or within `budget` those
/// that rank highest (see [`Emitters::pack_with_weights`]), ties broken by the box's fields and its
/// order, so the same boxes and camera give the same tree.
fn keep_within(
    boxes: &[EmitterBox],
    weights: &[f32],
    budget: EmitterBudget,
    camera: Option<[f64; 3]>,
    threads: usize,
) -> (Vec<EmitterBox>, Vec<f32>) {
    if boxes.len() <= budget.boxes {
        let weights = weights.iter().map(|w| w.max(0.0)).collect();
        return (boxes.to_vec(), weights);
    }
    let mut rank = vec![0.0f64; boxes.len()];
    machine::par_fill(&mut rank, PACK_PIECE, threads, |i| {
        let b = &boxes[i];
        let area = f64::from(b.surface_area());
        let power = f64::from(weights[i].max(0.0)) * area;
        match camera {
            None => power,
            // Its own area keeps a box that the camera is in or beside finite, as in the shaders.
            Some(camera) => {
                let squared: f64 = (0..3)
                    .map(|a| {
                        let below = f64::from(b.min[a]) - camera[a];
                        let above = camera[a] - f64::from(b.max[a]);
                        below.max(above).max(0.0).powi(2)
                    })
                    .sum();
                power / (squared + area)
            }
        }
    });
    let mut order: Vec<usize> = (0..boxes.len()).collect();
    order.select_nth_unstable_by(budget.boxes, |&a, &b| {
        rank[b]
            .total_cmp(&rank[a])
            .then_with(|| boxes[a].min.cmp(&boxes[b].min))
            .then_with(|| boxes[a].max.cmp(&boxes[b].max))
            .then_with(|| boxes[a].material.cmp(&boxes[b].material))
            .then_with(|| a.cmp(&b))
    });
    order.truncate(budget.boxes);
    order.sort_unstable();
    (
        order.iter().map(|&i| boxes[i]).collect(),
        order.iter().map(|&i| weights[i].max(0.0)).collect(),
    )
}

/// A subtree still to be built: the boxes under it, its nodes (`2 * ids.len() - 1` of them, in
/// pre-order) and the index of its root in the whole tree.
struct Subtree<'a> {
    ids: &'a mut [u32],
    nodes: &'a mut [TreeNode],
    at: u32,
}

/// The balanced binary tree over `boxes` (at least one), root first, in pre-order. The nodes above
/// [`SUBTREE_LEAVES`] leaves are split a level at a time, each level's on up to `threads` threads,
/// then each subtree below them is built by one thread; the tree does not depend on `threads`.
fn build_tree(boxes: &[EmitterBox], weights: &[f32], threads: usize) -> Vec<TreeNode> {
    let blank = TreeNode {
        min: [0; 3],
        max: [0; 3],
        left: 0,
        right: LEAF_FLAG,
        power: 0.0,
        area: 0.0,
    };
    let mut nodes = vec![blank; boxes.len() * 2 - 1];
    let mut ids: Vec<u32> = (0..boxes.len() as u32).collect();
    // The nodes split a level at a time: their power and area wait for their children's.
    let mut upper = Vec::new();
    {
        let mut level = vec![Subtree {
            ids: &mut ids,
            nodes: &mut nodes,
            at: 0,
        }];
        let mut lower = Vec::new();
        while !level.is_empty() {
            let mut splits = Vec::new();
            for tree in level.drain(..) {
                if tree.ids.len() <= SUBTREE_LEAVES {
                    lower.push(Some(tree));
                } else {
                    upper.push(tree.at as usize);
                    splits.push((Some(tree), None));
                }
            }
            machine::par_chunks(&mut splits, 1, threads, |_, slot| {
                slot[0].1 = slot[0]
                    .0
                    .take()
                    .and_then(|tree| split(boxes, weights, tree));
            });
            level = splits
                .into_iter()
                .filter_map(|(_, halves)| halves)
                .flatten()
                .collect();
        }
        machine::par_chunks(&mut lower, 1, threads, |_, slot| {
            if let Some(tree) = slot[0].take() {
                build_subtree(boxes, weights, tree);
            }
        });
    }
    // A child's index is past its parent's, so from the last to the first every child is done.
    upper.sort_unstable_by(|a, b| b.cmp(a));
    for at in upper {
        sum_children(&mut nodes, at, 0);
    }
    nodes
}

/// Sets the power and area of the node at `at` of the whole tree from its children's, where `nodes`
/// starts at the node `first`.
fn sum_children(nodes: &mut [TreeNode], at: usize, first: usize) {
    let node = nodes[at - first];
    let (left, right) = (
        nodes[node.left as usize - first],
        nodes[node.right as usize - first],
    );
    nodes[at - first].power = left.power + right.power;
    nodes[at - first].area = left.area + right.area;
}

/// Builds all of `tree` on this thread.
fn build_subtree(boxes: &[EmitterBox], weights: &[f32], tree: Subtree<'_>) {
    let Subtree { ids, nodes, at } = tree;
    let halves = split(
        boxes,
        weights,
        Subtree {
            ids,
            nodes: &mut *nodes,
            at,
        },
    );
    if let Some(halves) = halves {
        for half in halves {
            build_subtree(boxes, weights, half);
        }
        sum_children(nodes, at as usize, at as usize);
    }
}

/// Writes the root of `tree` and gives its two halves, split at the median along the longest axis
/// of its bounding box by the boxes' doubled centres and then their fields, a total order. A leaf
/// has none, and its power and area are written; a node's are its children's, made later.
fn split<'a>(boxes: &[EmitterBox], weights: &[f32], tree: Subtree<'a>) -> Option<[Subtree<'a>; 2]> {
    let Subtree { ids, nodes, at } = tree;
    let (root, rest) = nodes.split_first_mut()?;
    let mut min = [i32::MAX; 3];
    let mut max = [i32::MIN; 3];
    for &i in ids.iter() {
        let b = &boxes[i as usize];
        for a in 0..3 {
            min[a] = min[a].min(b.min[a]);
            max[a] = max[a].max(b.max[a]);
        }
    }
    if let [only] = *ids {
        let area = boxes[only as usize].surface_area();
        *root = TreeNode {
            min,
            max,
            left: only,
            right: LEAF_FLAG,
            power: weights[only as usize] * area,
            area,
        };
        return None;
    }
    let extent: [i64; 3] = std::array::from_fn(|a| i64::from(max[a]) - i64::from(min[a]));
    let axis = if extent[0] >= extent[1] && extent[0] >= extent[2] {
        0
    } else if extent[1] >= extent[2] {
        1
    } else {
        2
    };
    let mid = ids.len() / 2;
    ids.select_nth_unstable_by_key(mid, |&i| {
        let b = &boxes[i as usize];
        (b.centre2()[axis], b.min, b.max, b.material, i)
    });
    // The left half's `2 * mid - 1` nodes come after the root, then the right's.
    let right_at = at + 2 * mid as u32;
    *root = TreeNode {
        min,
        max,
        left: at + 1,
        right: right_at,
        power: 0.0,
        area: 0.0,
    };
    let (left_ids, right_ids) = ids.split_at_mut(mid);
    let (left_nodes, right_nodes) = rest.split_at_mut(2 * mid - 1);
    Some([
        Subtree {
            ids: left_ids,
            nodes: left_nodes,
            at: at + 1,
        },
        Subtree {
            ids: right_ids,
            nodes: right_nodes,
            at: right_at,
        },
    ])
}

/// The emitters of a scene's level 0 by region, kept from one update of the scene to the next, so
/// that an update rescans the regions it changed and not the whole scene (a streamed patch of the
/// Planet changes a few of them, an Edit one or two). The tree is built from the boxes only when
/// the boxes changed ([`EmitterIndex::emitters`]); its box count is the machine's budget
/// ([`EmitterBudget`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EmitterIndex {
    /// The boxes of each region of level 0 that has any, by the region's coordinate.
    by_region: BTreeMap<[i32; 3], Arc<[EmitterBox]>>,
    /// Each Material's emission weight (the brightest emitted channel), 0 for none.
    emissive: Arc<[f32]>,
    /// The most boxes the packed tree holds.
    budget: EmitterBudget,
}

/// What [`EmitterIndex::apply`] found changed in level 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    /// Whether any region's boxes are other than they were: the buffer is to be made again.
    pub emitters_changed: bool,
    /// The regions of level 0 whose records or bricks the update wrote.
    pub touched: Touched,
}

/// Which regions of level 0 an update wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Touched {
    Nothing,
    /// The regions from the first coordinate to the second, inclusive.
    Regions([i32; 3], [i32; 3]),
    /// The scene was made again: any of it.
    Everything,
}

impl Default for EmitterBudget {
    fn default() -> Self {
        Self::for_machine(&machine::profile())
    }
}

impl EmitterIndex {
    /// The emitters of all of level 0 of `scene`, within the machine's budget.
    pub fn scan(scene: &Scene, emissive: &[f32]) -> Self {
        Self::scan_with_budget(
            scene,
            emissive,
            EmitterBudget::for_machine(&machine::profile()),
        )
    }

    /// The emitters of all of level 0 of `scene`, with `budget`.
    pub fn scan_with_budget(scene: &Scene, emissive: &[f32], budget: EmitterBudget) -> Self {
        let mut index = Self {
            by_region: BTreeMap::new(),
            emissive: emissive.into(),
            budget,
        };
        let emits = |material: u32| emissive.get(material as usize).copied().unwrap_or(0.0) > 0.0;
        if emissive.iter().any(|&e| e > 0.0)
            && let Some(level) = scene.levels.first()
        {
            for slot in 0..=level.table_mask as usize {
                let at = (level.table_base as usize + slot) * 4;
                let entry = scene.table[at + 3] as usize;
                if entry == 0 {
                    continue;
                }
                let key = std::array::from_fn(|a| scene.table[at + a] as i32);
                let mut boxes = Vec::new();
                region_boxes(scene, key, entry - 1, &emits, &mut boxes);
                if !boxes.is_empty() {
                    index.by_region.insert(key, boxes.into());
                }
            }
        }
        index
    }

    /// Takes in what `update` changed in `scene`: rescans the regions of level 0 whose record it
    /// wrote, or whose bricks' references it wrote (a brick that changed has a new reference), and
    /// drops the regions the scene no longer has. The work is the table's slots, a few words a
    /// slot, and the regions it rescans; nothing of a region that did not change is read.
    pub fn apply(&mut self, scene: &Scene, emissive: &[f32], update: &SceneUpdate) -> Applied {
        if *self.emissive != *emissive {
            self.emissive = emissive.into();
        }
        let (written, refs, rewritten): (Vec<usize>, Vec<Range<usize>>, &[[i32; 3]]) = match update
        {
            SceneUpdate::Rebuilt => {
                let fresh = Self::scan_with_budget(scene, emissive, self.budget);
                let emitters_changed = fresh.by_region != self.by_region;
                *self = fresh;
                return Applied {
                    emitters_changed,
                    touched: Touched::Everything,
                };
            }
            SceneUpdate::Patched {
                regions,
                brick_refs_from,
                ..
            } => (
                regions.clone(),
                std::iter::once(*brick_refs_from..usize::MAX).collect(),
                &[],
            ),
            SceneUpdate::Rings(patch) => (
                patch.regions.clone(),
                patch.brick_refs.clone(),
                &patch.rewritten,
            ),
        };
        let mut written = written;
        written.sort_unstable();
        let emits = |material: u32| emissive.get(material as usize).copied().unwrap_or(0.0) > 0.0;
        let any_emissive = emissive.iter().any(|&e| e > 0.0);
        let mut touched: Option<([i32; 3], [i32; 3])> = None;
        let mut seen = 0usize;
        let mut rescanned: Vec<([i32; 3], Vec<EmitterBox>)> = Vec::new();
        if let Some(level) = scene.levels.first() {
            for slot in 0..=level.table_mask as usize {
                let at = (level.table_base as usize + slot) * 4;
                let entry = scene.table[at + 3] as usize;
                if entry == 0 {
                    continue;
                }
                let key: [i32; 3] = std::array::from_fn(|a| scene.table[at + a] as i32);
                if self.by_region.contains_key(&key) {
                    seen += 1;
                }
                let record = &scene.regions[(entry - 1) * REGION_WORDS..][..REGION_WORDS];
                let first = record[REGION_FIRST_REF];
                let mut changed = written.binary_search(&(entry - 1)).is_ok()
                    || rewritten.binary_search(&key).is_ok();
                if !changed && first & SOLID_FLAG == 0 {
                    let count = record[..16].iter().map(|w| w.count_ones()).sum::<u32>() as usize;
                    let first = first as usize;
                    let next = refs.partition_point(|r| r.end <= first);
                    changed = refs.get(next).is_some_and(|r| r.start < first + count);
                }
                if !changed {
                    continue;
                }
                touched = Some(match touched {
                    None => (key, key),
                    Some((lo, hi)) => (
                        std::array::from_fn(|a| lo[a].min(key[a])),
                        std::array::from_fn(|a| hi[a].max(key[a])),
                    ),
                });
                if any_emissive {
                    let mut boxes = Vec::new();
                    region_boxes(scene, key, entry - 1, &emits, &mut boxes);
                    rescanned.push((key, boxes));
                }
            }
        }
        // Regions the index has and the scene's table no longer does.
        let mut moved: Vec<[i32; 3]> = Vec::new();
        if seen != self.by_region.len() {
            let present = |key: [i32; 3]| {
                scene.levels.first().is_some_and(|level| {
                    let mask = level.table_mask as usize;
                    let mut slot = hash_region(key) as usize & mask;
                    for _ in 0..=mask {
                        let at = (level.table_base as usize + slot) * 4;
                        if scene.table[at + 3] == 0 {
                            return false;
                        }
                        if (0..3).all(|a| scene.table[at + a] as i32 == key[a]) {
                            return true;
                        }
                        slot = (slot + 1) & mask;
                    }
                    false
                })
            };
            moved = self
                .by_region
                .keys()
                .copied()
                .filter(|&k| !present(k))
                .collect();
        }
        let mut dirty = false;
        for key in moved {
            self.by_region.remove(&key);
            dirty = true;
        }
        for (key, boxes) in rescanned {
            let before = self.by_region.get(&key);
            if before.map(|b| &b[..]).unwrap_or(&[]) == boxes.as_slice() {
                continue;
            }
            if boxes.is_empty() {
                self.by_region.remove(&key);
            } else {
                self.by_region.insert(key, boxes.into());
            }
            dirty = true;
        }
        Applied {
            emitters_changed: dirty,
            touched: touched.map_or(Touched::Nothing, |(lo, hi)| Touched::Regions(lo, hi)),
        }
    }

    /// The number of boxes of all the regions.
    pub fn boxes(&self) -> usize {
        self.by_region.values().map(|r| r.len()).sum()
    }

    /// The most boxes the packed tree holds.
    pub fn budget(&self) -> EmitterBudget {
        self.budget
    }

    /// The boxes as they are now, to build the buffer from, here or on another thread. It holds a
    /// reference to each region's boxes, not a copy of them.
    pub fn snapshot(&self) -> EmitterSnapshot {
        EmitterSnapshot {
            regions: self.by_region.values().cloned().collect(),
            emissive: self.emissive.clone(),
            budget: self.budget,
        }
    }

    /// The buffer of the boxes and their light tree, with no camera to rank by (see
    /// [`EmitterSnapshot::build`]).
    pub fn emitters(&self) -> Emitters {
        self.snapshot().build(None)
    }
}

/// The boxes of an [`EmitterIndex`] at one moment.
#[derive(Clone, Debug)]
pub struct EmitterSnapshot {
    regions: Vec<Arc<[EmitterBox]>>,
    emissive: Arc<[f32]>,
    budget: EmitterBudget,
}

impl EmitterSnapshot {
    /// The number of boxes, before the budget.
    pub fn boxes(&self) -> usize {
        self.regions.iter().map(|r| r.len()).sum()
    }

    /// The buffer of the boxes and their light tree: at most the budget's boxes, those that matter
    /// most seen from `camera` (in Voxels of level 0; the strongest without one), packed in region
    /// order. A box's number is its place in that order, so the tree's leaves point at it directly.
    pub fn build(&self, camera: Option<[f64; 3]>) -> Emitters {
        let mut boxes = Vec::with_capacity(self.boxes());
        let mut weights = Vec::with_capacity(boxes.capacity());
        for region in &self.regions {
            for b in region.iter() {
                let w = self
                    .emissive
                    .get(usize::from(b.material))
                    .copied()
                    .unwrap_or(0.0)
                    .max(0.0);
                if w > 0.0 {
                    boxes.push(*b);
                    weights.push(w);
                }
            }
        }
        Emitters::pack_with_weights(&boxes, &weights, self.budget, camera)
    }
}

/// Whether a scene over its budget, ranked from `ranked_from` (`None`: by power alone), is to be
/// ranked again now that the camera is at `camera`.
pub(crate) fn rank_again(ranked_from: Option<[f64; 3]>, camera: [f64; 3]) -> bool {
    ranked_from.is_none_or(|from| {
        (0..3).map(|a| (camera[a] - from[a]).powi(2)).sum::<f64>() > RANK_AGAIN_VOXELS.powi(2)
    })
}

/// The emitter boxes of the region of level 0 at `key`, whose record is number `record` (from 0).
fn region_boxes(
    scene: &Scene,
    key: [i32; 3],
    record: usize,
    emits: &impl Fn(u32) -> bool,
    boxes: &mut Vec<EmitterBox>,
) {
    let record = &scene.regions[record * REGION_WORDS..][..REGION_WORDS];
    let first_ref = record[REGION_FIRST_REF];
    if first_ref & SOLID_FLAG != 0 {
        // A region that is one Material throughout.
        if emits(first_ref & 0xffff) {
            let min = key.map(|k| k * REGION_VOXELS);
            boxes.push(EmitterBox {
                min,
                max: min.map(|m| m + REGION_VOXELS),
                material: (first_ref & 0xffff) as u16,
            });
        }
        return;
    }
    let mut rank = 0usize;
    for bit in 0..512usize {
        if record[bit / 32] >> (bit % 32) & 1 == 0 {
            continue;
        }
        let entry = scene.brick_refs[first_ref as usize + rank];
        rank += 1;
        let brick: [i32; 3] = [
            key[0] * 8 + (bit & 7) as i32,
            key[1] * 8 + (bit >> 3 & 7) as i32,
            key[2] * 8 + (bit >> 6) as i32,
        ];
        let origin = brick.map(|b| b * 8);
        if entry & SOLID_FLAG != 0 {
            if emits(entry & 0xffff) {
                boxes.push(EmitterBox {
                    min: origin,
                    max: origin.map(|o| o + 8),
                    material: (entry & 0xffff) as u16,
                });
            }
        } else {
            brick_boxes(scene, entry as usize, origin, emits, boxes);
        }
    }
}

/// The emitter boxes of the mixed brick at word `at` of `bricks`, whose first Voxel is `origin`.
fn brick_boxes(
    scene: &Scene,
    at: usize,
    origin: [i32; 3],
    emits: &impl Fn(u32) -> bool,
    out: &mut Vec<EmitterBox>,
) {
    let bricks = &scene.bricks;
    let header = bricks[at + BRICK_HEADER_WORD];
    let (bits, palette_len) = (header_bits(header), header_palette_len(header));
    let palette = at + BRICK_PALETTE_WORD;
    // Most bricks have no emissive Material in their palette: that is all that is read of them.
    let palette_emits =
        (0..palette_len).any(|i| emits((bricks[palette + i / 2] >> ((i % 2) * 16)) & 0xffff));
    if !palette_emits {
        return;
    }
    let indices = palette + palette_len.div_ceil(2);
    // The emitting Voxel's Material, by bit, or 0 where there is none (no Material is 0 and emits
    // by accident: a Voxel's id 0 is air in the occupancy).
    let mut grid = [0u32; 512];
    let mut rank = 0usize;
    for (bit, cell) in grid.iter_mut().enumerate() {
        if bricks[at + bit / 32] >> (bit % 32) & 1 == 0 {
            continue;
        }
        // A brick of one palette entry has no indices; otherwise the indices cover the set
        // Voxels only, in mask order.
        let index = if palette_len == 1 {
            0
        } else {
            let position = rank * bits as usize;
            (bricks[indices + position / 32] >> (position % 32)) & ((1 << bits) - 1)
        };
        rank += 1;
        let material = (bricks[palette + (index / 2) as usize] >> ((index % 2) * 16)) & 0xffff;
        if emits(material) {
            *cell = material + 1;
        }
    }
    // Greedy boxes: from the first Voxel not yet in one (z, then y, then x), as far along x as the
    // Material goes, then as far along y and z as every row of it does.
    for start in 0..512usize {
        if grid[start] == 0 {
            continue;
        }
        let material = grid[start];
        let (x, y, z) = (start & 7, start >> 3 & 7, start >> 6);
        let same = |x: usize, y: usize, z: usize| grid[x | y << 3 | z << 6] == material;
        let mut dx = 1;
        while x + dx < 8 && same(x + dx, y, z) {
            dx += 1;
        }
        let mut dy = 1;
        while y + dy < 8 && (x..x + dx).all(|i| same(i, y + dy, z)) {
            dy += 1;
        }
        let mut dz = 1;
        while z + dz < 8 && (y..y + dy).all(|j| (x..x + dx).all(|i| same(i, j, z + dz))) {
            dz += 1;
        }
        for k in z..z + dz {
            for j in y..y + dy {
                for i in x..x + dx {
                    grid[i | j << 3 | k << 6] = 0;
                }
            }
        }
        let first = [
            origin[0] + x as i32,
            origin[1] + y as i32,
            origin[2] + z as i32,
        ];
        out.push(EmitterBox {
            min: first,
            max: [
                first[0] + dx as i32,
                first[1] + dy as i32,
                first[2] + dz as i32,
            ],
            material: (material - 1) as u16,
        });
    }
}

/// Which Materials of `table` give off light, and how strongly: each emissive Material's brightest
/// emitted channel (`emissive * emissive_intensity`), 0 for one that gives off none. The light tree
/// weighs its boxes by it.
pub fn emissive_materials(table: &materials::MaterialTable) -> Vec<f32> {
    let len = table.defs().last().map_or(0, |d| usize::from(d.id) + 1);
    let mut emissive = vec![0.0f32; len];
    for d in table.defs() {
        let strongest = d
            .emissive
            .iter()
            .map(|&c| c * d.emissive_intensity)
            .fold(0.0f32, f32::max);
        if strongest > 0.0 {
            emissive[usize::from(d.id)] = strongest;
        }
    }
    emissive
}

#[cfg(test)]
mod tests {
    use brick_store::{BrickStore, Material, VoxelCoord};

    use super::*;

    const LAMP: Material = Material(7);
    const ROCK: Material = Material(1);

    fn emissive() -> Vec<f32> {
        let mut e = vec![0.0f32; 8];
        e[7] = 1.0;
        e
    }

    fn scene_of(voxels: &[([i32; 3], Material)]) -> Scene {
        let mut store = BrickStore::new();
        for &(at, material) in voxels {
            store.set(VoxelCoord(at), Some(material));
        }
        Scene::new(&store, None)
    }

    fn cube(first: [i32; 3], size: i32, material: Material) -> Vec<([i32; 3], Material)> {
        let mut out = Vec::new();
        for x in 0..size {
            for y in 0..size {
                for z in 0..size {
                    out.push(([first[0] + x, first[1] + y, first[2] + z], material));
                }
            }
        }
        out
    }

    #[test]
    fn a_lamp_of_four_voxels_a_side_is_one_box() {
        let scene = scene_of(&cube([3, 3, 3], 4, LAMP));
        let emitters = Emitters::of(&scene, &emissive());
        assert_eq!(
            emitters.boxes(),
            [EmitterBox {
                min: [3, 3, 3],
                max: [7, 7, 7],
                material: 7
            }]
        );
        assert_eq!(emitters.tree_nodes(), 1);
        assert_eq!(emitters.tree_depth(), 1);
    }

    #[test]
    fn a_lamp_across_two_bricks_is_a_box_in_each_and_rock_makes_none() {
        let mut voxels = cube([6, 2, 2], 4, LAMP);
        voxels.extend(cube([0, 20, 0], 3, ROCK));
        let emitters = Emitters::of(&scene_of(&voxels), &emissive());
        let boxes = emitters.boxes();
        assert_eq!(boxes.len(), 2, "{boxes:?}");
        let volume: i32 = boxes
            .iter()
            .map(|b| (0..3).map(|a| b.max[a] - b.min[a]).product::<i32>())
            .sum();
        assert_eq!(volume, 64);
        assert!(boxes.iter().all(|b| b.material == 7));
    }

    #[test]
    fn an_l_shape_is_a_partition_into_boxes() {
        let mut voxels = cube([0, 0, 0], 3, LAMP);
        voxels.extend(cube([3, 0, 0], 1, LAMP));
        voxels.retain(|&(at, _)| !(at[1] > 0 && at[0] < 2));
        let emitters = Emitters::of(&scene_of(&voxels), &emissive());
        let boxes = emitters.boxes();
        let volume: i32 = boxes
            .iter()
            .map(|b| (0..3).map(|a| b.max[a] - b.min[a]).product::<i32>())
            .sum();
        assert_eq!(volume as usize, voxels.len());
        // None overlap.
        for (i, a) in boxes.iter().enumerate() {
            for b in &boxes[i + 1..] {
                assert!(
                    (0..3).any(|k| a.max[k] <= b.min[k] || b.max[k] <= a.min[k]),
                    "{a:?} overlaps {b:?}"
                );
            }
        }
    }

    #[test]
    fn no_emissive_material_and_no_scene_make_an_empty_buffer_a_shader_can_read() {
        assert_eq!(
            Emitters::of(&Scene::default(), &emissive()),
            Emitters::none()
        );
        let none = Emitters::of(&scene_of(&cube([0, 0, 0], 4, LAMP)), &[0.0; 8]);
        assert_eq!(none, Emitters::none());
        assert_eq!(none.boxes, 0);
        assert_eq!(none.nodes, 0);
        assert!(none.words.len() >= 8);
    }

    #[test]
    fn the_same_scene_gives_the_same_buffer() {
        let voxels = cube([5, 5, 5], 3, LAMP);
        let a = Emitters::of(&scene_of(&voxels), &emissive());
        let b = Emitters::of(&scene_of(&voxels), &emissive());
        assert_eq!(a, b);
    }

    #[test]
    fn the_tree_holds_every_box_in_a_balanced_binary_tree_and_reaches_far_apart_boxes() {
        // Boxes a hundred cells apart: the old per-cell lists reached only three cells, the tree
        // has every one of them in one structure.
        let boxes: Vec<EmitterBox> = (0..64)
            .map(|i| EmitterBox {
                min: [i * 640, 10, 10],
                max: [i * 640 + 4, 14, 14],
                material: 7,
            })
            .collect();
        let emitters = Emitters::pack(&boxes);
        assert_eq!(emitters.boxes, boxes.len());
        assert_eq!(emitters.tree_nodes(), 2 * boxes.len() - 1);
        // The root's bounding box covers every box, and the tree is balanced.
        let root_min = [
            emitters.words[4] as i32,
            emitters.words[5] as i32,
            emitters.words[6] as i32,
        ];
        let root_max = [
            emitters.words[7] as i32,
            emitters.words[8] as i32,
            emitters.words[9] as i32,
        ];
        assert_eq!(root_min, [0, 10, 10]);
        assert_eq!(root_max, [63 * 640 + 4, 14, 14]);
        assert!(
            emitters.tree_depth() <= (boxes.len() as f32).log2().ceil() as u32 + 1,
            "depth {}",
            emitters.tree_depth()
        );
        assert_eq!(emitters.boxes(), boxes);
        assert_eq!(emitters.bytes(), emitters.words.len() * 4);
    }

    #[test]
    fn the_budget_comes_from_the_machines_threads_with_a_floor_and_a_ceiling() {
        let of = |threads| {
            EmitterBudget::for_machine(&machine::Profile {
                threads,
                memory: 64 * machine::GIB,
                video_memory: None,
                ray_queries: true,
            })
        };
        let low = EmitterBudget::for_machine(&machine::Profile::LOW_END);
        assert_eq!(low, EmitterBudget::FLOOR);
        assert!(low.boxes >= 10_000, "the floor fits ten thousand emitters");
        for threads in [1, 2, 4] {
            assert_eq!(of(threads), EmitterBudget::FLOOR, "{threads} threads");
        }
        for threads in [16, 32, 128] {
            assert_eq!(of(threads), EmitterBudget::CEILING, "{threads} threads");
        }
        for threads in 4..16 {
            assert!(of(threads).boxes < of(threads + 1).boxes, "{threads}");
        }
        // A big machine held to the low-end profile is the floor.
        let big = machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: Some(24 * machine::GIB),
            ray_queries: true,
        };
        assert_eq!(
            EmitterBudget::for_machine(&big.limited_to(machine::Profile::LOW_END)),
            EmitterBudget::FLOOR
        );
        // Both ends build and hold what they say, deterministically, in the tree's depth limit.
        for budget in [EmitterBudget::FLOOR, EmitterBudget::CEILING] {
            let n = budget.boxes + 100;
            let (boxes, weights) = lamp_field(n);
            let a = Emitters::pack_with_weights(&boxes, &weights, budget, None);
            let b = Emitters::pack_with_weights(&boxes, &weights, budget, None);
            assert_eq!(a, b);
            assert_eq!(a.boxes, budgets_keep(n, budget));
            assert!(a.tree_depth() <= 32);
        }
    }

    /// `n` one-Voxel lamps of uneven strength on a grid, in an order that is not the grid's.
    fn lamp_field(n: usize) -> (Vec<EmitterBox>, Vec<f32>) {
        let boxes = (0..n)
            .map(|i| {
                let k = (i as u64 * 2_654_435_761 % 1_000_003) as i32;
                let min = [k % 1009 * 10, i as i32 % 31 * 10, k / 1009 * 10];
                EmitterBox {
                    min,
                    max: min.map(|m| m + 1),
                    material: 7,
                }
            })
            .collect();
        let weights = (0..n).map(|i| 1.0 + (i % 13) as f32 * 0.37).collect();
        (boxes, weights)
    }

    #[test]
    fn the_tree_is_the_same_at_1_4_and_all_threads() {
        // Enough leaves for the levels split across threads and the subtrees below them, and over
        // the budget, so that the ranking is cut too.
        let (boxes, weights) = lamp_field(20_000);
        let budget = EmitterBudget { boxes: 17_000 };
        let camera = Some([5000.0, 100.0, 400.0]);
        let build = || Emitters::pack_with_weights(&boxes, &weights, budget, camera);
        let all = build();
        // `all` above is the machine's own count: not done again.
        for cores in [1, 4].into_iter().filter(|&c| c != machine::threads()) {
            assert_eq!(machine::with_cores(cores, build), all, "{cores} threads");
        }
    }

    #[test]
    fn every_node_of_the_tree_is_its_childrens_sum_and_holds_their_boxes() {
        let (boxes, weights) = lamp_field(3 * SUBTREE_LEAVES + 5);
        let nodes = build_tree(&boxes, &weights, 4);
        let mut leaves = vec![0; boxes.len()];
        for node in &nodes {
            if node.right == LEAF_FLAG {
                leaves[node.left as usize] += 1;
                continue;
            }
            let (l, r) = (nodes[node.left as usize], nodes[node.right as usize]);
            assert_eq!(node.power, l.power + r.power);
            assert_eq!(node.area, l.area + r.area);
            for a in 0..3 {
                assert_eq!(node.min[a], l.min[a].min(r.min[a]));
                assert_eq!(node.max[a], l.max[a].max(r.max[a]));
            }
        }
        assert!(leaves.iter().all(|&n| n == 1), "a box is one leaf");
    }

    #[test]
    fn over_the_budget_a_near_lamp_outranks_a_stronger_one_far_off() {
        // Two lamps of one size: the far one a hundred times the stronger, a thousand times as far.
        let lamp = |x: i32| EmitterBox {
            min: [x, 0, 0],
            max: [x + 4, 4, 4],
            material: 7,
        };
        let boxes = [lamp(100), lamp(100_000)];
        let weights = [1.0, 100.0];
        let one = EmitterBudget { boxes: 1 };
        let kept = |camera| Emitters::pack_with_weights(&boxes, &weights, one, camera).boxes();
        assert_eq!(kept(None), [boxes[1]], "without a camera, the strongest");
        assert_eq!(kept(Some([0.0; 3])), [boxes[0]]);
        assert_eq!(kept(Some([100_000.0, 0.0, 0.0])), [boxes[1]]);
    }

    #[test]
    fn a_camera_ranks_again_only_when_it_has_moved_on() {
        assert!(rank_again(None, [0.0; 3]));
        assert!(!rank_again(Some([0.0; 3]), [RANK_AGAIN_VOXELS, 0.0, 0.0]));
        assert!(rank_again(
            Some([0.0; 3]),
            [RANK_AGAIN_VOXELS + 1.0, 0.0, 0.0]
        ));
    }

    /// Runs the shaders' `sample_emitter` with every number that the first of its four can be (2^24
    /// of them, as `unit_f32` makes them) from one point over `emitters`, and returns for each box
    /// how many of them chose it and the probability the sample reported for it.
    fn descend_every_number(emitters: &Emitters) -> (Vec<u32>, Vec<f32>) {
        use wgpu::util::DeviceExt;

        let (_adapter, device, queue) =
            crate::request_gpu(crate::shared_instance(), None, true).unwrap();
        let n = emitters.boxes;
        let source = [
            include_str!("shaders/trace.wgsl"),
            include_str!("shaders/common.wgsl"),
            include_str!("shaders/sampling.wgsl"),
            include_str!("shaders/emitters.wgsl"),
            "
@group(0) @binding(0) var<storage, read_write> out: array<atomic<u32>>;

@compute @workgroup_size(64)
fn probe(@builtin(global_invocation_id) id: vec3<u32>) {
    let t = id.x + id.y * 4096u * 64u;
    var at: Ray;
    at.cell = vec3<i32>(40, 30, 40);
    at.origin = vec3<f32>(0.5);
    let s = sample_emitter(at, vec3<i32>(40, 29, 40), vec4<f32>(f32(t) / 16777216.0, 0.5, 0.5, 0.5));
    if s.pdf <= 0.0 {
        return;
    }
    atomicAdd(&out[s.box * 2u], 1u);
    let angles = box_solid_angles(vec3<f32>(at.cell - emitter_box(s.box).lo) + at.origin, emitter_box(s.box));
    atomicStore(&out[s.box * 2u + 1u], bitcast<u32>(s.pdf * (angles.x + angles.y + angles.z)));
}
",
        ]
        .join("\n");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("emitter probe"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("emitter probe"),
            layout: None,
            module: &module,
            entry_point: Some("probe"),
            compilation_options: Default::default(),
            cache: None,
        });
        // Every Material gives off one light and is known (see `common.wgsl`'s records).
        let mut record = [[0.0f32; 4]; 4];
        record[2] = [1.0, 1.0, 1.0, 0.0];
        record[3] = [0.0, 0.0, 1.0, 0.0];
        let materials = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&[record; 8]),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&emitters.words),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let size = (n * 8) as u64;
        let out = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        let group = |index, entries: &[wgpu::BindGroupEntry]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(index),
                entries,
            })
        };
        let outputs = group(0, &[entry(0, &out)]);
        let inputs = group(
            1,
            &[
                entry(4, &materials),
                entry(crate::tracer::EMITTERS_BINDING, &buffer),
            ],
        );
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default()); // untimed
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &outputs, &[]);
            pass.set_bind_group(1, &inputs, &[]);
            pass.dispatch_workgroups(4096, 64, 1);
        }
        let bytes = crate::read_buffer(&device, &queue, encoder, &out, size);
        let words: &[u32] = bytemuck::cast_slice(&bytes);
        (
            words.chunks(2).map(|w| w[0]).collect(),
            words.chunks(2).map(|w| f32::from_bits(w[1])).collect(),
        )
    }

    #[test]
    fn a_lamps_share_of_the_samples_is_the_probability_the_sample_reports() {
        // Lamps of two sizes scattered under one point, near and far, so that the tree is deep and
        // its choices are uneven.
        let boxes: Vec<EmitterBox> = (0..256)
            .map(|i: i32| {
                let min = [
                    (i * 37) % 97 * (1 + i % 3),
                    i % 5,
                    (i * 53) % 89 * (1 + i % 4),
                ];
                EmitterBox {
                    min,
                    max: min.map(|m| m + 1 + i % 2 * 3),
                    material: 7,
                }
            })
            .collect();
        let (shares, probabilities) = descend_every_number(&Emitters::pack(&boxes));
        let numbers = f64::from(1u32 << 24);
        let total: f64 = probabilities.iter().map(|&p| f64::from(p)).sum();
        assert!(
            (total - 1.0).abs() < 1e-4,
            "the probabilities sum to {total}"
        );
        let mut worst = 0.0f64;
        let mut apart = 0.0f64;
        for (i, (&count, &p)) in shares.iter().zip(&probabilities).enumerate() {
            let (share, p) = (f64::from(count) / numbers, f64::from(p));
            assert!(count > 0, "box {i} is never chosen");
            worst = worst.max((share - p).abs() / p);
            apart += (share - p).abs();
        }
        eprintln!("shares against probabilities: {apart:.2e} apart in all, {worst:.2e} at worst");
        // A sampler that draws each level's choice from the same number again (#448's review) is
        // several per cent off on some lamps.
        assert!(worst < 2e-3, "a lamp's share is {worst} of it off");
        assert!(apart < 1e-4, "{apart} apart");
    }

    /// The build's time at both ends of the budget, at one thread and at all of them: run by name,
    /// in release, on an idle machine.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn time_the_build() {
        for n in [1_024, 4_096, 10_000, 16_384, 131_072] {
            let (boxes, weights) = lamp_field(n);
            for cores in machine::thread_counts([1, 4, machine::threads()]) {
                let mut best = f64::MAX;
                for _ in 0..7 {
                    let started = std::time::Instant::now();
                    let built = machine::with_cores(cores, || {
                        Emitters::pack_with_weights(&boxes, &weights, EmitterBudget::CEILING, None)
                    });
                    best = best.min(started.elapsed().as_secs_f64() * 1000.0);
                    assert_eq!(built.boxes, n);
                }
                eprintln!("{n} boxes, {cores} threads: {best:.2} ms");
            }
        }
    }

    fn budgets_keep(n: usize, budget: EmitterBudget) -> usize {
        n.min(budget.boxes)
    }

    #[test]
    fn a_scene_of_ten_thousand_emitters_fits_the_low_end_and_keeps_the_strongest() {
        // Ten thousand boxes in a row: the low-end floor holds all of them, and a smaller budget
        // keeps the strongest deterministically.
        let boxes: Vec<EmitterBox> = (0..10_000)
            .map(|i| EmitterBox {
                min: [i * 4, 0, 0],
                max: [i * 4 + 1, 1, 1],
                material: 2,
            })
            .collect();
        let weights: Vec<f32> = (0..10_000).map(|i| (i + 1) as f32).collect();
        let started = std::time::Instant::now();
        let full = Emitters::pack_with_weights(&boxes, &weights, EmitterBudget::FLOOR, None);
        eprintln!(
            "10 000 boxes: tree of {} nodes in {:.2} ms, {} bytes",
            full.nodes,
            started.elapsed().as_secs_f64() * 1000.0,
            full.bytes()
        );
        assert_eq!(full.boxes, 10_000);
        assert_eq!(full.tree_nodes(), 19_999);
        assert!(full.tree_depth() <= 15, "depth {}", full.tree_depth());
        assert!(full.bytes() <= 2 * machine::MIB as usize);
        let small =
            Emitters::pack_with_weights(&boxes, &weights, EmitterBudget { boxes: 128 }, None);
        assert_eq!(small.boxes, 128);
        let kept = small.boxes();
        // The strongest boxes (highest index) are kept, in region order.
        assert!(
            kept.iter().all(|b| b.min[0] >= 9_872 * 4),
            "{:?}",
            &kept[..3]
        );
        assert!(kept.windows(2).all(|w| w[0].min[0] < w[1].min[0]));
    }

    /// An update through the index and a scan of all of level 0 agree, whatever the edits were.
    fn edit_and_check(
        store: &mut BrickStore,
        scene: &mut Scene,
        index: &mut EmitterIndex,
        edits: &[([i32; 3], Option<Material>)],
    ) -> Applied {
        let mut changed = std::collections::BTreeSet::new();
        for &(at, material) in edits {
            changed.insert(VoxelCoord(at).brick());
            store.set(VoxelCoord(at), material);
        }
        let changed: Vec<_> = changed.into_iter().collect();
        let update = scene.update(store, &changed).unwrap();
        let applied = index.apply(scene, &emissive(), &update);
        assert_eq!(
            index.emitters(),
            Emitters::of(scene, &emissive()),
            "{update:?}"
        );
        applied
    }

    #[test]
    fn an_update_takes_in_the_regions_it_changed_and_gives_what_a_full_scan_does() {
        let mut store = BrickStore::new();
        for (at, m) in cube([0, 0, 0], 4, ROCK)
            .into_iter()
            .chain(cube([300, 0, 0], 4, ROCK))
        {
            store.set(VoxelCoord(at), Some(m));
        }
        let mut scene = Scene::new(&store, None);
        let mut index = EmitterIndex::scan(&scene, &emissive());
        assert_eq!(index.emitters().boxes, 0);
        // A lamp placed, in a region that had only rock.
        let lamp: Vec<_> = cube([10, 10, 10], 2, LAMP)
            .into_iter()
            .map(|(at, m)| (at, Some(m)))
            .collect();
        let applied = edit_and_check(&mut store, &mut scene, &mut index, &lamp);
        assert!(applied.emitters_changed);
        assert_eq!(index.emitters().boxes, 1);
        // Rock dug out elsewhere: the emitters are not touched, and no tree is made again.
        let applied = edit_and_check(
            &mut store,
            &mut scene,
            &mut index,
            &[([300, 0, 0], None), ([301, 0, 0], None)],
        );
        assert!(!applied.emitters_changed);
        assert!(
            matches!(applied.touched, Touched::Regions(..)),
            "{applied:?}"
        );
        // A second lamp across a brick boundary, then the first one removed.
        let second: Vec<_> = cube([70, 30, 30], 4, LAMP)
            .into_iter()
            .map(|(at, m)| (at, Some(m)))
            .collect();
        edit_and_check(&mut store, &mut scene, &mut index, &second);
        let gone: Vec<_> = cube([10, 10, 10], 2, LAMP)
            .into_iter()
            .map(|(at, _)| (at, None))
            .collect();
        let applied = edit_and_check(&mut store, &mut scene, &mut index, &gone);
        assert!(applied.emitters_changed);
        assert_eq!(
            index.emitters().boxes,
            8,
            "a lamp across the corner of 8 bricks"
        );
        // A lamp turned to rock: no emitter is left.
        let rock: Vec<_> = cube([70, 30, 30], 4, LAMP)
            .into_iter()
            .map(|(at, _)| (at, Some(ROCK)))
            .collect();
        edit_and_check(&mut store, &mut scene, &mut index, &rock);
        assert_eq!(index.emitters(), Emitters::none());
    }

    #[test]
    fn a_scan_of_an_index_made_by_updates_is_the_same_buffer_as_a_fresh_one() {
        let voxels: Vec<_> = (0..6).flat_map(|i| cube([i * 90, 5, 5], 2, LAMP)).collect();
        let scene = scene_of(&voxels);
        assert_eq!(
            EmitterIndex::scan(&scene, &emissive()).emitters(),
            Emitters::of(&scene, &emissive())
        );
        let rebuilt = EmitterIndex::default()
            .apply(&scene, &emissive(), &SceneUpdate::Rebuilt)
            .emitters_changed;
        assert!(rebuilt);
    }
}
