//! Times the Spawn search (#262) alone on full-size world maps (#573): the map is built once and
//! kept in a folder, and every later run only reads it and searches.
//!
//! `cargo run --release -p planet-gen --example spawn_search -- DIR KM SEED...`
//!
//! `DIR` holds the maps (about 1.6 GB each), `KM` is the Planet's radius and each `SEED` is a
//! number, `0x` for hex. `THREADS=n` searches on `n` threads (default all). Each line gives the
//! load of the machine, the search's time and the Spawn's bits.

use std::path::PathBuf;
use std::sync::Arc;

use planet_gen::world_map::{WORLD_MAP_SIZE, cache, scaling, search_spawn};

fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split_whitespace().next().map(str::to_owned))
        .unwrap_or_default()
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
        let load = load_average();
        let (spawn, made, searched) = search_spawn(&map, threads);
        println!(
            "{km} km seed {seed:#x} load {load} threads {threads}: planet {:.2} s, search {:.2} s, \
             {}, score {}, bits {:?}, {} ({:?}, map {:.1} s)",
            made.as_secs_f64(),
            searched.as_secs_f64(),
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
        println!("    {}", planet_gen::spawn_work()); // MEASURE
    }
}
