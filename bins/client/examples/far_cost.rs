//! Throwaway (#787): what each level of the far view costs to make, and by kind of work.
//!
//! `cargo run --release -p client --example far_cost -- [OPTIONS]`
//!
//! * `--max-seconds S` (default 900): rounds are added while the next one fits. The first round
//!   always runs whole.
//! * `--rounds N`: exactly N rounds instead. The counts of a run are then the same on any machine
//!   and at any number of threads; the times are not.
//! * `--columns K` (default 8): columns sampled per place, level and round.
//! * `--threads N` (default: the machine's).
//! * `--out PATH` (default `far-cost.csv`): every level of every setting. Rewritten after each
//!   round, so a run that is stopped keeps the last whole round.
//!
//! **What is counted.** A camera stands still 2 m over each place. The loader makes the eight
//! children of a brick (a "family") where the bands split it: nearer than its level is used from,
//! and not hidden by the horizon. This counts those families with the loader's own maker
//! (`Family::make`, and the Plant pass of the two-pass levels).
//!
//! **The sample.** For each parent level, points spread evenly over the disc that the level
//! reaches (a fixed low-discrepancy sequence, so each round adds to the rounds before). Each point
//! picks the column of parent bricks over it, along the cube axis nearest to up, from 150 m over
//! the ground down to the first buried brick. The column is weighted by the number of columns that
//! it stands for.

use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;
use std::time::Instant;

use brick_store::{BrickCoord, BrickSource, Family, VOXELS_PER_METRE};
use planet_gen::parts::{self, PARTS, Part};
use planet_gen::planet::levers::Levers;
use planet_gen::planet::{PLANT_LEVELS_FLOOR, Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_RADIUS, WorldMap, cache};
use render::lod::{Bands, Horizon, Reach, brick_distance};

const SEED: u64 = 0xB4A7_A9AC;
const MAP_SIZE: u32 = 2048;
/// The highest parent level: its children are level 12, the last below the Guard's levels.
const TOP: usize = 13;
/// What "past 100 m" is: the parent brick's middle is further than this from the camera.
const PAST: f64 = 100.0 * VOXELS_PER_METRE;
/// The height over the ground that a column is walked from.
const HEADROOM: f64 = 150.0 * VOXELS_PER_METRE;

/// (name, bias within 100 m, bias past it). The first is today's on the 4090 and draws the most:
/// every other setting's bricks are among its bricks.
const SETTINGS: [(&str, f64, f64); 5] = [
    ("0.8", 0.8, 0.8),
    ("1", 1.0, 1.0),
    ("2", 2.0, 2.0),
    ("two-2", 0.8, 2.0),
    ("two-3", 0.8, 3.0),
];

/// Of one level and setting, weighted to the whole disc; `[all, past 100 m]`.
#[derive(Clone, Copy, Default)]
struct Tally {
    made: [f64; 2],
    kept: [f64; 2],
    /// Seconds by [`Part`].
    time: [[f64; 2]; PARTS],
}

impl Tally {
    fn add(&mut self, other: &Tally, weight: f64) {
        for side in 0..2 {
            self.made[side] += other.made[side] * weight;
            self.kept[side] += other.kept[side] * weight;
            for part in 0..PARTS {
                self.time[part][side] += other.time[part][side] * weight;
            }
        }
    }

    fn seconds(&self, side: usize) -> f64 {
        self.time.iter().map(|t| t[side]).sum()
    }

    /// The time that a surface skin would remove: plain ground and the proofs.
    fn skin(&self, side: usize) -> f64 {
        self.time[Part::Ground as usize][side] + self.time[Part::Proof as usize][side]
    }
}

type Column = [Tally; SETTINGS.len()];

struct Source {
    name: &'static str,
    planet: Planet,
    source: PlanetSource,
}

struct Camera {
    name: &'static str,
    at: [f64; 3],
}

fn bands(near: f64, far: f64) -> Bands {
    Bands::standard(near).coarser_past(PAST, (far / near).max(1.0))
}

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = length(v);
    v.map(|c| c / n)
}

/// The land texel in the middle (in the map's order) of those that `wanted` takes.
fn middle(map: &WorldMap, wanted: impl Fn(usize, u32, u32) -> bool) -> (usize, u32, u32) {
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(face, i, j);
                if t.elevation >= SEA_LEVEL
                    && t.drainage < 100
                    && t.lake == NO_LAKE
                    && wanted(face, i, j)
                {
                    found.push((face, i, j));
                }
            }
        }
    }
    *found.get(found.len() / 2).expect("the map has such land")
}

fn cameras(planet: &Planet) -> Vec<Camera> {
    let map = planet.map();
    let sea = planet.sea_radius();
    // 2 m over the ground, or over the sea where that is higher.
    let eye = |d: [f64; 3]| {
        let d = unit(d);
        let ground = planet.ground_height(d.map(|c| c * sea)).max(0.0);
        d.map(|c| c * (sea + ground + 2.0 * VOXELS_PER_METRE))
    };
    let at_texel = |(face, i, j)| eye(map.texel_direction(face, i, j));
    let biome = |name: &str| {
        let id = planet_gen::biomes::table().find(name).expect("a Biome");
        at_texel(middle(map, |f, i, j| map.texel(f, i, j).biome == id))
    };
    let size = map.size();
    let coast = middle(map, |f, i, j| {
        i > 0
            && j > 0
            && i + 1 < size
            && j + 1 < size
            && [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                .into_iter()
                .any(|(a, b)| map.texel(f, a, b).elevation < SEA_LEVEL)
    });
    let grove = planet.groves().first().expect("the map has a grove").up;
    vec![
        Camera {
            name: "spawn",
            at: eye(planet.spawn()),
        },
        Camera {
            name: "grove",
            at: eye(grove),
        },
        Camera {
            name: "forest",
            at: biome("Temperate forest"),
        },
        Camera {
            name: "open",
            at: biome("Meadow"),
        },
        Camera {
            name: "coast",
            at: at_texel(coast),
        },
    ]
}

/// The parent brick `coord` of `level`, if the loader would split it for some setting: its family,
/// added to `out`.
fn family(
    source: &PlanetSource,
    camera: [f64; 3],
    level: usize,
    coord: BrickCoord,
    splits: &[bool; SETTINGS.len()],
    out: &mut Column,
) {
    let present = if source.two_pass(level) {
        let ground = source.ground_brick(level, coord);
        !ground.is_air() || source.has_plants(level, coord, &ground)
    } else {
        !source.air_below(level, coord) && !source.brick(level, coord).is_air()
    };
    if !present {
        return;
    }
    let width = f64::from(8u32 << level);
    let centre: [f64; 3] = std::array::from_fn(|a| (f64::from(coord.0[a]) + 0.5) * width);
    let past = length(std::array::from_fn(|a| centre[a] - camera[a])) > PAST;
    // What the presence checks took is not the loader's.
    parts::take();
    let family = {
        let _part = parts::scope(Part::Rest);
        Family::make(source, level, coord, 0)
    };
    let mut kept = family.bricks.len();
    let mut made = family.generated;
    for &child in &family.plants {
        let brick = {
            let _part = parts::whole(Part::Plants);
            source.plant_brick(level - 1, child)
        };
        made += 1;
        if !brick.is_air() && !family.bricks.iter().any(|(c, ..)| *c == child) {
            kept += 1;
        }
    }
    let time = parts::take();
    for (tally, _) in out.iter_mut().zip(splits).filter(|(_, split)| **split) {
        for side in [Some(0), past.then_some(1)].into_iter().flatten() {
            tally.made[side] += made as f64;
            tally.kept[side] += kept as f64;
            for (sum, &nanos) in tally.time.iter_mut().zip(&time) {
                sum[side] += nanos as f64 * 1e-9;
            }
        }
    }
}

/// Column `index` of the sample of `level` round `camera`, weighted so that the mean of the
/// columns is the whole disc.
fn column(of: &Source, camera: [f64; 3], level: usize, index: u64) -> Column {
    let mut out = Column::default();
    let source = &of.source;
    let sea = of.planet.sea_radius();
    let width = f64::from(8u32 << level);
    let settings = SETTINGS.map(|(_, near, far)| bands(near, far));
    let widest = settings[0];
    let horizon = Horizon::new(sea);
    let reach = Reach {
        horizon: Some(horizon),
        ..Reach::NONE
    };
    let seen = reach.from(camera);

    // The disc: as far as the level splits for the finest setting, and not past what the horizon
    // can show of the highest ground.
    let peak = f64::from(of.planet.map().relief().peak);
    let hidden = horizon.tangent(length(camera)) + horizon.tangent(sea + peak + HEADROOM);
    let radius = (widest.d0() * f64::from(1u32 << level)).min(hidden) * 1.2 + 2.0 * width;
    let widest_angle = (radius / sea).min(PI);

    // The sample point: the R2 sequence, even over the cap's area.
    let u = (0.5 + index as f64 * 0.754_877_666_246_692_8).fract();
    let v = (0.5 + index as f64 * 0.569_840_290_998_053_3).fract();
    let cos = 1.0 - u * (1.0 - widest_angle.cos());
    let sin = (1.0 - cos * cos).max(0.0).sqrt();
    let up = unit(camera);
    let other = if up[1].abs() > 0.9 { 0 } else { 1 };
    let mut east = [0.0; 3];
    east[other] = 1.0;
    let along = east[0] * up[0] + east[1] * up[1] + east[2] * up[2];
    let east = unit(std::array::from_fn(|a| east[a] - along * up[a]));
    let north = [
        up[1] * east[2] - up[2] * east[1],
        up[2] * east[0] - up[0] * east[2],
        up[0] * east[1] - up[1] * east[0],
    ];
    let (s, c) = (TAU * v).sin_cos();
    let d: [f64; 3] = std::array::from_fn(|a| cos * up[a] + sin * (c * east[a] + s * north[a]));

    let ground = of.planet.ground_height(d.map(|x| x * sea)).max(0.0);
    let r = sea + ground;
    let point = d.map(|x| x * r);
    let axis = (0..3)
        .max_by(|&a, &b| d[a].abs().total_cmp(&d[b].abs()))
        .expect("three axes");
    let sign = d[axis].signum();
    let head = HEADROOM / d[axis].abs() + 2.0 * width;
    let mut coord = point.map(|x| (x / width).floor() as i32);
    coord[axis] = ((point[axis] + sign * head) / width).floor() as i32;
    let buried = |at: [i32; 3]| {
        let at = BrickCoord(at);
        source.solid_below(level, at)
            && !(source.water_in_reach(level, at) && source.see_through(level, at))
    };
    for _ in 0..(head / width).ceil() as u32 + 64 {
        let at = coord;
        coord[axis] -= sign as i32;
        let under = buried(at)
            && (0..6).all(|face| {
                let mut next = at;
                next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                buried(next)
            });
        if under {
            break;
        }
        let brick = BrickCoord(at);
        let distance = brick_distance(camera, level, brick);
        let splits = settings.map(|b| b.split(level, distance, None));
        if splits.iter().any(|&s| s) && seen.in_cap(level, brick, false) {
            family(source, camera, level, brick, &splits, &mut out);
        }
    }

    // A point picks a column by the part of the cap that the column covers, so this is how many
    // columns the point stands for.
    let cap = TAU * (1.0 - widest_angle.cos());
    let weight = cap * r * r * d[axis].abs() / (width * width);
    let mut weighted = Column::default();
    for (sum, tally) in weighted.iter_mut().zip(&out) {
        sum.add(tally, weight);
    }
    weighted
}

/// `[place and depth][level][setting]`, the sums of one round's columns over their number.
type Round = Vec<Vec<Column>>;

fn report(cells: &[(&str, &str)], rounds: &[Round], columns: usize, out: &str) {
    let n = rounds.len() as f64;
    let mut csv = String::from(
        "place,plant_depth,setting,level,columns,made,made_past,kept,kept_past,cpu_s,cpu_past_s",
    );
    for part in ["ground", "proof", "plants", "formations", "water", "rest"] {
        let _ = write!(csv, ",{part}_s,{part}_past_s");
    }
    csv.push('\n');
    println!(
        "\nafter {} rounds ({} columns a level). g: plain ground and proofs past 100 m, over all the making",
        rounds.len(),
        rounds.len() * columns
    );
    println!(
        "place   plants  setting       made       kept    cpu_s  past_100m     g  (2 standard errors)  g_of_past"
    );
    for (cell, (place, depth)) in cells.iter().enumerate() {
        for (setting, (name, ..)) in SETTINGS.iter().enumerate() {
            let mut total = Tally::default();
            let mut per_round = Vec::with_capacity(rounds.len());
            for round in rounds {
                let mut sum = Tally::default();
                for level in &round[cell] {
                    sum.add(&level[setting], 1.0);
                }
                per_round.push(sum.skin(1) / sum.seconds(0).max(f64::MIN_POSITIVE));
                total.add(&sum, 1.0 / n);
            }
            let mean = per_round.iter().sum::<f64>() / n;
            let error = if rounds.len() > 1 {
                let var = per_round.iter().map(|g| (g - mean).powi(2)).sum::<f64>() / (n - 1.0);
                2.0 * (var / n).sqrt()
            } else {
                f64::NAN
            };
            println!(
                "{place:<7} {depth:<7} {name:<7} {:>10.0} {:>10.0} {:>8.1} {:>9.1}% {:>5.1}% ({:>4.1})           {:>6.1}%",
                total.made[0],
                total.kept[0],
                total.seconds(0),
                100.0 * total.seconds(1) / total.seconds(0),
                100.0 * total.skin(1) / total.seconds(0),
                100.0 * error,
                100.0 * total.skin(1) / total.seconds(1),
            );
            for level in 0..TOP {
                let mut t = Tally::default();
                for round in rounds {
                    t.add(&round[cell][level][setting], 1.0 / n);
                }
                // `level` counts the parents from 1, so it is the children's level here.
                let _ = write!(
                    csv,
                    "{place},{depth},{name},{level},{},{:.0},{:.0},{:.0},{:.0},{:.3},{:.3}",
                    rounds.len() * columns,
                    t.made[0],
                    t.made[1],
                    t.kept[0],
                    t.kept[1],
                    t.seconds(0),
                    t.seconds(1),
                );
                for part in t.time {
                    let _ = write!(csv, ",{:.3},{:.3}", part[0], part[1]);
                }
                csv.push('\n');
            }
        }
    }
    if let Err(why) = std::fs::write(out, csv) {
        eprintln!("could not write {out}: {why}");
    }
}

fn main() {
    let mut max_seconds = 900.0;
    let mut fixed_rounds = None;
    let mut columns = 8usize;
    let mut threads = machine::threads();
    let mut out = String::from("far-cost.csv");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--max-seconds" => max_seconds = value.parse().expect("seconds"),
            "--rounds" => fixed_rounds = Some(value.parse::<usize>().expect("a number")),
            "--columns" => columns = value.parse().expect("a number"),
            "--threads" => threads = value.parse().expect("a number"),
            "--out" => out = value,
            _ => panic!("unknown argument {arg}"),
        }
    }

    let began = Instant::now();
    let dir = cache::default_dir();
    let load = || {
        cache::load_or_build(
            dir.as_deref(),
            SEED,
            MAP_SIZE,
            WORLD_RADIUS,
            machine::threads(),
        )
        .map
    };
    // The 4090's quality levers, whatever machine this runs on, then the same with the low-end
    // profile's last level of Plant shapes.
    let low = Levers {
        plant_levels: PLANT_LEVELS_FLOOR,
        ..Levers::FULL
    };
    let sources: Vec<Source> = [("normal", Levers::FULL), ("low-end", low)]
        .into_iter()
        .map(|(name, levers)| {
            let planet = Planet::new(load()).with_levers(levers);
            Source {
                name,
                source: PlanetSource::new(planet.clone()),
                planet,
            }
        })
        .collect();
    let cameras = cameras(&sources[0].planet);
    // Made once a Planet and kept: not part of any brick's cost.
    for of in &sources {
        of.planet.groves();
    }
    let cells: Vec<(&str, &str)> = sources
        .iter()
        .flat_map(|s| cameras.iter().map(move |c| (c.name, s.name)))
        .collect();
    for camera in &cameras {
        let d = unit(camera.at);
        println!(
            "{}: latitude {:.3}, longitude {:.3}",
            camera.name,
            d[1].asin().to_degrees(),
            d[2].atan2(d[0]).to_degrees()
        );
    }
    println!(
        "world map and places in {:.1} s; {threads} threads",
        began.elapsed().as_secs_f64()
    );

    parts::enable();
    let sampling = Instant::now();
    let mut rounds: Vec<Round> = Vec::new();
    loop {
        let round_began = Instant::now();
        let first = (rounds.len() * columns) as u64;
        let mut round = Vec::with_capacity(cells.len());
        for (cell, (place, depth)) in cells.iter().enumerate() {
            let source = &sources[cell / cameras.len()];
            let camera = cameras[cell % cameras.len()].at;
            let items: Vec<(usize, u64)> = (1..=TOP)
                .flat_map(|level| (0..columns as u64).map(move |i| (level, first + i)))
                .collect();
            // One column a piece; the sums are taken in the items' order.
            let made = machine::par_map(&items, 1, threads, |&(level, index)| {
                column(source, camera, level, index)
            });
            let levels: Vec<Column> = made
                .chunks(columns)
                .map(|chunk| {
                    let mut sum = Column::default();
                    for one in chunk {
                        for (s, t) in sum.iter_mut().zip(one) {
                            s.add(t, 1.0 / columns as f64);
                        }
                    }
                    sum
                })
                .collect();
            round.push(levels);
            if rounds.is_empty() {
                eprintln!(
                    "round 1: {place}, {depth} plants done, {:.0} s",
                    sampling.elapsed().as_secs_f64()
                );
            }
        }
        rounds.push(round);
        report(&cells, &rounds, columns, &out);
        let took = round_began.elapsed().as_secs_f64();
        let done = match fixed_rounds {
            Some(n) => rounds.len() >= n,
            None => sampling.elapsed().as_secs_f64() + 1.2 * took > max_seconds,
        };
        println!(
            "round {} took {took:.0} s; {:.0} s of sampling so far",
            rounds.len(),
            sampling.elapsed().as_secs_f64()
        );
        if done {
            break;
        }
    }
    println!("every level of every setting: {out}");
}
