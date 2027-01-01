//! A client predicts its character, the server runs it for real, and both end with the same bits,
//! talking only through the loopback: past the ground that is generated at the spawn, on the
//! ground that each of them generates around the character as it goes (the leash moves with it).
//!
//! The two are stepped together, one tick of the client and then one of the server, with the
//! server's replies delivered `lag` ticks late: the sim's time is the inputs, so this is the same
//! run as two threads would make, but the same each time.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use brick_store::{Brick, BrickCoord, BrickSource, BrickStore, VoxelCoord};
use brick_store::{Material, VOXELS_PER_METRE};
use net::{
    Alignment, BodyId, BodyState, Brush, ClientEnd, EditMode, EditOp, Leash, MoveInput,
    RejectReason, ServerEnd, ServerMessage, Shape, loopback,
};
use planet_gen::generate_brick;
use planet_gen::planet::{Planet, PlanetSource, tangents};
use planet_gen::world_map::WorldMap;
use sim::{Ground, Predictor, Server, TICK_RATE_HZ};

const SEED: u64 = 0xB4A7_A9AC;

/// The test Planet (75 m in radius), as bricks, from nothing but the seed: what a store reads
/// where it holds nothing, so that the ground can be generated from it.
#[derive(Debug)]
struct TestPlanet;

impl BrickSource for TestPlanet {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            generate_brick(SEED, coord)
        } else {
            Brick::AIR
        }
    }
}

fn test_planet() -> BrickStore {
    let mut store = BrickStore::new();
    store.set_source(TestPlanet);
    store
}

/// A Planet with a world map as the game has it, but a coarse one, which is quick to make, and
/// without Plants (#205): these tests are about the ground keeping up with a character that runs
/// along it for a kilometre, and a trunk in the way would stop it (the Plants' collision has its
/// own tests: `walk_through`, `Footing`).
fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    // Without the standing Formations (#302): these tests are of the body on a ground that they
    // were fitted to, and the Spawn moves to clear ground with them.
    PLANET
        .get_or_init(|| Planet::without_standing_kinds(WorldMap::for_tests(SEED)).without_plants())
}

fn real_planet() -> BrickStore {
    let mut store = BrickStore::new();
    store.set_source(PlanetSource::new(planet().clone()));
    store
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// What it costs to run a tick, over a run.
#[derive(Default)]
struct Costs(Vec<Duration>);

impl Costs {
    fn mean(&self) -> Duration {
        self.0.iter().sum::<Duration>() / self.0.len().max(1) as u32
    }

    fn p99(&self) -> Duration {
        let mut sorted = self.0.clone();
        sorted.sort();
        sorted[(sorted.len() * 99).div_ceil(100).saturating_sub(1)]
    }

    fn worst(&self) -> Duration {
        self.0.iter().copied().max().unwrap_or_default()
    }

    fn summary(&self, what: &str) -> String {
        format!(
            "{what}: {} ticks, mean {:.3?}, p99 {:.3?}, worst {:.3?}",
            self.0.len(),
            self.mean(),
            self.p99(),
            self.worst()
        )
    }
}

/// A client and a server, stepped together.
struct Pair {
    client: Predictor,
    server: Server,
    link: ClientEnd,
    server_end: ServerEnd,
    /// What the server said on each of the last ticks, which the client has yet to hear.
    in_flight: VecDeque<Vec<ServerMessage>>,
    lag: usize,
    /// Inputs the client has sent.
    sent: u64,
    /// Ticks on which the character had spawned and waited: no input sent.
    waited: u64,
    server_costs: Costs,
    client_costs: Costs,
    /// The most bytes the ground of the client and of the server have taken.
    ground_bytes: (usize, usize),
    /// The most bricks the ground of the client and of the server have generated in one tick: the
    /// work of a tick that is counted, not timed.
    ground_made: (u64, u64),
}

impl Pair {
    fn new(store: impl Fn() -> BrickStore, ground_rate: Option<usize>, lag: usize) -> Self {
        Self::with_stores(store(), store(), ground_rate, lag)
    }

    fn with_stores(
        client: BrickStore,
        server: BrickStore,
        ground_rate: Option<usize>,
        lag: usize,
    ) -> Self {
        let (link, server_end) = loopback();
        let (client, mut server) = (
            Predictor::new(client),
            Server::new(server, [0.0; 3])
                .with_debug_client(0)
                .without_dig_timing(),
        );
        // The rate is of the server's ball: the client makes what its ticks touch.
        if let Some(rate) = ground_rate {
            server = server.with_ground_rate(rate);
        }
        Self {
            client,
            server,
            link,
            server_end,
            in_flight: VecDeque::new(),
            lag,
            sent: 0,
            waited: 0,
            server_costs: Costs::default(),
            client_costs: Costs::default(),
            ground_bytes: (0, 0),
            ground_made: (0, 0),
        }
    }

    /// Lets the speed make the ground up to `ceiling` bricks a tick on each side, instead of what
    /// this machine gives, and makes it on `threads` threads if given.
    fn with_ground_limits(mut self, ceiling: usize, threads: Option<usize>) -> Self {
        self.server = self.server.with_ground_ceiling(ceiling);
        if let Some(threads) = threads {
            self.client = self.client.with_ground_threads(threads);
            self.server = self.server.with_ground_threads(threads);
        }
        self
    }

    fn spawn(&mut self, position: [f64; 3]) {
        self.link.send(self.client.spawn(position)).unwrap();
    }

    /// The client's tick, the server's, and the delivery of what the server said `lag` ticks ago.
    fn tick(&mut self, input: MoveInput) {
        self.client_tick(input);
        self.serve();
    }

    /// The client's tick alone: it sends an input, or waits.
    fn client_tick(&mut self, input: MoveInput) {
        let made = self.client.ground().generated();
        let started = Instant::now();
        let request = self.client.walk(input);
        self.client_costs.0.push(started.elapsed());
        self.ground_made.0 = self
            .ground_made
            .0
            .max(self.client.ground().generated().saturating_sub(made));
        match request {
            Some(request) => {
                self.sent += 1;
                self.link.send(request).unwrap();
            }
            None => self.waited += u64::from(self.sent > 0),
        }
    }

    /// The server's tick, and the delivery of what it said `lag` ticks ago.
    fn serve(&mut self) {
        let made = self.server.ground(0).map_or(0, Ground::generated);
        let started = Instant::now();
        self.server.tick(std::slice::from_ref(&self.server_end));
        self.server_costs.0.push(started.elapsed());
        let made = self
            .server
            .ground(0)
            .map_or(0, |g| g.generated().saturating_sub(made));
        self.ground_made.1 = self.ground_made.1.max(made);
        self.in_flight
            .push_back(std::iter::from_fn(|| self.link.try_recv().ok()).collect());
        while self.in_flight.len() > self.lag {
            for message in self.in_flight.pop_front().into_iter().flatten() {
                self.client.receive(message);
            }
        }
        let server = self.server.ground(0).map_or(0, |g| g.bytes().1);
        self.ground_bytes = (
            self.ground_bytes.0.max(self.client.ground().bytes().1),
            self.ground_bytes.1.max(server),
        );
    }

    /// Runs ticks of `input` until the server has applied `inputs` of them (or `limit` ticks
    /// have gone), then lets the server's last words arrive.
    fn run(&mut self, inputs: u64, limit: u64, mut input: impl FnMut(&Self, u64) -> MoveInput) {
        for i in 0..limit {
            if self.sent >= inputs {
                break;
            }
            let next = input(self, i);
            self.tick(next);
        }
        for _ in 0..=self.lag {
            self.serve();
        }
    }

    /// The client digs `op`, and the server hears of it if `ask`.
    fn dig(&mut self, op: EditOp, ask: bool) {
        let (request, _) = self.client.edit(op);
        if ask {
            self.link.send(request).unwrap();
        }
    }

    fn client_state(&self) -> BodyState {
        *self.client.character().expect("spawned").state()
    }

    fn server_state(&self) -> BodyState {
        *self.server.character(0).expect("spawned").state()
    }

    /// The client's character and the server's are in the same state, to the bit, and the server
    /// never had to say otherwise.
    fn assert_agree(&self) {
        let (client, server) = (self.client_state(), self.server_state());
        assert!(
            server.identical(&client),
            "server {server:?}\nclient {client:?}"
        );
        assert_eq!(
            self.client.body_desyncs(),
            0,
            "the server had to correct it"
        );
    }
}

/// FNV-1a over the bits of the state and the leash.
fn fingerprint(state: &BodyState, leash: Leash) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let words = state
        .position
        .into_iter()
        .chain(state.velocity)
        .chain(leash.centre)
        .chain([leash.radius])
        .map(f64::to_bits)
        .chain([u64::from(state.grounded), u64::from(state.crouching)]);
    for word in words {
        for byte in word.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

/// A scripted walk of legs of 100 inputs, each in another heading across the ground (world
/// directions, which the controller flattens onto the ground at the spawn on the +x axis), running, jumping and
/// crouching at times, and drifting a little to either side. It goes by the number of the input
/// and by nothing the character does, so that it is the same however long the character waited
/// for its ground and whoever has been corrected.
fn script(i: u64) -> MoveInput {
    let heading = [
        [0.0, 1.0, 0.0],
        [0.0, 1.0, 1.0],
        [0.0, 1.0, 0.0],
        [0.0, 1.0, -1.0],
        [0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0],
    ][(i / 100 % 6) as usize];
    MoveInput {
        forward: 1,
        right: [0, 0, 1, 0, -1][(i / 70 % 5) as usize],
        heading,
        jump: i.is_multiple_of(83),
        run: i % 200 > 120,
        crouch: i % 310 > 270,
        ..MoveInput::default()
    }
}

const TICKS: u64 = 600;
const GOLDEN: u64 = 0x07ab_85c4_5475_2b19;
/// Bricks of ground per input, so slow that the character is held at the edge of its leash.
const SLOW: usize = 8;
const GOLDEN_AT_THE_EDGE: u64 = 0x57cb_9e99_302d_73bc;

/// Runs the scripted walk for `inputs` inputs, with the server's replies `lag` ticks late and
/// `batch` inputs reaching the server together, once every `batch` of its ticks, and `rate` new
/// bricks of ground per input if not the usual. Returns where the server ends and its leash, and
/// how close to the edge of it the character got, as a fraction of the leash's radius.
fn scripted_walk(
    inputs: u64,
    lag: usize,
    batch: u64,
    rate: Option<usize>,
) -> (BodyState, Leash, f64) {
    let mut pair = Pair::new(test_planet, rate, lag);
    pair.spawn([1530.0, 0.0, 0.0]);
    // The character waits for its ground and the server's word, and then walks.
    let mut edge: f64 = 0.0;
    for _ in 0..50 * inputs {
        if pair.sent >= inputs {
            break;
        }
        for _ in 0..batch {
            if pair.sent < inputs {
                pair.client_tick(script(pair.sent));
            }
        }
        // The server applies an input a tick (and a burst of a few), so a bunch of `batch` is
        // followed by the ticks that it takes to apply it.
        for _ in 0..batch {
            pair.serve();
        }
        if let Some(leash) = pair.server.character(0).and_then(sim::Character::leash) {
            let from_centre = distance(pair.server_state().position, leash.centre);
            edge = edge.max(from_centre / leash.radius);
        }
    }
    assert_eq!(pair.sent, inputs);
    for _ in 0..=pair.lag {
        pair.serve();
    }
    if batch == 1 && rate.is_none() {
        pair.assert_agree();
    } else {
        // Held at the edge, or with the inputs bunched, the client runs ahead of the leashes it has
        // heard of and is corrected (the server never is): it ends in step all the same.
        assert!(pair.server_state().identical(&pair.client_state()));
    }
    let leash = pair.server.character(0).unwrap().leash();
    (pair.server_state(), leash.expect("leashed"), edge)
}

#[test]
fn golden_the_client_and_the_server_agree_on_every_bit_of_a_walk_past_the_spawn() {
    let (state, leash, _) = scripted_walk(TICKS, 3, 1, None);
    // Pinned, so that CI (Linux and Windows, debug and release) fails if any machine's
    // arithmetic differs: if the controller changes on purpose, replace it with the `actual`.
    let fingerprint = fingerprint(&state, leash);
    assert_eq!(fingerprint, GOLDEN, "actual {fingerprint:#018x}");

    // It really walked: down onto the ground and then 50 m or so along it, in several headings,
    // far past the 8 m of ground that the server makes first (and the 40 m ring that the game's
    // client generates), and the leash went with it.
    let went = distance(state.position, [1530.0, 0.0, 0.0]);
    assert!(went > 30.0 * VOXELS_PER_METRE, "went {went} Voxels");
    let height = distance(state.position, [0.0; 3]);
    assert!(
        (1480.0..1540.0).contains(&height),
        "{height} from the centre"
    );
    assert!(distance(state.position, leash.centre) < leash.radius);
}

#[test]
fn golden_the_client_and_the_server_agree_on_every_bit_of_a_walk_held_at_the_edge_of_the_leash() {
    let (state, leash, edge) = scripted_walk(400, 2, 1, Some(SLOW));
    let fingerprint = fingerprint(&state, leash);
    assert_eq!(
        fingerprint, GOLDEN_AT_THE_EDGE,
        "actual {fingerprint:#018x}"
    );
    // The ground came slower than the character walked, so that it pushed against the wall.
    assert!(edge > 0.9, "got to {edge} of the leash");
}

#[test]
fn what_the_server_does_with_the_inputs_does_not_depend_on_how_late_the_client_hears_of_it() {
    for lag in [0, 11] {
        let (state, leash, _) = scripted_walk(TICKS, lag, 1, None);
        assert_eq!(fingerprint(&state, leash), GOLDEN, "lag {lag}");
    }
}

/// The ground is made once per input the server applies, not once per tick of its own: so with
/// several inputs reaching it together, it holds the character to the same leashes as with
/// one, and the client (which makes its ground once per input too) stays in step.
#[test]
fn the_server_makes_ground_once_per_input_not_once_per_tick() {
    for batch in [3, 8] {
        let (state, leash, _) = scripted_walk(TICKS, 3, batch, None);
        assert_eq!(fingerprint(&state, leash), GOLDEN, "{batch} inputs at once");
        let (state, leash, _) = scripted_walk(400, 2, batch, Some(SLOW));
        assert_eq!(
            fingerprint(&state, leash),
            GOLDEN_AT_THE_EDGE,
            "{batch} inputs at once, held at the edge"
        );
    }
}

/// The real Planet's gentle land around its spawn: where the spawn is, the way ahead along the
/// ground, and the axis of the great circle that goes that way.
fn spawn_and_way() -> ([f64; 3], [f64; 3]) {
    let spawn = planet().spawn();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let (ahead, _) = tangents(up);
    let start = std::array::from_fn(|a| spawn[a] + up[a] * 3.0);
    (start, cross(up, ahead))
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3)
        .map(|k| (a[k] - b[k]) * (a[k] - b[k]))
        .sum::<f64>()
        .sqrt()
}

/// Runs the kilometre from the spawn that the next two tests are about: 7 m/s for 150 s, and a
/// little to spare, the client predicting and the server running it, the ground generated on each
/// side as the character goes. Prints what a tick cost and how far it got.
fn run_a_kilometre() -> (Pair, [f64; 3]) {
    let (start, axis) = spawn_and_way();
    let mut pair = Pair::new(real_planet, None, 2);
    pair.spawn(start);
    let inputs = 150 * u64::from(TICK_RATE_HZ);
    pair.run(inputs, 2 * inputs, |pair, _| MoveInput {
        forward: 1,
        heading: cross(axis, pair.client_state().position),
        run: true,
        ..MoveInput::default()
    });
    eprintln!("{}", pair.server_costs.summary("server tick"));
    eprintln!("{}", pair.client_costs.summary("client tick"));
    eprintln!(
        "ground bytes at the most (client, server): {:?}, of {}",
        pair.ground_bytes,
        Ground::MAX_BYTES
    );
    eprintln!(
        "bricks generated in one tick at the most (client, server): {:?}",
        pair.ground_made
    );
    (pair, start)
}

// What the ground has to do for the character to run on it, counted and not timed, so that this test
// gates on every machine (#193). The ground keeps up (the character never waits for it: #166), it
// does so within the work a tick is allowed (at most `Ground::rate` bricks on the server, and under
// a hundred on the client, which is what makes a tick fit in its time, below) and it takes a bounded memory. That a tick of that work fits in the
// time it has is a wall-clock check, in the next test.
#[test]
fn a_character_runs_a_kilometre_from_the_spawn_without_stopping_while_the_ground_keeps_up() {
    let (pair, start) = run_a_kilometre();
    let went = distance(pair.server_state().position, start);
    eprintln!(
        "went {:.0} m in {} inputs, waited {} ticks",
        went / VOXELS_PER_METRE,
        pair.sent,
        pair.waited
    );
    assert!(
        went >= 1000.0 * VOXELS_PER_METRE,
        "went {} m",
        went / VOXELS_PER_METRE
    );
    // The owner's decision (#166): the character never stops to wait for the ground.
    assert_eq!(pair.waited, 0, "stopped to wait for the ground");
    pair.assert_agree();

    // The client makes what its ticks touch, under a hundred bricks (#544; 74 measured); a tick of the
    // server generates no more bricks than a fill may. The work that a tick's time is spent on is
    // bounded, whatever the machine.
    assert!(
        pair.ground_made.0 < 100,
        "{} bricks in a tick of the client",
        pair.ground_made.0
    );
    let rate = pair.client.ground().rate() as u64;
    assert!(
        pair.ground_made.1 <= rate,
        "bricks generated in a tick (client, server): {:?}, of {rate} at the most",
        pair.ground_made
    );
    // And a tick makes far fewer in the mean (the ground is made once per input): the headroom
    // that the time limit of the next test rests on.
    let made = pair.client.ground().generated();
    eprintln!(
        "bricks generated per input in the mean: {:.1}",
        made as f64 / pair.sent as f64
    );
    assert!(
        made < pair.sent * rate / 2,
        "{made} bricks in {} inputs, of {rate} at the most each",
        pair.sent
    );
    // The ground of each takes a bounded amount of memory (a few MiB walking; never more than
    // `Ground::MAX_BYTES`).
    assert!(pair.ground_bytes.0.max(pair.ground_bytes.1) < Ground::MAX_BYTES);
}

// The controller's tick, held to half of one: 2.1 ms in the mean (release) at 10 cm Voxels. At
// 5 cm the capsule's bounds hold about 7 times the Voxels, which the controller used to ask the
// store for one by one (9 ms of the 13 ms tick); it now asks per brick, skips the air ones and the
// Voxels out of reach, and the tick is the ground's generation (about 4 ms in the mean, and 13 ms
// in the 99th percentile, when the ball is moved and a tick makes the most it may).
//
// This is a wall-clock limit, so it does not gate (#193): a busy runner crossed it (18.6 ms against
// 16.7 on Windows CI, in a PR that did not touch `sim`). It is ignored here, and the
// `real-thread-tests` job runs it (`--ignored`) on Linux and, on `main`, on Windows, where a
// failure is visible and does not fail the workflow. Run it where the machine is quiet:
// `cargo test -p sim --test walk -- --ignored --nocapture a_tick_of_the_kilometre_walk`
#[test]
#[ignore = "wall-clock limits: run by the real-thread-tests job (#193)"]
fn a_tick_of_the_kilometre_walk_stays_within_the_time_it_has_with_the_ground_generated_in_it() {
    let (pair, _) = run_a_kilometre();
    // Each tick, the server's and the client's, stays within the time it has, with the
    // generation of the ground in it. The worst is reported: one slow tick is a machine's
    // doing as much as the code's, so only the mean and the 99th percentile are held to it.
    let tick = Duration::from_secs(1) / TICK_RATE_HZ;
    for costs in [&pair.server_costs, &pair.client_costs] {
        assert!(costs.mean() < tick / 2, "{}", costs.summary("tick"));
        assert!(costs.p99() < tick, "{}", costs.summary("tick"));
    }
}

/// A source that counts the bricks it is asked for.
#[derive(Debug)]
struct Counting(PlanetSource, Arc<AtomicUsize>);

impl BrickSource for Counting {
    fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.brick(level, coord)
    }
}

#[test]
fn nothing_is_generated_for_a_collision_query_only_for_the_ground() {
    let (start, axis) = spawn_and_way();
    let made = Arc::new(AtomicUsize::new(0));
    let store = || {
        let mut store = BrickStore::new();
        store.set_source(Counting(PlanetSource::new(planet().clone()), made.clone()));
        store
    };
    let mut pair = Pair::new(store, None, 0);
    pair.spawn(start);
    // Stands on the ground until all of the server's is there, and goes to and fro once, which
    // makes what the client's ticks touch on the way...
    pair.run(120, 1000, |_, _| MoveInput::default());
    let to_and_fro = |pair: &Pair, i: u64| MoveInput {
        forward: if (i / 10).is_multiple_of(2) { 1 } else { -1 },
        heading: cross(axis, pair.client_state().position),
        ..MoveInput::default()
    };
    pair.run(220, 1000, to_and_fro);
    let ground = made.load(Ordering::SeqCst);
    assert!(ground > 0);
    // ...and then goes on to and fro within it, and nothing is made at all. The legs are 10
    // inputs, 15 Voxels or two bricks: the server's ball is moved when the character is more than
    // 3 bricks from its centre (`ground::RECENTRE`), and a leg of 20 inputs, 30 Voxels, crossed
    // that where the Spawn of generator 9 stands in its brick (it did not at generator 8's:
    // 11 000 bricks made).
    pair.run(520, 1000, to_and_fro);
    assert_eq!(made.load(Ordering::SeqCst), ground);
    pair.assert_agree();
}

/// Walks or runs from the real Planet's Spawn for `inputs` inputs after the first second, with the
/// ground of both sides made on `threads` threads if given. Returns the pair and the bricks that
/// the client made in its worst tick of those after the first second.
fn steady_walk(inputs: u64, run: bool, threads: Option<usize>) -> (Pair, u64) {
    let (start, axis) = spawn_and_way();
    let mut pair = Pair::new(real_planet, None, 2);
    if let Some(threads) = threads {
        pair.client = pair.client.with_ground_threads(threads);
        pair.server = pair.server.with_ground_threads(threads);
    }
    pair.spawn(start);
    let input = move |pair: &Pair, _| MoveInput {
        forward: 1,
        run,
        jump: pair.sent % 60 == 30,
        heading: cross(axis, pair.client_state().position),
        ..MoveInput::default()
    };
    pair.run(60, 1000, input);
    pair.ground_made.0 = 0;
    pair.run(60 + inputs, 2000 + 2 * inputs, input);
    let worst = pair.ground_made.0;
    (pair, worst)
}

#[test]
fn a_tick_of_a_steady_walk_or_run_makes_under_a_hundred_bricks_on_the_client() {
    for run in [false, true] {
        let (pair, worst) = steady_walk(20 * u64::from(TICK_RATE_HZ), run, None);
        eprintln!(
            "run {run}: {} bricks in {} inputs, worst tick {worst}",
            pair.client.ground().generated(),
            pair.sent
        );
        pair.assert_agree();
        assert_eq!(pair.waited, 0, "stopped to wait, running: {run}");
        assert!(worst < 100, "{worst} bricks in a tick, running: {run}");
    }
}

#[test]
fn the_walk_is_the_same_with_the_ground_made_on_1_4_and_all_threads() {
    let walk = |threads| {
        let (pair, _) = steady_walk(5 * u64::from(TICK_RATE_HZ), true, threads);
        pair.assert_agree();
        (pair.client_state(), pair.client.ground().generated())
    };
    let one = walk(Some(1));
    for threads in [Some(4), None] {
        let other = walk(threads);
        assert!(one.0.identical(&other.0), "{threads:?}");
        assert_eq!(one.1, other.1, "{threads:?}");
    }
}

/// The client makes its ground as its ticks find it lacking, and the server holds a ball of it
/// made in advance: that they end in the same bits says that the client's is exact.
#[test]
fn a_fall_and_a_teleport_onto_ground_that_is_not_held_land_exactly_as_on_the_servers() {
    let (start, _) = spawn_and_way();
    let above = |point: [f64; 3], metres: f64| {
        let radius = distance(point, [0.0; 3]);
        point.map(|c| c / radius * (radius + metres * VOXELS_PER_METRE))
    };
    let mut pair = Pair::new(real_planet, None, 2);
    // 40 m up: the fall ends on ground that nothing has asked for.
    pair.spawn(above(start, 40.0));
    pair.run(10 * u64::from(TICK_RATE_HZ), 2000, |_, _| {
        MoveInput::default()
    });
    pair.assert_agree();
    assert!(pair.client_state().grounded, "{:?}", pair.client_state());
    let landed = distance(pair.client_state().position, start);
    assert!(landed < 10.0 * VOXELS_PER_METRE, "{landed} from the Spawn");
    // And put down again, 200 m along the ground, from 5 m up.
    let (there, _) = ground_200_m_away();
    let there = there.0.map(f64::from);
    let made = pair.client.ground().generated();
    pair.spawn(above(there, 5.0));
    let sent = pair.sent;
    pair.run(sent + 5 * u64::from(TICK_RATE_HZ), 2000, |_, _| {
        MoveInput::default()
    });
    pair.assert_agree();
    assert!(pair.client_state().grounded, "{:?}", pair.client_state());
    let landed = distance(pair.client_state().position, there);
    assert!(landed < 10.0 * VOXELS_PER_METRE, "{landed} from the point");
    assert!(
        pair.client.ground().generated() > made,
        "nothing was touched"
    );
}

#[test]
fn with_a_slow_generator_the_character_stops_at_the_edge_of_the_ground_and_never_falls() {
    let (start, axis) = spawn_and_way();
    // Ninety-six bricks per input: about a tenth of what running needs.
    let mut pair = Pair::new(real_planet, Some(96), 2);
    pair.spawn(start);
    let (mut stopped, mut last) = (0, start);
    pair.run(1500, 5000, |pair, _| {
        let character = pair.server.character(0);
        let position = character.map_or(start, |c| c.state().position);
        // It is never out of its leash, nor in the ground.
        if let Some(leash) = character.and_then(sim::Character::leash) {
            assert!(
                distance(position, leash.centre) <= leash.radius,
                "{position:?}"
            );
            assert!(
                planet()
                    .voxel(VoxelCoord(position.map(|c| c.floor() as i32)))
                    .is_none()
            );
            stopped += i32::from(distance(position, last) < 0.01);
        }
        last = position;
        MoveInput {
            forward: 1,
            heading: cross(axis, pair.client_state().position),
            run: true,
            ..MoveInput::default()
        }
    });
    let went = distance(pair.server_state().position, start) / VOXELS_PER_METRE;
    eprintln!(
        "went {went:.0} m in 1500 inputs, stopped on {stopped}, {} desyncs",
        pair.client.body_desyncs()
    );
    // 25 s of running is 175 m; it waited for the ground instead, and got some of the way. (It
    // stopped on 834 inputs at generator 8, on 480 at generator 9 and on 303 at generator 10, the
    // eroded ground (#291), whose ground at the Spawn is another each time (the cause was not
    // traced): 225 is held, the measured less a quarter, and the distance is as before.)
    assert!(stopped > 225, "stopped on {stopped} inputs");
    assert!((10.0..60.0).contains(&went), "went {went} m");
    assert_eq!(
        pair.server_state().position.map(f64::to_bits),
        pair.client_state().position.map(f64::to_bits)
    );
}

/// A Voxel of the real Planet's ground 200 m from its spawn, and the way up there.
fn ground_200_m_away() -> (VoxelCoord, [f64; 3]) {
    let (start, axis) = spawn_and_way();
    let length = start.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = start.map(|c| c / length);
    let ahead = cross(axis, up);
    let point: [f64; 3] = std::array::from_fn(|a| start[a] + ahead[a] * 200.0 * VOXELS_PER_METRE);
    let radius = point.iter().map(|c| c * c).sum::<f64>().sqrt();
    let at = |r: f64| VoxelCoord(point.map(|c| (c / radius * r).round() as i32));
    let surface = (0..8000)
        .map(|d| radius + 1600.0 - f64::from(d) * 0.5)
        .find(|&r| planet().voxel(at(r)).is_some())
        .expect("ground under the point");
    (at(surface), point.map(|c| c / radius))
}

/// Whether the two stores read the same Voxels in the 5 bricks cube around `centre`.
fn read_alike(client: &BrickStore, server: &BrickStore, centre: VoxelCoord) -> bool {
    let first = centre.brick();
    (-2..=2).all(|dx| {
        (-2..=2).all(|dy| {
            (-2..=2).all(|dz| {
                let brick = BrickCoord([first.0[0] + dx, first.0[1] + dy, first.0[2] + dz]);
                (0..512).all(|i| {
                    let v = brick.voxel([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8]);
                    client.voxel_at(0, v) == server.voxel_at(0, v)
                })
            })
        })
    })
}

/// One Edit of each mode and of each shape, on the ground at `centre` and up from it, where `up`
/// is the way up there: they overlap, so that the order they are made in matters.
fn every_kind_of_edit(centre: VoxelCoord, up: [f64; 3]) -> Vec<EditOp> {
    let above = |voxels: f64| {
        VoxelCoord(std::array::from_fn(|a| {
            centre.0[a] + (up[a] * voxels).round() as i32
        }))
    };
    let op = |mode, shape, radius, at, alignment| EditOp {
        body: BodyId::HOME,
        mode,
        brush: Brush { shape, radius },
        centre: at,
        material: Material(35),
        alignment,
        rotation: 0,
    };
    vec![
        op(EditMode::Dig, Shape::Sphere, 10, centre, Alignment::Local),
        op(
            EditMode::Place,
            Shape::Cube,
            6,
            above(7.0),
            Alignment::Local,
        ),
        op(
            EditMode::Smooth,
            Shape::Sphere,
            10,
            centre,
            Alignment::Local,
        ),
        op(
            EditMode::Flatten,
            Shape::Cylinder,
            10,
            above(4.0),
            Alignment::Local,
        ),
        op(
            EditMode::Place,
            Shape::Cylinder,
            5,
            above(2.0),
            Alignment::World,
        ),
        op(EditMode::Dig, Shape::Cube, 4, above(-6.0), Alignment::World),
    ]
}

/// A pair whose character stands on the ground at `centre`, so that Edits there are in reach.
fn standing_at(pair: &mut Pair, centre: VoxelCoord, up: [f64; 3]) {
    let feet: [f64; 3] = std::array::from_fn(|a| f64::from(centre.0[a]) + up[a] * 3.0);
    pair.spawn(feet);
    pair.run(1, 10, |_, _| MoveInput::default());
}

#[test]
fn every_edit_200_m_from_the_spawn_is_the_same_on_the_client_and_the_server_and_so_is_taking_it_back()
 {
    let (centre, up) = ground_200_m_away();
    let mut pair = Pair::new(real_planet, None, 2);
    standing_at(&mut pair, centre, up);
    let pristine = real_planet().content_hash();
    assert!(planet().voxel(centre).is_some(), "there was ground to dig");

    // Made and asked for: the server makes them too, and tells the client, which has no Edit left
    // to settle.
    let edits = every_kind_of_edit(centre, up);
    for &op in &edits {
        pair.dig(op, true);
    }
    assert_eq!(pair.client.pending(), edits.len());
    for _ in 0..6 {
        pair.serve();
    }
    assert_eq!((pair.client.pending(), pair.client.desyncs()), (0, 0));
    let edited = pair.server.store().content_hash();
    assert_ne!(edited, pristine);
    assert_eq!(pair.client.store().content_hash(), edited);
    // What the Edits leave at the centre depends on the ground under their World-aligned shapes
    // (air on the smooth ground this was written on, the Material they place on the eroded ground
    // of #291, air again on the ground of #293's review). The client and the server agree on it,
    // which is the point.
    assert_eq!(
        pair.client.store().voxel_at(0, centre),
        pair.server.store().voxel_at(0, centre)
    );
    assert!(read_alike(
        &pair.client.store(),
        pair.server.store(),
        centre
    ));

    // Made and then turned down by the server, each for a reason that really applies to it: the
    // client takes each back, and the two agree again. Each is sent to the server, which says no.
    let above = |voxels: f64| {
        VoxelCoord(std::array::from_fn(|a| {
            centre.0[a] + (up[a] * voxels).round() as i32
        }))
    };
    let mut op = EditOp {
        body: BodyId::HOME,
        mode: EditMode::Dig,
        brush: Brush {
            shape: Shape::Sphere,
            radius: 10,
        },
        centre,
        material: Material(35),
        alignment: Alignment::Local,
        rotation: 0,
    };
    let refused = [
        // Bigger than 2 m.
        (
            "a Brush over 2 m",
            EditOp {
                brush: Brush {
                    shape: Shape::Sphere,
                    radius: sim::MAX_BRUSH_RADIUS + 1,
                },
                ..op
            },
            RejectReason::BrushTooLarge,
        ),
        (
            "a Material that is not defined",
            EditOp {
                mode: EditMode::Place,
                brush: Brush {
                    shape: Shape::Cube,
                    radius: 6,
                },
                centre: above(7.0),
                material: Material(60_000),
                ..op
            },
            RejectReason::UnknownMaterial,
        ),
        // 10 m up in the air, past the 8 m the character reaches.
        (
            "a Flatten out of reach",
            EditOp {
                mode: EditMode::Flatten,
                brush: Brush {
                    shape: Shape::Cylinder,
                    radius: 10,
                },
                centre: above(200.0),
                ..op
            },
            RejectReason::OutOfReach,
        ),
        // A Smooth is held to 1 m radius, and a Dig to 2 m.
        (
            "a Smooth over 1 m",
            EditOp {
                mode: EditMode::Smooth,
                brush: Brush {
                    shape: Shape::Cube,
                    radius: sim::MAX_SMOOTH_RADIUS + 1,
                },
                ..op
            },
            RejectReason::BrushTooLarge,
        ),
        (
            "a rotation that is not one of the 8",
            EditOp {
                brush: Brush {
                    shape: Shape::Cube,
                    radius: 4,
                },
                rotation: 9,
                ..op
            },
            RejectReason::BadRotation,
        ),
    ];
    let mut had_a_change_to_take_back = 0;
    for (what, op, reason) in refused {
        pair.dig(op, true);
        assert_eq!(pair.client.pending(), 1, "{what}");
        had_a_change_to_take_back += usize::from(pair.client.store().content_hash() != edited);
        // The server's answer, which is the reason that the Edit deserves.
        let mut told = Vec::new();
        for _ in 0..=pair.lag + 1 {
            pair.server.tick(std::slice::from_ref(&pair.server_end));
            while let Ok(message) = pair.link.try_recv() {
                if let ServerMessage::Rejected { reason, .. } = message {
                    told.push(reason);
                }
                pair.client.receive(message);
            }
        }
        assert_eq!(told, [reason], "{what}");
        assert_eq!(pair.client.pending(), 0, "{what}");
        assert_eq!(pair.client.store().content_hash(), edited, "{what}");
        assert_eq!(pair.server.store().content_hash(), edited, "{what}");
        assert!(read_alike(
            &pair.client.store(),
            pair.server.store(),
            centre
        ));
    }
    // Most of them changed something to take back (a Flatten in the air fills a slab).
    assert!(
        had_a_change_to_take_back >= 4,
        "only {had_a_change_to_take_back} had a change to take back"
    );

    // Over the 20 Edits a second: a run of single Voxel digs, all at once, of which the server
    // takes what the allowance has left and turns the rest down as `RateLimited`; the client ends
    // with what the server has, the ones it predicted and was refused taken back.
    let before = pair.server.store().clone();
    let deep: Vec<_> = (0..40).map(|i| above(-30.0 - f64::from(i))).collect();
    op.brush.radius = 0;
    for &at in &deep {
        pair.dig(EditOp { centre: at, ..op }, true);
    }
    assert_eq!(pair.client.pending(), 40);
    let mut limited = 0;
    for _ in 0..=pair.lag + 1 {
        pair.server.tick(std::slice::from_ref(&pair.server_end));
        let heard: Vec<_> = std::iter::from_fn(|| pair.link.try_recv().ok()).collect();
        for message in heard {
            limited += usize::from(matches!(
                message,
                ServerMessage::Rejected {
                    reason: RejectReason::RateLimited,
                    ..
                }
            ));
            pair.client.receive(message);
        }
    }
    assert_eq!(pair.client.pending(), 0);
    let dug = |store: &BrickStore| {
        deep.iter()
            .filter(|&&v| before.voxel_at(0, v).is_some() && store.voxel_at(0, v).is_none())
            .count()
    };
    assert!(limited > 0 && dug(pair.server.store()) > 0, "{limited}");
    assert_eq!(
        dug(pair.server.store()) + limited,
        40,
        "each Voxel was solid"
    );
    assert_eq!(
        pair.client.store().content_hash(),
        pair.server.store().content_hash()
    );
}

#[test]
fn an_edit_taken_back_beyond_the_spawn_in_a_client_that_streams_leaves_it_reading_as_the_server_does()
 {
    let (centre, up) = ground_200_m_away();
    // The client streams the Planet in, as the game's does, and the server does not.
    let mut client = real_planet();
    client.build_lod(2);
    client.stream_from(1);
    let mut pair = Pair::with_stores(client, real_planet(), None, 2);
    for (client_seq, op) in every_kind_of_edit(centre, up).into_iter().enumerate() {
        pair.dig(op, false);
        // Any Edit may be turned down for the rate, or for the server being busy: it is not its
        // fault, and the client takes it back all the same.
        pair.client.receive(ServerMessage::Rejected {
            client_seq: client_seq as u64,
            reason: RejectReason::RateLimited,
        });
        assert_eq!(pair.client.pending(), 0);
        assert!(planet().voxel(centre).is_some());
        assert!(pair.client.store().voxel_at(0, centre).is_some(), "{op:?}");
        assert!(read_alike(
            &pair.client.store(),
            pair.server.store(),
            centre
        ));
    }
}

#[test]
fn a_character_falls_into_a_hole_dug_under_it_beyond_the_spawn_and_both_sides_agree() {
    let (centre, up) = ground_200_m_away();
    let feet: [f64; 3] = std::array::from_fn(|a| f64::from(centre.0[a]) + up[a] * 3.0);
    let mut pair = Pair::new(real_planet, None, 2);
    pair.spawn(feet);
    pair.run(120, 1000, |_, _| MoveInput::default());
    let height = |position: [f64; 3]| (0..3).map(|a| position[a] * up[a]).sum::<f64>();
    let before = height(pair.server_state().position);
    assert!((before - height(feet)).abs() < 8.0, "stood on the ground");

    pair.dig(EditOp::dig_sphere(centre, 20), true);
    pair.run(240, 1000, |_, _| MoveInput::default());
    let after = height(pair.server_state().position);
    assert!(after < before - 12.0, "fell {} Voxels", before - after);
    pair.assert_agree();
}

#[test]
fn a_character_lands_on_a_block_placed_under_it_beyond_the_spawn_and_both_sides_agree() {
    let (centre, up) = ground_200_m_away();
    let at = |voxels: f64| -> [f64; 3] {
        std::array::from_fn(|a| f64::from(centre.0[a]) + up[a] * voxels)
    };
    let height = |position: [f64; 3]| (0..3).map(|a| position[a] * up[a]).sum::<f64>();
    let mut pair = Pair::new(real_planet, None, 2);
    pair.spawn(at(30.0));
    pair.run(1, 10, |_, _| MoveInput::default());

    // A cube of 17 Voxels a side, standing on the local up, between the character and the ground.
    let block = EditOp {
        body: BodyId::HOME,
        mode: EditMode::Place,
        brush: Brush {
            shape: Shape::Cube,
            radius: 8,
        },
        centre: VoxelCoord(at(12.0).map(|c| c.round() as i32)),
        material: Material(35),
        alignment: Alignment::Local,
        rotation: 0,
    };
    pair.dig(block, true);
    pair.run(240, 1000, |_, _| MoveInput::default());
    assert_eq!((pair.client.pending(), pair.client.desyncs()), (0, 0));

    // It stopped on the block's top, 8 Voxels above its middle at least, and not on the ground.
    let stopped = height(pair.server_state().position) - height(at(0.0));
    assert!(
        (12.0..40.0).contains(&stopped),
        "stopped {stopped} Voxels up"
    );
    assert!(pair.server_state().grounded);
    pair.assert_agree();
}

#[test]
fn a_leash_from_before_a_respawn_that_arrives_after_it_is_ignored_and_the_walk_goes_on() {
    let (link, server_end) = loopback();
    let mut client = Predictor::new(test_planet());
    let mut server = Server::new(test_planet(), [0.0; 3])
        .with_debug_client(0)
        .without_dig_timing();
    // Spawns at A, and the server's first word about it is held back...
    link.send(client.spawn([1530.0, 0.0, 0.0])).unwrap();
    let mut held = Vec::new();
    while !held
        .iter()
        .any(|m| matches!(m, ServerMessage::Leash { .. }))
    {
        // The client makes the ground round A meanwhile.
        client.walk(MoveInput::default());
        server.tick(std::slice::from_ref(&server_end));
        held.extend(std::iter::from_fn(|| link.try_recv().ok()));
    }
    // ...while the client respawns at B, nearby (noclip off and on), and then it arrives.
    link.send(client.spawn([1530.0, 40.0, 0.0])).unwrap();
    for message in held {
        client.receive(message);
    }
    let mut sent = 0;
    for _ in 0..1500 {
        if sent == 300 {
            break;
        }
        let [x, y, _] = client.character().unwrap().state().position;
        let input = MoveInput {
            forward: 1,
            heading: [-y, x, 0.0],
            ..MoveInput::default()
        };
        if let Some(request) = client.walk(input) {
            sent += 1;
            link.send(request).unwrap();
        }
        server.tick(std::slice::from_ref(&server_end));
        while let Ok(message) = link.try_recv() {
            client.receive(message);
        }
    }
    eprintln!(
        "applied {:?} desyncs {}",
        client.character().unwrap().state().position,
        client.body_desyncs()
    );
    assert_eq!(sent, 300);
    server.tick(std::slice::from_ref(&server_end));
    while let Ok(message) = link.try_recv() {
        client.receive(message);
    }
    let (server, client_state) = (
        *server.character(0).unwrap().state(),
        *client.character().unwrap().state(),
    );
    assert!(
        server.identical(&client_state),
        "{server:?}\n{client_state:?}"
    );
    assert!(server.position[1] > 100.0, "the server's character walked");
}

// ---- Swimming, climbing and flying (#57): the client's prediction and the server agree on every
// bit, in every mode, on the real Planet's ground with a wall or a pond built on it by Edits. ----

/// A spot of the real Planet's ground 200 m from its spawn, and the frame there: the way up, the
/// way ahead along the ground and `at`, the point `s` Voxels ahead and `h` up from the spot.
struct Spot {
    centre: VoxelCoord,
    up: [f64; 3],
    ahead: [f64; 3],
}

impl Spot {
    fn new() -> Self {
        let (centre, up) = ground_200_m_away();
        Self {
            centre,
            up,
            ahead: tangents(up).0,
        }
    }

    fn at(&self, s: f64, h: f64) -> [f64; 3] {
        std::array::from_fn(|a| f64::from(self.centre.0[a]) + self.ahead[a] * s + self.up[a] * h)
    }

    fn voxel(&self, s: f64, h: f64) -> VoxelCoord {
        VoxelCoord(self.at(s, h).map(|c| c.round() as i32))
    }

    /// Height above the spot, in Voxels.
    fn height(&self, p: [f64; 3]) -> f64 {
        (0..3)
            .map(|a| (p[a] - f64::from(self.centre.0[a])) * self.up[a])
            .sum()
    }

    /// How far ahead of the spot, in Voxels.
    fn ahead_of(&self, p: [f64; 3]) -> f64 {
        (0..3)
            .map(|a| (p[a] - f64::from(self.centre.0[a])) * self.ahead[a])
            .sum()
    }

    fn input(&self) -> MoveInput {
        MoveInput {
            heading: self.ahead,
            ..MoveInput::default()
        }
    }

    /// A cube of `material`, `radius` Voxels from its middle to each face, laid on the local up.
    fn cube(&self, material: Material, radius: u16, s: f64, h: f64) -> EditOp {
        EditOp {
            body: BodyId::HOME,
            mode: EditMode::Place,
            brush: Brush {
                shape: Shape::Cube,
                radius,
            },
            centre: self.voxel(s, h),
            material,
            alignment: Alignment::Local,
            rotation: 0,
        }
    }
}

/// Counts the ticks that the server's character spent in each mode, as the run goes on.
#[derive(Default, Debug)]
struct Modes {
    ticks: std::collections::BTreeMap<String, u64>,
}

impl Modes {
    fn note(&mut self, pair: &Pair) {
        let mode = pair.server.character(0).expect("spawned").state().mode;
        *self.ticks.entry(format!("{mode:?}")).or_insert(0) += 1;
    }

    fn count(&self, mode: &str) -> u64 {
        self.ticks.get(mode).copied().unwrap_or(0)
    }
}

/// Runs `ticks` ticks, the input of each from what the server's character is doing, noting the
/// modes, and lets the server's last words arrive. The two are then the same, to the bit.
fn drive(
    pair: &mut Pair,
    modes: &mut Modes,
    ticks: u64,
    mut input: impl FnMut(&BodyState) -> MoveInput,
) {
    for _ in 0..ticks {
        let next = input(&pair.server_state());
        pair.tick(next);
        modes.note(pair);
    }
    for _ in 0..=pair.lag {
        pair.serve();
    }
    assert!(pair.server_state().identical(&pair.client_state()));
}

/// What a ground may make a tick for a character at the speed of the boost, whatever the machine:
/// more than the 2100 that 50 m/s needs, so that the pinned runs are the same on every machine.
const PINNED_CEILING: usize = 4096;

fn spot_pair(feet: [f64; 3]) -> Pair {
    spot_pair_on(feet, PINNED_CEILING, None)
}

fn spot_pair_on(feet: [f64; 3], ceiling: usize, threads: Option<usize>) -> Pair {
    let mut pair = Pair::new(real_planet, None, 2).with_ground_limits(ceiling, threads);
    pair.spawn(feet);
    pair.run(1, 10, |_, _| MoveInput::default());
    pair
}

#[test]
fn the_client_and_the_server_agree_on_every_bit_of_climbing_a_wall_and_mantling_its_ledge() {
    let spot = Spot::new();
    let mut pair = spot_pair(spot.at(0.0, 4.0));
    pair.run(60, 1000, |_, _| MoveInput::default());
    // A block 4 m on a side, its near face 4.5 m ahead: a wall and a ledge 3 m up. Turned one
    // step (`rotation: 1`, into a diamond in the brush's horizontal frame) so it spans the way
    // ahead the spot's heading puts it on after the Spawn moved (#296).
    let mut block = spot.cube(Material(35), 40, 90.0 + 40.0, 20.0);
    block.rotation = 1;
    pair.dig(block, true);
    pair.run(60, 1000, |_, _| MoveInput::default());
    assert_eq!((pair.client.pending(), pair.client.desyncs()), (0, 0));
    let start = spot.height(pair.server_state().position);

    let mut modes = Modes::default();
    let walk = MoveInput {
        forward: 1,
        ..spot.input()
    };
    // Up the wall and over its lip, and when it stands on the ledge it lets go of the keys.
    let mut climbed = false;
    drive(&mut pair, &mut modes, 300, |body| {
        climbed |= body.mode == net::MoveMode::Climb;
        if climbed && body.mode == net::MoveMode::Walk && body.grounded {
            spot.input()
        } else {
            walk
        }
    });
    pair.assert_agree();
    let top = pair.server_state();
    let up = spot.height(top.position) - start;
    eprintln!("{modes:?}, {up} Voxels up");
    assert!(modes.count("Climb") > 60, "{modes:?}");
    assert_eq!(top.mode, net::MoveMode::Walk);
    // 3 m up on the block (and the ground it is on may be 1 m either way), 4.5 to 8.5 m ahead.
    assert!(
        top.grounded && (40.0..80.0).contains(&up),
        "{up} up, {top:?}"
    );
    assert!((90.0..180.0).contains(&spot.ahead_of(top.position)));
}

#[test]
fn the_client_and_the_server_agree_on_every_bit_of_hanging_on_until_the_stamina_is_out_and_falling()
{
    let spot = Spot::new();
    let mut pair = spot_pair(spot.at(0.0, 4.0));
    pair.run(60, 1000, |_, _| MoveInput::default());
    let block = spot.cube(Material(35), 40, 90.0 + 40.0, 20.0);
    pair.dig(block, true);
    pair.run(60, 1000, |_, _| MoveInput::default());

    let mut modes = Modes::default();
    let walk = MoveInput {
        forward: 1,
        ..spot.input()
    };
    // Takes hold, and goes up for a moment, then hangs there with the keys let go: 20 s of
    // stamina at 60 ticks a second.
    let floor = spot.height(pair.server_state().position);
    drive(&mut pair, &mut modes, 160, |body| {
        if spot.height(body.position) < floor + 30.0 {
            walk
        } else {
            spot.input()
        }
    });
    pair.assert_agree();
    assert_eq!(pair.server_state().mode, net::MoveMode::Climb);
    let before = spot.height(pair.server_state().position);
    assert!(before > floor + 25.0, "{} up", before - floor);
    drive(&mut pair, &mut modes, 900, |_| spot.input());
    pair.assert_agree();
    assert_eq!(pair.server_state().mode, net::MoveMode::Climb);
    assert!(spot.height(pair.server_state().position) - before < 1.0);
    let stamina = pair.server_state().stamina;
    assert!((0.1..0.25).contains(&stamina), "{stamina} left");
    drive(&mut pair, &mut modes, 240, |_| spot.input());
    pair.assert_agree();
    let end = pair.server_state();
    eprintln!("{modes:?}");
    assert_eq!(end.mode, net::MoveMode::Walk);
    assert!(
        end.grounded && spot.height(end.position) < before - 10.0,
        "{end:?}"
    );
    // It had no stamina to fall with, and it gets it back standing on the ground.
    drive(&mut pair, &mut modes, 600, |_| spot.input());
    pair.assert_agree();
    assert_eq!(pair.server_state().stamina, 1.0);
}

#[test]
fn the_client_and_the_server_agree_on_every_bit_of_swimming_in_a_pond_and_getting_out_of_it() {
    let spot = Spot::new();
    let mut pair = spot_pair(spot.at(0.0, 4.0));
    pair.run(60, 1000, |_, _| MoveInput::default());
    // A pond: a block of water 4 m on a side whose bottom is 1 m under the ground.
    pair.dig(spot.cube(planet_gen::planet::WATER, 40, 100.0, 20.0), true);
    pair.run(60, 1000, |_, _| MoveInput::default());
    assert_eq!((pair.client.pending(), pair.client.desyncs()), (0, 0));

    let mut modes = Modes::default();
    let walk = MoveInput {
        forward: 1,
        ..spot.input()
    };
    // In, swimming across it at 3 m/s, and out of the far side.
    drive(&mut pair, &mut modes, 600, |_| walk);
    eprintln!("{modes:?}, ended {:?}", pair.server_state());
    assert!(modes.count("Swim") > 30, "{modes:?}");
    let end = pair.server_state();
    assert_eq!(end.mode, net::MoveMode::Walk);
    assert!(spot.ahead_of(end.position) > 180.0, "{end:?}");
}

/// A flight of the boost: up 20 m, then `seconds` of forward at the boost's 50 m/s along the
/// ground, on a pair whose ground may make `ceiling` bricks a tick (on `threads` threads, if
/// given). Returns the pair, the metres flown in each second, how many times the client was
/// corrected, and the server's state and leash, in a hash, at the end of each second.
struct Boosted {
    metres: Vec<f64>,
    corrected: u64,
    hash: u64,
}

fn boosted_flight(ceiling: usize, threads: Option<usize>, seconds: usize) -> Boosted {
    let spot = Spot::new();
    let mut pair = spot_pair_on(spot.at(0.0, 4.0), ceiling, threads);
    pair.run(60, 1000, |_, _| MoveInput::default());
    let mut modes = Modes::default();
    let fly = MoveInput {
        fly: true,
        ..spot.input()
    };
    drive(&mut pair, &mut modes, 120, |_| MoveInput {
        jump: true,
        ..fly
    });
    let at = |pair: &Pair| spot.ahead_of(pair.server_state().position);
    let (mut metres, mut hash) = (Vec::new(), 0xcbf2_9ce4_8422_2325u64);
    for _ in 0..seconds {
        let from = at(&pair);
        drive(&mut pair, &mut modes, 60, |_| MoveInput {
            forward: 1,
            run: true,
            ..fly
        });
        metres.push((at(&pair) - from) / VOXELS_PER_METRE);
        let leash = pair.server.character(0).unwrap().leash().unwrap();
        hash ^= fingerprint(&pair.server_state(), leash);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let corrected = pair.client.body_desyncs();
    Boosted {
        metres,
        corrected,
        hash,
    }
}

/// A machine's ceiling, for the tests that must be the same on every machine: what
/// [`Ground::ceiling_for`] gives a machine of `cores` threads.
const DEV_BOX: usize = 8;

#[test]
fn the_boost_is_flown_at_45_m_s_or_more_for_10_s_with_no_correction_on_a_machine_of_8_threads() {
    let flight = boosted_flight(Ground::ceiling_for(DEV_BOX), None, 11);
    eprintln!(
        "metres in each second of the boost: {:.0?}, corrected {} times, ground ceiling {}",
        flight.metres,
        flight.corrected,
        Ground::ceiling_for(DEV_BOX)
    );
    // The first second is the climb from 10 m/s to the boost's 50; the ten after it are at speed.
    for (second, metres) in flight.metres.iter().enumerate().skip(1) {
        assert!(*metres >= 45.0, "second {second}: {metres:.1} m");
    }
    assert_eq!(flight.corrected, 0, "the client had to be corrected");
}

/// The low end (4 threads, `--profile low-end`) makes 2 000 bricks a tick at the most, which is what
/// the boost needs to within a few per cent: it flies at 50 m/s too, with no snap.
#[test]
fn on_a_machine_of_4_threads_the_boost_is_flown_at_45_m_s_with_no_correction_too() {
    let ceiling = Ground::ceiling_for(4);
    let flight = boosted_flight(ceiling, None, 11);
    eprintln!(
        "low end, ground ceiling {ceiling}: metres in each second of the boost: {:.0?}, \
         corrected {} times",
        flight.metres, flight.corrected
    );
    for (second, metres) in flight.metres.iter().enumerate().skip(1) {
        assert!(*metres >= 45.0, "second {second}: {metres:.1} m");
    }
    assert_eq!(flight.corrected, 0);
}

/// The floor: a machine of 1 or 2 threads makes 1 345 bricks a tick, and
/// the boost is held at the edge of its leash, slower than 50 m/s and never stopped, through
/// ground that is not there or in a hole. The client is corrected when it runs ahead of that edge.
#[test]
fn on_a_machine_of_2_threads_the_boost_is_held_to_the_ground_that_is_made_and_goes_on() {
    assert_eq!(Ground::ceiling_for(2), 1345);
    let flight = boosted_flight(Ground::ceiling_for(2), Some(1), 10);
    eprintln!(
        "floor: metres in each second of the boost: {:.0?}, corrected {} times",
        flight.metres, flight.corrected
    );
    let mean = flight.metres.iter().skip(1).sum::<f64>() / (flight.metres.len() - 1) as f64;
    assert!((10.0..45.0).contains(&mean), "{mean:.1} m/s");
    // Held at the edge of its leash for a second where the ground it flies over takes more bricks
    // than the floor makes in a tick (1 m on the terrain wave's ground, #417, between 28 and 37),
    // but never stopped: no two seconds running are under 5 m.
    assert!(
        flight.metres.windows(2).all(|w| w[0] > 5.0 || w[1] > 5.0),
        "stopped: {:?}",
        flight.metres
    );
}

/// The ground is a function of the inputs and not of the threads that made it (ADR 0003): the
/// same flight on 1, on 4 and on all of the machine's threads is the same to the bit.
#[test]
fn the_boost_is_the_same_on_1_4_and_all_threads() {
    let hashes: Vec<u64> = machine::thread_counts([1, 4, machine::threads().max(2)])
        .map(|threads| boosted_flight(Ground::ceiling_for(DEV_BOX), Some(threads), 3).hash)
        .collect();
    assert!(hashes.iter().all(|&h| h == hashes[0]), "{hashes:x?}");
}

#[test]
fn the_client_and_the_server_agree_on_every_bit_of_flying_at_10_and_at_50_m_s_and_landing() {
    let spot = Spot::new();
    let mut pair = spot_pair(spot.at(0.0, 4.0));
    pair.run(60, 1000, |_, _| MoveInput::default());
    let mut modes = Modes::default();
    let fly = MoveInput {
        fly: true,
        ..spot.input()
    };
    // Up 20 m, forward at 10 m/s along the ground, forward at the boost's 50 m/s for 6 s, then
    // stopped and let go: it falls from the air and lands.
    drive(&mut pair, &mut modes, 120, |_| MoveInput {
        jump: true,
        ..fly
    });
    assert_eq!(pair.server_state().mode, net::MoveMode::Fly);
    let at = |pair: &Pair| spot.ahead_of(pair.server_state().position);
    let start = at(&pair);
    drive(&mut pair, &mut modes, 180, |_| MoveInput {
        forward: 1,
        ..fly
    });
    let slow = (at(&pair) - start) / VOXELS_PER_METRE;
    let before = at(&pair);
    drive(&mut pair, &mut modes, 360, |_| MoveInput {
        forward: 1,
        run: true,
        ..fly
    });
    let fast = (at(&pair) - before) / VOXELS_PER_METRE;
    // The ground is made ahead of the boost as fast as it goes (#355), so the client is never
    // ahead of a leash that it has not heard of, and is not corrected.
    let corrected = pair.client.body_desyncs();
    assert_eq!(corrected, 0);
    // 10 m/s for 3 s, and 6 s in which the first is the climb to the boost's 50 m/s.
    assert!(
        slow > 25.0 && fast > 250.0,
        "{slow} m in 3 s, {fast} m in 6 s boosted"
    );
    drive(&mut pair, &mut modes, 600, |_| spot.input());
    assert_eq!(pair.client.body_desyncs(), corrected);
    let end = pair.server_state();
    assert_eq!(end.mode, net::MoveMode::Walk);
    assert!(end.grounded);
    assert!(
        modes.count("Fly") > 600 && modes.count("Walk") > 100,
        "{modes:?}"
    );
}

/// A scripted run through every mode, pinned: the client and the server agree on every bit of it
/// (the same hash from both) and so does every machine, which is what CI's Linux and Windows
/// determinism jobs check (ADR 0003). The input of each tick is by the number of the tick and by
/// nothing the character does. It climbs a wall and goes over its ledge, drops off the far side,
/// climbs back over it, walks to a pond and swims across it, and then flies, boosts and lands.
/// It is the hash on the test Planet of #293 (the Spawn is clear of water): the run goes through
/// every mode there as it did before, and only the ground it stands on moved.
///
/// Remade for #355 (it was `0x8e89_9ca9_6a5d_de7f` on #293's Planet): the boost is no longer held to
/// the ground that the old fixed rate made, so it goes at 50 m/s and not at 17, and the run ends
/// further on. The walking tests' goldens did not change. The ground is made with the ceiling
/// pinned ([`PINNED_CEILING`]), so that the run does not depend on the machine's threads.
/// Remade again for #295's ground (generator 15: it was `0xe1bf_2d9c_c7b4_5479` on generator 14's),
/// and for #296's Spawn (generator 24: it was `0x664f_344d_5318_2894` through generators 15 to 23).
/// Remade for #417's ground (generator 26: it was `0xa2fb_4eac_8408_e575` through generators 24 and
/// 25), and again for its review round (the jittered receivers: the ground is another): the wall is
/// turned a step now, as the climbing test's, because the spot's heading met the unturned one at its
/// corner and the run no longer climbed.
/// Remade for the Glaciers and the carved terrain (#418, generator 37).
/// Remade for the ground that is filled in whole numbers (#562, generator 43: it was
/// `0xbbcc_3430_9b08_8be9`).
const GOLDEN_MODES: u64 = 0x085c_82e9_f376_3a56;

/// FNV-1a over the bits of the state: the position, the velocity and the stamina, the mode and the
/// two flags.
fn fingerprint_modes(hash: &mut u64, state: &BodyState) {
    let words = state
        .position
        .into_iter()
        .chain(state.velocity)
        .chain([state.stamina])
        .map(f64::to_bits)
        .chain([
            u64::from(state.grounded),
            u64::from(state.crouching),
            state.mode as u64,
        ]);
    for word in words {
        for byte in word.to_le_bytes() {
            *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}

fn the_run_through_every_mode() -> (u64, Modes) {
    let spot = Spot::new();
    let mut pair = spot_pair(spot.at(0.0, 4.0));
    pair.run(60, 1000, |_, _| MoveInput::default());
    // The Edits wait for each other: the server allows only so many Voxels a second.
    let mut wall = spot.cube(Material(35), 40, 130.0, 20.0);
    wall.rotation = 1; // turned a step, as the wall of the climbing test (#417)
    pair.dig(wall, true);
    for _ in 0..600 {
        pair.tick(MoveInput::default());
    }
    pair.dig(spot.cube(planet_gen::planet::WATER, 40, -100.0, 20.0), true);
    for _ in 0..600 {
        pair.tick(MoveInput::default());
    }
    assert_eq!((pair.client.pending(), pair.client.desyncs()), (0, 0));

    let mut modes = Modes::default();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let back = MoveInput {
        heading: spot.ahead.map(|c| -c),
        ..spot.input()
    };
    let walk = MoveInput {
        forward: 1,
        ..spot.input()
    };
    let walk_back = MoveInput { forward: 1, ..back };
    let fly = MoveInput {
        fly: true,
        ..spot.input()
    };
    let script: [(u64, MoveInput); 8] = [
        (400, walk),
        (900, walk_back),
        (120, MoveInput { jump: true, ..fly }),
        (120, MoveInput { forward: 1, ..fly }),
        (
            240,
            MoveInput {
                forward: 1,
                run: true,
                ..fly
            },
        ),
        (60, fly),
        (400, spot.input()),
        (
            200,
            MoveInput {
                crouch: true,
                ..spot.input()
            },
        ),
    ];
    for (ticks, input) in script {
        for i in 0..ticks {
            pair.tick(input);
            modes.note(&pair);
            if i % 10 == 0 {
                fingerprint_modes(&mut hash, &pair.server_state());
            }
        }
    }
    for _ in 0..=pair.lag {
        pair.serve();
    }
    // It ends in step.
    assert!(pair.server_state().identical(&pair.client_state()));
    fingerprint_modes(&mut hash, &pair.server_state());
    (hash, modes)
}

#[test]
fn golden_the_client_and_the_server_agree_on_every_bit_of_a_run_through_every_mode() {
    let (hash, modes) = the_run_through_every_mode();
    for mode in ["Walk", "Climb", "Swim", "Fly"] {
        assert!(modes.count(mode) > 30, "{mode}: {modes:?}");
    }
    assert_eq!(hash, GOLDEN_MODES, "actual {hash:#018x}");
}
