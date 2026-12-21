//! How much of the land a canyon is, for other thresholds than the build's (#292): the share of
//! land texels that have a channel of at least a drainage, with walls that rise at least so many
//! metres on both sides within a reach, as `reclassify` (`world_map.rs`) reads the carved land.
//! It reads the finished map, so the thresholds are tried without building it again.
//!
//! `cargo run --release -p planet-gen --example canyon_share -- [SIZE] [SEED]`
//!
//! It prints the share that the map has now (`Family::Canyon`), and for each reach, drainage and
//! wall the share of the land that qualifies, and for each wall the share of the valley that is
//! left at the build's reach, drainage and valley wall when the canyon takes that wall (a texel
//! that is a canyon is not a valley). A wall is the rise at exactly the reach on both sides,
//! along one of four axes (the greatest of the four lesser rises), as `reclassify` reads it, not
//! the greatest within the reach.

use planet_gen::world_map::cache;
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, Family, WORLD_RADIUS, wall_reach};

const DRAINAGES: [u8; 3] = [112, 104, 96];
const WALLS_M: [f64; 7] = [250.0, 200.0, 150.0, 120.0, 100.0, 80.0, 60.0];
/// The build's: the drainages and the valley's wall of `reclassify`; the wall reach is metric
/// ([`planet_gen::world_map::wall_reach`]) and is read from the map's radius and size.
const BUILD_CANYON_DRAINAGE: u8 = 112;
const BUILD_VALLEY_DRAINAGE: u8 = 96;
const BUILD_VALLEY_WALL_M: f64 = 60.0;

fn main() {
    let mut args = std::env::args().skip(1);
    let size: u32 = args.next().map_or(2048, |s| s.parse().expect("SIZE"));
    let seed: u64 = args
        .next()
        .map_or(0xB4A7_A9AC, |s| s.parse().expect("SEED"));
    let dir = cache::default_dir();
    let loaded = cache::load_or_build(dir.as_deref(), seed, size, WORLD_RADIUS, machine::threads());
    let map = loaded.map;
    let build_reach = wall_reach(map.radius(), map.size());
    let reaches = [
        build_reach.saturating_sub(4).max(1),
        build_reach,
        build_reach + 4,
    ];
    let s = size as usize;
    let units = f64::from(ELEVATION_UNITS_PER_METRE);
    // For each row, the counts: land, the map's canyons, and for each (reach, drainage, wall).
    let combos = reaches.len() * DRAINAGES.len() * WALLS_M.len();
    // After the combinations, the valleys left at each canyon wall.
    let width = 2 + combos + WALLS_M.len();
    let rows = machine::par_pieces(6 * s, machine::threads(), |row| {
        let (face, j) = (row / s, row % s);
        let mut counts = vec![0u64; width];
        for i in 0..s {
            let here = map.texel(face, i as u32, j as u32);
            if here.is_ocean() {
                continue;
            }
            counts[0] += 1;
            counts[1] += u64::from(here.family == Family::Canyon);
            let height =
                |a: usize, b: usize| i32::from(map.texel(face, a as u32, b as u32).elevation);
            for (r, &reach) in reaches.iter().enumerate() {
                if i < reach || j < reach || i + reach >= s || j + reach >= s {
                    continue;
                }
                let k = reach as isize;
                let at = |di: isize, dj: isize| {
                    height((i as isize + di) as usize, (j as isize + dj) as usize)
                };
                let base = i32::from(here.elevation);
                let walls = [(k, 0), (0, k), (k, k), (k, -k)]
                    .into_iter()
                    .map(|(a, b)| (at(a, b) - base).min(at(-a, -b) - base))
                    .max()
                    .unwrap_or(0);
                if reach == build_reach
                    && here.drainage >= BUILD_VALLEY_DRAINAGE
                    && f64::from(walls) >= BUILD_VALLEY_WALL_M * units
                {
                    for (w, &metres) in WALLS_M.iter().enumerate() {
                        let canyon = here.drainage >= BUILD_CANYON_DRAINAGE
                            && f64::from(walls) >= metres * units;
                        counts[2 + combos + w] += u64::from(!canyon);
                    }
                }
                for (d, &drainage) in DRAINAGES.iter().enumerate() {
                    if here.drainage < drainage {
                        continue;
                    }
                    for (w, &metres) in WALLS_M.iter().enumerate() {
                        if f64::from(walls) >= metres * units {
                            counts[2 + (r * DRAINAGES.len() + d) * WALLS_M.len() + w] += 1;
                        }
                    }
                }
            }
        }
        counts
    });
    let mut total = vec![0u64; width];
    for row in rows {
        for (t, c) in total.iter_mut().zip(row) {
            *t += c;
        }
    }
    let land = total[0].max(1) as f64;
    println!(
        "{size}^2 x 6, seed {seed:#x}, generator {}: {} land texels, the map's canyons {:.2}% of the land",
        planet_gen::GENERATOR_VERSION,
        total[0],
        100.0 * total[1] as f64 / land
    );
    println!("share of the land (%) by reach in texels, drainage and the walls' height in metres");
    print!("{:>6} {:>5}", "reach", "drain");
    for m in WALLS_M {
        print!(" {m:>6.0}");
    }
    println!();
    for (r, &reach) in reaches.iter().enumerate() {
        for (d, &drainage) in DRAINAGES.iter().enumerate() {
            print!("{reach:>6} {drainage:>5}");
            for w in 0..WALLS_M.len() {
                let c = total[2 + (r * DRAINAGES.len() + d) * WALLS_M.len() + w];
                print!(" {:>6.2}", 100.0 * c as f64 / land);
            }
            println!();
        }
    }
    println!(
        "valley share of the land (%) at reach {build_reach}, drainage {BUILD_VALLEY_DRAINAGE}, walls {BUILD_VALLEY_WALL_M} m, when the canyon (drainage {BUILD_CANYON_DRAINAGE}) has the walls above:"
    );
    print!("{:>12}", "");
    for m in WALLS_M {
        print!(" {m:>6.0}");
    }
    println!();
    print!("{:>12}", "valley");
    for w in 0..WALLS_M.len() {
        print!(" {:>6.2}", 100.0 * total[2 + combos + w] as f64 / land);
    }
    println!();
}
