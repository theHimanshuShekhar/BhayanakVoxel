//! The brick fill service (#562) measured: how long from the ask to the bricks, what the GPU
//! spends a frame, what that costs the frames, and the same regions on the CPU and by today's
//! generator.
//!
//! `cargo run --release -p render --example brick_fill_bench -- [--fill auto|cpu|gpu]
//! [--seconds 6] [--sides 8,16] [--test-world]`
//!
//! The regions are the plain surface regions of level 0 nearest the home Planet's Spawn (World
//! map built once, then read from the cache; `--test-world` takes the small one). The frames
//! drawn beside the service are the renderer's, at 1440p from 720p, of the test Planet's Spawn.
//! The 64 regions of one ask are also checked against the CPU's bytes.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Instant;

use brick_store::{Brick, BrickCoord};
use planet_gen::heights::HeightMaker;
use planet_gen::planet::Planet;
use planet_gen::planet::plain::Region;
use planet_gen::world_map::{
    TEST_MAP_SIZE, TEST_RADIUS, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap, cache,
};
use render::fill::{FillService, Side, cpu_fill, memory_budget};

const SEED: u64 = 0xB4A7_A9AC;
const COUNTS: [usize; 3] = [1, 64, 512];
const ROUNDS: usize = 5;

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// The `count` plain surface regions of level 0 and `side` bricks nearest the Spawn, in growing
/// rings around it.
fn regions(planet: &Planet, side: u32, count: usize) -> Vec<Region> {
    let spawn = planet.spawn();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let flat = (up[0] * up[0] + up[1] * up[1]).sqrt();
    let east = [-up[1] / flat, up[0] / flat, 0.0];
    let north = [
        up[1] * east[2] - up[2] * east[1],
        up[2] * east[0] - up[0] * east[2],
        up[0] * east[1] - up[1] * east[0],
    ];
    let width = f64::from(side) * 8.0;
    let sea = planet.sea_radius();
    let (mut found, mut seen) = (Vec::new(), BTreeSet::new());
    for ring in 0..200_i32 {
        for j in -ring..=ring {
            for i in -ring..=ring {
                if i.abs().max(j.abs()) != ring || found.len() == count {
                    continue;
                }
                let through: [f64; 3] = std::array::from_fn(|a| {
                    up[a] + (east[a] * f64::from(i) + north[a] * f64::from(j)) * width / sea
                });
                let long = through.iter().map(|c| c * c).sum::<f64>().sqrt();
                let on_sea = through.map(|c| c * sea / long);
                let height = planet.ground_height(on_sea);
                let first: [i32; 3] = std::array::from_fn(|a| {
                    (on_sea[a] * (sea + height) / sea / width).floor() as i32 * side as i32
                });
                if !seen.insert(first) {
                    continue;
                }
                let region = Region {
                    level: 0,
                    first,
                    bricks: side,
                };
                if planet.plain(region).is_ok() {
                    found.push(region);
                }
            }
        }
    }
    assert_eq!(found.len(), count, "too few plain regions near the Spawn");
    found
}

/// Today's generator on `threads` threads: the air and solid checks, then the bricks neither
/// proves. It adds what stands on the ground too, which the fill leaves to a later step.
fn today(planet: &Planet, regions: &[Region], threads: usize) -> usize {
    let coords: Vec<BrickCoord> = regions.iter().flat_map(|r| r.coords()).collect();
    machine::par_map(&coords, 8, threads, |&c| {
        !(planet.air_below(0, c) || planet.solid_below(0, c)) && planet.brick(c) != Brick::AIR
    })
    .into_iter()
    .filter(|&kept| kept)
    .count()
}

/// The renderer drawing the test Planet from its Spawn, as `client bench` builds it.
fn view() -> (render::Offscreen, render::Camera) {
    const RING: i32 = 160;
    const D0: f64 = 64.0;
    const GUARD_FROM: usize = render::lod::GUARD_FIRST - 3;
    let map = WorldMap::with_radius(SEED, TEST_MAP_SIZE, TEST_RADIUS);
    let planet =
        Planet::without_standing_kinds(map).with_water_reach(render::WaterTier::FLOOR.depth());
    let ground = planet.spawn();
    let mut store = planet.crust_around(ground, RING, render::lod::LEVELS - 1);
    for (level, coord, brick, solid) in planet.guard(GUARD_FROM..=store.level_count() - 1) {
        store.hold(level, coord, brick, solid);
    }
    store.stream_from(GUARD_FROM);

    // 4 m over the ground, looking along the Spawn's facing, 25 degrees down.
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = ground.map(|c| c / length);
    let facing = planet.spawn_facing();
    let position: [f64; 3] = std::array::from_fn(|a| ground[a] + up[a] * 40.0);
    // The tangent of 25 degrees.
    let down = 0.466_307_658;
    let ahead: [f64; 3] = std::array::from_fn(|a| position[a] + facing[a] - up[a] * down);
    let mut camera = render::Camera::looking_at(position, ahead);
    camera.carry_up(position);

    let mut scene = render::Scene::rings(
        &store,
        camera.position,
        render::lod::Bands::with_d0(D0),
        render::scene::Bound {
            centre: [0; 3],
            radius: planet.max_radius(),
        },
    )
    .expect("the rings of the Spawn fit");
    scene
        .set_horizon(&store, Some(render::lod::Horizon::new(planet.sea_radius())))
        .expect("the horizon's rings fit");
    scene.set_margins(&store, render::lod::Margins::standard());
    let mut gpu = render::Offscreen::with_backend(
        render::Resolution {
            internal: (1280, 720),
            output: (2560, 1440),
        },
        &scene,
        render::RtBackend::Hardware,
    )
    .expect("a renderer");
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    gpu.pin_gi_rays_to_machine();
    gpu.set_planet_radius(planet.sea_radius());
    (gpu, camera)
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

/// The mean, the 99th percentile and the worst of `values`.
fn spread(values: &[f64]) -> (f64, f64, f64) {
    if values.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = ((sorted.len() as f64 * 0.99).ceil() as usize).clamp(1, sorted.len());
    let mean = sorted.iter().sum::<f64>() / sorted.len() as f64;
    (mean, sorted[at - 1], sorted[sorted.len() - 1])
}

/// Draws for `seconds`. With `load`, the service is told of each frame (`load`: whether a loading
/// screen is up) and is asked for `regions` again each time it has made them all.
fn frames(
    gpu: &mut render::Offscreen,
    camera: &render::Camera,
    service: &FillService,
    regions: &[Region],
    load: Option<bool>,
    seconds: f64,
) {
    for _ in 0..60 {
        gpu.draw_upscaled(camera);
    }
    let (mut times, mut shares) = (Vec::new(), Vec::new());
    let mut asked = load.map(|_| service.ask(regions));
    let mut spent = service.stats().gpu_ms;
    let mut made = 0;
    let mut last = 8.0;
    let began = Instant::now();
    while began.elapsed().as_secs_f64() < seconds {
        let frame = Instant::now();
        if let (Some(loading), Some(asked)) = (load, asked.as_mut()) {
            service.frame(last, loading);
            while matches!(asked.poll(), render::fill::Next::Ready(_)) {
                made += 1;
            }
            if asked.left() == 0 {
                *asked = service.ask(regions);
            }
        }
        gpu.draw_upscaled(camera);
        last = ms(frame);
        times.push(last);
        if load.is_some() {
            let now = service.stats().gpu_ms;
            shares.push(now - spent);
            spent = now;
        }
    }
    let seconds = began.elapsed().as_secs_f64();
    // What is left is made before the next row.
    asked.into_iter().flatten().for_each(drop);
    let (mean, p99, worst) = spread(&times);
    let name = match load {
        None => "service off",
        Some(false) => "full load, in play",
        Some(true) => "full load, loading screen",
    };
    print!(
        "| {name} | {} | {mean:.2} | {p99:.2} | {worst:.2} |",
        times.len()
    );
    if load.is_some() {
        let (mean, p99, worst) = spread(&shares);
        let a_second = made as f64 / seconds;
        let bricks = f64::from(regions[0].bricks).powi(3);
        println!(
            " {mean:.2} / {p99:.2} / {worst:.2} | {a_second:.0} | {:.0} |",
            a_second * bricks
        );
    } else {
        println!(" - | - | - |");
    }
}

fn main() {
    let (mut side, mut seconds, mut small) = (Side::Auto, 6.0, false);
    let mut sides = vec![8, 16];
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().expect("the flag takes a value");
        match argument.as_str() {
            "--fill" => side = value().parse().expect("auto, cpu or gpu"),
            "--seconds" => seconds = value().parse().expect("a number of seconds"),
            "--sides" => {
                sides = value()
                    .split(',')
                    .map(|s| s.parse().expect("bricks a side"))
                    .collect();
            }
            "--test-world" => small = true,
            other => panic!("unknown argument {other}"),
        }
    }
    // As the game does at its start, so that the profile knows the video memory.
    render::read_card();
    let threads = machine::threads();

    let began = Instant::now();
    let map = if small {
        WorldMap::with_radius(SEED, TEST_MAP_SIZE, TEST_RADIUS)
    } else {
        cache::load_or_build(
            cache::default_dir().as_deref(),
            SEED,
            WORLD_MAP_SIZE,
            WORLD_RADIUS,
            threads,
        )
        .map
    };
    let planet = Arc::new(Planet::new(map));
    println!("Planet: ready in {:.1} s", ms(began) / 1e3);

    let began = Instant::now();
    let (mut gpu, camera) = view();
    println!("Frames' scene: ready in {:.1} s", ms(began) / 1e3);
    // Read here: the video memory is known once the renderer has picked the card.
    let profile = machine::profile();
    let (device, queue) = gpu.device_and_queue();
    let adapter = device.adapter_info();
    println!(
        "GPU: {} ({:?}), rays: {:?}",
        adapter.name,
        adapter.backend,
        gpu.rt().active
    );
    let began = Instant::now();
    let service = FillService::new(device, queue, Arc::clone(&planet), &profile, side);
    service.wait_until_settled();
    let stats = service.stats();
    println!(
        "Service: --fill {side:?}, ready in {:.0} ms; video memory budget {} MiB; {}",
        ms(began),
        memory_budget(&profile) >> 20,
        match (&stats.fallback, stats.limits) {
            (Some(why), _) => format!("the CPU fills: {why}"),
            (None, limits) => format!("the GPU fills: {limits:?}"),
        }
    );
    let maker = HeightMaker::new(planet.map());

    for &bricks in &sides {
        let began = Instant::now();
        let all = regions(&planet, bricks, COUNTS[COUNTS.len() - 1]);
        println!(
            "\n## Regions of {bricks}x{bricks}x{bricks} bricks ({} plain ones found in {:.1} s)",
            all.len(),
            ms(began) / 1e3
        );
        println!("\nAsk to usable, ms (no frames drawn; the first ask of each row is cold)\n");
        println!(
            "| Regions | Service, first | Service, median of {ROUNDS} | Bricks/s | CPU fill, \
             {threads} threads | Today, {threads} threads |"
        );
        println!("| --- | --- | --- | --- | --- | --- |");
        for count in COUNTS {
            let asked = &all[..count];
            let mut served = Vec::new();
            for _ in 0..ROUNDS {
                let began = Instant::now();
                let got = service.ask(asked).map(drop).count();
                served.push(ms(began));
                assert_eq!(got, asked.len(), "the service lost regions");
            }
            let began = Instant::now();
            for &region in asked {
                let fill = cpu_fill(&planet, &maker, region, threads);
                std::hint::black_box(fill);
            }
            let cpu = ms(began);
            let began = Instant::now();
            std::hint::black_box(today(&planet, asked, threads));
            let today = ms(began);
            let median = median(served.clone());
            println!(
                "| {count} | {:.2} | {median:.2} | {:.0} | {cpu:.1} | {today:.1} |",
                served[0],
                (count * (bricks as usize).pow(3)) as f64 / median * 1e3
            );
        }

        let mut air = 0;
        let mut solid = 0;
        let mut mixed = 0;
        for fill in service.ask(&all[..64]) {
            assert!(
                fill == cpu_fill(&planet, &maker, fill.region, threads),
                "other bytes than the CPU's: {:?}",
                fill.region
            );
            mixed += fill.mixed();
            for b in 0..fill.len() {
                match fill.class(b) {
                    render::fill::Class::Air => air += 1,
                    render::fill::Class::Solid(_) => solid += 1,
                    render::fill::Class::Mixed(_) => {}
                }
            }
        }
        println!(
            "\n64 regions have the CPU's bytes: {air} air, {solid} solid, {mixed} mixed bricks."
        );

        println!("\nFrames, ms ({seconds} s each; 512 regions asked for again and again)\n");
        println!(
            "| Frames | Count | Mean | p99 | Worst | Fill GPU ms a frame: mean / p99 / worst | \
             Regions/s | Bricks/s |"
        );
        println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
        for load in [None, Some(false), Some(true)] {
            frames(&mut gpu, &camera, &service, &all, load, seconds);
        }
        let stats = service.stats();
        println!(
            "\nSo far: GPU regions {}, CPU regions {}, batches {}, most in flight {}, longest \
             batch {:.2} ms, spot checks {}, GPU memory {} MiB, fallback {:?}",
            stats.gpu_regions,
            stats.cpu_regions,
            stats.batches,
            stats.most_in_flight,
            stats.worst_gpu_ms,
            stats.spot_checks,
            stats.gpu_bytes >> 20,
            stats.fallback
        );
    }
}
