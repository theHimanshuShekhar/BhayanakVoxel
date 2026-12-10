//! The tour's four shots of the Plants (#205): a forest floor at eye height, snowy conifers from
//! 50 m, the canopy of a jungle from 500 m and the edge of a forest from 20 km. Each searches the
//! world map for the Biome that has the Plants, and then the Planet's own Plants (`plant_sites`)
//! for the one it frames, so the tour follows the generator whatever it grows: a pure function of
//! the seed and the map, on the survey's nodes in order (see the tour's text).

use brick_store::VOXELS_PER_METRE;
use planet_gen::biomes::{self, BiomeId};
use planet_gen::planet::{PlantKind, PlantSite, tangents};

use super::world::{V3, World, add, dot, mul, norm};
use super::{Found, NOON, Spot, Sun, Tour, degrees};

/// Metres, in Voxels.
const M: f64 = VOXELS_PER_METRE;

/// The Biomes whose nodes a search is over: those of `names`, found in the table.
fn ids(names: &[&str]) -> Vec<BiomeId> {
    names
        .iter()
        .filter_map(|name| biomes::table().find(name))
        .collect()
}

/// The survey's nodes that are land of one of `biomes`, between `low` and `high` metres above the
/// sea, spread evenly down to at most `most` of them, in node order.
fn candidates(t: &Tour, biomes: &[BiomeId], (low, high): (f64, f64), most: usize) -> Vec<usize> {
    let s = &t.survey;
    let all: Vec<usize> = (0..s.len())
        .filter(|&k| {
            (low..high).contains(&s.height[k])
                && biomes.contains(&t.world.map.sample(s.dirs[k]).biome)
        })
        .collect();
    let step = all.len().div_ceil(most.max(1)).max(1);
    all.into_iter().step_by(step).collect()
}

/// The Plants anchored within `half` metres, to each side, of the ground in direction `d`.
fn plants_near(w: &World, d: V3, half: f64) -> Vec<PlantSite> {
    let up = norm(d);
    let ground = mul(up, w.planet.sea_radius() + w.planet.ground_height(up));
    let reach = half * M;
    w.planet
        .plant_sites(ground.map(|c| c - reach), ground.map(|c| c + reach))
}

/// A point on the ground `metres` from `anchor` along `way` (a unit vector across the ground),
/// `alt` metres above it.
fn on_ground(w: &World, anchor: V3, way: V3, metres: f64, alt: f64) -> V3 {
    let flat = add(anchor, mul(way, metres * M));
    w.eye(norm(flat), alt)
}

/// The tree of the plants found nearest to the middle of the box that is of `kind`, and at least
/// `least` metres high.
fn tree_of(sites: &[PlantSite], middle: V3, kinds: &[PlantKind], least: f64) -> Option<PlantSite> {
    sites
        .iter()
        .filter(|s| kinds.contains(&s.kind) && s.height >= least * M)
        .min_by(|a, b| {
            let d = |s: &PlantSite| {
                let off = add(s.anchor, mul(middle, -1.0));
                dot(off, off)
            };
            d(a).total_cmp(&d(b))
        })
        .copied()
}

/// A forest floor at eye height: the node of the temperate forests with the most trees within
/// 40 m, seen from 12 m away at 1.7 m, looking at the trunk of the tree nearest its middle.
pub(super) fn forest_floor(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let forests = ids(&["Temperate forest", "Lush valley", "Boreal valley"]);
    let nodes = candidates(t, &forests, (5.0, 700.0), 64);
    let trees = [PlantKind::Broadleaf, PlantKind::Conifer];
    let best = t.survey.best_in(1, nodes.len(), |n| {
        let d = t.survey.dirs[nodes[n]];
        let sites = plants_near(w, d, 40.0);
        let count = sites.iter().filter(|s| trees.contains(&s.kind)).count();
        let middle = mul(
            norm(d),
            w.planet.sea_radius() + w.planet.ground_height(norm(d)),
        );
        let tree = tree_of(&sites, middle, &trees, 10.0)?;
        Some((count as f64, (d, tree, count)))
    });
    let (_, _, (d, tree, count)) =
        best.ok_or("no temperate forest has a tree of 10 m or more on the map")?;
    let (ahead, _) = tangents(tree.up);
    let eye = on_ground(w, tree.anchor, ahead, -12.0, 1.7);
    Ok(Found {
        note: format!(
            "{count} trees within 40 m at {}; the tree is {:.0} m high, 12 m ahead",
            degrees(d),
            tree.height / M
        ),
        camera: Spot::At(eye),
        target: Spot::At(add(tree.anchor, mul(tree.up, 4.0 * M))),
        site: Spot::At(tree.anchor),
        sun: Sun::Elevation(NOON),
        haze: Some(0.02),
        cave: false,
    })
}

/// Snowy conifers from 50 m: the node of the cold Biomes with the most conifers wearing snow
/// within 80 m, and the highest of them, seen from 50 m away and 6 m up.
pub(super) fn snowy_conifers(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let cold = ids(&[
        "Snowy plains",
        "Alpine highlands",
        "Rocky mountains",
        "Boreal valley",
        "Tundra valley",
    ]);
    let nodes = candidates(t, &cold, (200.0, 6_000.0), 96);
    let best = t.survey.best_in(1, nodes.len(), |n| {
        let d = t.survey.dirs[nodes[n]];
        let sites = plants_near(w, d, 80.0);
        let snowy: Vec<&PlantSite> = sites
            .iter()
            .filter(|s| s.kind == PlantKind::Conifer && s.snowy)
            .collect();
        let tallest = snowy
            .iter()
            .copied()
            .max_by(|a, b| a.height.total_cmp(&b.height))?;
        Some((snowy.len() as f64, (d, *tallest, snowy.len())))
    });
    let (_, _, (d, tree, count)) = best.ok_or("no conifer wears snow within 80 m of a node")?;
    let (ahead, _) = tangents(tree.up);
    let eye = on_ground(w, tree.anchor, ahead, -50.0, 6.0);
    Ok(Found {
        note: format!(
            "{count} snowy conifers within 80 m at {}; the tallest is {:.0} m high, 50 m away",
            degrees(d),
            tree.height / M
        ),
        camera: Spot::At(eye),
        target: Spot::At(add(tree.anchor, mul(tree.up, tree.height * 0.5))),
        site: Spot::At(tree.anchor),
        sun: Sun::Elevation(NOON),
        haze: Some(0.01),
        cave: false,
    })
}

/// A jungle's canopy from 500 m: the node of the jungles with the most trees within 150 m, from
/// 500 m up and 500 m back, looking at the middle of it.
pub(super) fn jungle_canopy(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let jungles = ids(&["Jungle", "Jungle mountains"]);
    let nodes = candidates(t, &jungles, (5.0, 900.0), 48);
    let best = t.survey.best_in(1, nodes.len(), |n| {
        let d = t.survey.dirs[nodes[n]];
        let count = plants_near(w, d, 150.0)
            .iter()
            .filter(|s| s.kind == PlantKind::Jungle)
            .count();
        (count > 0).then_some((count as f64, (d, count)))
    });
    let (_, _, (d, count)) = best.ok_or("no jungle has a tree within 150 m of a node")?;
    let back = w.walk(d, std::f64::consts::PI, 0.5);
    Ok(Found {
        note: format!(
            "{count} jungle trees within 150 m at {}, from 500 m up and 500 m back",
            degrees(d)
        ),
        camera: Spot::Eye(back, 500.0),
        target: Spot::Eye(d, 0.0),
        site: Spot::Eye(d, 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.01),
        cave: false,
    })
}

/// A forest's edge from 20 km: the node with forest on one side of it and open land on the other
/// within 4 km (the most of both), seen from 1.5 km up, 20 km out along the first of 16 bearings
/// that the ground does not rise over on the way.
pub(super) fn forest_edge(t: &Tour) -> Result<Found, String> {
    let (w, s) = (t.world, &t.survey);
    let forest = ids(&["Temperate forest", "Jungle", "Boreal valley", "Lush valley"]);
    let open = ids(&[
        "Meadow",
        "Savanna",
        "Cold steppe",
        "Snowy plains",
        "Tundra valley",
    ]);
    let nodes = candidates(t, &forest, (5.0, 1_200.0), usize::MAX);
    let best = s.best(nodes.len(), |n| {
        let k = nodes[n];
        let near = s.near(s.dirs[k], 4.0);
        let biome = |m: usize| w.map.sample(s.dirs[m]).biome;
        let trees = near.iter().filter(|&&m| forest.contains(&biome(m))).count();
        let clear = near
            .iter()
            .filter(|&&m| open.contains(&biome(m)) && s.height[m] > 0.0)
            .count();
        (trees > 0 && clear > 0).then_some((trees.min(clear) as f64, (s.dirs[k], trees, clear)))
    });
    let (_, _, (d, trees, clear)) =
        best.ok_or("no forest has open land within 4 km of it on the map")?;
    let up = 1_500.0;
    let bearing = World::headings(16)
        .find(|&b| {
            (1..=20).all(|km| {
                let p = w.walk(d, b, f64::from(km));
                w.height(p) + 100.0 < w.height(d) + up
            })
        })
        .ok_or("the ground rises over 1.5 km above the forest's edge on every bearing")?;
    let camera = w.walk(d, bearing, 20.0);
    Ok(Found {
        note: format!(
            "{trees} forest and {clear} open nodes within 4 km at {}; from 20 km, {up:.0} m up",
            degrees(d)
        ),
        camera: Spot::Map(camera, up),
        target: Spot::Map(d, 0.0),
        site: Spot::Eye(camera, 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.0075),
        cave: false,
    })
}
