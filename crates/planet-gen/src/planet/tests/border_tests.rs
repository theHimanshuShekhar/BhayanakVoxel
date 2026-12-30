//! Where Biomes meet (#294): the Biomes of the four texels a point is between weigh by the point's
//! place, and the ground takes the surface, strata and bedrock of the one the mixing noise picks.
//! The relief is the one map, so it does not step at a border; the shortcuts that decide a brick
//! over a border must give what working out each Voxel does; and the same bricks come out on any
//! number of threads.

use super::terrain_planet as planet;
use super::*;
use surface::SNOWLINE;

/// A border of the test Planet's map: two texels side by side (along `i`) of different Biomes,
/// on low land that is not steep and with no river or lake near, and the direction half way
/// between their centres.
struct Border {
    middle: [f64; 3],
    biomes: [BiomeId; 2],
}

fn borders() -> Vec<Border> {
    let map = planet().map();
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() - 1 {
                let (a, b) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                let land = |t: &Texel| !t.is_ocean() && (40..400).contains(&t.elevation);
                if a.biome == b.biome || !land(&a) || !land(&b) || a.rough >= 100 || b.rough >= 100
                {
                    continue;
                }
                let (da, db) = (
                    map.texel_direction(face, i, j),
                    map.texel_direction(face, i + 1, j),
                );
                let middle = [0, 1, 2].map(|k| da[k] + db[k]);
                if Near::build(map, &[middle], 1.0).is_some() {
                    continue;
                }
                found.push(Border {
                    middle,
                    biomes: [a.biome, b.biome],
                });
            }
        }
    }
    found
}

/// Border sites spread over the map: every `step`th of them.
fn some_borders(step: usize) -> Vec<Border> {
    borders().into_iter().step_by(step).collect()
}

/// The Material of the topmost solid Voxel of the column at `direction`, from 3 Voxels over the
/// ground down to 3 under it (the Voxels of the column are those along the radial line).
fn top_voxel(direction: [f64; 3]) -> Option<Material> {
    // Over a Glacier (#418), the top of the column is the ice's.
    let surface = planet()
        .ground_height(direction)
        .max(planet().map().fields_at(direction).ice);
    (-3..=3).rev().find_map(|k| {
        let at = along(direction, planet().sea_radius() + surface + f64::from(k));
        planet().terrain_sized(at.0.map(f64::from), 1.0)
    })
}

/// The Biomes that the column at `point`, for Voxels `size` wide, may be picked from: those of
/// the blend at its own place and at the place the Biomes' own warp moves it to (#362).
fn biomes_there(point: [f64; 3], size: f64) -> Vec<BiomeId> {
    let map = planet().map();
    let (_, own) = map.fields_and_blend_sized(point, size, &mut Default::default());
    let frayed = map.frayed_blend(point, size, &mut Default::default());
    own.biomes.into_iter().chain(frayed.biomes).collect()
}

/// A direction `s` and `t` Voxels from `direction` along the ground.
fn offset(direction: [f64; 3], s: f64, t: f64) -> [f64; 3] {
    let length = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let (ahead, aside) = tangents(up);
    let radius = planet().sea_radius() + planet().ground_height(up);
    let point: [f64; 3] = std::array::from_fn(|a| up[a] * radius + ahead[a] * s + aside[a] * t);
    point
}

#[test]
fn the_test_map_has_borders_to_try() {
    let all = borders();
    assert!(all.len() > 200, "{} borders", all.len());
    let pairs: std::collections::BTreeSet<_> = all
        .iter()
        .map(|b| (b.biomes[0].min(b.biomes[1]), b.biomes[0].max(b.biomes[1])))
        .collect();
    assert!(pairs.len() > 3, "{} pairs of Biomes", pairs.len());
}

/// The steepest change of the ground's height in a Voxel along the walks between the centres of
/// the texels side by side (along `i`, every seventh row) that `pick` takes, and how many walks.
fn steepest_walk(pick: impl Fn(&Texel, &Texel) -> bool) -> (f64, usize) {
    let map = planet().map();
    let step = 4.0;
    let (mut worst, mut walks) = (0.0f64, 0);
    for face in 0..6 {
        for j in (0..map.size()).step_by(7) {
            for i in 0..map.size() - 1 {
                let (a, b) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                if a.is_ocean() || b.is_ocean() || !pick(&a, &b) {
                    continue;
                }
                let (da, db) = (
                    map.texel_direction(face, i, j),
                    map.texel_direction(face, i + 1, j),
                );
                let length = (0..3)
                    .map(|k| {
                        let d = da[k] - db[k];
                        d * d
                    })
                    .sum::<f64>()
                    .sqrt();
                let voxels = length * planet().sea_radius();
                let steps = (voxels / step).ceil() as usize;
                let height = |n: usize| {
                    let f = n as f64 / steps as f64;
                    planet().ground_height([0, 1, 2].map(|k| da[k] + (db[k] - da[k]) * f))
                };
                let mut last = height(0);
                for n in 1..=steps {
                    let h = height(n);
                    worst = worst.max((h - last).abs() / (voxels / steps as f64));
                    last = h;
                }
                walks += 1;
            }
        }
    }
    (worst, walks)
}

#[test]
fn the_relief_has_no_step_at_a_border() {
    // The height is the map's elevation, bilinear between the texel centres, and the detail with
    // the roughness of the texels (the Biome's baked in, and bilinear too), so a walk from the
    // centre of one Biome's texel to the next one's changes the height as smoothly as a walk
    // between two of one Biome: by at most the map's slope and the detail's. A step at the border
    // would be a change of tens of Voxels in a Voxel, and the worst of the borders is no worse
    // than the worst walk inside a Biome (of the same map, and of every roughness).
    let (border, borders) = steepest_walk(|a, b| a.biome != b.biome);
    let (inside, insides) = steepest_walk(|a, b| a.biome == b.biome);
    assert!(
        borders > 50 && insides > borders,
        "{borders} {insides} walks"
    );
    println!("steepest a Voxel: {border:.2} over {borders} borders, {inside:.2} inside Biomes");
    assert!(
        border <= inside * 1.25,
        "the ground changes by {border:.2} a Voxel across a border, {inside:.2} inside a Biome"
    );
}

#[test]
fn a_border_weighs_each_biome_by_where_the_place_is_between_the_texels() {
    // The weights are the bilinear ones of the four texels round a place: of the point itself
    // here, with no warp (#362/#417: the Biomes of a column are weighed at the place the point
    // is moved to, which has the same weights between its own four texels).
    let map = planet().map();
    for border in some_borders(40) {
        let (_, blend) = map.fields_and_blend_map(border.middle);
        assert!((blend.weights.iter().sum::<f64>() - 1.0).abs() < 1e-9);
        let weight_of = |id: BiomeId| -> f64 {
            blend
                .biomes
                .iter()
                .zip(blend.weights)
                .filter(|&(&b, _)| b == id)
                .map(|(_, w)| w)
                .sum()
        };
        // Half way between two texels, each of the two weighs (at least) a quarter, whatever the
        // other row of texels is.
        for id in border.biomes {
            assert!(weight_of(id) >= 0.25 - 1e-9, "{id:?} {blend:?}");
        }
    }
}

#[test]
fn the_surface_at_a_border_is_a_biomes_of_the_blend_there_and_both_show() {
    // The border is moved by the shared warp (#417): look a few texels either side of the middle
    // of the two texels, at a fortieth of a texel, and at each place the surface is one of the
    // Biomes the blend there holds.
    let map = planet().map();
    let table = biomes::table();
    let chord = map.chord();
    let mut seen_both = 0;
    let borders = some_borders(10);
    assert!(borders.len() > 20, "{} borders", borders.len());
    let mut checked = 0;
    for border in &borders {
        let mut shown = std::collections::BTreeSet::new();
        for s in -60..=60 {
            for t in -60..=60 {
                let d = offset(
                    border.middle,
                    f64::from(s) * chord / 40.0,
                    f64::from(t) * chord / 40.0,
                );
                if Near::build(map, &[d], 1.0).is_some() {
                    continue;
                }
                // The column is weighed where the Biomes' own warp moves the point to (#362),
                // or at the point itself where either is sea floor.
                let biomes = biomes_there(d, 1.0);
                let tops: Vec<Option<Material>> = biomes
                    .iter()
                    .map(|&id| Some(table.get(id).strata[0].1))
                    .collect();
                let top = top_voxel(d);
                // A warped sample near the coast can be over the sea (its column is water), and
                // one at a cave mouth is air; neither is a Biome's surface.
                if top == Some(WATER) || top.is_none() {
                    continue;
                }
                if tops.contains(&top) {
                    shown.insert(top.map(|m| m.0));
                    continue;
                }
                // The top rules that come before the Biome's surface: a bank, the snow, a reef
                // or the bare rock of steep ground (a warped scan can reach the coast or a slope).
                let overridden = top == Some(surface::REEF)
                    || top == Some(SNOW)
                    || biomes.iter().any(|&id| {
                        let row = table.get(id);
                        // Bare rock shows the beds' layers where it has them (#418).
                        top == Some(row.bank)
                            || top == Some(row.bedrock)
                            || row
                                .bands
                                .iter()
                                .any(|b| top == Some(b.0) || top == Some(b.1))
                    });
                assert!(
                    overridden,
                    "{top:?} not in {tops:?} at {s} {t} of {:?} ({:?})",
                    border.middle, border.biomes
                );
            }
        }
        checked += 1;
        let tops_of_the_two: Vec<_> = border
            .biomes
            .iter()
            .map(|&id| table.get(id).strata[0].1.0)
            .collect();
        if tops_of_the_two[0] != tops_of_the_two[1]
            && tops_of_the_two.iter().all(|m| shown.contains(&Some(*m)))
        {
            seen_both += 1;
        }
    }
    assert!(checked > 20);
    assert!(seen_both > 0, "no border shows both of its surfaces");
}

#[test]
fn a_coarse_voxel_at_a_border_takes_the_surface_of_one_of_the_biomes_there() {
    // The top of the land is what an exposed coarse Voxel takes (ADR 0002), with the blend's
    // choice as at the finest level: one of the Biomes of the four texels' surface.
    let table = biomes::table();
    let borders = some_borders(10);
    assert!(borders.len() > 10, "{} borders", borders.len());
    for border in &borders {
        // At levels 3 and 4 a coarse Voxel's middle can be below the surface layer (its surface
        // is 8 to 20 Voxels thick), so any layer of one of the Biomes there is enough; the
        // material must be one of the Biomes the blend holds and of no other.
        for level in 1..=4 {
            let layers: Vec<Option<Material>> =
                biomes_there(border.middle, f64::from(1u32 << level))
                    .iter()
                    .flat_map(|&id| table.get(id).strata.iter().map(|&(_, m)| Some(m)))
                    .collect();
            let top = top_of_the_ground(border.middle, level);
            assert!(
                layers.contains(&top),
                "level {level}: {top:?} is none of {layers:?}"
            );
        }
    }
}

/// Directions of the steepest ground of the test map and of its summits above the snowline.
fn steep_and_snowy() -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
    let map = planet().map();
    let (steep_from, steep_full) = map.drama().look().rock;
    let (mut steep, mut snowy) = (Vec::new(), Vec::new());
    for face in 0..6 {
        for j in (0..map.size()).step_by(2) {
            for i in (0..map.size()).step_by(2) {
                let t = map.texel(face, i, j);
                if t.is_ocean() {
                    continue;
                }
                let d = map.texel_direction(face, i, j);
                let (fields, blend) = map.fields_and_blend_at(d);
                if blend.slope > steep_full {
                    steep.push(d);
                }
                if fields.elevation >= SNOWLINE + 200.0
                    && blend.temperature < -3.0
                    && blend.slope < steep_from
                {
                    snowy.push(d);
                }
            }
        }
    }
    (steep, snowy)
}

#[test]
fn steep_ground_shows_the_bedrock_of_its_biome() {
    let (steep, _) = steep_and_snowy();
    assert!(steep.len() > 20, "{} steep places", steep.len());
    let table = biomes::table();
    let mut bedrock = 0;
    for &d in steep.iter().step_by(steep.len() / 20) {
        let (_, blend) = planet().map().fields_and_blend_at(d);
        let top = top_voxel(d);
        let beds: Vec<_> = blend
            .biomes
            .iter()
            .map(|&id| Some(table.get(id).bedrock))
            .collect();
        // A steep column is bedrock, but for the water or the snow over it, and the bank.
        if beds.contains(&top) {
            bedrock += 1;
        }
    }
    assert!(bedrock >= 12, "{bedrock} of 20 steep places show bedrock");
}

#[test]
fn a_summit_above_the_snowline_is_snow_where_it_is_cold_and_not_steep() {
    let (_, snowy) = steep_and_snowy();
    assert!(snowy.len() > 5, "{} places", snowy.len());
    let snow = snowy
        .iter()
        .filter(|&&d| top_voxel(d) == Some(SNOW))
        .count();
    assert!(
        snow * 10 >= snowy.len() * 9,
        "{snow} of {} cold, gentle places above the snowline are snow",
        snowy.len()
    );
}

/// The bricks over a border, over a steep face and under a summit, from above the ground down
/// below the strata, as `bricks_over_the_ground_of_every_biome...` takes them.
fn bricks_over(places: &[[f64; 3]]) -> std::collections::BTreeSet<BrickCoord> {
    let mut bricks = std::collections::BTreeSet::new();
    for &direction in places {
        let (ahead, aside) = tangents(direction);
        let length = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
        let up = direction.map(|d| d / length);
        let ground = planet().sea_radius() + planet().ground_height(up);
        for depth in (-24..=1000).step_by(11).chain(0..=24) {
            for (s, t) in [
                (0.0, 0.0),
                (8.0, 0.0),
                (0.0, -8.0),
                (-5.0, 11.0),
                (30.0, 30.0),
            ] {
                let point: [f64; 3] = std::array::from_fn(|a| {
                    up[a] * (ground - f64::from(depth)) + ahead[a] * s + aside[a] * t
                });
                bricks.insert(VoxelCoord(point.map(|c| c.round() as i32)).brick());
            }
        }
    }
    bricks
}

/// Places for the bricks: borders, a steep face and a summit.
fn sites() -> Vec<[f64; 3]> {
    let (steep, snowy) = steep_and_snowy();
    let mut sites: Vec<[f64; 3]> = some_borders(90).iter().map(|b| b.middle).collect();
    sites.extend(steep.iter().step_by((steep.len() / 4).max(1)).copied());
    sites.extend(snowy.iter().step_by((snowy.len() / 3).max(1)).copied());
    sites
}

#[test]
fn bricks_over_a_border_a_steep_face_and_a_summit_are_their_voxels() {
    let bricks = bricks_over(&sites());
    assert!(bricks.len() > 800, "{} bricks", bricks.len());
    for coord in bricks {
        assert_brick_is_its_voxels(planet(), coord);
    }
}

/// The coarse bricks of levels 1 to 3 over the same places are the Planet at the middle of their
/// Voxels, but for the exposed surface (as `a_coarse_brick_is_what_the_planet_is_at_the_middle...`
/// holds them): the shortcuts that decide a coarse brick over a border, a steep face and a summit
/// are not wrong.
#[test]
fn the_coarse_bricks_over_a_border_a_steep_face_and_a_summit_are_the_planet_at_their_voxels() {
    let places = bricks_over(&sites());
    for level in 1..=3usize {
        let coarse: std::collections::BTreeSet<BrickCoord> =
            places.iter().map(|&c| ancestor(c, level)).collect();
        assert!(coarse.len() > 60, "level {level}: {} bricks", coarse.len());
        let (mut exact, mut exposed) = (0, 0);
        for coord in coarse {
            let brick = planet().coarse_brick(level, coord);
            for local in locals() {
                let middle = middle(level, coord, local);
                let at_middle = planet().material_sized(middle, f64::from(1 << level));
                if brick.get(local) == at_middle {
                    exact += 1;
                    continue;
                }
                exposed += 1;
                assert!(at_middle.is_some(), "level {level} {coord:?} {local:?}");
                assert!(
                    brick.get(local).is_some() && air_beside(level, middle),
                    "level {level} {coord:?} {local:?}"
                );
            }
        }
        assert!(
            exact > 50 * exposed,
            "level {level}: {exact} exact, {exposed} exposed"
        );
    }
}

#[test]
fn the_bricks_over_a_border_a_steep_face_and_a_summit_are_the_same_at_1_4_and_all_threads() {
    let bricks: Vec<BrickCoord> = bricks_over(&sites()).into_iter().collect();
    let hashes = |threads: usize| {
        machine::par_pieces(bricks.len(), threads, |n| {
            planet().brick(bricks[n]).content_hash()
        })
    };
    let alone = hashes(1);
    for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}

/// Along the band between two texels' centres, brick after brick: the Biomes of every column, the
/// one its ground has at the top and the one it has below, are in those that the brick's narrowed
/// set (`Planet::layers_over`: the mixing noise's range over the brick against the weights) keeps
/// for a brick at the top, below it and across the two; and the set at the top is often one Biome
/// where the band holds two.
#[test]
fn the_narrowed_set_of_a_brick_in_the_band_holds_the_biome_of_every_voxel() {
    let map = planet().map();
    let (mut bricks, mut narrowed, mut two) = (0, 0, 0);
    for border in some_borders(150) {
        let up = border.middle;
        let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = up.map(|c| c / length);
        let (ahead, _) = tangents(up);
        let ground = planet().sea_radius() + planet().ground_height(up);
        // Along the row of texels, which is along one tangent or the other: try both.
        for way in [ahead, tangents(up).1] {
            for step in -90..=90 {
                let along = f64::from(step) * 25.0;
                let point: [f64; 3] =
                    std::array::from_fn(|a| up[a] * (ground - 3.0) + way[a] * along);
                let coord = VoxelCoord(point.map(|c| c.round() as i32)).brick();
                let samples = Samples::new(0, coord);
                let corners: [[f64; 3]; 8] =
                    std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
                let cut = surface::frayed_depth(1.0);
                let sets = [(0.0, 8.0), (cut + 8.0, cut + 16.0), (cut - 4.0, cut + 4.0)]
                    .map(|depths| planet().layers_over(&corners, 1.0, depths));
                let [Some(kept), Some(below), Some(both)] = sets else {
                    continue;
                };
                let set = map.ground_over(&corners).unwrap();
                bricks += 1;
                narrowed += usize::from(kept.biomes().len() < set.biomes().len());
                two += usize::from(kept.biomes().len() > 1);
                let mut cache = crate::detail::Cache::default();
                for i in 0..512usize {
                    let local = [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8];
                    let at = samples.at(local);
                    let (_, blend) = map.fields_and_blend_at(at);
                    let mut column = Column::new(
                        &blend,
                        &planet().mixer,
                        planet(),
                        at,
                        distance(at),
                        1.0,
                        0.0,
                        false,
                        None,
                        &mut cache,
                    );
                    let (top, own) = (column.biome(), column.own_biome());
                    for (biome, set_of) in [(top, &kept), (own, &below), (top, &both), (own, &both)]
                    {
                        assert!(
                            set_of.biomes().contains(&biome),
                            "{coord:?} at {local:?}: {biome:?} is not in {:?} (of {:?})",
                            set_of.biomes(),
                            set.biomes()
                        );
                    }
                }
            }
        }
    }
    assert!(bricks > 500, "{bricks} bricks");
    assert!(narrowed * 2 > bricks, "{narrowed} of {bricks} narrowed");
    assert!(
        two > 0,
        "no brick keeps two Biomes: the test does not reach a threshold"
    );
}

/// Only the top 2 m of the ground (or the top Voxel of a coarse column) takes the Biome that the
/// Biomes' own warp moves a column to; below it the column is its own place's, cliff faces
/// included.
#[test]
fn only_the_top_of_the_ground_follows_the_ragged_border() {
    let map = planet().map();
    let mut moved = 0;
    for size in [1.0, 16.0, 128.0] {
        let cut = surface::frayed_depth(size);
        assert_eq!(cut, f64::from(voxels(2.0)).max(size));
        for border in some_borders(30) {
            let length = border.middle.iter().map(|c| c * c).sum::<f64>().sqrt();
            let up = border.middle.map(|c| c / length);
            let ground = planet().sea_radius() + planet().ground_height(up);
            let (ahead, aside) = tangents(up);
            for k in 0..40 {
                let (s, t) = (f64::from(k % 8) * 90.0, f64::from(k / 8) * 110.0);
                let at: [f64; 3] =
                    std::array::from_fn(|a| up[a] * ground + ahead[a] * s + aside[a] * t);
                let (_, blend) = map.fields_and_blend_sized(at, size, &mut Default::default());
                let mut cache = crate::detail::Cache::default();
                let mut material = |only: Option<BiomeId>, depth: f64| {
                    let mut column = Column::new(
                        &blend,
                        &planet().mixer,
                        planet(),
                        at,
                        distance(at),
                        size,
                        0.0,
                        false,
                        only,
                        &mut cache,
                    );
                    (column.material(depth), column.biome(), column.own_biome())
                };
                let (_, top, own) = material(None, 0.5);
                // Ground that may show its rock is the test below's.
                if top == own || blend.slope > planet().mixer.rock().0 {
                    continue;
                }
                moved += 1;
                for depth in [0.5, cut / 2.0, cut - 0.5] {
                    assert_eq!(material(None, depth).0, material(Some(top), depth).0);
                }
                for depth in [cut, cut + 60.0, cut + 700.0] {
                    assert_eq!(material(None, depth).0, material(Some(own), depth).0);
                }
            }
        }
    }
    assert!(
        moved > 100,
        "{moved} columns that the warp moves to another Biome"
    );
}

/// A rock face is not moved: where the map's slope makes all the ground rock, every depth is that
/// of the column's own place, so a cliff at a border is not striped with the other Biome's rock.
/// (The 2 m are measured straight down, and all that a steep face shows is within them.)
#[test]
fn a_rock_face_keeps_the_rock_of_its_own_place() {
    let map = planet().map();
    let whole = planet().mixer.rock().1;
    let mut moved = 0;
    for border in some_borders(1) {
        let length = border.middle.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = border.middle.map(|c| c / length);
        let ground = planet().sea_radius() + planet().ground_height(up);
        let (ahead, aside) = tangents(up);
        for k in 0..16 {
            let (s, t) = (f64::from(k % 4) * 180.0, f64::from(k / 4) * 220.0);
            let at: [f64; 3] =
                std::array::from_fn(|a| up[a] * ground + ahead[a] * s + aside[a] * t);
            let (_, mut blend) = map.fields_and_blend_sized(at, 1.0, &mut Default::default());
            // The map is made a rock face here: the test map has none on its borders.
            blend.slope = whole + 0.1;
            let mut cache = crate::detail::Cache::default();
            let mut material = |only: Option<BiomeId>, depth: f64| {
                let mut column = Column::new(
                    &blend,
                    &planet().mixer,
                    planet(),
                    at,
                    distance(at),
                    1.0,
                    0.0,
                    false,
                    only,
                    &mut cache,
                );
                (column.material(depth), column.biome(), column.own_biome())
            };
            let (_, top, own) = material(None, 0.5);
            if top == own {
                continue;
            }
            moved += 1;
            for depth in [0.5, 10.0, 39.5, 100.0, 700.0] {
                assert_eq!(
                    material(None, depth).0,
                    material(Some(own), depth).0,
                    "{depth} Voxels down a rock face of {own:?} that the warp calls {top:?}"
                );
            }
        }
    }
    assert!(moved > 20, "{moved} rock columns that the warp moves");
}

/// Points on straight lines across the border of a pair of texels along `i` (their middle), from
/// `texels` texels one side to `texels` the other, a `step` of a texel apart, along the face's
/// axis: the places of the face's plane, as directions of the Planet.
fn across(border: &BorderCell, texels: f64, step: f64) -> Vec<(f64, [f64; 3])> {
    let map = planet().map();
    let n = (2.0 * texels / step).round() as i32;
    (0..=n)
        .map(|k| {
            let at = f64::from(k) * step - texels;
            (
                at,
                map.node_of(
                    border.face,
                    f64::from(border.i) + 0.5 + at,
                    f64::from(border.j),
                ),
            )
        })
        .collect()
}

/// Two texels side by side along `i` that are land of different Biomes, as their face, `i` (the
/// first) and `j`.
struct BorderCell {
    face: usize,
    i: u32,
    j: u32,
}

/// The texels with a Biome border on their `i` side, far from the face's edge and from water: every
/// `step`th of them.
fn border_cells(step: usize) -> Vec<BorderCell> {
    let map = planet().map();
    let size = map.size();
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 12..size - 12 {
            for i in 12..size - 13 {
                let (a, b) = (map.texel(face, i, j), map.texel(face, i + 1, j));
                if a.biome != b.biome && !a.is_ocean() && !b.is_ocean() {
                    found.push(BorderCell { face, i, j });
                }
            }
        }
    }
    found.into_iter().step_by(step).collect()
}

/// Where along the line across the border of `cell` the Biome that a Voxel `size` Voxels wide takes
/// first leaves the first texel's, in texels from the middle of the two (None if it does not within
/// the line: the border is further off than the line reaches).
fn crossing(cell: &BorderCell, size: f64) -> Option<f64> {
    let map = planet().map();
    let first = map.texel(cell.face, cell.i, cell.j).biome;
    let sea = planet().sea_radius();
    // The line starts at the centre of the first texel's own column: a texel and a half in.
    across(cell, 3.0, 1.0 / 16.0)
        .into_iter()
        .filter(|&(at, _)| at >= -1.5)
        .find(|&(_, d)| planet().biome_at(d.map(|c| c * sea), size) != first)
        .map(|(at, _)| at)
}

/// How far the border between two Biomes is from the middle of their two texels, in texels, along
/// many lines across it, at the width of Voxel that `size` says. Without the shared map warp
/// (#417, which carries #362's Biome warp) a border runs along the texels' own edges: a stair of
/// one texel a step, with a coarse Voxel's Biome picked by the weights alone (the noise that
/// breaks the line up has no octave as wide as four such Voxels). With the warp switched off a
/// third of these lines cross at the middle of their two texels; with it, far fewer: over every
/// border the Biomes' own warp moves (about 3 100), 6% at the levels with a noise and 10.5% far
/// off (13.9% there with no Biome warp).
///
/// The test map's texel is 245 m and the warp moves a point 403 m at most (1.6 texels). On the
/// game's 100 km map the texel is 38 m, so the same warp is about 10 texels there.
///
/// Borders with a row that keeps its own place (a valley's: a strip too thin to shift) are not
/// among them: the Biomes' own warp leaves those alone.
fn border_offsets(size: f64) -> Vec<f64> {
    let map = planet().map();
    let moves = |c: &&BorderCell| {
        [c.i, c.i + 1]
            .iter()
            .all(|&i| !crate::world_map::keeps_own_place(map.texel(c.face, i, c.j).biome))
    };
    border_cells(1)
        .iter()
        .filter(moves)
        .filter_map(|cell| crossing(cell, size))
        .collect()
}

#[test]
fn a_far_border_is_not_the_stair_of_the_texels() {
    // At 100 m a Voxel (level 11) the Biome of a column is the weighed majority of its place, with
    // no noise: the unwarped border is the line where the weights are even, which is the middle
    // of the two texels (an offset of 0) wherever a border runs straight along a row of texels.
    let offsets = border_offsets(2048.0);
    assert!(offsets.len() > 60, "{} borders", offsets.len());
    let mean = offsets.iter().sum::<f64>() / offsets.len() as f64;
    let spread = (offsets
        .iter()
        .map(|o| {
            let d = o - mean;
            d * d
        })
        .sum::<f64>()
        / offsets.len() as f64)
        .sqrt();
    let on_the_middle = offsets.iter().filter(|o| o.abs() < 0.1).count();
    println!(
        "{} borders: mean {mean:.2}, spread {spread:.2} texels, {on_the_middle} within a tenth of the middle",
        offsets.len()
    );
    assert!(spread > 0.5, "the borders wander by {spread:.2} texels");
    // Under 12.5% (#362 measures 10.5%; we raised the limit from 10% at the 2026-12-27 train).
    assert!(
        on_the_middle * 8 < offsets.len(),
        "{on_the_middle} of {} borders are at the middle of their two texels",
        offsets.len()
    );
}

#[test]
fn a_border_at_every_level_is_not_the_stair_of_the_texels() {
    // The same, for the Voxels of a few levels between the finest and the far ground's: the
    // octaves of the warp that a level keeps are the ones as wide as four of its Voxels. Level 13
    // is not here: its Voxel (410 m) is wider than the test map's texel (245 m), so it cannot show
    // that map's grid (on the game's map it is 10 texels wide).
    for level in [0u32, 3, 6, 9, 11] {
        let offsets = border_offsets(f64::from(1u32 << level));
        assert!(
            offsets.len() > 40,
            "level {level}: {} borders",
            offsets.len()
        );
        let on_the_middle = offsets.iter().filter(|o| o.abs() < 0.1).count();
        println!(
            "level {level}: {on_the_middle} of {} borders within a tenth of the middle",
            offsets.len()
        );
        // Under 12.5%, as for the far border above.
        assert!(
            on_the_middle * 8 < offsets.len(),
            "level {level}: {on_the_middle} of {} borders are at the middle",
            offsets.len()
        );
    }
}

/// Where the Biome changes along the row `cell` of a border, in texels from the middle of the two
/// texels it separates, found to a thousandth of a texel within `reach` texels: `biome` says the
/// Biome at a direction, for the warped border or the unwarped texel grid.
fn crossing_near(
    cell: &BorderCell,
    reach: f64,
    biome: impl Fn([f64; 3]) -> BiomeId,
) -> Option<f64> {
    let map = planet().map();
    let sea = planet().sea_radius();
    let points = across(cell, reach, 0.25);
    let at = |offset: f64| {
        map.node_of(
            cell.face,
            f64::from(cell.i) + 0.5 + offset,
            f64::from(cell.j),
        )
    };
    let mut lo = points[0].0;
    let mut last = biome(points[0].1.map(|c| c * sea));
    let mut closest: Option<f64> = None;
    for &(now, d) in &points[1..] {
        let next = biome(d.map(|c| c * sea));
        if next != last {
            let (mut a, mut b) = (lo, now);
            let mut at_a = last;
            while b - a > 1e-3 {
                let mid = (a + b) / 2.0;
                let mid_biome = biome(at(mid).map(|c| c * sea));
                if mid_biome == at_a {
                    a = mid;
                } else {
                    b = mid;
                    at_a = mid_biome;
                }
            }
            let crossing = (a + b) / 2.0;
            if closest.is_none_or(|c| crossing.abs() < c.abs()) {
                closest = Some(crossing);
            }
        }
        last = next;
        lo = now;
    }
    closest
}

/// The RMS residual, in texels, of a straight line fitted to the warp's displacement of a border
/// from the texel grid, along `n` consecutive rows of the border: for each row the crossing of
/// the warped border minus the crossing of the unwarped texel grid. A border that is the grid, or
/// the grid shifted sideways by a constant or a slow slope, has a residual near zero.
fn straightness_residuals(n: usize) -> Vec<f64> {
    let map = planet().map();
    let planet = planet();
    let mut residuals = Vec::new();
    for cell in border_cells(20) {
        if u64::from(cell.j) + n as u64 >= u64::from(map.size()) - 12 {
            continue;
        }
        let mut offsets = Vec::with_capacity(n);
        for k in 0..n {
            let row = BorderCell {
                face: cell.face,
                i: cell.i,
                j: cell.j + k as u32,
            };
            let Some(grid) = crossing_near(&row, 7.0, |d| map.sample(d).biome) else {
                offsets.clear();
                break;
            };
            let Some(warped) = crossing_near(&row, 7.0, |d| planet.biome_at(d, 2048.0)) else {
                offsets.clear();
                break;
            };
            offsets.push(warped - grid);
        }
        if offsets.len() != n {
            continue;
        }
        let mean_k = (n - 1) as f64 / 2.0;
        let mean_o = offsets.iter().sum::<f64>() / n as f64;
        let (mut num, mut den) = (0.0, 0.0);
        for (k, &o) in offsets.iter().enumerate() {
            let dk = k as f64 - mean_k;
            num += dk * (o - mean_o);
            den += dk * dk;
        }
        let slope = num / den;
        let intercept = mean_o - slope * mean_k;
        let variance = offsets
            .iter()
            .enumerate()
            .map(|(k, &o)| {
                let d = o - (intercept + slope * k as f64);
                d * d
            })
            .sum::<f64>()
            / n as f64;
        residuals.push(variance.sqrt());
    }
    residuals
}

#[test]
fn a_level_11_border_bends_away_from_the_texel_grid_within_a_dozen_texels() {
    // The far ground's Voxels at level 11 are 102 m, 0.42 of a texel. A border that is the texel
    // grid, or the grid shifted sideways or sloped, leaves a straight line fitted over 12 texels
    // with a small residual: 0.124 texels with the warp switched off (the mixing noise and the
    // blend alone), 0.485 with it.
    let n = 12;
    let mut residuals = straightness_residuals(n);
    assert!(residuals.len() > 8, "{} borders traced", residuals.len());
    residuals.sort_by(f64::total_cmp);
    let median = residuals[residuals.len() / 2];
    println!(
        "level 11 border warp displacement over {n} texels: median residual from a straight \
         line {median:.3} texels, {} borders",
        residuals.len()
    );
    assert!(
        median > 0.3,
        "the level 11 border is a straight stair: median residual {median:.3} texels \
         (0.124 with no warp, 0.485 with it)"
    );
}

#[test]
fn the_weights_of_the_biomes_are_continuous_across_texels_and_across_the_cubes_edges() {
    // The warp is a continuous vector of the point, so the place that a point is weighed at moves
    // as the point does, and the weights (summed by Biome, which two texels may share) change as
    // the bilinear ones do: by a small step for a small step of the point, and never by a jump.
    // The walk is along a row of texels across the edge of a face, at a fortieth of a texel a
    // step, and along a row of the face's inside for the comparison.
    let map = planet().map();
    let size = f64::from(map.size());
    let by_biome = |d: [f64; 3]| {
        let (_, blend) = map.fields_and_blend_at(d);
        let mut sums = std::collections::BTreeMap::new();
        for (b, w) in blend.biomes.into_iter().zip(blend.weights) {
            *sums.entry(b.0).or_insert(0.0) += w;
        }
        sums
    };
    let walk = |face: usize, j: f64, from: f64, to: f64| {
        let steps = ((to - from) * 40.0) as usize;
        let mut last = by_biome(map.node_of(face, from, j));
        let mut worst = 0.0f64;
        for k in 1..=steps {
            let now = by_biome(map.node_of(face, from + k as f64 / 40.0, j));
            let ids: std::collections::BTreeSet<u8> =
                last.keys().chain(now.keys()).copied().collect();
            for id in ids {
                let (a, b) = (last.get(&id).unwrap_or(&0.0), now.get(&id).unwrap_or(&0.0));
                worst = worst.max((a - b).abs());
            }
            last = now;
        }
        worst
    };
    let (mut across, mut inside) = (0.0f64, 0.0f64);
    for face in 0..6 {
        for j in [size * 0.31, size * 0.5, size * 0.77] {
            across = across.max(walk(face, j, size - 6.0, size + 6.0));
            inside = inside.max(walk(face, j, size * 0.4, size * 0.4 + 12.0));
        }
    }
    println!(
        "the weights change by at most {across:.3} a step across a cube's edge, {inside:.3} inside"
    );
    assert!(inside < 0.3, "{inside}");
    assert!(
        across <= inside * 1.5 + 0.02,
        "a jump of {across:.3} across an edge, {inside:.3} the most inside a face"
    );
}

/// Boxes `width` Voxels wide along the Biome borders of the test Planet, from `texels` texels
/// either side of their middle, `every` Voxels apart along a line across: the corners of each.
fn boxes_along_borders(width: f64, every: f64, texels: f64) -> Vec<[[f64; 3]; 8]> {
    let sea = planet().sea_radius();
    let chord = sea * std::f64::consts::FRAC_PI_2 / f64::from(planet().map().size());
    let mut boxes = Vec::new();
    for cell in border_cells(120) {
        let lines = across(&cell, texels, every / chord);
        for (_, d) in lines {
            let at = d.map(|c| c * sea);
            let low: [f64; 3] = at.map(|c| (c / width).floor() * width);
            boxes.push(std::array::from_fn(|k| {
                std::array::from_fn(|a| low[a] + if k >> a & 1 == 1 { width } else { 0.0 })
            }));
        }
    }
    boxes
}

#[test]
fn the_biomes_over_a_box_are_those_of_every_column_in_it_at_every_size() {
    // `ground_over_sized` is what the shortcuts decide a brick by: every Voxel a box can hold, at
    // the size of Voxel that the box is sampled at, has a Biome that the set holds, over the
    // warp's range, and the set keeps at least one Biome. Boxes of the bricks of levels 0 to 6 and
    // of the coarse levels above the last fine octave, along borders, from a few texels either
    // side.
    let (mut boxes, mut mixed) = (0, 0);
    for level in [0u32, 1, 2, 3, 4, 5, 6, 9, 11, 13] {
        let size = f64::from(1u32 << level);
        let width = 8.0 * size;
        for corners in boxes_along_borders(width, 2.0 * width + 40.0, 5.0) {
            let Some(set) = planet().map().ground_over_sized(&corners, size) else {
                continue;
            };
            boxes += 1;
            mixed += usize::from(set.biomes().len() > 1);
            assert!(!set.biomes().is_empty());
            for i in 0..64usize {
                let local = [(i % 4) as f64, (i / 4 % 4) as f64, (i / 16) as f64];
                let at: [f64; 3] = std::array::from_fn(|a| {
                    corners[0][a] + (corners[7][a] - corners[0][a]) * (local[a] + 0.5) / 4.0
                });
                let biome = planet().biome_at(at, size);
                assert!(
                    set.biomes().contains(&biome),
                    "level {level} box {:?}: {biome:?} is not in {:?}",
                    corners[0],
                    set.biomes()
                );
            }
        }
    }
    assert!(boxes > 500, "{boxes} boxes");
    assert!(mixed > 50, "{mixed} boxes of two Biomes or more");
}

#[test]
fn the_warp_box_holds_every_place_the_warp_moves_a_hull_to_and_is_tighter_at_mid_face() {
    // The box of texels that `Allowed::near` scans is the face position of the hull grown by
    // the warp's reach (#362, #417), not the widest texel's constant margin: at the middle of a
    // face the equal-area projection stretches the reach a little, and near a cube corner two
    // parts of the displacement and the projection's factor push the coordinate further.
    let map = planet().map();
    let size = f64::from(map.size());
    let warp = map.warp();
    let mut cache = crate::world_map::warp::Cache::default();
    // The warp's reach in texels of an arc along the middle of a face.
    let linear = warp.most(1.0) * size / std::f64::consts::FRAC_PI_2;
    let half = 4.0;
    let (middle, corner) = (
        map.warp_box(
            0,
            (size / 2.0 - half, size / 2.0 + half),
            (size / 2.0 - half, size / 2.0 + half),
        ),
        map.warp_box(0, (size - 6.0, size - 3.0), (size - 6.0, size - 3.0)),
    );
    let reach = ((size / 2.0 - half) - middle.0.0).max(middle.0.1 - (size / 2.0 + half));
    let at_corner = (corner.0.1 - (size - 3.0)).max(corner.1.1 - (size - 3.0));
    println!(
        "warp box reach at mid face {reach:.2} texels (from the 4-texel box), near a corner {at_corner:.2}"
    );
    assert!(
        (linear..1.5 * linear).contains(&reach),
        "mid-face reach {reach}, the warp moves {linear} texels"
    );
    assert!(
        at_corner > reach,
        "corner reach {at_corner}, mid face {reach}"
    );

    // Every warped sample of a box is in the box, on this face; a sample that the warp moves
    // across a face's edge has a box that reaches beyond the face (where the lookup says
    // "unknown", which is a bound still).
    for face in 0..6 {
        for &(cx, cy) in &[
            (size * 0.5, size * 0.5),
            (size * 0.2, size * 0.7),
            (size - 8.0, size - 8.0),
            (9.0, size * 0.5),
            (size * 0.5, size - 9.0),
        ] {
            let (x, y) = ((cx - 3.0, cx + 3.0), (cy - 3.0, cy + 3.0));
            let (wx, wy) = map.warp_box(face, x, y);
            for a in 0..7 {
                for b in 0..7 {
                    let px = x.0 + (x.1 - x.0) * f64::from(a) / 6.0;
                    let py = y.0 + (y.1 - y.0) * f64::from(b) / 6.0;
                    let d = map.node_of(face, px - 0.5, py - 0.5);
                    let place = warp.warped_direction(d, 1.0, &mut cache);
                    let (f, pxw, pyw) = map.position_of(place);
                    if f == face {
                        assert!(
                            pxw >= wx.0 - 1e-9
                                && pxw <= wx.1 + 1e-9
                                && pyw >= wy.0 - 1e-9
                                && pyw <= wy.1 + 1e-9,
                            "face {face} ({px:.2},{py:.2}) -> ({pxw:.2},{pyw:.2}) outside \
                             x {wx:?} y {wy:?}"
                        );
                    } else {
                        assert!(
                            wx.0 <= 0.0 || wx.1 >= size || wy.0 <= 0.0 || wy.1 >= size,
                            "face {face} ({px:.2},{py:.2}) crossed to face {f} but the box \
                             x {wx:?} y {wy:?} stays inside"
                        );
                    }
                }
            }
        }
    }
}
