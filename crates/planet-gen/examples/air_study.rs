//! Study (#562): why the load at the coast divides so much empty air. Not for `main`.
//!
//! `cargo run --release -p planet-gen --example air_study -- spawn|coast [time]`
//!
//! It walks the bricks within 100 m of the load measure's camera as the selection does: a brick is
//! split unless the source proves it air, or it is solid and sealed. It does this three times:
//! with `air_below` as it is ("now"), with the Formations' reach counted only where one of their
//! shapes comes to the brick ("forms"), and with Plants too counted only where one of their shapes
//! comes to it ("plants"). Then it builds every level 0 brick of the first walk, so the counts are
//! exact and every brick that a tighter walk leaves out is checked.

#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeMap, HashSet};
use std::time::Instant;

use brick_store::{BrickCoord, VOXELS_PER_METRE};
use planet_gen::planet::Planet;
use planet_gen::planet::levers::Levers;
use planet_gen::world_map::{SEA_LEVEL, WORLD_MAP_SIZE, WORLD_RADIUS, cache};

const SEED: u64 = 0xB4A7_A9AC;
const RADIUS: f64 = 100.0 * VOXELS_PER_METRE;
const TOP: usize = 8;
const PIECE: usize = 1024;

type Tally = BTreeMap<String, u64>;

fn add(into: &mut Tally, from: &Tally) {
    for (k, v) in from {
        *into.entry(k.clone()).or_default() += v;
    }
}

fn bump(tally: &mut Tally, key: String) {
    *tally.entry(key).or_default() += 1;
}

fn cpu_seconds() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `t` is a timespec that the call may write.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
}

fn length(p: [f64; 3]) -> f64 {
    p.iter().map(|c| c * c).sum::<f64>().sqrt()
}

/// As `render::lod::brick_distance`.
fn distance(camera: [f64; 3], level: usize, coord: BrickCoord) -> f64 {
    let size = (8u64 << level) as f64;
    let mut sum = 0.0;
    for (&at, &b) in camera.iter().zip(&coord.0) {
        let low = f64::from(b) * size;
        let outside = (low - at).max(at - (low + size)).max(0.0);
        sum += outside * outside;
    }
    sum.sqrt()
}

fn centre(level: usize, coord: BrickCoord) -> [f64; 3] {
    let size = (8u64 << level) as f64;
    coord.0.map(|c| (f64::from(c) + 0.5) * size)
}

/// A fixed hash of a brick, for samples that are the same every run.
fn mix(level: usize, coord: BrickCoord) -> u64 {
    let mut h = 0x9E37_79B9_7F4A_7C15u64 ^ level as u64;
    for c in coord.0 {
        h = (h ^ c as u64).wrapping_mul(0xD6E8_FEB8_6659_FD93);
        h ^= h >> 32;
    }
    h
}

/// The load measure's coast (`bins/client/src/bench/realtime.rs`).
fn coast_ground(planet: &Planet) -> [f64; 3] {
    let map = planet.map();
    let size = map.size();
    let mut coast = Vec::new();
    for face in 0..6 {
        for j in 1..size - 1 {
            for i in 1..size - 1 {
                if map.texel(face, i, j).elevation >= SEA_LEVEL
                    && [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                        .into_iter()
                        .any(|(a, b)| map.texel(face, a, b).elevation < SEA_LEVEL)
                {
                    coast.push((face, i, j));
                }
            }
        }
    }
    let (face, i, j) = coast[coast.len() / 2];
    let through = map.texel_direction(face, i, j);
    let up = through.map(|d| d / length(through));
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

struct Walk {
    /// The split bricks by level, 1 to `TOP`.
    split: Vec<Vec<BrickCoord>>,
    /// The test that did not prove the split bricks air, by level.
    clauses: Tally,
}

fn walk(planet: &Planet, camera: [f64; 3], tight: u8) -> Walk {
    let threads = machine::threads();
    let width = (8u64 << TOP) as f64;
    let low = camera.map(|c| ((c - RADIUS) / width).floor() as i32);
    let high = camera.map(|c| ((c + RADIUS) / width).floor() as i32);
    let mut candidates = Vec::new();
    for x in low[0]..=high[0] {
        for y in low[1]..=high[1] {
            for z in low[2]..=high[2] {
                let c = BrickCoord([x, y, z]);
                if distance(camera, TOP, c) < RADIUS {
                    candidates.push(c);
                }
            }
        }
    }
    let mut split = vec![Vec::new(); TOP + 1];
    let mut clauses = Tally::new();
    for level in (1..=TOP).rev() {
        let pieces = machine::par_pieces(candidates.len().div_ceil(PIECE), threads, |n| {
            let mut found = Vec::new();
            let mut tally = Tally::new();
            let of = &candidates[n * PIECE..((n + 1) * PIECE).min(candidates.len())];
            for &c in of {
                let (air, clause) = planet.study_air(level, c, tight);
                if tight == 0 && n % 16 == 0 {
                    assert_eq!(air, planet.air_below(level, c), "the copy of air_below");
                }
                if air {
                    continue;
                }
                let [x, y, z] = c.0;
                let sealed = planet.solid_below(level, c)
                    && [
                        [x - 1, y, z],
                        [x + 1, y, z],
                        [x, y - 1, z],
                        [x, y + 1, z],
                        [x, y, z - 1],
                        [x, y, z + 1],
                    ]
                    .into_iter()
                    .all(|n| planet.solid_below(level, BrickCoord(n)));
                if sealed {
                    continue;
                }
                bump(&mut tally, format!("L{level} {clause}"));
                found.push(c);
            }
            (found, tally)
        });
        candidates = Vec::new();
        for (found, tally) in pieces {
            add(&mut clauses, &tally);
            if level > 1 {
                candidates.extend(
                    found
                        .iter()
                        .flat_map(|c| c.children())
                        .filter(|&c| distance(camera, level - 1, c) < RADIUS),
                );
            }
            split[level].extend(found);
        }
    }
    Walk { split, clauses }
}

/// What stands under a point: the sea, a beach, a steep slope or other land; and the height of the
/// point over the ground there (over the sea's face where the ground is under it), in metres.
fn stands(planet: &Planet, point: [f64; 3]) -> (&'static str, f64) {
    let up = point.map(|c| c / length(point));
    let ground = planet.ground_height(up);
    let over = (length(point) - planet.sea_radius() - ground.max(0.0)) / VOXELS_PER_METRE;
    if ground < 0.0 {
        return ("sea", over);
    }
    // The ground 4 m to each side.
    let side = 4.0 * VOXELS_PER_METRE;
    let at = planet.sea_radius() + ground;
    let east = {
        let other = if up[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let cross = [
            up[1] * other[2] - up[2] * other[1],
            up[2] * other[0] - up[0] * other[2],
            up[0] * other[1] - up[1] * other[0],
        ];
        cross.map(|c| c / length(cross))
    };
    let north = [
        up[1] * east[2] - up[2] * east[1],
        up[2] * east[0] - up[0] * east[2],
        up[0] * east[1] - up[1] * east[0],
    ];
    let mut steep = 0.0f64;
    for way in [east, north] {
        let h = |sign: f64| {
            let p: [f64; 3] = std::array::from_fn(|a| up[a] * at + way[a] * sign * side);
            planet.ground_height(p.map(|c| c / length(p)))
        };
        steep = steep.max((h(1.0) - h(-1.0)).abs() / (2.0 * side));
    }
    if steep > 1.0 {
        ("cliff", over)
    } else if ground < 2.0 * VOXELS_PER_METRE {
        ("beach", over)
    } else {
        ("land", over)
    }
}

fn band(metres: f64) -> &'static str {
    match metres {
        m if m < 2.0 => "a: under 2 m",
        m if m < 8.0 => "b: 2-8 m",
        m if m < 26.0 => "c: 8-26 m",
        m if m < 64.0 => "d: 26-64 m",
        m if m < 135.0 => "e: 64-135 m",
        _ => "f: over 135 m",
    }
}

/// The Formation kinds that are allowed near the brick, and those with a shape that reaches it.
fn kinds(planet: &Planet, level: usize, coord: BrickCoord) -> (String, String) {
    let all = planet.study_kinds(level, coord);
    let allowed: Vec<String> = all
        .iter()
        .map(|(name, reach, _)| format!("{name} {:.0} m", reach / VOXELS_PER_METRE))
        .collect();
    let touching: Vec<&str> = all.iter().filter(|k| k.2 > 0).map(|k| k.0).collect();
    (allowed.join(" + "), touching.join(" + "))
}

fn print(title: &str, tally: &Tally) {
    println!("\n## {title}");
    for (k, v) in tally {
        println!("{v:>12}  {k}");
    }
}

/// The tighter tests where Formations stand: for places with a shape of each kind, random boxes
/// round it. Every box that a tighter test proves air and `air_below` does not must be air at its
/// own level and in every level 0 brick under it.
fn safety(planet: &Planet) {
    const PLACES: usize = 3;
    const BOXES: u64 = 6000;
    let map = planet.map();
    let size = map.size();
    let mut found: BTreeMap<&str, Vec<[f64; 3]>> = BTreeMap::new();
    // Land texels in a fixed order, far apart: the ground there and 25 m round it.
    let mut looked = 0;
    for n in 0..2_000_000u64 {
        let h = mix(0, BrickCoord([n as i32, 0, 0]));
        let (face, i, j) = (
            (h % 6) as usize,
            (h >> 8) as u32 % (size - 2) + 1,
            (h >> 32) as u32 % (size - 2) + 1,
        );
        if map.texel(face, i, j).elevation < SEA_LEVEL {
            continue;
        }
        looked += 1;
        if looked > 60_000 || (found.len() >= 4 && found.values().all(|v| v.len() >= PLACES)) {
            break;
        }
        let through = map.texel_direction(face, i, j);
        let up = through.map(|d| d / length(through));
        let radius = planet.sea_radius() + planet.ground_height(up) + 10.0 * VOXELS_PER_METRE;
        let point = up.map(|u| u * radius);
        let at = BrickCoord(point.map(|c| (c / 512.0).floor() as i32));
        for (name, _, shapes) in planet.study_kinds(6, at) {
            let of = found.entry(name).or_default();
            if shapes > 0 && of.len() < PLACES {
                of.push(point);
            }
        }
    }
    for (name, places) in &found {
        println!("\n## {name}: {} places", places.len());
        for (p, &point) in places.iter().enumerate() {
            let up = point.map(|c| c / length(point));
            let other = if up[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            let cross = |a: [f64; 3], b: [f64; 3]| {
                [
                    a[1] * b[2] - a[2] * b[1],
                    a[2] * b[0] - a[0] * b[2],
                    a[0] * b[1] - a[1] * b[0],
                ]
            };
            let east = cross(up, other);
            let east = east.map(|c| c / length(east));
            let north = cross(up, east);
            let tallies = machine::par_pieces(BOXES as usize, machine::threads(), |n| {
                let r = |k: i32| {
                    let h = mix(p, BrickCoord([n as i32, k, name.len() as i32]));
                    (h >> 11) as f64 / (1u64 << 53) as f64
                };
                let level = 1 + (r(0) * 3.0) as usize;
                let (x, y, z) = (
                    (r(1) - 0.5) * 120.0,
                    (r(2) - 0.5) * 120.0,
                    r(3) * 100.0 - 15.0,
                );
                let q: [f64; 3] = std::array::from_fn(|a| {
                    point[a] + (east[a] * x + north[a] * y + up[a] * z) * VOXELS_PER_METRE
                });
                let width = (8u64 << level) as f64;
                let coord = BrickCoord(q.map(|c| (c / width).floor() as i32));
                let mut tally = Tally::new();
                if planet.study_air(level, coord, 0).0 {
                    bump(&mut tally, "boxes that air_below proves".into());
                    return tally;
                }
                for (tight, variant) in [(1u8, "forms"), (2, "plants")] {
                    if !planet.study_air(level, coord, tight).0 {
                        continue;
                    }
                    bump(
                        &mut tally,
                        format!("{variant}: boxes proven that air_below does not"),
                    );
                    let low = coord.0.map(|c| f64::from(c) * width);
                    if planet.study_touched(0, low.map(|c| c - width), low.map(|c| c + 2.0 * width))
                    {
                        bump(
                            &mut tally,
                            format!("{variant}: of them, a shape within a box"),
                        );
                    }
                    if !planet.study_brick(level, coord).is_air() {
                        bump(&mut tally, format!("{variant}: WRONG at its own level"));
                    }
                    let side = 1i32 << level;
                    let full = (0..side * side * side).any(|i| {
                        let o = [i % side, i / side % side, i / side / side];
                        let c = BrickCoord(std::array::from_fn(|a| coord.0[a] * side + o[a]));
                        !planet.brick(c).is_air()
                    });
                    if full {
                        bump(&mut tally, format!("{variant}: WRONG at level 0"));
                    }
                }
                tally
            });
            let mut tally = Tally::new();
            tallies.iter().for_each(|t| add(&mut tally, t));
            print(&format!("{name}, place {p}"), &tally);
        }
    }
}

fn main() {
    let place = std::env::args().nth(1).expect("spawn or coast");
    let timing = std::env::args().nth(2).as_deref() == Some("time");
    let started = Instant::now();
    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        SEED,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    );
    let planet = Planet::new(loaded.map).with_levers(Levers::for_profile(&machine::profile()));
    if place == "safety" {
        safety(&planet);
        return;
    }
    let ground = match place.as_str() {
        "spawn" => planet.spawn(),
        "coast" => coast_ground(&planet),
        other => panic!("no place {other}"),
    };
    let up = ground.map(|c| c / length(ground));
    let camera: [f64; 3] = std::array::from_fn(|a| ground[a] + up[a] * 4.0 * VOXELS_PER_METRE);
    println!("# {place}, {} threads", machine::threads());

    if timing {
        // One thread, a fixed sample of the split bricks, the three tests in turn. CPU time of
        // the thread, so that another process on the machine does not stretch it.
        let now = walk(&planet, camera, 0);
        let sample: Vec<(usize, BrickCoord)> = (1..=TOP)
            .flat_map(|l| now.split[l].iter().map(move |&c| (l, c)))
            .filter(|&(l, c)| mix(l, c) % 64 == 0)
            .collect();
        for round in 0..2 {
            for tight in 0..3u8 {
                let t = cpu_seconds();
                let proven = sample
                    .iter()
                    .filter(|&&(l, c)| planet.study_air(l, c, tight).0)
                    .count();
                println!(
                    "round {round} variant {tight}: {:.2} us an ask, {proven} of {} proven",
                    (cpu_seconds() - t) * 1e6 / sample.len() as f64,
                    sample.len()
                );
            }
        }
        return;
    }

    let walks: Vec<Walk> = (0..3)
        .map(|tight| {
            let w = walk(&planet, camera, tight);
            println!(
                "walk {tight} done at {:.1} s",
                started.elapsed().as_secs_f64()
            );
            w
        })
        .collect();
    let now = &walks[0];

    println!("\n## split bricks by level: now, forms, plants");
    for level in 1..=TOP {
        println!(
            "L{level} {:>10} {:>10} {:>10}",
            walks[0].split[level].len(),
            walks[1].split[level].len(),
            walks[2].split[level].len()
        );
    }
    let sum = |w: &Walk| w.split.iter().map(Vec::len).sum::<usize>();
    println!(
        "all {:>10} {:>10} {:>10}",
        sum(&walks[0]),
        sum(&walks[1]),
        sum(&walks[2])
    );
    for (w, name) in walks.iter().zip(["now", "forms", "plants"]) {
        print(
            &format!("test that did not prove a split brick air, {name}"),
            &w.clauses,
        );
    }

    // The split bricks: what they stand over, how high, and the Formations near them.
    let sample: Vec<(usize, BrickCoord)> = (1..=TOP)
        .flat_map(|l| now.split[l].iter().map(move |&c| (l, c)))
        .filter(|&(l, c)| mix(l, c) % 64 == 0)
        .collect();
    let parents = machine::par_map(&sample, 64, machine::threads(), |&(level, c)| {
        let mut tally = Tally::new();
        if planet.study_brick(level, c).is_air() {
            let clause = planet.study_air(level, c, 0).1;
            let (under, over) = stands(&planet, centre(level, c));
            let low = if level > 5 { 6 } else { level };
            bump(
                &mut tally,
                format!("L{low} {clause} | over {under} | {}", band(over)),
            );
            if clause == "Formation reach" {
                let (allowed, touching) = kinds(&planet, level, c);
                bump(&mut tally, format!("kinds allowed: {allowed}"));
                bump(
                    &mut tally,
                    format!("kinds with a shape there: {touching:?}"),
                );
            }
        }
        tally
    });
    let mut parent_tally = Tally::new();
    parents.iter().for_each(|t| add(&mut parent_tally, t));
    print("split bricks that are air (1 in 64)", &parent_tally);

    // Every level 0 brick under the first walk.
    let kept: [HashSet<BrickCoord>; 2] =
        [1, 2].map(|v| walks[v].split[1].iter().copied().collect());
    let of = &now.split[1];
    let pieces = machine::par_pieces(of.len().div_ceil(256), machine::threads(), |n| {
        let mut tally = Tally::new();
        let (mut highest, mut lost) = (0.0f64, Vec::new());
        for &parent in &of[n * 256..((n + 1) * 256).min(of.len())] {
            let left_out = [0, 1].map(|v| !kept[v].contains(&parent));
            for c in parent.children() {
                let brick = planet.brick(c);
                let near = if distance(camera, 0, c) < RADIUS {
                    ""
                } else {
                    " (past 100 m)"
                };
                if brick.is_air() {
                    bump(&mut tally, format!("air{near}"));
                    for (out, name) in left_out.into_iter().zip(["forms", "plants"]) {
                        if out {
                            bump(&mut tally, format!("air{near}, not made with {name}"));
                        }
                    }
                    if mix(0, c) % 256 == 0 {
                        let (air, clause) = planet.study_air(0, c, 0);
                        let (tight_air, tight_clause) = planet.study_air(0, c, 2);
                        let (under, over) = stands(&planet, centre(0, c));
                        let clause = if air { "proven" } else { clause };
                        let tight_clause = if tight_air { "proven" } else { tight_clause };
                        bump(&mut tally, format!("sample clause: {clause}"));
                        bump(&mut tally, format!("sample plants clause: {tight_clause}"));
                        bump(&mut tally, format!("sample over {under} | {}", band(over)));
                    }
                } else {
                    let kind = if brick.is_uniform() {
                        "uniform"
                    } else {
                        "mixed"
                    };
                    bump(&mut tally, format!("{kind}{near}"));
                    let (_, over) = stands(&planet, centre(0, c));
                    highest = highest.max(over);
                    // A tighter walk may leave out only what is sealed in solid ground.
                    for (out, name) in left_out.into_iter().zip(["forms", "plants"]) {
                        if out {
                            let sealed = brick.is_full() && planet.solid_below(0, c);
                            bump(
                                &mut tally,
                                format!("{kind} not made with {name}, sealed {sealed}"),
                            );
                            if !sealed {
                                lost.push((c, over, name));
                            }
                        }
                    }
                }
            }
        }
        (tally, highest, lost)
    });
    let mut children = Tally::new();
    let (mut highest, mut lost) = (0.0f64, Vec::new());
    for (tally, high, l) in pieces {
        add(&mut children, &tally);
        highest = highest.max(high);
        lost.extend(l);
    }
    print("level 0 bricks under the split level 1 bricks", &children);
    println!("\nhighest brick that is not air, over the ground under it: {highest:.1} m");
    println!(
        "bricks with something in them that a tighter walk leaves out: {}",
        lost.len()
    );
    for (c, over, name) in lost.iter().take(10) {
        println!(
            "  {name}: {c:?} {over:.1} m over the ground, {:?}",
            kinds(&planet, 0, *c)
        );
    }

    // Coarse bricks: a brick that the tight test proves air must be built as air.
    for tight in [1u8, 2] {
        let mut wrong = 0usize;
        for level in 1..=TOP {
            let of = &now.split[level];
            let bad = machine::par_pieces(of.len().div_ceil(256), machine::threads(), |n| {
                of[n * 256..((n + 1) * 256).min(of.len())]
                    .iter()
                    .filter(|&&c| {
                        planet.study_air(level, c, tight).0
                            && !planet.study_air(level, c, 0).0
                            && mix(level, c) % 8 == 0
                            && !planet.study_brick(level, c).is_air()
                    })
                    .count()
            });
            wrong += bad.iter().sum::<usize>();
        }
        println!("coarse bricks (1 in 8) that variant {tight} calls air and that are not: {wrong}");
    }
    println!("done in {:.1} s", started.elapsed().as_secs_f64());
}
