//! The far canopy's tests (#793): the line between levels 6 and 7.

use std::collections::BTreeMap;

use materials::MaterialTable;

use super::super::levers::{FAR_FOREST, Levers};
use super::super::tests::planet;
use super::canopy::CANOPY_FROM;
use super::tests::{box_at, scan, texels_of};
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
    bricks: BTreeMap<[i32; 3], (Brick, Brick)>,
}

impl<'a> Made<'a> {
    fn new(planet: &'a Planet, level: usize) -> Self {
        Made {
            planet,
            level,
            bricks: BTreeMap::new(),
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
            let way = unit(flat).expect("a way up");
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
    let seen = machine::par_map(&FORESTS, 1, machine::threads(), |name| {
        let mut sums = [Seen::default(); 3];
        for up in spots(name) {
            for (sum, level) in sums
                .iter_mut()
                .zip([CANOPY_FROM - 1, CANOPY_FROM, MAX_LEVEL])
            {
                let mut made = Made::new(planet, level);
                sum.add(&seen(&mut made, up, 320.0, 64));
            }
        }
        sums
    });
    for (name, sums) in FORESTS.into_iter().zip(seen) {
        let [single, canopy, last] = sums;
        eprintln!(
            "{name}: level 8 cover {:.3}, height {:.1} m, colour {:.3?}",
            last.cover(),
            last.mean_height(),
            last.mean_colour()
        );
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
        // Each forest by itself: cover, height in metres, and colour.
        assert!(
            off[0].abs() <= 0.17 && off[1].abs() <= 4.5 && off[2] <= 0.03,
            "{name} changes at the line: {off:.3?}"
        );
        worst = std::array::from_fn(|i| worst[i].max(off[i].abs()));
        means = std::array::from_fn(|i| means[i] + off[i] / FORESTS.len() as f64);
    }
    eprintln!("worst [cover, height m, colour]: {worst:.3?}; mean of the differences {means:.3?}");
    // All together: what a view of many forests shows.
    assert!(
        means[0].abs() <= 0.09 && means[1].abs() <= 1.0 && means[2] <= 0.015,
        "the forests change at the line: {means:.3?}"
    );
}

#[test]
fn no_living_tree_of_level_6_vanishes_at_a_canopy_level() {
    let planet = planet();
    for level in CANOPY_FROM..=MAX_LEVEL {
        let counts = machine::par_map(&FORESTS, 1, machine::threads(), |name| {
            let up = spots(name)[1];
            let mut made = Made::new(planet, level);
            let ground = planet.sea_radius() + planet.ground_height(up);
            let middle = up.map(|c| c * ground);
            let low = middle.map(|c| c - 60.0 * M);
            let high = middle.map(|c| c + 60.0 * M);
            // [living, of them without a Plant Voxel, of them without any, dead, of them without
            // any].
            let mut counts = [0u32; 5];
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
                    let none = u32::from(found.is_empty());
                    if tree.dead {
                        counts[3] += 1;
                        counts[4] += none;
                    } else {
                        counts[0] += 1;
                        counts[1] += u32::from(!found.iter().any(|&plant| plant));
                        counts[2] += none;
                    }
                }
            }
            counts
        });
        let [living, unleafed, lost, dead, dead_lost] = counts
            .iter()
            .fold([0u32; 5], |sum, c| std::array::from_fn(|i| sum[i] + c[i]));
        eprintln!(
            "level {level}: {living} living trees, {unleafed} without a Plant Voxel, {lost} \
             without any; {dead} dead, {dead_lost} without any Voxel"
        );
        assert!(living > 500, "too few trees to say");
        assert_eq!(
            (lost, dead_lost),
            (0, 0),
            "a tree vanishes at level {level}"
        );
        // A few have only ground on their axis: 0.3% at level 7, 1.1% at level 8.
        assert!(
            unleafed * 50 <= living,
            "{unleafed} of {living} show no leaf"
        );
    }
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

/// The trees of the scan and the giants of the groves and of the Jungle, living and dead.
fn whole_trees_and_giants() -> Vec<Tree> {
    let planet = planet();
    let mut cubes = Vec::new();
    for &(low, high) in &scan().boxes {
        cubes.extend(planet.trees_in_box(low, high));
    }
    let groves = planet.groves().iter().map(|g| (g.up, g.radius));
    let jungle = texels_of("Jungle", 12)
        .into_iter()
        .map(|up| (up, 100.0 * M));
    for (up, half) in groves.chain(jungle) {
        let (low, high) = box_at(up, half);
        cubes.extend(planet.plants_in_box(Layer::Giants, low, high));
    }
    // All the dead and the giants, and every third of the others.
    let mut others = 0;
    let mut take = |t: &Tree| {
        if t.dead || t.kind.layer() == Layer::Giants {
            return true;
        }
        others += 1;
        others % 3 == 0
    };
    cubes
        .iter()
        .flat_map(|cube| cube.iter())
        .filter(|t| take(t))
        .cloned()
        .collect()
}

/// [`Planet::air_below`] says that every Voxel of level 0 under a brick is air, and the loader
/// skips the whole subtree on that answer. Under a canopy level are the grown trees, which reach
/// farther than their domes, and at a thinner far forest some have no dome at all.
#[test]
fn no_ancestor_of_a_brick_with_a_trees_voxel_is_called_air_over_a_canopy() {
    let trees = whole_trees_and_giants();
    assert!(trees.iter().filter(|t| t.dead).count() >= 20, "dead trees");
    let giants = trees
        .iter()
        .filter(|t| t.kind.layer() == Layer::Giants)
        .count();
    assert!(giants >= 20, "{giants} giants");
    let mut failures = Vec::new();
    for far_forest in [FAR_FOREST.0, 0.0, FAR_FOREST.1] {
        let thin = planet()
            .clone()
            .with_levers(Levers {
                far_forest,
                ..Levers::FULL
            })
            .with_cover_density(0.0);
        let bare = thin.clone().without_plants();
        let found = machine::par_map(&trees, 1, machine::threads(), |tree| {
            let mut bad = Vec::new();
            for up in [0.05, 0.3, 0.6, 0.85, 0.97] {
                for (a, s) in [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                    let side = 0.7 * tree.width;
                    let local = [f64::from(a) * side, f64::from(s) * side, up * tree.height];
                    let coord = brick_at(tree.world_of_local(local), 0);
                    let mut above = coord;
                    let mut air = Vec::new();
                    for level in 0..=12 {
                        if level >= CANOPY_FROM && thin.air_below(level, above) {
                            air.push(level);
                        }
                        above = above.parent();
                    }
                    if air.is_empty() {
                        continue;
                    }
                    let (with, without) = (thin.brick(coord), bare.brick(coord));
                    let has_plant = (0..512usize).any(|i| {
                        let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
                        without.get(local).is_none() && with.get(local).is_some()
                    });
                    if has_plant {
                        bad.push((tree.kind, tree.dead, coord, air));
                    }
                }
            }
            bad
        });
        let bad: Vec<_> = found.into_iter().flatten().collect();
        if let Some(first) = bad.first() {
            let dead = bad.iter().filter(|b| b.1).count();
            failures.push(format!(
                "far_forest {far_forest}: {} bricks with a tree's Voxel are called air ({dead} of dead trees), first {first:?}",
                bad.len()
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The brick of mip `level` that holds `point`.
fn brick_at(point: [f64; 3], level: usize) -> BrickCoord {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    BrickCoord(point.map(|c| (c / width).floor() as i32))
}

/// The search for a crown remembers the cubes that it finds with no site, which the searches
/// after it skip. That changes nothing: a cube remembered as empty has no site, and the answer
/// is that of the crowns of every cube, read with nothing remembered.
#[test]
fn a_cube_remembered_as_empty_has_no_site_and_the_answer_is_that_of_every_cube() {
    let planet = planet();
    let level = CANOPY_FROM;
    let size = f64::from(1u32 << level);
    let width = f64::from(BRICK_SIZE) * size;
    let mut cache = crate::detail::Cache::default();
    let (mut by_sites, mut with, mut without) = (0, 0, 0);
    for (biome, lift) in [
        ("Temperate forest", 0),
        ("Temperate forest", 4),
        ("Desert dunes", 0),
        ("Snowy plains", 0),
    ] {
        let up = spots(biome)[1];
        let radius = planet.sea_radius() + planet.ground_height(up);
        let mut coord = brick_at(up.map(|c| c * radius), level).0;
        let axis = (0..3)
            .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
            .unwrap();
        coord[axis] += if up[axis] > 0.0 { lift } else { -lift };
        let low = coord.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        for layer in [Layer::Giants, Layer::Trees] {
            let answer = planet.canopy_reaches(layer, level, low, high);
            let (lo, hi) = Planet::plant_box(layer, low, high, size);
            let first = lo.map(|c| cube_of(c, layer.cell()));
            let last = hi.map(|c| cube_of(c, layer.cell()));
            let mut crowns = Vec::new();
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    for x in first[0]..=last[0] {
                        let cube = [x, y, z];
                        let sites = planet.plant_sites_in(layer, cube, &mut cache);
                        let at = cube.map(block_of);
                        let block = Sites::of(layer).block(planet.sites_id(layer), at);
                        let bit = 1u64 << bit_of(cube);
                        if block.is_some_and(|b| b.empty & bit != 0) {
                            assert!(sites.is_empty(), "{biome} {layer:?}: {cube:?} has sites");
                            by_sites += usize::from(planet.empty_cubes(layer, at) & bit == 0);
                        }
                        for site in sites {
                            if layer != Layer::Trees || planet.draws_far(site.seed(), level) {
                                planet.crown(site, &mut cache, &mut crowns);
                            }
                        }
                    }
                }
            }
            let every = planet.layer_may_reach(layer, low, high, size)
                && crowns.iter().any(|c| c.reaches(low, high, size));
            assert_eq!(answer, every, "{biome} lift {lift} {layer:?}");
            if answer {
                with += 1;
            } else {
                without += 1;
            }
        }
    }
    assert!(by_sites > 0, "no cube was remembered for having no site");
    assert!(
        with > 0 && without > 0,
        "{with} with a dome, {without} without"
    );
}
