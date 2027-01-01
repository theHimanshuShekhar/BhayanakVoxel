//! Temporary probe (#562): what `fill_columns` costs on inland tiles, on one thread.
use std::hint::black_box;
use std::time::Instant;

use planet_gen::heights::TileKey;
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_MAP_SIZE, WorldMap};

fn main() {
    let planet = Planet::new(WorldMap::generate(1, WORLD_MAP_SIZE));
    let sea = planet.sea_radius();
    for level in [0u8, 3, 5] {
        // Tiles whose middle and corners are all well over the sea, spread over the faces.
        let mut tiles = Vec::new();
        let size = f64::from(1u32 << level);
        'search: for n in 0..20_000u32 {
            let face = (n % 6) as u8;
            let spread = |k: u32| (f64::from((n / 6).wrapping_mul(k) % 1000) / 500.0 - 1.0) * 0.7;
            let (u, v) = (spread(619), spread(383));
            let at = [u, v].map(|a: f64| (a * sea / size / 64.0).floor() as i32);
            let land = [(0.0, 0.0), (-0.002, -0.002), (0.002, 0.002)].iter().all(|&(du, dv)| {
                let mut through = [0.0; 3];
                let major = usize::from(face / 2);
                through[major] = if face % 2 == 0 { 1.0 } else { -1.0 };
                through[(major + 1) % 3] = (u + du).tan();
                through[(major + 2) % 3] = (v + dv).tan();
                let length = through.iter().map(|c| c * c).sum::<f64>().sqrt();
                planet.ground_height(through.map(|c| c / length * sea)) > 400.0
            });
            if land {
                tiles.push(TileKey { face, level, at });
                if tiles.len() == 64 {
                    break 'search;
                }
            }
        }
        let best = (0..15)
            .map(|_| {
                let started = Instant::now();
                for &tile in &tiles {
                    black_box(planet.fill_columns(tile));
                }
                started.elapsed().as_secs_f64() * 1e6 / tiles.len() as f64
            })
            .fold(f64::MAX, f64::min);
        println!("level {level}: {} inland tiles, {best:.1} µs a tile", tiles.len());
    }
}
