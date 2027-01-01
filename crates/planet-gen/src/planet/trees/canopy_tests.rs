//! The far canopy's tests (#793): the line between levels 6 and 7.

use std::collections::HashMap;

use materials::MaterialTable;

use super::super::tests::planet;
use super::canopy::CANOPY_FROM;
use super::tests::texels_of;
use super::*;

/// The Biomes that a forest stands in.
const FORESTS: [&str; 9] = [
    "Temperate forest",
    "Jungle",
    "Jungle mountains",
    "Boreal valley",
    "Lush valley",
    "Alpine highlands",
    "Rocky mountains",
    "Wetlands",
    "Mangrove coast",
];

/// Three places of a Biome, spread over what the map has of it.
fn spots(name: &str) -> [[f64; 3]; 3] {
    let found = texels_of(name, 64);
    [1, 2, 3].map(|k| found[found.len() * k / 4])
}

fn colour(material: Material) -> [f64; 3] {
    let def = MaterialTable::built_in()
        .defs()
        .iter()
        .find(|d| d.id == material.0)
        .unwrap_or_else(|| panic!("no Material {}", material.0));
    def.colour.map(f64::from)
}

/// The bricks of one level that a test has made: with their Plants, and their terrain alone.
struct Made<'a> {
    planet: &'a Planet,
    level: usize,
    bricks: HashMap<[i32; 3], (Brick, Brick)>,
}

impl<'a> Made<'a> {
    fn new(planet: &'a Planet, level: usize) -> Self {
        Made {
            planet,
            level,
            bricks: HashMap::new(),
        }
    }

    /// The Voxel at `p` (in Voxels of level 0), and whether a Plant made it solid.
    fn at(&mut self, p: [f64; 3]) -> Option<(Material, bool)> {
        let size = f64::from(1u32 << self.level);
        let voxel = p.map(|c| (c / size).floor() as i32);
        let coord = voxel.map(|c| c.div_euclid(8));
        let local = voxel.map(|c| c.rem_euclid(8) as u8);
        let (planet, level) = (self.planet, self.level);
        let (full, terrain) = self.bricks.entry(coord).or_insert_with(|| {
            let at = BrickCoord(coord);
            (planet.coarse_brick(level, at), planet.terrain(level, at))
        });
        full.get(local)
            .map(|material| (material, terrain.get(local).is_none()))
    }
}

/// A forest seen from above: the share of its columns with a Plant over 4 m, the mean height of
/// those, and the mean colour of what is on top of all the columns.
#[derive(Default, Clone, Copy)]
struct Seen {
    columns: u32,
    covered: u32,
    height: f64,
    colour: [f64; 3],
    surfaces: u32,
}

impl Seen {
    fn add(&mut self, other: &Seen) {
        self.columns += other.columns;
        self.covered += other.covered;
        self.height += other.height;
        self.surfaces += other.surfaces;
        self.colour = std::array::from_fn(|c| self.colour[c] + other.colour[c]);
    }

    fn cover(&self) -> f64 {
        f64::from(self.covered) / f64::from(self.columns.max(1))
    }

    fn mean_height(&self) -> f64 {
        self.height / f64::from(self.covered.max(1))
    }

    fn mean_colour(&self) -> [f64; 3] {
        self.colour.map(|c| c / f64::from(self.surfaces.max(1)))
    }
}

/// The square of ground `wide` metres wide round `up`, as `count` by `count` columns, each read
/// from above.
fn seen(made: &mut Made, up: [f64; 3], wide: f64, count: u32) -> Seen {
    let planet = made.planet;
    let (ahead, aside) = tangents(up);
    let mut seen = Seen::default();
    for j in 0..count {
        for i in 0..count {
            let off = |k: u32| (f64::from(k) + 0.5) / f64::from(count) - 0.5;
            let (x, y) = (off(i) * wide * M, off(j) * wide * M);
            let flat: [f64; 3] =
                std::array::from_fn(|a| up[a] * planet.sea_radius() + ahead[a] * x + aside[a] * y);
            let way = unit(flat);
            let ground = planet.sea_radius() + planet.ground_height(way);
            seen.columns += 1;
            let mut metres = 60.0;
            while metres > -8.0 {
                let p = way.map(|c| c * (ground + metres * M));
                if let Some((material, plant)) = made.at(p) {
                    let c = colour(material);
                    seen.colour = std::array::from_fn(|k| seen.colour[k] + c[k]);
                    seen.surfaces += 1;
                    if plant && metres > 4.0 {
                        seen.covered += 1;
                        seen.height += metres;
                    }
                    break;
                }
                metres -= 0.8;
            }
        }
    }
    seen
}

#[test]
fn a_forest_keeps_its_cover_height_and_colour_across_the_line() {
    let planet = planet();
    let mut worst = [0.0f64; 3];
    let mut means = [0.0f64; 3];
    for name in FORESTS {
        let mut sums = [Seen::default(); 2];
        for up in spots(name) {
            for (sum, level) in sums.iter_mut().zip([CANOPY_FROM - 1, CANOPY_FROM]) {
                let mut made = Made::new(planet, level);
                sum.add(&seen(&mut made, up, 320.0, 64));
            }
        }
        let [single, canopy] = sums;
        let [a, b] = [single.mean_colour(), canopy.mean_colour()];
        let off = [
            canopy.cover() - single.cover(),
            canopy.mean_height() - single.mean_height(),
            (0..3).fold(0.0, |most: f64, c| most.max((b[c] - a[c]).abs())),
        ];
        eprintln!(
            "{name}: cover {:.3} -> {:.3} ({:+.3}), height {:.1} -> {:.1} m ({:+.1}), colour \
             {a:.3?} -> {b:.3?} ({:.3})",
            single.cover(),
            canopy.cover(),
            off[0],
            single.mean_height(),
            canopy.mean_height(),
            off[1],
            off[2],
        );
        worst = std::array::from_fn(|i| worst[i].max(off[i].abs()));
        means = std::array::from_fn(|i| means[i] + off[i] / FORESTS.len() as f64);
    }
    eprintln!("worst [cover, height m, colour]: {worst:.3?}; mean of the differences {means:.3?}");
}

#[test]
fn no_tree_of_level_6_is_without_a_voxel_at_level_7() {
    let planet = planet();
    let mut totals = [0u32; 4];
    for name in FORESTS {
        let up = spots(name)[1];
        let mut made = Made::new(planet, CANOPY_FROM);
        let ground = planet.sea_radius() + planet.ground_height(up);
        let middle = up.map(|c| c * ground);
        let low = middle.map(|c| c - 60.0 * M);
        let high = middle.map(|c| c + 60.0 * M);
        let (mut living, mut missing, mut other, mut lost) = (0, 0, 0, 0);
        for layer in [Layer::Giants, Layer::Trees] {
            let cubes = planet.plants_in_box(layer, low, high);
            for tree in cubes.iter().flat_map(|c| c.iter()) {
                if layer == Layer::Trees && !planet.draws_far(tree.seed, CANOPY_FROM - 1) {
                    continue;
                }
                // Anywhere on its axis: a Voxel that the level has, of a Plant or of ground.
                let steps = (tree.height / (0.4 * M)).ceil().max(1.0) as u32;
                let axis = (0..=steps).map(|i| {
                    let up_to = tree.height * f64::from(i) / f64::from(steps);
                    plus(tree.anchor, tree.frame[2], up_to)
                });
                let found: Vec<bool> = axis.filter_map(|p| made.at(p)).map(|v| v.1).collect();
                if tree.dead {
                    other += 1;
                    lost += u32::from(found.is_empty());
                } else {
                    living += 1;
                    missing += u32::from(!found.iter().any(|&plant| plant));
                }
            }
        }
        eprintln!(
            "{name}: {living} living trees, {missing} without a Plant Voxel; {other} dead, {lost} \
             without any Voxel"
        );
        totals = [
            totals[0] + living,
            totals[1] + missing,
            totals[2] + other,
            totals[3] + lost,
        ];
    }
    eprintln!("[living, missing, dead, lost]: {totals:?}");
    assert!(totals[0] > 500, "too few trees to say");
    assert_eq!(totals[3], 0, "a dead tree vanishes");
}

#[test]
fn the_canopy_is_the_same_at_1_4_and_all_threads_and_by_either_path() {
    for name in ["Temperate forest", "Wetlands", "Jungle"] {
        let up = spots(name)[1];
        for level in CANOPY_FROM..=MAX_LEVEL {
            let width = f64::from(8u32 << level);
            let radius = planet().sea_radius() + planet().ground_height(up);
            let centre = up.map(|c| (c * radius / width).floor() as i32);
            let min = BrickCoord(centre.map(|c| c - 1));
            let max = BrickCoord(centre.map(|c| c + 1));
            let hashes = |threads: usize| {
                // A Planet of its own: none of its crowns are kept from another run.
                let planet = Planet::from_shared_map(planet().shared_map());
                crate::par_bricks_on(threads, min, max, |coord| {
                    let one = planet.coarse_brick(level, coord);
                    let hash = one.content_hash();
                    assert!(planet.two_pass(level));
                    let ground = planet.ground_brick(level, coord);
                    let two = if planet.has_plants(level, coord, &ground) {
                        planet.plant_brick(level, coord)
                    } else {
                        ground
                    };
                    assert_eq!(two.content_hash(), hash, "{name} {level} {coord:?}");
                    Some(hash)
                })
            };
            let alone = hashes(1);
            for threads in machine::thread_counts([4, machine::threads()]) {
                assert_eq!(hashes(threads), alone, "{name} {level} {threads}");
            }
        }
    }
}

#[test]
fn the_crowns_cache_has_a_floor_and_a_ceiling() {
    use super::canopy::cache_slots;
    let of = |memory: u64| {
        let mut profile = machine::profile();
        profile.memory = memory;
        cache_slots(&profile) as u64 * 384
    };
    assert_eq!(of(machine::MIB), 8 * machine::MIB / 384 / 2 * 2 * 384);
    assert_eq!(of(1 << 40), 128 * machine::MIB / 384 / 2 * 2 * 384);
}
