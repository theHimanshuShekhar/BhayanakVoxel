//! Ground cover and undergrowth (#273, M1b-1): the second layer of the Plants (`trees`).
//!
//! **What it is.** Open ground stays the grassy Materials; the cover is **clumps** grown from the
//! seed on top of it, each a `Tree` of small parts of its own (so it is placed, cached, bounded,
//! sampled at every level and made into a brick's Voxels by the very code the trees are), from each
//! Biome's `cover` list in `biomes.toml`:
//!
//! * **grass** and **dry grass**: 7 to 14 tufts, each a cone of blades 16 to 40 cm tall (dry grass
//!   is half as tall again) in a clump 0.5 to 1.6 m across on each side;
//! * **flowers**: 3 to 7 stems 22 to 55 cm tall with a head of one colour (pink, yellow, white or
//!   blue, by a draw of the clump) and a few leaves at the foot, in drifts of a noise;
//! * **ferns**: 4 to 8 fronds that arch out 50 cm to a metre;
//! * **bushes** and **shrubs**: 3 to 5 solid twigs that fork from the foot to leaf clumps (a bush
//!   0.9 to 1.5 m high, a shrub 0.5 to 0.85), walk-through leaves on solid twigs;
//! * **mushrooms**: 2 to 6 stems 7 to 20 cm tall under caps, red or brown, in patches of a noise.
//!
//! The Materials are walk-through but the twigs of a bush (`materials.toml`: grass tufts, ferns,
//! flowers, mushrooms and leaves), so the ground cover never stops a character, and a bush stops it
//! only where a twig is, as a tree's branches do.
//!
//! **Where.** A lattice of the trees' cubes (6.4 m) with [`COVER_SLOTS`] (8) candidates in each, so
//! that a clump's 0.5 to 2 m is a bit more than the ground a candidate has, with its own cache of
//! sites. A candidate is kept where the ground is the row's own surface (not snow, a river's bank or
//! the bare rock of a steep face) and the slope is under the kind's. A tree wins the Voxels it has
//! (`plant_layer` is made after the trees, in the air that is left): a clump under a crown stays.
//! The clump follows the ground: where the map says the slope is over [`FLAT`] two probes a metre
//! and a half away give the way the ground rises, and the tufts stand on that plane, with their
//! bases 12 cm under it, so that a bump or a hollow of a few centimetres does not float one.
//!
//! **Levels (the scene's memory, #273).** Every kind has its shapes in levels 0 to
//! [`COVER_MAX_LEVEL`] (2, 20 cm Voxels): above it a tuft is under a Voxel and a brick over the
//! ground would be a brick of air kept for a hand's height of grass. Bushes and shrubs go on to
//! [`BUSH_MAX_LEVEL`] (4, 80 cm Voxels), half of them at that level, so that the ground's cover
//! does not end in a line across the land (#790). A part is there while it is at least 1/8 of a
//! Voxel wide (and then half a Voxel in radius for the solid shapes; leaf ellipsoids keep their
//! true size), so every clump's parts stay at the levels that show them.
//! So the cover adds bricks only to the shell of air that is a few metres over the ground:
//! `docs/perf/resource-audit.md`, "Ground cover".
//!
//! **A thin machine** keeps a share of the clumps that a character walks through (all but bushes and
//! shrubs, whose twigs are solid; [`crate::planet::levers`], lever 3, from 0.35): a candidate has a rank that is drawn at the same
//! place of its stream whatever the share, and is dropped if the rank is over it, so the clumps of
//! a thin Planet are a subset of a full one's, bit for bit. The Planet that a test makes has all.
//!
//! The floats are `+ - * /`, `sqrt` and comparisons only (ADR 0003).

use super::*;

/// How far under the ground plane the base of a tuft or a stem goes, in metres: the ground a few
/// centimetres off the plane, and a coarse Voxel's, do not leave it floating.
const SINK: f64 = 0.12;
/// The most the ground rises or falls under a clump from its middle to the edge of its scatter, in
/// metres: with the tilt clamp it limits how wide a clump of steep ground is spread.
const MOST_RISE: f64 = 0.5;

/// The colour of the heads of a clump of flowers, from the clump's draw `u` (0 to 1).
pub(super) fn flower_of(u: f64) -> Material {
    match (u * 4.0) as u32 {
        0 => PINK_FLOWERS,
        1 => YELLOW_FLOWERS,
        2 => WHITE_FLOWERS,
        _ => BLUE_FLOWERS,
    }
}

/// The caps of a clump of mushrooms, from the clump's draw `u` (0 to 1): a third are red.
pub(super) fn cap_of(u: f64) -> Material {
    if u < 0.35 { RED_CAP } else { BROWN_CAP }
}

impl Builder<'_> {
    /// How high the ground is over the clump's plane at the local point (`x`, `y`), in metres.
    fn rise(&self, x: f64, y: f64) -> f64 {
        self.tilt[0] * x + self.tilt[1] * y
    }

    /// The scatter of a clump that wants to be `want` metres out: no wider than the ground there
    /// has [`MOST_RISE`] of rise to its edge.
    fn spread(&self, want: f64) -> f64 {
        let slope = (self.tilt[0] * self.tilt[0] + self.tilt[1] * self.tilt[1]).sqrt();
        want.min(MOST_RISE / slope.max(0.05))
    }

    /// A point of the clump's scatter, `spread` metres out at most, level with the ground there:
    /// even over the area (the square root of a draw is the distance).
    fn scatter(&mut self, spread: f64) -> [f64; 3] {
        let turn = self.heading();
        let r = spread * self.dice.next().sqrt();
        let (x, y) = (turn[0] * r, turn[1] * r);
        [x, y, self.rise(x, y)]
    }

    /// A solid cone from `base`, `height` and `radius` in metres: a tuft's blades. Not broken as a
    /// crown's shell is, so a small shape stays whole.
    fn solid_cone(&mut self, base: [f64; 3], height: f64, radius: f64, material: Material) {
        self.track(base, radius, 0.0);
        self.track([base[0], base[1], base[2] + height], 0.0, 0.0);
        self.wood.push(Prim::new(
            Shape::Cone {
                base: as_f32(base.map(|v| v * M)),
                height: (height * M) as f32,
                radius: (radius * M) as f32,
            },
            material,
            false,
            2.0 * M * radius,
        ));
    }

    /// A solid ellipsoid at `c` with the radii `r` (x, y, z): a flower's head, a mushroom's cap.
    fn solid_blob(&mut self, c: [f64; 3], r: [f64; 3], material: Material) {
        self.track(c, r[0].max(r[1]), r[2]);
        self.wood.push(Prim::new(
            Shape::Blob {
                c: as_f32(c.map(|v| v * M)),
                r: as_f32(r.map(|v| v * M)),
            },
            material,
            false,
            2.0 * M * middle(r),
        ));
    }

    /// Grass: tufts of `tuft`, `tall` times as tall as ordinary ones (1 for grass, 1.5 for dry).
    pub(super) fn grass(&mut self, tuft: Material, tall: f64) {
        let n = self.dice.count((7, 14));
        let want = self.dice.between((0.5, 1.6));
        let spread = self.spread(want);
        for _ in 0..n {
            let [x, y, z] = self.scatter(spread);
            let h = self.dice.between((0.16, 0.4)) * tall;
            let r = self.dice.between((0.05, 0.1));
            self.solid_cone([x, y, z - SINK], h + SINK, r, tuft);
        }
    }

    /// Flowers with heads of `head`, on stems, and a few leaves at their foot.
    pub(super) fn flowers(&mut self, head: Material) {
        let n = self.dice.count((3, 7));
        let want = self.dice.between((0.4, 1.1));
        let spread = self.spread(want);
        for _ in 0..n {
            let [x, y, z] = self.scatter(spread);
            let d = &mut *self.dice;
            let (h, hr) = (d.between((0.22, 0.55)), d.between((0.04, 0.07)));
            let lean = [d.between((-0.06, 0.06)), d.between((-0.06, 0.06))];
            let top = [x + lean[0], y + lean[1], z + h];
            self.limb([x, y, z - SINK], top, (0.03, 0.025), GRASS_TUFT);
            self.solid_blob(top, [hr, hr, hr * 0.7], head);
        }
        for _ in 0..2 {
            let [x, y, z] = self.scatter(spread * 0.8);
            let h = self.dice.between((0.12, 0.28));
            self.solid_cone([x, y, z - SINK], h + SINK, 0.06, GRASS_TUFT);
        }
    }

    /// A fern of `leaf`: fronds that arch out from the middle, each two capsules that rise and
    /// fall again.
    pub(super) fn fern(&mut self, leaf: Material) {
        let n = self.dice.count((4, 8));
        let want = self.dice.between((0.1, 0.4));
        let spread = self.spread(want);
        for _ in 0..n {
            let [bx, by, bz] = self.scatter(spread);
            let turn = self.heading();
            let d = &mut *self.dice;
            let (reach, rise) = (d.between((0.5, 1.0)), d.between((0.25, 0.5)));
            let mid = [bx + turn[0] * reach * 0.5, by + turn[1] * reach * 0.5];
            let tip = [bx + turn[0] * reach, by + turn[1] * reach];
            let (zm, zt) = (self.rise(mid[0], mid[1]), self.rise(tip[0], tip[1]));
            self.limb(
                [bx, by, bz - SINK],
                [mid[0], mid[1], zm + rise * 0.9],
                (0.045, 0.035),
                leaf,
            );
            self.limb(
                [mid[0], mid[1], zm + rise * 0.9],
                [tip[0], tip[1], zt + rise * 0.45],
                (0.035, 0.02),
                leaf,
            );
        }
    }

    /// A bush of `leaf`: solid twigs that fork from the foot to clumps of leaves (the walk-through
    /// part), 0.9 to 1.5 m high, or 0.5 to 0.85 if `low` (a shrub).
    pub(super) fn bush(&mut self, leaf: Material, low: bool) {
        let height = if low {
            self.dice.between((0.5, 0.85))
        } else {
            self.dice.between((0.9, 1.5))
        };
        let width = height * self.dice.between((0.5, 0.8));
        let twigs = self.dice.count((3, 5));
        self.limb_rooted(
            [0.0, 0.0, -SINK],
            [0.0, 0.0, height * 0.45],
            (0.035, 0.025),
            WOOD,
            true,
        );
        for _ in 0..twigs {
            let turn = self.heading();
            let d = &mut *self.dice;
            let (out, rise) = (
                d.between((0.3, 0.6)) * width,
                d.between((0.45, 0.7)) * height,
            );
            let to = [
                turn[0] * out,
                turn[1] * out,
                self.rise(turn[0] * out, turn[1] * out) + rise,
            ];
            self.limb_rooted([0.0, 0.0, -SINK], to, (0.03, 0.015), WOOD, true);
            self.blob(to, [width * 0.45, width * 0.45, height * 0.3], leaf);
        }
        self.blob(
            [0.0, 0.0, height * 0.55],
            [width * 0.6, width * 0.6, height * 0.35],
            leaf,
        );
    }

    /// Mushrooms under caps of `cap`: stems of pale mushroom and a cap on each.
    pub(super) fn mushrooms(&mut self, cap: Material) {
        let n = self.dice.count((2, 6));
        let want = self.dice.between((0.15, 0.5));
        let spread = self.spread(want);
        for _ in 0..n {
            let [x, y, z] = self.scatter(spread);
            let d = &mut *self.dice;
            let h = d.between((0.07, 0.2));
            let r = d.between((0.022, 0.04));
            let cr = d.between((0.05, 0.1));
            self.limb(
                [x, y, z - SINK * 0.5],
                [x, y, z + h],
                (r, r * 0.8),
                MUSHROOM_STEM,
            );
            self.solid_blob([x, y, z + h], [cr, cr, cr * 0.55], cap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{box_at, box_is_biome, texels_of};
    use super::*;
    use crate::planet::levers::Levers;
    use crate::planet::tests::planet;
    use brick_store::VoxelCoord;
    use std::collections::BTreeMap;
    use std::sync::OnceLock;

    /// The Biomes the tests look in, with the half width of the box round each texel (Voxels).
    const COUNTRIES: [&str; 11] = [
        "Meadow",
        "Temperate forest",
        "Savanna",
        "Boreal valley",
        "Jungle",
        "Lush valley",
        "Wetlands",
        "Desert dunes",
        "Snowy plains",
        "Sandstone valley",
        "Cold steppe",
    ];
    const HALF: f64 = 640.0;

    /// Where the test Planet has ground cover: boxes round texels of the Biomes of [`COUNTRIES`], and
    /// the clumps anchored in them.
    struct Scan {
        boxes: Vec<(&'static str, [f64; 3], [f64; 3])>,
        sites: Vec<(&'static str, PlantSite)>,
    }

    fn scan() -> &'static Scan {
        static SCAN: OnceLock<Scan> = OnceLock::new();
        SCAN.get_or_init(|| {
            let (mut boxes, mut sites) = (Vec::new(), Vec::new());
            // Sites whose whole box is the Biome's, away from a border (the warped Biomes put a
            // neighbour's Biome in part of a box at a border, #417, #362) and off bare steep rock
            // and water, where the Biome's cover does not grow (two of the Lush valley's boxes
            // were wholly in a lake).
            let rock_from = planet().map().drama().look().rock.0;
            for name in COUNTRIES {
                let id = crate::biomes::table().find(name).expect(name);
                let valid: Vec<[f64; 3]> = texels_of(name, 200)
                    .into_iter()
                    .filter(|&up| planet().map().fields_and_blend_at(up).1.slope < rock_from)
                    .filter(|&up| box_is_biome(up, HALF, id))
                    .filter(|&up| planet().plant_spot(up).is_some())
                    .collect();
                let step = (valid.len() / 3).max(1);
                // The middle of each third: the first of each are a dense draw of forest (#418).
                for up in valid.into_iter().skip(step / 2).step_by(step).take(3) {
                    let (low, high) = box_at(up, HALF);
                    sites.extend(
                        planet()
                            .cover_sites(low, high)
                            .into_iter()
                            .map(|s| (name, s)),
                    );
                    boxes.push((name, low, high));
                }
            }
            Scan { boxes, sites }
        })
    }

    fn brick_of(point: [f64; 3], level: usize) -> BrickCoord {
        let mut coord = VoxelCoord(point.map(|c| c.round() as i32)).brick();
        for _ in 0..level {
            coord = coord.parent();
        }
        coord
    }

    fn generate(planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            planet.brick(coord)
        } else {
            planet.coarse_brick(level, coord)
        }
    }

    /// Every clump of the scan, made again, for the tests that look inside.
    fn clumps() -> Vec<Tree> {
        scan()
            .boxes
            .iter()
            .flat_map(|&(_, low, high)| planet().plants_in_box(Layer::Undergrowth, low, high))
            .flat_map(|cube| cube.iter().cloned().collect::<Vec<_>>())
            .collect()
    }

    /// The bricks of mip `level` over and round a clump: its ground and the air a few metres up.
    fn bricks_round(site: &PlantSite, level: usize) -> Vec<BrickCoord> {
        let mut found = Vec::new();
        for lift in [-0.3, 0.2, 0.5, 1.0, 1.6, 2.4] {
            for across in [-1.0, 0.0, 1.0] {
                let (ahead, aside) = tangents(site.up);
                let point = plus(
                    plus(plus(site.anchor, site.up, lift * M), ahead, across * M),
                    aside,
                    -across * M,
                );
                let coord = brick_of(point, level);
                if !found.contains(&coord) {
                    found.push(coord);
                }
            }
        }
        found
    }

    #[test]
    fn the_cover_kind_names_are_parsed_and_the_materials_are_the_files() {
        for name in COVER_KINDS {
            let (kind, _) = Kind::parse_cover(name).expect(name);
            assert_eq!(kind.layer(), Layer::Undergrowth, "{name}");
        }
        for name in super::super::KIND_NAMES {
            let layer = match name {
                "redwood" | "jungle_giant" => Layer::Giants,
                _ => Layer::Trees,
            };
            assert_eq!(Kind::parse(name).unwrap().0.layer(), layer, "{name}");
            assert!(Kind::parse_cover(name).is_none(), "{name}");
        }
        assert!(Kind::parse_cover("moss").is_none());
        let by_name = |name: &str| {
            Material(
                materials::MaterialTable::built_in()
                    .by_name(name)
                    .unwrap()
                    .id,
            )
        };
        assert_eq!(GRASS_TUFT, by_name("grass tuft"));
        assert_eq!(DRY_GRASS_TUFT, by_name("dry grass tuft"));
        assert_eq!(FERN, by_name("fern"));
        assert_eq!(PINK_FLOWERS, by_name("flowers"));
        assert_eq!(YELLOW_FLOWERS, by_name("yellow flowers"));
        assert_eq!(WHITE_FLOWERS, by_name("white flowers"));
        assert_eq!(BLUE_FLOWERS, by_name("blue flowers"));
        assert_eq!(MUSHROOM_STEM, by_name("mushroom stem"));
        assert_eq!(RED_CAP, by_name("red cap"));
        assert_eq!(BROWN_CAP, by_name("brown cap"));
        // A character walks through all of them, and through the leaves of a bush; its twigs are
        // solid.
        for m in COVER_MATERIALS {
            assert!(materials::MaterialTable::walk_through(m), "{m:?}");
        }
        assert!(!materials::MaterialTable::walk_through(WOOD));
        // The Biomes' lists are all known kinds, and the table has cover where it should.
        let table = biomes::table();
        for id in 0..table.len() {
            let row = table.get(BiomeId(id as u8));
            for a in &row.cover {
                assert!(
                    Kind::parse_cover(&a.kind).is_some(),
                    "{}: {}",
                    row.name,
                    a.kind
                );
            }
        }
        for (name, has) in [
            ("Meadow", true),
            ("Temperate forest", true),
            ("Glacial peaks", false),
            ("Snowy plains", false),
            ("Warm deep", false),
        ] {
            let row = table.get(table.find(name).unwrap());
            assert_eq!(!row.cover.is_empty(), has, "{name}");
        }
    }

    /// The clumps a hectare of each Biome has, and of what: what its row asks for (the density
    /// of its `cover`, its kinds' shares).
    #[test]
    fn the_density_of_the_cover_is_the_biomes() {
        let mut found: BTreeMap<&str, (usize, BTreeMap<String, usize>)> = BTreeMap::new();
        for (name, site) in &scan().sites {
            let entry = found.entry(name).or_default();
            entry.0 += 1;
            *entry.1.entry(format!("{:?}", site.kind)).or_default() += 1;
        }
        let side = 2.0 * HALF / M;
        let hectares = |name: &str| {
            let texels = scan().boxes.iter().filter(|b| b.0 == name).count();
            texels as f64 * side * side / 1.0e4
        };
        let per_ha = |name: &str| found.get(name).map_or(0, |f| f.0) as f64 / hectares(name);
        // Open and wooded land has about a clump in every 7 to 11 m squared, by what the row lists.
        // (The valleys have fewer since the relief drama, #383: the steep walls are bare rock, which has
        // no cover; the scan samples boxes wholly in a Biome and off bare rock, so the valleys'
        // density reflects their own ground: Boreal valley 662 and Lush valley 960 measured here.)
        for (name, least, most) in [
            ("Meadow", 900.0, 1900.0),
            ("Temperate forest", 600.0, 1300.0),
            ("Savanna", 800.0, 1800.0),
            ("Jungle", 850.0, 1900.0),
            ("Boreal valley", 300.0, 1300.0),
            ("Lush valley", 300.0, 1300.0),
            ("Wetlands", 350.0, 1200.0),
            ("Desert dunes", 20.0, 200.0),
        ] {
            let d = per_ha(name);
            eprintln!("{name}: {d:.0} clumps a hectare");
            assert!(least <= d && d <= most, "{name}: {d} a hectare");
        }
        assert_eq!(per_ha("Snowy plains"), 0.0, "snow has no cover");
        // The kinds are the row's: a Meadow has grass, flowers and bushes and no ferns or
        // mushrooms, a forest has ferns and mushrooms, the Savanna dry grass and shrubs.
        let kinds = |name: &str| found.get(name).map(|f| f.1.clone()).unwrap_or_default();
        let has = |name: &str, kind: &str| kinds(name).get(kind).copied().unwrap_or(0);
        for (name, listed, unlisted) in [
            (
                "Meadow",
                &["Grass", "Flowers", "Bush"][..],
                &["Fern", "Mushroom", "DryGrass"][..],
            ),
            (
                "Temperate forest",
                &["Fern", "Mushroom", "Bush", "Grass"],
                &["DryGrass", "Shrub"],
            ),
            (
                "Savanna",
                &["DryGrass", "Shrub"],
                &["Fern", "Grass", "Mushroom", "Bush"],
            ),
            ("Jungle", &["Fern", "Bush", "Grass"], &["DryGrass", "Shrub"]),
            (
                "Boreal valley",
                &["Fern", "Shrub", "Grass", "Mushroom"],
                &["DryGrass", "Flowers", "Bush"],
            ),
        ] {
            for kind in listed {
                assert!(
                    has(name, kind) > 5,
                    "{name} has no {kind}: {:?}",
                    kinds(name)
                );
            }
            for kind in unlisted {
                assert_eq!(has(name, kind), 0, "{name} has {kind}");
            }
        }
        // Kinds that go anywhere are laid out in the row's proportions: a Meadow's grass is 14
        // times its bushes' share (0.55 to 0.04), a Savanna's dry grass 4.6 times its shrubs'.
        let ratio = |name: &str, a: &str, b: &str| has(name, a) as f64 / has(name, b).max(1) as f64;
        let meadow = ratio("Meadow", "Grass", "Bush");
        assert!((7.0..28.0).contains(&meadow), "{meadow}");
        let savanna = ratio("Savanna", "DryGrass", "Shrub");
        assert!((3.0..7.0).contains(&savanna), "{savanna}");
        let forest = ratio("Temperate forest", "Fern", "Grass");
        assert!((0.7..1.6).contains(&forest), "{forest}");
        // Flowers are in drifts: a Meadow's are fewer than its 0.3 share of the candidates says
        // (the noise has them in a third of the land and a few outside it).
        let flowers = ratio("Meadow", "Flowers", "Grass");
        assert!(flowers < 0.3 / 0.55, "{flowers}");
    }

    #[test]
    fn no_clump_is_higher_or_wider_than_the_reach_or_has_a_voxel_past_its_bound() {
        let sites = &scan().sites;
        assert!(sites.len() > 3000, "{}", sites.len());
        for (name, site) in sites {
            assert!(site.height <= COVER_UP_REACH, "{name} {site:?}");
            assert!(site.width <= COVER_SIDE_REACH, "{name} {site:?}");
            assert!(
                site.bound >= site.height.max(site.width) - 1.0,
                "{name} {site:?}"
            );
            assert!(!site.snowy, "{name} {site:?}");
            assert_eq!(site.kind.layer(), Layer::Undergrowth);
        }
        // The bound is where the Voxels are: no part of a clump is further, at any level.
        for tree in clumps().iter().step_by(5) {
            let gap = 2.0 * tree.bound + 8.0;
            for level in 0..=BUSH_MAX_LEVEL + 1 {
                let size = f64::from(1u32 << level);
                let steps = (gap / (size * 2.0)).ceil() as i32;
                for k in 0..steps.pow(3).min(60_000) {
                    let (i, j, h) = (k % steps, k / steps % steps, k / steps / steps);
                    let local = [i, j, h].map(|c| (f64::from(c) + 0.5) * size * 2.0 - gap / 2.0);
                    let point = plus(
                        plus(
                            plus(tree.anchor, tree.frame[0], local[0]),
                            tree.frame[1],
                            local[1],
                        ),
                        tree.frame[2],
                        local[2] + gap / 2.0 - 4.0,
                    );
                    if tree.parts(point, size).is_some() {
                        let d = distance(minus(point, tree.anchor));
                        assert!(
                            d <= tree.bound + 1.5 * size,
                            "{:?} level {level}: {d} beyond {}",
                            tree.kind,
                            tree.bound
                        );
                    }
                }
            }
        }
    }

    /// Cover fills air only, and only what no tree has: a brick with it is the same brick without,
    /// where that one has a Voxel. And each Voxel it adds is what asking every clump says
    /// (`plant_at`), at levels 0 to 4.
    #[test]
    fn the_bricks_have_the_voxels_that_asking_the_clumps_says_and_cover_only_fills_air() {
        // The clumps only: the blades of grass (#434) have their own test of this.
        let full = &planet().clone().without_blades();
        let bare = full.clone().with_cover_density(0.0);
        let (mut cover, mut checked, mut kinds) = (0, 0, BTreeMap::new());
        // What the bushes and shrubs have: solid, so a Planet with no cover keeps them (#534).
        let mut solid = BTreeMap::new();
        for (_, site) in scan().sites.iter().step_by(23) {
            for level in 0..=BUSH_MAX_LEVEL {
                for coord in bricks_round(site, level) {
                    let with = generate(full, level, coord);
                    let without = generate(&bare, level, coord);
                    let samples = Samples::new(level, coord);
                    for z in 0..8u8 {
                        for y in 0..8u8 {
                            for x in 0..8u8 {
                                let local = [x, y, z];
                                if let Some(m) = without.get(local) {
                                    assert_eq!(with.get(local), Some(m), "{coord:?} {local:?}");
                                    let bush =
                                        [Layer::Middle, Layer::Undergrowth].iter().any(|&l| {
                                            let (at, size) = (samples.at(local), samples.size);
                                            bare.plant_in(l, at, size) == Some(m)
                                        });
                                    if bush {
                                        *solid.entry(m.0).or_insert(0) += 1;
                                    }
                                    continue;
                                }
                                checked += 1;
                                // The middle storey's bushes are thinned as cover is (#435),
                                // and they win over it.
                                let ask =
                                    |layer| full.plant_in(layer, samples.at(local), samples.size);
                                let want = ask(Layer::Middle).or_else(|| ask(Layer::Undergrowth));
                                assert_eq!(with.get(local), want, "{coord:?} {local:?} {level}");
                                if let Some(m) = want {
                                    cover += 1;
                                    *kinds.entry(m.0).or_insert(0) += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(cover > 3000 && checked > cover, "{cover} of {checked}");
        // The ground cover's Materials are there, from tufts to twigs, and no others.
        let allowed: Vec<u16> = COVER_MATERIALS
            .iter()
            .chain(&[WOOD, CONIFER_NEEDLES, BLUE_NEEDLES, SAVANNA_LEAVES])
            .chain(&[LEAVES, BRIGHT_LEAVES, DEEP_LEAVES, DRY_LEAVES])
            .map(|m| m.0)
            .collect();
        for (m, n) in &kinds {
            assert!(allowed.contains(m), "material {m} x{n}");
        }
        for m in [GRASS_TUFT, FERN] {
            assert!(kinds.get(&m.0).copied().unwrap_or(0) > 30, "{kinds:?}");
        }
        for m in [WOOD, LEAVES, BRIGHT_LEAVES, DEEP_LEAVES] {
            assert!(solid.get(&m.0).copied().unwrap_or(0) > 30, "{solid:?}");
        }
    }

    /// The per-brick bounds against sampling: where a brick has a Voxel of ground cover that the
    /// bare Planet's does not, `air_below` must not call it air (a hole), `plant_reach` must reach
    /// it, and the region's top must not be under it.
    #[test]
    fn a_brick_with_cover_is_never_called_air_and_a_brick_above_the_reach_is() {
        // The clumps only: the blades of grass (#434) have their own test of this.
        let full = &planet().clone().without_blades();
        let bare = full.clone().with_cover_density(0.0);
        let (mut with_cover, mut empty, mut ancestors) = (0, 0, 0);
        for (_, site) in scan().sites.iter().step_by(11) {
            for level in 0..=BUSH_MAX_LEVEL {
                for coord in bricks_round(site, level) {
                    let (with, without) =
                        (generate(full, level, coord), generate(&bare, level, coord));
                    let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                    let low = coord.0.map(|c| f64::from(c) * size);
                    let high = low.map(|l| l + size);
                    if with.content_hash() != without.content_hash() {
                        with_cover += 1;
                        assert!(!full.air_below(level, coord), "a hole: {coord:?} {level}");
                        assert!(
                            [Layer::Middle, Layer::Undergrowth]
                                .iter()
                                .any(|&l| full.plant_reach(l, level, low, high) > 0.0),
                            "{coord:?} {level}"
                        );
                        // Nor is any brick above it, at any level up the pyramid: the loader
                        // skips a whole subtree on that answer, and the cover has no shapes above
                        // `BUSH_MAX_LEVEL`, where the bricks under a brick have it.
                        let mut above = coord;
                        for up in level + 1..=12 {
                            above = above.parent();
                            assert!(
                                !full.air_below(up, above),
                                "a hole: level {up} {above:?} over {coord:?} of level {level}"
                            );
                            ancestors += 1;
                        }
                    } else {
                        empty += 1;
                    }
                }
            }
        }
        assert!(
            with_cover > 300 && empty > 100,
            "{with_cover} with, {empty} without"
        );
        assert!(ancestors > 3000, "{ancestors} ancestors at levels 1 to 12");
        // A brick high over the ground reaches no clump, and is air at once, at every level; the
        // trees' reach is the longer.
        for (_, site) in scan().sites.iter().step_by(37) {
            for level in 0..=BUSH_MAX_LEVEL {
                let point = plus(
                    site.anchor,
                    site.up,
                    8.0 * M * f64::from(1u32 << level) + 4.0 * M,
                );
                let coord = brick_of(point, level);
                let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let low = coord.0.map(|c| f64::from(c) * size);
                let high = low.map(|l| l + size);
                assert_eq!(full.plant_reach(Layer::Undergrowth, level, low, high), 0.0);
            }
        }
        // No clump above the last level with shapes.
        let site = &scan().sites[0].1;
        let up = plus(site.anchor, site.up, M);
        for size in [32.0, 64.0, 256.0] {
            assert_eq!(full.plant_in(Layer::Undergrowth, up, size), None);
        }
        for level in BUSH_MAX_LEVEL + 1..=BUSH_MAX_LEVEL + 3 {
            let coord = brick_of(up, level);
            assert_eq!(
                generate(full, level, coord).content_hash(),
                generate(&bare, level, coord).content_hash(),
                "level {level} has no cover"
            );
        }
    }

    #[test]
    fn the_cover_is_the_same_at_1_4_and_all_threads() {
        let site = scan()
            .sites
            .iter()
            .find(|(n, s)| *n == "Meadow" && s.kind == Kind::Grass)
            .unwrap()
            .1;
        let centre = brick_of(plus(site.anchor, site.up, 0.3 * M), 0);
        let (min, max) = (
            BrickCoord(centre.0.map(|c| c - 3)),
            BrickCoord(centre.0.map(|c| c + 3)),
        );
        let hashes = |threads: usize| {
            crate::par_bricks_on(threads, min, max, |coord| {
                Some(planet().brick(coord).content_hash())
            })
        };
        let alone = hashes(1);
        assert_eq!(alone.len(), 7 * 7 * 7);
        for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
            assert_eq!(hashes(threads), alone, "{threads} threads");
        }
        // Coarse bricks (levels 1 to 4, round the tuft and round a bush, which levels 3 and 4
        // keep) and the clumps' own hash, from fresh threads.
        let bush = scan()
            .sites
            .iter()
            .find(|(n, s)| *n == "Meadow" && s.kind == Kind::Bush)
            .unwrap()
            .1;
        let coords: Vec<(usize, BrickCoord)> = (1..=BUSH_MAX_LEVEL)
            .flat_map(|level| {
                let of = if level <= COVER_MAX_LEVEL { site } else { bush };
                let c = brick_of(plus(of.anchor, of.up, 0.3 * M), level);
                [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1), (-1, -1, 0)]
                    .map(|(x, y, z)| (level, BrickCoord([c.0[0] + x, c.0[1] + y, c.0[2] + z])))
            })
            .collect();
        let coarse = |threads: usize| {
            machine::par_pieces(coords.len(), threads, |i| {
                let (level, coord) = coords[i];
                planet().coarse_brick(level, coord).content_hash()
            })
        };
        let alone = coarse(1);
        for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
            assert_eq!(coarse(threads), alone, "{threads} threads");
        }
        let (_, low, high) = scan().boxes[0];
        let first = planet().cover_hash(low, high);
        assert_ne!(first, planet().plants_hash(low, high));
        for threads in machine::thread_counts([1, 4, machine::threads()]) {
            let hashes = machine::par_pieces(threads, threads, |_| planet().cover_hash(low, high));
            assert!(hashes.iter().all(|&h| h == first), "{threads} threads");
        }
    }

    /// Past level 2 the cover is bushes and shrubs (#790), and half of them at level 4, so that
    /// they thin out: no tuft, fern, flower or mushroom has a Voxel there.
    #[test]
    fn past_level_2_only_bushes_are_cover_and_half_of_them_at_level_4() {
        let (mut bushes, mut at_4) = (0, 0);
        for tree in clumps() {
            let bush = matches!(tree.kind, Kind::Bush | Kind::Shrub);
            for level in 0..=COVER_MAX_LEVEL {
                assert!(Planet::keeps_cover(&tree, level), "{:?}", tree.kind);
            }
            assert_eq!(Planet::keeps_cover(&tree, 3), bush, "{:?}", tree.kind);
            let last = Planet::keeps_cover(&tree, BUSH_MAX_LEVEL);
            assert!(!last || bush, "level 4 is among level 3's: {:?}", tree.kind);
            bushes += usize::from(bush);
            at_4 += usize::from(last);
        }
        let share = at_4 as f64 / bushes as f64;
        assert!(
            bushes > 100 && (0.45..0.55).contains(&share),
            "{share} of {bushes}"
        );
        // And in the bricks: the bushes' Voxels at every level to 4, the tufts' to 2.
        let full = &planet().clone().without_blades();
        for level in COVER_MAX_LEVEL..=BUSH_MAX_LEVEL {
            let (mut tufts, mut cover) = (0, 0);
            for (_, site) in scan().sites.iter().step_by(23) {
                for coord in bricks_round(site, level) {
                    let (brick, samples) =
                        (generate(full, level, coord), Samples::new(level, coord));
                    for z in 0..8u8 {
                        for y in 0..8u8 {
                            for x in 0..8u8 {
                                let Some(m) = brick.get([x, y, z]) else {
                                    continue;
                                };
                                tufts += usize::from(COVER_MATERIALS.contains(&m));
                                let at = samples.at([x, y, z]);
                                let size = samples.size;
                                cover += usize::from(
                                    full.plant_in(Layer::Undergrowth, at, size) == Some(m),
                                );
                            }
                        }
                    }
                }
            }
            assert!(cover > 30, "level {level}: {cover}");
            if level == COVER_MAX_LEVEL {
                assert!(tufts > 30, "level {level}: {tufts}");
            } else {
                assert_eq!(tufts, 0, "level {level}");
            }
        }
    }

    /// A thin machine's clumps are a subset of the full Planet's, bit for bit, and its share is
    /// what the machine says, between the floor and the ceiling.
    #[test]
    fn a_thin_machine_keeps_a_share_of_the_clumps_that_are_the_full_ones() {
        // A machine with memory to spare, so that the threads say.
        let at = |threads: usize| {
            let profile = machine::Profile {
                threads,
                memory: 32 * machine::GIB,
                video_memory: Some(12 * machine::GIB),
                ..machine::Profile::LOW_END
            };
            Levers::for_profile(&profile).cover_density
        };
        assert_eq!(at(1), COVER_DENSITY.0, "the floor");
        assert_eq!(
            at(machine::Profile::LOW_END.threads),
            COVER_DENSITY.0,
            "the low end is the floor"
        );
        assert_eq!(at(12), COVER_DENSITY.1, "the ceiling");
        assert_eq!(at(256), COVER_DENSITY.1, "and no more");
        let mid = at(8);
        assert!(COVER_DENSITY.0 < mid && mid < COVER_DENSITY.1, "{mid}");
        assert!(at(5) <= at(6) && at(6) <= at(11));
        let share = at(4);
        let thin = planet().clone().with_cover_density(share);
        let (mut full, mut kept) = (0, 0);
        for &(_, low, high) in scan().boxes.iter().step_by(2) {
            let all = planet().cover_sites(low, high);
            let some = thin.cover_sites(low, high);
            // Bushes and shrubs are solid: all stay (#534). The rest are thinned.
            let solid = |kind: Kind| matches!(kind, Kind::Bush | Kind::Shrub);
            full += all.iter().filter(|s| !solid(s.kind)).count();
            kept += some.iter().filter(|s| !solid(s.kind)).count();
            for site in &some {
                assert!(all.contains(site), "{site:?}");
            }
            for site in all.iter().filter(|s| solid(s.kind)) {
                assert!(some.contains(site), "{site:?}");
            }
        }
        assert!(full > 1500, "{full}");
        let got = kept as f64 / full as f64;
        assert!(
            (share - 0.06..share + 0.06).contains(&got),
            "{got} of {share}"
        );
        // The bricks of a thin Planet are the full one's where the clumps are the same: a brick with
        // none of the dropped clumps near is identical.
        assert_eq!(
            Planet::with_cover_density(planet().clone(), 7.0).cover_density,
            1.0
        );
        assert_eq!(
            Planet::with_cover_density(planet().clone(), -1.0).cover_density,
            0.0
        );
    }

    #[test]
    fn a_cube_of_cover_fits_its_bytes_and_the_cache_is_sized_from_the_machine() {
        let of = |memory| {
            SiteBudget::of_layer(
                Layer::Undergrowth,
                &machine::Profile {
                    memory,
                    ..machine::Profile::LOW_END
                },
            )
        };
        let bytes = |b: SiteBudget| b.cubes as u64 * COVER_CUBE_BYTES;
        let low = of(machine::Profile::LOW_END.memory);
        assert!(bytes(low) >= COVER_SITE_MEMORY.0 * 3 / 4, "{low:?}");
        assert!(bytes(low) <= COVER_SITE_MEMORY.0 * 2, "{low:?}");
        assert_eq!(of(1), of(machine::MIB), "less than the floor is the floor");
        let (mid, high, huge) = (
            of(16 * machine::GIB),
            of(64 * machine::GIB),
            of(1024 * machine::GIB),
        );
        assert!(low.cubes < mid.cubes && mid.cubes <= high.cubes);
        assert_eq!(high, huge, "the ceiling");
        assert!(bytes(huge) <= COVER_SITE_MEMORY.1);
        // The trees' budget is what it was.
        assert_eq!(
            SiteBudget::of_layer(Layer::Trees, &machine::Profile::LOW_END),
            SiteBudget::of(&machine::Profile::LOW_END)
        );
        // The most that a cube of cover holds is under what the budget counts.
        let planet = planet();
        let (first, last) = (
            scan().boxes[0].1.map(|c| cube_of(c, SITE_CELL)),
            scan().boxes[0].2.map(|c| cube_of(c, SITE_CELL)),
        );
        let mut most = 0;
        for &(_, low, high) in &scan().boxes {
            let (first, last) = (
                low.map(|c| cube_of(c, SITE_CELL)),
                high.map(|c| cube_of(c, SITE_CELL)),
            );
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    for x in first[0]..=last[0] {
                        let made = planet.make_plants(Layer::Undergrowth, [x, y, z]);
                        let held = made
                            .iter()
                            .map(|t| {
                                t.prims.capacity() * std::mem::size_of::<Prim>()
                                    + std::mem::size_of::<Tree>()
                            })
                            .sum::<usize>();
                        most = most.max(held);
                    }
                }
            }
        }
        let _ = (first, last);
        eprintln!("the most that a cube of ground cover holds: {most} bytes");
        assert!(most as u64 <= COVER_CUBE_BYTES, "{most} bytes");
    }

    /// The clumps stand on the Biome's own ground, in air, and the ground is where they have it:
    /// each clump's anchor is within a Voxel of the ground there, and a tree's is not shared.
    /// A region's top has the cover's reach where a country has ground cover and no tree to reach
    /// further (a beach of dry grass), and the plain top where it has neither.
    #[test]
    fn a_region_is_as_tall_as_its_cover_where_there_is_no_tree() {
        // Without the standing Formations, which stand up round the region too (#302).
        let planet = &Planet::without_standing_kinds(planet().shared_map());
        let across = 400.0;
        let plain = planet.sea_radius() + 30.0 + f64::from(BRICK_SIZE);
        let mut found = 0;
        for up in texels_of("Sandy beach", 40) {
            let (low, high) = box_at(up, HALF);
            let Some(site) = planet.cover_sites(low, high).into_iter().next() else {
                continue;
            };
            let spawn = site.anchor;
            let (near_low, near_high) = (spawn.map(|c| c - across), spawn.map(|c| c + across));
            if planet.tree_reach(0, near_low, near_high) > 0.0 {
                continue;
            }
            found += 1;
            let top = planet.region_top(30.0, spawn, across);
            assert!(top >= plain + COVER_UP_REACH - 1.0, "{top} over {plain}");
            assert!(top < plain + UP_REACH - 1.0, "{top} over {plain}");
        }
        assert!(found > 0, "no beach with cover and no tree");
    }

    #[test]
    fn the_clumps_stand_on_the_ground_that_the_biome_says() {
        let planet = planet();
        let table = biomes::table();
        for (name, site) in scan().sites.iter().step_by(9) {
            let up = site.up;
            let spot = planet.plant_spot(up).expect("a clump has ground");
            assert!(spot.own, "{name} {site:?}");
            assert!(!spot.snowy);
            assert!(
                spot.slope <= site.kind.max_slope(),
                "{name} {:?}",
                site.kind
            );
            assert!(distance(minus(spot.anchor, site.anchor)) < 2.0, "{name}");
            let row = table.get(spot.biome);
            assert!(
                layer_entries(Layer::Undergrowth, row).any(|(k, _, _)| k == site.kind),
                "{name}: {:?} in {}",
                site.kind,
                row.name
            );
        }
    }
}
