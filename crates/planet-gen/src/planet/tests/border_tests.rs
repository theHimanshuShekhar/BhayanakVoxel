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
                let (_, blend) = map.fields_and_blend_at(d);
                let tops: Vec<Option<Material>> = blend
                    .biomes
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
                    || blend.biomes.iter().any(|&id| {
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
        let (_, blend) = planet().map().fields_and_blend_at(border.middle);
        // At levels 3 and 4 a coarse Voxel's middle can be below the surface layer (its surface
        // is 8 to 20 Voxels thick), so any layer of one of the Biomes there is enough; the
        // material must be one of the Biomes the blend holds and of no other.
        let layers: Vec<Option<Material>> = blend
            .biomes
            .iter()
            .flat_map(|&id| table.get(id).strata.iter().map(|&(_, m)| Some(m)))
            .collect();
        for level in 1..=4 {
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
    for threads in [4, machine::threads(), 3 * machine::threads()] {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}

/// Along the band between two texels' centres, brick after brick: the Biome of every Voxel is
/// one of those that the brick's narrowed set (`Planet::layers_over`: the mixing noise's range over
/// the brick against the weights) keeps, and the set is often one Biome where the band holds two.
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
                let Some(kept) = planet().layers_over(&corners, 1.0) else {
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
                    let biome = column.biome();
                    assert!(
                        kept.biomes().contains(&biome),
                        "{coord:?} at {local:?}: {biome:?} is not in {:?} (of {:?})",
                        kept.biomes(),
                        set.biomes()
                    );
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
