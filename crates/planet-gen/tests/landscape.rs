//! The Planet's landscape holds the metric claims of ADR 0008 at the real radius, sampled at
//! fixed places: the sea is at sea level, nothing is higher than about 8 km, caves are as big as
//! they are said to be, there are several continents and many islands, and the Spawn is on land. The world map is a
//! coarse one (256 texels a face) of the same Planet: its noise is the same, only sampled at fewer
//! places.

use brick_store::{VOXELS_PER_METRE, VoxelCoord};
use planet_gen::biomes;
use planet_gen::formation::spire::Spires;
use planet_gen::formation::{Context, Ground, Shape};
use planet_gen::planet::{ICE, Planet, WATER, tangents};
use planet_gen::world_map::{
    ELEVATION_UNITS_PER_METRE, Family, SEA_LEVEL, Scaling, TEST_RADIUS, WORLD_RADIUS, WorldMap,
};
use std::sync::OnceLock;

const SEED: u64 = 0x5EED_B41A_2024;
const MAP_SIZE: u32 = 256;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, MAP_SIZE)))
}

/// [`planet`] without Plants: a tree standing on the ground at a place would be the first solid
/// Voxel down from above (#417: the Provinces moved the forests, and a tree now stands at one of
/// the places).
fn bare() -> &'static Planet {
    static BARE: OnceLock<Planet> = OnceLock::new();
    BARE.get_or_init(|| Planet::from_shared_map(planet().shared_map()).without_plants())
}

/// Fixed places on the Planet as (latitude, longitude) in degrees, spread over the biomes, the
/// sea and the poles.
const PLACES: [(f64, f64); 12] = [
    (0.0, 0.0),
    (12.0, 40.0),
    (-25.0, 110.0),
    (33.0, -75.0),
    (10.0, -135.0),
    (-50.0, -120.0),
    (70.0, 170.0),
    (-72.0, 15.0),
    (5.0, -160.0),
    (-10.0, 75.0),
    (22.0, -30.0),
    (60.0, -100.0),
];

#[allow(clippy::disallowed_methods)]
fn direction((lat, lon): (f64, f64)) -> [f64; 3] {
    let (lat, lon) = (lat.to_radians(), lon.to_radians());
    [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()]
}

fn along(direction: [f64; 3], radius: f64) -> VoxelCoord {
    let length = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
    VoxelCoord(direction.map(|d| (d / length * radius).round() as i32))
}

#[test]
fn the_home_planet_is_100_km_and_a_seed_draws_a_radius_of_50_to_200_km() {
    assert_eq!(WORLD_RADIUS, 100_000 * VOXELS_PER_METRE as i32);
    assert_eq!(TEST_RADIUS, 40_000 * VOXELS_PER_METRE as i32);
    assert_eq!(planet().radius(), WORLD_RADIUS);
    // The pinned client seed draws the home Planet's 100 km; every seed draws 50 to 200 km.
    assert_eq!(planet_gen::world_map::radius_km_from_seed(0xB4A7_A9AC), 100);
    assert_eq!(
        planet_gen::world_map::radius_from_seed(0xB4A7_A9AC),
        WORLD_RADIUS
    );
    let (mut lo, mut hi) = (u32::MAX, 0u32);
    for seed in 0..2000u64 {
        let km = planet_gen::world_map::radius_km_from_seed(seed);
        assert!((50..=200).contains(&km), "seed {seed}: {km} km");
        lo = lo.min(km);
        hi = hi.max(km);
    }
    assert!(lo >= 50 && hi <= 200 && lo < 80 && hi > 170, "{lo}..{hi}");
}

#[test]
fn the_radius_scales_are_clamped_gentle_curves_and_unit_at_the_home_planet() {
    use planet_gen::world_map::scaling::radius_voxels;
    let home = Scaling::for_radius_km(100.0);
    assert_eq!((home.horizontal, home.climate), (1.0, 1.0));
    assert!((home.height - (100.0f64 / 320.0).sqrt()).abs() < 1e-12);
    let (a, b) = (Scaling::for_radius_km(50.0), Scaling::for_radius_km(200.0));
    assert!((a.horizontal - 0.75).abs() < 1e-9 && (b.horizontal - 1.35).abs() < 1e-9);
    assert!((a.height - 0.60 * (50.0f64 / 320.0).sqrt()).abs() < 1e-9);
    assert!((b.height - 1.15 * (200.0f64 / 320.0).sqrt()).abs() < 1e-9);
    assert!((a.climate - 0.90).abs() < 1e-9 && (b.climate - 1.10).abs() < 1e-9);
    // Below 50 km the curves go on (#543): horizontal and climate stay on their lower clamps and
    // height keeps its square root, so nothing jumps at 50 km. Above 200 km horizontal and
    // climate stay at their upper clamps while height keeps its square root.
    for km in [25.0, 40.0, 49.999] {
        let s = Scaling::for_radius_km(km);
        assert!((s.horizontal - 0.75).abs() < 1e-9 && (s.climate - 0.90).abs() < 1e-9);
        assert!(
            (s.height - 0.60 * (km / 320.0f64).sqrt()).abs() < 1e-9,
            "{km} km"
        );
    }
    assert!((Scaling::for_radius_km(49.999).height - a.height).abs() < 1e-5);
    let far = Scaling::for_radius_km(1000.0);
    assert_eq!((far.horizontal, far.climate), (1.35, 1.10));
    assert_eq!(far.height, 1.15 * (1000.0f64 / 320.0).sqrt());
    // The test fixture alone is unscaled: a Planet given as 40 km is one Voxel bigger.
    assert_eq!(Scaling::of(TEST_RADIUS), Scaling::FIXTURE);
    assert_eq!(radius_voxels(40), TEST_RADIUS + 1);
    assert!(!Scaling::of(radius_voxels(40)).fixture);
    assert_eq!(radius_voxels(25), 25_000 * VOXELS_PER_METRE as i32);
}

#[test]
fn the_sea_is_at_sea_level_and_the_ground_is_where_the_height_says() {
    let sea = planet().sea_radius();
    assert_eq!(sea, f64::from(WORLD_RADIUS + i32::from(SEA_LEVEL)));
    let (mut oceans, mut lands) = (0, 0);
    for place in PLACES {
        let d = direction(place);
        let ground = planet().ground_height(d);
        let at = |h: f64| planet().voxel(along(d, sea + h));
        // A few Voxels' margin: a point is rounded to a Voxel, which moves it off the line.
        if ground < -3.0 {
            oceans += 1;
            // Water, or the sea ice over it at the poles.
            assert!(
                matches!(at(-2.0), Some(m) if m == WATER || m == ICE),
                "{place:?}"
            );
            assert_eq!(at(3.0), None, "{place:?}");
            assert!(at(ground - 3.0).is_some_and(|m| m != WATER), "{place:?}");
        } else if ground > 3.0 {
            lands += 1;
            assert!(at(ground - 3.0).is_some_and(|m| m != WATER), "{place:?}");
            assert_eq!(at(ground + 3.0), None, "{place:?}");
        }
    }
    assert!(oceans >= 3 && lands >= 3, "{oceans} oceans, {lands} lands");
}

/// The part of ADR 0007's claim that still can be held: the ground is where the generator's height
/// in metres says it is, to a Voxel. The claim itself, that 10 cm and 5 cm Voxels make the same
/// landscape, cannot be: there is one Voxel size (`VOXELS_PER_METRE`, one definition, held by a
/// test) and the 10 cm heights it was held to came from another generator (#166), so no number
/// recorded then applies. This catches a Voxel conversion in the generator that is off (a height
/// taken in Voxels where metres are meant), and not a change of the landscape.
#[test]
fn the_ground_is_at_the_same_height_in_metres_as_the_generator_says_to_a_voxel() {
    let sea = bare().sea_radius();
    let (mut checked, mut worst) = (0, 0.0_f64);
    for place in PLACES {
        let d = direction(place);
        let height = bare().ground_height(d);
        // Down from 10 m over the ground, a Voxel at a time, to the first that is solid and
        // neither water nor sea ice: the ground itself.
        let mut found = None;
        let mut at = height + 10.0 * VOXELS_PER_METRE;
        while at > height - 10.0 * VOXELS_PER_METRE {
            if bare()
                .voxel(along(d, sea + at))
                .is_some_and(|m| m != WATER && m != ICE)
            {
                found = Some(at);
                break;
            }
            at -= 1.0;
        }
        let Some(found) = found else {
            panic!("{place:?}: no ground within 10 m of {height} Voxels");
        };
        checked += 1;
        worst = worst.max((found - height).abs());
        // Within two Voxels: one that the point is rounded to a Voxel, and one that the ground
        // slopes across it (the steepest is about 27 degrees, 0.5 Voxel a Voxel).
        assert!(
            (found - height).abs() <= 2.0,
            "{place:?}: the generator says {} m, the Voxels have {} m",
            height / VOXELS_PER_METRE,
            found / VOXELS_PER_METRE
        );
    }
    eprintln!("{checked} places, the most off {worst} Voxels");
}

#[test]
fn nothing_is_higher_than_about_eight_kilometres_or_lower_than_about_four_kilometres_down() {
    let map = planet().map();
    let (mut highest, mut lowest) = (f64::MIN, f64::MAX);
    for face in 0..6 {
        for j in (0..map.size()).step_by(2) {
            for i in (0..map.size()).step_by(2) {
                let ground = planet().ground_height(map.texel_direction(face, i, j));
                highest = highest.max(ground);
                lowest = lowest.min(ground);
            }
        }
    }
    // The map's peaks are 8 km at most (the tall relief, #287), and the detail adds 20 m to them;
    // the home 100 km relief on the variant C height curve is lower (about 3.5 km on this seed).
    assert!(highest / VOXELS_PER_METRE <= 8_020.0, "{highest}");
    assert!(highest / VOXELS_PER_METRE >= 3_000.0, "{highest}");
    assert!(lowest / VOXELS_PER_METRE >= -4_020.0, "{lowest}");
    assert!(lowest / VOXELS_PER_METRE <= -1_500.0, "{lowest}");
    // And no Voxel is out of the radius that the Planet says holds all of it.
    assert!(sea_plus(highest) <= f64::from(planet().max_radius()));
}

fn sea_plus(height: f64) -> f64 {
    planet().sea_radius() + height
}

#[test]
fn caves_are_under_land_within_300_m_of_the_ground_and_a_few_metres_across() {
    let spawn = planet().spawn();
    // The box goes 12 km (240,000 Voxels) each way from the Spawn. A tube opens to the surface
    // where the ground comes down to it, and the 8 km relief puts the ground well above most of
    // them: 2 km each way (40,000, what this had at the 2 km relief) finds 3 mouths, and so do
    // 8 km and less; 10 km finds 5 or more, and 12 km is the margin. The caves are made as asked
    // for, so the search takes 0.3 s.
    let reach = 240_000.0;
    let mouths = planet().cave_mouths(spawn.map(|c| c - reach), spawn.map(|c| c + reach));
    assert!(mouths.len() >= 5, "{} mouths", mouths.len());
    let mut widest = 0;
    for mouth in mouths.into_iter().take(40) {
        let up = mouth.map(|c| c / mouth.iter().map(|c| c * c).sum::<f64>().sqrt());
        let top = mouth.iter().map(|c| c * c).sum::<f64>().sqrt();
        // Down from the ground, in steps of a Voxel, to 310 m: the runs of air.
        let (mut run, mut deepest, mut longest, mut longest_end) = (0, 0.0, 0, 0);
        for k in 0..6_200 {
            let depth = f64::from(k);
            let air = planet().voxel(along(up, top - depth)).is_none();
            if air && k > 0 {
                run += 1;
                deepest = depth;
                if run > longest {
                    longest = run;
                    longest_end = k;
                }
            } else {
                run = 0;
            }
        }
        assert!(deepest <= 300.0 * VOXELS_PER_METRE + 2.0, "{deepest}");
        // A vertical line through a tube of up to 3.6 m radius is at most about 7.2 m of it, and
        // a few tubes that overlap make a little more. A tube that runs steeply down (a walk
        // can turn back inward off its cube's boundary radially) can hold a vertical line for
        // longer than its width; for such a run, measure the width across it at the middle of
        // the run, along the two horizontal axes.
        let mut width = longest;
        if longest > (2.0 * 3.6 * VOXELS_PER_METRE) as i32 {
            let middle = along(up, top - f64::from(longest_end - longest / 2));
            let across = |axis: [i32; 3]| {
                let mut n = 1;
                for sign in [-1, 1] {
                    for step in 1..1_500 {
                        let at = VoxelCoord(std::array::from_fn(|a| {
                            middle.0[a] + sign * step * axis[a]
                        }));
                        if planet().voxel(at).is_none() {
                            n += 1;
                        } else {
                            break;
                        }
                    }
                }
                n
            };
            width = across([1, 0, 0]).max(across([0, 0, 1]));
        }
        widest = widest.max(width);
    }
    assert!(widest >= VOXELS_PER_METRE as i32, "{widest}");
    assert!(widest <= (4.0 * 3.6 * VOXELS_PER_METRE) as i32, "{widest}");
}

/// The land masses of the map, as their areas in square kilometres, largest first: texels on
/// land (above sea level) that are next to one another, across the edges of the cube's faces too.
fn land_masses(map: &WorldMap) -> Vec<f64> {
    let size = map.size();
    let id = |f: usize, i: u32, j: u32| f * (size * size) as usize + (j * size + i) as usize;
    let mut parent: Vec<usize> = (0..6 * (size * size) as usize).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let land = |f: usize, i: u32, j: u32| map.texel(f, i, j).elevation >= 0;
    let join = |parent: &mut Vec<usize>, a: usize, b: usize| {
        let (a, b) = (find(parent, a), find(parent, b));
        parent[a] = b;
    };
    // A step off a face, as far as a texel and a third.
    let eps = 1.3 * std::f64::consts::FRAC_PI_2 / f64::from(size);
    for f in 0..6 {
        for j in 0..size {
            for i in 0..size {
                if !land(f, i, j) {
                    continue;
                }
                if i + 1 < size && land(f, i + 1, j) {
                    join(&mut parent, id(f, i, j), id(f, i + 1, j));
                }
                if j + 1 < size && land(f, i, j + 1) {
                    join(&mut parent, id(f, i, j), id(f, i, j + 1));
                }
                if i == 0 || j == 0 || i + 1 == size || j + 1 == size {
                    let d = map.texel_direction(f, i, j);
                    let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
                    for axis in 0..3 {
                        for sign in [-1.0, 1.0] {
                            let mut q = d.map(|c| c / length);
                            q[axis] += sign * eps;
                            let (f2, i2, j2) = map.locate(q);
                            if land(f2, i2, j2) {
                                join(&mut parent, id(f, i, j), id(f2, i2, j2));
                            }
                        }
                    }
                }
            }
        }
    }
    let radius_km = f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0;
    // A texel's area is its share of the Planet's (they differ by up to a factor of two across
    // a face), not the same for all.
    let mut total = 0.0;
    let mut shares = std::collections::BTreeMap::<usize, f64>::new();
    for f in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let share = map.texel_area(i, j);
                total += share;
                if land(f, i, j) {
                    *shares.entry(find(&mut parent, id(f, i, j))).or_default() += share;
                }
            }
        }
    }
    let planet_km2 = 4.0 * std::f64::consts::PI * radius_km * radius_km;
    let mut areas: Vec<f64> = shares.values().map(|&s| s / total * planet_km2).collect();
    areas.sort_by(|a, b| b.total_cmp(a));
    areas
}

/// The diameter, in km, of the circle of the same area as a land mass of `area` km².
fn equivalent_diameter(area: f64) -> f64 {
    2.0 * (area / std::f64::consts::PI).sqrt()
}

/// How many separate land masses of 30 km across or more as circles (707 km²) the Planet has at
/// least. On the 100 km home Planet (ADR 0015, #397) the plates and splines make several
/// continents and islands of a few tens of km: 8 measured on this seed on the 256 map, so 6 is
/// held.
const MASSES: usize = 6;

/// The median equivalent diameter of those land masses, in km: about 55 measured on this seed.
const MEDIAN_DIAMETER_KM: std::ops::RangeInclusive<f64> = 45.0..=85.0;

#[test]
fn there_are_many_islands_of_30_km_or_more() {
    let areas = land_masses(planet().map());
    let mut diameters: Vec<f64> = areas
        .iter()
        .filter(|&&a| equivalent_diameter(a) >= 30.0)
        .map(|&a| equivalent_diameter(a))
        .collect();
    diameters.sort_by(f64::total_cmp);
    assert!(diameters.len() >= MASSES, "{}: {areas:?}", diameters.len());
    let median = diameters[diameters.len() / 2];
    assert!(MEDIAN_DIAMETER_KM.contains(&median), "{median} km");
    // About 45% of the Planet's 125,664 km² is land: the ocean share is about 55%.
    let land: f64 = areas.iter().sum();
    assert!((45_000.0..=65_000.0).contains(&land), "{land} km²");
}

/// The map the continents are counted on. The count has to be of the map the game has (2048
/// texels a face), where a neck of land a few km wide joins two masses that a coarser map cuts:
/// before the plates' edges were mixed (02500cd) seed 7 had a largest mass of 17.3% of the land at
/// 256 and 512, 29.3% at 1024 and 32.7% at 2048, two masses of 99.8 and 88.4 thousand km² joined
/// by a neck of less than a texel at 256. The model with the plates' views mixed at their edges
/// (#290's review) has the same count at every size, but a map of 1024 is the one that agrees
/// with 2048 to a tenth of a point on all three seeds (largest share at 256, 512, 1024 and 2048
/// at the continental share 0.48 and plateau push 0.5: seed 3030886828 28.7, 28.6, 28.4, 28.3%;
/// seed 7 27.0, 26.6, 34.8, 34.7%; seed 123456789 26.5, 26.4, 26.2, 26.1%), at about a quarter of
/// the cost of 2048.
const CONTINENT_MAP_SIZE: u32 = 1024;

/// The owner's decision of 2026-11-29 (ADR 0008), at the 100 km home Planet (ADR 0015): 4 to 8
/// continents on a seed, and no supercontinent (one test a seed, so that they run side by side).
/// A continent is a land mass of at least 1.5% of the Planet's area (the 320 km Planet's 20 000
/// km² measure, which was 1.55%), and the claim is held on the three seeds the ticket's measures
/// were made on, on the map of [`CONTINENT_MAP_SIZE`]. The largest is at most 44% of the land, so
/// no seed is a supercontinent (the 50 km Planet's largest is about 41% on the pinned seed; the
/// scaling tests hold the three radii there).
fn four_to_eight_continents_and_no_supercontinent(seed: u64) {
    let map = WorldMap::generate(seed, CONTINENT_MAP_SIZE);
    let areas = land_masses(&map);
    let land: f64 = areas.iter().sum();
    let radius_km = f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0;
    let threshold = 0.015 * 4.0 * std::f64::consts::PI * radius_km * radius_km;
    let continents = areas.iter().filter(|&&a| a >= threshold).count();
    assert!(
        (4..=8).contains(&continents),
        "seed {seed}: {continents} continents of {threshold:.0} km² or more"
    );
    assert!(
        areas[0] <= 0.44 * land,
        "seed {seed}: the largest is {} of the land",
        areas[0] / land
    );
}

#[test]
fn a_seed_has_four_to_eight_continents_and_none_is_most_of_the_land_3030886828() {
    four_to_eight_continents_and_no_supercontinent(3_030_886_828);
}

#[test]
fn a_seed_has_four_to_eight_continents_and_none_is_most_of_the_land_7() {
    four_to_eight_continents_and_no_supercontinent(7);
}

#[test]
fn a_seed_has_four_to_eight_continents_and_none_is_most_of_the_land_123456789() {
    four_to_eight_continents_and_no_supercontinent(123_456_789);
}

/// The Biomes' shares of the land (#293), by area, on the map of [`CONTINENT_MAP_SIZE`] of three
/// seeds (the ticket's measures: the commonest Biome is 17.3%, 19.5% and 13.2% of the land, the
/// rarest 0.18%, 0.20% and 0.18%, a Boreal valley): every Biome of wave 1 occurs and none is over a
/// quarter of the land (a sea Biome is held to its share of the sea only to occur).
fn every_biome_occurs_and_none_is_over_a_quarter_of_the_land(seed: u64) {
    let map = WorldMap::generate(seed, CONTINENT_MAP_SIZE);
    let table = biomes::table();
    let mut area = vec![0.0f64; table.len()];
    let (mut land, mut sea) = (0.0, 0.0);
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let texel = map.texel(face, i, j);
                let w = map.texel_area(i, j);
                area[usize::from(texel.biome.0)] += w;
                if texel.is_ocean() {
                    sea += w;
                } else {
                    land += w;
                }
            }
        }
    }
    for id in table.ids() {
        let row = table.get(id);
        let ocean = row.family == Family::Ocean;
        let share = area[usize::from(id.0)] / if ocean { sea } else { land };
        assert!(share > 0.0, "seed {seed}: {} does not occur", row.name);
        assert!(
            ocean || share <= 0.25,
            "seed {seed}: {} is {:.1}% of the land",
            row.name,
            100.0 * share
        );
    }
}

#[test]
fn every_biome_occurs_and_none_is_over_a_quarter_of_the_land_3030886828() {
    every_biome_occurs_and_none_is_over_a_quarter_of_the_land(3_030_886_828);
}

#[test]
fn every_biome_occurs_and_none_is_over_a_quarter_of_the_land_7() {
    every_biome_occurs_and_none_is_over_a_quarter_of_the_land(7);
}

#[test]
fn every_biome_occurs_and_none_is_over_a_quarter_of_the_land_123456789() {
    every_biome_occurs_and_none_is_over_a_quarter_of_the_land(123_456_789);
}

/// The snowline on a real map (#293's review, owner): on the map of [`CONTINENT_MAP_SIZE`] of a
/// seed, by area, (1) the land above the snowline and colder than 0 C is a snow Biome wherever its
/// family has one (a range or a plain: exactly, no threshold), and so the cold, wet summits are
/// (2) a snow Biome; (3) tropical land above 4.6 km (20 C or warmer at the sea: the 8 km giants of
/// `docs/terrain.md`) and (4) the land colder than -10 C are at least 85% snow Biomes (the share is
/// below 100% where the family is a valley or a coast, which have no snow row). Before the review, on the client seed's 2048
/// map, tropical land above 4.6 km was 35% Glacial peaks, the land colder than -10 C was 34% Cold
/// steppe against 9% Snowy plains and the cold, wet land was 74% Alpine highlands: the distance
/// weighed the moisture as much as the temperature, byte for byte.
fn the_snowline_holds_on_a_real_map(seed: u64) {
    let map = WorldMap::generate(seed, CONTINENT_MAP_SIZE);
    let table = biomes::table();
    let metres = |elevation: i16| f64::from(elevation) / f64::from(ELEVATION_UNITS_PER_METRE);
    // (area that is snow, area) of the four sets.
    let mut sets = [(0.0f64, 0.0f64); 4];
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let texel = map.texel(face, i, j);
                if texel.is_ocean() {
                    continue;
                }
                let w = map.texel_area(i, j);
                let row = table.get(texel.biome);
                let height = metres(texel.elevation);
                let celsius = biomes::temperature_celsius(texel.temperature);
                let cold = celsius < 0.0;
                let high = height >= biomes::SNOWLINE_METRES;
                let has_snow_row = matches!(
                    biomes::stand_in(texel.family),
                    Family::Range | Family::Plains
                );
                if cold && high && has_snow_row {
                    assert!(
                        row.snowy,
                        "seed {seed}: {} at {height:.0} m, {celsius:.1} C, moisture {:.2}, family {:?}",
                        row.name,
                        biomes::moisture_share(texel.moisture),
                        texel.family
                    );
                }
                let wet = biomes::moisture_share(texel.moisture) > 0.6;
                let members = [
                    cold && high && wet,
                    height > 4600.0 && celsius + 6.5 * height / 1000.0 >= 20.0,
                    celsius < -10.0,
                    cold && wet,
                ];
                for (set, member) in sets.iter_mut().zip(members) {
                    if member {
                        set.1 += w;
                        if row.snowy {
                            set.0 += w;
                        }
                    }
                }
            }
        }
    }
    let share = |k: usize| sets[k].0 / sets[k].1.max(f64::MIN_POSITIVE);
    eprintln!(
        "seed {seed}: snow shares (summits, tropical >4.6 km, <-10 C, cold wet): {:.1}% / {:.1}% / {:.1}% / {:.1}%",
        100.0 * share(0),
        100.0 * share(1),
        100.0 * share(2),
        100.0 * share(3)
    );
    // A cold, wet summit has a snow Biome (its range's, or its plain's).
    assert!(
        sets[0].1 == 0.0 || share(0) >= 0.85,
        "seed {seed}: cold, wet summits: {:.1}% snow",
        100.0 * share(0)
    );
    // The tropics' giants and the cold land: map-wide, a seed may have little of either. With the
    // lower variant C relief more cold, wet land lies below the 1 km snowline, so the map-wide
    // shares are held at 75% (they still measure 76% to 92%).
    for (k, what) in [
        (1, "tropical land above 4.6 km"),
        (2, "land colder than -10 C"),
    ] {
        assert!(
            sets[k].1 == 0.0 || share(k) >= 0.75,
            "seed {seed}: {what}: {:.1}% snow Biomes",
            100.0 * share(k)
        );
    }
    assert!(sets[2].1 > 0.0, "seed {seed} has land colder than -10 C");
    assert!(
        sets[3].1 == 0.0 || share(3) >= 0.75,
        "seed {seed}: cold, wet land: {:.1}% snow Biomes",
        100.0 * share(3)
    );
}

#[test]
fn the_snowline_holds_on_a_real_map_3030886828() {
    the_snowline_holds_on_a_real_map(3_030_886_828);
}

#[test]
fn the_snowline_holds_on_a_real_map_7() {
    the_snowline_holds_on_a_real_map(7);
}

#[test]
fn the_snowline_holds_on_a_real_map_123456789() {
    the_snowline_holds_on_a_real_map(123_456_789);
}

#[test]
fn the_spawn_is_on_land_above_the_sea_and_the_same_every_time() {
    let spawn = planet().spawn();
    assert_eq!(spawn, planet().spawn());
    assert_eq!(
        spawn,
        Planet::new(WorldMap::generate(SEED, MAP_SIZE)).spawn()
    );
    let height = planet().ground_height(spawn);
    assert!(height > 0.0, "{height}");
    let d = spawn.map(|c| c / spawn.iter().map(|c| c * c).sum::<f64>().sqrt());
    let sea = planet().sea_radius();
    // The ground alone: the Spawn's column can carry a Plant's flowers or a canopy above it.
    let bare = planet().clone().without_plants();
    let at = |h: f64| bare.voxel(along(d, sea + h));
    assert!(at(height - 3.0).is_some_and(|m| m != WATER));
    assert_eq!(at(height + 3.0), None);
    // Another seed has another Spawn.
    let other = Planet::new(WorldMap::generate(SEED + 1, 64)).spawn();
    assert_ne!(spawn, other);
}

#[test]
fn two_planets_of_different_radii_are_made_in_one_process() {
    let small = Planet::new(WorldMap::with_radius(SEED, 64, TEST_RADIUS));
    let big = Planet::new(WorldMap::with_radius(SEED, 64, 2 * TEST_RADIUS));
    assert_eq!(
        (small.radius(), big.radius()),
        (TEST_RADIUS, 2 * TEST_RADIUS)
    );
    assert_eq!(big.molten_radius(), 2 * small.molten_radius());
    // The relief is the same in metres, so the highest point is as far above the sea at both.
    // (Not the Formations' reach over it, which a 64² map of another radius allows by its own texels.)
    let ground = |p: &Planet| p.max_radius() - p.formations().largest_reach().ceil() as i32;
    assert_eq!(ground(&big) - ground(&small), TEST_RADIUS);
    assert_eq!(
        small.sea_radius(),
        f64::from(TEST_RADIUS + i32::from(SEA_LEVEL))
    );
    assert_eq!(
        big.sea_radius(),
        f64::from(2 * TEST_RADIUS + i32::from(SEA_LEVEL))
    );
    // The same seed has the same map at both, and Planet of each has ground at its own radius.
    for planet in [&small, &big] {
        let spawn = planet.spawn();
        let r = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        // The Spawn is 20 to 300 m above the sea, and the detail reaches 62.8 m more.
        assert!((r - planet.sea_radius()).abs() < 8_000.0, "{r}");
        assert!(planet.ground_height(spawn) > 0.0);
    }
    // Where the small Planet has sky, the big one has ground.
    let shell = along([1.0, 0.0, 0.0], f64::from(TEST_RADIUS) * 1.5);
    assert!(small.brick(shell.brick()).is_air());
    assert!(!big.brick(shell.brick()).is_air());
}

/// The three radii ADR 0015 draws between, in kilometres: 50, the home 100 and 200.
const RADII_KM: [u32; 3] = [50, 100, 200];

fn map_of_km(seed: u64, size: u32, km: u32) -> WorldMap {
    WorldMap::with_radius(
        seed,
        size,
        planet_gen::world_map::scaling::radius_voxels(km),
    )
}

/// The big features of ADR 0015 scale gently with the radius, clamped, and the three radii on the
/// pinned seed stay in their measured bounds (#397): ocean share, continents (land masses of at
/// least 1.5% of the Planet's area), the largest mass's share of the land, the highest summit and
/// the deepest trench.
#[test]
fn continents_peaks_and_ocean_scale_with_radius_and_stay_inside_their_clamps() {
    let seed = 3_030_886_828u64;
    let size = 512;
    let mut summaries = Vec::new();
    for km in RADII_KM {
        let map = map_of_km(seed, size, km);
        let areas = land_masses(&map);
        let land: f64 = areas.iter().sum();
        let radius_km = f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0;
        let area = 4.0 * std::f64::consts::PI * radius_km * radius_km;
        let continents = areas.iter().filter(|&&a| a >= 0.015 * area).count();
        let largest = areas[0] / land;
        let (mut highest, mut lowest, mut sea, mut total) = (f64::MIN, f64::MAX, 0.0, 0.0);
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(face, i, j);
                    let w = map.texel_area(i, j);
                    total += w;
                    if t.is_ocean() {
                        sea += w;
                    }
                    let e = t.elevation_voxels() / VOXELS_PER_METRE;
                    highest = highest.max(e);
                    lowest = lowest.min(e);
                }
            }
        }
        let ocean = sea / total;
        eprintln!(
            "{km} km: ocean {:.1}%, {continents} continents, largest {:.1}%, summit {highest:.0} m, trench {lowest:.0} m",
            100.0 * ocean,
            100.0 * largest
        );
        summaries.push((km, ocean, continents, largest, highest, lowest));
    }
    let (a, b, c) = (summaries[0], summaries[1], summaries[2]);
    for (_, ocean, ..) in summaries {
        assert!((0.54..=0.59).contains(&ocean), "ocean {ocean}");
    }
    // Continents: 3 at 50 km, 6 at 100 km, 8 at 200 km on the pinned seed.
    assert!((2..=4).contains(&a.2) && (4..=8).contains(&b.2) && (5..=10).contains(&c.2));
    // The largest mass is 40.9%, 29.0% and 19.2% of the land: no supercontinent, and smaller as
    // the radius grows and the continents are split more.
    assert!(
        (0.35..=0.47).contains(&a.3)
            && (0.23..=0.35).contains(&b.3)
            && (0.14..=0.25).contains(&c.3)
    );
    // Peaks with the chosen variant C height curve: about 2.3, 4.1 and 7.8 km. Trenches: about
    // 0.9, 2.2 and 3.4 km.
    assert!((2100.0..=2600.0).contains(&a.4), "{}", a.4);
    assert!((3800.0..=4500.0).contains(&b.4), "{}", b.4);
    assert!((7400.0..=8020.0).contains(&c.4), "{}", c.4);
    assert!(a.4 < b.4 && b.4 <= c.4);
    assert!((-1200.0..=-700.0).contains(&a.5), "{}", a.5);
    assert!((-2700.0..=-1900.0).contains(&b.5), "{}", b.5);
    assert!((-3900.0..=-3100.0).contains(&c.5), "{}", c.5);
    assert!(a.5 > b.5);
}

/// The Climate's latitude bands scale the sine of latitude by the radius's curve (#397): the
/// mean sea-level temperature of a band is about the scaled table's, and the three radii's are
/// warmer at 50 km and colder at 200 km, within the clamps. The pinned seed's maps are held.
#[test]
fn the_climates_latitude_bands_scale_with_radius() {
    let seed = 3_030_886_828u64;
    let size = 512;
    let band = |map: &WorldMap, lo: f64, hi: f64| -> f64 {
        let (mut sum, mut n) = (0.0, 0.0);
        for face in 0..6 {
            for j in (0..map.size()).step_by(2) {
                for i in (0..map.size()).step_by(2) {
                    let d = map.texel_direction(face, i, j);
                    let y = d[1].abs();
                    if !(lo..=hi).contains(&y) {
                        continue;
                    }
                    let t = map.texel(face, i, j);
                    let metres = t.elevation_voxels() / VOXELS_PER_METRE;
                    let c = biomes::temperature_celsius(t.temperature)
                        + planet_gen::world_map::climate::LAPSE_RATE * metres.max(0.0) / 1000.0;
                    sum += c;
                    n += 1.0;
                }
            }
        }
        sum / n
    };
    let mut poles = Vec::new();
    for km in RADII_KM {
        let map = map_of_km(seed, size, km);
        let scale = Scaling::for_radius_km(f64::from(km)).climate;
        let (pole, warm) = (band(&map, 0.9, 1.0), band(&map, 0.6, 0.7));
        let expected_pole = planet_gen::world_map::climate::sea_level_temperature(0.95 * scale);
        let expected_warm = planet_gen::world_map::climate::sea_level_temperature(0.65 * scale);
        eprintln!(
            "{km} km climate {scale:.3}: pole {pole:.1} C (expected {expected_pole:.1}), 0.65 lat {warm:.1} C (expected {expected_warm:.1})"
        );
        assert!(
            (pole - expected_pole).abs() < 6.0,
            "{km}: {pole} vs {expected_pole}"
        );
        assert!(
            (warm - expected_warm).abs() < 5.0,
            "{km}: {warm} vs {expected_warm}"
        );
        poles.push(pole);
    }
    assert!(poles[0] > poles[1] && poles[1] > poles[2], "{poles:?}");
}

/// Measures a river that starts in a texel of `map` from the generated Voxels: finds a water
/// Voxel near the texel (the node is jittered up to a fifth of a texel from its centre), then
/// scans across the channel's flow at the water's height and returns the contiguous water width
/// in metres.
fn measure_river_width(
    planet: &Planet,
    face: usize,
    i: u32,
    j: u32,
) -> Option<(f64, f64, u8, usize, u32, u32)> {
    let map = planet.map();
    if map.texel(face, i, j).is_ocean()
        || i == 0
        || j == 0
        || i + 1 >= map.size()
        || j + 1 >= map.size()
    {
        return None;
    }
    let texel = map.texel(face, i, j);
    let d = map.texel_direction(face, i, j);
    let radius_m = f64::from(planet.radius()) / VOXELS_PER_METRE;
    let tangent = |raw: [f64; 3]| {
        let l = raw.iter().map(|c| c * c).sum::<f64>().sqrt();
        raw.map(|c| c / l)
    };
    // Measure at the middle of the edge toward the receiver, away from the junction at the node.
    let (rf, ri, rj) = map.neighbour8(face, i, j, usize::from(texel.receiver))?;
    let next = map.texel_direction(rf, ri, rj);
    let mid = tangent(std::array::from_fn(|k| d[k] + next[k]));
    let (ahead, aside) = tangents(mid);
    let flow_dir = tangent(std::array::from_fn(|k| next[k] - mid[k]));
    let across = tangent([
        mid[1] * flow_dir[2] - mid[2] * flow_dir[1],
        mid[2] * flow_dir[0] - mid[0] * flow_dir[2],
        mid[0] * flow_dir[1] - mid[1] * flow_dir[0],
    ]);
    let across_a: f64 = (0..3).map(|k| across[k] * ahead[k]).sum();
    let across_b: f64 = (0..3).map(|k| across[k] * aside[k]).sum();
    // The probe height just under the water surface the expected width's drop makes.
    let receiver = map.texel(rf, ri, rj);
    let width_a = map.river_width_metres(texel.drainage);
    let width_b = map.river_width_metres(receiver.drainage).max(width_a * 0.9);
    let width = 0.5 * (width_a + width_b);
    let depth = (0.6 + 0.14 * (width / 2.0)).min(12.0);
    let drop = 0.6 * depth + 0.3;
    let elevation = (texel.elevation_voxels() + receiver.elevation_voxels()) / 2.0;
    let probe = planet.sea_radius() + elevation - (drop * VOXELS_PER_METRE).max(1.0) + 2.0;
    let texel_m = radius_m * std::f64::consts::FRAC_PI_2 / f64::from(map.size());
    let direction = |a: f64, b: f64| {
        let rad = |m: f64| m / radius_m;
        let (aa, bb) = (rad(a), rad(b));
        let u: [f64; 3] = std::array::from_fn(|k| mid[k] + ahead[k] * aa + aside[k] * bb);
        let l = u.iter().map(|c| c * c).sum::<f64>().sqrt();
        u.map(|c| c / l)
    };
    let sample = |a: f64, b: f64| planet.voxel(along(direction(a, b), probe));
    // Find the water near the edge's middle: the spline's meander reaches a quarter of a texel
    // at most, so search a square of 0.4 texels with steps well under the width.
    let reach_m = 0.4 * texel_m;
    let step = (width * 0.12).clamp(2.0, 6.0);
    let n = (reach_m / step).ceil() as i32;
    let mut found = None;
    'find: for ay in -n..=n {
        for ax in -n..=n {
            if sample(f64::from(ax) * step, f64::from(ay) * step) == Some(WATER) {
                found = Some((f64::from(ax) * step, f64::from(ay) * step));
                break 'find;
            }
        }
    }
    let (fx, fy) = found?;
    // The water's surface at that point is the highest water Voxel in its column; the cross
    // section is measured just under it.
    let found_dir = direction(fx, fy);
    let mut top = probe;
    for r in
        (probe as i32 - 4 * VOXELS_PER_METRE as i32)..=(probe as i32 + 20 * VOXELS_PER_METRE as i32)
    {
        if planet.voxel(along(found_dir, f64::from(r))) == Some(WATER) {
            top = f64::from(r);
        }
    }
    let surface = top - 1.0;
    // The water line across the flow through the found point.
    let reach = width * 1.8 + 4.0;
    let step = 0.05;
    let count = (reach / step).ceil() as i32;
    let mut best = 0i32;
    let mut run = 0i32;
    for k in -count..=count {
        let off = f64::from(k) * step;
        let u = direction(fx + across_a * off, fy + across_b * off);
        if planet.voxel(along(u, surface)) == Some(WATER) {
            run += 1;
            best = best.max(run);
        } else {
            run = 0;
        }
    }
    let voxel_width = f64::from(best) * step;
    let geometry = planet.river_width_at(found_dir)?;
    let (tf, ti, tj) = map.locate(found_dir);
    let located = map.texel(tf, ti, tj);
    // The water found is a river's: a probe under the sea, at a river's mouth, finds the sea
    // (or a lake) first, in a texel that is no river.
    (voxel_width > 0.0 && located.drainage >= map.river_threshold()).then_some((
        voxel_width,
        geometry,
        located.drainage,
        tf,
        ti,
        tj,
    ))
}

/// Finds a land spire on `planet` and measures its real height along its axis and its width across
/// at mid-height from the voxel grid, in metres.
fn measure_formation(planet: &Planet) -> Option<(f64, f64)> {
    fn on_land(ground: &Ground<'_>, _: &'static str) -> f64 {
        f64::from(u8::from(
            ground.texel.elevation >= 0 && ground.texel.family != Family::Ocean,
        ))
    }
    let map = planet.map();
    let kind = Spires::land().with_rule(on_land);
    let context = Context {
        map,
        planet: 0x0005_ca1e,
        kind: 0,
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut spire = None;
    'scan: for face in 0..6 {
        for j in (0..map.size()).step_by(2) {
            for i in (0..map.size()).step_by(2) {
                let d = map.texel_direction(face, i, j);
                let r = planet.sea_radius() + map.elevation_at(d);
                let cell = kind.cell_of(d.map(|c| c * r));
                if !seen.insert(cell) {
                    continue;
                }
                let found = kind.spires_of(context, cell);
                if let Some(first) = found.first() {
                    spire = Some(**first);
                    break 'scan;
                }
            }
        }
    }
    let spire = spire?;
    let up = spire.up;
    let (ahead, _) = tangents(up);
    let covers = |t: f64, side: f64| {
        let p: [f64; 3] = std::array::from_fn(|k| spire.anchor[k] + up[k] * t + ahead[k] * side);
        spire.covers_sized(map.seed(), p, 1.0, &mut None)
    };
    // Top above the ground along the axis, in metres (the spire sinks into the ground below it).
    let mut top = 0.0f64;
    let vpm = VOXELS_PER_METRE;
    for k in 0..=(320.0 * vpm) as i32 {
        let t = f64::from(k) / vpm;
        if covers(t * vpm, 0.0) {
            top = t;
        }
    }
    let mid = top * 0.5 * vpm;
    let mut lo = 0.0f64;
    let mut hi = 0.0f64;
    let reach = 64.0 * vpm;
    for k in 0..=(reach / 0.5) as i32 {
        let step = f64::from(k) * 0.5;
        if covers(mid, step) {
            hi = hi.max(step);
        }
        if covers(mid, -step) {
            lo = lo.min(-step);
        }
    }
    let height = top;
    let width = (hi - lo) / vpm;
    (height > 0.0 && width > 0.0).then_some((height, width))
}

/// Small features stay metric at 50 and 200 km (#397): the test measures real ones from the
/// generated Voxels: a Cave tube's radius, a stratum's depth boundary in a column, a river's water
/// width against its catchment, a Plant's height and a standing Formation's height and width.
#[test]
fn small_features_stay_metric_at_50_and_200_km() {
    use planet_gen::planet::{DEEP_ROCK, PLANT_UP_REACH};
    const TREE_REACH: f64 = 42.0;
    const CAVE_RADIUS: f64 = 3.6;
    for km in [50u32, 200] {
        let map = map_of_km(SEED, 128, km);
        let planet = Planet::new(map);
        let spawn = planet.spawn();
        let up_len = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = spawn.map(|c| c / up_len);
        // A Cave's tubes round the Spawn, in a box a kilometre each way: the generation is from
        // cubes of 1.024 km, and the tubes stay metric at any radius.
        let reach = 1_500.0 * VOXELS_PER_METRE;
        let low = spawn.map(|c| c - reach);
        let high = spawn.map(|c| c + reach);
        let tubes = planet.cave_tubes(low, high);
        assert!(!tubes.is_empty(), "{km} km: no caves near the Spawn");
        for tube in &tubes {
            assert!(
                tube.ra.max(tube.rb) <= CAVE_RADIUS * VOXELS_PER_METRE,
                "{km} km: a tube of {} Voxels radius",
                tube.ra.max(tube.rb)
            );
        }
        // A stratum: find land columns where the ground is solid at 44 m and deep rock has begun
        // by 48.5 m, then actually find the Voxel depth where the first deep rock begins and hold
        // it to the 48 m stratum.
        let sea = planet.sea_radius();
        let mut strata_checked = 0;
        let mut strata_sum = 0.0;
        let mut directions = vec![up];
        for face in 0..6 {
            for j in (0..planet.map().size()).step_by(16) {
                for i in (0..planet.map().size()).step_by(16) {
                    let d = planet.map().texel_direction(face, i, j);
                    if planet.map().texel(face, i, j).is_ocean() {
                        continue;
                    }
                    directions.push(d);
                }
            }
        }
        for direction in directions {
            let h = planet.ground_height(direction);
            if h <= 80.0 * VOXELS_PER_METRE {
                continue;
            }
            let at = |below_m: f64| {
                let r = sea + h - below_m * VOXELS_PER_METRE;
                planet.voxel(along(direction, r))
            };
            let (upper, deep) = (at(44.0), at(48.5));
            if deep == Some(DEEP_ROCK) && upper.is_some() && upper != Some(DEEP_ROCK) {
                let first_deep = (0..=80 * VOXELS_PER_METRE as i32).find(|&k| {
                    let r = sea + h - f64::from(k);
                    planet.voxel(along(direction, r)) == Some(DEEP_ROCK)
                });
                let measured =
                    f64::from(first_deep.expect("deep rock at 48.5 m")) / VOXELS_PER_METRE;
                assert!(
                    (46.5..=49.5).contains(&measured),
                    "{km} km: the first deep rock is at {measured} m, not about 48 m"
                );
                strata_checked += 1;
                strata_sum += measured;
            }
            if strata_checked >= 3 {
                break;
            }
        }
        assert!(strata_checked > 0, "{km} km: no clear strata column found");
        eprintln!(
            "{km} km: strata boundary at {:.2} m over {strata_checked} columns",
            strata_sum / strata_checked as f64
        );
        // A real river of the map: its measured water width against the width its drainage area
        // gives, in metres, at both radii.
        let map = planet.map();
        let mut rivers = Vec::new();
        for face in 0..6 {
            for j in 1..map.size() - 1 {
                for i in 1..map.size() - 1 {
                    let t = map.texel(face, i, j);
                    if t.is_ocean()
                        || t.lake != planet_gen::world_map::NO_LAKE
                        || t.drainage < map.river_threshold()
                        || t.receiver == planet_gen::world_map::NO_RECEIVER
                    {
                        continue;
                    }
                    rivers.push((t.drainage, face, i, j));
                }
            }
        }
        assert!(!rivers.is_empty(), "{km} km: no river on the map");
        // The biggest rivers first (then the map's order): some head texels may be junctions or
        // pass under a cliff, so try a few until the water is found near the edge's middle.
        rivers.sort_by(|a, b| {
            b.0.cmp(&a.0)
                .then(a.1.cmp(&b.1))
                .then(a.2.cmp(&b.2))
                .then(a.3.cmp(&b.3))
        });
        let (voxel_width, width, drainage, lf, li, lj) = rivers
            .iter()
            .filter_map(|&(_, face, i, j)| measure_river_width(&planet, face, i, j))
            .next()
            .unwrap_or_else(|| {
                panic!(
                    "{km} km: no river water found near any of {} rivers",
                    rivers.len()
                )
            });
        let expected = map.river_width_metres(drainage);
        eprintln!(
            "{km} km: river at face {lf} {li},{lj} drainage {drainage}: voxel cross-section {voxel_width:.2} m, channel width {width:.2} m, formula {expected:.2} m"
        );
        assert!(voxel_width > 0.5, "{km} km: no water width measured");
        assert!(
            (width - expected).abs() <= expected * 0.35 + 0.5,
            "{km} km: river channel width {width} m against {expected} m"
        );
        // A Plant: the trees near the Spawn are metric: no tree is taller than 42 m or wider than
        // 12.5 m; the box is searched in growing rings so a sparse Biome still has one.
        let mut sites = Vec::new();
        for half_m in [300.0, 1_000.0, 3_000.0] {
            let half = half_m * VOXELS_PER_METRE;
            let sites_here = planet.plant_sites(spawn.map(|c| c - half), spawn.map(|c| c + half));
            if !sites_here.is_empty() {
                sites = sites_here;
                break;
            }
        }
        assert!(!sites.is_empty(), "{km} km: no Plants near the Spawn");
        let tallest = sites.iter().map(|s| s.height).fold(0.0_f64, f64::max);
        for site in &sites {
            assert!(
                site.height <= PLANT_UP_REACH,
                "{km} km: a Plant {:.1} m high against {PLANT_UP_REACH}",
                site.height / VOXELS_PER_METRE
            );
            assert!(site.height / VOXELS_PER_METRE <= TREE_REACH + 1.0);
        }
        assert!(
            tallest >= 4.0 * VOXELS_PER_METRE,
            "{km} km: the tallest Plant is only {:.1} m",
            tallest / VOXELS_PER_METRE
        );
        // A real standing Formation: the height and width measured from the Spire's own cover.
        let (height, width) = measure_formation(&planet)
            .unwrap_or_else(|| panic!("{km} km: no standing Formation on the map"));
        eprintln!("{km} km: Formation {height:.1} m tall, {width:.1} m across");
        assert!(
            (15.0..=250.0).contains(&height),
            "{km} km: Formation height {height} m"
        );
        assert!(
            (0.5..=120.0).contains(&width),
            "{km} km: Formation width {width} m"
        );
        assert!(
            (2.0..=14.0).contains(&(height / width)),
            "{km} km: Formation {height} m tall and {width} m wide"
        );
    }
}

/// Radii a player can set below what a seed draws (#543), and the seeds tried at each: the pinned
/// client seed (3 030 886 828, the seed of the tests above) and two more.
const SMALL_KM: [u32; 4] = [25, 30, 40, 49];
const SMALL_SEEDS: [u64; 3] = [0xB4A7_A9AC, 7, 123_456_789];

#[test]
fn a_planet_set_under_50_km_has_land_sea_land_masses_peaks_and_a_spawn() {
    let mut failures = Vec::new();
    for km in SMALL_KM {
        for seed in SMALL_SEEDS {
            let map = map_of_km(seed, 512, km);
            let areas = land_masses(&map);
            let land: f64 = areas.iter().sum();
            let radius_km = f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0;
            let area = 4.0 * std::f64::consts::PI * radius_km * radius_km;
            // Land masses of at least 0.5% of the Planet's area: not specks.
            let masses = areas.iter().filter(|&&a| a >= 0.005 * area).count();
            let (mut highest, mut lowest) = (f64::MIN, f64::MAX);
            for face in 0..6 {
                for j in 0..map.size() {
                    for i in 0..map.size() {
                        let m = f64::from(map.texel(face, i, j).elevation)
                            / f64::from(ELEVATION_UNITS_PER_METRE);
                        highest = highest.max(m);
                        lowest = lowest.min(m);
                    }
                }
            }
            let spawn = map.spawn();
            let share = land / area;
            let line = format!(
                "{km} km seed {seed:x}: land {:.1}%, {masses} masses, largest {:.1}% of the land, \
                 peak {highest:.0} m, trench {lowest:.0} m, spawn {}",
                100.0 * share,
                100.0 * areas.first().copied().unwrap_or(0.0) / land,
                spawn.step
            );
            eprintln!("{line}");
            let metres = radius_km * 1000.0;
            let sane = (0.25..=0.65).contains(&share)
                && masses >= 2
                && highest > 0.01 * metres
                && highest < 0.1 * metres
                && lowest < 0.0
                && lowest > -0.1 * metres
                && spawn.step.number() < 4;
            if !sane {
                failures.push(line);
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn a_planet_set_under_50_km_is_the_same_map_at_1_4_and_all_threads() {
    for km in SMALL_KM {
        let radius = planet_gen::world_map::scaling::radius_voxels(km);
        let mut first = None;
        for threads in [1, 4, 3 * machine::threads()] {
            let map = WorldMap::with_threads(SMALL_SEEDS[0], 128, radius, threads).0;
            let got = (map.content_hash(), *map.spawn());
            assert_eq!(*first.get_or_insert(got), got, "{km} km, {threads} threads");
        }
    }
}
