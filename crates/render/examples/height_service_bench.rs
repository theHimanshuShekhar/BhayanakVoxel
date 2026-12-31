//! The tile height service (#562) measured: how long from the ask to the tiles, what the GPU
//! spends a frame, and what that costs the frames.
//!
//! `cargo run --release -p render --example height_service_bench -- [--heights auto|cpu|gpu]
//! [--seconds 6] [--test-world]`
//!
//! The service makes tiles of the home Planet's World map (built once, then read from the cache;
//! `--test-world` takes the small one). The frames drawn beside it are the renderer's, at 1440p
//! from 720p, of the test Planet's Spawn. It also checks every tile against the CPU's bytes.

use std::sync::Arc;
use std::time::Instant;

use planet_gen::heights::{HeightMaker, TILE, TileKey, gpu::holds};
use planet_gen::planet::Planet;
use planet_gen::world_map::{
    TEST_MAP_SIZE, TEST_RADIUS, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap, cache,
};
use render::heights::{HeightService, Polled, Side, memory_budget};

const SEED: u64 = 0xB4A7_A9AC;
const COUNTS: [usize; 4] = [1, 64, 256, 591];
/// Tiles asked for again and again in the frames with much waiting.
const MUCH: usize = 8192;
const ROUNDS: usize = 5;

fn ms(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1e3
}

/// The level 0 tile that the unit direction `d` is in.
fn key_at(map: &WorldMap, d: [f64; 3]) -> TileKey {
    let size: [f64; 3] = d.map(f64::abs);
    let major = if size[0] >= size[1] && size[0] >= size[2] {
        0
    } else if size[1] >= size[2] {
        1
    } else {
        2
    };
    let at = [1, 2].map(|a| {
        let angle = (d[(major + a) % 3] / size[major]).atan();
        (angle * f64::from(map.radius()) / TILE as f64).floor() as i32
    });
    TileKey {
        face: (2 * major + usize::from(d[major] < 0.0)) as u8,
        level: 0,
        at,
    }
}

/// `count` tiles around the Spawn, the highest ground, a coast and a Glacier, nearest first.
fn keys(map: &WorldMap, count: usize) -> Vec<TileKey> {
    let spawn = map.spawn().direction;
    let (mut high, mut coast) = ((i16::MIN, spawn), None);
    for face in 0..6 {
        for j in (0..map.size()).step_by(4) {
            for i in (0..map.size() - 1).step_by(4) {
                let elevation = map.texel(face, i, j).elevation;
                if elevation > high.0 {
                    high = (elevation, map.texel_direction(face, i, j));
                }
                if coast.is_none() && elevation > 0 && map.texel(face, i + 1, j).elevation < 0 {
                    coast = Some(map.texel_direction(face, i, j));
                }
            }
        }
    }
    let mut places = vec![spawn, high.1];
    places.extend(coast);
    places.extend(
        map.glaciers()
            .texels()
            .next()
            .map(|(face, i, j, _)| map.texel_direction(face, i, j)),
    );
    let mut offsets: Vec<(i32, i32)> = (-48..=48)
        .flat_map(|j| (-48..=48).map(move |i| (i, j)))
        .collect();
    offsets.sort_by_key(|&(i, j)| (i.abs().max(j.abs()), j, i));
    let mut keys = Vec::with_capacity(count);
    for (i, j) in offsets {
        for &d in &places {
            let mut key = key_at(map, d);
            key.at = [key.at[0] + i, key.at[1] + j];
            if keys.len() < count && holds(map.radius(), key) && !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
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
    let down = 25.0_f64.to_radians().tan();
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
/// screen is up) and is asked for `keys` again each time it has made them all.
fn frames(
    gpu: &mut render::Offscreen,
    camera: &render::Camera,
    service: &HeightService,
    keys: &[TileKey],
    load: Option<bool>,
    seconds: f64,
) {
    for _ in 0..60 {
        gpu.draw_upscaled(camera);
    }
    let (mut times, mut shares) = (Vec::new(), Vec::new());
    let mut asked = load.map(|_| service.ask(keys));
    let before = service.stats();
    let mut spent = before.gpu_ms;
    let mut last = 8.0;
    let began = Instant::now();
    while began.elapsed().as_secs_f64() < seconds {
        let frame = Instant::now();
        if let (Some(loading), Some(asked)) = (load, asked.as_mut()) {
            service.frame(last, loading);
            while matches!(asked.poll(), Polled::Done(..)) {}
            if asked.left() == 0 {
                *asked = service.ask(keys);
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
    let after = service.stats();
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
        let tiles = (after.gpu_tiles + after.cpu_tiles) - (before.gpu_tiles + before.cpu_tiles);
        println!(
            " {mean:.2} / {p99:.2} / {worst:.2} | {:.0} |",
            tiles as f64 / seconds
        );
    } else {
        println!(" - | - |");
    }
}

fn main() {
    let (mut side, mut seconds, mut small) = (Side::Auto, 6.0, false);
    let mut arguments = std::env::args().skip(1);
    while let Some(argument) = arguments.next() {
        let mut value = || arguments.next().expect("the flag takes a value");
        match argument.as_str() {
            "--heights" => side = value().parse().expect("auto, cpu or gpu"),
            "--seconds" => seconds = value().parse().expect("a number of seconds"),
            "--test-world" => small = true,
            other => panic!("unknown argument {other}"),
        }
    }
    // Before the profile: the memory budget is the card's.
    render::read_card();
    let profile = machine::profile();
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
    let map = Arc::new(map);
    println!(
        "World map: {} texels a face, ready in {:.1} s",
        map.size(),
        ms(began) / 1e3
    );
    let much = keys(&map, MUCH);
    let keys = &much[..COUNTS[COUNTS.len() - 1]];

    let began = Instant::now();
    let (mut gpu, camera) = view();
    println!("Frames' scene: ready in {:.1} s", ms(began) / 1e3);
    let (device, queue) = gpu.device_and_queue();
    let adapter = device.adapter_info();
    println!(
        "GPU: {} ({:?}), rays: {:?}",
        adapter.name,
        adapter.backend,
        gpu.rt().active
    );
    let began = Instant::now();
    let service = HeightService::new(device, queue, Arc::clone(&map), &profile, side);
    service.wait_until_settled();
    let stats = service.stats();
    println!(
        "Service: --heights {side:?}, ready in {:.0} ms; video memory budget {} MiB; {}",
        ms(began),
        memory_budget(&profile) >> 20,
        match (&stats.fallback, stats.limits) {
            (Some(why), _) => format!("the CPU makes the tiles: {why}"),
            (None, limits) => format!("the GPU makes the tiles: {limits:?}"),
        }
    );

    let maker = HeightMaker::new(&map);
    println!("\nAsk to usable, ms (median of {ROUNDS}; no frames drawn)\n");
    println!("| Tiles | Service | CPU, {threads} threads |");
    println!("| --- | --- | --- |");
    for count in COUNTS {
        let keys = &keys[..count.min(keys.len())];
        let (mut served, mut cpu) = (Vec::new(), Vec::new());
        for _ in 0..ROUNDS {
            let began = Instant::now();
            let got: Vec<_> = service.ask(keys).collect();
            served.push(ms(began));
            assert_eq!(got.len(), keys.len(), "the service lost tiles");
            let began = Instant::now();
            let made = maker.tiles(keys, threads);
            cpu.push(ms(began));
            for (key, tile) in got {
                let n = keys.iter().position(|&k| k == key).expect("an asked key");
                assert!(tile == made[n], "other bytes than the CPU's: {key:?}");
            }
        }
        println!(
            "| {} | {:.2} | {:.2} |",
            keys.len(),
            median(served),
            median(cpu)
        );
    }
    println!("\nEvery tile had the CPU's bytes.");

    println!("\nFrames, ms ({seconds} s each; 591 tiles asked for again and again)\n");
    println!(
        "| Frames | Count | Mean | p99 | Worst | Tile GPU ms a frame: mean / p99 / worst | Tiles/s |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    for load in [None, Some(false), Some(true)] {
        frames(&mut gpu, &camera, &service, keys, load, seconds);
    }
    for load in [Some(false), Some(true)] {
        println!("| the next with {MUCH} tiles asked for |");
        frames(&mut gpu, &camera, &service, &much, load, seconds);
    }

    let stats = service.stats();
    println!(
        "\nGPU tiles {}, CPU tiles {}, batches {}, longest batch {:.2} ms, spot checks {}, \
         fallback {:?}",
        stats.gpu_tiles,
        stats.cpu_tiles,
        stats.batches,
        stats.worst_gpu_ms,
        stats.spot_checks,
        stats.fallback
    );
}
