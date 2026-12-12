//! The three sites of `lookdev-sites.toml` (#364) on the client's own map: a Biome border, the
//! steepest face and the highest summit, found as the tour's searches are: a pure function of the map,
//! on the survey's nodes in order, in pieces of a fixed size (the same at 1, 4 and all threads).
//!
//! #294's golden bricks are **not** these places: the generator's golden test makes its Planet from its
//! own seed (`0x5EED_B41A_2024`), and the client's seed is `0xB4A7_A9AC`, so a golden brick's place is
//! sea or a plain here. These are the same three kinds of place, found on the Planet the client draws.

use brick_store::VOXELS_PER_METRE;

use super::world::{PIECE, Survey, V3, World, lat_lon, mul, norm};

/// Metres between the two ends of the run that a slope is taken over (twice this), on the Planet's own
/// ground, which has the detail that the map leaves out.
pub const SLOPE_BASE_M: f64 = 40.0;

/// A site: where, and what it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub direction: V3,
    /// The ground's height over the sea there, in metres.
    pub height_m: f64,
    /// What the site has, for the comment in the file.
    pub note: String,
}

/// The three sites.
#[derive(Clone, Debug, PartialEq)]
pub struct Sites {
    pub border: Site,
    pub steep: Site,
    pub summit: Site,
}

/// The ground's height over the sea at a unit direction, in metres, with its detail.
pub fn ground_m(world: &World, d: V3) -> f64 {
    world.planet.ground_height(mul(d, world.sea_voxels())) / VOXELS_PER_METRE
}

/// The steepest slope of the ground at `d`, in degrees, over runs of twice `base_m` along north and east
/// (the gradient's size), read from `height` in metres at a direction.
pub fn slope_degrees(world: &World, d: V3, base_m: f64, height: &dyn Fn(V3) -> f64) -> f64 {
    let km = base_m / 1000.0;
    let rise = |bearing: f64| {
        (height(world.walk(d, bearing, km))
            - height(world.walk(d, bearing + std::f64::consts::PI, km)))
            / (2.0 * base_m)
    };
    let (north, east) = (rise(0.0), rise(std::f64::consts::FRAC_PI_2));
    north.hypot(east).atan().to_degrees()
}

/// The map's height over the sea at `d`, in metres.
fn map_m(world: &World, d: V3) -> f64 {
    world.height(d)
}

/// Climbs from `d` over the map's texels to a texel higher than every one within eight of it (about
/// 1.8 km). The map's height is bilinear between the texels' centres, so that is where its tops are:
/// no point within 500 m of it is higher.
fn climb(world: &World, d: V3) -> V3 {
    let size = i64::from(world.map.size());
    let (face, i, j) = world.map.locate(d);
    let (mut i, mut j) = (i64::from(i), i64::from(j));
    let at = |i: i64, j: i64| world.map.texel_direction(face, i as u32, j as u32);
    let mut here = map_m(world, at(i, j));
    // A top that is at a face's edge is not climbed over it: the survey's best node is not at one.
    for _ in 0..10_000 {
        let mut best = (here, i, j);
        for (di, dj) in (-8..=8).flat_map(|di| (-8..=8).map(move |dj| (di, dj))) {
            let (ni, nj) = (i + di, j + dj);
            if !(0..size).contains(&ni) || !(0..size).contains(&nj) {
                continue;
            }
            let h = map_m(world, at(ni, nj));
            if h > best.0 {
                best = (h, ni, nj);
            }
        }
        if best.1 == i && best.2 == j {
            break;
        }
        (here, i, j) = best;
    }
    at(i, j)
}

/// The highest summit: the highest node of the survey, climbed to the top of its hill.
fn summit(world: &World, survey: &Survey) -> Result<Site, String> {
    let (k, _, ()) = survey
        .best(survey.len(), |k| Some((survey.height[k], ())))
        .ok_or("the survey has no node")?;
    let top = climb(world, survey.dirs[k]);
    let height_m = ground_m(world, top);
    Ok(Site {
        direction: top,
        height_m,
        note: format!("the highest of the map, {height_m:.0} m over the sea"),
    })
}

/// The steepest face of the land: the 64 nodes of the survey whose map is steepest, each looked at on
/// the Planet's own ground over a lattice of 5 by 5 points 125 m apart, and the steepest of those.
fn steep(world: &World, survey: &Survey) -> Result<Site, String> {
    let nodes: Vec<usize> = (0..survey.len()).collect();
    let map_slope = machine::par_map(&nodes, PIECE, world.threads, |&k| {
        let d = survey.dirs[k];
        if survey.height[k] < 100.0 {
            return 0.0;
        }
        slope_degrees(world, d, 250.0, &|p| map_m(world, p))
    });
    let mut order = nodes;
    order.sort_by(|&a, &b| map_slope[b].total_cmp(&map_slope[a]).then(a.cmp(&b)));
    let ground = |p: V3| ground_m(world, p);
    let mut best: Option<(f64, V3)> = None;
    for &k in order.iter().take(64) {
        let d = survey.dirs[k];
        for i in -2..=2 {
            for j in -2..=2 {
                let (east, north) = (f64::from(i) * 0.125, f64::from(j) * 0.125);
                let p = world.walk(world.walk(d, 0.0, north), std::f64::consts::FRAC_PI_2, east);
                if ground(p) < 100.0 {
                    continue;
                }
                let slope = slope_degrees(world, p, SLOPE_BASE_M, &ground);
                if best.is_none_or(|(s, _)| slope > s) {
                    best = Some((slope, p));
                }
            }
        }
    }
    let (slope, d) = best.ok_or("no land in the survey")?;
    let height_m = ground_m(world, d);
    Ok(Site {
        direction: d,
        height_m,
        note: format!(
            "the steepest face of the 64 steepest nodes, a slope of {slope:.0} degrees at {height_m:.0} m over the sea"
        ),
    })
}

/// A Biome border on land: the first node in order that has a node's neighbour 1 km away (north, east,
/// south or west) in another Biome, both on land between 20 m and 1 200 m over the sea and on ground
/// that can be stood on (under 12 degrees), found to a metre by halving the distance between them.
fn border(world: &World, survey: &Survey) -> Result<Site, String> {
    let biome = |d: V3| world.map.sample(d).biome;
    let land = |d: V3| (20.0..1_200.0).contains(&map_m(world, d));
    for (k, &d) in survey.dirs.iter().enumerate() {
        if !land(d) {
            continue;
        }
        for quarter in 0..4 {
            let bearing = f64::from(quarter) * std::f64::consts::FRAC_PI_2;
            let far = world.walk(d, bearing, 1.0);
            if !land(far) || biome(far) == biome(d) {
                continue;
            }
            // Between `near` (the node's Biome) and `far` (another): halve till they are metres
            // apart. Biomes are texels, so the flip is the first texel edge on the way.
            let (mut near_km, mut far_km) = (0.0, 1.0);
            for _ in 0..10 {
                let mid = (near_km + far_km) / 2.0;
                if biome(world.walk(d, bearing, mid)) == biome(d) {
                    near_km = mid;
                } else {
                    far_km = mid;
                }
            }
            let at = world.walk(d, bearing, (near_km + far_km) / 2.0);
            let ground = |p: V3| ground_m(world, p);
            if slope_degrees(world, at, SLOPE_BASE_M, &ground) > 12.0 {
                continue;
            }
            let height_m = ground(at);
            return Ok(Site {
                direction: at,
                height_m,
                note: format!(
                    "biome {} meets biome {} (node {k}), {height_m:.0} m over the sea",
                    biome(d).0,
                    biome(far).0
                ),
            });
        }
    }
    Err("no Biome border on land".into())
}

/// The three sites of the map `world` reads.
pub fn find(world: &World) -> Result<Sites, String> {
    let survey = Survey::new(world);
    Ok(Sites {
        border: border(world, &survey)?,
        steep: steep(world, &survey)?,
        summit: summit(world, &survey)?,
    })
}

/// The latitude and longitude of a site, in degrees, to five places (about a metre).
fn lat_lon_text(d: V3) -> String {
    let (lat, lon) = lat_lon(norm(d));
    format!("lat = {lat:.5}, lon = {lon:.5}")
}

/// `lookdev-sites.toml`, for `sites`.
pub fn source(sites: &Sites) -> String {
    let mut out = String::from(
        "# Three sites of the kinds #294's goldens name (docs/terrain.md; `crates/planet-gen/tests/golden.rs`) on\n\
         # the client's own Planet (seed 0xB4A7A9AC): a Biome border, the steepest face of the land and the highest\n\
         # summit, each at eye height and from 500 m. The golden bricks themselves are of the golden test's own\n\
         # seed and are sea or plains here. Recorded by `record_the_showcase_sites` (an ignored test of\n\
         # `bench/lookdev/tour/sites.rs`), held by `the_recorded_sites_are_land_of_the_kind_they_name`.\n\
         #\n\
         #   client lookdev --out DIR --shots lookdev-sites.toml        (the 4090: 1280x720, 64 spp)\n\
         #   client lookdev --out DIR --shots lookdev-sites.toml --size 480x270 --spp 16    (a quick look)\n",
    );
    for (name, site) in [
        ("biome border", &sites.border),
        ("steep face", &sites.steep),
        ("summit", &sites.summit),
    ] {
        let place = lat_lon_text(site.direction);
        for (label, height, pitch) in [("eye height", 2, 0), ("500 m", 500, -25)] {
            out += &format!(
                "\n# {}\n[[shot]]\nname = \"{name}, {label}\"\nat = {{ {place}, height = {height} }}\nlook = {{ bearing = 0, pitch = {pitch} }}\n",
                site.note
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use planet_gen::planet::Planet;

    /// Finds the three sites on the real map and writes `lookdev-sites.toml` (to `RECORD_TO`, or
    /// prints it): `RECORD_TO=lookdev-sites.toml cargo test --release -p client --bin client -- --ignored
    /// record_the_showcase_sites`.
    #[test]
    #[ignore = "makes the 320 km world map (25 s cold, from the cache after) and searches it"]
    fn record_the_showcase_sites() {
        let planet = Planet::new(crate::world_map().0);
        let world = World::new(&planet, machine::bulk_threads());
        let sites = find(&world).expect("the three sites");
        let text = source(&sites);
        match std::env::var_os("RECORD_TO") {
            Some(path) => std::fs::write(path, text).expect("write the sites"),
            None => println!("{text}"),
        }
    }

    /// The sites are the same at 1, 4 and all threads.
    #[test]
    #[ignore = "makes the 320 km world map (25 s cold, from the cache after) and searches it three times"]
    fn the_sites_are_the_same_at_1_4_and_all_threads() {
        let planet = Planet::new(crate::world_map().0);
        let at = |threads| find(&World::new(&planet, threads)).expect("the three sites");
        let one = at(1);
        assert_eq!(one, at(4));
        assert_eq!(one, at(machine::bulk_threads()));
    }
}
