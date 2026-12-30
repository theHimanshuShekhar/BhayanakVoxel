//! Layered rock (#418): the colour bands of canyon country and badlands follow the beds' layers
//! by the layer coordinate `w` (height above the sea less the Province's dipping plane), not by
//! depth below the ground, so a band runs level across a wall and a hard cliff takes the hard
//! Material. These tests check the ground and the steps on a wall and a badlands slope, the
//! shortcuts and the border fade against working out every Voxel, and the same bricks at any
//! thread count.

use super::*;
use crate::provinces::ProvinceKind;
use crate::strata::Bed;

/// Every depth a brick can be at, so its Biomes are all that any column of it can take.
const EVERY_DEPTH: (f64, f64) = (0.0, f64::INFINITY);

/// A direction in the test Planet's canyon country: a wall between mesas, with hard risers and
/// soft benches, in a Biome with bands, inside its Province.
const CANYON_WALL: [f64; 3] = [
    0.111_722_555_416_653_93,
    -0.992_322_146_804_880_4,
    0.053_054_948_607_324_1,
];
/// A direction on a badlands slope with stepped layers, inside its Province.
const BADLANDS_SLOPE: [f64; 3] = [
    -0.146_681_410_693_803_53,
    0.794_852_793_566_315_3,
    0.588_806_929_575_986_1,
];
/// A second badlands place, on another slope.
const BADLANDS_SLOPE_1: [f64; 3] = [
    -0.030_014_511_740_504_575,
    0.847_473_874_556_755_7,
    0.529_987_887_624_556_4,
];
/// A place in canyon country with a mixture of Biomes, all with bands.
const CANYON_MID: [f64; 3] = [
    0.432_725_357_155_084_9,
    0.195_479_857_514_226,
    -0.880_077_491_236_551_3,
];
/// A place just inside canyon country, near a border with Karst towers (inside about 0.55).
const PROVINCE_BORDER: [f64; 3] = [
    0.503_042_913_762_851_4,
    0.860_862_493_860_463_8,
    -0.076_574_105_135_636_74,
];
/// A place near a Province border where the border fade noise crosses the inside share (probe:
/// fade 0.5237 against inside 0.5237), so layered rock turns on and off across nearby boxes.
const FADE_BORDER: [f64; 3] = [
    0.502_324_056_945_128_7,
    0.861_234_736_000_754_7,
    -0.077_105_585_529_825_78,
];
/// A border between Sandy beach and Savanna inside canyon country, both with bands.
const BIOME_BORDER: [f64; 3] = [
    0.893_186_561_721_256_7,
    0.432_787_159_232_460_1,
    -0.122_118_961_525_461_14,
];
/// A place in coastal ranges (a Province without the beds' bands) whose Biome has bands.
const UNBANDED_PROVINCE: [f64; 3] = [
    -0.850_065_108_719_342_7,
    0.520_489_486_272_604_9,
    -0.080_498_482_082_904_8,
];

fn unit(v: [f64; 3]) -> [f64; 3] {
    let l = distance(v);
    v.map(|c| c / l)
}

/// The direction `s` metres along the wall or slope from `base` (the first tangent, sampled at
/// the ground there), as the probes walked it.
fn slide(planet: &Planet, base: [f64; 3], s_m: f64) -> [f64; 3] {
    let base = unit(base);
    let (ahead, _) = tangents(base);
    let radius = planet.sea_radius() + planet.ground_height(base);
    let p: [f64; 3] = std::array::from_fn(|a| base[a] * radius + ahead[a] * s_m * VOXELS_PER_METRE);
    unit(p)
}

/// What the beds' layers say at a point, as [`surface::Column::layered`] decides it: the bed's
/// site and layer in `w`, the Biome there, and the band Material if the Biome has bands. `None`
/// when the Province has no bands, the layers are too thin for the Voxel, or the point is in a
/// border where the fade noise is at or above the inside share.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ExactLayer {
    site: usize,
    pair: i32,
    hard: bool,
    biome: BiomeId,
    material: Option<Material>,
}

fn band_material(bed: &Bed, pair: i32, hard: bool, biome: BiomeId) -> Option<Material> {
    let bands = &biomes::table().get(biome).bands;
    if bands.is_empty() {
        return None;
    }
    let pick = bed.band_pick(pair, bands.len());
    let (hard_m, soft_m) = bands[pick];
    Some(if hard { hard_m } else { soft_m })
}

/// The Biome whose ground is at `radius` in the direction `up`, as the generator picks it: a
/// column's own below its top 2 m, and all the way down where it shows rock (#362).
fn biome_of_the_ground_at(planet: &Planet, up: [f64; 3], radius: f64, size: f64) -> BiomeId {
    let at = up.map(|c| c * radius);
    let mut cache = detail::Cache::default();
    let (fields, blend) = planet.map.fields_and_blend_sized(at, size, &mut cache.warp);
    let (relief, steepening) = planet.relief_and_steepening(up, 1.0, fields, size, &mut cache);
    let depth = planet.sea_radius() + fields.elevation + relief.offset - radius;
    let mut column = surface::Column::new(
        &blend,
        &planet.mixer,
        planet,
        at,
        radius,
        size,
        0.0,
        false,
        None,
        &mut cache,
    );
    column.steepening = steepening;
    column.biome_at_depth(depth)
}

fn exact_layer(planet: &Planet, up: [f64; 3], radius: f64, size: f64) -> Option<ExactLayer> {
    let at = up.map(|c| c * radius);
    let mut cache = detail::Cache::default();
    let place = planet.strata.place(&planet.map, up, &mut cache.strata);
    let bed = planet.strata.bed(place.site);
    if !planet.strata.bands_visible(size) || !bed.bands || !bed.layers_visible(size) {
        return None;
    }
    if place.inside < 1.0 {
        let fade = planet.mixer.fade(at, radius, size, &mut cache.fade);
        if fade >= place.inside {
            return None;
        }
    }
    let w = (radius - planet.sea_radius()) - bed.plane(up);
    let (pair, hard) = bed.layer(w);
    let biome = biome_of_the_ground_at(planet, up, radius, size);
    Some(ExactLayer {
        site: place.site,
        pair,
        hard,
        biome,
        material: band_material(bed, pair, hard, biome),
    })
}

/// The height above the sea the ground would have at `up` without the beds' step, and the map's
/// `rough` there: the map's elevation plus the detail, before [`Strata::shift`].
fn unstepped_height(planet: &Planet, up: [f64; 3]) -> (f64, f64) {
    let mut cache = detail::Cache::for_brick(1.0);
    let fields = planet.map.fields_at_sized(up, 1.0, &mut cache.warp);
    let raw = fields.elevation
        + planet
            .detail
            .height(&planet.map, up, 1.0, fields, 1.0, &mut cache);
    (raw, fields.rough)
}

/// The Material of a Biome's strata at `depth` Voxels below the ground, the old rule by depth.
fn depth_material(row: &biomes::Biome, depth: f64) -> Material {
    row.strata
        .iter()
        .find(|&&(end, _)| depth < f64::from(end))
        .map_or(DEEP_ROCK, |&(_, material)| material)
}

/// The samples of a brick at `coord` of mip `level`, its corners.
fn corners_of(level: usize, coord: BrickCoord) -> [[f64; 3]; 8] {
    let samples = Samples::new(level, coord);
    std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]))
}

#[test]
fn the_rock_bands_follow_the_steps_on_a_canyon_wall_and_a_badlands_slope() {
    let planet = terrain_planet();
    let map = planet.map();
    let sea = planet.sea_radius();
    let table = biomes::table();
    for (name, base, kind, from, to) in [
        (
            "canyon wall",
            CANYON_WALL,
            ProvinceKind::CanyonCountry,
            -55.0,
            50.0,
        ),
        (
            "badlands slope",
            BADLANDS_SLOPE,
            ProvinceKind::Badlands,
            -55.0,
            35.0,
        ),
    ] {
        let base = unit(base);
        assert_eq!(map.provinces().sample(base).kind, kind);
        let mut samples = Vec::new();
        let mut shift_checked = 0;
        let n = ((to - from) * 2.0) as i32;
        for k in 0..=n {
            let s = from + f64::from(k) * 0.5;
            let up = slide(planet, base, s);
            let gh = planet.ground_height(up);
            let (raw, rough) = unstepped_height(planet, up);
            if Near::build(map, &[up], 1.0).is_none() {
                let mut cache = detail::Cache::default();
                let shift = planet
                    .strata
                    .shift(map, up, rough, raw, 1.0, &mut cache.strata);
                assert!(
                    (gh - (raw + shift)).abs() < 1e-6,
                    "{name} at {s} m: {gh} against {} of raw {raw}",
                    raw + shift
                );
                shift_checked += 1;
            }
            let exact = exact_layer(planet, up, sea + gh, 1.0);
            samples.push((s, raw, gh, exact));
        }
        assert!(
            shift_checked > 50,
            "{name}: only {shift_checked} checked the step"
        );

        // The ground's rise over a small walk against the rise without the step: hard layers
        // are the risers (steeper than the ground without them) and soft layers the benches.
        let (mut hard_count, mut soft_count) = (0, 0);
        let (mut hard_max, mut soft_max) = (0.0f64, 0.0f64);
        for pair in samples.windows(2) {
            let (s1, raw1, gh1, e1) = pair[0];
            let (s2, raw2, gh2, e2) = pair[1];
            let (Some(a), Some(b)) = (e1, e2) else {
                continue;
            };
            if (a.site, a.pair, a.hard) != (b.site, b.pair, b.hard) {
                continue;
            }
            let s = (s1 + s2) / 2.0;
            let up = slide(planet, base, s);
            let gh_mid = planet.ground_height(up);
            let Some(mid) = exact_layer(planet, up, sea + gh_mid, 1.0) else {
                continue;
            };
            if (mid.site, mid.pair, mid.hard) != (a.site, a.pair, a.hard) {
                continue;
            }
            if Near::build(map, &[up], 1.0).is_some() {
                continue;
            }
            let (dr, dh) = (raw2 - raw1, gh2 - gh1);
            if dr.abs() < 1.0 {
                continue;
            }
            let ratio = dh / dr;
            if mid.hard {
                hard_count += 1;
                hard_max = hard_max.max(ratio);
            } else {
                soft_count += 1;
                soft_max = soft_max.max(ratio);
            }
        }
        assert!(
            hard_count >= 3 && soft_count >= 20,
            "{name}: {hard_count} hard and {soft_count} soft spans"
        );
        assert!(
            hard_max > 2.0 && soft_max < 1.0 && hard_max > 2.0 * soft_max,
            "{name}: hard spans steepest {hard_max:.3}, soft spans steepest {soft_max:.3}"
        );

        // Below the subsoil the rock of the ground is the layer's Material at `w`, and at least
        // some of it is not what the Biome's strata by depth would give.
        let (mut checks, mut differs_from_depth) = (0, 0);
        for &(s, _, gh, exact) in samples.iter().step_by(5) {
            let Some(e) = exact else { continue };
            let row = table.get(e.biome);
            if row.bands.is_empty() {
                continue;
            }
            let sub = f64::from(row.strata[1].0);
            let deep = f64::from(STRATA_DEPTH);
            for frac in [0.1, 0.35, 0.65, 0.9] {
                let up = slide(planet, base, s);
                let depth = sub + (deep - sub) * frac;
                let radius = sea + gh - depth;
                let Some(depth_exact) = exact_layer(planet, up, radius, 1.0) else {
                    continue;
                };
                let Some(material) = depth_exact.material else {
                    continue;
                };
                let actual = planet.terrain_sized(up.map(|c| c * radius), 1.0);
                assert_eq!(
                    actual,
                    Some(material),
                    "{name} at {s} m, depth {depth} Voxels: {actual:?} against {material:?}"
                );
                if depth_material(table.get(depth_exact.biome), depth) != material {
                    differs_from_depth += 1;
                }
                checks += 1;
            }
        }
        assert!(
            checks > 50 && differs_from_depth > 10,
            "{name}: {checks} checks, {differs_from_depth} differ from the depth strata"
        );
    }
}

/// The places on the test Planet the tests over layered rock take bricks from.
fn places(planet: &Planet) -> Vec<[f64; 3]> {
    vec![
        slide(planet, CANYON_WALL, 0.0),
        slide(planet, CANYON_WALL, -55.0),
        unit(CANYON_MID),
        unit(BADLANDS_SLOPE),
        unit(BADLANDS_SLOPE_1),
        unit(PROVINCE_BORDER),
        unit(FADE_BORDER),
        unit(BIOME_BORDER),
        unit(UNBANDED_PROVINCE),
    ]
}

/// The level-0 bricks over the columns of `directions` from above the ground down through the
/// strata and the beds' layers, at a few nearby offsets so bricks lie across layer boundaries.
fn bricks_over(planet: &Planet, directions: &[[f64; 3]]) -> std::collections::BTreeSet<BrickCoord> {
    let mut bricks = std::collections::BTreeSet::new();
    for &direction in directions {
        let up = unit(direction);
        let (ahead, aside) = tangents(up);
        let ground = planet.sea_radius() + planet.ground_height(up);
        for depth in [
            -16.0, 0.0, 37.0, 113.0, 197.0, 311.0, 419.0, 523.0, 641.0, 739.0, 853.0, 937.0,
        ] {
            for (s, t) in [(0.0, 0.0), (5.0, 0.0), (0.0, -6.0), (-7.0, 9.0)] {
                let radius = ground - depth;
                let point: [f64; 3] =
                    std::array::from_fn(|a| up[a] * radius + ahead[a] * s + aside[a] * t);
                bricks.insert(VoxelCoord(point.map(|c| c.round() as i32)).brick());
            }
        }
    }
    bricks
}

#[test]
fn the_shortcuts_for_layered_rock_give_the_voxels() {
    let planet = terrain_planet();
    let bricks = bricks_over(planet, &places(planet));
    assert!(bricks.len() > 150, "{} bricks", bricks.len());
    let (mut possible, mut certain, mut with_material, mut uniform) = (0, 0, 0, 0);
    for &coord in &bricks {
        let corners = corners_of(0, coord);
        if let Some(layers) = planet.brick_layers(&corners, 1.0, EVERY_DEPTH) {
            let layered = layers.layered;
            possible += usize::from(layered.possible);
            certain += usize::from(layered.certain);
            if let Some(material) = layered.material {
                with_material += 1;
                let brick = planet.terrain(0, coord);
                if brick.is_uniform() && brick.get([0; 3]) == Some(material) {
                    uniform += 1;
                }
            }
        }
    }
    assert!(possible > 20, "{possible} bricks can take the bands");
    assert!(certain > 5, "{certain} bricks certainly take the bands");
    assert!(
        with_material > 5,
        "{with_material} bricks know one band Material"
    );
    assert!(uniform > 0, "no brick took a whole-brick layered shortcut");
    for &coord in &bricks {
        assert_brick_is_its_voxels(planet, coord);
    }

    // The coarse bricks of levels 1 to 10 are the exact ground at the middle of their Voxels,
    // but for the exposed surface Voxel (as the other coarse tests hold), including the levels
    // where the layers are too thin and the strata fall back to depth.
    for level in 1..=10 {
        let size = f64::from(1u32 << level);
        let coarse: std::collections::BTreeSet<BrickCoord> =
            bricks.iter().map(|&c| ancestor(c, level)).collect();
        let (mut exact, mut exposed) = (0, 0);
        let (mut layered_possible, mut layered_material) = (0, 0);
        for &coord in &coarse {
            let corners = corners_of(level, coord);
            if let Some(layers) = planet.brick_layers(&corners, size, EVERY_DEPTH) {
                layered_possible += usize::from(layers.layered.possible);
                layered_material += usize::from(layers.layered.material.is_some());
            }
            let brick = planet.terrain(level, coord);
            for local in locals() {
                let middle = middle(level, coord, local);
                let at_middle = planet.terrain_sized(middle, size);
                if brick.get(local) == at_middle {
                    exact += 1;
                    continue;
                }
                exposed += 1;
                assert!(
                    at_middle.is_some(),
                    "level {level} {coord:?} {local:?}: {at_middle:?} is air"
                );
                assert!(
                    brick.get(local).is_some() && air_beside(level, middle),
                    "level {level} {coord:?} {local:?}: {:?} against {at_middle:?} not exposed",
                    brick.get(local)
                );
            }
        }
        assert!(exact > 0, "level {level}: no exact Voxels");
        if level <= 5 {
            assert!(
                layered_possible > 0 && layered_material > 0,
                "level {level}: {layered_possible} possible, {layered_material} one Material"
            );
        }
        if level >= 8 {
            assert_eq!(
                layered_possible, 0,
                "level {level}: layers are thinner than the Voxels, so no bands"
            );
        }
        let _ = exposed;
    }
}

#[test]
fn the_layered_bricks_are_the_same_at_1_4_and_all_threads() {
    let planet = terrain_planet();
    let bricks = bricks_over(planet, &places(planet));
    let mut all: Vec<(usize, BrickCoord)> = bricks.iter().map(|&c| (0, c)).collect();
    for level in 1..=10 {
        let coarse: std::collections::BTreeSet<BrickCoord> =
            bricks.iter().map(|&c| ancestor(c, level)).collect();
        all.extend(coarse.into_iter().map(|c| (level, c)));
    }
    all.sort_unstable();
    all.dedup();
    assert!(all.len() > 400, "{} bricks", all.len());
    let hashes = |threads: usize| {
        machine::par_pieces(all.len(), threads, |n| {
            let (level, coord) = all[n];
            if level == 0 {
                planet.brick(coord).content_hash()
            } else {
                planet.coarse_brick(level, coord).content_hash()
            }
        })
    };
    let alone = hashes(1);
    for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}

/// A small reproducible generator for the test's sample points in a box (not the generator's
/// hash: only a test).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

#[test]
fn layered_over_bounds_every_point_of_a_box_and_asks_for_the_fade_when_it_matters() {
    let planet = terrain_planet();
    let map = planet.map();
    let bricks = bricks_over(planet, &places(planet));
    let mut coords: Vec<(usize, BrickCoord)> = bricks.iter().map(|&c| (0, c)).collect();
    for level in [1usize, 3, 5, 7, 9] {
        for &c in bricks.iter().step_by(3) {
            coords.push((level, ancestor(c, level)));
        }
    }
    coords.sort_unstable();
    coords.dedup();
    let mut rng = Lcg(0x0418_1dba_1745);
    let (mut checked, mut possible, mut certain, mut one) = (0, 0, 0, 0);
    let (mut asked, mut unasked, mut inside_banded) = (0, 0, 0);
    let (mut border_on, mut border_off) = (0, 0);
    for (level, coord) in coords {
        let samples = Samples::new(level, coord);
        let corners = std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        let size = samples.size;
        let (fade_lo, fade_hi) = planet.mixer.fade_range(&corners, size);
        let calls = std::cell::Cell::new(0);
        let over = planet.strata.layered_over(
            map,
            &corners,
            size,
            || {
                calls.set(calls.get() + 1);
                (fade_lo, fade_hi)
            },
            &mut strata::Cache::default(),
        );
        assert!(
            calls.get() <= 1,
            "{level} {coord:?}: {} fade calls",
            calls.get()
        );
        assert!(
            !over.certain || over.possible,
            "{level} {coord:?}: {over:?}"
        );
        possible += usize::from(over.possible);
        certain += usize::from(over.certain);
        one += usize::from(over.one.is_some());
        if calls.get() == 1 {
            asked += 1;
        } else {
            unasked += 1;
        }
        let mut all_inside = true;
        for &p in &corners {
            let up = unit(p);
            let mut cache = detail::Cache::default();
            if planet.strata.place(map, up, &mut cache.strata).inside < 1.0 {
                all_inside = false;
            }
        }
        if all_inside && over.possible {
            assert_eq!(
                calls.get(),
                0,
                "{level} {coord:?}: fade asked inside a Province"
            );
            inside_banded += 1;
        }
        let low: [f64; 3] =
            std::array::from_fn(|a| corners.iter().map(|c| c[a]).fold(f64::INFINITY, f64::min));
        let high: [f64; 3] = std::array::from_fn(|a| {
            corners
                .iter()
                .map(|c| c[a])
                .fold(f64::NEG_INFINITY, f64::max)
        });
        let mut points: Vec<[f64; 3]> = corners.to_vec();
        for _ in 0..10 {
            points.push(std::array::from_fn(|a| {
                low[a] + (high[a] - low[a]) * rng.next()
            }));
        }
        for p in points {
            let up = unit(p);
            let radius = distance(p);
            let state = exact_layer(planet, up, radius, size);
            let mut cache = detail::Cache::default();
            let fade = planet.mixer.fade(p, radius, size, &mut cache.fade);
            assert!(
                fade_lo <= fade && fade <= fade_hi,
                "{level} {coord:?}: fade {fade} outside {fade_lo}..{fade_hi}"
            );
            if !over.possible {
                assert!(
                    state.is_none(),
                    "{level} {coord:?}: {up:?} takes bands though none possible"
                );
            }
            if over.certain {
                assert!(
                    state.is_some(),
                    "{level} {coord:?}: {up:?} misses bands though certain"
                );
            }
            if let Some(one) = over.one
                && let Some(state) = state
            {
                assert_eq!(
                    (state.site, state.pair, state.hard),
                    one,
                    "{level} {coord:?}: {up:?} is not the one layer {one:?}"
                );
            }
            let mut cache = detail::Cache::default();
            let place = planet.strata.place(map, up, &mut cache.strata);
            if place.inside > 0.0 && place.inside < 1.0 {
                if state.is_some() {
                    border_on += 1;
                } else {
                    border_off += 1;
                }
            }
            checked += 1;
        }
    }
    assert!(checked > 1000, "{checked} points checked");
    assert!(
        possible > 20 && certain > 5 && one > 5,
        "{possible} {certain} {one}"
    );
    assert!(asked > 0 && unasked > 0, "{asked} asked, {unasked} not");
    assert!(
        inside_banded > 0,
        "no box wholly inside a Province with bands"
    );
    assert!(
        border_on > 0 && border_off > 0,
        "no border fade seen: {border_on} on, {border_off} off"
    );
}

#[test]
fn provinces_and_biomes_without_bands_keep_the_depth_strata() {
    let planet = terrain_planet();
    let map = planet.map();
    let sea = planet.sea_radius();
    let table = biomes::table();

    // A Province whose row does not take the beds' bands: no layered rock anywhere.
    let up = unit(UNBANDED_PROVINCE);
    let gh = planet.ground_height(up);
    let mut cache = detail::Cache::default();
    let place = planet.strata.place(map, up, &mut cache.strata);
    assert_eq!(
        map.provinces().sites()[place.site].kind,
        ProvinceKind::CoastalRanges
    );
    assert!(!planet.strata.bed(place.site).bands);
    let biome = planet.biome_at(up.map(|c| c * (sea + gh)), 1.0);
    let row = table.get(biome);
    assert!(
        !row.bands.is_empty(),
        "the Biome has bands, so the Province is the test"
    );
    let sub = f64::from(row.strata[1].0);
    for depth in [sub + 1.0, 180.0, 400.0, 700.0, 930.0] {
        let radius = sea + gh - depth;
        assert_eq!(exact_layer(planet, up, radius, 1.0), None);
        let at = up.map(|c| c * radius);
        assert_eq!(
            planet.terrain_sized(at, 1.0),
            Some(depth_material(row, depth)),
            "depth {depth}"
        );
    }
    let dirs = [up];
    for coord in bricks_over(planet, &dirs) {
        let corners = corners_of(0, coord);
        if let Some(layers) = planet.brick_layers(&corners, 1.0, EVERY_DEPTH) {
            assert!(!layers.layered.possible, "{coord:?}");
        }
    }

    // A Biome without bands inside canyon country (Glacial peaks on the wall): the bed has bands
    // but this Biome keeps its depth strata. Below the top 2 m the ground is the column's own
    // Biome's (#362); the place is the map's first in canyon country where that one has no bands.
    let top = surface::frayed_depth(1.0);
    let without_bands = |up: [f64; 3]| {
        let radius = sea + planet.ground_height(up) - top;
        let biome = biome_of_the_ground_at(planet, up, radius, 1.0);
        table.get(biome).bands.is_empty()
    };
    let size = map.size();
    let wall = (0..6)
        .flat_map(|f| (0..size).flat_map(move |j| (0..size).map(move |i| (f, i, j))))
        .filter(|&(f, i, j)| {
            let texel = map.texel(f, i, j);
            texel.elevation > 8 && table.get(texel.biome).bands.is_empty()
        })
        .map(|(f, i, j)| map.texel_direction(f, i, j))
        .filter(|&up| map.provinces().sample(up).kind == ProvinceKind::CanyonCountry)
        // Dry land with no water or ice near, so the strata are what the ground holds.
        .filter(|&up| Near::build(map, &[up], 1.0).is_none())
        .filter(|&up| map.fields_at(up).ice <= planet.ground_height(up))
        .find(|&up| {
            let radius = sea + planet.ground_height(up) - 400.0;
            without_bands(up) && exact_layer(planet, up, radius, 1.0).is_some()
        })
        .expect("a Biome without bands in canyon country");
    let gh = planet.ground_height(wall);
    let mut cache = detail::Cache::default();
    let place = planet.strata.place(map, wall, &mut cache.strata);
    assert_eq!(
        map.provinces().sites()[place.site].kind,
        ProvinceKind::CanyonCountry
    );
    let bed = planet.strata.bed(place.site);
    assert!(bed.bands);
    let biome = biome_of_the_ground_at(planet, wall, sea + gh - top, 1.0);
    let row = table.get(biome);
    assert!(row.bands.is_empty(), "{} has bands", row.name);
    let sub = f64::from(row.strata[1].0);
    for depth in [(sub + 1.0).max(top), 180.0, 400.0, 700.0, 930.0] {
        let radius = sea + gh - depth;
        let exact = exact_layer(planet, wall, radius, 1.0).expect("the bed has bands here");
        assert_eq!(exact.material, None, "the Biome has no bands");
        let at = wall.map(|c| c * radius);
        assert_eq!(
            planet.terrain_sized(at, 1.0),
            Some(depth_material(row, depth)),
            "depth {depth}"
        );
    }
}

#[test]
fn one_layer_in_and_from_over_keep_layered_rock_right_and_cheap() {
    use crate::strata::LayerOver;
    use surface::{Cover, Layered, one_layer_in};

    let planet = terrain_planet();
    let table = biomes::table();
    let snow = table.find("Snowy plains").unwrap();
    let row = table.get(snow);
    assert!(!row.bands.is_empty());
    let sub = f64::from(row.strata[1].0);
    let deep = f64::from(STRATA_DEPTH);
    let band = row.bands[0].0;
    let cover = |layered: Layered, biomes: &'static [BiomeId]| Cover {
        biomes,
        top: 0.0,
        layered,
    };
    let one = Layered {
        possible: true,
        certain: true,
        material: Some(band),
    };
    let snow_only: &'static [BiomeId] = Box::leak(Box::new([snow]));
    // Below the subsoil everything is one layered Material, even across the old strata.
    assert_eq!(
        one_layer_in(cover(one, snow_only), sub + 1.0, deep - 1.0),
        Some(band)
    );
    // Above the subsoil the depth strata decide: a span wholly in the subsoil is the subsoil's
    // Material only when it equals the layered one.
    let shallow = sub - 10.0;
    let depth_one = one_layer_in(cover(one, snow_only), shallow, sub + 20.0);
    if row.subsoil == band {
        assert_eq!(depth_one, Some(band));
    } else {
        assert_eq!(depth_one, None);
    }
    // Deep rock is below every Biome's strata and the beds' layers.
    assert_eq!(
        one_layer_in(cover(one, snow_only), deep, deep + 40.0),
        Some(DEEP_ROCK)
    );
    assert_eq!(
        one_layer_in(cover(one, snow_only), deep - 1.0, deep + 40.0),
        None
    );
    // Without certainty, the depth strata below the subsoil must agree too.
    let unsure = Layered {
        possible: true,
        certain: false,
        material: Some(band),
    };
    assert!(one_layer_in(cover(unsure, snow_only), sub + 1.0, deep - 1.0).is_none());
    // Without the layers, the depth strata decide as before: a span inside one stratum is its
    // Material, and one across a boundary is not.
    let none = Layered::NONE;
    let from = sub + 10.0;
    let to = sub + 30.0;
    assert_eq!(
        one_layer_in(cover(none, snow_only), from, to),
        Some(depth_material(row, (from + to) / 2.0))
    );
    assert_eq!(one_layer_in(cover(none, snow_only), from, deep - 1.0), None);

    // `Layered::from_over` takes the band Material of every candidate Biome that has bands, and
    // gives none if two disagree.
    let wall = slide(planet, CANYON_WALL, 0.0);
    let mut cache = detail::Cache::default();
    let place = planet.strata.place(&planet.map, wall, &mut cache.strata);
    let bed = planet.strata.bed(place.site);
    assert!(bed.bands);
    let (pair, hard) = bed.layer(0.0);
    let over = LayerOver {
        possible: true,
        certain: true,
        one: Some((place.site, pair, hard)),
    };
    let expected = band_material(bed, pair, hard, snow);
    assert!(expected.is_some());
    let only = Layered::from_over(&over, &planet.strata, &[snow]);
    assert_eq!(only.material, expected);
    assert_eq!((only.possible, only.certain), (true, true));
    let empty = table.find("Glacial peaks").unwrap();
    let with_empty = Layered::from_over(&over, &planet.strata, &[snow, empty]);
    assert_eq!(with_empty.material, expected);
    let disagree = table.ids().into_iter().find(|&id| {
        !table.get(id).bands.is_empty()
            && band_material(bed, pair, hard, id).is_some_and(|m| Some(m) != expected)
    });
    assert!(
        disagree.is_some(),
        "no Biome with a different band Material"
    );
    let mixed = Layered::from_over(&over, &planet.strata, &[snow, disagree.unwrap()]);
    assert_eq!(mixed.material, None);
    let not_possible = LayerOver::default();
    assert_eq!(
        Layered::from_over(&not_possible, &planet.strata, &[snow]),
        Layered::NONE
    );
}

/// A wall seen from outside is banded: the bare rock of steep ground is the beds' layers and not
/// the Biome's one bedrock, right up to the surface.
#[test]
fn bare_rock_on_a_steep_wall_shows_the_beds_layers() {
    let planet = planet();
    let mut seen = std::collections::BTreeSet::new();
    let mut steep = 0;
    for base in [CANYON_WALL, BADLANDS_SLOPE, BADLANDS_SLOPE_1] {
        for s in -60..=60 {
            let up = slide(planet, base, f64::from(s));
            let radius = planet.sea_radius() + planet.ground_height(up) - 2.0;
            let at = up.map(|c| c * radius);
            let mut cache = detail::Cache::default();
            let (_, blend) = planet.map.fields_and_blend_sized(at, 1.0, &mut cache.warp);
            if blend.slope < planet.mixer.rock().1 {
                continue;
            }
            let Some(material) = exact_layer(planet, up, radius, 1.0).and_then(|l| l.material)
            else {
                continue;
            };
            steep += 1;
            seen.insert(material.0);
            assert_eq!(planet.material_at(at), Some(material), "{base:?} at {s} m");
        }
    }
    assert!(steep >= 40, "{steep} steep places");
    assert!(seen.len() >= 2, "one colour: {seen:?}");
}

/// A small cliff that the beds step into gentle land is bare rock, with no Plant on it, and the
/// ground above and below it keeps the Biome's soil (#418): the map's slope says that none of it
/// is steep. The bricks over the cliffs are what their Voxels are, shortcuts and all.
#[test]
fn a_small_cliff_on_gentle_land_is_bare_and_the_ground_round_it_keeps_its_soil() {
    let planet = planet();
    let map = planet.map();
    let (from, full) = planet.mixer.rock();
    let (mut faces, mut benches, mut places) = (0, 0, 0);
    let mut bricks = std::collections::BTreeSet::new();
    for face in 0..6 {
        for j in (4..map.size() - 4).step_by(5) {
            for i in (4..map.size() - 4).step_by(5) {
                let base = map.texel_direction(face, i, j);
                let fields = map.fields_at(base);
                if places >= 24
                    || fields.rough < 0.5
                    || fields.elevation < 500.0
                    || !matches!(
                        map.provinces().sample(base).kind,
                        ProvinceKind::CanyonCountry | ProvinceKind::Badlands
                    )
                {
                    continue;
                }
                let mut bare_here = 0;
                for s in -40..=40 {
                    let up = slide(planet, base, f64::from(s));
                    let mut cache = detail::Cache::default();
                    let (fields, blend) =
                        planet.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
                    let (relief, steepening) =
                        planet.relief_and_steepening(up, 1.0, fields, 1.0, &mut cache);
                    let height = fields.elevation + relief.offset;
                    if blend.slope >= from || relief.bank || relief.water > height {
                        continue;
                    }
                    let at = up.map(|c| c * (planet.sea_radius() + height - 0.5));
                    let row = biomes::table().get(planet.biome_at(at, 1.0));
                    if row.surface == row.bedrock
                        || row
                            .bands
                            .iter()
                            .any(|b| b.0 == row.surface || b.1 == row.surface)
                    {
                        continue;
                    }
                    let material = planet.material_at(at);
                    if steepening == 1.0 {
                        // The bench: its own soil (or snow), as if no cliff were near.
                        benches += 1;
                        assert!(
                            material == Some(row.surface) || material == Some(SNOW),
                            "{base:?} at {s} m: {material:?} on a bench"
                        );
                    } else if blend.slope * steepening >= full {
                        faces += 1;
                        bare_here += 1;
                        let layer = exact_layer(planet, up, distance(at), 1.0);
                        assert_eq!(
                            material,
                            Some(layer.and_then(|l| l.material).unwrap_or(row.bedrock)),
                            "{base:?} at {s} m: soil on the face"
                        );
                        assert!(!planet.plant_can_stand(up), "a Plant on the face");
                        bricks.insert(at.map(|c| (c.floor() as i32).div_euclid(8)));
                    }
                }
                places += usize::from(bare_here > 0);
            }
        }
    }
    assert!(places >= 5, "{places} places");
    assert!(
        faces >= 50 && benches >= 50,
        "{faces} faces, {benches} benches"
    );
    for at in bricks.into_iter().step_by(4) {
        for down in 0..3 {
            let up = unit(at.map(f64::from));
            let coord = std::array::from_fn(|a| at[a] - (up[a] * f64::from(down)).round() as i32);
            assert_brick_is_its_voxels(planet, BrickCoord(coord));
        }
    }
}
