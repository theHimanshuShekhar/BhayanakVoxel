//! The Planet's landscape holds the metric claims of ADR 0008 at the real radius, sampled at
//! fixed places: the sea is at sea level, nothing is higher than about 8 km, caves are as big as
//! they are said to be, there are several continents and many islands, and the Spawn is on land. The world map is a
//! coarse one (256 texels a face) of the same Planet: its noise is the same, only sampled at fewer
//! places.

use brick_store::{VOXELS_PER_METRE, VoxelCoord};
use planet_gen::biomes;
use planet_gen::planet::{ICE, Planet, WATER};
use planet_gen::world_map::{
    ELEVATION_UNITS_PER_METRE, Family, SEA_LEVEL, TEST_RADIUS, WORLD_RADIUS, WorldMap,
};
use std::sync::OnceLock;

const SEED: u64 = 0x5EED_B41A_2024;
const MAP_SIZE: u32 = 256;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::generate(SEED, MAP_SIZE)))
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
fn the_radius_is_320_km() {
    assert_eq!(WORLD_RADIUS, 320_000 * VOXELS_PER_METRE as i32);
    assert_eq!(planet().radius(), WORLD_RADIUS);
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
    let sea = planet().sea_radius();
    let (mut checked, mut worst) = (0, 0.0_f64);
    for place in PLACES {
        let d = direction(place);
        let height = planet().ground_height(d);
        // Down from 10 m over the ground, a Voxel at a time, to the first that is solid and
        // neither water nor sea ice: the ground itself.
        let mut found = None;
        let mut at = height + 10.0 * VOXELS_PER_METRE;
        while at > height - 10.0 * VOXELS_PER_METRE {
            if planet()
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
    // The map's peaks are 8 km at most (the tall relief, #287), and the detail adds 20 m to them.
    assert!(highest / VOXELS_PER_METRE <= 8_020.0, "{highest}");
    assert!(highest / VOXELS_PER_METRE >= 6_000.0, "{highest}");
    assert!(lowest / VOXELS_PER_METRE >= -4_020.0, "{lowest}");
    assert!(lowest / VOXELS_PER_METRE <= -3_200.0, "{lowest}");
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
/// least. Since #290 the plates and splines make a few continents and islands of a few tens of
/// km: 20 measured on this seed on the 256 map (24 before the plates' edges were mixed), so 18 is
/// held.
const MASSES: usize = 18;

/// The median equivalent diameter of those land masses, in km: 52.1 measured on this seed (46.2
/// before the plates' edges were mixed).
const MEDIAN_DIAMETER_KM: std::ops::RangeInclusive<f64> = 40.0..=65.0;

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
    // About 45% of the Planet's 1.29 million km² is land: the ocean share is 55%.
    let land: f64 = areas.iter().sum();
    assert!((500_000.0..=700_000.0).contains(&land), "{land} km²");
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

/// The owner's decision of 2026-11-29 (ADR 0008): 4 to 8 continents on a seed, and no
/// supercontinent (one test a seed, so that they run side by side). A continent is a land mass of 20 000 km² or more (the prototype's measure),
/// and the claim is held on the three seeds the ticket's measures were made on, on the map of
/// [`CONTINENT_MAP_SIZE`]: 6, 6 and 5 continents, the largest 28.4%, 34.8% and 26.2% of the land
/// (7.2 points under the bound at the least). Other seeds are not held to it: of eighteen seeds at
/// 1024, 15 have 4 to 8 continents and a largest of at most 42% (`docs/terrain.md`), where two
/// continental groups fuse at a neck, which is a known limit of the model.
fn four_to_eight_continents_and_no_supercontinent(seed: u64) {
    let areas = land_masses(&WorldMap::generate(seed, CONTINENT_MAP_SIZE));
    let land: f64 = areas.iter().sum();
    let continents = areas.iter().filter(|&&a| a >= 20_000.0).count();
    assert!(
        (4..=8).contains(&continents),
        "seed {seed}: {continents} continents"
    );
    assert!(
        areas[0] <= 0.42 * land,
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
    // A cold, wet summit has a snow Biome (its range's, or its plain's).
    assert!(
        sets[0].1 == 0.0 || share(0) >= 0.85,
        "seed {seed}: cold, wet summits: {:.1}% snow",
        100.0 * share(0)
    );
    // The tropics' giants and the cold land: map-wide, a seed may have little of either.
    for (k, what) in [
        (1, "tropical land above 4.6 km"),
        (2, "land colder than -10 C"),
    ] {
        assert!(
            sets[k].1 == 0.0 || share(k) >= 0.85,
            "seed {seed}: {what}: {:.1}% snow Biomes",
            100.0 * share(k)
        );
    }
    assert!(sets[2].1 > 0.0, "seed {seed} has land colder than -10 C");
    assert!(
        sets[3].1 == 0.0 || share(3) >= 0.85,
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
    let at = |h: f64| planet().voxel(along(d, sea + h));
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
