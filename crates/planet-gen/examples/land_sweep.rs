//! CPU time to generate a brick over land all round the Planet, per mip level, on one core: 5×5×5
//! bricks at the ground at each land point of 128 directions of a Fibonacci lattice, on the 40 km
//! test Planet. The directions are the same on every version of the generator, so two versions are
//! compared over the same spread of country, not over whatever their spawns happen to lie in.
//!
//! It also prints a hash of the Voxels of each level's bricks, which a change that only saves work
//! leaves as it was.
//!
//! `cargo run --release -p planet-gen --example land_sweep -- [SEED]`
//!
//! `PART=0..4` takes a quarter of the directions, for four runs side by side (each then holds only
//! its own part's mean and hash).

// A measuring tool: its directions need not be the same bits on every machine.
#![allow(clippy::disallowed_methods)]

use std::time::Duration;

use brick_store::{BRICK_SIZE, Brick, BrickCoord, LocalCoord};
use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_RADIUS, WorldMap};

/// The directions of the lattice.
const DIRECTIONS: usize = 128;
/// The levels measured.
const LEVELS: [usize; 6] = [0, 2, 4, 6, 8, 10];
/// The least elevation a direction is taken as land at, in Voxels.
const LAND: f64 = 40.0;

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

/// `hash` with the Voxels of `brick` mixed in (FNV-1a).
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
    let seed = std::env::args()
        .nth(1)
        .map_or(0xB4A7_A9AC, |s| s.parse().expect("SEED"));
    let part: Option<usize> = std::env::var("PART").ok().map(|v| v.parse().expect("PART"));
    let planet = Planet::new(WorldMap::with_radius(seed, 256, TEST_RADIUS));
    let mut us = [0.0f64; LEVELS.len()];
    let mut hashes = [0xcbf2_9ce4_8422_2325u64; LEVELS.len()];
    let (mut land, mut mixed) = (0u32, 0u32);
    for k in (0..DIRECTIONS).filter(|k| part.is_none_or(|p| k % 4 == p)) {
        let z = 1.0 - (2.0 * k as f64 + 1.0) / DIRECTIONS as f64;
        // The golden angle.
        let phi = k as f64 * 2.399_963_229_728_653;
        let r = (1.0 - z * z).sqrt();
        let direction = [r * phi.cos(), r * phi.sin(), z];
        let elevation = planet.map().elevation_at(direction);
        if elevation < LAND {
            continue;
        }
        land += 1;
        let ground = direction.map(|c| c * (planet.sea_radius() + elevation));
        for (slot, level) in LEVELS.into_iter().enumerate() {
            let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let at = ground.map(|c| (c / width).floor() as i32);
            for i in 0..125 {
                let offset = [i % 5 - 2, i / 5 % 5 - 2, i / 25 - 2];
                let coord = BrickCoord(std::array::from_fn(|a| at[a] + offset[a]));
                let from = cpu_now();
                let brick = if level == 0 {
                    planet.brick(coord)
                } else {
                    planet.coarse_brick(level, coord)
                };
                us[slot] += (cpu_now() - from).as_secs_f64() * 1e6;
                mixed += u32::from(!brick.is_uniform());
                hashes[slot] = mix(hashes[slot], &brick);
            }
        }
    }
    println!("land directions {land}, mixed bricks {mixed}");
    for (slot, level) in LEVELS.into_iter().enumerate() {
        println!(
            "L{level:<2} {:>7.1} us a brick  hash {:016x}",
            us[slot] / (f64::from(land) * 125.0),
            hashes[slot]
        );
    }
    println!("sum {:.2} s", us.iter().sum::<f64>() / 1e6);
}
