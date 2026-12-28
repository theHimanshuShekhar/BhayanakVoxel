//! The middle storey of a forest (#435, `docs/research/voxel-trees-2026-12-16.md` §7 D4): young
//! trees of 2 to 5 m, and bushes round the trunks. It is a layer of Plants of its
//! own ([`Layer::Middle`]), since the trees' cubes of sites have no room for more and the ground
//! cover stops under its height.
//!
//! A candidate is what its neighbouring trees make of it, read as the sites of the trees' layer
//! are for [`habit`](super::habit), so it is the same at every level and in any order (ADR 0003):
//!
//! - none where no crowned tree is within [`habit::NEAR`](super::habit::NEAR) metres (open land
//!   has no middle storey, the strip just outside a forest's edge does);
//! - a **young tree** of the kind of the nearest trunk, with the row's `young` share in a gap or
//!   at an edge (no crown over it), less under one crown and less again under more;
//! - a **bush** with the row's `bushes` share by a trunk, and [`BUSH_AWAY`] of it elsewhere.
//!
//! The young trees are Plants that every machine has; the bushes are walked through like the
//! ground cover's, and a low-end machine thins them as it thins the cover.

use super::build::length;
use super::place::{Site, Stand};
use super::*;
use crate::biomes;
use crate::detail;

/// The share of the row's `young` where one crown covers the place, and where two or more do.
const ONE_CROWN: f64 = 0.45;
const CLOSED: f64 = 0.12;
/// A crown covers the ground within this share of the radius its site says: what matches the
/// grown crowns' leaves best (the site's radius is their row's, and branches go past it).
const CORE: f64 = 1.1;
/// A young tree stands this far from a trunk or further, in metres.
const YOUNG_CLEAR: f64 = 1.5;
/// A bush is this far from a trunk or further, and by it within [`BUSH_BY`], in metres.
const BUSH_CLEAR: f64 = 0.7;
pub(super) const BUSH_BY: f64 = 2.5;
/// The share of the row's `bushes` that a place away from every trunk has.
const BUSH_AWAY: f64 = 0.08;

/// What stands over and beside a place.
pub(super) struct Over {
    /// How far off the nearest trunk is, in metres, and its kind.
    pub(super) nearest: Option<(f64, Kind)>,
    /// How many crowns cover the place.
    pub(super) crowns: usize,
}

impl Planet {
    /// The trees over and beside `anchor`, of up `up`.
    pub(super) fn over(&self, anchor: [f64; 3], up: [f64; 3], cache: &mut detail::Cache) -> Over {
        let mut over = Over {
            nearest: None,
            crowns: 0,
        };
        self.for_neighbours(anchor, up, cache, |n, d| {
            // Along the ground: without the height between the two.
            let flat = minus(d, up.map(|u| u * dot(d, up)));
            let away = length(flat) / M;
            // A dead tree leaves a gap over its place, and its trunk is kept clear of.
            if !n.dead && away < n.crown * CORE {
                over.crowns += 1;
            }
            if over.nearest.is_none_or(|(least, _)| away < least) {
                over.nearest = Some((away, n.kind));
            }
        });
        over
    }

    /// What the candidate `site` of the middle storey is among its neighbours, if anything.
    pub(super) fn middle_site(&self, mut site: Site, cache: &mut detail::Cache) -> Option<Site> {
        let row = biomes::table().get(site.spot.biome);
        // The candidate's pick and rank, as `plant_candidate` drew them.
        let mut draws = site.dice_from_start();
        let pick = draws.next();
        for _ in 0..4 {
            draws.next();
        }
        let rank = draws.next();
        let over = self.over(site.spot.anchor, site.spot.up, cache);
        let (away, kind) = over.nearest?;
        let young = if away < YOUNG_CLEAR {
            0.0
        } else {
            row.young
                * match over.crowns {
                    0 => 1.0,
                    1 => ONE_CROWN,
                    _ => CLOSED,
                }
        };
        let bushes = if away < BUSH_CLEAR {
            0.0
        } else if away <= BUSH_BY {
            row.bushes
        } else {
            row.bushes * BUSH_AWAY
        };
        if pick < young {
            site.kind = kind;
            site.stand = Stand::Under;
            // The snow lies on the crown over it: the two are in different layers, whose own
            // cover test (`covered_by_other`) does not see each other.
            site.spot.snowy &= over.crowns == 0;
        } else if pick < young + bushes && rank < self.cover_density && !site.spot.snowy {
            // A row whose cover has no bush has its low shrub.
            if !row.cover.iter().any(|a| a.kind == "bush") {
                site.kind = Kind::Shrub;
            }
        } else {
            return None;
        }
        let stands = self.stands(site.kind, site.stand, row.shore, site.spot.anchor);
        (site.spot.slope <= site.kind.max_slope() && stands).then_some(site)
    }
}

#[cfg(test)]
mod tests {
    use super::super::connected::SPECIES;
    use super::super::habit::{self, Shaping};
    use super::super::tests::{box_at, texels_of};
    use super::super::*;
    use super::*;
    use crate::planet::Samples;
    use crate::planet::tests::planet;
    use cube_of;

    /// The length of a flat step.
    fn flat(x: f64, y: f64) -> f64 {
        (x * x + y * y).sqrt()
    }

    /// The middle storey's budget of shapes for a young tree.
    const YOUNG_SHAPES: usize = 400;

    fn forests() -> Vec<&'static str> {
        let table = biomes::table();
        table
            .ids()
            .map(|id| table.get(id))
            .filter(|row| canopy_of(row).is_some())
            .map(|row| row.name.as_str())
            .collect()
    }

    #[test]
    fn the_forest_rows_and_no_others_have_a_middle_storey() {
        let table = biomes::table();
        for id in table.ids() {
            let row = table.get(id);
            let forest = canopy_of(row).is_some();
            assert_eq!(row.young > 0.0, forest, "{}: young", row.name);
            assert_eq!(row.bushes > 0.0, forest, "{}: bushes", row.name);
        }
    }

    /// A disk of ground, `radius` metres round a place, with its trees and middle storey.
    struct Disk {
        centre: [f64; 3],
        frame: [[f64; 3]; 2],
        radius: f64,
        trees: Vec<PlantSite>,
        young: Vec<PlantSite>,
        bushes: Vec<PlantSite>,
    }

    impl Disk {
        fn new(planet: &Planet, up: [f64; 3], radius: f64) -> Disk {
            let (low, high) = box_at(up, (radius + 25.0) * M);
            let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
            let mut disk = Disk {
                centre,
                frame: along(up),
                radius,
                trees: planet.plant_sites(low, high),
                young: Vec::new(),
                bushes: Vec::new(),
            };
            for site in planet.layer_sites(Layer::Middle, low, high) {
                let at = disk.flat(site.anchor);
                if flat(at[0], at[1]) >= radius {
                    continue;
                }
                match site.kind.form() {
                    Some(_) => disk.young.push(site),
                    None => disk.bushes.push(site),
                }
            }
            disk
        }

        /// Where `p` is on the disk, in metres.
        fn flat(&self, p: [f64; 3]) -> [f64; 2] {
            let d = minus(p, self.centre);
            self.frame.map(|axis| dot(d, axis) / M)
        }

        fn hectares(&self) -> f64 {
            std::f64::consts::PI * self.radius * self.radius / 1e4
        }

        fn standing_trees(&self) -> usize {
            (self.trees.iter())
                .filter(|t| {
                    let at = self.flat(t.anchor);
                    t.kind.form().is_some() && flat(at[0], at[1]) < self.radius
                })
                .count()
        }

        /// The hectares of the disk that a bush of a shore row may stand on: its dry ground
        /// outside the open channels.
        fn dry_hectares(&self, planet: &Planet) -> f64 {
            let cells = -self.radius as i32..self.radius as i32;
            let dry = (cells.clone())
                .flat_map(|x| {
                    cells
                        .clone()
                        .map(move |z| [x, z].map(|v| f64::from(v) + 0.5))
                })
                .filter(|at| flat(at[0], at[1]) < self.radius)
                .filter(|at| {
                    let p = std::array::from_fn(|a| {
                        let off = at[0] * self.frame[0][a] + at[1] * self.frame[1][a];
                        self.centre[a] + off * M
                    });
                    let height = planet.ground_height(p);
                    let out = (planet.sea_radius() + height) / length(p);
                    height >= 0.3 * M && !planet.in_lane(p.map(|c| c * out))
                })
                .count();
            dry as f64 / 1e4
        }

        /// How far the nearest trunk is from `at`, in metres.
        fn trunk_from(&self, at: [f64; 2]) -> f64 {
            (self.trees.iter())
                .filter(|t| t.kind.form().is_some())
                .map(|t| {
                    let trunk = self.flat(t.anchor);
                    flat(at[0] - trunk[0], at[1] - trunk[1])
                })
                .fold(f64::INFINITY, f64::min)
        }

        /// The square metres of the disk that the grown trees' leaves are over, from their shapes
        /// and not from what placed the middle storey.
        fn crowns(&self, planet: &Planet) -> std::collections::BTreeSet<[i32; 2]> {
            let half = (self.radius + 25.0) * M;
            let low = self.centre.map(|c| c - half);
            let high = self.centre.map(|c| c + half);
            let mut covered = std::collections::BTreeSet::new();
            for cube in planet.plants_in_box(Layer::Trees, low, high) {
                for tree in cube.iter().filter(|t| t.kind.form().is_some()) {
                    let base = distance(tree.anchor);
                    for prim in tree.prims.iter().filter(|p| p.leaf && p.shows(0)) {
                        let (local, r) = prim.sphere();
                        let c = tree.world_of_local(local);
                        if distance(c) - base < 2.0 * M {
                            continue;
                        }
                        let at = self.flat(c);
                        let r = r / M;
                        let cells = |a: f64| (a - r - 0.5).floor() as i32..=(a + r + 0.5) as i32;
                        for x in cells(at[0]) {
                            for z in cells(at[1]) {
                                let d = (f64::from(x) + 0.5 - at[0], f64::from(z) + 0.5 - at[1]);
                                if flat(d.0, d.1) <= r {
                                    covered.insert([x, z]);
                                }
                            }
                        }
                    }
                }
            }
            covered
        }
    }

    /// Two ways along the ground where up is `up`.
    fn along(up: [f64; 3]) -> [[f64; 3]; 2] {
        let away = if up[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let a = unit(cross(up, away)).unwrap();
        [a, cross(up, a)]
    }

    fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }

    #[test]
    fn a_forest_has_young_trees_in_its_gaps_and_bushes_by_its_trunks() {
        let planet = planet();
        let low_end = planet
            .clone()
            .with_cover_density(Planet::cover_density_for(&machine::Profile::LOW_END));
        // Young trees and metres of ground: in the open, and under a crown.
        let (mut young, mut ground) = ([0usize; 2], [0usize; 2]);
        // Bushes and metres of ground: by a trunk, and away from every one.
        let (mut bushes, mut beside) = ([0usize; 2], [0usize; 2]);
        for name in forests() {
            // A shore is mostly water: its bushes are counted by the hectare of dry ground.
            let table = biomes::table();
            let shore = table.get(table.find(name).expect("the row")).shore;
            let (mut ha, mut land, mut counts) = (0.0, 0.0, [0usize; 4]);
            for up in texels_of(name, 3) {
                let disk = Disk::new(planet, up, 30.0);
                let thin = Disk::new(&low_end, up, 30.0);
                ha += disk.hectares();
                land += if shore {
                    disk.dry_hectares(planet)
                } else {
                    disk.hectares()
                };
                counts[0] += disk.standing_trees();
                counts[1] += disk.young.len();
                counts[2] += disk.bushes.len();
                counts[3] += thin.bushes.len();
                // The young trees are every machine's; the bushes of a thin one are a subset.
                let places = |sites: &[PlantSite]| -> Vec<[u64; 3]> {
                    sites.iter().map(|s| s.anchor.map(f64::to_bits)).collect()
                };
                assert_eq!(places(&thin.young), places(&disk.young), "{name}");
                let full = places(&disk.bushes);
                assert!(
                    places(&thin.bushes).iter().all(|b| full.contains(b)),
                    "{name}"
                );
                let crowns = disk.crowns(planet);
                let under = |at: [f64; 2]| crowns.contains(&at.map(|a| a.floor() as i32));
                for x in -30..30 {
                    for z in -30..30 {
                        let at = [f64::from(x) + 0.5, f64::from(z) + 0.5];
                        if flat(at[0], at[1]) >= disk.radius {
                            continue;
                        }
                        // Open land, far from every trunk, is no gap of a forest.
                        if disk.trunk_from(at) < habit::NEAR {
                            ground[usize::from(under(at))] += 1;
                        }
                        beside[usize::from(disk.trunk_from(at) > BUSH_BY)] += 1;
                    }
                }
                for site in &disk.young {
                    let at = disk.flat(site.anchor);
                    if disk.trunk_from(at) < habit::NEAR {
                        young[usize::from(under(at))] += 1;
                    }
                }
                for site in &disk.bushes {
                    let nearest = disk.trunk_from(disk.flat(site.anchor));
                    bushes[usize::from(nearest > BUSH_BY)] += 1;
                }
            }
            let per = |n: usize| (n as f64 / ha).round();
            let per_land = |n: usize| (n as f64 / land).round();
            eprintln!(
                "{name}: a hectare has {} trees, {} young, {} bushes ({} on the low-end machine)",
                per(counts[0]),
                per(counts[1]),
                per_land(counts[2]),
                per_land(counts[3]),
            );
            assert!(per(counts[1]) >= 10.0, "{name}: young trees {counts:?}");
            assert!(
                per_land(counts[2]) >= 20.0,
                "{name}: bushes {counts:?} on {land} ha"
            );
            assert!(
                per_land(counts[3]) >= 5.0,
                "{name}: low-end bushes {counts:?}"
            );
        }
        let density = |n: [usize; 2], m: [usize; 2]| [0, 1].map(|i| n[i] as f64 / m[i] as f64);
        let [open, under] = density(young, ground);
        let [by, away] = density(bushes, beside);
        eprintln!(
            "young a m²: {open:.4} open, {under:.4} under crowns ({ground:?} m²); \
             bushes a m²: {by:.4} by a trunk, {away:.4} away ({beside:?} m²)"
        );
        assert!(open >= 1.5 * under, "young {open} open, {under} covered");
        assert!(by >= 4.0 * away, "bushes {by} by a trunk, {away} away");
    }

    #[test]
    fn the_middle_storey_keeps_to_its_reach_and_fills_only_air() {
        let planet = planet();
        let (mut made, mut voxels, mut tallest, mut widest) = (0, 0, 0.0f64, 0.0f64);
        let mut largest = 0;
        for name in forests() {
            let up = texels_of(name, 1)[0];
            let (low, high) = box_at(up, 30.0 * M);
            let sites = planet.layer_sites(Layer::Middle, low, high);
            for site in &sites {
                made += 1;
                let cube = site.anchor.map(|c| cube_of(c, SITE_CELL));
                let bytes = cube_bytes(&planet.make_plants(Layer::Middle, cube));
                assert!(bytes as u64 <= MIDDLE_CUBE_BYTES, "{name}: {bytes} bytes");
                largest = largest.max(bytes);
                tallest = tallest.max(site.height / M);
                widest = widest.max(site.width / M);
                assert!(site.height <= MIDDLE_UP_REACH, "{name}: {:?}", site.kind);
                assert!(site.width <= MIDDLE_SIDE_REACH, "{name}: {:?}", site.kind);
            }
            for site in sites.iter().step_by(sites.len() / 4 + 1) {
                for level in [0, 2, MIDDLE_MAX_LEVEL] {
                    let p = plus(site.anchor, site.up, M);
                    let coord = brick_store::VoxelCoord(p.map(|c| c.round() as i32)).brick();
                    let coord = (0..level).fold(coord, |c, _| c.parent());
                    let terrain = planet.terrain(level, coord);
                    let mut brick = terrain.clone();
                    planet.plant_layer(Layer::Middle, level, coord, &mut brick);
                    for i in 0..512 {
                        let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
                        match terrain.get(local) {
                            Some(m) => assert_eq!(brick.get(local), Some(m)),
                            None => voxels += usize::from(brick.get(local).is_some()),
                        }
                    }
                }
            }
        }
        eprintln!(
            "{made} Plants, tallest {tallest:.2} m, widest {widest:.2} m, {voxels} Voxels, \
             {largest} bytes the largest cube"
        );
        assert!(made > 200 && voxels > 500, "{made} Plants, {voxels} Voxels");
    }

    #[test]
    fn a_young_tree_has_leaves_at_every_level_of_the_storey_and_keeps_its_shape_budget() {
        for kind in SPECIES {
            let mut most = 0;
            for i in 0..100u64 {
                let mut dice = Dice {
                    seed: 0x9137_55aa_1234_0001 ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15),
                    cube: [i as i32, 7, 0],
                    drawn: 5,
                };
                let tree = Tree::new(
                    [0.0, 2.0e6, 0.0],
                    [0.0, 1.0, 0.0],
                    kind,
                    false,
                    None,
                    &mut dice,
                    Extra::Placed(Shaping::even(1.0), Stand::Under, None),
                );
                most = most.max(tree.prims.len());
                let site = tree.site();
                assert!(
                    site.height <= MIDDLE_UP_REACH,
                    "{kind:?} {i}: {}",
                    site.height / M
                );
                assert!(
                    site.width <= MIDDLE_SIDE_REACH,
                    "{kind:?} {i}: {}",
                    site.width / M
                );
                for level in 0..=MIDDLE_MAX_LEVEL {
                    assert!(
                        tree.prims.iter().any(|p| p.leaf
                            && (usize::from(p.lo & !CENTER_CLAIM)..=usize::from(p.hi))
                                .contains(&level)),
                        "{kind:?} {i} has no leaves at level {level}"
                    );
                }
            }
            eprintln!("young {kind:?}: {most} shapes most");
            assert!(most <= YOUNG_SHAPES, "{kind:?}: {most} shapes");
        }
    }

    #[test]
    fn a_player_crosses_100_m_of_each_forest_without_digging() {
        for name in forests() {
            // The most wooded of a few places of the Biome.
            let up = (texels_of(name, 6).into_iter())
                .max_by_key(|&up| {
                    let (low, high) = box_at(up, 30.0 * M);
                    planet().plant_sites(low, high).len()
                })
                .unwrap();
            eprintln!("{name}:");
            assert!(crosses(planet(), up), "{name}: no way through");
        }
    }

    /// Whether a way 100 m long, within a strip 20 m wide round `up`, goes by every solid Voxel
    /// of a Plant between a step's height and a player's.
    fn crosses(planet: &Planet, up: [f64; 3]) -> bool {
        const CELL: f64 = 0.1;
        const LONG: usize = 1000;
        const WIDE: usize = 200;
        /// The player's radius, in cells.
        const BODY: i32 = 3;
        let (low, high) = box_at(up, 0.0);
        let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
        let [a, b] = along(up);
        // The ground's height over the centre's, a metre apart, and between by its neighbours.
        let flat = |u: f64, v: f64| {
            let q = [0, 1, 2].map(|k| centre[k] + (a[k] * u + b[k] * v) * M);
            unit(q).unwrap()
        };
        let heights: Vec<f64> = (0..=20)
            .flat_map(|j| (0..=100).map(move |i| (i, j)))
            .map(|(i, j)| {
                let d = flat(f64::from(i) - 50.0, f64::from(j) - 10.0);
                planet.sea_radius() + planet.ground_height(d)
            })
            .collect();
        let ground = |i: usize, j: usize| {
            let (x, y) = (i as f64 * CELL, j as f64 * CELL);
            let (x0, y0) = ((x as usize).min(99), (y as usize).min(19));
            let (fx, fy) = (x - x0 as f64, y - y0 as f64);
            let at = |i: usize, j: usize| heights[i + 101 * j];
            let near = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
            let far = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
            near * (1.0 - fy) + far * fy
        };
        let (low, high) = box_at(up, 75.0 * M);
        let mut blocked = vec![false; LONG * WIDE];
        let (mut solid, mut seen_trees, mut tested) = (0, 0, 0);
        for layer in [Layer::Trees, Layer::Middle, Layer::Undergrowth] {
            let reach = layer.reach().side + 2.0;
            for cube in planet.plants_in_box(layer, low, high) {
                for tree in cube.iter() {
                    let d = minus(tree.anchor, centre);
                    let (u, v) = (dot(d, a) / M, dot(d, b) / M);
                    if u.abs() > 50.0 + reach / M || v.abs() > 10.0 + reach / M {
                        continue;
                    }
                    seen_trees += 1;
                    let base = dot(tree.anchor, unit(tree.anchor).unwrap());
                    for prim in &tree.prims {
                        let (local, r) = prim.sphere();
                        let c = tree.world_of_local(local);
                        let within = r + prim.margin(1.0);
                        let d = minus(c, centre);
                        let (u, v) = (dot(d, a) / M, dot(d, b) / M);
                        // Above the head everywhere the ground near it is.
                        let over = (distance(c) - base) / M;
                        if over - within / M > 4.0 || over + within / M < -2.0 {
                            continue;
                        }
                        let cells = |at: f64, half: f64, n: usize| {
                            let first = ((at - within / M + half) / CELL).floor().max(0.0);
                            let last = ((at + within / M + half) / CELL).ceil();
                            first as usize..(last.max(0.0) as usize).min(n)
                        };
                        tested += 1;
                        for j in cells(v, 10.0, WIDE) {
                            for i in cells(u, 50.0, LONG) {
                                if blocked[i + LONG * j] {
                                    continue;
                                }
                                let dir = flat(i as f64 * CELL - 50.0, j as f64 * CELL - 10.0);
                                let floor = ground(i, j);
                                // Over a step (0.5 m) and under the head (1.8 m).
                                let hit =
                                    (0..13).any(|k| {
                                        let h = floor + (0.55 + 0.1 * f64::from(k)) * M;
                                        let p = dir.map(|d| d * h);
                                        tree.prim_has(prim, p, 1.0)
                                            && !materials::MaterialTable::walk_through(
                                                tree.painted(prim, tree.local_of(p), p, 1.0),
                                            )
                                    });
                                blocked[i + LONG * j] = hit;
                                solid += usize::from(hit);
                            }
                        }
                    }
                }
            }
        }
        eprintln!("{seen_trees} trees, {tested} shapes over the strip, {solid} solid cells");
        assert!(solid > 100, "{solid} cells of the strip are solid");
        // The cells that the middle of a body of the player's size can be in.
        let free = |i: i32, j: i32| {
            (-BODY..=BODY).all(|x| {
                (-BODY..=BODY).all(|y| {
                    let (i, j) = (i + x, j + y);
                    x * x + y * y > BODY * BODY
                        || i < 0
                        || i >= LONG as i32
                        || (j >= 0 && j < WIDE as i32 && !blocked[i as usize + LONG * j as usize])
                })
            })
        };
        let mut seen = vec![false; LONG * WIDE];
        let mut next: Vec<(i32, i32)> = (0..WIDE as i32)
            .filter(|&j| free(0, j))
            .map(|j| (0, j))
            .collect();
        while let Some((i, j)) = next.pop() {
            if i == LONG as i32 - 1 {
                return true;
            }
            for (x, y) in [(1, 0), (0, 1), (0, -1), (-1, 0)] {
                let (i, j) = (i + x, j + y);
                if (0..LONG as i32).contains(&i)
                    && (0..WIDE as i32).contains(&j)
                    && !std::mem::replace(&mut seen[i as usize + LONG * j as usize], true)
                    && free(i, j)
                {
                    next.push((i, j));
                }
            }
        }
        false
    }

    #[test]
    fn the_middle_storey_is_the_same_at_1_4_and_all_threads_and_at_a_point() {
        let planet = planet();
        let up = texels_of("Temperate forest", 1)[0];
        let (low, high) = box_at(up, 20.0 * M);
        let sites = planet.layer_sites(Layer::Middle, low, high);
        let young = (sites.iter())
            .find(|s| s.kind.form().is_some())
            .expect("a young tree");
        let at = plus(young.anchor, young.up, M);
        let coords: Vec<(usize, BrickCoord)> = (0..=MIDDLE_MAX_LEVEL)
            .flat_map(|level| {
                let c = brick_store::VoxelCoord(at.map(|c| c.round() as i32)).brick();
                let c = (0..level).fold(c, |c, _| c.parent());
                [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1), (-1, -1, 0)]
                    .map(|(x, y, z)| (level, BrickCoord([c.0[0] + x, c.0[1] + y, c.0[2] + z])))
            })
            .collect();
        let hashes = |threads: usize| {
            machine::par_pieces(coords.len(), threads, |i| {
                let (level, coord) = coords[i];
                let mut brick = planet.terrain(level, coord);
                // Made again on each thread, not read from the site caches of another run.
                let made =
                    planet.make_plants(Layer::Middle, young.anchor.map(|c| cube_of(c, SITE_CELL)));
                planet.plant_layer(Layer::Middle, level, coord, &mut brick);
                (brick.content_hash(), made.len())
            })
        };
        let alone = hashes(1);
        for threads in [4, machine::threads(), 3 * machine::threads()] {
            assert_eq!(hashes(threads), alone, "{threads} threads");
        }
        // The brick's Voxels of the storey are the point's.
        let (mut seen, coord) = (0, coords[0].1);
        let brick = planet.generate(0, coord);
        for i in 0..512 {
            let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
            let p = Samples::new(0, coord).at(local);
            if let Some(m) = planet.plant_in(Layer::Middle, p, 1.0)
                && planet.plant_in(Layer::Trees, p, 1.0).is_none()
                && planet.terrain(0, coord).get(local).is_none()
            {
                seen += 1;
                assert_eq!(brick.get(local), Some(m), "{local:?}");
            }
        }
        assert!(seen > 0, "no Voxel of the storey in the brick");
    }
}
