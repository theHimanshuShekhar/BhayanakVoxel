//! The Mangrove coast (#533): the shore where mangroves stand on stilt roots in shallow water,
//! with palms on the dry side.
//!
//! **Where.** The world map puts the shore row on low, gentle, warm, wet land beside the sea
//! ([`crate::biomes::Biomes::on_shore`]). In a shore row a mangrove stands on ground from
//! [`DEEPEST`] under the sea to [`WET`] over it, a palm or a bush only on dry ground, and no
//! trunk stands in the lanes of a noise, which leave open channels from the palms into the sea.
//! Everywhere else a Plant keeps to [`LAND_MIN`] as before, and no mangrove grows.
//!
//! **Under water.** Plants only fill air. What a mangrove has under the sea, its roots and the
//! foot of its trunk, is [`MANGROVE_ROOT_MATERIAL`], a sea Plant (#531): it is written into
//! water up to [`SEA_PLANT_SHAPE_LEVELS`] and is water beyond.

use brick_store::{BrickView, MANGROVE_ROOT_MATERIAL, SEA_PLANT_SHAPE_LEVELS};

use super::place::{Stand, claim_plants};
use super::*;
use crate::biomes::{self, BiomeId};
use crate::planet::{SLACK, Samples, WATER};

/// The lowest and the highest ground, in Voxels over sea level, that a grown mangrove stands on,
/// and the lowest for a young one of the middle storey, whose crown is nearer the water.
pub(super) const DEEPEST: f64 = -1.3 * M;
const WET: f64 = 0.2 * M;
const YOUNG_DEEPEST: f64 = -0.3 * M;
/// How far over the sea a mangrove's lowest leaves hang, in Voxels.
pub(super) const CROWN_CLEAR: f64 = 0.5 * M;
/// The lowest ground of a palm, and of anything else of the shore row's trees and bushes.
const PALM_FROM: f64 = 0.4 * M;
const DRY_FROM: f64 = 0.3 * M;

/// The open channels: no trunk stands where the noise of [`LANE_CELL`] is within [`LANE`] of 0.
const LANE_SALT: u64 = 0x6c61_6e65_7320_6f66;
const LANE_CELL: i32 = 1024;
const LANE: f64 = 0.18;

/// How far under the sea, and how far to the side of a box, a root may be of a mangrove that is
/// not in it, in Voxels: the deepest ground and what the roots go under it, and their spread.
const ROOTS_UNDER: f64 = 3.0 * M;
const ROOTS_ASIDE: f64 = 6.0 * M;

/// The least height over sea level of the ground that a candidate of `layer` may stand on, over
/// the Biomes `ids`: a shore row reaches into the sea.
pub(super) fn floor_of(layer: Layer, ids: impl IntoIterator<Item = BiomeId>) -> f64 {
    let table = biomes::table();
    if layer != Layer::Undergrowth && ids.into_iter().any(|id| table.get(id).shore) {
        DEEPEST
    } else {
        LAND_MIN
    }
}

/// The least [`floor_of`] any Biomes give a candidate of `layer`, for the bounds that run before
/// the Biomes are read.
pub(super) fn lowest_floor(layer: Layer) -> f64 {
    if layer == Layer::Undergrowth {
        LAND_MIN
    } else {
        DEEPEST
    }
}

impl Planet {
    /// Whether a tree or bush of `kind`, standing as `stand` says in a row that is a shore row or
    /// not, may stand on the ground at `anchor`.
    pub(super) fn stands(&self, kind: Kind, stand: Stand, shore: bool, anchor: [f64; 3]) -> bool {
        let height = distance(anchor) - self.shape.sea;
        if kind == Kind::Mangrove {
            let deepest = if stand == Stand::Under {
                YOUNG_DEEPEST
            } else {
                DEEPEST
            };
            return shore && (deepest..=WET).contains(&height) && !self.in_lane(anchor);
        }
        if !shore {
            return height >= LAND_MIN;
        }
        let from = if kind == Kind::Palm {
            PALM_FROM
        } else {
            DRY_FROM
        };
        height >= from && !self.in_lane(anchor)
    }

    /// Whether `anchor` is in one of the shore's open channels.
    pub(super) fn in_lane(&self, anchor: [f64; 3]) -> bool {
        let at = anchor.map(|c| c.round() as i32);
        crate::value_noise(self.map.seed() ^ LANE_SALT, at, LANE_CELL, &mut None).abs() < LANE
    }

    /// Writes the roots of the mangroves into the water of the brick at `coord` of mip `level`.
    pub(in crate::planet) fn grow_mangroves(
        &self,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        if !self.plants || level > SEA_PLANT_SHAPE_LEVELS {
            return;
        }
        match brick.view() {
            BrickView::Air => return,
            BrickView::Solid(m) if m != WATER => return,
            _ => {}
        }
        let samples = Samples::new(level, coord);
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        if !self.mangroves_in_box(&corners, samples.radii()) {
            return;
        }
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let size = samples.size;
        let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let cubes = self.plants_reaching(Layer::Trees, level, low, high);
        let young = self.plants_reaching(Layer::Middle, level, low, high);
        let near: Vec<&Tree> = (cubes.iter().chain(&young))
            .flat_map(|cube| cube.iter())
            .filter(|t| t.kind == Kind::Mangrove && t.reaches(reach_low, reach_high, size))
            .collect();
        if near.is_empty() {
            return;
        }
        let mut water = [0u64; 8];
        for at in 0..512usize {
            let local = [(at & 7) as u8, (at >> 3 & 7) as u8, (at >> 6) as u8];
            if brick.get(local) == Some(WATER) {
                water[at / 64] |= 1 << (at % 64);
            }
        }
        let mut roots = [0u64; 8];
        for (_, mask) in claim_plants(&near, &samples, water.map(|w| !w), true) {
            for (root, claimed) in roots.iter_mut().zip(mask) {
                *root |= claimed;
            }
        }
        if roots != [0; 8] {
            brick.fill_masks(&[(MANGROVE_ROOT_MATERIAL, roots)]);
        }
    }

    /// [`Planet::grow_mangroves`] for one point: `now`, or the root that stands in its water.
    pub(in crate::planet) fn mangrove_at(
        &self,
        level: usize,
        point: [f64; 3],
        now: Option<Material>,
    ) -> Option<Material> {
        if !self.plants || level > SEA_PLANT_SHAPE_LEVELS || now != Some(WATER) {
            return now;
        }
        let radius = distance(point);
        if radius > self.shape.sea + SLACK || radius < self.shape.sea - ROOTS_UNDER {
            return now;
        }
        let size = f64::from(1u32 << level);
        for layer in [Layer::Trees, Layer::Middle] {
            if !self.layer_may_reach_point(layer, point, size) {
                continue;
            }
            let (low, high) = Self::plant_box(layer, point, point, size);
            let cubes = self.plants_in_box(layer, low, high);
            let rooted = cubes
                .iter()
                .flat_map(|cube| cube.iter())
                .any(|t| t.kind == Kind::Mangrove && t.wood_at(point, size));
            if rooted {
                return Some(MANGROVE_ROOT_MATERIAL);
            }
        }
        now
    }

    /// Whether a mangrove's roots can be in the water of the box of `corners`, between `near`
    /// and `far` from the centre: never `false` where one is.
    pub(in crate::planet) fn mangroves_in_box(
        &self,
        corners: &[[f64; 3]; 8],
        (near, far): (f64, f64),
    ) -> bool {
        if !self.plants {
            return false;
        }
        let sea = self.shape.sea;
        if far < sea - ROOTS_UNDER || near > sea + SLACK {
            return false;
        }
        let low: [f64; 3] = std::array::from_fn(|a| {
            corners.iter().fold(f64::MAX, |m, c| m.min(c[a])) - ROOTS_ASIDE
        });
        let high: [f64; 3] = std::array::from_fn(|a| {
            corners.iter().fold(f64::MIN, |m, c| m.max(c[a])) + ROOTS_ASIDE
        });
        let wide = Self::box_points(low, high);
        let (_, highest) = self.ground_range_loose(&wide, 1.0);
        if highest < DEEPEST - SLACK {
            return false;
        }
        let table = biomes::table();
        self.map
            .ground_over_sized(&wide, 1.0)
            .is_none_or(|set| set.biomes().iter().any(|&id| table.get(id).shore))
    }
}

impl Tree {
    /// Whether the Voxel `size` wide sampled at `p` is in the wood of the tree.
    fn wood_at(&self, p: [f64; 3], size: f64) -> bool {
        let d = minus(p, self.anchor);
        let reach = self.bound + 1.5 * size;
        dot(d, d) <= reach * reach
            && (self.prims.iter()).any(|prim| !prim.leaf && self.prim_has(prim, p, size))
    }
}

#[cfg(test)]
pub(in crate::planet) mod tests {
    use super::*;
    use crate::planet::tests::planet;
    use std::sync::OnceLock;

    /// Ways up to where the ground of a mangrove coast of the test Planet is half a metre under
    /// the sea, found between a shore texel and a sea texel beside it.
    pub(in crate::planet) fn shores() -> &'static [[f64; 3]] {
        static SHORES: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
        SHORES.get_or_init(|| {
            let planet = planet();
            let map = planet.map();
            let id = biomes::table().find("Mangrove coast").expect("the row");
            let unit = |d: [f64; 3]| {
                let length = distance(d);
                d.map(|c| c / length)
            };
            let height = |up: [f64; 3]| planet.ground_height(up.map(|u| u * planet.shape.sea));
            let mut found: Vec<[f64; 3]> = Vec::new();
            for face in 0..6 {
                for j in 1..map.size() - 1 {
                    for i in 1..map.size() - 1 {
                        if map.texel(face, i, j).biome != id {
                            continue;
                        }
                        let sides = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)];
                        let Some(&(x, y)) = sides
                            .iter()
                            .find(|&&(x, y)| map.texel(face, x, y).elevation < 0)
                        else {
                            continue;
                        };
                        let mut a = unit(map.texel_direction(face, i, j));
                        let mut b = unit(map.texel_direction(face, x, y));
                        for _ in 0..30 {
                            let middle = unit(std::array::from_fn(|k| (a[k] + b[k]) / 2.0));
                            if height(middle) > -0.5 * M {
                                a = middle;
                            } else {
                                b = middle;
                            }
                        }
                        if !rooted_in(planet, b).is_empty() {
                            found.push(b);
                            if found.len() == 4 {
                                return found;
                            }
                        }
                    }
                }
            }
            found
        })
    }

    /// The trees and young trees of the box of 20 m round the ground at `up`.
    fn grown_in(planet: &Planet, up: [f64; 3]) -> Vec<Tree> {
        let sea = planet.shape.sea;
        let ground = sea + planet.ground_height(up.map(|u| u * sea));
        let at = up.map(|u| u * ground);
        let (low, high) = (at.map(|c| c - 10.0 * M), at.map(|c| c + 10.0 * M));
        [Layer::Trees, Layer::Middle]
            .into_iter()
            .flat_map(|layer| planet.plants_in_box(layer, low, high))
            .flat_map(|cube| cube.iter().cloned().collect::<Vec<_>>())
            .collect()
    }

    /// The mangroves of [`grown_in`] whose foot is under the sea.
    fn rooted_in(planet: &Planet, up: [f64; 3]) -> Vec<Tree> {
        grown_in(planet, up)
            .into_iter()
            .filter(|t| t.kind == Kind::Mangrove && distance(t.anchor) < planet.shape.sea - 0.2 * M)
            .collect()
    }

    /// The bricks of `level` round the water over the foot of each of the first mangroves of
    /// [`shores`].
    fn bricks(level: usize) -> Vec<BrickCoord> {
        let planet = planet();
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let mut out = Vec::new();
        for &up in shores() {
            for tree in rooted_in(planet, up).into_iter().take(2) {
                let low = tree.anchor.map(|c| ((c - 40.0) / width).floor() as i32);
                let high = tree.anchor.map(|c| ((c + 40.0) / width).floor() as i32);
                for z in low[2]..=high[2] {
                    for y in low[1]..=high[1] {
                        for x in low[0]..=high[0] {
                            out.push(BrickCoord([x, y, z]));
                        }
                    }
                }
            }
        }
        out.sort_unstable_by_key(|c| c.0);
        out.dedup();
        out
    }

    fn voxels(brick: &Brick) -> impl Iterator<Item = ([u8; 3], Option<Material>)> {
        (0..512usize).map(|k| {
            let local = [k & 7, k >> 3 & 7, k >> 6].map(|v| v as u8);
            (local, brick.get(local))
        })
    }

    fn roots(brick: &Brick) -> usize {
        voxels(brick)
            .filter(|(_, m)| *m == Some(MANGROVE_ROOT_MATERIAL))
            .count()
    }

    fn make(level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            planet().brick(coord)
        } else {
            planet().coarse_brick(level, coord)
        }
    }

    #[test]
    fn mangroves_stand_in_the_shallows_and_nothing_else_stands_in_the_sea() {
        let planet = planet();
        assert_eq!(shores().len(), 4, "the test Planet has mangrove coasts");
        let (mut wading, mut others) = (0, 0);
        for &up in shores() {
            for tree in grown_in(planet, up) {
                let height = distance(tree.anchor) - planet.shape.sea;
                if tree.kind == Kind::Mangrove {
                    for leaf in tree.prims.iter().filter(|p| p.leaf) {
                        let (c, _) = leaf.sphere();
                        assert!(height + c[2] >= CROWN_CLEAR - 0.1, "a crown in the water");
                    }
                    assert!((DEEPEST..=WET).contains(&height), "{} m", height / M);
                    assert!(!planet.in_lane(tree.anchor), "a mangrove in a channel");
                    wading += usize::from(height < 0.0);
                } else {
                    assert!(height >= DRY_FROM, "{:?} at {} m", tree.kind, height / M);
                    others += 1;
                }
            }
        }
        assert!(wading > 3, "{wading} in the water, {others} on land");
    }

    #[test]
    fn roots_stand_in_the_water_to_level_2_and_the_point_and_the_brick_agree() {
        let planet = planet();
        let bare = planet.clone().without_plants();
        for level in 0..=3 {
            let mut count = 0;
            for coord in bricks(level) {
                let brick = make(level, coord);
                let samples = Samples::new(level, coord);
                let held = roots(&brick);
                count += held;
                if held > 0 {
                    let mut above = coord;
                    for over in level..=12 {
                        assert!(!planet.clear_water(over, above), "{over} {above:?}");
                        above = above.parent();
                    }
                    let without = if level == 0 {
                        bare.brick(coord)
                    } else {
                        bare.coarse_brick(level, coord)
                    };
                    for (local, material) in voxels(&brick) {
                        if material == Some(MANGROVE_ROOT_MATERIAL) {
                            assert_eq!(without.get(local), Some(WATER), "{level} {local:?}");
                        }
                    }
                }
                for (local, material) in voxels(&brick).step_by(5) {
                    let at = samples.at(local);
                    if material == Some(MANGROVE_ROOT_MATERIAL) {
                        assert_eq!(
                            planet.mangrove_at(level, at, Some(WATER)),
                            material,
                            "level {level} {at:?}"
                        );
                    } else if material == Some(WATER) {
                        assert_eq!(
                            planet.mangrove_at(level, at, Some(WATER)),
                            material,
                            "level {level} {at:?}"
                        );
                    }
                }
            }
            if level <= SEA_PLANT_SHAPE_LEVELS {
                assert!(count > 20, "level {level}: {count} Voxels of root");
            } else {
                assert_eq!(count, 0, "level {level}");
            }
        }
    }

    #[test]
    fn the_mangroves_are_the_same_at_1_4_and_all_threads() {
        let coords: Vec<(usize, BrickCoord)> = [0, 1, 2]
            .into_iter()
            .flat_map(|level| bricks(level).into_iter().take(64).map(move |c| (level, c)))
            .collect();
        let made = |threads: usize| {
            machine::par_map(&coords, 4, threads, |&(level, coord)| make(level, coord))
        };
        let one = made(1);
        for threads in [4, machine::threads()] {
            assert!(made(threads) == one, "{threads} threads");
        }
    }
}
