// The tile keys use the platform's maths: tests only, and no byte of the heights comes from it.
#![allow(clippy::disallowed_methods)]

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use planet_gen::heights::{HeightMaker, NO_ICE, TILE, TileHeights, TileKey};
use planet_gen::world_map::scaling::radius_voxels;
use planet_gen::world_map::{MAX_RADIUS_KM, MIN_RADIUS_KM, TEST_MAP_SIZE, TEST_RADIUS, WorldMap};

use super::pass::{Pass, Ran};
use super::{
    Asked, FRAME_SHARE_MS, Frame, HeightService, LEAST_CORNERS, LOADING_SHARE_MS, Limits,
    MEMORY_CEILING, MEMORY_FLOOR, Memory, Pacer, Polled, SELF_CHECK, SLOW_SHARE_MS, Side,
    memory_budget, next_batch, self_check, share_ms,
};

pub(super) fn world() -> &'static WorldMap {
    static WORLD: OnceLock<WorldMap> = OnceLock::new();
    WORLD.get_or_init(|| WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS))
}

pub(super) fn gpu() -> (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
    let instance = crate::shared_instance();
    crate::request_gpu(instance, None, true).expect("a GPU")
}

/// The tile of `level` that holds the direction `d`.
fn key_at(map: &WorldMap, d: [f64; 3], level: u8) -> TileKey {
    let size: [f64; 3] = d.map(f64::abs);
    let major = if size[0] >= size[1] && size[0] >= size[2] {
        0
    } else if size[1] >= size[2] {
        1
    } else {
        2
    };
    let tile = f64::from(1_u32 << level) * TILE as f64;
    let at = [1, 2].map(|a| {
        let angle = (d[(major + a) % 3] / size[major]).atan();
        (angle * f64::from(map.radius()) / tile).floor() as i32
    });
    TileKey {
        face: (2 * major + usize::from(d[major] < 0.0)) as u8,
        level,
        at,
    }
}

/// Spawn, the highest ground, a coast, Glaciers, every face's middle, a face's edge and every
/// cube corner.
fn places(map: &WorldMap) -> Vec<[f64; 3]> {
    let spawn = map.spawn().direction;
    let (mut high, mut coast) = ((i16::MIN, spawn), None);
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() - 1 {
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
    let ice: Vec<_> = map.glaciers().texels().collect();
    assert!(!ice.is_empty(), "the test map has no Glacier");
    let glacier = |n: usize| {
        let (face, i, j, _) = ice[n];
        map.texel_direction(face, i, j)
    };
    let edge = |v: [f64; 3]| {
        let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
        v.map(|c| c / length)
    };
    let mut places = vec![
        spawn,
        high.1,
        coast.expect("a coast"),
        glacier(0),
        glacier(ice.len() / 3),
        glacier(ice.len() / 2),
        glacier(ice.len() - 1),
        edge([1.0, 0.9999, 0.3]),
        edge([0.2, -1.0, 0.9999]),
    ];
    // Ice nearest a face's edge.
    let from_edge = |&(_, i, j, _): &(usize, u32, u32, i16)| {
        i.min(j).min(map.size() - 1 - i).min(map.size() - 1 - j)
    };
    let (face, i, j, _) = *ice.iter().min_by_key(|t| from_edge(t)).expect("ice");
    places.push(map.texel_direction(face, i, j));
    // Ice at each side of each face that has it: the texel over an edge is another face's, and
    // which one two texels over depends on the face and the side.
    let last = map.size() - 1;
    for face in 0..6 {
        for side in 0..4 {
            let at_side = ice
                .iter()
                .find(|&&(f, i, j, _)| f == face && [i, last - i, j, last - j][side] == 0);
            if let Some(&(face, i, j, _)) = at_side {
                places.push(map.texel_direction(face, i, j));
            }
        }
    }
    for corner in 0..8 {
        let sign = |bit: u32| if corner >> bit & 1 == 0 { 1.0 } else { -1.0 };
        places.push(edge([sign(0), 0.9999 * sign(1), 0.9998 * sign(2)]));
    }
    for face in 0..6 {
        let mut middle = [0.01, 0.02, 0.03];
        middle[face / 2] = if face % 2 == 0 { 1.0 } else { -1.0 };
        places.push(edge(middle));
    }
    places
}

/// Tiles of every level from 0 to 12 at each of the places.
pub(super) fn keys(map: &WorldMap) -> Vec<TileKey> {
    let maker = HeightMaker::new(map);
    let mut keys = Vec::new();
    for level in 0..13 {
        for d in places(map) {
            let key = key_at(map, d, level);
            if maker.holds(key) && !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    keys
}

/// Every page `keys` read, no page twice.
fn pages_of(maker: &HeightMaker<'_>, keys: &[TileKey]) -> Vec<u32> {
    let mut pages: Vec<u32> = keys.iter().flat_map(|&k| maker.pages_of(k)).collect();
    pages.sort_unstable();
    pages.dedup();
    pages
}

fn all_pages(maker: &HeightMaker<'_>) -> usize {
    6 * (maker.pages_along() * maker.pages_along()) as usize
}

/// Panics with the first tile and point where `got` is not the CPU's `want`.
pub(super) fn same_bytes(keys: &[TileKey], want: &[TileHeights], got: &[TileHeights]) {
    assert_eq!(got.len(), want.len());
    let mut wrong = Vec::new();
    for ((key, want), got) in keys.iter().zip(want).zip(got) {
        for (name, want, got) in [
            ("ground", &want.ground, &got.ground),
            ("ice", &want.ice, &got.ice),
        ] {
            let apart: Vec<usize> = (0..want.len()).filter(|&n| want[n] != got[n]).collect();
            if let Some(&n) = apart.first() {
                wrong.push(format!(
                    "{key:?}: {} points of the {name} differ, first {n}: CPU {} GPU {}",
                    apart.len(),
                    want[n],
                    got[n]
                ));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "{} tiles differ:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(12)].join("\n")
    );
}

/// Makes `keys` on the GPU, `at_a_time` tiles a batch.
fn run(
    pass: &mut Pass,
    maker: &HeightMaker<'_>,
    keys: &[TileKey],
    at_a_time: usize,
) -> Vec<TileHeights> {
    keys.chunks(at_a_time)
        .flat_map(|chunk| {
            let pages = pages_of(maker, chunk);
            let Ran { tiles, .. } = pass
                .run(maker, chunk, &pages, machine::threads())
                .expect("a batch");
            tiles
                .into_iter()
                .zip(chunk)
                .map(|(tile, key)| tile.unwrap_or_else(|| panic!("{key:?} lacked something")))
        })
        .collect()
}

#[test]
fn the_gpu_makes_the_bytes_of_the_cpu() {
    let map = world();
    let maker = HeightMaker::new(map);
    let keys = keys(map);
    let want = maker.tiles(&keys, machine::threads());
    let iced = want.iter().flat_map(|t| &t.ice).filter(|&&v| v != NO_ICE);
    assert!(iced.count() > 1000, "too few points with ice to tell");

    let (adapter, device, queue) = gpu();
    let mut pass = Pass::new(&device, &queue, &maker, all_pages(&maker)).expect("the passes");
    let got = run(&mut pass, &maker, &keys, keys.len());
    println!(
        "{} tiles on {}: compared",
        keys.len(),
        adapter.get_info().name
    );
    same_bytes(&keys, &want, &got);
}

/// The smallest Planet, one with no ice at all, and the biggest: the same bytes on every level.
#[test]
fn the_smallest_and_the_biggest_planet_have_the_same_bytes_on_both_sides() {
    let (_, device, queue) = gpu();
    for (seed, size, km, iced) in [
        (6, 64, MIN_RADIUS_KM, false),
        (1, TEST_MAP_SIZE, MAX_RADIUS_KM, true),
    ] {
        let map = WorldMap::with_radius(seed, size, radius_voxels(km));
        assert_eq!(!map.glaciers().is_empty(), iced, "{km} km");
        let maker = HeightMaker::new(&map);
        let keys: Vec<TileKey> = (0..16)
            .flat_map(|level| (0..6).map(move |face| (face, level)))
            .flat_map(|(face, level)| [[0, 0], [-1, -1]].map(|at| TileKey { face, level, at }))
            .filter(|&key| maker.holds(key))
            .collect();
        let want = maker.tiles(&keys, machine::threads());
        let mut pass = Pass::new(&device, &queue, &maker, all_pages(&maker)).expect("the passes");
        same_bytes(&keys, &want, &run(&mut pass, &maker, &keys, 64));
    }
}

/// The batch's size and order change nothing, and neither does a pool too small for them all, so
/// that pages are sent again and again.
#[test]
fn batches_order_and_a_small_pool_change_no_byte() {
    let map = world();
    let maker = HeightMaker::new(map);
    let keys: Vec<TileKey> = keys(map).into_iter().step_by(7).collect();
    let want = maker.tiles(&keys, machine::threads());
    let (_, device, queue) = gpu();
    let most = keys
        .iter()
        .map(|&k| maker.pages_of(k).len())
        .max()
        .expect("tiles");
    // Room for five of the largest tile: less than all the map.
    let slots = 5 * most;
    assert!(slots < all_pages(&maker), "the pool holds the whole map");
    let mut pass = Pass::new(&device, &queue, &maker, slots).expect("the passes");
    same_bytes(&keys, &want, &run(&mut pass, &maker, &keys, 5));
    let turned: Vec<TileKey> = keys.iter().rev().copied().collect();
    let mut got = run(&mut pass, &maker, &turned, 3);
    got.reverse();
    same_bytes(&keys, &want, &got);
    same_bytes(
        &keys[..4],
        &want[..4],
        &run(&mut pass, &maker, &keys[..4], 1),
    );
}

#[test]
fn the_service_gives_every_ask_its_tiles() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let keys = keys(&map);
    let want = HeightMaker::new(&map).tiles(&keys, machine::threads());
    let (_, device, queue) = gpu();
    // A small pool and small batches, so that both fill.
    let limits = Limits {
        corners: LEAST_CORNERS,
        slots: 20,
        tiles: 48,
    };
    let service = HeightService::start(&device, &queue, map.clone(), Ok(Memory::Set(limits)));
    // Until the GPU is set up the CPU serves, and this test is of the GPU.
    service.wait_until_settled();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        // Frames at full speed, then slow ones, then none: asks end all the same.
        scope.spawn(|| {
            for n in 0..200 {
                if done.load(Relaxed) {
                    return;
                }
                service.frame(if n < 100 { 8.0 } else { 30.0 }, n < 20);
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        });
        let asks: Vec<_> = (keys
            .chunks(keys.len() / 4 + 1)
            .zip(want.chunks(keys.len() / 4 + 1)))
        .map(|(keys, want)| {
            let service = &service;
            scope.spawn(move || {
                let mut got: Vec<Option<TileHeights>> = vec![None; keys.len()];
                for (key, tile) in service.ask(keys) {
                    let n = keys.iter().position(|&k| k == key).expect("asked");
                    got[n] = Some(tile);
                }
                let got: Vec<TileHeights> =
                    got.into_iter().map(|t| t.expect("every tile")).collect();
                same_bytes(keys, want, &got);
            })
        })
        .collect();
        for ask in asks {
            ask.join().expect("the ask");
        }
        done.store(true, Relaxed);
    });
    let stats = service.stats();
    assert_eq!(stats.fallback, None);
    assert_eq!(stats.gpu_tiles + stats.cpu_tiles, keys.len() as u64);
    assert!(stats.gpu_tiles > 0, "{stats:?}");
}

#[test]
fn a_tile_costs_what_its_level_did() {
    let mut pacer = Pacer::new();
    assert_eq!(pacer.cost(0), 0.5);
    pacer.ran(&[(0, 0.5)], 2.0, 0.2);
    assert_eq!((pacer.cost(0), pacer.measured(0)), (0.05, true));
    // A level not seen is taken to cost what the dearest did.
    assert_eq!((pacer.cost(7), pacer.measured(7)), (0.05, false));
    // A cheaper batch is believed by halves, a dearer one at once.
    pacer.ran(&[(0, 0.05)], 1.0, 0.01);
    assert_eq!(pacer.cost(0), 0.025);
    pacer.ran(&[(0, 0.025)], 1.0, 8.0);
    assert_eq!(pacer.cost(0), 0.2);
    assert_eq!(share_ms(None), LOADING_SHARE_MS);
    let frame = |ms, loading| Some(Frame { ms, loading });
    assert_eq!(share_ms(frame(10.0, false)), FRAME_SHARE_MS);
    assert_eq!(share_ms(frame(33.0, false)), SLOW_SHARE_MS);
    assert_eq!(share_ms(frame(33.0, true)), LOADING_SHARE_MS);
}

#[test]
fn the_memory_is_the_machines_within_a_floor_and_a_ceiling() {
    let of = |video_memory| {
        memory_budget(&machine::Profile {
            video_memory,
            ..machine::Profile::LOW_END
        })
    };
    assert_eq!(of(None), MEMORY_FLOOR);
    assert_eq!(of(Some(1 << 30)), MEMORY_FLOOR);
    assert_eq!(of(Some(8 << 30)), (8 << 30) / 48);
    assert_eq!(of(Some(24 << 30)), MEMORY_CEILING);
    assert_eq!(of(Some(64 << 30)), MEMORY_CEILING);
    // A map of 4096 texels a face: 6 * 65 * 65 pages of 16 KiB, and some Glaciers.
    let (pages, ice) = (25350, 8 << 20);
    let device = wgpu::Limits {
        max_storage_buffer_binding_size: 1 << 31,
        max_buffer_size: 1 << 31,
        ..wgpu::Limits::default()
    };
    let held = |l: Limits| ice + l.slots as u64 * 16384 + l.tiles as u64 * (64 << 10);
    let floor = Limits::within(MEMORY_FLOOR, pages, ice, &device).expect("the floor serves");
    assert!(
        floor.tiles >= 64 && held(floor) <= MEMORY_FLOOR,
        "{floor:?}"
    );
    let ceiling = Limits::within(MEMORY_CEILING, pages, ice, &device).expect("fits");
    assert!(held(ceiling) <= MEMORY_CEILING, "{ceiling:?}");
    // The whole map, and batches as big as the pass takes.
    assert_eq!((ceiling.slots, ceiling.tiles), (pages, 1023));
    // Glaciers that leave no room, and a device that cannot bind them.
    assert_eq!(Limits::within(MEMORY_FLOOR, pages, 40 << 20, &device), None);
    let small = wgpu::Limits {
        max_storage_buffer_binding_size: 4 << 20,
        ..device
    };
    assert_eq!(Limits::within(MEMORY_CEILING, pages, 8 << 20, &small), None);
}

/// Every tile of `keys` from a service, in the order of `keys`.
fn asked(service: &HeightService, keys: &[TileKey]) -> Vec<TileHeights> {
    let mut got: Vec<Option<TileHeights>> = vec![None; keys.len()];
    for (key, tile) in service.ask(keys) {
        let n = keys.iter().position(|&k| k == key).expect("asked");
        got[n] = Some(tile);
    }
    got.into_iter().map(|t| t.expect("every tile")).collect()
}

fn some_tiles(map: &WorldMap) -> (Vec<TileKey>, Vec<TileHeights>) {
    let keys: Vec<TileKey> = keys(map).into_iter().step_by(23).collect();
    let want = HeightMaker::new(map).tiles(&keys, machine::threads());
    (keys, want)
}

#[test]
fn the_side_asked_for_and_the_low_end_machine_choose_the_cpu() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let (keys, want) = some_tiles(&map);
    let (_, device, queue) = gpu();
    let big = machine::Profile {
        threads: 16,
        video_memory: Some(24 << 30),
        ..machine::Profile::LOW_END
    };
    for (profile, side, on_gpu) in [
        (machine::Profile::LOW_END, Side::Auto, false),
        (machine::Profile::LOW_END, Side::Gpu, true),
        (big, Side::Cpu, false),
        (big, Side::Auto, true),
    ] {
        let service = HeightService::new(&device, &queue, map.clone(), &profile, side);
        service.wait_until_settled();
        same_bytes(&keys, &want, &asked(&service, &keys));
        let stats = service.stats();
        assert_eq!(stats.fallback.is_none(), on_gpu, "{side:?}: {stats:?}");
        let gpu = if on_gpu { keys.len() as u64 } else { 0 };
        assert_eq!(stats.gpu_tiles, gpu, "{side:?}: {stats:?}");
        assert_eq!(stats.spot_checks > 0, on_gpu, "{side:?}: {stats:?}");
    }
    assert_eq!("gpu".parse(), Ok(Side::Gpu));
    assert!("fast".parse::<Side>().is_err());
}

#[test]
fn a_gpu_that_makes_other_bytes_fails_the_self_check() {
    let map = world();
    let maker = HeightMaker::new(map);
    let (_, device, queue) = gpu();
    assert!(
        SELF_CHECK
            .iter()
            .any(|&(face, level, at)| { maker.holds(TileKey { face, level, at }) })
    );
    let mut right = Pass::new(&device, &queue, &maker, all_pages(&maker)).expect("a pass");
    assert_eq!(self_check(&mut right, &maker), Ok(()));
    // A pass with another world's data.
    let other = WorldMap::with_radius(2, TEST_MAP_SIZE, TEST_RADIUS);
    let theirs = HeightMaker::new(&other);
    let mut wrong = Pass::new(&device, &queue, &theirs, all_pages(&maker)).expect("a pass");
    let why = self_check(&mut wrong, &maker).expect_err("other bytes");
    assert!(why.starts_with("self-check"), "{why}");
}

#[test]
fn a_lost_or_lesser_device_loses_no_tile() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let (keys, want) = some_tiles(&map);
    let limits = Limits {
        corners: LEAST_CORNERS,
        slots: 64,
        tiles: 32,
    };
    let start = |device: &wgpu::Device, queue: &wgpu::Queue| {
        let memory = Ok(Memory::Set(limits));
        let service = HeightService::start(device, queue, map.clone(), memory);
        service.wait_until_settled();
        service
    };
    // Lost in use: what is asked after comes from the CPU.
    let (_, device, queue) = gpu();
    let service = start(&device, &queue);
    assert_eq!(service.stats().fallback, None);
    device.destroy();
    same_bytes(&keys, &want, &asked(&service, &keys));
    let stats = service.stats();
    assert!(stats.fallback.is_some(), "{stats:?}");
    assert_eq!(stats.cpu_tiles, keys.len() as u64, "{stats:?}");
    // A device that binds too few buffers for the pass.
    let (adapter, ..) = gpu();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits {
            max_storage_buffers_per_shader_stage: 4,
            ..wgpu::Limits::default()
        },
        ..Default::default()
    }))
    .expect("a device");
    let service = start(&device, &queue);
    let why = service.stats().fallback.expect("the CPU");
    assert!(why.contains("storage buffers"), "{why}");
    same_bytes(&keys, &want, &asked(&service, &keys));
}

/// Polls until `asked` has no tile left or says the service is gone: whether it is.
fn polled_to_the_end(asked: &mut Asked) -> bool {
    let began = Instant::now();
    while asked.left() > 0 {
        match asked.poll() {
            Polled::Gone => return true,
            Polled::NotYet => std::thread::sleep(Duration::from_millis(1)),
            Polled::Done(..) => {}
        }
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "a wait with no end"
        );
    }
    false
}

#[test]
fn a_worker_that_panics_says_it_is_gone() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let (keys, _) = some_tiles(&map);
    let (_, device, queue) = gpu();
    let cpu = Err("the CPU was asked for".to_string());
    let service = HeightService::start(&device, &queue, map.clone(), cpu);
    service.poison(keys[0]);
    let mut asked = service.ask(&keys);
    assert!(polled_to_the_end(&mut asked));
    assert_eq!(service.stats().gone.as_deref(), Some("a poisoned tile"));
    // And what is asked after, at once.
    service.wait_until_settled();
    let mut later = service.ask(&keys[1..]);
    assert!(polled_to_the_end(&mut later));
}

/// The worker's start panics for a Planet too big for tile heights.
#[test]
fn a_worker_that_cannot_start_says_it_is_gone() {
    let map = Arc::new(WorldMap::with_radius(1, 64, radius_voxels(250)));
    let (_, device, queue) = gpu();
    let service = HeightService::start(&device, &queue, map, Err("test".to_string()));
    let key = TileKey {
        face: 0,
        level: 0,
        at: [0, 0],
    };
    service.wait_until_settled();
    let mut asked = service.ask(&[key]);
    assert!(polled_to_the_end(&mut asked));
    let why = service.stats().gone.expect("a reason");
    assert!(why.contains("too big"), "{why}");
}

#[test]
fn a_dropped_ask_is_not_made_and_quitting_does_not_wait() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let keys = keys(&map);
    let (_, device, queue) = gpu();
    let cpu = Err("the CPU was asked for".to_string());
    let service = HeightService::start(&device, &queue, map.clone(), cpu);
    drop(service.ask(&keys));
    let kept = &keys[keys.len() - 3..];
    assert_eq!(service.ask(kept).count(), 3);
    let made = service.stats().cpu_tiles;
    assert!(made < keys.len() as u64, "{made} tiles of a dropped ask");

    // While the GPU is set up, and then with much waiting and a batch on the GPU.
    for settle in [false, true] {
        let limits = Limits {
            corners: LEAST_CORNERS,
            slots: 64,
            tiles: 32,
        };
        let memory = Ok(Memory::Set(limits));
        let service = HeightService::start(&device, &queue, map.clone(), memory);
        if settle {
            service.wait_until_settled();
        }
        let many: Vec<TileKey> = keys.iter().cycle().take(20 * keys.len()).copied().collect();
        let mut asked = service.ask(&many);
        let began = Instant::now();
        drop(service);
        let took = began.elapsed();
        assert!(took < Duration::from_secs(1), "quitting took {took:?}");
        assert!(polled_to_the_end(&mut asked));
    }
}

fn started(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    map: &Arc<WorldMap>,
    slots: usize,
) -> HeightService {
    let memory = Ok(Memory::Set(Limits {
        slots,
        tiles: 32,
        corners: LEAST_CORNERS,
    }));
    let service = HeightService::start(device, queue, map.clone(), memory);
    service.wait_until_settled();
    service
}

/// The device is destroyed at several moments of an ask's batches: every tile still comes, right
/// and once.
#[test]
fn a_device_lost_during_a_batch_loses_no_tile() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let keys = keys(&map);
    let want = HeightMaker::new(&map).tiles(&keys, machine::threads());
    for micros in [0, 200, 1000, 3000, 10_000] {
        let (_, device, queue) = gpu();
        let service = started(&device, &queue, &map, 64);
        assert_eq!(service.stats().fallback, None);
        let asked_for = service.ask(&keys);
        std::thread::sleep(Duration::from_micros(micros));
        device.destroy();
        let mut got: Vec<Option<TileHeights>> = vec![None; keys.len()];
        for (key, tile) in asked_for {
            let n = keys.iter().position(|&k| k == key).expect("asked");
            assert!(got[n].replace(tile).is_none(), "{key:?} twice");
        }
        let got: Vec<TileHeights> = got.into_iter().map(|t| t.expect("every tile")).collect();
        same_bytes(&keys, &want, &got);
    }
}

/// A pool of so few pages that most tiles, or all, do not fit goes to the CPU for those.
#[test]
fn too_few_page_slots_change_no_byte() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let (keys, want) = some_tiles(&map);
    let (_, device, queue) = gpu();
    for slots in [1, 2, 6] {
        let service = started(&device, &queue, &map, slots);
        same_bytes(&keys, &want, &asked(&service, &keys));
        let stats = service.stats();
        assert_eq!(stats.gone, None, "{stats:?}");
        assert_eq!(stats.gpu_tiles + stats.cpu_tiles, keys.len() as u64);
    }
}

#[test]
fn a_batch_that_takes_too_long_is_given_up() {
    let map = world();
    let maker = HeightMaker::new(map);
    let keys: Vec<TileKey> = keys(map);
    let (_, device, queue) = gpu();
    let mut pass = Pass::new(&device, &queue, &maker, all_pages(&maker)).expect("a pass");
    pass.give_up = Duration::ZERO;
    let why = pass
        .run(&maker, &keys, &pages_of(&maker, &keys), machine::threads())
        .err()
        .expect("given up");
    assert!(why.contains("in time"), "{why}");
}

/// A device whose buffers hold the pool and one tile's heights but not a batch's: the buffer that
/// grows for the batch cannot be made.
#[test]
fn a_buffer_that_cannot_grow_leaves_no_tile_unmade() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    // Neighbours at level 0: each has many corners, so a batch of them is a large one.
    let first = key_at(&map, places(&map)[0], 0);
    let keys: Vec<TileKey> = (0..64)
        .map(|n| TileKey {
            at: [first.at[0] + n % 8, first.at[1] + n / 8],
            ..first
        })
        .collect();
    let want = HeightMaker::new(&map).tiles(&keys, machine::threads());
    let (adapter, ..) = gpu();
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_limits: wgpu::Limits {
            max_buffer_size: 1 << 20,
            max_storage_buffer_binding_size: 1 << 20,
            ..wgpu::Limits::default()
        },
        ..Default::default()
    }))
    .expect("a device");
    let service = started(&device, &queue, &map, 64);
    assert_eq!(service.stats().fallback, None, "the self-check fits");
    // Without this the batches are sized by how fast the GPU is at the time, and on a slow or
    // shared one each stays small enough for its buffers.
    service.cheap();
    same_bytes(&keys, &want, &asked(&service, &keys));
    let stats = service.stats();
    assert!(stats.fallback.is_some(), "{stats:?}");
    assert!(stats.cpu_tiles > 0, "{stats:?}");
}

#[test]
fn a_wrong_spot_check_in_use_gives_the_gpu_up() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let (keys, want) = some_tiles(&map);
    let (_, device, queue) = gpu();
    let service = started(&device, &queue, &map, 64);
    service.garble();
    same_bytes(&keys, &want, &asked(&service, &keys));
    let stats = service.stats();
    let why = stats.fallback.clone().expect("the CPU");
    assert!(why.contains("other bytes"), "{why}");
    assert_eq!(stats.cpu_tiles, keys.len() as u64, "{stats:?}");
}

#[test]
fn a_pause_in_play_does_not_raise_the_share() {
    let play = Some(Frame {
        ms: 8.0,
        loading: false,
    });
    assert_eq!(
        next_batch(play, false, FRAME_SHARE_MS, true),
        Some((FRAME_SHARE_MS, true))
    );
    // What is left of a frame's share holds no tile dearer than that, and then nothing.
    assert_eq!(next_batch(play, false, 1.0, false), Some((1.0, false)));
    assert_eq!(next_batch(play, false, -0.1, true), None);
    // No frames any more: a frame's share at a time, not a loading screen's.
    assert_eq!(
        next_batch(None, false, 0.0, true),
        Some((FRAME_SHARE_MS, true))
    );
    assert_eq!(next_batch(None, false, 0.0, false), None);
    assert_eq!(
        next_batch(None, true, 0.0, false),
        Some((LOADING_SHARE_MS, true))
    );
}

/// More waits than the GPU holds, so the CPU's threads take the least urgent of it.
#[test]
fn free_cpu_threads_help_when_much_waits() {
    let map = Arc::new(WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS));
    let keys = keys(&map);
    let want = HeightMaker::new(&map).tiles(&keys, machine::threads());
    let (_, device, queue) = gpu();
    let service = started(&device, &queue, &map, 64);
    same_bytes(&keys, &want, &asked(&service, &keys));
    let stats = service.stats();
    assert!(stats.gpu_tiles > 0 && stats.cpu_tiles > 0, "{stats:?}");
    assert_eq!(stats.fallback, None, "{stats:?}");
}
