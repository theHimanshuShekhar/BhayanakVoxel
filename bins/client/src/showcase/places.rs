//! The places of a script on a real Planet: coordinates through the world map (the tour's own
//! [`World`], whose heights and ground the look-dev tour reads) and the tour's found places by name.

use crate::bench::lookdev::tour::{self, Report, World};

use super::flight::V3;
use super::script::{Above, Places};

/// Metres under which a place over the ground is over the Planet's own ground (with its detail), and
/// over which it is over the map's elevation, which has no detail finer than 23 m: a camera up
/// there does not see the difference.
const GROUND_DETAIL_BELOW: f64 = 200.0;

/// The Planet's own ground over the sea at a unit direction, in metres, with the detail that the map
/// leaves out (a camera 2 m over the ground is under it if the map's height is used), and not under the
/// sea: what the camera keeps its clearance over.
pub fn ground_over_sea(planet: &planet_gen::planet::Planet, d: V3) -> f64 {
    let at: V3 = d.map(|c| c * f64::from(planet.radius()));
    (planet.ground_height(at) / brick_store::VOXELS_PER_METRE).max(0.0)
}

/// A Planet's places, and the tour's shots found on it if any key asked for them.
pub struct PlanetPlaces<'a> {
    pub world: &'a World<'a>,
    reports: Vec<Report>,
}

impl<'a> PlanetPlaces<'a> {
    /// The places of `world`. The tour's searches (a few seconds on the 320 km Planet) run only if
    /// `needs_tour` is set.
    pub fn new(world: &'a World<'a>, needs_tour: bool) -> Self {
        let reports = if needs_tour {
            let began = std::time::Instant::now();
            let reports = tour::find(world);
            eprintln!(
                "the tour's searches took {:.1} s on {} threads",
                began.elapsed().as_secs_f64(),
                world.threads
            );
            reports
        } else {
            Vec::new()
        };
        Self { world, reports }
    }

    /// The ground's height above sea level at a unit direction, in metres (see [`ground_over_sea`]):
    /// what the camera keeps its clearance over.
    pub fn ground(&self) -> impl Fn(V3) -> f64 + '_ {
        |d| ground_over_sea(self.world.planet, d)
    }

    /// How many metres `position` (Voxels from the centre) is over the Planet's own ground, with its
    /// detail, or over the sea where the ground is under it (the tour's `eye`): negative for a camera
    /// that is in the ground.
    pub fn over_ground(&self, position: V3) -> f64 {
        let norm = |v: V3| v.iter().map(|c| c * c).sum::<f64>().sqrt();
        let eye = self.world.eye(position.map(|c| c / norm(position)), 0.0);
        (norm(position) - norm(eye)) / brick_store::VOXELS_PER_METRE
    }
}

impl Places for PlanetPlaces<'_> {
    fn sea_voxels(&self) -> f64 {
        self.world.sea_voxels()
    }

    fn lat_lon(&self, lat: f64, lon: f64, metres: f64, above: Above) -> V3 {
        let (lat, lon) = (lat.to_radians(), lon.to_radians());
        let d = [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()];
        match above {
            Above::Sea => self.world.above_sea(d, metres),
            Above::Ground if metres < GROUND_DETAIL_BELOW => self.world.eye(d, metres),
            Above::Ground => self.world.above_map(d, metres),
        }
    }

    fn tour(&self, name: &str, target: bool) -> Result<V3, String> {
        // Not one of the look-dev tour's shots: the Planet's first redwood grove (#786), seen from
        // 200 m south of its edge and 60 m up, looking at its middle 30 m up.
        // "giant grove walk" starts 30 m closer, where the flight's short walk ends.
        if name == "giant grove" || name == "giant grove walk" {
            let grove = self
                .world
                .planet
                .groves()
                .first()
                .ok_or("this Planet has no giant grove")?;
            return Ok(if target {
                self.world.eye(grove.up, 30.0)
            } else {
                let out = if name == "giant grove" { 200.0 } else { 170.0 };
                let km = (grove.radius / brick_store::VOXELS_PER_METRE + out) / 1000.0;
                let south = self.world.walk(grove.up, std::f64::consts::PI, km);
                self.world.eye(south, 60.0)
            });
        }
        // The far view's forest (#786): the look-dev "forest edge" shot is 20 km out and 3.5 km
        // up, where a tree is under a pixel. This looks at the same edge from 2.5 km back along the
        // same line, 80 m up.
        // "forest line end" is where the flight across the canopy line (#793) ends: 1.8 km back
        // from the edge, looking at a point 1 km past it.
        let line_end = name == "forest line end";
        if name == "forest hills" || line_end {
            let edge = self
                .reports
                .iter()
                .find(|r| r.name == "forest edge")
                .ok_or("the tour did not search for \"forest edge\"")?;
            let found = edge.found.as_ref().map_err(|why| {
                format!("the tour's \"forest edge\" is not on this Planet: {why}")
            })?;
            let unit = |p: V3| {
                let n = p.iter().map(|c| c * c).sum::<f64>().sqrt();
                p.map(|c| c / n)
            };
            let at = unit(found.target.resolve(self.world));
            let from = unit(found.camera.resolve(self.world));
            // The two are 20 km apart; so close, a straight mix follows the arc.
            let back = |km: f64| {
                unit(std::array::from_fn(|i| {
                    at[i] + (from[i] - at[i]) * (km / 20.0)
                }))
            };
            return Ok(match (target, line_end) {
                (true, false) => {
                    eprintln!("forest hills: {}", found.note);
                    self.world.eye(at, 10.0)
                }
                (true, true) => self.world.eye(back(-1.0), 10.0),
                (false, false) => self.world.eye(back(2.5), 80.0),
                (false, true) => self.world.eye(back(1.8), 80.0),
            });
        }
        let exact: Vec<&Report> = self.reports.iter().filter(|r| r.name == name).collect();
        let found = if exact.is_empty() {
            self.reports
                .iter()
                .filter(|r| r.name.contains(name))
                .collect()
        } else {
            exact
        };
        let [report] = found.as_slice() else {
            let names: Vec<&str> = self.reports.iter().map(|r| r.name).collect();
            return Err(match found.len() {
                0 => format!("the tour has no shot called {name:?} (its shots: {names:?})"),
                _ => format!("{name:?} names more than one of the tour's shots; say more of it"),
            });
        };
        let found = report
            .found
            .as_ref()
            .map_err(|why| format!("the tour's {:?} is not on this Planet: {why}", report.name))?;
        let spot = if target { found.target } else { found.camera };
        Ok(spot.resolve(self.world))
    }
}

#[cfg(test)]
mod tests {
    use planet_gen::planet::Planet;
    use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};

    use super::super::flight::Flight;
    use super::super::script::Script;
    use super::*;

    /// The starter path (`showcase.toml`) on `planet`: every place found, a flight built from them (the
    /// looks turn less than the flight allows between keys), and the camera over the Planet's own
    /// ground at every frame of `fps`, sampled the way the offline mode draws them. Returns the flight's
    /// length in seconds and the lowest the camera was over the ground, in metres.
    ///
    /// With `only_found`, the keys at places that this Planet has not got (the test Planet has no cliff
    /// 400 m high) are left out, and what is left is flown.
    fn fly_the_starter(
        planet: &Planet,
        fps: u32,
        only_found: bool,
    ) -> Result<(f64, f64, usize), String> {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../showcase.toml"))
                .map_err(|e| e.to_string())?;
        let mut script = Script::parse(&text)?;
        let world = World::new(planet, machine::bulk_threads());
        let places = PlanetPlaces::new(&world, true);
        if only_found {
            let there = |spot: &super::super::script::Spot| {
                spot.tour.as_deref().is_none_or(|name| {
                    places.tour(name, false).is_ok() && places.tour(name, true).is_ok()
                })
            };
            script.key.retain(|k| there(&k.at) && there(&k.look));
            script.key[0].duration = None;
        }
        let keys = script.resolve(&places)?;
        let flight = Flight::new(&keys, script.settings(&places))?;
        let ground = places.ground();
        let mut lowest = f64::MAX;
        for n in 0..flight.frames(fps) {
            let pose = flight.pose_at(flight.frame_time(n, fps), Some(&ground));
            lowest = lowest.min(places.over_ground(pose.position));
        }
        Ok((flight.duration(), lowest, keys.len()))
    }

    /// The path that ships can never again be one that its own flight refuses (it was, at #385's first
    /// run on the 4090: two keys looked 169 degrees apart), on the test Planet, where the tour finds
    /// what it can. A place that the test Planet has not got is the tour's MISSING and stops the
    /// test with its name, so this holds the starter to the tour's shots that every Planet has.
    #[test]
    fn the_starter_path_is_a_flight_that_stays_over_the_ground_on_the_test_planet() {
        let planet = Planet::new(WorldMap::with_radius(
            crate::SEED,
            TEST_MAP_SIZE,
            TEST_RADIUS,
        ));
        let (seconds, lowest, keys) =
            fly_the_starter(&planet, 10, true).expect("the starter is a flight");
        eprintln!(
            "the starter on the test Planet: {keys} keys, {seconds:.0} s, lowest {lowest:.1} m over the ground"
        );
        assert!(
            keys >= 4,
            "only {keys} of the starter's keys are on the test Planet"
        );
        assert!(lowest >= 0.0, "the camera is {lowest} m under the ground");
    }

    /// The same on the real Planet, at the 60 frames a second of the starter, which is the 4090's run
    /// in miniature.
    #[test]
    #[ignore = "makes the 320 km world map (25 s cold, from the cache after) and runs the tour's searches"]
    fn the_starter_path_is_a_flight_that_stays_over_the_ground_on_the_real_planet() {
        let planet = Planet::new(crate::world_map().0);
        let (seconds, lowest, keys) =
            fly_the_starter(&planet, 60, false).expect("the starter is a flight");
        assert_eq!(keys, 8, "every key of the starter is on the real Planet");
        eprintln!(
            "the starter on the real Planet: {seconds:.0} s, lowest {lowest:.1} m over the ground"
        );
        assert!(lowest >= 0.0, "the camera is {lowest} m under the ground");
    }
}
