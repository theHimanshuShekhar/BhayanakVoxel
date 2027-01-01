//! What the machine has, and how the game's threads share it (#264).
//!
//! The rule (`AGENTS.md`, "Use the whole machine"): the game and its tools use the CPU, the memory
//! and the GPU they run on to the full, sized from the machine and not from a constant: a budget
//! derived from the machine has a floor, so a small machine degrades and never fails, and a
//! ceiling, so a big one is used. This crate is where the machine is read, once:
//!
//! * [`profile`] is the machine's [`Profile`]: its threads, its free memory, its video memory and
//!   whether it has ray queries, after the override of [`ENV_PROFILE`] and its siblings, or of
//!   [`constrain`] (a flag). The constrained profile is how the low-end reference machine
//!   ([`Profile::LOW_END`]: 4 threads, 5 GiB free of 8 GB, 4 GiB of video memory, no ray queries) is run on any
//!   machine: it only ever lowers what was found, never raises it.
//!   [`pin_to_profile`] then holds the process to that many logical processors, so that every
//!   thread (the frame thread, the scene thread, the simulation, the driver's) shares them, as on
//!   a real machine of that size.
//! * The video memory is the card's that the game draws with, which the program that draws reads
//!   and hands in ([`expect_card`], #646): [`profile`] waits for it, the thread counts do not.
//! * [`threads`], [`bulk_threads`] and [`loader_workers`] are the thread counts the rest of the
//!   workspace derives from it: no `available_parallelism` call is made elsewhere.
//! * [`par_pieces`], [`par_map`] and [`par_fill`] share work among those threads **deterministically**:
//!   the work is cut into pieces of a size the caller fixes (never one piece a thread), the threads
//!   take the next piece as they finish one (so an uneven piece costs the others no wait at the
//!   tail), and the results come back in piece order, whatever thread ran what. A function that is
//!   a pure function of its piece's index therefore gives the same answer on 1, 4 or all of the
//!   threads, which ADR 0003 needs.
//! * The `par_*` helpers run on one persistent pool, made lazily on the first call that asks for
//!   more than one thread, of `profile().threads - 1` workers. The caller helps with the pieces at
//!   its own priority, so no thread is started per call and a call from inside a worker cannot
//!   deadlock. Workers run below the frame thread's priority but not below the loader's
//!   ([`lower_worker_priority`]), and at the ordinary one while something is [`loading`].
//! * [`with_crew`] is the same for work that comes in thousands of small rounds: its threads are
//!   spawned once for the whole job and each round is handed to them, so a round costs a few
//!   microseconds and not the spawn of a thread each.

mod card;
mod crew;
mod pool;
pub use card::{Card, CardKind, CardReport, Heap, card, expect_card};
pub use crew::{Crew, with_crew};
pub use pool::lower_worker_priority;

use std::cell::UnsafeCell;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock, TryLockError};

/// What a machine has that the game sizes itself from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Profile {
    /// Logical processors the process may use.
    pub threads: usize,
    /// Memory the process may use, in bytes: what is free of the machine's, or of the container's
    /// limit.
    pub memory: u64,
    /// Video memory, in bytes: the card's that the game draws with ([`Card::video_memory`]), held
    /// to what a flag or the environment says (`--video-memory-mib`) or to [`Profile::LOW_END`]'s
    /// 4 GiB. [`Profile::scene_budget`], the clouds' budget, the specular tier and the trees' levers
    /// use it where it is known; `None` is not known: an integrated or software GPU, no card read
    /// (the server, the tests) and no flag.
    pub video_memory: Option<u64>,
    /// Whether the adapter has the ray queries that the hardware backend needs. Read by the
    /// renderer, which only ever turns it off here.
    pub ray_queries: bool,
}

/// One mebibyte.
pub const MIB: u64 = 1 << 20;

/// One gibibyte.
pub const GIB: u64 = 1 << 30;

/// The least scene budget, in bytes, a profile is given: 512 MiB, for the low-end reference
/// (4 threads, 8 GB RAM, 4 GB VRAM, the compute tracer) and any machine at or below it (#438).
pub const SCENE_FLOOR: u64 = 512 * MIB;
/// The most scene budget, in bytes, a profile is given: 4 GiB, for the default profile and every
/// bigger machine (#438; the owner's decision of 2026-12-16).
pub const SCENE_CEILING: u64 = 4 * GIB;
/// The least graphics memory the fill service that makes the ground on the GPU (#562) is given:
/// 96 MiB. See [`Profile::fill_memory_budget`].
pub const FILL_MEMORY_FLOOR: u64 = 96 * MIB;
/// The most it is given: 512 MiB, which a card of 16 GiB or more has room for.
pub const FILL_MEMORY_CEILING: u64 = 512 * MIB;

/// The least memory the ground's tiles are kept in ([`Profile::tile_cache_budget`]).
pub const TILE_CACHE_FLOOR: u64 = 128 * MIB;
/// The most.
pub const TILE_CACHE_CEILING: u64 = GIB;

/// The least of a memory-mapped world map a profile lets stay resident before it is given back
/// ([`Profile::map_pages_budget`]): enough for the ground round the camera, so that a very small
/// machine does not fault the same pages in again and again.
pub const MAP_PAGES_FLOOR: u64 = 128 * MIB;
/// The most: a map of 4 GiB, more than twice today's, stays whole on a machine with 64 GiB free.
pub const MAP_PAGES_CEILING: u64 = 4 * GIB;
/// The share of a profile's free memory, up to the low-end reference's, that the mapped map's pages
/// may take.
const MAP_PAGES_SHARE: u64 = 16;
/// The share of the free memory over the low-end reference's that they may take besides.
const MAP_PAGES_SPARE_SHARE: u64 = 8;

impl Profile {
    /// The low-end machine that the game is sized to run on (the owner's, #264): a GTX 1650 or
    /// RX 570 class PC, 4 threads, 8 GB of RAM, 4 GB of video memory, no ray queries, so the
    /// compute tracer. [`Profile::memory`] is what is free, not what is fitted: 5 GiB of the
    /// 8 GB (Windows at idle leaves about 4.5 to 5 GiB free on one), the rest being the system's.
    pub const LOW_END: Profile = Profile {
        threads: 4,
        memory: 5 * GIB,
        video_memory: Some(4 * GIB),
        ray_queries: false,
    };

    /// This profile held to `limit`: the least of each, so that it is never more than either.
    pub fn limited_to(self, limit: Profile) -> Profile {
        Profile {
            threads: self.threads.min(limit.threads),
            memory: self.memory.min(limit.memory),
            video_memory: match (self.video_memory, limit.video_memory) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            },
            ray_queries: self.ray_queries && limit.ray_queries,
        }
    }

    /// Whether this is the low end or less: no more threads than [`Profile::LOW_END`]'s
    /// (`--profile low-end` on any machine, or a PC that small). Start-up generation is spread
    /// over the threads, so it is the thread count that sets how long the start takes (less memory
    /// only makes the start coarser, which is quicker); the benchmark holds such a run to the low
    /// end's own start-up limit (#247).
    pub fn is_low_end(&self) -> bool {
        self.threads <= Self::LOW_END.threads
    }

    /// The scene's memory budget in bytes: the bytes the scene's GPU buffers may hold in use
    /// (`scene_used_peak_mib`), before the device's own limits cap it (#438). The low end gets
    /// [`SCENE_FLOOR`] (512 MiB) and the default profile [`SCENE_CEILING`] (4 GiB): the floor is
    /// enough for the low-end reference's measured 216 MiB plus room for plants, and its 4 GB of
    /// VRAM cannot hold a bigger scene beside its other buffers; the ceiling is what the 4090's
    /// 24 GB VRAM and the RAM model allow while the visual scope comes first.
    ///
    /// Where the profile knows the card's video memory, the budget is also held to the scene
    /// that card can carry, by the hardware research's arithmetic (section 11): the card's VRAM
    /// less the Windows/driver share (512 MiB on a 4 GB card, 1 GiB on a bigger one) and the other
    /// buffers (about 1.1 GiB on the compute path and 1.9 GiB on the hardware path), half of what
    /// is left being the scene in use when the allocator reserves about twice that. The memory of
    /// the fill service that makes the ground on the GPU ([`Self::fill_memory_budget`], on a
    /// device of its own) comes off the card as well (#562). It is held
    /// between [`SCENE_FLOOR`] and [`SCENE_CEILING`]. The low end's own budget stays the floor. A
    /// discrete card's memory is read (#646), so it gets this cap; where the memory is not known
    /// the budget is the tier's.
    pub fn scene_budget(&self) -> u64 {
        let tier = if self.is_low_end() {
            SCENE_FLOOR
        } else {
            SCENE_CEILING
        };
        let Some(vram) = self.video_memory else {
            return tier;
        };
        // The Windows and driver share of the card, from the research's 4 GB and bigger cards.
        let driver = if vram <= 4 * GIB { 512 * MIB } else { GIB };
        // The measured non-scene memory of the two paths (about 1.1 GiB compute, 1.9 GiB hardware).
        let non_scene = if self.ray_queries {
            1900 * MIB
        } else {
            1100 * MIB
        };
        let available = vram
            .saturating_sub(driver)
            .saturating_sub(non_scene)
            .saturating_sub(self.fill_memory_budget());
        let by_vram = available / 2;
        tier.min(by_vram.max(SCENE_FLOOR))
    }

    /// The memory the fill service that makes the ground on the GPU (#562) may take: a
    /// thirty-second of the card's video memory, or, where that is not known (a GPU that shares
    /// the computer's memory), a sixty-fourth of the free memory, between [`FILL_MEMORY_FLOOR`]
    /// (96 MiB) and [`FILL_MEMORY_CEILING`] (512 MiB).
    pub fn fill_memory_budget(&self) -> u64 {
        self.video_memory
            .map_or(self.memory / 64, |video| video / 32)
            .clamp(FILL_MEMORY_FLOOR, FILL_MEMORY_CEILING)
    }

    /// The memory the ground's tiles (#562) may be kept in: a thirty-second of the free memory,
    /// between [`TILE_CACHE_FLOOR`] (128 MiB) and [`TILE_CACHE_CEILING`] (1 GiB). The trial's
    /// tiles for the ground within 100 m of the Spawn were about 217 MiB, so the low-end
    /// reference (160 MiB) makes some of them again.
    pub fn tile_cache_budget(&self) -> u64 {
        (self.memory / 32).clamp(TILE_CACHE_FLOOR, TILE_CACHE_CEILING)
    }

    /// How many bytes of a memory-mapped world map may stay resident before the pages are given
    /// back to the operating system (#417): a sixteenth of the free memory up to the low-end
    /// reference's and an eighth of what is over it, between [`MAP_PAGES_FLOOR`] (128 MiB) and
    /// [`MAP_PAGES_CEILING`] (4 GiB). The low-end reference (5 GiB free) keeps 320 MiB; a machine
    /// with 15 GiB free or more keeps the whole of a 1.5 GiB map and never gives any of it back:
    /// what is given back is faulted in again a page at a time by every thread that reads it, which
    /// is dear on Windows.
    pub fn map_pages_budget(&self) -> u64 {
        let tight = self.memory.min(Profile::LOW_END.memory);
        let spare = self.memory - tight;
        (tight / MAP_PAGES_SHARE + spare / MAP_PAGES_SPARE_SHARE)
            .clamp(MAP_PAGES_FLOOR, MAP_PAGES_CEILING)
    }

    /// This profile in one line, for the log and the benchmark's notes.
    pub fn describe(&self) -> String {
        format!(
            "{} threads, {:.1} GiB of memory to use, video memory {}, ray queries {}",
            self.threads,
            self.memory as f64 / GIB as f64,
            self.video_memory
                .map_or("not known".to_string(), |v| format!(
                    "{:.1} GiB",
                    v as f64 / GIB as f64
                )),
            if self.ray_queries { "allowed" } else { "off" },
        )
    }
}

/// `low-end` (or `low`) makes the profile [`Profile::LOW_END`], held to what the machine has: the
/// constrained run of the benchmarks, on any machine. Anything else but `auto` or empty is an error
/// that is said once and ignored.
pub const ENV_PROFILE: &str = "BHAYANAK_PROFILE";
/// The most threads to use, whole number: lowers the profile's threads.
pub const ENV_THREADS: &str = "BHAYANAK_THREADS";
/// The most memory to use, in MiB: lowers the profile's memory.
pub const ENV_MEMORY_MIB: &str = "BHAYANAK_MEMORY_MIB";
/// The most video memory to use, in MiB: lowers the profile's video memory.
pub const ENV_VIDEO_MEMORY_MIB: &str = "BHAYANAK_VIDEO_MEMORY_MIB";
/// `0`, `false` or `no`: the renderer is to act as if the adapter had no ray queries (the compute
/// tracer).
pub const ENV_RAY_QUERIES: &str = "BHAYANAK_RAY_QUERIES";

/// The command line's form of the overrides above, for a binary to call first thing with its
/// arguments: `--profile low-end` (or `auto`), `--threads N`, `--memory-mib N`,
/// `--video-memory-mib N` and `--no-ray-queries`, each taken out of `args` wherever it is (so that
/// the argument parser of a subcommand never sees it) and applied with [`constrain`]. Anything that
/// is wrong is an `Err` that says what.
pub fn take_flags(args: Vec<String>) -> Result<Vec<String>, String> {
    let mut limit = Profile {
        threads: usize::MAX,
        memory: u64::MAX,
        video_memory: None,
        ray_queries: true,
    };
    let mut asked = false;
    let mut rest = Vec::with_capacity(args.len());
    let mut args = args.into_iter();
    let number = |flag: &str, value: Option<String>| -> Result<u64, String> {
        value
            .as_deref()
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|&n| n >= 1)
            .ok_or_else(|| format!("{flag} needs a whole number of at least 1"))
    };
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => {
                (flag.to_string(), Some(value.to_string()))
            }
            _ => (arg.clone(), None),
        };
        let mut value = || inline.clone().or_else(|| args.next());
        match flag.as_str() {
            "--profile" => match value().as_deref() {
                Some("low-end" | "low" | "constrained") => {
                    limit = limit.limited_to(Profile::LOW_END);
                    asked = true;
                }
                Some("auto") => {}
                _ => return Err("--profile is `low-end` or `auto`".to_string()),
            },
            "--threads" => {
                limit.threads = limit.threads.min(number("--threads", value())? as usize);
                asked = true;
            }
            "--memory-mib" => {
                limit.memory = limit.memory.min(number("--memory-mib", value())? << 20);
                asked = true;
            }
            "--video-memory-mib" => {
                let bytes = number("--video-memory-mib", value())? << 20;
                limit.video_memory = Some(limit.video_memory.map_or(bytes, |v| v.min(bytes)));
                asked = true;
            }
            "--no-ray-queries" if inline.is_none() => {
                limit.ray_queries = false;
                asked = true;
            }
            _ => rest.push(arg),
        }
    }
    if asked && !constrain(limit) {
        return Err("the machine's profile was read before the flags were applied".to_string());
    }
    Ok(rest)
}

static PROFILE: OnceLock<Profile> = OnceLock::new();
static BASE: OnceLock<Base> = OnceLock::new();
static LIMIT: OnceLock<Profile> = OnceLock::new();

/// The profile without the card, which does not wait for it ([`expect_card`]).
struct Base {
    /// What [`detect`] said.
    found: Profile,
    /// That, held to the flags and the environment.
    held: Profile,
}

fn base() -> &'static Base {
    BASE.get_or_init(|| {
        let found = detect();
        let mut held = found;
        if let Some(limit) = LIMIT.get() {
            held = held.limited_to(*limit);
        }
        Base {
            found,
            held: from_environment(held, |name| std::env::var(name).ok()),
        }
    })
}

impl Profile {
    /// This profile on a card with `video` memory: a limit that was already on the profile (a
    /// flag, the environment, the low end) only lowers it.
    fn with_card(self, video: Option<u64>) -> Profile {
        self.limited_to(Profile {
            threads: usize::MAX,
            memory: u64::MAX,
            video_memory: video,
            ray_queries: true,
        })
    }
}

/// Holds the profile to `limit` for the whole run: the flag form of [`ENV_PROFILE`]. It has to be
/// called before [`profile`] is first read (the first read fixes it); returns whether it took
/// effect.
pub fn constrain(limit: Profile) -> bool {
    LIMIT.set(limit).is_ok() && BASE.get().is_none()
}

/// The machine's profile, read once: what was found, held to the limit [`constrain`] set and to the
/// environment's ([`ENV_PROFILE`] and the rest). Where the card is being read ([`expect_card`]) it
/// waits for that, once.
pub fn profile() -> Profile {
    *PROFILE.get_or_init(|| {
        base()
            .held
            .with_card(card::card().and_then(Card::video_memory))
    })
}

/// What the machine has, as [`profile`] found it before any flag or environment variable held it
/// down (read once, with the profile).
pub fn found() -> Profile {
    Profile {
        video_memory: card::card().and_then(Card::video_memory),
        ..base().found
    }
}

/// Whether [`profile`] is different from the machine: a flag or the environment held something
/// down (threads, memory, video memory or ray queries).
pub fn constrained() -> bool {
    profile() != found()
}

/// Whether [`profile`] has fewer threads or less memory than the machine was found to have: the
/// run is on a smaller machine than this one, which is what a benchmark's gates are not budgeted
/// for. (Turning off ray queries or limiting video memory alone leaves the machine as it is.)
pub fn lowered() -> bool {
    let (profile, found) = (profile(), found());
    profile.threads < found.threads || profile.memory < found.memory
}

/// `found` held to what the environment asks, read through `get` (a function, so that a test does
/// not change the process's environment).
pub fn from_environment(found: Profile, get: impl Fn(&str) -> Option<String>) -> Profile {
    let mut profile = found;
    let bad = |name: &str, value: &str| {
        eprintln!("warning: {name}={value:?} is not understood and is ignored");
    };
    match get(ENV_PROFILE).as_deref().map(str::trim) {
        None | Some("") | Some("auto") => {}
        Some("low-end" | "low" | "constrained") => {
            profile = profile.limited_to(Profile::LOW_END);
        }
        Some(other) => bad(ENV_PROFILE, other),
    }
    if let Some(value) = get(ENV_THREADS) {
        match value.trim().parse::<usize>() {
            Ok(n) if n >= 1 => profile.threads = profile.threads.min(n),
            _ => bad(ENV_THREADS, &value),
        }
    }
    let mib = |name: &str, value: &str| match value.trim().parse::<u64>() {
        Ok(n) if n >= 1 => Some(n << 20),
        _ => {
            bad(name, value);
            None
        }
    };
    if let Some(bytes) = get(ENV_MEMORY_MIB).and_then(|v| mib(ENV_MEMORY_MIB, &v)) {
        profile.memory = profile.memory.min(bytes);
    }
    if let Some(bytes) = get(ENV_VIDEO_MEMORY_MIB).and_then(|v| mib(ENV_VIDEO_MEMORY_MIB, &v)) {
        profile.video_memory = Some(profile.video_memory.map_or(bytes, |v| v.min(bytes)));
    }
    if let Some(value) = get(ENV_RAY_QUERIES) {
        match value.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "no" | "off" => profile.ray_queries = false,
            "1" | "true" | "yes" | "on" => {}
            _ => bad(ENV_RAY_QUERIES, &value),
        }
    }
    profile
}

/// What the machine has, before any override: the processors the process may run on (the standard
/// library's answer, which honours a container's CPU limit and the process's affinity) and the
/// memory that is free. Ray queries are taken as allowed, and the video memory is not known here:
/// it is the card's, handed in by the program that draws ([`expect_card`]).
pub fn detect() -> Profile {
    Profile {
        threads: std::thread::available_parallelism().map_or(1, |n| n.get()),
        memory: available_memory().unwrap_or(Profile::LOW_END.memory),
        video_memory: None,
        ray_queries: true,
    }
}

/// Memory that the process can use, in bytes, if the system says: free physical memory (Windows'
/// `ullAvailPhys`, Linux's `MemAvailable`), less than a container's limit if there is one.
pub fn available_memory() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let meminfo = std::fs::read_to_string("/proc/meminfo").ok()?;
        let free = meminfo_kib(&meminfo, "MemAvailable")? << 10;
        let read = |path: &str| std::fs::read_to_string(path).ok();
        let room = container_room(read, &read("/proc/self/cgroup").unwrap_or_default());
        Some(room.map_or(free, |room| room.min(free)))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            dwMemoryLoad: 0,
            ullTotalPhys: 0,
            ullAvailPhys: 0,
            ullTotalPageFile: 0,
            ullAvailPageFile: 0,
            ullTotalVirtual: 0,
            ullAvailVirtual: 0,
            ullAvailExtendedVirtual: 0,
        };
        // SAFETY: `status` is a valid MEMORYSTATUSEX whose `dwLength` is set, as the call needs.
        let read = unsafe { GlobalMemoryStatusEx(&mut status) };
        (read != 0).then_some(status.ullAvailPhys)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    None
}

/// What is left of a memory limit, from the texts of the limit and of the use, less the page cache
/// that the kernel can take back (`inactive_file` of `memory.stat`, `stat` and `cache_key`: it is
/// counted in the use and is not used memory, so a container that has only read files is not
/// short). cgroup v2's `memory.max` is a number or `max` and v1's `memory.limit_in_bytes` is a
/// number near 2^63 when there is no limit. `None` if there is no limit, or the texts are not
/// numbers.
#[cfg(any(target_os = "linux", test))]
fn cgroup_room(
    limit: Option<&str>,
    used: Option<&str>,
    stat: Option<&str>,
    cache_key: &str,
) -> Option<u64> {
    /// v1 says "no limit" as the largest page-aligned number; nothing has this much memory.
    const NO_LIMIT: u64 = 1 << 60;
    let limit: u64 = limit?.trim().parse().ok().filter(|&l| l < NO_LIMIT)?;
    let used: u64 = used?.trim().parse().ok()?;
    let cache = stat
        .and_then(|text| stat_value(text, cache_key))
        .unwrap_or(0);
    Some(limit.saturating_sub(used.saturating_sub(cache)))
}

/// The number after `key` in the text of a `memory.stat`.
#[cfg(any(target_os = "linux", test))]
fn stat_value(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (name, value) = line.split_once(' ')?;
        (name == key).then(|| value.trim().parse().ok())?
    })
}

/// The directories of `path` and of each ancestor of it, up to the root (`/`), nearest first:
/// `/a/b` is `/a/b`, `/a` and `/`.
#[cfg(any(target_os = "linux", test))]
fn with_ancestors(path: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = path.trim_end_matches('/');
    loop {
        out.push(if at.is_empty() { "/" } else { at }.to_string());
        match at.rfind('/') {
            Some(cut) => at = &at[..cut],
            None => return out,
        }
    }
}

/// The room the cgroups of the process leave it: the least, over the process's own cgroup and each
/// of its ancestors up to the root, of each one's limit less its use, in either version of cgroups
/// (a limit may be on any of them: a container's is on the group the container's runtime made, and
/// the process may be in a group below it). `proc_cgroup` is the text of `/proc/self/cgroup` and
/// `read` reads a file. `None` if no group has a limit. A directory that is not there is skipped
/// (inside a container the namespace's root is `/`, and the paths of the host are not visible).
#[cfg(any(target_os = "linux", test))]
fn container_room(read: impl Fn(&str) -> Option<String>, proc_cgroup: &str) -> Option<u64> {
    let mut rooms = Vec::new();
    for line in proc_cgroup.lines() {
        let mut parts = line.splitn(3, ':');
        let (_id, controllers, path) = (parts.next(), parts.next()?, parts.next()?);
        // v2 is `0::/path`; v1 has a line for each set of controllers, and ours has `memory`.
        let (root, limit, used, cache_key) = if controllers.is_empty() {
            (
                "/sys/fs/cgroup",
                "memory.max",
                "memory.current",
                "inactive_file",
            )
        } else if controllers.split(',').any(|c| c == "memory") {
            (
                "/sys/fs/cgroup/memory",
                "memory.limit_in_bytes",
                "memory.usage_in_bytes",
                "total_inactive_file",
            )
        } else {
            continue;
        };
        for dir in with_ancestors(path) {
            let file = |name: &str| read(&format!("{root}{}/{name}", dir.trim_end_matches('/')));
            rooms.extend(cgroup_room(
                file(limit).as_deref(),
                file(used).as_deref(),
                file("memory.stat").as_deref(),
                cache_key,
            ));
        }
    }
    rooms.into_iter().min()
}

/// The kibibytes of `key` in the text of `/proc/meminfo`.
#[cfg(any(target_os = "linux", test))]
fn meminfo_kib(text: &str, key: &str) -> Option<u64> {
    text.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix(':'))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// What [`pin_to_profile`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pinning {
    /// The profile has all the machine's processors, or the system has no way to hold a process
    /// to some (neither is a failure).
    NotNeeded,
    /// The process, with the threads it has and will make, runs on these logical processors only
    /// (on Linux but for a thread that sets its own mask, as Mesa's shader cache does).
    Pinned(Vec<usize>),
    /// The system refused or could not say which processors the process may use: the process runs
    /// as before, on all of them, with [`threads`] threads of work.
    Failed(String),
}

impl Pinning {
    /// The mask in one line for the log and the report: `cpus 0,1,2,3`, `not pinned` or what failed.
    pub fn describe(&self) -> String {
        match self {
            Pinning::NotNeeded => "not pinned".to_string(),
            Pinning::Pinned(cpus) => format!(
                "pinned to cpus {}",
                cpus.iter()
                    .map(usize::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            Pinning::Failed(why) => format!("pinning failed ({why}); not pinned"),
        }
    }
}

/// The logical processors to hold a process to for `wanted` threads: the first `wanted` of the
/// `allowed` ones, in order (the processors the process may already use, which a container or an
/// earlier mask may have cut down). None if it has no more than `wanted` of them: there is nothing
/// to cut. The first of them are the nearest to each other on the machines that number a core's
/// hardware threads together, so on one with SMT `wanted` threads may be fewer cores than that:
/// the harder way to be a small machine, and not the easier.
pub fn cpus_for(allowed: &[usize], wanted: usize) -> Option<Vec<usize>> {
    (wanted >= 1 && allowed.len() > wanted).then(|| allowed[..wanted].to_vec())
}

/// Holds the process to [`threads`] logical processors when the profile has fewer than the machine
/// ([`constrained`]), so that the threads of it (the frame thread, the scene thread, the
/// simulation, the driver's and the system's helpers) compete for them, as they would on a machine
/// that small, and not only the threads that [`threads`] counts (#264). Call it first thing in
/// `main`, after [`take_flags`], before any thread is made: threads inherit the mask (on Linux the
/// ones already there are held too). It cannot raise what the process may use.
///
/// **On Windows the process's mask binds every thread. On Linux a thread can set its own mask, and
/// one does: Mesa's shader disk-cache thread (`client:disk$0`) resets its affinity, so it runs on
/// any processor and escapes the pin** (it is a thread of little work). The threads the game
/// makes stay on the processors.
pub fn pin_to_profile() -> Pinning {
    PINNING
        .get_or_init(|| {
            // Not `constrained`, which waits for the card: pinning comes before the card is read.
            let base = base();
            if base.held != base.found {
                pin(threads())
            } else {
                Pinning::NotNeeded
            }
        })
        .clone()
}

static PINNING: OnceLock<Pinning> = OnceLock::new();

/// What [`pin_to_profile`] did (it has not been called: [`Pinning::NotNeeded`]), for the report.
pub fn pinning() -> Pinning {
    PINNING.get().cloned().unwrap_or(Pinning::NotNeeded)
}

#[cfg(target_os = "linux")]
fn pin(wanted: usize) -> Pinning {
    // `sched_setaffinity(0)` is the calling thread's, and the threads made later inherit it: the
    // ones that are already there are held one by one.
    let mut tasks: Vec<i32> = std::fs::read_dir("/proc/self/task")
        .map(|dir| {
            dir.filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    tasks.push(0);
    pin_tasks(wanted, &tasks)
}

/// [`pin`] on the Linux threads `tasks` (0 is the caller).
#[cfg(target_os = "linux")]
fn pin_tasks(wanted: usize, tasks: &[i32]) -> Pinning {
    // SAFETY: `cpu_set_t` is plain data, and the calls are given the set's size.
    unsafe {
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        if libc::sched_getaffinity(0, size_of::<libc::cpu_set_t>(), &mut set) != 0 {
            return Pinning::Failed(std::io::Error::last_os_error().to_string());
        }
        let allowed: Vec<usize> = (0..libc::CPU_SETSIZE as usize)
            .filter(|&cpu| libc::CPU_ISSET(cpu, &set))
            .collect();
        let Some(chosen) = cpus_for(&allowed, wanted) else {
            return Pinning::NotNeeded;
        };
        let mut mask: libc::cpu_set_t = std::mem::zeroed();
        for &cpu in &chosen {
            libc::CPU_SET(cpu, &mut mask);
        }
        let mut failed = None;
        for &tid in tasks {
            if libc::sched_setaffinity(tid, size_of::<libc::cpu_set_t>(), &mask) != 0 {
                failed.get_or_insert(std::io::Error::last_os_error().to_string());
            }
        }
        match failed {
            Some(why) => Pinning::Failed(why),
            None => Pinning::Pinned(chosen),
        }
    }
}

#[cfg(windows)]
fn pin(wanted: usize) -> Pinning {
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetProcessAffinityMask, SetProcessAffinityMask,
    };
    // SAFETY: the pseudo-handle of the current process is valid for these calls, and the masks are
    // plain integers the calls write to.
    unsafe {
        let process = GetCurrentProcess();
        let (mut mine, mut system) = (0usize, 0usize);
        if GetProcessAffinityMask(process, &mut mine, &mut system) == 0 {
            return Pinning::Failed(std::io::Error::last_os_error().to_string());
        }
        let allowed: Vec<usize> = (0..usize::BITS as usize)
            .filter(|&cpu| mine >> cpu & 1 == 1)
            .collect();
        let Some(chosen) = cpus_for(&allowed, wanted) else {
            return Pinning::NotNeeded;
        };
        let mask = chosen.iter().fold(0usize, |mask, &cpu| mask | 1 << cpu);
        if SetProcessAffinityMask(process, mask) == 0 {
            return Pinning::Failed(std::io::Error::last_os_error().to_string());
        }
        Pinning::Pinned(chosen)
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
fn pin(_wanted: usize) -> Pinning {
    Pinning::NotNeeded
}

/// The cores [`with_cores`] says the machine has (0: the machine's own), for every thread.
static CORES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Runs `f` as if the machine had `cores` threads: [`threads`], [`bulk_threads`] and
/// [`loader_workers`] answer for `cores` (the machine's own if that is fewer) on every thread,
/// the scene thread and the loader's included, while `f` runs. It is for the tests that show that
/// the same work gives the same result at 1, 4 and all threads (ADR 0003) through code that reads
/// the machine itself. Callers are one at a time. A test in the same process that reads the
/// machine meanwhile sees the smaller one, which only slows it: nothing here changes a result.
pub fn with_cores<R>(cores: usize, f: impl FnOnce() -> R) -> R {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _only = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    CORES.store(cores.max(1), Ordering::SeqCst);
    // Put back even if `f` panics.
    struct Restore;
    impl Drop for Restore {
        fn drop(&mut self) {
            CORES.store(0, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let _restore = Restore;
    f()
}

/// `counts` in their order, each one once. A test that does the same work at 1, 4 and all of the
/// threads (ADR 0003) goes through it, so that a machine of 4 does the work at 4 once.
pub fn thread_counts<const N: usize>(counts: [usize; N]) -> impl Iterator<Item = usize> {
    (0..N)
        .filter(move |&i| !counts[..i].contains(&counts[i]))
        .map(move |i| counts[i])
}

/// The profile's threads, without waiting for the card ([`expect_card`]): they do not depend on
/// it, and the loading that they do goes on while it is read.
pub(crate) fn own_threads() -> usize {
    base().held.threads
}

/// Threads of the machine (see [`Profile::threads`]), at least one.
pub fn threads() -> usize {
    let own = own_threads().max(1);
    match CORES.load(std::sync::atomic::Ordering::Relaxed) {
        0 => own,
        cores => cores.min(own),
    }
}

/// Threads for bulk work that a thread of the game waits on (the scene thread's selection of the
/// scene, the generation of the ring, the Guard and the world map at load): all but one, so that
/// the frame thread always has a core. At least one.
pub fn bulk_threads() -> usize {
    bulk_threads_for(threads())
}

/// [`bulk_threads`] of a machine of `cores` threads.
pub fn bulk_threads_for(cores: usize) -> usize {
    cores.saturating_sub(1).max(1)
}

/// Workers of the loader, which runs all the time: two fewer than the machine's threads, so that
/// the simulation and the frame thread always have one each, and at least one.
pub fn loader_workers() -> usize {
    loader_workers_for(threads())
}

/// [`loader_workers`] of a machine of `cores` threads.
pub fn loader_workers_for(cores: usize) -> usize {
    cores.saturating_sub(2).max(1)
}

/// How many [`Loading`]s there are.
static LOADS: AtomicUsize = AtomicUsize::new(0);

/// Until it is dropped, the pool's workers run at the ordinary priority (see [`loading`]).
#[must_use]
pub struct Loading(());

/// Says that a load has begun, for which the player waits: there is no frame to keep out of the way
/// of, so the pool's workers are not to run below the rest of the machine (#417). They look at this
/// before each piece. On Linux a thread that has been lowered cannot be raised again, so there it
/// holds for the workers' first load only.
pub fn loading() -> Loading {
    LOADS.fetch_add(1, Ordering::Relaxed);
    Loading(())
}

/// Whether something is [`loading`].
fn is_loading() -> bool {
    LOADS.load(Ordering::Relaxed) > 0
}

impl Drop for Loading {
    fn drop(&mut self) {
        LOADS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// `f` of each piece number in `0..pieces`, on up to `threads` threads, in piece order. The
/// threads take the next number as they finish one, so the pieces that are slow do not leave the
/// rest of the threads waiting at the end of a fixed share. `f` of a number is what is in the
/// result at that number, whichever thread ran it.
pub fn par_pieces<R: Send>(pieces: usize, threads: usize, f: impl Fn(usize) -> R + Sync) -> Vec<R> {
    par_pieces_impl(pieces, threads, false, f)
}

fn par_pieces_impl<R: Send>(
    pieces: usize,
    threads: usize,
    preferred: bool,
    f: impl Fn(usize) -> R + Sync,
) -> Vec<R> {
    if pieces == 0 {
        return Vec::new();
    }
    let threads = threads.clamp(1, pieces);
    if threads == 1 {
        return (0..pieces).map(f).collect();
    }
    /// The slots of a call's results. Each piece number is claimed once, so one thread writes
    /// each slot; the caller reads them only after every piece is done.
    struct Slots<R>(Vec<UnsafeCell<Option<R>>>);
    // SAFETY: the slots are disjoint and written once each; all writes happen before the caller
    // reads, through the job's done counter and condvar.
    unsafe impl<R: Send> Sync for Slots<R> {}
    impl<R> Slots<R> {
        fn set(&self, piece: usize, result: R) {
            // SAFETY: this piece's slot is touched by no other thread.
            unsafe {
                *self.0[piece].get() = Some(result);
            }
        }
    }
    let slots = Slots((0..pieces).map(|_| UnsafeCell::new(None)).collect());
    pool::run(pieces, threads, preferred, |piece| {
        let result = f(piece);
        slots.set(piece, result);
    });
    slots
        .0
        .into_iter()
        .map(|cell| cell.into_inner().expect("every piece has a result"))
        .collect()
}

/// Folds the pieces `0..pieces` into `threads` accumulators: each is made with `init` and a
/// participant takes any free accumulator for a piece. **Which pieces are in which accumulator is
/// not fixed**, so combine them only with an operation that is exact in any order and grouping (a
/// sum of integers, a least, a greatest), never a sum of floats, and use [`par_pieces`] when the
/// result of each piece has to be kept apart.
pub fn par_fold<A: Send>(
    pieces: usize,
    threads: usize,
    init: impl Fn() -> A + Sync,
    fold: impl Fn(&mut A, usize) + Sync,
) -> Vec<A> {
    let threads = threads.clamp(1, pieces.max(1));
    if threads == 1 {
        let mut acc = init();
        for piece in 0..pieces {
            fold(&mut acc, piece);
        }
        return vec![acc];
    }
    let accs: Vec<Mutex<A>> = (0..threads).map(|_| Mutex::new(init())).collect();
    pool::run(pieces, threads, false, |piece| {
        let mut first = piece % threads;
        loop {
            for offset in 0..threads {
                let index = (first + offset) % threads;
                match accs[index].try_lock() {
                    Ok(mut acc) => {
                        fold(&mut acc, piece);
                        return;
                    }
                    Err(TryLockError::Poisoned(poisoned)) => {
                        let mut acc = poisoned.into_inner();
                        fold(&mut acc, piece);
                        return;
                    }
                    Err(TryLockError::WouldBlock) => {}
                }
            }
            first = (first + 1) % threads;
            std::thread::yield_now();
        }
    });
    accs.into_iter()
        .map(|m| m.into_inner().unwrap_or_else(|e| e.into_inner()))
        .collect()
}

/// The ranges of `0..len` in pieces of `piece` items, the last one shorter: what a fixed piece size
/// makes of a length.
pub fn ranges(len: usize, piece: usize) -> impl Iterator<Item = Range<usize>> {
    let piece = piece.max(1);
    (0..len.div_ceil(piece)).map(move |n| n * piece..((n + 1) * piece).min(len))
}

/// `f` of each of `items`, in order, on up to `threads` threads, in pieces of `piece` items.
pub fn par_map<T: Sync, R: Send>(
    items: &[T],
    piece: usize,
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    par_map_impl(items, piece, threads, false, f)
}

fn par_map_impl<T: Sync, R: Send>(
    items: &[T],
    piece: usize,
    threads: usize,
    preferred: bool,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let piece = piece.max(1);
    let parts = par_pieces_impl(items.len().div_ceil(piece), threads, preferred, |n| {
        let range = n * piece..((n + 1) * piece).min(items.len());
        items[range].iter().map(&f).collect::<Vec<R>>()
    });
    let mut all = Vec::with_capacity(items.len());
    all.extend(parts.into_iter().flatten());
    all
}

/// [`par_map`] with the caller helping with the pieces at its own priority: it takes pieces as
/// the pool's workers do, so a caller that must not wait for the machine (the frame thread) is
/// not idle, and when the workers are slow to get a core (an oversubscribed machine) it has made
/// the pieces they had not taken by then. The result is that of [`par_map`].
pub fn par_map_joined<T: Sync, R: Send>(
    items: &[T],
    piece: usize,
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    par_map_impl(items, piece, threads, true, f)
}

/// Sets `out[index]` to `f(index)` for every index, on up to `threads` threads, in pieces of
/// `piece` slots. `f` sees only the index, so the result does not depend on the threads.
pub fn par_fill<T: Send>(
    out: &mut [T],
    piece: usize,
    threads: usize,
    f: impl Fn(usize) -> T + Sync,
) {
    par_chunks(out, piece, threads, |from, chunk| {
        for (k, slot) in chunk.iter_mut().enumerate() {
            *slot = f(from + k);
        }
    });
}

/// `f(from, chunk)` for each piece of `piece` slots of `out`, starting at index `from`, on up to
/// `threads` threads. The pieces are disjoint, so each is written by one thread.
pub fn par_chunks<T: Send>(
    out: &mut [T],
    piece: usize,
    threads: usize,
    f: impl Fn(usize, &mut [T]) + Sync,
) {
    let piece = piece.max(1);
    let pieces = out.len().div_ceil(piece);
    let threads = threads.clamp(1, pieces.max(1));
    if threads == 1 {
        for (n, chunk) in out.chunks_mut(piece).enumerate() {
            f(n * piece, chunk);
        }
        return;
    }
    // The pieces are handed out in order, a lock a piece: one chunk a pool piece, so a worker
    // yields between chunks as it would between any pieces.
    let chunks = Mutex::new(out.chunks_mut(piece).enumerate());
    pool::run(pieces, threads, false, |_| {
        let next = chunks.lock().unwrap_or_else(|e| e.into_inner()).next();
        if let Some((n, chunk)) = next {
            f(n * piece, chunk);
        }
    });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tile_cache_tests {
    use super::*;

    #[test]
    fn the_tile_cache_is_sized_from_the_memory_between_a_floor_and_a_ceiling() {
        let with = |memory| Profile {
            memory,
            ..Profile::LOW_END
        };
        assert_eq!(with(GIB).tile_cache_budget(), TILE_CACHE_FLOOR);
        assert_eq!(Profile::LOW_END.tile_cache_budget(), 160 * MIB);
        assert_eq!(with(64 * GIB).tile_cache_budget(), TILE_CACHE_CEILING);
    }
}
