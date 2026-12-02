//! Builds the real Planet's world map and prints how long it took and its content hash: the
//! quick check that a change to the build is faster and the same (#264).
//!
//! `cargo run --release -p planet-gen --example map_build -- [SIZE]`
//!
//! SIZE is the texels a face (default 2048, the real Planet).

use std::time::Instant;

use planet_gen::world_map::{WORLD_RADIUS, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;

/// The process's CPU seconds so far (all threads, those that have ended included) and its peak
/// resident set in MiB, from `/proc/self` (Linux only; zeros elsewhere).
fn usage() -> (f64, u64) {
    let cpu = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit_once(')')?.1.to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            let ticks: u64 = f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?;
            Some(ticks as f64 / 100.0)
        })
        .unwrap_or(0.0);
    let peak = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<u64>()
                .ok()
        })
        .unwrap_or(0);
    (cpu, peak / 1024)
}

fn main() {
    let size: u32 = std::env::args()
        .nth(1)
        .map_or(2048, |s| s.parse().expect("SIZE"));
    let started = Instant::now();
    let (map, stages) = WorldMap::with_threads(SEED, size, WORLD_RADIUS, machine::threads());
    let took = started.elapsed();
    println!("stages on {} threads: {stages:.2?}", stages.threads);
    let (cpu, peak) = usage();
    println!("process CPU {cpu:.1} s, peak resident {peak} MiB");
    let hashed = Instant::now();
    let hash = map.content_hash();
    println!(
        "world map of {size} texels a face: built in {took:.2?}, hash {hash:#018x} (hashed in {:.2?})",
        hashed.elapsed()
    );
}
