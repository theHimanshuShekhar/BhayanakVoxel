//! The paths of #87, every one of them, at the ADR 0004 margins and the measured rates. CI's
//! step timeout is what bounds the time; on 8 cores the suite takes a few seconds to half a
//! minute (`cargo run --release -p prefetch-sim` is the report that sizes #49).
//!
//! What it holds the model to: with the Guard resident there is no hole on any path (every brick
//! below the Guard's levels has a Guard brick above it, so this fails only if the Guard or the
//! fallback is broken), and a turn, which only moves the view, has no soft miss at all. The other
//! paths are generated while they happen and their soft misses are the report's. A soft miss
//! inside the resident set is a bug per CONTEXT.md, so they are exempt here only because the
//! measured rates do not give none (flight and the zooms need more generation or a faster
//! intake: see the report), not because they are acceptable.
//!
//! One test a path (#476). The suite used to be one test that ran the nine paths at once, a thread
//! each, and held 6.3 GB; a path alone holds 0.7 to 1.5 GB (the demand's changes and the cache's
//! maps over the 2.3 to 2.5 million bricks of the shell), and nextest runs each test in a process
//! of its own, in the `heavy-bench` group's two slots. Every path gets the same checks as before.

use prefetch_sim::model::Model;
use prefetch_sim::report::{measured, paths, run_path};

/// The paths of `report::paths`, in order: a test for each, below.
const PATHS: usize = 9;

/// Runs path `index` (which must be called `name`) at the measured rates and holds it to the
/// checks of the suite: no hole on any path, and no soft miss at all on a turn.
fn holds(index: usize, name: &str) {
    let model = Model::real();
    let path = paths(&model).swap_remove(index);
    assert_eq!(
        path.name, name,
        "path {index} is not the one this test is for"
    );
    let summary = run_path(&model, &path, &measured());
    println!(
        "{}: {} frames, holes {}, soft-miss frames {} ({:.2} s)",
        path.name,
        summary.frames,
        summary.hole_frames,
        summary.soft_miss_frames,
        summary.soft_miss_seconds
    );
    assert_eq!(summary.hole_frames, 0, "{}", path.name);
    if path.name.starts_with("Turn") {
        assert_eq!(summary.soft_miss_frames, 0, "{}", path.name);
    }
}

#[test]
fn every_path_has_a_test() {
    assert_eq!(paths(&Model::real()).len(), PATHS);
}

#[test]
fn a_flight_at_2_m_has_no_holes() {
    holds(0, "Flight 50 m/s at 2 m");
}

#[test]
fn a_flight_at_50_m_has_no_holes() {
    holds(1, "Flight 50 m/s at 50 m");
}

#[test]
fn a_turn_of_180_deg_a_second_has_no_holes_and_no_soft_misses() {
    holds(2, "Turn 180 deg/s");
}

#[test]
fn a_turn_of_360_deg_a_second_has_no_holes_and_no_soft_misses() {
    holds(3, "Turn 360 deg/s");
}

#[test]
fn a_take_off_has_no_holes() {
    holds(4, "Take-off 50 m/s vertical");
}

#[test]
fn a_zoom_out_to_50_r_has_no_holes() {
    holds(5, "Zoom out to 50 R in 10 s");
}

#[test]
fn a_zoom_in_from_50_r_has_no_holes() {
    holds(6, "Zoom in from 50 R in 5 s");
}

#[test]
fn a_zoom_in_from_20_r_has_no_holes() {
    holds(7, "Zoom in from 20 R in 1 s");
}

#[test]
fn a_teleport_of_8000_m_has_no_holes() {
    holds(8, "Teleport 8000 m");
}
