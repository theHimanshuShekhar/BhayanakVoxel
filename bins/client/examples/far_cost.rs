//! Throwaway (#787): what each level of the far view costs to make, and by kind of work.
//! The method and its limits are in `docs/research/far-view-costs-2027-01-01.md`.
//!
//! `cargo run --release -p client --example far_cost -- [OPTIONS]`
//!
//! * `--plants normal|low` (default `normal`): the 4090's plant depth and water reach, or the
//!   low-end profile's. One run does one of them: the generator's caches of Plant places are shared
//!   by the whole process, so a second depth would find them warm and look cheaper.
//! * `--quick`: one column a level and 45 s of sampling, about a minute in all.
//! * `--max-seconds S` (default 600): rounds are added while the next one fits. The first round
//!   always runs whole.
//! * `--rounds N`: exactly N rounds instead. The counts of a run are then the same on any machine
//!   and at any number of threads; the times are not.
//! * `--columns K` (default 4): sample points per place, level and round.
//! * `--patch N` (default 1): each sample point takes N x N neighbouring columns, made one after
//!   another, so that the later ones find caches warm, as a load does. It shows how much the cold
//!   caches of lone columns change the shares.
//! * `--threads N` (default: the machine's).
//! * `--out PATH` (default `far-cost-normal.csv` or `far-cost-low.csv`): every level of every
//!   setting. Rewritten after each round, so a run that is stopped keeps the last whole round.
//! * `--map-size N` (default: the game's): a smaller map is made in memory, for a test that the
//!   example runs. Its figures are not the game's.
//!
//! **What is counted.** A camera stands still 2 m over each place. The loader makes the eight
//! children of a brick (a "family") where the bands split it: nearer than its level is used from,
//! not hidden by the horizon and not proven to be air. This counts those families with the loader's
//! own maker (`Family::make` over a memoised source, and the Plant pass of the two-pass levels).
//!
//! **The sample.** For each parent level, points spread evenly over the disc that the level
//! reaches (a fixed low-discrepancy sequence, so each round adds to the rounds before). Each point
//! picks the column of parent bricks over it, along the cube axis nearest to up, from 150 m over
//! the ground down to the first buried brick. The column is weighted by the number of columns that
//! it stands for.

use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Instant;

use brick_store::{Brick, BrickCoord, BrickSource, Family, Memoized, VOXELS_PER_METRE, WaterEntry};
use planet_gen::parts::{self, PARTS, Part};
use planet_gen::planet::levers::Levers;
use planet_gen::planet::{PLANT_LEVELS_FLOOR, Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap, cache};
use render::WaterTier;
use render::lod::{Bands, Horizon, Reach, brick_distance};

/// The game's Planet.
const SEED: u64 = 0xB4A7_A9AC;
/// The highest parent level: its children are level 12, the last below the Guard's levels.
const TOP: usize = 13;
/// #790: where step 1's far view starts. The same as the client's `FAR_FROM`.
const STEP_1_FROM: f64 = 500.0 * VOXELS_PER_METRE;
/// What "past 100 m" is: the whole parent brick is further than this from the camera, as the bands
/// measure it.
const PAST: f64 = 100.0 * VOXELS_PER_METRE;
/// The height over the ground that a column is walked from.
const HEADROOM: f64 = 150.0 * VOXELS_PER_METRE;

/// (name, bias within 100 m, bias past it). The first is today's on the 4090 and draws the most:
/// every other setting's bricks are among its bricks.
const SETTINGS: [(&str, f64, f64); 3] = [
    ("0.8", 0.8, 0.8),
    // #790: the production rule from 500 m, with the ramp.
    ("step-1", 0.8, 2.0),
    // 2 pixels past 100 m at once, as #787 measured it.
    ("0.8/2", 0.8, 2.0),
];

/// The kinds of time: the [`Part`]s, and the ground that the Plant pass of a two-pass level works
/// out again for its Plants.
const KINDS: usize = PARTS + 1;
const REPLANT: usize = PARTS;
/// In the order of [`Part`], then [`REPLANT`].
const NAMES: [&str; KINDS] = [
    "ground",
    "proof",
    "search",
    "wet_ground",
    "carved_ground",
    "plants",
    "formations",
    "water",
    "beside",
    "rest",
    "replant",
];
/// The kinds that are the working out of the ground.
const OF_THE_GROUND: [Part; 5] = [
    Part::Ground,
    Part::Proof,
    Part::Search,
    Part::WetGround,
    Part::CarvedGround,
];
/// What a surface skin would remove for sure.
const SKIN: [usize; 2] = [Part::Ground as usize, Part::Proof as usize];
/// What it might remove, [`Part::Beside`] aside.
const SKIN_AT_MOST: [usize; 7] = [
    Part::Ground as usize,
    Part::Proof as usize,
    Part::Search as usize,
    Part::WetGround as usize,
    Part::CarvedGround as usize,
    Part::Rest as usize,
    REPLANT,
];

/// Of one level and setting, weighted to the whole disc; `[all, past 100 m]`.
#[derive(Clone, Copy, Default)]
struct Tally {
    made: [f64; 2],
    kept: [f64; 2],
    /// Seconds by kind.
    time: [[f64; 2]; KINDS],
}

impl Tally {
    fn add(&mut self, other: &Tally, weight: f64) {
        for side in 0..2 {
            self.made[side] += other.made[side] * weight;
            self.kept[side] += other.kept[side] * weight;
            for kind in 0..KINDS {
                self.time[kind][side] += other.time[kind][side] * weight;
            }
        }
    }

    fn sum(&self, kinds: &[usize], side: usize) -> f64 {
        kinds.iter().map(|&kind| self.time[kind][side]).sum()
    }

    /// The making, without the answers about other families' bricks: in a whole load those are
    /// made once, by their own family.
    fn seconds(&self, side: usize) -> f64 {
        (0..KINDS)
            .filter(|&kind| kind != Part::Beside as usize)
            .map(|kind| self.time[kind][side])
            .sum()
    }

    /// The share of all the making that a skin would surely remove past 100 m.
    fn share(&self) -> f64 {
        self.sum(&SKIN, 1) / self.seconds(0).max(f64::MIN_POSITIVE)
    }

    /// The share that it might remove at the most.
    fn share_at_most(&self) -> f64 {
        let beside = Part::Beside as usize;
        (self.sum(&SKIN_AT_MOST, 1) + self.time[beside][1])
            / (self.seconds(0) + self.time[beside][0]).max(f64::MIN_POSITIVE)
    }
}

type Column = [Tally; SETTINGS.len()];

/// The Planet as one column's families ask it. An answer about a brick that is not a child of the
/// family being made is booked to [`Part::Beside`].
#[derive(Debug)]
struct Own<'a> {
    source: &'a PlanetSource,
    /// The family being made.
    parent: [AtomicI32; 3],
}

impl<'a> Own<'a> {
    fn new(source: &'a PlanetSource) -> Self {
        Self {
            source,
            parent: Default::default(),
        }
    }

    /// Starts the family under `parent`. A column is made on one thread.
    fn begin(&self, parent: BrickCoord) {
        for (held, coord) in self.parent.iter().zip(parent.0) {
            held.store(coord, Ordering::Relaxed);
        }
    }

    fn beside(&self, coord: BrickCoord) -> Option<parts::Scope> {
        let own = coord
            .parent()
            .0
            .iter()
            .zip(&self.parent)
            .all(|(&c, held)| c == held.load(Ordering::Relaxed));
        (!own).then(|| parts::whole(Part::Beside))
    }
}

impl BrickSource for Own<'_> {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.source.brick(level, coord)
    }

    fn two_pass(&self, level: usize) -> bool {
        self.source.two_pass(level)
    }

    fn ground_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.source.ground_brick(level, coord)
    }

    fn plant_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.source.plant_brick(level, coord)
    }

    fn has_plants(&self, level: usize, coord: BrickCoord, ground: &Brick) -> bool {
        self.source.has_plants(level, coord, ground)
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = self.beside(coord);
        self.source.solid_below(level, coord)
    }

    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = self.beside(coord);
        self.source.air_below(level, coord)
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = self.beside(coord);
        self.source.clear_water(level, coord)
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = self.beside(coord);
        self.source.see_through(level, coord)
    }

    fn builds_to_find_air(&self) -> bool {
        self.source.builds_to_find_air()
    }

    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = self.beside(coord);
        self.source.water_in_reach(level, coord)
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        self.source.water(level, coord, brick)
    }
}

struct Camera {
    name: &'static str,
    at: [f64; 3],
}

fn bands(name: &str, near: f64, far: f64) -> Bands {
    let factor = (far / near).max(1.0);
    if name == "step-1" {
        Bands::standard(near).coarser_past(STEP_1_FROM, factor)
    } else {
        Bands::standard(near).coarser_past_at_once(PAST, factor)
    }
}

fn length(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = length(v);
    v.map(|c| c / n)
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
        ("grove", planet.groves().first().map(|g| eye(g.up))),
        ("forest", biome("Temperate forest").map(at_texel)),
        ("open", biome("Meadow").map(at_texel)),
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

/// The parent brick `coord` of `level`, if the renderer would split it for some setting: its
/// family, added to `out`.
fn family(
    memo: &Memoized<Own<'_>>,
    camera: [f64; 3],
    level: usize,
    coord: BrickCoord,
    splits: &[bool; SETTINGS.len()],
    out: &mut Column,
) {
    // The renderer splits every brick that is not proven to be air (`scene/select.rs`), one that
    // reads as air among them.
    if memo.inner().source.air_below(level, coord) {
        return;
    }
    memo.inner().begin(coord);
    // What the walk and that question took is not the loader's.
    parts::take();
    let family = {
        let _part = parts::scope(Part::Rest);
        Family::make(memo, level, coord, 0)
    };
    let first = parts::take();
    let mut kept = family.bricks.len();
    for &child in &family.plants {
        let brick = {
            let _part = parts::scope(Part::Plants);
            memo.plant_brick(level - 1, child)
        };
        if !brick.is_air() {
            // The loader asks this of a Plant brick that it keeps.
            memo.solid_below(level - 1, child);
            if !family.bricks.iter().any(|(c, ..)| *c == child) {
                kept += 1;
            }
        }
    }
    let second = parts::take();
    let made = family.generated + family.plants.len();

    let mut time = [0.0; KINDS];
    for (kind, ns) in first.into_iter().enumerate() {
        time[kind] += ns as f64 * 1e-9;
    }
    for (kind, ns) in second.into_iter().enumerate() {
        let ground = OF_THE_GROUND.iter().any(|&part| part as usize == kind);
        time[if ground { REPLANT } else { kind }] += ns as f64 * 1e-9;
    }
    let past = brick_distance(camera, level, coord) > PAST;
    for (tally, _) in out.iter_mut().zip(splits).filter(|(_, split)| **split) {
        for side in [Some(0), past.then_some(1)].into_iter().flatten() {
            tally.made[side] += made as f64;
            tally.kept[side] += kept as f64;
            for (sum, &took) in tally.time.iter_mut().zip(&time) {
                sum[side] += took;
            }
        }
    }
}

/// Column `index` of the sample of `level` round `camera`, weighted so that the mean of the
/// columns is the whole disc.
fn column(
    planet: &Planet,
    source: &PlanetSource,
    camera: [f64; 3],
    level: usize,
    index: u64,
    patch: i32,
) -> Column {
    let mut out = Column::default();
    let memo = Memoized::with_slots(Own::new(source), 4096);
    let sea = planet.sea_radius();
    let width = f64::from(8u32 << level);
    let settings = SETTINGS.map(|(name, near, far)| bands(name, near, far));
    let widest = settings[0];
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
            let splits = settings.map(|b| b.split(level, distance, None));
            if splits.iter().any(|&s| s) && seen.in_cap(level, brick, false) {
                family(&memo, camera, level, brick, &splits, &mut out);
            }
        }
    }

    // A point picks a column by the part of the cap that the column covers, so this is how many
    // columns the point stands for.
    let cap = TAU * (1.0 - widest_angle.cos());
    let weight = cap * r * r * d[axis].abs() / (width * width) / f64::from(patch * patch);
    let mut weighted = Column::default();
    for (sum, tally) in weighted.iter_mut().zip(&out) {
        sum.add(tally, weight);
    }
    weighted
}

/// `[place][level][setting]`, the sums of one round's columns over their number.
type Round = Vec<Vec<Column>>;

fn report(
    cameras: &[Camera],
    depth: &str,
    rounds: &[Round],
    columns: usize,
    out: &str,
    print: bool,
) {
    let table = |line: String| {
        if print {
            println!("{line}");
        }
    };
    let n = rounds.len() as f64;
    let mut csv = String::from(
        "place,plant_depth,setting,level,columns,made,made_past,kept,kept_past,cpu_s,cpu_past_s",
    );
    for name in NAMES {
        let _ = write!(csv, ",{name}_s,{name}_past_s");
    }
    csv.push('\n');
    table(format!(
        "\n{depth} plants, after {} rounds ({} columns a level)\n\
         saved: bricks made and CPU time against setting 0.8, today's on the 4090\n\
         past: the part of the CPU time that is past 100 m\n\
         g: plain ground and proofs past 100 m, over all the making (+- 2 standard errors)\n\
         g_max: the same with all that a skin might also remove",
        rounds.len(),
        rounds.len() * columns
    ));
    table("place   setting       made       kept    cpu_s  made_saved  cpu_saved   past      g    +-   g_max".to_string());
    for (place, camera) in cameras.iter().enumerate() {
        let place_name = camera.name;
        let mut today = Tally::default();
        for (setting, (name, ..)) in SETTINGS.iter().enumerate() {
            let mut total = Tally::default();
            // Of each round: the time that a skin would remove, and all the time.
            let mut of_g = Vec::with_capacity(rounds.len());
            for round in rounds {
                let mut sum = Tally::default();
                for level in &round[place] {
                    sum.add(&level[setting], 1.0);
                }
                of_g.push((sum.sum(&SKIN, 1), sum.seconds(0)));
                total.add(&sum, 1.0 / n);
            }
            if setting == 0 {
                today = total;
            }
            // g is a ratio of two totals: its error is that of `skin - g * all`, over `all`.
            let error = if rounds.len() > 1 {
                let g = total.share();
                let var = of_g
                    .iter()
                    .map(|(skin, all)| (skin - g * all).powi(2))
                    .sum::<f64>()
                    / (n - 1.0);
                let all = total.seconds(0).max(f64::MIN_POSITIVE);
                format!("{:.1}", 200.0 * (var / n).sqrt() / all)
            } else {
                String::from("-")
            };
            let saved = |now: f64, was: f64| 100.0 * (1.0 - now / was.max(f64::MIN_POSITIVE));
            table(format!(
                "{place_name:<7} {name:<7} {:>10.0} {:>10.0} {:>8.1} {:>10.1}% {:>9.1}% {:>5.1}% {:>5.1}% {error:>5} {:>6.1}%",
                total.made[0],
                total.kept[0],
                total.seconds(0),
                saved(total.made[0], today.made[0]),
                saved(total.seconds(0), today.seconds(0)),
                100.0 * total.seconds(1) / total.seconds(0).max(f64::MIN_POSITIVE),
                100.0 * total.share(),
                100.0 * total.share_at_most(),
            ));
            for level in 0..TOP {
                let mut t = Tally::default();
                for round in rounds {
                    t.add(&round[place][level][setting], 1.0 / n);
                }
                // `level` counts the parents from 1, so it is the children's level here.
                let _ = write!(
                    csv,
                    "{place_name},{depth},{name},{level},{},{:.0},{:.0},{:.0},{:.0},{:.3},{:.3}",
                    rounds.len() * columns,
                    t.made[0],
                    t.made[1],
                    t.kept[0],
                    t.kept[1],
                    t.seconds(0),
                    t.seconds(1),
                );
                for kind in t.time {
                    let _ = write!(csv, ",{:.3},{:.3}", kind[0], kind[1]);
                }
                csv.push('\n');
            }
        }
    }
    if let Err(why) = std::fs::write(out, csv) {
        eprintln!("could not write {out}: {why}");
    }
}

/// The most memory that this process has held, where the system says.
fn peak_memory() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    Some(line["VmHWM:".len()..].trim().to_string())
}

fn main() {
    let mut low = false;
    let mut max_seconds = 600.0;
    let mut fixed_rounds = None;
    let mut columns = 4usize;
    let mut patch = 1;
    let mut threads = machine::threads();
    let mut map_size = WORLD_MAP_SIZE;
    let mut out = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--quick" {
            columns = 1;
            max_seconds = 45.0;
            continue;
        }
        let value = args.next().unwrap_or_else(|| panic!("{arg} needs a value"));
        match arg.as_str() {
            "--plants" => {
                low = match value.as_str() {
                    "normal" => false,
                    "low" => true,
                    _ => panic!("--plants is normal or low"),
                }
            }
            "--max-seconds" => max_seconds = value.parse().expect("seconds"),
            "--rounds" => fixed_rounds = Some(value.parse::<usize>().expect("a number")),
            "--columns" => columns = value.parse().expect("a number"),
            "--patch" => patch = value.parse().expect("a number"),
            "--threads" => threads = value.parse().expect("a number"),
            "--map-size" => map_size = value.parse().expect("a number"),
            "--out" => out = Some(value),
            _ => panic!("unknown argument {arg}"),
        }
    }
    assert!(columns > 0, "--columns is at least 1");
    assert!(patch > 0, "--patch is at least 1");
    let depth = if low { "low-end" } else { "normal" };
    let out = out.unwrap_or_else(|| format!("far-cost-{}.csv", if low { "low" } else { "normal" }));

    let began = Instant::now();
    // Only the game's own map is read from and written to the game's cache.
    let dir = cache::default_dir().filter(|_| map_size == WORLD_MAP_SIZE);
    let map = cache::load_or_build(
        dir.as_deref(),
        SEED,
        map_size,
        WORLD_RADIUS,
        machine::threads(),
    )
    .map;
    // The 4090's quality levers and water, whatever machine this runs on, or those with the
    // low-end profile's last level of Plant shapes and its water.
    let (levers, water) = if low {
        let levers = Levers {
            plant_levels: PLANT_LEVELS_FLOOR,
            ..Levers::FULL
        };
        (levers, WaterTier::FLOOR)
    } else {
        (Levers::FULL, WaterTier::CEILING)
    };
    let planet = Planet::new(map)
        .with_water_reach(water.depth())
        .with_levers(levers);
    // Found once a Planet and kept: not part of any brick's cost. Before the clone, so that the
    // source has them too.
    planet.groves();
    let source = PlanetSource::new(planet.clone());
    let cameras = cameras(&planet);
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
        "map of {map_size} and places in {:.1} s; {depth} plants; {threads} threads",
        began.elapsed().as_secs_f64()
    );

    parts::enable();
    let sampling = Instant::now();
    let mut rounds: Vec<Round> = Vec::new();
    let mut told = Instant::now();
    loop {
        let round_began = Instant::now();
        let first = (rounds.len() * columns) as u64;
        let mut round = Vec::with_capacity(cameras.len());
        for camera in &cameras {
            let items: Vec<(usize, u64)> = (1..=TOP)
                .flat_map(|level| (0..columns as u64).map(move |i| (level, first + i)))
                .collect();
            // One column a piece; the sums are taken in the items' order.
            let made = machine::par_map(&items, 1, threads, |&(level, index)| {
                column(&planet, &source, camera.at, level, index, patch)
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
                    "round 1: {} done, {:.0} s",
                    camera.name,
                    sampling.elapsed().as_secs_f64()
                );
            }
        }
        rounds.push(round);
        let took = round_began.elapsed().as_secs_f64();
        let done = match fixed_rounds {
            Some(n) => rounds.len() >= n,
            None => sampling.elapsed().as_secs_f64() + 1.2 * took > max_seconds,
        };
        // The CSV after every round; the table once, at the end.
        report(&cameras, depth, &rounds, columns, &out, done);
        if done || told.elapsed().as_secs() >= 60 {
            told = Instant::now();
            println!(
                "{} rounds, the last {took:.1} s; {:.0} s of sampling",
                rounds.len(),
                sampling.elapsed().as_secs_f64()
            );
        }
        if done {
            break;
        }
    }
    println!("every level of every setting: {out}");
    if let Some(peak) = peak_memory() {
        println!("peak memory of this process: {peak}");
    }
}
