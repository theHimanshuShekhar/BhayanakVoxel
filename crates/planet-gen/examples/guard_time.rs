//! CPU time of the Guard's cells (#480 round 2d) on the cached full-size map, per level, on one
//! core, with a hash of the bricks so that a change that only saves work can be seen to be one.
//!
//! `BHAYANAK_CACHE_DIR=... cargo run --release -p planet-gen --example guard_time -- [STEP]`
//!
//! STEP takes every STEPth of the Guard's cells (default 5).

use std::time::Duration;

use brick_store::{BRICK_SIZE, Brick, LocalCoord};
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, cache};

#[cfg(unix)]
fn cpu_now() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a valid timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

#[cfg(not(unix))]
fn cpu_now() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

fn mix(mut hash: u64, brick: &Brick) -> u64 {
    for i in 0..(BRICK_SIZE * BRICK_SIZE * BRICK_SIZE) {
        let at: LocalCoord =
            [i % 8, i / 8 % 8, i / 64].map(|c| u8::try_from(c).expect("within a brick"));
        let voxel = brick.get(at).map_or(0, |m| u64::from(m.0) + 1);
        hash = (hash ^ voxel).wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn main() {
    let step: usize = std::env::args()
        .nth(1)
        .map_or(5, |s| s.parse().expect("STEP"));
    let dir = cache::default_dir().expect("a cache folder");
    let loaded = cache::load_or_build(
        Some(&dir),
        0xB4A7_A9AC,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    );
    println!("map {:?} in {:.2?}", loaded.outcome, loaded.took);
    let planet = Planet::new(loaded.map);
    let cells = planet.guard_cells(17);
    let cells: Vec<_> = cells.into_iter().step_by(step).collect();
    let mut all = 0xcbf2_9ce4_8422_2325u64;
    let mut total = Duration::ZERO;
    for level in (13..=17usize).rev() {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        let mut bricks = 0usize;
        let t = cpu_now();
        for &cell in &cells {
            for (_, coord, brick, solid) in planet.guard_cell(level..=level, 17, cell) {
                for c in coord.0 {
                    hash = (hash ^ c as u64).wrapping_mul(0x0100_0000_01b3);
                }
                hash = mix(hash, &brick) ^ u64::from(solid);
                bricks += 1;
            }
        }
        let took = cpu_now() - t;
        total += took;
        all = (all ^ hash).wrapping_mul(0x0100_0000_01b3);
        println!(
            "level {level}: {bricks:>6} bricks, {:>7.2} s, {:>8.2} ms each, hash {hash:016x}",
            took.as_secs_f64(),
            took.as_secs_f64() * 1e3 / bricks.max(1) as f64
        );
    }
    println!(
        "{} cells: {:.2} s, hash {all:016x}",
        cells.len(),
        total.as_secs_f64()
    );
}
