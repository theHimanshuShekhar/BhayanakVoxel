//! How porous the crowns are (#403): the share of upward rays that reach the sky, from under a
//! single crown (that tree's shapes alone) and from the floor of the scan's Temperate forest
//! boxes (every tree). The rays walk in level-0 Voxels, so what they pass is what the near scene draws.
//!
//! A single crown is measured on the **plain** tree, with what its place does to it switched off
//! (#526): crowded by its Biome's cover, the same on all sides. The disk the rays rise from is
//! centred on the anchor, so **the crowns of trees that lean, are swept by the wind or crawl at the
//! tree line are not covered by this test.**

use super::habit::Shaping;
use super::place::{Site, crowd_of, cube_of};
use super::tests::{box_of, scan};
use super::*;
use crate::planet::tests::planet;

/// The trees of a kind measured one by one. Single crowns differ much (0% to 36% of sky among
/// the Spruces of one box), so a few of them say little about the kind (#562).
const MEASURED: usize = 48;

/// The kinds, each with the band of the share of the upward rays that reach the sky through one
/// crown of it.
const CROWNS: [(Kind, (f64, f64)); 10] = [
    // The broadleaves of #522: the beech closed, the birch the most open.
    (Kind::Oak, (0.05, 0.20)),
    (Kind::Maple, (0.07, 0.25)),
    (Kind::Birch, (0.09, 0.30)),
    (Kind::Beech, (0.01, 0.12)),
    (Kind::Pine, (0.15, 0.45)),
    // Every one of the 629 Spruces of the box: 17.4% of sky, 15.3% in the smaller half and 19.6%
    // in the larger one, as before the ground of #562. The upper limit leaves room for the sample.
    (Kind::Spruce, (0.05, 0.22)),
    (Kind::Fir, (0.05, 0.20)),
    (Kind::Larch, (0.20, 0.45)),
    (Kind::JungleTree, (0.15, 0.35)),
    (Kind::Acacia, (0.25, 0.45)),
];

/// The share of the upward rays under `tree`'s crown that pass all of its own shapes: rays from
/// a metre above the anchor, on a grid over a disk of 0.7 of its width (a tree's `width` is its
/// reach to the side: past that disk is the sky beside the crown).
fn crown_sky(tree: &Tree) -> (usize, usize) {
    let radius = tree.width * 0.7;
    let spacing = (radius / 14.0).max(3.0);
    let steps = (radius / spacing) as i32;
    let [ahead, aside, up] = tree.frame;
    let (mut sky, mut rays) = (0, 0);
    let mut live = Vec::new();
    for i in -steps..=steps {
        for j in -steps..=steps {
            let (x, y) = (f64::from(i) * spacing, f64::from(j) * spacing);
            if x * x + y * y > radius * radius {
                continue;
            }
            let base = plus(plus(tree.anchor, ahead, x), aside, y);
            let (bottom, top) = (plus(base, up, M), plus(base, up, tree.height + 2.0));
            let low = std::array::from_fn(|a| bottom[a].min(top[a]));
            let high = std::array::from_fn(|a| bottom[a].max(top[a]));
            tree.shapes_in(low, high, 1.0, &mut live);
            rays += 1;
            let mut z = M;
            let mut open = true;
            while open && z <= tree.height + 2.0 {
                let p = plus(base, up, z);
                open = tree.parts_of(live.iter().copied(), p, 1.0).is_none();
                z += 1.0;
            }
            sky += usize::from(open);
        }
    }
    (sky, rays)
}

/// The share of sky through single crowns of `kind`: of each of [`MEASURED`] trees of the scan box
/// `index`, spread over their sizes, smallest first, with its height in metres.
fn single_crowns(kind: Kind, index: usize) -> Vec<(f64, f64)> {
    let (low, high) = scan().boxes[index];
    let mut trees = plain_trees(kind, low, high);
    assert!(!trees.is_empty(), "no {kind:?} in box {index}");
    trees.sort_by(|a, b| a.bound.total_cmp(&b.bound));
    let picks: Vec<&Tree> = (0..MEASURED)
        .map(|i| &trees[(trees.len() * (i + 1) / (MEASURED + 1)).min(trees.len() - 1)])
        .collect();
    let counts = machine::par_map(&picks, 1, machine::threads(), |t| crown_sky(t));
    picks
        .iter()
        .zip(counts)
        .map(|(t, (sky, rays))| (t.height / M, sky as f64 / rays as f64))
        .collect()
}

/// The trees of `kind` anchored in the box, each grown as its site has it but for its place, which
/// does no more than crowd it by its Biome's cover.
pub(super) fn plain_trees(kind: Kind, low: [f64; 3], high: [f64; 3]) -> Vec<Tree> {
    unharmed_trees(kind, low, high, |planet, site, _| {
        let cover = crowd_of(biomes::table().get(site.spot.biome));
        let shaping = kind.form().map(|_| Shaping::even(cover));
        planet.grow_shaped(site, shaping)
    })
}

/// The Plants of `kind` anchored in the box, each as `grow` has its site, and every one of them
/// alive and whole ([`dead::unharmed`]).
pub(super) fn unharmed_trees(
    kind: Kind,
    low: [f64; 3],
    high: [f64; 3],
    grow: impl Fn(&Planet, Site, &mut detail::Cache) -> Tree,
) -> Vec<Tree> {
    let planet = planet();
    let (mut sites, mut growing) = (detail::Cache::default(), detail::Cache::default());
    let (first, last) = (
        low.map(|c| cube_of(c, SITE_CELL)),
        high.map(|c| cube_of(c, SITE_CELL)),
    );
    let mut trees = Vec::new();
    for z in first[2]..=last[2] {
        for y in first[1]..=last[1] {
            for x in first[0]..=last[0] {
                for site in planet.plant_sites_in(Layer::Trees, [x, y, z], &mut sites) {
                    let inside = (0..3).all(|a| (low[a]..=high[a]).contains(&site.spot.anchor[a]));
                    if site.kind == kind && inside {
                        trees.push(dead::unharmed(|| grow(planet, site, &mut growing)));
                    }
                }
            }
        }
    }
    trees
}

/// The box of the scan's Savanna ones with the most of `kind`. An acacia is measured in its own
/// country, not in the thicket along a river of another Biome, which can hold the most of them.
fn savanna_box_of(kind: Kind) -> usize {
    let savanna = biomes::table().find("Savanna").expect("the Savanna");
    (0..scan().boxes.len())
        .filter(|&i| {
            let (low, high) = scan().boxes[i];
            let middle = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
            planet().biome_at(middle, 1.0) == savanna
        })
        .max_by_key(|&i| {
            let (low, high) = scan().boxes[i];
            plain_trees(kind, low, high).len()
        })
        .expect("a Savanna box")
}

/// The mean share of sky over `trees`.
fn mean_sky(trees: &[(f64, f64)]) -> f64 {
    trees.iter().map(|t| t.1).sum::<f64>() / trees.len() as f64
}

/// The share of upward rays that reach the sky from a metre above the ground, past every tree:
/// over 24 m squares round nine places, 40 m apart, in each of the scan's three Temperate forest
/// boxes. The forest is measured and not one square, whose trees go with where the climate map
/// puts them (from 1% to near 40% of sky over these places). A square with no tree over any of
/// its rays is not a forest floor and is left out.
fn forest_floor() -> f64 {
    let planet = planet();
    let squares: Vec<_> = scan().boxes[..3]
        .iter()
        .flat_map(|&(low, high)| {
            let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
            let (ahead, aside) = tangents(unit(centre).expect("a direction"));
            [-40.0, 0.0, 40.0].into_iter().flat_map(move |x| {
                [-40.0, 0.0, 40.0].map(|y| plus(plus(centre, ahead, x * M), aside, y * M))
            })
        })
        .map(|place| {
            let up = unit(place).expect("a direction");
            let ground = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
            (ground, tangents(up))
        })
        .collect();
    let side = 24;
    let columns: Vec<(usize, i32, i32)> = (0..squares.len())
        .flat_map(|s| (0..side).flat_map(move |i| (0..side).map(move |j| (s, i, j))))
        .collect();
    let open = machine::par_map(&columns, 16, machine::threads(), |&(s, i, j)| {
        let (ground, (ahead, aside)) = squares[s];
        let at = |k: i32| (f64::from(k) + 0.5 - f64::from(side) * 0.5) * M;
        let base = plus(plus(ground, ahead, at(i)), aside, at(j));
        let dir = unit(base).expect("a direction");
        let floor = planet.sea_radius() + planet.ground_height(dir);
        (0..(UP_REACH + 4.0 * M) as i32).all(|z| {
            let p = dir.map(|c| c * (floor + M + f64::from(z)));
            planet.plant_in(Layer::Trees, p, 1.0).is_none()
        })
    });
    let (mut sky, mut rays) = (0, 0);
    for square in open.chunks((side * side) as usize) {
        let past = square.iter().filter(|&&o| o).count();
        if past < square.len() {
            sky += past;
            rays += square.len();
        }
    }
    sky as f64 / rays as f64
}

#[test]
#[ignore = "prints the share of sky through crowns and from the forest floor (#403)"]
fn print_the_porosity() {
    for (kind, _) in CROWNS {
        let trees = single_crowns(kind, box_of(kind));
        let each: Vec<String> = trees
            .iter()
            .map(|(h, s)| format!("{h:.0} m {:.0}%", 100.0 * s))
            .collect();
        println!(
            "porosity {kind:?}: {:.1}% of upward rays reach the sky through one crown ({})",
            100.0 * mean_sky(&trees),
            each.join(", ")
        );
    }
    println!(
        "porosity forest floor: {:.1}% of upward rays reach the sky",
        100.0 * forest_floor()
    );
}

#[test]
fn sky_shows_through_a_crown_and_reaches_the_forest_floor() {
    // Over the crowns of a kind, and over its smaller and its larger half alone, so that the
    // look holds across the sizes and not only on the whole.
    let mut of = Vec::new();
    for (kind, (low, high)) in CROWNS {
        let index = match kind {
            Kind::Acacia => savanna_box_of(kind),
            _ => box_of(kind),
        };
        let trees = single_crowns(kind, index);
        of.push((kind, mean_sky(&trees)));
        let half = trees.len() / 2;
        for (which, part) in [
            ("all", &trees[..]),
            ("smaller", &trees[..half]),
            ("larger", &trees[half..]),
        ] {
            let sky = mean_sky(part);
            assert!(
                (low..=high).contains(&sky),
                "{sky:.3} of the rays under the {which} {kind:?} crowns reach the sky"
            );
        }
    }
    // Of the four broadleaves the beech's crown is the densest and the birch's the airiest.
    let of = |kind| of.iter().find(|c| c.0 == kind).expect("measured").1;
    for other in [Kind::Oak, Kind::Maple] {
        assert!(of(Kind::Beech) < of(other), "the beech against {other:?}");
        assert!(of(Kind::Birch) > of(other), "the birch against {other:?}");
    }
    let floor = forest_floor();
    assert!(
        (0.07..=0.25).contains(&floor),
        "{floor:.3} of the rays from the forest floor reach the sky"
    );
}
