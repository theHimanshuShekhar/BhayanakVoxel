//! Builds the real Planet's world map and prints how long it took and its content hash: the
//! quick check that a change to the build is faster and the same (#264).
//!
//! `cargo run --release -p planet-gen --example map_build -- [SIZE]`
//!
//! SIZE is the texels a face (default 4096, the real Planet). `THREADS=n` builds on `n` threads
//! (default all), `EROSION=amplify:20` or `EROSION=coarse:17:3` runs the other mode of #291, and
//! `SAMPLE=ms` prints, every `ms`, the process's CPU use and how many of its threads were busy
//! (from `/proc/self/task/*/stat`, Linux only), to see which stage keeps the threads busy.

use std::time::Instant;

use planet_gen::world_map::{ErosionMode, WorldMap, scaling};

const SEED: u64 = 0xB4A7_A9AC;

/// The process's user and system CPU seconds so far (all threads, those that have ended included)
/// and its peak resident set in MiB, from `/proc/self` (Linux only; zeros elsewhere).
fn usage() -> ((f64, f64), u64) {
    let cpu = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| {
            let rest = s.rsplit_once(')')?.1.to_string();
            let f: Vec<&str> = rest.split_whitespace().collect();
            let user: u64 = f.get(11)?.parse().ok()?;
            let system: u64 = f.get(12)?.parse().ok()?;
            Some((user as f64 / 100.0, system as f64 / 100.0))
        })
        .unwrap_or((0.0, 0.0));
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

/// The resident set now, in MiB.
fn resident() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmRSS:"))?
                .split_whitespace()
                .nth(1)?
                .parse::<u64>()
                .ok()
        })
        .unwrap_or(0)
        / 1024
}

/// The CPU ticks (user + system) of each live thread of the process now, by thread id, and the
/// process's own total (which keeps the threads that have ended).
fn thread_ticks() -> (std::collections::BTreeMap<String, u64>, u64) {
    let ticks = |s: String, skip: usize| -> Option<u64> {
        let f: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
        Some(f.get(skip)?.parse::<u64>().ok()? + f.get(skip + 1)?.parse::<u64>().ok()?)
    };
    let threads = std::fs::read_dir("/proc/self/task")
        .map(|dir| {
            dir.filter_map(|e| {
                let path = e.ok()?.path();
                let id = path.file_name()?.to_string_lossy().into_owned();
                Some((
                    id,
                    ticks(std::fs::read_to_string(path.join("stat")).ok()?, 11)?,
                ))
            })
            .collect()
        })
        .unwrap_or_default();
    let all = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|s| ticks(s, 11))
        .unwrap_or(0);
    (threads, all)
}

/// Samples the threads' CPU every `ms` until the process ends: the time, the CPU the process used
/// in the interval as a share of one core (all threads, those that ended in it included), and
/// how many threads that were alive at both ends used over half a core (a thread that began or
/// ended inside the interval is not counted, so the count is the lower bound).
fn sample(ms: u64, from: Instant) {
    std::thread::spawn(move || {
        let (mut last, mut last_all) = thread_ticks();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(ms));
            let (now, all) = thread_ticks();
            let busy = now
                .iter()
                .filter(|(id, t)| {
                    last.get(*id)
                        .is_some_and(|b| (**t - b) as f64 * 10.0 / ms as f64 > 0.5)
                })
                .count();
            println!(
                "  t {:6.2} s  cpu {:5.0}%  busy threads (alive throughout) {busy}  resident {} MiB",
                from.elapsed().as_secs_f64(),
                (all - last_all) as f64 * 1000.0 / ms as f64,
                resident()
            );
            (last, last_all) = (now, all);
        }
    });
}

/// `amplify:20`, `coarse:17:3`, or `coarse:200:3:kdt=0.02:floor=0.4` (a `KDT` and a floor of uplift
/// on all land in metres a step: a candidate steady state, #292).
fn erosion_mode(v: &str) -> ErosionMode {
    let mut n = Vec::new();
    let (mut kdt, mut floor) = (None, None);
    for part in v.split(':').skip(1) {
        if let Some(x) = part.strip_prefix("kdt=") {
            kdt = Some((x.parse::<f64>().unwrap() * 1000.0).round() as u32);
        } else if let Some(x) = part.strip_prefix("floor=") {
            floor = Some((x.parse::<f64>().unwrap() * 1000.0).round() as u32);
        } else {
            n.push(part.parse::<usize>().unwrap());
        }
    }
    if v.starts_with("amplify") {
        ErosionMode::Amplify { steps: n[0] }
    } else if kdt.is_some() || floor.is_some() {
        ErosionMode::Tuned {
            coarse: n[0],
            fine: n[1],
            kdt_milli: kdt.unwrap_or(30),
            floor_mm: floor.unwrap_or(0),
        }
    } else {
        ErosionMode::CoarseToFine {
            coarse: n[0],
            fine: n[1],
        }
    }
}

fn main() {
    let size: u32 = std::env::args()
        .nth(1)
        .map_or(4096, |s| s.parse().expect("SIZE"));
    let threads = std::env::var("THREADS").map_or_else(
        |_| machine::threads(),
        |v| v.parse().expect("THREADS is a number"),
    );
    let mode = std::env::var("EROSION").map_or(ErosionMode::DEFAULT, |v| erosion_mode(&v));
    let radius_km: u32 = std::env::var("RADIUS_KM").map_or(100, |v| v.parse().expect("RADIUS_KM"));
    let radius = scaling::radius_voxels(radius_km);
    // The game builds the map while it loads, with the pool's workers at the ordinary priority.
    let _loading = machine::loading();
    let started = Instant::now();
    if let Ok(ms) = std::env::var("SAMPLE") {
        sample(ms.parse().expect("SAMPLE is milliseconds"), started);
    }
    let (map, stages) = WorldMap::with_erosion(SEED, size, radius, threads, mode);
    let took = started.elapsed();
    let mut printed = stages.clone();
    let change = std::mem::take(&mut printed.stream_parts.change);
    println!("stages on {} threads: {printed:.2?}", stages.threads);
    if std::env::var("CHANGE").is_ok() {
        println!(
            "per step of the stream stage: net / mean |change| / greatest change / mean land height (m)"
        );
        for (k, c) in change.iter().enumerate() {
            println!(
                "  step {:3}: {:8.3} {:8.3} {:8.1} {:8.1}",
                k + 1,
                c.net,
                c.mean,
                c.greatest,
                c.height
            );
        }
    }
    let ((user, system), peak) = usage();
    println!(
        "process CPU {:.1} s (user {user:.1}, system {system:.1}), peak resident {peak} MiB",
        user + system
    );
    let hashed = Instant::now();
    let hash = map.content_hash();
    println!(
        "world map of {size} texels a face at {radius_km} km: built in {took:.2?}, hash {hash:#018x} (hashed in {:.2?})",
        hashed.elapsed()
    );
}
