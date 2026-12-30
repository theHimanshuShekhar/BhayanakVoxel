//! A per-machine file for the test Planet's Guard (#715).
//!
//! Tests across the workspace make the same small Planet over and over: the test Planet of 40 km
//! radius, whose Guard at levels 10 to 17 costs about 525 CPU seconds to build, and the 25 km
//! planet of one streaming test. [`guard`] keeps the `Vec` that [`Planet::guard`] returns in a
//! file under Cargo's target folder, so the tests of one checkout and build read it once and
//! every later test reads it back instead of filling the whole Guard again. The Planet, its
//! bricks and their hashes are unchanged: a loaded Guard is held to a fresh one by a test.
//!
//! **When it is used.** Only tests call this module (`loader::hold_guard` under `cfg(test)`, the
//! render tests' `spawned_store`, and a bench test through `hold_guard`); the game and the
//! production benches build the Guard as they always did. A Planet with an artificial cost
//! ([`Planet::with_extra_cost`]) is built fresh, as are a Planet with a Formation kind whose
//! cache key is not known (a custom rule or kind) and any checkout with no repository or no
//! `git` (the commit part of the key cannot be made there). A dirty checkout may use the cache:
//! an edit to a generator source changes the source fingerprint baked into the binary, and
//! untracked files such as a test log do not turn the cache off.
//!
//! **The key.** The file is named and checked by two hashes. The first, the build, is the
//! checkout's commit (asked of `git` when the test runs, with the cache off for no repository or
//! no `git`), the fingerprint of the generator's sources compiled into this binary (`build.rs`
//! hashes the contents and relative paths of `planet-gen`'s sources, manifest and TOML tables,
//! those of the workspace crates it depends on, and the workspace `Cargo.toml` and `Cargo.lock`),
//! the build's settings (profile, optimisation level, debug assertions, target, host, Rust flags,
//! features and rustc version, from `build.rs`), [`GENERATOR_VERSION`] and this module's format.
//! The second, the recipe, is everything the Guard is a function of: the world map's seed, size,
//! radius, relief, drama, biome band and content hash; the Planet's formations, strata, shape,
//! flags and levers (except `water_reach`, which no Guard brick reads: water entries are worked
//! out fresh from the loaded bricks); and the Guard's level range. A file with any other key is
//! never read, and a successful write removes files of other builds, so a file is never kept
//! between commits or source versions.
//!
//! **The file.** A header (magic, format, build, recipe, count), then each brick in the order
//! `Planet::guard` returned it (level, coordinate, solid-below, [`Brick::encode_cache`]), then a
//! checksum of all that in fixed pieces folded in order (so the checksum does not depend on the
//! thread count). A missing, short, long, wrongly keyed or wrongly summed file, or one holding a
//! brick that cannot be, is a miss and is built and written over. Writing is to a temporary file
//! in the same folder and an atomic rename, so a reader never sees half a file.
//!
//! **One builder.** The first process or thread to miss locks a lock file beside the cache file
//! with the operating system's file lock (`File::try_lock`), builds the Guard and writes it;
//! others wait on that lock and then read the finished file. The lock is released by the system
//! if its owner dies, so a waiter takes over at once.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use brick_store::{Brick, BrickCoord};
use memmap2::MmapOptions;

use crate::planet::Planet;

/// The marker at the start of a cache file.
const MAGIC: [u8; 8] = *b"BVXPGD01";
/// The version of the file layout and key recipe below.
const FORMAT_VERSION: u32 = 1;
/// Magic, format, build, recipe and count.
const HEADER: usize = 8 + 4 + 8 + 8 + 8;
/// The fewest bytes one Guard entry can take: level, coordinate, solid and an air brick.
const ENTRY_MIN: usize = 1 + 12 + 1 + 1;
/// Bytes in a piece of the checksum.
const CHECKSUM_PIECE: usize = 1 << 20;
/// How long a waiter sleeps between attempts to take the build lock.
const POLL: Duration = Duration::from_millis(20);
/// How old a leftover temporary file must be to be one a killed writer left.
const STALE_TEMPORARY: Duration = Duration::from_secs(5 * 60);
/// The folder inside Cargo's target folder.
const CACHE_FOLDER: &str = "test-planet-cache";
/// The environment variable that turns the cache off when set to `1`.
pub const ENV_OFF: &str = "BHAYANAK_NO_TEST_CACHE";
/// The environment variable that makes [`guard`] print how it got the Guard when set.
pub const ENV_REPORT: &str = "BVX_TEST_CACHE_REPORT";
/// The environment variable a lock-holding child test uses to find its folder.
#[cfg(test)]
const ENV_CHILD_DIR: &str = "BVX_TEST_CACHE_CHILD_DIR";

#[allow(dead_code)]
mod sources;

pub(crate) use sources::{FNV_OFFSET, mix, mix_bytes};

/// A Guard as [`Planet::guard`] returns it.
pub type Guard = Vec<(usize, BrickCoord, Brick, bool)>;

/// Why a file was not loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Miss {
    Missing,
    OtherKey(String),
    Corrupt(String),
}

/// How a [`load_or_build`] call got its Guard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Read from a valid cache file.
    Hit,
    /// Built, and written to the cache.
    Built,
    /// Built, but the file could not be written.
    BuiltUnstored,
    /// No cache folder or lock could be used.
    Fresh,
}

/// The Guard of `planet` at `levels` for tests: from the per-machine file if this checkout and
/// build have a valid one, else built by [`Planet::guard`] and written for the next test. The
/// returned bricks are owned copies, so a test may edit its store or its bricks freely.
pub fn guard(
    planet: &Planet,
    levels: std::ops::RangeInclusive<usize>,
) -> Vec<(usize, BrickCoord, Brick, bool)> {
    let Some(dir) = target_cache_dir() else {
        return planet.guard(levels);
    };
    let Some(recipe) = planet.test_cache_recipe(&levels) else {
        return planet.guard(levels);
    };
    let Some(build) = current_build_id() else {
        return planet.guard(levels);
    };
    let started = Instant::now();
    let (guard, outcome) = load_or_build(Some(&dir), build, recipe, || planet.guard(levels));
    if std::env::var_os(ENV_REPORT).is_some() {
        let file = file_path(&dir, build, recipe);
        let size = fs::metadata(&file).map_or(0, |m| m.len());
        eprintln!(
            "test cache {outcome:?} build {build:016x} recipe {recipe:016x}: {} bricks, file {} bytes, {:.3} s",
            guard.len(),
            size,
            started.elapsed().as_secs_f64()
        );
    }
    guard
}

/// The folder inside Cargo's target folder, or `None` if the cache is off.
fn target_cache_dir() -> Option<PathBuf> {
    if std::env::var_os(ENV_OFF).is_some_and(|v| v == "1") {
        return None;
    }
    let root = env!("BHAYANAK_TEST_CACHE_ROOT");
    (!root.is_empty()).then(|| PathBuf::from(root).join(CACHE_FOLDER))
}

/// This checkout's commit, asked of `git` once per process. `None` when there is no repository
/// or `git` cannot be run.
fn current_commit() -> Option<&'static str> {
    static COMMIT: OnceLock<Option<String>> = OnceLock::new();
    COMMIT
        .get_or_init(|| sources::commit_of(Path::new(env!("CARGO_MANIFEST_DIR"))))
        .as_deref()
}

/// The build settings hash from `build.rs`.
fn build_settings() -> Option<u64> {
    static SETTINGS: OnceLock<Option<u64>> = OnceLock::new();
    *SETTINGS.get_or_init(|| u64::from_str_radix(env!("BHAYANAK_TEST_BUILD_KEY"), 16).ok())
}

/// The generator source fingerprint from `build.rs`.
fn source_fingerprint() -> Option<u64> {
    static SOURCES: OnceLock<Option<u64>> = OnceLock::new();
    *SOURCES.get_or_init(|| u64::from_str_radix(env!("BHAYANAK_TEST_SOURCE_KEY"), 16).ok())
}

/// The hash of the build that a file belongs to: the commit, the generator source fingerprint,
/// the build settings, [`crate::GENERATOR_VERSION`] and the format.
fn build_id(commit: &str, sources: u64, settings: u64) -> u64 {
    let mut hash = mix_bytes(FNV_OFFSET, b"planet-gen-test-cache-v2");
    hash = mix_bytes(hash, commit.as_bytes());
    hash = mix(hash, sources);
    hash = mix(hash, settings);
    hash = mix(hash, u64::from(crate::GENERATOR_VERSION));
    hash = mix(hash, u64::from(FORMAT_VERSION));
    hash
}

/// This build's id, or `None` when the cache must not be used.
fn current_build_id() -> Option<u64> {
    let commit = current_commit()?;
    let sources = source_fingerprint()?;
    let settings = build_settings()?;
    Some(build_id(commit, sources, settings))
}

/// Where the Guard of `recipe` of this `build` is kept.
fn file_path(dir: &Path, build: u64, recipe: u64) -> PathBuf {
    dir.join(format!("planet-guard-{build:016x}-{recipe:016x}.bin"))
}

/// The lock file that elects the one builder of that Guard.
fn lock_path(dir: &Path, build: u64, recipe: u64) -> PathBuf {
    dir.join(format!("planet-guard-{build:016x}-{recipe:016x}.lock"))
}

/// Reads and checks the file at `path` for `build` and `recipe`.
fn read_guard(path: &Path, build: u64, recipe: u64) -> Result<Guard, Miss> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(Miss::Missing),
        Err(e) => return Err(Miss::Corrupt(format!("cannot be opened: {e}"))),
    };
    let len = file
        .metadata()
        .map_err(|e| Miss::Corrupt(format!("has no length: {e}")))?
        .len();
    if len < (HEADER + 8) as u64 {
        return Err(Miss::Corrupt("is shorter than its header".to_string()));
    }
    let mmap = unsafe { MmapOptions::new().map(&file) }
        .map_err(|e| Miss::Corrupt(format!("cannot be mapped: {e}")))?;
    if mmap.len() < HEADER + 8 {
        return Err(Miss::Corrupt("is shorter than its header".to_string()));
    }
    if mmap[..8] != MAGIC {
        return Err(Miss::Corrupt("is not a test Planet cache file".to_string()));
    }
    let format = u32::from_le_bytes(mmap[8..12].try_into().expect("four bytes"));
    if format != FORMAT_VERSION {
        return Err(Miss::OtherKey(format!("format {format}")));
    }
    let got_build = u64::from_le_bytes(mmap[12..20].try_into().expect("eight bytes"));
    if got_build != build {
        return Err(Miss::OtherKey("another build".to_string()));
    }
    let got_recipe = u64::from_le_bytes(mmap[20..28].try_into().expect("eight bytes"));
    if got_recipe != recipe {
        return Err(Miss::OtherKey("another recipe".to_string()));
    }
    let count = u64::from_le_bytes(mmap[28..36].try_into().expect("eight bytes"));
    let sum_at = mmap.len() - 8;
    let sum = u64::from_le_bytes(mmap[sum_at..].try_into().expect("eight bytes"));
    if checksum_on(&mmap[..sum_at]) != sum {
        return Err(Miss::Corrupt("its checksum is wrong".to_string()));
    }
    let payload = &mmap[HEADER..sum_at];
    if count > (payload.len() / ENTRY_MIN) as u64 {
        return Err(Miss::Corrupt("says more bricks than it holds".to_string()));
    }
    let mut out = Guard::with_capacity(count as usize);
    let mut at = 0;
    for _ in 0..count {
        let head = payload
            .get(at..at + 14)
            .ok_or_else(|| Miss::Corrupt("ends in the middle of an entry".to_string()))?;
        let level = usize::from(head[0]);
        if level == 0 {
            return Err(Miss::Corrupt("has a level 0 Guard brick".to_string()));
        }
        let coord = BrickCoord([
            i32::from_le_bytes(head[1..5].try_into().expect("four bytes")),
            i32::from_le_bytes(head[5..9].try_into().expect("four bytes")),
            i32::from_le_bytes(head[9..13].try_into().expect("four bytes")),
        ]);
        let solid = match head[13] {
            0 => false,
            1 => true,
            _ => {
                return Err(Miss::Corrupt(
                    "has a solid-below that is not a flag".to_string(),
                ));
            }
        };
        at += 14;
        let (brick, used) = Brick::decode_cache(&payload[at..])
            .ok_or_else(|| Miss::Corrupt("has a brick that cannot be".to_string()))?;
        at += used;
        out.push((level, coord, brick, solid));
    }
    if at != payload.len() {
        return Err(Miss::Corrupt("has bytes after its last brick".to_string()));
    }
    Ok(out)
}

/// Reads the Guard in `dir` for `build`/`recipe` if it is there and whole, else builds it with
/// `fresh` and writes it (best effort), waiting for another builder if one holds the lock.
fn load_or_build(
    dir: Option<&Path>,
    build: u64,
    recipe: u64,
    fresh: impl FnOnce() -> Guard,
) -> (Guard, Outcome) {
    let Some(dir) = dir else {
        return (fresh(), Outcome::Fresh);
    };
    let path = file_path(dir, build, recipe);
    if let Ok(guard) = read_guard(&path, build, recipe) {
        return (guard, Outcome::Hit);
    }
    if fs::create_dir_all(dir).is_err() {
        return (fresh(), Outcome::Fresh);
    }
    let lock_path = lock_path(dir, build, recipe);
    let lock = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
    {
        Ok(lock) => lock,
        Err(_) => return (fresh(), Outcome::Fresh),
    };
    loop {
        match lock.try_lock() {
            Ok(()) => {
                if let Ok(guard) = read_guard(&path, build, recipe) {
                    return (guard, Outcome::Hit);
                }
                let guard = fresh();
                let stored = store_guard(dir, build, recipe, &guard).is_ok();
                drop(lock);
                return (
                    guard,
                    if stored {
                        Outcome::Built
                    } else {
                        Outcome::BuiltUnstored
                    },
                );
            }
            Err(std::fs::TryLockError::WouldBlock) => std::thread::sleep(POLL),
            Err(std::fs::TryLockError::Error(_)) => return (fresh(), Outcome::Fresh),
        }
    }
}

/// Writes `guard` for `build`/`recipe` into `dir` through a temporary file and an atomic
/// rename, then removes files of other builds and stale temporary files. Even when the write
/// fails, files of other builds are removed if possible.
fn store_guard(dir: &Path, build: u64, recipe: u64, guard: &Guard) -> io::Result<()> {
    for (level, _, _, _) in guard {
        if u8::try_from(*level).is_err() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a Guard level does not fit one byte",
            ));
        }
    }
    fs::create_dir_all(dir)?;
    let path = file_path(dir, build, recipe);
    static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = dir.join(format!(
        "planet-guard-{build:016x}-{recipe:016x}.bin.tmp-{}-{sequence}",
        std::process::id()
    ));
    let written = (|| -> io::Result<()> {
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&temporary)?);
        let mut hasher = PieceHasher::new();
        let mut header = [0u8; HEADER];
        header[..8].copy_from_slice(&MAGIC);
        header[8..12].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        header[12..20].copy_from_slice(&build.to_le_bytes());
        header[20..28].copy_from_slice(&recipe.to_le_bytes());
        header[28..36].copy_from_slice(&(guard.len() as u64).to_le_bytes());
        hasher.feed(&header);
        out.write_all(&header)?;
        let mut entry = Vec::with_capacity(128);
        for (level, coord, brick, solid) in guard {
            entry.clear();
            entry.push(*level as u8);
            for axis in coord.0 {
                entry.extend_from_slice(&axis.to_le_bytes());
            }
            entry.push(u8::from(*solid));
            brick.encode_cache(&mut entry);
            hasher.feed(&entry);
            out.write_all(&entry)?;
        }
        let sum = hasher.finish();
        out.write_all(&sum.to_le_bytes())?;
        out.flush()?;
        fs::rename(&temporary, &path)
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&temporary);
        // A write that fails still leaves no file of an older build behind if it can be helped.
        tidy(dir, build);
        return Err(e);
    }
    tidy(dir, build);
    Ok(())
}

/// Deletes files of other builds in `dir`, and temporary files older than [`STALE_TEMPORARY`].
/// Best effort: a file that cannot be deleted is left.
fn tidy(dir: &Path, build: u64) {
    const PREFIX: &str = "planet-guard-";
    let current = format!("{build:016x}");
    let now = SystemTime::now();
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.starts_with(PREFIX) {
            continue;
        }
        let path = entry.path();
        if name.contains(".tmp-") {
            let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| {
                now.duration_since(t)
                    .is_ok_and(|age| age >= STALE_TEMPORARY)
            });
            if old {
                let _ = fs::remove_file(path);
            }
            continue;
        }
        if !(name.ends_with(".bin") || name.ends_with(".lock")) {
            continue;
        }
        let owner = name[PREFIX.len()..].split('-').next().unwrap_or("");
        if owner != current {
            let _ = fs::remove_file(path);
        }
    }
}

/// The checksum of `bytes`, cut into fixed pieces and folded in order on all threads.
fn checksum_on(bytes: &[u8]) -> u64 {
    let pieces = bytes.len().div_ceil(CHECKSUM_PIECE);
    machine::par_pieces(pieces, machine::threads(), |at| {
        let from = at * CHECKSUM_PIECE;
        let to = ((at + 1) * CHECKSUM_PIECE).min(bytes.len());
        piece_hash(&bytes[from..to])
    })
    .into_iter()
    .fold(0x6a09_e667_f3bc_c908, mix)
}

/// The hash of one piece of the checksum.
fn piece_hash(piece: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ piece.len() as u64;
    let (words, rest) = piece.as_chunks::<8>();
    for word in words {
        hash = mix(hash, u64::from_le_bytes(*word));
    }
    for &byte in rest {
        hash = mix(hash, u64::from(byte));
    }
    hash
}

/// Hashes a stream in [`CHECKSUM_PIECE`] pieces exactly as [`checksum_on`] does.
struct PieceHasher {
    piece: Vec<u8>,
    combined: u64,
}

impl PieceHasher {
    fn new() -> Self {
        Self {
            piece: Vec::with_capacity(CHECKSUM_PIECE),
            combined: 0x6a09_e667_f3bc_c908,
        }
    }

    fn feed(&mut self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let take = (CHECKSUM_PIECE - self.piece.len()).min(bytes.len());
            self.piece.extend_from_slice(&bytes[..take]);
            bytes = &bytes[take..];
            if self.piece.len() == CHECKSUM_PIECE {
                self.combined = mix(self.combined, piece_hash(&self.piece));
                self.piece.clear();
            }
        }
    }

    fn finish(mut self) -> u64 {
        if !self.piece.is_empty() {
            self.combined = mix(self.combined, piece_hash(&self.piece));
        }
        self.combined
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    /// A temporary folder of its own, removed when dropped.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "bhayanak-test-cache-{name}-{}-{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("a temporary folder");
            TempDir(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn sample_guard() -> Guard {
        let mut mixed = Brick::solid(brick_store::Material(7));
        mixed.set([1, 2, 3], Some(brick_store::Material(9)));
        mixed.set([7, 7, 7], None);
        vec![
            (3, BrickCoord([1, -2, 3]), Brick::AIR, false),
            (
                2,
                BrickCoord([-4, 5, -6]),
                Brick::solid(brick_store::Material(41)),
                true,
            ),
            (1, BrickCoord([0, 0, 0]), mixed, false),
        ]
    }

    #[test]
    fn a_written_guard_reads_back_with_the_same_bricks_and_flags() {
        let dir = TempDir::new("roundtrip");
        let guard = sample_guard();
        store_guard(&dir.0, 0x1111, 0x2222, &guard).expect("store");
        let read = read_guard(&file_path(&dir.0, 0x1111, 0x2222), 0x1111, 0x2222).expect("read");
        assert_eq!(read.len(), guard.len());
        for (got, want) in read.iter().zip(&guard) {
            assert_eq!((got.0, got.1, got.3), (want.0, want.1, want.3));
            assert_eq!(got.2, want.2, "the brick content");
            assert_eq!(
                format!("{:?}", got.2.view()),
                format!("{:?}", want.2.view()),
                "the exact stored layout"
            );
        }
    }

    #[test]
    fn a_hit_returns_the_stored_guard_without_building() {
        let dir = TempDir::new("hit");
        let guard = sample_guard();
        let (built, outcome) = load_or_build(Some(&dir.0), 7, 9, || guard.clone());
        assert_eq!(outcome, Outcome::Built);
        assert_eq!(built, guard);
        let (read, outcome) = load_or_build(Some(&dir.0), 7, 9, || panic!("a hit must not build"));
        assert_eq!(outcome, Outcome::Hit);
        assert_eq!(read, guard);
    }

    #[test]
    fn a_missing_short_long_wrong_key_or_bad_sum_file_is_a_miss() {
        let dir = TempDir::new("miss");
        let guard = sample_guard();
        let (build, recipe) = (11, 22);
        let fresh = || guard.clone();
        assert_eq!(
            load_or_build(Some(&dir.0), build, recipe, fresh).1,
            Outcome::Built
        );
        let path = file_path(&dir.0, build, recipe);
        let good = fs::read(&path).expect("the written file");
        fn resum(bytes: &mut [u8]) {
            let sum_at = bytes.len() - 8;
            let sum = checksum_on(&bytes[..sum_at]);
            bytes[sum_at..].copy_from_slice(&sum.to_le_bytes());
        }

        // Missing.
        fs::remove_file(&path).unwrap();
        assert_eq!(read_guard(&path, build, recipe), Err(Miss::Missing));

        // Short, including shorter than a header at all.
        for cut in [0, 4, HEADER, HEADER + 7] {
            fs::write(&path, &good[..cut]).unwrap();
            assert!(
                matches!(read_guard(&path, build, recipe), Err(Miss::Corrupt(_))),
                "a {cut}-byte file"
            );
        }
        fs::write(&path, &good[..good.len() - 1]).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));
        let (got, outcome) = load_or_build(Some(&dir.0), build, recipe, fresh);
        assert_eq!(outcome, Outcome::Built);
        assert_eq!(got, guard);

        // Long.
        let mut long = good.clone();
        long.push(0);
        fs::write(&path, &long).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));

        // Wrong key in the header.
        fs::write(&path, &good).unwrap();
        assert!(matches!(
            read_guard(&path, build + 1, recipe),
            Err(Miss::OtherKey(_))
        ));
        assert!(matches!(
            read_guard(&path, build, recipe + 1),
            Err(Miss::OtherKey(_))
        ));

        // One flipped payload byte: the checksum catches it.
        let mut flipped = good.clone();
        let at = HEADER + 5;
        flipped[at] ^= 1;
        fs::write(&path, &flipped).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));

        // A brick tag that is not one (with the checksum remade, so the brick decoder catches it).
        let mut bad_brick = good.clone();
        bad_brick[HEADER + 14] = 99;
        resum(&mut bad_brick);
        fs::write(&path, &bad_brick).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));

        // The count and flag checks run even with a matching checksum.
        let mut bad_count = good.clone();
        let count = (sample_guard().len() as u64) + 1;
        bad_count[28..36].copy_from_slice(&count.to_le_bytes());
        resum(&mut bad_count);
        fs::write(&path, &bad_count).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));
        let mut trailing_count = good.clone();
        trailing_count[28..36].copy_from_slice(&1u64.to_le_bytes());
        resum(&mut trailing_count);
        fs::write(&path, &trailing_count).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));
        let mut bad_level = good.clone();
        bad_level[HEADER] = 0;
        resum(&mut bad_level);
        fs::write(&path, &bad_level).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));
        let mut bad_flag = good.clone();
        bad_flag[HEADER + 13] = 2;
        resum(&mut bad_flag);
        fs::write(&path, &bad_flag).unwrap();
        assert!(matches!(
            read_guard(&path, build, recipe),
            Err(Miss::Corrupt(_))
        ));
    }

    #[test]
    fn the_streamed_checksum_matches_the_parallel_one_across_pieces() {
        let n = 2 * CHECKSUM_PIECE + 1234;
        let mut state = 0x0123_4567_89ab_cdefu64;
        let mut bytes = Vec::with_capacity(n);
        for _ in 0..n {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            bytes.push(state as u8);
        }
        let want = checksum_on(&bytes);
        let mut all_at_once = PieceHasher::new();
        all_at_once.feed(&bytes);
        assert_eq!(all_at_once.finish(), want);
        for chunk in [1usize, 7, 4096, 100_000] {
            let mut hasher = PieceHasher::new();
            for piece in bytes.chunks(chunk) {
                hasher.feed(piece);
            }
            assert_eq!(hasher.finish(), want, "fed in {chunk}-byte pieces");
        }
    }

    #[test]
    fn callers_that_start_together_build_once_and_all_read_the_same_guard() {
        let dir = Arc::new(TempDir::new("together"));
        let guard = Arc::new(sample_guard());
        let builds = Arc::new(AtomicUsize::new(0));
        let barrier = Arc::new(std::sync::Barrier::new(6));
        let mut threads = Vec::new();
        for _ in 0..6 {
            let dir = dir.clone();
            let guard = guard.clone();
            let builds = builds.clone();
            let barrier = barrier.clone();
            threads.push(std::thread::spawn(move || {
                barrier.wait();
                let (read, outcome) = load_or_build(Some(&dir.0), 5, 6, || {
                    builds.fetch_add(1, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(150));
                    (*guard).clone()
                });
                (read, outcome)
            }));
        }
        let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        assert_eq!(builds.load(Ordering::SeqCst), 1, "one builder");
        for (read, outcome) in results {
            assert_eq!(read, *guard);
            assert!(matches!(outcome, Outcome::Hit | Outcome::Built));
        }
        assert!(read_guard(&file_path(&dir.0, 5, 6), 5, 6).is_ok());
    }

    #[test]
    fn a_lock_released_without_a_file_lets_a_waiter_take_over() {
        let dir = TempDir::new("takeover");
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path(&dir.0, 3, 4))
            .unwrap();
        lock.try_lock().expect("the first builder holds the lock");
        let guard = sample_guard();
        let dir_thread = dir.0.clone();
        let expected = guard.clone();
        let waiter = std::thread::spawn(move || {
            let started = Instant::now();
            let (read, outcome) = load_or_build(Some(&dir_thread), 3, 4, move || expected);
            (read, outcome, started.elapsed())
        });
        std::thread::sleep(Duration::from_millis(120));
        assert!(
            read_guard(&file_path(&dir.0, 3, 4), 3, 4).is_err(),
            "the waiter has not written while the lock is held"
        );
        drop(lock);
        let (read, outcome, waited) = waiter.join().unwrap();
        assert_eq!(outcome, Outcome::Built);
        assert_eq!(read, guard);
        assert!(waited >= Duration::from_millis(100), "{waited:?}");
    }

    #[test]
    fn a_write_removes_files_of_other_builds_and_keeps_its_own_recipes() {
        let dir = TempDir::new("tidy");
        let guard = sample_guard();
        store_guard(&dir.0, 1, 10, &guard).unwrap();
        store_guard(&dir.0, 1, 20, &guard).unwrap();
        assert!(file_path(&dir.0, 1, 10).exists());
        assert!(file_path(&dir.0, 1, 20).exists());
        fs::write(lock_path(&dir.0, 1, 10), b"").unwrap();
        let old_temp = dir
            .0
            .join(format!("planet-guard-{:016x}-{:016x}.bin.tmp-1-0", 2, 10));
        fs::write(&old_temp, b"half a file").unwrap();
        OpenOptions::new()
            .write(true)
            .open(&old_temp)
            .unwrap()
            .set_modified(SystemTime::now() - STALE_TEMPORARY - Duration::from_secs(1))
            .unwrap();
        let new_temp = dir
            .0
            .join(format!("planet-guard-{:016x}-{:016x}.bin.tmp-2-0", 2, 10));
        fs::write(&new_temp, b"a writer may still be writing this").unwrap();
        store_guard(&dir.0, 2, 10, &guard).unwrap();
        assert!(!file_path(&dir.0, 1, 10).exists(), "another build's file");
        assert!(!file_path(&dir.0, 1, 20).exists(), "another build's file");
        assert!(!lock_path(&dir.0, 1, 10).exists(), "another build's lock");
        assert!(!old_temp.exists(), "a stale temporary file");
        assert!(
            new_temp.exists(),
            "a recent temporary file is left for its writer"
        );
        assert!(file_path(&dir.0, 2, 10).exists());
        fs::remove_file(new_temp).unwrap();
    }

    #[test]
    fn a_builder_killed_while_holding_the_lock_lets_a_waiter_take_over() {
        struct ChildGuard(std::process::Child);
        impl Drop for ChildGuard {
            fn drop(&mut self) {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }

        let dir = TempDir::new("dead-builder");
        let mut child = ChildGuard(
            Command::new(std::env::current_exe().expect("the test executable"))
                .arg("--exact")
                .arg("test_cache::tests::a_child_holds_the_cache_lock_until_killed")
                .arg("--ignored")
                .arg("--nocapture")
                .env(ENV_CHILD_DIR, &dir.0)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .expect("spawn the lock-holding child"),
        );
        let ready = dir.0.join("locked");
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.exists() {
            if let Some(status) = child.0.try_wait().expect("poll the child") {
                panic!("the lock-holding child exited early: {status}");
            }
            assert!(Instant::now() < deadline, "the child did not take the lock");
            std::thread::sleep(Duration::from_millis(10));
        }
        let probe = OpenOptions::new()
            .read(true)
            .write(true)
            .open(lock_path(&dir.0, 9, 10))
            .unwrap();
        assert!(matches!(
            probe.try_lock(),
            Err(std::fs::TryLockError::WouldBlock)
        ));
        drop(probe);

        let guard = sample_guard();
        let expected = guard.clone();
        let dir_waiter = dir.0.clone();
        let builds = Arc::new(AtomicUsize::new(0));
        let builds_waiter = builds.clone();
        let (sender, receiver) = std::sync::mpsc::channel();
        let waiter = std::thread::spawn(move || {
            let (read, outcome) = load_or_build(Some(&dir_waiter), 9, 10, move || {
                builds_waiter.fetch_add(1, Ordering::SeqCst);
                expected
            });
            let _ = sender.send((read, outcome));
        });
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            builds.load(Ordering::SeqCst),
            0,
            "the waiter builds nothing while the child holds the lock"
        );
        child.0.kill().expect("kill the lock-holding child");
        child.0.wait().expect("wait for the child");
        let (read, outcome) = receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("the waiter took over after the child died");
        assert_eq!(outcome, Outcome::Built);
        assert_eq!(read, guard);
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        waiter.join().unwrap();
    }

    #[test]
    #[ignore = "helper: a child process that holds the cache lock until killed"]
    fn a_child_holds_the_cache_lock_until_killed() {
        let dir = PathBuf::from(std::env::var_os(ENV_CHILD_DIR).expect("a folder from the parent"));
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path(&dir, 9, 10))
            .expect("open the lock file");
        lock.try_lock().expect("take the build lock");
        fs::write(dir.join("locked"), b"locked").expect("write the ready marker");
        loop {
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    #[test]
    fn a_cached_guard_is_the_fresh_guard_brick_for_brick() {
        // The real test Planet at its highest levels: a standard Planet with the standing
        // Formation kinds, a real World map and the whole brick path, in a short time.
        let map = crate::world_map::WorldMap::with_radius(0xB4A7_A9AC, 32, 500_000);
        let planet = Planet::new(map);
        let levels = 14..=14;
        let recipe = planet
            .test_cache_recipe(&levels)
            .expect("a standard Planet");
        let build = 0x0123_4567_89ab_cdef;
        let fresh = planet.guard(levels.clone());
        assert!(!fresh.is_empty(), "the small Planet has a non-empty Guard");
        assert!(
            fresh.iter().any(|(_, _, brick, _)| !brick.is_uniform()),
            "the Guard has a mixed brick to hold the palette encoding to"
        );
        let dir = TempDir::new("planet");
        let (built, outcome) =
            load_or_build(Some(&dir.0), build, recipe, || planet.guard(levels.clone()));
        assert_eq!(outcome, Outcome::Built);
        assert_eq!(built.len(), fresh.len());
        for (got, want) in built.iter().zip(&fresh) {
            assert_eq!((got.0, got.1, got.3), (want.0, want.1, want.3));
            assert_eq!(got.2, want.2);
            assert_eq!(got.2.content_hash(), want.2.content_hash());
            let mut got_bytes = Vec::new();
            let mut want_bytes = Vec::new();
            got.2.encode_cache(&mut got_bytes);
            want.2.encode_cache(&mut want_bytes);
            assert_eq!(got_bytes, want_bytes, "the exact stored brick");
        }
        let (read, outcome) = load_or_build(Some(&dir.0), build, recipe, || {
            panic!("the second call must read the file")
        });
        assert_eq!(outcome, Outcome::Hit);
        assert_eq!(read.len(), fresh.len());
        for (got, want) in read.iter().zip(&fresh) {
            assert_eq!(got.0, want.0);
            assert_eq!(got.1, want.1);
            assert_eq!(got.2, want.2);
            assert_eq!(got.3, want.3);
            assert_eq!(got.2.content_hash(), want.2.content_hash());
            assert_eq!(got.2.fingerprint(), want.2.fingerprint());
        }
        // A loaded copy is the caller's alone: editing a brick does not change the file.
        let mut edited = read;
        let first = edited[0].1;
        let mut brick = edited[0].2.clone();
        brick.set([0, 0, 0], Some(brick_store::Material(123)));
        edited[0].2 = brick;
        let (again, _) = load_or_build(Some(&dir.0), build, recipe, || {
            panic!("the file is still a hit")
        });
        assert_eq!(again[0].1, first);
        assert_eq!(again[0].2, fresh[0].2);
    }

    #[test]
    fn the_key_follows_the_commit_the_sources_the_build_settings_and_the_planet() {
        let settings = build_settings().expect("build.rs set a settings hash");
        let sources = source_fingerprint().expect("build.rs set a source fingerprint");
        let a = build_id(
            "1111111111111111111111111111111111111111",
            sources,
            settings,
        );
        let b = build_id(
            "2222222222222222222222222222222222222222",
            sources,
            settings,
        );
        let c = build_id(
            "1111111111111111111111111111111111111111",
            sources,
            settings ^ 1,
        );
        let d = build_id(
            "1111111111111111111111111111111111111111",
            sources ^ 1,
            settings,
        );
        assert_ne!(a, b, "another commit is another key");
        assert_ne!(a, c, "other build settings are another key");
        assert_ne!(a, d, "another source fingerprint is another key");
    }

    #[test]
    fn the_commit_lookup_takes_a_folder_and_ignores_files_beside_the_sources() {
        let repo = TempDir::new("git");
        let init = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&repo.0)
            .status()
            .expect("git runs");
        assert!(init.success(), "git init");
        let _ = Command::new("git")
            .args(["config", "user.email", "test@example.com"])
            .current_dir(&repo.0)
            .status();
        let _ = Command::new("git")
            .args(["config", "user.name", "Test"])
            .current_dir(&repo.0)
            .status();
        fs::write(repo.0.join("a.txt"), "one\n").unwrap();
        assert!(
            Command::new("git")
                .args(["add", "a.txt"])
                .current_dir(&repo.0)
                .status()
                .expect("git runs")
                .success()
        );
        assert!(
            Command::new("git")
                .args(["commit", "--quiet", "-m", "one"])
                .current_dir(&repo.0)
                .status()
                .expect("git runs")
                .success()
        );
        let committed = sources::commit_of(&repo.0).expect("a git repository has a commit");
        assert_eq!(
            current_commit(),
            sources::commit_of(Path::new(env!("CARGO_MANIFEST_DIR"))).as_deref(),
            "the cache asks the same lookup about this crate's folder"
        );
        fs::write(repo.0.join("nextest.log"), "untracked\n").unwrap();
        assert_eq!(
            sources::commit_of(&repo.0).as_deref(),
            Some(committed.as_str()),
            "an untracked file beside the sources leaves the commit"
        );
        fs::write(repo.0.join("a.txt"), "two\n").unwrap();
        assert_eq!(
            sources::commit_of(&repo.0).as_deref(),
            Some(committed.as_str()),
            "an edit beside the sources leaves the commit (the source fingerprint changes)"
        );
        let no_repo = TempDir::new("no-git");
        assert!(
            sources::commit_of(&no_repo.0).is_none(),
            "a folder without a repository has no commit"
        );
    }

    #[test]
    fn the_source_hash_follows_content_names_and_presence() {
        let root = TempDir::new("sources");
        let src = root.0.join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.rs"), "one\n").unwrap();
        let base = sources::hash_sources(&root.0, &["src"]).expect("hash the sources");
        assert_eq!(
            base,
            sources::hash_sources(&root.0, &["src"]).expect("hash again"),
            "the same sources give the same hash"
        );
        fs::write(src.join("a.rs"), "two\n").unwrap();
        let content = sources::hash_sources(&root.0, &["src"]).expect("hash after edit");
        assert_ne!(base, content, "another content is another hash");
        fs::rename(src.join("a.rs"), src.join("b.rs")).unwrap();
        let renamed = sources::hash_sources(&root.0, &["src"]).expect("hash after rename");
        assert_ne!(content, renamed, "another name is another hash");
        fs::write(src.join("a.rs"), "two\n").unwrap();
        let added = sources::hash_sources(&root.0, &["src"]).expect("hash after adding");
        assert_ne!(renamed, added, "another file present is another hash");
        fs::remove_file(src.join("b.rs")).unwrap();
        let removed = sources::hash_sources(&root.0, &["src"]).expect("hash after removing");
        assert_ne!(added, removed, "a file missing is another hash");
        assert!(
            sources::hash_sources(&root.0, &["missing"]).is_err(),
            "a missing entry fails instead of being skipped"
        );
    }

    struct CustomKind;

    impl crate::formation::Kind for CustomKind {
        fn name(&self) -> &'static str {
            "custom test kind"
        }

        fn effect(&self) -> crate::formation::Effect {
            crate::formation::Effect::Add
        }

        fn allowance(&self, _: &crate::formation::Ground<'_>) -> f64 {
            0.0
        }

        fn near(
            &self,
            _: crate::formation::Context<'_>,
            _: [f64; 3],
            _: [f64; 3],
            _: f64,
            _: &mut dyn FnMut(&Arc<dyn crate::formation::Shape>) -> bool,
        ) -> bool {
            false
        }
    }

    #[test]
    fn an_artificial_cost_and_a_custom_kind_are_not_cached_and_water_reach_is_shared() {
        let map = crate::world_map::WorldMap::generate(0xB4A7_A9AC, 32);
        let planet = Planet::without_standing_kinds(map);
        let levels = 10..=12;
        let plain = planet
            .test_cache_recipe(&levels)
            .expect("a standard Planet");
        let with_cost = planet
            .clone()
            .with_extra_cost(crate::cost::ExtraCost::new(0));
        assert!(with_cost.test_cache_recipe(&levels).is_none());
        let custom = planet.clone().with_formations(vec![Arc::new(CustomKind)]);
        assert!(custom.test_cache_recipe(&levels).is_none());
        assert_eq!(
            planet
                .clone()
                .with_water_reach(8.0)
                .test_cache_recipe(&levels),
            Some(plain),
            "water_reach is not part of the recipe: no Guard brick reads it"
        );
        assert_ne!(
            planet.test_cache_recipe(&(11..=12)),
            Some(plain),
            "the level range is part of the key"
        );
    }
}
