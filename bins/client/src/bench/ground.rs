//! The ground a real-time run was on (#309): where the Spawn is, and what the flights fly over.
//!
//! A generator change moves the Spawn, and the flights with it. #287 moved it into crystal country
//! and that hid a regression (PR #307), so every report says what ground its numbers were taken on:
//! the Spawn's direction, and for each flight the share of its path that is crystal country and the
//! mean roughness under it. The Spawn is picked from the world map as the run has it
//! (`Planet::spawn`), so a stretched relief (`--peak-m`, `--trench-m`) picks its own, and an A/B
//! between reliefs reads both reports' grounds to see that it compares like with like.
//!
//! It is a function of the world map and the paths' geometry alone: the same on every machine and
//! every run, whatever the loader did.

use planet_gen::formation::crystal_allowance;
use planet_gen::world_map::WorldMap;
use serde::Serialize;

/// The ground under one path: the share of it that is crystal country and how rough it is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PathGround {
    pub name: &'static str,
    /// Points of the path that were looked at (one a metre of a flight; a path that stays over the
    /// Spawn is its one point).
    pub samples: usize,
    /// The share of the points whose texel of the world map is crystal country
    /// (`formation::crystal_allowance`, above zero), in `[0, 1]`.
    pub crystal_country_share: f64,
    /// The mean of the map's roughness at the points, in `[0, 1]` (the field the detail is shaped
    /// by: `Texel::rough` over 255, interpolated between texels).
    pub mean_rough: f64,
}

/// The Spawn, as the world map has it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct SpawnGround {
    /// The unit vector from the Planet's centre through the Spawn.
    pub direction: [f64; 3],
    /// The texel it is in: the face (0 to 5, in the order +x, -x, +y, -y, +z, -z), and `i`, `j`.
    pub face: usize,
    pub texel: [u32; 2],
    /// The ground's height above sea level at the map's texel, in metres (the relief applied).
    pub elevation_m: f64,
    pub crystal_country: bool,
    /// The map's roughness at the Spawn, in `[0, 1]`.
    pub rough: f64,
}

/// The ground of a run: its Spawn and the ground under each of its paths that goes anywhere.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct GroundReport {
    pub spawn: SpawnGround,
    /// The flights ([`super::realtime::FLIGHTS`]), in order.
    pub flights: Vec<PathGround>,
}

impl GroundReport {
    /// The ground at `spawn` (a point from the Planet's centre, at any height) and under each of
    /// `flights`: a name and the points of the path, each a point from the centre at any height.
    /// Every flight has at least one point.
    pub fn of(map: &WorldMap, spawn: [f64; 3], flights: &[(&'static str, Vec<[f64; 3]>)]) -> Self {
        let (face, i, j) = map.locate(spawn);
        let texel = map.texel(face, i, j);
        let up = unit(spawn);
        Self {
            spawn: SpawnGround {
                direction: up,
                face,
                texel: [i, j],
                elevation_m: map.elevation_at(up) / brick_store::VOXELS_PER_METRE,
                crystal_country: crystal_allowance(&texel) > 0.0,
                rough: map.fields_at(up).rough,
            },
            flights: flights
                .iter()
                .map(|(name, points)| path_ground(map, name, points))
                .collect(),
        }
    }

    /// One line for the log: the Spawn and each flight's ground.
    pub fn summary(&self) -> String {
        let [x, y, z] = self.spawn.direction;
        let mut line = format!(
            "ground: Spawn toward ({x:.4}, {y:.4}, {z:.4}) in face {} texel {:?}, {:.0} m, rough {:.2}{}",
            self.spawn.face,
            self.spawn.texel,
            self.spawn.elevation_m,
            self.spawn.rough,
            if self.spawn.crystal_country {
                ", crystal country"
            } else {
                ""
            }
        );
        for flight in &self.flights {
            line.push_str(&format!(
                "; {}: {:.0}% crystal country, rough {:.2}",
                flight.name,
                flight.crystal_country_share * 100.0,
                flight.mean_rough
            ));
        }
        line
    }
}

fn path_ground(map: &WorldMap, name: &'static str, points: &[[f64; 3]]) -> PathGround {
    let (mut crystal, mut rough) = (0usize, 0.0);
    for &point in points {
        let up = unit(point);
        crystal += usize::from(crystal_allowance(&map.sample(up)) > 0.0);
        rough += map.fields_at(up).rough;
    }
    let n = points.len().max(1) as f64;
    PathGround {
        name,
        samples: points.len(),
        crystal_country_share: crystal as f64 / n,
        mean_rough: rough / n,
    }
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / length)
}

#[cfg(test)]
mod tests {
    use super::*;
    use planet_gen::planet::Planet;
    use planet_gen::world_map::{Relief, TEST_MAP_SIZE, TEST_RADIUS};

    fn test_map() -> WorldMap {
        WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS)
    }

    /// A path of the points `0..n` texels along the face's `i` from `from`'s texel.
    fn along_the_face(map: &WorldMap, from: (usize, u32, u32), n: u32) -> Vec<[f64; 3]> {
        let (face, i, j) = from;
        (0..n)
            .map(|k| map.texel_direction(face, (i + k).min(map.size() - 1), j))
            .collect()
    }

    #[test]
    fn the_share_and_the_roughness_are_those_of_the_texels_the_path_is_over() {
        let map = test_map();
        let size = map.size();
        // The first texel of the first face that is crystal country, and one that is not.
        let find = |country: bool| {
            (0..size)
                .flat_map(|j| (0..size).map(move |i| (0usize, i, j)))
                .find(|&(f, i, j)| (crystal_allowance(&map.texel(f, i, j)) > 0.0) == country)
        };
        let (country, plain) = (find(true), find(false));
        let Some(plain) = plain else {
            panic!("the test map has a texel that is not crystal country");
        };
        let Some(country) = country else {
            // No crystal country on the test map's first face: every path says 0.
            let report = GroundReport::of(
                &map,
                map.texel_direction(plain.0, plain.1, plain.2),
                &[("p", along_the_face(&map, plain, 4))],
            );
            assert_eq!(report.flights[0].crystal_country_share, 0.0);
            return;
        };
        let report = GroundReport::of(
            &map,
            map.texel_direction(country.0, country.1, country.2),
            &[
                (
                    "country",
                    vec![map.texel_direction(country.0, country.1, country.2)],
                ),
                (
                    "plain",
                    vec![map.texel_direction(plain.0, plain.1, plain.2)],
                ),
                (
                    "both",
                    vec![
                        map.texel_direction(country.0, country.1, country.2),
                        map.texel_direction(plain.0, plain.1, plain.2),
                    ],
                ),
            ],
        );
        assert!(report.spawn.crystal_country);
        assert_eq!(report.flights[0].crystal_country_share, 1.0);
        assert_eq!(report.flights[1].crystal_country_share, 0.0);
        assert_eq!(report.flights[2].crystal_country_share, 0.5);
        assert_eq!(report.flights[2].samples, 2);
        // The mean of two points is the mean of their roughness, which is the map's field there.
        let rough = |p: (usize, u32, u32)| map.fields_at(map.texel_direction(p.0, p.1, p.2)).rough;
        let mean = (rough(country) + rough(plain)) / 2.0;
        assert!((report.flights[2].mean_rough - mean).abs() < 1e-12);
        assert!((0.0..=1.0).contains(&report.flights[2].mean_rough));
        // The direction is the unit vector the Spawn point is on.
        let length: f64 = report.spawn.direction.iter().map(|c| c * c).sum();
        assert!((length - 1.0).abs() < 1e-12);
    }

    fn far(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).map(|k| (a[k] - b[k]).powi(2)).sum::<f64>().sqrt() > 1e-6
    }

    /// A stretched relief picks its Spawn from the stretched map (`Planet::spawn` on it), as the
    /// bench does, and does not keep the default relief's: the report's direction and height are
    /// the stretched map's. On most seeds of the test map the Spawn is the same place at every
    /// relief (the place gentle ground is picked at depends on the texels, and a stretch only
    /// changes `relief <= GENTLE` there), so one seed that does move is searched for, to show the
    /// Spawn is not carried over; and the test Planet's own, on the Spawn's seed, is held to the
    /// stretched map's height.
    #[test]
    fn a_stretched_relief_picks_its_own_spawn_and_the_report_says_where() {
        let spawn_on = |seed: u64, relief: Option<Relief>| {
            let mut map = WorldMap::with_radius(seed, TEST_MAP_SIZE, TEST_RADIUS);
            if let Some(relief) = relief {
                map = map.with_relief(relief);
            }
            // As the bench's test Planet is: without the standing Formations (#302) for its
            // ground. `Planet::spawn` is the world map's Spawn either way, found when the map was
            // built with the standing kinds' allowances.
            Planet::without_standing_kinds(map).spawn()
        };
        // The same map and relief give the same Spawn again.
        let stretch = Relief::of_metres(2_000.0, 1_000.0);
        assert_eq!(spawn_on(2, Some(stretch)), spawn_on(2, Some(stretch)));
        // Seed 2 of the test map is one whose Spawn moves with the relief (found by a scan of
        // seeds 1 to 400 at 2 km on the map of #293 with the Spawn clear of water: seed 6 was the
        // first, until the terrain wave of #417 made seed 2 the first; before the Spawn skipped water it was seed 62, and before the review's choice
        // seed 48 at 2 km; on the eroded map of #291 it was seed 51 at 2 km,
        // and seeds 3 and 31 at 12 km; on the share 0.48 map of #290 seed 31, at 2 and at 4 km).
        assert!(
            far(unit(spawn_on(2, None)), unit(spawn_on(2, Some(stretch)))),
            "the Spawn of seed 2 did not move with the relief: the generator changed, and the \
             seed that shows a Spawn that is picked again has to be found again"
        );
        // The bench's test Planet with a relief is on that map's Spawn, at that map's height
        // (the stretched ground, not the default's), and its report has the direction.
        let relief = Relief::of_metres(2_000.0, 1_000.0);
        let stretched = spawn_on(crate::SEED, Some(relief));
        let own = spawn_on(crate::SEED, None);
        let planet = super::super::stream::test_planet_with(Some(relief), None);
        let on_ground = |p: [f64; 3]| p.iter().map(|c| c * c).sum::<f64>().sqrt();
        let height_of_spawn = on_ground(planet.spawn.position) - on_ground(stretched);
        assert!(
            (height_of_spawn - 4.0 * brick_store::VOXELS_PER_METRE).abs() < 1e-6,
            "the camera is 4 m over the stretched map's ground, not another: {height_of_spawn}"
        );
        assert!(
            (on_ground(stretched) - on_ground(own)).abs() > 1.0,
            "a 2 km relief has the ground at another height than the 8 km one"
        );
        let report = GroundReport::of(&planet.map, planet.spawn.position, &[]);
        let (want, got) = (unit(stretched), report.spawn.direction);
        for a in 0..3 {
            assert!((want[a] - got[a]).abs() < 1e-9, "{got:?} against {want:?}");
        }
        assert_eq!(planet.map.relief(), relief);
    }
}
