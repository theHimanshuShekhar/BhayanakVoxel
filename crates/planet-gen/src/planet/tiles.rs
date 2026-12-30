//! Trial #561, not for main: ground tiles in whole numbers.
//!
//! A tile is a square of [`TILE`] by [`TILE`] surface points of one face of the cube-sphere, one
//! level-`L` Voxel apart at sea level, each holding what its column of the ground is: heights,
//! water, the Biomes and the yes-or-no answers that pick a Material by depth. Every brick above
//! and below a tile reads it, and filling a Voxel is a comparison and a table lookup, in whole
//! numbers ([`UNIT`] to a Voxel).
//!
//! The samples themselves are today's `f64` functions, rounded: IEEE `f64` is the same on every
//! CPU (ADR 0003). A GPU would need them in fixed point, which this trial does not write.

// Trial only: `atan` and `tan` place a tile's points; a real version uses libm or fixed point.
#![allow(clippy::disallowed_methods)]

use std::sync::Arc;

use super::surface::{REEF_SHARE, SNOW_EDGE, at_depth, subsoil_end, surface_end};
use super::*;

/// Whole numbers to a Voxel: heights, depths and radii are this fine.
pub const UNIT: i64 = 256;
/// The points along a tile's edge.
pub const TILE: i64 = 64;
/// Whole numbers to a tile cell, for a Voxel's place among the points.
const CELL: i64 = 1 << 16;

const BANK: u8 = 1;
const ROCKY: u8 = 2;
const SNOWY: u8 = 4;
const REEF_HERE: u8 = 8;
const TURFED: u8 = 16;
const SEA_ICE: u8 = 32;
const GLACIER: u8 = 64;
/// No beds' layers at this point.
const NO_SITE: u16 = u16::MAX;
/// No river or lake at this point.
const NO_WATER: i32 = i32::MIN;

/// One surface point.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Node {
    /// The ground's height above sea level.
    pub height: i32,
    /// The river's or lake's water above sea level, [`NO_WATER`] without.
    pub water: i32,
    /// The beds' layer plane at this point, where `site` is one.
    plane: i32,
    /// The Province whose beds' layers the rock takes, or [`NO_SITE`].
    site: u16,
    /// The Biome of the top of the column, and of its own place below that.
    biome: u8,
    own: u8,
    flags: u8,
}

/// A tile: `level`, `face` (twice the major axis, plus one if it is negative), and its place in
/// tiles along the face's two other axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileKey {
    pub level: u8,
    pub face: u8,
    pub at: [i32; 2],
}

#[derive(Debug)]
pub struct Tile {
    pub nodes: Vec<Node>,
}

impl Tile {
    /// The bytes of a tile's points.
    pub const BYTES: usize = (TILE * TILE) as usize * size_of::<Node>();

    pub fn hash(&self) -> u64 {
        self.nodes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, n| {
            let words = [
                n.height as u64,
                n.water as u64,
                n.plane as u64,
                u64::from(n.site),
                u64::from(n.biome) | u64::from(n.own) << 8 | u64::from(n.flags) << 16,
            ];
            words
                .iter()
                .fold(hash, |h, &w| (h ^ w).wrapping_mul(0x0000_0100_0000_01b3))
        })
    }
}

// Trial only: looked up by key, and hashed in sorted key order.
#[allow(clippy::disallowed_types)]
pub type Tiles = std::collections::HashMap<TileKey, Arc<Tile>>;

/// Where a brick's eight corner points are among the tile points: the nodes that whole numbers
/// are blended between.
struct Corners8 {
    face: u8,
    /// Along the face's two axes, in [`CELL`]s of a tile cell, and above sea level in [`UNIT`]s.
    at: [[i64; 3]; 8],
}

impl Corners8 {
    /// The point of the Voxel at `local`, which may be one step outside the brick.
    fn voxel(&self, local: [i64; 3]) -> [i64; 3] {
        std::array::from_fn(|a| {
            let mix = |from: i64, to: i64, t: i64| from + ((to - from) * t).div_euclid(7);
            let c = |i: usize| self.at[i][a];
            let x = |i: usize| mix(c(i), c(i + 1), local[0]);
            let y = |i: usize| mix(x(i), x(i + 2), local[1]);
            mix(y(0), y(4), local[2])
        })
    }
}

/// The tile points under one brick.
struct Patch {
    low: [i64; 2],
    size: [i64; 2],
    nodes: Vec<Node>,
}

impl Patch {
    fn node(&self, i: i64, j: i64) -> &Node {
        let i = (i - self.low[0]).clamp(0, self.size[0] - 1);
        let j = (j - self.low[1]).clamp(0, self.size[1] - 1);
        &self.nodes[(i + j * self.size[0]) as usize]
    }

    /// The ground's height and water at `at` (a [`Corners8::voxel`]), blended between the four
    /// points round it, and the nearest of the four for what cannot be blended.
    fn sample(&self, at: [i64; 3]) -> (i64, i64, &Node) {
        let (i, j) = (at[0].div_euclid(CELL), at[1].div_euclid(CELL));
        let (u, v) = (at[0].rem_euclid(CELL), at[1].rem_euclid(CELL));
        let four = [
            self.node(i, j),
            self.node(i + 1, j),
            self.node(i, j + 1),
            self.node(i + 1, j + 1),
        ];
        let blend = |of: [i64; 4]| {
            let low = of[0] * (CELL - u) + of[1] * u;
            let high = of[2] * (CELL - u) + of[3] * u;
            (low * (CELL - v) + high * v) >> 32
        };
        let near = four[usize::from(u >= CELL / 2) + 2 * usize::from(v >= CELL / 2)];
        let height = blend(four.map(|n| i64::from(n.height)));
        let water = if four.iter().all(|n| n.water != NO_WATER) {
            blend(four.map(|n| i64::from(n.water)))
        } else {
            i64::from(near.water)
        };
        (height, water, near)
    }
}

/// What a tile brick is: the brick, and whether the tile's ranges alone decided it.
pub struct Filled {
    pub brick: Brick,
    pub decided: bool,
}

fn units(voxels: f64) -> i64 {
    (voxels * UNIT as f64).round() as i64
}

impl Planet {
    fn corners8(&self, samples: &Samples) -> Corners8 {
        let middle: [f64; 3] = std::array::from_fn(|a| samples.first[a] + 3.5 * samples.size);
        let major = (0..3)
            .max_by(|&a, &b| middle[a].abs().total_cmp(&middle[b].abs()))
            .unwrap_or(0);
        let face = (2 * major + usize::from(middle[major] < 0.0)) as u8;
        let scale = self.shape.sea / samples.size * CELL as f64;
        let at = std::array::from_fn(|i| {
            let p = samples.corner([i & 1, i >> 1 & 1, i >> 2]);
            let along = |a: usize| ((p[a] / p[major].abs()).atan() * scale).round() as i64;
            [
                along((major + 1) % 3),
                along((major + 2) % 3),
                units(distance(p) - self.shape.sea),
            ]
        });
        Corners8 { face, at }
    }

    /// The range of tile points that the brick at `coord` of `level` reads, with a point to spare
    /// each side for the Voxels beside it.
    fn patch_range(corners: &Corners8) -> ([i64; 2], [i64; 2]) {
        let low = std::array::from_fn(|a| {
            corners
                .at
                .iter()
                .map(|c| c[a])
                .min()
                .unwrap_or(0)
                .div_euclid(CELL)
                - 1
        });
        let high = std::array::from_fn(|a| {
            corners
                .at
                .iter()
                .map(|c| c[a])
                .max()
                .unwrap_or(0)
                .div_euclid(CELL)
                + 2
        });
        (low, high)
    }

    /// The tiles that the brick at `coord` of mip `level` reads.
    pub fn tile_keys(&self, level: usize, coord: BrickCoord, into: &mut Vec<TileKey>) {
        let corners = self.corners8(&Samples::new(level, coord));
        let (low, high) = Self::patch_range(&corners);
        for j in low[1].div_euclid(TILE)..=high[1].div_euclid(TILE) {
            for i in low[0].div_euclid(TILE)..=high[0].div_euclid(TILE) {
                into.push(TileKey {
                    level: level as u8,
                    face: corners.face,
                    at: [i as i32, j as i32],
                });
            }
        }
    }

    /// Works out the tile `key`: today's ground at each of its points.
    pub fn tile(&self, key: TileKey) -> Tile {
        let size = f64::from(1_u32 << key.level);
        let sea = self.shape.sea;
        let major = usize::from(key.face / 2);
        let sign = if key.face.is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        // A cache of this tile's own: what it holds must not depend on what was made before.
        let mut cache = detail::Cache::for_brick(size);
        let mut nodes = Vec::with_capacity((TILE * TILE) as usize);
        for j in 0..TILE {
            for i in 0..TILE {
                let place = [
                    i64::from(key.at[0]) * TILE + i,
                    i64::from(key.at[1]) * TILE + j,
                ];
                let mut through = [0.0; 3];
                through[major] = sign;
                through[(major + 1) % 3] = (place[0] as f64 * size / sea).tan();
                through[(major + 2) % 3] = (place[1] as f64 * size / sea).tan();
                let length = distance(through);
                let up = through.map(|c| c / length);
                nodes.push(self.node_at(up, size, &mut cache));
            }
        }
        Tile { nodes }
    }

    /// The column of the ground above the unit direction `up`, sampled `size` Voxels apart.
    fn node_at(&self, up: [f64; 3], size: f64, cache: &mut detail::Cache) -> Node {
        let sea = self.shape.sea;
        let point = up.map(|c| c * sea);
        let (fields, blend) = self
            .map
            .fields_and_blend_sized(point, size, &mut cache.warp);
        let (relief, steepening) = self.relief_and_steepening(point, sea, fields, size, cache);
        let height = fields.elevation + relief.offset;
        let mut column = Column::new(
            &blend,
            &self.mixer,
            self,
            point,
            sea,
            size,
            height,
            relief.bank,
            None,
            cache,
        );
        column.steepening = steepening;
        let own = column.own_biome();
        let biome = column.biome();
        let rocky = column.rocky();
        // The Biome that the top of the ground takes (`Column::biome_at_depth`).
        let top = if rocky { own } else { biome };
        let row = biomes::table().get(top);
        let mut flags = 0;
        if relief.bank {
            flags |= BANK;
        }
        if rocky {
            flags |= ROCKY;
        }
        if height >= surface::SNOWLINE
            && blend.temperature < SNOW_EDGE
            && blend.temperature + (column.mixing() - 0.5) * 2.0 * SNOW_EDGE < 0.0
        {
            flags |= SNOWY;
        }
        if row.reef_depth > 0
            && height < 0.0
            && height > -f64::from(row.reef_depth)
            && column.patches() < REEF_SHARE
        {
            flags |= REEF_HERE;
        }
        if row.turf.is_some_and(|turf| column.turfed(turf)) {
            flags |= TURFED;
        }
        if biomes::table().get(own).sea_ice {
            flags |= SEA_ICE;
        }
        if glacier_covers(fields.ice, height, relief.water) {
            flags |= GLACIER;
        }
        let mut site = NO_SITE;
        let mut plane = 0;
        if self.strata.bands_visible(size) {
            let place = self.strata.place(&self.map, up, &mut cache.strata);
            let bed = self.strata.bed(place.site);
            if bed.bands
                && bed.layers_visible(size)
                && (place.inside >= 1.0
                    || self.mixer.fade(point, sea, size, &mut cache.fade) < place.inside)
            {
                site = place.site as u16;
                plane = units(bed.plane(up)) as i32;
            }
        }
        Node {
            height: units(height) as i32,
            water: if relief.water.is_finite() {
                units(relief.water) as i32
            } else {
                NO_WATER
            },
            plane,
            site,
            biome: biome.0,
            own: own.0,
            flags,
        }
    }

    /// `Column::material` of the column at `node`, `depth` under its ground, `radius` above sea
    /// level, both in [`UNIT`]s. Cliff vines, which are a noise in space, are left as rock.
    fn node_material(&self, node: &Node, depth: i64, radius: i64, size: f64) -> Material {
        if depth >= i64::from(STRATA_DEPTH) * UNIT {
            return DEEP_ROCK;
        }
        let d = depth as f64 / UNIT as f64;
        let rocky = node.flags & ROCKY != 0;
        let id = if !rocky && d < surface::frayed_depth(size) {
            node.biome
        } else {
            node.own
        };
        let row = biomes::table().get(BiomeId(id));
        if node.flags & BANK != 0 && d < rivers::BANK_DEPTH {
            return row.bank;
        }
        let layered = || {
            (node.site != NO_SITE && !row.bands.is_empty()).then(|| {
                let bed = self.strata.bed(usize::from(node.site));
                let w = (radius - i64::from(node.plane)) as f64 / UNIT as f64;
                let (pair, hard) = bed.layer(w);
                let (hard_material, soft_material) =
                    row.bands[bed.band_pick(pair, row.bands.len())];
                if hard { hard_material } else { soft_material }
            })
        };
        if rocky && d < subsoil_end(row) {
            return layered().unwrap_or(row.bedrock);
        }
        if d < f64::from(SNOW_DEPTH) && node.flags & SNOWY != 0 {
            return SNOW;
        }
        if node.flags & REEF_HERE != 0 && d < surface_end(row) {
            return surface::REEF;
        }
        if node.flags & TURFED != 0
            && let Some(turf) = row.turf
            && d < turf.depth
        {
            return turf.material;
        }
        if d >= subsoil_end(row)
            && let Some(material) = layered()
        {
            return material;
        }
        at_depth(&row.strata, d)
    }

    /// The terrain of the brick at `coord` of mip `level` from the tiles, or `None` where it stays
    /// on today's path: an added Formation, a Glacier, the interior. Caves are carved into it as
    /// today. Every tile of [`Planet::tile_keys`] is in `tiles`.
    pub fn brick_from_tiles(
        &self,
        level: usize,
        coord: BrickCoord,
        tiles: &Tiles,
    ) -> Option<Filled> {
        let decided = |brick| {
            Some(Filled {
                brick,
                decided: true,
            })
        };
        let samples = Samples::new(level, coord);
        let (near, far) = samples.radii();
        if near >= f64::from(self.shape.max) {
            return decided(Brick::AIR);
        }
        if far <= f64::from(self.shape.interior) || !self.adds_near(&samples).is_empty() {
            return None;
        }
        let corners = self.corners8(&samples);
        let (low, high) = Self::patch_range(&corners);
        let size = [high[0] - low[0] + 1, high[1] - low[1] + 1];
        let mut nodes = Vec::with_capacity((size[0] * size[1]) as usize);
        for j in low[1]..=high[1] {
            for i in low[0]..=high[0] {
                let key = TileKey {
                    level: level as u8,
                    face: corners.face,
                    at: [i.div_euclid(TILE) as i32, j.div_euclid(TILE) as i32],
                };
                let at = i.rem_euclid(TILE) + j.rem_euclid(TILE) * TILE;
                nodes.push(tiles[&key].nodes[at as usize]);
            }
        }
        if nodes.iter().any(|n| n.flags & GLACIER != 0) {
            return None;
        }
        let patch = Patch { low, size, nodes };
        let (mut lowest, mut highest, mut water) = (i32::MAX, i32::MIN, NO_WATER);
        for n in &patch.nodes {
            lowest = lowest.min(n.height);
            highest = highest.max(n.height);
            water = water.max(n.water);
        }
        let (lowest, highest, water) = (i64::from(lowest), i64::from(highest), i64::from(water));
        let sea = self.shape.sea;
        let (bottom, top) = (units(near - sea), units(far - sea));
        let ice = units(ICE_THICKNESS);
        // The caves, found as today, from the tiles' range of the ground.
        let shallowest = lowest as f64 / UNIT as f64 + sea - far;
        let deepest = highest as f64 / UNIT as f64 + sea - near;
        let carvers = if deepest > 0.0 && deepest > -self.formations.carve_above() {
            self.carvers_near(&samples, shallowest, highest as f64 / UNIT as f64)
        } else {
            Vec::new()
        };
        if bottom > highest.max(water).max(0) {
            return decided(Brick::AIR);
        }
        if bottom > highest
            && top <= 0
            && (top < -ice || patch.nodes.iter().all(|n| n.flags & SEA_ICE == 0))
        {
            return decided(Brick::solid(WATER));
        }
        let shallow = lowest - top;
        if carvers.is_empty() && shallow > 0 {
            if shallow >= i64::from(STRATA_DEPTH) * UNIT {
                return decided(Brick::solid(DEEP_ROCK));
            }
            if let Some(material) =
                self.one_stratum(&patch, shallow, highest - bottom, samples.size)
            {
                return decided(Brick::solid(material));
            }
        }

        let coarse = samples.size > 1.0;
        let mut cache = detail::Cache::for_brick(samples.size);
        let mut voxels = [None; 512];
        for (i, voxel) in voxels.iter_mut().enumerate() {
            let local = [i & 7, i >> 3 & 7, i >> 6].map(|c| c as i64);
            let at = corners.voxel(local);
            let (height, water, node) = patch.sample(at);
            let radius = at[2];
            let mut depth = height - radius;
            *voxel = if depth <= 0 {
                if radius >= 0 {
                    (radius <= water).then_some(WATER)
                } else if radius >= -ice && node.flags & SEA_ICE != 0 {
                    Some(ICE)
                } else {
                    Some(WATER)
                }
            } else {
                // A coarse Voxel with air beside it takes the ground's surface (#392), and the
                // canopy's tint, as `top_within` gives it.
                let exposed = coarse
                    && depth < units(2.0 * samples.size)
                    && (0..6).any(|face| {
                        let mut next = local;
                        next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                        let beside = corners.voxel(next);
                        let (height, water, _) = patch.sample(beside);
                        beside[2] > height.max(water).max(0)
                    });
                if exposed {
                    depth = depth.min(UNIT / 2);
                    let surface = self.node_material(node, depth, radius, samples.size);
                    let point = samples.at([local[0] as u8, local[1] as u8, local[2] as u8]);
                    let from_centre = distance(point);
                    let river = cache
                        .near(&self.map, point, samples.size)
                        .is_some_and(|near| near.crosses(point, from_centre - sea, samples.size));
                    Some(if river {
                        WATER
                    } else {
                        self.canopy_tint(point, from_centre, samples.size, surface, &mut cache)
                            .unwrap_or(surface)
                    })
                } else {
                    Some(self.node_material(node, depth, radius, samples.size))
                }
            };
        }
        let mut brick = match voxels[0] {
            Some(material) if voxels.iter().all(|&v| v == Some(material)) => Brick::solid(material),
            None if voxels.iter().all(Option::is_none) => Brick::AIR,
            _ => {
                let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
                for (i, &voxel) in voxels.iter().enumerate() {
                    if let Some(material) = voxel {
                        add_mask(&mut masks, i, material);
                    }
                }
                Brick::from_masks(&masks)
            }
        };
        if !carvers.is_empty() {
            self.carve(&samples, &carvers, &mut brick);
        }
        Some(Filled {
            brick,
            decided: false,
        })
    }

    /// The one Material of a brick wholly from `shallow` to `deep` under the ground, below every
    /// rule of its top, over points that are of one Biome with no beds' layers.
    fn one_stratum(&self, patch: &Patch, shallow: i64, deep: i64, size: f64) -> Option<Material> {
        let first = patch.nodes.first()?;
        if patch
            .nodes
            .iter()
            .any(|n| n.own != first.own || n.site != NO_SITE)
        {
            return None;
        }
        let row = biomes::table().get(BiomeId(first.own));
        let (from, to) = (shallow as f64 / UNIT as f64, deep as f64 / UNIT as f64);
        let rules = subsoil_end(row)
            .max(surface::frayed_depth(size))
            .max(rivers::BANK_DEPTH)
            .max(f64::from(SNOW_DEPTH))
            .max(row.turf.map_or(0.0, |turf| turf.depth));
        (from > rules
            && to < f64::from(STRATA_DEPTH)
            && row
                .strata
                .iter()
                .all(|&(end, _)| !(from..=to).contains(&f64::from(end))))
        .then(|| at_depth(&row.strata, from))
    }

    /// The ground's height above sea level at the unit direction `up` as the tiles have it,
    /// blended between the points of `level`, in Voxels: for the largest height change.
    pub fn tile_height(
        &self,
        up: [f64; 3],
        level: u8,
        tile_of: &dyn Fn(TileKey) -> Arc<Tile>,
    ) -> f64 {
        let size = f64::from(1_u32 << level);
        let major = (0..3)
            .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
            .unwrap_or(0);
        let face = (2 * major + usize::from(up[major] < 0.0)) as u8;
        let along = |a: usize| (up[a] / up[major].abs()).atan() * self.shape.sea / size;
        let at = [along((major + 1) % 3), along((major + 2) % 3)];
        let mut height = 0.0;
        for corner in 0..4_i64 {
            let i = at[0].floor() as i64 + (corner & 1);
            let j = at[1].floor() as i64 + (corner >> 1);
            let key = TileKey {
                level,
                face,
                at: [i.div_euclid(TILE) as i32, j.div_euclid(TILE) as i32],
            };
            let tile = tile_of(key);
            let node = tile.nodes[(i.rem_euclid(TILE) + j.rem_euclid(TILE) * TILE) as usize];
            let weight = |a: usize, far: i64| {
                let t = at[a] - at[a].floor();
                if far == 1 { t } else { 1.0 - t }
            };
            height += f64::from(node.height) * weight(0, corner & 1) * weight(1, corner >> 1);
        }
        height / UNIT as f64
    }
}
