//! The far forest as one canopy surface (#793).
//!
//! From level [`CANOPY_FROM`] on, no living tree is grown. Each one that would stand there is a
//! dome: its site, height, crown radius, outline and leaf colour are those that the grower would
//! draw and work out, without the shapes. A Voxel of air whose middle is under a dome is that
//! tree's leaf, down to the ground, so the forest is one bumpy surface and its edge is a wall.
//! No site, no dome: clearings stay clear.
//!
//! What has no leaves (a dead, fallen or broken tree, a cactus) is grown as before, and each
//! trunk of it is a line of single Voxels of its wood.

use std::ops::ControlFlow;

use super::dead::Snag;
use super::habit::{Shaping, keep_neighbours};
use super::place::{SCRATCH, Site, Stand, block_of, cube_of, leaf_of};
use super::species::grown_of;
use super::*;

/// The first level whose trees are a canopy: Voxels of 6.4 m, where a common tree (18 to 30 m
/// tall) is 3 to 5 Voxels. The last is [`MAX_LEVEL`], the last level with trees.
pub(in crate::planet) const CANOPY_FROM: usize = 7;

/// The most that a dome is filled below its anchor, in metres: a slope's downhill side.
const SKIRT: f64 = 4.0;

/// What the cache of crowns may hold in all: a 1024th of the machine's memory from 8 MiB to
/// 128 MiB. It is one for all the threads, and holds nothing until a canopy brick is made (never
/// on the low-end profile, whose Plants end below [`CANOPY_FROM`]).
const CROWN_CACHE_MEMORY: (u64, u64) = (8 * machine::MIB, 128 * machine::MIB);
/// The nominal bytes of a cube of sites in it: its slot and at most [`SLOTS`] domes.
const CROWN_CUBE_BYTES: u64 = 384;

/// A dome's radius as a share of its grown crown's. A crown has gaps and a dome has none, and a
/// Voxel of 6.4 m or more is filled whole. At the full radius a forest of domes covered 0.17 more
/// of the ground than its trees at level 6, at this share about 0.07 more (the single trees of
/// level 7, which the canopy replaces, covered 0.10 more).
const DOME_RADIUS: f64 = 0.55;

/// One Plant as the canopy sees it. Lengths are in Voxels of level 0.
#[derive(Clone, Copy)]
pub(super) enum Crown {
    /// A living tree's.
    Dome {
        anchor: [f64; 3],
        up: [f64; 3],
        /// The top and the crown's foot above the anchor, and the crown's widest radius.
        height: f64,
        foot: f64,
        radius: f64,
        /// [`Form::outline`], as shares of `radius`.
        outline: [f64; 5],
        leaf: Material,
        snowy: bool,
    },
    /// One trunk of what has no leaves: its foot, the way to its far end and its wood.
    Pole {
        from: [f64; 3],
        along: [f64; 3],
        wood: Material,
    },
}

/// Whether a Voxel's middle is in the crown of the dome that `under` answers, above its anchor:
/// of the Voxels `size` wide round the one with its middle at `at`. The grid of a level is the
/// same in all its bricks, so this is the same in whichever brick it is asked.
fn has_middle(at: [f64; 3], size: f64, under: &impl Fn([f64; 3]) -> Option<(f64, f64)>) -> bool {
    (0..27).any(|i| {
        let step = [i % 3, i / 3 % 3, i / 9].map(|s| f64::from(s - 1) * size);
        under(std::array::from_fn(|a| at[a] + step[a])).is_some_and(|(h, _)| h >= 0.0)
    })
}

/// How far up the crown, from 0 at its foot to 1 at its top, the `outline` is still at least
/// `share` of the crown's widest radius wide.
fn reach_up(outline: &[f64; 5], share: f64) -> f64 {
    for i in (0..4).rev() {
        let (a, b) = (outline[i], outline[i + 1]);
        if b >= share {
            return (i + 1) as f64 / 4.0;
        }
        if a >= share {
            return (i as f64 + (a - share) / (a - b)) / 4.0;
        }
    }
    0.0
}

impl Crown {
    /// Whether the sphere round the Plant, a Voxel of `size` wider, touches the box.
    pub(super) fn reaches(&self, low: [f64; 3], high: [f64; 3], size: f64) -> bool {
        let (centre, radius) = self.bound();
        let gap: [f64; 3] =
            std::array::from_fn(|a| (low[a] - centre[a]).max(centre[a] - high[a]).max(0.0));
        dot(gap, gap) <= (radius + size) * (radius + size)
    }

    /// The middle and the radius of a sphere round the Plant.
    fn bound(&self) -> ([f64; 3], f64) {
        match *self {
            Crown::Dome {
                anchor,
                up,
                height,
                radius,
                ..
            } => {
                let skirt = radius.min(SKIRT * VOXELS_PER_METRE);
                let (middle, half) = ((height - skirt) / 2.0, (height + skirt) / 2.0);
                (
                    std::array::from_fn(|a| anchor[a] + up[a] * middle),
                    (half * half + radius * radius).sqrt(),
                )
            }
            Crown::Pole { from, along, .. } => (
                std::array::from_fn(|a| from[a] + along[a] / 2.0),
                dot(along, along).sqrt() / 2.0,
            ),
        }
    }

    /// Claims for this Plant the Voxels of the brick that are its own: the Voxels of air under
    /// its dome. A dome too small to have a Voxel's middle takes the Voxel at the middle of its
    /// crown, so that no tree vanishes at a level boundary. Where two have a Voxel, the higher top
    /// wins, and the first one on a tie.
    fn claim(
        &self,
        samples: &Samples,
        occupied: VoxelMask,
        best: &mut [(f64, Option<Material>); 512],
    ) {
        let size = samples.size;
        let mut take = |x: i32, y: i32, z: i32, top: f64, material: Material| {
            let at = (x + 8 * y + 64 * z) as usize;
            let taken = occupied[at / 64] >> (at % 64) & 1 != 0;
            if !taken && top > best[at].0 {
                best[at] = (top, Some(material));
            }
        };
        // The Voxel of the brick that holds a point.
        let holding = |p: [f64; 3]| {
            let at = [0, 1, 2].map(|a| ((p[a] - samples.first[a]) / size + 0.5).floor());
            at.iter()
                .all(|c| (0.0..8.0).contains(c))
                .then(|| at.map(|c| c as i32))
        };
        match *self {
            Crown::Pole { from, along, wood } => {
                let top = distance(plus(from, along, 1.0));
                let steps = (2.0 * dot(along, along).sqrt() / size).ceil().max(1.0);
                for i in 0..=steps as u32 {
                    let p = plus(from, along, f64::from(i) / steps);
                    if let Some([x, y, z]) = holding(p) {
                        take(x, y, z, top, wood);
                    }
                }
            }
            Crown::Dome {
                anchor,
                up,
                height,
                foot,
                radius,
                outline,
                leaf,
                snowy,
            } => {
                let base = distance(anchor);
                let skirt = radius.min(SKIRT * VOXELS_PER_METRE);
                let (centre, around) = self.bound();
                let [xs, ys, zs] = [0, 1, 2].map(|a| {
                    let first = ((centre[a] - around - samples.first[a]) / size).ceil();
                    let last = ((centre[a] + around - samples.first[a]) / size).floor();
                    (first.max(0.0) as i32, last.clamp(-1.0, 7.0) as i32)
                });
                // How high over the anchor the dome is above a point, and how high the point is.
                let under = |p: [f64; 3]| {
                    let q = minus(p, anchor);
                    let h = dot(q, up);
                    let off2 = (dot(q, q) - h * h).max(0.0);
                    (off2 <= radius * radius && h >= -skirt && h <= height)
                        .then(|| foot + (height - foot) * reach_up(&outline, off2.sqrt() / radius))
                        .filter(|&top| h <= top)
                        .map(|top| (h, top))
                };
                for z in zs.0..=zs.1 {
                    for y in ys.0..=ys.1 {
                        for x in xs.0..=xs.1 {
                            if let Some((h, top)) = under(samples.at([x as u8, y as u8, z as u8])) {
                                let snow = snowy && h + size > top;
                                take(x, y, z, base + top, if snow { SNOW } else { leaf });
                            }
                        }
                    }
                }
                // A dome that has a Voxel's middle shows without this, and one more forced Voxel
                // of 6.4 m or wider for each tree would thicken the forest.
                let heart = plus(anchor, up, 0.5 * (foot + height));
                if let Some([x, y, z]) = holding(heart) {
                    let middle = samples.at([x as u8, y as u8, z as u8]);
                    if !has_middle(middle, size, &under) {
                        take(x, y, z, base + height, leaf);
                    }
                }
            }
        }
    }
}

/// The cubes that the cache keeps on a machine of `profile`: a saving of work only.
pub(super) fn cache_slots(profile: &machine::Profile) -> usize {
    let (floor, ceiling) = CROWN_CACHE_MEMORY;
    let cubes = (profile.memory / 1024).clamp(floor, ceiling) / CROWN_CUBE_BYTES;
    (cubes / 2 * 2) as usize
}

/// A slot of the cache: the Planet's key, the cube and its crowns.
type Kept = Option<(u64, [i32; 3], Arc<[Crown]>)>;

/// The crowns of the cubes of sites, in sets of two slots, the one used last first.
struct CrownCache {
    sets: Box<[Mutex<[Kept; 2]>]>,
}

impl CrownCache {
    fn new(profile: &machine::Profile) -> CrownCache {
        CrownCache {
            sets: (0..cache_slots(profile) / 2)
                .map(|_| Mutex::default())
                .collect(),
        }
    }

    /// The crowns of `cube` of the Planet `id`: the kept ones, else what `make` gives. Only a
    /// saving of work, as a cube's crowns are the same however they are got.
    fn of(&self, id: u64, cube: [i32; 3], make: impl FnOnce() -> Arc<[Crown]>) -> Arc<[Crown]> {
        let set = &self.sets[(crate::hash(id, cube) % self.sets.len() as u64) as usize];
        let lock = || set.lock().unwrap_or_else(PoisonError::into_inner);
        let is = |slot: &Kept| slot.as_ref().is_some_and(|k| (k.0, k.1) == (id, cube));
        {
            let mut slots = lock();
            if is(&slots[1]) {
                slots.swap(0, 1);
            }
            if let (true, Some(kept)) = (is(&slots[0]), &slots[0]) {
                return kept.2.clone();
            }
        }
        // Made with the set free: another thread may make the same cube, to the same bytes.
        let crowns = make();
        let mut slots = lock();
        slots.swap(0, 1);
        slots[0] = Some((id, cube, crowns.clone()));
        crowns
    }
}

impl Planet {
    /// Whether the trees of the bricks of mip `level` are drawn as a canopy.
    pub(in crate::planet) fn canopy_at(&self, level: usize) -> bool {
        self.plants && (CANOPY_FROM..=MAX_LEVEL).contains(&level) && level <= self.plant_levels
    }

    /// Adds to `found` what the canopy shows of the Plant of `site`.
    pub(super) fn crown(
        &self,
        site: Site,
        cache: &mut crate::detail::Cache,
        found: &mut Vec<Crown>,
    ) {
        let living = site.kind.form().filter(|_| site.kind.leaf().is_some());
        let Some(form) = living.filter(|_| self.fate(&site).is_none()) else {
            let tree = self.grow(site, cache);
            let world = |p: [f32; 3]| -> [f64; 3] {
                let [x, y, z] = p.map(f64::from);
                std::array::from_fn(|a| {
                    tree.frame[0][a] * x + tree.frame[1][a] * y + tree.frame[2][a] * z
                })
            };
            let before = found.len();
            found.extend(tree.prims.iter().filter(|p| p.trunk).filter_map(|prim| {
                let (a, ab) = match prim.shape {
                    Shape::Limb { a, ab, .. } => (a, ab),
                    Shape::Snag(Snag { a, ab, .. }) => (a, ab),
                    _ => return None,
                };
                Some(Crown::Pole {
                    from: plus(tree.anchor, world(a), 1.0),
                    along: world(ab),
                    wood: prim.material,
                })
            }));
            // A Plant with no trunk of its own stands as high as it is.
            if found.len() == before {
                found.push(Crown::Pole {
                    from: tree.anchor,
                    along: tree.frame[2].map(|c| c * tree.height),
                    wood: tree.bark,
                });
            }
            return;
        };
        // A young tree of the middle storey is too small to answer its place, as
        // [`Planet::grow`] has it.
        let shaping = if site.stand == Stand::Under {
            Shaping::even(1.0)
        } else {
            self.shaping(&form.reacts, &site, cache)
        };
        // The draws of the grown tree, in its order: its leaves', its shell's and its size's.
        let mut dice = site.dice_after(0);
        let (leaf, _) = leaf_of(site.kind, site.spot.moisture, &mut dice);
        dice.between(SHELL);
        let grown = grown_of(form, &mut dice, &shaping, site.stand);
        let reach = site.kind.layer().reach();
        let squash = shaping.bend.squash.min(1.0);
        let widest = form.outline.iter().fold(0.0, |a: f64, &b| a.max(b));
        let share = shaping.reach.iter().sum::<f64>() / 4.0;
        let (Some(leaf), true) = (leaf, widest > 0.0) else {
            return;
        };
        found.push(Crown::Dome {
            anchor: site.spot.anchor,
            up: site.spot.up,
            height: (grown.height * squash * VOXELS_PER_METRE).min(reach.up),
            foot: grown.foot * squash * VOXELS_PER_METRE,
            radius: (grown.radius * share * DOME_RADIUS * VOXELS_PER_METRE).clamp(1.0, reach.side),
            outline: form.outline.map(|o| o / widest),
            leaf,
            snowy: site.spot.snowy,
        });
    }

    /// The crowns of the cube `cube` of sites of a `layer`, that are drawn at the canopy levels.
    /// `bare` is set if the cube is found here to have no site at all.
    fn crowns_of(&self, layer: Layer, id: u64, cube: [i32; 3], bare: &mut bool) -> Arc<[Crown]> {
        static CROWNS: OnceLock<CrownCache> = OnceLock::new();
        let cache = CROWNS.get_or_init(|| CrownCache::new(&machine::profile()));
        let make = || {
            SCRATCH.with(|scratch| {
                let detail = &mut *scratch.borrow_mut();
                let sites = self.plant_sites_in(layer, cube, detail);
                *bare = sites.is_empty();
                // The trees of the cubes round this one will ask for these.
                if layer == Layer::Trees && !sites.is_empty() {
                    keep_neighbours(self.sites_id(layer), cube, self.neighbours_in(&sites));
                }
                let mut found = Vec::new();
                for site in sites {
                    if layer != Layer::Trees || self.draws_far(site.seed(), CANOPY_FROM) {
                        self.crown(site, detail, &mut found);
                    }
                }
                found.into()
            })
        };
        cache.of(id, cube, make)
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
        let mut found = Vec::new();
        let _ = self.each_crown_in(layer, low, high, size, |&crown| {
            found.push(crown);
            ControlFlow::Continue(())
        });
        found
    }

    /// Gives `take` the crowns of [`Planet::crowns_in`] one at a time, until it breaks.
    fn each_crown_in(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
        mut take: impl FnMut(&Crown) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        let (lo, hi) = Self::plant_box(layer, low, high, size);
        let cube = |c| cube_of(c, layer.cell());
        let (first, last) = (lo.map(cube), hi.map(cube));
        let sites_id = self.sites_id(layer);
        // Which trees a Planet's far forest draws is not in the sites' key.
        let share = self.far_forest.to_bits();
        let id = crate::hash(sites_id, [(share >> 32) as i32, share as i32, layer as i32]);
        let sites = Sites::of(layer);
        let mut blocks = Vec::new();
        self.mark_blocks(layer, first.map(block_of), last.map(block_of), &mut blocks);
        blocks.sort_unstable_by_key(|b| (b[2], b[1], b[0]));
        for at in blocks {
            let mut state = self.block_state(layer, sites, sites_id, at);
            let mut open = !state.block.empty;
            let mut flow = ControlFlow::Continue(());
            while open != 0 && flow.is_continue() {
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
                let mut bare = false;
                let crowns = self.crowns_of(layer, id, cube, &mut bare);
                // A cube with no site has no Plant, grown or dome: no search after this one,
                // for either, need ask it again. A cube with sites and no dome is not marked.
                if bare {
                    state.block.known |= 1 << i;
                    state.block.empty |= 1 << i;
                    state.dirty = true;
                }
                let mut reached = crowns.iter().filter(|c| c.reaches(low, high, size));
                flow = reached.try_for_each(&mut take);
            }
            if state.dirty {
                sites.keep_block(state.block);
            }
            flow?;
        }
        ControlFlow::Continue(())
    }

    /// Whether a crown of a `layer` may have a Voxel in the box, at mip `level`: what
    /// [`Planet::plant_reach`] asks first for a canopy level, without growing a tree.
    pub(super) fn canopy_reaches(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> bool {
        let size = f64::from(1u32 << level);
        // The first crown answers: a wide box has millions of them.
        self.layer_may_reach(layer, low, high, size)
            && self
                .each_crown_in(layer, low, high, size, |_| ControlFlow::Break(()))
                .is_break()
    }

    /// Makes plant of the Voxels of air of `brick`, the brick at `coord` of the canopy level
    /// `level`, that a crown has.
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
            if (layer == Layer::Giants && !self.giants)
                || !self.layer_may_reach(layer, low, high, samples.size)
            {
                continue;
            }
            for crown in &self.crowns_in(layer, low, high, samples.size) {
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
