//! The wire format (#182): golden bytes, round trips, and bytes that are not messages.

use brick_store::{Material, VoxelCoord};
use net::{
    Alignment, BodyId, BodyState, Brush, ClientMessage, DecodeError, EditMode, EditOp, Leash,
    MAX_MESSAGE_BYTES, MoveInput, MoveMode, PROTOCOL_VERSION, RejectReason, ServerMessage, Shape,
    Wire, decode_hello, decode_journal_entry, encode_hello, encode_journal_entry,
};

const MODES: [EditMode; 4] = [
    EditMode::Dig,
    EditMode::Place,
    EditMode::Smooth,
    EditMode::Flatten,
];
const SHAPES: [Shape; 3] = [Shape::Sphere, Shape::Cube, Shape::Cylinder];
const ALIGNMENTS: [Alignment; 2] = [Alignment::Local, Alignment::World];
const MOVE_MODES: [MoveMode; 4] = [
    MoveMode::Walk,
    MoveMode::Swim,
    MoveMode::Climb,
    MoveMode::Fly,
];
const REASONS: [RejectReason; 9] = [
    RejectReason::BrushTooLarge,
    RejectReason::OutOfRange,
    RejectReason::OutOfReach,
    RejectReason::UnknownMaterial,
    RejectReason::RateLimited,
    RejectReason::VolumeLimited,
    RejectReason::BadRotation,
    RejectReason::TooSoon,
    RejectReason::UnknownBody,
];

// The golden bytes. They were written from the layout in `codec`'s documentation, not from what
// the encoder gave.

/// The version that the golden bytes below are of.
const GOLDEN_VERSION: u16 = 1;

const HELLO: &str = "425658480100";
const EDIT: &str = "01080706050403020100000102020101000000feffffff0403020123000107";
const SPAWN: &str = "0203000000000000000000000000e89740000000000000e0bf0000000000000000";
const INPUT: &str = "03090000000000000001ff00000000000000000000000000000000000000000000f03f05";
const APPLIED: &str =
    "810b0000000000000000000102020101000000feffffff0403020123000107010c00000000000000";
const APPLIED_TO_OTHERS: &str = "810b0000000000000000000102020101000000feffffff040302012300010700";
const REJECTED: &str = "820d0000000000000008";
const BODY: &str = concat!(
    "8303000000000000000e00000000000000",
    "000000000000f83f00000000000004400000000000000cc0",
    "000000000000d03f0000000000000000000000000000d0bf",
    "0203000000000000e83f",
);
const LEASH: &str = concat!(
    "8403000000000000000f00000000000000",
    "000000000000594000000000000069400000000000c07240",
    "0000000000008440",
);
const JOURNAL: &str = "01000b0000000000000000000102020101000000feffffff0403020123000107";

fn golden_op() -> EditOp {
    EditOp {
        body: BodyId::HOME,
        mode: EditMode::Place,
        brush: Brush {
            shape: Shape::Cylinder,
            radius: 0x0102,
        },
        centre: VoxelCoord([1, -2, 0x0102_0304]),
        material: Material(35),
        alignment: Alignment::World,
        rotation: 7,
    }
}

fn client_goldens() -> [(ClientMessage, &'static str); 3] {
    [
        (
            ClientMessage::Edit {
                client_seq: 0x0102_0304_0506_0708,
                op: golden_op(),
            },
            EDIT,
        ),
        (
            ClientMessage::Spawn {
                spawn: 3,
                position: [1530.0, -0.5, 0.0],
            },
            SPAWN,
        ),
        (
            ClientMessage::Input {
                seq: 9,
                input: MoveInput {
                    forward: 1,
                    right: -1,
                    heading: [0.0, 0.0, 1.0],
                    jump: true,
                    run: false,
                    crouch: true,
                    fly: false,
                },
            },
            INPUT,
        ),
    ]
}

fn server_goldens() -> [(ServerMessage, &'static str); 5] {
    [
        (
            ServerMessage::Applied {
                global_seq: 11,
                op: golden_op(),
                ack: Some(12),
            },
            APPLIED,
        ),
        (
            ServerMessage::Applied {
                global_seq: 11,
                op: golden_op(),
                ack: None,
            },
            APPLIED_TO_OTHERS,
        ),
        (
            ServerMessage::Rejected {
                client_seq: 13,
                reason: RejectReason::UnknownBody,
            },
            REJECTED,
        ),
        (
            ServerMessage::Body {
                spawn: 3,
                applied: 14,
                state: BodyState {
                    position: [1.5, 2.5, -3.5],
                    velocity: [0.25, 0.0, -0.25],
                    grounded: false,
                    crouching: true,
                    mode: MoveMode::Fly,
                    stamina: 0.75,
                },
            },
            BODY,
        ),
        (
            ServerMessage::Leash {
                spawn: 3,
                from: 15,
                leash: Leash {
                    centre: [100.0, 200.0, 300.0],
                    radius: 640.0,
                },
            },
            LEASH,
        ),
    ]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
        .collect()
}

const CHANGED: &str = "the wire format changed: give it a new PROTOCOL_VERSION, and new golden \
                       bytes for that version";

#[test]
fn golden_every_message_has_the_bytes_of_this_version() {
    assert_eq!(
        PROTOCOL_VERSION, GOLDEN_VERSION,
        "new golden bytes are owed"
    );
    for (message, golden) in client_goldens() {
        assert_eq!(hex(&message.encode()), golden, "{message:?}: {CHANGED}");
        assert_eq!(ClientMessage::decode(&unhex(golden)), Ok(message));
    }
    for (message, golden) in server_goldens() {
        assert_eq!(hex(&message.encode()), golden, "{message:?}: {CHANGED}");
        assert_eq!(ServerMessage::decode(&unhex(golden)), Ok(message));
    }
    assert_eq!(hex(&encode_hello()), HELLO, "{CHANGED}");
    assert_eq!(decode_hello(&unhex(HELLO)), Ok(()));
    assert_eq!(
        hex(&encode_journal_entry(11, &golden_op())),
        JOURNAL,
        "{CHANGED}"
    );
    assert_eq!(decode_journal_entry(&unhex(JOURNAL)), Ok((11, golden_op())));
}

/// The golden messages hold one value of each enum; this holds the number of every value.
#[test]
fn golden_every_value_of_an_enum_has_its_number() {
    let edit = |op: EditOp| ClientMessage::Edit { client_seq: 0, op }.encode();
    for (number, mode) in (0..).zip(MODES) {
        assert_eq!(
            edit(EditOp {
                mode,
                ..golden_op()
            })[11],
            number,
            "{mode:?}"
        );
    }
    for (number, shape) in (0..).zip(SHAPES) {
        let brush = Brush { shape, radius: 1 };
        assert_eq!(
            edit(EditOp {
                brush,
                ..golden_op()
            })[12],
            number,
            "{shape:?}"
        );
    }
    for (number, alignment) in (0..).zip(ALIGNMENTS) {
        let op = EditOp {
            alignment,
            ..golden_op()
        };
        assert_eq!(edit(op)[29], number, "{alignment:?}");
    }
    for (number, reason) in (0..).zip(REASONS) {
        let message = ServerMessage::Rejected {
            client_seq: 0,
            reason,
        };
        assert_eq!(message.encode()[9], number, "{reason:?}");
    }
    for (number, mode) in (0..).zip(MOVE_MODES) {
        let message = ServerMessage::Body {
            spawn: 0,
            applied: 0,
            state: BodyState {
                position: [0.0; 3],
                velocity: [0.0; 3],
                grounded: false,
                crouching: false,
                mode,
                stamina: 0.0,
            },
        };
        assert_eq!(message.encode()[66], number, "{mode:?}");
    }
}

/// SplitMix64: the same cases every run, on every platform.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut mixed = self.0;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        mixed ^ (mixed >> 31)
    }

    fn pick<T: Copy>(&mut self, of: &[T]) -> T {
        of[(self.next() % of.len() as u64) as usize]
    }

    fn flag(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// Any finite `f64`: the extremes, the zeroes and the subnormals among them.
    fn f64(&mut self) -> f64 {
        loop {
            let value = match self.next() % 4 {
                0 => self.pick(&[0.0, -0.0, f64::MAX, f64::MIN, f64::from_bits(1)]),
                _ => f64::from_bits(self.next()),
            };
            if value.is_finite() {
                return value;
            }
        }
    }

    fn point(&mut self) -> [f64; 3] {
        [self.f64(), self.f64(), self.f64()]
    }

    fn op(&mut self) -> EditOp {
        EditOp {
            body: BodyId(self.next() as u16),
            mode: self.pick(&MODES),
            brush: Brush {
                shape: self.pick(&SHAPES),
                radius: self.next() as u16,
            },
            centre: VoxelCoord([self.next() as i32, self.next() as i32, self.next() as i32]),
            material: Material(self.next() as u16),
            alignment: self.pick(&ALIGNMENTS),
            rotation: self.next() as u8,
        }
    }

    fn client_message(&mut self) -> ClientMessage {
        match self.next() % 3 {
            0 => ClientMessage::Edit {
                client_seq: self.next(),
                op: self.op(),
            },
            1 => ClientMessage::Spawn {
                spawn: self.next(),
                position: self.point(),
            },
            _ => ClientMessage::Input {
                seq: self.next(),
                input: MoveInput {
                    forward: self.next() as i8,
                    right: self.next() as i8,
                    heading: self.point(),
                    jump: self.flag(),
                    run: self.flag(),
                    crouch: self.flag(),
                    fly: self.flag(),
                },
            },
        }
    }

    fn server_message(&mut self) -> ServerMessage {
        match self.next() % 4 {
            0 => ServerMessage::Applied {
                global_seq: self.next(),
                op: self.op(),
                ack: self.flag().then(|| self.next()),
            },
            1 => ServerMessage::Rejected {
                client_seq: self.next(),
                reason: self.pick(&REASONS),
            },
            2 => ServerMessage::Body {
                spawn: self.next(),
                applied: self.next(),
                state: BodyState {
                    position: self.point(),
                    velocity: self.point(),
                    grounded: self.flag(),
                    crouching: self.flag(),
                    mode: self.pick(&MOVE_MODES),
                    stamina: self.f64(),
                },
            },
            _ => ServerMessage::Leash {
                spawn: self.next(),
                from: self.next(),
                leash: Leash {
                    centre: self.point(),
                    radius: self.f64(),
                },
            },
        }
    }
}

#[test]
fn every_message_round_trips() {
    let mut dice = Dice(1);
    for _ in 0..20_000 {
        let message = dice.client_message();
        let bytes = message.encode();
        let back = ClientMessage::decode(&bytes).unwrap();
        assert_eq!(back, message);
        // `==` takes -0.0 for 0.0: the bytes hold them apart.
        assert_eq!(back.encode(), bytes);

        let message = dice.server_message();
        let bytes = message.encode();
        let back = ServerMessage::decode(&bytes).unwrap();
        assert_eq!(back, message);
        assert_eq!(back.encode(), bytes);

        let (seq, op) = (dice.next(), dice.op());
        assert_eq!(
            decode_journal_entry(&encode_journal_entry(seq, &op)),
            Ok((seq, op))
        );
    }
}

#[test]
fn a_nan_crosses_with_its_bits() {
    let nan = f64::from_bits(0x7FF8_0000_DEAD_BEEF);
    let message = ClientMessage::Spawn {
        spawn: 1,
        position: [nan, -nan, f64::INFINITY],
    };
    let Ok(ClientMessage::Spawn { position, .. }) = ClientMessage::decode(&message.encode()) else {
        panic!("not a Spawn");
    };
    assert_eq!(
        position.map(f64::to_bits),
        [nan, -nan, f64::INFINITY].map(f64::to_bits)
    );
}

/// Gives `bytes` to every decoder: none may panic, and what one takes is what it would write.
fn decode_all(bytes: &[u8]) -> usize {
    let mut taken = 0;
    if let Ok(message) = ClientMessage::decode(bytes) {
        assert_eq!(*message.encode(), *bytes);
        taken += 1;
    }
    if let Ok(message) = ServerMessage::decode(bytes) {
        assert_eq!(*message.encode(), *bytes);
        taken += 1;
    }
    if decode_hello(bytes).is_ok() {
        assert_eq!(*encode_hello(), *bytes);
        taken += 1;
    }
    if let Ok((seq, op)) = decode_journal_entry(bytes) {
        assert_eq!(*encode_journal_entry(seq, &op), *bytes);
        taken += 1;
    }
    taken
}

#[test]
fn random_and_damaged_bytes_never_panic() {
    let mut dice = Dice(2);
    let tags = [0x01, 0x02, 0x03, 0x81, 0x82, 0x83, 0x84, b'B'];
    let mut taken = 0;
    for _ in 0..100_000 {
        // Random bytes, half of them behind a tag that there is.
        let len = (dice.next() % (MAX_MESSAGE_BYTES as u64 + 20)) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| dice.next() as u8).collect();
        if let Some(first) = bytes.first_mut()
            && dice.flag()
        {
            *first = dice.pick(&tags);
        }
        decode_all(&bytes);
        // A message with a byte or two changed, which gets further in.
        let mut bytes = if dice.flag() {
            dice.client_message().encode().to_vec()
        } else {
            dice.server_message().encode().to_vec()
        };
        for _ in 0..=dice.next() % 2 {
            let at = (dice.next() % bytes.len() as u64) as usize;
            bytes[at] = dice.next() as u8;
        }
        taken += decode_all(&bytes);
    }
    assert!(
        taken > 10_000,
        "the damaged messages did not get in: {taken}"
    );
}

#[test]
fn a_message_cut_short_or_with_bytes_to_spare_is_an_error() {
    let client = client_goldens().map(|(message, _)| message.encode());
    for bytes in client {
        for len in 0..bytes.len() {
            assert_eq!(
                ClientMessage::decode(&bytes[..len]),
                Err(DecodeError::Truncated),
                "{len} of {bytes:?}"
            );
        }
        let long = [&*bytes, &[0]].concat();
        assert_eq!(
            ClientMessage::decode(&long),
            Err(DecodeError::TrailingBytes)
        );
    }
    let server = server_goldens().map(|(message, _)| message.encode());
    for bytes in server {
        for len in 0..bytes.len() {
            assert_eq!(
                ServerMessage::decode(&bytes[..len]),
                Err(DecodeError::Truncated),
                "{len} of {bytes:?}"
            );
        }
        let long = [&*bytes, &[0]].concat();
        assert_eq!(
            ServerMessage::decode(&long),
            Err(DecodeError::TrailingBytes)
        );
    }
    for len in 0..encode_hello().len() {
        assert_eq!(
            decode_hello(&encode_hello()[..len]),
            Err(DecodeError::Truncated)
        );
    }
}

#[test]
fn input_longer_than_the_bound_is_refused_unread() {
    let len = MAX_MESSAGE_BYTES + 1;
    let bytes = vec![0x01; len];
    let why = DecodeError::TooLong { len };
    assert_eq!(ClientMessage::decode(&bytes), Err(why));
    assert_eq!(ServerMessage::decode(&bytes), Err(why));
    assert_eq!(decode_hello(&bytes), Err(why));
    assert_eq!(decode_journal_entry(&bytes), Err(why));
}

#[test]
fn a_message_of_the_other_direction_is_an_error() {
    for (message, _) in client_goldens() {
        assert!(ServerMessage::decode(&message.encode()).is_err());
    }
    for (message, _) in server_goldens() {
        assert!(ClientMessage::decode(&message.encode()).is_err());
    }
}

#[test]
fn another_version_is_refused_and_says_which() {
    let other = PROTOCOL_VERSION + 1;
    let why = Err(DecodeError::UnsupportedVersion { got: other });
    let mut hello = encode_hello().to_vec();
    hello[4..6].copy_from_slice(&other.to_le_bytes());
    assert_eq!(decode_hello(&hello), why.map(|()| ()));
    let mut entry = encode_journal_entry(1, &golden_op()).to_vec();
    entry[..2].copy_from_slice(&other.to_le_bytes());
    assert_eq!(decode_journal_entry(&entry), why.map(|()| (0, golden_op())));
    assert_eq!(
        DecodeError::UnsupportedVersion { got: other }.to_string(),
        "protocol version 2 is not supported: this build speaks version 1"
    );
}

/// What encoding and decoding cost, for the report: run with `--release --run-ignored only`.
#[test]
#[ignore = "a timing, not a check"]
fn the_cost_of_the_codec() {
    use std::hint::black_box;
    use std::time::Instant;

    let report = |what: &str, run: &mut dyn FnMut()| {
        const RUNS: u32 = 10_000_000;
        let started = Instant::now();
        for _ in 0..RUNS {
            run();
        }
        let each = started.elapsed().as_secs_f64() * 1e9 / f64::from(RUNS);
        println!("{what}: {each:.1} ns");
    };
    for (message, _) in client_goldens() {
        let bytes = message.encode();
        report(
            &format!("encode and decode {} bytes", bytes.len()),
            &mut || {
                black_box(ClientMessage::decode(&black_box(message).encode()).unwrap());
            },
        );
    }
    for (message, _) in server_goldens() {
        let bytes = message.encode();
        report(
            &format!("encode and decode {} bytes", bytes.len()),
            &mut || {
                black_box(ServerMessage::decode(&black_box(message).encode()).unwrap());
            },
        );
    }
    // A frame's messages in the single-player game, over the loopback: an input there, the body
    // back.
    let (client, server) = net::loopback();
    let (input, _) = client_goldens()[2];
    let (body, _) = server_goldens()[3];
    report(
        "a frame over the loopback: input there, body back",
        &mut || {
            client.send(black_box(input)).unwrap();
            black_box(server.try_recv().unwrap());
            server.send(black_box(body)).unwrap();
            black_box(client.try_recv().unwrap());
        },
    );
}
