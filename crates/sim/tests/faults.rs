//! What the protocol does on a bad link (#182): the loopback delays, loses and reorders messages
//! from a seed, on a clock of one step a tick, so each run is the same as the last.
//!
//! The first half is what holds: movement converges, the leash corrects, a rejected Edit is taken
//! back and an Edit is applied once, under latency and jitter, and for movement under loss and
//! reordering too. The second half is what does **not** hold, because nothing resends: each test
//! shows the failure, so that the transport of M2 has something to make pass (there, these become
//! tests of the transport: it must deliver everything once and in order, except what is sent to be
//! overtaken).

use brick_store::{Brick, BrickCoord, BrickSource, BrickStore, Material, VoxelCoord};
use net::{
    Alignment, BodyId, BodyState, Brush, ClientEnd, ClientMessage, EditMode, EditOp, Faults, Link,
    MoveInput, RejectReason, ServerEnd, ServerMessage, Shape, faulty_loopback,
};
use planet_gen::generate_brick;
use sim::{Predictor, Server};

const SEED: u64 = 0xB4A7_A9AC;
/// Above the ground of the test Planet, where the character falls to it.
const SPAWN: [f64; 3] = [1530.0, 0.0, 0.0];
const STONE: Material = Material(35);

/// The test Planet (75 m in radius), as bricks, from nothing but the seed.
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

/// What a link with latency and jitter does: late, and in bunches, but all of it and in order.
const SLOW: Faults = Faults {
    latency: 6,
    jitter: 5,
    loss_per_mille: 0,
    reorder_per_mille: 0,
    reorder_delay: 0,
};

/// [`SLOW`], and one message in ten lost and one in ten overtaken.
const BAD: Faults = Faults {
    loss_per_mille: 100,
    reorder_per_mille: 100,
    reorder_delay: 8,
    ..SLOW
};

const GOOD: Faults = Faults {
    latency: 0,
    jitter: 0,
    loss_per_mille: 0,
    reorder_per_mille: 0,
    reorder_delay: 0,
};

/// Drops everything.
const DEAD: Faults = Faults {
    loss_per_mille: 1000,
    ..GOOD
};

/// One client and its link.
struct Player {
    client: Predictor,
    end: ClientEnd,
    link: Link,
    /// Everything the server has said that arrived.
    heard: Vec<ServerMessage>,
}

/// A server and its clients, stepped together: each tick the clients send, the server runs, the
/// clients hear what has arrived, and the links' clocks move on a step.
struct World {
    server: Server,
    ends: Vec<ServerEnd>,
    players: Vec<Player>,
}

impl World {
    /// `clients` clients on good links, each spawned and standing on the ground.
    fn standing(seed: u64, clients: usize) -> Self {
        let mut world = Self::connected(seed, clients);
        for player in &mut world.players {
            player.end.send(player.client.spawn(SPAWN)).unwrap();
        }
        world.walk(240, MoveInput::default());
        for index in 0..clients {
            assert!(world.client_state(index).grounded);
            assert_identical(world.client_state(index), world.server_state(index));
        }
        world
    }

    /// `clients` clients on good links, not yet spawned.
    fn connected(seed: u64, clients: usize) -> Self {
        let mut server = Server::new(test_planet(), [0.0; 3]).without_dig_timing();
        let mut ends = Vec::new();
        let mut players = Vec::new();
        for index in 0..clients {
            server = server.with_debug_client(index);
            let (end, server_end, link) = faulty_loopback(seed + index as u64, GOOD, GOOD);
            ends.push(server_end);
            players.push(Player {
                client: Predictor::new(test_planet()),
                end,
                link,
                heard: Vec::new(),
            });
        }
        Self {
            server,
            ends,
            players,
        }
    }

    /// Both ways of every link from now on.
    fn faults(&self, faults: Faults) {
        for player in &self.players {
            player.link.set_to_server(faults);
            player.link.set_to_client(faults);
        }
    }

    fn tick(&mut self, input: MoveInput) {
        for player in &mut self.players {
            if let Some(request) = player.client.walk(input) {
                player.end.send(request).unwrap();
            }
        }
        self.server.tick(&self.ends);
        for player in &mut self.players {
            while let Ok(message) = player.end.try_recv() {
                player.heard.push(message);
                player.client.receive(message);
            }
            player.link.step();
        }
    }

    fn walk(&mut self, ticks: u32, input: MoveInput) {
        for _ in 0..ticks {
            self.tick(input);
        }
    }

    /// Client `index` makes `op`: at once for itself, and asks the server.
    fn edit(&mut self, index: usize, op: EditOp) {
        let player = &mut self.players[index];
        let (request, _) = player.client.edit(op);
        player.end.send(request).unwrap();
    }

    fn client_state(&self, index: usize) -> BodyState {
        *self.players[index]
            .client
            .character()
            .expect("spawned")
            .state()
    }

    fn server_state(&self, index: usize) -> BodyState {
        *self.server.character(index).expect("spawned").state()
    }

    /// Whether client `index` and the server hold the same Voxel at `at`.
    fn agree_at(&self, index: usize, at: VoxelCoord) -> bool {
        self.players[index].client.store().voxel_at(0, at) == self.server.store().voxel_at(0, at)
    }

    /// The `global_seq` of every Edit that client `index` has heard was applied, with its ack.
    fn applied(&self, index: usize) -> Vec<(u64, Option<u64>)> {
        self.players[index]
            .heard
            .iter()
            .filter_map(|message| match *message {
                ServerMessage::Applied {
                    global_seq, ack, ..
                } => Some((global_seq, ack)),
                _ => None,
            })
            .collect()
    }
}

fn assert_identical(client: BodyState, server: BodyState) {
    assert!(
        client.identical(&server),
        "client {client:?}\nserver {server:?}"
    );
}

/// Forward, round the Planet, from where the character of the tests stands.
fn forward() -> MoveInput {
    MoveInput {
        forward: 1,
        heading: [0.0, 0.0, 1.0],
        run: true,
        ..MoveInput::default()
    }
}

/// A block of stone `along` Voxels round from a character that stands at `from`, in the air at the
/// height of its eyes: within reach, and in its way to nothing.
fn block(from: BodyState, along: i32) -> EditOp {
    let at = from.position.map(|c| c.floor() as i32);
    EditOp {
        body: BodyId::HOME,
        mode: EditMode::Place,
        brush: Brush {
            shape: Shape::Cube,
            radius: 1,
        },
        centre: VoxelCoord([at[0] + 20, at[1] + along, at[2]]),
        material: STONE,
        alignment: Alignment::World,
        rotation: 0,
    }
}

/// Runs, then stands, on a bad link: what the client and the server had at each tick.
fn run_and_stop(seed: u64) -> (World, Vec<[u64; 6]>) {
    let mut world = World::standing(seed, 1);
    world.faults(BAD);
    let mut trace = Vec::new();
    for tick in 0..480 {
        let input = if tick < 180 {
            forward()
        } else {
            MoveInput::default()
        };
        world.tick(input);
        let (client, server) = (world.client_state(0), world.server_state(0));
        trace.push(
            [
                client.position[0],
                client.position[1],
                client.position[2],
                server.position[0],
                server.position[1],
                server.position[2],
            ]
            .map(f64::to_bits),
        );
    }
    (world, trace)
}

#[test]
fn movement_converges_after_the_input_stops_on_a_link_that_delays_loses_and_reorders() {
    for seed in [1, 2, 3] {
        let (world, trace) = run_and_stop(seed);
        let player = &world.players[0];
        assert!(player.link.lost() > 20 && player.link.reordered() > 20);
        assert!(
            player.client.body_desyncs() > 0,
            "the faults made no difference"
        );
        // It ran a way (10 Voxels to the metre), and it ends where the server has it, to the bit.
        let [from, to] =
            [trace[0], trace[trace.len() - 1]].map(|at| [at[3], at[4], at[5]].map(f64::from_bits));
        let went = (0..3)
            .map(|a| (to[a] - from[a]) * (to[a] - from[a]))
            .sum::<f64>()
            .sqrt();
        assert!(
            went > 100.0,
            "seed {seed}: the character went {went:.0} Voxels"
        );
        assert_identical(world.client_state(0), world.server_state(0));
    }
}

#[test]
fn a_run_on_a_bad_link_is_the_same_every_time_for_a_seed() {
    let (first_world, first) = run_and_stop(7);
    let (second_world, second) = run_and_stop(7);
    assert!(first == second);
    assert_eq!(first_world.players[0].heard, second_world.players[0].heard);
    assert!(first != run_and_stop(8).1);
}

#[test]
fn a_rejected_edit_is_taken_back_under_latency_and_jitter() {
    let mut world = World::standing(11, 1);
    world.faults(SLOW);
    // Within reach, so that the server turns it down for the Brush.
    let mut op = block(world.client_state(0), 0);
    op.rotation = 8;
    let at = op.centre;
    let before = world.players[0].client.store().voxel_at(0, at);
    world.edit(0, op);
    assert_eq!(world.players[0].client.store().voxel_at(0, at), Some(STONE));
    world.walk(40, MoveInput::default());
    assert!(world.players[0].heard.contains(&ServerMessage::Rejected {
        client_seq: 0,
        reason: RejectReason::BadRotation
    }));
    assert_eq!(world.players[0].client.pending(), 0);
    assert_eq!(world.players[0].client.store().voxel_at(0, at), before);
    assert!(world.agree_at(0, at));
}

#[test]
fn each_edit_is_applied_exactly_once_under_latency_and_jitter() {
    let mut world = World::standing(12, 2);
    world.faults(SLOW);
    let from = world.client_state(0);
    let ops: Vec<EditOp> = (0..10).map(|n| block(from, 4 * n - 20)).collect();
    for &op in &ops {
        world.edit(0, op);
        world.walk(7, MoveInput::default());
    }
    world.walk(60, MoveInput::default());
    let seqs = |applied: Vec<(u64, Option<u64>)>| -> Vec<u64> {
        applied.into_iter().map(|(seq, _)| seq).collect()
    };
    // The server numbered ten, and each client heard each once, in order.
    assert_eq!(seqs(world.applied(0)), (1..=10).collect::<Vec<_>>());
    assert_eq!(seqs(world.applied(1)), (1..=10).collect::<Vec<_>>());
    let acks: Vec<_> = world.applied(0).into_iter().map(|(_, ack)| ack).collect();
    assert_eq!(acks, (0..10).map(Some).collect::<Vec<_>>());
    for (index, player) in world.players.iter().enumerate() {
        assert_eq!((player.client.pending(), player.client.desyncs()), (0, 0));
        for op in &ops {
            assert!(world.agree_at(index, op.centre));
            assert_eq!(player.client.store().voxel_at(0, op.centre), Some(STONE));
        }
    }
}

// What follows does not hold: nothing resends, and the protocol takes order for granted.

#[test]
fn a_lost_edit_request_is_never_applied_and_stays_predicted() {
    let mut world = World::standing(21, 1);
    let op = block(world.client_state(0), 0);
    world.players[0].link.set_to_server(DEAD);
    world.edit(0, op);
    world.players[0].link.set_to_server(GOOD);
    world.walk(120, MoveInput::default());
    assert_eq!(world.players[0].client.pending(), 1);
    assert!(!world.agree_at(0, op.centre));
}

#[test]
fn a_lost_rejection_leaves_the_edit_predicted() {
    let mut world = World::standing(22, 1);
    let mut op = block(world.client_state(0), 0);
    op.rotation = 8;
    world.players[0].link.set_to_client(DEAD);
    world.edit(0, op);
    world.tick(MoveInput::default());
    world.players[0].link.set_to_client(GOOD);
    world.walk(120, MoveInput::default());
    assert_eq!(world.players[0].client.pending(), 1);
    assert!(!world.agree_at(0, op.centre));
}

#[test]
fn a_client_that_loses_the_word_of_anothers_edit_never_gets_it() {
    let mut world = World::standing(23, 2);
    let op = block(world.client_state(0), 0);
    world.players[1].link.set_to_client(DEAD);
    world.edit(0, op);
    world.tick(MoveInput::default());
    world.players[1].link.set_to_client(GOOD);
    world.walk(120, MoveInput::default());
    assert!(world.agree_at(0, op.centre));
    assert!(!world.agree_at(1, op.centre));
}

/// An ack that is lost leaves its Edit pending, and the next ack is not of the oldest pending
/// Edit, which the client takes for a bug: a debug build stops, a release build counts a desync.
#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(expected = "does not match the oldest pending Edit")
)]
fn a_lost_ack_leaves_the_edit_pending_and_the_next_ack_does_not_fit() {
    let mut world = World::standing(24, 1);
    let from = world.client_state(0);
    world.players[0].link.set_to_client(DEAD);
    world.edit(0, block(from, -4));
    world.tick(MoveInput::default());
    world.players[0].link.set_to_client(GOOD);
    world.walk(30, MoveInput::default());
    assert_eq!(world.players[0].client.pending(), 1);
    world.edit(0, block(from, 4));
    world.walk(30, MoveInput::default());
    assert_eq!(world.players[0].client.desyncs(), 1);
}

/// The server answers in the order it hears, and the client expects its own order.
#[test]
#[cfg_attr(
    debug_assertions,
    should_panic(expected = "does not match the oldest pending Edit")
)]
fn edit_requests_that_overtake_each_other_are_answered_out_of_order() {
    let mut world = World::standing(25, 1);
    let from = world.client_state(0);
    // The first is held back and the second is not.
    world.players[0].link.set_to_server(Faults {
        reorder_per_mille: 1000,
        reorder_delay: 4,
        ..GOOD
    });
    world.edit(0, block(from, -4));
    world.players[0].link.set_to_server(GOOD);
    world.edit(0, block(from, 4));
    world.walk(30, MoveInput::default());
    assert!(world.players[0].client.desyncs() > 0);
}

#[test]
fn a_lost_spawn_leaves_the_client_waiting_for_ever() {
    let mut world = World::connected(26, 1);
    world.players[0].link.set_to_server(DEAD);
    let spawn = world.players[0].client.spawn(SPAWN);
    assert!(matches!(spawn, ClientMessage::Spawn { .. }));
    world.players[0].end.send(spawn).unwrap();
    world.players[0].link.set_to_server(GOOD);
    world.walk(120, forward());
    assert!(world.server.character(0).is_none());
    assert!(world.players[0].heard.is_empty());
    assert_eq!(world.client_state(0).position, SPAWN);
}

#[test]
fn a_lost_first_leash_leaves_the_client_waiting_for_ever() {
    let mut world = World::connected(27, 1);
    world.players[0].link.set_to_client(DEAD);
    let spawn = world.players[0].client.spawn(SPAWN);
    world.players[0].end.send(spawn).unwrap();
    // The server says its first leash in its first ticks.
    world.walk(60, forward());
    world.players[0].link.set_to_client(GOOD);
    world.walk(120, forward());
    // It has no leash to walk in, so it sends no input, so the server says no more.
    assert_eq!(world.client_state(0).position, SPAWN);
}
