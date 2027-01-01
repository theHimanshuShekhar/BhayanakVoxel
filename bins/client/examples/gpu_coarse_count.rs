//! Throwaway (#562): what share of the far view's brick making a GPU that makes the plain ground
//! of every level could save. The sample is that of `far_cost` on `proto/far-view-costs` (#787),
//! at the 4090's setting 0.8. Each family of plain ground is timed twice: once made by the
//! processor, and once with the terrain handed over for free, as the GPU's fill would give it.
//!
//! `cargo run --release -p client --example gpu_coarse_count -- [--plants normal|low]
//! [--seconds-a-place 60] [--threads N] [--place open|forest|grove|coast]`

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};
use std::time::Instant;

use brick_store::{Brick, BrickCoord, BrickSource, Family, Memoized, VOXELS_PER_METRE, WaterEntry};
use planet_gen::fill::Place;
use planet_gen::planet::levers::Levers;
use planet_gen::planet::plain::Region;
use planet_gen::planet::{PLANT_LEVELS_FLOOR, Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap, cache};
use render::WaterTier;
use render::lod::{Bands, Horizon, Reach, brick_distance};

const SEED: u64 = 0xB4A7_A9AC;
/// The highest parent level: its children are level 8.
const TOP: usize = 9;
const HEADROOM: f64 = 150.0 * VOXELS_PER_METRE;

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = length(v);
    v.map(|c| c / n)
}

struct Camera {
    name: &'static str,
    at: [f64; 3],
}

/// The land texel in the middle (in the map's order) of those that `wanted` takes.
fn middle(map: &WorldMap, wanted: impl Fn(usize, u32, u32) -> bool) -> Option<(usize, u32, u32)> {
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
    found.get(found.len() / 2).copied()
}

/// The places of the measurement, those of them that the map has.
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
        middle(map, |f, i, j| map.texel(f, i, j).biome == id)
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
    let places = [
        ("spawn", Some(eye(unit(planet.spawn())))),
        ("grove", planet.groves().first().map(|g| eye(g.up))),
        ("forest", biome("Temperate forest").map(at_texel)),
        ("meadow", biome("Meadow").map(at_texel)),
        ("jungle", biome("Jungle mountains").map(at_texel)),
        ("coast", coast.map(at_texel)),
    ];
    places
        .into_iter()
        .filter_map(|(name, at)| {
            if at.is_none() {
                println!("{name}: this map has no such place");
            }
            at.map(|at| Camera { name, at })
        })
        .collect()
}

/// What the processor hands over with the terrain made already: the source of the GPU's maker.
#[derive(Debug)]
struct Given<'a> {
    planet: &'a Planet,
    source: &'a PlanetSource,
    /// The region's first brick and its bricks a side.
    first: [i32; 3],
    /// The terrain of the family's bricks and of the ones round them.
    low: [i32; 3],
    terrain: &'a [Brick],
}

impl Given<'_> {
    fn index(&self, coord: BrickCoord) -> Option<usize> {
        let at: [i32; 3] = std::array::from_fn(|a| coord.0[a] - self.low[a]);
        at.iter()
            .all(|a| (0..4).contains(a))
            .then(|| (at[0] + 4 * (at[1] + 4 * at[2])) as usize)
    }

    fn inside(&self, coord: BrickCoord) -> bool {
        (0..3).all(|a| (0..8).contains(&(coord.0[a] - self.first[a])))
    }
}

impl BrickSource for Given<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        let mut brick = self.terrain[self.index(coord).expect("given")].clone();
        self.planet.dress_at(level, coord, &mut brick);
        brick
    }

    fn two_pass(&self, level: usize) -> bool {
        self.planet.two_pass(level)
    }

    fn ground_brick(&self, _level: usize, coord: BrickCoord) -> Brick {
        self.terrain[self.index(coord).expect("given")].clone()
    }

    fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.brick(level, coord)
    }

    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        self.planet.has_plants(level, coord, ground)
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        if level == 0
            && let Some(index) = self.index(coord)
        {
            let brick = &self.terrain[index];
            return brick.solid_mask().iter().all(|&w| w == u64::MAX);
        }
        self.source.solid_below(level, coord)
    }

    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.source.air_below(level, coord)
    }

    fn builds_to_find_air(&self) -> bool {
        true
    }

    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        !self.inside(coord) && self.source.water_in_reach(level, coord)
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.source.see_through(level, coord)
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        !self.inside(coord) && self.source.clear_water(level, coord)
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.source.water(level, coord, brick)
    }
}

/// Weighted sums of one level: seconds and families.
#[derive(Clone, Default)]
struct Tally {
    families: f64,
    seconds: f64,
    plain_families: f64,
    plain_seconds: f64,
    /// Of the plain families, what the processor still does when the terrain is handed over.
    left_seconds: f64,
    /// Of every family, plain or not, what the processor still does with the terrain handed over.
    /// A rough figure for a refused region, whose terrain the fill does not have right.
    any_left_seconds: f64,
    refused: BTreeMap<String, (f64, f64)>,
    /// Of the families that vines refuse, as (families, seconds): all; those whose own box of 2
    /// bricks a side passes; those whose 8 bricks each pass; those that hold no vine Voxel.
    vines: [(f64, f64); 4],
    /// Families that hold ground, and the plain ones of them.
    ground: f64,
    plain_ground: f64,
    samples: u64,
    plain_samples: u64,
}

impl Tally {
    fn add(&mut self, other: &Tally, weight: f64) {
        self.families += other.families * weight;
        self.seconds += other.seconds * weight;
        self.plain_families += other.plain_families * weight;
        self.plain_seconds += other.plain_seconds * weight;
        self.left_seconds += other.left_seconds * weight;
        self.any_left_seconds += other.any_left_seconds * weight;
        self.ground += other.ground * weight;
        self.plain_ground += other.plain_ground * weight;
        self.samples += other.samples;
        self.plain_samples += other.plain_samples;
        for (held, one) in self.vines.iter_mut().zip(&other.vines) {
            held.0 += one.0 * weight;
            held.1 += one.1 * weight;
        }
        for (why, (n, s)) in &other.refused {
            let held = self.refused.entry(why.clone()).or_default();
            held.0 += n * weight;
            held.1 += s * weight;
        }
    }
}

struct Planets {
    /// Makes ground as the processor does.
    cpu: Planet,
    /// Makes what is left with the terrain handed over.
    left: Planet,
    /// Makes the terrain that is handed over.
    giver: Planet,
    cpu_source: PlanetSource,
    left_source: PlanetSource,
}

fn has_vine(brick: &Brick) -> bool {
    (0..512u32).any(|i| {
        let at = [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8];
        brick.get(at) == Some(planet_gen::vines::CLIFF_VINE)
    })
}

/// Makes the family as the loader does, with the Plant pass; whether any brick of it is ground,
/// and whether any holds a vine's skin.
fn make(source: &dyn BrickSource, level: usize, parent: BrickCoord) -> (bool, bool) {
    let family = Family::make(source, level, parent, 0);
    for &child in &family.plants {
        let brick = source.plant_brick(level - 1, child);
        if !brick.is_air() {
            std::hint::black_box(source.solid_below(level - 1, child));
        }
    }
    let solid = |b: &Brick| !b.is_air();
    (
        family.bricks.iter().any(|(_, b, _)| solid(b)),
        family.bricks.iter().any(|(_, b, _)| has_vine(b)),
    )
}

fn family(planets: &Planets, level: usize, coord: BrickCoord, parity: bool, out: &mut Tally) {
    if planets.cpu_source.air_below(level, coord) {
        return;
    }
    let children = coord.children();
    let below = level - 1;
    let region = Region::holding(below as u8, children[0]);
    let plain = planets.giver.plain(region);
    let time_cpu = || {
        let memo = Memoized::with_slots(planets.cpu_source.clone(), 1024);
        let began = Instant::now();
        let (ground, vine) = make(&memo, level, coord);
        (began.elapsed().as_secs_f64(), ground, vine)
    };
    let time_left = || {
        let low = children[0].0.map(|c| c - 1);
        let terrain: Vec<Brick> = (0..64)
            .map(|i| {
                let at = [i % 4, i / 4 % 4, i / 16];
                let c = BrickCoord(std::array::from_fn(|a| low[a] + at[a]));
                planets
                    .giver
                    .fill_at_place(&Place::new(planets.giver.sea_radius(), below as u8, c))
                    .brick()
            })
            .collect();
        let given = Given {
            planet: &planets.left,
            source: &planets.left_source,
            first: region.first,
            low,
            terrain: &terrain,
        };
        let memo = Memoized::with_slots(given, 1024);
        let began = Instant::now();
        make(&memo, level, coord);
        began.elapsed().as_secs_f64()
    };
    // Which goes first takes turns, as the Plants' places are kept for the whole process.
    let (cpu, ground, vine, left) = if parity {
        let left = time_left();
        let (cpu, ground, vine) = time_cpu();
        (cpu, ground, vine, left)
    } else {
        let (cpu, ground, vine) = time_cpu();
        (cpu, ground, vine, time_left())
    };
    if matches!(plain, Err(planet_gen::planet::plain::NotPlain::Vines)) {
        let tight = !planets.giver.region_may_vine_tight(region);
        // The last must stay empty: the tighter check passes a family that holds a vine.
        let passes = [true, tight, tight && vine, !vine];
        for (held, yes) in out.vines.iter_mut().zip(passes) {
            if yes {
                held.0 += 1.0;
                held.1 += cpu;
            }
        }
    }
    out.samples += 1;
    out.families += 1.0;
    out.seconds += cpu;
    out.any_left_seconds += left;
    out.ground += f64::from(ground);
    match plain {
        Ok(()) => {
            out.plain_samples += 1;
            out.plain_families += 1.0;
            out.plain_seconds += cpu;
            out.left_seconds += left;
            out.plain_ground += f64::from(ground);
        }
        Err(why) => {
            let held = out.refused.entry(format!("{why:?}")).or_default();
            held.0 += 1.0;
            held.1 += cpu;
        }
    }
}

/// Column `index` of the sample of `level` round `camera`, weighted so that the mean of the
/// columns is the whole disc.
fn column(planets: &Planets, camera: [f64; 3], level: usize, index: u64) -> Tally {
    let mut out = Tally::default();
    let planet = &planets.cpu;
    let source = &planets.cpu_source;
    let patch = 2;
    let mut made = 0u64;
    let sea = planet.sea_radius();
    let width = f64::from(8u32 << level);
    let widest = Bands::standard(0.8);
    let horizon = Horizon::new(sea);
    let reach = Reach {
        horizon: Some(horizon),
        ..Reach::NONE
    };
    let seen = reach.from(camera);

    // The disc: as far as the level splits for the finest setting, and not past what the horizon
    // can show of the highest ground.
    let peak = f64::from(planet.map().relief().peak);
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

    let ground = planet.ground_height(d.map(|x| x * sea)).max(0.0);
    let r = sea + ground;
    let point = d.map(|x| x * r);
    let axis = (0..3)
        .max_by(|&a, &b| d[a].abs().total_cmp(&d[b].abs()))
        .expect("three axes");
    let sign = d[axis].signum();
    let head = HEADROOM / d[axis].abs() + 2.0 * width;
    let buried = |at: [i32; 3]| {
        let at = BrickCoord(at);
        source.solid_below(level, at)
            && !(source.water_in_reach(level, at) && source.see_through(level, at))
    };
    for (i, j) in (0..patch).flat_map(|i| (0..patch).map(move |j| (i, j))) {
        // The column of the point, or a neighbour of it, each from over its own ground.
        let mut over = point;
        over[(axis + 1) % 3] += f64::from(i) * width;
        over[(axis + 2) % 3] += f64::from(j) * width;
        let dir = unit(over);
        let height = planet.ground_height(dir.map(|x| x * sea)).max(0.0);
        let mut coord = over.map(|x| (x / width).floor() as i32);
        coord[axis] = ((dir[axis] * (sea + height) + sign * head) / width).floor() as i32;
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
            if widest.split(level, distance, None) && seen.in_cap(level, brick, false) {
                made += 1;
                family(planets, level, brick, (made + index) % 2 == 0, &mut out);
            }
        }
    }

    // A point picks a column by the part of the cap that the column covers, so this is how many
    // columns the point stands for.
    let cap = TAU * (1.0 - widest_angle.cos());
    let weight = cap * r * r * d[axis].abs() / (width * width) / f64::from(patch * patch);
    let mut weighted = Tally::default();
    weighted.add(&out, weight);
    weighted
}

fn main() {
    let mut low = false;
    let mut seconds = 60.0;
    let mut threads = machine::threads();
    let mut only = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--plants" => low = value == "low",
            "--seconds-a-place" => seconds = value.parse().expect("seconds"),
            "--threads" => threads = value.parse().expect("a number"),
            "--place" => only = Some(value),
            _ => panic!("unknown argument {arg}"),
        }
    }
    let machine_levers = Levers::for_profile(&machine::profile());
    println!(
        "this machine: {:?}; its levers end the Plant shapes at level {}",
        machine::profile(),
        machine_levers.plant_levels
    );
    let dir = cache::default_dir();
    let map = cache::load_or_build(
        dir.as_deref(),
        SEED,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    )
    .map;
    let (levers, water) = if low {
        let levers = Levers {
            plant_levels: PLANT_LEVELS_FLOOR,
            ..Levers::FULL
        };
        (levers, WaterTier::FLOOR)
    } else {
        (Levers::FULL, WaterTier::CEILING)
    };
    let planet = |map: WorldMap| {
        Planet::new(map)
            .with_water_reach(water.depth())
            .with_levers(levers)
    };
    let first = planet(map);
    first.groves();
    let cameras = cameras(&first);
    println!(
        "{} plants; {threads} threads",
        if low { "low-end" } else { "normal" }
    );
    for camera in cameras
        .iter()
        .filter(|c| only.as_deref().is_none_or(|name| name == c.name))
    {
        // Fresh caches for each place.
        let fresh = || {
            let map = cache::load_or_build(
                dir.as_deref(),
                SEED,
                WORLD_MAP_SIZE,
                WORLD_RADIUS,
                machine::threads(),
            )
            .map;
            let planet = planet(map);
            planet.groves();
            planet
        };
        let (cpu, left, giver) = (fresh(), fresh(), fresh());
        let planets = Planets {
            cpu_source: PlanetSource::new(cpu.clone()),
            left_source: PlanetSource::new(left.clone()),
            cpu,
            left,
            giver,
        };
        let began = Instant::now();
        let mut levels = vec![Tally::default(); TOP];
        let mut rounds = 0u64;
        loop {
            let round = Instant::now();
            let items: Vec<usize> = (1..=TOP).collect();
            let columns = (threads / TOP).max(1) * 2;
            let items: Vec<(usize, u64)> = items
                .into_iter()
                .flat_map(|l| (0..columns as u64).map(move |i| (l, rounds * columns as u64 + i)))
                .collect();
            let made = machine::par_map(&items, 1, threads, |&(level, index)| {
                column(&planets, camera.at, level, index)
            });
            for (&(level, _), one) in items.iter().zip(&made) {
                levels[level - 1].add(one, 1.0 / columns as f64);
            }
            rounds += 1;
            if began.elapsed().as_secs_f64() + 0.5 * round.elapsed().as_secs_f64() > seconds {
                break;
            }
        }
        report(camera.name, rounds, &levels);
    }
}

fn percent(part: f64, whole: f64) -> f64 {
    100.0 * part / whole.max(f64::MIN_POSITIVE)
}

fn report(place: &str, rounds: u64, levels: &[Tally]) {
    let mut all = Tally::default();
    for level in levels {
        all.add(level, 1.0 / rounds as f64);
    }
    println!("\n## {place} ({rounds} rounds)\n");
    println!(
        "| level | families sampled (plain) | plain regions | plain, of families holding ground | share of all time | of the level's time in plain regions | of the level's time the GPU could save | if every region were plain (rough) | top refusals (share of regions) |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let reasons = |t: &Tally| {
        let mut why: Vec<(&String, &(f64, f64))> = t.refused.iter().collect();
        why.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        why.iter()
            .take(3)
            .map(|(why, (n, s))| {
                format!(
                    "{why} {:.0}% ({:.0}% of time)",
                    percent(*n, t.families),
                    percent(*s, t.seconds)
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let line = |name: String, t: &Tally, of_all: f64| {
        println!(
            "| {name} | {} ({}) | {:.0}% | {:.0}% | {:.1}% | {:.0}% | {:.0}% | {:.0}% | {} |",
            t.samples,
            t.plain_samples,
            percent(t.plain_families, t.families),
            percent(t.plain_ground, t.ground),
            of_all,
            percent(t.plain_seconds, t.seconds),
            percent(t.plain_seconds - t.left_seconds, t.seconds),
            percent(t.seconds - t.any_left_seconds, t.seconds),
            reasons(t)
        );
    };
    for (level, t) in levels.iter().enumerate() {
        let mut t2 = Tally::default();
        t2.add(t, 1.0 / rounds as f64);
        line(level.to_string(), &t2, percent(t2.seconds, all.seconds));
    }
    line("all".to_string(), &all, 100.0);
    println!("\n### {place}: families that vines refuse (share of families / of their time)\n");
    println!(
        "| level | time, share of the level | the region passes the tighter check | passes but holds a vine (must be 0) | no vine Voxel |"
    );
    println!("| --- | --- | --- | --- | --- |");
    for (level, t) in levels.iter().enumerate() {
        let [all, two, one, none] = t.vines;
        if all.0 == 0.0 {
            continue;
        }
        let share = |part: (f64, f64)| {
            format!(
                "{:.0}% / {:.0}%",
                percent(part.0, all.0),
                percent(part.1, all.1)
            )
        };
        println!(
            "| {level} | {:.0}% | {} | {} | {} |",
            percent(all.1, t.seconds),
            share(two),
            share(one),
            share(none)
        );
    }
}
