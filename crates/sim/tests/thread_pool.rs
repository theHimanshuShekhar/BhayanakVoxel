#![cfg(target_os = "linux")]

//! The per-tick ground fill uses the machine's persistent pool (#359).

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use brick_store::{Brick, BrickCoord, BrickSource, Material};
use sim::Ground;

/// Stone below y = 0 and air above: cheap bricks that differ by coordinate. Records the OS thread
/// id of each brick it is asked for.
#[derive(Debug)]
struct Flat {
    seen: Mutex<BTreeSet<i32>>,
}

impl BrickSource for Flat {
    fn brick(&self, _level: usize, coord: BrickCoord) -> Brick {
        // SAFETY: `gettid` is the calling thread's id, with no arguments.
        let tid = unsafe { libc::syscall(libc::SYS_gettid) as i32 };
        self.seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tid);
        if coord.0[1] < 0 {
            Brick::solid(Material(7))
        } else {
            Brick::AIR
        }
    }
}

fn thread_ids() -> BTreeSet<i32> {
    std::fs::read_dir("/proc/self/task")
        .expect("Linux exposes the process's tasks")
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect()
}

#[test]
fn the_ground_fill_starts_no_os_thread_per_call_after_the_pool_is_made() {
    let source = Arc::new(Flat {
        seen: Mutex::new(BTreeSet::new()),
    });
    let mut ground = Ground::new(Some(source.clone()));
    // The first fill creates the pool; it is the only call that may start threads.
    ground.reset([0.0, 4.0, 0.0]);
    ground.fill();
    let live = thread_ids();
    let seen = source
        .seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    assert!(
        seen.is_subset(&live),
        "the first fill used a thread that is not alive: {:?}",
        seen.difference(&live).collect::<Vec<_>>()
    );
    for step in 1..=40 {
        ground.reset([f64::from(step) * 512.0, 4.0, 0.0]);
        ground.fill();
    }
    let seen = source
        .seen
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    let started: Vec<i32> = seen.difference(&live).copied().collect();
    assert!(
        started.is_empty(),
        "the ground fill started threads that were not alive after the first call: {started:?}"
    );
    assert!(
        seen.len() <= machine::threads(),
        "the ground fill used {} threads, more than the profile's {}",
        seen.len(),
        machine::threads()
    );
}
