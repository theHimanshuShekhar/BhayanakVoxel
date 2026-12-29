//! The world map on disk (#264).
//!
//! The map is a pure function of the seed, [`GENERATOR_VERSION`] and the build's parameters, and
//! its build is the longest wait of a launch (23 to 28 s at the real size on the 8-thread dev box
//! with the plates and splines of #290, 40 s on the low-end profile; it was 11 s before, and 24 s
//! before the build was parallel), so the client keeps the built map in the operating system's cache folder
//! (`%LOCALAPPDATA%` on Windows, `$XDG_CACHE_HOME` or `~/.cache` elsewhere) and the second launch
//! reads it back instead.
//!
//! * **The key** is the seed, [`GENERATOR_VERSION`], the map's size and radius, and [`build_key`]:
//!   the hash of a tiny map (16 texels along a face) made by the build itself at the radius, with
//!   [`params_hash`] (its main constants, the erosion's mode and the Climate's numbers, which a probe
//!   of 16 texels cannot show, and the hash of the Biome table's data file) mixed in. The tiny map is made with the noise's salts, the
//!   erosion, the normalisation, the biomes and the drainage as they are, so a change to **any
//!   input of the build** that reaches a texel is another key even if [`GENERATOR_VERSION`] was not
//!   bumped for it, and nothing stale is loaded. (It is a few milliseconds a launch, and a probe
//!   of 16 texels cannot show a change that only reaches texels it has not got, such as a rule for
//!   a feature smaller than 1/16 of a face: bump the version for that, as for any change.) A file
//!   with any other key is not used.
//! * **The file** is a header (magic and the key), the texels (16 bytes each, little-endian), the
//!   Spawn (a fixed [`SPAWN_BYTES`](crate::planet::spawn::SPAWN_BYTES) bytes) and a checksum of
//!   the texels and the Spawn, which is made in fixed pieces of [`CHECKSUM_PIECE`] bytes combined
//!   in order, so it is the same however many threads made it. A file that is missing, is short or
//!   long, has another key, a texel that cannot be, a Spawn that cannot be, or a wrong checksum is
//!   **a miss**, and the map is built and written over it ([`load_or_build`]). Deleting the folder
//!   is always safe.
//! * **A cached map is the map the build makes**, texel for texel: the test
//!   `a_cached_map_is_bit_identical_to_a_fresh_build` holds it to that.
//! * **A cached map is never trusted from the network.** The file is local, written by this
//!   program and checked as above, and nothing here is sent or received: a server builds its own
//!   map with [`WorldMap::generate`], and does not read this folder.
//!
//! Writing is to a temporary file in the same folder and a rename, so a launch that is killed
//! in the middle leaves the old file or none, not half of one; a write that fails (a read-only
//! disk, no room) is said and costs nothing, as the map is made. A temporary file that a killed
//! launch left (403 MB) is deleted by the next write once it is [`STALE_TEMPORARY`] old, and the
//! folder keeps the [`MOST_MAPS`] maps used last (a hit counts as a use) and deletes the rest, so it
//! cannot grow with every seed that was ever played.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use machine::{par_chunks, par_pieces};

use super::*;
use crate::GENERATOR_VERSION;

const MAGIC: [u8; 8] = *b"BVXWMAP9";
/// The header: magic, version, build, seed, size and radius.
const KEY_HEADER: usize = 8 + 4 + 8 + 8 + 4 + 4;
/// The Spawn kept after the texels: a fixed record, covered by the checksum with them.
const SPAWN_BYTES: usize = crate::planet::spawn::SPAWN_BYTES;
pub(crate) const TEXEL_BYTES: usize = 16;
/// Bytes read and decoded at a time.
const CHUNK: usize = 8 << 20;
/// Bytes a thread encodes at a time: a whole number of texels, so that a piece starts on a texel.
const ENCODE_PIECE: usize = (1 << 19) / TEXEL_BYTES * TEXEL_BYTES;
/// Bytes of a piece of the checksum.
pub const CHECKSUM_PIECE: usize = 1 << 20;
/// The maps (a file each, about 1.6 GB at the real size: 16 bytes a texel) that the folder keeps:
/// the ones used last.
pub const MOST_MAPS: usize = 3;
/// How old a temporary file of a write must be to be one that a launch that was killed left.
pub const STALE_TEMPORARY: Duration = Duration::from_secs(5 * 60);
/// The seed and the size of the tiny map that is in the key ([`build_key`]).
const PROBE: (u64, u32) = (0x5EED_CAC4_E000, 16);
/// Cells a face of the probe's Climate grid: the probe only hashes the map's texels, so it does
/// not need the full 2 km grid at the real radius.
const PROBE_GRID: u32 = 8;

/// The environment variable that gives the folder to use instead of the operating system's.
pub const ENV_DIR: &str = "BHAYANAK_CACHE_DIR";
/// The environment variable that turns the cache off when it is set to `1`: the map is built
/// every launch and nothing is read or written.
pub const ENV_OFF: &str = "BHAYANAK_NO_MAP_CACHE";

/// Why a map was not read from the cache.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Miss {
    /// There is no file (a first launch, or the folder was deleted).
    Missing,
    /// The file is of another seed, generator version, size, radius or build.
    OtherKey(String),
    /// The file is short or long, has a texel that cannot be, or its checksum is wrong.
    Corrupt(String),
    /// The cache is off or there is no folder to keep it in.
    Off,
}

/// How [`load_or_build`] got the map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Read from the cache.
    Hit,
    /// Built, because of the [`Miss`], and written over it if it could be.
    Built(Miss),
}

/// What [`load_or_build`] made, and how long it took.
pub struct Loaded {
    pub map: WorldMap,
    pub outcome: Outcome,
    /// The time to read the map, or to build it.
    pub took: Duration,
    /// The stages of the build, if it was built.
    pub stages: Option<BuildTimes>,
    /// The time to write the file, and what went wrong if it did, if the map was built.
    pub wrote: Option<Result<Duration, String>>,
}

/// The folder the cache is kept in: [`ENV_DIR`], else the operating system's (`%LOCALAPPDATA%`,
/// `$XDG_CACHE_HOME`, `$HOME/.cache`) and `bhayanakvoxel` in it; `None` if the cache is off
/// ([`ENV_OFF`]) or there is no such folder.
pub fn default_dir() -> Option<PathBuf> {
    folder(|name| std::env::var_os(name))
}

fn folder(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    if get(ENV_OFF).is_some_and(|v| v == "1") {
        return None;
    }
    let non_empty = |name: &str| get(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if let Some(dir) = non_empty(ENV_DIR) {
        return Some(dir);
    }
    let base = if cfg!(windows) {
        non_empty("LOCALAPPDATA")
    } else {
        non_empty("XDG_CACHE_HOME").or_else(|| non_empty("HOME").map(|h| h.join(".cache")))
    };
    base.map(|b| b.join("bhayanakvoxel"))
}

/// The file of the map of `seed` at `radius` in `dir`: one file for each seed and radius, so a
/// 200 km run cannot overwrite a 100 km map of the same seed.
pub fn path_in(dir: &Path, seed: u64, radius: i32) -> PathBuf {
    dir.join(format!("world-map-{seed:016x}-{radius:08x}.bin"))
}

/// A hash of the main numbers the build is made from (the noise's cells, the share of the ocean,
/// the relief). Part of [`build_key`]; the rest of the build is in the tiny
/// map that it hashes.
pub fn params_hash() -> u64 {
    let numbers: [u64; 21] = [
        u64::from(CLIMATE_CELL),
        u64::from(PATCH_CELL),
        landform::OCEAN_SHARE.to_bits(),
        PEAK_UNITS as u64,
        TRENCH_UNITS as u64,
        ELEVATION_UNITS_PER_METRE as u64,
        LATTICE_POINTS_PER_METRE as u64,
        VOXELS_PER_METRE.to_bits(),
        i64::from(SEA_LEVEL) as u64,
        u64::from(landform::model_size(PROBE.1)),
        PROBE.0,
        u64::from(plates::MAX_PLATES as u32),
        erosion::key(),
        // #293: the Climate's splines and constants, and the data file of the Biomes (a row's
        // Climate point or Material moves texels the tiny map may not have).
        climate::key(),
        crate::biomes::table().content_hash(),
        crate::biomes::choice_key(),
        // #383: the preset of the relief's drama and every number of it.
        drama::key(),
        // #262: the Spawn search's rules, constants and tries.
        crate::planet::spawn::key(),
        // #417: the Province table (`provinces.toml`, all its rows and numbers) and the rules
        // that read it (site count, blend band).
        crate::provinces::key(),
        super::ice::key(),
        // #418: the Glaciers' rules.
        super::glacier::key(),
    ];
    numbers.into_iter().fold(0xcbf2_9ce4_8422_2325u64, mix)
}

/// The part of the key that is the build: [`params_hash`] and the content hash of a tiny map of
/// [`PROBE`]'s seed and size that the build makes at `radius` on one thread. Remembered for the
/// last radius it was asked for (a launch asks twice, to read and to write).
pub fn build_key(radius: i32) -> u64 {
    static LAST: std::sync::Mutex<Option<(i32, u64)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((r, key)) = *last
        && r == radius
    {
        return key;
    }
    let key = build_key_of(
        |radius| {
            WorldMap::with_climate_plan(
                PROBE.0,
                PROBE.1,
                radius,
                1,
                super::ClimateGridPlan::with_cells_per_face(PROBE_GRID),
            )
            .0
        },
        radius,
    );
    *last = Some((radius, key));
    key
}

/// [`build_key`] of the tiny map that `build` makes at `radius` (the tests give a build that is
/// another, to show that the key follows it).
fn build_key_of(build: impl Fn(i32) -> WorldMap, radius: i32) -> u64 {
    mix(params_hash(), build(radius).content_hash())
}

fn mix(hash: u64, word: u64) -> u64 {
    (hash ^ word)
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .rotate_left(29)
}

/// The checksum of `bytes`: a hash of each piece of [`CHECKSUM_PIECE`] bytes, on all the threads,
/// combined in the order of the pieces.
pub fn checksum(bytes: &[u8]) -> u64 {
    checksum_on(machine::threads(), bytes)
}

/// [`checksum`] on `threads` threads (the tests make it on 1, 4 and more than the machine has).
pub fn checksum_on(threads: usize, bytes: &[u8]) -> u64 {
    piece_hashes(threads, bytes)
        .into_iter()
        .fold(0x6a09_e667_f3bc_c908, mix)
}

/// The hash of each piece of [`CHECKSUM_PIECE`] bytes of `bytes`, in order, on `threads` threads.
fn piece_hashes(threads: usize, bytes: &[u8]) -> Vec<u64> {
    par_pieces(bytes.len().div_ceil(CHECKSUM_PIECE), threads, |p| {
        piece_hash(&bytes[p * CHECKSUM_PIECE..((p + 1) * CHECKSUM_PIECE).min(bytes.len())])
    })
}

fn piece_hash(piece: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ piece.len() as u64;
    let (words, rest) = piece.as_chunks::<8>();
    for word in words {
        hash = mix(hash, u64::from_le_bytes(*word));
    }
    for &b in rest {
        hash = mix(hash, u64::from(b));
    }
    hash
}

fn key_header(seed: u64, size: u32, radius: i32) -> [u8; KEY_HEADER] {
    key_header_of(seed, size, radius, build_key(radius))
}

fn key_header_of(seed: u64, size: u32, radius: i32, build: u64) -> [u8; KEY_HEADER] {
    let mut h = [0u8; KEY_HEADER];
    h[..8].copy_from_slice(&MAGIC);
    h[8..12].copy_from_slice(&GENERATOR_VERSION.to_le_bytes());
    h[12..20].copy_from_slice(&build.to_le_bytes());
    h[20..28].copy_from_slice(&seed.to_le_bytes());
    h[28..32].copy_from_slice(&size.to_le_bytes());
    h[32..36].copy_from_slice(&radius.to_le_bytes());
    h
}

fn encode(texel: &Texel) -> [u8; TEXEL_BYTES] {
    let [e0, e1] = texel.elevation.to_le_bytes();
    let [r0, r1] = texel.erosion.to_le_bytes();
    let [l0, l1] = texel.lake.to_le_bytes();
    [
        e0,
        e1,
        r0,
        r1,
        texel.biome.0,
        texel.temperature,
        texel.moisture,
        texel.extra.bits(),
        texel.rough,
        texel.drainage,
        texel.family.number(),
        texel.variant,
        texel.receiver,
        texel.flow,
        l0,
        l1,
    ]
}

pub(crate) fn decode_unchecked(bytes: &[u8]) -> Texel {
    Texel {
        elevation: i16::from_le_bytes([bytes[0], bytes[1]]),
        erosion: i16::from_le_bytes([bytes[2], bytes[3]]),
        biome: BiomeId(bytes[4]),
        temperature: bytes[5],
        moisture: bytes[6],
        extra: Extra::from_bits(bytes[7]),
        family: Family::from_number(bytes[10]).unwrap_or(Family::Plains),
        variant: bytes[11],
        rough: bytes[8],
        drainage: bytes[9],
        receiver: bytes[12],
        flow: bytes[13],
        lake: i16::from_le_bytes([bytes[14], bytes[15]]),
    }
}

fn decode(bytes: &[u8]) -> Option<Texel> {
    let biome = BiomeId(bytes[4]);
    if !crate::biomes::table().contains(biome) {
        return None;
    }
    if bytes[7] > Extra::CRYSTALS.bits() {
        return None;
    }
    Family::from_number(bytes[10])?;
    if bytes[12] > 7 && bytes[12] != NO_RECEIVER {
        return None;
    }
    Some(decode_unchecked(bytes))
}

/// The map of `seed`, `size` and `radius` from `dir`, if the file there is for them and is whole.
pub fn load(dir: &Path, seed: u64, size: u32, radius: i32) -> Result<WorldMap, Miss> {
    load_on(machine::threads(), dir, seed, size, radius)
}

/// [`load`] on `threads` threads.
pub fn load_on(
    threads: usize,
    dir: &Path,
    seed: u64,
    size: u32,
    radius: i32,
) -> Result<WorldMap, Miss> {
    let path = path_in(dir, seed, radius);
    let map = read(threads, &path, seed, size, radius)?;
    // A hit is a use: the folder keeps the maps used last ([`MOST_MAPS`]). It costs nothing if the
    // file cannot be touched.
    let _ = File::options()
        .write(true)
        .open(&path)
        .and_then(|f| f.set_modified(std::time::SystemTime::now()));
    Ok(map)
}

fn read(threads: usize, path: &Path, seed: u64, size: u32, radius: i32) -> Result<WorldMap, Miss> {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Miss::Missing),
        Err(e) => return Err(Miss::Corrupt(format!("cannot be opened: {e}"))),
    };
    let corrupt = |what: &str| Miss::Corrupt(what.to_string());
    let mut head = [0u8; KEY_HEADER];
    file.read_exact(&mut head)
        .map_err(|_| corrupt("shorter than its header"))?;
    if head[..8] != MAGIC {
        return Err(corrupt("not a world map file"));
    }
    let want = key_header(seed, size, radius);
    if head != want {
        let field = |range: std::ops::Range<usize>| &head[range];
        let other = if field(8..12) != &want[8..12] {
            "another generator version"
        } else if field(12..20) != &want[12..20] {
            "another build"
        } else if field(20..28) != &want[20..28] {
            "another seed"
        } else if field(28..32) != &want[28..32] {
            "another size"
        } else {
            "another radius"
        };
        return Err(Miss::OtherKey(other.to_string()));
    }
    let count = 6 * (size as usize).pow(2);
    let expected = count * TEXEL_BYTES;
    let length = file
        .metadata()
        .map_err(|e| Miss::Corrupt(format!("has no length: {e}")))?
        .len();
    // After the Spawn: the Glaciers' tiles, as many as there are, and then the checksum.
    if length < (KEY_HEADER + expected + SPAWN_BYTES + 4 + 8) as u64 {
        return Err(corrupt("is not as long as its map"));
    }
    // Map the whole file once: the texels are decoded from it on access and held nowhere else
    // (#417). The mapping stays valid after the file is closed.
    let mmap = unsafe { memmap2::MmapOptions::new().map(&file) }
        .map_err(|e| corrupt(&format!("cannot be mapped: {e}")))?;
    let texel_bytes = &mmap[KEY_HEADER..KEY_HEADER + expected];
    let spawn_at = KEY_HEADER + expected;
    let spawn_bytes: [u8; SPAWN_BYTES] = mmap[spawn_at..spawn_at + SPAWN_BYTES]
        .try_into()
        .map_err(|_| corrupt("has no Spawn"))?;
    let sum_at = mmap.len() - 8;
    let sum_bytes: [u8; 8] = mmap[sum_at..]
        .try_into()
        .map_err(|_| corrupt("has no checksum"))?;
    let sum = checksum_on(threads, &mmap[KEY_HEADER..sum_at]);
    if sum != u64::from_le_bytes(sum_bytes) {
        return Err(corrupt("its checksum is wrong"));
    }
    let Some(glaciers) = super::Glaciers::decode(size, &mmap[spawn_at + SPAWN_BYTES..sum_at])
    else {
        return Err(corrupt("has Glaciers that cannot be"));
    };
    // Every texel must decode: checked as the blocks are made of them, in fixed pieces, in
    // parallel.
    let Some(mut blocks) = super::blocks::Blocks::build(
        size,
        &|k| decode(&texel_bytes[k * TEXEL_BYTES..(k + 1) * TEXEL_BYTES]),
        threads,
    ) else {
        return Err(corrupt("has a texel that cannot be"));
    };
    let texels = MapTexels::Mapped {
        mmap,
        offset: KEY_HEADER,
        count,
    };
    // The Climate grid is not stored in the file: it is a cheap, pure function of the texels and
    // the radius, rebaked here in parallel so a changed grid recipe can never be stale (#340 review;
    // it also leaves the map's file format alone for #417).
    let wind = climate::Grid::build(
        &|index| texels.get(index).elevation,
        size,
        radius,
        threads,
        super::Scaling::of(radius).climate,
    );
    let climate = ClimateGrid::bake(
        &|index| texels.get(index),
        size,
        &wind,
        super::ClimateGridPlan::for_radius(radius),
        threads,
    );
    drop(wind);
    let spawn = Spawn::decode(&spawn_bytes).ok_or_else(|| corrupt("has a Spawn that cannot be"))?;
    let (river, wet) = super::derived_water(size, radius, &|index| texels.get(index), threads);
    blocks.mark_rivers(&river, &|index| texels.get(index), threads);
    // Loading read the whole map once to check and bake it; the process will read only the pages
    // near the player from here, so let the kernel drop them now on a machine without room for them.
    texels.trim_to(machine::profile().map_pages_budget());
    Ok(WorldMap {
        band: super::fray::BAND,
        uid: super::next_uid(),
        seed,
        size,
        radius,
        relief: Relief::DEFAULT,
        glaciers,
        stretch: (1.0, 1.0),
        drama: drama::current(),
        river,
        blocks: std::sync::OnceLock::from(blocks),
        falls: std::sync::OnceLock::new(),
        mist_falls: std::sync::OnceLock::new(),
        wet,
        texels,
        climate,
        spawn,
        provinces: super::Provinces::for_planet(seed, radius, threads),
    })
}

/// Writes `map` to `dir` (made if it is not there), over what was there: to a temporary file in
/// the folder, and then a rename.
pub fn store(dir: &Path, map: &WorldMap) -> io::Result<()> {
    store_on(machine::threads(), dir, map)
}

/// [`store`] on `threads` threads: the file is the same whatever they are. Once it is written,
/// the folder is tidied ([`tidy`]).
pub fn store_on(threads: usize, dir: &Path, map: &WorldMap) -> io::Result<()> {
    // The file's name carries the process's preset (`drama::key`), so a map of another preset
    // (`WorldMap::with_drama`) would be filed under the wrong key.
    debug_assert_eq!(map.drama(), drama::current());
    fs::create_dir_all(dir)?;
    let path = path_in(dir, map.seed, map.radius);
    let temporary = path.with_extension(format!("tmp{}", std::process::id()));
    let written = (|| {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&temporary)?);
        out.write_all(&key_header(map.seed, map.size, map.radius))?;
        let mut pieces = Vec::new();
        let mut buffer = vec![0u8; CHUNK];
        let mut tail: Vec<u8> = Vec::new();
        let count = map.texels.len();
        let per_chunk = CHUNK / TEXEL_BYTES;
        for chunk in 0..count.div_ceil(per_chunk) {
            let from = chunk * per_chunk;
            let texels = count.min(from + per_chunk) - from;
            let bytes = &mut buffer[..texels * TEXEL_BYTES];
            par_chunks(bytes, ENCODE_PIECE, threads, |at, part| {
                for (k, slot) in part.as_chunks_mut::<TEXEL_BYTES>().0.iter_mut().enumerate() {
                    *slot = encode(&map.texel_at(from + at / TEXEL_BYTES + k));
                }
            });
            let bytes: &[u8] = bytes;
            let whole = bytes.len() / CHECKSUM_PIECE * CHECKSUM_PIECE;
            if whole > 0 {
                pieces.extend(piece_hashes(threads, &bytes[..whole]));
            }
            if whole < bytes.len() {
                tail.extend_from_slice(&bytes[whole..]);
            }
            out.write_all(bytes)?;
        }
        let spawn_bytes = map.spawn().encode();
        out.write_all(&spawn_bytes)?;
        tail.extend_from_slice(&spawn_bytes);
        let glaciers = map.glaciers().encode();
        out.write_all(&glaciers)?;
        tail.extend_from_slice(&glaciers);
        pieces.extend(tail.chunks(CHECKSUM_PIECE).map(piece_hash));
        let sum = pieces.into_iter().fold(0x6a09_e667_f3bc_c908, mix);
        out.write_all(&sum.to_le_bytes())?;
        out.flush()?;
        fs::rename(&temporary, &path)
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    } else {
        tidy(dir);
    }
    written
}

/// Deletes what the folder should not keep, best effort (a file that cannot be deleted is left):
/// the temporary files of writes that were killed ([`STALE_TEMPORARY`] old; a younger one is
/// another launch writing now), and all but the [`MOST_MAPS`] maps that were used last.
pub fn tidy(dir: &Path) {
    let now = std::time::SystemTime::now();
    let mut maps = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with("world-map-")) else {
            continue;
        };
        let Ok(modified) = entry.metadata().and_then(|m| m.modified()) else {
            continue;
        };
        if name.ends_with(".bin") {
            maps.push((modified, entry.path()));
        } else if name.contains(".tmp")
            && now
                .duration_since(modified)
                .is_ok_and(|age| age >= STALE_TEMPORARY)
        {
            let _ = fs::remove_file(entry.path());
        }
    }
    // The most recent first; the ties (a file system with coarse times) in name order.
    maps.sort_by(|a, b| b.cmp(a));
    for (_, path) in maps.into_iter().skip(MOST_MAPS) {
        let _ = fs::remove_file(path);
    }
}

/// A built map under this many bytes (the test planets, the low sizes) stays an owned vector when
/// it is not cached: not worth a file.
const OWNED_LIMIT: usize = 64 << 20;

/// Maps the file that [`store_on`] wrote in `dir` for `map` and puts the mapping where the map's
/// own texels were, so the owned vector is dropped. Whether it did.
fn map_stored(map: &mut WorldMap, dir: &Path) -> bool {
    let path = path_in(dir, map.seed, map.radius);
    let Ok(file) = File::open(&path) else {
        return false;
    };
    let count = map.texels.len();
    let Ok(mmap) = (unsafe { memmap2::MmapOptions::new().map(&file) }) else {
        return false;
    };
    map.texels = MapTexels::Mapped {
        mmap,
        offset: KEY_HEADER,
        count,
    };
    map.texels.advise_dontneed();
    true
}

/// The folder of the temporary files of maps that are not cached, in the temp directory.
const TEMPORARY_FOLDER: &str = "bhayanak-map-temp";

/// Writes `map` to a file of its own in the temp directory and maps that in place of its owned
/// vector. On Unix the file is unlinked at once, so it goes when the process does; on Windows a
/// mapped file cannot be deleted, so it stays until the process ends and a later launch sweeps
/// what is left ([`STALE_TEMPORARY`] old or older). Whether the map is mapped now.
fn map_from_temporary(threads: usize, map: &mut WorldMap) -> bool {
    static MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let root = std::env::temp_dir().join(TEMPORARY_FOLDER);
    if let Ok(entries) = fs::read_dir(&root) {
        let now = std::time::SystemTime::now();
        for entry in entries.flatten() {
            let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                now.duration_since(t)
                    .is_ok_and(|age| age >= STALE_TEMPORARY)
            });
            if old {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    let made = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let temp = root.join(format!("{}-{made}", std::process::id()));
    let kept = fs::create_dir_all(&temp).is_ok()
        && store_on(threads, &temp, map).is_ok()
        && map_stored(map, &temp);
    let _ = fs::remove_file(path_in(&temp, map.seed, map.radius));
    let _ = fs::remove_dir(&temp);
    kept
}

/// The map of `seed`, `size` and `radius`: from `dir` if the file there is its own and whole, else
/// built on `threads` threads and written over it. `dir` is `None` if there is no cache (see
/// [`default_dir`]). The map is the same either way.
pub fn load_or_build(
    dir: Option<&Path>,
    seed: u64,
    size: u32,
    radius: i32,
    threads: usize,
) -> Loaded {
    load_or_build_progress(dir, seed, size, radius, threads, &|_| {})
}

/// [`load_or_build`], calling `progress` with the stage and fraction of the map's build (#417):
/// the client's loading screen while a new save's map is made. A cache hit reports reading the
/// cache; a miss reports the stages of [`WorldMap::with_threads_progress`] and the write.
pub fn load_or_build_progress(
    dir: Option<&Path>,
    seed: u64,
    size: u32,
    radius: i32,
    threads: usize,
    progress: &(dyn Fn(super::BuildProgress) + Send + Sync),
) -> Loaded {
    let started = Instant::now();
    let report = |stage: &'static str, fraction: f64| {
        progress(super::BuildProgress { stage, fraction });
    };
    let miss = match dir {
        None => Miss::Off,
        Some(dir) => {
            report("Reading the cached map", 0.0);
            match load_on(threads, dir, seed, size, radius) {
                Ok(map) => {
                    report("The world map is ready", 1.0);
                    return Loaded {
                        map,
                        outcome: Outcome::Hit,
                        took: started.elapsed(),
                        stages: None,
                        wrote: None,
                    };
                }
                Err(miss) => miss,
            }
        }
    };
    let (map, stages) = WorldMap::with_threads_progress(seed, size, radius, threads, progress);
    let took = started.elapsed();
    let mut map = map;
    let wrote = dir.map(|dir| {
        report("Writing the world map to the cache", 1.0);
        let started = Instant::now();
        let result = store_on(threads, dir, &map)
            .map(|()| started.elapsed())
            .map_err(|e| e.to_string());
        if result.is_ok() {
            // Hand the built map to the mapping of the file just written and drop the vector:
            // the process holds no second copy of the fields (#417).
            map_stored(&mut map, dir);
        }
        result
    });
    if !map.texels.is_mapped() && map.texels.len() * TEXEL_BYTES >= OWNED_LIMIT {
        // No cache directory, or the cache could not be written: the built map is one owned
        // vector of 1.6 GB at 100 km that would stay for the whole session. Write it to a file of
        // its own in the temp directory and map that, so that the pages near the player are all
        // that stays resident. If that fails too, the owned map stays, and the log says so.
        let kept = map_from_temporary(threads, &mut map);
        if kept {
            eprintln!(
                "world map: not cached ({}); mapped from a temporary file instead",
                if dir.is_none() {
                    "no cache directory"
                } else {
                    "the cache could not be written"
                }
            );
        } else {
            eprintln!(
                "world map: WARNING: the map is not mapped from a file ({} MiB stays in memory)",
                map.texels.len() * TEXEL_BYTES / (1 << 20)
            );
        }
    }
    report("The world map is ready", 1.0);
    Loaded {
        map,
        outcome: Outcome::Built(miss),
        took,
        stages: Some(stages),
        wrote,
    }
}

#[cfg(test)]
mod tests;
