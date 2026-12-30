//! Trial #562 part 3: how much of the Plants' time is choosing and growing them, and how much is
//! turning their shapes into Voxels. Throwaway probe for the ranked table.
//!
//! `cargo run --release -p planet-gen --example trial_tree_split`

use std::collections::BTreeSet;
use std::time::Instant;

use brick_store::BrickCoord;
use planet_gen::planet::Planet;
use planet_gen::trial;
use planet_gen::world_map::cache;
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap};

const SEED: u64 = 0xB4A7_A9AC;

fn ground_of(planet: &Planet, face: usize, i: u32, j: u32) -> [f64; 3] {
    let direction = planet.map().texel_direction(face, i, j);
    let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

fn middle_of(map: &WorldMap, name: &str) -> Option<(usize, u32, u32)> {
    let id = planet_gen::biomes::table().find(name)?;
    let size = map.size();
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                if t.biome == id
                    && t.elevation >= SEA_LEVEL
                    && t.drainage < 100
                    && t.lake == NO_LAKE
                {
                    found.push((face, i, j));
                }
            }
        }
    }
    found.get(found.len() / 2).copied()
}

fn make(planet: &Planet, level: usize, coord: BrickCoord) {
    if level == 0 {
        std::hint::black_box(planet.brick(coord));
    } else {
        std::hint::black_box(planet.coarse_brick(level, coord));
    }
}

fn main() {
    let dir = cache::default_dir();
    let map = cache::load_or_build(
        dir.as_deref(),
        SEED,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    )
    .map;
    let planet = Planet::new(map);
    // Picture-only lever: no step strength, so the beds' shift and steepening are off.
    let no_step = planet.clone().with_strata_scale(0.0);
    let mut places: Vec<(&str, [f64; 3])> = vec![("spawn", planet.spawn())];
    for name in ["Temperate forest", "Jungle", "Meadow"] {
        if let Some((face, i, j)) = middle_of(planet.map(), name) {
            places.push((name, ground_of(&planet, face, i, j)));
        }
    }
    println!(
        "one thread, us a brick; columns: bricks total, terrain, select (grow + reach), raster, other, crystals"
    );
    for (name, at) in places {
        let r = (at[0] * at[0] + at[1] * at[1] + at[2] * at[2]).sqrt();
        let up = at.map(|c| c / r);
        println!("\n{name}");
        for level in 0..=8usize {
            let width = 8.0 * f64::from(1u32 << level);
            // Bricks at several heights above the ground, in Voxels: near the ground, the trunk,
            // the crown and the far top (42 m is 840 Voxels).
            let heights = [0.0, 20.0, 60.0, 120.0, 200.0, 320.0, 450.0, 600.0, 750.0];
            let mut set = BTreeSet::new();
            for h in heights {
                let point: [f64; 3] = std::array::from_fn(|a| at[a] + up[a] * h);
                let c = point.map(|v| (v / width).floor() as i32);
                for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            set.insert([c[0] + dx, c[1] + dy, c[2] + dz]);
                        }
                    }
                }
            }
            let coords: Vec<BrickCoord> = set.into_iter().map(BrickCoord).collect();
            // Warm the site cache on the whole block, then measure a second pass.
            for &c in &coords {
                make(&planet, level, c);
            }
            let _ = trial::take_times();
            let mut sum = [0u64; trial::TT_SLOTS];
            let mut with_plants = 0usize;
            let started = Instant::now();
            for &c in &coords {
                make(&planet, level, c);
                let t = trial::take_times();
                for (s, v) in sum.iter_mut().zip(t) {
                    *s += v;
                }
                if t[trial::TT_SELECT] + t[trial::TT_RASTER] > 0 {
                    with_plants += 1;
                }
            }
            let wall = started.elapsed().as_secs_f64() * 1e6;
            let n = coords.len() as f64;
            let ms = |v: u64| v as f64 / 1e6;
            let sel = ms(sum[trial::TT_SELECT] + sum[trial::TT_FILTER] + sum[trial::TT_MAY]);
            let oth = ms(sum[trial::TT_CURTAINS]
                + sum[trial::TT_MANGROVES]
                + sum[trial::TT_BLADES]
                + sum[trial::TT_SEAGRASS]
                + sum[trial::TT_KELP]);
            println!(
                "level {level}: {:>4} bricks ({:>4} with plants) wall {:>7.1} ms | per brick us: ter {:>6.1} cubes {:>6.1} ras {:>6.1} oth {:>5.1} (cur {:>4.1} mang {:>3.1} blad {:>5.1} sea {:>4.1} kelp {:>2.1}) cry {:>4.1} sel {:>6.1} = {:>6.1}",
                coords.len(),
                with_plants,
                wall / 1e3,
                ms(sum[trial::TT_TERRAIN]) * 1e3 / n,
                ms(sum[trial::TT_SELECT]) * 1e3 / n,
                ms(sum[trial::TT_RASTER]) * 1e3 / n,
                oth * 1e3 / n,
                ms(sum[trial::TT_CURTAINS]) * 1e3 / n,
                ms(sum[trial::TT_MANGROVES]) * 1e3 / n,
                ms(sum[trial::TT_BLADES]) * 1e3 / n,
                ms(sum[trial::TT_SEAGRASS]) * 1e3 / n,
                ms(sum[trial::TT_KELP]) * 1e3 / n,
                ms(sum[trial::TT_CRYSTALS]) * 1e3 / n,
                sel * 1e3 / n,
                wall / n,
            );
            let ter = ms(sum[trial::TT_TERRAIN]) * 1e3 / n;
            // The same bricks without the beds' step (picture-only lever).
            let _ = trial::take_times();
            let mut no_step_ns = 0u64;
            for &c in &coords {
                make(&no_step, level, c);
                no_step_ns += trial::take_times()[trial::TT_TERRAIN];
            }
            let no_step_us = no_step_ns as f64 / 1e3 / n;
            println!(
                "          terrain us/brick: near {:>5.1} open {:>5.1} forms {:>4.1} carvers {:>4.1} fill {:>6.1} (of fill: voxels {:>6.1} expose {:>5.1} carve {:>4.1}) of {:.0}; strata step ~{:.1} (no-step terrain {:.0})",
                ms(sum[trial::TT_NEAR]) * 1e3 / n,
                ms(sum[trial::TT_OPEN]) * 1e3 / n,
                ms(sum[trial::TT_FORMS]) * 1e3 / n,
                ms(sum[trial::TT_CARVERS]) * 1e3 / n,
                ms(sum[trial::TT_FILL]) * 1e3 / n,
                ms(sum[trial::TT_FILL] - sum[trial::TT_EXPOSE] - sum[trial::TT_CARVE]) * 1e3 / n,
                ms(sum[trial::TT_EXPOSE]) * 1e3 / n,
                ms(sum[trial::TT_CARVE]) * 1e3 / n,
                ter,
                (ter - no_step_us).max(0.0),
                no_step_us,
            );
        }
    }
}
