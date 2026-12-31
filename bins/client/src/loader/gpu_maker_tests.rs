use std::sync::Arc;

use brick_store::{BrickCoord, FamilyAsk, Region, RegionAsk};
use planet_gen::planet::Planet;
use planet_gen::world_map::WorldMap;
use render::fill::{FillService, RegionFill, Side, cpu_fill, cpu_fill_edged};
use render::{Offscreen, Scene};

use super::*;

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
