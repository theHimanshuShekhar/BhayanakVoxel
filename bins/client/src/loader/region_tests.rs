//! Region jobs (#768): the same ground as a job for each family, and what a maker besides the CPU
//! may do: be slow, answer out of order, answer only in part, refuse, or be lost.

use std::collections::{BTreeMap, BTreeSet};

use brick_store::{MakerPoll, Material, RegionDone};

use super::*;

/// Ground up to sea level, with a different Material in each of some bricks, so that a family made
/// wrongly shows.
#[derive(Debug)]
struct Hills;

impl BrickSource for Hills {
    fn brick(&self, _: usize, coord: BrickCoord) -> Brick {
        if coord.0[1] < 0 {
            let [x, y, z] = coord.0;
            Brick::solid(Material(1 + (x + 2 * y + 4 * z).rem_euclid(5) as u16))
        } else {
            Brick::AIR
        }
    }
    fn solid_below(&self, _: usize, coord: BrickCoord) -> bool {
        coord.0[1] < 0
    }
}

fn bands() -> Bands {
    Bands::with_d0(64.0)
}

/// Families about the origin, at the levels of bricks asked for 3 and 9: the second is of a coarse
/// region, which the CPU makes a family at a time.
fn keys() -> Vec<Key> {
    let cube = |level: usize, half: i32| {
        (-half..half).flat_map(move |x| {
            (-half..half)
                .flat_map(move |y| (-half..half).map(move |z| (level, BrickCoord([x, y, z]))))
        })
    };
    cube(3, 4).chain(cube(9, 1)).collect()
}

/// What a maker is to do.
#[derive(Clone, Copy, Debug, Default)]
struct Manners {
    /// Polls that answer "not yet" before each answer.
    slow: usize,
    /// Answers the newest ask first.
    newest_first: bool,
    /// Leaves the last family out of each answer.
    partial: bool,
    /// Refuses every `n`th ask.
    refuses: Option<u64>,
    /// Is gone after this many answers.
    lost_after: Option<usize>,
    /// Answers nothing until the test lets it.
    held: bool,
}

#[derive(Debug, Default)]
struct Seen {
    asked: Vec<RegionAsk>,
    cancelled: Vec<u64>,
    answered: usize,
    let_go: bool,
}

#[derive(Debug)]
struct Fake {
    manners: Manners,
    wanted: usize,
    waiting: VecDeque<RegionAsk>,
    polls: usize,
    seen: Arc<Mutex<Seen>>,
}

impl RegionMaker for Fake {
    fn wanted_in_flight(&self) -> usize {
        self.wanted
    }

    fn ask(&mut self, batch: Vec<RegionAsk>) {
        self.seen
            .lock()
            .unwrap()
            .asked
            .extend(batch.iter().cloned());
        self.waiting.extend(batch);
    }

    fn cancel(&mut self, ids: &[u64]) {
        self.seen.lock().unwrap().cancelled.extend(ids);
        self.waiting.retain(|ask| !ids.contains(&ask.id));
    }

    fn poll(&mut self) -> MakerPoll {
        let mut seen = self.seen.lock().unwrap();
        if Some(seen.answered) == self.manners.lost_after {
            return MakerPoll::Gone;
        }
        if (self.manners.held && !seen.let_go) || self.waiting.is_empty() {
            return MakerPoll::NotYet;
        }
        if self.polls < self.manners.slow {
            self.polls += 1;
            return MakerPoll::NotYet;
        }
        self.polls = 0;
        let ask = if self.manners.newest_first {
            self.waiting.pop_back()
        } else {
            self.waiting.pop_front()
        }
        .expect("one waits");
        seen.answered += 1;
        if self.manners.refuses.is_some_and(|n| ask.id % n == 0) {
            return MakerPoll::Done(RegionDone {
                id: ask.id,
                families: None,
            });
        }
        let level = ask.region.level + 1;
        let mut families: Vec<Family> = ask
            .families
            .iter()
            .map(|family| Family::make(&Hills, level, family.parent, family.held))
            .collect();
        if self.manners.partial {
            families.pop();
        }
        MakerPoll::Done(RegionDone {
            id: ask.id,
            families: Some(families),
        })
    }
}

/// A stepped loader by region, with a maker of those manners that wants `wanted` in flight.
fn with_maker(manners: Manners, wanted: usize) -> (Loader, Arc<Mutex<Seen>>) {
    let mut loader = by_region();
    let seen = Arc::new(Mutex::new(Seen::default()));
    loader.set_maker(Box::new(Fake {
        manners,
        wanted,
        waiting: VecDeque::new(),
        polls: 0,
        seen: Arc::clone(&seen),
    }));
    (loader, seen)
}

fn by_region() -> Loader {
    let mut loader = Loader::stepped(Arc::new(Hills), [0.0; 3], bands());
    loader.set_region_jobs(true);
    loader
}

/// What came for each key: its bricks.
type Came = BTreeMap<Key, Vec<(BrickCoord, Brick)>>;

/// Takes in what there is: each key must come once, as children or as stale.
fn take(loader: &mut Loader, came: &mut Came, stale: &mut BTreeSet<Key>) {
    for arrival in loader.receive(usize::MAX) {
        match arrival {
            Arrival::Children { key, bricks, .. } => {
                let bricks = bricks.into_iter().map(|(c, b, _)| (c, b)).collect();
                assert!(came.insert(key, bricks).is_none(), "{key:?} came twice");
            }
            Arrival::Stale(key) => assert!(stale.insert(key), "{key:?} was stale twice"),
            _ => unreachable!("only children were asked for"),
        }
    }
}

/// Syncs, works and takes in until nothing is pending.
fn finish(loader: &mut Loader) -> (Came, BTreeSet<Key>) {
    let (mut came, mut stale) = (Came::new(), BTreeSet::new());
    for _ in 0..10_000 {
        if loader.pending() == 0 {
            return (came, stale);
        }
        loader.sync([0.0; 3], bands());
        loader.step(32);
        take(loader, &mut came, &mut stale);
    }
    panic!("{} never came", loader.pending());
}

fn request(loader: &mut Loader, keys: &[Key]) {
    loader.request(&BrickStore::new(), keys.iter().copied(), [0.0; 3]);
}

fn load(mut loader: Loader) -> (Came, Loader) {
    request(&mut loader, &keys());
    let (came, stale) = finish(&mut loader);
    assert!(stale.is_empty());
    assert_eq!(came.len(), keys().len());
    assert_eq!(loader.ahead(), 0);
    (came, loader)
}

/// The ground as a job for each family makes it.
fn expected() -> Came {
    let mut loader = Loader::stepped(Arc::new(Hills), [0.0; 3], bands());
    loader.set_region_jobs(false);
    load(loader).0
}

#[test]
fn region_jobs_make_the_same_ground_as_a_job_for_each_family_at_1_4_and_all_threads() {
    let expected = expected();
    let run = || {
        let (came, loader) = load(by_region());
        let generated = loader.generated();
        (came, generated, loader.region_counts())
    };
    let first = machine::with_cores(1, run);
    assert!(first.0 == expected, "the ground differs");
    // 4 families a side of level 3 round the origin are 8 regions of level 2 and the coarse ones 8.
    assert_eq!(first.2.regions, 16);
    for cores in machine::thread_counts([4, machine::threads()]) {
        assert!(machine::with_cores(cores, run) == first, "{cores} threads");
    }
}

#[test]
fn a_maker_that_is_slow_out_of_order_partial_refusing_or_lost_changes_no_ground() {
    let expected = expected();
    let manners = [
        Manners::default(),
        Manners {
            slow: 3,
            newest_first: true,
            ..Manners::default()
        },
        Manners {
            partial: true,
            ..Manners::default()
        },
        Manners {
            refuses: Some(1),
            ..Manners::default()
        },
        Manners {
            refuses: Some(3),
            slow: 1,
            ..Manners::default()
        },
        Manners {
            lost_after: Some(3),
            ..Manners::default()
        },
    ];
    for manners in manners {
        for wanted in [2, 1000] {
            let (loader, seen) = with_maker(manners, wanted);
            let (came, loader) = load(loader);
            assert!(
                came == expected,
                "{manners:?}, {wanted}: the ground differs"
            );
            let counts = loader.region_counts();
            let seen = seen.lock().unwrap();
            assert!(!seen.asked.is_empty(), "{manners:?}: never asked");
            assert_eq!(counts.lost, u64::from(manners.lost_after.is_some()));
            assert_eq!(counts.refused > 0, manners.refuses.is_some(), "{manners:?}");
            assert_eq!(
                counts.made_outside + counts.refused,
                seen.answered as u64,
                "{manners:?}"
            );
        }
    }
}

#[test]
fn what_an_outside_maker_made_before_an_edit_is_stale_and_asked_for_again() {
    let held = Manners {
        held: true,
        ..Manners::default()
    };
    let (mut loader, seen) = with_maker(held, 1000);
    let keys = keys();
    request(&mut loader, &keys);
    loader.sync([0.0; 3], bands());
    let asked = seen.lock().unwrap().asked.len();
    assert_eq!(asked, 16, "the maker has every region");

    // Under the families at the origin, one of each level.
    loader.edited(&[BrickCoord([0, -1, 0])], 14);
    seen.lock().unwrap().let_go = true;
    let (came, stale) = finish(&mut loader);
    let under = BTreeSet::from([(3, BrickCoord([0, -1, 0])), (9, BrickCoord([0, -1, 0]))]);
    assert_eq!(stale, under);
    assert_eq!(came.len() + stale.len(), keys.len());

    // Asked again, they are made at the new epoch.
    let stale: Vec<Key> = stale.into_iter().collect();
    request(&mut loader, &stale);
    let (again, staler) = finish(&mut loader);
    assert!(staler.is_empty());
    assert_eq!(again.keys().copied().collect::<Vec<_>>(), stale);
    assert!(seen.lock().unwrap().asked.last().unwrap().epoch > 0);
}

/// Eviction: what the scene no longer wants is given up on, in the queue and at the maker.
#[test]
fn what_is_given_up_on_is_cancelled_at_the_maker_and_the_rest_comes() {
    let held = Manners {
        held: true,
        ..Manners::default()
    };
    for wanted in [0, 1000] {
        let (mut loader, seen) = with_maker(held, wanted);
        let keys = keys();
        request(&mut loader, &keys);
        loader.sync([0.0; 3], bands());
        // A whole region of level 2 (4 families a side), and one family of another.
        let gone: Vec<Key> = keys
            .iter()
            .copied()
            .filter(|&(level, coord)| level == 3 && coord.0.iter().all(|&c| c >= 0))
            .chain([(3, BrickCoord([-1, 0, 0]))])
            .collect();
        assert_eq!(gone.len(), 65);
        loader.cancel(gone.iter().copied());
        seen.lock().unwrap().let_go = true;
        let (came, stale) = finish(&mut loader);
        assert!(stale.is_empty());
        assert_eq!(came.len(), keys.len() - gone.len(), "{wanted} in flight");
        assert!(gone.iter().all(|key| !came.contains_key(key)));
        if wanted > 0 {
            assert_eq!(seen.lock().unwrap().cancelled.len(), 1, "one whole region");
        }
    }
}

/// A camera jump with jobs queued: what is no longer wanted comes back as dropped, the rest is
/// made, and nothing stays pending.
#[test]
fn after_a_camera_jump_nothing_stays_pending() {
    for wanted in [0, 4] {
        let (mut loader, _) = with_maker(Manners::default(), wanted);
        request(&mut loader, &keys());
        loader.sync([0.0; 3], bands());
        loader.step(16);
        let far = [1.0e6, 0.0, 0.0];
        let mut arrived = 0;
        for _ in 0..10_000 {
            loader.sync(far, bands());
            loader.step(32);
            arrived += loader.receive(usize::MAX).len();
            if loader.pending() == 0 {
                break;
            }
        }
        assert_eq!(loader.pending(), 0, "{wanted} in flight");
        assert_eq!(arrived, keys().len(), "each key once");
        assert_eq!(loader.ahead(), 0);
    }
}

#[test]
fn a_region_job_handed_over_whole_is_taken_in_at_once_though_more_of_its_region_is_asked_for() {
    let mut loader = by_region();
    // Two jobs of one loading region: it was asked for twice.
    let ask = |x| (3, BrickCoord([x, 0, 0]));
    let (first, second) = ([ask(0), ask(1)], [ask(2)]);
    request(&mut loader, &first);
    request(&mut loader, &second);
    loader.sync([0.0; 3], bands());

    let mut intake = intake::Intake::<u8>::default();
    intake.hold = Duration::from_secs(3600);
    let now = Instant::now();
    loader.step(1);
    for arrival in loader.receive(usize::MAX) {
        let Arrival::Children { key, .. } = arrival else {
            unreachable!("only children were asked for")
        };
        intake.push(key, now);
    }
    let region = intake::region_of(first[0]);
    assert!(loader.waiting_in(region), "the other job is still to come");
    for region in loader.handed_over() {
        intake.handed_over(region);
    }
    let mut out = Vec::new();
    intake.take(
        usize::MAX,
        0,
        |_| Duration::ZERO,
        |region| loader.waiting_in(region),
        |_| (0, false),
        &mut out,
    );
    assert!(intake.is_empty());
    let taken = out.len();
    assert!(taken == first.len() || taken == second.len(), "{taken}");
    assert_eq!(intake.made_ready.whole, 1);
    assert_eq!(intake.made_ready.held, 0);
}

/// No region waits for the maker while a worker is idle (#562): one that never answers holds
/// nothing back.
#[test]
fn idle_workers_take_back_what_the_maker_holds_so_that_a_maker_that_never_answers_delays_nothing() {
    let expected = expected();
    let workers = 4;
    let mut loader = Loader::new(Arc::new(Hills), [0.0; 3], bands(), workers);
    loader.set_region_jobs(true);
    let seen = Arc::new(Mutex::new(Seen::default()));
    loader.set_maker(Box::new(Fake {
        manners: Manners {
            held: true,
            ..Manners::default()
        },
        wanted: 1000,
        waiting: VecDeque::new(),
        polls: 0,
        seen: Arc::clone(&seen),
    }));
    request(&mut loader, &keys());
    loader.sync([0.0; 3], bands());
    // A job stays for each worker, which begins at once; the maker has the rest.
    assert_eq!(seen.lock().unwrap().asked.len(), 16 - workers);

    let (mut came, mut stale) = (Came::new(), BTreeSet::new());
    let began = Instant::now();
    while loader.pending() > 0 {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "{} never came",
            loader.pending()
        );
        std::thread::sleep(Duration::from_millis(1));
        loader.sync([0.0; 3], bands());
        take(&mut loader, &mut came, &mut stale);
    }
    assert!(stale.is_empty());
    assert!(came == expected, "the ground differs");
    let counts = loader.region_counts();
    assert_eq!(counts.made_outside, 0);
    assert_eq!(counts.taken_back, 16 - workers as u64);
    // The maker was told of each, so that it does not go on making them.
    assert_eq!(seen.lock().unwrap().cancelled.len(), 16 - workers);
}

/// Cells of the Guard that wait, with the Guard on all the workers it may have, are no work for an
/// idle worker: it takes back what the maker holds (#562).
#[test]
fn cells_of_the_guard_that_cannot_start_do_not_keep_an_idle_worker_from_taking_back() {
    let workers = 4;
    let mut loader = Loader::new(Arc::new(Hills), [0.0; 3], bands(), workers);
    loader.set_region_jobs(true);
    let seen = Arc::new(Mutex::new(Seen::default()));
    loader.set_maker(Box::new(Fake {
        manners: Manners {
            held: true,
            ..Manners::default()
        },
        wanted: 1000,
        waiting: VecDeque::new(),
        polls: 0,
        seen: Arc::clone(&seen),
    }));
    // As if all but one of the workers were on cells, for the whole test.
    loader.shared.guarding.store(workers - 1, Atomic::Relaxed);
    loader.request_guard(11, 13, [BrickCoord([0, 0, 0])]);
    request(&mut loader, &keys());
    loader.sync([0.0; 3], bands());

    let (mut came, mut stale) = (Came::new(), BTreeSet::new());
    let began = Instant::now();
    while loader.pending() > loader.guard_pending() {
        assert!(
            began.elapsed() < Duration::from_secs(60),
            "{} never came",
            loader.pending() - loader.guard_pending()
        );
        std::thread::sleep(Duration::from_millis(1));
        loader.sync([0.0; 3], bands());
        take(&mut loader, &mut came, &mut stale);
    }
    assert!(came == expected(), "the ground differs");
    assert_eq!(loader.region_counts().taken_back, 16 - workers as u64);
    assert_eq!(loader.guard_pending(), 1, "the cell still waits");
}

/// A maker that is faster than the frame thread has something ready at every take, so what is taken
/// in goes by urgency, whoever made it (#562): the near ground first, whether the workers or the
/// maker made it.
#[test]
fn what_is_taken_in_is_the_most_urgent_whoever_made_it() {
    let bands = Bands::with_d0(4096.0);
    let block = |from: i32| -> Vec<Key> {
        (from..from + 8)
            .flat_map(|x| {
                (-4..4).flat_map(move |y| (-4..4).map(move |z| (3, BrickCoord([x, y, z]))))
            })
            .collect()
    };
    let (near, far) = (block(-4), block(36));
    for near_by_workers in [true, false] {
        let (workers, makers) = if near_by_workers {
            (&near, &far)
        } else {
            (&far, &near)
        };
        let mut loader = Loader::stepped(Arc::new(Hills), [0.0; 3], bands);
        loader.set_region_jobs(true);
        loader.request(&BrickStore::new(), workers.iter().copied(), [0.0; 3]);
        loader.sync([0.0; 3], bands);
        assert_eq!(loader.step(workers.len()), workers.len());
        loader.set_maker(Box::new(Fake {
            manners: Manners::default(),
            wanted: 1000,
            waiting: VecDeque::new(),
            polls: 0,
            seen: Arc::new(Mutex::new(Seen::default())),
        }));
        loader.request(&BrickStore::new(), makers.iter().copied(), [0.0; 3]);
        loader.sync([0.0; 3], bands);

        let arrivals = loader.receive(128);
        let of_near = arrivals
            .iter()
            .filter(|arrival| matches!(arrival, Arrival::Children { key, .. } if key.1.0[0] < 4))
            .count();
        assert_eq!(arrivals.len(), 128);
        // Every eighth may be of the one that has waited longest.
        assert!(
            of_near >= 112,
            "{of_near} of 128 are near, workers near: {near_by_workers}"
        );
    }
}

/// The most urgent first; every eighth take is of the one that has waited longest.
#[test]
fn the_most_urgent_is_taken_first_and_the_oldest_is_not_left_for_ever() {
    let mut made = made::Made::default();
    let sent = |ticket, urgency, ahead| Sent {
        ticket,
        epoch: 0,
        arrival: Arrival::Dropped((3, BrickCoord([0, 0, 0]))),
        stamps: None,
        urgency,
        ahead,
    };
    // One that is not urgent at all, then many that are, each newer than the last.
    made.push(sent(0, u64::MAX, true));
    for ticket in 1..=20 {
        made.push(sent(ticket, 100 - ticket, false));
    }
    assert_eq!(made.outside(), 20);
    let taken: Vec<u64> = (0..8).map(|_| made.pop().unwrap().ticket).collect();
    assert_eq!(taken, [20, 19, 18, 17, 16, 15, 14, 0]);
    assert_eq!(made.outside(), 13);
}

#[test]
fn what_may_wait_of_an_outside_maker_has_a_floor_and_a_ceiling() {
    let low = machine::Profile::LOW_END;
    let big = machine::Profile {
        memory: 1 << 40,
        ..low
    };
    let none = machine::Profile { memory: 0, ..low };
    assert_eq!(made::most_outside(&none), MAX_AHEAD);
    assert_eq!(made::most_outside(&low), MAX_AHEAD);
    assert_eq!(made::most_outside(&big), 8 * MAX_AHEAD);
}

/// A maker is asked for its answers only as fast as they are taken in: what the frame thread has not
/// got to stays counted as the maker's, so that it is asked for no more (#562).
#[test]
fn what_a_maker_has_answered_and_is_not_taken_in_is_bounded() {
    let (mut loader, seen) = with_maker(Manners::default(), 1000);
    // Less than the machine's allowance, so that 512 families pass it.
    let most = 128;
    loader.outside.as_mut().expect("it has a maker").most = most;
    let keys: Vec<Key> = keys()
        .into_iter()
        .filter(|&(level, _)| level == 3)
        .collect();
    request(&mut loader, &keys);
    loader.sync([0.0; 3], bands());
    let first = loader.receive(1).len();
    assert_eq!(first, 1);
    {
        let seen = seen.lock().unwrap();
        assert!(seen.answered < seen.asked.len(), "{}", seen.answered);
    }
    // One region's families (64 here) past the limit at most.
    assert!(
        loader.made.outside() < most + 64,
        "{} wait",
        loader.made.outside()
    );
    let (came, stale) = finish(&mut loader);
    assert!(stale.is_empty());
    assert_eq!(came.len() + first, keys.len());
}

/// What holds an outside maker's builders back: its answers that are not taken in are still
/// regions it has, so it is given no more, however long the loader stays full (#562).
#[test]
fn a_maker_whose_families_are_not_taken_in_is_asked_for_no_more() {
    let wanted = 2;
    let (mut loader, seen) = with_maker(Manners::default(), wanted);
    loader.outside.as_mut().expect("it has a maker").most = 64;
    let keys: Vec<Key> = keys()
        .into_iter()
        .filter(|&(level, _)| level == 3)
        .collect();
    request(&mut loader, &keys);
    let turn = |loader: &mut Loader| {
        loader.sync([0.0; 3], bands());
        assert!(loader.receive(0).is_empty());
        let seen = seen.lock().unwrap();
        (seen.asked.len(), seen.answered)
    };
    for _ in 0..4 {
        turn(&mut loader);
    }
    let settled = turn(&mut loader);
    for _ in 0..20 {
        assert_eq!(turn(&mut loader), settled);
    }
    let (asked, answered) = settled;
    assert_eq!(asked - answered, wanted, "only what it wants to hold");
    let (came, stale) = finish(&mut loader);
    assert!(stale.is_empty());
    assert_eq!(came.len(), keys.len());
}

/// While the camera moves, the near ground is the processor's, a family at a time, and is not
/// asked of the maker (#562). Else a worker takes no more of a region than its share of [`MAX_AHEAD`], on a machine with few
/// workers and with many.
#[test]
fn a_moving_camera_s_near_ground_is_the_processor_s_a_family_at_a_time() {
    for workers in [1, 3, 8, 31, 1024] {
        assert_eq!(families_a_take(true, workers), 1);
    }
    assert!(families_a_take(false, 1) >= 64);
    assert_eq!(families_a_take(false, 8), 64, "a whole region");
    assert_eq!(families_a_take(false, 32), MAX_AHEAD / 32);
    assert_eq!(families_a_take(false, 2 * MAX_AHEAD), 1);

    let camera = [0.01, 0.0, 0.0];
    let near_camera = |(level, coord): Key| near(bands(), brick_distance(camera, level, coord));
    assert!(keys().into_iter().any(near_camera), "some are near");
    let (mut loader, seen) = with_maker(Manners::default(), usize::MAX);
    // The camera moves from one sync to the next.
    loader.sync([0.0; 3], bands());
    request(&mut loader, &keys());
    loader.sync(camera, bands());
    for ask in &seen.lock().unwrap().asked {
        for family in &ask.families {
            let key = (ask.region.level + 1, family.parent);
            assert!(!near_camera(key), "{key:?} was asked of the maker");
        }
    }
    assert_eq!(loader.step(1), 1);
    assert_eq!(loader.ahead(), 1);
    // A jump is not a move: the maker may have the near ground of where it lands.
    let mut jumped = by_region();
    jumped.sync([0.0; 3], bands());
    jumped.sync([1e6, 0.0, 0.0], bands());
    assert!(!jumped.shared.lock().moving());
    let (came, stale) = finish(&mut loader);
    assert!(stale.is_empty());
    assert_eq!(came, expected());
}

/// A region's job is ranked by its most urgent family, and a split takes that family, wherever it
/// is in the list (#562).
#[test]
fn a_split_region_job_gives_the_worker_its_most_urgent_family() {
    let region: Vec<Key> = (keys().into_iter())
        .filter(|&(level, coord)| level == 3 && coord.0.iter().all(|&a| a >= 0))
        .collect();
    assert_eq!(region.len(), 64, "one region");
    let camera = [0.01, 0.0, 0.0];
    let (mut loader, _) = with_maker(Manners::default(), usize::MAX);
    loader.sync([0.0; 3], bands());
    request(&mut loader, &region);
    loader.sync(camera, bands());
    let asked = Instant::now();
    let urgent = *(region.iter())
        .max_by_key(|&&key| loader.urgency(key, camera, asked))
        .expect("it has families");
    {
        let mut state = loader.shared.lock();
        assert!(state.moving());
        let mut job = state.queue.pop().expect("the near region is the CPU's");
        let parts = &mut job.region.as_mut().expect("a region's job").parts;
        assert_eq!(parts.len(), 64);
        let at = parts.iter().position(|part| part.key == urgent);
        let last = parts.remove(at.expect("it is of the region"));
        parts.push(last);
        state.queue.extend([job]);
    }
    assert_eq!(loader.step(1), 1);
    let came = loader.receive(usize::MAX);
    assert!(
        matches!(&came[..], [Arrival::Children { key, .. }] if *key == urgent),
        "not {urgent:?}"
    );
    // A jump ends the move: nothing is at hand where it lands.
    loader.sync([1e6, 0.0, 0.0], bands());
    assert!(!loader.shared.lock().moving());
}
