use std::sync::Arc;

use brick_store::{BrickCoord, FamilyAsk, Region, RegionAsk};
use planet_gen::planet::Planet;
use planet_gen::world_map::WorldMap;
use render::fill::{FillService, RegionFill, Side, cpu_fill, cpu_fill_edged};
use render::{Offscreen, Scene};

use super::*;

/// Plain regions round the ground at the Spawn, the ones that hold ground, with whether the layer
/// beside each is plain too.
fn plain_asks(planet: &Planet, most: usize) -> Vec<(RegionAsk, bool)> {
    let ground = planet.spawn();
    let at = ground.map(|c| (c / 64.0).floor() as i32);
    let maker = planet_gen::heights::HeightMaker::new(planet.map());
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
        if cpu_fill(planet, &maker, box_of(&ask, false), machine::threads()).mixed() == 0 {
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
    let mut asked = if wider {
        service.ask_edged(&region)
    } else {
        service.ask(&region)
    };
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
    let maker = planet_gen::heights::HeightMaker::new(planet.map());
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
                cpu_fill_edged(&planet, &maker, box3, machine::threads())
            } else {
                cpu_fill(&planet, &maker, box3, machine::threads())
            };
            assert!(from_gpu == from_cpu, "the fills differ: {box3:?}");
            let made = families(&planet, ask, &from_gpu, &counters);
            let again = families(&planet, ask, &from_cpu, &counters);
            assert!(
                format!("{made:?}") == format!("{again:?}"),
                "the families differ: {box3:?}"
            );
            check(&planet, ask, &made, &maker, edged);
        }
    }
    let stats = service.stats();
    assert!(stats.gpu_regions > 0 && stats.cpu_regions == 0, "{stats:?}");
}

/// No answer claims solid or air for a brick whose filled contents are not, and no brick that
/// could be seen is left out.
fn check(
    planet: &Planet,
    ask: &RegionAsk,
    made: &[Family],
    maker: &planet_gen::heights::HeightMaker<'_>,
    edged: bool,
) {
    // The truth: every brick of the wider box, filled in full.
    let truth = cpu_fill(planet, maker, box_of(ask, true), machine::threads());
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
    let maker = planet_gen::heights::HeightMaker::new(planet.map());
    let (ask, _) = plain_asks(&planet, 1).remove(0);
    let fill = cpu_fill(&planet, &maker, box_of(&ask, false), machine::threads());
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
        queued: Mutex::default(),
        builders: AtomicUsize::new(0),
        counters: Counters::default(),
        service: OnceLock::new(),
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
