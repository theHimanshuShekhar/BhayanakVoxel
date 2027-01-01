use std::sync::Arc;

use brick_store::{BrickCoord, FamilyAsk, MakerPoll, Region, RegionAsk, RegionMaker};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::WorldMap;
use render::fill::{FillService, RegionFill, Side, cpu_fill, cpu_fill_edged};
use render::{Offscreen, Scene};

use super::super::{Arrival, Bands, BrickStore, Loader};
use super::*;

/// [`families`] of the whole ask, with no stop said.
fn all_families(
    planet: &Planet,
    ask: &RegionAsk,
    fill: &RegionFill,
    skin: bool,
    counters: &Counters,
) -> Vec<Family> {
    let stop = AtomicBool::new(false);
    families(planet, ask, fill, skin, counters, &stop).expect("no stop")
}

/// Points of the sea's surface east of the Spawn that have sea under them.
fn sea_points(planet: &Planet) -> impl Iterator<Item = [f64; 3]> {
    let sea = planet.sea_radius();
    let spawn = planet.spawn();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let flat = (up[0] * up[0] + up[1] * up[1]).sqrt();
    let east = [-up[1] / flat, up[0] / flat, 0.0];
    (1..200_000)
        .map(move |step| {
            let angle = f64::from(step) * 500.0 / sea;
            let through: [f64; 3] = std::array::from_fn(|a| up[a] + east[a] * angle);
            let long = through.iter().map(|c| c * c).sum::<f64>().sqrt();
            through.map(|c| c * sea / long)
        })
        .filter(|&at| planet.ground_height(at) < 0.0)
}

/// Plain regions round `ground`, the ones that hold ground, with whether the layer beside each is
/// plain too.
fn plain_asks(planet: &Planet, ground: [f64; 3], most: usize) -> Vec<(RegionAsk, bool)> {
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
    let mut asks = plain_asks(&planet, planet.spawn(), 6);
    assert!(!asks.is_empty(), "no plain region by the Spawn");
    // A sea point beside a river's mouth or a Cave has no plain region: take one that has.
    let wet = sea_points(&planet)
        .take(40)
        .map(|at| plain_asks(&planet, at, 6))
        .find(|wet| !wet.is_empty())
        .expect("a plain region by the sea");
    asks.extend(wet);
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
            let made = all_families(&planet, ask, &from_gpu, false, &counters);
            let again = all_families(&planet, ask, &from_cpu, false, &counters);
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
            planet.dress(0, child, &mut brick);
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

/// Directions to steep ground in a Biome with vines on `planet`, by its map alone, the Spawn,
/// and places spread over the whole globe for the wide regions of the coarse levels.
// The points only choose where to look: nothing of the ground follows from their last bit.
#[allow(clippy::disallowed_methods)]
fn steep_vined(planet: &Planet) -> Vec<[f64; 3]> {
    const POINTS: u32 = 400_000;
    let table = planet_gen::biomes::table();
    let points: Vec<u32> = (0..POINTS).collect();
    let found = machine::par_map(&points, 1000, machine::threads(), |&k| {
        let y = 1.0 - 2.0 * (f64::from(k) + 0.5) / f64::from(POINTS);
        let turn = f64::from(k) * 2.399_963_229_728_653;
        let across = (1.0 - y * y).sqrt();
        let up = [across * turn.cos(), y, across * turn.sin()];
        let point = up.map(|c| c * planet.sea_radius());
        let mut warp = Default::default();
        let map = planet.map();
        let (fields, blend) = map.fields_and_blend_sized(point, 1.0, &mut warp);
        let vines = blend.biomes.iter().zip(blend.weights);
        let vines = vines.fold(0.0, |all, (&b, w)| all + w * table.get(b).vines);
        (fields.elevation > 20.0 && blend.slope >= 0.6 && vines > 0.2).then_some(up)
    });
    let mut all = vec![planet.spawn().map(|c| c / planet.sea_radius())];
    all.extend(found.into_iter().flatten());
    all.extend((0..POINTS).step_by(1000).map(|k| {
        let y = 1.0 - 2.0 * (f64::from(k) + 0.5) / f64::from(POINTS);
        let turn = f64::from(k) * 2.399_963_229_728_653;
        let across = (1.0 - y * y).sqrt();
        [across * turn.cos(), y, across * turn.sin()]
    }));
    all
}

/// The families of `ask` as the processor makes them.
fn families_by_the_processor(source: &PlanetSource, ask: &RegionAsk) -> Vec<Family> {
    let level = ask.region.level + 1;
    (ask.families.iter())
        .map(|f| Family::make(source, level, f.parent, f.held))
        .collect()
}

/// One ask of each kind that the maker takes at `level` near `places`: without the vines' skin,
/// and with it. The region at the ground there, or beside it, whose fill holds ground; for the
/// second kind, one whose families hold skin.
fn asks_of_both_kinds(
    planet: &Planet,
    source: &PlanetSource,
    places: &[[f64; 3]],
    level: usize,
) -> [Option<RegionAsk>; 2] {
    let mut found = [None, None];
    let mut tried = std::collections::BTreeSet::new();
    for &up in places {
        let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = up.map(|c| c / length);
        let radius = planet.sea_radius() + planet.ground_height(up);
        let width = f64::from(64u32 << level);
        let at = up.map(|c| (c * radius / width).floor() as i32);
        let major = (0..3).fold(0, |a, b| if up[b].abs() > up[a].abs() { b } else { a });
        for (axis, step) in [(0, 0), (major, 1), (major, -1), ((major + 1) % 3, 1)] {
            let mut coord = at;
            coord[axis] += step;
            if !tried.insert(coord) {
                continue;
            }
            let ask = ask_of(level, coord);
            let Ok((skin, _)) = super::check(planet, &ask, false) else {
                continue;
            };
            let kind = usize::from(skin);
            let holds = || {
                if skin {
                    skin_in(&families_by_the_processor(source, &ask)) > 0
                } else {
                    cpu_fill(planet, box_of(&ask, false), machine::threads()).mixed() > 0
                }
            };
            if found[kind].is_none() && holds() {
                found[kind] = Some(ask);
            }
        }
        if found.iter().all(Option::is_some) {
            break;
        }
    }
    found
}

/// Asks that the maker takes at `level` over the sea: one whose fill holds water, one the sea's
/// ice, one a reef, and one on a Mangrove coast.
fn sea_asks(planet: &Planet, level: usize) -> Vec<RegionAsk> {
    const POINTS: u32 = 40_000;
    let table = planet_gen::biomes::table();
    let mangroves = table.find("Mangrove coast").expect("a row");
    use planet_gen::fill::{Filled, ICE, REEF, WATER};
    let holds = |ask: &RegionAsk, material: u16| {
        let fill = cpu_fill(planet, box_of(ask, false), machine::threads());
        (0..fill.len()).any(|b| match fill.filled(b) {
            Filled::Air => false,
            Filled::Solid(m) => m == material,
            Filled::Mixed(voxels) => voxels.contains(&material),
        })
    };
    let width = f64::from(64u32 << level);
    // Kind by kind: the water's, the ice's, the reef's, the mangroves'.
    let mut found: [Option<RegionAsk>; 4] = [None, None, None, None];
    let mut left = [200_u32; 4];
    for k in 0..POINTS {
        if (0..4).all(|kind| found[kind].is_some() || left[kind] == 0) {
            break;
        }
        let y = 1.0 - 2.0 * (f64::from(k) + 0.5) / f64::from(POINTS);
        let turn = f64::from(k) * 2.399_963_229_728_653;
        let across = (1.0 - y * y).sqrt();
        let up = [across * turn.cos(), y, across * turn.sin()];
        let point = up.map(|c| c * planet.sea_radius());
        let height = planet.ground_height(up);
        let id = planet.biome_at(point, 1.0);
        let biome = table.get(id);
        let wanted = [
            (-160.0..-20.0).contains(&height),
            biome.sea_ice && height < -40.0,
            height < -10.0 && height > -f64::from(biome.reef_depth) + 10.0,
            id == mangroves && height.abs() < 20.0,
        ];
        for kind in 0..4 {
            if !wanted[kind] || found[kind].is_some() || left[kind] == 0 {
                continue;
            }
            left[kind] -= 1;
            // The water and the ice at sea level, the rest on the ground.
            let at = if kind < 2 { 0.0 } else { height };
            let radius = planet.sea_radius() + at;
            let coord = up.map(|c| (c * radius / width).floor() as i32);
            let ask = ask_of(level, coord);
            if super::check(planet, &ask, false).is_err() {
                continue;
            }
            let material = [Some(WATER), Some(ICE), Some(REEF), None][kind];
            if material.is_none_or(|m| holds(&ask, m)) {
                found[kind] = Some(ask);
            }
        }
    }
    let names = ["water", "ice", "reef", "mangrove"];
    for (name, found) in names.iter().zip(&found) {
        println!("level {level}: {name} {}", found.is_some());
    }
    assert!(found[0].is_some(), "level {level}: no sea taken");
    assert!(found[1].is_some(), "level {level}: no sea ice taken");
    assert!(found[2].is_some(), "level {level}: no reef taken");
    found.into_iter().flatten().collect()
}

/// The ask of the whole region at `coord` of `level`.
fn ask_of(level: usize, coord: [i32; 3]) -> RegionAsk {
    RegionAsk {
        id: 0,
        region: Region {
            level,
            coord,
            shift: 3,
        },
        epoch: 0,
        urgency: 0,
        families: (0..64)
            .map(|i| FamilyAsk {
                parent: BrickCoord(std::array::from_fn(|a| {
                    coord[a] * 4 + [i % 4, i / 4 % 4, i / 16][a]
                })),
                held: 0,
            })
            .collect(),
    }
}

/// Voxels of the vines' skin in the bricks of `families`.
fn skin_in(families: &[Family]) -> usize {
    let bricks = families.iter().flat_map(|f| &f.bricks);
    bricks
        .map(|(_, brick, _)| {
            (0..512u32)
                .map(|i| [i % 8, i / 8 % 8, i / 64].map(|c| c as u8))
                .filter(|&at| brick.get(at) == Some(planet_gen::vines::CLIFF_VINE))
                .count()
        })
        .sum()
}

/// At every level that the maker takes, its families from the GPU's fill are the processor's,
/// with and without the vines' skin and over the sea, built on 1, 4 and all threads. At level 0 the fill proves
/// more bricks buried than the generator does, so the maker may leave out full bricks.
#[test]
fn the_maker_gives_the_processors_families_at_every_level_it_takes() {
    // A test Planet with steep ground in a Biome with vines.
    let planet = Arc::new(Planet::new(WorldMap::for_tests(3)));
    let gpu = Offscreen::new(64, 36, &Scene::default()).expect("a GPU");
    let (device, queue) = gpu.device_and_queue();
    let profile = machine::profile();
    let service = FillService::new(device, queue, planet.clone(), &profile, Side::Gpu);
    service.wait_until_settled();
    assert_eq!(service.stats().fallback, None);
    // The maker itself too: what it takes, and what it answers.
    let (mut maker, handle) = maker();
    let device = gpu.side_device().expect("a second device");
    let on = (*planet).clone();
    handle.start_in_background(move || Ok(device), on);
    assert_eq!(settled(&handle), MakerState::Running);
    let counters = Counters::default();
    let source = PlanetSource::new((*planet).clone());
    let places = steep_vined(&planet);
    let filled_levels = (0..).take_while(|&level| planet.fills(level)).count();
    assert!(filled_levels >= LEVELS_TAKEN, "{filled_levels}");
    for level in 0..LEVELS_TAKEN {
        let [bare, skinned] = asks_of_both_kinds(&planet, &source, &places, level);
        let mut work = Vec::new();
        for (ask, skin) in [(bare, false), (skinned, true)] {
            let Some(ask) = ask else { continue };
            let (laid, wider) = super::check(&planet, &ask, false).expect("taken");
            assert_eq!(laid, skin);
            let fill = filled(&service, &ask, wider);
            let truth = families_by_the_processor(&source, &ask);
            work.push((ask, fill, skin, truth));
        }
        let of_both_kinds = work.len();
        for ask in sea_asks(&planet, level) {
            let (skin, wider) = super::check(&planet, &ask, false).expect("taken");
            let fill = filled(&service, &ask, wider);
            let truth = families_by_the_processor(&source, &ask);
            work.push((ask, fill, skin, truth));
        }
        assert!(
            maker.takes(level),
            "level {level}: the maker does not take it"
        );
        let batch = (work.iter().enumerate())
            .map(|(id, (ask, ..))| RegionAsk {
                id: id as u64,
                ..ask.clone()
            })
            .collect();
        maker.ask(batch);
        let began = Instant::now();
        let mut answered = 0;
        while answered < work.len() {
            assert!(
                began.elapsed() < Duration::from_secs(300),
                "level {level}: no answer"
            );
            match maker.poll() {
                MakerPoll::Done(done) => {
                    let (_, _, skin, truth) = &work[done.id as usize];
                    let made = done.families.expect("made, not refused");
                    let said = format!("level {level}, skin {skin}, asked of the maker");
                    // The maker's answers are in any order, and its families too.
                    let mut made = made;
                    made.sort_by_key(|f| f.bricks.first().map(|b| b.0.0));
                    let mut truth = truth.clone();
                    truth.sort_by_key(|f| f.bricks.first().map(|b| b.0.0));
                    if level > 0 {
                        assert!(format!("{made:?}") == format!("{truth:?}"), "{said}");
                    }
                    answered += 1;
                }
                MakerPoll::NotYet => std::thread::sleep(Duration::from_millis(1)),
                MakerPoll::Gone => panic!("level {level}: the maker is gone"),
            }
        }
        let mut painted = 0;
        for threads in [1, 4, machine::threads()] {
            let made = machine::par_map(&work, 1, threads, |(ask, fill, skin, _)| {
                all_families(&planet, ask, fill, *skin, &counters)
            });
            for (made, (ask, _, skin, truth)) in made.iter().zip(&work) {
                let said = format!("level {level}, skin {skin}, {:?}", ask.region.coord);
                if level > 0 {
                    assert!(format!("{made:?}") == format!("{truth:?}"), "{said}");
                } else {
                    as_true_as(made, truth, &said);
                }
                if *skin {
                    painted = painted.max(skin_in(made));
                }
            }
        }
        assert!(!work.is_empty(), "level {level}: no region compared");
        println!(
            "level {level}: {} regions, {painted} Voxels of skin",
            work.len()
        );
        assert_eq!(
            of_both_kinds, 2,
            "level {level}: a kind of region is missing"
        );
        assert!(painted > 0, "level {level}: no skin compared");
    }
    // The levels from there up are the processor's, though the fill could make them.
    assert!(!maker.takes(LEVELS_TAKEN));
    let shared = handle.shared.clone();
    handle.stop();
    assert_gone(&shared);
}

/// `made` has every brick of `truth`, but for full ones, and the same water and Plants.
fn as_true_as(made: &[Family], truth: &[Family], said: &str) {
    assert_eq!(made.len(), truth.len());
    for (made, truth) in made.iter().zip(truth) {
        for (coord, brick, _) in &made.bricks {
            let theirs = truth.bricks.iter().find(|b| b.0 == *coord);
            assert!(
                theirs.is_some_and(|b| b.1 == *brick),
                "{said}: other bytes at {coord:?}"
            );
        }
        for (coord, brick, _) in &truth.bricks {
            if made.bricks.iter().any(|b| b.0 == *coord) {
                continue;
            }
            let full = (0..512u32)
                .map(|i| [i % 8, i / 8 % 8, i / 64].map(|c| c as u8))
                .all(|at| brick.get(at).is_some());
            assert!(full, "{said}: {coord:?} left out and not full");
        }
        assert_eq!(made.water, truth.water, "{said}");
        assert_eq!(made.plants, truth.plants, "{said}");
    }
}

/// A region that panics in a builder is answered as refused, which the CPU then makes, and the
/// thread goes on. With no builder left the maker is gone.
#[test]
fn a_builder_panic_is_answered_and_no_builder_at_all_is_gone() {
    let planet = Arc::new(Planet::new(WorldMap::for_tests(crate::SEED)));
    let (ask, _) = plain_asks(&planet, planet.spawn(), 1).remove(0);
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
        levels: AtomicUsize::new(0),
        most_wanted: AtomicUsize::new(0),
        waiting: Waiting::default(),
        builders: AtomicUsize::new(0),
        counters: Counters::default(),
        service: Mutex::default(),
        state: Mutex::default(),
        threads: Mutex::default(),
        stopping: Default::default(),
    });
    let (done, answers) = mpsc::channel();
    let (messages, _inbox) = mpsc::channel();
    let mut gpu = GpuMaker {
        messages,
        done: answers,
        shared: shared.clone(),
    };
    spawn_builder(done.clone(), shared.clone());
    let send = |ask: &RegionAsk, fill: &RegionFill| {
        shared.waiting.add(work_of(&planet, ask, fill));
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
    // One taken back before it waits is not built.
    assert!(shared.waiting.withdraw(9));
    send(
        &RegionAsk {
            id: 9,
            ..good.clone()
        },
        &fill,
    );
    send(&good, &fill);
    let made = answer();
    assert!(
        matches!(&made, MakerPoll::Done(d) if d.id == 8 && d.families.is_some()),
        "{made:?}"
    );
    assert!(shared.waiting.lock().waiting.is_empty());
    assert!(shared.waiting.lock().begun.is_empty());
    // The builder ends; the test still holds a sender of answers.
    shared.waiting.close();
    assert!(matches!(answer(), MakerPoll::Gone));
    drop(done);
}

/// A region that waits for a builder, as the dispatch thread gives it one.
fn work_of(planet: &Arc<Planet>, ask: &RegionAsk, fill: &RegionFill) -> Work {
    Work {
        planet: planet.clone(),
        ask: ask.clone(),
        fill: fill.clone(),
        skin: false,
        asked: Instant::now(),
        filled: Instant::now(),
    }
}

/// A plain region of coarse level `level` at the Spawn, with its fill.
fn coarse(planet: &Planet, level: usize) -> (RegionAsk, RegionFill) {
    let spawn = planet.spawn();
    let at = spawn.map(|c| (c / f64::from(64u32 << level)).floor() as i32);
    (0..125)
        .find_map(|step| {
            let offset = [step % 5 - 2, step / 5 % 5 - 2, step / 25 - 2];
            let coord: [i32; 3] = std::array::from_fn(|a| at[a] + offset[a]);
            let ask = RegionAsk {
                id: 0,
                region: Region {
                    level,
                    coord,
                    shift: 3,
                },
                epoch: 0,
                urgency: 0,
                families: (0..64)
                    .map(|i| FamilyAsk {
                        parent: BrickCoord(std::array::from_fn(|a| {
                            coord[a] * 4 + [i % 4, i / 4 % 4, i / 16][a]
                        })),
                        held: 0,
                    })
                    .collect(),
            };
            let box3 = box_of(&ask, false);
            planet.plain(box3).ok()?;
            let fill = cpu_fill(planet, box3, machine::threads());
            (fill.mixed() > 0).then_some((ask, fill))
        })
        .expect("a plain coarse region by the Spawn")
}

/// The builders take the most urgent region that waits, not the one that came first, and a worker
/// gets back none that a builder has taken up.
#[test]
fn builders_take_the_most_urgent_region_and_a_region_they_have_is_not_given_back() {
    let planet = Arc::new(Planet::new(WorldMap::for_tests(crate::SEED)));
    let (ask, fill) = coarse(&planet, 2);
    let waiting = Waiting::default();
    for (id, urgency) in [(0, 30), (1, 10), (2, 20), (3, 10), (4, 40)] {
        let ask = RegionAsk {
            id,
            urgency,
            ..ask.clone()
        };
        waiting.add(work_of(&planet, &ask, &fill));
    }
    let next = || waiting.next().map(|work| work.ask.id);
    assert_eq!(next(), Some(1));
    assert!(!waiting.withdraw(1), "a builder has it");
    assert!(waiting.withdraw(4), "it still waits");
    assert_eq!([next(), next(), next()], [Some(3), Some(2), Some(0)]);
    waiting.close();
    assert_eq!(next(), None);
}

/// A stop waits for no more than the family that each builder has in hand, and every region it
/// overtakes is answered, as one the processor makes. By count, not by time.
#[test]
fn a_stop_makes_at_most_the_family_in_hand_and_gives_every_region_back() {
    let planet = Arc::new(Planet::new(WorldMap::for_tests(crate::SEED)));
    let (ask, fill) = coarse(&planet, 2);
    let (mut maker, handle) = maker();
    let shared = handle.shared.clone();
    let builders = shared.builders.load(Ordering::Acquire);
    let regions = 8 * builders as u64;
    for id in 0..regions {
        let ask = RegionAsk { id, ..ask.clone() };
        shared.waiting.add(work_of(&planet, &ask, &fill));
    }
    let made = || shared.counters.families.load(Ordering::Relaxed);
    let began = Instant::now();
    while made() == 0 {
        assert!(began.elapsed() < Duration::from_secs(60), "none made");
        std::thread::sleep(Duration::from_millis(1));
    }
    // What [`Handle::stop`] says first, said here so that the count is of what comes after it.
    shared.stopping.store(true, Ordering::Release);
    let before = made();
    handle.stop();
    let after = made();
    assert!(
        after - before <= builders as u64,
        "{builders} builders made {} families after the stop",
        after - before
    );
    assert_gone(&shared);
    let mut answered = std::collections::BTreeMap::new();
    loop {
        match maker.poll() {
            MakerPoll::Done(done) => {
                let whole = done.families.map(|families| families.len());
                assert!(whole.is_none_or(|n| n == ask.families.len()), "{whole:?}");
                assert!(answered.insert(done.id, whole).is_none(), "answered twice");
            }
            MakerPoll::Gone => break,
            MakerPoll::NotYet => panic!("a stopped maker is gone"),
        }
    }
    assert_eq!(answered.len() as u64, regions, "a region was lost");
    assert!(answered.values().any(Option::is_none), "the stop came late");
}

/// A machine with no GPU that can do it is not in this rule: the maker finds that out
/// (`without_a_gpu_for_it_the_maker_says_why_and_asks_for_nothing`).
#[test]
fn the_gpu_makes_the_ground_by_default_on_every_machine_but_a_low_end_one() {
    use GroundChoice::{Automatic, Gpu, Processor};
    let machine = |threads, gib, video_gib: Option<u64>| machine::Profile {
        threads,
        memory: gib * machine::GIB,
        video_memory: video_gib.map(|gib| gib * machine::GIB),
        ray_queries: true,
    };
    let big = machine(64, 128, Some(24));
    // The class of a PC with a GPU built into its processor, and the least that is not low end.
    let dev_box = machine(12, 16, None);
    let least = machine(machine::Profile::LOW_END.threads + 1, 8, Some(4));
    let low_end = [machine::Profile::LOW_END, machine(2, 4, None)];
    let of = |switch, setting, profile: &machine::Profile| {
        let said = decide(switch, setting, GPU_CHOICE_READY, default_for(profile));
        (said.gpu, said.why)
    };
    for profile in [big, dev_box, least] {
        assert_eq!(of(None, Automatic, &profile), (true, Why::Default));
        // The player and the command line still have the last word.
        assert_eq!(of(None, Processor, &profile), (false, Why::Setting));
        for setting in GroundChoice::ALL {
            let off = of(Some(false), setting, &profile);
            assert_eq!(off, (false, Why::CommandLine));
        }
    }
    for profile in low_end {
        assert_eq!(of(None, Automatic, &profile), (false, Why::Default));
        // Not the default there, but theirs to choose.
        assert_eq!(of(None, Gpu, &profile), (true, Why::Setting));
        assert_eq!(
            of(Some(true), Automatic, &profile),
            (true, Why::CommandLine)
        );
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
    assert_eq!(held_for(0.1, None, 15, 192), 1);
    assert_eq!(held_for(100.0, None, 15, 192), 20);
    assert_eq!(held_for(10_000.0, None, 15, 192), 192);
}

#[test]
fn builders_slower_than_the_gpu_bound_what_is_held() {
    let ms = |ms| Some(Duration::from_millis(ms));
    // 15 builders finish 75 regions of 40 ms in the horizon.
    assert_eq!(held_for(10_000.0, ms(40), 15, 384), 75);
    // The GPU is the slower one: as before.
    assert_eq!(held_for(100.0, ms(40), 15, 384), 20);
    assert_eq!(held_for(0.1, ms(40), 15, 384), 1);
    // One each at least, and no more than the machine allows.
    assert_eq!(held_for(10_000.0, ms(1000), 15, 384), 15);
    assert_eq!(held_for(10_000.0, ms(1000), 3, 80), 3);
    assert_eq!(held_for(1e6, Some(Duration::from_micros(1)), 15, 384), 384);
}

#[test]
fn the_building_time_is_of_the_regions_built_lately() {
    let mut building = Building::default();
    let ms = |ms: u64| ms * 1_000_000;
    assert_eq!(building.note(14, ms(560), 15), None);
    assert_eq!(
        building.note(20, ms(800), 15),
        Some(Duration::from_millis(40))
    );
    // Not enough more yet; then 20 regions of 10 ms each.
    assert_eq!(
        building.note(25, ms(850), 15),
        Some(Duration::from_millis(40))
    );
    assert_eq!(
        building.note(40, ms(1000), 15),
        Some(Duration::from_millis(25))
    );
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
        "GPU, 3,120 regions; processor, 1,000,410 (rivers, lakes, caves and the farthest ground)"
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
    let asks: Vec<RegionAsk> = plain_asks(&planet, planet.spawn(), 6)
        .into_iter()
        .map(|a| a.0)
        .collect();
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
    let keys: Vec<(usize, BrickCoord)> = plain_asks(&planet, planet.spawn(), 2)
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
