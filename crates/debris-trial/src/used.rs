//! The threads that a run really used, by looking at the process while it runs (#695).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_millis(5);
/// The unit of the CPU times in `/proc`, a second, on every Linux that the trial runs on.
const HZ: f64 = 100.0;

/// The field `n` (from the state, which is 0) of a `/proc` stat line.
fn stat(path: &std::path::Path, n: usize) -> Option<String> {
    let s = std::fs::read_to_string(path).ok()?;
    let after = &s[s.rfind(')')? + 2..];
    after.split_whitespace().nth(n).map(str::to_string)
}

fn cpu_seconds() -> f64 {
    let path = std::path::Path::new("/proc/self/stat");
    let ticks = |n| stat(path, n).and_then(|v| v.parse::<f64>().ok());
    (ticks(11).unwrap_or(0.0) + ticks(12).unwrap_or(0.0)) / HZ
}

fn cpus_allowed() -> String {
    std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("Cpus_allowed_list:"))
        .map_or_else(String::new, |l| l.trim().to_string())
}

pub struct Used {
    stop: Arc<AtomicBool>,
    most: Arc<AtomicUsize>,
    watcher: JoinHandle<()>,
    begin: Instant,
}

impl Used {
    pub fn start() -> Used {
        let stop = Arc::new(AtomicBool::new(false));
        let most = Arc::new(AtomicUsize::new(0));
        let (until, seen) = (stop.clone(), most.clone());
        let watcher = std::thread::spawn(move || {
            let own = std::fs::read_link("/proc/thread-self").unwrap_or_default();
            while !until.load(Ordering::Relaxed) {
                let running = std::fs::read_dir("/proc/self/task")
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter(|t| own.file_name() != Some(&t.file_name()))
                    .filter(|t| stat(&t.path().join("stat"), 0).as_deref() == Some("R"))
                    .count();
                seen.fetch_max(running, Ordering::Relaxed);
                std::thread::sleep(EVERY);
            }
        });
        Used {
            stop,
            most,
            watcher,
            begin: Instant::now(),
        }
    }

    pub fn report(self) {
        let wall = self.begin.elapsed().as_secs_f64();
        let cpu = cpu_seconds();
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.watcher.join();
        println!(
            "threads really used: at most {} running at once (looked every {} ms), {:.1} CPUs on average ({cpu:.1} CPU s in {wall:.1} s); limit {}, CPUs allowed {}",
            self.most.load(Ordering::Relaxed),
            EVERY.as_millis(),
            cpu / wall.max(1e-3),
            machine::threads(),
            cpus_allowed(),
        );
    }
}
