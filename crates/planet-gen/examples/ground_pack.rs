//! Throwaway (#632): how small the finished ground packs, and how fast. It makes the Bricks the
//! loader would hold round a camera, serialises them in a few layouts, compresses them, decodes
//! them back into `Brick` values and checks every one, and times that against generating them.
//! Research branch only; never merged.
//!
//! `cargo run --release -p planet-gen --example ground_pack -- [--places meadow,forest,..]`
//!
//! The split rule is the client's at bias 1.0 (`render::lod::Bands::standard`, copied here:
//! planet-gen cannot depend on render): a brick of level L is split when its box is nearer than
//! `floor(L) = d0 * 2^L`. "Near" is the tree cut at `floor(2)` = 205.6 m. Times are the CPU time of
//! one thread; generation of the sets is spread over `machine::threads()`.

use std::collections::BTreeMap;
use std::hint::black_box;

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickSource, BrickView, Material, VOXELS_PER_METRE, VoxelMask,
    WaterEntry,
};
use planet_gen::planet::{Planet, PlanetSource};
use planet_gen::world_map::{NO_LAKE, SEA_LEVEL, WorldMap, cache, scaling};

const SEED: u64 = 0xB4A7_A9AC;
/// `d0` at 1440p, 70 degrees, bias 1.0, in Voxels (51.4 m).
const D0: f64 = 1028.2;
/// The near ground: out to `floor(2)`.
const NEAR: f64 = 4.0 * D0;
const TOP: usize = 13;
const BLOCKS: [usize; 3] = [64 << 10, 256 << 10, 1 << 20];
const LEVELS_ZSTD: [i32; 4] = [1, 3, 9, 19];
/// Raw bytes of each place that the whole layout × block × codec matrix runs on.
const SAMPLE_BYTES: usize = 24 << 20;
/// Half the azimuth of the far wedge (a sixteenth of the circle in all).
const WEDGE: f64 = std::f64::consts::PI / 16.0;

fn cpu() -> f64 {
    let mut t = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a valid pointer to a timespec.
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut t) };
    t.tv_sec as f64 + t.tv_nsec as f64 * 1e-9
}

fn floor_of(level: usize) -> f64 {
    D0 * (1u64 << level) as f64
}

fn distance(camera: [f64; 3], level: usize, coord: BrickCoord) -> f64 {
    let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let mut sum = 0.0;
    for (&at, &b) in camera.iter().zip(&coord.0) {
        let low = f64::from(b) * size;
        let outside = (low - at).max(at - (low + size)).max(0.0);
        sum += outside * outside;
    }
    sum.sqrt()
}

/// What one loader job returned after its Plant passes: the unit a store would keep.
struct Job {
    level: usize,
    coord: BrickCoord,
    solid_answers: u8,
    air_answers: u8,
    present: u8,
    solid_flags: u8,
    bricks: Vec<Brick>,
    water: Vec<(u8, WaterEntry)>,
    /// Bricks built for it (air ones too).
    generated: u32,
    /// Plant passes run for it, after those.
    plant_passes: u32,
    /// CPU time of the thread that made it, seconds.
    cpu_s: f32,
}

/// The loader's job (`generate` in `bins/client/src/loader.rs`) and the Plant passes it asks for.
fn run_job(source: &PlanetSource, level: usize, coord: BrickCoord) -> Job {
    let began = cpu();
    let (bricks, plants, generated) =
        brick_store::children_generated_plants(source, level, coord, |_| false);
    let below = level - 1;
    let children = coord.children();
    let index = |c: BrickCoord| children.iter().position(|&k| k == c).expect("a child");
    let mut held: [Option<(Brick, bool)>; 8] = Default::default();
    for (c, brick, solid) in bricks {
        held[index(c)] = Some((brick, solid));
    }
    let plant_passes = plants.len() as u32;
    for c in plants {
        let brick = source.plant_brick(below, c);
        let solid = below > 0 && source.solid_below(below, c);
        held[index(c)] = (!brick.is_air()).then_some((brick, solid));
    }
    let mut job = Job {
        level,
        coord,
        solid_answers: 0,
        air_answers: 0,
        present: 0,
        solid_flags: 0,
        bricks: Vec::new(),
        water: Vec::new(),
        generated: generated as u32,
        plant_passes: 0,
        cpu_s: 0.0,
    };
    for (i, &child) in children.iter().enumerate() {
        job.solid_answers |= u8::from(source.solid_below(below, child)) << i;
        // As `asked_air`: level 0 is not asked, since the Planet builds to find air.
        job.air_answers |= u8::from(below > 0 && source.air_below(below, child)) << i;
        if let Some((brick, solid)) = held[i].take() {
            if let Some(entry) = source.water(below, child, &brick) {
                job.water.push((i as u8, entry));
            }
            job.present |= 1 << i;
            job.solid_flags |= u8::from(solid) << i;
            job.bricks.push(brick);
        }
    }
    job.plant_passes = plant_passes;
    job.cpu_s = (cpu() - began) as f32;
    job
}

/// The jobs of the tree from the Guard down: a brick of `level` is split if `split` says so.
fn descend(
    source: &PlanetSource,
    camera: [f64; 3],
    split: impl Fn(usize, BrickCoord) -> bool,
    lowest: usize,
) -> Vec<Job> {
    let size = f64::from(BRICK_SIZE) * f64::from(1u32 << TOP);
    let mid = camera.map(|c| (c / size).floor() as i32);
    let mut frontier = Vec::new();
    for x in -2..=2 {
        for y in -2..=2 {
            for z in -2..=2 {
                let c = BrickCoord([mid[0] + x, mid[1] + y, mid[2] + z]);
                if split(TOP, c) && !source.brick(TOP, c).is_air() {
                    frontier.push(c);
                }
            }
        }
    }
    let mut out = Vec::new();
    for level in (lowest..=TOP).rev() {
        let mine: Vec<BrickCoord> = frontier.into_iter().filter(|&c| split(level, c)).collect();
        let jobs = machine::par_map(&mine, 16, machine::threads(), |&c| {
            run_job(source, level, c)
        });
        frontier = jobs
            .iter()
            .flat_map(|j| {
                let kids = j.coord.children();
                (0..8)
                    .filter(|i| j.present >> i & 1 == 1)
                    .map(move |i| kids[i])
            })
            .collect();
        eprintln!(
            "    split level {level}: {} jobs, {} kept",
            jobs.len(),
            frontier.len()
        );
        out.extend(jobs);
        source.trim_pages();
    }
    out
}

/// The Guard as jobs: its bricks grouped by the brick over them.
fn guard_jobs(planet: &Planet, source: &PlanetSource) -> Vec<Job> {
    let mut by_parent: BTreeMap<(usize, BrickCoord), Vec<(BrickCoord, Brick, bool)>> =
        BTreeMap::new();
    for (level, coord, brick, solid) in planet.guard(TOP..=17) {
        by_parent
            .entry((level + 1, coord.parent()))
            .or_default()
            .push((coord, brick, solid));
    }
    by_parent
        .into_iter()
        .map(|((level, coord), bricks)| {
            let children = coord.children();
            let mut job = Job {
                level,
                coord,
                solid_answers: 0,
                air_answers: 0,
                present: 0,
                solid_flags: 0,
                bricks: Vec::new(),
                water: Vec::new(),
                generated: 0,
                plant_passes: 0,
                cpu_s: 0.0,
            };
            for (i, &child) in children.iter().enumerate() {
                if let Some((_, brick, solid)) = bricks.iter().find(|b| b.0 == child) {
                    if let Some(entry) = source.water(level - 1, child, brick) {
                        job.water.push((i as u8, entry));
                    }
                    job.present |= 1 << i;
                    job.solid_flags |= u8::from(*solid) << i;
                    job.solid_answers |= u8::from(*solid) << i;
                    job.bricks.push(brick.clone());
                }
            }
            job
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The format.

#[derive(Clone, Copy, PartialEq, Debug)]
enum Form {
    /// Whole records one after another.
    Whole,
    /// Headers, palettes, masks and indices in streams of their own.
    Split,
    /// `Split`, and each mask XORed with itself one Voxel along the brick's up axis.
    SplitDelta,
}

/// The axis that is most radial at `coord`.
fn up_axis(coord: BrickCoord) -> usize {
    let a = coord.0.map(|c| (f64::from(c) + 0.5).abs());
    if a[0] >= a[1] && a[0] >= a[2] {
        0
    } else if a[1] >= a[2] {
        1
    } else {
        2
    }
}

fn delta(mask: &VoxelMask, axis: usize) -> VoxelMask {
    match axis {
        0 => mask.map(|w| w ^ (w << 1 & 0xFEFE_FEFE_FEFE_FEFE)),
        1 => mask.map(|w| w ^ (w << 8)),
        _ => std::array::from_fn(|k| {
            if k == 0 {
                mask[0]
            } else {
                mask[k] ^ mask[k - 1]
            }
        }),
    }
}

fn undelta(mut mask: VoxelMask, axis: usize) -> VoxelMask {
    match axis {
        0 => mask.map(|mut w| {
            w ^= w << 1 & 0xFEFE_FEFE_FEFE_FEFE;
            w ^= w << 2 & 0xFCFC_FCFC_FCFC_FCFC;
            w ^= w << 4 & 0xF0F0_F0F0_F0F0_F0F0;
            w
        }),
        1 => mask.map(|mut w| {
            w ^= w << 8;
            w ^= w << 16;
            w ^= w << 32;
            w
        }),
        _ => {
            for k in 1..8 {
                mask[k] ^= mask[k - 1];
            }
            mask
        }
    }
}

/// The streams: headers (and water), tags and palettes, masks, indices.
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

/// Appends the record of `job`. With `Form::Whole` everything goes to stream 0.
fn encode(job: &Job, form: Form, out: &mut Streams) {
    let at = |s: usize| if form == Form::Whole { HEAD } else { s };
    let head = &mut out.0[HEAD];
    head.push(job.level as u8);
    for c in job.coord.0 {
        head.extend_from_slice(&c.to_le_bytes());
    }
    head.extend_from_slice(&[
        job.present,
        job.solid_flags,
        job.solid_answers,
        job.air_answers,
    ]);
    let mut water_mask = 0u8;
    for &(i, _) in &job.water {
        water_mask |= 1 << i;
    }
    head.push(water_mask);
    let kids = job.coord.children();
    let present = (0..8).filter(|i| job.present >> i & 1 == 1);
    for (i, brick) in present.zip(&job.bricks) {
        match brick.view() {
            BrickView::Air => unreachable!("air is not kept"),
            BrickView::Solid(m) => {
                out.0[at(PAL)].push(0);
                out.0[at(PAL)].extend_from_slice(&m.0.to_le_bytes());
            }
            BrickView::Mixed {
                occupancy,
                palette,
                indices,
                ..
            } => {
                out.0[at(PAL)].push(u8::try_from(palette.len()).expect("a small palette"));
                for m in palette {
                    out.0[at(PAL)].extend_from_slice(&m.0.to_le_bytes());
                }
                let mask = if form == Form::SplitDelta {
                    delta(occupancy, up_axis(kids[i]))
                } else {
                    *occupancy
                };
                for w in mask {
                    out.0[at(MASK)].extend_from_slice(&w.to_le_bytes());
                }
                out.0[at(IDX)].extend_from_slice(indices);
            }
        }
    }
    for &(_, e) in &job.water {
        out.0[HEAD].extend_from_slice(&[e.flow[0] as u8, e.flow[1] as u8, e.calm, e.flags]);
    }
}

/// A block's bytes: the stream lengths and the streams.
fn seal(s: &mut Streams, records: u32, form: Form) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 20);
    out.extend_from_slice(&records.to_le_bytes());
    if form != Form::Whole {
        for stream in &s.0 {
            out.extend_from_slice(&(stream.len() as u32).to_le_bytes());
        }
    }
    for stream in &mut s.0 {
        out.extend_from_slice(stream);
        stream.clear();
    }
    out
}

/// Blocks of about `size` raw bytes, of whole records, in the order given.
fn blocks(jobs: &[&Job], form: Form, size: usize) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let (mut s, mut records) = (Streams::default(), 0);
    for job in jobs {
        encode(job, form, &mut s);
        records += 1;
        if s.len() >= size {
            out.push(seal(&mut s, records, form));
            records = 0;
        }
    }
    if records > 0 {
        out.push(seal(&mut s, records, form));
    }
    out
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
}

/// What a brick's bytes hold, ready to be made a Brick.
struct Parts<'a> {
    occupancy: VoxelMask,
    palette: &'a [u8],
    indices: &'a [u8],
}

fn bits_for(len: usize) -> usize {
    match len {
        0..=2 => 1,
        3..=4 => 2,
        5..=16 => 4,
        _ => 8,
    }
}

/// The Brick through the public API, which has no constructor from the stored parts: it takes a
/// mask a Material, so the packed indices are first spread into masks. A constructor in
/// `brick-store` would skip both steps.
fn build(p: &Parts, masks: &mut Vec<(Material, VoxelMask)>) -> Brick {
    masks.clear();
    for m in p.palette.chunks_exact(2) {
        masks.push((Material(u16::from_le_bytes([m[0], m[1]])), [0; 8]));
    }
    if masks.len() == 1 {
        masks[0].1 = p.occupancy;
    } else {
        let bits = bits_for(masks.len());
        let mut rank = 0;
        for (w, &word) in p.occupancy.iter().enumerate() {
            let mut left = word;
            while left != 0 {
                let b = left.trailing_zeros();
                let bit = rank * bits;
                let index = usize::from(p.indices[bit / 8] >> (bit % 8)) & ((1 << bits) - 1);
                masks[index].1[w] |= 1 << b;
                rank += 1;
                left &= left - 1;
            }
        }
    }
    Brick::from_masks(masks)
}

/// The same allocations and copies as a constructor from the parts would make (the shape of
/// `brick_store`'s `Mixed`): what a store with that constructor would pay.
#[allow(dead_code)]
struct Mirror {
    occupancy: VoxelMask,
    palette: Vec<Material>,
    bits: u32,
    indices: Vec<u8>,
}

fn mirror(p: &Parts) -> Box<Mirror> {
    Box::new(Mirror {
        occupancy: p.occupancy,
        palette: p
            .palette
            .chunks_exact(2)
            .map(|m| Material(u16::from_le_bytes([m[0], m[1]])))
            .collect(),
        bits: bits_for(p.palette.len() / 2) as u32,
        indices: p.indices.to_vec(),
    })
}

/// Reads a block, calling `solid` or `mixed` for each brick in order.
fn parse(
    raw: &[u8],
    form: Form,
    solid: &mut dyn FnMut(Material),
    mixed: &mut dyn FnMut(&Parts),
) -> usize {
    let mut all = Cursor(raw);
    let records = all.u32();
    let mut streams: [Cursor; 3];
    let mut head = if form == Form::Whole {
        streams = [Cursor(&[]), Cursor(&[]), Cursor(&[])];
        Cursor(all.0)
    } else {
        let lens: [usize; 4] = std::array::from_fn(|_| all.u32() as usize);
        let head = Cursor(all.take(lens[0]));
        streams = std::array::from_fn(|i| Cursor(all.take(lens[i + 1])));
        head
    };
    let mut bricks = 0;
    for _ in 0..records {
        let _level = head.u8();
        let coord = BrickCoord(std::array::from_fn(|_| head.u32() as i32));
        let present = head.u8();
        head.take(3);
        let water = head.u8();
        let kids = coord.children();
        for (i, &kid) in kids.iter().enumerate() {
            if present >> i & 1 == 0 {
                continue;
            }
            bricks += 1;
            // In the whole form all four streams are the one.
            macro_rules! from {
                ($s:expr) => {
                    if form == Form::Whole {
                        &mut head
                    } else {
                        &mut streams[$s - 1]
                    }
                };
            }
            let n = usize::from(from!(PAL).u8());
            if n == 0 {
                solid(Material(from!(PAL).u16()));
                continue;
            }
            let palette = from!(PAL).take(2 * n);
            let mask = from!(MASK).take(64);
            let mut occupancy: VoxelMask = std::array::from_fn(|w| {
                u64::from_le_bytes(mask[8 * w..8 * w + 8].try_into().unwrap())
            });
            if form == Form::SplitDelta {
                occupancy = undelta(occupancy, up_axis(kid));
            }
            let count: u32 = occupancy.iter().map(|w| w.count_ones()).sum();
            let len = if n <= 1 {
                0
            } else {
                (count as usize * bits_for(n)).div_ceil(8)
            };
            let indices = from!(IDX).take(len);
            mixed(&Parts {
                occupancy,
                palette,
                indices,
            });
        }
        head.take(4 * water.count_ones() as usize);
    }
    bricks
}

fn decode_bricks(raw: &[u8], form: Form, out: &mut Vec<Brick>) {
    let mut masks = Vec::with_capacity(8);
    let out = std::cell::RefCell::new(out);
    parse(
        raw,
        form,
        &mut |m| out.borrow_mut().push(Brick::solid(m)),
        &mut |p| out.borrow_mut().push(build(p, &mut masks)),
    );
}

// ---------------------------------------------------------------------------------------------
// Codecs.

#[derive(Clone, Copy)]
enum Codec {
    Lz4,
    Zstd(i32),
}

impl Codec {
    fn name(self) -> String {
        match self {
            Codec::Lz4 => "lz4".into(),
            Codec::Zstd(l) => format!("zstd-{l}"),
        }
    }
    fn all() -> Vec<Codec> {
        std::iter::once(Codec::Lz4)
            .chain(LEVELS_ZSTD.into_iter().map(Codec::Zstd))
            .collect()
    }
    fn pack(self, blocks: &[Vec<u8>], dict: &[u8]) -> Vec<Vec<u8>> {
        match self {
            Codec::Lz4 => blocks
                .iter()
                .map(|b| lz4_flex::block::compress(b))
                .collect(),
            Codec::Zstd(level) => {
                let mut c = zstd::bulk::Compressor::with_dictionary(level, dict).unwrap();
                blocks.iter().map(|b| c.compress(b).unwrap()).collect()
            }
        }
    }
    fn unpacker(self, dict: &[u8]) -> impl FnMut(&[u8], usize, &mut Vec<u8>) + use<> {
        let mut d = match self {
            Codec::Lz4 => None,
            Codec::Zstd(_) => Some(zstd::bulk::Decompressor::with_dictionary(dict).unwrap()),
        };
        move |packed, len, out| {
            out.resize(len, 0);
            let n = match &mut d {
                None => lz4_flex::block::decompress_into(packed, out).unwrap(),
                Some(d) => d.decompress_to_buffer(packed, &mut out[..]).unwrap(),
            };
            assert_eq!(n, len);
        }
    }
}

struct Result_ {
    raw: usize,
    packed: usize,
    pack_s: f64,
    unpack_s: f64,
}

fn measure(codec: Codec, raw: &[Vec<u8>], dict: &[u8]) -> Result_ {
    let t = cpu();
    let packed = codec.pack(raw, dict);
    let pack_s = cpu() - t;
    let mut un = codec.unpacker(dict);
    let mut buf = Vec::new();
    let (t, mut runs) = (cpu(), 0);
    while runs < 3 || (cpu() - t < 0.1 && runs < 50) {
        for (p, r) in packed.iter().zip(raw) {
            un(p, r.len(), &mut buf);
            black_box(&buf);
        }
        runs += 1;
    }
    let unpack_s = (cpu() - t) / f64::from(runs);
    for (p, r) in packed.iter().zip(raw) {
        un(p, r.len(), &mut buf);
        assert!(buf == *r);
    }
    Result_ {
        raw: raw.iter().map(Vec::len).sum(),
        packed: packed.iter().map(Vec::len).sum(),
        pack_s,
        unpack_s,
    }
}

fn row(tag: &str, place: &str, what: &str, bricks: usize, r: &Result_) {
    println!(
        "{tag}\t{place}\t{what}\traw_MB {:.2}\tpacked_MB {:.3}\tshare {:.1}%\tB/brick {:.1}\tpack_MB/s {:.0}\tunpack_MB/s {:.0}",
        r.raw as f64 / 1e6,
        r.packed as f64 / 1e6,
        100.0 * r.packed as f64 / r.raw as f64,
        r.packed as f64 / bricks as f64,
        r.raw as f64 / 1e6 / r.pack_s,
        r.raw as f64 / 1e6 / r.unpack_s,
    );
}

// ---------------------------------------------------------------------------------------------
// Orders and samples.

fn morton(c: BrickCoord) -> u64 {
    let mut out = 0;
    for a in 0..3 {
        let v = (c.0[a] + (1 << 20)) as u64;
        for bit in 0..21 {
            out |= (v >> bit & 1) << (3 * bit + a as u64);
        }
    }
    out
}

/// Nearest first (about the loader's order) and by level and place.
fn orders<'a>(jobs: &'a [Job], camera: [f64; 3]) -> (Vec<&'a Job>, Vec<&'a Job>) {
    let mut near: Vec<(f64, &Job)> = jobs
        .iter()
        .map(|j| (distance(camera, j.level, j.coord), j))
        .collect();
    near.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(b.1.level.cmp(&a.1.level))
            .then(a.1.coord.cmp(&b.1.coord))
    });
    let mut place: Vec<(u64, &Job)> = jobs.iter().map(|j| (morton(j.coord), j)).collect();
    place.sort_by_key(|p| (std::cmp::Reverse(p.1.level), p.0));
    (
        near.into_iter().map(|p| p.1).collect(),
        place.into_iter().map(|p| p.1).collect(),
    )
}

fn record_len(job: &Job, scratch: &mut Streams) -> usize {
    encode(job, Form::Whole, scratch);
    let n = scratch.len();
    scratch.0[0].clear();
    n
}

/// Every k-th run of 2 000 jobs of `jobs`, of about `bytes` raw in all.
fn sample<'a>(jobs: &[&'a Job], bytes: usize) -> Vec<&'a Job> {
    const RUN: usize = 2000;
    let mut s = Streams::default();
    let total: usize = jobs.iter().map(|j| record_len(j, &mut s)).sum();
    let every = (total / bytes).max(1);
    jobs.chunks(RUN).step_by(every).flatten().copied().collect()
}

fn bricks_of<'a>(jobs: &[&'a Job]) -> Vec<&'a Brick> {
    jobs.iter().flat_map(|j| j.bricks.iter()).collect()
}

/// Bytes a kept brick before compression, by the children's level.
fn anatomy(place: &str, jobs: &[Job]) {
    #[derive(Default)]
    struct Level {
        jobs: u64,
        empty: u64,
        generated: u64,
        kept: u64,
        solid: u64,
        head: u64,
        palette: u64,
        mask: u64,
        index: u64,
        heap: u64,
    }
    let mut levels: BTreeMap<usize, Level> = BTreeMap::new();
    for job in jobs {
        let l = levels.entry(job.level - 1).or_default();
        l.jobs += 1;
        l.empty += u64::from(job.present == 0);
        l.generated += u64::from(job.generated);
        l.kept += job.bricks.len() as u64;
        l.head += 18 + 4 * job.water.len() as u64;
        for b in &job.bricks {
            l.heap += std::mem::size_of::<Brick>() as u64 + b.heap_bytes();
            match b.view() {
                BrickView::Mixed {
                    palette, indices, ..
                } => {
                    l.palette += 1 + 2 * palette.len() as u64;
                    l.mask += 64;
                    l.index += indices.len() as u64;
                }
                _ => {
                    l.solid += 1;
                    l.palette += 3;
                }
            }
        }
    }
    let mut sum = Level::default();
    let line = |name: String, l: &Level| {
        let per = |v: u64| v as f64 / l.kept.max(1) as f64;
        println!(
            "anatomy\t{place}\t{name}\tjobs {}\tempty {:.0}%\tbuilt {}\tkept {}\tair {:.0}%\tsolid_of_kept {:.1}%\traw_MB {:.2}\tB/brick {:.1}\thead {:.1}\tpalette {:.1}\tmask {:.1}\tindex {:.1}\tmemory {:.1}",
            l.jobs,
            100.0 * l.empty as f64 / l.jobs.max(1) as f64,
            l.generated,
            l.kept,
            100.0 * (1.0 - l.kept as f64 / l.generated.max(1) as f64),
            100.0 * per(l.solid),
            (l.head + l.palette + l.mask + l.index) as f64 / 1e6,
            per(l.head + l.palette + l.mask + l.index),
            per(l.head),
            per(l.palette),
            per(l.mask),
            per(l.index),
            per(l.heap),
        );
    };
    for (level, l) in &levels {
        line(format!("level {level}"), l);
        for (a, b) in [
            (&mut sum.jobs, l.jobs),
            (&mut sum.empty, l.empty),
            (&mut sum.generated, l.generated),
            (&mut sum.kept, l.kept),
            (&mut sum.solid, l.solid),
            (&mut sum.head, l.head),
            (&mut sum.palette, l.palette),
            (&mut sum.mask, l.mask),
            (&mut sum.index, l.index),
            (&mut sum.heap, l.heap),
        ] {
            *a += b;
        }
    }
    line("all".into(), &sum);
}

/// The layout × block × codec matrix, on a sample.
fn matrix(place: &str, near: &[&Job], morton: &[&Job], bytes: usize) {
    let (near, morton) = (sample(near, bytes), sample(morton, bytes));
    for (name, jobs, form) in [
        ("whole/near-first", &near, Form::Whole),
        ("split/near-first", &near, Form::Split),
        ("whole/morton", &morton, Form::Whole),
        ("split/morton", &morton, Form::Split),
        ("split-delta/morton", &morton, Form::SplitDelta),
    ] {
        let n = bricks_of(jobs).len();
        for size in BLOCKS {
            let raw = blocks(jobs, form, size);
            for codec in Codec::all() {
                let r = measure(codec, &raw, &[]);
                row(
                    "matrix",
                    place,
                    &format!("{name}\t{}KiB\t{}", size >> 10, codec.name()),
                    n,
                    &r,
                );
            }
        }
    }
}

/// Every record on its own, with and without a dictionary, on the odd records of a sample.
fn singles(place: &str, morton: &[&Job], dict: &[u8]) {
    let jobs = sample(morton, 8 << 20);
    let test: Vec<&Job> = jobs.iter().copied().skip(1).step_by(2).collect();
    let n = bricks_of(&test).len();
    let raw: Vec<Vec<u8>> = test
        .iter()
        .map(|j| blocks(&[j], Form::Whole, 1).remove(0))
        .collect();
    let mean = raw.iter().map(Vec::len).sum::<usize>() as f64 / raw.len() as f64;
    println!(
        "single\t{place}\trecords {}\tmean raw B {mean:.0}",
        raw.len()
    );
    for codec in [Codec::Lz4, Codec::Zstd(1), Codec::Zstd(3), Codec::Zstd(9)] {
        let r = measure(codec, &raw, &[]);
        row(
            "single",
            place,
            &format!("{}\tno-dict", codec.name()),
            n,
            &r,
        );
        if matches!(codec, Codec::Zstd(_)) {
            let r = measure(codec, &raw, dict);
            row("single", place, &format!("{}\tdict", codec.name()), n, &r);
        }
    }
}

fn train(morton: &[&Job]) -> Vec<u8> {
    let jobs = sample(morton, 16 << 20);
    let records: Vec<Vec<u8>> = jobs
        .iter()
        .step_by(2)
        .map(|j| blocks(&[j], Form::Whole, 1).remove(0))
        .collect();
    zstd::dict::from_samples(&records, 112 << 10).expect("a dictionary")
}

/// The whole set, at the layout recommended and in the loader's order beside it.
fn whole_set(place: &str, near: &[&Job], morton: &[&Job]) {
    for (name, jobs, form) in [
        ("whole/near-first", near, Form::Whole),
        ("split/morton", morton, Form::Split),
        ("split-delta/morton", morton, Form::SplitDelta),
    ] {
        let n = bricks_of(jobs).len();
        for size in [BLOCKS[1], BLOCKS[2]] {
            let raw = blocks(jobs, form, size);
            for codec in [Codec::Lz4, Codec::Zstd(1), Codec::Zstd(3), Codec::Zstd(9)] {
                let r = measure(codec, &raw, &[]);
                row(
                    "full",
                    place,
                    &format!("{name}\t{}KiB\t{}", size >> 10, codec.name()),
                    n,
                    &r,
                );
            }
        }
    }
}

/// Generate against read back, on the same jobs, one straight after the other on one thread.
fn against_generating(planet: &Planet, source: &PlanetSource, place: &str, morton: &[&Job]) {
    // Every k-th run of 2 000 jobs: about 40 000 jobs.
    let every = (morton.len() / 40_000).max(1);
    let jobs: Vec<&Job> = morton
        .chunks(2000)
        .step_by(every)
        .flatten()
        .copied()
        .collect();
    let originals = bricks_of(&jobs);
    let n = originals.len();
    let empty = jobs.iter().filter(|j| j.present == 0).count();

    // Warm the generator's own caches once, then time.
    for j in &jobs {
        black_box(run_job(source, j.level, j.coord));
    }
    let t = cpu();
    for j in &jobs {
        let made = run_job(source, j.level, j.coord);
        assert!(made.present == j.present);
        black_box(made);
    }
    let jobs_s = cpu() - t;
    let t = cpu();
    for j in &jobs {
        if j.present == 0 {
            black_box(run_job(source, j.level, j.coord));
        }
    }
    let empty_s = cpu() - t;
    let t = cpu();
    for j in &jobs {
        let kids = j.coord.children();
        for i in (0..8).filter(|i| j.present >> i & 1 == 1) {
            let level = j.level - 1;
            black_box(if level == 0 {
                planet.brick(kids[i])
            } else {
                planet.coarse_brick(level, kids[i])
            });
        }
    }
    let kept_s = cpu() - t;
    println!(
        "generate\t{place}\tjobs {}\tempty {empty}\tbricks {n}\twhole jobs {:.3} s ({:.1} us/kept brick)\tof it empty jobs {empty_s:.3} s\tkept bricks only {kept_s:.3} s ({:.2} us/brick)",
        jobs.len(),
        jobs_s,
        jobs_s * 1e6 / n as f64,
        kept_s * 1e6 / n as f64,
    );
    for (name, form) in [
        ("split/morton", Form::Split),
        ("split-delta/morton", Form::SplitDelta),
    ] {
        for codec in [Codec::Lz4, Codec::Zstd(1), Codec::Zstd(3), Codec::Zstd(9)] {
            let raw = blocks(&jobs, form, BLOCKS[1]);
            let packed = codec.pack(&raw, &[]);
            let mut un = codec.unpacker(&[]);
            let mut buf = Vec::new();
            let mut out: Vec<Brick> = Vec::with_capacity(n);
            let t = cpu();
            for (p, r) in packed.iter().zip(&raw) {
                un(p, r.len(), &mut buf);
                decode_bricks(&buf, form, &mut out);
            }
            let build_s = cpu() - t;
            assert_eq!(out.len(), n);
            for (a, b) in out.iter().zip(&originals) {
                assert!(a == *b, "a brick came back different");
                assert_eq!(a.heap_bytes() > 0, b.heap_bytes() > 0);
            }
            drop(out);
            let mut kept: Vec<Box<Mirror>> = Vec::with_capacity(n);
            let mut solids = 0u32;
            let t = cpu();
            for (p, r) in packed.iter().zip(&raw) {
                un(p, r.len(), &mut buf);
                parse(&buf, form, &mut |_| solids += 1, &mut |p| {
                    kept.push(mirror(p))
                });
            }
            let mirror_s = cpu() - t;
            black_box((&kept, solids));
            println!(
                "decode\t{place}\t{name}\t{}\tfrom_masks {:.3} s ({:.3} us/brick, {:.0}x faster than jobs)\tmirror {:.3} s ({:.3} us/brick, {:.0}x)",
                codec.name(),
                build_s,
                build_s * 1e6 / n as f64,
                jobs_s / build_s,
                mirror_s,
                mirror_s * 1e6 / n as f64,
                jobs_s / mirror_s,
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Per square kilometre, by level.

/// Columns of bricks of the sampled level along a patch side.
const COLUMNS: f64 = 64.0;
const KM2_LEVELS: usize = 11;

/// The area weight of a direction's texel (the map's warped cube, `world_map::centre`).
fn texel_weight(d: [f64; 3]) -> f64 {
    let m = d.iter().fold(0.0f64, |m, c| m.max(c.abs()));
    let major = d.iter().position(|c| c.abs() == m).unwrap();
    let mut w = m * m * m;
    for (k, c) in d.iter().enumerate() {
        if k != major {
            // unwarp(a) = sqrt(1 + 3|a|) - 1, and d warp / ds is in proportion to 1 + |s|.
            w *= (1.0 + 3.0 * (c / m).abs()).sqrt();
        }
    }
    w
}

struct Site {
    name: String,
    land: bool,
    face: usize,
    i: u32,
    j: u32,
}

/// Sites at even steps of area through the land sorted by Landform family, Biome and height, and
/// through the sea sorted by depth: a sample in proportion to the Planet. Returns them with the
/// land's share of the area.
fn km2_sites(map: &WorldMap, land_sites: usize, sea_sites: usize) -> (Vec<Site>, f64) {
    let size = map.size();
    let mut land = Vec::new();
    let mut sea = Vec::new();
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                let w = texel_weight(map.texel_direction(face, i, j));
                if t.elevation < SEA_LEVEL {
                    sea.push(((0, 0, t.elevation), w, (face, i, j)));
                } else {
                    land.push(((t.family.number(), t.biome.0, t.elevation), w, (face, i, j)));
                }
            }
        }
    }
    let area = |v: &[((u8, u8, i16), f64, (usize, u32, u32))]| v.iter().map(|x| x.1).sum::<f64>();
    let share = area(&land) / (area(&land) + area(&sea));
    let mut out = Vec::new();
    for (mut v, n, is_land) in [(land, land_sites, true), (sea, sea_sites, false)] {
        v.sort_by_key(|x| (x.0, x.2));
        let total = area(&v);
        let (mut at, mut sum) = (0, 0.0);
        for (key, w, (face, i, j)) in v {
            sum += w;
            if at < n && sum >= total * (at as f64 + 0.5) / n as f64 {
                let t = map.texel(face, i, j);
                let biome = &planet_gen::biomes::table().get(t.biome).name;
                let metres = f64::from(key.2) / 4.0;
                out.push(Site {
                    name: if is_land {
                        format!("{biome} ({:?}, {metres:.0} m)", t.family)
                    } else {
                        format!("sea ({biome}, {metres:.0} m)")
                    },
                    land: is_land,
                    face,
                    i,
                    j,
                });
                at += 1;
            }
        }
    }
    (out, share)
}

#[derive(Default)]
struct Km2 {
    area_km2: f64,
    jobs: u64,
    kept: u64,
    built: u64,
    plant_passes: u64,
    cpu_s: f64,
    wall_s: f64,
    raw: u64,
    packed: [u64; 5],
    load: (f64, u32),
    sites: Vec<(String, f64)>,
}

const KM2_CODECS: [Codec; 5] = [
    Codec::Lz4,
    Codec::Zstd(1),
    Codec::Zstd(3),
    Codec::Zstd(9),
    Codec::Zstd(19),
];

fn load_now() -> f64 {
    std::fs::read_to_string("/proc/loadavg")
        .ok()
        .and_then(|s| s.split(' ').next().and_then(|v| v.parse().ok()))
        .unwrap_or(0.0)
}

fn per_km2(planet: &Planet, source: &PlanetSource, only_levels: usize) {
    let (sites, share) = km2_sites(planet.map(), 12, 4);
    println!("km2\tland share of area {:.1}%", 100.0 * share);
    for s in &sites {
        println!(
            "km2\tsite\t{}\tface {} texel [{}, {}]",
            s.name, s.face, s.i, s.j
        );
    }
    let radius = planet.sea_radius();
    let mut totals: Vec<[Km2; 2]> = (0..KM2_LEVELS).map(|_| Default::default()).collect();
    let mut done = [false; KM2_LEVELS];
    let began = std::time::Instant::now();
    // Coarsest first: if the run is cut short, the finer levels are the ones missing.
    for level in (0..only_levels).rev() {
        let side = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let half = COLUMNS * side / 2.0;
        let patch_km2 = {
            let a = (half / radius).atan().sin();
            4.0 * (a * a).asin() * (radius / VOXELS_PER_METRE / 1000.0).powi(2)
        };
        for site in &sites {
            let up = planet.map().texel_direction(site.face, site.i, site.j);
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
            let place = |l: usize, c: BrickCoord| {
                let size = f64::from(BRICK_SIZE) * f64::from(1u32 << l);
                let d: [f64; 3] = std::array::from_fn(|a| (f64::from(c.0[a]) + 0.5) * size);
                let z = dot(d, up);
                (z > 0.0).then(|| (dot(d, e1) / z * radius, dot(d, e2) / z * radius, size))
            };
            let touches = |l: usize, c: BrickCoord| {
                place(l, c).is_some_and(|(u, v, size)| {
                    u.abs() <= half + size * 1.05 && v.abs() <= half + size * 1.05
                })
            };
            let inside = |l: usize, c: BrickCoord| {
                place(l, c).is_some_and(|(u, v, _)| u.abs() < half && v.abs() < half)
            };
            // The top bricks over the patch, from the shell the ground is in.
            let top = f64::from(BRICK_SIZE) * f64::from(1u32 << TOP);
            let mid = up.map(|c| (c * radius / top).floor() as i32);
            let mut frontier = Vec::new();
            for x in -6..=6 {
                for y in -6..=6 {
                    for z in -6..=6 {
                        let c = BrickCoord([mid[0] + x, mid[1] + y, mid[2] + z]);
                        if touches(TOP, c) && !source.brick(TOP, c).is_air() {
                            frontier.push(c);
                        }
                    }
                }
            }
            for l in (level + 2..=TOP).rev() {
                let jobs =
                    machine::par_map(&frontier, 4, machine::threads(), |&c| run_job(source, l, c));
                frontier = jobs
                    .iter()
                    .flat_map(|j| {
                        let kids = j.coord.children();
                        (0..8)
                            .filter(|i| j.present >> i & 1 == 1)
                            .map(move |i| kids[i])
                    })
                    .filter(|&c| touches(l - 1, c))
                    .collect();
            }
            // The jobs that make the sampled level: the parents whose middle is in the patch.
            let parents: Vec<BrickCoord> = frontier
                .into_iter()
                .filter(|&c| inside(level + 1, c))
                .collect();
            let load = load_now();
            let wall = std::time::Instant::now();
            let jobs = machine::par_map(&parents, 4, machine::threads(), |&c| {
                run_job(source, level + 1, c)
            });
            let wall_s = wall.elapsed().as_secs_f64();
            source.trim_pages();
            let mut order: Vec<&Job> = jobs.iter().collect();
            order.sort_by_key(|j| morton(j.coord));
            let raw = blocks(&order, Form::Split, BLOCKS[1]);
            let t = &mut totals[level][usize::from(!site.land)];
            let kept: u64 = jobs.iter().map(|j| j.bricks.len() as u64).sum();
            let cpu_s: f64 = jobs.iter().map(|j| f64::from(j.cpu_s)).sum();
            t.area_km2 += patch_km2;
            t.jobs += jobs.len() as u64;
            t.kept += kept;
            t.built += jobs.iter().map(|j| u64::from(j.generated)).sum::<u64>();
            t.plant_passes += jobs.iter().map(|j| u64::from(j.plant_passes)).sum::<u64>();
            t.cpu_s += cpu_s;
            t.wall_s += wall_s;
            t.raw += raw.iter().map(|b| b.len() as u64).sum::<u64>();
            for (i, codec) in KM2_CODECS.into_iter().enumerate() {
                t.packed[i] += codec
                    .pack(&raw, &[])
                    .iter()
                    .map(|b| b.len() as u64)
                    .sum::<u64>();
            }
            t.load = (t.load.0 + load, t.load.1 + 1);
            t.sites.push((site.name.clone(), kept as f64 / patch_km2));
            let solid = jobs
                .iter()
                .flat_map(|j| &j.bricks)
                .filter(|b| matches!(b.view(), BrickView::Solid(_)))
                .count();
            eprintln!(
                "  L{level} {}: {:.0}% of kept are one solid material",
                site.name,
                100.0 * solid as f64 / (kept.max(1)) as f64
            );
            eprintln!(
                "  L{level} {}: {} jobs, {kept} kept, {cpu_s:.1} CPU s, {wall_s:.1} s wall, load {load:.1}, {:.0?} in all",
                site.name,
                jobs.len(),
                began.elapsed()
            );
        }
        done[level] = true;
        for (land, t) in [("land", &totals[level][0]), ("sea", &totals[level][1])] {
            let a = t.area_km2;
            let spread =
                |f: fn(f64, f64) -> f64, start| t.sites.iter().fold(start, |x, s| f(x, s.1));
            println!(
                "km2\tL{level}\t{land}\tarea_km2 {a:.4}\tjobs/km2 {:.0}\tkept/km2 {:.0}\tkept_site_min {:.0}\tkept_site_max {:.0}\tbuilt/km2 {:.0}\tplant_passes/km2 {:.0}\traw_B/km2 {:.0}\tlz4 {:.0}\tzstd1 {:.0}\tzstd3 {:.0}\tzstd9 {:.0}\tzstd19 {:.0}\tcpu_s/km2 {:.3}\tbuilt/s/thread {:.0}\tkept/s/thread {:.0}\twall_s {:.1}\tcpu_s {:.1}\tload {:.1}",
                t.jobs as f64 / a,
                t.kept as f64 / a,
                spread(f64::min, f64::MAX),
                spread(f64::max, 0.0),
                t.built as f64 / a,
                t.plant_passes as f64 / a,
                t.raw as f64 / a,
                t.packed[0] as f64 / a,
                t.packed[1] as f64 / a,
                t.packed[2] as f64 / a,
                t.packed[3] as f64 / a,
                t.packed[4] as f64 / a,
                t.cpu_s / a,
                t.built as f64 / t.cpu_s,
                t.kept as f64 / t.cpu_s,
                t.wall_s,
                t.cpu_s,
                t.load.0 / f64::from(t.load.1),
            );
        }
    }
    // The whole Planet, coarsest level first, with the running total.
    let planet_km2 = 4.0 * std::f64::consts::PI * (radius / VOXELS_PER_METRE / 1000.0).powi(2);
    println!(
        "planet\tarea_km2 {planet_km2:.0}\tland {:.0}\tsea {:.0}",
        planet_km2 * share,
        planet_km2 * (1.0 - share)
    );
    let mut running = [0.0f64; 4];
    for level in (0..only_levels).rev() {
        if !done[level] {
            continue;
        }
        let [land, sea] = &totals[level];
        let of = |f: &dyn Fn(&Km2) -> f64| {
            planet_km2 * (share * f(land) / land.area_km2 + (1.0 - share) * f(sea) / sea.area_km2)
        };
        let kept = of(&|t| t.kept as f64);
        let built = of(&|t| t.built as f64);
        let raw = of(&|t| t.raw as f64) / 1e9;
        let lz4 = of(&|t| t.packed[0] as f64) / 1e9;
        let z9 = of(&|t| t.packed[3] as f64) / 1e9;
        let hours = of(&|t| t.cpu_s) / 3600.0;
        for (r, v) in running.iter_mut().zip([raw, lz4, z9, hours]) {
            *r += v;
        }
        println!(
            "planet\tL{level}\tkept {kept:.3e}\tbuilt {built:.3e}\traw_GB {raw:.3}\tlz4_GB {lz4:.3}\tzstd9_GB {z9:.3}\tzstd19_GB {:.3}\tthread_h {hours:.3}\tfrom_top: raw {:.3}\tlz4 {:.3}\tzstd9 {:.3}\tthread_h {:.3}",
            of(&|t| t.packed[4] as f64) / 1e9,
            running[0],
            running[1],
            running[2],
            running[3],
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Places.

/// As `gen_cost`'s `fixed_places`: the highest texel, the middle coast, forest and meadow.
fn fixed_places(map: &WorldMap) -> Vec<(&'static str, usize, u32, u32)> {
    let size = map.size();
    let mut highest = (0, 0, 0);
    let mut high = i16::MIN;
    let (mut coast, mut forests, mut meadows) = (Vec::new(), Vec::new(), Vec::new());
    let forest = planet_gen::biomes::table().find("Temperate forest");
    let meadow = planet_gen::biomes::table().find("Meadow");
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
                let dry = texel.drainage < 100 && texel.lake == NO_LAKE;
                if Some(texel.biome) == forest && dry {
                    forests.push((face, i, j));
                }
                if Some(texel.biome) == meadow && dry {
                    meadows.push((face, i, j));
                }
                if [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                    .into_iter()
                    .any(|(a, b)| map.texel(face, a, b).elevation < SEA_LEVEL)
                {
                    coast.push((face, i, j));
                }
            }
        }
    }
    let mid = |v: &[(usize, u32, u32)]| v.get(v.len() / 2).copied().unwrap_or(highest);
    [
        ("meadow", mid(&meadows)),
        ("forest", mid(&forests)),
        ("mountain", highest),
        ("coast", mid(&coast)),
    ]
    .into_iter()
    .map(|(n, (f, i, j))| (n, f, i, j))
    .collect()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args[i + 1].clone())
    };
    let wanted = value("--places").unwrap_or_else(|| "meadow,forest,mountain,coast,guard".into());
    let loaded = cache::load_or_build(
        cache::default_dir().as_deref(),
        SEED,
        2048,
        scaling::radius_voxels(100),
        machine::threads(),
    );
    println!("map\t{:?} in {:.1?}", loaded.outcome, loaded.took);
    let places = fixed_places(&loaded.map);
    // The game's settings on this machine (the ceiling): all Plant levels and cover, 8 m of water.
    let planet = Planet::new(loaded.map).with_water_reach(8.0);
    let source = PlanetSource::new(planet.clone());
    println!(
        "generator\t{}\tthreads {}",
        planet_gen::GENERATOR_VERSION,
        machine::threads()
    );
    if args.iter().any(|a| a == "--per-km2") {
        let levels = value("--levels").map_or(KM2_LEVELS, |v| v.parse().expect("levels"));
        per_km2(&planet, &source, levels);
        return;
    }
    let camera_of = |face, i, j| {
        let d: [f64; 3] = planet.map().texel_direction(face, i, j);
        let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = d.map(|c| c / length);
        let r = planet.sea_radius() + planet.ground_height(up).max(0.0) + 1.7 * VOXELS_PER_METRE;
        up.map(|u| u * r)
    };
    // The dictionary is trained once, on the meadow, as a shipped one would be trained in advance.
    let mut dict = Vec::new();
    for &(name, face, i, j) in &places {
        // The meadow is always made when a later place needs its dictionary.
        if !wanted.contains(name) && !(name == "meadow" && wanted.len() > "guard".len()) {
            continue;
        }
        let camera = camera_of(face, i, j);
        let t = std::time::Instant::now();
        let jobs = descend(
            &source,
            camera,
            |l, c| distance(camera, l, c) < floor_of(l).min(NEAR),
            1,
        );
        println!(
            "place\t{name}\tface {face} texel [{i}, {j}]\tmade in {:.0?} wall",
            t.elapsed()
        );
        anatomy(name, &jobs);
        let (near, morton) = orders(&jobs, camera);
        if dict.is_empty() {
            dict = train(&morton);
        }
        if !wanted.contains(name) {
            continue;
        }
        whole_set(name, &near, &morton);
        matrix(name, &near, &morton, SAMPLE_BYTES);
        singles(name, &morton, &dict);
        against_generating(&planet, &source, name, &morton);
    }
    // The farther levels a view uses (2 to 8), on a wedge of a sixteenth of the circle.
    for &(name, face, i, j) in &places {
        if !wanted.contains("far") || !wanted.contains(name) {
            continue;
        }
        let camera = camera_of(face, i, j);
        let length = camera.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = camera.map(|c| c / length);
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let e1 = cross(
            up,
            if up[0].abs() < 0.9 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            },
        );
        let n = e1.iter().map(|c| c * c).sum::<f64>().sqrt();
        let e1 = e1.map(|c| c / n);
        let e2 = cross(up, e1);
        let in_wedge = |level: usize, c: BrickCoord| {
            let size = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let d: [f64; 3] = std::array::from_fn(|a| (f64::from(c.0[a]) + 0.5) * size - camera[a]);
            let x: f64 = (0..3).map(|a| d[a] * e1[a]).sum();
            let y: f64 = (0..3).map(|a| d[a] * e2[a]).sum();
            let flat = x.hypot(y);
            let r = size * 0.87;
            flat <= r || y.atan2(x).abs() - WEDGE <= (r / flat).asin()
        };
        let t = std::time::Instant::now();
        let jobs = descend(
            &source,
            camera,
            |l, c| distance(camera, l, c) < floor_of(l) && in_wedge(l, c),
            3,
        );
        // Only what the near set does not hold already.
        let jobs: Vec<Job> = jobs
            .into_iter()
            .filter(|j| j.level <= 9 && distance(camera, j.level, j.coord) >= NEAR)
            .collect();
        println!("place\t{name}-far\tmade in {:.0?} wall", t.elapsed());
        let tag = format!("{name}-far");
        anatomy(&tag, &jobs);
        let (near, morton) = orders(&jobs, camera);
        whole_set(&tag, &near, &morton);
    }
    if wanted.contains("guard") {
        let t = std::time::Instant::now();
        let jobs = guard_jobs(&planet, &source);
        println!("place\tguard\tmade in {:.1?} wall", t.elapsed());
        anatomy("guard", &jobs);
        let (near, morton) = orders(&jobs, [0.0; 3]);
        whole_set("guard", &near, &morton);
        matrix("guard", &near, &morton, SAMPLE_BYTES);
        // Generating it on one thread, against reading it back.
        let t = cpu();
        let mut made = 0;
        for cell in planet.guard_cells(17) {
            made += black_box(planet.guard_cell(TOP..=17, 17, cell)).len();
        }
        let gen_s = cpu() - t;
        let originals = bricks_of(&morton);
        assert_eq!(made, originals.len());
        for codec in [Codec::Lz4, Codec::Zstd(3), Codec::Zstd(9)] {
            let raw = blocks(&morton, Form::Split, BLOCKS[1]);
            let packed = codec.pack(&raw, &[]);
            let mut un = codec.unpacker(&[]);
            let (mut buf, mut out) = (Vec::new(), Vec::with_capacity(originals.len()));
            let t = cpu();
            for (p, r) in packed.iter().zip(&raw) {
                un(p, r.len(), &mut buf);
                decode_bricks(&buf, Form::Split, &mut out);
            }
            let s = cpu() - t;
            assert!(out.iter().zip(&originals).all(|(a, b)| a == *b));
            println!(
                "decode\tguard\tsplit/morton\t{}\t{s:.4} s\tgenerate {gen_s:.3} s ({:.0}x)",
                codec.name(),
                gen_s / s
            );
        }
    }
}
