use std::time::Instant;
use brick_store::VOXELS_PER_METRE;
use planet_gen::planet::Planet;
use planet_gen::world_map::cache;
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_RADIUS, WorldMap};
const SEED: u64 = 0xB4A7_A9AC;
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let which = args.get(1).map(|s| s.as_str()).unwrap_or("river");
    let stride: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(16);
    let runs: usize = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(3);
    let loaded = cache::load_or_build(cache::default_dir().as_deref(), SEED, 2048, WORLD_RADIUS, machine::threads());
    let map = loaded.map;
    let size = map.size();
    let mut found = Vec::new();
    let forest = planet_gen::biomes::table().find("Temperate forest");
    let meadow = planet_gen::biomes::table().find("Meadow");
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                if t.elevation >= SEA_LEVEL && t.drainage >= 160 && t.lake == NO_LAKE {
                    found.push((face, i, j));
                }
            }
        }
    }
    let (face, i, j) = found[found.len() / 2];
    let planet = Planet::new(map);
    let direction = planet.map().texel_direction(face, i, j);
    let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    let at = up.map(|u| u * radius);
    let coords: Vec<_> = planet.crust_coords(at, (20.0 * VOXELS_PER_METRE) as i32).into_iter().step_by(stride).collect();
    let _ = (forest, meadow, which);
    let mut best = f64::INFINITY;
    let mut last = 0.0;
    for _ in 0..runs {
        let started = Instant::now();
        for &c in &coords { std::hint::black_box(planet.brick(c)); }
        let us = started.elapsed().as_secs_f64() * 1e6 / coords.len() as f64;
        if us < best { best = us; }
        last = us;
    }
    println!("{which} {} bricks: last {:.2} min {:.2} us", coords.len(), last, best);
}
