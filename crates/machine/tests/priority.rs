//! Pool workers run below the frame thread and above the loader's priority (#359).

#[cfg(target_os = "linux")]
#[test]
fn pool_workers_run_between_the_frame_and_the_loader_priority() {
    use std::collections::HashSet;
    use std::sync::Mutex;
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    if machine::profile().threads <= 1 {
        return; // no pool worker on a one-thread machine
    }
    // SAFETY: reads the calling thread's nice value.
    let caller_nice = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
    let expected_worker_nice = caller_nice.max(10);
    let caller = std::thread::current().id();
    let seen = Mutex::new(HashSet::<ThreadId>::new());
    let pieces = machine::profile().threads;
    let samples: Vec<(bool, i32)> = machine::par_pieces(pieces, pieces, |_| {
        let id = std::thread::current().id();
        seen.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
        // Give another participant, a pool worker, a piece to run too.
        let until = Instant::now() + Duration::from_secs(2);
        while seen.lock().unwrap_or_else(|e| e.into_inner()).len() < 2 && Instant::now() < until {
            std::thread::yield_now();
        }
        // SAFETY: reads the calling thread's nice value.
        let nice = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        (id == caller, nice)
    });
    let workers: Vec<i32> = samples
        .iter()
        .filter(|(mine, _)| !*mine)
        .map(|(_, nice)| *nice)
        .collect();
    assert!(!workers.is_empty(), "a worker took some pieces");
    for nice in workers {
        assert_eq!(
            nice, expected_worker_nice,
            "worker nice {nice}, frame nice {caller_nice}, expected max(frame, 10)"
        );
        assert!(
            nice >= caller_nice && nice <= 19,
            "worker nice {nice}, frame {caller_nice}, loader 19"
        );
    }
}
