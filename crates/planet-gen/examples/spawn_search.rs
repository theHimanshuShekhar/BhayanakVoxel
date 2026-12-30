//! Times the Spawn search (#262) alone on full-size world maps (#573): the map is built once and
//! kept in a folder, and every later run only reads it and searches.
//!
//! `cargo run --release -p planet-gen --example spawn_search -- DIR KM SEED...`
//!
//! `DIR` holds the maps (about 1.6 GB each), `KM` is the Planet's radius and each `SEED` is a
//! number, `0x` for hex. `THREADS=n` searches on `n` threads (default all). Each line gives the
//! search's wall time, the CPU time of all its threads and the Spawn's bits.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use planet_gen::world_map::{WORLD_MAP_SIZE, cache, scaling, search_spawn};

/// The CPU time of all the process's threads so far.
#[cfg(unix)]
fn cpu_now() -> Duration {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a plain out-parameter.
    unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut t) };
    Duration::new(t.tv_sec as u64, t.tv_nsec as u32)
}

/// The CPU time of all the process's threads so far.
#[cfg(windows)]
fn cpu_now() -> Duration {
    use std::ffi::c_void;
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn GetProcessTimes(
            process: *mut c_void,
            created: *mut u64,
            exited: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }
    let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: four plain out-parameters, each the eight bytes of a FILETIME.
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    assert_ne!(ok, 0, "GetProcessTimes");
    // In units of 100 ns.
    Duration::from_nanos((kernel + user) * 100)
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("DIR"));
    let km: u32 = args.next().expect("KM").parse().expect("KM");
    let threads = std::env::var("THREADS").map_or_else(
        |_| machine::threads(),
        |v| v.parse().expect("THREADS is a number"),
    );
    let radius = scaling::radius_voxels(km);
    for arg in args {
        let seed = arg
            .strip_prefix("0x")
            .map_or_else(|| arg.parse(), |hex| u64::from_str_radix(hex, 16))
            .expect("SEED");
        let loaded = cache::load_or_build(Some(&dir), seed, WORLD_MAP_SIZE, radius, threads);
        let map = Arc::new(loaded.map);
        let cpu = cpu_now();
        let (spawn, made, searched) = search_spawn(&map, threads);
        let cpu = cpu_now() - cpu;
        println!(
            "{km} km seed {seed:#x} threads {threads}: planet {:.3} s, search {:.3} s, cpu {:.3} s, \
             {}, score {}, bits {:?}, {} ({:?}, map {:.1} s)",
            made.as_secs_f64(),
            searched.as_secs_f64(),
            cpu.as_secs_f64(),
            spawn.step,
            spawn.score,
            spawn.point.map(f64::to_bits),
            if spawn == *map.spawn() {
                "same as the map's"
            } else {
                "DIFFERS from the map's"
            },
            loaded.outcome,
            loaded.took.as_secs_f64(),
        );
    }
}
