//! Counts the rivers and lakes of a map (#292): texels by drainage, and lake texels.
use planet_gen::world_map::{NO_LAKE, TEST_MAP_SIZE, TEST_RADIUS, WORLD_RADIUS, WorldMap};

fn main() {
    let big = std::env::args().nth(1).is_some_and(|a| a == "big");
    let (size, radius) = if big {
        (2048, WORLD_RADIUS)
    } else {
        (TEST_MAP_SIZE, TEST_RADIUS)
    };
    let map = if big {
        WorldMap::with_radius(0xB4A7_A9AC, size, radius)
    } else {
        WorldMap::with_radius(0xB4A7_A9AC, size, radius)
    };
    let mut by = [0usize; 256];
    let (mut land, mut lakes) = (0usize, 0usize);
    for f in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(f, i, j);
                if t.elevation >= 0 {
                    land += 1;
                    by[usize::from(t.drainage)] += 1;
                    if t.lake != NO_LAKE {
                        lakes += 1;
                    }
                }
            }
        }
    }
    println!("land {land} lake texels {lakes}");
    for thr in [96usize, 104, 112, 120, 128, 144, 160, 192, 224, 250] {
        let n: usize = by[thr..].iter().sum();
        println!(
            "drainage >= {thr}: {n} texels ({:.2}% of land)",
            n as f64 / land as f64 * 100.0
        );
    }
}
