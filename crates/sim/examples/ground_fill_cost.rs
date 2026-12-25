//! What the ground costs the client's frame thread, per tick (#544): from the Spawn, and in a steady
//! walk and run. The client predicts and the server runs the character, stepped together over the
//! loopback, so that the client's tick is timed alone. The client's store holds nothing, as when the
//! loader has not caught up (the worst case: a brick the store holds is never made again).
//!
//! ```text
//! cargo run --release -p sim --example ground_fill_cost -- [--seconds N]
//! ```
//!
//! For each leg it prints the bricks the client generated per tick and the time it spent making
//! them, median and worst, and the distance gone.

use brick_store::{BrickStore, VOXELS_PER_METRE};
use net::{ClientEnd, MoveInput, ServerEnd, ServerMessage, loopback};
use planet_gen::planet::{Planet, PlanetSource, tangents};
use planet_gen::world_map::WorldMap;
use sim::{Predictor, Server};

const SEED: u64 = 0xB4A7_A9AC;

#[derive(Default)]
struct Leg {
    bricks: Vec<u64>,
    /// Milliseconds spent making them.
    ms: Vec<f64>,
}

impl Leg {
    fn report(&self, what: &str) -> String {
        let mut bricks = self.bricks.clone();
        bricks.sort_unstable();
        let mut ms = self.ms.clone();
        ms.sort_by(f64::total_cmp);
        let median = |len: usize| len / 2;
        format!(
            "{what}: {} ticks; bricks a tick median {}, worst {}, total {}; fill ms median {:.2}, \
             worst {:.2}, ticks over 4 ms: {}",
            bricks.len(),
            bricks[median(bricks.len())],
            bricks.last().unwrap(),
            bricks.iter().sum::<u64>(),
            ms[median(ms.len())],
            ms.last().unwrap(),
            ms.iter().filter(|&&m| m > 4.0).count(),
        )
    }
}

struct Pair {
    client: Predictor,
    server: Server,
    link: ClientEnd,
    server_end: ServerEnd,
    in_flight: std::collections::VecDeque<Vec<ServerMessage>>,
}

impl Pair {
    /// One tick of each, the server's words delivered two ticks late. Returns whether the client
    /// sent an input.
    fn tick(&mut self, input: MoveInput, leg: &mut Leg) -> bool {
        let made = self.client.ground().generated();
        let request = self.client.walk(input);
        leg.ms
            .push(self.client.take_fill_time().as_secs_f64() * 1e3);
        leg.bricks.push(self.client.ground().generated() - made);
        let sent = request.is_some();
        if let Some(request) = request {
            self.link.send(request).unwrap();
        }
        self.server.tick(std::slice::from_ref(&self.server_end));
        self.in_flight
            .push_back(std::iter::from_fn(|| self.link.try_recv().ok()).collect());
        while self.in_flight.len() > 2 {
            for message in self.in_flight.pop_front().into_iter().flatten() {
                self.client.receive(message);
            }
        }
        sent
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let seconds: usize = args
        .iter()
        .position(|a| a == "--seconds")
        .and_then(|at| args.get(at + 1)?.parse().ok())
        .unwrap_or(60);
    let planet = Planet::new(WorldMap::for_tests(SEED));
    let store = || {
        let mut store = BrickStore::new();
        store.set_source(PlanetSource::new(planet.clone()));
        store
    };
    let spawn = planet.spawn();
    let length = spawn.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = spawn.map(|c| c / length);
    let (tangent, _) = tangents(up);
    let start: [f64; 3] = std::array::from_fn(|a| spawn[a] + up[a] * 3.0);
    let ahead = cross(cross(up, tangent), up);
    println!("machine: {}", machine::profile().describe());

    for (what, run) in [("walk", false), ("run", true)] {
        let (link, server_end) = loopback();
        let mut pair = Pair {
            client: Predictor::new(store()),
            server: Server::new(store(), [0.0; 3])
                .with_debug_client(0)
                .without_dig_timing(),
            link,
            server_end,
            in_flight: Default::default(),
        };
        pair.link.send(pair.client.spawn(start)).unwrap();
        // The first ticks at the Spawn, until the first input has been sent and a second more.
        let mut first = Leg::default();
        let mut until = None;
        for tick in 0..2000 {
            let sent = pair.tick(MoveInput::default(), &mut first);
            if sent && until.is_none() {
                until = Some(tick + 60);
                println!("{what}: first input after {tick} ticks");
            }
            if until == Some(tick) {
                break;
            }
        }
        println!("{}", first.report(&format!("{what}: at the Spawn")));
        let input = MoveInput {
            forward: 1,
            run,
            heading: ahead,
            ..MoveInput::default()
        };
        // The first second, to get under way, is not counted.
        for _ in 0..60 {
            pair.tick(input, &mut Leg::default());
        }
        let from = pair.client.character().unwrap().state().position;
        let mut steady = Leg::default();
        for i in 0..seconds * 60 {
            // A jump a second gets over what is in the way.
            let input = MoveInput {
                jump: i % 60 == 0,
                ..input
            };
            pair.tick(input, &mut steady);
        }
        let to = pair.client.character().unwrap().state().position;
        let went: f64 = (0..3)
            .map(|a| (to[a] - from[a]) * (to[a] - from[a]))
            .sum::<f64>()
            .sqrt();
        println!("{}", steady.report(&format!("{what}: steady {seconds} s")));
        println!(
            "{what}: went {:.0} m, corrected {} times",
            went / VOXELS_PER_METRE,
            pair.client.body_desyncs()
        );
    }
}
