//! Trial #768, not for main: which region size to make, load, save and send ground in.
//!
//! `client regions-trial [--radius-m 100] [--runs 3] [--sizes 4,8,16,32] [--threads-check]`,
//! with `TRIAL_PLACE=coast` for the shore. It records one fill as today's client makes it, with
//! no spawn ring made before it, then makes the same ground again two ways: as today's jobs (one
//! parent brick's children each), and as whole regions of N x N x N bricks of one level, one job
//! each. It compares what is made, what is kept, what the regions add, the bytes on disk and in
//! memory, and what one Edit redoes.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::process::ExitCode;
use std::time::Instant;

use brick_store::{
    Brick, BrickCoord, BrickSource, BrickView, ChildAnswers, Material, Memoized, VOXELS_PER_METRE,
    WaterEntry, children_generated_plants, children_to_generate, children_water,
};
use planet_gen::planet::levers::Levers;
use planet_gen::planet::{Planet, PlanetSource, tangents};

use crate::loader::Arrival;
use crate::scene_trial::{record_from, within};

/// A brick's level and place.
type Key = (usize, BrickCoord);

/// Raw bytes a block of the #576 format is cut at.
const BLOCK: usize = 256 * 1024;
const ZSTD_LEVEL: i32 = 1;
/// Surface points along a height tile's edge (#561).
const TILE: f64 = 64.0;

/// The CPU time this thread has used, in milliseconds: not inflated by what else runs, which a
/// clock on the wall is. Windows counts a thread's time in ticks of 15.6 ms, longer than most
/// jobs, so elsewhere than Linux this is the wall clock: run there on an idle PC.
fn cpu_ms() -> f64 {
    #[cfg(target_os = "linux")]
    #[allow(unsafe_code)]
    {
        let mut at = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: the pointer is to a timespec of this frame, which the call writes.
        unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut at) };
        at.tv_sec as f64 * 1000.0 + at.tv_nsec as f64 / 1e6
    }
    #[cfg(not(target_os = "linux"))]
    {
        static FROM: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
        FROM.elapsed().as_secs_f64() * 1000.0
    }
}

/// One job's output: what one parent brick's split makes, one level down.
struct Job {
    /// As the Children arrival has them: before the Plant pass.
    bricks: Vec<(BrickCoord, Brick)>,
    water: Vec<(BrickCoord, WaterEntry)>,
    /// What the Plant pass made of the bricks that have one.
    plants: Vec<(BrickCoord, Brick)>,
    /// The bricks built, kept or not.
    built: usize,
}

/// Today's job of the brick at `coord` of `level`.
fn job(source: &dyn BrickSource, level: usize, coord: BrickCoord) -> Job {
    let (bricks, listed, built) = children_generated_plants(source, level, coord, |_| false);
    let water = children_water(source, level - 1, &bricks);
    std::hint::black_box(ChildAnswers::of(source, level, coord));
    let plants = listed
        .into_iter()
        .map(|child| {
            let brick = source.plant_brick(level - 1, child);
            std::hint::black_box(source.solid_below(level - 1, child));
            (child, brick)
        })
        .collect();
    Job {
        bricks: bricks.into_iter().map(|(c, b, _)| (c, b)).collect(),
        water,
        plants,
        built,
    }
}

impl Job {
    /// The bricks as they are drawn once the Plant pass has run: those that are not air.
    fn drawn(&self) -> BTreeMap<BrickCoord, &Brick> {
        let mut out: BTreeMap<_, _> = self.bricks.iter().map(|(c, b)| (*c, b)).collect();
        for (coord, brick) in &self.plants {
            if brick.is_air() {
                out.remove(coord);
            } else {
                out.insert(*coord, brick);
            }
        }
        out
    }
}

/// The parents, at `level + 1`, of the bricks of the region of `1 << k` bricks a side at
/// `region` of `level`: worked down from the one brick that covers it, by the rule that a job
/// picks its children by, without building anything.
fn parents(
    source: &dyn BrickSource,
    level: usize,
    k: usize,
    region: BrickCoord,
) -> Vec<BrickCoord> {
    let mut at = vec![region];
    for above in (level + 2..=level + k).rev() {
        at = at
            .iter()
            .flat_map(|&c| children_to_generate(source, above, c, |_| false))
            .collect();
    }
    at
}

fn morton(local: [i32; 3]) -> u64 {
    (0..8)
        .flat_map(|bit| (0..3).map(move |a| (bit, a)))
        .fold(0, |out, (bit, a)| {
            out | u64::from((local[a] >> bit) as u32 & 1) << (bit * 3 + a)
        })
}

/// The tiles (#561) that a brick's ground reads: the face and the tile along its two axes, of the
/// cube-sphere grid with one point a level-`level` Voxel at sea level.
fn tiles_of(level: usize, coord: BrickCoord, sea: f64, out: &mut BTreeSet<(u8, i32, i32)>) {
    let size = f64::from(8_i32 << level);
    let tile = TILE * f64::from(1_i32 << level);
    for corner in 0..8 {
        let p: [f64; 3] =
            std::array::from_fn(|a| (f64::from(coord.0[a]) + f64::from(corner >> a & 1)) * size);
        let major = (0..3)
            .max_by(|&a, &b| p[a].abs().total_cmp(&p[b].abs()))
            .expect("three axes");
        let face = (major * 2 + usize::from(p[major] < 0.0)) as u8;
        let at = |a: usize| ((p[a] / p[major].abs()).atan() * sea / tile).floor() as i32;
        out.insert((face, at((major + 1) % 3), at((major + 2) % 3)));
    }
}

/// The streams of the #576 format, for one region or one block.
#[derive(Default, Clone)]
struct Streams([Vec<u8>; 4]);

impl Streams {
    fn len(&self) -> usize {
        self.0.iter().map(Vec::len).sum()
    }

    fn joined(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.len() + 16);
        for stream in &self.0 {
            out.extend_from_slice(&(stream.len() as u32).to_le_bytes());
        }
        for stream in &self.0 {
            out.extend_from_slice(stream);
        }
        out
    }

    fn append(&mut self, other: &Streams) {
        for (to, from) in self.0.iter_mut().zip(&other.0) {
            to.extend_from_slice(from);
        }
    }
}

fn put_brick(brick: &Brick, out: &mut Streams) {
    let [_, palettes, masks, indices_out] = &mut out.0;
    match brick.view() {
        BrickView::Air => unreachable!("air is not kept"),
        BrickView::Solid(m) => {
            palettes.push(0);
            palettes.extend_from_slice(&m.0.to_le_bytes());
        }
        BrickView::Mixed {
            occupancy,
            palette,
            indices,
            ..
        } => {
            palettes.push(palette.len() as u8);
            for m in palette {
                palettes.extend_from_slice(&m.0.to_le_bytes());
            }
            for word in occupancy {
                masks.extend_from_slice(&word.to_le_bytes());
            }
            indices_out.extend_from_slice(indices);
        }
    }
}

/// A region's kept bricks as streams: which of its `n`³ places are kept (a bit each), the water
/// entries, and each kept brick in Morton order.
fn encode(
    n: i32,
    region: BrickCoord,
    bricks: &[(u64, BrickCoord, &Brick)],
    water: &[(BrickCoord, WaterEntry)],
) -> Streams {
    let mut out = Streams::default();
    let places = (n * n * n) as usize;
    out.0[0].resize(places.div_ceil(8), 0);
    for &(place, _, brick) in bricks {
        out.0[0][place as usize / 8] |= 1 << (place % 8);
        put_brick(brick, &mut out);
    }
    for &(coord, e) in water {
        let local = std::array::from_fn(|a| coord.0[a] - region.0[a] * n);
        out.0[0].extend_from_slice(&(morton(local) as u16).to_le_bytes());
        out.0[0].extend_from_slice(&[e.flow[0] as u8, e.flow[1] as u8, e.calm, e.flags]);
    }
    out
}

/// Rebuilds the bricks of an encoded region; returns how many there were.
fn decode(raw: &[u8], n: i32) -> usize {
    let lens: [usize; 4] = std::array::from_fn(|i| {
        u32::from_le_bytes(raw[i * 4..i * 4 + 4].try_into().expect("four")) as usize
    });
    let head = &raw[16..16 + lens[0]];
    let mut pal = &raw[16 + lens[0]..][..lens[1]];
    let mut mask = &raw[16 + lens[0] + lens[1]..][..lens[2]];
    let mut idx = &raw[16 + lens[0] + lens[1] + lens[2]..][..lens[3]];
    let places = (n * n * n) as usize;
    let count: usize = head[..places.div_ceil(8)]
        .iter()
        .map(|b| b.count_ones() as usize)
        .sum();
    let take = |from: &mut &[u8], len: usize| {
        let (a, b) = from.split_at(len);
        *from = b;
        a.to_vec()
    };
    for _ in 0..count {
        let len = usize::from(take(&mut pal, 1)[0]);
        let materials: Vec<Material> = take(&mut pal, len.max(1) * 2)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| Material(u16::from_le_bytes(*c)))
            .collect();
        if len == 0 {
            std::hint::black_box(Brick::solid(materials[0]));
            continue;
        }
        let mut masks: Vec<(Material, [u64; 8])> =
            materials.into_iter().map(|m| (m, [0; 8])).collect();
        let occupancy = take(&mut mask, 64);
        let words: Vec<u64> = occupancy
            .as_chunks::<8>()
            .0
            .iter()
            .map(|c| u64::from_le_bytes(*c))
            .collect();
        let bits = match len {
            0..=2 => 1,
            3..=4 => 2,
            5..=16 => 4,
            _ => 8,
        };
        let set: usize = words.iter().map(|w| w.count_ones() as usize).sum();
        let bytes = take(
            &mut idx,
            if len == 1 {
                0
            } else {
                (set * bits).div_ceil(8)
            },
        );
        let mut rank = 0;
        for (w, &word) in words.iter().enumerate() {
            let mut left = word;
            while left != 0 {
                let b = left.trailing_zeros();
                let index = if len == 1 {
                    0
                } else {
                    usize::from(bytes[rank * bits / 8] >> (rank * bits % 8)) & ((1 << bits) - 1)
                };
                masks[index].1[w] |= 1 << b;
                rank += 1;
                left &= left - 1;
            }
        }
        std::hint::black_box(Brick::from_masks(&masks));
    }
    count
}

/// Today's jobs of one recording, and what they drew.
struct Today {
    /// Every job's key: the parent and its level.
    jobs: Vec<Key>,
    /// The hash of every brick the Children arrivals held, by the brick's own level.
    made: HashMap<Key, u64>,
    /// The hash of every brick the Plant arrivals held.
    planted: Vec<(Key, Option<u64>)>,
    /// The bricks as they are drawn.
    drawn: BTreeSet<Key>,
}

/// Only the jobs of parents within the recording's radius: the load asks for the whole view's
/// first splits before the recording filters what it asks for.
fn today_of(arrivals: &[(Arrival, std::time::Duration)], near: impl Fn(Key) -> bool) -> Today {
    let mut jobs = BTreeSet::new();
    let mut made = HashMap::new();
    let mut planted = Vec::new();
    let mut drawn = BTreeSet::new();
    for (arrival, _) in arrivals {
        match arrival {
            Arrival::Children { key, bricks, .. } if near(*key) => {
                jobs.insert(*key);
                for (coord, brick, _) in bricks {
                    made.insert((key.0 - 1, *coord), brick.content_hash());
                    drawn.insert((key.0 - 1, *coord));
                }
            }
            Arrival::Plant { key, brick, .. }
                if near((key.0 + 1, BrickCoord(key.1.0.map(|a| a >> 1)))) =>
            {
                planted.push((*key, (!brick.is_air()).then(|| brick.content_hash())));
                if brick.is_air() {
                    drawn.remove(key);
                } else {
                    drawn.insert(*key);
                }
            }
            _ => {}
        }
    }
    Today {
        jobs: jobs.into_iter().collect(),
        made,
        planted,
        drawn,
    }
}

/// What one region's job made.
struct Region {
    /// Wall time of the job, and the CPU time of its thread.
    ms: f64,
    cpu: f64,
    /// Coding the region from its bricks, in milliseconds.
    encode_ms: f64,
    /// One Voxel set in a copy of one of its mixed bricks, in microseconds.
    set_us: f64,
    built: usize,
    kept: usize,
    kept_bytes: u64,
    /// Kept bricks that today's fill did not draw, and their bytes.
    extra: usize,
    extra_bytes: u64,
    tiles: BTreeSet<(u8, i32, i32)>,
    /// Today's bricks found here with the same content, and those that differ.
    same: usize,
    differ: usize,
    today_here: usize,
    hash: u64,
    streams: Streams,
}

fn mix(hash: u64, word: u64) -> u64 {
    (hash ^ word).wrapping_mul(0x0000_0100_0000_01b3)
}

/// Makes the region at `region` of `level` as one job on this thread.
fn region_job(
    source: &dyn BrickSource,
    level: usize,
    k: usize,
    region: BrickCoord,
    today: &Today,
    sea: f64,
    full: bool,
) -> Region {
    let n = 1 << k;
    let began = Instant::now();
    let cpu_began = cpu_ms();
    let jobs: Vec<(BrickCoord, Job)> = parents(source, level, k, region)
        .into_iter()
        .map(|p| (p, job(source, level + 1, p)))
        .collect();
    let ms = began.elapsed().as_secs_f64() * 1000.0;
    let mut out = Region {
        cpu: cpu_ms() - cpu_began,
        encode_ms: 0.0,
        set_us: 0.0,
        ms,
        built: 0,
        kept: 0,
        kept_bytes: 0,
        extra: 0,
        extra_bytes: 0,
        tiles: BTreeSet::new(),
        same: 0,
        differ: 0,
        today_here: 0,
        hash: 0xcbf2_9ce4_8422_2325,
        streams: Streams::default(),
    };
    let mut drawn: Vec<(u64, BrickCoord, &Brick)> = Vec::new();
    let mut water = Vec::new();
    for (_, job) in &jobs {
        out.built += job.built;
        water.extend(job.water.iter().copied());
        for (coord, brick) in &job.bricks {
            if let Some(&hash) = today.made.get(&(level, *coord)) {
                if hash == brick.content_hash() {
                    out.same += 1;
                } else {
                    out.differ += 1;
                }
            }
        }
        for (coord, brick) in job.drawn() {
            let local = std::array::from_fn(|a| coord.0[a] - region.0[a] * n);
            drawn.push((morton(local), coord, brick));
        }
    }
    drawn.sort_unstable_by_key(|d| d.0);
    water.sort_unstable_by_key(|w| w.0);
    out.kept = drawn.len();
    for &(place, coord, brick) in &drawn {
        let bytes = brick.heap_bytes() + size_of::<(BrickCoord, Brick)>() as u64;
        out.kept_bytes += bytes;
        out.hash = mix(mix(out.hash, place), brick.content_hash());
        if today.drawn.contains(&(level, coord)) {
            out.today_here += 1;
        } else {
            out.extra += 1;
            out.extra_bytes += bytes;
        }
        if full {
            tiles_of(level, coord, sea, &mut out.tiles);
        }
    }
    if full {
        let began = Instant::now();
        out.streams = encode(n, region, &drawn, &water);
        out.encode_ms = began.elapsed().as_secs_f64() * 1000.0;
        let mixed = drawn
            .iter()
            .find(|d| matches!(d.2.view(), BrickView::Mixed { .. }));
        if let Some(&(_, _, brick)) = mixed {
            let began = Instant::now();
            let mut copy = brick.clone();
            copy.set([3, 3, 3], Some(Material(1)));
            std::hint::black_box(copy);
            out.set_us = began.elapsed().as_secs_f64() * 1e6;
        }
    }
    out
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * share).round() as usize]
}

fn sorted(mut values: Vec<f64>) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    values
}

/// Compresses the regions' streams as blocks of at least [`BLOCK`] raw bytes, the regions in
/// order: what the file of #576 would do with small regions.
fn in_blocks(regions: &[&Streams], threads: usize) -> usize {
    let mut cuts = vec![0];
    let mut held = 0;
    for (i, r) in regions.iter().enumerate() {
        held += r.len();
        if held >= BLOCK || i + 1 == regions.len() {
            cuts.push(i + 1);
            held = 0;
        }
    }
    machine::par_pieces(cuts.len() - 1, threads, |b| {
        let mut block = Streams::default();
        for r in &regions[cuts[b]..cuts[b + 1]] {
            block.append(r);
        }
        zstd::bulk::compress(&block.joined(), ZSTD_LEVEL)
            .expect("compresses")
            .len()
    })
    .into_iter()
    .sum()
}

// The coast of the landscape bench, copied: that module is only built for tests.
const COAST_INLAND_METRES: f64 = 900.0;
const OPEN_SEA_METRES: f64 = 12_000.0;
const OPEN_SEA_DEPTH_METRES: f64 = 8.0;

fn unit_length(a: [f64; 3]) -> f64 {
    a.iter().map(|c| c * c).sum::<f64>().sqrt()
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    a.map(|c| c / unit_length(a))
}

/// A shore looking out to sea (`bench::landscape::coast_site`).
pub(crate) fn coast_site(planet: &Planet) -> ([f64; 3], [f64; 3]) {
    let map = planet.map();
    let metre = VOXELS_PER_METRE;
    let mut best: Option<(f64, [f64; 3], [f64; 3])> = None;
    for face in 0..6 {
        for j in 1..map.size() - 1 {
            for i in 1..map.size() - 1 {
                let texel = map.texel(face, i, j);
                if !(8..80).contains(&i32::from(texel.elevation)) {
                    continue;
                }
                // By the sea: one of the four neighbours is under it.
                let wet = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                    .into_iter()
                    .any(|(a, b)| map.texel(face, a, b).elevation < 0);
                if !wet {
                    continue;
                }
                let direction = unit(map.texel_direction(face, i, j));
                let (ahead, aside) = tangents(direction);
                for k in 0..16 {
                    let angle = f64::from(k) * std::f64::consts::FRAC_PI_8;
                    let way: [f64; 3] =
                        std::array::from_fn(|a| ahead[a] * angle.cos() + aside[a] * angle.sin());
                    let at = |metres: f64| -> f64 {
                        let point: [f64; 3] = std::array::from_fn(|a| {
                            direction[a] * planet.sea_radius() + way[a] * metres * metre
                        });
                        planet.ground_height(point)
                    };
                    // Land behind, for the inland stretch.
                    if (1..=4).any(|n| at(-COAST_INLAND_METRES * f64::from(n) / 4.0) <= 0.0) {
                        continue;
                    }
                    // Open sea ahead, from 250 m out.
                    let mut shallowest = f64::MAX;
                    let mut metres = 250.0;
                    while metres <= OPEN_SEA_METRES {
                        shallowest = shallowest.min(-at(metres) / metre);
                        if shallowest < OPEN_SEA_DEPTH_METRES {
                            break;
                        }
                        metres += 250.0;
                    }
                    if shallowest < OPEN_SEA_DEPTH_METRES {
                        continue;
                    }
                    if best.is_none_or(|b| shallowest > b.0) {
                        let inland = at(-COAST_INLAND_METRES);
                        let ground = planet.sea_radius() + inland;
                        let behind: [f64; 3] = std::array::from_fn(|a| {
                            direction[a] * planet.sea_radius()
                                - way[a] * COAST_INLAND_METRES * metre
                        });
                        let site = unit(behind).map(|u| u * ground);
                        best = Some((shallowest, site, way));
                    }
                }
            }
        }
    }
    let (depth, site, way) = best.expect("the test Planet has a shore on open sea");
    eprintln!("coast site: open sea at least {depth:.0} m deep for {OPEN_SEA_METRES} m");
    // The way is along the tangent plane of the site, not of the shore's texel.
    let up = unit(site);
    let along: [f64; 3] = std::array::from_fn(|a| way[a]);
    let dot: f64 = (0..3).map(|a| along[a] * up[a]).sum();
    let level = unit(std::array::from_fn(|a| along[a] - up[a] * dot));
    (site, level)
}

pub fn main(args: impl Iterator<Item = String>) -> ExitCode {
    let mut radius_m = 100.0_f64;
    let mut runs = 3;
    let mut sizes = vec![4, 8, 16, 32];
    let mut check = false;
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = || args.next().expect("a value");
        match arg.as_str() {
            "--radius-m" => radius_m = value().parse().expect("metres"),
            "--runs" => runs = value().parse().expect("a count"),
            "--sizes" => {
                sizes = value()
                    .split(',')
                    .map(|s| s.parse().expect("bricks"))
                    .collect();
            }
            "--threads-check" => check = true,
            other => {
                eprintln!("unknown argument {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    let threads = machine::bulk_threads();
    let voxels = VOXELS_PER_METRE;
    let recorded = record_from(0, radius_m * voxels, u64::MAX);
    let camera = recorded.camera;
    let today = today_of(&recorded.arrivals, |key| {
        within(key, camera, radius_m * voxels)
    });
    let map = recorded.map.clone();
    drop(recorded);
    let planet = || {
        let tier = crate::bench_tier();
        Planet::from_shared_map(map.clone())
            .with_water_reach(crate::reach_metres(tier))
            .with_levers(Levers::for_profile(&machine::profile()))
    };
    let sea = planet().sea_radius();
    let source = || Memoized::new(PlanetSource::new(planet()));
    println!(
        "TRIAL #768 machine {}, {threads} threads, radius {radius_m} m: {} jobs, {} bricks drawn",
        machine::profile().describe(),
        today.jobs.len(),
        today.drawn.len()
    );

    // The rings whose completion is compared: the 20 m one and the recording's radius.
    let mut rings = vec![20.0, radius_m];
    rings.dedup();
    let in_ring = |key: Key, ring: f64| within(key, camera, ring * voxels);
    for run in 0..runs {
        // Today's jobs, in an order spread over the levels as the regions' are.
        let fresh = source();
        let began = Instant::now();
        let jobs = machine::par_pieces(today.jobs.len(), threads, |i| {
            let (level, coord) = today.jobs[i];
            let began = cpu_ms();
            let job = job(&fresh, level, coord);
            let ms = cpu_ms() - began;
            let drawn: Vec<Key> = job.drawn().into_keys().map(|c| (level - 1, c)).collect();
            let near: Vec<bool> = rings
                .iter()
                .map(|&r| in_ring((level, coord), r) || drawn.iter().any(|&k| in_ring(k, r)))
                .collect();
            (level - 1, ms, job.built, drawn.len(), near)
        });
        let wall = began.elapsed().as_secs_f64();
        let cpu: f64 = jobs.iter().map(|j| j.1).sum::<f64>() / 1000.0;
        let built: usize = jobs.iter().map(|j| j.2).sum();
        let kept: usize = jobs.iter().map(|j| j.3).sum();
        println!(
            "run {run} today: {kept} kept of {built} built ({:.1} % empty), {cpu:.1} s CPU, {:.1} us a kept brick, wall {wall:.1} s",
            100.0 * (1.0 - kept as f64 / built as f64),
            cpu * 1e6 / kept as f64
        );
        let mut levels: BTreeMap<usize, (usize, usize, f64)> = BTreeMap::new();
        for j in &jobs {
            let l = levels.entry(j.0).or_default();
            l.0 += j.2;
            l.1 += j.3;
            l.2 += j.1;
        }
        for (level, (built, kept, ms)) in &levels {
            println!(
                "run {run} today L{level}: built {built} kept {kept} us/kept {:.1}",
                ms * 1000.0 / (*kept).max(1) as f64
            );
        }
        for (r, &ring) in rings.iter().enumerate() {
            let near = || jobs.iter().filter(|j| j.4[r]);
            println!(
                "run {run} today ring {ring} m: {} jobs, {} kept, {:.1} s CPU",
                near().count(),
                near().map(|j| j.3).sum::<usize>(),
                near().map(|j| j.1).sum::<f64>() / 1000.0
            );
        }

        // Every other run takes the sizes backwards, so no size always runs after the same one.
        let mut order = sizes.clone();
        if run % 2 == 1 {
            order.reverse();
        }
        for n in order {
            let k = i32::ilog2(n) as usize;
            // The regions that hold the children of any of today's jobs, kept or not: the game
            // cannot know before it has worked a region that it holds nothing.
            let region_of = |l: usize, c: BrickCoord| (l, BrickCoord(c.0.map(|a| a.div_euclid(n))));
            let of_job = |&(level, c): &Key| region_of(level - 1, BrickCoord(c.0.map(|a| a * 2)));
            let keys: BTreeSet<Key> = today.jobs.iter().map(of_job).collect();
            let keys: Vec<Key> = keys.into_iter().collect();
            let near: Vec<BTreeSet<Key>> = rings
                .iter()
                .map(|&ring| {
                    let drawn = today
                        .drawn
                        .iter()
                        .filter(|&&key| in_ring(key, ring))
                        .map(|&(l, c)| region_of(l, c));
                    today
                        .jobs
                        .iter()
                        .filter(|&&key| in_ring(key, ring))
                        .map(of_job)
                        .chain(drawn)
                        .collect()
                })
                .collect();
            let full = run == 0;
            let fresh = source();
            let began = Instant::now();
            let regions = machine::par_pieces(keys.len(), threads, |i| {
                region_job(&fresh, keys[i].0, k, keys[i].1, &today, sea, full)
            });
            let wall = began.elapsed().as_secs_f64();
            let cpu: f64 = regions.iter().map(|r| r.cpu).sum::<f64>() / 1000.0;
            let built: usize = regions.iter().map(|r| r.built).sum();
            let kept: usize = regions.iter().map(|r| r.kept).sum();
            let empty = regions.iter().filter(|r| r.kept == 0).count();
            println!(
                "run {run} region{n}: {} regions ({empty} hold nothing), {kept} kept of {built} built ({:.1} % empty), {cpu:.1} s CPU, {:.1} us a kept brick, wall {wall:.1} s",
                keys.len(),
                100.0 * (1.0 - kept as f64 / built as f64),
                cpu * 1e6 / kept as f64
            );
            let all: Vec<usize> = (0..keys.len()).collect();
            let levels: BTreeSet<usize> = keys.iter().map(|k| k.0).collect();
            for &level in &levels {
                let at: Vec<&Region> = all
                    .iter()
                    .filter(|&&i| keys[i].0 == level)
                    .map(|&i| &regions[i])
                    .collect();
                let ms = sorted(at.iter().map(|r| r.ms).collect());
                let cpu = sorted(at.iter().map(|r| r.cpu).collect());
                let kept: usize = at.iter().map(|r| r.kept).sum();
                println!(
                    "run {run} region{n} L{level}: {} regions, built {} kept {kept} extra {} us/kept {:.1} job CPU ms median {:.1} p95 {:.1} max {:.1}, wall ms median {:.1} max {:.1}",
                    at.len(),
                    at.iter().map(|r| r.built).sum::<usize>(),
                    at.iter().map(|r| r.extra).sum::<usize>(),
                    cpu.iter().sum::<f64>() * 1000.0 / kept.max(1) as f64,
                    percentile(&cpu, 0.5),
                    percentile(&cpu, 0.95),
                    percentile(&cpu, 1.0),
                    percentile(&ms, 0.5),
                    percentile(&ms, 1.0),
                );
            }
            for (r, &ring) in rings.iter().enumerate() {
                let at = || {
                    all.iter()
                        .filter(|&&i| near[r].contains(&keys[i]))
                        .map(|&i| &regions[i])
                };
                println!(
                    "run {run} region{n} ring {ring} m: {} regions, {} kept, {:.1} s CPU",
                    at().count(),
                    at().map(|r| r.kept).sum::<usize>(),
                    at().map(|r| r.cpu).sum::<f64>() / 1000.0
                );
            }
            if !full {
                continue;
            }
            let same: usize = regions.iter().map(|r| r.same).sum();
            let differ: usize = regions.iter().map(|r| r.differ).sum();
            let found: usize = regions.iter().map(|r| r.today_here).sum();
            let plants_wrong = {
                let mut made: HashMap<Key, Option<u64>> = HashMap::new();
                let fresh = source();
                for &((level, coord), _) in &today.planted {
                    let brick = fresh.plant_brick(level, coord);
                    made.insert(
                        (level, coord),
                        (!brick.is_air()).then(|| brick.content_hash()),
                    );
                }
                today
                    .planted
                    .iter()
                    .filter(|(key, hash)| made[key] != *hash)
                    .count()
            };
            println!(
                "region{n} same-as-today: {same} of {} brick contents equal, {differ} differ, {} missing; drawn {found} of {}; {plants_wrong} of {} plant bricks differ",
                today.made.len(),
                today.made.len() - same - differ,
                today.drawn.len(),
                today.planted.len()
            );
            let kept_bytes: u64 = regions.iter().map(|r| r.kept_bytes).sum();
            let extra: usize = regions.iter().map(|r| r.extra).sum();
            let extra_bytes: u64 = regions.iter().map(|r| r.extra_bytes).sum();
            println!(
                "region{n} memory: kept {:.0} MiB, of it loaded but not drawn {extra} bricks, {:.0} MiB",
                kept_bytes as f64 / 1048576.0,
                extra_bytes as f64 / 1048576.0
            );
            // Tiles: how many each region reads, and how many there are in all.
            let mut every: BTreeSet<(usize, u8, i32, i32)> = BTreeSet::new();
            let mut reads = 0;
            for (i, r) in regions.iter().enumerate() {
                reads += r.tiles.len();
                every.extend(r.tiles.iter().map(|&(f, a, b)| (keys[i].0, f, a, b)));
            }
            println!(
                "region{n} tiles: {} distinct, {reads} region-tile reads, {:.2} tiles a region, each read by {:.1} regions",
                every.len(),
                reads as f64 / (keys.len() - empty) as f64,
                reads as f64 / every.len() as f64
            );
            // Disk: each region alone, and grouped into blocks.
            let coded = machine::par_pieces(regions.len(), threads, |i| {
                if regions[i].kept == 0 {
                    return (0, 0, 0.0, 0.0, 0.0);
                }
                let streams = &regions[i].streams;
                let began = Instant::now();
                let raw = streams.joined();
                let small = zstd::bulk::compress(&raw, ZSTD_LEVEL).expect("compresses");
                let encode = began.elapsed().as_secs_f64();
                let began = Instant::now();
                let back = zstd::bulk::decompress(&small, raw.len()).expect("decompresses");
                assert_eq!(back, raw);
                let unzip = began.elapsed().as_secs_f64();
                let began = Instant::now();
                assert_eq!(decode(&back, n), regions[i].kept);
                (
                    raw.len(),
                    small.len(),
                    encode,
                    unzip,
                    began.elapsed().as_secs_f64(),
                )
            });
            let raw: usize = coded.iter().map(|c| c.0).sum();
            let small: usize = coded.iter().map(|c| c.1).sum();
            let blocked = in_blocks(
                &regions
                    .iter()
                    .filter(|r| r.kept > 0)
                    .map(|r| &r.streams)
                    .collect::<Vec<_>>(),
                threads,
            );
            let per = |s: f64| s * 1e6 / kept as f64;
            let sizes_kib = sorted(
                coded
                    .iter()
                    .filter(|c| c.1 > 0)
                    .map(|c| c.1 as f64 / 1024.0)
                    .collect(),
            );
            println!(
                "region{n} disk per drawn brick: {:.1} B",
                small as f64 / today.drawn.len() as f64
            );
            println!(
                "region{n} disk: raw {:.1} MB ({:.1} B/brick), zstd alone {:.1} MB ({:.1} B/brick), in 256 KiB blocks {:.1} MB; 4 KiB-aligned alone {:.1} MB; region KiB median {:.1} p95 {:.1} max {:.1}; us/brick join+zstd {:.2} unzstd {:.2} rebuild {:.2}",
                raw as f64 / 1e6,
                raw as f64 / kept as f64,
                small as f64 / 1e6,
                small as f64 / kept as f64,
                blocked as f64 / 1e6,
                coded
                    .iter()
                    .map(|c| c.1.div_ceil(4096) * 4096)
                    .sum::<usize>() as f64
                    / 1e6,
                percentile(&sizes_kib, 0.5),
                percentile(&sizes_kib, 0.95),
                percentile(&sizes_kib, 1.0),
                per(coded.iter().map(|c| c.2).sum()),
                per(coded.iter().map(|c| c.3).sum()),
                per(coded.iter().map(|c| c.4).sum()),
            );
            // Digging: what one Edit redoes in a level-0 region that is held loaded.
            let level0 = || (0..keys.len()).filter(|&i| keys[i].0 == 0 && regions[i].kept > 0);
            let set = sorted(level0().map(|i| regions[i].set_us).collect());
            let code = sorted(level0().map(|i| regions[i].encode_ms).collect());
            let squeeze = sorted(level0().map(|i| coded[i].2 * 1000.0).collect());
            let kib = sorted(level0().map(|i| coded[i].0 as f64 / 1024.0).collect());
            println!(
                "region{n} edit (level 0, {} regions): set the Voxel us median {:.2}; code the region again ms median {:.3} max {:.3}; join+zstd ms median {:.3} p95 {:.3} max {:.3}; raw KiB to move median {:.1} max {:.1}",
                code.len(),
                percentile(&set, 0.5),
                percentile(&code, 0.5),
                percentile(&code, 1.0),
                percentile(&squeeze, 0.5),
                percentile(&squeeze, 0.95),
                percentile(&squeeze, 1.0),
                percentile(&kib, 0.5),
                percentile(&kib, 1.0),
            );
            if check {
                let hash = |count: usize| {
                    let fresh = source();
                    machine::par_pieces(keys.len(), count, |i| {
                        region_job(&fresh, keys[i].0, k, keys[i].1, &today, sea, true)
                    })
                    .iter()
                    .fold(0xcbf2_9ce4_8422_2325, |h, r| {
                        r.streams
                            .joined()
                            .iter()
                            .fold(mix(h, r.hash), |h, &b| mix(h, u64::from(b)))
                    })
                };
                let hashes: Vec<u64> = [1, 4, machine::threads()].map(hash).to_vec();
                println!(
                    "region{n} threads 1/4/all: {:016x} {:016x} {:016x} {}",
                    hashes[0],
                    hashes[1],
                    hashes[2],
                    if hashes.iter().all(|&h| h == hashes[0]) {
                        "SAME"
                    } else {
                        "MISMATCH"
                    }
                );
            }
        }
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use planet_gen::world_map::WorldMap;

    use super::*;

    /// A region worked down from the one brick over it holds what a job of every parent in it
    /// makes, and the same at 1, 4 and all threads.
    #[test]
    fn a_region_is_what_the_jobs_of_all_its_parents_make_at_any_thread_count() {
        let planet = Planet::new(WorldMap::for_tests(crate::SEED));
        let spawn = planet.spawn();
        let source = PlanetSource::new(planet);
        let none = Today {
            jobs: Vec::new(),
            made: HashMap::new(),
            planted: Vec::new(),
            drawn: BTreeSet::new(),
        };
        for (level, k) in [(0, 2), (0, 3), (2, 2)] {
            let n = 1_i32 << k;
            let side = (8 * n) << level;
            let region = BrickCoord(spawn.map(|a| (a.floor() as i32).div_euclid(side)));
            let mut flat = BTreeMap::new();
            let half = n / 2;
            for z in 0..half {
                for y in 0..half {
                    for x in 0..half {
                        let at = [x, y, z];
                        let parent =
                            BrickCoord(std::array::from_fn(|a| region.0[a] * half + at[a]));
                        let made = job(&source, level + 1, parent);
                        for (coord, brick) in made.drawn() {
                            flat.insert(coord, brick.content_hash());
                        }
                    }
                }
            }
            assert!(!flat.is_empty(), "the region at the Spawn has ground");
            let regions: Vec<BrickCoord> = (0..8)
                .map(|i| BrickCoord(std::array::from_fn(|a| region.0[a] + ((i >> a) & 1))))
                .collect();
            let made = |threads: usize| -> Vec<(usize, Vec<u8>)> {
                machine::par_pieces(regions.len(), threads, |i| {
                    let r = region_job(&source, level, k, regions[i], &none, 0.0, false);
                    let drawn: Vec<u8> = r.hash.to_le_bytes().to_vec();
                    (r.kept, drawn)
                })
            };
            let one = made(1);
            for threads in [4, machine::threads()] {
                assert_eq!(one, made(threads), "level {level}, {n} bricks a side");
            }
            let mut hash = 0xcbf2_9ce4_8422_2325;
            let mut in_order: Vec<(u64, u64)> = flat
                .iter()
                .map(|(c, &h)| {
                    let local = std::array::from_fn(|a| c.0[a] - region.0[a] * n);
                    (morton(local), h)
                })
                .collect();
            in_order.sort_unstable();
            for (place, content) in &in_order {
                hash = mix(mix(hash, *place), *content);
            }
            assert_eq!(one[0].0, flat.len(), "level {level}, {n} bricks a side");
            assert_eq!(one[0].1, hash.to_le_bytes().to_vec());
        }
    }
}
