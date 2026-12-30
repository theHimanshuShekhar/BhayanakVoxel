//! Throwaway trial (#576): keep finished ground on disk, already packed for the scene.
//! Research branch only: nothing here is used by the game.
//!
//! Run: `cargo run --release -p client --example ground_disk_trial -- [all|size|hundred|guard]`
//!
//! The machine profile is the 4090 PC's (16 threads, 32 GB, 24 GiB card) so the levers, bias and
//! water reach are what that PC uses, whatever PC runs the trial. The map cache lives under
//! `C:\Users\hshekhar\bvx-agent\576-work\cache`.

#![allow(dead_code)]

use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickSource, BrickStore, BrickView, ChildAnswers, Material,
    VOXELS_PER_METRE, VoxelMask, WaterEntry, children_generated_plants, children_water,
    guard_water,
};
use planet_gen::planet::levers::Levers;
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, cache};
use render::lod::{Bands, GUARD_FIRST, Horizon, LEVELS, Margins};
use render::scene::{Bound, Scene};
use render::{Camera, WaterTier};

const SEED: u64 = 0xB4A7_A9AC;
const RING_LEVELS: usize = LEVELS;
const GUARD_REACH: f64 = 2000.0 * VOXELS_PER_METRE;
const GUARD_MARGIN: f64 = (1u64 << GUARD_FIRST) as f64;
const SPAWN_HEIGHT: f64 = 4.0 * VOXELS_PER_METRE;
const SPAWN_PITCH: f64 = -25.0;
const NEAR_RADIUS: f64 = 100.0 * VOXELS_PER_METRE;
const TOP: usize = 17;
const BLOCK_TARGET: usize = 256 << 10;
const MEMORY_FIXED: f64 = 3265.0 * 1048576.0;
const MEMORY_SCALED: f64 = 4927.0 * 1048576.0;
const MEMORY_USED_AT_MOST: f64 = 0.9;
const HEADROOM: f64 = 1.25;
const CLIMB_ROOM: f64 = 1.3;
const BRICKS_PER_D0_SQUARED: f64 = 3.25;
const REFS_PER_BRICK: f64 = 1.0;
const WORDS_PER_BRICK: f64 = 30.0;

fn work_dir() -> PathBuf {
    PathBuf::from(r"C:\Users\hshekhar\bvx-agent\576-work")
}

// ---------------------------------------------------------------------------------------------
// Time, CPU time, machine load.

#[cfg(windows)]
fn cpu_s(thread: bool) -> f64 {
    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn GetCurrentThread() -> *mut core::ffi::c_void;
        fn GetProcessTimes(
            process: *mut core::ffi::c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn GetThreadTimes(
            thread: *mut core::ffi::c_void,
            creation: *mut FileTime,
            exit: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
    }
    let (mut c, mut e, mut k, mut u) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    // SAFETY: valid out pointers for the duration of the call; the pseudo handles are valid.
    let ok = unsafe {
        if thread {
            GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u)
        } else {
            GetProcessTimes(GetCurrentProcess(), &mut c, &mut e, &mut k, &mut u)
        }
    };
    if ok == 0 {
        return 0.0;
    }
    let f = |t: FileTime| ((u64::from(t.high) << 32) | u64::from(t.low)) as f64 * 1e-7;
    f(k) + f(u)
}

#[cfg(not(windows))]
fn cpu_s(_thread: bool) -> f64 {
    0.0
}

fn process_cpu_s() -> f64 {
    cpu_s(false)
}

fn thread_cpu_s() -> f64 {
    cpu_s(true)
}

#[derive(Clone, Copy, Default)]
struct Timed {
    wall: f64,
    cpu: f64,
}

impl Timed {
    fn measure<T>(f: impl FnOnce() -> T) -> (T, Timed) {
        let (w, c) = (Instant::now(), process_cpu_s());
        let out = f();
        (
            out,
            Timed {
                wall: w.elapsed().as_secs_f64(),
                cpu: process_cpu_s() - c,
            },
        )
    }
}

fn mib(bytes: u64) -> f64 {
    bytes as f64 / 1048576.0
}

fn print_timed(tag: &str, t: Timed, n: u64, unit: &str) {
    let per = if n > 0 { t.wall * 1e6 / n as f64 } else { 0.0 };
    println!(
        "time\t{tag}\twall_s {:.4}\tcpu_s {:.4}\t{}\t{}\tus_each {:.2}",
        t.wall, t.cpu, n, unit, per
    );
}

// ---------------------------------------------------------------------------------------------
// The 4090 profile, map and Planet.

fn emulated_profile() -> machine::Profile {
    let mut p = machine::profile();
    p.threads = 16;
    p.memory = 32 * machine::GIB;
    p.video_memory = Some(24 * machine::GIB);
    p.ray_queries = false; // the client's CPU code does not read the adapter's flag
    p
}

fn bias_for(memory: u64) -> f32 {
    let usable = memory as f64 * MEMORY_USED_AT_MOST;
    let room = (usable - MEMORY_FIXED).max(machine::MIB as f64);
    let wanted = (MEMORY_SCALED / room).sqrt();
    let bias = ((wanted * 20.0).ceil() / 20.0) as f32;
    bias.clamp(1.0, 3.0)
}

fn fine_bias(memory: u64, reach: f64) -> f32 {
    let bias = bias_for(memory);
    let peak = MEMORY_FIXED + MEMORY_SCALED * reach * reach;
    if bias == 1.0 && peak <= memory as f64 * MEMORY_USED_AT_MOST {
        1.0 / reach as f32
    } else {
        bias
    }
}

fn spawn_camera(ground: [f64; 3], facing: [f64; 3]) -> Camera {
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = ground.map(|c| c / length);
    let position: [f64; 3] = std::array::from_fn(|a| ground[a] + up[a] * SPAWN_HEIGHT);
    let ahead: [f64; 3] = std::array::from_fn(|a| position[a] + facing[a]);
    let mut camera = Camera::looking_at(position, ahead);
    camera.carry_up(position);
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    let side = cross(camera.horizon_up, camera.back);
    camera.yaw = (-dot(facing, side))
        .atan2(-dot(facing, camera.back))
        .rem_euclid(std::f64::consts::TAU);
    camera.turn(0.0, SPAWN_PITCH.to_radians() - camera.pitch);
    camera
}

fn dist_to_box(camera: [f64; 3], level: usize, coord: BrickCoord) -> f64 {
    let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let mut sum = 0.0;
    for (&at, &b) in camera.iter().zip(&coord.0) {
        let low = f64::from(b) * size;
        let outside = (low - at).max(at - (low + size)).max(0.0);
        sum += outside * outside;
    }
    sum.sqrt()
}

fn morton(c: BrickCoord) -> u64 {
    let mut out = 0u64;
    for bit in 0..21 {
        for (a, v) in c.0.iter().enumerate() {
            let b = ((*v as u32 >> bit) & 1) as u64;
            out |= b << (3 * bit + a);
        }
    }
    out
}

struct Setup {
    planet: Planet,
    source: PlanetSource,
    camera: [f64; 3],
    bands: Bands,
    profile: machine::Profile,
    levers: Levers,
    bias: f32,
}

fn setup() -> Setup {
    let profile = emulated_profile();
    let levers = Levers::for_profile(&profile);
    let bias = fine_bias(profile.memory, levers.detail_reach);
    let cache_dir = work_dir().join("cache");
    let _ = fs::create_dir_all(&cache_dir);
    let loaded = cache::load_or_build(
        Some(&cache_dir),
        SEED,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        profile.threads,
    );
    println!(
        "setup\tmap {:?}\ttook {:.2?}\twrote {:?}\tthreads {}\tmemory_GiB {:.1}\tvideo_GiB {:?}\tlevers {levers:?}\tbias {bias}\tdetail_reach {}\twater_reach {}",
        loaded.outcome,
        loaded.took,
        loaded
            .wrote
            .as_ref()
            .map(|r| r.as_ref().map(|d| d.as_secs_f64())),
        profile.threads,
        profile.memory as f64 / machine::GIB as f64,
        profile.video_memory.map(|v| v as f64 / machine::GIB as f64),
        levers.detail_reach,
        WaterTier::CEILING.depth_m,
    );
    let planet = Planet::new(loaded.map)
        .with_water_reach(WaterTier::CEILING.depth())
        .with_levers(levers);
    let ground = planet.spawn();
    let facing = planet.spawn_facing();
    let camera = spawn_camera(ground, facing);
    let bands = Bands::standard(f64::from(bias));
    println!(
        "setup\tspawn {:?}\tcamera {:?}\tradius {:.3}\tm\tsea {:.3}\tmax_radius {}\td0 {:.2} voxels {:.2} m\tfloor1 {:.2} m\tfloor2 {:.2} m\thorizon_want {:.0} m",
        ground,
        camera.position,
        camera.position.iter().map(|c| c * c).sum::<f64>().sqrt() / VOXELS_PER_METRE,
        planet.sea_radius() / VOXELS_PER_METRE,
        planet.max_radius(),
        bands.d0(),
        bands.d0() / VOXELS_PER_METRE,
        bands.floor(1) / VOXELS_PER_METRE,
        bands.floor(2) / VOXELS_PER_METRE,
        Horizon::new(planet.sea_radius()).tangent(
            camera.position.iter().map(|c| c * c).sum::<f64>().sqrt()
                + Margins::standard().vertical
        ) / VOXELS_PER_METRE,
    );
    let source = PlanetSource::new(planet.clone());
    Setup {
        planet,
        source,
        camera: camera.position,
        bands,
        profile,
        levers,
        bias,
    }
}

// ---------------------------------------------------------------------------------------------
// Jobs, records and the file format.

#[derive(Clone)]
struct Job {
    level: u8,
    coord: BrickCoord,
    present: u8,
    solid_flags: u8,
    solid_answers: u8,
    air_answers: u8,
    bricks: Vec<Brick>,
    water: Vec<(u8, WaterEntry)>,
    generated: u32,
    plant_passes: u32,
    cpu_s: f64,
}

impl Job {
    fn key(&self) -> (usize, BrickCoord) {
        (usize::from(self.level), self.coord)
    }
    fn full_bricks(&self) -> Vec<(BrickCoord, Brick, bool)> {
        let children = self.coord.children();
        let mut out = Vec::with_capacity(self.bricks.len());
        let mut n = 0;
        for (i, &child) in children.iter().enumerate() {
            if self.present >> i & 1 == 1 {
                out.push((
                    child,
                    self.bricks[n].clone(),
                    self.solid_flags >> i & 1 == 1,
                ));
                n += 1;
            }
        }
        out
    }
    fn full_water(&self) -> Vec<(BrickCoord, WaterEntry)> {
        let children = self.coord.children();
        self.water
            .iter()
            .map(|&(i, e)| (children[usize::from(i)], e))
            .collect()
    }
    fn answers(&self) -> ChildAnswers {
        #[derive(Debug)]
        struct Stored {
            level: usize,
            coord: BrickCoord,
            solid: u8,
            air: u8,
        }
        impl BrickSource for Stored {
            fn brick(&self, _level: usize, _coord: BrickCoord) -> Brick {
                Brick::AIR
            }
            fn solid_below(&self, level: usize, coord: BrickCoord) -> bool {
                level == self.level
                    && coord.parent() == self.coord
                    && self.solid & (1 << child_bit(coord)) != 0
            }
            fn air_below(&self, level: usize, coord: BrickCoord) -> bool {
                level == self.level
                    && coord.parent() == self.coord
                    && self.air & (1 << child_bit(coord)) != 0
            }
        }
        fn child_bit(coord: BrickCoord) -> u8 {
            let [x, y, z] = coord.0.map(|c| c & 1);
            (x | y << 1 | z << 2) as u8
        }
        let below = usize::from(self.level) - 1;
        let stored = Stored {
            level: below,
            coord: self.coord,
            solid: self.solid_answers,
            air: self.air_answers,
        };
        // `ChildAnswers::of` asks the source at `below` for the children of `coord` (level 1..).
        ChildAnswers::of(&stored, usize::from(self.level), self.coord)
    }
}

#[derive(Clone)]
enum Record {
    Job(Job),
    Guard {
        cell: BrickCoord,
        bricks: Vec<(usize, BrickCoord, Brick, bool)>,
        water: Vec<(usize, BrickCoord, WaterEntry)>,
    },
}

impl Record {
    fn key(&self) -> (u8, u8, BrickCoord) {
        match self {
            Record::Guard { cell, .. } => (0, TOP as u8, *cell),
            Record::Job(j) => (1, j.level, j.coord),
        }
    }
    fn bricks(&self) -> usize {
        match self {
            Record::Job(j) => j.bricks.len(),
            Record::Guard { bricks, .. } => bricks.len(),
        }
    }
}

fn run_job(source: &PlanetSource, level: usize, coord: BrickCoord, held: u8) -> Job {
    let cpu0 = thread_cpu_s();
    let skip = |c: BrickCoord| held & (1 << child_bit(c)) != 0;
    let (ground, plants, generated) = children_generated_plants(source, level, coord, skip);
    let below = level - 1;
    let water = children_water(source, below, &ground);
    let children = coord.children();
    let index = |c: BrickCoord| children.iter().position(|&k| k == c).expect("a child");
    let mut held_final: [Option<(Brick, bool)>; 8] = Default::default();
    for (c, brick, solid) in &ground {
        held_final[index(*c)] = Some((brick.clone(), *solid));
    }
    let plant_passes = plants.len() as u32;
    for c in plants {
        let brick = source.plant_brick(below, c);
        let solid = below > 0 && source.solid_below(below, c);
        held_final[index(c)] = (!brick.is_air()).then_some((brick, solid));
    }
    let mut job = Job {
        level: level as u8,
        coord,
        present: 0,
        solid_flags: 0,
        solid_answers: 0,
        air_answers: 0,
        bricks: Vec::new(),
        water: Vec::new(),
        generated: generated as u32,
        plant_passes,
        cpu_s: 0.0,
    };
    for (i, &child) in children.iter().enumerate() {
        job.solid_answers |= u8::from(source.solid_below(below, child)) << i;
        // PlanetSource builds to find air at level 0, so level 0 air is not asked.
        job.air_answers |= u8::from(below > 0 && source.air_below(below, child)) << i;
        if let Some((brick, solid)) = held_final[i].take() {
            job.present |= 1 << i;
            job.solid_flags |= u8::from(solid) << i;
            job.bricks.push(brick);
            if let Some(&(_, entry)) = water.iter().find(|(c, _)| *c == child) {
                job.water.push((i as u8, entry));
            }
        }
    }
    job.cpu_s = thread_cpu_s() - cpu0;
    job
}

fn child_bit(c: BrickCoord) -> u8 {
    let [x, y, z] = c.0.map(|v| v & 1);
    (x | y << 1 | z << 2) as u8
}

fn guard_records(planet: &Planet, source: &PlanetSource) -> Vec<Record> {
    let guard = planet.guard(GUARD_FIRST..=TOP);
    let water = guard_water(source, &guard);
    let water_by: BTreeMap<(usize, BrickCoord), WaterEntry> =
        water.into_iter().map(|(l, c, e)| ((l, c), e)).collect();
    type GuardCell = (
        Vec<(usize, BrickCoord, Brick, bool)>,
        Vec<(usize, BrickCoord, WaterEntry)>,
    );
    let mut by_cell: BTreeMap<BrickCoord, GuardCell> = BTreeMap::new();
    for (level, coord, brick, solid) in guard {
        let cell = BrickCoord(coord.0.map(|c| c >> (TOP - level)));
        let (bricks, wat) = by_cell.entry(cell).or_default();
        bricks.push((level, coord, brick, solid));
        if let Some(&entry) = water_by.get(&(level, coord)) {
            wat.push((level, coord, entry));
        }
    }
    by_cell
        .into_iter()
        .map(|(cell, (bricks, water))| Record::Guard {
            cell,
            bricks,
            water,
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    LevelMorton,
    LoadOrder,
}

fn order_records(mut records: Vec<Record>, order: Order) -> Vec<Record> {
    match order {
        Order::LoadOrder => {}
        Order::LevelMorton => sort_level_morton(&mut records),
    }
    records
}

fn sort_level_morton(records: &mut [Record]) {
    records.sort_by(|a, b| {
        let ka = a.key();
        let kb = b.key();
        kb.1.cmp(&ka.1) // level, coarsest first
            .then(ka.0.cmp(&kb.0))
            .then(morton(ka.2).cmp(&morton(kb.2)))
            .then(ka.2.cmp(&kb.2))
    });
}

fn key_order(a: (u8, u8, BrickCoord), b: (u8, u8, BrickCoord)) -> std::cmp::Ordering {
    b.1.cmp(&a.1)
        .then(a.0.cmp(&b.0))
        .then(morton(a.2).cmp(&morton(b.2)))
        .then(a.2.cmp(&b.2))
}

fn block_first_key(b: &BlockIndex) -> (u8, u8, BrickCoord) {
    (b.first_kind, b.first_level, BrickCoord(b.first_coord))
}

fn block_last_key(b: &BlockIndex) -> (u8, u8, BrickCoord) {
    (b.last_kind, b.last_level, BrickCoord(b.last_coord))
}

#[derive(Default)]
struct Streams([Vec<u8>; 4]);
const HEAD: usize = 0;
const PAL: usize = 1;
const MASK: usize = 2;
const IDX: usize = 3;
impl Streams {
    fn len(&self) -> usize {
        self.0.iter().map(Vec::len).sum()
    }
}

fn bits_for(len: usize) -> usize {
    match len {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    }
}

fn put_brick(brick: &Brick, out: &mut Streams) {
    match brick.view() {
        BrickView::Air => panic!("air in a record"),
        BrickView::Solid(m) => {
            out.0[PAL].push(0);
            out.0[PAL].extend_from_slice(&m.0.to_le_bytes());
        }
        BrickView::Mixed {
            occupancy,
            palette,
            indices,
            ..
        } => {
            out.0[PAL].push(u8::try_from(palette.len()).expect("palette"));
            for m in palette {
                out.0[PAL].extend_from_slice(&m.0.to_le_bytes());
            }
            for w in occupancy {
                out.0[MASK].extend_from_slice(&w.to_le_bytes());
            }
            out.0[IDX].extend_from_slice(indices);
        }
    }
}

fn encode_record(rec: &Record, out: &mut Streams) {
    match rec {
        Record::Job(j) => {
            let mut hdr = Vec::with_capacity(20);
            hdr.push(1);
            hdr.push(j.level);
            for c in j.coord.0 {
                hdr.extend_from_slice(&c.to_le_bytes());
            }
            let mut water_mask = 0u8;
            for &(i, _) in &j.water {
                water_mask |= 1 << i;
            }
            hdr.extend_from_slice(&[
                j.present,
                j.solid_flags,
                j.solid_answers,
                j.air_answers,
                water_mask,
            ]);
            out.0[HEAD].extend_from_slice(&hdr);
            for brick in &j.bricks {
                put_brick(brick, out);
            }
            for &(_, e) in &j.water {
                out.0[HEAD].extend_from_slice(&[e.flow[0] as u8, e.flow[1] as u8, e.calm, e.flags]);
            }
        }
        Record::Guard {
            cell,
            bricks,
            water,
        } => {
            let mut hdr = Vec::with_capacity(20);
            hdr.push(2);
            for c in cell.0 {
                hdr.extend_from_slice(&c.to_le_bytes());
            }
            hdr.extend_from_slice(&(bricks.len() as u32).to_le_bytes());
            out.0[HEAD].extend_from_slice(&hdr);
            for (level, coord, brick, solid) in bricks {
                let mut entry = Vec::with_capacity(14);
                entry.push(*level as u8);
                for c in coord.0 {
                    entry.extend_from_slice(&c.to_le_bytes());
                }
                entry.push(u8::from(*solid));
                out.0[HEAD].extend_from_slice(&entry);
                put_brick(brick, out);
            }
            out.0[HEAD].extend_from_slice(&(water.len() as u32).to_le_bytes());
            for (level, coord, e) in water {
                out.0[HEAD].push(*level as u8);
                for c in coord.0 {
                    out.0[HEAD].extend_from_slice(&c.to_le_bytes());
                }
                out.0[HEAD].extend_from_slice(&[e.flow[0] as u8, e.flow[1] as u8, e.calm, e.flags]);
            }
        }
    }
}

fn seal_block(s: &mut Streams, records: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 20);
    out.extend_from_slice(&records.to_le_bytes());
    for stream in &s.0 {
        out.extend_from_slice(&(stream.len() as u32).to_le_bytes());
    }
    for stream in &mut s.0 {
        out.extend_from_slice(stream);
        stream.clear();
    }
    out
}

fn raw_blocks(records: &[Record]) -> (Vec<Vec<u8>>, Vec<(usize, usize)>) {
    let mut out = Vec::new();
    let mut ranges = Vec::new();
    let mut s = Streams::default();
    let mut n = 0u32;
    let mut start = 0usize;
    let mut prev: Option<(u8, u8)> = None;
    for (ri, r) in records.iter().enumerate() {
        let key = r.key();
        let tag = (key.0, key.1);
        if n > 0 && prev != Some(tag) {
            out.push(seal_block(&mut s, n));
            ranges.push((start, n as usize));
            start = ri;
            n = 0;
        }
        prev = Some(tag);
        encode_record(r, &mut s);
        n += 1;
        if s.len() >= BLOCK_TARGET {
            out.push(seal_block(&mut s, n));
            ranges.push((start, n as usize));
            start = ri + 1;
            n = 0;
            prev = None;
        }
    }
    if n > 0 {
        out.push(seal_block(&mut s, n));
        ranges.push((start, n as usize));
    }
    (out, ranges)
}

struct Cursor<'a>(&'a [u8]);
impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }
    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }
    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }
    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }
}

fn get_brick(pal: &mut Cursor, mask: &mut Cursor, idx: &mut Cursor) -> Brick {
    let n = usize::from(pal.u8());
    let mut material = Vec::new();
    if n == 0 {
        return Brick::solid(Material(pal.u16()));
    }
    for _ in 0..n {
        material.push(Material(pal.u16()));
    }
    let mut occupancy: VoxelMask = [0; 8];
    for w in &mut occupancy {
        *w = mask.u64();
    }
    let count: u32 = occupancy.iter().map(|w| w.count_ones()).sum();
    let len = if n <= 1 {
        0
    } else {
        (count as usize * bits_for(n)).div_ceil(8)
    };
    let bytes = idx.take(len);
    let bits = bits_for(n);
    let mut masks: Vec<(Material, VoxelMask)> = material.into_iter().map(|m| (m, [0; 8])).collect();
    let mut rank = 0usize;
    for (w, &word) in occupancy.iter().enumerate() {
        let mut left = word;
        while left != 0 {
            let b = left.trailing_zeros() as usize;
            let index = if n <= 1 {
                0
            } else {
                let bit = rank * bits;
                usize::from(bytes[bit / 8] >> (bit % 8)) & ((1 << bits) - 1)
            };
            masks[index].1[w] |= 1 << b;
            rank += 1;
            left &= left - 1;
        }
    }
    Brick::from_masks(&masks)
}

fn decode_block(raw: &[u8]) -> Result<Vec<Record>, String> {
    if raw.len() < 20 {
        return Err("short block".into());
    }
    let mut all = Cursor(raw);
    let records = all.u32() as usize;
    let lens: [usize; 4] = std::array::from_fn(|_| all.u32() as usize);
    if 20 + lens.iter().sum::<usize>() != raw.len() {
        return Err(format!(
            "block length {} != 20 + {}",
            raw.len(),
            lens.iter().sum::<usize>()
        ));
    }
    let mut head = Cursor(all.take(lens[HEAD]));
    let mut pal = Cursor(all.take(lens[PAL]));
    let mut mask = Cursor(all.take(lens[MASK]));
    let mut idx = Cursor(all.take(lens[IDX]));
    let mut out = Vec::with_capacity(records);
    for _ in 0..records {
        let kind = head.u8();
        match kind {
            1 => {
                let level = head.u8();
                let coord = BrickCoord(std::array::from_fn(|_| head.u32() as i32));
                let present = head.u8();
                let solid_flags = head.u8();
                let solid_answers = head.u8();
                let air_answers = head.u8();
                let water_mask = head.u8();
                let mut bricks = Vec::with_capacity(present.count_ones() as usize);
                for i in 0..8 {
                    if present >> i & 1 == 1 {
                        bricks.push(get_brick(&mut pal, &mut mask, &mut idx));
                    }
                }
                let mut water = Vec::new();
                for i in 0..8 {
                    if water_mask >> i & 1 == 1 {
                        let flow = [head.u8() as i8, head.u8() as i8];
                        let calm = head.u8();
                        let flags = head.u8();
                        water.push((i as u8, WaterEntry { flow, calm, flags }));
                    }
                }
                out.push(Record::Job(Job {
                    level,
                    coord,
                    present,
                    solid_flags,
                    solid_answers,
                    air_answers,
                    bricks,
                    water,
                    generated: 0,
                    plant_passes: 0,
                    cpu_s: 0.0,
                }));
            }
            2 => {
                let cell = BrickCoord(std::array::from_fn(|_| head.u32() as i32));
                let n = head.u32() as usize;
                let mut bricks = Vec::with_capacity(n);
                for _ in 0..n {
                    let level = head.u8() as usize;
                    let coord = BrickCoord(std::array::from_fn(|_| head.u32() as i32));
                    let solid = head.u8() != 0;
                    let brick = get_brick(&mut pal, &mut mask, &mut idx);
                    bricks.push((level, coord, brick, solid));
                }
                let nw = head.u32() as usize;
                let mut water = Vec::with_capacity(nw);
                for _ in 0..nw {
                    let level = head.u8() as usize;
                    let coord = BrickCoord(std::array::from_fn(|_| head.u32() as i32));
                    let flow = [head.u8() as i8, head.u8() as i8];
                    let calm = head.u8();
                    let flags = head.u8();
                    water.push((level, coord, WaterEntry { flow, calm, flags }));
                }
                out.push(Record::Guard {
                    cell,
                    bricks,
                    water,
                });
            }
            other => return Err(format!("unknown record kind {other}")),
        }
    }
    if !head.0.is_empty() || !pal.0.is_empty() || !mask.0.is_empty() || !idx.0.is_empty() {
        return Err("trailing bytes in block streams".into());
    }
    Ok(out)
}

fn fnv64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn hash_bytes(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

#[derive(Clone, PartialEq, Eq, Debug)]
struct FileKey {
    generator_version: u32,
    seed: u64,
    map_size: u32,
    radius: i32,
    build_key: u64,
    levers_hash: u64,
    water_reach_bits: u64,
    extra_hash: u64,
}

impl FileKey {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.generator_version.to_le_bytes());
        out.extend_from_slice(&self.seed.to_le_bytes());
        out.extend_from_slice(&self.map_size.to_le_bytes());
        out.extend_from_slice(&self.radius.to_le_bytes());
        out.extend_from_slice(&self.build_key.to_le_bytes());
        out.extend_from_slice(&self.levers_hash.to_le_bytes());
        out.extend_from_slice(&self.water_reach_bits.to_le_bytes());
        out.extend_from_slice(&self.extra_hash.to_le_bytes());
    }
    fn read(c: &mut Cursor) -> Self {
        Self {
            generator_version: c.u32(),
            seed: c.u64(),
            map_size: c.u32(),
            radius: c.u32() as i32,
            build_key: c.u64(),
            levers_hash: c.u64(),
            water_reach_bits: c.u64(),
            extra_hash: c.u64(),
        }
    }
}

impl Setup {
    fn file_key(&self) -> FileKey {
        let l = self.levers;
        let mut lv = Vec::new();
        lv.push(l.mass_from);
        lv.extend_from_slice(&l.carve_up_to.to_bits().to_le_bytes());
        lv.extend_from_slice(&l.cover_density.to_bits().to_le_bytes());
        lv.extend_from_slice(&l.curtain_density.to_bits().to_le_bytes());
        lv.extend_from_slice(&l.kelp_share.to_bits().to_le_bytes());
        lv.extend_from_slice(&l.far_forest.to_bits().to_le_bytes());
        lv.extend_from_slice(&(l.plant_levels as u64).to_le_bytes());
        lv.extend_from_slice(&l.detail_reach.to_bits().to_le_bytes());
        FileKey {
            generator_version: planet_gen::GENERATOR_VERSION,
            seed: SEED,
            map_size: WORLD_MAP_SIZE,
            radius: WORLD_RADIUS,
            build_key: cache::build_key(WORLD_RADIUS),
            levers_hash: fnv64(&lv),
            water_reach_bits: WaterTier::CEILING.depth().to_bits(),
            extra_hash: 0,
        }
    }
}

const MAGIC: [u8; 8] = *b"BVXGND01";
const HEADER_BYTES: usize = 4096;
const ALIGN: usize = 4096;

#[derive(Clone, Debug)]
struct BlockIndex {
    data_offset: u64,
    packed_len: u32,
    raw_len: u32,
    checksum: u64,
    records: u32,
    first_kind: u8,
    first_level: u8,
    first_coord: [i32; 3],
    last_kind: u8,
    last_level: u8,
    last_coord: [i32; 3],
}

const INDEX_ENTRY: usize = 56;

impl BlockIndex {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.data_offset.to_le_bytes());
        out.extend_from_slice(&self.packed_len.to_le_bytes());
        out.extend_from_slice(&self.raw_len.to_le_bytes());
        out.extend_from_slice(&self.checksum.to_le_bytes());
        out.extend_from_slice(&self.records.to_le_bytes());
        out.push(self.first_kind);
        out.push(self.first_level);
        for c in self.first_coord {
            out.extend_from_slice(&c.to_le_bytes());
        }
        out.push(self.last_kind);
        out.push(self.last_level);
        for c in self.last_coord {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    fn read(c: &mut Cursor) -> Self {
        let data_offset = c.u64();
        let packed_len = c.u32();
        let raw_len = c.u32();
        let checksum = c.u64();
        let records = c.u32();
        let first_kind = c.u8();
        let first_level = c.u8();
        let first_coord = std::array::from_fn(|_| c.u32() as i32);
        let last_kind = c.u8();
        let last_level = c.u8();
        let last_coord = std::array::from_fn(|_| c.u32() as i32);
        Self {
            data_offset,
            packed_len,
            raw_len,
            checksum,
            records,
            first_kind,
            first_level,
            first_coord,
            last_kind,
            last_level,
            last_coord,
        }
    }
}

#[derive(Clone, Debug)]
struct Header {
    key: FileKey,
    index_offset: u64,
    index_len: u64,
    index_padded: u64,
    blocks_offset: u64,
    block_count: u32,
    record_count: u64,
    total_raw: u64,
    total_packed: u64,
}

impl Header {
    fn write(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_BYTES);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&1u32.to_le_bytes()); // format version
        self.key.write(&mut out);
        out.extend_from_slice(&self.index_offset.to_le_bytes());
        out.extend_from_slice(&self.index_len.to_le_bytes());
        out.extend_from_slice(&self.index_padded.to_le_bytes());
        out.extend_from_slice(&self.blocks_offset.to_le_bytes());
        out.extend_from_slice(&self.block_count.to_le_bytes());
        out.extend_from_slice(&self.record_count.to_le_bytes());
        out.extend_from_slice(&self.total_raw.to_le_bytes());
        out.extend_from_slice(&self.total_packed.to_le_bytes());
        let checksum_at = out.len();
        out.extend_from_slice(&0u64.to_le_bytes());
        out.resize(HEADER_BYTES, 0);
        let sum = fnv64(&out);
        out[checksum_at..checksum_at + 8].copy_from_slice(&sum.to_le_bytes());
        out
    }
    fn parse(bytes: &[u8], expected: &FileKey) -> Result<Self, String> {
        if bytes.len() < HEADER_BYTES {
            return Err("short header".into());
        }
        if bytes[..8] != MAGIC {
            return Err("bad magic".into());
        }
        let mut c = Cursor(&bytes[8..]);
        let fmt = c.u32();
        if fmt != 1 {
            return Err(format!("format version {fmt}"));
        }
        let key = FileKey::read(&mut c);
        let index_offset = c.u64();
        let index_len = c.u64();
        let index_padded = c.u64();
        let blocks_offset = c.u64();
        let block_count = c.u32();
        let record_count = c.u64();
        let total_raw = c.u64();
        let total_packed = c.u64();
        let stored_sum = c.u64();
        if key != *expected {
            return Err(format!("wrong key: file {key:?} expected {expected:?}"));
        }
        let mut check = bytes[..HEADER_BYTES].to_vec();
        let checksum_at = 8 + 4 + 52 + 8 + 8 + 8 + 8 + 4 + 8 + 8 + 8;
        check[checksum_at..checksum_at + 8].fill(0);
        if fnv64(&check) != stored_sum {
            return Err("header checksum".into());
        }
        if index_offset != HEADER_BYTES as u64
            || index_len % INDEX_ENTRY as u64 != 0
            || index_len / INDEX_ENTRY as u64 != u64::from(block_count)
            || index_padded < index_len
            || index_padded % ALIGN as u64 != 0
            || blocks_offset < index_offset + index_padded
        {
            return Err("bad header layout".into());
        }
        Ok(Self {
            key,
            index_offset,
            index_len,
            index_padded,
            blocks_offset,
            block_count,
            record_count,
            total_raw,
            total_packed,
        })
    }
}

struct Written {
    path: PathBuf,
    header: Header,
    blocks: Vec<BlockIndex>,
    raw_total: u64,
    packed_total: u64,
    file_len: u64,
    records: usize,
    bricks: usize,
    pack: Timed,
    write: Timed,
    pack_times_s: Vec<f64>,
    raw_lens: Vec<u32>,
}

fn write_file(path: &Path, records: &[Record], expected_key: &FileKey) -> Result<Written, String> {
    let records_n = records.len();
    let bricks: usize = records.iter().map(Record::bricks).sum();
    let (raw, ranges) = raw_blocks(records);
    let raw_total: u64 = raw.iter().map(|b| b.len() as u64).sum();
    // Compress on all threads in fixed pieces of block index.
    let raw_ref = &raw;
    let ((packed, pack_times_s), pack) = Timed::measure(|| {
        let threads = machine::threads().max(1);
        let pieces = threads.min(raw_ref.len().max(1));
        let results: Vec<Vec<(usize, Vec<u8>, f64)>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..pieces)
                .map(|t| {
                    s.spawn(move || {
                        let mut comp = zstd::bulk::Compressor::new(1).unwrap();
                        let mut out = Vec::new();
                        for (i, block) in raw_ref.iter().enumerate() {
                            if i % pieces != t {
                                continue;
                            }
                            let began = Instant::now();
                            let data = comp.compress(block).unwrap();
                            out.push((i, data, began.elapsed().as_secs_f64()));
                        }
                        out
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut slots: Vec<Option<Vec<u8>>> = vec![None; raw_ref.len()];
        let mut times = vec![0.0; raw_ref.len()];
        for v in results {
            for (i, data, t) in v {
                slots[i] = Some(data);
                times[i] = t;
            }
        }
        (
            slots.into_iter().map(|x| x.unwrap()).collect::<Vec<_>>(),
            times,
        )
    });
    let packed_total: u64 = packed.iter().map(|b| b.len() as u64).sum();
    let block_count = packed.len();
    let index_len = (block_count * INDEX_ENTRY) as u64;
    let index_padded = index_len.div_ceil(ALIGN as u64) * ALIGN as u64;
    let blocks_offset = HEADER_BYTES as u64 + index_padded;
    // Lay out blocks aligned.
    let mut offsets = Vec::with_capacity(block_count);
    let mut at = blocks_offset;
    for p in &packed {
        offsets.push(at);
        at += (p.len() as u64).div_ceil(ALIGN as u64) * ALIGN as u64;
    }
    // Build block index keys from record ranges.
    let mut block_index = Vec::with_capacity(block_count);
    let mut rec_at = 0usize;
    assert_eq!(ranges.len(), block_count);
    for (bi, &(start, n)) in ranges.iter().enumerate() {
        let first = records[start].key();
        let last = records[start + n - 1].key();
        let packed_len = packed[bi].len() as u32;
        let raw_len = raw[bi].len() as u32;
        let checksum = fnv64(&packed[bi]);
        block_index.push(BlockIndex {
            data_offset: offsets[bi],
            packed_len,
            raw_len,
            checksum,
            records: n as u32,
            first_kind: first.0,
            first_level: first.1,
            first_coord: first.2.0,
            last_kind: last.0,
            last_level: last.1,
            last_coord: last.2.0,
        });
        rec_at += n;
    }
    assert_eq!(rec_at, records.len());
    let header = Header {
        key: expected_key.clone(),
        index_offset: HEADER_BYTES as u64,
        index_len,
        index_padded,
        blocks_offset,
        block_count: block_count as u32,
        record_count: records_n as u64,
        total_raw: raw_total,
        total_packed: packed_total,
    };
    let mut index_bytes = Vec::with_capacity(index_len as usize);
    for entry in &block_index {
        entry.write(&mut index_bytes);
    }
    // Write file (buffered std::fs::File) and sync to disk so cold reads come from the drive.
    let ((), write) = Timed::measure(|| {
        let mut f = File::create(path).expect("create trial file");
        f.write_all(&header.write()).unwrap();
        f.write_all(&index_bytes).unwrap();
        let pad = (index_padded - index_len) as usize;
        if pad > 0 {
            f.write_all(&vec![0u8; pad]).unwrap();
        }
        for (i, p) in packed.iter().enumerate() {
            let pad = (offsets[i] + ((p.len() as u64).div_ceil(ALIGN as u64) * ALIGN as u64)
                - (offsets[i] + p.len() as u64)) as usize;
            f.write_all(p).unwrap();
            if pad > 0 {
                f.write_all(&vec![0u8; pad]).unwrap();
            }
        }
        f.sync_all().unwrap();
    });
    let meta = fs::metadata(path).unwrap();
    Ok(Written {
        path: path.to_path_buf(),
        header,
        blocks: block_index,
        raw_total,
        packed_total,
        file_len: meta.len(),
        records: records_n,
        bricks,
        pack,
        write,
        pack_times_s,
        raw_lens: raw.iter().map(|b| b.len() as u32).collect(),
    })
}

#[derive(Debug)]
enum LoadError {
    WrongKey(String),
    Corrupt(String),
    Io(String),
}

struct LoadedCompressed {
    header: Header,
    blocks: Vec<BlockIndex>,
    packed: Vec<Vec<u8>>,
    header_index: Timed,
    read: Timed,
    read_rounds_s: Vec<f64>,
}

const NO_BUFFERING: u32 = 0x2000_0000;

fn open_rw(path: &Path, cold: bool, write: bool) -> File {
    let mut opts = OpenOptions::new();
    opts.read(true);
    if write {
        opts.write(true);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        if cold {
            opts.custom_flags(NO_BUFFERING);
        }
    }
    #[cfg(not(windows))]
    let _ = cold;
    opts.open(path).expect("open trial file")
}

struct AlignedBuf {
    ptr: *mut u8,
    len: usize,
    layout: std::alloc::Layout,
}
impl AlignedBuf {
    fn new(len: usize) -> Self {
        let layout = std::alloc::Layout::from_size_align(len.max(ALIGN), ALIGN).unwrap();
        // SAFETY: layout has nonzero size and valid alignment.
        let ptr = unsafe { std::alloc::alloc_zeroed(layout) };
        if ptr.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Self { ptr, len, layout }
    }
    fn as_mut(&mut self) -> &mut [u8] {
        // SAFETY: allocated for `len` bytes and exclusively borrowed.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}
impl Drop for AlignedBuf {
    fn drop(&mut self) {
        // SAFETY: allocated with the same layout.
        unsafe { std::alloc::dealloc(self.ptr, self.layout) };
    }
}

fn read_exact_at(file: &mut File, offset: u64, len: usize, cold: bool, out: &mut Vec<u8>) {
    out.clear();
    if cold {
        // Read 4096-aligned offset and length into a 4096-aligned buffer.
        let start = offset / ALIGN as u64 * ALIGN as u64;
        let end = (offset + len as u64).div_ceil(ALIGN as u64) * ALIGN as u64;
        let padded = (end - start) as usize;
        let mut buf = AlignedBuf::new(padded);
        file.seek(SeekFrom::Start(start)).unwrap();
        file.read_exact(buf.as_mut()).expect("unbuffered read");
        let skip = (offset - start) as usize;
        out.extend_from_slice(&buf.as_mut()[skip..skip + len]);
    } else {
        file.seek(SeekFrom::Start(offset)).unwrap();
        out.resize(len, 0);
        file.read_exact(out).expect("buffered read");
    }
}

fn load_compressed(
    path: &Path,
    expected: &FileKey,
    threads: usize,
    cold: bool,
) -> Result<LoadedCompressed, LoadError> {
    let (parsed, header_index) =
        Timed::measure(|| -> Result<(Header, Vec<BlockIndex>), LoadError> {
            let mut f = open_rw(path, cold, false);
            let mut hb = Vec::new();
            read_exact_at(&mut f, 0, HEADER_BYTES, cold, &mut hb);
            let header = Header::parse(&hb, expected).map_err(|e| {
                if e.starts_with("wrong key") {
                    LoadError::WrongKey(e)
                } else {
                    LoadError::Corrupt(e)
                }
            })?;
            let meta = fs::metadata(path).map_err(|e| LoadError::Io(e.to_string()))?;
            let least = header.blocks_offset.saturating_add(header.total_packed);
            if meta.len() < least {
                return Err(LoadError::Corrupt(format!(
                    "file is {} bytes, shorter than header's {}",
                    meta.len(),
                    least
                )));
            }
            let mut ib = Vec::new();
            read_exact_at(
                &mut f,
                header.index_offset,
                header.index_len as usize,
                cold,
                &mut ib,
            );
            let mut c = Cursor(&ib);
            let mut blocks = Vec::with_capacity(header.block_count as usize);
            for _ in 0..header.block_count {
                blocks.push(BlockIndex::read(&mut c));
            }
            for b in &blocks {
                if b.data_offset + u64::from(b.packed_len) > meta.len() {
                    return Err(LoadError::Corrupt("block outside file".into()));
                }
            }
            Ok((header, blocks))
        });
    let (header, blocks) = parsed?;
    let n = blocks.len();
    let threads = threads.max(1).min(n.max(1));
    let blocks_ref = &blocks;
    let (packed_blocks, read) = Timed::measure(|| {
        if threads == 1 {
            let mut f = open_rw(path, cold, false);
            let mut out = Vec::with_capacity(n);
            for (i, b) in blocks_ref.iter().enumerate() {
                let mut data = Vec::new();
                read_exact_at(
                    &mut f,
                    b.data_offset,
                    b.packed_len as usize,
                    cold,
                    &mut data,
                );
                out.push((i, data));
            }
            return out;
        }
        std::thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    s.spawn(move || {
                        let mut f = open_rw(path, cold, false);
                        let mut out = Vec::new();
                        for (i, b) in blocks_ref.iter().enumerate() {
                            if i % threads != t {
                                continue;
                            }
                            let mut data = Vec::new();
                            read_exact_at(
                                &mut f,
                                b.data_offset,
                                b.packed_len as usize,
                                cold,
                                &mut data,
                            );
                            out.push((i, data));
                        }
                        out
                    })
                })
                .collect();
            let mut all: Vec<(usize, Vec<u8>)> = handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect();
            all.sort_by_key(|x| x.0);
            all
        })
    });
    // Verify checksums in block order (serial; cheap).
    let mut packed = Vec::with_capacity(n);
    for (i, (idx, data)) in packed_blocks.into_iter().enumerate() {
        if idx != i {
            return Err(LoadError::Corrupt("block order".into()));
        }
        if fnv64(&data) != blocks[i].checksum {
            return Err(LoadError::Corrupt(format!("block {i} checksum")));
        }
        packed.push(data);
    }
    Ok(LoadedCompressed {
        header,
        blocks,
        packed,
        header_index,
        read,
        read_rounds_s: vec![read.wall],
    })
}

fn decompress_blocks(
    packed: &[Vec<u8>],
    raw_lens: &[u32],
    threads: usize,
) -> (Vec<Vec<u8>>, Timed) {
    let n = packed.len();
    let threads = threads.max(1).min(n.max(1));
    Timed::measure(|| {
        if threads == 1 {
            let mut dec = zstd::bulk::Decompressor::new().unwrap();
            return packed
                .iter()
                .zip(raw_lens)
                .map(|(p, &l)| {
                    let mut out = vec![0u8; l as usize];
                    let got = dec.decompress_to_buffer(p, &mut out).expect("zstd");
                    assert_eq!(got, l as usize);
                    out
                })
                .collect();
        }
        let results: Vec<Vec<(usize, Vec<u8>)>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    s.spawn(move || {
                        let mut dec = zstd::bulk::Decompressor::new().unwrap();
                        let mut out = Vec::new();
                        for i in (t..n).step_by(threads) {
                            let mut raw = vec![0u8; raw_lens[i] as usize];
                            let got = dec
                                .decompress_to_buffer(&packed[i], &mut raw)
                                .expect("zstd block");
                            assert_eq!(got, raw_lens[i] as usize);
                            out.push((i, raw));
                        }
                        out
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut slots: Vec<Option<Vec<u8>>> = vec![None; n];
        for v in results {
            for (i, raw) in v {
                slots[i] = Some(raw);
            }
        }
        slots.into_iter().map(|x| x.unwrap()).collect()
    })
}

fn decode_blocks(raw: &[Vec<u8>], threads: usize) -> Result<(Vec<Vec<Record>>, Timed), LoadError> {
    let n = raw.len();
    let threads = threads.max(1).min(n.max(1));
    let (res, t) = Timed::measure(|| -> Result<Vec<Vec<Record>>, LoadError> {
        if threads == 1 {
            let mut out = Vec::with_capacity(n);
            for block in raw {
                out.push(decode_block(block).map_err(LoadError::Corrupt)?);
            }
            return Ok(out);
        }
        type DecodePiece = Vec<(usize, Vec<Record>)>;
        let results: Vec<Result<DecodePiece, String>> = std::thread::scope(|s| {
            let handles: Vec<_> = (0..threads)
                .map(|t| {
                    s.spawn(move || {
                        let mut out = Vec::new();
                        for i in (t..n).step_by(threads) {
                            let recs = decode_block(&raw[i])?;
                            out.push((i, recs));
                        }
                        Ok(out)
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut slots: Vec<Option<Vec<Record>>> = (0..n).map(|_| None).collect();
        for v in results {
            for (i, recs) in v.map_err(LoadError::Corrupt)? {
                slots[i] = Some(recs);
            }
        }
        Ok(slots.into_iter().map(|r| r.unwrap()).collect())
    });
    Ok((res?, t))
}

// ---------------------------------------------------------------------------------------------
// Stores, records and the real load path.

#[derive(Clone, Debug, PartialEq, Eq)]
struct StoreSummary {
    content: u64,
    lod: u64,
    water: u64,
    counts: Vec<usize>,
    total: usize,
    memory_index: u64,
    memory_bricks: u64,
}

impl StoreSummary {
    fn same_ground(&self, other: &StoreSummary) -> bool {
        self.content == other.content
            && self.lod == other.lod
            && self.water == other.water
            && self.counts == other.counts
            && self.total == other.total
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SceneSummary {
    changed: u64,
    level_bricks: Vec<usize>,
    refs: usize,
    words: usize,
    nodes: usize,
    holes: usize,
}

fn store_summary(store: &BrickStore) -> StoreSummary {
    let mut counts = Vec::with_capacity(TOP + 1);
    for level in 0..=TOP {
        counts.push(if level == 0 {
            store.sorted_coords().len()
        } else {
            store.level(level).map_or(0, |s| s.len())
        });
    }
    let memory = store.memory_bytes();
    StoreSummary {
        content: store.content_hash(),
        lod: store.lod_hash(),
        water: store.water_hash(),
        total: counts.iter().sum(),
        counts,
        memory_index: memory.index,
        memory_bricks: memory.bricks,
    }
}

fn scene_summary(scene: &Scene) -> SceneSummary {
    let (refs, words) = scene.used_words().unwrap_or((0, 0));
    SceneSummary {
        changed: scene.bricks_changed(),
        level_bricks: (0..=TOP).map(|l| scene.level_bricks(l)).collect(),
        refs,
        words,
        nodes: scene.nodes(),
        holes: scene.holes(),
    }
}

fn fresh_store(source: &PlanetSource) -> BrickStore {
    let mut store = BrickStore::new();
    store.set_source(source.clone());
    store.build_lod(TOP);
    store
}

fn apply_record(
    store: &mut BrickStore,
    rec: &Record,
    resident: &mut Vec<(usize, BrickCoord)>,
    cells: &mut Vec<BrickCoord>,
) {
    match rec {
        Record::Job(j) => {
            let level = usize::from(j.level);
            let bricks = j.full_bricks();
            let water = j.full_water();
            store.hold_ground_children_with_water(level, j.coord, bricks, &water, &[]);
            store.set_children_answers(level, j.coord, j.answers());
            resident.push((level, j.coord));
        }
        Record::Guard {
            cell,
            bricks,
            water,
        } => {
            store.hold_guard_cell(*cell, bricks.iter().cloned());
            for &(level, coord, entry) in water {
                store.hold_water(level, coord, entry);
            }
            cells.push(*cell);
        }
    }
}

fn make_scene(store: &BrickStore, setup: &Setup) -> Result<Scene, String> {
    let bound = Bound {
        centre: [0; 3],
        radius: setup.planet.max_radius(),
    };
    let mut scene = Scene::rings_reserving(
        store,
        setup.camera,
        setup.bands,
        bound,
        2_000_000,
        50_000_000,
    )
    .map_err(|_| "RingsFull".to_string())?;
    scene.reserve(2_000_000, 300_000, 100_000);
    scene
        .set_horizon(store, Some(Horizon::new(setup.planet.sea_radius())))
        .map_err(|_| "RingsFull".to_string())?;
    scene.set_margins(store, Margins::standard());
    Ok(scene)
}

fn apply_guard(store: &mut BrickStore, guard: &[Record]) -> usize {
    let mut cells = Vec::new();
    let mut resident = Vec::new();
    for rec in guard {
        apply_record(store, rec, &mut resident, &mut cells);
    }
    cells.len()
}

struct GuardData {
    records: Vec<Record>,
    bricks: usize,
    per_level: Vec<usize>,
    water: usize,
    wall: f64,
    cpu: f64,
}

fn build_guard(setup: &Setup) -> GuardData {
    let started = Instant::now();
    let cpu0 = process_cpu_s();
    let records = guard_records(&setup.planet, &setup.source);
    let wall = started.elapsed().as_secs_f64();
    let cpu = process_cpu_s() - cpu0;
    let mut per_level = vec![0usize; TOP + 1];
    let mut bricks = 0;
    let mut water = 0;
    for rec in &records {
        if let Record::Guard {
            bricks: b,
            water: w,
            ..
        } = rec
        {
            bricks += b.len();
            water += w.len();
            for (level, _, _, _) in b {
                per_level[*level] += 1;
            }
        }
    }
    GuardData {
        records,
        bricks,
        per_level,
        water,
        wall,
        cpu,
    }
}

struct NearData {
    records: Vec<Record>,
    guard_records: usize,
    job_records: usize,
    arrivals: u64,
    bricks: usize,
    generated: u64,
    plant_passes: u64,
    per_level_jobs: Vec<usize>,
    per_level_bricks: Vec<usize>,
    per_level_generated: Vec<u64>,
    far_dropped: u64,
    batches: usize,
    gen_wall: f64,
    gen_cpu: f64,
    gen_job_cpu: f64,
    store: StoreSummary,
    scene: SceneSummary,
}

fn generate_near(setup: &Setup, guard: &GuardData, radius: f64) -> Result<NearData, String> {
    let started = Instant::now();
    let cpu0 = process_cpu_s();
    let mut store = fresh_store(&setup.source);
    let mut cells = Vec::new();
    let mut resident = Vec::new();
    for rec in &guard.records {
        apply_record(&mut store, rec, &mut resident, &mut cells);
    }
    store.stream_from(GUARD_FIRST);
    let mut scene = make_scene(&store, setup)?;
    let mut records: Vec<Record> = Vec::new();
    records.extend(guard.records.iter().cloned());
    let guard_records = guard.records.len();
    let mut job_records = 0usize;
    let mut arrivals = 0u64;
    let mut bricks = 0usize;
    let mut generated = 0u64;
    let mut plant_passes = 0u64;
    let mut per_level_jobs = vec![0usize; TOP + 1];
    let mut per_level_bricks = vec![0usize; TOP + 1];
    let mut per_level_generated = vec![0u64; TOP + 1];
    let mut far_dropped = 0u64;
    let mut batches = 0usize;
    let mut gen_job_cpu = 0.0f64;
    let source = &setup.source;
    loop {
        let wanted = scene.take_wanted();
        if wanted.is_empty() {
            break;
        }
        let mut near = Vec::new();
        for (level, coord) in wanted {
            if (1..=TOP).contains(&level) && dist_to_box(setup.camera, level, coord) <= radius {
                near.push((level, coord));
            } else {
                far_dropped += 1;
            }
        }
        if near.is_empty() {
            break;
        }
        let jobs = machine::par_map(
            &near,
            4,
            machine::threads().min(setup.profile.threads),
            |&(level, coord)| run_job(source, level, coord, 0),
        );
        let mut resident = Vec::with_capacity(jobs.len());
        for job in jobs {
            arrivals += 1;
            let parent = usize::from(job.level);
            let child = parent - 1;
            let kept = job.bricks.len();
            bricks += kept;
            generated += u64::from(job.generated);
            plant_passes += u64::from(job.plant_passes);
            per_level_jobs[parent] += 1;
            per_level_bricks[child] += kept;
            per_level_generated[child] += u64::from(job.generated);
            gen_job_cpu += job.cpu_s;
            let rec = Record::Job(job);
            apply_record(&mut store, &rec, &mut resident, &mut cells);
            records.push(rec);
            job_records += 1;
        }
        if !resident.is_empty() {
            scene
                .arrive(&store, &resident)
                .map_err(|_| "RingsFull".to_string())?;
        }
        batches += 1;
        if batches > 512 {
            return Err("too many batches".into());
        }
    }
    let store_sum = store_summary(&store);
    let scene_sum = scene_summary(&scene);
    let gen_wall = started.elapsed().as_secs_f64();
    let gen_cpu = process_cpu_s() - cpu0;
    Ok(NearData {
        records,
        guard_records,
        job_records,
        arrivals,
        bricks,
        generated,
        plant_passes,
        per_level_jobs,
        per_level_bricks,
        per_level_generated,
        far_dropped,
        batches,
        gen_wall,
        gen_cpu,
        gen_job_cpu,
        store: store_sum,
        scene: scene_sum,
    })
}

fn generate_reference_guard(setup: &Setup, guard: &GuardData) -> StoreSummary {
    let mut store = fresh_store(&setup.source);
    let mut cells = Vec::new();
    let mut resident = Vec::new();
    for rec in &guard.records {
        apply_record(&mut store, rec, &mut resident, &mut cells);
    }
    store_summary(&store)
}

// ---------------------------------------------------------------------------------------------
// Loading and replaying a file.

struct PipelineResult {
    header_index: Timed,
    read: Timed,
    decompress: Timed,
    decode: Timed,
    new_store: Timed,
    guard_apply: Timed,
    scene_setup: Timed,
    store_apply: Timed,
    scene_arrive: Timed,
    total: Timed,
    verify: Timed,
    blocks: usize,
    records: usize,
    packed_bytes: u64,
    file_bytes: u64,
    store: StoreSummary,
    scene: SceneSummary,
    edited_hash: Option<u64>,
}

fn run_pipeline(
    path: &Path,
    key: &FileKey,
    setup: &Setup,
    threads: usize,
    cold: bool,
) -> Result<PipelineResult, LoadError> {
    let total_started = Instant::now();
    let total_cpu = process_cpu_s();
    let loaded = load_compressed(path, key, threads, cold)?;
    let header_index = loaded.header_index;
    let read = loaded.read;
    let packed_bytes = loaded.header.total_packed;
    let raw_lens: Vec<u32> = loaded.blocks.iter().map(|b| b.raw_len).collect();
    let (raw, decompress) = decompress_blocks(&loaded.packed, &raw_lens, threads);
    let (blocks, decode) = decode_blocks(&raw, threads)?;
    drop(raw);
    drop(loaded);
    let records: usize = blocks.iter().map(Vec::len).sum();
    let file_bytes = fs::metadata(path)
        .map_err(|e| LoadError::Io(e.to_string()))?
        .len();
    // Guard first.
    let (mut store, new_store) = Timed::measure(|| fresh_store(&setup.source));
    let mut guard_cells = Vec::new();
    let mut ignored = Vec::new();
    let ((), guard_apply) = Timed::measure(|| {
        for block in &blocks {
            for rec in block {
                if matches!(rec, Record::Guard { .. }) {
                    apply_record(&mut store, rec, &mut ignored, &mut guard_cells);
                }
            }
        }
        store.stream_from(GUARD_FIRST);
    });
    let (scene_result, scene_setup) = Timed::measure(|| make_scene(&store, setup));
    let mut scene = scene_result.map_err(LoadError::Corrupt)?;
    let mut store_apply = Timed::default();
    let mut scene_arrive = Timed::default();
    for block in &blocks {
        let mut resident = Vec::new();
        let mut cells = Vec::new();
        let ((), t_hold) = Timed::measure(|| {
            for rec in block {
                if matches!(rec, Record::Job(_)) {
                    apply_record(&mut store, rec, &mut resident, &mut cells);
                }
            }
        });
        store_apply.wall += t_hold.wall;
        store_apply.cpu += t_hold.cpu;
        let ((), t_scene) = Timed::measure(|| {
            if !cells.is_empty() {
                let _ = scene.add_roots(&store, &cells);
            }
            if !resident.is_empty() {
                let _ = scene.arrive(&store, &resident);
            }
        });
        scene_arrive.wall += t_scene.wall;
        scene_arrive.cpu += t_scene.cpu;
    }
    // The load-to-scene time ends here; the hashes below are checks, not part of it.
    let total = Timed {
        wall: total_started.elapsed().as_secs_f64(),
        cpu: process_cpu_s() - total_cpu,
    };
    let (verify, verify_t) = Timed::measure(|| {
        let store_sum = store_summary(&store);
        let scene_sum = scene_summary(&scene);
        let edited_hash = {
            let coords = store.sorted_coords();
            coords.first().map(|&coord| {
                store.change_brick(coord, |brick| {
                    *brick = Brick::AIR;
                });
                store.content_hash()
            })
        };
        (store_sum, scene_sum, edited_hash)
    });
    let (store_sum, scene_sum, edited_hash) = verify;
    Ok(PipelineResult {
        header_index,
        read,
        decompress,
        decode,
        new_store,
        guard_apply,
        scene_setup,
        store_apply,
        scene_arrive,
        total,
        verify: verify_t,
        blocks: blocks.len(),
        records,
        packed_bytes,
        file_bytes,
        store: store_sum,
        scene: scene_sum,
        edited_hash,
    })
}

fn print_timings(prefix: &str, r: &PipelineResult) {
    println!(
        "{prefix}\ttotal_s {:.4}\ttotal_cpu_s {:.4}\theader_index_s {:.4}\tread_s {:.4}\tread_MB_s {:.1}\tdecompress_s {:.4}\tdecode_s {:.4}\tnew_store_s {:.4}\tguard_apply_s {:.4}\tscene_setup_s {:.4}\tstore_apply_s {:.4}\tscene_arrive_s {:.4}\tverify_s {:.4}\tblocks {}\trecords {}\tpacked_B {}\tfile_B {}",
        r.total.wall,
        r.total.cpu,
        r.header_index.wall,
        r.read.wall,
        if r.read.wall > 0.0 {
            r.packed_bytes as f64 / 1e6 / r.read.wall
        } else {
            0.0
        },
        r.decompress.wall,
        r.decode.wall,
        r.new_store.wall,
        r.guard_apply.wall,
        r.scene_setup.wall,
        r.store_apply.wall,
        r.scene_arrive.wall,
        r.verify.wall,
        r.blocks,
        r.records,
        r.packed_bytes,
        r.file_bytes,
    );
}

// Whole-view speed, scaled from the measured 100 m stages and the whole-fill counts of #564
// (4.92 M jobs, 11.20 M bricks arrived, 4.51 M drawn, 1,093 s to fill on the PC). Estimated, not
// measured: the whole fill itself was not run here.
fn print_whole_view_estimate(
    cold: &PipelineResult,
    warm: &PipelineResult,
    file: &Written,
    guard: &GuardData,
    near_bricks: usize,
    near_records: usize,
) {
    const WHOLE_JOBS: f64 = 4_920_000.0;
    const WHOLE_BRICKS: f64 = 11_200_000.0;
    const WHOLE_DRAWN: f64 = 4_510_000.0;
    let bricks_scale = WHOLE_BRICKS / near_bricks as f64;
    let records_scale = (WHOLE_JOBS + guard.records.len() as f64) / near_records as f64;
    let (guard_raw, guard_packed) = raw_packed_size_of(&guard.records);
    let jobs_raw = file.raw_total - guard_raw;
    let jobs_packed = file.packed_total - guard_packed;
    let raw_est = jobs_raw as f64 * bricks_scale + guard_raw as f64;
    let packed_est = jobs_packed as f64 * bricks_scale + guard_packed as f64;
    let file_factor = packed_est / file.packed_total as f64;
    let raw_factor = raw_est / file.raw_total as f64;
    let cold_read = cold.read.wall * file_factor;
    let warm_read = warm.read.wall * file_factor;
    let decompress = cold.decompress.wall * raw_factor;
    let decode_lo = cold.decode.wall * records_scale;
    let decode_hi = cold.decode.wall * bricks_scale;
    let store_lo = cold.store_apply.wall * records_scale;
    let store_hi = cold.store_apply.wall * bricks_scale;
    let guard_apply = cold.guard_apply.wall;
    let disk_lo = cold_read + decompress + decode_lo + store_lo + guard_apply;
    let disk_hi = cold_read + decompress + decode_hi + store_hi + guard_apply;
    let arrive_lo = cold.scene_arrive.wall * records_scale;
    let arrive_hi = cold.scene_arrive.wall * bricks_scale;
    println!(
        "whole_est_speed\tfile_packed_MB {:.1}\tfile_raw_MB {:.1}\tguard_packed_MB {:.2}\tjobs {WHOLE_JOBS:.0}\tbricks {WHOLE_BRICKS:.0}\tdrawn {WHOLE_DRAWN:.0}\tnear_bricks {near_bricks}\tfile_factor {file_factor:.2}\traw_factor {raw_factor:.2}\trecords_factor {records_scale:.2}\tbricks_factor {bricks_scale:.2}",
        packed_est / 1e6,
        raw_est / 1e6,
        guard_packed as f64 / 1e6,
    );
    println!(
        "whole_est_speed\tcold_read_s {cold_read:.3}\twarm_read_s {warm_read:.3}\tdecompress_s {decompress:.3}\tdecode_s {decode_lo:.3}..{decode_hi:.3}\tstore_apply_s {store_lo:.3}..{store_hi:.3}\tguard_apply_s {guard_apply:.3}\tdisk_pipeline_s {disk_lo:.2}..{disk_hi:.2}\tscene_arrive_s {arrive_lo:.1}..{arrive_hi:.1}\ttotal_s {:.1}..{:.1}\tpass_30s {}",
        disk_lo + arrive_lo,
        disk_hi + arrive_hi,
        if disk_hi + arrive_lo <= 30.0 {
            "yes"
        } else {
            "no"
        },
    );
    println!(
        "whole_est_speed\tat_564_scene_target_2.7us_brick arrive_s {:.1}\tdisk_plus_arrive_s {:.1}..{:.1}\tat_4.2us_brick arrive_s {:.1}",
        WHOLE_BRICKS * 2.7e-6,
        disk_lo + WHOLE_BRICKS * 2.7e-6,
        disk_hi + WHOLE_BRICKS * 2.7e-6,
        WHOLE_BRICKS * 4.2e-6,
    );
}

fn print_store(prefix: &str, s: &StoreSummary) {
    println!(
        "{prefix}\ttotal {}\tcontent_hash {}\tlod_hash {}\twater_hash {}\tcounts {:?}\tmemory_index_MiB {:.1}\tmemory_bricks_MiB {:.1}",
        s.total,
        s.content,
        s.lod,
        s.water,
        s.counts,
        mib(s.memory_index),
        mib(s.memory_bricks),
    );
}

fn print_scene(prefix: &str, s: &SceneSummary) {
    println!(
        "{prefix}\tchanged {}\tlevel_bricks {:?}\trefs {}\twords {}\tnodes {}\tholes {}",
        s.changed, s.level_bricks, s.refs, s.words, s.nodes, s.holes
    );
}

// ---------------------------------------------------------------------------------------------
// Checks against the real two-step loader, partial (far-only) load, damaged files.

fn verify_two_step(setup: &Setup, guard: &GuardData, records: &[Record]) -> bool {
    let jobs: Vec<&Job> = records
        .iter()
        .filter_map(|r| match r {
            Record::Job(j) => Some(j),
            Record::Guard { .. } => None,
        })
        .collect();
    let wanted = 24usize.min(jobs.len());
    if wanted == 0 {
        return true;
    }
    let step = jobs.len() / wanted;
    let sample: Vec<&Job> = (0..wanted).map(|i| jobs[i * step]).collect();
    let mut a = fresh_store(&setup.source);
    let mut b = fresh_store(&setup.source);
    for store in [&mut a, &mut b] {
        let mut cells = Vec::new();
        let mut resident = Vec::new();
        for rec in &guard.records {
            apply_record(store, rec, &mut resident, &mut cells);
        }
        store.stream_from(GUARD_FIRST);
    }
    let mut answers_ok = true;
    for j in &sample {
        let level = usize::from(j.level);
        let mut resident = Vec::new();
        let mut cells = Vec::new();
        apply_record(
            &mut a,
            &Record::Job((*j).clone()),
            &mut resident,
            &mut cells,
        );
        let (ground, plants, _) =
            children_generated_plants(&setup.source, level, j.coord, |_| false);
        let water = children_water(&setup.source, level - 1, &ground);
        b.hold_ground_children_with_water(level, j.coord, ground, &water, &plants);
        let real_answers = ChildAnswers::of(&setup.source, level, j.coord);
        if real_answers != j.answers() {
            answers_ok = false;
        }
        b.set_children_answers(level, j.coord, real_answers);
        for child in plants {
            let brick = setup.source.plant_brick(level - 1, child);
            let solid = level - 1 > 0 && setup.source.solid_below(level - 1, child);
            b.apply_plant(level - 1, child, brick, solid);
        }
    }
    let a_sum = store_summary(&a);
    let b_sum = store_summary(&b);
    let same = a_sum.same_ground(&b_sum);
    println!(
        "two_step\tsample {wanted}\tsame {same}\tanswers_ok {answers_ok}\tbricks_a {}\tbricks_b {}",
        a_sum.total, b_sum.total
    );
    same && answers_ok
}

struct PartialResult {
    blocks: usize,
    all_blocks: usize,
    packed_bytes: u64,
    records: usize,
    read: Timed,
    decompress: Timed,
    decode: Timed,
    apply: Timed,
    total: Timed,
    store: StoreSummary,
}

fn run_partial(
    path: &Path,
    key: &FileKey,
    setup: &Setup,
    min_level: u8,
    threads: usize,
    cold: bool,
) -> Result<PartialResult, LoadError> {
    let started = Instant::now();
    let cpu0 = process_cpu_s();
    let (parsed, _hi) = Timed::measure(|| -> Result<(Header, Vec<BlockIndex>), LoadError> {
        let mut f = open_rw(path, cold, false);
        let mut hb = Vec::new();
        read_exact_at(&mut f, 0, HEADER_BYTES, cold, &mut hb);
        let header = Header::parse(&hb, key).map_err(|e| {
            if e.starts_with("wrong key") {
                LoadError::WrongKey(e)
            } else {
                LoadError::Corrupt(e)
            }
        })?;
        let mut ib = Vec::new();
        read_exact_at(
            &mut f,
            header.index_offset,
            header.index_len as usize,
            cold,
            &mut ib,
        );
        let mut c = Cursor(&ib);
        let mut blocks = Vec::with_capacity(header.block_count as usize);
        for _ in 0..header.block_count {
            blocks.push(BlockIndex::read(&mut c));
        }
        Ok((header, blocks))
    });
    let (_header, all) = parsed?;
    let selected: Vec<&BlockIndex> = all
        .iter()
        .filter(|b| b.first_level >= min_level && b.last_level >= min_level)
        .collect();
    let mut packed_vec = Vec::with_capacity(selected.len());
    let mut raw_lens = Vec::with_capacity(selected.len());
    let ((), read) = Timed::measure(|| {
        let mut f = open_rw(path, cold, false);
        for b in &selected {
            let mut data = Vec::new();
            read_exact_at(
                &mut f,
                b.data_offset,
                b.packed_len as usize,
                cold,
                &mut data,
            );
            if fnv64(&data) != b.checksum {
                panic!("block checksum");
            }
            packed_vec.push(data);
            raw_lens.push(b.raw_len);
        }
    });
    let packed_bytes: u64 = selected.iter().map(|b| u64::from(b.packed_len)).sum();
    let (raw, decompress) = decompress_blocks(&packed_vec, &raw_lens, threads);
    let (decoded, decode) = decode_blocks(&raw, threads)?;
    let mut store = fresh_store(&setup.source);
    let ((), apply) = Timed::measure(|| {
        let mut cells = Vec::new();
        let mut resident = Vec::new();
        for block in &decoded {
            for rec in block {
                if matches!(rec, Record::Guard { .. }) {
                    apply_record(&mut store, rec, &mut resident, &mut cells);
                }
            }
        }
        store.stream_from(GUARD_FIRST);
        for block in &decoded {
            for rec in block {
                if matches!(rec, Record::Job(_)) {
                    apply_record(&mut store, rec, &mut resident, &mut cells);
                }
            }
        }
    });
    let store_sum = store_summary(&store);
    let records: usize = decoded.iter().map(Vec::len).sum();
    let total = Timed {
        wall: started.elapsed().as_secs_f64(),
        cpu: process_cpu_s() - cpu0,
    };
    Ok(PartialResult {
        blocks: selected.len(),
        all_blocks: all.len(),
        packed_bytes,
        records,
        read,
        decompress,
        decode,
        apply,
        total,
        store: store_sum,
    })
}

fn try_damaged(label: &str, path: &Path, key: &FileKey, setup: &Setup) -> Result<(), LoadError> {
    let began = Instant::now();
    let out = load_compressed(path, key, 16, true);
    match &out {
        Ok(_) => println!(
            "damage\t{label}\tOK_UNEXPECTED\tt_s {:.4}",
            began.elapsed().as_secs_f64()
        ),
        Err(e) => {
            let kind = match e {
                LoadError::WrongKey(_) => "WrongKey",
                LoadError::Corrupt(_) => "Corrupt",
                LoadError::Io(_) => "Io",
            };
            println!(
                "damage\t{label}\t{kind}\tt_s {:.4}\tmsg {:?}",
                began.elapsed().as_secs_f64(),
                format!("{e:?}")
            );
        }
    }
    let _ = setup;
    out.map(|_| ())
}

fn corruption_tests(
    files: &Path,
    source_path: &Path,
    key: &FileKey,
    written: &Written,
    setup: &Setup,
) {
    let copy = |name: &str| -> PathBuf {
        let p = files.join(name);
        let _ = fs::remove_file(&p);
        fs::copy(source_path, &p).expect("copy trial file");
        p
    };
    let bad_magic = copy("damage_magic.bin");
    {
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&bad_magic)
            .unwrap();
        let mut b = [0u8; 1];
        f.seek(SeekFrom::Start(0)).unwrap();
        f.read_exact(&mut b).unwrap();
        b[0] ^= 0xff;
        f.seek(SeekFrom::Start(0)).unwrap();
        f.write_all(&b).unwrap();
    }
    let _ = try_damaged("bad_magic", &bad_magic, key, setup);
    let bad_header = copy("damage_header_checksum.bin");
    {
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&bad_header)
            .unwrap();
        let mut b = [0u8; 1];
        f.seek(SeekFrom::Start(124)).unwrap();
        f.read_exact(&mut b).unwrap();
        b[0] ^= 0xff;
        f.seek(SeekFrom::Start(124)).unwrap();
        f.write_all(&b).unwrap();
    }
    let _ = try_damaged("bad_header_checksum", &bad_header, key, setup);
    let wrong_key = FileKey {
        generator_version: key.generator_version + 1,
        ..key.clone()
    };
    let _ = try_damaged("wrong_generator_version", source_path, &wrong_key, setup);
    let bad_version_on_disk = copy("damage_generator_version.bin");
    {
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&bad_version_on_disk)
            .unwrap();
        let mut b = [0u8; 1];
        f.seek(SeekFrom::Start(12)).unwrap();
        f.read_exact(&mut b).unwrap();
        b[0] ^= 0xff;
        f.seek(SeekFrom::Start(12)).unwrap();
        f.write_all(&b).unwrap();
    }
    let _ = try_damaged(
        "generator_version_changed",
        &bad_version_on_disk,
        key,
        setup,
    );
    let trunc = copy("damage_truncated.bin");
    {
        let f = OpenOptions::new().write(true).open(&trunc).unwrap();
        let len = f.metadata().unwrap().len();
        f.set_len(len / 4).unwrap();
    }
    let _ = try_damaged("truncated_short", &trunc, key, setup);
    let bad_block = copy("damage_block.bin");
    if let Some(block) = written.blocks.get(written.blocks.len() / 2) {
        let at = block.data_offset + u64::from(block.packed_len / 2);
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&bad_block)
            .unwrap();
        let mut b = [0u8; 1];
        f.seek(SeekFrom::Start(at)).unwrap();
        f.read_exact(&mut b).unwrap();
        b[0] ^= 0x55;
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all(&b).unwrap();
        f.sync_all().unwrap();
    }
    let _ = try_damaged("block_checksum", &bad_block, key, setup);
}

fn raw_packed_size_of(records: &[Record]) -> (u64, u64) {
    let (raw, _) = raw_blocks(records);
    let raw_len: u64 = raw.iter().map(|b| b.len() as u64).sum();
    let mut comp = zstd::bulk::Compressor::new(1).unwrap();
    let packed = raw
        .iter()
        .map(|b| comp.compress(b).unwrap().len() as u64)
        .sum();
    (raw_len, packed)
}

fn index_lookup(blocks: &[BlockIndex], target: (u8, u8, BrickCoord)) -> (bool, usize) {
    let mut lo = 0usize;
    let mut hi = blocks.len();
    let mut probes = 0usize;
    while lo < hi {
        let mid = (lo + hi) / 2;
        probes += 1;
        let last = block_last_key(&blocks[mid]);
        if key_order(last, target) == std::cmp::Ordering::Less {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo >= blocks.len() {
        return (false, probes);
    }
    let b = &blocks[lo];
    let first = block_first_key(b);
    let last = block_last_key(b);
    let within = key_order(first, target) != std::cmp::Ordering::Greater
        && key_order(target, last) != std::cmp::Ordering::Greater;
    (within, probes)
}

fn policy_tests(
    setup: &Setup,
    guard: &GuardData,
    near: &NearData,
    records: &[Record],
    key: &FileKey,
    written: &Written,
    pipeline: &PipelineResult,
) {
    // #634: the list of saved pieces in RAM: lookup time and a miss that reads no disk.
    let mut keys: Vec<(u8, u8, BrickCoord)> = Vec::with_capacity(records.len());
    for r in records {
        match r {
            Record::Job(j) => keys.push((1, j.level, j.coord)),
            Record::Guard { cell, .. } => keys.push((0, TOP as u8, *cell)),
        }
    }
    let (set, build) = Timed::measure(|| {
        let mut set: HashSet<(usize, BrickCoord)> = HashSet::with_capacity(keys.len());
        for &(_, level, coord) in &keys {
            set.insert((usize::from(level), coord));
        }
        set
    });
    let set_bytes = set.capacity()
        * (std::mem::size_of::<(usize, BrickCoord)>() + std::mem::size_of::<usize>() + 1);
    let n = 200_000usize;
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut hits = 0usize;
    let ((), lookup) = Timed::measure(|| {
        for _ in 0..n {
            let k = keys[(next() as usize) % keys.len()];
            hits += usize::from(set.contains(&(usize::from(k.1), k.2)));
        }
    });
    let mut index_hits = 0usize;
    let mut probes = 0usize;
    let ((), index_t) = Timed::measure(|| {
        for _ in 0..n {
            let k = keys[(next() as usize) % keys.len()];
            let (found, p) = index_lookup(&written.blocks, k);
            index_hits += usize::from(found);
            probes += p;
        }
    });
    let mut miss_hits = 0usize;
    let ((), miss_t) = Timed::measure(|| {
        for _ in 0..n {
            let k = keys[(next() as usize) % keys.len()];
            let miss = (
                k.0,
                k.1,
                BrickCoord([k.2.0[0].wrapping_add(1_000_003), k.2.0[1], k.2.0[2]]),
            );
            if set.contains(&(usize::from(miss.1), miss.2)) {
                miss_hits += 1;
            }
            let (found, _) = index_lookup(&written.blocks, miss);
            if found {
                miss_hits += 1;
            }
        }
    });
    println!(
        "policy\tram_list\tkeys {}\tbuild_s {:.4}\tlookup_ns {:.1}\thits {}\tset_MiB {:.1}\tindex_lookup_ns {:.1}\tindex_hits {}\tavg_probes {:.2}\tmiss_ns {:.1}\tmiss_hits {}",
        keys.len(),
        build.wall,
        lookup.wall * 1e9 / n as f64,
        hits,
        set_bytes as f64 / 1048576.0,
        index_t.wall * 1e9 / n as f64,
        index_hits,
        probes as f64 / n as f64,
        miss_t.wall * 1e9 / n as f64,
        miss_hits,
    );
    // #633 / #634: compressed in RAM and the far-level prefix only.
    let (guard_raw, guard_packed) = raw_packed_size_of(&guard.records);
    let jobs_raw = written.raw_total.saturating_sub(guard_raw);
    let jobs_packed = written.packed_total.saturating_sub(guard_packed);
    println!(
        "policy\tcompressed_ram\tfile_packed_B {}\tguard_packed_B {}\tjobs_packed_B {}\tjobs_raw_B {}\tdecompress_s {:.4}\tfile_ratio {:.2}:1\tjobs_ratio {:.2}:1",
        written.packed_total,
        guard_packed,
        jobs_packed,
        jobs_raw,
        pipeline.decompress.wall,
        written.raw_total as f64 / written.packed_total.max(1) as f64,
        jobs_raw as f64 / jobs_packed.max(1) as f64,
    );
    // Write queue: per-block compress time and write time, queue depth, drops under a limit.
    let mut times = written.pack_times_s.clone();
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let pct = |p: f64| -> f64 {
        if times.is_empty() {
            0.0
        } else {
            times[((times.len() - 1) as f64 * p) as usize]
        }
    };
    let blocks = written.blocks.len().max(1);
    let write_each = written.write.wall / blocks as f64;
    let median = if times.is_empty() {
        0.0
    } else {
        times[times.len() / 2]
    };
    let cap_bytes = 64u64 * 1024 * 1024;
    let block_bytes = if written.blocks.is_empty() {
        0
    } else {
        written
            .blocks
            .iter()
            .map(|b| u64::from(b.packed_len))
            .sum::<u64>()
            / blocks as u64
    };
    let mut queue_bytes = 0.0f64;
    let mut max_queue = 0.0f64;
    let mut dropped_blocks = 0usize;
    let mut dropped_bytes = 0u64;
    for _ in 0..written.blocks.len() {
        let adds = block_bytes as f64;
        if queue_bytes + adds > cap_bytes as f64 {
            dropped_blocks += 1;
            dropped_bytes += block_bytes;
        } else {
            queue_bytes += adds;
        }
        // Drain at the measured writer rate during one producer block time.
        let drained = if write_each > 0.0 {
            (median / write_each).min(1.0) * block_bytes as f64
        } else {
            adds
        };
        queue_bytes = (queue_bytes - drained).max(0.0);
        max_queue = max_queue.max(queue_bytes);
    }
    println!(
        "policy\twrite_queue\tblocks {}\tcompress_p50_ms {:.2}\tcompress_p95_ms {:.2}\tcompress_max_ms {:.2}\traw_mean_KB {:.1}\tpacked_mean_KB {:.1}\twrite_each_ms {:.3}\twrite_MB_s {:.1}\tgen_MB_s {:.1}\tcap_MiB {}\tmax_queue_MiB {:.1}\tdropped_blocks {}\tdropped_MiB {:.2}",
        blocks,
        pct(0.5) * 1e3,
        pct(0.95) * 1e3,
        times.last().copied().unwrap_or(0.0) * 1e3,
        written.raw_total as f64 / blocks as f64 / 1024.0,
        written.packed_total as f64 / blocks as f64 / 1024.0,
        write_each * 1e3,
        written.packed_total as f64 / 1e6 / written.write.wall.max(1e-9),
        written.packed_total as f64 / 1e6 / near.gen_wall.max(1e-9),
        cap_bytes / 1048576,
        max_queue / 1048576.0,
        dropped_blocks,
        dropped_bytes as f64 / 1048576.0,
    );
    // #597 ground cache policy numbers: measured 100 m, scaled to 200 m and 1 km, and the
    // cache cap on this PC (10% of 189 GiB free is 18.9 GiB, under the 20 GiB cap).
    let gb = |bytes: f64| bytes / 1e9;
    let s100 = jobs_packed as f64;
    let cpu100 = near.gen_cpu + guard.cpu;
    let thread_h = |scale: f64| cpu100 * scale / 3600.0;
    let cap = (20.0 * 1024.0f64.powi(3)).min(0.1 * 189.0 * 1024.0f64.powi(3));
    let s200 = s100 * 4.0;
    let s1k = s100 * 100.0;
    let guard_b = guard_packed as f64;
    let mut room = cap;
    let mut cached_1k = 0usize;
    while room >= s1k + guard_b {
        room -= s1k;
        cached_1k += 1;
    }
    println!(
        "policy\t#597\tcap_GB {:.2}\t100m_jobs_GB {:.4}\t200m_scaled_GB {:.3}\t1km_scaled_GB {:.2}\t200m_thread_h {:.3}\t1km_thread_h {:.2}\tguard_13_17_GB {:.4}\tguard_thread_h {:.3}\t1km_regions_in_cap {}\tstated_200m 0.2GB/0.9th\tstated_1km 5GB/23th\tstated_planet8+ 1.35GB/119th",
        cap / 1e9,
        gb(s100),
        gb(s200),
        gb(s1k),
        thread_h(4.0),
        thread_h(100.0),
        gb(guard_b),
        guard.cpu / 3600.0,
        cached_1k,
    );
    // Eviction order: oldest first, the current world's home, builds and coarse Planet added
    // last so they evict older worlds instead of being evicted.
    let mut used = 0.0f64;
    let mut kept: Vec<(String, f64)> = Vec::new();
    let mut evicted_old = 0usize;
    let mut push = |name: &str, size: f64, used: &mut f64, kept: &mut Vec<(String, f64)>| {
        while *used + size > cap && !kept.is_empty() {
            let (_, old) = kept.remove(0);
            *used -= old;
            evicted_old += 1;
        }
        if *used + size <= cap {
            *used += size;
            kept.push((name.to_string(), size));
        }
    };
    for _ in 0..16 {
        push("old_1km", s1k, &mut used, &mut kept);
    }
    push("current_home_1km", s1k, &mut used, &mut kept);
    push("current_build_200m", s200, &mut used, &mut kept);
    push("current_planet_guard", guard_b, &mut used, &mut kept);
    let has = |n: &str| kept.iter().any(|(k, _)| k == n);
    let _ = key;
    let _ = setup;
    println!(
        "policy\teviction\tcap_GB {:.2}\tused_GB {:.2}\tevicted_old {}\tkept_old_1km {}\tprotected home {} builds {} coarse {}",
        cap / 1e9,
        gb(used),
        evicted_old,
        kept.iter().filter(|(k, _)| k == "old_1km").count(),
        has("current_home_1km"),
        has("current_build_200m"),
        has("current_planet_guard"),
    );
}

fn files_dir() -> PathBuf {
    let dir = work_dir().join("files");
    fs::create_dir_all(&dir).expect("trial files directory");
    dir
}

fn print_written(prefix: &str, w: &Written, total: &Timed) {
    println!(
        "{prefix}\tpath {:?}\trecords {}\tbricks {}\traw_B {}\tpacked_B {}\tfile_B {}\tratio {:.2}\tpack_wall_s {:.4}\tpack_cpu_s {:.4}\twrite_wall_s {:.4}\tpack_MB_s {:.1}\twrite_MB_s {:.1}\ttotal_wall_s {:.4}\ttotal_cpu_s {:.4}",
        w.path,
        w.records,
        w.bricks,
        w.raw_total,
        w.packed_total,
        w.file_len,
        w.raw_total as f64 / w.packed_total.max(1) as f64,
        w.pack.wall,
        w.pack.cpu,
        w.write.wall,
        w.raw_total as f64 / 1e6 / w.pack.wall.max(1e-9),
        w.packed_total as f64 / 1e6 / w.write.wall.max(1e-9),
        total.wall,
        total.cpu,
    );
}

fn run_standard_reads(
    label: &str,
    path: &Path,
    key: &FileKey,
    setup: &Setup,
    reference: &StoreSummary,
    reference_scene: Option<&SceneSummary>,
    sample: &mut Option<PipelineResult>,
) -> Result<(), String> {
    for threads in [1usize, 4usize] {
        let r = run_pipeline(path, key, setup, threads, true).map_err(|e| format!("{e:?}"))?;
        print_timings(&format!("{label}_cold_t{threads}"), &r);
        println!(
            "{label}_cold_t{threads}\tmatch {}\tedit_differs {}",
            r.store.same_ground(reference),
            r.edited_hash.is_some_and(|h| h != r.store.content)
        );
        if let Some(rs) = reference_scene {
            println!(
                "{label}_cold_t{threads}\tscene_match {} level_bricks_equal {}",
                r.scene.level_bricks == rs.level_bricks,
                r.scene.level_bricks == rs.level_bricks
            );
        }
        if sample.is_none() {
            *sample = Some(r);
        }
    }
    let all = setup.profile.threads;
    for run in 1..=3 {
        let r = run_pipeline(path, key, setup, all, true).map_err(|e| format!("{e:?}"))?;
        print_timings(&format!("{label}_cold_t{all}_r{run}"), &r);
        println!(
            "{label}_cold_t{all}_r{run}\tmatch {}\tedit_differs {}",
            r.store.same_ground(reference),
            r.edited_hash.is_some_and(|h| h != r.store.content)
        );
        if let Some(rs) = reference_scene {
            println!(
                "{label}_cold_t{all}_r{run}\tscene_match {}",
                r.scene.level_bricks == rs.level_bricks
            );
        }
        if sample.is_none() {
            *sample = Some(r);
        }
    }
    // Warm: one pass takes the file into the OS cache, then three measured buffered passes.
    let _warmup = run_pipeline(path, key, setup, all, false).map_err(|e| format!("{e:?}"))?;
    for run in 1..=3 {
        let r = run_pipeline(path, key, setup, all, false).map_err(|e| format!("{e:?}"))?;
        print_timings(&format!("{label}_warm_t{all}_r{run}"), &r);
        println!(
            "{label}_warm_t{all}_r{run}\tmatch {}\tedit_differs {}",
            r.store.same_ground(reference),
            r.edited_hash.is_some_and(|h| h != r.store.content)
        );
        if let Some(rs) = reference_scene {
            println!(
                "{label}_warm_t{all}_r{run}\tscene_match {}",
                r.scene.level_bricks == rs.level_bricks
            );
        }
    }
    Ok(())
}

fn mode_guard(setup: &Setup, guard: &GuardData) -> Result<(), String> {
    let key = setup.file_key();
    let reference = generate_reference_guard(setup, guard);
    println!(
        "guard_gen\tcells {}\tbricks {}\twater {}\tper_level {:?}\twall_s {:.4}\tcpu_s {:.4}",
        guard.records.len(),
        guard.bricks,
        guard.water,
        guard.per_level,
        guard.wall,
        guard.cpu
    );
    print_store("guard_gen_store", &reference);
    let mut recs = guard.records.clone();
    sort_level_morton(&mut recs);
    let path = files_dir().join("guard.bin");
    let t0 = Instant::now();
    let c0 = process_cpu_s();
    let written = write_file(&path, &recs, &key).map_err(|e| format!("write: {e}"))?;
    let total = Timed {
        wall: t0.elapsed().as_secs_f64(),
        cpu: process_cpu_s() - c0,
    };
    print_written("guard_file", &written, &total);
    let mut sample = None;
    run_standard_reads("guard", &path, &key, setup, &reference, None, &mut sample)?;
    // Scaled Guard / far levels in RAM: compressed size and decode time are in the pipeline.
    if let Some(s) = &sample {
        println!(
            "guard_ram\tcompressed_B {}\tdecompress_s {:.4}\tdecode_s {:.4}\tguard_apply_s {:.4}",
            written.packed_total, s.decompress.wall, s.decode.wall, s.guard_apply.wall
        );
    }
    Ok(())
}

fn mode_hundred(setup: &Setup, guard: &GuardData) -> Result<(), String> {
    let key = setup.file_key();
    let mut near = generate_near(setup, guard, NEAR_RADIUS)?;
    println!(
        "near_gen\tguard_records {}\tjob_records {}\tarrivals {}\tbricks {}\tgenerated {}\tplant_passes {}\tbatches {}\tfar_dropped {}\twall_s {:.4}\tcpu_s {:.4}\tjob_cpu_s {:.4}",
        near.guard_records,
        near.job_records,
        near.arrivals,
        near.bricks,
        near.generated,
        near.plant_passes,
        near.batches,
        near.far_dropped,
        near.gen_wall,
        near.gen_cpu,
        near.gen_job_cpu,
    );
    println!("near_gen\tper_level_jobs {:?}", near.per_level_jobs);
    println!(
        "near_gen\tper_level_bricks_by_brick_level {:?}",
        near.per_level_bricks
    );
    println!(
        "near_gen\tper_level_generated_by_brick_level {:?}",
        near.per_level_generated
    );
    let (guard_raw, guard_packed) = raw_packed_size_of(&guard.records);
    println!(
        "near_gen\tguard_bricks {} guard_bricks_per_level {:?} guard_raw_B {guard_raw} guard_packed_B {guard_packed}",
        guard.bricks, guard.per_level,
    );
    print_store("near_gen_store", &near.store);
    print_scene("near_gen_scene", &near.scene);
    let two_ok = verify_two_step(setup, guard, &near.records);
    println!("near_verify\ttwo_step {two_ok}");
    let mut records = std::mem::take(&mut near.records);
    let files = files_dir();
    let path_load = files.join("near_loadorder.bin");
    let t0 = Instant::now();
    let c0 = process_cpu_s();
    let written_load = write_file(&path_load, &records, &key).map_err(|e| format!("write: {e}"))?;
    let total_load = Timed {
        wall: t0.elapsed().as_secs_f64(),
        cpu: process_cpu_s() - c0,
    };
    print_written("near_file_loadorder", &written_load, &total_load);
    sort_level_morton(&mut records);
    let path_morton = files.join("near_levelmorton.bin");
    let t0 = Instant::now();
    let c0 = process_cpu_s();
    let written_morton =
        write_file(&path_morton, &records, &key).map_err(|e| format!("write: {e}"))?;
    let total_morton = Timed {
        wall: t0.elapsed().as_secs_f64(),
        cpu: process_cpu_s() - c0,
    };
    print_written("near_file_levelmorton", &written_morton, &total_morton);
    // Per-level raw and packed bytes of the sorted file (blocks fall on level boundaries).
    let mut raw_by = [0u64; TOP + 1];
    let mut packed_by = [0u64; TOP + 1];
    let mut blocks_by = [0u64; TOP + 1];
    let mut records_by = [0u64; TOP + 1];
    for b in &written_morton.blocks {
        if b.first_level == b.last_level {
            let l = usize::from(b.first_level);
            raw_by[l] += u64::from(b.raw_len);
            packed_by[l] += u64::from(b.packed_len);
            blocks_by[l] += 1;
            records_by[l] += u64::from(b.records);
        }
    }
    for l in 0..=TOP {
        if blocks_by[l] > 0 {
            let child_bricks = if l == 0 {
                0
            } else {
                near.per_level_bricks[l - 1]
            };
            println!(
                "near_level\tkey_L{l}\tblocks {}\trecords {}\traw_B {}\tpacked_B {}\tchild_bricks_at_L{}\t{}",
                blocks_by[l],
                records_by[l],
                raw_by[l],
                packed_by[l],
                l.saturating_sub(1),
                child_bricks
            );
        }
    }
    // First cold all-threads run, then policy tests while the records are in memory.
    let cold_sample: PipelineResult = {
        let all = setup.profile.threads;
        let r = run_pipeline(&path_morton, &key, setup, all, true).map_err(|e| format!("{e:?}"))?;
        print_timings("near_cold_t16_r1", &r);
        println!(
            "near_cold_t16_r1\tmatch {}\tedit_differs {}\tscene_match {}",
            r.store.same_ground(&near.store),
            r.edited_hash.is_some_and(|h| h != r.store.content),
            r.scene.level_bricks == near.scene.level_bricks
        );
        policy_tests(setup, guard, &near, &records, &key, &written_morton, &r);
        r
    };
    {
        let gen_wall = near.gen_wall;
        let read_total = cold_sample.total.wall;
        let non_disk = read_total - cold_sample.read.wall;
        let packed_mb = cold_sample.packed_bytes as f64 / 1e6;
        let break_even = (gen_wall - non_disk).max(0.0) / packed_mb.max(1e-9);
        let cold_rate = packed_mb / cold_sample.read.wall.max(1e-9);
        println!(
            "regen_compare\tgen_wall_s {:.3}\tgen_cpu_s {:.3}\tjob_cpu_s {:.3}\tgen_jobs {}\tgen_generated {}\tgen_bricks {}\tread_total_s {:.3}\tread_cpu_s {:.3}\tspeedup_wall {:.2}\tspeedup_cpu {:.2}\tnon_disk_s {:.3}\tfile_packed_MB {:.2}\tcold_read_MB_s {:.1}\tbreak_even_read_MB_s {:.3}",
            gen_wall,
            near.gen_cpu,
            near.gen_job_cpu,
            near.job_records,
            near.generated,
            near.bricks,
            read_total,
            cold_sample.total.cpu,
            gen_wall / read_total.max(1e-9),
            near.gen_cpu / cold_sample.total.cpu.max(1e-9),
            non_disk,
            packed_mb,
            cold_rate,
            break_even,
        );
    }
    drop(records);
    // Remaining cold and warm runs (all threads cold has two more, 1 and 4 threads, warm).
    {
        let all = setup.profile.threads;
        let mut warm_sample: Option<PipelineResult> = None;
        for run in [2, 3] {
            let r =
                run_pipeline(&path_morton, &key, setup, all, true).map_err(|e| format!("{e:?}"))?;
            print_timings(&format!("near_cold_t{all}_r{run}"), &r);
            println!(
                "near_cold_t{all}_r{run}\tmatch {}\tedit_differs {}\tscene_match {}",
                r.store.same_ground(&near.store),
                r.edited_hash.is_some_and(|h| h != r.store.content),
                r.scene.level_bricks == near.scene.level_bricks
            );
        }
        for threads in [1usize, 4usize] {
            let r = run_pipeline(&path_morton, &key, setup, threads, true)
                .map_err(|e| format!("{e:?}"))?;
            print_timings(&format!("near_cold_t{threads}"), &r);
            println!(
                "near_cold_t{threads}\tmatch {}\tedit_differs {}\tscene_match {}",
                r.store.same_ground(&near.store),
                r.edited_hash.is_some_and(|h| h != r.store.content),
                r.scene.level_bricks == near.scene.level_bricks
            );
        }
        let _warmup =
            run_pipeline(&path_morton, &key, setup, all, false).map_err(|e| format!("{e:?}"))?;
        for run in 1..=3 {
            let r = run_pipeline(&path_morton, &key, setup, all, false)
                .map_err(|e| format!("{e:?}"))?;
            print_timings(&format!("near_warm_t{all}_r{run}"), &r);
            println!(
                "near_warm_t{all}_r{run}\tmatch {}\tedit_differs {}\tscene_match {}",
                r.store.same_ground(&near.store),
                r.edited_hash.is_some_and(|h| h != r.store.content),
                r.scene.level_bricks == near.scene.level_bricks
            );
            if run == 3 {
                warm_sample = Some(r);
            }
        }
        if let Some(warm) = &warm_sample {
            print_whole_view_estimate(
                &cold_sample,
                warm,
                &written_morton,
                guard,
                near.bricks,
                cold_sample.records,
            );
        }
    }
    // #633: far levels only (no fine ground): read the prefix of blocks with level >= 8.
    let partial = run_partial(&path_morton, &key, setup, 8, setup.profile.threads, true)
        .map_err(|e| format!("{e:?}"))?;
    let mut far_ok = true;
    for l in 7..=TOP {
        if partial.store.counts[l] != near.store.counts[l] {
            far_ok = false;
        }
    }
    println!(
        "near_partial\tmin_level 8\tblocks {}/{}\tpacked_B {}\trecords {}\tread_s {:.4}\tdecompress_s {:.4}\tdecode_s {:.4}\tapply_s {:.4}\ttotal_s {:.4}\tfar_counts_match {far_ok}\tcounts_from7 {:?}",
        partial.blocks,
        partial.all_blocks,
        partial.packed_bytes,
        partial.records,
        partial.read.wall,
        partial.decompress.wall,
        partial.decode.wall,
        partial.apply.wall,
        partial.total.wall,
        &partial.store.counts[7..],
    );
    corruption_tests(&files, &path_morton, &key, &written_morton, setup);
    // The other ordering's size and read time for comparison.
    let r = run_pipeline(&path_load, &key, setup, setup.profile.threads, true)
        .map_err(|e| format!("{e:?}"))?;
    print_timings("near_loadorder_cold_t16", &r);
    println!(
        "near_loadorder_cold_t16\tmatch {}\tscene_match {}",
        r.store.same_ground(&near.store),
        r.scene.level_bricks == near.scene.level_bricks
    );
    Ok(())
}

fn main() -> Result<(), String> {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "all".to_string());
    let setup = setup();
    if mode == "size" {
        return mode_size(&setup);
    }
    let guard = build_guard(&setup);
    match mode.as_str() {
        "guard" => mode_guard(&setup, &guard),
        "hundred" => mode_hundred(&setup, &guard),
        "all" => {
            mode_guard(&setup, &guard)?;
            mode_size(&setup)?;
            mode_hundred(&setup, &guard)
        }
        other => Err(format!("unknown mode {other}")),
    }
}

struct SiteSample {
    name: String,
    land: bool,
    up: [f64; 3],
    elevation_m: f64,
    ground_voxels: f64,
}

fn texel_weight(d: [f64; 3]) -> f64 {
    let m = d.iter().fold(0.0f64, |m, c| m.max(c.abs()));
    let major = d.iter().position(|c| c.abs() == m).unwrap();
    let mut w = m * m * m;
    for (k, c) in d.iter().enumerate() {
        if k != major {
            w *= (1.0 + 3.0 * (c / m).abs()).sqrt();
        }
    }
    w
}

fn pick_sites(setup: &Setup) -> (Vec<SiteSample>, f64) {
    let map = setup.planet.map();
    let size = map.size();
    let step = 16u32;
    let mut land = Vec::new();
    let mut sea = Vec::new();
    let mut land_area = 0.0f64;
    let mut sea_area = 0.0f64;
    for face in 0..6 {
        for j in (0..size).step_by(step as usize) {
            for i in (0..size).step_by(step as usize) {
                let t = map.texel(face, i, j);
                let raw = map.texel_direction(face, i, j);
                let len = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt();
                let up = raw.map(|c| c / len);
                let w = texel_weight(raw);
                if t.elevation >= planet_gen::world_map::SEA_LEVEL {
                    land_area += w;
                    land.push((
                        (t.family.number(), t.biome.0, t.elevation),
                        w,
                        (face, i, j),
                        up,
                    ));
                } else {
                    sea_area += w;
                    sea.push(((0u8, 0u8, t.elevation), w, (face, i, j), up));
                }
            }
        }
    }
    let share = land_area / (land_area + sea_area);
    let mut out = Vec::new();
    for (mut list, n, is_land) in [(land, 8usize, true), (sea, 4usize, false)] {
        list.sort_by_key(|x| (x.0, x.2));
        let total: f64 = list.iter().map(|x| x.1).sum();
        let (mut at, mut sum) = (0usize, 0.0f64);
        for (key, w, (face, i, j), up) in list {
            sum += w;
            if at < n && sum >= total * (at as f64 + 0.5) / n as f64 {
                let elevation_m = f64::from(key.2) / 4.0;
                let sea_radius = setup.planet.sea_radius();
                let gh = setup.planet.ground_height(up.map(|c| c * sea_radius));
                out.push(SiteSample {
                    name: format!(
                        "{}_{}m_elev{}_face{}_i{}_j{}",
                        if is_land { "land" } else { "sea" },
                        if elevation_m >= 0.0 { "+" } else { "-" },
                        elevation_m.abs(),
                        face,
                        i,
                        j,
                    ),
                    land: is_land,
                    up,
                    elevation_m,
                    ground_voxels: gh,
                });
                at += 1;
            }
        }
    }
    for s in &out {
        println!(
            "site\t{}\tland {}\telev_m {:.1}\tground_height_voxels {:.1}\tup {:?}",
            s.name, s.land, s.elevation_m, s.ground_voxels, s.up
        );
    }
    println!("site\tland_share_area {:.3}", share);
    (out, share)
}

#[derive(Clone, Default)]
struct SiteLevel {
    jobs: u64,
    bricks: u64,
    generated: u64,
    water: u64,
    cpu_s: f64,
    area_km2: f64,
}

fn mode_size(setup: &Setup) -> Result<(), String> {
    let (sites, land_share) = pick_sites(setup);
    let sea_radius = setup.planet.sea_radius();
    let threads = machine::threads().min(setup.profile.threads);
    let source = &setup.source;
    let mut per_site_level: Vec<Vec<SiteLevel>> = vec![vec![SiteLevel::default(); 13]; sites.len()];
    let mut level_records: Vec<Vec<Record>> = (0..13).map(|_| Vec::new()).collect();
    for (si, site) in sites.iter().enumerate() {
        let radius = sea_radius + site.ground_voxels;
        let point = site.up.map(|c| c * radius);
        let up = site.up;
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let e1 = cross(
            up,
            if up[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            },
        );
        let e1 = e1.map(|c| c / dot(e1, e1).sqrt());
        let e2 = cross(up, e1);
        for level in 0..=12usize {
            let side_vox = f64::from(BRICK_SIZE) * f64::from(1u32 << (level + 1));
            let side_m = side_vox / VOXELS_PER_METRE;
            let half_m = 1.5 * side_m;
            let vertical_m = 12.0 + side_m;
            let half_vox = half_m * VOXELS_PER_METRE;
            let vertical_vox = vertical_m * VOXELS_PER_METRE;
            let reach = (half_vox * half_vox + vertical_vox * vertical_vox).sqrt() + side_vox;
            let lo: [i32; 3] =
                std::array::from_fn(|a| ((point[a] - reach) / side_vox).floor() as i32);
            let hi: [i32; 3] =
                std::array::from_fn(|a| ((point[a] + reach) / side_vox).floor() as i32);
            let mut keys = Vec::new();
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        let c = BrickCoord([x, y, z]);
                        let pos: [f64; 3] =
                            std::array::from_fn(|a| (f64::from(c.0[a]) + 0.5) * side_vox);
                        let depth = dot(pos, up);
                        let u = dot(pos, e1) / depth * radius;
                        let v = dot(pos, e2) / depth * radius;
                        let radial = dot(pos, pos).sqrt() - radius;
                        if u.abs() <= half_vox
                            && v.abs() <= half_vox
                            && radial.abs() <= vertical_vox
                        {
                            keys.push((level + 1, c));
                        }
                    }
                }
            }
            let jobs = machine::par_map(&keys, 4, threads, |&(lvl, coord)| {
                run_job(source, lvl, coord, 0)
            });
            let mut stats = SiteLevel {
                jobs: jobs.len() as u64,
                area_km2: (2.0 * half_m / 1000.0).powi(2),
                ..Default::default()
            };
            for job in jobs {
                stats.bricks += job.bricks.len() as u64;
                stats.generated += u64::from(job.generated);
                stats.water += job.water.len() as u64;
                stats.cpu_s += job.cpu_s;
                level_records[level].push(Record::Job(job));
            }
            per_site_level[si][level] = stats;
        }
    }
    // Per-level density and bytes/brick. Records for a level from all sites are packed together in
    // 256 KiB blocks, as the real file would pack a level.
    let planet_km2 = 4.0 * std::f64::consts::PI * (sea_radius / VOXELS_PER_METRE / 1000.0).powi(2);
    let mut combined: Vec<(f64, f64, f64, f64, f64)> = vec![(0.0, 0.0, 0.0, 0.0, 0.0); 13];
    for level in 0..=12usize {
        let mut land = SiteLevel::default();
        let mut sea = SiteLevel::default();
        let mut land_min = f64::MAX;
        let mut land_max = 0.0f64;
        let mut sea_min = f64::MAX;
        let mut sea_max = 0.0f64;
        for (si, site) in sites.iter().enumerate() {
            let s = &per_site_level[si][level];
            let kept_km2 = s.bricks as f64 / s.area_km2.max(1e-12);
            if site.land {
                land.jobs += s.jobs;
                land.bricks += s.bricks;
                land.generated += s.generated;
                land.water += s.water;
                land.cpu_s += s.cpu_s;
                land.area_km2 += s.area_km2;
                land_min = land_min.min(kept_km2);
                land_max = land_max.max(kept_km2);
            } else {
                sea.jobs += s.jobs;
                sea.bricks += s.bricks;
                sea.generated += s.generated;
                sea.water += s.water;
                sea.cpu_s += s.cpu_s;
                sea.area_km2 += s.area_km2;
                sea_min = sea_min.min(kept_km2);
                sea_max = sea_max.max(kept_km2);
            }
        }
        let recs = &mut level_records[level];
        recs.sort_by_key(|r| match r {
            Record::Job(j) => morton(j.coord),
            _ => 0,
        });
        let (raw_blocks_v, _) = raw_blocks(recs);
        let raw_len: u64 = raw_blocks_v.iter().map(|b| b.len() as u64).sum();
        let mut comp = zstd::bulk::Compressor::new(1).unwrap();
        let packed_len: u64 = raw_blocks_v
            .iter()
            .map(|b| comp.compress(b).unwrap().len() as u64)
            .sum();
        let per_km2 = |v: u64, area: f64| if area > 0.0 { v as f64 / area } else { 0.0 };
        let raw_per_brick = raw_len as f64 / (land.bricks + sea.bricks).max(1) as f64;
        let packed_per_brick = packed_len as f64 / (land.bricks + sea.bricks).max(1) as f64;
        let land_kept = per_km2(land.bricks, land.area_km2);
        let sea_kept = per_km2(sea.bricks, sea.area_km2);
        let land_cpu_km2 = land.cpu_s / land.area_km2.max(1e-12);
        let sea_cpu_km2 = sea.cpu_s / sea.area_km2.max(1e-12);
        println!(
            "site_level\tL{level}\tland_kept_km2 {:.0}\tsea_kept_km2 {:.0}\tland_site_min {:.0}\tland_site_max {:.0}\tsea_site_min {:.0}\tsea_site_max {:.0}\tland_jobs {}\tsea_jobs {}\tland_generated {}\tsea_generated {}\traw_B_brick {:.1}\tzstd_B_brick {:.1}\tland_cpu_s_km2 {:.3}\tsea_cpu_s_km2 {:.3}\tland_water {}\tsea_water {}",
            land_kept,
            sea_kept,
            if land_min.is_finite() { land_min } else { 0.0 },
            land_max,
            if sea_min.is_finite() { sea_min } else { 0.0 },
            sea_max,
            land.jobs,
            sea.jobs,
            land.generated,
            sea.generated,
            raw_per_brick,
            packed_per_brick,
            land_cpu_km2,
            sea_cpu_km2,
            land.water,
            sea.water,
        );
        // Combined over the Planet: land and sea weighted by their share of the map's area.
        let kept_km2 = land_share * land_kept + (1.0 - land_share) * sea_kept;
        let raw_km2 = kept_km2 * raw_per_brick;
        let packed_km2 = kept_km2 * packed_per_brick;
        let cpu_km2 = land_share * land_cpu_km2 + (1.0 - land_share) * sea_cpu_km2;
        combined[level] = (kept_km2, raw_km2, packed_km2, cpu_km2, raw_per_brick);
    }
    // Whole Planet, levels 8..=12 (the coarse Planet cache; Guard levels 13..17 are measured apart).
    let mut planet_raw = 0.0f64;
    let mut planet_packed = 0.0f64;
    let mut planet_cpu = 0.0f64;
    let mut planet_bricks = 0.0f64;
    for (level, &(kept_km2, raw_km2, packed_km2, cpu_km2, _)) in combined.iter().enumerate().skip(8)
    {
        let bricks = kept_km2 * planet_km2;
        let raw = raw_km2 * planet_km2;
        let packed = packed_km2 * planet_km2;
        let cpu = cpu_km2 * planet_km2;
        planet_bricks += bricks;
        planet_raw += raw;
        planet_packed += packed;
        planet_cpu += cpu;
        println!(
            "site_planet\tL{level}\tkept_km2 {kept_km2:.0}\tbricks {bricks:.0}\traw_GB {:.3}\tzstd1_GB {:.3}\tthread_h {:.2}",
            raw / 1e9,
            packed / 1e9,
            cpu / 3600.0
        );
    }
    println!(
        "site_planet\tL8_12_total\tbricks {planet_bricks:.0}\traw_GB {:.3}\tzstd1_GB {:.3}\tthread_h {:.2}\tstated_597 1.35GB / 119 thread-h (levels 8..10, gen 37)",
        planet_raw / 1e9,
        planet_packed / 1e9,
        planet_cpu / 3600.0
    );
    // Whole view at spawn: rings of levels 0.. out to the horizon cap, scaled by the sampled
    // kept bricks and bytes per km2.
    let camera_r = setup.camera.iter().map(|c| c * c).sum::<f64>().sqrt();
    let horizon_m = Horizon::new(setup.planet.sea_radius())
        .tangent(camera_r + Margins::standard().vertical)
        / VOXELS_PER_METRE;
    let d0_m = setup.bands.d0() / VOXELS_PER_METRE;
    let mut view = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for (level, &(kept_km2, raw_km2, packed_km2, cpu_km2, _)) in combined.iter().enumerate() {
        let d1 = if level == 0 {
            0.0
        } else {
            d0_m * (1u64 << level) as f64
        };
        let d2 = (d0_m * (1u64 << (level + 1)) as f64).min(horizon_m);
        if d1 >= horizon_m || d2 <= d1 {
            continue;
        }
        let ring_km2 = std::f64::consts::PI * (d2 * d2 - d1 * d1) / 1e6;
        let bricks = kept_km2 * ring_km2;
        let raw = raw_km2 * ring_km2;
        let packed = packed_km2 * ring_km2;
        let cpu = cpu_km2 * ring_km2;
        view.0 += bricks;
        view.1 += raw;
        view.2 += packed;
        view.3 += cpu;
        println!(
            "whole_est\tL{level}\tring_km2 {ring_km2:.4}\tbricks {bricks:.0}\traw_MB {:.1}\tzstd1_MB {:.1}\tthread_h {:.3}",
            raw / 1e6,
            packed / 1e6,
            cpu / 3600.0
        );
    }
    let margin = Margins::standard().radial;
    let margin_factor = margin * margin;
    println!(
        "whole_est\tlevels_0_to_6_total\thorizon_m {horizon_m:.0}\tbricks {:.0}\traw_MB {:.1}\tzstd1_MB {:.1}\tthread_h {:.2}\tref_564 jobs 4.92M bricks_arrived 11.20M drawn 4.51M fill_s 1093",
        view.0,
        view.1 / 1e6,
        view.2 / 1e6,
        view.3 / 3600.0
    );
    println!(
        "whole_est\twith_radial_margin {margin:.2}\tfactor {margin_factor:.4}\tbricks {:.0}\traw_MB {:.1}\tzstd1_MB {:.1}\tthread_h {:.2}",
        view.0 * margin_factor,
        view.1 * margin_factor / 1e6,
        view.2 * margin_factor / 1e6,
        view.3 * margin_factor / 3600.0
    );
    Ok(())
}
