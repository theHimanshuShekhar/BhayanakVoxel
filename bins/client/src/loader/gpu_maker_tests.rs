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
    assert!(asks.iter().any(|a| a.1), "no region with plain edges by the Spawn");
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
        for (i, next) in brick_store::BesideAnswers::bricks(family.parent)
            .into_iter()
            .enumerate()
        {
            if family.beside.solid(i) && (inside(next) || edged) {
                assert!(full_in(&truth, next), "not solid beside: {next:?}");
            }
        }
    }
}

const ASKS: [&str; 7] = [
    "brick",
    "solid_below",
    "air_below",
    "water_in_reach",
    "clear_water",
    "see_through",
    "water",
];

/// Times every question a source is asked.
#[derive(Debug)]
struct Timed<'a, S> {
    source: &'a S,
    ns: [AtomicU64; 7],
    calls: [AtomicU64; 7],
}

impl<S> Timed<'_, S> {
    fn time<T>(&self, i: usize, ask: impl FnOnce() -> T) -> T {
        let at = std::time::Instant::now();
        let answer = ask();
        self.ns[i].fetch_add(at.elapsed().as_nanos() as u64, Ordering::Relaxed);
        self.calls[i].fetch_add(1, Ordering::Relaxed);
        answer
    }
}

impl<S: BrickSource> BrickSource for Timed<'_, S> {
    fn brick(&self, l: usize, c: BrickCoord) -> Brick {
        self.time(0, || self.source.brick(l, c))
    }
    fn solid_below(&self, l: usize, c: BrickCoord) -> bool {
        self.time(1, || self.source.solid_below(l, c))
    }
    fn air_below(&self, l: usize, c: BrickCoord) -> bool {
        self.time(2, || self.source.air_below(l, c))
    }
    fn water_in_reach(&self, l: usize, c: BrickCoord) -> bool {
        self.time(3, || self.source.water_in_reach(l, c))
    }
    fn clear_water(&self, l: usize, c: BrickCoord) -> bool {
        self.time(4, || self.source.clear_water(l, c))
    }
    fn see_through(&self, l: usize, c: BrickCoord) -> bool {
        self.time(5, || self.source.see_through(l, c))
    }
    fn water(&self, l: usize, c: BrickCoord, b: &Brick) -> Option<brick_store::WaterEntry> {
        self.time(6, || self.source.water(l, c, b))
    }
    fn two_pass(&self, l: usize) -> bool {
        self.source.two_pass(l)
    }
    fn ground_brick(&self, l: usize, c: BrickCoord) -> Brick {
        self.source.ground_brick(l, c)
    }
    fn plant_brick(&self, l: usize, c: BrickCoord) -> Brick {
        self.source.plant_brick(l, c)
    }
    fn has_plants(&self, l: usize, c: BrickCoord, ground: &Brick) -> bool {
        self.source.has_plants(l, c, ground)
    }
    fn builds_to_find_air(&self) -> bool {
        self.source.builds_to_find_air()
    }
}

/// The `most` plain regions nearest the ground at `at`, every family asked.
fn nearest_plain(planet: &Planet, at: [f64; 3], most: usize) -> Vec<RegionAsk> {
    let home = at.map(|c| (c / 64.0).floor() as i32);
    let mut offsets: Vec<[i32; 3]> = (0..21 * 21 * 21)
        .map(|i| [i % 21 - 10, i / 21 % 21 - 10, i / 441 - 10])
        .collect();
    offsets.sort_by_key(|o| (o.iter().map(|c| c * c).sum::<i32>(), *o));
    let mut found = Vec::new();
    for offset in offsets {
        let region = Region {
            level: 0,
            coord: std::array::from_fn(|a| home[a] + offset[a]),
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
        if planet.plain(box_of(&ask, false)).is_ok() {
            found.push(ask);
            if found.len() == most {
                break;
            }
        }
    }
    found
}

/// A measurement, not a check: one thread makes the same plain regions' families from the CPU's
/// usual source and from filled ground, on the full-size world, and splits the time. Which path
/// goes first alternates.
#[test]
#[ignore = "a timing, for the #562 trial"]
fn how_much_cpu_time_a_filled_region_saves() {
    use planet_gen::planet::{PlanetSource, split};
    let planet = Arc::new(
        Planet::new(crate::world_map().0)
            .with_water_reach(crate::reach_metres(crate::game_tier()))
            .with_levers(planet_gen::planet::levers::Levers::for_profile(&machine::profile())),
    );
    let maker = planet_gen::heights::HeightMaker::new(planet.map());
    let source = PlanetSource::new((*planet).clone());
    let places = [
        ("spawn", planet.spawn()),
        ("coast", crate::bench::realtime::coast_ground(&planet)),
    ];
    for (place, at) in places {
        let asks = nearest_plain(&planet, at, 80);
        let counters = Counters::default();
        let timed = |i: usize, ns: &mut [u64; 7], calls: &mut [u64; 7], t: &[AtomicU64; 7], n: &[AtomicU64; 7]| {
            ns[i] += t[i].load(Ordering::Relaxed);
            calls[i] += n[i].load(Ordering::Relaxed);
        };
        let mut total = [0u64; 2];
        let mut ns = [[0u64; 7]; 2];
        let mut calls = [[0u64; 7]; 2];
        let mut parts = [vec![(0u64, 0u64); split::NAMES.len()], vec![(0u64, 0u64); split::NAMES.len()]];
        let (mut boxes, mut mixed) = (0u64, 0);
        for (i, ask) in asks.iter().enumerate() {
            let started = std::time::Instant::now();
            // With the edge layer, where the wider box is plain, as the game's maker does.
            let edged = planet.plain(box_of(ask, true)).is_ok();
            let fill = if edged {
                cpu_fill_edged(&planet, &maker, box_of(ask, edged), 1)
            } else {
                cpu_fill(&planet, &maker, box_of(ask, edged), 1)
            };
            boxes += started.elapsed().as_nanos() as u64;
            mixed += usize::from(edged);
            split::take();
            for turn in 0..2 {
                let path = (i + turn) % 2;
                let fill_source = FillSource {
                    planet: &planet,
                    fill: &fill,
                    core: box_of(ask, false).first,
                    side: box_of(ask, false).bricks as i32,
                    counters: &counters,
                };
                let a = Timed { source: &source, ns: Default::default(), calls: Default::default() };
                let b = Timed { source: &fill_source, ns: Default::default(), calls: Default::default() };
                let started = std::time::Instant::now();
                for family in &ask.families {
                    if path == 0 {
                        std::hint::black_box(Family::make(&a, 1, family.parent, family.held));
                    } else {
                        std::hint::black_box(Family::make(&b, 1, family.parent, family.held));
                    }
                }
                total[path] += started.elapsed().as_nanos() as u64;
                let (t, n) = if path == 0 { (&a.ns, &a.calls) } else { (&b.ns, &b.calls) };
                for k in 0..7 {
                    timed(k, &mut ns[path], &mut calls[path], t, n);
                }
                for (sum, (_, t, n)) in parts[path].iter_mut().zip(split::take()) {
                    sum.0 += t;
                    sum.1 += n;
                }
            }
        }
        let regions = asks.len() as f64;
        eprintln!(
            "SPLIT {place}: {} regions of 64 families, {:.2} of them with edges, cpu_fill itself {:.2} ms a region on 1 thread",
            asks.len(),
            mixed as f64 / regions,
            boxes as f64 / 1e6 / regions
        );
        for (path, name) in ["CPU source", "filled ground"].iter().enumerate() {
            eprintln!("SPLIT {place} {name}: {:.2} ms a region", total[path] as f64 / 1e6 / regions);
            for k in 0..7 {
                eprintln!(
                    "SPLIT {place} {name}:   asked {:<16} {:8.3} ms a region, {:9.1} calls",
                    ASKS[k],
                    ns[path][k] as f64 / 1e6 / regions,
                    calls[path][k] as f64 / regions
                );
            }
            for (part, (t, n)) in split::NAMES.iter().zip(&parts[path]) {
                eprintln!(
                    "SPLIT {place} {name}:   part  {part:<20} {:8.3} ms a region, {:9.1} calls",
                    *t as f64 / 1e6 / regions,
                    *n as f64 / regions
                );
            }
        }
    }
}
