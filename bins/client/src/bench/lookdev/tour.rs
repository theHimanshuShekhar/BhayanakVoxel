//! The look-dev tour (#239, #288): `client lookdev --tour --out DIR`, the shots that every terrain
//! step is judged by on the 4090. Each shot **searches the world map for its feature** and frames
//! it, so the tour follows the terrain whatever the generator makes (`docs/terrain.md`, "The
//! look-dev tour"). A shot whose feature is not on the map is reported, on stderr and on the sheet,
//! and the tour goes on.
//!
//! The searches are ported from the landform prototype (#246: `landform.rs`) and the rivers and
//! lakes prototype (#206: `rivers_proto.rs`), one function for each shot, below. Each reads the
//! Planet through `planet_gen`'s public API ([`World`], and for the crystal cave
//! `Planet::crystal_sites`), and each is a pure function of the seed and the map:
//! - it scans the survey's nodes in a fixed order, and breaks a tie by the lowest index;
//! - it runs on `machine::bulk_threads()` in pieces of a fixed size ([`world::PIECE`] nodes),
//!   never one piece for each thread, and folds the pieces' answers in piece order.
//!
//! A test runs the whole tour's search at 1, 4 and all threads and holds the answers equal.
//!
//! **What counts as there.** The prototype wrote its thresholds for an 8 km relief ("a range is
//! 6 km"). Here a height of a landform (a range, a valley's relief, a canyon's depth) is a share of
//! the map's own peak ([`World::relief`]), so the shots mean the same on today's 2 km relief and
//! on the spec's 8 km one; the thresholds that are about the coast (the sea, a river's mouth) are
//! not. Below its threshold, a feature is not there, and the sheet says what the best was.
//!
//! **What does not exist yet.** A search for a field that the map does not have reports its shot
//! missing, with the ticket that adds it: a volcano (#299), a sky island (#303), an underground
//! river (#300) and a lake (#291). The ticket that adds a feature replaces its function here.

use std::error::Error;
use std::f64::consts::{FRAC_PI_2, PI};
use std::path::PathBuf;

use brick_store::{VOXELS_PER_METRE, VoxelCoord};
use planet_gen::biomes::temperature_celsius;
use planet_gen::formation::crystal_allowance;
use planet_gen::planet::{CrystalSite, Place, Planet, tangents};
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, Family, NO_LAKE};

pub use self::world::World;
use self::world::{Survey, V3, add, dot, frame, lat_lon, mul, norm};
use super::run::Options;

mod aim;
mod forests;
pub(crate) mod sheet;
mod shoot;
#[cfg(test)]
pub mod sites;
mod world;

/// The tour's own sun at noon, and at dusk (the sun 1 degree up), in degrees.
const NOON: f64 = 60.0;
const DUSK: f64 = 1.0;

/// Where the camera, its target or the ring of ground that is built is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    /// `alt` metres above sea level in a direction.
    Sea(V3, f64),
    /// `alt` metres above the world map's elevation (what a camera far above the ground needs).
    Map(V3, f64),
    /// `alt` metres above the Planet's ground, which has the detail the map leaves out: for a
    /// camera that stands on it.
    Eye(V3, f64),
    /// A point in Voxels from the Planet's centre.
    At(V3),
}

impl Spot {
    /// The point, in Voxels from the centre.
    pub fn resolve(&self, world: &World) -> V3 {
        match *self {
            Spot::Sea(d, alt) => world.above_sea(d, alt),
            Spot::Map(d, alt) => world.above_map(d, alt),
            Spot::Eye(d, alt) => world.eye(d, alt),
            Spot::At(p) => p,
        }
    }
}

/// The sun of a shot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sun {
    /// This many degrees above the horizon, in the shot's own frame (see `run::sun_at`).
    Elevation(f64),
    /// From this direction, which is where the camera sees the Planet from space: an elevation
    /// from the horizon means nothing there, and the exposure is fixed.
    From(V3),
}

/// What a search found for a shot.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    /// What the search found, for the sheet.
    pub note: String,
    pub camera: Spot,
    pub target: Spot,
    /// The place the level 0 ring is built round.
    pub site: Spot,
    pub sun: Sun,
    /// How much of the game's haze the look keeps (see `shoot::look`): `None` is all of it, as
    /// the caves have it; `Some(0.0)` is none, as from orbit.
    pub haze: Option<f32>,
    /// A cave: lit by its crystals alone, so the Reference takes more samples.
    pub cave: bool,
}

/// What the tour says of a shot.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    pub name: &'static str,
    /// What the dev is to judge in it.
    pub subject: &'static str,
    pub found: Result<Found, String>,
}

/// A shot: its name, what it is about, and the search that finds its place.
struct Shot {
    name: &'static str,
    subject: &'static str,
    search: fn(&Tour) -> Result<Found, String>,
}

/// The shots of #239 in order (the range twice: at noon and at dusk), with #206's lake shot and
/// the four of the Plants (#205).
const SHOTS: [Shot; 18] = [
    Shot {
        name: "orbit",
        subject: "the whole Planet from 2.3 radii, the biggest continent facing the camera",
        search: orbit,
    },
    Shot {
        name: "30 km over the continent",
        subject: "30 km up over the biggest continent, looking north across it",
        search: continent,
    },
    Shot {
        name: "greatest range, noon",
        subject: "the greatest range from 5 km up, 20 km out, aimed at the highest peak",
        search: range_at_noon,
    },
    Shot {
        name: "greatest range, dusk",
        subject: "the same view at dusk, the sun 1 degree up",
        search: range_at_dusk,
    },
    Shot {
        name: "valley floor",
        subject: "a valley floor at eye height, looking up at the peaks",
        search: valley_floor,
    },
    Shot {
        name: "river mouth",
        subject: "the biggest drainage reaching the sea, from 1.2 km offshore, 120 m up, looking at its water (#292)",
        search: river_mouth,
    },
    Shot {
        name: "canyon rim",
        subject: "standing on the rim of the deepest gorge found, looking down it",
        search: canyon_rim,
    },
    Shot {
        name: "cliff coast",
        subject: "the highest cliff that ends in the sea, from 1.2 to 3 km offshore, 100 m up, the sea below and the cliff above",
        search: cliff_coast,
    },
    Shot {
        name: "plateau edge",
        subject: "the edge of a plateau seen from the lowland, 12 km out",
        search: plateau_edge,
    },
    Shot {
        name: "volcano",
        subject: "a volcano and its caldera",
        search: volcano,
    },
    Shot {
        name: "sky island",
        subject: "a sky island, from below and to the side",
        search: sky_island,
    },
    Shot {
        name: "underground river",
        subject: "a river in a karst cave, from its bank",
        search: underground_river,
    },
    Shot {
        name: "crystal cave",
        subject: "the crystal cave with the most clusters round one, lit by its own crystals",
        search: crystal_cave,
    },
    Shot {
        name: "lake",
        subject: "the biggest lake from 500 m above its shore, looking across it (#206, #291)",
        search: lake,
    },
    Shot {
        name: "forest floor",
        subject: "the floor of a temperate forest at eye height, looking at a trunk 12 m away (#205)",
        search: forests::forest_floor,
    },
    Shot {
        name: "snowy conifers",
        subject: "conifers in snow from 50 m, the tallest in the middle (#205)",
        search: forests::snowy_conifers,
    },
    Shot {
        name: "jungle canopy",
        subject: "a jungle's canopy from 500 m up and 500 m back (#205)",
        search: forests::jungle_canopy,
    },
    Shot {
        name: "forest edge",
        subject: "a forest's edge, with open land beside it, from 20 km and 1.5 km up (#205)",
        search: forests::forest_edge,
    },
];

/// The names of the shots, in order.
#[cfg(test)]
pub fn names() -> impl Iterator<Item = &'static str> {
    SHOTS.iter().map(|s| s.name)
}

/// The inputs that more than one search needs, found once.
pub struct Tour<'a> {
    pub world: &'a World<'a>,
    survey: Survey<'a>,
    continent: Option<Continent>,
    peak: Option<Peak>,
}

/// The biggest land mass of the survey.
struct Continent {
    /// The member nearest the centre, so that a camera is over land.
    nearest: V3,
    /// The direction of the sum of the members.
    centre: V3,
    nodes: usize,
}

/// The highest ground of the map.
struct Peak {
    dir: V3,
    metres: f64,
}

impl<'a> Tour<'a> {
    pub fn new(world: &'a World<'a>) -> Tour<'a> {
        let survey = Survey::new(world);
        let continent = biggest_continent(&survey);
        let peak = highest_peak(&survey);
        Tour {
            world,
            survey,
            continent,
            peak,
        }
    }

    /// Nodes in the survey.
    pub fn nodes(&self) -> usize {
        self.survey.len()
    }
}

/// Every shot's search, in order: where it is, or why it is not there.
pub fn find(world: &World) -> Vec<Report> {
    let tour = Tour::new(world);
    SHOTS
        .iter()
        .map(|shot| Report {
            name: shot.name,
            subject: shot.subject,
            found: (shot.search)(&tour),
        })
        .collect()
}

// The shared inputs --------------------------------------------------------------------------

/// The biggest land mass: land nodes (the map's family is not the ocean's, #290) joined to the
/// ones within 3.2 km, which are the eight round a node of a lattice 2 km apart.
fn biggest_continent(survey: &Survey) -> Option<Continent> {
    let n = survey.len();
    let land: Vec<bool> = survey.family.iter().map(|&f| f != Family::Ocean).collect();
    let nodes: Vec<usize> = (0..n).collect();
    // The land nodes that are within 3.2 km and have a higher index: each joined pair once.
    let links: Vec<Vec<u32>> = machine::par_map(&nodes, world::PIECE, survey.world.threads, |&k| {
        if !land[k] {
            return Vec::new();
        }
        let near = survey.near(survey.dirs[k], 3.2);
        near.into_iter()
            .filter(|&m| m > k && land[m])
            .map(|m| m as u32)
            .collect()
    });
    // Union-find, the smaller index the root: integers only, so the order cannot change it.
    let mut parent: Vec<u32> = (0..n as u32).collect();
    fn root(parent: &mut [u32], mut k: u32) -> u32 {
        while parent[k as usize] != k {
            parent[k as usize] = parent[parent[k as usize] as usize];
            k = parent[k as usize];
        }
        k
    }
    for (k, links) in links.iter().enumerate() {
        for &m in links {
            let (a, b) = (root(&mut parent, k as u32), root(&mut parent, m));
            parent[a.max(b) as usize] = a.min(b);
        }
    }
    let mut size = vec![0usize; n];
    for k in (0..n).filter(|&k| land[k]) {
        size[root(&mut parent, k as u32) as usize] += 1;
    }
    let mut biggest: Option<(usize, usize)> = None;
    for (k, &s) in size.iter().enumerate() {
        if s > 0 && biggest.is_none_or(|b| s > b.1) {
            biggest = Some((k, s));
        }
    }
    let (id, nodes) = biggest?;
    let members: Vec<usize> = (0..n)
        .filter(|&k| land[k] && root(&mut parent, k as u32) as usize == id)
        .collect();
    let centre = norm(
        members
            .iter()
            .fold([0.0; 3], |sum, &k| add(sum, survey.dirs[k])),
    );
    let mut nearest = (members[0], f64::MIN);
    for &k in &members {
        let near = dot(survey.dirs[k], centre);
        if near > nearest.1 {
            nearest = (k, near);
        }
    }
    Some(Continent {
        nearest: survey.dirs[nearest.0],
        centre,
        nodes,
    })
}

/// The highest node of the Range family (the greatest range's summit), refined on the map's own
/// texels: a square of 24 km round it, every 250 m.
fn highest_peak(survey: &Survey) -> Option<Peak> {
    let w = survey.world;
    let (top, height, ()) = survey.best(survey.len(), |k| {
        (survey.family[k] == Family::Range).then_some((survey.height[k], ()))
    })?;
    if height <= 0.0 {
        return None;
    }
    let mut peak = Peak {
        dir: survey.dirs[top],
        metres: height,
    };
    for i in -48..=48 {
        for j in -48..=48 {
            let d = w.walk(
                w.walk(survey.dirs[top], FRAC_PI_2, f64::from(i) * 0.25),
                0.0,
                f64::from(j) * 0.25,
            );
            let metres = w.height(d);
            if metres > peak.metres {
                peak = Peak { dir: d, metres };
            }
        }
    }
    Some(peak)
}

/// The bearing, of `bearings` evenly spaced from north, along which the ground `km` away is lowest
/// (the first, if two are as low).
fn lowest_way(w: &World, d: V3, km: f64, bearings: u32) -> f64 {
    let mut lowest = (0.0, f64::MAX);
    for b in World::headings(bearings) {
        let h = w.height(w.walk(d, b, km));
        if h < lowest.1 {
            lowest = (b, h);
        }
    }
    lowest.0
}

fn degrees(d: V3) -> String {
    let (la, lo) = lat_lon(d);
    format!("{la:.1} N {lo:.1} E")
}

// 1. The whole Planet ------------------------------------------------------------------------

/// A camera 2.3 radii out, over the biggest continent.
fn orbit(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let over = t.continent.as_ref().map_or([0.0, 0.0, 1.0], |c| c.centre);
    Ok(Found {
        note: t
            .continent
            .as_ref()
            .map_or("no land".into(), |_| format!("facing {}", degrees(over))),
        camera: Spot::At(mul(over, w.sea_voxels() * 2.3)),
        target: Spot::At([0.0; 3]),
        site: Spot::Eye(over, 0.0),
        sun: Sun::From(norm(add(mul(over, 0.85), mul(frame(over).0, 0.5)))),
        haze: Some(0.0),
        cave: false,
    })
}

// 2. Over the continent ----------------------------------------------------------------------

/// 30 km up, 45 km south of the biggest continent's middle, looking north across it.
fn continent(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let c = t.continent.as_ref().ok_or("there is no land on the map")?;
    let camera = w.walk(c.nearest, PI, 45.0);
    let km2 = c.nodes as f64 * w.area_km2() / t.nodes() as f64;
    Ok(Found {
        note: format!(
            "the biggest land mass has {:.1}% of the survey's nodes (about {km2:.0} km2), middle at {}",
            c.nodes as f64 / t.nodes() as f64 * 100.0,
            degrees(c.centre)
        ),
        camera: Spot::Map(camera, 30_000.0),
        target: Spot::Map(w.walk(c.nearest, 0.0, 40.0), 0.0),
        site: Spot::Eye(camera, 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.005),
        cave: false,
    })
}

// 3. The greatest range ----------------------------------------------------------------------

/// How far from the peak the range is seen from, in km.
const RANGE_DISTANCE_KM: f64 = 20.0;

/// The greatest range from 5 km up, 20 km out on the lowest side, aimed at the highest peak.
fn range(t: &Tour, sun: f64) -> Result<Found, String> {
    let w = t.world;
    let peak = t.peak.as_ref().ok_or("there is no land on the map")?;
    let side = lowest_way(w, peak.dir, RANGE_DISTANCE_KM, 16);
    let camera = w.walk(peak.dir, side, RANGE_DISTANCE_KM);
    let up = 5_000f64.max(w.height(camera) + 800.0);
    let high = w.relief(6_000.0);
    let massif = t
        .survey
        .near(peak.dir, 80.0)
        .iter()
        .filter(|&&k| t.survey.height[k] > high)
        .count();
    Ok(Found {
        note: format!(
            "highest peak {:.0} m at {}; {massif} survey nodes above {high:.0} m within 80 km; the camera is {up:.0} m up",
            peak.metres,
            degrees(peak.dir)
        ),
        camera: Spot::Sea(camera, up),
        target: Spot::Sea(peak.dir, peak.metres),
        site: Spot::Eye(camera, 0.0),
        sun: Sun::Elevation(sun),
        haze: Some(0.0075),
        cave: false,
    })
}

/// The range shot at `elevation` with the camera `height` metres over the map's ground at its
/// place (#422's haze board): the range that `range` finds, from a lower or higher camera.
pub(crate) fn haze_range(world: &World, elevation: f64, height: f64) -> Result<Found, String> {
    let tour = Tour::new(world);
    let base = range(&tour, elevation)?;
    let dir = match base.camera {
        Spot::Sea(d, _) | Spot::Map(d, _) | Spot::Eye(d, _) => d,
        Spot::At(_) => return Err("the range camera is not above a place".into()),
    };
    Ok(Found {
        camera: Spot::Map(dir, height),
        target: base.target,
        site: Spot::Eye(dir, 0.0),
        haze: None,
        ..base
    })
}

fn range_at_noon(t: &Tour) -> Result<Found, String> {
    range(t, NOON)
}

fn range_at_dusk(t: &Tour) -> Result<Found, String> {
    range(t, DUSK)
}

// 4. A valley floor --------------------------------------------------------------------------

/// A valley floor looking up at the peaks: near the greatest range and the other high ones (up to
/// four, 150 km apart), the map's valley ground (family) with the most relief to the top within
/// 22 km.
fn valley_floor(t: &Tour) -> Result<Found, String> {
    let (w, s) = (t.world, &t.survey);
    let peak = t.peak.as_ref().ok_or("there is no land on the map")?;
    let high = w.relief(4_500.0);
    let mut high_nodes: Vec<usize> = (0..s.len()).filter(|&k| s.height[k] > high).collect();
    high_nodes.sort_by(|&a, &b| s.height[b].total_cmp(&s.height[a]));
    let mut centres = vec![peak.dir];
    for &k in &high_nodes {
        let d = s.dirs[k];
        if centres.len() < 4 && centres.iter().all(|&c| w.km_between(c, d) > 150.0) {
            centres.push(d);
        }
    }
    // The map's valley family, over the coast's 30 m and under a share of the relief.
    let floor = 30.0..w.relief(2_600.0);
    let candidates: Vec<usize> = centres
        .iter()
        .flat_map(|&c| s.near(c, 70.0))
        .filter(|&k| s.family[k] == Family::Valley && floor.contains(&s.height[k]))
        .collect();
    let best = s.best(candidates.len(), |n| {
        let k = candidates[n];
        let mut top = (k, f64::MIN);
        for m in s.near(s.dirs[k], 22.0) {
            if s.height[m] > top.1 {
                top = (m, s.height[m]);
            }
        }
        Some((top.1 - s.height[k], (k, top.0)))
    });
    let (_, relief, (k, top)) = best.ok_or("there is no low land near the high ranges")?;
    let enough = w.relief(2_500.0);
    if relief < enough {
        return Err(format!(
            "the best valley floor has {relief:.0} m of relief to the top within 22 km; it needs {enough:.0} m"
        ));
    }
    let d = s.dirs[k];
    Ok(Found {
        note: format!(
            "floor at {:.0} m, {}; the top within 22 km is {relief:.0} m above it",
            s.height[k],
            degrees(d)
        ),
        camera: Spot::Eye(d, 1.7),
        target: Spot::Sea(s.dirs[top], s.height[top]),
        site: Spot::Eye(d, 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.015),
        cave: false,
    })
}

// 5. A river's mouth -------------------------------------------------------------------------

/// The least drainage that makes a river: 16 times the log base 2 of the texels that drain into
/// it, so 160 is about a thousand texels, 60 km2 of country.
const RIVER: f64 = 160.0;

/// A river's mouth: the coast with the most water draining through a texel next to it, from
/// 1.2 km offshore, 120 m up, looking at the water of its channel (#292).
fn river_mouth(t: &Tour) -> Result<Found, String> {
    let (w, s) = (t.world, &t.survey);
    let best = s.best(s.len(), |k| {
        if !(0.0..60.0).contains(&s.height[k]) {
            return None;
        }
        let d = s.dirs[k];
        if !World::headings(8).any(|b| w.height(w.walk(d, b, 2.0)) < -2.0) {
            return None;
        }
        // The texels of the node's own block of the survey, which is 2 km, every 250 m.
        let mut best: Option<(f64, V3)> = None;
        for i in -4..=4 {
            for j in -4..=4 {
                let p = w.walk(
                    w.walk(d, FRAC_PI_2, f64::from(i) * 0.25),
                    0.0,
                    f64::from(j) * 0.25,
                );
                let texel = w.map.sample(p);
                let drainage = f64::from(texel.drainage);
                if texel.elevation >= 0 && w.height(p) < 80.0 && best.is_none_or(|b| drainage > b.0)
                {
                    best = Some((drainage, p));
                }
            }
        }
        best
    });
    let (_, drainage, d) = best.ok_or("no coast has drainage")?;
    if drainage < RIVER {
        return Err(format!(
            "no river reaches the sea: the most drainage at a coast is {drainage:.0}, a river is {RIVER:.0}"
        ));
    }
    // The channel runs through its texel (its nodes are within a fifth of a texel of the texel's
    // middle, #292), so the shot is of the texel's middle: from 1.2 km out to sea, 120 m up,
    // where a river a hundred metres wide is a few degrees across, looking at the water.
    let (face, i, j) = w.map.locate(d);
    let d = w.map.texel_direction(face, i, j);
    let out = lowest_way(w, d, 3.0, 16);
    Ok(Found {
        note: format!(
            "drainage {drainage:.0} of 255 (16 per doubling of the texels draining in) at {}; its channel and water are framed from 1.2 km out to sea (#292)",
            degrees(d)
        ),
        camera: Spot::Sea(w.walk(d, out, 1.2), 120.0),
        target: Spot::Map(d, 0.0),
        site: Spot::Sea(w.walk(d, out, 1.2), 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.01),
        cave: false,
    })
}

// 6. A canyon's rim --------------------------------------------------------------------------

/// A canyon's rim: a channel with walls on both sides, the deepest within 2.5 km, from a crest of
/// its rim, looking across it (`aim::canyon_rim`: open air, the floor and the far wall in frame).
fn canyon_rim(t: &Tour) -> Result<Found, String> {
    let (w, s) = (t.world, &t.survey);
    let (lo, hi) = (w.relief(300.0), w.relief(3_800.0));
    let (deep, runs_on) = (w.relief(500.0), w.relief(250.0));
    let best = s.best(s.len(), |k| {
        let h = s.height[k];
        if !(lo..hi).contains(&h) {
            return None;
        }
        let d = s.dirs[k];
        let mut best: Option<(f64, (f64, f64))> = None;
        for b in 0..4 {
            let wall = f64::from(b) * PI / 4.0;
            let (a, c) = (
                w.height(w.walk(d, wall, 2.5)),
                w.height(w.walk(d, wall + PI, 2.5)),
            );
            let depth = a.min(c) - h;
            if depth < deep {
                continue;
            }
            // The channel runs on: the ground along it is not much above the floor.
            let along = wall + FRAC_PI_2;
            let (f, g) = (
                w.height(w.walk(d, along, 3.0)),
                w.height(w.walk(d, along + PI, 3.0)),
            );
            if f.max(g) - h < runs_on && best.is_none_or(|p| depth > p.0) {
                best = Some((depth, (wall, a.max(c))));
            }
        }
        best
    });
    let (k, depth, (_wall, rim_height)) = best.ok_or_else(|| {
        format!(
            "no channel {lo:.0} m to {hi:.0} m up has walls {deep:.0} m above it within 2.5 km on both sides"
        )
    })?;
    let enough = w.relief(800.0);
    if depth < enough {
        return Err(format!(
            "the deepest gorge found is {depth:.0} m deep within 2.5 km; a canyon is {enough:.0} m"
        ));
    }
    let d = s.dirs[k];
    // The camera stands on the crest of the ground round the floor and looks across, aimed between
    // the floor and the far wall, from where it has open air in front of it (`aim`).
    let rim = aim::canyon_rim(w, d).ok_or_else(|| {
        format!(
            "a gorge {depth:.0} m deep is at {}, but no crest within 4 km of its floor has open air and a far wall to look across at",
            degrees(d)
        )
    })?;
    let (camera, target) = rim.view.spots();
    Ok(Found {
        note: format!(
            "floor {:.0} m, wall {rim_m:.0} m, {depth:.0} m deep within 2.5 km, at {}; from a crest {:.0} m over the lowest ground in view, looking {:.0} degrees {:.0} degrees down, the far wall {:.0} m over it",
            s.height[k],
            degrees(d),
            rim.drop_m,
            rim.bearing,
            -rim.view.pitch(),
            rim.rise_m,
            rim_m = rim_height,
        ),
        camera,
        target,
        site: Spot::Eye(norm(rim.view.camera), 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.015),
        cave: false,
    })
}

// 7. A cliff coast ---------------------------------------------------------------------------

/// A cliff coast: land of the coast or range family that ends in the sea within 250 m, the highest
/// at its edge. Along each of
/// eight bearings from a node, in steps of 250 m up to 3 km, the first step that is under the sea
/// is the sea and the one before it the cliff's top. From the sea 1.2 to 3 km out and 100 m up, aimed at the middle of the face. A cliff whose
/// coast row lists the sea stacks or the arches and whose sea is shallow (a stack stands in 2 to 30 m
/// of water, #302) is taken before any other that is high enough (a low one with them is not), so
/// that the shot frames one.
fn cliff_coast(t: &Tour) -> Result<Found, String> {
    let Cliff { top, way, height } = find_cliff(t)?;
    let w = t.world;
    // From the sea, far enough out that the sea is in the lower half of the frame and the cliff
    // above it, looking at the middle of the face (`aim`), not up at its top.
    let off = aim::cliff_from_sea(w, top, way, height).ok_or_else(|| {
        format!(
            "a cliff {height:.0} m above the sea is at {}, but there is no open sea within 3 km of it with a clear sight of its foot",
            degrees(top)
        )
    })?;
    let (camera, target) = off.view.spots();
    Ok(Found {
        note: format!(
            "cliff top {height:.0} m above the sea, within 250 m of it, at {}, facing {:.0} degrees; from {:.1} km out, 100 m up, looking {:.0} degrees up at the face",
            degrees(top),
            way.to_degrees(),
            off.back_km,
            off.view.pitch()
        ),
        camera,
        target,
        site: Spot::Sea(norm(off.view.camera), 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.01),
        cave: false,
    })
}

/// The cliff of the cliff coast shot: where its top is, which way the sea is from it, and how
/// high it is.
struct Cliff {
    top: V3,
    way: f64,
    height: f64,
}

/// The cliff that the cliff coast shot is of (see [`cliff_coast`]).
fn find_cliff(t: &Tour) -> Result<Cliff, String> {
    let (w, s) = (t.world, &t.survey);
    // A height above the sea, in metres, that is a cliff: a share of the relief, and not under 100 m,
    // which is a 22 degree slope over the 250 m step.
    let enough = w.relief(400.0).max(100.0);
    let best = s.best(s.len(), |k| {
        // From a node that is land of the map's coast or range family, which is where land
        // ends in the sea.
        if s.height[k] <= 0.0 || !matches!(s.family[k], Family::Coast | Family::Range) {
            return None;
        }
        let d = s.dirs[k];
        let mut best: Option<(f64, (V3, f64, f64))> = None;
        for b in World::headings(8) {
            let mut last = (d, s.height[k]);
            for step in 1..=12 {
                let p = w.walk(d, b, f64::from(step) * 0.25);
                let h = w.height(p);
                if h < 0.0 {
                    // The coast's row lists a stack or an arch, and the sea off it is shallows.
                    let stands = {
                        let (coast, sea) = (w.map.sample(last.0), w.map.sample(p));
                        let lists =
                            |kind| planet_gen::formation::row_density(&coast, kind).is_some();
                        (lists(planet_gen::formation::SEA_STACKS)
                            || lists(planet_gen::formation::ARCHES))
                            && (-120..0).contains(&sea.elevation)
                    };
                    // Only a cliff that is high enough is taken before the others for it: a
                    // low coast with a stack would win and then be refused for its height.
                    let score = last.1
                        + if stands && last.1 >= enough {
                            100_000.0
                        } else {
                            0.0
                        };
                    if w.height(w.walk(last.0, b, 1.2)) < 0.0 && best.is_none_or(|c| score > c.0) {
                        best = Some((score, (last.0, b, last.1)));
                    }
                    break;
                }
                last = (p, h);
            }
        }
        best
    });
    let (_, _, (top, way, height)) = best.ok_or("no land ends in the sea within 3 km of a node")?;
    if height < enough {
        return Err(format!(
            "the highest land that ends in the sea within 250 m is {height:.0} m above it, at {}; a cliff is {enough:.0} m",
            degrees(top)
        ));
    }
    Ok(Cliff { top, way, height })
}

// 8. A plateau's edge ------------------------------------------------------------------------

/// A plateau's edge: ground of the plateau family, flat, that ends in a drop to lowland (not the
/// sea), seen from the lowland 12 km out, 300 m up.
fn plateau_edge(t: &Tour) -> Result<Found, String> {
    let (w, s) = (t.world, &t.survey);
    let (lo, hi) = (w.relief(700.0), w.relief(4_800.0));
    let (flat, drop, far_drop) = (w.relief(150.0), w.relief(500.0), w.relief(800.0));
    let best = s.best(s.len(), |k| {
        let h = s.height[k];
        if s.family[k] != Family::Plateau || !(lo..hi).contains(&h) {
            return None;
        }
        let d = s.dirs[k];
        let mut best: Option<(f64, (f64, f64))> = None;
        for bearing in World::headings(8) {
            let behind = bearing + PI;
            if ![4.0, 8.0, 14.0, 20.0]
                .iter()
                .all(|&km| (w.height(w.walk(d, behind, km)) - h).abs() < flat)
            {
                continue;
            }
            let (six, twelve) = (
                w.height(w.walk(d, bearing, 6.0)),
                w.height(w.walk(d, bearing, 12.0)),
            );
            let far = h - twelve;
            // The drop ends in lowland, not in the sea.
            if h - six > drop
                && far > far_drop
                && twelve > 30.0
                && six > 30.0
                && best.is_none_or(|c| far > c.0)
            {
                best = Some((far, (bearing, h)));
            }
        }
        best
    });
    let (k, far, (bearing, top)) = best.ok_or_else(|| {
        format!(
            "no ground {lo:.0} m to {hi:.0} m up is flat for 20 km and drops {far_drop:.0} m within 12 km"
        )
    })?;
    let d = s.dirs[k];
    Ok(Found {
        note: format!(
            "top at {top:.0} m, {}, flat for 20 km behind, {far:.0} m lower 12 km ahead",
            degrees(d)
        ),
        camera: Spot::Map(w.walk(d, bearing, 12.0), 300.0),
        target: Spot::Map(w.walk(d, bearing, 0.5), 0.0),
        site: Spot::Eye(w.walk(d, bearing, 12.0), 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.01),
        cave: false,
    })
}

// 9 to 11, 13. What the map does not have yet -----------------------------------------------

fn not_yet(what: &str, ticket: &str) -> Result<Found, String> {
    Err(format!("the world map has no {what} yet ({ticket})"))
}

/// Whether the texel is frozen country (#293): below freezing, as the snow Biome was.
fn is_snowy(texel: &planet_gen::world_map::Texel) -> bool {
    temperature_celsius(texel.temperature) < 0.0
}

/// Volcanoes rise on the arcs and hotspots, with calderas, lava and the volcanic Biomes (#299).
fn volcano(_: &Tour) -> Result<Found, String> {
    not_yet("volcano", "#299")
}

/// Sky islands are placed with the Landmarks (#303).
fn sky_island(_: &Tour) -> Result<Found, String> {
    not_yet("sky island", "#303")
}

/// Karst rivers fill the underground (#300).
fn underground_river(_: &Tour) -> Result<Found, String> {
    not_yet("underground river", "#300")
}

/// The biggest lake (#291): a body of water is the texels under a lake (the map's `lake` level) that
/// are joined by a side or a corner at the same level (a lake is one level; two that touch at
/// different levels are two), and the one with the most of them is seen from 500 m above the shore
/// farthest from its middle, looking at the middle of the water.
fn lake(t: &Tour) -> Result<Found, String> {
    let (w, map) = (t.world, t.world.map);
    let size = map.size() as usize;
    // The lake texels, a row at a time.
    let rows = machine::par_pieces(6 * size, w.threads, |row| {
        let (face, j) = (row / size, (row % size) as u32);
        (0..size as u32)
            .filter(|&i| map.texel(face, i, j).lake != NO_LAKE)
            .map(|i| (face, i, j))
            .collect::<Vec<_>>()
    });
    let mut wet: Vec<(usize, u32, u32)> = rows.into_iter().flatten().collect();
    // The rows came a row at a time, so sort them into the order of `(face, i, j)` for the search.
    wet.sort_unstable();
    if wet.is_empty() {
        return Err("no lake: no basin is deeper than 1 m and wider than 6 texels".into());
    }
    // Union-find over the sorted texels, the smaller index the root, joining the texels of a level.
    let mut parent: Vec<u32> = (0..wet.len() as u32).collect();
    fn root(parent: &mut [u32], mut k: u32) -> u32 {
        while parent[k as usize] != k {
            parent[k as usize] = parent[parent[k as usize] as usize];
            k = parent[k as usize];
        }
        k
    }
    for (k, &(face, i, j)) in wet.iter().enumerate() {
        let level = map.texel(face, i, j).lake;
        for slot in 0..8 {
            let Some(next) = map.neighbour8(face, i, j, slot) else {
                continue;
            };
            if let Ok(m) = wet.binary_search(&next)
                && map.texel(next.0, next.1, next.2).lake == level
            {
                let (a, b) = (root(&mut parent, k as u32), root(&mut parent, m as u32));
                parent[a.max(b) as usize] = a.min(b);
            }
        }
    }
    let mut count = vec![0usize; wet.len()];
    for k in 0..wet.len() {
        count[root(&mut parent, k as u32) as usize] += 1;
    }
    // The most texels; a tie goes to the lowest root.
    let (id, texels) =
        count.iter().enumerate().fold(
            (0, 0),
            |best, (k, &c)| if c > best.1 { (k, c) } else { best },
        );
    let members: Vec<usize> = (0..wet.len())
        .filter(|&k| root(&mut parent, k as u32) as usize == id)
        .collect();
    let direction = |k: usize| map.texel_direction(wet[k].0, wet[k].1, wet[k].2);
    let middle = norm(
        members
            .iter()
            .fold([0.0; 3], |sum, &k| add(sum, direction(k))),
    );
    // The shore: the member farthest from the middle (the first, if two are as far).
    let mut shore = (members[0], f64::MIN);
    for &k in &members {
        let far = -dot(direction(k), middle);
        if far > shore.1 {
            shore = (k, far);
        }
    }
    let (face, i, j) = wet[shore.0];
    let level = f64::from(map.texel(face, i, j).lake) / f64::from(ELEVATION_UNITS_PER_METRE);
    let (s, m) = (direction(shore.0), middle);
    let km2 = texels as f64 * w.area_km2() / (6.0 * (size * size) as f64);
    let bodies = count.iter().filter(|&&c| c > 0).count();
    Ok(Found {
        note: format!(
            "{texels} texels (about {km2:.0} km2) under a lake at {level:.0} m, at {}; {bodies} lakes of {} texels in all",
            degrees(m),
            wet.len()
        ),
        camera: Spot::Map(s, 500.0),
        target: Spot::Sea(m, level),
        site: Spot::Eye(s, 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.015),
        cave: false,
    })
}

// The water bench cases' places ---------------------------------------------------------------

/// The places of `client bench --water` (#366, `docs/water.md`, "Testing and look-dev"): a river
/// (the river mouth's), a lake shore (the lake's), a sea shore (the cliff coast's) and a fall, each
/// as the tour finds it, with its name for the report.
pub fn water_cases(world: &World) -> Vec<(&'static str, Result<Found, String>)> {
    let tour = Tour::new(world);
    let shot = |name: &str| {
        SHOTS
            .iter()
            .find(|s| s.name == name)
            .map_or_else(|| Err(format!("no shot {name}")), |s| (s.search)(&tour))
    };
    vec![
        ("river", shot("river mouth")),
        ("lake shore", shot("lake")),
        ("sea shore", sea_shore(&tour)),
        ("fall", fall(&tour)),
    ]
}

/// The bench's sea shore: the cliff coast's cliff, from 1.2 km offshore and 80 m up, looking at its
/// top. Where the tour's shot was before it was aimed (the bench's numbers keep their place).
fn sea_shore(t: &Tour) -> Result<Found, String> {
    let (w, Cliff { top, way, height }) = (t.world, find_cliff(t)?);
    Ok(Found {
        note: format!(
            "cliff top {height:.0} m above the sea, within 250 m of it, at {}, facing {:.0} degrees",
            degrees(top),
            way.to_degrees()
        ),
        camera: Spot::Sea(w.walk(top, way, 1.2), 80.0),
        target: Spot::Map(top, 0.0),
        site: Spot::Sea(w.walk(top, way, 1.2), 0.0),
        sun: Sun::Elevation(NOON),
        haze: Some(0.01),
        cave: false,
    })
}

/// How many river texels are looked at for a fall, the biggest rivers first, and how many are
/// looked at in a piece of work.
const FALL_CANDIDATES: usize = 8192;
const FALL_PIECE: usize = 256;

/// The heights, in metres over the ground, at which a brick is looked at for a fall's entry: the
/// water of a channel is over its bed.
const FALL_HEIGHTS_M: [f64; 4] = [0.0, 1.0, 2.0, 4.0];

/// A fall: a river's texel whose water has the entry's fall flag (a stretch steeper than 0.3, or
/// a ledge, as `water.rs` of `planet-gen` makes it), the biggest river first (the lowest texel
/// breaks a tie), from 50 m north of it and 15 m up. Not a fall of ticket 4's curtain (none exists
/// yet): the drops that the generator has today.
fn fall(t: &Tour) -> Result<Found, String> {
    let (w, map) = (t.world, t.world.map);
    let size = map.size() as usize;
    let rows = machine::par_pieces(6 * size, w.threads, |row| {
        let (face, j) = (row / size, (row % size) as u32);
        (0..size as u32)
            .filter_map(|i| {
                let texel = map.texel(face, i, j);
                (texel.elevation >= 0 && f64::from(texel.drainage) >= RIVER).then_some((
                    texel.drainage,
                    face,
                    i,
                    j,
                ))
            })
            .collect::<Vec<_>>()
    });
    let mut rivers: Vec<(u8, usize, u32, u32)> = rows.into_iter().flatten().collect();
    // The biggest first, and in the order of `(face, i, j)` among the same.
    rivers
        .sort_unstable_by_key(|&(drainage, face, i, j)| (std::cmp::Reverse(drainage), face, i, j));
    rivers.truncate(FALL_CANDIDATES);
    let looked = rivers.len();
    for batch in rivers.chunks(FALL_PIECE * 4) {
        let found = machine::par_pieces(batch.len(), w.threads, |k| {
            let (drainage, face, i, j) = batch[k];
            let d = map.texel_direction(face, i, j);
            has_a_fall(w, d).then_some((drainage, d))
        });
        // The first of the batch, which is the biggest river, and the lowest texel of its size.
        if let Some((drainage, d)) = found.into_iter().flatten().next() {
            return Ok(Found {
                note: format!(
                    "a river of drainage {drainage} at {} with the fall flag in its water's entry; from 50 m north, 15 m up",
                    degrees(d)
                ),
                camera: Spot::Eye(w.walk(d, 0.0, 0.05), 15.0),
                target: Spot::Eye(d, 0.0),
                site: Spot::Eye(d, 0.0),
                sun: Sun::Elevation(NOON),
                haze: Some(0.015),
                cave: false,
            });
        }
    }
    Err(format!(
        "no fall among the {looked} biggest river texels (drainage of {RIVER:.0} or more): the generator has no drop there until ticket 4"
    ))
}

/// Whether a brick of the water over the ground at `d` has the fall flag.
fn has_a_fall(w: &World, d: V3) -> bool {
    let ground = w.eye(d, 0.0);
    let length = dot(ground, ground).sqrt();
    FALL_HEIGHTS_M.iter().any(|&height| {
        let p = mul(norm(ground), length + height * VOXELS_PER_METRE);
        let coord = VoxelCoord(p.map(|c| c.round() as i32)).brick();
        let brick = w.planet.brick(coord);
        w.planet
            .water_entry(0, coord, &brick)
            .is_some_and(|e| e.is_fall())
    })
}

// 12. A crystal cave -------------------------------------------------------------------------

/// How many places of the crystal country are looked at, spread evenly through them.
const CAVE_CANDIDATES: usize = 256;

/// Half the side, in Voxels, of the box of the Planet round a place that clusters are looked for in.
const CAVE_BOX: f64 = 64.0 * VOXELS_PER_METRE;

/// A crystal cave, which today's map has from the start: the crystal country's land (not snow, 4 m
/// or more up), a few hundred places spread evenly through it, and in each the cave cluster of a
/// metre or more that has the most others within 8 m, seen from the air of the cave beside it, from
/// the side. The best of all of them: the most clusters, then the longest.
fn crystal_cave(t: &Tour) -> Result<Found, String> {
    let w = t.world;
    let (map, planet) = (w.map, w.planet);
    let size = map.size() as usize;
    // The places, by texel, in the order face, row, column: found a row at a time.
    let rows = machine::par_pieces(6 * size, w.threads, |row| {
        let (face, j) = (row / size, (row % size) as u32);
        (0..size as u32)
            .filter(|&i| {
                let texel = map.texel(face, i, j);
                crystal_allowance(&texel) > 0.0 && texel.elevation >= 16 && !is_snowy(&texel)
            })
            .map(|i| (face, i, j))
            .collect::<Vec<_>>()
    });
    let places: Vec<(usize, u32, u32)> = rows.into_iter().flatten().collect();
    if places.is_empty() {
        return Err("no crystal country on the map".into());
    }
    let step = places.len().div_ceil(CAVE_CANDIDATES);
    let places: Vec<(usize, u32, u32)> = places.into_iter().step_by(step).collect();
    let survey = &t.survey;
    let best = survey.best_in(1, places.len(), |n| {
        let (face, i, j) = places[n];
        cave_view(planet, map.texel_direction(face, i, j))
    });
    let (_, _, view) = best.ok_or("no cave cluster of 1 m or more with air in front of it")?;
    Ok(Found {
        note: format!(
            "a cluster of {:.1} m with {} cave clusters within 8 m, {:.0} m under the ground",
            view.length / VOXELS_PER_METRE,
            view.clusters,
            view.depth
        ),
        camera: Spot::At(view.eye),
        target: Spot::At(view.target),
        site: Spot::At(view.target),
        sun: Sun::Elevation(NOON),
        haze: None,
        cave: true,
    })
}

/// A view of a cave cluster.
struct CaveView {
    eye: V3,
    target: V3,
    clusters: usize,
    length: f64,
    depth: f64,
}

fn distance(a: V3, b: V3) -> f64 {
    dot(add(a, mul(b, -1.0)), add(a, mul(b, -1.0))).sqrt()
}

/// A point `length` Voxels along the principal prism of `site`.
fn along(site: &CrystalSite, length: f64) -> V3 {
    add(site.anchor, mul(site.normal, length))
}

/// The best view of a cave cluster in the box round the ground in direction `d`, with its score:
/// the clusters of the cave within 8 m of it, then its length.
fn cave_view(planet: &Planet, d: V3) -> Option<(f64, CaveView)> {
    let up = norm(d);
    let ground = mul(up, planet.sea_radius() + planet.ground_height(up));
    let sites = planet.crystal_sites(ground.map(|c| c - CAVE_BOX), ground.map(|c| c + CAVE_BOX));
    let caves: Vec<&CrystalSite> = sites
        .iter()
        .filter(|s| matches!(s.place, Place::Cave(_)))
        .collect();
    let reach = 8.0 * VOXELS_PER_METRE;
    // Big enough to be the subject of a view: 1 m or more (the longest are 1.6 m).
    let mut ranked: Vec<(usize, &CrystalSite)> = caves
        .iter()
        .filter(|s| s.length >= VOXELS_PER_METRE)
        .map(|s| {
            let near = caves
                .iter()
                .filter(|o| distance(o.anchor, s.anchor) < reach);
            (near.count(), *s)
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then(b.1.length.total_cmp(&a.1.length))
            .then(a.1.anchor[0].total_cmp(&b.1.anchor[0]))
    });
    let air = |at: V3| {
        planet
            .voxel(VoxelCoord(at.map(|c| c.round() as i32)))
            .is_none()
    };
    for (clusters, site) in ranked {
        let target = along(site, site.length * 0.5);
        let (t1, t2) = tangents(site.normal);
        // From the side, so that the prisms show in profile: 1.5 m out from the wall and as far to
        // the side, in the first of the ways that has air all the way to the middle of the cluster.
        let ways = [(1.0, 1.0), (-1.0, 1.0), (1.0, 0.7), (-1.0, 0.7)];
        for (side, back) in ways
            .into_iter()
            .flat_map(|(s, b)| [(t1, s, b), (t2, s, b)])
            .map(|(t, s, b)| (mul(t, s), b))
        {
            let out = back * 1.5 * VOXELS_PER_METRE;
            let eye = add(
                add(along(site, site.length), mul(side, out)),
                mul(site.normal, out * 0.5),
            );
            let clear = (0..=16).all(|n| {
                air(std::array::from_fn(|k| {
                    eye[k] + (target[k] - eye[k]) * f64::from(n) / 20.0
                }))
            });
            if clear {
                let depth = (planet.sea_radius() + planet.ground_height(site.anchor)
                    - distance(site.anchor, [0.0; 3]))
                    / VOXELS_PER_METRE;
                let score = clusters as f64 + site.length / 1000.0;
                return Some((
                    score,
                    CaveView {
                        eye,
                        target,
                        clusters,
                        length: site.length,
                        depth,
                    },
                ));
            }
        }
    }
    None
}

// The run ------------------------------------------------------------------------------------

pub use sheet::{Row, Tone, contact_sheet};
#[cfg(test)]
pub use shoot::build;
/// The place of a shot, built and ready to draw: see [`shoot::place`].
pub use shoot::{Settings, draw, look, place};

/// Runs `client lookdev --tour`.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    shoot::run(options)
}

#[cfg(test)]
mod tests;
