//! What share of the regions round a place is plain ground (#562), so that the fill can make it.
//! `cargo run --release -p planet-gen --example plain_share`

use std::collections::BTreeMap;

use brick_store::{BrickCoord, VOXELS_PER_METRE};
use planet_gen::biomes;
use planet_gen::planet::Planet;
use planet_gen::planet::plain::Region;
use planet_gen::world_map::{WORLD_MAP_SIZE, WorldMap};

/// Metres from the place to the farthest region's middle.
const REACH_M: f64 = 100.0;

fn main() {
    let map = std::sync::Arc::new(WorldMap::generate(1, WORLD_MAP_SIZE));
    let planet = Planet::from_shared_map(map.clone());
    let spawn = planet.spawn();
    share(&planet, "Spawn", spawn);
    // Walk east from the Spawn, round the Planet, to the first sea and the first forest.
    let sea = planet.sea_radius();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let flat = (up[0] * up[0] + up[1] * up[1]).sqrt();
    let east = [-up[1] / flat, up[0] / flat, 0.0];
    let (mut coasts, mut wet, mut forest) = (0, false, false);
    for step in 4..8000 {
        let angle = f64::from(step) * 25.0 * VOXELS_PER_METRE / sea;
        let through: [f64; 3] = std::array::from_fn(|a| up[a] + east[a] * angle);
        let long = through.iter().map(|c| c * c).sum::<f64>().sqrt();
        let at = through.map(|c| c * sea / long);
        let height = planet.ground_height(at);
        let point: [f64; 3] = at.map(|c| c * (sea + height) / sea);
        if coasts < 4 && (height < 0.0) != wet {
            coasts += 1;
            share(&planet, &format!("coast {coasts}"), point);
        }
        wet = height < 0.0;
        let name = &biomes::table().get(planet.biome_at(at, 1.0)).name;
        if !forest && height > 100.0 && name.to_lowercase().contains("forest") {
            forest = true;
            share(&planet, &format!("forest ({name})"), point);
        }
    }
}

/// The surface regions of level 0 within [`REACH_M`] of `at` (Voxels), and why the others are
/// not plain. A surface region is one the ground passes through at its middle column.
fn share(planet: &Planet, name: &str, at: [f64; 3]) {
    let width = f64::from(Region::BRICKS) * 8.0;
    let reach = REACH_M * VOXELS_PER_METRE;
    let steps = (reach / width).ceil() as i32;
    let home = Region::holding(0, BrickCoord(at.map(|c| (c / 8.0).floor() as i32)));
    let mut why: BTreeMap<String, usize> = BTreeMap::new();
    let mut all = 0;
    let side = Region::BRICKS as i32;
    for z in -steps..=steps {
        for y in -steps..=steps {
            for x in -steps..=steps {
                let first = std::array::from_fn(|a| home.first[a] + [x, y, z][a] * side);
                let region = Region { first, ..home };
                let middle: [f64; 3] =
                    std::array::from_fn(|a| f64::from(first[a]) * 8.0 + width / 2.0);
                let away: f64 = (0..3)
                    .map(|a| (middle[a] - at[a]) * (middle[a] - at[a]))
                    .sum::<f64>()
                    .sqrt();
                let radius = middle.iter().map(|c| c * c).sum::<f64>().sqrt();
                let up = middle.map(|c| c / radius);
                let ground =
                    planet.sea_radius() + planet.ground_height(up.map(|c| c * planet.sea_radius()));
                if away > reach || (ground - radius).abs() > width / 2.0 {
                    continue;
                }
                all += 1;
                let named = |answer: Result<(), _>| {
                    answer.map_or_else(|e| format!("{e:?}"), |()| "plain".into())
                };
                let mut answer = named(planet.plain(region));
                if answer == "Sea" {
                    answer = format!("Sea then {}", named(planet.plain_but_for_the_sea(region)));
                }
                *why.entry(answer).or_default() += 1;
            }
        }
    }
    let line: Vec<String> = why
        .iter()
        .map(|(k, n)| format!("{k} {n} ({:.0}%)", 100.0 * *n as f64 / all as f64))
        .collect();
    println!(
        "{name}: {all} surface regions within {REACH_M} m: {}",
        line.join(", ")
    );
}
