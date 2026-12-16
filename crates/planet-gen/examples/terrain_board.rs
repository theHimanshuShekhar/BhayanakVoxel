//! The dev-only terrain look board's numbers (#397 review): builds the pinned seed's 512² map at
//! the radius and look variant in the environment and prints the land slope distribution, the
//! highest peak and the Spawn's latitude and longitude, for the board's images.
//!
//! `BHAYANAK_TERRAIN_LOOK=A|B|C|D|REF320 cargo run --release -p planet-gen --example terrain_board -- [RADIUS_KM]`

// The board's lat/lon readout is a development coordinate, not generator output.
#![allow(clippy::disallowed_methods)]

use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::Planet;
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, WorldMap, scaling};

fn main() {
    let mut args = std::env::args().skip(1);
    let km: f64 = args.next().map_or(100.0, |s| s.parse().expect("radius km"));
    let map_size: u32 = args.next().map_or(512, |s| s.parse().expect("map size"));
    let radius = scaling::radius_voxels(km.round() as u32);
    let map = WorldMap::with_radius(0xB4A7_A9AC, map_size, radius);
    let size = map.size();
    let units = f64::from(map.radius()) * f64::from(ELEVATION_UNITS_PER_METRE) / VOXELS_PER_METRE;
    let run = units * std::f64::consts::FRAC_PI_2 / f64::from(size);
    let mut slopes = Vec::new();
    let mut peak = i16::MIN;
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                peak = peak.max(t.elevation);
                if t.is_ocean() {
                    continue;
                }
                let rise = (0..4)
                    .map(|side| {
                        let (f, a, b) = map.neighbour(face, i, j, side);
                        (i32::from(t.elevation) - i32::from(map.texel(f, a, b).elevation)).abs()
                    })
                    .max()
                    .unwrap_or(0);
                slopes.push(f64::from(rise) / run);
            }
        }
    }
    slopes.sort_by(f64::total_cmp);
    let median = slopes[slopes.len() / 2];
    let steep = slopes.iter().filter(|&&s| s > 0.6).count() as f64 / slopes.len() as f64;
    let planet = Planet::new(map);
    let spawn = planet.spawn(100);
    let len = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / len);
    let lat = up[1].clamp(-1.0, 1.0).asin().to_degrees();
    let lon = up[2].atan2(up[0]).to_degrees();
    let peak_m = f64::from(peak) / f64::from(ELEVATION_UNITS_PER_METRE);
    println!(
        "look {:?} radius {km} km size {size}: median slope {median:.4}, over 0.6 {:.2}%, peak {peak_m:.0} m, spawn lat {lat:.6}, lon {lon:.6}",
        scaling::terrain_look(),
        100.0 * steep
    );
}
