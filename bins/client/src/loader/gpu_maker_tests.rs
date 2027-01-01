use std::sync::Arc;

use brick_store::{BrickCoord, FamilyAsk, MakerPoll, Region, RegionAsk, RegionMaker};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::WorldMap;
use render::fill::{FillService, RegionFill, Side, cpu_fill, cpu_fill_edged};
use render::{Offscreen, Scene};

use super::super::{Arrival, Bands, BrickStore, Loader};
use super::*;

/// Plain regions round the ground at the Spawn, the ones that hold ground, with whether the layer
/// beside each is plain too.
fn plain_asks(planet: &Planet, most: usize) -> Vec<(RegionAsk, bool)> {
    let ground = planet.spawn();
    let at = ground.map(|c| (c / 64.0).floor() as i32);
    let mut found = Vec::new();
    for step in 0..9 * 9 * 9 {
        let offset = [step % 9 - 4, step / 9 % 9 - 4, step / 81 - 4];
        let region = Region {
            level: 0,
            coord: std::array::from_fn(|a| at[a] + offset[a]),
            shift: 3,
        };
        let ask = RegionAsk {
            id: found.len() as u64,
            region,
            epoch: 0,
            urgency: 0,
            families: (0..64)
                .map(|i| FamilyAsk {
                    parent: BrickCoord(std::array::from_fn(|a| {
                        region.coord[a] * 4 + [i % 4, i / 4 % 4, i / 16][a]
                    })),
                    held: 0,
                })
                .collect(),
        };
        if planet.plain(box_of(&ask, false)).is_err() {
            continue;
        }
        // Regions that are all sky or all rock show nothing.
        if cpu_fill(planet, box_of(&ask, false), machine::threads()).mixed() == 0 {
            continue;
        }
        let wider = planet.plain(box_of(&ask, true)).is_ok();
        found.push((ask, wider));
        if found.len() == most {
            break;
        }
    }
    found
}

fn filled(service: &FillService, ask: &RegionAsk, wider: bool) -> RegionFill {
    let region = [box_of(ask, wider)];
    let asked = if wider {
        service.ask_edged(&region)
    } else {
        service.ask(&region)
    };
    let mut asked = asked.expect("a region the service has");
    asked.next().expect("the region")
}

fn full_in(fill: &RegionFill, coord: BrickCoord) -> bool {
    let n = fill.region.bricks as i32;
    let [x, y, z] = std::array::from_fn(|a| coord.0[a] - fill.region.first[a]);
    full(fill.class((x + n * (y + n * z)) as usize))
}

#[test]
fn the_gpu_and_the_cpu_fill_give_the_same_families_and_no_false_answer() {
    let planet = Arc::new(Planet::new(WorldMap::for_tests(crate::SEED)));
    let gpu = Offscreen::new(64, 36, &Scene::default()).expect("a GPU");
    let (device, queue) = gpu.device_and_queue();
    let profile = machine::profile();
    let service = FillService::new(device, queue, planet.clone(), &profile, Side::Gpu);
    service.wait_until_settled();
    assert_eq!(service.stats().fallback, None);
    let counters = Counters::default();
    let asks = plain_asks(&planet, 6);
    assert!(!asks.is_empty(), "no plain region by the Spawn");
    for (ask, wider) in &asks {
        // Both ways of the edges, where the wider box is plain.
        for edged in [false, true] {
            if edged && !wider {
                continue;
            }
            let from_gpu = filled(&service, ask, edged);
            let box3 = box_of(ask, edged);
            let from_cpu = if edged {
                cpu_fill_edged(&planet, box3, machine::threads())
            } else {
                cpu_fill(&planet, box3, machine::threads())
            };
            assert!(from_gpu == from_cpu, "the fills differ: {box3:?}");
            let made = families(&planet, ask, &from_gpu, &counters);
            let again = families(&planet, ask, &from_cpu, &counters);
            assert!(
                format!("{made:?}") == format!("{again:?}"),
                "the families differ: {box3:?}"
            );
            check(&planet, ask, &made, edged);
        }
    }
    let stats = service.stats();
    assert!(stats.gpu_regions > 0 && stats.cpu_regions == 0, "{stats:?}");
}

/// No answer claims solid or air for a brick whose filled contents are not, and no brick that
/// could be seen is left out.
fn check(planet: &Planet, ask: &RegionAsk, made: &[Family], edged: bool) {
    // The truth: every brick of the wider box, filled in full.
    let truth = cpu_fill(planet, box_of(ask, true), machine::threads());
    let inner = box_of(ask, false);
    let inside = |c: BrickCoord| {
        (0..3).all(|a| (0..inner.bricks as i32).contains(&(c.0[a] - inner.first[a])))
    };
    for family in made {
        for child in family.parent.children() {
            assert!(!family.answers.air_below(child), "air said of level 0");
            if family.answers.solid_below(child) {
                assert!(full_in(&truth, child), "not solid: {child:?}");
            }
            if family.bricks.iter().any(|b| b.0 == child) {
                continue;
            }
            // Left out: air, or buried among solid bricks.
            let mut brick = {
                let n = truth.region.bricks as i32;
                let [x, y, z] = std::array::from_fn(|a| child.0[a] - truth.region.first[a]);
                truth.filled((x + n * (y + n * z)) as usize).brick()
            };
            planet.dress(child, &mut brick);
            if brick.is_air() {
                continue;
            }
            assert!(full_in(&truth, child), "left out and not full: {child:?}");
            for face in 0..6 {
                let mut next = child.0;
                next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                let next = BrickCoord(next);
                // Beside the region, with the CPU's edges, the answer is today's ground.
                if inside(next) || edged {
                    assert!(
                        full_in(&truth, next),
                        "a hole by {child:?} towards {next:?}"
                    );
                }
            }
        }
    }
}

/// A region that panics in a builder is answered as refused, which the CPU then makes, and the
/// thread goes on. With no builder left the maker is gone.
#[test]
fn a_builder_panic_is_answered_and_no_builder_at_all_is_gone() {
    let planet = Arc::new(Planet::new(WorldMap::for_tests(crate::SEED)));
    let (ask, _) = plain_asks(&planet, 1).remove(0);
    let fill = cpu_fill(&planet, box_of(&ask, false), machine::threads());
    // A fill that does not hold the region's own bricks: making the families panics.
    let mut wrong = fill.clone();
    wrong.region.first[0] += 1000;
    let bad = RegionAsk {
        id: 7,
        ..ask.clone()
    };
    let good = RegionAsk { id: 8, ..ask };

    let shared = Arc::new(Shared {
        wanted: AtomicUsize::new(0),
        most_wanted: AtomicUsize::new(0),
        queued: Mutex::default(),
        builders: AtomicUsize::new(0),
        counters: Counters::default(),
        service: Mutex::default(),
        state: Mutex::default(),
        threads: Mutex::default(),
        stopping: Default::default(),
    });
    let (done, answers) = mpsc::channel();
    let (work, to_build) = mpsc::channel::<Work>();
    let (messages, _inbox) = mpsc::channel();
    let mut gpu = GpuMaker {
        messages,
        done: answers,
        shared: shared.clone(),
    };
    spawn_builder(Arc::new(Mutex::new(to_build)), done.clone(), shared.clone());
    let send = |ask: &RegionAsk, fill: &RegionFill| {
        queued(&shared).insert(ask.id);
        let sent = work.send(Work {
            planet: planet.clone(),
            ask: ask.clone(),
            fill: fill.clone(),
            asked: Instant::now(),
            filled: Instant::now(),
        });
        sent.expect("a builder");
    };
    let mut answer = || {
        let until = Instant::now() + Duration::from_secs(60);
        loop {
            match gpu.poll() {
                MakerPoll::NotYet => std::thread::sleep(Duration::from_millis(1)),
                other => return other,
            }
            assert!(Instant::now() < until, "no answer");
        }
    };
    send(&bad, &wrong);
    let refused = answer();
    assert!(
        matches!(&refused, MakerPoll::Done(d) if d.id == 7 && d.families.is_none()),
        "{refused:?}"
    );
    // A cancelled one is not built, and leaves nothing behind.
    let cancelled = RegionAsk {
        id: 9,
        ..good.clone()
    };
    queued(&shared).insert(9);
    queued(&shared).remove(&9);
    work.send(Work {
        planet: planet.clone(),
        ask: cancelled,
        fill: fill.clone(),
        asked: Instant::now(),
        filled: Instant::now(),
    })
    .expect("a builder");
    send(&good, &fill);
    let made = answer();
    assert!(
        matches!(&made, MakerPoll::Done(d) if d.id == 8 && d.families.is_some()),
        "{made:?}"
    );
    assert!(queued(&shared).is_empty());
    // The builder ends; the test still holds a sender of answers.
    drop(work);
    assert!(matches!(answer(), MakerPoll::Gone));
    drop(done);
}

#[test]
fn the_gpu_is_off_by_default_on_every_machine_until_the_third_merge() {
    let big = machine::Profile {
        threads: 64,
        memory: 128 * machine::GIB,
        video_memory: Some(24 * machine::GIB),
        ray_queries: true,
    };
    for profile in [machine::Profile::LOW_END, big, machine::profile()] {
        assert!(!default_for(&profile), "{profile:?}");
    }
    // The player can choose the GPU, and "Automatic" stays the processor.
    let of = |setting| decide(None, setting, GPU_CHOICE_READY, false).gpu;
    assert!(of(GroundChoice::Gpu) && !of(GroundChoice::Automatic));
}

#[test]
fn the_most_the_maker_holds_grows_with_the_machine_between_its_floor_and_its_ceiling() {
    let at = |threads, gib| {
        most_held(&machine::Profile {
            threads,
            memory: gib * machine::GIB,
            video_memory: None,
            ray_queries: true,
        })
    };
    assert_eq!(at(1, 0), 16);
    assert_eq!(most_held(&machine::Profile::LOW_END), 80);
    assert_eq!(at(8, 16), 192);
    assert_eq!(at(64, 128), 384);
}

#[test]
fn a_slow_gpu_is_given_little_and_a_fast_one_as_much_as_the_machine_allows() {
    assert_eq!(held_for(0.1, 192), 1);
    assert_eq!(held_for(100.0, 192), 20);
    assert_eq!(held_for(10_000.0, 192), 192);
}

#[test]
fn the_rate_is_of_the_time_the_gpu_had_regions() {
    let mut rate = Rate::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(rate.note(at(0), 0, true), None);
    // 10 regions in 100 ms, then 10 s with none, then 30 in 100 ms.
    assert_eq!(rate.note(at(100), 10, false), Some(100.0));
    assert_eq!(rate.note(at(10_100), 0, true), None);
    assert_eq!(rate.note(at(10_200), 30, false), Some(200.0));
}

#[test]
fn the_command_line_wins_over_the_setting_and_automatic_follows_the_default() {
    use GroundChoice::{Automatic, Gpu, Processor};
    for setting in GroundChoice::ALL {
        for ready in [false, true] {
            for by_default in [false, true] {
                for switch in [false, true] {
                    let said = decide(Some(switch), setting, ready, by_default);
                    assert_eq!((said.gpu, said.why), (switch, Why::CommandLine));
                }
            }
        }
    }
    let of = |setting, ready, by_default| {
        let said = decide(None, setting, ready, by_default);
        (said.gpu, said.why)
    };
    for ready in [false, true] {
        for by_default in [false, true] {
            assert_eq!(
                of(Automatic, ready, by_default),
                (ready && by_default, Why::Default)
            );
            assert_eq!(of(Processor, ready, by_default), (false, Why::Setting));
        }
        // A saved "GPU" waits until the GPU can be chosen.
        let why = if ready { Why::Setting } else { Why::NotReady };
        assert_eq!(of(Gpu, ready, false), (ready, why));
    }
}

#[test]
fn the_panel_says_what_is_in_use_and_why() {
    let counts = RegionCounts {
        made_outside: 3120,
        made_here: 1_000_410,
        ..RegionCounts::default()
    };
    let on = |why| Decision { gpu: true, why };
    let off = |why| Decision { gpu: false, why };
    let said = |decision, maker: Option<MakerState>| status(decision, maker.as_ref(), counts);
    assert_eq!(said(off(Why::Default), None), "Processor");
    assert_eq!(said(off(Why::Setting), None), "Processor");
    assert_eq!(
        said(off(Why::NotReady), None),
        "Processor: GPU ground is not ready yet"
    );
    assert_eq!(
        said(off(Why::CommandLine), None),
        "Processor (set on the command line, which wins)"
    );
    assert_eq!(
        said(on(Why::Setting), Some(MakerState::Starting)),
        "Processor, while the GPU starts"
    );
    assert_eq!(
        said(
            on(Why::Setting),
            Some(MakerState::Unsupported("too small".into()))
        ),
        "Processor: this GPU has no suitable support (too small)"
    );
    assert_eq!(
        said(
            on(Why::Setting),
            Some(MakerState::Stopped("a batch timed out".into()))
        ),
        "Processor: the GPU stopped working (a batch timed out)"
    );
    assert_eq!(
        said(on(Why::Setting), Some(MakerState::Running)),
        "GPU, 3,120 regions; processor, 1,000,410 (sea, water, caves and far ground)"
    );
    let lost = RegionCounts { lost: 1, ..counts };
    assert_eq!(
        status(on(Why::Setting), Some(&MakerState::Running), lost),
        "Processor: the GPU stopped working"
    );
}

/// Waits, off no frame, until the maker has its device or has given it up.
pub(super) fn settled(handle: &Handle) -> MakerState {
    let began = Instant::now();
    loop {
        let state = handle.state();
        if state != MakerState::Starting {
            return state;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "never settled");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Nothing of the maker is left: neither its threads nor the fill and its device.
pub(super) fn assert_gone(shared: &Shared) {
    assert!(shared.threads.lock().unwrap().is_empty());
    assert!(shared.service().is_none());
}

#[test]
fn without_a_gpu_for_it_the_maker_says_why_and_asks_for_nothing() {
    let planet = Planet::new(WorldMap::for_tests(crate::SEED));
    type Device = fn() -> Result<render::SideDevice, String>;
    let cases: [(Device, &str); 2] = [
        (|| Err("no suitable GPU".to_string()), "no suitable GPU"),
        (|| panic!("a driver fault"), "its setup failed"),
    ];
    for (device, why) in cases {
        let (maker, handle) = maker();
        handle.start_in_background(device, planet.clone());
        assert_eq!(settled(&handle), MakerState::Unsupported(why.to_string()));
        assert_eq!(maker.wanted_in_flight(), 0);
        let shared = handle.shared.clone();
        drop(maker);
        handle.stop();
        assert_gone(&shared);
    }
}

/// The frame thread stops the maker: it must not wait for a setup that a driver holds up.
#[test]
fn stopping_the_maker_does_not_wait_for_a_slow_setup() {
    let planet = Planet::new(WorldMap::for_tests(crate::SEED));
    let (maker, handle) = maker();
    let (entered, in_setup) = std::sync::mpsc::channel();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let device = move || {
        let _ = entered.send(());
        let _ = held.recv();
        Err("no suitable GPU".to_string())
    };
    handle.start_in_background(device, planet);
    in_setup.recv().expect("the setup began");
    let shared = handle.shared.clone();
    drop(maker);
    // On a thread of its own, so that a stop that waits fails the test and does not hang it.
    let (stopped, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        handle.stop();
        let _ = stopped.send(());
    });
    let returned = done.recv_timeout(Duration::from_secs(60));
    drop(release);
    returned.expect("stop waited for the setup");
    assert_gone(&shared);
}

#[test]
fn a_maker_can_be_started_on_a_real_gpu_stopped_with_asks_in_flight_and_started_again() {
    let planet = Planet::new(WorldMap::for_tests(crate::SEED));
    let gpu = Offscreen::new(64, 36, &Scene::default()).expect("a GPU");
    let asks: Vec<RegionAsk> = plain_asks(&planet, 6).into_iter().map(|a| a.0).collect();
    // On, off, and on again, as the player may set it.
    for turn in 0..2 {
        let (mut maker, handle) = maker();
        let device = gpu.side_device().expect("a second device");
        handle.start_in_background(move || Ok(device), planet.clone());
        assert_eq!(settled(&handle), MakerState::Running, "turn {turn}");
        assert!(maker.wanted_in_flight() > 0);
        maker.ask(asks.clone());
        let began = Instant::now();
        loop {
            match maker.poll() {
                MakerPoll::Done(done) => {
                    assert!(done.families.is_some(), "a plain region refused");
                    break;
                }
                MakerPoll::NotYet => std::thread::sleep(Duration::from_millis(1)),
                MakerPoll::Gone => panic!("the maker is gone"),
            }
            assert!(began.elapsed() < Duration::from_secs(60), "no answer");
        }
        // The rest is in flight, or waits to be asked for.
        maker.ask(asks.clone());
        let shared = handle.shared.clone();
        drop(maker);
        handle.stop();
        assert_gone(&shared);
    }
}

#[test]
fn changing_from_the_gpu_to_the_cpu_and_back_leaves_no_hole_and_nothing_of_the_gpu_behind() {
    let planet = Planet::new(WorldMap::for_tests(crate::SEED));
    let gpu = Offscreen::new(64, 36, &Scene::default()).expect("a GPU");
    let spawn = planet.spawn();
    let bands = Bands::with_d0(4096.0);
    let keys: Vec<(usize, BrickCoord)> = plain_asks(&planet, 2)
        .iter()
        .flat_map(|(ask, _)| ask.families.iter().map(|f| (1, f.parent)))
        .collect();
    let source = Arc::new(PlanetSource::new(planet.clone()));
    // Each load is a loader of its own, as after a change of the setting.
    let load = |with_gpu: bool| {
        let mut loader = Loader::stepped(source.clone(), spawn, bands);
        loader.set_region_jobs(true);
        let handle = with_gpu.then(|| {
            let (maker, handle) = maker();
            let device = gpu.side_device().expect("a second device");
            handle.start_in_background(move || Ok(device), planet.clone());
            assert_eq!(settled(&handle), MakerState::Running);
            loader.set_maker(Box::new(maker));
            handle
        });
        loader.request(&BrickStore::new(), keys.iter().copied(), spawn);
        let mut came = std::collections::BTreeMap::new();
        let began = Instant::now();
        while loader.pending() > 0 {
            assert!(
                began.elapsed() < Duration::from_secs(120),
                "{} never came",
                loader.pending()
            );
            loader.sync(spawn, bands);
            // The CPU takes no work until the GPU has made a region.
            if !with_gpu || loader.region_counts().made_outside > 0 {
                loader.step(32);
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
            for arrival in loader.receive(usize::MAX) {
                match arrival {
                    Arrival::Children { key, bricks, .. } => {
                        let bricks: Vec<_> = bricks.into_iter().map(|(c, b, _)| (c, b)).collect();
                        assert!(came.insert(key, bricks).is_none(), "{key:?} came twice");
                    }
                    _ => panic!("only children were asked for"),
                }
            }
        }
        let made_outside = loader.region_counts().made_outside;
        drop(loader);
        if let Some(handle) = handle {
            let shared = handle.shared.clone();
            handle.stop();
            assert_gone(&shared);
        }
        (came, made_outside)
    };
    let (cpu, _) = load(false);
    assert_eq!(cpu.len(), keys.len());
    let (first, made) = load(true);
    assert!(made > 0, "the GPU made nothing");
    assert_eq!(first.len(), keys.len(), "a hole");
    let (back, made) = load(false);
    assert_eq!(made, 0);
    assert!(back == cpu, "ground of the GPU was left");
    let (again, made) = load(true);
    assert!(made > 0);
    assert_eq!(again.len(), keys.len(), "a hole");
}

#[test]
fn the_report_gives_the_most_the_maker_wanted_to_hold_and_not_the_last() {
    let (maker, handle) = maker();
    for regions in [PROBE, 40, 12, 0] {
        maker.shared.want(regions);
    }
    assert_eq!(maker.wanted_in_flight(), 0);
    let line = &handle.report("spawn")[0];
    assert!(line.contains("most at once 40,"), "{line}");
    drop(maker);
    handle.stop();
}

#[test]
fn what_is_made_ahead_is_made_before_anyone_waits_for_it() {
    let (began, seen) = mpsc::channel();
    let ahead = made_ahead(move || {
        began.send(()).expect("the test listens");
        Ok(7)
    });
    seen.recv_timeout(std::time::Duration::from_secs(10))
        .expect("made with nobody waiting");
    assert_eq!(ahead.wait(), Ok(7));

    let none = made_ahead::<u8>(|| Err("no GPU".to_string()));
    assert_eq!(none.wait(), Err("no GPU".to_string()));
    let failed = made_ahead::<u8>(|| panic!("a driver's panic"));
    assert_eq!(failed.wait(), Err("its setup failed".to_string()));
}
