//! Which regions of bricks are plain ground (#562): ground that no river, lake, sea, Glacier,
//! Cave, Formation or cliff vine can change, so that the whole-number fill (`crate::fill`) makes
//! it. Plants, ground cover and crystals do not make ground less plain: the CPU adds them
//! afterwards, as it does to the ground of today's generator.
//!
//! The answer is one way: "plain" must be right, "not plain" may be cautious. It asks the same
//! bounds as [`Planet::brick`] does, over the box of the whole region.

use brick_store::{BRICK_SIZE, BrickCoord};

use super::{Planet, SLACK, radii_of_box, surface::VINES_STEEP};
use crate::biomes;
use crate::rivers::Near;

/// Voxels of the region's level added round a region's box.
const MARGIN: f64 = 2.0;
/// How far, in Voxels, the ground must be above the sea: the fill's heights are whole-number
/// ones, which are near today's and not equal to them.
const SEA_MARGIN: f64 = 16.0;
/// The narrowest box, in Voxels, that a box too large for the map is split into.
const SPLIT_TO: f64 = 16.0;

/// A cube of `bricks` x `bricks` x `bricks` bricks of one mip level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Region {
    pub level: u8,
    /// The first brick, at the region's low corner.
    pub first: [i32; 3],
    pub bricks: u32,
}

impl Region {
    /// The bricks along a region's side, unless a caller asks for another.
    pub const BRICKS: u32 = 8;

    /// The region of side [`Region::BRICKS`] that holds `brick`.
    pub fn holding(level: u8, brick: BrickCoord) -> Region {
        let side = Region::BRICKS as i32;
        Region {
            level,
            first: brick.0.map(|c| c.div_euclid(side) * side),
            bricks: Region::BRICKS,
        }
    }

    /// The width of its Voxels, and its box with [`MARGIN`] round it.
    fn voxel_box(self) -> (f64, [f64; 3], [f64; 3]) {
        let size = f64::from(1u32 << self.level);
        let width = f64::from(BRICK_SIZE) * size;
        let side = f64::from(self.bricks) * width;
        let margin = MARGIN * size;
        let low: [f64; 3] = self.first.map(|c| f64::from(c) * width - margin);
        (size, low, low.map(|c| c + side + 2.0 * margin))
    }

    /// The bricks of the region, `x` first, then `y`, then `z`.
    pub fn coords(self) -> impl Iterator<Item = BrickCoord> {
        let n = self.bricks as i32;
        (0..n * n * n).map(move |i| {
            let at = [i % n, i / n % n, i / n / n];
            BrickCoord(std::array::from_fn(|a| self.first[a] + at[a]))
        })
    }
}

/// Why a region is not plain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotPlain {
    /// Deep in the interior's layers.
    Deep,
    /// The ground may be at or under the sea.
    Sea,
    /// A river or a lake can reach it.
    Water,
    Glacier,
    Cave,
    Formation,
    /// Vines may cover its steep rock, or the map cannot say which Biomes are over it.
    Vines,
}

impl Planet {
    /// Whether the fill can make every brick of `region`, and if not, why.
    pub fn plain(&self, region: Region) -> Result<(), NotPlain> {
        self.plain_with(region, true)
    }

    /// Temporary, to count what sea support wins (#562): [`Planet::plain`] without the sea.
    pub fn plain_but_for_the_sea(&self, region: Region) -> Result<(), NotPlain> {
        self.plain_with(region, false)
    }

    fn plain_with(&self, region: Region, refuse_sea: bool) -> Result<(), NotPlain> {
        let (size, low, high) = region.voxel_box();
        let (near, far) = radii_of_box(low, high);
        if near >= f64::from(self.shape.max) {
            return Ok(());
        }
        if far <= f64::from(self.shape.interior) {
            return Err(NotPlain::Deep);
        }
        let corners = corners_of(low, high);
        let river = Near::build(&self.map, &corners, size);
        if river.is_some() {
            return Err(NotPlain::Water);
        }
        let bounds = self
            .open_ground(&corners, size, true)
            .channelled(&corners, None);
        if bounds.ice > f64::NEG_INFINITY {
            return Err(NotPlain::Glacier);
        }
        if refuse_sea && bounds.low < SEA_MARGIN {
            return Err(NotPlain::Sea);
        }
        let sea = self.shape.sea;
        if self.formations.adds()
            && !self
                .formations
                .adds_near(&self.map, low, high, size.max(1.0))
                .is_empty()
        {
            return Err(NotPlain::Formation);
        }
        let shallowest = sea + bounds.low - far - SLACK - SEA_MARGIN;
        let deepest = sea + bounds.high - near + SLACK + SEA_MARGIN;
        let half = (size - 1.0) / 2.0;
        if deepest > 0.0
            && self.formations.may_carve(
                half,
                shallowest,
                bounds.high,
                f64::from(crate::world_map::SEA_LEVEL),
            )
            && !self
                .formations
                .carvers_near(&self.map, low, high, 1.0, size)
                .is_empty()
        {
            return Err(NotPlain::Cave);
        }
        if self.may_vine(low, high, size) {
            return Err(NotPlain::Vines);
        }
        Ok(())
    }

    /// Whether cliff vines (#530) may be on ground in `region`.
    pub(super) fn region_may_vine(&self, region: Region) -> bool {
        let (size, low, high) = region.voxel_box();
        self.may_vine(low, high, size)
    }

    /// Whether cliff vines (#530) may be on ground in the box.
    fn may_vine(&self, low: [f64; 3], high: [f64; 3], size: f64) -> bool {
        let corners = corners_of(low, high);
        if let Some((own, frayed)) = self.map.ground_parts_over(&corners, size, true) {
            let steepest = own.steepest.max(frayed.map_or(0.0, |set| set.steepest));
            let vined = own
                .biomes()
                .iter()
                .chain(frayed.iter().flat_map(|set| set.biomes()))
                .any(|&id| biomes::table().get(id).vines > 0.0);
            return vined && steepest * self.strata.most_steepening(1.0, size) >= VINES_STEEP;
        }
        if high[0] - low[0] <= SPLIT_TO * size {
            return true;
        }
        let middle: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
        (0..8).any(|i| {
            let upper = |a: usize| i >> a & 1 == 1;
            self.may_vine(
                std::array::from_fn(|a| if upper(a) { middle[a] } else { low[a] }),
                std::array::from_fn(|a| if upper(a) { high[a] } else { middle[a] }),
                size,
            )
        })
    }
}

fn corners_of(low: [f64; 3], high: [f64; 3]) -> [[f64; 3]; 8] {
    std::array::from_fn(|i| std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] }))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use brick_store::Material;

    use super::*;
    use crate::fill::{self, Made, Place};
    use crate::heights::HeightMaker;
    use crate::planet::{BLUE_ICE, GLACIER_ICE, ICE, WATER};
    use crate::world_map::{WORLD_MAP_SIZE, WorldMap};

    /// Water, ice, Glacier ice and blue ice: nothing of them may be in plain ground.
    fn wet(planet: &Planet, region: Region) -> bool {
        region.coords().any(|coord| {
            let brick = planet.terrain(usize::from(region.level), coord);
            let mut counts = BTreeMap::new();
            brick.count_materials(&brick.solid_mask(), &mut counts);
            [WATER, ICE, GLACIER_ICE, BLUE_ICE]
                .iter()
                .any(|m: &Material| counts.contains_key(m))
        })
    }

    #[test]
    fn plain_ground_has_no_water_or_ice_and_its_fill_is_the_same_on_any_threads() {
        let planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
        let sea = planet.sea_radius();
        let spawn = planet.spawn();
        let home = Region::holding(0, BrickCoord(spawn.map(|c| (c / 8.0).floor() as i32)));
        let mut plain = Vec::new();
        let mut why = BTreeMap::new();
        // A column of regions every 400 m east and west of the Spawn's, and the cube's edges.
        for x in -12..=12 {
            for z in -2..=2 {
                let mut region = home;
                region.first[0] += x * 8 * 16;
                region.first[2] += z * 8;
                match planet.plain(region) {
                    Ok(()) => plain.push(region),
                    Err(e) => *why.entry(format!("{e:?}")).or_insert(0) += 1,
                }
            }
        }
        println!("plain {} of 125, the rest {why:?}", plain.len());
        for &region in plain.iter().take(6) {
            assert!(!wet(&planet, region), "{region:?}");
        }
        // The fill: the same bytes from one thread and from all of them.
        let maker = HeightMaker::new(&planet.map);
        let beds = planet.fill_beds();
        let rows = fill::rows();
        let coords: Vec<BrickCoord> = home.coords().collect();
        let places: Vec<Place> = coords.iter().map(|&c| Place::new(sea, 0, c)).collect();
        let mut keys: Vec<_> = places.iter().flat_map(Place::tiles).collect();
        keys.sort_unstable_by_key(|k| (k.face, k.level, k.at));
        keys.dedup();
        let run = |threads: usize| {
            let made = Made(
                keys.iter()
                    .copied()
                    .zip(maker.tiles(&keys, threads))
                    .map(|(key, heights)| (key, (heights, planet.fill_columns(key))))
                    .collect(),
            );
            machine::par_map(&places, 8, threads, |place| {
                fill::fill(&rows, &beds, place, &made)
            })
        };
        let one = run(1);
        assert!(one == run(4) && one == run(machine::threads()));
    }
}
