//! Trial #561, not for main: ground tiles in whole numbers, on the CPU.
//!
//! `cargo run --release -p planet-gen --example ground_tiles -- split [--runs N] [--reach-m M]
//! [--places range,gorge,...] [--no-ring]`
//!
//! `split` says where today's time goes at each place, at 1 and at all threads:
//!
//! * **jobs**: the streaming load of the ground within `--reach-m` (100 m) of a player standing
//!   there, as the loader makes it (`children_generated` and `children_water` over a `Memoized`
//!   source), level 5 down to level 0 in the LOD bands of a 1440p view.
//! * **ring**: the start-up ring, `Planet::crust_coords` 20 m round the place, every brick made
//!   with no proofs (`Planet::crust_around`).
//!
//! `tiles [--runs N] [--places ...] [--check 4,1]` builds the tiles that the ring's and the jobs'
//! bricks read, fills those bricks' terrain from them and makes today's terrain of the same bricks,
//! alternated `--runs` times at all threads (and once at each `--check` count, which must give the
//! same hash).
//!
//! `pictures --out DIR` draws each place's terrain, today's beside the tiles', with no Plants.
//!
//! The stages' times are summed over the threads that did the work (wall time inside each, so a
//! busy machine inflates them alike); their shares are the figure.

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

use brick_store::{
    Brick, BrickCoord, BrickSource, Material, Memoized, VOXELS_PER_METRE, WaterEntry,
    children_generated, children_water,
};
use materials::MaterialTable;
use planet_gen::planet::tiles::{Tile, TileKey, Tiles};
use planet_gen::planet::trial::{Split, timed};
use planet_gen::planet::{Planet, PlanetSource, WATER, bricks_worked_out};
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WORLD_MAP_SIZE, WorldMap, cache, scaling};

/// The client's seed (`bins/client`).
const SEED: u64 = 0xB4A7_A9AC;
/// The farthest that level 0 is drawn on a 1440p view, in Voxels (the audit's `d0`): level L is
/// drawn from `2^L d0` to `2^(L+1) d0`.
const D0: f64 = 1028.2;
/// The level of the jobs load's roots.
const TOP: usize = 5;
/// The start-up ring's radius, in Voxels (`SPAWN_REACH`, 20 m).
const RING: i32 = 400;

// ---------------------------------------------------------------- the places

/// The five places of the audit (a range, a gorge, a coast, a Biome border, strata cliffs), and
/// the Spawn, where the 6.48 s of the start-up ring was measured.
fn places(planet: &Planet) -> Vec<(&'static str, [f64; 3])> {
    let (highest, coast, border) = fixed_places(planet.map());
    // `province canyon` of `client lookdev` (`bins/client/src/bench/lookdev/province_shots.rs`).
    let gorge = ground_under(
        planet,
        [-1_788_432.034_969, 476_661.725_636, 772_563.225_045],
    );
    // `strata_view OUT canyon --search-only`: the canyon wall with the most strata, face 1 texel
    // (106, 3629) of the 4096 map.
    let cliffs = ground_under(planet, planet.map().texel_direction(1, 106, 3629));
    let range = ground_under(
        planet,
        planet
            .map()
            .texel_direction(highest.0, highest.1, highest.2),
    );
    let coast = ground_under(
        planet,
        planet.map().texel_direction(coast.0, coast.1, coast.2),
    );
    let a = planet.map().texel_direction(border.0, border.1, border.2);
    let b = planet
        .map()
        .texel_direction(border.0, border.1 + 1, border.2);
    let border = ground_under(planet, [0, 1, 2].map(|k| a[k] + b[k]));
    vec![
        ("range", range),
        ("gorge", gorge),
        ("coast", coast),
        ("border", border),
        ("cliffs", cliffs),
        ("spawn", planet.spawn()),
    ]
}

/// The point of the ground on the line from the Planet's centre through `through`.
fn ground_under(planet: &Planet, through: [f64; 3]) -> [f64; 3] {
    let length = through.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = through.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

type Texel = (usize, u32, u32);

/// The highest texel, a coast texel and a Biome border texel, picked as `gen_cost` picks them.
fn fixed_places(map: &WorldMap) -> (Texel, Texel, Texel) {
    let size = map.size();
    let mut highest = (0, 0, 0);
    let mut high = i16::MIN;
    let mut coast = Vec::new();
    let mut borders = Vec::new();
    for face in 0..6 {
        for j in 1..size - 1 {
            for i in 1..size - 1 {
                let texel = map.texel(face, i, j);
                if texel.elevation > high {
                    high = texel.elevation;
                    highest = (face, i, j);
                }
                if texel.elevation < SEA_LEVEL {
                    continue;
                }
                if texel.drainage < 100 {
                    let next = map.texel(face, i + 1, j);
                    if next.biome != texel.biome
                        && next.elevation >= SEA_LEVEL
                        && next.drainage < 100
                        && next.lake == NO_LAKE
                        && texel.lake == NO_LAKE
                    {
                        borders.push((face, i, j));
                    }
                }
                let sea_beside = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                    .into_iter()
                    .any(|(a, b)| map.texel(face, a, b).elevation < SEA_LEVEL);
                if sea_beside {
                    coast.push((face, i, j));
                }
            }
        }
    }
    let middle = |of: &[Texel]| of.get(of.len() / 2).copied().unwrap_or(highest);
    (highest, middle(&coast), middle(&borders))
}

// ---------------------------------------------------------------- today's source, timed

thread_local! {
    static SPLIT: RefCell<Split> = RefCell::new(Split::default());
    /// The bricks this thread has been asked for: what a load makes.
    static ASKED: RefCell<Vec<(usize, BrickCoord)>> = const { RefCell::new(Vec::new()) };
}

fn note(add: impl FnOnce(&mut Split)) {
    SPLIT.with(|split| add(&mut split.borrow_mut()));
}

/// What this thread has noted since it last asked.
fn drain() -> Split {
    SPLIT.with(|split| std::mem::take(&mut *split.borrow_mut()))
}

/// [`PlanetSource`] with each answer timed into this thread's [`Split`].
#[derive(Debug)]
struct Timed {
    planet: Planet,
    inner: PlanetSource,
}

impl Timed {
    fn proof(&self, ask: impl FnOnce() -> bool) -> bool {
        let mut nanos = 0;
        let answer = timed(&mut nanos, ask);
        note(|split| split.proofs += nanos);
        answer
    }
}

impl BrickSource for Timed {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        ASKED.with(|asked| asked.borrow_mut().push((level, coord)));
        let mut split = Split::default();
        let brick = self.planet.brick_split(level, coord, &mut split);
        note(|sum| sum.add(split));
        brick
    }

    fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.proof(|| self.inner.solid_below(level, coord))
    }

    fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
        self.proof(|| self.inner.air_below(level, coord))
    }

    fn builds_to_find_air(&self) -> bool {
        self.inner.builds_to_find_air()
    }

    fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        self.proof(|| self.inner.clear_water(level, coord))
    }

    fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        self.proof(|| self.inner.see_through(level, coord))
    }

    fn water_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        self.proof(|| self.inner.water_in_reach(level, coord))
    }

    fn water(&self, level: usize, coord: BrickCoord, brick: &Brick) -> Option<WaterEntry> {
        let mut nanos = 0;
        let entry = timed(&mut nanos, || self.inner.water(level, coord, brick));
        note(|split| split.rest += nanos);
        entry
    }
}

// ---------------------------------------------------------------- the two loads

/// What one load made and what it cost.
#[derive(Clone, Copy, Debug, Default)]
struct Load {
    wall: f64,
    cpu: f64,
    generated: usize,
    kept: usize,
    split: Split,
    hash: u64,
}

fn mix(hash: u64, with: u64) -> u64 {
    (hash ^ with)
        .wrapping_mul(0x0000_0100_0000_01b3)
        .rotate_left(17)
}

fn brick_hash(coord: BrickCoord, brick: &Brick) -> u64 {
    coord
        .0
        .iter()
        .fold(brick.content_hash(), |hash, &c| mix(hash, c as u64))
}

/// The distance from `at` to the box of the brick at `coord` of `level`, in Voxels.
fn distance(at: [f64; 3], level: usize, coord: BrickCoord) -> f64 {
    let size = f64::from(8_i32 << level);
    (0..3)
        .map(|a| {
            let low = f64::from(coord.0[a]) * size;
            (low - at[a]).max(at[a] - (low + size)).max(0.0).powi(2)
        })
        .sum::<f64>()
        .sqrt()
}

fn jobs(
    planet: &Planet,
    at: [f64; 3],
    reach: f64,
    threads: usize,
) -> (Load, Vec<(usize, BrickCoord)>) {
    let mut asked = Vec::new();
    let source = Memoized::new(Timed {
        planet: planet.clone(),
        inner: PlanetSource::new(planet.clone()),
    });
    let mut load = Load::default();
    let cpu = cpu_seconds();
    let started = Instant::now();

    // The roots: the level-5 bricks within reach that can hold a surface.
    let size = f64::from(8_i32 << TOP);
    let low = at.map(|c| ((c - reach) / size).floor() as i32);
    let high = at.map(|c| ((c + reach) / size).floor() as i32);
    let mut candidates = Vec::new();
    for z in low[2]..=high[2] {
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                let coord = BrickCoord([x, y, z]);
                if distance(at, TOP, coord) < reach {
                    candidates.push(coord);
                }
            }
        }
    }
    let mut parents = Vec::new();
    for (kept, split) in machine::par_pieces(candidates.len().div_ceil(64), threads, |piece| {
        drain();
        let kept: Vec<BrickCoord> = candidates[piece * 64..candidates.len().min(piece * 64 + 64)]
            .iter()
            .copied()
            .filter(|&coord| {
                !source.air_below(TOP, coord)
                    && !(source.solid_below(TOP, coord)
                        && (0..6).all(|face| {
                            let mut next = coord.0;
                            next[face / 2] += if face % 2 == 0 { -1 } else { 1 };
                            source.solid_below(TOP, BrickCoord(next))
                        }))
            })
            .collect();
        (kept, drain())
    }) {
        parents.extend(kept);
        load.split.add(split);
    }

    for level in (1..=TOP).rev() {
        let band = reach.min(D0 * f64::from(1_u32 << (level - 1)));
        parents.retain(|&coord| distance(at, level, coord) < band);
        let pieces = machine::par_pieces(parents.len().div_ceil(8), threads, |piece| {
            drain();
            ASKED.with(|asked| asked.borrow_mut().clear());
            let mut children = Vec::new();
            let (mut generated, mut kept, mut hash) = (0, 0, 0);
            for &parent in &parents[piece * 8..parents.len().min(piece * 8 + 8)] {
                let (bricks, made) = children_generated(&source, level, parent, |_| false);
                generated += made;
                std::hint::black_box(children_water(&source, level - 1, &bricks));
                kept += bricks.len();
                for (coord, brick, solid) in bricks {
                    hash = mix(hash, brick_hash(coord, &brick));
                    if !solid {
                        children.push(coord);
                    }
                }
            }
            let made = ASKED.with(|asked| std::mem::take(&mut *asked.borrow_mut()));
            (children, generated, kept, hash, drain(), made)
        });
        let mut next = Vec::new();
        for (children, generated, kept, hash, split, made) in pieces {
            asked.extend(made);
            next.extend(children);
            load.generated += generated;
            load.kept += kept;
            load.hash = mix(load.hash, hash);
            load.split.add(split);
        }
        parents = next;
    }
    load.wall = started.elapsed().as_secs_f64();
    load.cpu = cpu_seconds() - cpu;
    (load, asked)
}

fn ring(planet: &Planet, at: [f64; 3], threads: usize) -> Load {
    let coords = planet.crust_coords(at, RING);
    let mut load = Load::default();
    let cpu = cpu_seconds();
    let started = Instant::now();
    let pieces = machine::par_pieces(coords.len().div_ceil(256), threads, |piece| {
        let mut split = Split::default();
        let (mut kept, mut hash) = (0, 0);
        for &coord in &coords[piece * 256..coords.len().min(piece * 256 + 256)] {
            let brick = planet.brick_split(0, coord, &mut split);
            if !brick.is_air() {
                kept += 1;
                hash = mix(hash, brick_hash(coord, &brick));
            }
        }
        (kept, hash, split)
    });
    for (kept, hash, split) in pieces {
        load.kept += kept;
        load.hash = mix(load.hash, hash);
        load.split.add(split);
    }
    load.generated = coords.len();
    load.wall = started.elapsed().as_secs_f64();
    load.cpu = cpu_seconds() - cpu;
    load
}

/// The CPU seconds this process has used, on all its threads.
#[cfg(windows)]
fn cpu_seconds() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let zero = FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    };
    let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
    // SAFETY: the four out-pointers are to locals of the type asked for.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        );
    }
    let seconds = |t: FILETIME| {
        (u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime)) as f64 * 1e-7
    };
    seconds(kernel) + seconds(user)
}

#[cfg(not(windows))]
fn cpu_seconds() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap_or_default();
    let after = stat.rfind(')').map_or("", |at| &stat[at + 2..]);
    let mut fields = after.split(' ').skip(11).map(|f| f.parse().unwrap_or(0.0));
    (fields.next().unwrap_or(0.0) + fields.next().unwrap_or(0.0)) / 100.0
}

// ---------------------------------------------------------------- `split`

fn print_load(place: &str, what: &str, threads: usize, runs: &mut [Load]) {
    runs.sort_by(|a, b| a.wall.total_cmp(&b.wall));
    let load = runs[runs.len() / 2];
    let split = load.split;
    let sum = (split.proofs + split.terrain + split.trees + split.rest).max(1) as f64;
    let share = |nanos: u64| 100.0 * nanos as f64 / sum;
    println!(
        "| {place} | {what} | {threads} | {:.2} | {:.1} | {} | {} | {:.0}% | {:.0}% | {:.0}% | {:.0}% | {:.1} | {:016x} |",
        load.wall,
        load.cpu,
        load.generated,
        load.kept,
        share(split.proofs),
        share(split.terrain),
        share(split.trees),
        share(split.rest),
        1e6 * load.cpu / load.generated.max(1) as f64,
        load.hash,
    );
    assert!(
        runs.iter().all(|run| run.hash == load.hash),
        "{place} {what}: the runs do not agree"
    );
}

/// `brick_split` gives the brick that `PlanetSource` gives: checked on every 101st brick of a ring.
fn check_split(planet: &Planet, at: [f64; 3]) {
    let source = PlanetSource::new(planet.clone());
    let mut checked = 0;
    for coord in planet.crust_coords(at, RING).into_iter().step_by(101) {
        let mut split = Split::default();
        for level in [0, 1, 3] {
            let coord = BrickCoord(coord.0.map(|c| c >> level));
            assert!(
                planet.brick_split(level, coord, &mut split) == source.brick(level, coord),
                "brick_split differs at level {level} {coord:?}"
            );
        }
        checked += 1;
    }
    println!("brick_split = PlanetSource::brick on {checked} bricks at levels 0, 1 and 3");
}

// ---------------------------------------------------------------- `tiles`

/// The tiles made so far, for any thread: each is made once, by the first that asks.
#[derive(Default)]
struct TileCache {
    made: Mutex<HashMap<TileKey, Arc<OnceLock<Arc<Tile>>>>>,
}

impl TileCache {
    fn get(&self, planet: &Planet, key: TileKey) -> Arc<Tile> {
        let slot = self
            .made
            .lock()
            .expect("tiles")
            .entry(key)
            .or_default()
            .clone();
        slot.get_or_init(|| Arc::new(planet.tile(key))).clone()
    }

    /// The brick from the tiles, or from today's path where it stays there.
    fn brick(&self, planet: &Planet, level: usize, coord: BrickCoord) -> Brick {
        let mut keys = Vec::new();
        planet.tile_keys(level, coord, &mut keys);
        let tiles: Tiles = keys
            .into_iter()
            .map(|key| (key, self.get(planet, key)))
            .collect();
        planet
            .brick_from_tiles(level, coord, &tiles)
            .map_or_else(|| planet.terrain_only(level, coord), |filled| filled.brick)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Cost {
    wall: f64,
    cpu: f64,
}

fn clocked<R>(run: impl FnOnce() -> R) -> (R, Cost) {
    let cpu = cpu_seconds();
    let started = Instant::now();
    let result = run();
    let cost = Cost {
        wall: started.elapsed().as_secs_f64(),
        cpu: cpu_seconds() - cpu,
    };
    (result, cost)
}

fn median(costs: &mut [Cost]) -> Cost {
    costs.sort_by(|a, b| a.wall.total_cmp(&b.wall));
    costs[costs.len() / 2]
}

/// The tiles that `coords` of `level` read, made on `threads`.
fn make_tiles(planet: &Planet, level: usize, coords: &[BrickCoord], threads: usize) -> Tiles {
    let mut keys: Vec<TileKey> = machine::par_pieces(coords.len().div_ceil(1024), threads, |p| {
        let mut keys = Vec::new();
        for &coord in &coords[p * 1024..coords.len().min(p * 1024 + 1024)] {
            planet.tile_keys(level, coord, &mut keys);
        }
        keys.sort_unstable();
        keys.dedup();
        keys
    })
    .concat();
    keys.sort_unstable();
    keys.dedup();
    let made = machine::par_map(&keys, 1, threads, |&key| Arc::new(planet.tile(key)));
    keys.into_iter().zip(made).collect()
}

/// What filling `coords` from `tiles` made: the hash, how many the ranges alone decided and how
/// many stayed on today's path.
fn fill(
    planet: &Planet,
    level: usize,
    coords: &[BrickCoord],
    tiles: &Tiles,
    threads: usize,
) -> (u64, usize, usize) {
    machine::par_pieces(coords.len().div_ceil(256), threads, |p| {
        let (mut hash, mut decided, mut back) = (0, 0, 0);
        for &coord in &coords[p * 256..coords.len().min(p * 256 + 256)] {
            let brick = match planet.brick_from_tiles(level, coord, tiles) {
                Some(filled) => {
                    decided += usize::from(filled.decided);
                    filled.brick
                }
                None => {
                    back += 1;
                    planet.terrain_only(level, coord)
                }
            };
            hash = mix(hash, brick_hash(coord, &brick));
        }
        (hash, decided, back)
    })
    .into_iter()
    .fold((0, 0, 0), |a, b| (mix(a.0, b.0), a.1 + b.1, a.2 + b.2))
}

/// Today's terrain of `coords`: the hash, and how many today's shortcuts decided.
fn today(planet: &Planet, level: usize, coords: &[BrickCoord], threads: usize) -> (u64, usize) {
    machine::par_pieces(coords.len().div_ceil(256), threads, |p| {
        let before = bricks_worked_out();
        let mut hash = 0;
        let slice = &coords[p * 256..coords.len().min(p * 256 + 256)];
        for &coord in slice {
            let brick = planet.terrain_only(level, coord);
            hash = mix(hash, brick_hash(coord, &brick));
        }
        (hash, slice.len() - (bricks_worked_out() - before))
    })
    .into_iter()
    .fold((0, 0), |a, b| (mix(a.0, b.0), a.1 + b.1))
}

#[derive(Clone, Copy, Debug, Default)]
struct Differ {
    /// Bricks whose Voxels differ, and Voxels that are air, water or rock in one and not the
    /// other, and rock of another Material.
    bricks: usize,
    shape: usize,
    material: usize,
    /// Bricks that today are not all one thing: what a difference is a share of.
    mixed: usize,
}

fn differ(planet: &Planet, level: usize, coords: &[BrickCoord], tiles: &Tiles) -> Differ {
    let class = |m: Option<Material>| match m {
        None => 0,
        Some(m) if m == WATER => 1,
        Some(_) => 2,
    };
    machine::par_pieces(coords.len().div_ceil(256), machine::threads(), |p| {
        let mut sum = Differ::default();
        for &coord in &coords[p * 256..coords.len().min(p * 256 + 256)] {
            let old = planet.terrain_only(level, coord);
            sum.mixed += usize::from(!old.is_uniform());
            let Some(new) = planet.brick_from_tiles(level, coord, tiles) else {
                continue;
            };
            let before = (sum.shape, sum.material);
            for i in 0..512 {
                let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
                let (a, b) = (old.get(local), new.brick.get(local));
                if class(a) != class(b) {
                    sum.shape += 1;
                } else if a != b {
                    sum.material += 1;
                }
            }
            sum.bricks += usize::from(before != (sum.shape, sum.material));
        }
        sum
    })
    .into_iter()
    .fold(Differ::default(), |a, b| Differ {
        bricks: a.bricks + b.bricks,
        shape: a.shape + b.shape,
        material: a.material + b.material,
        mixed: a.mixed + b.mixed,
    })
}

fn tiles_run(planet: &Planet, options: &Options) {
    let all = machine::threads();
    println!(
        "| place | load | level | bricks | tiles | tile CPU ms | tiles MiB | tiles hash | tiles wall s | tiles CPU s | fill wall s | fill CPU s | today wall s | today CPU s | decided by tile | decided today | left to today | bricks differ | mixed today | shape Voxels | Material Voxels | fill hash | today hash |"
    );
    println!(
        "|---|---|--:|--:|--:|--:|--:|---|---:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|---|"
    );
    for (name, at) in places(planet) {
        if !options.wants(name) {
            continue;
        }
        let reach = options.reach_m * f64::from(VOXELS_PER_METRE as f32);
        let (_, asked) = jobs(planet, at, reach, all);
        let mut loads: Vec<(&str, usize, Vec<BrickCoord>)> = Vec::new();
        if options.ring {
            loads.push(("ring", 0, planet.crust_coords(at, RING)));
        }
        for level in 0..TOP {
            let coords = asked
                .iter()
                .filter(|(l, _)| *l == level)
                .map(|&(_, coord)| coord)
                .collect();
            loads.push(("jobs", level, coords));
        }
        for (load, level, coords) in loads {
            let (mut make, mut filled, mut old) = (Vec::new(), Vec::new(), Vec::new());
            let mut hashes = Vec::new();
            let (mut decided, mut back, mut old_decided) = (0, 0, 0);
            let mut today_hash = 0;
            let mut tiles = Tiles::new();
            for _ in 0..options.runs {
                let (made, cost) = clocked(|| make_tiles(planet, level, &coords, all));
                make.push(cost);
                tiles = made;
                let ((hash, d, b), cost) = clocked(|| fill(planet, level, &coords, &tiles, all));
                filled.push(cost);
                hashes.push(hash);
                (decided, back) = (d, b);
                let ((hash, d), cost) = clocked(|| today(planet, level, &coords, all));
                old.push(cost);
                today_hash = hash;
                old_decided = d;
            }
            let hash_of = |tiles: &Tiles| {
                let mut keys: Vec<&TileKey> = tiles.keys().collect();
                keys.sort_unstable();
                keys.into_iter()
                    .fold(0, |hash, key| mix(hash, tiles[key].hash()))
            };
            let tile_hash = hash_of(&tiles);
            for &threads in &options.check {
                let again = make_tiles(planet, level, &coords, threads);
                assert!(
                    hash_of(&again) == tile_hash,
                    "{name} {load} {level}: tiles differ at {threads} threads"
                );
                hashes.push(fill(planet, level, &coords, &again, threads).0);
            }
            assert!(
                hashes.windows(2).all(|pair| pair[0] == pair[1]),
                "{name} {load} {level}: the bricks differ between runs or threads"
            );
            let d = differ(planet, level, &coords, &tiles);
            let (make, filled, old) = (median(&mut make), median(&mut filled), median(&mut old));
            let count = coords.len().max(1) as f64;
            println!(
                "| {name} | {load} | {level} | {} | {} | {:.2} | {:.1} | {:016x} | {:.2} | {:.1} | {:.2} | {:.1} | {:.2} | {:.1} | {:.1}% | {:.1}% | {:.1}% | {} | {} | {} | {} | {:016x} | {:016x} |",
                coords.len(),
                tiles.len(),
                1e3 * make.cpu / tiles.len().max(1) as f64,
                (tiles.len() * Tile::BYTES) as f64 / f64::from(1 << 20),
                tile_hash,
                make.wall,
                make.cpu,
                filled.wall,
                filled.cpu,
                old.wall,
                old.cpu,
                100.0 * decided as f64 / count,
                100.0 * old_decided as f64 / count,
                100.0 * back as f64 / count,
                d.bricks,
                d.mixed,
                d.shape,
                d.material,
                hashes[0],
                today_hash,
            );
        }
    }
}

// ---------------------------------------------------------------- `pictures`

type V = [f64; 3];

fn add(a: V, b: V, t: f64) -> V {
    [a[0] + b[0] * t, a[1] + b[1] * t, a[2] + b[2] * t]
}

fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: V) -> V {
    let length = dot(a, a).sqrt();
    a.map(|c| c / length)
}

type BrickMap = HashMap<(usize, BrickCoord), Arc<Brick>>;

/// The bricks of one world, today's or the tiles', made as the rays ask.
struct World<'a> {
    planet: &'a Planet,
    tiles: Option<&'a TileCache>,
    bricks: Vec<Mutex<BrickMap>>,
}

impl<'a> World<'a> {
    fn new(planet: &'a Planet, tiles: Option<&'a TileCache>) -> World<'a> {
        World {
            planet,
            tiles,
            bricks: (0..64).map(|_| Mutex::default()).collect(),
        }
    }

    fn brick(&self, level: usize, coord: BrickCoord) -> Arc<Brick> {
        let shard = coord.0.iter().fold(level as u64, |h, &c| mix(h, c as u64)) % 64;
        let shard = &self.bricks[shard as usize];
        if let Some(brick) = shard.lock().expect("bricks").get(&(level, coord)) {
            return brick.clone();
        }
        let brick = Arc::new(match self.tiles {
            Some(tiles) => tiles.brick(self.planet, level, coord),
            None => self.planet.terrain_only(level, coord),
        });
        shard
            .lock()
            .expect("bricks")
            .entry((level, coord))
            .or_insert(brick)
            .clone()
    }

    /// The first Voxel that the ray from `eye` along `way` meets within `far`: its distance, its
    /// Material and the face it came in by. Level 0 to 60 m, and a level coarser each time the
    /// distance doubles, to level 4.
    fn cast(&self, eye: V, way: V, far: f64) -> Option<(f64, Material, V)> {
        let mut t = 0.0;
        let mut face = [0.0; 3];
        let mut last: Option<(usize, BrickCoord, Arc<Brick>)> = None;
        while t < far {
            let level = (0..4)
                .take_while(|l| t >= 1200.0 * f64::from(1 << l))
                .count();
            let size = f64::from(1 << level);
            let p = add(eye, way, t + 1e-4);
            let cell = p.map(|c| (c / size).floor() as i32);
            let coord = BrickCoord(cell.map(|c| c.div_euclid(8)));
            if !matches!(&last, Some((l, c, _)) if *l == level && *c == coord) {
                last = Some((level, coord, self.brick(level, coord)));
            }
            let brick = &last.as_ref().expect("just put").2;
            let air = brick.is_air();
            if !air && let Some(material) = brick.get(cell.map(|c| c.rem_euclid(8) as u8)) {
                return Some((t, material, face));
            }
            // To where the ray leaves this Voxel, or this brick of air.
            let step = if air { 8.0 * size } else { size };
            let mut leave = f64::INFINITY;
            for a in 0..3 {
                if way[a] == 0.0 {
                    continue;
                }
                let edge = ((p[a] / step).floor() + f64::from(u8::from(way[a] > 0.0))) * step;
                let to = (edge - eye[a]) / way[a];
                if to < leave {
                    leave = to;
                    face = [0.0; 3];
                    face[a] = -way[a].signum();
                }
            }
            t = leave.max(t + 1e-3);
        }
        None
    }
}

struct Camera {
    eye: V,
    forward: V,
    right: V,
    up: V,
    sun: V,
}

/// A view of the place from 30 m back and 14 m up, looking the way the ground falls from it.
fn camera(planet: &Planet, at: V) -> Camera {
    let up = unit(at);
    let east = unit(cross([0.0, 0.0, 1.0], up));
    let north = cross(up, east);
    let around = |k: i32| {
        let angle = f64::from(k) * std::f64::consts::TAU / 16.0;
        add(east.map(|c| c * angle.cos()), north, angle.sin())
    };
    let height = |way: V| planet.ground_height(add(at, way, 1200.0));
    let way = (0..16)
        .map(around)
        .min_by(|&a, &b| height(a).total_cmp(&height(b)))
        .unwrap_or(east);
    let behind = ground_under(planet, add(at, way, -600.0));
    let floor = dot(behind, behind).sqrt().max(planet.sea_radius());
    let eye_radius = (floor + 280.0).max(dot(at, at).sqrt() + 280.0);
    let eye = unit(behind).map(|c| c * eye_radius);
    let forward = unit(add(add(at, way, 600.0), eye, -1.0));
    let right = unit(cross(forward, up));
    Camera {
        eye,
        forward,
        right,
        up: cross(right, forward),
        sun: unit(add(add(up, east, 0.6), north, 0.35)),
    }
}

const WIDE: usize = 960;
const HIGH: usize = 540;

fn render(world: &World, camera: &Camera) -> Vec<u8> {
    let materials = MaterialTable::built_in();
    let lens = 35.0_f64.to_radians().tan();
    machine::par_pieces(HIGH, machine::threads(), |row| {
        let mut out = Vec::with_capacity(3 * WIDE);
        for column in 0..WIDE {
            let x = lens * (2.0 * (column as f64 + 0.5) / WIDE as f64 - 1.0);
            let y =
                lens * (1.0 - 2.0 * (row as f64 + 0.5) / HIGH as f64) * HIGH as f64 / WIDE as f64;
            let way = unit(add(add(camera.forward, camera.right, x), camera.up, y));
            let sky = [0.55, 0.70, 0.90];
            let colour = match world.cast(camera.eye, way, 12_000.0) {
                None => sky,
                Some((t, material, face)) => {
                    let base = materials
                        .get(material)
                        .map_or([0.5; 3], |def| def.colour.map(f64::from));
                    let hit = add(camera.eye, way, t - 0.05);
                    let facing = dot(face, camera.sun).max(0.0);
                    let lit = facing > 0.0
                        && world.cast(add(hit, face, 0.1), camera.sun, 600.0).is_none();
                    let light = 0.35
                        + 0.1 * dot(face, unit(camera.eye)).max(0.0)
                        + if lit { 0.75 * facing } else { 0.0 };
                    let haze = (t / 16_000.0).min(0.7);
                    std::array::from_fn(|c| base[c] * light * (1.0 - haze) + sky[c] * haze)
                }
            };
            // The Material table's colours are linear.
            out.extend(colour.map(|c: f64| (c.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8));
        }
        out
    })
    .concat()
}

/// Today's picture on the left, the tiles' on the right.
fn pictures(planet: &Planet, options: &Options) {
    std::fs::create_dir_all(&options.out).expect("the pictures' folder");
    for (name, at) in places(planet) {
        if !options.wants(name) {
            continue;
        }
        let tiles = TileCache::default();
        let view = camera(planet, at);
        let old = render(&World::new(planet, None), &view);
        let new = render(&World::new(planet, Some(&tiles)), &view);
        let gap = 8;
        let wide = 2 * WIDE + gap;
        let mut both = vec![255_u8; 3 * wide * HIGH];
        for row in 0..HIGH {
            let line = &mut both[3 * wide * row..][..3 * wide];
            line[..3 * WIDE].copy_from_slice(&old[3 * WIDE * row..][..3 * WIDE]);
            line[3 * (WIDE + gap)..].copy_from_slice(&new[3 * WIDE * row..][..3 * WIDE]);
        }
        let path = options.out.join(format!("{name}.png"));
        let file = std::io::BufWriter::new(std::fs::File::create(&path).expect("the picture"));
        let mut encoder = png::Encoder::new(file, wide as u32, HIGH as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&both))
            .expect("the picture");
        let changed = old
            .as_chunks::<3>()
            .0
            .iter()
            .zip(new.as_chunks::<3>().0.iter())
            .filter(|(a, b)| a.iter().zip(b.iter()).any(|(&a, &b)| a.abs_diff(b) > 8))
            .count();
        let (worst, mean) = height_change(planet, at, options.reach_m, &tiles);
        println!(
            "{name}: {}; pixels changed {:.1}%; largest height change within {:.0} m {:.3} Voxel ({:.1} mm), mean {:.4} Voxel",
            path.display(),
            100.0 * changed as f64 / (WIDE * HIGH) as f64,
            options.reach_m,
            worst,
            worst * 50.0,
            mean,
        );
    }
}

/// The largest and the mean difference between today's ground height and the level-0 tiles',
/// every 25 cm of a square `reach_m` either way of the place, in Voxels.
fn height_change(planet: &Planet, at: V, reach_m: f64, tiles: &TileCache) -> (f64, f64) {
    let up = unit(at);
    let east = unit(cross([0.0, 0.0, 1.0], up));
    let north = cross(up, east);
    let steps = (reach_m * 4.0) as i32;
    let rows = machine::par_pieces((2 * steps + 1) as usize, machine::threads(), |row| {
        let (mut worst, mut sum) = (0.0_f64, 0.0);
        for column in -steps..=steps {
            let point = add(
                add(at, east, f64::from(column) * 5.0),
                north,
                f64::from(row as i32 - steps) * 5.0,
            );
            let direction = unit(point);
            let new = planet.tile_height(direction, 0, &|key| tiles.get(planet, key));
            let old = planet.ground_height(direction.map(|c| c * planet.sea_radius()));
            worst = worst.max((new - old).abs());
            sum += (new - old).abs();
        }
        (worst, sum)
    });
    let count = f64::from(2 * steps + 1).powi(2);
    let (worst, sum) = rows
        .into_iter()
        .fold((0.0_f64, 0.0), |a, b| (a.0.max(b.0), a.1 + b.1));
    (worst, sum / count)
}

// ---------------------------------------------------------------- options

struct Options {
    runs: usize,
    reach_m: f64,
    places: Option<Vec<String>>,
    ring: bool,
    out: PathBuf,
    /// The thread counts that `tiles` must give the same hash at, besides all of them.
    check: Vec<usize>,
}

impl Options {
    fn wants(&self, name: &str) -> bool {
        self.places
            .as_ref()
            .is_none_or(|wanted| wanted.iter().any(|w| w == name))
    }
}

fn split(planet: &Planet, options: &Options) {
    let all = machine::threads();
    let places = places(planet);
    check_split(planet, places[places.len() - 1].1);
    println!(
        "| place | load | threads | wall s | CPU s | made | kept | proofs | terrain | trees | rest | CPU µs/brick | hash |"
    );
    println!("|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|");
    for (name, at) in places {
        if options
            .places
            .as_ref()
            .is_some_and(|wanted| !wanted.iter().any(|w| w == name))
        {
            continue;
        }
        let reach = options.reach_m * f64::from(VOXELS_PER_METRE as f32);
        let mut hashes = [Vec::new(), Vec::new()];
        // One thread is minutes a run and only its shares are read: the spawn's only.
        let counts: Vec<usize> = if name == "spawn" {
            vec![all, 1]
        } else {
            vec![all]
        };
        for threads in counts {
            // One thread is minutes a run and only its shares are read: once.
            let count = if threads == 1 { 1 } else { options.runs };
            let mut runs: Vec<Load> = (0..count)
                .map(|_| jobs(planet, at, reach, threads).0)
                .collect();
            hashes[0].push(runs[0].hash);
            print_load(name, "jobs", threads, &mut runs);
            if options.ring {
                let mut runs: Vec<Load> = (0..count).map(|_| ring(planet, at, threads)).collect();
                hashes[1].push(runs[0].hash);
                print_load(name, "ring", threads, &mut runs);
            }
        }
        for hash in &hashes {
            assert!(
                hash.windows(2).all(|pair| pair[0] == pair[1]),
                "{name}: 1 and {all} threads do not agree"
            );
        }
    }
}

fn main() {
    let mut options = Options {
        runs: 3,
        reach_m: 100.0,
        places: None,
        ring: true,
        out: PathBuf::from("."),
        check: vec![4, 1],
    };
    let mut args = std::env::args().skip(1);
    let command = args.next().expect("a command: split");
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value");
        match arg.as_str() {
            "--runs" => options.runs = value().parse().expect("--runs N"),
            "--reach-m" => options.reach_m = value().parse().expect("--reach-m METRES"),
            "--places" => options.places = Some(value().split(',').map(str::to_owned).collect()),
            "--no-ring" => options.ring = false,
            "--out" => options.out = value().into(),
            "--check" => {
                options.check = value().split(',').filter_map(|n| n.parse().ok()).collect();
            }
            other => panic!("`{other}` is not an option (see the top of the file)"),
        }
    }
    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        SEED,
        WORLD_MAP_SIZE,
        scaling::radius_voxels(100),
        machine::threads(),
    );
    let planet = Planet::from_shared_map(Arc::new(loaded.map));
    match command.as_str() {
        "split" => split(&planet, &options),
        "tiles" => tiles_run(&planet, &options),
        "pictures" => pictures(&planet, &options),
        other => panic!("`{other}` is not a command"),
    }
}
