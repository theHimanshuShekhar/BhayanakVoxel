//! What the CPU parts of the plain ground fill cost against today's generator (#562), on one
//! thread: `cargo run --release -p planet-gen --example fill_cost`

use std::collections::BTreeMap;
use std::hint::black_box;
use std::time::Instant;

use brick_store::{BrickCoord, VOXELS_PER_METRE};
use planet_gen::biomes;
use planet_gen::fill::{self, Made, Place};
use planet_gen::heights::{HeightMaker, TileKey};
use planet_gen::planet::Planet;
use planet_gen::planet::plain::Region;
use planet_gen::world_map::{WORLD_MAP_SIZE, WorldMap};

/// Surface regions measured at each place.
const REGIONS: usize = 16;

fn main() {
    let map = std::sync::Arc::new(WorldMap::generate(1, WORLD_MAP_SIZE));
    let planet = Planet::from_shared_map(map);
    let spawn = planet.spawn();
    measure(&planet, "Spawn", spawn);
    match forest(&planet, spawn) {
        Some(at) => measure(&planet, "forest", at),
        None => println!("no forest found"),
    }
}

/// The first forest to the east of `spawn`, in Voxels.
fn forest(planet: &Planet, spawn: [f64; 3]) -> Option<[f64; 3]> {
    let sea = planet.sea_radius();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let flat = (up[0] * up[0] + up[1] * up[1]).sqrt();
    let east = [-up[1] / flat, up[0] / flat, 0.0];
    (4..8000).find_map(|step| {
        let angle = f64::from(step) * 25.0 * VOXELS_PER_METRE / sea;
        let through: [f64; 3] = std::array::from_fn(|a| up[a] + east[a] * angle);
        let long = through.iter().map(|c| c * c).sum::<f64>().sqrt();
        let at = through.map(|c| c * sea / long);
        let height = planet.ground_height(at);
        let name = &biomes::table().get(planet.biome_at(at, 1.0)).name;
        (height > 100.0 && name.to_lowercase().contains("forest"))
            .then(|| at.map(|c| c * (sea + height) / sea))
    })
}

/// The [`REGIONS`] surface regions of level 0 nearest `at`.
fn regions(planet: &Planet, at: [f64; 3]) -> Vec<Region> {
    let width = f64::from(Region::BRICKS) * 8.0;
    let home = Region::holding(0, BrickCoord(at.map(|c| (c / 8.0).floor() as i32)));
    let side = Region::BRICKS as i32;
    let mut found = Vec::new();
    for z in -4..=4 {
        for y in -4..=4 {
            for x in -4..=4 {
                let first: [i32; 3] = std::array::from_fn(|a| home.first[a] + [x, y, z][a] * side);
                let middle: [f64; 3] =
                    std::array::from_fn(|a| f64::from(first[a]) * 8.0 + width / 2.0);
                let away: f64 = (0..3)
                    .map(|a| (middle[a] - at[a]) * (middle[a] - at[a]))
                    .sum();
                let radius = middle.iter().map(|c| c * c).sum::<f64>().sqrt();
                let up = middle.map(|c| c / radius);
                let sea = planet.sea_radius();
                let ground = sea + planet.ground_height(up.map(|c| c * sea));
                if (ground - radius).abs() <= width / 2.0 {
                    found.push((away, Region { first, ..home }));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.into_iter().take(REGIONS).map(|f| f.1).collect()
}

fn ms(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

fn measure(planet: &Planet, name: &str, at: [f64; 3]) {
    let regions = regions(planet, at);
    let count = regions.len() as f64;
    let sea = planet.sea_radius();

    let started = Instant::now();
    let plain = regions.iter().filter(|&&r| planet.plain(r).is_ok()).count();
    let plain_ms = ms(started);

    let coords: Vec<BrickCoord> = regions.iter().flat_map(|r| r.coords()).collect();
    let places: Vec<Place> = coords.iter().map(|&c| Place::new(sea, 0, c)).collect();
    let mut keys: Vec<TileKey> = places.iter().flat_map(Place::tiles).collect();
    keys.sort_unstable_by_key(|k| (k.face, k.level, k.at));
    keys.dedup();

    let started = Instant::now();
    let maker = HeightMaker::new(planet.map());
    let heights = maker.tiles(&keys, 1);
    let height_ms = ms(started);

    let started = Instant::now();
    let columns: Vec<Vec<fill::Column>> = keys.iter().map(|&k| planet.fill_columns(k)).collect();
    let columns_ms = ms(started);

    let made = Made(
        keys.iter()
            .copied()
            .zip(heights.into_iter().zip(columns))
            .collect::<BTreeMap<_, _>>(),
    );
    let beds = planet.fill_beds();
    let rows = fill::rows();
    let started = Instant::now();
    let mut mixed = 0;
    for place in &places {
        let filled = black_box(fill::fill(&rows, &beds, place, &made));
        mixed += usize::from(matches!(filled, fill::Filled::Mixed(_)));
    }
    let fill_ms = ms(started);

    // Today's: every brick's air and solid checks, then the bricks neither proves.
    let started = Instant::now();
    let mut generated = 0;
    let mut kept = 0;
    for &coord in &coords {
        if planet.air_below(0, coord) || planet.solid_below(0, coord) {
            continue;
        }
        generated += 1;
        let brick = black_box(planet.brick(coord));
        kept += usize::from(brick != brick_store::Brick::AIR);
    }
    let today_ms = ms(started);

    let tiles = keys.len() as f64;
    println!("{name}: {count} surface regions, {plain} plain, {tiles} tiles");
    println!(
        "  columns {:.2} ms a tile, {:.2} ms a region (tiles shared)",
        columns_ms / tiles,
        columns_ms / count
    );
    println!("  plain check {:.2} ms a region", plain_ms / count);
    println!(
        "  CPU heights {:.2} ms a tile; CPU fill {:.1} us a brick, {:.2} ms a region, {:.0} mixed a region",
        height_ms / tiles,
        fill_ms * 1000.0 / places.len() as f64,
        fill_ms / count,
        mixed as f64 / count
    );
    println!(
        "  today {:.1} ms a region ({:.0} bricks generated, {:.0} kept a region)",
        today_ms / count,
        generated as f64 / count,
        kept as f64 / count
    );
    println!(
        "  columns and plain check are {:.0}% of today",
        100.0 * (columns_ms + plain_ms) / today_ms
    );
}
