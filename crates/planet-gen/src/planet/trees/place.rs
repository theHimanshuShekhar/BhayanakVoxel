//! Where the Plants are: the candidates, the bricks they reach and the canopy tint.

use super::dead::{self, Dead, Snag};
use super::habit::{Shaping, keep_neighbours};
use super::mangrove::{CROWN_CLEAR, DEEPEST, floor_of, lowest_floor};
use super::species::age_and_size;
use super::*;
use brick_store::is_small_plant;

/// Half the length of a piece of a fallen giant, in metres.
const FALLEN_HALF: (f64, f64) = (8.0, 15.0);
/// The most that an end of a fallen giant is above or below its middle, in metres: it is straight,
/// and bridges the dips between.
const FALLEN_DIP: f64 = 1.5;

thread_local! {
    /// What the ground's detail and the rivers that this thread worked out last, shared by the
    /// candidates it makes in a row: a cache only saves work, as [`detail::Cache`] says.
    pub(super) static SCRATCH: RefCell<detail::Cache> = RefCell::new(detail::Cache::default());
}

/// The block, along an axis, that holds the cube `c`.
pub(super) fn block_of(c: i32) -> i32 {
    c.div_euclid(BLOCK)
}

/// The bit of a cube in its block's words.
pub(super) fn bit_of(cube: [i32; 3]) -> u32 {
    let at = cube.map(|c| c.rem_euclid(BLOCK) as u32);
    at[0] + 4 * at[1] + 16 * at[2]
}

/// The bits of the cubes in the block at `at` that lie in the box from `first` to `last` (in
/// cubes), for clipping a coarse-cache entry of the block to the box (#431).
pub(super) fn coarse_mask(at: [i32; 3], first: [i32; 3], last: [i32; 3]) -> u64 {
    let mut mask = 0u64;
    for bit in 0..64u32 {
        let cube = [
            at[0] * BLOCK + (bit % 4) as i32,
            at[1] * BLOCK + (bit / 4 % 4) as i32,
            at[2] * BLOCK + (bit / 16) as i32,
        ];
        if (0..3).all(|a| cube[a] >= first[a] && cube[a] <= last[a]) {
            mask |= 1u64 << bit;
        }
    }
    mask
}

/// The least and greatest distance from the centre of the points of the box from `low` to `high`.
pub(super) fn radii_of_box(low: [f64; 3], high: [f64; 3]) -> (f64, f64) {
    let nearest: [f64; 3] = std::array::from_fn(|a| 0.0f64.clamp(low[a], high[a]));
    let farthest: [f64; 3] = std::array::from_fn(|a| low[a].abs().max(high[a].abs()));
    (distance(nearest), distance(farthest))
}

/// What is known of a block while a box is read, and whether it is to be kept again.
pub(super) struct State {
    pub(super) block: Block,
    pub(super) dirty: bool,
}

/// The index along an axis of the cube of sites, `cell` Voxels wide, that holds the coordinate
/// `c`.
pub(super) fn cube_of(c: f64, cell: i32) -> i32 {
    (c / f64::from(cell)).floor() as i32
}

/// The part of the ray from the centre along `up` that is in the cube `cell` Voxels wide whose
/// corner is `low`: the distances along it where it enters and leaves, if it does.
pub(super) fn chord(up: [f64; 3], low: [f64; 3], cell: f64) -> Option<(f64, f64)> {
    let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
    for a in 0..3 {
        if up[a].abs() < 1e-12 {
            if low[a] > 0.0 || low[a] + cell <= 0.0 {
                return None;
            }
            continue;
        }
        let (t0, t1) = (low[a] / up[a], (low[a] + cell) / up[a]);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
    }
    (far > near).then_some((near, far))
}

/// How a tree of a species stands: in its forest, taller than it (a spire), or in an old one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Stand {
    Plain,
    Spire,
    Old,
    /// A young tree of the middle storey (#435).
    Under,
}

/// What the map and the column say of the ground at a place that a Plant could grow on.
#[derive(Clone)]
pub(super) struct Spot {
    pub(super) up: [f64; 3],
    pub(super) anchor: [f64; 3],
    pub(super) slope: f64,
    pub(super) biome: BiomeId,
    pub(super) snowy: bool,
    pub(super) moisture: f64,
    /// The texel's temperature, in degrees Celsius, and the height above the sea that it is of,
    /// in metres.
    pub(super) temperature: f64,
    pub(super) map_height: f64,
    /// Whether the ground is the Biome's own surface (not a bank, snow or steep bare rock).
    pub(super) own: bool,
    /// Whether it is the bare shore of a row that has turf (#533): no ground cover grows on it.
    pub(super) bare: bool,
}

/// A candidate that is a Plant, before it is grown: where it stands, what it is and the draws it
/// has left. All that a neighbour reads of a tree (#526).
#[derive(Clone)]
pub(super) struct Site {
    pub(super) spot: Spot,
    pub(super) kind: Kind,
    pub(super) stand: Stand,
    pub(super) dice: Dice,
}

impl Site {
    /// The candidate's dice, as before its first draw.
    pub(super) fn dice_from_start(&self) -> Dice {
        Dice {
            seed: self.dice.seed,
            cube: self.dice.cube,
            drawn: 0,
        }
    }

    /// The tree's dice, `skip` draws on.
    pub(super) fn dice_after(&self, skip: u64) -> Dice {
        Dice {
            seed: self.dice.seed,
            cube: self.dice.cube,
            drawn: self.dice.drawn + skip,
        }
    }

    /// About how high the tree stands, in metres: a species' by the age and size that it will
    /// draw, the others' by their kind.
    pub(super) fn about_height(&self) -> f64 {
        let Some(form) = self.kind.form() else {
            return 9.0;
        };
        // What [`Planet::grow`] and the tree draw before the age: the yellowing, the shade of the
        // leaves and the shell.
        let skip = 2 + u64::from(!form.shades.is_empty());
        let spire = self.stand == Stand::Spire;
        let old = self.stand == Stand::Old;
        let (age, size, _) = age_and_size(&mut self.dice_after(skip), spire, old);
        form.about_height(age, size, spire)
    }

    /// About how high and how wide its crown the tree stands: its height in metres, and its
    /// crown's radius as the forest's.
    pub(super) fn about(&self) -> (f64, f64) {
        let Some(form) = self.kind.form() else {
            return (9.0, 0.0);
        };
        // What [`Planet::grow`] and the tree draw before the age: the yellowing, the shade of the
        // leaves and the shell.
        let skip = 2 + u64::from(!form.shades.is_empty());
        let spire = self.stand == Stand::Spire;
        let old = self.stand == Stand::Old;
        let (age, size, _) = age_and_size(&mut self.dice_after(skip), spire, old);
        (
            form.about_height(age, size, spire),
            form.about_radius(age, size),
        )
    }
}

/// The ground under a direction and the Biome of its column.
pub(super) struct Footing {
    /// The ground's distance from the centre along the way up, and the place itself.
    pub(super) radius: f64,
    pub(super) anchor: [f64; 3],
    pub(super) biome: BiomeId,
    pub(super) snowy: bool,
    /// Whether the ground is the Biome's own surface, its turf where it has one.
    pub(super) own: bool,
    /// Whether it is the bare shore of a row that has turf (#533).
    pub(super) bare: bool,
}

/// Salts that tell the Plants' streams of randomness from the other generators'.
pub(super) const SITE_SALT: u64 = 0x2d71_c3a4_90b5_e861;
pub(super) const COPSE_SALT: u64 = 0x58e3_0f1d_a2c6_47b9;
pub(super) const DRIFT_SALT: u64 = 0x31c7_a9e2_5d08_b64f;
pub(super) const PATCH_SALT: u64 = 0x74a2_e1b8_09cd_35f6;
/// How wide a drift of flowers is, in Voxels: 25.6 m, and a patch of mushrooms 12.8 m.
pub(super) const DRIFT_CELL: i32 = 512;
pub(super) const PATCH_CELL: i32 = 256;
/// Drifts and patches are where their noise is above this, and the share of a flower's or a
/// mushroom's chance that a place outside them has.
pub(super) const DRIFT_FROM: f64 = 0.3;
pub(super) const PATCH_FROM: f64 = 0.45;
pub(super) const STRAY: f64 = 0.08;
/// Ground that the map says is under this slope has no tilt probed under a clump of cover (a
/// rise over a run), and the distance at which the probes are taken, in metres.
pub(super) const FLAT: f64 = 0.05;
pub(super) const PROBE: f64 = 1.5;
/// How wide the cells of [`Planet::layer_may_reach_point`] are, in Voxels (51 m).
pub(super) const POINT_CELL: f64 = 512.0;
/// How wide a copse noise's patches are, in Voxels: a power of two, 102 m.
pub(super) const COPSE_CELL: i32 = 2048;
/// A copse's patches are where the noise is above this; elsewhere only lone trees.
pub(super) const COPSE_FROM: f64 = 0.18;
/// The noise of the groups of spires (#522): its salt, how wide its patches are in Voxels (26 m)
/// and where a patch starts. Outside them a spire stands alone ([`STRAY`]).
pub(super) const SPIRE_SALT: u64 = 0x5b1e_9d47_2a6c_f083;
pub(super) const SPIRE_CELL: i32 = 512;
pub(super) const SPIRE_FROM: f64 = 0.3;
/// The share of a copse's chance that a lone tree outside a patch has.
pub(super) const LONE: f64 = 0.04;

impl Planet {
    /// Whether the Biomes that can weigh at any point in the hull of `points` grow Plants of a
    /// `layer` that stand (for the trees: those with a tree kind, a cactus or logs): where a brick
    /// may have one (the ground cover's: those with a `cover` list). A Plant's Biome is one of the
    /// four texels' of the blend, which weighs over [`BLEND_FLOOR`](crate::world_map::BLEND_FLOOR) up
    /// to a texel and a half from its centre, not the nearest texel's only
    /// ([`WorldMap::ground_over`](crate::world_map::WorldMap::ground_over), which reads the texels'
    /// weights). A box over more than three cells, or over two faces, may.
    pub(super) fn country(&self, layer: Layer, points: &[[f64; 3]], size: f64) -> bool {
        let table = biomes::table();
        if layer == Layer::Giants && self.grove_near(points) {
            return true;
        }
        self.map.ground_over_sized(points, size).is_none_or(|set| {
            set.biomes().iter().any(|&b| match layer {
                Layer::Middle => {
                    let row = table.get(b);
                    row.young + row.bushes > 0.0
                }
                _ => layer_entries(layer, table.get(b)).next().is_some(),
            })
        })
    }

    /// The ground at the direction `up` and what grows there: its height with the detail and the
    /// rivers' channels, the column's Biome, the map's slope, and whether the ground is snow.
    /// `None` where it is under water or bare rock that steep ground shows.
    pub(super) fn plant_spot(&self, up: [f64; 3]) -> Option<Spot> {
        let mut cache = detail::Cache::default();
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        self.plant_spot_with(up, fields, &blend, LAND_MIN, None, &mut cache)
    }

    /// Whether a Plant can stand on the ground at the direction `up`.
    #[cfg(test)]
    pub(crate) fn plant_can_stand(&self, up: [f64; 3]) -> bool {
        self.plant_spot(up).is_some()
    }

    /// [`Planet::plant_spot`] with the map's fields and blend at `up` already read, and, if `cube`
    /// is the corner of a cube of sites, `None` before the rest is worked out if the ground there
    /// is not in that cube (the anchor of a Plant is in its own cube).
    pub(super) fn plant_spot_with(
        &self,
        up: [f64; 3],
        fields: crate::world_map::Fields,
        blend: &crate::world_map::Blend,
        floor: f64,
        cube: Option<[f64; 3]>,
        cache: &mut detail::Cache,
    ) -> Option<Spot> {
        let footing = self.footing(up, fields, blend, floor, cube, cache)?;
        let texel = self.map.warped_texel(up);
        let moisture = biomes::moisture_share(texel.moisture);
        Some(Spot {
            up,
            anchor: footing.anchor,
            slope: blend.slope,
            biome: footing.biome,
            snowy: footing.snowy,
            moisture,
            temperature: biomes::temperature_celsius(texel.temperature),
            map_height: texel.elevation_voxels() / M,
            own: footing.own,
            bare: footing.bare,
        })
    }

    /// The part of [`Planet::plant_spot_with`] that the blades of grass (#434) ask too: the
    /// ground along `up` and its column, without what only a Plant wants to know.
    pub(super) fn footing(
        &self,
        up: [f64; 3],
        fields: crate::world_map::Fields,
        blend: &crate::world_map::Blend,
        floor: f64,
        cube: Option<[f64; 3]>,
        cache: &mut detail::Cache,
    ) -> Option<Footing> {
        let (relief, steepening) = self.relief_and_steepening(up, 1.0, fields, 1.0, cache);
        let height = fields.elevation + relief.offset;
        // `floor` is below the sea for a shore row (#533): only a river's water counts there. No
        // Plant on a Glacier (#418).
        if height < floor || relief.water > height.max(0.0) || fields.ice > height {
            return None;
        }
        let radius = self.shape.sea + height;
        let anchor = up.map(|u| u * radius);
        if let Some(low) = cube {
            let cell = f64::from(SITE_CELL);
            if (0..3).any(|a| anchor[a] < low[a] || anchor[a] >= low[a] + cell) {
                return None;
            }
        }
        let mut column = Column::new(
            blend,
            &self.mixer,
            self,
            anchor,
            radius,
            1.0,
            height,
            relief.bank,
            None,
            cache,
        );
        column.steepening = steepening;
        let biome = column.biome();
        let top = column.material(0.5);
        let row = biomes::table().get(biome);
        // Steep ground and the face of a beds' step show bare rock in place of the surface, and nothing grows in it.
        if row.surface != row.bedrock && column.bare(0.5) {
            return None;
        }
        let turf = row.turf.is_some_and(|turf| turf.material == top);
        Some(Footing {
            radius,
            anchor,
            biome,
            snowy: top == SNOW,
            own: top == row.surface || turf,
            bare: row.turf.is_some() && !turf,
        })
    }

    /// What keys the cubes of a `layer` in its cache: the Planet, and the share of its ground
    /// cover's candidates or of its trees' curtains that this Planet keeps (a thin Planet's
    /// cubes are not a full one's, and the cache is the process's).
    pub(super) fn sites_id(&self, layer: Layer) -> u64 {
        let id = self.caves.id();
        let bits = self.cover_density.to_bits();
        let curtains = self.curtain_density.to_bits();
        // What [`Tree::fitted`] changes of a tree as it is built.
        let id = if self.mass_from == MASS_LEVELS.0 && self.carve_up_to == CLUMP_UP_TO {
            id
        } else {
            let bits = self.carve_up_to.to_bits();
            let fit = [i32::from(self.mass_from), bits as i32, (bits >> 32) as i32];
            crate::hash(id, fit)
        };
        match layer {
            Layer::Trees if self.curtain_density >= 1.0 => id,
            Layer::Trees => crate::hash(id, [curtains as i32, (curtains >> 32) as i32, 0]),
            Layer::Undergrowth | Layer::Middle => {
                crate::hash(id ^ layer.salt(), [bits as i32, (bits >> 32) as i32, 0])
            }
            Layer::Giants => crate::hash(id ^ GIANT_SALT, [0; 3]),
        }
    }

    /// The cubes of sites from the one with `low` to the one with `high`: each as the Plants that
    /// are anchored in it, those cubes that have any, in the order of the cubes (x fastest, then y,
    /// then z).
    #[cfg(test)]
    pub(super) fn trees_in_box(&self, low: [f64; 3], high: [f64; 3]) -> Vec<Arc<Vec<Tree>>> {
        self.plants_in_box(Layer::Trees, low, high)
    }

    /// [`Planet::trees_in_box`] for the Plants of a `layer`, through that layer's cache. The
    /// cubes are the whole trees, as the tools, the tests and the hashes read every shape of
    /// them; the coarse cache's compact far entries are not read here.
    pub(super) fn plants_in_box(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        if layer == Layer::Giants {
            return self.giants_in_box(low, high);
        }
        self.plants_in_box_pruned(layer, Sites::of(layer), low, high, true, false)
    }

    /// [`Planet::plants_in_box`] for one point's query ([`Planet::plant_in`]), with the last few
    /// boxes of this thread kept: the Voxels beside and above a point ask the same cubes (what a
    /// walker or a ray goes through), and each ask takes a lock of the cache for every cube.
    /// Only the cubes that have Plants are returned.
    fn plants_at_point(&self, layer: Layer, low: [f64; 3], high: [f64; 3]) -> Rc<[Arc<Vec<Tree>>]> {
        /// The boxes kept a thread: two for each layer that a point asks.
        const KEPT: usize = 8;
        type Kept = (u64, [i32; 3], [i32; 3], Rc<[Arc<Vec<Tree>>]>);
        thread_local! {
            static MEMO: RefCell<(Vec<Kept>, usize)> = const { RefCell::new((Vec::new(), 0)) };
        }
        let cube = |c| cube_of(c, layer.cell());
        let (first, last) = (low.map(cube), high.map(cube));
        let id = self.sites_id(layer);
        let found = MEMO.with_borrow(|(kept, _)| {
            kept.iter()
                .find(|k| (k.0, k.1, k.2) == (id, first, last))
                .map(|k| k.3.clone())
        });
        if let Some(found) = found {
            return found;
        }
        let mut cubes = self.plants_in_box(layer, low, high);
        cubes.retain(|c| !c.is_empty());
        let cubes: Rc<[Arc<Vec<Tree>>]> = cubes.into();
        MEMO.with_borrow_mut(|(kept, next)| {
            let entry = (id, first, last, cubes.clone());
            if kept.len() < KEPT {
                kept.push(entry);
            } else {
                kept[*next] = entry;
                *next = (*next + 1) % KEPT;
            }
        });
        cubes
    }

    /// [`Planet::plants_in_box`] for the giants (#528), with the last boxes of this thread kept:
    /// neighbouring bricks ask the same cubes (a cube is 25.6 m), and where no giant grows, which is
    /// most of the Planet, the answer is empty and costs one look here rather than one at the
    /// cache for each of some hundred cubes. Only the cubes that have giants are returned.
    fn giants_in_box(&self, low: [f64; 3], high: [f64; 3]) -> Vec<Arc<Vec<Tree>>> {
        /// The boxes kept a thread, and the most cubes of a box worth keeping.
        const KEPT: usize = 8;
        const KEPT_CUBES: i64 = 1000;
        type Kept = (u64, [i32; 3], [i32; 3], Vec<Arc<Vec<Tree>>>);
        thread_local! {
            static MEMO: RefCell<(Vec<Kept>, usize)> = const { RefCell::new((Vec::new(), 0)) };
        }
        let cube = |c| cube_of(c, Layer::Giants.cell());
        let (first, last) = (low.map(cube), high.map(cube));
        let id = self.sites_id(Layer::Giants);
        let found = MEMO.with_borrow(|(kept, _)| {
            kept.iter()
                .find(|k| (k.0, k.1, k.2) == (id, first, last))
                .map(|k| k.3.clone())
        });
        if let Some(found) = found {
            return found;
        }
        let sites = Sites::of(Layer::Giants);
        let mut cubes = self.plants_in_box_pruned(Layer::Giants, sites, low, high, true, false);
        cubes.retain(|c| !c.is_empty());
        let count: i64 = (0..3).map(|a| i64::from(last[a] - first[a] + 1)).product();
        if count <= KEPT_CUBES {
            MEMO.with_borrow_mut(|(kept, next)| {
                let entry = (id, first, last, cubes.clone());
                if kept.len() < KEPT {
                    kept.push(entry);
                } else {
                    kept[*next] = entry;
                    *next = (*next + 1) % KEPT;
                }
            });
        }
        cubes
    }

    /// [`Planet::trees_in_box`] through the cache `sites`.
    #[cfg(test)]
    pub(super) fn trees_in_box_from(
        &self,
        sites: &Sites,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        self.trees_in_box_pruned(sites, low, high, true)
    }

    /// [`Planet::trees_in_box_from`], with `prune` for whether the blocks that the ground cannot
    /// be in are found a part of the box at a time and the compact far entries of the coarse
    /// cache are read (the same cubes, in the same order, either way: a test holds it to that).
    #[cfg(test)]
    pub(super) fn trees_in_box_pruned(
        &self,
        sites: &Sites,
        low: [f64; 3],
        high: [f64; 3],
        prune: bool,
    ) -> Vec<Arc<Vec<Tree>>> {
        self.plants_in_box_pruned(Layer::Trees, sites, low, high, prune, prune)
    }

    /// [`Planet::trees_in_box_pruned`] for the Plants of a `layer`. With `far`, a wide box
    /// reads the coarse cache's compact far entries ([`Tree::far`]); only the far bricks
    /// (levels [`FAR_FROM`] to [`MAX_LEVEL`]) ask it, and every shape they draw is kept.
    pub(super) fn plants_in_box_pruned(
        &self,
        layer: Layer,
        sites: &Sites,
        low: [f64; 3],
        high: [f64; 3],
        prune: bool,
        far: bool,
    ) -> Vec<Arc<Vec<Tree>>> {
        let cube = |c| cube_of(c, layer.cell());
        let (first, last) = (low.map(cube), high.map(cube));
        let id = self.sites_id(layer);
        // What is known of each block of the box that the ground can be in, in the order of the
        // blocks (x fastest, then y, then z). The blocks that the ground cannot be in are found a
        // part of the box at a time where the box is more than a few blocks: a wide box (a brick
        // of a coarse level is hundreds of cubes across) is mostly sky and rock, and asking each
        // block of it the same (and keeping what is asked) is the dear part, and floods the cache.
        let (b0, b1) = (first.map(block_of), last.map(block_of));
        let total = [0, 1, 2].map(|a| (b1[a] - b0[a] + 1) as usize);
        let mut at = Vec::new();
        if prune && total[0] * total[1] * total[2] > PRUNE_FROM {
            self.mark_blocks(layer, b0, b1, &mut at);
        } else {
            for z in b0[2]..=b1[2] {
                for y in b0[1]..=b1[1] {
                    for x in b0[0]..=b1[0] {
                        at.push([x, y, z]);
                    }
                }
            }
        }
        at.sort_unstable_by_key(|b| (b[2], b[1], b[0]));
        // A box over many blocks reads whole blocks of the coarse cache (#431): each block's
        // non-empty cubes in the order of the cubes, clipped to the cubes of this box, which is
        // the order that the loop below gives.
        if far && sites.coarse_enabled() && total[0] * total[1] * total[2] > PRUNE_FROM {
            let mut cubes = Vec::new();
            let entries: Vec<([i32; 3], Arc<CoarseEntry>)> = at
                .iter()
                .map(|&b| (b, self.coarse_entry(layer, sites, id, b)))
                .collect();
            // The order of the cubes of the box: z, then y, then x, as the loop below gives.
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    let row = (block_of(z), block_of(y));
                    let from = entries.partition_point(|(b, _)| (b[2], b[1]) < row);
                    for (b, entry) in entries[from..].iter() {
                        if (b[2], b[1]) != row {
                            break;
                        }
                        let xs = first[0].max(b[0] * BLOCK);
                        let xe = last[0].min(b[0] * BLOCK + BLOCK - 1);
                        let base = 16 * (z - b[2] * BLOCK) + 4 * (y - b[1] * BLOCK);
                        for x in xs..=xe {
                            let bit = (base + (x - b[0] * BLOCK)) as u32;
                            if entry.mask & (1u64 << bit) == 0 {
                                continue;
                            }
                            let rank = (entry.mask & ((1u64 << bit) - 1)).count_ones() as usize;
                            cubes.push(entry.lists[rank].clone());
                        }
                    }
                }
            }
            return cubes;
        }
        let mut blocks: Vec<State> = at
            .iter()
            .map(|&b| self.block_state(layer, sites, id, b))
            .collect();
        let mut cubes = Vec::new();
        // The blocks of one row are a run of `blocks`, the same for the four rows of cubes (in y)
        // that a block holds: found once for them.
        let (mut found_row, mut from) = (None, 0);
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                // The blocks of this row of cubes, along x.
                let row = (block_of(z), block_of(y));
                if found_row != Some(row) {
                    from = blocks.partition_point(|s| (s.block.at[2], s.block.at[1]) < row);
                    found_row = Some(row);
                }
                for state in blocks[from..].iter_mut() {
                    let at = state.block.at;
                    if (at[2], at[1]) != row {
                        break;
                    }
                    let xs = first[0].max(at[0] * BLOCK);
                    let xe = last[0].min(at[0] * BLOCK + BLOCK - 1);
                    // The cubes of this row in this block that may hold a Plant: most of those
                    // of a box are known to hold none, and are passed over together.
                    let base = bit_of([at[0] * BLOCK, y, z]);
                    let asked = (xs..=xe).fold(0u64, |mask, x| mask | 1 << (x - at[0] * BLOCK));
                    let mut open = asked & !(state.block.empty >> base);
                    while open != 0 {
                        let x = at[0] * BLOCK + open.trailing_zeros() as i32;
                        open &= open - 1;
                        let cube = [x, y, z];
                        let bit = 1u64 << bit_of(cube);
                        let kept = if state.block.known & bit != 0 {
                            sites.cube(id, cube)
                        } else {
                            None
                        };
                        let trees = match kept {
                            Some(trees) => trees,
                            None => {
                                let made = self.make_plants(layer, cube);
                                state.block.known |= bit;
                                state.dirty = true;
                                if made.is_empty() {
                                    state.block.empty |= bit;
                                    continue;
                                }
                                let made = Arc::new(made);
                                sites.keep_cube(id, cube, made.clone());
                                made
                            }
                        };
                        cubes.push(trees);
                    }
                }
            }
        }
        for state in blocks.iter().filter(|s| s.dirty) {
            sites.keep_block(state.block);
        }
        cubes
    }

    /// Whether any Plant in the box of cubes from `low` to `high` is one that `reaches`: found a
    /// block at a time, and stops at the first that does, so that a box with a Plant that reaches
    /// it (most boxes in a forest) is not read to the end. The answer is that of asking
    /// [`Planet::trees_in_box`] for them all.
    pub(super) fn any_plant_in_box(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
        reaches: impl Fn(&Tree) -> bool,
    ) -> bool {
        let sites = Sites::of(layer);
        let cube = |c| cube_of(c, layer.cell());
        let (first, last) = (low.map(cube), high.map(cube));
        let id = self.sites_id(layer);
        let (b0, b1) = (first.map(block_of), last.map(block_of));
        let total = [0, 1, 2].map(|a| (b1[a] - b0[a] + 1) as usize);
        let mut at = Vec::new();
        self.mark_blocks(layer, b0, b1, &mut at);
        if sites.coarse_enabled() && total[0] * total[1] * total[2] > PRUNE_FROM {
            for b in at {
                let entry = self.coarse_entry(layer, sites, id, b);
                let mut sel = entry.mask & coarse_mask(b, first, last);
                while sel != 0 {
                    let bit = sel.trailing_zeros();
                    let rank = (entry.mask & ((1u64 << bit) - 1)).count_ones() as usize;
                    if entry.lists[rank].iter().any(&reaches) {
                        return true;
                    }
                    sel &= sel - 1;
                }
            }
            return false;
        }
        for b in at {
            let mut state = self.block_state(layer, sites, id, b);
            let mut found = false;
            'cubes: for i in 0..64u32 {
                let cube = [
                    b[0] * BLOCK + (i % 4) as i32,
                    b[1] * BLOCK + (i / 4 % 4) as i32,
                    b[2] * BLOCK + (i / 16) as i32,
                ];
                if (0..3).any(|a| cube[a] < first[a] || cube[a] > last[a]) {
                    continue;
                }
                if let Some(trees) = self.cube_in(layer, sites, id, &mut state, cube)
                    && trees.iter().any(&reaches)
                {
                    found = true;
                    break 'cubes;
                }
            }
            if state.dirty {
                sites.keep_block(state.block);
            }
            if found {
                return true;
            }
        }
        false
    }

    /// The coarse-cache entry of the block at `at` (#431): the block's non-empty cubes in
    /// ascending [`bit_of`] order, from the cache or made through the cube cache and kept. The
    /// cubes' Plants are kept as compact far copies ([`Tree::far`]), since only far bricks and
    /// the reaches they ask read them.
    pub(super) fn coarse_entry(
        &self,
        layer: Layer,
        sites: &Sites,
        id: u64,
        at: [i32; 3],
    ) -> Arc<CoarseEntry> {
        if let Some(entry) = sites.coarse(id, at) {
            return entry;
        }
        let mut state = self.block_state(layer, sites, id, at);
        let mut mask = 0u64;
        let mut lists = Vec::new();
        for bit in 0..64u32 {
            let cube = [
                at[0] * BLOCK + (bit % 4) as i32,
                at[1] * BLOCK + (bit / 4 % 4) as i32,
                at[2] * BLOCK + (bit / 16) as i32,
            ];
            if let Some(trees) = self.cube_in(layer, sites, id, &mut state, cube) {
                mask |= 1u64 << bit;
                lists.push(Arc::new(trees.iter().map(Tree::far).collect()));
            }
        }
        if state.dirty {
            sites.keep_block(state.block);
        }
        let entry = Arc::new(CoarseEntry {
            planet: id,
            at,
            mask,
            lists,
        });
        sites.keep_coarse(Arc::clone(&entry));
        entry
    }

    /// The Plants of the cube from the cache, or made and kept (and `state`, the cube's block, says
    /// what is known of it now); `None` if it has none.
    pub(super) fn cube_in(
        &self,
        layer: Layer,
        sites: &Sites,
        id: u64,
        state: &mut State,
        cube: [i32; 3],
    ) -> Option<Arc<Vec<Tree>>> {
        let bit = 1u64 << bit_of(cube);
        if state.block.empty & bit != 0 {
            return None;
        }
        if state.block.known & bit != 0
            && let Some(trees) = sites.cube(id, cube)
        {
            return Some(trees);
        }
        let made = self.make_plants(layer, cube);
        state.block.known |= bit;
        state.dirty = true;
        if made.is_empty() {
            state.block.empty |= bit;
            return None;
        }
        let made = Arc::new(made);
        sites.keep_cube(id, cube, made.clone());
        Some(made)
    }

    /// Adds to `found` the blocks from `b0` to `b1` that the ground can be in, found a part of the
    /// box at a time: a part that the ground cannot be in, by the bounds on the ground over the
    /// whole of it, has none, and a part of a few blocks is left to each block's own test
    /// ([`Planet::empty_cubes`], which these bounds only spare asking).
    pub(super) fn mark_blocks(
        &self,
        layer: Layer,
        b0: [i32; 3],
        b1: [i32; 3],
        found: &mut Vec<[i32; 3]>,
    ) {
        let cell = f64::from(layer.cell());
        let low = b0.map(|b| f64::from(b * BLOCK) * cell);
        let high = b1.map(|b| f64::from((b + 1) * BLOCK) * cell);
        let (near, far) = radii_of_box(low, high);
        let size = [0, 1, 2].map(|a| b1[a] - b0[a] + 1);
        let blocks = size[0] * size[1] * size[2];
        // Nothing grows at the origin (see `make_trees`).
        if far < cell * 2.0 {
            return;
        }
        if blocks > 1 && near >= self.sea_radius() / 2.0 {
            let (under, over) = self.ground_range_loose(&Self::box_points(low, high), 1.0);
            let slack = 2.0;
            if far < self.shape.sea + under - slack
                || near > self.shape.sea + over + slack
                || self.shape.sea + over + slack < self.shape.sea + DEEPEST
            {
                return;
            }
        }
        if blocks <= PRUNE_LEAF {
            for z in b0[2]..=b1[2] {
                for y in b0[1]..=b1[1] {
                    for x in b0[0]..=b1[0] {
                        found.push([x, y, z]);
                    }
                }
            }
            return;
        }
        // Halve the longest side.
        let axis = (0..3).max_by_key(|&a| size[a]).unwrap_or(0);
        let mid = b0[axis] + size[axis] / 2;
        let (mut first_hi, mut second_lo) = (b1, b0);
        first_hi[axis] = mid - 1;
        second_lo[axis] = mid;
        self.mark_blocks(layer, b0, first_hi, found);
        self.mark_blocks(layer, second_lo, b1, found);
    }

    /// What is known of the block at `at`, from the cache or made: the cubes that the ground
    /// cannot be in, by the bounds that a brick is decided by, are known to be empty.
    pub(super) fn block_state(&self, layer: Layer, sites: &Sites, id: u64, at: [i32; 3]) -> State {
        if let Some(block) = sites.block(id, at) {
            return State {
                block,
                dirty: false,
            };
        }
        let none = self.empty_cubes(layer, at);
        let block = Block {
            planet: id,
            at,
            known: none,
            empty: none,
        };
        State { block, dirty: true }
    }

    /// The cubes of the block at `at` (in blocks) that no Plant can be anchored in, a bit each
    /// ([`bit_of`]): the ground over the block, by the bounds on the Planet's ground (the
    /// detail's, the map's and the channels'), is not within reach (the slack of a candidate's own
    /// test) of the cube's radii.
    pub(super) fn empty_cubes(&self, layer: Layer, at: [i32; 3]) -> u64 {
        let cell = f64::from(layer.cell());
        let low = at.map(|b| f64::from(b * BLOCK) * cell);
        let high = low.map(|c| c + f64::from(BLOCK) * cell);
        let (near, far) = radii_of_box(low, high);
        // Nothing grows at the origin (see `make_trees`), and the bounds are of directions.
        if far < cell * 2.0 {
            return !0;
        }
        if near < self.sea_radius() / 2.0 {
            return 0;
        }
        let corners = Self::box_points(low, high);
        let (under, over) = self.ground_range_loose(&corners, 1.0);
        let slack = 2.0;
        let outside = |near: f64, far: f64| {
            far < self.shape.sea + under - slack || near > self.shape.sea + over + slack
        };
        if outside(near, far) || self.shape.sea + over + slack < self.shape.sea + DEEPEST {
            return !0;
        }
        // A Plant's anchor is in its own cube, on the ground: a cube off the ground's range has none.
        let mut empty = 0;
        for i in 0..64i32 {
            let cube = [i % BLOCK, i / BLOCK % BLOCK, i / (BLOCK * BLOCK)];
            let l: [f64; 3] = std::array::from_fn(|a| low[a] + f64::from(cube[a]) * cell);
            let (near, far) = radii_of_box(l, l.map(|c| c + cell));
            if outside(near, far) {
                empty |= 1u64 << i;
            }
        }
        empty
    }

    /// Makes the Plants anchored in the cube: nothing in it depends on the order it is asked in,
    /// or on the mip level of the brick that asks.
    #[cfg(test)]
    pub(super) fn make_trees(&self, cube: [i32; 3]) -> Vec<Tree> {
        self.make_plants(Layer::Trees, cube)
    }

    /// [`Planet::make_trees`] for the Plants of a `layer`.
    pub(super) fn make_plants(&self, layer: Layer, cube: [i32; 3]) -> Vec<Tree> {
        SCRATCH.with(|scratch| {
            let cache = &mut *scratch.borrow_mut();
            let sites = self.plant_sites_in(layer, cube, cache);
            // The trees of the cubes round this one will ask for these.
            if layer == Layer::Trees && !sites.is_empty() {
                keep_neighbours(self.sites_id(layer), cube, self.neighbours_in(&sites));
            }
            sites
                .into_iter()
                .map(|site| self.grow(site, cache))
                .collect()
        })
    }

    /// The candidates of the cube `cube` of sites of a `layer` that are Plants, none of them grown.
    pub(super) fn plant_sites_in(
        &self,
        layer: Layer,
        cube: [i32; 3],
        cache: &mut detail::Cache,
    ) -> Vec<Site> {
        let cell = f64::from(layer.cell());
        let low = cube.map(|c| f64::from(c) * cell);
        // The origin has no direction, and nothing grows there.
        if distance(low) < cell * 2.0 {
            return Vec::new();
        }
        // A cube's sites are the same whatever this thread made before it (below), and the
        // crowding of a cube's trees asks for the sites of the cubes round it before those cubes
        // are built themselves: keep the last few of the trees' layer.
        const KEPT: usize = 2048;
        type Entry = (u64, [i32; 3], Vec<Site>);
        thread_local! {
            static SITES: RefCell<Vec<Option<Entry>>> = const { RefCell::new(Vec::new()) };
        }
        let key = (layer == Layer::Trees).then(|| self.sites_id(layer));
        if let Some(id) = key {
            let slot = crate::hash(id, cube) as usize % KEPT;
            let found = SITES.with(|kept| {
                kept.borrow()
                    .get(slot)?
                    .as_ref()
                    .filter(|(planet, at, _)| *planet == id && *at == cube)
                    .map(|(_, _, sites)| sites.clone())
            });
            if let Some(sites) = found {
                return sites;
            }
        }
        // The Plants of a cube are the same whatever this thread made before it.
        cache.forget_near();
        let sites: Vec<Site> = (0..layer.slots())
            .filter_map(|slot| match layer {
                Layer::Giants => self.giant_candidate(cube, slot, cache),
                _ => self.plant_candidate(layer, cube, low, slot, cache),
            })
            .collect();
        // The neighbours are read once every candidate's height is worked out: reading them uses
        // the detail's cache, which decides the last digits of a height.
        let sites = if layer == Layer::Middle {
            sites
                .into_iter()
                .filter_map(|site| self.middle_site(site, cache))
                .collect()
        } else {
            sites
        };
        if let Some(id) = key {
            let slot = crate::hash(id, cube) as usize % KEPT;
            SITES.with(|kept| {
                let kept = &mut *kept.borrow_mut();
                if kept.is_empty() {
                    kept.resize_with(KEPT, || None);
                }
                kept[slot] = Some((id, cube, sites.clone()));
            });
        }
        sites
    }

    /// The Plant of the candidate `slot` of the cube `cube` of sites of the `layer` (`low` its
    /// corner), if the candidate is one (see the module's text; the ground cover's has the rank
    /// that a machine's density thins by, and stands only on the Biome's own ground).
    pub(super) fn plant_candidate(
        &self,
        layer: Layer,
        cube: [i32; 3],
        low: [f64; 3],
        slot: u64,
        cache: &mut detail::Cache,
    ) -> Option<Site> {
        let mut dice = Dice {
            seed: self.map.seed()
                ^ SITE_SALT
                ^ layer.salt()
                ^ slot.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            cube,
            drawn: 0,
        };
        let cell = f64::from(SITE_CELL);
        let pick = dice.next();
        let point: [f64; 3] = std::array::from_fn(|a| low[a] + dice.next() * cell);
        let weight = dice.next();
        // The ground cover's candidate has a rank, always drawn at the same place, so that the
        // candidates that a thin machine keeps are a subset of what a full one has, bit for bit.
        let rank = (layer != Layer::Trees).then(|| dice.next());
        let radius = distance(point);
        let up = point.map(|c| c / radius);
        let (near, far) = chord(up, low, cell)?;
        // The density is the same whichever way the cube lies against up: a long chord keeps less.
        if weight * (far - near) >= cell {
            return None;
        }
        // A redwood grove (#528) keeps few of the ordinary trees' candidates under its giants.
        if layer == Layer::Trees {
            let grove = self.grove_share(up);
            if grove > 0.0 && self.shaded_out(cube, slot, grove) {
                return None;
            }
        }
        let moved = self.map.warped_direction(up, 1.0, &mut cache.warp);
        let fields = self.map.fields_at_map(moved);
        let ground = self.shape.sea + fields.elevation;
        // The beds move the ground no further than this Planet's strongest ones do.
        let slack = f64::from(DETAIL_REACH) - strata::STEP_REACH + self.strata.most() + 2.0;
        let lowest = lowest_floor(layer);
        if far < ground - slack || near > ground + slack || ground + slack < self.shape.sea + lowest
        {
            return None;
        }
        // The ground at `up` is within the detail's bounds at the map's fields of the map's
        // elevation, and the channels' of the rivers and lakes that reach it (the bounds that a
        // brick is decided by): a few metres where the ground is calm, and not the whole reach of
        // the detail. A cube that the ground cannot be in is left out here, before its height is
        // worked out (the dearest part of a candidate).
        // The beds' step at `up` (#418) rises with the height, so the moved ends bound it.
        let steps = self
            .strata
            .at(&self.map, up, fields.rough, 1.0, &mut cache.strata);
        let window = |detail: (f64, f64), cache: &mut detail::Cache| {
            let moved_by_beds =
                |d: f64| d + steps.map_or(0.0, |steps| steps.shift(fields.elevation + d));
            let (down, above) = (moved_by_beds(detail.0), moved_by_beds(detail.1));
            let (under, over) = match cache.near(&self.map, up, 1.0).map(|near| {
                near.bounds_moved(
                    &[moved],
                    (fields.elevation, fields.elevation),
                    (down, above),
                )
            }) {
                Some(b) if b.reached => (b.low, b.high),
                _ => (fields.elevation + down, fields.elevation + above),
            };
            (self.shape.sea + under - 2.0, self.shape.sea + over + 2.0)
        };
        let (under, over) = window(Detail::height_bounds_at(fields), cache);
        if far < under || near > over || over < self.shape.sea + lowest {
            return None;
        }
        let (fields, blend) = self.map.fields_and_blend_on_map(moved);
        let table = biomes::table();
        // The Biomes that the column there can take: at its own place, and where the Biomes' own
        // warp moves it (#362).
        let frayed = self.map.frayed_blend(up, 1.0, &mut cache.warp);
        let most = blend
            .biomes
            .iter()
            .chain(&frayed.biomes)
            .map(|&id| most_of(layer, table.get(id)))
            .fold(0.0, f64::max);
        // A planting in a line (#523) takes its candidate whatever the row's density is.
        let planted = (layer == Layer::Trees
            && blend
                .biomes
                .iter()
                .chain(&frayed.biomes)
                .any(|&id| has_row(table.get(id))))
        .then(|| self.planting(up))
        .flatten();
        // The least pick of any of the Biomes' chances is under the most any of them has.
        if pick >= most * 1.3 && planted.is_none() {
            return None;
        }
        // Closer still: the coarse octaves of the detail as they are at `up`, and only the fine
        // ones as their bounds, a few metres, before the whole height is worked out.
        let (under, over) = window(
            self.detail
                .height_bounds_near(up, 1.0, fields, &self.map, cache),
            cache,
        );
        // Under [`LAND_MIN`] only where a shore row may take the column.
        let floor = floor_of(layer, blend.biomes.into_iter().chain(frayed.biomes));
        if far < under || near > over || over < self.shape.sea + floor {
            return None;
        }
        let spot = self.plant_spot_with(up, fields, &blend, floor, Some(low), cache)?;
        let anchor = spot.anchor;
        if (0..3).any(|a| anchor[a] < low[a] || anchor[a] >= low[a] + cell) {
            return None;
        }
        // Cover stands on the Biome's own ground, not on snow, a bank, steep bare rock or the bare
        // mud of a shore.
        if layer == Layer::Undergrowth && (!spot.own || spot.bare || spot.snowy) {
            return None;
        }
        let row = table.get(spot.biome);
        // What the middle storey's candidate is waits for its neighbours (`middle`).
        if layer == Layer::Middle {
            return (spot.own && pick < row.young + row.bushes).then_some(Site {
                spot,
                kind: Kind::Bush,
                stand: Stand::Plain,
                dice,
            });
        }
        let chance = |kind: Kind, mode: Mode, density: f64| {
            density
                * kind.pack()
                * match mode {
                    Mode::Copse => self.copse_share(anchor),
                    Mode::Spire => self.drift_share(anchor, SPIRE_SALT, SPIRE_CELL, SPIRE_FROM),
                    Mode::Drift => self.drift_share(anchor, DRIFT_SALT, DRIFT_CELL, DRIFT_FROM),
                    Mode::Patch => self.drift_share(anchor, PATCH_SALT, PATCH_CELL, PATCH_FROM),
                    // Shares of the others' trees, or plantings of their own (`mix`).
                    Mode::Bank | Mode::Grove | Mode::Row => 0.0,
                    _ => 1.0,
                }
        };
        // A thin machine leaves out clumps that a character walks through, never a bush (#534):
        // by the rank, after every other draw, so that what it keeps is the full Planet's.
        let thinned = |kind: Kind| {
            !matches!(kind, Kind::Bush | Kind::Shrub)
                && layer == Layer::Undergrowth
                && rank.is_some_and(|rank| rank >= self.cover_density)
        };
        if let Some(kind) = planted.and_then(|u| row_kind(row, &spot, u)) {
            if thinned(kind) {
                return None;
            }
            let stands = floor >= LAND_MIN || self.stands(kind, Stand::Plain, row.shore, anchor);
            return (spot.slope <= kind.max_slope() && stands).then_some(Site {
                spot,
                kind,
                stand: Stand::Plain,
                dice,
            });
        }
        let mut entries: Vec<(Kind, Mode, f64)> = layer_entries(layer, row)
            .map(|(kind, mode, density)| (kind, mode, chance(kind, mode, density)))
            .collect();
        // A forest has patches, its mix follows the Climate and some of it is old (#523).
        let forest =
            (layer == Layer::Trees).then(|| self.forest(row, &spot, &mut entries, &mut dice));
        // By the sea, each kind keeps to its own ground (`mangrove`). The ground cover of a shore
        // row is on its turf down to `floor`, in the channels too, which are open of trunks only.
        if layer == Layer::Undergrowth {
            if !row.shore && distance(anchor) - self.shape.sea < LAND_MIN {
                return None;
            }
        } else if floor < LAND_MIN {
            entries.retain(|e| self.stands(e.0, Stand::Plain, row.shore, anchor));
        }
        let total: f64 = entries.iter().map(|e| e.2).sum();
        if pick >= total.min(1.0) {
            return None;
        }
        // The chances can add to more than one where a Biome is dense: the pick still accepts
        // every candidate then, and the kind is drawn in proportion to its chance.
        let sel = if total > 1.0 {
            dice.next() * total
        } else {
            pick
        };
        let mut acc = 0.0;
        for (kind, mode, chance) in entries {
            acc += chance;
            if sel >= acc {
                continue;
            }
            // This entry's: the place must be one it grows in.
            if spot.slope > kind.max_slope() {
                return None;
            }
            if mode == Mode::Riparian && !self.by_water(up) {
                return None;
            }
            if spot.snowy && kind == Kind::Cactus {
                return None;
            }
            let stand = match mode {
                Mode::Spire => Stand::Spire,
                _ if forest.is_some_and(|f| f.old) => Stand::Old,
                _ => Stand::Plain,
            };
            if thinned(kind) {
                return None;
            }
            let kind = match forest {
                Some(forest) if kind.leaf().is_some() && stand != Stand::Spire => {
                    self.substitute(row, &spot, kind, &forest, &mut dice)
                }
                _ => kind,
            };
            return Some(Site {
                spot,
                kind,
                stand,
                dice,
            });
        }
        None
    }

    /// The share of a copse's chance at `anchor`: all of it in a patch of the noise, and a few
    /// lone trees outside.
    pub(super) fn copse_share(&self, anchor: [f64; 3]) -> f64 {
        let at = anchor.map(|c| c.round() as i32);
        let n = crate::value_noise(self.map.seed() ^ COPSE_SALT, at, COPSE_CELL, &mut None);
        if 0.5 + 0.5 * n > COPSE_FROM + 0.5 {
            1.0
        } else {
            LONE
        }
    }

    /// The share of a flower's or a mushroom's chance at `anchor`: all of it in a drift (or patch) of
    /// the noise of `salt`, `cell` Voxels wide, where the noise is over `from`, and [`STRAY`] of it
    /// outside.
    pub(super) fn drift_share(&self, anchor: [f64; 3], salt: u64, cell: i32, from: f64) -> f64 {
        let at = anchor.map(|c| c.round() as i32);
        let n = crate::value_noise(self.map.seed() ^ salt, at, cell, &mut None);
        if n > from { 1.0 } else { STRAY }
    }

    /// Whether the direction `up` is within [`BAND`] metres of the water of a river or a lake.
    pub(super) fn by_water(&self, up: [f64; 3]) -> bool {
        Near::build(&self.map, &[up], 1.0).is_some_and(|near| near.within(up, BAND))
    }

    /// Grows the Plant of `site`.
    pub(super) fn grow(&self, site: Site, cache: &mut detail::Cache) -> Tree {
        let shaping = site.kind.form().map(|f| {
            // A young tree of the middle storey is too small to answer its place.
            if site.stand == Stand::Under {
                Shaping::even(1.0)
            } else {
                self.shaping(&f.reacts, &site, cache)
            }
        });
        self.grow_shaped(site, shaping)
    }

    /// The Plant of `site`, a species' shaped by `shaping` (`None` for what has no species).
    pub(super) fn grow_shaped(&self, site: Site, shaping: Option<Shaping>) -> Tree {
        // Its fate is a draw of its own (`dead`), so a live tree is the same whatever it is.
        let dead = self.fate(&site).map(|fate| self.dead_tree(&site, fate));
        // A fallen trunk is not bent or leant by its place, and no fire stands against it.
        let shaping = match dead {
            Some(Dead::Fallen(_)) => shaping.map(|s| dead::straight(&s)),
            _ => shaping,
        };
        let scar = match dead {
            Some(Dead::Fallen(_)) => None,
            _ => self.scar(&site),
        };
        let Site {
            spot,
            kind,
            stand,
            mut dice,
        } = site;
        let (spot, dice) = (&spot, &mut dice);
        // Leaves are yellower in a dry Climate: a draw against how dry the place is.
        let dry = ((0.65 - spot.moisture) / 0.35).clamp(0.0, 1.0);
        let yellow = dice.next() < dry;
        let flower = if kind.layer() == Layer::Undergrowth {
            dice.next()
        } else {
            0.0
        };
        let leaf = kind.leaf().map(|m| {
            let shades = kind.leaf_shades();
            // One shade a tree, and one a bush or shrub (#434): theirs is the clump's colour draw,
            // so that no other draw moves and they keep their shapes.
            let draw = match kind {
                Kind::Bush | Kind::Shrub => Some(flower),
                _ if kind.layer() != Layer::Undergrowth && !shades.is_empty() => Some(dice.next()),
                _ => None,
            };
            let yellows = kind.form().is_some_and(|f| f.yellows);
            let shade = draw.map_or(m, |draw| {
                shades[((draw * shades.len() as f64) as usize).min(shades.len() - 1)]
            });
            if (kind == Kind::Bush || yellows) && yellow {
                DRY_LEAVES
            } else if kind == Kind::Shrub && yellow {
                SAVANNA_LEAVES
            } else {
                shade
            }
        });
        // The colour of a clump of flowers and the caps of a clump of mushrooms are one draw.
        let leaf = leaf.or(match kind {
            Kind::Flowers => Some(cover::flower_of(flower)),
            Kind::Mushroom => Some(cover::cap_of(flower)),
            _ => None,
        });
        let fallen = (kind == Kind::FallenGiant).then(|| {
            let half = dice.between(FALLEN_HALF);
            let (x, y) = (dice.between((-1.0, 1.0)), dice.between((-1.0, 1.0)));
            let n = (x * x + y * y).sqrt().max(1e-6);
            let heading = [x / n, y / n];
            let ends = self.fallen_ends(spot, heading, half);
            Extra::Fallen(half, heading, ends, self.grove_share(spot.up) > 0.0)
        });
        let extra = match shaping {
            _ if kind.layer() == Layer::Undergrowth => Extra::Tilt(self.ground_tilt(spot)),
            Some(shaping) => Extra::Placed(shaping, stand, dead),
            None => Extra::Nothing,
        };
        let extra = fallen.unwrap_or(extra);
        // Moss goes by the Biome's cover, as before the trees answered their place.
        let biome = biomes::table().get(spot.biome);
        let cover = crowd_of(biome);
        let mut tree = Tree::new(spot.anchor, spot.up, kind, spot.snowy, leaf, dice, extra);
        tree.scar = scar;
        let tree = tree
            .mossy(spot.moisture, cover)
            .draped(&biome.name, self.curtain_density)
            .fitted(kind.layer(), self.mass_from, self.carve_up_to);
        if kind == Kind::Mangrove {
            let foot = dot(spot.anchor, spot.anchor).sqrt() - self.shape.sea;
            tree.crown_above(CROWN_CLEAR - foot)
        } else {
            tree
        }
    }

    /// How much the ground rises along the frame's ahead and across at the clump of cover at `spot`,
    /// a metre a metre, from the ground a metre and a half away (none on ground that the map says is
    /// nearly flat, and no more than 0.4 either way: a steeper clump has a smaller scatter, see
    /// `cover::Builder::spread`).
    pub(super) fn ground_tilt(&self, spot: &Spot) -> [f64; 2] {
        if spot.slope < FLAT {
            return [0.0; 2];
        }
        let (ahead, aside) = tangents(spot.up);
        let here = self.ground_height(spot.anchor);
        let probe = |way: [f64; 3]| {
            let rise = self.ground_height(plus(spot.anchor, way, PROBE * M)) - here;
            (rise / (PROBE * M)).clamp(-0.4, 0.4)
        };
        [probe(ahead), probe(aside)]
    }

    /// How high, in metres above its middle, the ground is at the two ends of a fallen giant
    /// that lies along `heading`, `half` metres either way (within [`FALLEN_DIP`]).
    pub(super) fn fallen_ends(&self, spot: &Spot, heading: [f64; 2], half: f64) -> [f64; 2] {
        let (ahead, aside) = tangents(spot.up);
        let along: [f64; 3] =
            std::array::from_fn(|a| ahead[a] * heading[0] + aside[a] * heading[1]);
        let here = self.ground_height(spot.anchor);
        [-1.0, 1.0].map(|d| {
            let at = self.ground_height(plus(spot.anchor, along, d * half * M));
            ((at - here) / M).clamp(-FALLEN_DIP, FALLEN_DIP)
        })
    }

    /// Whether a Plant may reach the box from `low` to `high`: the box widened by [`UP_REACH`], the
    /// most that a Plant is high, is over a country that has Plants (`plant_country`).
    #[cfg(test)]
    pub(super) fn plants_may_reach(&self, low: [f64; 3], high: [f64; 3]) -> bool {
        self.layer_may_reach(Layer::Trees, low, high, 1.0)
    }

    /// [`Planet::plants_may_reach`] for the Plants of a `layer`: the box widened by the layer's
    /// own reach, over a country that has any.
    pub(super) fn layer_may_reach(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
    ) -> bool {
        let reach = layer.reach();
        // A Plant's height is along up, which hardly moves its direction from the centre, so the
        // giants' layer (#528), whose Plants are much higher than wide, widens by its side reach
        // and keeps the box that the map is asked about narrow.
        let wide = match layer {
            Layer::Giants => reach.side + reach.down,
            Layer::Trees | Layer::Middle | Layer::Undergrowth => reach.up,
        };
        let (wide_low, wide_high) = (low.map(|c| c - wide), high.map(|c| c + wide));
        self.country(layer, &Self::box_points(wide_low, wide_high), size)
    }

    /// [`Planet::layer_may_reach`] for one point, answered for the cell of [`POINT_CELL`] Voxels
    /// that the point is in: a superset of what the point alone reaches, so a `false` is as sure
    /// and a `true` only sends the caller to look for a Plant that is not there (the answer of
    /// [`Planet::plant_in`] is the same). A Voxel's own ask is dear (the shared warp's range over
    /// a box of tens of metres) and its neighbours' are the same, so this thread keeps the last
    /// few cells' answers.
    pub(super) fn layer_may_reach_point(&self, layer: Layer, point: [f64; 3], size: f64) -> bool {
        const KEPT: usize = 32;
        type Key = (u64, u64, u64, [i64; 3]);
        thread_local! {
            static MEMO: std::cell::RefCell<(Vec<(Key, bool)>, usize)> =
                const { std::cell::RefCell::new((Vec::new(), 0)) };
        }
        let cell = point.map(|c| (c / POINT_CELL).floor() as i64);
        let key = (self.map.uid(), layer.salt(), size.to_bits(), cell);
        if let Some(hit) = MEMO.with(|m| m.borrow().0.iter().find(|(k, _)| *k == key).map(|e| e.1))
        {
            return hit;
        }
        let low = cell.map(|c| c as f64 * POINT_CELL);
        let high = low.map(|c| c + POINT_CELL);
        let reaches = self.layer_may_reach(layer, low, high, size);
        MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if m.0.len() < KEPT {
                m.0.push((key, reaches));
            } else {
                let at = m.1 % KEPT;
                m.0[at] = (key, reaches);
                m.1 += 1;
            }
        });
        reaches
    }

    /// The last level with the shapes of a `layer`'s Plants on this Planet.
    pub(super) fn layer_levels(&self, layer: Layer) -> usize {
        match layer {
            Layer::Trees | Layer::Giants => self.plant_levels,
            Layer::Undergrowth => COVER_MAX_LEVEL,
            Layer::Middle => self.plant_levels.min(MIDDLE_MAX_LEVEL),
        }
    }

    /// The Plants whose bound can reach a Voxel of the brick of mip `level` in the box from `low`
    /// to `high` (the Voxels sampled), in the order of the cubes of sites and of each cube's list.
    #[cfg(test)]
    pub(in crate::planet) fn trees_reaching(
        &self,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        self.plants_reaching(Layer::Trees, level, low, high)
    }

    /// [`Planet::trees_reaching`] for the Plants of a `layer`.
    pub(super) fn plants_reaching(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        let size = f64::from(1u32 << level);
        let (lo, hi) = Self::plant_box(layer, low, high, size);
        if layer == Layer::Giants {
            return self.giants_in_box(lo, hi);
        }
        let far = layer == Layer::Trees && level >= FAR_FROM;
        self.plants_in_box_pruned(layer, Sites::of(layer), lo, hi, true, far)
    }

    /// The box of cubes that can hold the anchor of a Plant with a Voxel in the box from `low` to
    /// `high` at a level of Voxels `size` wide: the Plant is up to [`UP_REACH`] above its anchor
    /// along the way up and [`SIDE_REACH`] to its side, so the box is the one swept by the
    /// cylinder along up, at each corner (and more for how much up turns across the box).
    /// [`Planet::plant_box`] for the Plants of a `layer`, by the layer's reach.
    pub(super) fn plant_box(
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
    ) -> ([f64; 3], [f64; 3]) {
        let reach = layer.reach();
        let (up_reach, side_reach, down_reach) = (
            reach.up + 1.5 * size,
            reach.side + 1.5 * size,
            reach.down + 1.5 * size,
        );
        let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
        let half = distance(std::array::from_fn(|a| (high[a] - low[a]) / 2.0));
        let near = (distance(centre) - half).max(1.0);
        // Up turns by at most this many radians across the box, so it moves the top of a Plant
        // by this much of its height.
        let turn = (half / near).min(2.0);
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for i in 0..8 {
            let corner: [f64; 3] =
                std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] });
            let up = unit(corner).unwrap_or([0.0, 1.0, 0.0]);
            for a in 0..3 {
                let lateral = (1.0 - up[a] * up[a]).max(0.0).sqrt() * side_reach;
                // The anchor is `t` below the point along up, for t from -down to up_reach.
                let (t_lo, t_hi) = (-down_reach * up[a], up_reach * up[a]);
                lo[a] = lo[a].min(corner[a] - t_lo.max(t_hi) - lateral);
                hi[a] = hi[a].max(corner[a] - t_lo.min(t_hi) + lateral);
            }
        }
        let margin = up_reach * turn;
        (lo.map(|c| c - margin), hi.map(|c| c + margin))
    }

    /// How far above the ground a Voxel of the brick or box from `low` to `high` of mip `level`
    /// may be and still be a Plant's: the most that a Plant with a Voxel there is high, and 0 if
    /// none can be. A brick of a level with shapes, in a country with Plants, within reach of one.
    pub(in crate::planet) fn tree_reach(&self, level: usize, low: [f64; 3], high: [f64; 3]) -> f64 {
        self.plant_reach(Layer::Trees, level, low, high)
    }

    /// [`Planet::tree_reach`] for the Plants of a `layer`: the layer's own up reach.
    pub(in crate::planet) fn plant_reach(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> f64 {
        if !self.plants
            || level > self.layer_levels(layer)
            || (layer == Layer::Giants && !self.giants)
        {
            return 0.0;
        }
        let size = f64::from(1u32 << level);
        let (near_low, near_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let (lo, hi) = Self::plant_box(layer, low, high, size);
        let cube = |c| cube_of(c, layer.cell());
        let blocks: usize = (0..3)
            .map(|a| (block_of(cube(hi[a])) - block_of(cube(lo[a])) + 1) as usize)
            .product();
        // The country is a range of the warped map over the box and the giants' reach, dearer than
        // their kept cubes (see [`Planet::giants_in_box`]): of a narrow box it is asked for them
        // only once a giant reaches it. The answer is the same either way.
        let country_first = layer != Layer::Giants || blocks > PRUNE_FROM;
        if country_first && !self.layer_may_reach(layer, low, high, size) {
            return 0.0;
        }
        // A wide box is read a block at a time up to the first Plant that reaches it; a narrow
        // one is a few blocks, and is read whole.
        let reached = if blocks > PRUNE_FROM {
            self.any_plant_in_box(layer, lo, hi, |t| t.reaches(near_low, near_high, size))
        } else {
            self.plants_in_box(layer, lo, hi)
                .iter()
                .flat_map(|cube| cube.iter())
                .any(|t| t.reaches(near_low, near_high, size))
        };
        if reached && (country_first || self.layer_may_reach(layer, low, high, size)) {
            layer.reach().up
        } else {
            0.0
        }
    }

    /// [`Planet::tree_reach`], worked out from every Plant that can reach the box (the test's
    /// answer for it).
    #[cfg(test)]
    pub(in crate::planet) fn tree_reach_of_every_tree(
        &self,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> f64 {
        if !self.plants || level > self.plant_levels {
            return 0.0;
        }
        let size = f64::from(1u32 << level);
        if !self.plants_may_reach(low, high) {
            return 0.0;
        }
        let (near_low, near_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let reached = self
            .trees_reaching(level, low, high)
            .iter()
            .flat_map(|cube| cube.iter())
            .any(|t| t.reaches(near_low, near_high, size));
        if reached { UP_REACH } else { 0.0 }
    }

    /// Makes plant of the air Voxels of `brick`, the brick at `coord` of mip `level`, that a Plant
    /// has: the middle of a Voxel of the brick is in one. Does nothing above [`MAX_LEVEL`], or
    /// where no Plant is within reach: only air Voxels change.
    pub(in crate::planet) fn plant_trees(
        &self,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        self.plant_layer(Layer::Trees, level, coord, brick);
    }

    /// [`Planet::plant_trees`] for the Plants of a `layer`: the ground cover is made after the
    /// trees, in the air that they leave.
    pub(in crate::planet) fn plant_layer(
        &self,
        layer: Layer,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        if !self.plants
            || level > self.layer_levels(layer)
            || (layer == Layer::Giants && !self.giants)
        {
            return;
        }
        let samples = Samples::new(level, coord);
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let (near, far) = samples.radii();
        if near >= f64::from(self.shape.max) || far < f64::from(self.shape.interior) {
            return;
        }
        let size = samples.size;
        // Plants only fill air. A brick of two strata is mixed, so it is asked, and has none.
        if brick.solid_mask() == [u64::MAX; 8] {
            return;
        }
        let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let cubes = crate::trial::timed_ns(crate::trial::TT_SELECT, || {
            self.plants_reaching(layer, level, low, high)
        });
        let near: Vec<&Tree> = crate::trial::timed_ns(crate::trial::TT_FILTER, || {
            cubes
                .iter()
                .flat_map(|cube| cube.iter())
                .filter(|t| t.reaches(reach_low, reach_high, size))
                .filter(|t| layer != Layer::Trees || self.draws_far(t.seed, level))
                .collect()
        });
        // The country after the Plants: it is a range of the warped map over a box tens of metres
        // high, dearer than the look-up of kept cubes, and only a brick that a Plant reaches has a
        // use for it.
        let may = crate::trial::timed_ns(crate::trial::TT_MAY, || {
            !near.is_empty() && self.layer_may_reach(layer, low, high, size)
        });
        if !may {
            return;
        }
        crate::trial::timed_ns(crate::trial::TT_RASTER, || {
            Self::put_plants(&near, &samples, brick);
        });
    }

    /// Makes plant of the air Voxels of `brick`, sampled by `samples`, that one of `near` has.
    pub(super) fn put_plants(near: &[&Tree], samples: &Samples, brick: &mut Brick) {
        // A small Plant that an earlier layer put here gives way to what a character cannot walk
        // through: else a machine that left it out would have something here that others lack.
        let mut occupied = brick.solid_mask();
        let mut small: VoxelMask = [0; 8];
        for at in 0..512usize {
            let bit = 1u64 << (at % 64);
            let local = [(at & 7) as u8, (at >> 3 & 7) as u8, (at >> 6) as u8];
            if occupied[at / 64] & bit != 0 && brick.get(local).is_some_and(is_small_plant) {
                occupied[at / 64] &= !bit;
                small[at / 64] |= bit;
            }
        }
        brick.fill_masks(&claim_plants(near, samples, occupied, small, false));
    }
}

/// The first of `found` that is not a small walk-through Plant, else the first of all.
fn firm_or_first(found: impl Iterator<Item = Material>) -> Option<Material> {
    let mut first = None;
    for material in found {
        if !is_small_plant(material) {
            return Some(material);
        }
        first = first.or(Some(material));
    }
    first
}

/// What the Plants `near` make of the Voxels of `samples` that are not `occupied`, the first Plant
/// that has a Voxel taking it: a mask of each Material. A small walk-through Plant holds its Voxel
/// only until another has it (`small` marks those already there). With `wood` the leaves are left
/// out.
pub(super) fn claim_plants(
    near: &[&Tree],
    samples: &Samples,
    mut occupied: VoxelMask,
    mut small: VoxelMask,
    wood: bool,
) -> Vec<(Material, VoxelMask)> {
    let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
    let size = samples.size;
    let mut live = Vec::new();
    let mut claimed = [None; 512];
    let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
    for &tree in near {
        tree.shapes_in(low, high, size, &mut live);
        if live.is_empty() {
            continue;
        }
        // The Voxels that the tree's bound can touch.
        let reach = tree.bound + 1.5 * size;
        let range = |c: f64, margin: f64, a: usize| {
            let first = ((c - margin - samples.first[a]) / size).ceil();
            let last = ((c + margin - samples.first[a]) / size).floor();
            (first.max(0.0) as i32, last.clamp(-1.0, 7.0) as i32)
        };
        let bound = [0, 1, 2].map(|a| range(tree.anchor[a], reach, a));
        // The shapes in order, each over the Voxels in its own sphere (and the margin past it
        // that the kind of shape can reach, see `Prim::margin`): a Voxel is the first shape's that has it, as it is when each Voxel
        // asks the shapes in turn, and most Voxels are in none of a crown's hundreds of shapes.
        claimed.fill(None);
        for &k in &live {
            let prim = &tree.prims[k];
            if wood && prim.leaf {
                continue;
            }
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
                        let local = [x as u8, y as u8, z as u8];
                        if claimed[at].is_some() || occupied[at / 64] >> (at % 64) & 1 != 0 {
                            continue;
                        }
                        let p = samples.at(local);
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
        for (at, claim) in claimed.iter().enumerate() {
            let Some(claim) = *claim else { continue };
            let local = [(at & 7) as u8, (at >> 3 & 7) as u8, (at >> 6) as u8];
            let covered = |above| covered_by_other(near, tree, above, size);
            let material = tree.with_snow(&live, samples.at(local), size, claim, &covered);
            let bit = 1u64 << (at % 64);
            if is_small_plant(material) {
                if small[at / 64] & bit != 0 {
                    continue;
                }
                small[at / 64] |= bit;
            } else {
                if small[at / 64] & bit != 0 {
                    for (_, mask) in &mut masks {
                        mask[at / 64] &= !bit;
                    }
                }
                occupied[at / 64] |= bit;
            }
            add_mask(&mut masks, at, material);
        }
    }
    masks
}

impl Planet {
    /// Trial #562 part 3: the Plants of the Giants and Trees layers that can touch the brick at
    /// `coord` of mip `level`, and the Voxels today's Plant pass claims in it on an air brick.
    pub fn trial_tree_brick(
        &self,
        level: usize,
        coord: BrickCoord,
    ) -> crate::trial::TrialTreeBrick {
        use crate::trial::{TrialPrim, TrialPrimKind, TrialTree, TrialTreeBrick};
        let mut out = TrialTreeBrick::default();
        let samples = Samples::new(level, coord);
        let size = samples.size;
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let mut brick = Brick::AIR;
        for layer in [Layer::Giants, Layer::Trees] {
            if !self.plants
                || level > self.layer_levels(layer)
                || (layer == Layer::Giants && !self.giants)
            {
                continue;
            }
            let cubes = self.plants_reaching(layer, level, low, high);
            let near: Vec<&Tree> = cubes
                .iter()
                .flat_map(|cube| cube.iter())
                .filter(|t| t.reaches(reach_low, reach_high, size))
                .filter(|t| layer != Layer::Trees || self.draws_far(t.seed, level))
                .collect();
            if near.is_empty() || !self.layer_may_reach(layer, low, high, size) {
                continue;
            }
            for &tree in &near {
                let mut live = Vec::new();
                tree.shapes_in(low, high, size, &mut live);
                let mut prims = Vec::new();
                for &k in &live {
                    let prim = &tree.prims[k];
                    if !prim.shows(level as u8) {
                        continue;
                    }
                    let kind = match prim.shape {
                        Shape::Limb {
                            a,
                            ab,
                            ra,
                            rb,
                            rooted,
                        } => {
                            out.kinds[0] += 1;
                            let (mut a, mut ab) = (a.map(f64::from), ab.map(f64::from));
                            if rooted && size > 1.0 {
                                a[2] -= size;
                                ab[2] += size * 2.0;
                            }
                            let mut min_r = size * 0.5;
                            if prim.trunk && size > 1.0 {
                                min_r = min_r.max(size * SOLID);
                            }
                            TrialPrimKind::Capsule {
                                a,
                                ab,
                                ra: f64::from(ra),
                                rb: f64::from(rb),
                                min_r,
                                leaf: prim.leaf,
                            }
                        }
                        Shape::Snapped { a, ab, ra, rb } => {
                            out.kinds[1] += 1;
                            TrialPrimKind::Capsule {
                                a: a.map(f64::from),
                                ab: ab.map(f64::from),
                                ra: f64::from(ra),
                                rb: f64::from(rb),
                                min_r: size * 0.5,
                                leaf: prim.leaf,
                            }
                        }
                        Shape::Blob { c, r } => {
                            out.kinds[2] += 1;
                            let mut r = r.map(f64::from);
                            if prim.leaf
                                && prim.lo == CLUSTER_LEVELS.0
                                && (CLUSTER_LEVELS.1 - 1..=CLUSTER_LEVELS.1).contains(&prim.hi)
                                && size > self.carve_up_to
                            {
                                let shrink = if size < 32.0 {
                                    holes::SHRINK
                                } else {
                                    FIFTH_SHRINK
                                };
                                r = r.map(|v| v * shrink);
                            }
                            if !prim.leaf {
                                r = r.map(|v| v.max(size * 0.5));
                            }
                            TrialPrimKind::Blob {
                                c: c.map(f64::from),
                                r,
                                leaf: prim.leaf,
                            }
                        }
                        Shape::Cone {
                            base,
                            height,
                            radius,
                        } => {
                            out.kinds[3] += 1;
                            let radius = if prim.leaf {
                                f64::from(radius)
                            } else {
                                f64::from(radius).max(size * 0.5)
                            };
                            TrialPrimKind::Cone {
                                base: base.map(f64::from),
                                height: f64::from(height),
                                radius,
                                leaf: prim.leaf,
                            }
                        }
                        Shape::Fin { .. } => {
                            out.kinds[4] += 1;
                            out.skipped += 1;
                            TrialPrimKind::Other
                        }
                        Shape::Snag(_) => {
                            out.kinds[5] += 1;
                            out.skipped += 1;
                            TrialPrimKind::Other
                        }
                    };
                    prims.push(TrialPrim {
                        kind,
                        material: prim.material.0,
                        leaf: prim.leaf,
                    });
                }
                if !prims.is_empty() {
                    out.prims.extend(prims.iter().copied());
                    out.trees.push(TrialTree {
                        anchor: tree.anchor,
                        frame: tree.frame,
                        bound: tree.bound,
                        prims,
                    });
                }
            }
            // Today's Plant pass, on the air brick: shapes, snow, holes, bark and all.
            let started = std::time::Instant::now();
            Self::put_plants(&near, &samples, &mut brick);
            out.today_raster_ns += started.elapsed().as_nanos() as u64;
        }
        out.claim = vec![0; 512];
        for z in 0..8usize {
            for y in 0..8usize {
                for x in 0..8usize {
                    if let Some(material) = brick.get([x as u8, y as u8, z as u8]) {
                        let at = x | y << 3 | z << 6;
                        out.claim[at] = u32::from(material.0) + 1;
                    }
                }
            }
        }
        out
    }

    /// The Material of the Plant that `point` is in, a Voxel `size` Voxels wide (see
    /// [`Planet::terrain_sized`] for the terrain): `None` if it is in none. Level 0 is `size` 1.
    pub fn plant_at(&self, point: [f64; 3], size: f64) -> Option<Material> {
        firm_or_first(
            [
                Layer::Giants,
                Layer::Trees,
                Layer::Middle,
                Layer::Undergrowth,
            ]
            .into_iter()
            .filter_map(|layer| self.plant_in(layer, point, size)),
        )
    }

    /// Whether the Voxel `size` wide sampled at `point` is ground cover's (#273): a clump has it
    /// and no tree does (the cover is made after the trees, in the air they leave). `false` above
    /// [`COVER_MAX_LEVEL`], which has no cover: the test of a stand-in that is too coarse to have a
    /// bush reads it.
    pub fn cover_at(&self, point: [f64; 3], size: f64) -> bool {
        self.plant_in(Layer::Giants, point, size).is_none()
            && self.plant_in(Layer::Trees, point, size).is_none()
            && self.plant_in(Layer::Middle, point, size).is_none()
            && self.plant_in(Layer::Undergrowth, point, size).is_some()
    }

    /// [`Planet::plant_at`] for the Plants of one `layer` (the ground cover is under the trees: air
    /// that no tree has).
    pub(in crate::planet) fn plant_in(
        &self,
        layer: Layer,
        point: [f64; 3],
        size: f64,
    ) -> Option<Material> {
        if !self.plants || !(1.0..=f64::from(1u32 << self.layer_levels(layer))).contains(&size) {
            return None;
        }
        if !self.layer_may_reach_point(layer, point, size) {
            return None;
        }
        let (box_low, box_high) = Self::plant_box(layer, point, point, size);
        let cubes = self.plants_at_point(layer, box_low, box_high);
        let level = usize::from(super::shape::level_of(size));
        let trees: Vec<&Tree> = cubes
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| layer != Layer::Trees || self.draws_far(t.seed, level))
            .collect();
        firm_or_first(trees.iter().filter_map(|t| {
            t.material_with(point, size, &|above| {
                covered_by_other(&trees, t, above, size)
            })
        }))
    }

    /// The Plants whose anchor is in the box from `low` to `high`, in the order of the cubes of
    /// sites (x fastest, then y, then z) and of the cube's list: for the tools that look for
    /// one and the tests.
    pub fn plant_sites(&self, low: [f64; 3], high: [f64; 3]) -> Vec<PlantSite> {
        self.layer_sites(Layer::Trees, low, high)
    }

    /// The giants (#528) whose anchor is in the box, as [`Planet::plant_sites`] has the other
    /// trees: for the tools and the tests.
    pub fn giant_sites(&self, low: [f64; 3], high: [f64; 3]) -> Vec<PlantSite> {
        self.layer_sites(Layer::Giants, low, high)
    }

    /// The clumps of ground cover whose anchor is in the box, as [`Planet::plant_sites`] has the
    /// trees: for the tools and the tests.
    pub fn cover_sites(&self, low: [f64; 3], high: [f64; 3]) -> Vec<PlantSite> {
        self.layer_sites(Layer::Undergrowth, low, high)
    }

    pub(super) fn layer_sites(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<PlantSite> {
        self.plants_in_box(layer, low, high)
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| (0..3).all(|a| t.anchor[a] >= low[a] && t.anchor[a] <= high[a]))
            .map(Tree::site)
            .collect()
    }

    /// The Material that a coarse ground Voxel takes where the canopy covers more than half the
    /// ground (see the module's text): `None` at the levels that have Plants' shapes, and where
    /// the ground at `point` is not the Biome's own surface, or too steep for its trees. `size` is
    /// the Voxel's width, `radius` the point's distance from the centre and `surface` the Material
    /// that the Voxel has without the tint.
    pub(in crate::planet) fn canopy_tint(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        surface: Material,
        cache: &mut detail::Cache,
    ) -> Option<Material> {
        if !self.plants || size <= f64::from(1u32 << self.plant_levels) {
            return None;
        }
        let (fields, blend) = self
            .map
            .fields_and_blend_sized(point, size, &mut cache.warp);
        let mut column = Column::new(
            &blend,
            &self.mixer,
            self,
            point,
            radius,
            size,
            self.shape.sea.max(radius) - self.shape.sea,
            false,
            None,
            cache,
        );
        let biome = column.biome();
        let row = biomes::table().get(biome);
        let kind = canopy_of(row)?;
        // Only the Biome's own ground: snow, water, bedrock and banks stay what they are. And only
        // where the canopy's own kind grows (`Kind::max_slope`), as the levels with shapes do: a
        // slope that is bare at level 8 is not green at level 9.
        let own = surface == row.surface || row.turf.is_some_and(|t| t.material == surface);
        if !own || blend.slope > kind.max_slope() {
            return None;
        }
        // Nor on a Glacier (#418), whose snow is some Biomes' own surface.
        if fields.ice > f64::NEG_INFINITY && fields.ice > self.ground_height(point) {
            return None;
        }
        kind.leaf()
    }

    /// FNV-1a hash of the Plants whose anchor is in the box from `low` to `high`, bit for bit
    /// (their anchors, kinds and every shape), in the order of [`Planet::plant_sites`]: what the
    /// golden test holds the placement and the growers to, on every platform.
    pub fn plants_hash(&self, low: [f64; 3], high: [f64; 3]) -> u64 {
        self.layer_hash(Layer::Trees, low, high)
    }

    /// [`Planet::plants_hash`] of the clumps of ground cover: what the golden test holds the cover's
    /// placement, growers and Materials to.
    pub fn cover_hash(&self, low: [f64; 3], high: [f64; 3]) -> u64 {
        self.layer_hash(Layer::Undergrowth, low, high)
    }

    pub(super) fn layer_hash(&self, layer: Layer, low: [f64; 3], high: [f64; 3]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed =
            |byte: u8| hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        for tree in self
            .plants_in_box(layer, low, high)
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| (0..3).all(|a| t.anchor[a] >= low[a] && t.anchor[a] <= high[a]))
        {
            let mut numbers: Vec<f64> = tree.anchor.to_vec();
            numbers.push(tree.bound);
            numbers.push(tree.shell);
            for prim in &tree.prims {
                numbers.push(f64::from(prim.width));
                numbers.push(f64::from(prim.lo));
                numbers.push(f64::from(prim.hi));
                match prim.shape {
                    Shape::Limb { a, ab, ra, rb, .. }
                    | Shape::Snag(Snag { a, ab, ra, rb, .. })
                    | Shape::Snapped { a, ab, ra, rb } => {
                        numbers.extend(
                            a.map(f64::from)
                                .into_iter()
                                .chain(ab.map(f64::from))
                                .chain([f64::from(ra), f64::from(rb)]),
                        );
                    }
                    Shape::Blob { c, r } => {
                        numbers.extend(c.map(f64::from).into_iter().chain(r.map(f64::from)));
                    }
                    Shape::Cone {
                        base,
                        height,
                        radius,
                    } => {
                        numbers.extend(
                            base.map(f64::from)
                                .into_iter()
                                .chain([f64::from(height), f64::from(radius)]),
                        );
                    }
                    Shape::Fin {
                        dir,
                        length,
                        height,
                        half,
                        wave,
                        start,
                        dip,
                    } => {
                        numbers.extend(
                            [0.0, 0.0, FIN_FOOT]
                                .into_iter()
                                .chain(dir)
                                .chain([length, height, half, wave])
                                .map(f64::from),
                        );
                        // A giant's alone.
                        if start > 0.0 || dip > 0.0 {
                            numbers.extend([start, dip].map(f64::from));
                        }
                    }
                }
            }
            // What its age and fire have made of it (#527).
            if let Some(h) = tree.hollow {
                numbers.extend(h.numbers());
            }
            if let Some(s) = tree.scar {
                numbers.extend(s.numbers());
            }
            for n in numbers {
                n.to_bits().to_le_bytes().into_iter().for_each(&mut feed);
            }
            for byte in [tree.kind as u8, u8::from(tree.snowy)] {
                feed(byte);
            }
            for prim in &tree.prims {
                prim.material
                    .0
                    .to_le_bytes()
                    .into_iter()
                    .for_each(&mut feed);
            }
        }
        hash
    }
}

/// How crowded the trees of a Biome stand, 0 in the open to 1 in a forest, from the cover that
/// its row asks of the trees that stand anywhere or in their patches.
pub(super) fn crowd_of(row: &crate::biomes::Biome) -> f64 {
    let cover: f64 = entries(row)
        .filter(|(_, mode, _)| !matches!(mode, Mode::Bank | Mode::Grove | Mode::Row))
        .filter(|(kind, _, _)| kind.leaf().is_some())
        .map(|(_, _, density)| density)
        .sum();
    ((cover - 0.15) / 0.4).clamp(0.0, 1.0)
}
