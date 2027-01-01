//! The far forest as one canopy surface (#793, a throwaway trial: `BHAYANAK_FAR_BRICKS=canopy`).
//!
//! From level [`CANOPY_FROM`] on, no tree is grown. Each tree that would stand there is a dome:
//! its site, height, crown radius and leaf colour are those that the grower would draw, read from
//! the placement alone. A Voxel of air whose middle is under a dome is that tree's leaf, down to
//! the ground, so a forest's edge is a wall. No site, no dome: clearings stay clear.

use super::place::{SCRATCH, Site, block_of, cube_of};
use super::*;

/// The first level whose trees are a canopy: Voxels of 6.4 m, where a common tree (18 to 30 m
/// tall) is 3 to 5 Voxels. The last is [`MAX_LEVEL`], the last level with trees.
pub(in crate::planet) const CANOPY_FROM: usize = 7;

/// The most that a dome is filled below its anchor, in metres: a slope's downhill side.
const SKIRT: f64 = 4.0;
/// How much lower the rim of a dome is than its top, as a share of the tree's height.
const DROOP: f64 = 0.35;
/// The share of a tree's height where the one Voxel is that every tree has, so that no tree
/// vanishes at a level boundary (as the levels below claim the Voxel of a crown's centre).
const HEART: f64 = 0.65;
/// The cubes of sites whose crowns a thread keeps. A fixed size: the trial only.
const KEPT: usize = 16 * 1024;

/// One tree as the canopy sees it.
#[derive(Clone, Copy)]
pub(super) struct Crown {
    pub(super) anchor: [f64; 3],
    pub(super) up: [f64; 3],
    /// The top above the anchor and the crown's radius, in Voxels of level 0.
    pub(super) height: f64,
    pub(super) radius: f64,
    pub(super) leaf: Material,
    snowy: bool,
}

impl Crown {
    fn skirt(&self) -> f64 {
        self.radius.min(SKIRT * VOXELS_PER_METRE)
    }

    /// The dome's height above the anchor over `p`, and the height of `p`, if `p` is under it.
    pub(super) fn over(&self, p: [f64; 3]) -> Option<(f64, f64)> {
        let q = minus(p, self.anchor);
        let height = dot(q, self.up);
        let off = (dot(q, q) - height * height).max(0.0);
        let r2 = self.radius * self.radius;
        if off > r2 {
            return None;
        }
        let top = self.height * (1.0 - DROOP * off / r2);
        (height >= -self.skirt() && height <= top).then_some((top, height))
    }

    /// Whether the sphere round the dome, a Voxel of `size` wider, touches the box.
    fn reaches(&self, low: [f64; 3], high: [f64; 3], size: f64) -> bool {
        let skirt = self.skirt();
        let middle = (self.height - skirt) / 2.0;
        let half = (self.height + skirt) / 2.0;
        let radius = (half * half + self.radius * self.radius).sqrt() + size;
        let centre: [f64; 3] = std::array::from_fn(|a| self.anchor[a] + self.up[a] * middle);
        let gap: [f64; 3] =
            std::array::from_fn(|a| (low[a] - centre[a]).max(centre[a] - high[a]).max(0.0));
        dot(gap, gap) <= radius * radius
    }

    /// Claims for this crown the Voxels of the brick that are its own: the Voxels of air under
    /// its dome, and the one at its heart. Where two crowns have a Voxel, the higher top wins,
    /// and the first one on a tie.
    fn claim(
        &self,
        samples: &Samples,
        occupied: VoxelMask,
        best: &mut [(f64, Option<Material>); 512],
    ) {
        let size = samples.size;
        let base = distance(self.anchor);
        let mut take = |x: i32, y: i32, z: i32, top: f64, material: Material| {
            let at = (x + 8 * y + 64 * z) as usize;
            let taken = occupied[at / 64] >> (at % 64) & 1 != 0;
            if !taken && base + top > best[at].0 {
                best[at] = (base + top, Some(material));
            }
        };
        let skirt = self.skirt();
        let middle = (self.height - skirt) / 2.0;
        let half = (self.height + skirt) / 2.0;
        let around = (half * half + self.radius * self.radius).sqrt();
        let [xs, ys, zs] = [0, 1, 2].map(|a| {
            let c = self.anchor[a] + self.up[a] * middle;
            let first = ((c - around - samples.first[a]) / size).ceil();
            let last = ((c + around - samples.first[a]) / size).floor();
            (first.max(0.0) as i32, last.clamp(-1.0, 7.0) as i32)
        });
        for z in zs.0..=zs.1 {
            for y in ys.0..=ys.1 {
                for x in xs.0..=xs.1 {
                    let p = samples.at([x as u8, y as u8, z as u8]);
                    let Some((top, height)) = self.over(p) else {
                        continue;
                    };
                    let snow = self.snowy && height + size > top;
                    take(x, y, z, top, if snow { SNOW } else { self.leaf });
                }
            }
        }
        let [x, y, z] = [0, 1, 2].map(|a| {
            let heart = self.anchor[a] + self.up[a] * self.height * HEART;
            ((heart - samples.first[a]) / size + 0.5).floor()
        });
        if [x, y, z].iter().all(|&c| (0.0..8.0).contains(&c)) {
            take(x as i32, y as i32, z as i32, self.height, self.leaf);
        }
    }
}

impl Planet {
    /// Whether the trees of the bricks of mip `level` are drawn as a canopy.
    pub(in crate::planet) fn canopy_at(&self, level: usize) -> bool {
        self.far.canopy
            && self.plants
            && (CANOPY_FROM..=MAX_LEVEL).contains(&level)
            && level <= self.plant_levels
    }

    /// The crown of the tree of `site`: `None` for a dead tree and for what is no species.
    pub(super) fn crown(&self, site: &Site) -> Option<Crown> {
        let form = site.kind.form()?;
        let leaf = site.kind.leaf()?;
        if self.fate(site).is_some() {
            return None;
        }
        let (height, radius) = site.about();
        // The leaves' colour, by the draws that [`Planet::grow`] takes for the tree's.
        let mut dice = site.dice_after(0);
        let dry = ((0.65 - site.spot.moisture) / 0.35).clamp(0.0, 1.0);
        let yellow = dice.next() < dry;
        let shades = site.kind.leaf_shades();
        let shade = if shades.is_empty() {
            leaf
        } else {
            shades[((dice.next() * shades.len() as f64) as usize).min(shades.len() - 1)]
        };
        Some(Crown {
            anchor: site.spot.anchor,
            up: site.spot.up,
            height: height * VOXELS_PER_METRE,
            radius: (radius * VOXELS_PER_METRE).max(1.0),
            leaf: if form.yellows && yellow {
                DRY_LEAVES
            } else {
                shade
            },
            snowy: site.spot.snowy,
        })
    }

    /// The crowns of the trees of the cube `cube` of sites of a `layer`, kept by this thread.
    fn crowns_of(&self, layer: Layer, id: u64, cube: [i32; 3]) -> Arc<[Crown]> {
        type Entry = Option<(u64, [i32; 3], Arc<[Crown]>)>;
        thread_local! {
            static CROWNS: RefCell<Vec<Entry>> = const { RefCell::new(Vec::new()) };
        }
        let slot = crate::hash(id, cube) as usize % KEPT;
        let found = CROWNS.with(|kept| {
            kept.borrow()
                .get(slot)?
                .as_ref()
                .filter(|(planet, at, _)| *planet == id && *at == cube)
                .map(|(_, _, crowns)| crowns.clone())
        });
        if let Some(crowns) = found {
            return crowns;
        }
        let sites =
            SCRATCH.with(|scratch| self.plant_sites_in(layer, cube, &mut scratch.borrow_mut()));
        let crowns: Arc<[Crown]> = sites.iter().filter_map(|site| self.crown(site)).collect();
        CROWNS.with(|kept| {
            let kept = &mut *kept.borrow_mut();
            if kept.is_empty() {
                kept.resize_with(KEPT, || None);
            }
            kept[slot] = Some((id, cube, crowns.clone()));
        });
        crowns
    }

    /// The crowns of a `layer` that may have a Voxel in the box from `low` to `high`, at a level
    /// of Voxels `size` wide: in the order of the blocks and of their cubes.
    pub(super) fn crowns_in(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
    ) -> Vec<Crown> {
        let (lo, hi) = Self::plant_box(layer, low, high, size);
        let cube = |c| cube_of(c, layer.cell());
        let (first, last) = (lo.map(cube), hi.map(cube));
        let id = self.sites_id(layer);
        let sites = Sites::of(layer);
        let mut blocks = Vec::new();
        self.mark_blocks(layer, first.map(block_of), last.map(block_of), &mut blocks);
        blocks.sort_unstable_by_key(|b| (b[2], b[1], b[0]));
        let mut found = Vec::new();
        for at in blocks {
            let state = self.block_state(layer, sites, id, at);
            if state.dirty {
                sites.keep_block(state.block);
            }
            let mut open = !state.block.empty;
            while open != 0 {
                let i = open.trailing_zeros() as i32;
                open &= open - 1;
                let cube = [
                    at[0] * BLOCK + i % BLOCK,
                    at[1] * BLOCK + i / BLOCK % BLOCK,
                    at[2] * BLOCK + i / (BLOCK * BLOCK),
                ];
                if (0..3).any(|a| cube[a] < first[a] || cube[a] > last[a]) {
                    continue;
                }
                let crowns = self.crowns_of(layer, id, cube);
                found.extend(crowns.iter().filter(|c| c.reaches(low, high, size)));
            }
        }
        found
    }

    /// Whether a crown of a `layer` may have a Voxel in the box, at mip `level`: what
    /// [`Planet::plant_reach`] answers for a canopy level, without growing a tree.
    pub(super) fn canopy_reaches(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> bool {
        let size = f64::from(1u32 << level);
        !self.crowns_in(layer, low, high, size).is_empty()
            && self.layer_may_reach(layer, low, high, size)
    }

    /// Makes leaf of the Voxels of air of `brick`, the brick at `coord` of the canopy level
    /// `level`, that are under a tree's dome.
    pub(in crate::planet) fn grow_canopy(
        &self,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        let occupied = brick.solid_mask();
        if occupied == [u64::MAX; 8] {
            return;
        }
        let samples = Samples::new(level, coord);
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let (near, far) = samples.radii();
        if near >= f64::from(self.shape.max) || far < f64::from(self.shape.interior) {
            return;
        }
        let mut best = [(f64::NEG_INFINITY, None); 512];
        for layer in [Layer::Giants, Layer::Trees] {
            if layer == Layer::Giants && !self.giants {
                continue;
            }
            let crowns = self.crowns_in(layer, low, high, samples.size);
            if crowns.is_empty() || !self.layer_may_reach(layer, low, high, samples.size) {
                continue;
            }
            for crown in &crowns {
                crown.claim(&samples, occupied, &mut best);
            }
        }
        let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
        for (at, &(_, material)) in best.iter().enumerate() {
            let Some(material) = material else { continue };
            let bit = 1u64 << (at % 64);
            match masks.iter_mut().find(|(m, _)| *m == material) {
                Some((_, mask)) => mask[at / 64] |= bit,
                None => {
                    let mut mask = [0; 8];
                    mask[at / 64] = bit;
                    masks.push((material, mask));
                }
            }
        }
        brick.fill_masks(&masks);
    }
}
