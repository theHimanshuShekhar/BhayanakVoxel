//! THROWAWAY (#577 trial): where the scene thread's packing time goes.
//!
//! Set `TRIAL_PROF=1` to turn the timers on. Each stage adds its wall time and a count to two
//! atomics. A stage inside another is counted in both, so the stages do not add up: see the table
//! in `docs/research/loading-scene-regions-trial.md`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

#[derive(Clone, Copy, Debug)]
pub enum Stage {
    /// `Selection::arrived`, all of it.
    Select,
    /// Reading and judging the eight children of a brick that splits (part of `Select`).
    SelectProbe,
    /// Looking again at the bricks beside the children (part of `Select`).
    SelectBeside,
    /// Margins and the queues of nodes to look at later (part of `Select`).
    SelectQueue,
    /// Sorting the changed bricks by region.
    Group,
    /// Asking the selection and the store for each changed brick.
    Read,
    /// Turning a brick into its GPU words.
    Encode,
    /// Comparing with what the region has, before writing.
    Compare,
    /// Writing the region: words, list of entries, mask and table.
    Write,
    /// Copying the region's words to a new run (part of `Write`).
    Run,
    /// Header, region boxes and hardware groups of a patch.
    Patch,
    /// Region path: building blocks on worker threads (wall time).
    Build,
    /// Region path: linking built blocks into the scene.
    Link,
    /// The header's hole boxes and coarsest level (part of `Patch`).
    Header,
    /// The levels' occupied boxes (part of `Patch`).
    Occupy,
    /// Counting the hardware boxes of the groups touched (part of `Patch`).
    Groups,
    /// Putting the arrivals in the store (not part of `Scene`'s work).
    Hold,
    /// Reading the children in `probe_children`.
    ProbeRead,
    /// Classifying an air child.
    ProbeAir,
    /// Checking the six faces of a full child.
    ProbeFaces,
    /// Checking water on a full child.
    ProbeWater,
    /// Checking whether a buried child is sealed.
    ProbeSealed,
}

const STAGES: [&str; 22] = [
    "select",
    "select.probe",
    "select.beside",
    "select.queue",
    "group",
    "read",
    "encode",
    "compare",
    "write",
    "write.run",
    "patch",
    "build",
    "link",
    "patch.header",
    "patch.occupy",
    "patch.groups",
    "hold",
    "probe.read",
    "probe.air",
    "probe.faces",
    "probe.water",
    "probe.sealed",
];

static NANOS: [AtomicU64; STAGES.len()] = [const { AtomicU64::new(0) }; STAGES.len()];
static COUNTS: [AtomicU64; STAGES.len()] = [const { AtomicU64::new(0) }; STAGES.len()];

fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TRIAL_PROF").is_some())
}

/// Adds the time until it is dropped to its stage.
pub struct Timer(Option<(Stage, Instant)>);

pub fn time(stage: Stage) -> Timer {
    Timer(on().then(|| (stage, Instant::now())))
}

impl Drop for Timer {
    fn drop(&mut self) {
        if let Some((stage, began)) = self.0 {
            let nanos = began.elapsed().as_nanos() as u64;
            NANOS[stage as usize].fetch_add(nanos, Ordering::Relaxed);
            COUNTS[stage as usize].fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// What the scene thread did, counted beside the timers.
#[derive(Clone, Copy, Debug)]
pub enum Count {
    /// Regions packed again with something to write.
    RegionWrites,
    /// Regions of those that moved their words to a new run.
    Runs,
    /// Words of bricks the region already had, copied to a new run.
    RunOldWords,
    /// Words of bricks new or changed, put in a new run.
    RunNewWords,
    /// Words written where they were.
    InPlaceWords,
    /// Bytes of the patches handed out.
    PatchBytes,
    /// Separate copies of those patches.
    PatchCopies,
    /// Calls of `Scene::arrive`.
    Arrives,
    /// Parents those calls had.
    Parents,
    /// `nearest_stuck` calls answered from the distance heaps.
    StuckHeap,
    /// `nearest_stuck` calls that took the old path.
    StuckOld,
    /// Distance heaps built.
    StuckBuilds,
}

const COUNTS_NAMES: [&str; 12] = [
    "region writes",
    "runs",
    "run old words",
    "run new words",
    "in-place words",
    "patch bytes",
    "patch copies",
    "arrives",
    "parents",
    "stuck heap",
    "stuck old",
    "stuck builds",
];

static TALLY: [AtomicU64; COUNTS_NAMES.len()] = [const { AtomicU64::new(0) }; COUNTS_NAMES.len()];
/// Most stuck bricks seen in one `nearest_stuck` call.
static STUCK_PEAK: AtomicU64 = AtomicU64::new(0);

pub fn peak_stuck(n: usize) {
    if on() {
        STUCK_PEAK.fetch_max(n as u64, Ordering::Relaxed);
    }
}
/// How many times each region, by level and key, was written.
static WRITTEN: Mutex<BTreeMap<(usize, [i32; 3]), u32>> = Mutex::new(BTreeMap::new());

pub fn count(what: Count, n: u64) {
    if on() {
        TALLY[what as usize].fetch_add(n, Ordering::Relaxed);
    }
}

pub fn wrote_region(level: usize, key: [i32; 3]) {
    if on() {
        count(Count::RegionWrites, 1);
        *WRITTEN
            .lock()
            .expect("no one panicked")
            .entry((level, key))
            .or_default() += 1;
    }
}

/// The counts since the last call, as one line, and empty when off.
pub fn take_counts() -> String {
    if !on() {
        return String::new();
    }
    let written = std::mem::take(&mut *WRITTEN.lock().expect("no one panicked"));
    let mut times: Vec<u32> = written.into_values().collect();
    times.sort_unstable();
    let at = |q: f64| {
        times
            .get(((times.len() as f64 - 1.0) * q).max(0.0) as usize)
            .copied()
            .unwrap_or(0)
    };
    let total: u64 = times.iter().map(|&t| u64::from(t)).sum();
    let mut line = format!(
        "regions {}, writes a region mean {:.1} median {} p90 {} max {}",
        times.len(),
        total as f64 / times.len().max(1) as f64,
        at(0.5),
        at(0.9),
        at(1.0),
    );
    for (i, name) in COUNTS_NAMES.iter().enumerate() {
        line.push_str(&format!(", {name} {}", TALLY[i].swap(0, Ordering::Relaxed)));
    }
    line.push_str(&format!(
        ", stuck peak {}",
        STUCK_PEAK.swap(0, Ordering::Relaxed)
    ));
    line
}

/// Whether the step `name` of the trial's new scene path is off, so that the old code runs:
/// `BVX_SCENE_OLD` is `all`, or a list of steps with commas (`stuck`, `beside`).
pub fn old(name: &str) -> bool {
    static OLD: OnceLock<String> = OnceLock::new();
    let list = OLD.get_or_init(|| std::env::var("BVX_SCENE_OLD").unwrap_or_default());
    list.split(',').any(|step| step == "all" || step == name)
}

/// Whether the trial's first selection change is off: `BVX_SCENE_OLD=answers` (or `all`) keeps
/// the old per-child resident-answer lookups. Cached because it is asked once per probe.
pub fn old_answers() -> bool {
    static OLD: OnceLock<bool> = OnceLock::new();
    *OLD.get_or_init(|| old("answers"))
}

/// Whether a test build checks the distance heaps against a walk of every stuck brick on each
/// call: `BVX_CHECK_STUCK=1`. Off by default so that a test's timings are not the check's.
pub fn check_stuck() -> bool {
    static CHECK: OnceLock<bool> = OnceLock::new();
    *CHECK.get_or_init(|| std::env::var_os("BVX_CHECK_STUCK").is_some())
}

/// Each stage's seconds and count since the last call, as one line, and empty when off.
pub fn take_report() -> String {
    if !on() {
        return String::new();
    }
    STAGES
        .iter()
        .enumerate()
        .map(|(i, name)| {
            let s = NANOS[i].swap(0, Ordering::Relaxed) as f64 / 1e9;
            let n = COUNTS[i].swap(0, Ordering::Relaxed);
            format!("{name} {s:.2} s ({n})")
        })
        .collect::<Vec<_>>()
        .join(", ")
}
