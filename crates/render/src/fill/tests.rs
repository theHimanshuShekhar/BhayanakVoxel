use std::sync::OnceLock;
use std::time::{Duration, Instant};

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

/// Regions on every face, levels 0 to 4 and coarser, inland and across the faces' edges.
fn varied(planet: &Planet) -> Vec<Region> {
    let mut regions = Vec::new();
    for level in [0, 1, 2, 3, 4, 6, 8] {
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
    let mut got: Vec<RegionFill> = service.ask(regions).collect();
    assert_eq!(got.len(), regions.len(), "every region comes");
    got.sort_by_key(|f| regions.iter().position(|&r| r == f.region));
    got
}

fn assert_cpu_bytes(planet: &Planet, fills: &[RegionFill]) {
    let maker = HeightMaker::new(planet.map());
    for fill in fills {
        let want = cpu_fill(planet, &maker, fill.region, machine::bulk_threads());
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
    for level in 0..4_u8 {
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
    let maker = HeightMaker::new(planet.map());
    for fill in &fills {
        for threads in [1, 4] {
            assert!(*fill == cpu_fill(&planet, &maker, fill.region, threads));
        }
    }
    // Every kind of sea must be met at every level, or the test did not try it.
    for level in 0..4_u8 {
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
    let mut asked = service.ask(&[region]);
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
    let mut gone = service.ask(&[region; 64]);
    drop(service);
    let mut got = 0;
    loop {
        match gone.poll() {
            Next::Ready(_) => got += 1,
            Next::Gone => break,
            other => panic!("{other:?} after {got}"),
        }
    }
    assert!(got < 64);
}

#[test]
fn a_frame_gets_at_most_its_share_and_work_goes_on_without_frames() {
    let planet = planet(1);
    let (service, _device) = service(&planet, MEMORY);
    let regions: Vec<Region> = (0..24)
        .map(|n| ground_region(&planet, 0, n % 6, 0.2 + 0.02 * n as f64, 0.3, 8))
        .collect();
    let mut asked = service.ask(&regions);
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
}

#[test]
fn the_memory_has_a_floor_and_a_ceiling() {
    let profile = |video| machine::Profile {
        video_memory: video,
        ..machine::profile()
    };
    assert_eq!(memory_budget(&profile(None)), MEMORY_FLOOR);
    assert_eq!(memory_budget(&profile(Some(1 << 30))), MEMORY_FLOOR);
    assert_eq!(memory_budget(&profile(Some(64 << 30))), MEMORY_CEILING);
    let device = wgpu::Limits {
        max_storage_buffer_binding_size: 2 << 30,
        max_buffer_size: 2 << 30,
        ..wgpu::Limits::default()
    };
    let least = Limits::within(MEMORY_FLOOR, 6144, &device).expect("the floor is enough");
    let most = Limits::within(MEMORY_CEILING, 6144, &device).expect("the ceiling is enough");
    for (limits, budget) in [(least, MEMORY_FLOOR), (most, MEMORY_CEILING)] {
        assert!(limits.in_flight >= 2 && limits.bricks >= 4096, "{limits:?}");
        let a_brick = pass::SLOT_BYTES_A_BRICK + pass::SHARED_BYTES_A_BRICK;
        let held = (limits.bricks * limits.in_flight) as u64 * a_brick
            + limits.pages as u64 * PAGE_TEXELS as u64 * 4;
        assert!(held <= budget, "{limits:?}");
    }
    assert!(most.bricks > least.bricks || most.pages > least.pages);
    assert_eq!(Limits::within(8 << 20, 6144, &device), None);
}

#[test]
fn a_dropped_ask_is_not_made() {
    let planet = planet(1);
    let (device, queue) = gpu();
    let profile = machine::profile();
    let service = FillService::new(&device, &queue, planet.clone(), &profile, Side::Cpu);
    let region = ground_region(&planet, 0, 4, 0.5, 0.5, 2);
    drop(service.ask(&[region; 64]));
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
    let maker = HeightMaker::new(planet.map());
    let regions: Vec<Region> = (0..6)
        .map(|face| ground_region(&planet, 0, face, 0.5, 0.5, 10))
        .collect();
    let made: Vec<RegionFill> = service.ask_edged(&regions).collect();
    assert_eq!(made.len(), regions.len());
    for fill in made {
        let want = cpu_fill_edged(&planet, &maker, fill.region, machine::threads());
        assert!(fill == want, "{:?}", fill.region);
        let whole = cpu_fill(&planet, &maker, fill.region, machine::threads());
        // The first brick inside the shell is as the whole fill has it.
        assert_eq!(fill.filled(111), whole.filled(111));
    }
    assert_eq!(service.stats().cpu_regions, 0);
}
