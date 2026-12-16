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
//! The scan reads the packed scene, level 0 only (a coarser level shows far Voxels at a size the
//! tree does not describe): the emissive Voxels of mixed bricks, bricks that are one Material, and
//! regions that are one Material. The number of boxes is the machine's budget
//! ([`EmitterBudget`]): the strongest boxes are kept, deterministically, when a scene has more.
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

/// The most emitter boxes the light tree holds, sized from the machine (#405): a floor that fits
/// ten thousand emitters on the low end and a ceiling for a big machine. The tree is 28 words a box
/// (10 for each of two nodes, 8 for the box): 112 bytes, 1.8 MiB at the floor and 14 MiB at the
/// ceiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EmitterBudget {
    pub boxes: usize,
}

impl EmitterBudget {
    /// The low end's budget (4 threads, 5 GiB free): 16 384 boxes, room for 10 000 emitters and the
    /// tree around them in under 2 MiB.
    pub const FLOOR: EmitterBudget = EmitterBudget { boxes: 16_384 };
    /// The ceiling: 131 072 boxes, 14 MiB of tree.
    pub const CEILING: EmitterBudget = EmitterBudget { boxes: 131_072 };

    /// The budget for `profile`: the floor on the low end, scaling with the machine's free memory
    /// from the floor at 5 GiB to the ceiling at 17 GiB, between them in whole boxes. A small machine
    /// degrades by dropping the weakest boxes, deterministically; a big one holds every box.
    pub fn for_machine(profile: &machine::Profile) -> EmitterBudget {
        if profile.is_low_end() {
            return Self::FLOOR;
        }
        let gib = profile.memory as f64 / machine::GIB as f64;
        let t = ((gib - 5.0) / 12.0).clamp(0.0, 1.0);
        let span = (Self::CEILING.boxes - Self::FLOOR.boxes) as f64;
        let boxes = Self::FLOOR.boxes + (span * t) as usize;
        EmitterBudget {
            boxes: boxes.clamp(Self::FLOOR.boxes, Self::CEILING.boxes),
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
        )
    }

    /// The buffer for `boxes` with their emission weights and `budget`, in the light tree.
    fn pack_with_weights(boxes: &[EmitterBox], weights: &[f32], budget: EmitterBudget) -> Self {
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        if boxes.len() > budget.boxes {
            // Keep the strongest boxes: emitted power (weight times surface area), ties broken by
            // the box's fields and its order, so the same scene gives the same tree.
            let power = |i: usize| weights[i].max(0.0) * boxes[i].surface_area();
            order.sort_unstable_by(|&a, &b| {
                power(b)
                    .total_cmp(&power(a))
                    .then_with(|| boxes[a].min.cmp(&boxes[b].min))
                    .then_with(|| boxes[a].max.cmp(&boxes[b].max))
                    .then_with(|| boxes[a].material.cmp(&boxes[b].material))
                    .then_with(|| a.cmp(&b))
            });
            order.truncate(budget.boxes);
            order.sort_unstable();
        }
        let kept: Vec<EmitterBox> = order.iter().map(|&i| boxes[i]).collect();
        let kept_weights: Vec<f32> = order.iter().map(|&i| weights[i].max(0.0)).collect();
        if kept.is_empty() {
            return Self::none();
        }
        let mut ids: Vec<usize> = (0..kept.len()).collect();
        let mut nodes = Vec::with_capacity(kept.len() * 2 - 1);
        build_tree(&kept, &kept_weights, &mut ids, &mut nodes);
        let boxes_base = HEADER_WORDS + nodes.len() * NODE_WORDS;
        let mut words = vec![0u32; boxes_base + kept.len() * BOX_WORDS];
        words[0] = 0;
        words[1] = kept.len() as u32;
        words[2] = boxes_base as u32;
        words[3] = nodes.len() as u32;
        for (i, n) in nodes.iter().enumerate() {
            let at = HEADER_WORDS + i * NODE_WORDS;
            for a in 0..3 {
                words[at + a] = n.min[a] as u32;
                words[at + 3 + a] = n.max[a] as u32;
            }
            words[at + 6] = n.left;
            words[at + 7] = n.right;
            words[at + 8] = n.power.to_bits();
            words[at + 9] = n.area.to_bits();
        }
        for (i, b) in kept.iter().enumerate() {
            let at = boxes_base + i * BOX_WORDS;
            for a in 0..3 {
                words[at + a] = b.min[a] as u32;
                words[at + 4 + a] = b.max[a] as u32;
            }
            words[at + 3] = u32::from(b.material);
        }
        Self {
            words,
            boxes: kept.len(),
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

/// Builds the balanced binary tree over `ids` (indices into `boxes`), pushing root first and
/// returning its node index. Splits on the longest axis of the node's bounding box at the median,
/// sorting deterministically by the boxes' doubled centres and then their fields.
fn build_tree(
    boxes: &[EmitterBox],
    weights: &[f32],
    ids: &mut [usize],
    nodes: &mut Vec<TreeNode>,
) -> u32 {
    let index = nodes.len() as u32;
    let mut min = [i32::MAX; 3];
    let mut max = [i32::MIN; 3];
    let mut power = 0.0f32;
    let mut area = 0.0f32;
    for &i in ids.iter() {
        let b = &boxes[i];
        for a in 0..3 {
            min[a] = min[a].min(b.min[a]);
            max[a] = max[a].max(b.max[a]);
        }
        let a = b.surface_area();
        area += a;
        power += weights[i] * a;
    }
    nodes.push(TreeNode {
        min,
        max,
        left: 0,
        right: LEAF_FLAG,
        power,
        area,
    });
    if ids.len() == 1 {
        nodes[index as usize].left = ids[0] as u32;
        return index;
    }
    let extent: [i64; 3] = std::array::from_fn(|a| i64::from(max[a]) - i64::from(min[a]));
    let axis = if extent[0] >= extent[1] && extent[0] >= extent[2] {
        0
    } else if extent[1] >= extent[2] {
        1
    } else {
        2
    };
    ids.sort_unstable_by_key(|&i| {
        let c = boxes[i].centre2()[axis];
        (c, boxes[i].min, boxes[i].max, boxes[i].material, i)
    });
    let mid = ids.len() / 2;
    let (left_ids, right_ids) = ids.split_at_mut(mid);
    let left = build_tree(boxes, weights, left_ids, nodes);
    let right = build_tree(boxes, weights, right_ids, nodes);
    let n = &mut nodes[index as usize];
    n.left = left;
    n.right = right;
    index
}

/// The emitters of a scene's level 0 by region, kept from one update of the scene to the next, so
/// that an update rescans the regions it changed and not the whole scene (a streamed patch of the
/// Planet changes a few of them, an Edit one or two). The tree is built from the boxes only when
/// the boxes changed ([`EmitterIndex::emitters`]); its box count is the machine's budget
/// ([`EmitterBudget`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EmitterIndex {
    /// The boxes of each region of level 0 that has any, by the region's coordinate.
    by_region: BTreeMap<[i32; 3], Vec<EmitterBox>>,
    /// Each Material's emission weight (the brightest emitted channel), 0 for none.
    emissive: Vec<f32>,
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
            emissive: emissive.to_vec(),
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
                    index.by_region.insert(key, boxes);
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
        if self.emissive != emissive {
            self.emissive = emissive.to_vec();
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
            if before.map(Vec::as_slice).unwrap_or(&[]) == boxes.as_slice() {
                continue;
            }
            if boxes.is_empty() {
                self.by_region.remove(&key);
            } else {
                self.by_region.insert(key, boxes);
            }
            dirty = true;
        }
        Applied {
            emitters_changed: dirty,
            touched: touched.map_or(Touched::Nothing, |(lo, hi)| Touched::Regions(lo, hi)),
        }
    }

    /// The buffer of the boxes and their light tree: at most the budget's boxes, the strongest,
    /// packed in region order.
    ///
    /// A box's number is its place in region order, so the tree's leaves point at it directly.
    /// This runs on the frame thread when an update changes the emitters; it builds a balanced tree
    /// of at most the budget's boxes (about 1 ms for 10 000 boxes on the dev box).
    pub fn emitters(&self) -> Emitters {
        let mut boxes = Vec::new();
        let mut weights = Vec::new();
        for region in self.by_region.values() {
            for b in region {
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
        Emitters::pack_with_weights(&boxes, &weights, self.budget)
    }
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
    fn the_budget_comes_from_the_machine_with_a_floor_and_a_ceiling() {
        let low = EmitterBudget::for_machine(&machine::Profile::LOW_END);
        assert_eq!(low, EmitterBudget::FLOOR);
        assert!(low.boxes >= 10_000, "the floor fits ten thousand emitters");
        let big = machine::Profile {
            threads: 16,
            memory: 32 * machine::GIB,
            video_memory: Some(24 * machine::GIB),
            ray_queries: true,
        };
        assert_eq!(EmitterBudget::for_machine(&big), EmitterBudget::CEILING);
        let mid = machine::Profile {
            threads: 8,
            memory: 11 * machine::GIB,
            video_memory: None,
            ray_queries: true,
        };
        let between = EmitterBudget::for_machine(&mid);
        assert!(between.boxes > EmitterBudget::FLOOR.boxes);
        assert!(between.boxes < EmitterBudget::CEILING.boxes);
        // A big machine held to the low-end profile is the floor.
        assert_eq!(
            EmitterBudget::for_machine(&big.limited_to(machine::Profile::LOW_END)),
            EmitterBudget::FLOOR
        );
        // Both ends build and hold what they say, deterministically, in the tree's depth limit.
        for budget in [EmitterBudget::FLOOR, EmitterBudget::CEILING] {
            let n = budget.boxes.min(20_000);
            let boxes: Vec<EmitterBox> = (0..n)
                .map(|i| EmitterBox {
                    min: [((i % 1000) * 10) as i32, ((i / 1000) * 10) as i32, 0],
                    max: [
                        ((i % 1000) * 10 + 1) as i32,
                        ((i / 1000) * 10 + 1) as i32,
                        1,
                    ],
                    material: 7,
                })
                .collect();
            let weights = vec![1.0f32; boxes.len()];
            let a = Emitters::pack_with_weights(&boxes, &weights, budget);
            let b = Emitters::pack_with_weights(&boxes, &weights, budget);
            assert_eq!(a, b);
            assert_eq!(a.boxes, budgets_keep(n, budget));
            assert!(a.tree_depth() <= 32);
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
        let full = Emitters::pack_with_weights(&boxes, &weights, EmitterBudget::FLOOR);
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
        let small = Emitters::pack_with_weights(&boxes, &weights, EmitterBudget { boxes: 128 });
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
