//! Throwaway (#562): what share of the far view's brick making the GPU saves, now that the maker
//! takes every level and the regions with vines' skin, and what it still refuses. The sample is
//! that of `far_cost` on `proto/far-view-costs` (#787), at the 4090's setting 0.8, in two steps.
//!
//! 1. Many cheap samples of the families the view needs, each with its weight and the kind of the
//!    region of its loader job (64 families): taken, taken with vines' skin, or why refused.
//! 2. For each level and kind, a fixed list of regions, picked by weight, is made twice: by the
//!    processor, and with the fill's ground handed over for free. Caches that the whole process
//!    shares are warmed first, so that neither path pays for the other.
//!
//! For a region with vines' skin, laying the skin is not free: it stays on the processor.
//!
//! `cargo run --release -p client --example gpu_coarse_count -- [--plants normal|low]
//! [--threads N] [--picks 12] [--columns 400] [--place spawn|grove|forest|meadow|jungle|coast]`

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};
use std::time::Instant;

use brick_store::{Brick, BrickCoord, BrickSource, Family, Memoized, VOXELS_PER_METRE, WaterEntry};
use planet_gen::fill::Place;
use planet_gen::planet::levers::Levers;
use planet_gen::planet::plain::{NotPlain, Region};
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
    /// The terrain of the region's bricks and of the ones round them.
    low: [i32; 3],
    terrain: &'a [Brick],
    /// Whether the region may have the vines' skin, which its builder lays.
    skin: bool,
}

impl Given<'_> {
    fn index(&self, coord: BrickCoord) -> Option<usize> {
        let at: [i32; 3] = std::array::from_fn(|a| coord.0[a] - self.low[a]);
        at.iter()
            .all(|a| (0..10).contains(a))
            .then(|| (at[0] + 10 * (at[1] + 10 * at[2])) as usize)
    }

    fn ground(&self, level: usize, coord: BrickCoord) -> Brick {
        let mut brick = self.terrain[self.index(coord).expect("given")].clone();
        if self.skin {
            self.planet.lay_skin(level, coord, &mut brick);
        }
        brick
    }

    fn inside(&self, coord: BrickCoord) -> bool {
        (0..3).all(|a| (0..8).contains(&(coord.0[a] - self.first[a])))
    }
}

impl BrickSource for Given<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        let mut brick = self.ground(level, coord);
        self.planet.dress(level, coord, &mut brick);
        brick
    }

    fn two_pass(&self, level: usize) -> bool {
        self.planet.two_pass(level)
    }

    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.ground(level, coord)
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
        (level > 0 || !self.inside(coord)) && self.source.water_in_reach(level, coord)
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.source.see_through(level, coord)
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        (level > 0 || !self.inside(coord)) && self.source.clear_water(level, coord)
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.source.water(level, coord, brick)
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

/// Makes the family as the loader does, with the Plant pass.
fn make(source: &dyn BrickSource, level: usize, parent: BrickCoord) {
    let family = Family::make(source, level, parent, 0);
    for &child in &family.plants {
        let brick = source.plant_brick(level - 1, child);
        if !brick.is_air() {
            std::hint::black_box(source.solid_below(level - 1, child));
        }
    }
    std::hint::black_box(family);
}

/// The kind of a region: what the maker does with it.
fn kind(planet: &Planet, region: Region) -> String {
    match planet.plain(region) {
        Ok(()) => "taken".to_string(),
        // The maker's own rule: it takes a region that only vines refuse, and lays the skin.
        Err(NotPlain::Vines) => "taken, vines' skin".to_string(),
        Err(why) => format!("{why:?}"),
    }
}

/// One family of the sample.
struct Sample {
    weight: f64,
    region: [i32; 3],
    kind: String,
}

/// The seconds a family of one region, by the processor and with the ground handed over.
/// `known` is a source that no timing reads, so that both paths start with the same empty caches.
fn time(
    planets: &Planets,
    known: &PlanetSource,
    level: usize,
    region: Region,
    parity: bool,
) -> Option<(f64, f64)> {
    let below = level - 1;
    let skin = matches!(planets.giver.plain(region), Err(NotPlain::Vines));
    assert!(planets.giver.fills(below), "level {below}");
    let parents: Vec<BrickCoord> = (0..64)
        .map(|i| [i % 4, i / 4 % 4, i / 16])
        .map(|at| BrickCoord(std::array::from_fn(|a| region.first[a] / 2 + at[a])))
        .filter(|&parent| !known.air_below(level, parent))
        .collect();
    if parents.is_empty() {
        return None;
    }
    let made = |source: &dyn BrickSource| {
        let began = Instant::now();
        for &parent in &parents {
            make(source, level, parent);
        }
        began.elapsed().as_secs_f64() / parents.len() as f64
    };
    let low = region.first.map(|c| c - 1);
    let time_cpu = || made(&Memoized::with_slots(planets.cpu_source.clone(), 1 << 14));
    let time_left = || {
        let terrain: Vec<Brick> = (0..1000)
            .map(|i| {
                let at = [i % 10, i / 10 % 10, i / 100];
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
            skin,
        };
        made(&Memoized::with_slots(given, 1 << 14))
    };
    // Which goes first takes turns.
    Some(if parity {
        let left = time_left();
        (time_cpu(), left)
    } else {
        (time_cpu(), time_left())
    })
}

/// The families of column `index` of the sample of `level` round `camera`, weighted so that the
/// mean of the columns is the whole disc.
fn column(planets: &Planets, camera: [f64; 3], level: usize, index: u64) -> Vec<Sample> {
    let mut out = Vec::new();
    let planet = &planets.cpu;
    let source = &planets.cpu_source;
    let patch = 2;
    let mut families = Vec::new();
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
                    next[face / 2] += if face.is_multiple_of(2) { -1 } else { 1 };
                    buried(next)
                });
            if under {
                break;
            }
            let brick = BrickCoord(at);
            let distance = brick_distance(camera, level, brick);
            if widest.split(level, distance, None)
                && seen.in_cap(level, brick, false)
                && !source.air_below(level, brick)
            {
                families.push(brick);
            }
        }
    }

    // A point picks a column by the part of the cap that the column covers, so this is how many
    // columns the point stands for.
    let cap = TAU * (1.0 - widest_angle.cos());
    let weight = cap * r * r * d[axis].abs() / (width * width) / f64::from(patch * patch);
    for brick in families {
        let region = Region::holding((level - 1) as u8, brick.children()[0]);
        out.push(Sample {
            weight,
            region: region.first,
            kind: kind(&planets.giver, region),
        });
    }
    out
}

fn main() {
    let mut low = false;
    let mut picks = 12usize;
    let mut columns = 400u64;
    let mut threads = machine::threads();
    let mut only = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--plants" => low = value == "low",
            "--picks" => picks = value.parse().expect("a number"),
            "--columns" => columns = value.parse().expect("a number"),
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
        let trio = || {
            let (cpu, left, giver) = (fresh(), fresh(), fresh());
            Planets {
                cpu_source: PlanetSource::new(cpu.clone()),
                left_source: PlanetSource::new(left.clone()),
                cpu,
                left,
                giver,
            }
        };
        // One set to sample and to warm the caches that the process shares, one to time.
        let (warm, planets) = (trio(), trio());
        let items: Vec<(usize, u64)> = (1..=TOP)
            .flat_map(|l| (0..columns).map(move |i| (l, i)))
            .collect();
        let made = machine::par_map(&items, 1, threads, |&(level, index)| {
            column(&warm, camera.at, level, index)
        });
        let mut levels: Vec<Vec<Sample>> = (0..TOP).map(|_| Vec::new()).collect();
        for (&(level, _), one) in items.iter().zip(made) {
            levels[level - 1].extend(one);
        }

        // The regions to time: for each level and kind, `picks` by weight.
        let mut chosen: Vec<(usize, String, [i32; 3])> = Vec::new();
        for (level, samples) in levels.iter().enumerate() {
            let mut kinds: BTreeMap<&str, Vec<&Sample>> = BTreeMap::new();
            for sample in samples {
                kinds.entry(&sample.kind).or_default().push(sample);
            }
            for (kind, of) in kinds {
                let whole: f64 = of.iter().map(|s| s.weight).sum();
                let (mut at, mut i) = (0.0, 0);
                for sample in of {
                    at += sample.weight;
                    while i < picks && at >= whole * (i as f64 + 0.5) / picks as f64 {
                        chosen.push((level + 1, kind.to_string(), sample.region));
                        i += 1;
                    }
                }
            }
        }
        // A region picked more than once is timed once.
        let mut distinct: Vec<(usize, [i32; 3])> =
            chosen.iter().map(|(l, _, r)| (*l, *r)).collect();
        distinct.sort_unstable();
        distinct.dedup();
        let region =
            |level: usize, first: [i32; 3]| Region::holding((level - 1) as u8, BrickCoord(first));
        machine::par_map(&distinct, 1, threads, |&(level, first)| {
            time(&warm, &warm.cpu_source, level, region(level, first), true);
        });
        let order: Vec<(usize, (usize, [i32; 3]))> = distinct.iter().copied().enumerate().collect();
        let timed = machine::par_map(&order, 1, threads, |&(i, (level, first))| {
            let parity = i.is_multiple_of(2);
            time(
                &planets,
                &warm.cpu_source,
                level,
                region(level, first),
                parity,
            )
        });
        let timed: BTreeMap<(usize, [i32; 3]), (f64, f64)> = distinct
            .iter()
            .zip(timed)
            .filter_map(|(&key, t)| t.map(|t| (key, t)))
            .collect();
        report(camera.name, &levels, &chosen, &timed);
    }
}

fn percent(part: f64, whole: f64) -> f64 {
    100.0 * part / whole.max(f64::MIN_POSITIVE)
}

/// A level's figures of one kind of region: its share of the families, and the microseconds a
/// family by the processor and with the ground handed over.
struct Row {
    share: f64,
    families: f64,
    cpu: f64,
    left: f64,
}

fn report(
    place: &str,
    levels: &[Vec<Sample>],
    chosen: &[(usize, String, [i32; 3])],
    timed: &BTreeMap<(usize, [i32; 3]), (f64, f64)>,
) {
    let rows: Vec<BTreeMap<&str, Row>> = levels
        .iter()
        .enumerate()
        .map(|(level, samples)| {
            let whole: f64 = samples.iter().map(|s| s.weight).sum();
            let mut rows: BTreeMap<&str, Row> = BTreeMap::new();
            for sample in samples {
                let row = rows.entry(&sample.kind).or_insert(Row {
                    share: 0.0,
                    families: 0.0,
                    cpu: 0.0,
                    left: 0.0,
                });
                row.families += sample.weight;
                row.share += sample.weight / whole;
            }
            for (kind, row) in &mut rows {
                let times: Vec<(f64, f64)> = chosen
                    .iter()
                    .filter(|(l, k, _)| *l == level + 1 && k == kind)
                    .filter_map(|(l, _, r)| timed.get(&(*l, *r)).copied())
                    .collect();
                let n = times.len().max(1) as f64;
                row.cpu = 1e6 * times.iter().map(|t| t.0).sum::<f64>() / n;
                row.left = 1e6 * times.iter().map(|t| t.1).sum::<f64>() / n;
            }
            rows
        })
        .collect();
    // The processor's time of one level, in family-microseconds.
    let seconds =
        |rows: &BTreeMap<&str, Row>| -> f64 { rows.values().map(|r| r.families * r.cpu).sum() };
    let all: f64 = rows.iter().map(seconds).sum();
    let taken = |kind: &str| kind.starts_with("taken");
    println!("\n## {place}\n");
    println!(
        "| level | samples | regions taken | of them with vines' skin | share of all time | of the level's time in taken regions (upper limit) | of the level's time the GPU saves | us a family, taken regions: processor / with GPU | refusals (share of regions, of time) |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    let (mut upper, mut saved) = (0.0, 0.0);
    for (level, of) in rows.iter().enumerate() {
        let whole = seconds(of);
        let sum = |f: &dyn Fn(&str, &Row) -> f64| of.iter().map(|(k, r)| f(k, r)).sum::<f64>();
        let share = sum(&|k, r| if taken(k) { r.share } else { 0.0 });
        let skin = sum(&|k, r| if k.contains("skin") { r.share } else { 0.0 });
        let families = sum(&|k, r| if taken(k) { r.families } else { 0.0 });
        let cpu = sum(&|k, r| if taken(k) { r.families * r.cpu } else { 0.0 });
        let left = sum(&|k, r| if taken(k) { r.families * r.left } else { 0.0 });
        upper += cpu;
        saved += cpu - left;
        let mut refused: Vec<(&&str, &Row)> = of.iter().filter(|(k, _)| !taken(k)).collect();
        refused.sort_by(|a, b| b.1.share.total_cmp(&a.1.share));
        let refused: Vec<String> = refused
            .iter()
            .map(|(why, r)| {
                format!(
                    "{why} {:.0}% ({:.0}% of time)",
                    100.0 * r.share,
                    percent(r.families * r.cpu, whole)
                )
            })
            .collect();
        println!(
            "| {level} | {} | {:.0}% | {:.0}% | {:.1}% | {:.0}% | {:.0}% | {:.0} / {:.0} | {} |",
            levels[level].len(),
            100.0 * share,
            100.0 * skin,
            percent(whole, all),
            percent(cpu, whole),
            percent(cpu - left, whole),
            cpu / families.max(f64::MIN_POSITIVE),
            left / families.max(f64::MIN_POSITIVE),
            refused.join(", ")
        );
    }
    println!(
        "\nAll levels: {:.0}% of the time is in taken regions, and the GPU saves {:.0}% of it.",
        percent(upper, all),
        percent(saved, all)
    );
}
