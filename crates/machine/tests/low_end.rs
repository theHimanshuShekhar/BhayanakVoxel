//! The low-end profile's pool is sized from the constrained profile: 3 workers on 4 threads (#359).

use std::process::Command;

#[test]
fn the_low_end_profile_gets_a_pool_of_three_workers_in_a_subprocess() {
    let exe = std::env::current_exe().expect("the test binary's path");
    let output = Command::new(exe)
        .args(["--exact", "low_end_pool_child", "--nocapture"])
        .env("BHAYANAK_PROFILE", "low-end")
        .env("BHAYANAK_POOL_CHILD", "1")
        .output()
        .expect("run the low-end child");
    assert!(
        output.status.success(),
        "low-end child failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn low_end_pool_child() {
    if std::env::var("BHAYANAK_POOL_CHILD").ok().as_deref() != Some("1") {
        return; // only run when the parent invokes this test with the low-end profile
    }
    let found = machine::found().threads;
    let expected = found.min(4);
    let profile = machine::profile();
    assert_eq!(profile.threads, expected, "the low-end profile caps at 4");
    assert!(profile.is_low_end());
    assert_eq!(
        profile.threads.saturating_sub(1),
        expected.saturating_sub(1)
    );

    #[cfg(target_os = "linux")]
    let tasks_before = {
        let mut ids: Vec<i32> = std::fs::read_dir("/proc/self/task")
            .expect("Linux exposes the process's tasks")
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .collect();
        ids.sort_unstable();
        ids
    };

    // With `profile.threads` pieces asking for that many threads, the caller and all its workers
    // take a piece; each waits until every participant has one.
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};
    let pieces = profile.threads.max(1);
    let seen = Mutex::new(HashSet::<ThreadId>::new());
    let timed_out = std::sync::atomic::AtomicBool::new(false);
    let got = machine::par_pieces(pieces, pieces, |piece| {
        seen.lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(std::thread::current().id());
        let until = Instant::now() + Duration::from_secs(2);
        while seen.lock().unwrap_or_else(|e| e.into_inner()).len() < pieces
            && Instant::now() < until
        {
            std::thread::yield_now();
        }
        if seen.lock().unwrap_or_else(|e| e.into_inner()).len() < pieces {
            timed_out.store(true, std::sync::atomic::Ordering::Release);
        }
        piece
    });
    assert_eq!(got, (0..pieces).collect::<Vec<_>>());
    assert!(
        !timed_out.load(std::sync::atomic::Ordering::Acquire),
        "not all {} pool threads took a piece",
        profile.threads
    );

    #[cfg(target_os = "linux")]
    {
        let mut tasks_after: Vec<i32> = std::fs::read_dir("/proc/self/task")
            .expect("Linux exposes the process's tasks")
            .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
            .collect();
        tasks_after.sort_unstable();
        let started = tasks_after
            .iter()
            .filter(|id| !tasks_before.contains(id))
            .count();
        assert_eq!(
            started,
            expected.saturating_sub(1),
            "the low-end pool should have {} workers",
            expected.saturating_sub(1)
        );
    }
}
