//! The tour's searches on the test Planet (the full one takes a world map of about 11 s, which a
//! test does not make): each is a pure function of the seed and the map, whatever the threads.

use std::sync::OnceLock;

use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::Planet;
use planet_gen::world_map::{Relief, WorldMap};

use super::world::{Survey, World, dot, frame, mul, norm};
use super::*;

fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| Planet::new(WorldMap::for_tests(crate::SEED)))
}

/// The tour on the test Planet on `threads` threads.
fn tour_on(threads: usize) -> Vec<Report> {
    find(&World::new(planet(), threads))
}

fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}

#[test]
fn the_tour_is_the_issues_shots_in_order_with_the_range_at_dusk_the_lake_the_fall_and_the_plants() {
    let expected = [
        "orbit",
        "30 km over the continent",
        "greatest range, noon",
        "greatest range, dusk",
        "valley floor",
        "river mouth",
        "canyon rim",
        "cliff coast",
        "plateau edge",
        "volcano",
        "sky island",
        "underground river",
        "crystal cave",
        "lake",
        "fall",
        "forest floor",
        "snowy conifers",
        "jungle canopy",
        "forest edge",
        "mangrove coast",
    ];
    assert_eq!(names().collect::<Vec<_>>(), expected);
    let reports = tour_on(2);
    assert_eq!(reports.iter().map(|r| r.name).collect::<Vec<_>>(), expected);
    assert!(reports.iter().all(|r| !r.subject.is_empty()));
}

#[test]
fn every_search_is_a_pure_function_the_same_twice_and_at_1_4_and_all_threads() {
    let all = machine::bulk_threads();
    let first = tour_on(all);
    assert_eq!(first, tour_on(all), "the same place twice");
    assert_eq!(first, tour_on(1), "one thread");
    assert_eq!(first, tour_on(4), "four threads");
    // The searches ran on something: the shots that the test Planet's map has are found.
    let found: Vec<&str> = first
        .iter()
        .filter(|r| r.found.is_ok())
        .map(|r| r.name)
        .collect();
    for name in ["orbit", "30 km over the continent", "greatest range, noon"] {
        assert!(found.contains(&name), "{name} is not found: {found:?}");
    }
}

#[test]
fn a_search_scans_in_pieces_of_a_fixed_size_and_a_tie_goes_to_the_lowest_index() {
    let planet = planet();
    let nodes = |threads: usize| {
        let world = World::new(planet, threads);
        let survey = Survey::new(&world);
        let len = survey.len();
        // Every node scores the same: the first wins, whoever finished first.
        let tied = survey.best(len, |_| Some((1.0, ()))).map(|b| b.0);
        // A score that is not a number never counts, and `None` is a node that does not count.
        let nan = survey.best(len, |k| (k > 3).then_some((f64::NAN, ())));
        // The greatest at the last node, and at the first two tied below it.
        let last = survey
            .best(len, |k| Some((if k == len - 1 { 2.0 } else { 1.0 }, k)))
            .map(|b| (b.0, b.2));
        // A tie across a piece's edge keeps the earlier piece's.
        let edge = world::PIECE;
        let across = survey
            .best(len, |k| (k == edge - 1 || k == edge).then_some((5.0, ())))
            .map(|b| b.0);
        (len, tied, nan.is_none(), last, across)
    };
    let one = nodes(1);
    assert_eq!(one.1, Some(0));
    assert!(one.2);
    assert_eq!(one.3, Some((one.0 - 1, one.0 - 1)));
    assert_eq!(one.4, Some(world::PIECE - 1));
    assert_eq!(one, nodes(4));
    assert_eq!(one, nodes(machine::bulk_threads()));
}

#[test]
fn the_survey_has_a_node_for_each_block_of_texels_in_the_order_of_the_texels() {
    let world = World::new(planet(), 3);
    let survey = Survey::new(&world);
    let size = world.map.size();
    assert_eq!(survey.len(), 6 * (size / 8 * (size / 8)) as usize);
    for d in &survey.dirs {
        assert!((length(*d) - 1.0).abs() < 1e-9);
    }
    // Node 0 is in the first block of the first face, and the heights are the map's own.
    assert_eq!(world.map.locate(survey.dirs[0]), (0, 4, 4));
    for k in [0, 17, survey.len() - 1] {
        assert_eq!(survey.height[k], world.height(survey.dirs[k]));
    }
    // The nodes near a point are all of the nodes within the distance, and no others.
    let d = survey.dirs[survey.len() / 3];
    let near = survey.near(d, 9.0);
    assert!(near.contains(&(survey.len() / 3)));
    let within = |k: usize| world.km_between(survey.dirs[k], d) <= 9.0 + 1e-6;
    let exact: Vec<usize> = (0..survey.len()).filter(|&k| within(k)).collect();
    assert_eq!(near, exact);
}

#[test]
fn the_survey_reads_the_maps_family_at_each_node_and_the_range_is_found_in_its_family() {
    let world = World::new(planet(), 3);
    let survey = Survey::new(&world);
    for k in [0, 17, survey.len() / 2, survey.len() - 1] {
        assert_eq!(survey.family[k], world.map.sample(survey.dirs[k]).family);
    }
    // The greatest range's summit is on ground of the Range family (#290).
    let noon = tour_on(2).remove(2).found.expect("a range");
    let top = norm(noon.target.resolve(&world));
    assert!(
        survey
            .near(top, 30.0)
            .iter()
            .any(|&k| survey.family[k] == planet_gen::world_map::Family::Range)
    );
}

#[test]
fn walking_a_distance_goes_that_far_along_the_bearing() {
    let world = World::new(planet(), 1);
    let d = norm([0.3, 0.5, 0.8]);
    for bearing in [0.0, 1.0, 2.5, 4.0] {
        let there = world.walk(d, bearing, 10.0);
        assert!((world.km_between(d, there) - 10.0).abs() < 1e-6);
        let off = (world.bearing(d, there) - bearing).rem_euclid(std::f64::consts::TAU);
        assert!(off < 1e-6 || off > std::f64::consts::TAU - 1e-6, "{off}");
    }
    // North is towards +y, east along the equator.
    let north = world.walk(d, 0.0, 5.0);
    assert!(north[1] > d[1]);
    let (east, _) = frame(d);
    assert!(dot(world.walk(d, std::f64::consts::FRAC_PI_2, 5.0), east) > dot(d, east));
}

#[test]
fn what_the_map_does_not_have_yet_is_reported_missing_with_the_ticket_that_adds_it() {
    let reports = tour_on(2);
    let why = |name: &str| {
        reports
            .iter()
            .find(|r| r.name == name)
            .and_then(|r| r.found.as_ref().err())
            .unwrap_or_else(|| panic!("{name} is found"))
            .clone()
    };
    for (name, ticket) in [
        ("volcano", "#299"),
        ("sky island", "#303"),
        ("underground river", "#300"),
    ] {
        let why = why(name);
        assert!(why.contains(ticket) && why.contains("no"), "{name}: {why}");
    }
}

#[test]
fn the_orbit_is_2_3_radii_out_over_the_biggest_continent_looking_at_the_centre() {
    let world = World::new(planet(), 2);
    let orbit = tour_on(2)
        .remove(0)
        .found
        .expect("the orbit is always found");
    let (camera, target) = (orbit.camera.resolve(&world), orbit.target.resolve(&world));
    assert!((length(camera) / world.sea_voxels() - 2.3).abs() < 1e-9);
    assert_eq!(target, [0.0; 3]);
    // The camera's side of the Planet is land.
    assert!(world.height(norm(camera)) > 0.0);
    // The sun lights the side that the camera sees, and is not at the camera's zenith.
    let Sun::From(sun) = orbit.sun else {
        panic!("the orbit's sun is a direction");
    };
    assert!(dot(norm(sun), norm(camera)) > 0.7 && dot(norm(sun), norm(camera)) < 0.99);
}

#[test]
fn a_found_shot_has_a_camera_that_is_not_in_the_ground_and_looks_at_something() {
    let world = World::new(planet(), 2);
    for r in tour_on(2) {
        let Ok(found) = r.found else { continue };
        let (camera, target) = (found.camera.resolve(&world), found.target.resolve(&world));
        assert!(
            camera.iter().chain(&target).all(|c| c.is_finite()),
            "{}",
            r.name
        );
        assert!(
            length([
                camera[0] - target[0],
                camera[1] - target[1],
                camera[2] - target[2]
            ]) > 1.0,
            "{}",
            r.name
        );
        if !found.cave && r.name != "orbit" {
            // Not under the Planet's own ground, detail and all.
            let height = length(camera) - world.sea_voxels();
            let ground = world.planet.ground_height(camera);
            assert!(
                height >= ground - 1e-6,
                "{}: {height} under {ground}",
                r.name
            );
        }
        // A camera at eye height among the Plants is in none of them (a crown is Voxels of the
        // Planet, and a camera inside one sees black: the snowy conifers' frame was).
        if ["forest floor", "snowy conifers"].contains(&r.name) {
            let inside = world
                .planet
                .voxel(brick_store::VoxelCoord(camera.map(|c| c.floor() as i32)));
            assert!(inside.is_none(), "{}: the camera is in {inside:?}", r.name);
        }
        assert!(!found.note.is_empty(), "{}", r.name);
    }
}

#[test]
fn the_range_is_aimed_at_the_highest_node_of_the_map_or_a_peak_near_it() {
    let world = World::new(planet(), 2);
    let survey = Survey::new(&world);
    let highest = survey.height.iter().copied().fold(f64::MIN, f64::max);
    let noon = tour_on(2).remove(2).found.expect("a range");
    let top = noon.target.resolve(&world);
    let metres = (length(top) - world.sea_voxels()) / VOXELS_PER_METRE;
    assert!(
        metres >= highest,
        "{metres} under the highest node, {highest}"
    );
    // At 5 km or 800 m over the ground it is looked from, and the dusk is the same view.
    let up = (length(noon.camera.resolve(&world)) - world.sea_voxels()) / VOXELS_PER_METRE;
    // (to a millionth of a metre: the camera is turned into a point and back, which rounds.)
    assert!(up >= 5_000.0 - 1e-6, "{up}");
    let dusk = tour_on(2).remove(3).found.expect("a range");
    assert_eq!((dusk.camera, dusk.target), (noon.camera, noon.target));
    assert_eq!(
        (noon.sun, dusk.sun),
        (Sun::Elevation(60.0), Sun::Elevation(1.0))
    );
}

#[test]
fn what_counts_as_a_range_or_a_canyon_follows_the_maps_relief() {
    // A height written for the prototype's 8 km relief is the same share of this map's peak: the
    // old 2 km relief makes a quarter of it, and the map's own (8 km since #287) the whole.
    let short = Planet::new(
        WorldMap::for_tests(crate::SEED).with_relief(Relief::of_metres(2_000.0, 1_000.0)),
    );
    let short = World::new(&short, 1);
    assert!((short.relief(8_000.0) - 2_000.0).abs() < 1e-9);
    assert!((short.relief(500.0) - 125.0).abs() < 1e-9);
    let own = World::new(planet(), 1);
    assert!((own.relief(500.0) - 500.0).abs() < 1e-9);
}

#[test]
fn the_report_names_each_shot_as_found_or_missing() {
    let lines = shoot::lines(&tour_on(2));
    assert_eq!(lines.len(), 20);
    assert!(lines[0].starts_with("found orbit: "));
    assert!(lines.iter().any(|l| l.starts_with("MISSING volcano: ")));
    assert!(
        lines
            .iter()
            .filter(|l| l.starts_with("found ") || l.starts_with("MISSING "))
            .count()
            == 20
    );
}

/// What the tour finds on the real Planet, for the PR to list:
/// `cargo test --release -p client --bin client -- --ignored --nocapture the_tour_on_the_full_planet`.
#[test]
#[ignore = "makes the world map (about 11 s cold, from the cache after) and searches it"]
fn the_tour_on_the_full_planet_says_what_it_finds() {
    let (map, _) = crate::world_map();
    let planet = Planet::new(map);
    let world = World::new(&planet, machine::bulk_threads());
    let began = std::time::Instant::now();
    let reports = find(&world);
    eprintln!(
        "searched in {:.1} s on {} threads",
        began.elapsed().as_secs_f64(),
        world.threads
    );
    for line in shoot::lines(&reports) {
        eprintln!("{line}");
    }
    assert_eq!(reports.len(), 20);
}

/// What a shot that stands on or near the ground promises: the camera is in open air, the first
/// tens of metres of its line of sight are open, and the gaze is within 25 degrees of the horizon.
/// Returns the pitch and the clear metres, for the report.
fn assert_into_view(world: &World, report: &Report) -> (f64, f64) {
    let found = report.found.as_ref().expect("found");
    let (camera, target) = (found.camera.resolve(world), found.target.resolve(world));
    let ahead = [0, 1, 2].map(|a| target[a] - camera[a]);
    let forward = norm(ahead);
    // In open air: above the Planet's ground (and the sea).
    let ground = world.sea_voxels() + aim::ground_m(world, camera).max(0.0) * VOXELS_PER_METRE;
    assert!(
        length(camera) > ground + 1.0 * VOXELS_PER_METRE,
        "{}: the camera is in the ground",
        report.name
    );
    let clear = aim::clear_metres(world, camera, forward, 500.0);
    assert!(
        clear >= aim::OPEN_M,
        "{}: the line of sight is open for {clear} m",
        report.name
    );
    let pitch = dot(forward, norm(camera)).asin().to_degrees();
    assert!(
        pitch.abs() <= aim::PITCH_LIMIT,
        "{}: the gaze is {pitch:.1} degrees from the horizon",
        report.name
    );
    (pitch, clear)
}

const AIMED: [&str; 2] = ["canyon rim", "cliff coast"];

#[test]
fn the_canyon_rim_and_the_cliff_coast_look_from_open_air_at_the_horizon_wherever_they_are() {
    let reports = tour_on(2);
    let world = World::new(planet(), 2);
    for name in AIMED {
        let r = reports.iter().find(|r| r.name == name).expect("a shot");
        // The test Planet may not have the feature; the full one is held to it below.
        if r.found.is_ok() {
            assert_into_view(&world, r);
        }
    }
}

#[test]
fn the_aim_is_the_same_at_1_4_and_all_threads() {
    let at = |threads| -> Vec<Report> {
        tour_on(threads)
            .into_iter()
            .filter(|r| AIMED.contains(&r.name))
            .collect()
    };
    let all = at(machine::bulk_threads());
    assert_eq!(all, at(1));
    assert_eq!(all, at(4));
}

#[test]
fn a_gaze_has_the_pitch_it_is_asked_and_a_ray_in_a_wall_is_not_open() {
    let world = World::new(planet(), 1);
    let at = world.eye(norm([0.3, 0.5, 0.8]), 4.0);
    for pitch in [-20.0, 0.0, 15.0] {
        let f = aim::forward(at, 1.0, pitch);
        assert!((dot(f, norm(at)).asin().to_degrees() - pitch).abs() < 1e-6);
        assert!((length(f) - 1.0).abs() < 1e-9);
    }
    let down = aim::forward(at, 1.0, -89.0);
    assert!(
        aim::clear_metres(&world, at, down, 100.0) < 10.0,
        "into the ground"
    );
    // Inside the ground there is no air at all.
    let inside = mul(norm(at), world.sea_voxels() - 5_000.0 * VOXELS_PER_METRE);
    assert_eq!(aim::clear_metres(&world, inside, norm(at), 100.0), 0.0);
}

/// The two shots on the real Planet, which the tour was run on at #425:
/// `cargo test -p client --bin client -- --ignored --nocapture the_canyon_rim_and_the_cliff_coast_are_aimed_on_the_full_planet`.
#[test]
#[ignore = "makes the world map (about 11 s cold, from the cache after) and searches it"]
fn the_canyon_rim_and_the_cliff_coast_are_aimed_on_the_full_planet() {
    let (map, _) = crate::world_map();
    let planet = Planet::new(map);
    let world = World::new(&planet, machine::bulk_threads());
    let reports = find(&world);
    for name in AIMED {
        let r = reports.iter().find(|r| r.name == name).expect("a shot");
        eprintln!("{}", shoot::lines(std::slice::from_ref(r))[0]);
        let (pitch, clear) = assert_into_view(&world, r);
        eprintln!("  pitch {pitch:.1} degrees, {clear:.0} m of open air in front");
    }
}
