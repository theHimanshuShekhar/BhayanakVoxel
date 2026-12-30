//! A long bulk job yields its pool workers to a newer per-tick call (#359).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// Tests in this binary share the one process-wide pool; run them one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn wait_for(mut ready: impl FnMut() -> bool, seconds: u64, what: &str) -> bool {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !ready() {
        if Instant::now() >= deadline {
            eprintln!("timed out waiting for {what}");
            return false;
        }
        std::thread::yield_now();
    }
    true
}

#[test]
fn a_short_call_gets_workers_while_a_long_bulk_call_is_running() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let threads = machine::profile().threads;
    if threads <= 1 {
        return; // no workers to lend
    }
    // Make the pool before measuring how many participants a call can have.
    let _ = machine::par_pieces(threads, threads, |n| n);
    let expected = threads;

    let first_go = Arc::new(AtomicBool::new(false));
    let release_rest = Arc::new(AtomicBool::new(false));
    let entered = Arc::new(AtomicUsize::new(0));
    let (fg, rr, en) = (
        Arc::clone(&first_go),
        Arc::clone(&release_rest),
        Arc::clone(&entered),
    );
    let long = std::thread::spawn(move || {
        machine::par_pieces(expected + 64, expected, |piece| {
            let n = en.fetch_add(1, Ordering::SeqCst);
            if n < expected {
                while !fg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            } else {
                while !rr.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            }
            piece
        })
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while entered.load(Ordering::Acquire) < expected {
        assert!(
            Instant::now() < deadline,
            "only {} of {expected} participants joined the long call",
            entered.load(Ordering::Acquire)
        );
        std::thread::yield_now();
    }

    let short_running = Arc::new(AtomicBool::new(false));
    let short_ids = Arc::new(Mutex::new(HashSet::<ThreadId>::new()));
    let (sr, ids) = (Arc::clone(&short_running), Arc::clone(&short_ids));
    let short = std::thread::spawn(move || {
        machine::par_pieces(16, 2, |piece| {
            sr.store(true, Ordering::Release);
            let id = std::thread::current().id();
            ids.lock().unwrap_or_else(|e| e.into_inner()).insert(id);
            // Wait for a second thread to take a piece, as a worker should after yielding.
            let until = Instant::now() + Duration::from_secs(2);
            while ids.lock().unwrap_or_else(|e| e.into_inner()).len() < 2 && Instant::now() < until
            {
                std::thread::yield_now();
            }
            (piece, id)
        })
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    while !short_running.load(Ordering::Acquire) {
        assert!(Instant::now() < deadline, "the short call never started");
        std::thread::yield_now();
    }
    // Let the long job's current pieces finish; with the fix the workers see the newer short job.
    first_go.store(true, Ordering::Release);
    let short_got = short.join().expect("the short call did not panic");
    assert_eq!(
        short_got
            .iter()
            .map(|&(piece, _)| piece)
            .collect::<Vec<_>>(),
        (0..16).collect::<Vec<_>>()
    );
    let ids = short_ids.lock().unwrap_or_else(|e| e.into_inner()).clone();
    release_rest.store(true, Ordering::Release);
    let long_got = long.join().expect("the long call did not panic");
    assert_eq!(long_got.to_vec(), (0..expected + 64).collect::<Vec<_>>());
    assert!(
        ids.len() > 1,
        "the short call ran on one thread only: a long bulk job held every worker"
    );
}

#[test]
fn a_newer_bulk_job_does_not_pull_workers_off_a_preferred_tick_call() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let threads = machine::profile().threads;
    if threads <= 1 {
        return;
    }
    let _ = machine::par_pieces(threads, threads, |n| n);
    let first_go = Arc::new(AtomicBool::new(false));
    let second_go = Arc::new(AtomicBool::new(false));
    let release_bulk = Arc::new(AtomicBool::new(false));
    let first_entered = Arc::new(AtomicUsize::new(0));
    let second_entered = Arc::new(AtomicUsize::new(0));
    let bulk_entered = Arc::new(AtomicUsize::new(0));
    let (fg, sg) = (Arc::clone(&first_go), Arc::clone(&second_go));
    let (fe, se) = (Arc::clone(&first_entered), Arc::clone(&second_entered));
    let items: Vec<usize> = (0..threads * 2).collect();
    let tick = std::thread::spawn(move || {
        let items = items.clone();
        machine::par_map_joined(&items, 1, threads, move |&n| {
            if n < threads {
                fe.fetch_add(1, Ordering::SeqCst);
                while !fg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            } else {
                se.fetch_add(1, Ordering::SeqCst);
                while !sg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            }
            n
        })
    });
    assert!(
        wait_for(
            || first_entered.load(Ordering::SeqCst) == threads,
            5,
            "the tick call's first pieces"
        ),
        "the tick call did not take all participants"
    );
    let (rb, be) = (Arc::clone(&release_bulk), Arc::clone(&bulk_entered));
    let bulk = std::thread::spawn(move || {
        machine::par_pieces(threads * 2, threads, move |piece| {
            be.fetch_add(1, Ordering::SeqCst);
            while !rb.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            piece
        })
    });
    assert!(
        wait_for(
            || bulk_entered.load(Ordering::SeqCst) >= 1,
            5,
            "the newer bulk call"
        ),
        "the bulk call never started"
    );
    // Let the tick finish its first pieces: its workers should stay on the preferred tick call
    // rather than move to the newer bulk job.
    first_go.store(true, Ordering::Release);
    let second_done = wait_for(
        || second_entered.load(Ordering::SeqCst) == threads,
        2,
        "the tick call's second pieces on the preferred job",
    );
    let bulk_at_probe = bulk_entered.load(Ordering::SeqCst);
    second_go.store(true, Ordering::Release);
    release_bulk.store(true, Ordering::Release);
    let tick_got = tick.join().expect("the tick call panicked");
    let bulk_got = bulk.join().expect("the bulk call panicked");
    assert_eq!(tick_got, (0..threads * 2).collect::<Vec<_>>());
    assert_eq!(bulk_got, (0..threads * 2).collect::<Vec<_>>());
    assert!(
        second_done,
        "workers left the preferred tick call for a newer bulk job"
    );
    assert_eq!(
        bulk_at_probe, 1,
        "a worker joined the newer bulk job while the preferred tick call had pieces"
    );
}

#[test]
fn a_bulk_worker_does_not_switch_to_an_older_job_when_a_newer_one_is_full() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let threads = machine::profile().threads;
    if threads <= 1 {
        return;
    }
    let _ = machine::par_pieces(threads, threads, |n| n);
    // A: older bulk job, with pieces left for anyone later.
    let a_first_go = Arc::new(AtomicBool::new(false));
    let a_rest_go = Arc::new(AtomicBool::new(false));
    let a_first = Arc::new(AtomicUsize::new(0));
    let a_rest = Arc::new(AtomicUsize::new(0));
    let (afg, arg, af, ar) = (
        Arc::clone(&a_first_go),
        Arc::clone(&a_rest_go),
        Arc::clone(&a_first),
        Arc::clone(&a_rest),
    );
    let a = std::thread::spawn(move || {
        machine::par_pieces(threads * 4, threads, move |piece| {
            if piece < threads {
                af.fetch_add(1, Ordering::SeqCst);
                while !afg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            } else {
                ar.fetch_add(1, Ordering::SeqCst);
                while !arg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            }
            piece
        })
    });
    assert!(
        wait_for(
            || a_first.load(Ordering::SeqCst) == threads,
            5,
            "the older bulk job's first pieces"
        ),
        "the older bulk job did not fill"
    );
    // C: the bulk job the workers yield to next (newer than A).
    let c_first_go = Arc::new(AtomicBool::new(false));
    let c_rest_go = Arc::new(AtomicBool::new(false));
    let c_first = Arc::new(AtomicUsize::new(0));
    let c_rest = Arc::new(AtomicUsize::new(0));
    let (cfg, crg, cf, cr) = (
        Arc::clone(&c_first_go),
        Arc::clone(&c_rest_go),
        Arc::clone(&c_first),
        Arc::clone(&c_rest),
    );
    let c = std::thread::spawn(move || {
        machine::par_pieces(threads * 4, threads, move |piece| {
            if piece < threads {
                cf.fetch_add(1, Ordering::SeqCst);
                while !cfg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            } else {
                cr.fetch_add(1, Ordering::SeqCst);
                while !crg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
            }
            piece
        })
    });
    assert!(
        wait_for(
            || c_first.load(Ordering::SeqCst) >= 1,
            5,
            "the newer bulk job"
        ),
        "the newer bulk job never started"
    );
    // Let A's first pieces finish: its workers move to C, which is newer.
    a_first_go.store(true, Ordering::Release);
    assert!(
        wait_for(
            || c_first.load(Ordering::SeqCst) == threads,
            5,
            "the workers joining the newer bulk job"
        ),
        "the workers did not move from A to the newer C"
    );
    assert_eq!(
        a_rest.load(Ordering::SeqCst),
        1,
        "only A's caller should remain"
    );
    // N: newer than C and full with its one worker slot; its pieces block so it stays full.
    let n_go = Arc::new(AtomicBool::new(false));
    let n_entered = Arc::new(AtomicUsize::new(0));
    let (ng, ne) = (Arc::clone(&n_go), Arc::clone(&n_entered));
    let n = std::thread::spawn(move || {
        machine::par_pieces(4, 2, move |piece| {
            ne.fetch_add(1, Ordering::SeqCst);
            while !ng.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            piece
        })
    });
    assert!(
        wait_for(
            || n_entered.load(Ordering::SeqCst) >= 1,
            5,
            "the full newer job"
        ),
        "the full newer job never started"
    );
    c_first_go.store(true, Ordering::Release);
    // One C worker takes N and fills its slot; the rest must stay on C, not fall back to A.
    let settled = wait_for(
        || a_rest.load(Ordering::SeqCst) > 1 || c_rest.load(Ordering::SeqCst) == threads - 1,
        2,
        "a C worker falling back to the older A job",
    );
    let a_rest_at_probe = a_rest.load(Ordering::SeqCst);
    let c_rest_at_probe = c_rest.load(Ordering::SeqCst);
    n_go.store(true, Ordering::Release);
    c_rest_go.store(true, Ordering::Release);
    a_rest_go.store(true, Ordering::Release);
    let a_got = a.join().expect("A panicked");
    let c_got = c.join().expect("C panicked");
    let n_got = n.join().expect("N panicked");
    assert_eq!(a_got, (0..threads * 4).collect::<Vec<_>>());
    assert_eq!(c_got, (0..threads * 4).collect::<Vec<_>>());
    assert_eq!(n_got, (0..4).collect::<Vec<_>>());
    assert!(
        settled && c_rest_at_probe == threads - 1,
        "workers left C for an older job: {a_rest_at_probe} on A, {c_rest_at_probe} on C"
    );
    assert_eq!(
        a_rest_at_probe, 1,
        "a worker switched from C to the older A job"
    );
}
