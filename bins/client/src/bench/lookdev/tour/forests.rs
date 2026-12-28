//! The tour's four shots of the Plants (#205): a forest floor at eye height, snowy conifers from
//! 50 m, the canopy of a jungle from 500 m and the edge of a forest from 20 km. Each searches the
//! world map for the Biome that has the Plants, and then the Planet's own Plants (`plant_sites`)
//! for the one it frames, so the tour follows the generator whatever it grows: a pure function of
//! the seed and the map, on the survey's nodes in order (see the tour's text).

use brick_store::{VOXELS_PER_METRE, VoxelCoord};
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

/// The distance, in Voxels, from `p` to the segment from `a` to `b`.
fn from_segment(p: V3, a: V3, b: V3) -> f64 {
    let ab = add(b, mul(a, -1.0));
    let ap = add(p, mul(a, -1.0));
    let t = (dot(ap, ab) / dot(ab, ab)).clamp(0.0, 1.0);
    let off = add(ap, mul(ab, -t));
    dot(off, off).sqrt()
}

/// Where to stand to see `tree` from `metres` away, from `alt` metres up or higher: of the eight
/// ways round it, the one whose line of sight passes the other trees at the greatest distance past
/// the reach of their crowns (the first of equals), at the lowest of the heights `alt`, and 4, 9,
/// 16 and 24 metres more, where the camera is in the open: no Voxel of the Planet (a crown is made
/// of them) at it or 1.5 m from it. A forest of a dense canopy has no open place at eye height, and
/// a camera in a crown sees nothing (the snowy conifers' frame was black).
fn clear_view(w: &World, tree: &PlantSite, others: &[PlantSite], metres: f64, alt: f64) -> V3 {
    let (ahead, across) = tangents(tree.up);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let ways = [
        ahead,
        across,
        mul(ahead, -1.0),
        mul(across, -1.0),
        mul(add(ahead, across), half),
        mul(add(ahead, mul(across, -1.0)), half),
        mul(add(mul(ahead, -1.0), across), half),
        mul(add(mul(ahead, -1.0), mul(across, -1.0)), half),
    ];
    let open = |eye: V3| {
        let reach = 1.5 * M;
        let free = |p: V3| {
            w.planet
                .voxel(VoxelCoord(p.map(|c| c.floor() as i32)))
                .is_none()
        };
        free(eye)
            && (0..3).all(|a| {
                [-reach, reach].into_iter().all(|d| {
                    let mut p = eye;
                    p[a] += d;
                    free(p)
                })
            })
    };
    let clearance = |eye: V3| {
        others
            .iter()
            .filter(|o| o.anchor != tree.anchor && o.kind != PlantKind::Log)
            .map(|o| from_segment(o.anchor, eye, tree.anchor) - o.width)
            .fold(f64::INFINITY, f64::min)
    };
    let mut first = None;
    for up in [0.0, 4.0, 9.0, 16.0, 24.0] {
        let best = ways
            .iter()
            .map(|&way| on_ground(w, tree.anchor, way, metres, alt + up))
            .map(|eye| (clearance(eye), eye))
            .fold(None::<(f64, V3, bool)>, |best, (c, eye)| {
                let open = open(eye);
                match best {
                    Some((b, _, was)) if (was, b) >= (open, c) => best,
                    _ => Some((c, eye, open)),
                }
            })
            .expect("eight ways");
        first.get_or_insert(best.1);
        if best.2 {
            return best.1;
        }
    }
    first.expect("a way")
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
    let trees = [
        PlantKind::Oak,
        PlantKind::Maple,
        PlantKind::Birch,
        PlantKind::Beech,
        PlantKind::Pine,
        PlantKind::Spruce,
        PlantKind::Fir,
        PlantKind::Larch,
    ];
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
        cave: false,
    })
}

const CONIFERS: [PlantKind; 4] = [
    PlantKind::Pine,
    PlantKind::Spruce,
    PlantKind::Fir,
    PlantKind::Larch,
];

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
            .filter(|s| CONIFERS.contains(&s.kind) && s.snowy)
            .collect();
        let tallest = snowy
            .iter()
            .copied()
            .max_by(|a, b| a.height.total_cmp(&b.height))?;
        Some((snowy.len() as f64, (d, *tallest, snowy.len())))
    });
    let (_, _, (d, tree, count)) = best.ok_or("no conifer wears snow within 80 m of a node")?;
    let eye = clear_view(w, &tree, &plants_near(w, d, 80.0), 50.0, 6.0);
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
            .filter(|s| matches!(s.kind, PlantKind::JungleTree | PlantKind::SmallJungleTree))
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
        cave: false,
    })
}

/// A forest's edge from 20 km: the node with forest on one side of it and open land on the other
/// within 4 km (the most of both), seen from 3.5 km up, 20 km out along the first of 16 bearings
/// that the ground does not rise over on the way and that looks along the edge (forest on one
/// side of the picture, open land on the other) if one does.
pub(super) fn forest_edge(t: &Tour) -> Result<Found, String> {
    let (w, s) = (t.world, &t.survey);
    let forest = ids(&["Temperate forest", "Jungle", "Boreal valley"]);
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
    let up = 3_500.0;
    // Seen along the edge, so the forest fills one side of the picture and open land the other:
    // of the bearings that the ground does not rise over, the first with forest 2 and 3 km to one
    // side of the edge and open land 2 and 3 km to the other.
    let clear_way = |b: f64| {
        (1..=20).all(|km| {
            let p = w.walk(d, b, f64::from(km));
            w.height(p) + 100.0 < w.height(d) + up
        })
    };
    let side = |b: f64, set: &[BiomeId]| {
        [2.0, 3.0]
            .iter()
            .all(|&km| set.contains(&w.map.sample(w.walk(d, b, km)).biome))
    };
    let along = |b: f64| {
        let (l, r) = (
            b + std::f64::consts::FRAC_PI_2,
            b - std::f64::consts::FRAC_PI_2,
        );
        (side(l, &forest) && side(r, &open)) || (side(l, &open) && side(r, &forest))
    };
    let bearing = World::headings(16)
        .find(|&b| clear_way(b) && along(b))
        .or_else(|| World::headings(16).find(|&b| clear_way(b)))
        .ok_or("the ground rises over 3.5 km above the forest's edge on every bearing")?;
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
        cave: false,
    })
}

/// A mangrove coast from the water (#533): the node of the Mangrove coast with the most
/// mangroves within 40 m that has the sea 40 and 80 m out along one of 16 bearings.
pub(super) fn mangrove_coast(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let nodes = candidates(t, &ids(&["Mangrove coast"]), (-5.0, 5.0), 48);
    let best = t.survey.best_in(1, nodes.len(), |n| {
        let d = t.survey.dirs[nodes[n]];
        let out = World::headings(16).find(|&b| {
            [0.04, 0.08]
                .iter()
                .all(|&km| w.height(w.walk(d, b, km)) < 0.0)
        })?;
        let count = plants_near(w, d, 40.0)
            .iter()
            .filter(|s| s.kind == PlantKind::Mangrove)
            .count();
        (count > 0).then_some((count as f64, (d, out, count)))
    });
    let (_, _, (d, out, count)) = best.ok_or("no Mangrove coast has a mangrove by open sea")?;
    Ok(Found {
        note: format!(
            "{count} mangroves within 40 m at {}, from 60 m out to sea",
            degrees(d)
        ),
        camera: Spot::Sea(w.walk(d, out, 0.06), 2.0),
        target: Spot::Eye(d, 3.0),
        site: Spot::Eye(d, 0.0),
        sun: Sun::Elevation(NOON),
        cave: false,
    })
}
