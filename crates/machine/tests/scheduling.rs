//! A long bulk job yields its pool workers to a newer per-tick call (#359).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

#[test]
fn a_short_call_gets_workers_while_a_long_bulk_call_is_running() {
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
