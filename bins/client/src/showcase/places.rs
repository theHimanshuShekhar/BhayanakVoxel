//! The places of a script on a real Planet: coordinates through the world map (the tour's own
//! [`World`], whose heights and ground the look-dev tour reads) and the tour's found places by name.

use crate::bench::lookdev::tour::{self, Report, World};

use super::flight::V3;
use super::script::{Above, Places};

/// Metres under which a place over the ground is over the Planet's own ground (with its detail), and
/// over which it is over the map's elevation, which has no detail finer than 23 m: a camera up
/// there does not see the difference.
const GROUND_DETAIL_BELOW: f64 = 200.0;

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

    /// The map's height above sea level at a unit direction, in metres: what the camera keeps its
    /// clearance over.
    pub fn ground(&self) -> impl Fn(V3) -> f64 + '_ {
        |d| self.world.height(d).max(0.0)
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
