//! Measures the CPU time of `Planet::coarse_brick` per mip level, on one core, in a block of
//! bricks around the spawn of the 40 km test Planet (the loader's fill spends most of its time
//! at the coarse levels).
//!
//! `cargo run --release -p planet-gen --example coarse_throughput -- [SEED]`

use std::time::Duration;

use brick_store::{BRICK_SIZE, BrickCoord};
use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_RADIUS, WorldMap};

/// This thread's CPU time so far.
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

/// Elsewhere (Windows), wall time since the first call: run it on an idle machine.
#[cfg(not(unix))]
fn cpu_now() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

fn main() {
    let seed = std::env::args()
        .nth(1)
        .map_or(0xB4A7_A9AC, |s| s.parse().expect("SEED"));
    let planet = Planet::new(WorldMap::with_radius(seed, 256, TEST_RADIUS));
    let spawn = planet.spawn();
    let mut total = Duration::ZERO;
    for level in 0..=13usize {
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let centre = spawn.map(|c| (c / width).floor() as i32);
        let reach = 12;
        let (mut bricks, mut time) = (0u64, Duration::ZERO);
        let mut solid = 0u64;
        for dx in -reach..=reach {
            for dy in -reach..=reach {
                for dz in -reach..=reach {
                    let coord = BrickCoord([centre[0] + dx, centre[1] + dy, centre[2] + dz]);
                    let t = cpu_now();
                    let brick = if level == 0 {
                        planet.brick(coord)
                    } else {
                        planet.coarse_brick(level, coord)
                    };
                    time += cpu_now() - t;
                    bricks += 1;
                    solid += u64::from(!brick.is_uniform());
                }
            }
        }
        total += time;
        println!(
            "level {level:>2}: {bricks:>7} bricks, {solid:>6} mixed, {:>8.1} us each, {:>7.2?} total",
            time.as_secs_f64() * 1e6 / bricks as f64,
            time
        );
    }
    println!("all levels {total:.2?}");
}
