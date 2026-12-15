//! What each standing kind (#302) costs the generator, per brick, on one thread, and what building
//! the allowances costs at start-up.
//!
//! `cargo run --release -p planet-gen --example standing_cost -- [--reach VOXELS] [--sites N]
//! [--stride K] [--runs N] [--size TEXELS]`
//!
//! For each kind (spires, sea stacks, arches with their windows, leaning cliffs) it takes the first
//! `--sites` texels in the map's order (every 8th texel of each face) where the kind is allowed and a
//! shape of it is within the ring's box, makes the ring of bricks of `--reach` Voxels round the ground
//! there (`Planet::crust_coords`, every `--stride`th), and times `Planet::brick` over it for a Planet
//! with only that kind and for one with none, back to back, so the difference is the kind's.
//! The start-up figure is `Planet::from_shared_map` (the game's Planet: `Formations::new` once, with the
//! caves' tubes and every standing kind: the scans of the map that make `Allowed`) against
//! `Planet::without_standing_kinds` (the tubes only), on all the threads (`machine::threads`;
//! `BHAYANAK_PROFILE=low-end` pins four): the difference is the standing kinds' scans.

use std::sync::Arc;
use std::time::Instant;

use planet_gen::formation::{self, Kind};
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_RADIUS, cache};

/// A kind's label, the kinds a Planet has for it and the Biome row's name.
type Set = (&'static str, Vec<Arc<dyn Kind>>, &'static str);

fn arg(name: &str, default: u32) -> u32 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == name)
        .and_then(|k| args.get(k + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.total_cmp(b));
    v[v.len() / 2]
}

fn main() {
    let (reach, sites, stride, runs, size) = (
        arg("--reach", 600) as i32,
        arg("--sites", 3) as usize,
        arg("--stride", 8) as usize,
        arg("--runs", 3) as usize,
        arg("--size", 2048),
    );
    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        3_030_886_828,
        size,
        WORLD_RADIUS,
        machine::threads(),
    );
    let map = Arc::new(loaded.map);
    println!("threads {}, map {} texels a face", machine::threads(), size);
    // The start-up cost of the allowances, all the kinds.
    for _ in 0..3 {
        let started = Instant::now();
        let _ = Planet::without_standing_kinds(map.clone());
        let tubes = started.elapsed();
        let started = Instant::now();
        let _ = Planet::from_shared_map(map.clone());
        let all = started.elapsed();
        println!(
            "Formations::new: tubes only {tubes:.2?}, with all the standing kinds {all:.2?} (the kinds' scans {:.2?})",
            all.saturating_sub(tubes)
        );
    }
    let bare = Planet::without_standing_kinds(map.clone());
    let sets: [Set; 4] = [
        (
            "spires",
            vec![Arc::new(formation::spire::Spires::land())],
            "spires",
        ),
        (
            "sea stacks",
            vec![Arc::new(formation::spire::Spires::sea_stacks())],
            "sea stacks",
        ),
        (
            "arches",
            vec![
                Arc::new(formation::arch::Arches::new()),
                Arc::new(formation::arch::Windows::new()),
            ],
            "arches",
        ),
        (
            "leaning cliffs",
            vec![Arc::new(formation::cliff::LeaningCliffs::new())],
            "leaning cliffs",
        ),
    ];
    println!("kind            bricks   base us   with us   extra us   per cent");
    for (label, kinds, name) in sets {
        // The tubes and this kind only: `Planet::with_formations` on the bare Planet (one scan).
        let planet = Planet::without_standing_kinds(map.clone()).with_formations(kinds);
        let mut found = Vec::new();
        'scan: for face in 0..6 {
            for j in (0..size).step_by(8) {
                for i in (0..size).step_by(8) {
                    let direction = map.texel_direction(face, i, j);
                    let ground = formation::Ground::new(&map, name, direction);
                    let allowed = planet
                        .formations()
                        .allowed(name)
                        .is_some_and(|a| a.near(&map, &[direction], 0.0));
                    if !allowed || ground.density.is_none() && label != "sea stacks" {
                        continue;
                    }
                    // A shape of the kind within the ring's box.
                    let up =
                        direction.map(|d| d / direction.iter().map(|c| c * c).sum::<f64>().sqrt());
                    let at = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
                    let r = f64::from(reach);
                    let (low, high) = (at.map(|c| c - r), at.map(|c| c + r));
                    if !planet
                        .formations()
                        .adds_near(&map, low, high, 1.0)
                        .is_empty()
                    {
                        found.push(at);
                        if found.len() == sites {
                            break 'scan;
                        }
                    }
                }
            }
        }
        if found.is_empty() {
            println!("{label:<15}  no allowed texel with a shape on this map");
            continue;
        }
        let (mut base, mut with, mut count) = (Vec::new(), Vec::new(), 0usize);
        for at in &found {
            let coords: Vec<_> = planet
                .crust_coords(*at, reach)
                .into_iter()
                .step_by(stride)
                .collect();
            count += coords.len();
            for (planet, out) in [(&bare, &mut base), (&planet, &mut with)] {
                let times: Vec<f64> = (0..runs)
                    .map(|_| {
                        let started = Instant::now();
                        for &c in &coords {
                            std::hint::black_box(planet.brick(c));
                        }
                        started.elapsed().as_secs_f64() * 1e6 / coords.len() as f64
                    })
                    .collect();
                out.push(median(times));
            }
        }
        let (b, w) = (median(base), median(with));
        println!(
            "{label:<15} {count:>7}  {b:>8.2}  {w:>8.2}  {:>9.2}  {:>8.1}%   ({} sites)",
            w - b,
            100.0 * (w - b) / b,
            found.len()
        );
    }
}
