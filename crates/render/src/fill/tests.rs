use std::sync::OnceLock;
use std::time::{Duration, Instant};

use machine::{FILL_MEMORY_CEILING as MEMORY_CEILING, FILL_MEMORY_FLOOR as MEMORY_FLOOR};
use planet_gen::biomes;
use planet_gen::fill::{Filled, ICE, REEF, WATER};
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};

use super::*;

fn gpu() -> (wgpu::Device, wgpu::Queue) {
    let (_, device, queue) =
        crate::request_gpu(crate::shared_instance(), None, true).expect("a GPU");
    (device, queue)
}

fn planet(seed: u64) -> Arc<Planet> {
    static PLANETS: [OnceLock<Arc<Planet>>; 2] = [OnceLock::new(), OnceLock::new()];
    PLANETS[seed as usize - 1]
        .get_or_init(|| {
            let map = WorldMap::with_radius(seed, TEST_MAP_SIZE, TEST_RADIUS);
            Arc::new(Planet::new(map))
        })
        .clone()
}

fn service(planet: &Arc<Planet>, memory: Memory) -> (FillService, wgpu::Device) {
    let (device, queue) = gpu();
    let service = FillService::start(&device, &queue, planet.clone(), 4096, Ok(memory));
    service.wait_until_settled();
    (service, device)
}

const MEMORY: Memory = Memory {
    budget: 256 << 20,
    broken: false,
    slow: false,
};

/// The region of `side` bricks that holds the ground `(u, v)` of the way across `face`.
fn ground_region(planet: &Planet, level: u8, face: usize, u: f64, v: f64, side: u32) -> Region {
    let (u, v) = (2.0 * u - 1.0, 2.0 * v - 1.0);
    let cube = match face {
        0 => [1.0, u, v],
        1 => [-1.0, u, v],
        2 => [u, 1.0, v],
        3 => [u, -1.0, v],
        4 => [u, v, 1.0],
        _ => [u, v, -1.0],
    };
    let long = cube.iter().map(|c| c * c).sum::<f64>().sqrt();
    let radius = planet.sea_radius();
    let width = 8.0 * f64::from(1u32 << level);
    // Up or down the radius until the region has both air and ground.
    let at = |height: f64| Region {
        level,
        first: std::array::from_fn(|a| {
            let p = cube[a] / long * (radius + height);
            (p / width).floor() as i32 - side as i32 / 2
        }),
        bricks: side,
    };
    let maker = HeightMaker::new(planet.map());
    let top = Place::new(radius, level, BrickCoord(at(0.0).first));
    let tile = top.tiles()[0];
    let heights = maker.tiles(&[tile], 1);
    at(f64::from(heights[0].ground[0]) / 256.0)
}

/// Regions on every face, levels 0 to 8, inland and across the faces' edges.
fn varied(planet: &Planet) -> Vec<Region> {
    let mut regions = Vec::new();
    for level in 0..=8u8 {
        for (face, u, v) in [
            (usize::from(level) % 6, 0.37, 0.61),
            ((usize::from(level) + 3) % 6, 0.72, 0.18),
            // Across an edge, and at a corner.
            (usize::from(level) % 6, 1.0, 0.43),
            ((usize::from(level) + 1) % 6, 1.0, 1.0),
        ] {
            regions.push(ground_region(planet, level, face, u, v, 4));
        }
    }
    regions
}

fn all_of(service: &FillService, regions: &[Region]) -> Vec<RegionFill> {
    let mut got: Vec<RegionFill> = service.ask(regions).expect("regions").collect();
    assert_eq!(got.len(), regions.len(), "every region comes");
    got.sort_by_key(|f| regions.iter().position(|&r| r == f.region));
    got
}

fn assert_cpu_bytes(planet: &Planet, fills: &[RegionFill]) {
    for fill in fills {
        let want = cpu_fill(planet, fill.region, machine::bulk_threads());
        for brick in 0..fill.len() {
            assert_eq!(
                fill.filled(brick),
                want.filled(brick),
                "brick {brick} of {:?}",
                fill.region
            );
        }
        assert_eq!(*fill, want);
    }
}

#[test]
fn the_gpu_makes_the_bytes_of_the_cpu() {
    for seed in [1, 2] {
        let planet = planet(seed);
        let (service, _device) = service(&planet, MEMORY);
        assert_eq!(service.stats().fallback, None);
        let regions = varied(&planet);
        let fills = all_of(&service, &regions);
        let stats = service.stats();
        assert_eq!(stats.gpu_regions as usize, regions.len(), "{stats:?}");
        assert!(stats.spot_checks > 0, "{stats:?}");
        assert_cpu_bytes(&planet, &fills);
        // The regions would be worth little if they were all air or all rock.
        let mixed: usize = fills.iter().map(RegionFill::mixed).sum();
        let classes = |want: fn(Class<'_>) -> bool| {
            fills
                .iter()
                .flat_map(|f| (0..f.len()).map(move |b| f.class(b)))
                .filter(|&c| want(c))
                .count()
        };
        assert!(mixed > 100, "{mixed} mixed bricks");
        assert!(classes(|c| c == Class::Air) > 100);
        assert!(classes(|c| matches!(c, Class::Solid(_))) > 100);
    }
}

/// Directions spread evenly over the sphere (a spiral by the golden angle), then directions
/// along the cube's edge between the faces of +x and +y.
fn directions() -> impl Iterator<Item = [f64; 3]> {
    const N: u32 = 20_000;
    let spread = (0..N).map(|n| {
        let z = 1.0 - (2.0 * f64::from(n) + 1.0) / f64::from(N);
        let round = f64::from(n) * 2.399_963_229_728_653;
        let flat = (1.0 - z * z).sqrt();
        [flat * round.cos(), flat * round.sin(), z]
    });
    let edge = (0..2000).map(|n| {
        let z = f64::from(n) / 1000.0 - 1.0;
        let long = (2.0 + z * z).sqrt();
        [1.0 / long, 1.0 / long, z / long]
    });
    spread.chain(edge)
}

/// The first direction whose ground `wanted` takes: its height in Voxels over the sea, the Biome
/// there, and whether it is on the cube's edge.
fn sea_place(
    planet: &Planet,
    wanted: impl Fn(f64, &biomes::Biome, bool) -> bool,
) -> ([f64; 3], f64) {
    directions()
        .find_map(|up| {
            let at = up.map(|c| c * planet.sea_radius());
            let height = planet.ground_height(at);
            let biome = biomes::table().get(planet.biome_at(at, 1.0));
            wanted(height, biome, up[0] == up[1]).then_some((up, height))
        })
        .expect("such a sea")
}

#[test]
fn the_gpu_makes_the_sea_of_the_cpu() {
    let planet = planet(1);
    let (service, _device) = service(&planet, MEMORY);
    assert_eq!(service.stats().fallback, None);
    let places = [
        (
            "shallow",
            sea_place(&planet, |h, _, _| (-100.0..-20.0).contains(&h)),
        ),
        ("deep", sea_place(&planet, |h, _, _| h < -1200.0)),
        ("shore", sea_place(&planet, |h, _, _| h.abs() < 4.0)),
        ("ice", sea_place(&planet, |h, b, _| b.sea_ice && h < -40.0)),
        (
            "reef",
            sea_place(&planet, |h, b, _| {
                h < -10.0 && h > -f64::from(b.reef_depth) + 10.0
            }),
        ),
        ("edge", sea_place(&planet, |h, _, edge| edge && h < -10.0)),
    ];
    let mut regions = Vec::new();
    for level in 0..=8_u8 {
        let width = 8.0 * f64::from(1_u32 << level);
        for &(_, (up, height)) in &places {
            // At the floor, and at the sea's surface.
            for at in [height, 0.0] {
                let radius = planet.sea_radius() + at;
                let region = Region {
                    level,
                    first: up.map(|c| (c * radius / width).floor() as i32 - 2),
                    bricks: 4,
                };
                if !regions.contains(&region) {
                    regions.push(region);
                }
            }
        }
    }
    let fills = all_of(&service, &regions);
    assert_cpu_bytes(&planet, &fills);
    for fill in &fills {
        for threads in [1, 4] {
            assert!(*fill == cpu_fill(&planet, fill.region, threads));
        }
    }
    // Every kind of sea must be met at every level, or the test did not try it.
    for level in 0..=8_u8 {
        for want in [WATER, ICE, REEF] {
            let found = fills.iter().filter(|f| f.region.level == level).any(|f| {
                (0..f.len()).any(|b| match f.filled(b) {
                    Filled::Air => false,
                    Filled::Solid(m) => m == want,
                    Filled::Mixed(voxels) => voxels.contains(&want),
                })
            });
            assert!(found, "no Material {want} at level {level}");
        }
    }
}

#[test]
fn a_wrong_table_on_the_gpu_is_caught_and_the_cpu_serves() {
    let planet = planet(1);
    let broken = Memory {
        broken: true,
        ..MEMORY
    };
    let (service, _device) = service(&planet, broken);
    let why = service.stats().fallback.expect("a fallback");
    assert!(why.starts_with("self-check"), "{why}");
    let regions = [ground_region(&planet, 0, 2, 0.4, 0.4, 2)];
    let fills = all_of(&service, &regions);
    assert_eq!(service.stats().cpu_regions, 1);
    assert_cpu_bytes(&planet, &fills);
}

#[test]
fn a_lost_device_loses_no_region() {
    let planet = planet(1);
    let (service, device) = service(&planet, MEMORY);
    assert_eq!(service.stats().fallback, None);
    let regions: Vec<Region> = (0..12)
        .map(|n| ground_region(&planet, 0, n % 6, 0.3 + 0.02 * n as f64, 0.5, 2))
        .collect();
    device.destroy();
    let fills = all_of(&service, &regions);
    assert!(service.stats().fallback.is_some(), "{:?}", service.stats());
    assert_cpu_bytes(&planet, &fills);
}

#[test]
fn an_ask_says_not_yet_then_each_region_then_done() {
    let planet = planet(1);
    let (device, queue) = gpu();
    let profile = machine::profile();
    let service = FillService::new(&device, &queue, planet.clone(), &profile, Side::Cpu);
    let region = ground_region(&planet, 0, 1, 0.5, 0.5, 2);
    let mut asked = service.ask(&[region]).expect("regions");
    let until = Instant::now() + Duration::from_secs(60);
    let fill = loop {
        match asked.poll() {
            Next::Ready(fill) => break fill,
            Next::NotYet => {
                assert!(Instant::now() < until, "no region");
                std::thread::sleep(Duration::from_millis(1));
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(fill.region, region);
    assert!(matches!(asked.poll(), Next::Done));
    // The worker is held while the ask and the stop queue up, so that it takes both before it
    // makes any of the ask, however fast it is.
    let (hold, released) = std::sync::mpsc::channel();
    service
        .messages
        .send(Message::Hold(released))
        .expect("the worker");
    let mut gone = service.ask(&[region; 64]).expect("regions");
    service.messages.send(Message::Stop).expect("the worker");
    drop(hold);
    drop(service);
    let mut got = 0;
    loop {
        match gone.poll() {
            Next::Ready(_) => got += 1,
            Next::Gone => break,
            other => panic!("{other:?} after {got}"),
        }
    }
    assert_eq!(got, 0);
}

#[test]
fn a_frame_gets_at_most_its_share_and_work_goes_on_without_frames() {
    let planet = planet(1);
    let (service, _device) = service(&planet, MEMORY);
    let regions: Vec<Region> = (0..24)
        .map(|n| ground_region(&planet, 0, n % 6, 0.2 + 0.02 * n as f64, 0.3, 8))
        .collect();
    let mut asked = service.ask(&regions).expect("regions");
    let mut got = 0;
    let until = Instant::now() + Duration::from_secs(60);
    while asked.left() > 0 {
        service.frame(16.0, false);
        std::thread::sleep(Duration::from_millis(5));
        while let Next::Ready(_) = asked.poll() {
            got += 1;
        }
        assert!(Instant::now() < until, "{:?}", service.stats());
    }
    assert_eq!(got, regions.len());
    // Then none: the renderer has stopped.
    assert_eq!(all_of(&service, &regions).len(), regions.len());

    // Frame by frame: what one sends is what its share holds, 1.6 ms of 16 with the GPU's time
    // not known, which is 160 bricks here.
    let maker = HeightMaker::new(planet.map());
    let mut worker = stepped(&planet, &maker);
    let (_wanted, fills) = ask(&mut worker, &regions[..4]);
    let mut got = 0;
    while got < 4 {
        worker.pacer = pacer();
        let before = lock(&worker.stats).bricks;
        worker.share.frame(16.0, None, false);
        send_all(&mut worker);
        let sent = lock(&worker.stats).bricks - before;
        assert!(sent <= 160, "{sent} bricks in a frame");
        finish_all(&mut worker);
        got += fills.try_iter().count();
        assert!(Instant::now() < until + Duration::from_secs(60));
    }
    assert!(lock(&worker.stats).batches > 4);
}

/// A worker on this thread, stepped by the test.
fn stepped<'m>(planet: &'m Planet, maker: &'m HeightMaker<'m>) -> Worker<'m> {
    let (device, queue) = gpu();
    let mut worker = Worker::new(planet, maker, 4096, Arc::default());
    worker.settle(set_up(&device, &queue, planet, maker, MEMORY));
    assert!(worker.gpu.is_some(), "{:?}", lock(&worker.stats));
    worker
}

/// A measured pace of 0.01 ms a brick.
fn pacer() -> Pacer {
    Pacer {
        brick_ms: 0.01,
        largest: 4096,
    }
}

fn ask(worker: &mut Worker<'_>, regions: &[Region]) -> (Arc<()>, Receiver<RegionFill>) {
    let (to, fills) = mpsc::channel();
    let wanted = Arc::new(());
    let weak = Arc::downgrade(&wanted);
    worker.take(Message::Ask(regions.to_vec(), false, to, weak));
    (wanted, fills)
}

/// Sends every batch the worker may now.
fn send_all(worker: &mut Worker<'_>) {
    while let Some(allow) = worker.may_submit() {
        worker.gpu_batch(allow);
    }
}

/// Waits for every batch in flight, sending none.
fn finish_all(worker: &mut Worker<'_>) {
    let until = Instant::now() + Duration::from_secs(60);
    while worker.gpu.as_ref().expect("a GPU").in_flight() > 0 {
        std::thread::sleep(Duration::from_micros(100));
        worker.finish_batches();
        assert!(Instant::now() < until);
    }
}

/// While a part of a region is out, a refilled share sends only what it holds: no whole region
/// of 512 bricks, but a small one behind it.
#[test]
fn a_part_in_flight_lets_no_batch_over_the_share_behind_it() {
    let planet = planet(1);
    let maker = HeightMaker::new(planet.map());
    let mut worker = stepped(&planet, &maker);
    let region = |face, side| ground_region(&planet, 0, face, 0.4, 0.6, side);
    let regions = [region(0, 8), region(1, 4), region(2, 8)];
    let (_wanted, fills) = ask(&mut worker, &regions);
    worker.pacer = pacer();
    // 4 ms a frame: 400 bricks.
    worker.share.frame(16.0, Some(5.0), false);
    send_all(&mut worker);
    assert!(worker.split.as_ref().is_some_and(|split| split.flying));
    // Frames pass with the part still out: nothing is collected.
    for _ in 0..3 {
        let before = lock(&worker.stats).bricks;
        worker.share.frame(16.0, Some(5.0), false);
        send_all(&mut worker);
        let sent = lock(&worker.stats).bricks - before;
        assert!(sent <= 400, "{sent} bricks in a frame");
    }
    let stats = lock(&worker.stats).clone();
    assert!(stats.most_bricks <= 400, "{stats:?}");
    // The first part, and the small region behind it: the work went on.
    assert_eq!(stats.batches, 2, "{stats:?}");
    assert_eq!(stats.bricks, 400 + 64, "{stats:?}");

    let mut got = Vec::new();
    let until = Instant::now() + Duration::from_secs(60);
    while got.len() < regions.len() {
        worker.share.frame(16.0, Some(5.0), false);
        send_all(&mut worker);
        finish_all(&mut worker);
        got.extend(fills.try_iter());
        assert!(Instant::now() < until, "{:?}", lock(&worker.stats));
    }
    assert_cpu_bytes(&planet, &got);
}

/// The batches in flight when the loading screen goes are paid for by the frames after it.
#[test]
fn leaving_the_loading_screen_with_work_in_flight_takes_it_from_play() {
    let planet = planet(1);
    let maker = HeightMaker::new(planet.map());
    let mut worker = stepped(&planet, &maker);
    let regions: Vec<Region> = (0..64)
        .map(|n| ground_region(&planet, 0, n % 6, 0.2 + 0.005 * n as f64, 0.5, 8))
        .collect();
    let (_wanted, fills) = ask(&mut worker, &regions);
    // 40 ms a batch behind the screen: 4,000 bricks.
    worker.pacer = pacer();
    worker.share.frame(16.0, None, true);
    send_all(&mut worker);
    let out = worker.gpu.as_ref().expect("a GPU").in_flight();
    assert!(out > 1, "{out} in flight");
    // Winding down: no more, though work waits.
    assert!(!worker.share.wind_down());
    assert!(!worker.waiting.is_empty());
    assert!(worker.may_submit().is_none());
    // The screen goes: what is out is more than several frames' shares.
    worker.share.frame(16.0, Some(5.0), false);
    assert!(worker.may_submit().is_none());
    finish_all(&mut worker);
    assert!(worker.share.wind_down());

    let mut got: Vec<RegionFill> = Vec::new();
    let until = Instant::now() + Duration::from_secs(60);
    while got.len() < regions.len() {
        worker.share.frame(16.0, Some(5.0), false);
        send_all(&mut worker);
        finish_all(&mut worker);
        got.extend(fills.try_iter());
        assert!(Instant::now() < until, "{:?}", lock(&worker.stats));
    }
}

/// A GPU without timestamp queries is timed by the clock, and serves all the same.
#[test]
fn a_gpu_without_timestamps_still_makes_the_bytes_of_the_cpu() {
    let planet = planet(1);
    let (_, device, queue) =
        crate::request_gpu(crate::shared_instance(), None, false).expect("a GPU");
    assert!(!device.features().contains(wgpu::Features::TIMESTAMP_QUERY));
    let service = FillService::start(&device, &queue, planet.clone(), 4096, Ok(MEMORY));
    service.wait_until_settled();
    assert_eq!(service.stats().fallback, None);
    let regions = varied(&planet);
    // Behind a loading screen, then in play.
    let mut fills = all_of(&service, &regions);
    let mut asked = service.ask(&regions).expect("regions");
    let until = Instant::now() + Duration::from_secs(60);
    while asked.left() > 0 {
        service.frame(16.0, false);
        std::thread::sleep(Duration::from_millis(1));
        while let Next::Ready(fill) = asked.poll() {
            fills.push(fill);
        }
        assert!(Instant::now() < until, "{:?}", service.stats());
    }
    let stats = service.stats();
    assert_eq!(stats.fallback, None);
    assert_eq!(stats.gpu_regions as usize, 2 * regions.len(), "{stats:?}");
    assert!(stats.gpu_ms > 0.0 && stats.gpu_ms.is_finite(), "{stats:?}");
    assert_cpu_bytes(&planet, &fills);
}

/// Over many frames in play the GPU gets about their shares and not more, and gets all the work
/// done. How many frames that takes depends on how busy the machine is, so none is required: the
/// test fails only when no more regions come.
#[test]
fn frames_in_play_take_no_more_than_their_shares() {
    let planet = planet(1);
    let (service, _device) = service(&planet, MEMORY);
    let regions: Vec<Region> = (0..300)
        .map(|n| ground_region(&planet, 0, n % 6, 0.1 + 0.0025 * n as f64, 0.4, 8))
        .collect();
    // A busy GPU: a tenth of the frame's 16 ms.
    let share = 1.6;
    service.frame_with_gpu(16.0, Some(16.0), false);
    let mut asked = service.ask(&regions).expect("regions");
    let mut frames = 0;
    let (mut left, mut moved) = (asked.left(), Instant::now());
    while left > 0 {
        service.frame_with_gpu(16.0, Some(16.0), false);
        frames += 1;
        // After a second, frames follow one another faster: a slow GPU is not kept waiting.
        std::thread::sleep(Duration::from_millis(if frames <= 60 { 16 } else { 1 }));
        while let Next::Ready(_) = asked.poll() {}
        if asked.left() < left {
            (left, moved) = (asked.left(), Instant::now());
        }
        assert!(
            moved.elapsed() < Duration::from_secs(60),
            "{left} regions left and none for 60 s: {:?}",
            service.stats()
        );
    }
    let stats = service.stats();
    assert_eq!(stats.fallback, None);
    let budget = f64::from(frames) * share;
    // Room for what was measured too low before it was paid back.
    assert!(stats.gpu_ms <= 1.5 * budget, "{budget} ms: {stats:?}");
    // No one batch is far over a frame's share, at what a brick cost here.
    let brick_ms = stats.gpu_ms / stats.bricks as f64;
    let most = (4.0 * share / brick_ms).max(LEAST_PART as f64);
    println!(
        "largest batch {} bricks, {:.4} ms a brick, bound {most:.0}",
        stats.most_bricks, brick_ms
    );
    assert!(stats.most_bricks as f64 <= most, "{most}: {stats:?}");
}

/// Lost while batches are out, parts of a region among them: every region still comes.
#[test]
fn a_device_lost_with_a_batch_in_flight_loses_no_region() {
    let planet = planet(1);
    for frame_ms in [None, Some(1.0)] {
        let (service, device) = service(&planet, MEMORY);
        let regions: Vec<Region> = (0..48)
            .map(|n| ground_region(&planet, 0, n % 6, 0.2 + 0.01 * n as f64, 0.7, 8))
            .collect();
        let play = || {
            if let Some(ms) = frame_ms {
                service.frame(ms, false);
            }
        };
        play();
        let mut asked = service.ask(&regions).expect("regions");
        let until = Instant::now() + Duration::from_secs(60);
        while service.stats().batches == 0 {
            play();
            std::thread::sleep(Duration::from_micros(50));
            assert!(Instant::now() < until, "{:?}", service.stats());
        }
        device.destroy();
        let mut fills = Vec::new();
        while asked.left() > 0 {
            play();
            match asked.poll() {
                Next::Ready(fill) => fills.push(fill),
                Next::NotYet => std::thread::sleep(Duration::from_millis(1)),
                other => panic!("{other:?}"),
            }
            assert!(Instant::now() < until, "{:?}", service.stats());
        }
        assert!(service.stats().fallback.is_some(), "{:?}", service.stats());
        assert_cpu_bytes(&planet, &fills);
    }
}

#[test]
fn a_region_sent_in_parts_has_the_same_bytes() {
    let planet = planet(1);
    let (service, _device) = service(&planet, MEMORY);
    let regions: Vec<Region> = (0..6)
        .map(|face| ground_region(&planet, 0, face, 0.45, 0.55, 8))
        .collect();
    // Frames of 1 ms in play: a share of a tenth of one, which holds no region of 512 bricks.
    service.frame(1.0, false);
    let mut asked = service.ask(&regions).expect("regions");
    let mut fills = Vec::new();
    let until = Instant::now() + Duration::from_secs(60);
    while asked.left() > 0 {
        service.frame(1.0, false);
        std::thread::sleep(Duration::from_micros(200));
        while let Next::Ready(fill) = asked.poll() {
            fills.push(fill);
        }
        assert!(Instant::now() < until, "{:?}", service.stats());
    }
    let stats = service.stats();
    assert_eq!(stats.gpu_regions as usize, regions.len(), "{stats:?}");
    assert!(stats.batches > 2 * regions.len() as u64, "{stats:?}");
    assert_cpu_bytes(&planet, &fills);
}

#[test]
fn the_memory_has_a_floor_and_a_ceiling() {
    let profile = |video_memory, memory| machine::Profile {
        video_memory,
        memory,
        ..machine::profile()
    };
    // A card of its own, then a GPU that shares the PC's memory.
    for (video, memory, want) in [
        (Some(1 << 30), 64 << 30, MEMORY_FLOOR),
        (Some(8 << 30), 8 << 30, 256 << 20),
        (Some(64 << 30), 8 << 30, MEMORY_CEILING),
        (None, 4 << 30, MEMORY_FLOOR),
        (None, 16 << 30, 256 << 20),
        (None, 128 << 30, MEMORY_CEILING),
    ] {
        assert_eq!(
            memory_budget(&profile(video, memory)),
            want,
            "{video:?} {memory}"
        );
    }
    let device = wgpu::Limits {
        max_storage_buffer_binding_size: 2 << 30,
        max_buffer_size: 2 << 30,
        ..wgpu::Limits::default()
    };
    let ice = 4 << 20;
    let within = |budget| Limits::within(budget, 6144, ice, &device);
    let least = within(MEMORY_FLOOR).expect("the floor is enough");
    let most = within(MEMORY_CEILING).expect("the ceiling is enough");
    for (limits, budget) in [(least, MEMORY_FLOOR), (most, MEMORY_CEILING)] {
        assert!(limits.in_flight >= 2 && limits.bricks >= 4096, "{limits:?}");
        let a_brick = pass::SLOT_BYTES_A_BRICK + pass::SHARED_BYTES_A_BRICK;
        let held = (limits.bricks * limits.in_flight) as u64 * a_brick
            + limits.pages as u64 * PAGE_TEXELS as u64 * 4
            + limits.tiles as u64 * TILE_BYTES
            + u64::from(limits.corners) * CORNER_BYTES
            + ice;
        assert!(held <= budget, "{held} of {limits:?}");
    }
    assert!(most.bricks > least.bricks || most.pages > least.pages);
    assert_eq!(within(8 << 20), None);
}

/// The buffers the service really has, after batches as full as they get, at the floor and above.
#[test]
fn the_buffers_stay_within_the_memory() {
    let planet = planet(1);
    for budget in [MEMORY_FLOOR, 256 << 20] {
        let memory = Memory { budget, ..MEMORY };
        let (service, _device) = service(&planet, memory);
        let mut regions = varied(&planet);
        regions.extend(
            (0..96).map(|n| ground_region(&planet, 0, n % 6, 0.1 + 0.008 * n as f64, 0.6, 8)),
        );
        assert_eq!(all_of(&service, &regions).len(), regions.len());
        let stats = service.stats();
        assert_eq!(stats.fallback, None);
        assert!(stats.gpu_bytes <= budget, "{stats:?}");
        assert!(stats.gpu_bytes > budget / 4, "{stats:?}");
    }
}

#[test]
fn a_dropped_ask_is_not_made() {
    let planet = planet(1);
    let (device, queue) = gpu();
    let profile = machine::profile();
    let service = FillService::new(&device, &queue, planet.clone(), &profile, Side::Cpu);
    let region = ground_region(&planet, 0, 4, 0.5, 0.5, 2);
    drop(service.ask(&[region; 64]).expect("regions"));
    assert_eq!(all_of(&service, &[region]).len(), 1);
    // At most the one that was being made, and this one.
    let made = service.stats().cpu_regions;
    assert!(made <= 2, "{made} regions");
}

#[test]
fn an_edged_region_is_the_same_on_the_gpu_and_the_cpu_and_classes_its_shell() {
    let planet = planet(1);
    let (device, queue) = gpu();
    let profile = machine::profile();
    let service = FillService::new(&device, &queue, planet.clone(), &profile, Side::Gpu);
    service.wait_until_settled();
    assert_eq!(service.stats().fallback, None);
    let regions: Vec<Region> = (0..6)
        .map(|face| ground_region(&planet, 0, face, 0.5, 0.5, 10))
        .collect();
    let made: Vec<RegionFill> = service.ask_edged(&regions).expect("regions").collect();
    assert_eq!(made.len(), regions.len());
    for fill in made {
        let want = cpu_fill_edged(&planet, fill.region, machine::threads());
        assert!(fill == want, "{:?}", fill.region);
        let whole = cpu_fill(&planet, fill.region, machine::threads());
        // The first brick inside the shell is as the whole fill has it.
        assert_eq!(fill.filled(111), whole.filled(111));
    }
    assert_eq!(service.stats().cpu_regions, 0);
}

/// A panic of the worker gives its reason, and the CPU serves from there on: what waited for the
/// GPU still comes, and an ask whose region the CPU was making says it never will.
#[test]
fn a_panic_of_the_worker_is_a_reason_to_fall_back() {
    let planet = planet(1);
    let regions: Vec<Region> = (0..6)
        .map(|face| ground_region(&planet, 0, face, 0.5, 0.5, 2))
        .collect();
    let (service, _device) = service(&planet, MEMORY);
    assert_eq!(service.stats().fallback, None);
    service.messages.send(Message::Break).expect("the worker");
    assert_cpu_bytes(&planet, &all_of(&service, &regions));
    let stats = service.stats();
    let why = stats.fallback.expect("a reason");
    assert!(why.contains("a test's panic"), "{why}");
    assert_eq!(stats.cpu_regions, 6);

    // Now on the CPU: the region being made is lost, and the service still serves.
    service.messages.send(Message::Break).expect("the worker");
    let mut lost = service.ask(&regions[..1]).expect("regions");
    assert!(lost.next().is_none());
    assert!(matches!(lost.poll(), Next::Gone));
    assert_cpu_bytes(&planet, &all_of(&service, &regions));
}

#[test]
fn a_slow_setup_can_be_given_up() {
    let planet = planet(1);
    let (device, queue) = gpu();
    let slow = Memory {
        slow: true,
        ..MEMORY
    };
    let service = FillService::start(&device, &queue, planet.clone(), 64, Ok(slow));
    service.give_up();
    service.wait_until_settled();
    assert_eq!(service.stats().fallback.as_deref(), Some("given up"));
    let region = ground_region(&planet, 0, 0, 0.5, 0.5, 2);
    assert_eq!(all_of(&service, &[region]).len(), 1);
}

#[test]
fn quitting_during_the_setup_does_not_wait_for_it() {
    let planet = planet(1);
    let (device, queue) = gpu();
    let slow = Memory {
        slow: true,
        ..MEMORY
    };
    let service = FillService::start(&device, &queue, planet.clone(), 64, Ok(slow));
    let region = ground_region(&planet, 0, 0, 0.5, 0.5, 2);
    // It serves from the CPU meanwhile.
    assert_eq!(all_of(&service, &[region]).len(), 1);
    let began = Instant::now();
    drop(service);
    let took = began.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
}

/// The self-check's places show what they are there for.
#[test]
fn the_self_check_has_a_place_for_a_cube_edge_snow_and_colour_bands() {
    let planet = planet(1);
    let maker = HeightMaker::new(planet.map());
    let threads = machine::threads();
    let regions = checks::regions(&planet, &maker, threads);
    assert_eq!(regions.len(), 5, "{regions:?}");
    assert_eq!(regions, checks::regions(&planet, &maker, 1));
    let fills: Vec<RegionFill> = regions
        .iter()
        .map(|&region| cpu_fill(&planet, region, threads))
        .collect();
    for fill in &fills {
        assert!(fill.mixed() > 0, "{:?}", fill.region);
    }
    // The edge's region has bricks of two faces.
    let faces: BTreeSet<u32> = regions[2]
        .coords()
        .map(|c| Place::new(planet.sea_radius(), regions[2].level, c).face)
        .collect();
    assert_eq!(faces.len(), 2, "{faces:?}");
    let has = |fill: &RegionFill, material: u16| {
        (0..fill.len()).any(|i| match fill.class(i) {
            Class::Mixed(voxels) => voxels.contains(&material),
            Class::Solid(solid) => solid == material,
            Class::Air => false,
        })
    };
    assert!(has(&fills[3], fill::SNOW), "no snow at {:?}", regions[3]);
}
