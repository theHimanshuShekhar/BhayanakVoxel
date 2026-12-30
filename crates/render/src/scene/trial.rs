//! THROWAWAY (#577 trial): where the scene thread's packing time goes.
//!
//! Set `TRIAL_PROF=1` to turn the timers on. Each stage adds its wall time and a count to two
//! atomics. A stage inside another is counted in both, so the stages do not add up: see the table
//! in `docs/research/loading-scene-regions-trial.md`.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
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
}

const STAGES: [&str; 13] = [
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
