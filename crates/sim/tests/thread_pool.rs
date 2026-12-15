//! The per-tick ground fill uses the machine's persistent pool (#359).

use std::sync::Arc;

use brick_store::{Brick, BrickCoord, BrickSource, Material};
use sim::Ground;

/// Stone below y = 0 and air above: cheap bricks that differ by coordinate.
#[derive(Debug)]
struct Flat;

impl BrickSource for Flat {
    fn brick(&self, _level: usize, coord: BrickCoord) -> Brick {
        if coord.0[1] < 0 {
            Brick::solid(Material(7))
        } else {
            Brick::AIR
        }
    }
}

#[cfg(target_os = "linux")]
fn thread_ids() -> Vec<i32> {
    let mut ids: Vec<i32> = std::fs::read_dir("/proc/self/task")
        .expect("Linux exposes the process's tasks")
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    ids.sort_unstable();
    ids
}

#[cfg(target_os = "linux")]
#[test]
fn the_ground_fill_starts_no_os_thread_per_call_after_the_pool_is_made() {
    let mut ground = Ground::new(Some(Arc::new(Flat)));
    // The first fill creates the pool; it is the only call that may start threads.
    ground.reset([0.0, 4.0, 0.0]);
    ground.fill();
    let before = thread_ids();
    for step in 1..=40 {
        ground.reset([f64::from(step) * 512.0, 4.0, 0.0]);
        ground.fill();
    }
    let after = thread_ids();
    assert_eq!(after, before, "the ground fill started a thread per call");
}
