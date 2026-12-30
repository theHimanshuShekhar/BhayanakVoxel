//! The wire format: the bytes of every message, of the hello that starts a connection, and of a
//! Journal entry (#182). The loopback carries these bytes today, a transport will carry them in
//! M2, and the Journal (#62, ADR 0010) stores them, so there is one format and not three.
//!
//! **Layout.** Everything is little-endian and fixed-width, with no padding and no `usize`, so the
//! bytes are the same on every platform and Rust version. An `f64` is its IEEE bits, kept exactly
//! (`-0.0` and NaN included). A message is one tag byte and its fields in the order below; an
//! enum is one byte, a group of booleans is one byte of flags, and an `Option` is a byte that is
//! 0 (nothing follows) or 1 (the value follows).
//!
//! | Bytes | Fields |
//! |---|---|
//! | hello | `"BVXH"`, version `u16` |
//! | Journal entry | version `u16`, `global_seq` `u64`, Edit |
//! | `01` Edit | `client_seq` `u64`, Edit |
//! | `02` Spawn | `spawn` `u64`, `position` 3 x `f64` |
//! | `03` Input | `seq` `u64`, `forward` `i8`, `right` `i8`, `heading` 3 x `f64`, flags (jump 1, run 2, crouch 4, fly 8) |
//! | `81` Applied | `global_seq` `u64`, Edit, `ack` `Option<u64>` |
//! | `82` Rejected | `client_seq` `u64`, reason |
//! | `83` Body | `spawn` `u64`, `applied` `u64`, `position` 3 x `f64`, `velocity` 3 x `f64`, flags (grounded 1, crouching 2), mode, `stamina` `f64` |
//! | `84` Leash | `spawn` `u64`, `from` `u64`, `centre` 3 x `f64`, `radius` `f64` |
//! | Edit | body `u16`, mode, shape, radius `u16`, centre 3 x `i32`, material `u16`, alignment, rotation `u8` |
//!
//! **Version rule.** Any change to these bytes, a new message kind or a new value of an enum
//! included, takes a new [`PROTOCOL_VERSION`]; the golden bytes in `tests/codec.rs` fail until
//! it has one. A build speaks one version: a hello or a Journal entry of another is refused with
//! [`DecodeError::UnsupportedVersion`] and nothing after it is read. The hello's layout itself
//! never changes, so that any two builds can tell each other apart.
//!
//! **Decoding** checks the shape of the bytes and not what they mean: an unknown tag or enum
//! value, a missing byte or a spare one is an error, but a rotation of 200 or an Edit of a body
//! that does not exist decodes, and is for the server to turn down. Each value has one encoding,
//! so bytes that decode encode back to themselves. No message has a length or a list in it, so
//! decoding allocates nothing, and input longer than [`MAX_MESSAGE_BYTES`] is refused before it
//! is read.

use std::ops::Deref;

use brick_store::{Material, VoxelCoord};

use crate::{
    Alignment, BodyId, BodyState, Brush, ClientMessage, EditMode, EditOp, Leash, MoveInput,
    MoveMode, RejectReason, ServerMessage, Shape,
};

/// The version of the wire format that this build speaks and writes.
pub const PROTOCOL_VERSION: u16 = 1;

/// The most bytes that any message, hello or Journal entry takes; the longest today is
/// [`ServerMessage::Body`], at 75. Decoding refuses anything longer.
pub const MAX_MESSAGE_BYTES: usize = 80;

/// What every hello starts with.
const HELLO_MAGIC: [u8; 4] = *b"BVXH";

// The tags of the two directions do not overlap, so that a message read as one of the other
// direction is an error and not a wrong message.
const EDIT: u8 = 0x01;
const SPAWN: u8 = 0x02;
const INPUT: u8 = 0x03;
const APPLIED: u8 = 0x81;
const REJECTED: u8 = 0x82;
const BODY: u8 = 0x83;
const LEASH: u8 = 0x84;

/// Why bytes could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Written by a build that speaks another version of the protocol.
    UnsupportedVersion { got: u16 },
    /// A connection that did not start with a hello.
    NotHello,
    /// The bytes end before the message does.
    Truncated,
    /// More than [`MAX_MESSAGE_BYTES`], which no message takes.
    TooLong { len: usize },
    /// Bytes are left over after the message.
    TrailingBytes,
    /// A tag, an enum or a byte of flags holds a value that this version does not have.
    UnknownValue { field: &'static str, value: u8 },
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {
            Self::UnsupportedVersion { got } => write!(
                f,
                "protocol version {got} is not supported: this build speaks version \
                 {PROTOCOL_VERSION}"
            ),
            Self::NotHello => write!(f, "the connection did not start with a hello"),
            Self::Truncated => write!(f, "the message is cut short"),
            Self::TooLong { len } => write!(
                f,
                "{len} bytes is longer than any message ({MAX_MESSAGE_BYTES})"
            ),
            Self::TrailingBytes => write!(f, "bytes are left over after the message"),
            Self::UnknownValue { field, value } => write!(f, "unknown {field} {value}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// The bytes of one message, held in place: encoding allocates nothing.
#[derive(Clone, Copy)]
pub struct Encoded {
    bytes: [u8; MAX_MESSAGE_BYTES],
    len: usize,
}

impl Encoded {
    /// `bytes` as they are, for the tests that send what is not a message.
    #[cfg(test)]
    pub(crate) fn from_slice(bytes: &[u8]) -> Self {
        let mut encoded = Self::new();
        encoded.bytes[..bytes.len()].copy_from_slice(bytes);
        encoded.len = bytes.len();
        encoded
    }

    fn new() -> Self {
        Self {
            bytes: [0; MAX_MESSAGE_BYTES],
            len: 0,
        }
    }

    fn put<const N: usize>(&mut self, bytes: [u8; N]) {
        self.bytes[self.len..self.len + N].copy_from_slice(&bytes);
        self.len += N;
    }

    fn u8(&mut self, value: u8) {
        self.put([value]);
    }

    fn u16(&mut self, value: u16) {
        self.put(value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.put(value.to_le_bytes());
    }

    fn f64(&mut self, value: f64) {
        self.put(value.to_bits().to_le_bytes());
    }

    fn point(&mut self, point: [f64; 3]) {
        for value in point {
            self.f64(value);
        }
    }

    // The fields are named one by one, so that a field added to a type does not compile until it
    // is in the format.
    fn edit(&mut self, op: &EditOp) {
        let EditOp {
            body,
            mode,
            brush: Brush { shape, radius },
            centre,
            material,
            alignment,
            rotation,
        } = *op;
        self.u16(body.0);
        self.u8(match mode {
            EditMode::Dig => 0,
            EditMode::Place => 1,
            EditMode::Smooth => 2,
            EditMode::Flatten => 3,
        });
        self.u8(match shape {
            Shape::Sphere => 0,
            Shape::Cube => 1,
            Shape::Cylinder => 2,
        });
        self.u16(radius);
        for axis in centre.0 {
            self.put(axis.to_le_bytes());
        }
        self.u16(material.0);
        self.u8(match alignment {
            Alignment::Local => 0,
            Alignment::World => 1,
        });
        self.u8(rotation);
    }

    fn input(&mut self, input: &MoveInput) {
        let MoveInput {
            forward,
            right,
            heading,
            jump,
            run,
            crouch,
            fly,
        } = *input;
        self.put(forward.to_le_bytes());
        self.put(right.to_le_bytes());
        self.point(heading);
        self.u8(u8::from(jump) | u8::from(run) << 1 | u8::from(crouch) << 2 | u8::from(fly) << 3);
    }

    fn body_state(&mut self, state: &BodyState) {
        let BodyState {
            position,
            velocity,
            grounded,
            crouching,
            mode,
            stamina,
        } = *state;
        self.point(position);
        self.point(velocity);
        self.u8(u8::from(grounded) | u8::from(crouching) << 1);
        self.u8(match mode {
            MoveMode::Walk => 0,
            MoveMode::Swim => 1,
            MoveMode::Climb => 2,
            MoveMode::Fly => 3,
        });
        self.f64(stamina);
    }

    fn reason(&mut self, reason: RejectReason) {
        self.u8(match reason {
            RejectReason::BrushTooLarge => 0,
            RejectReason::OutOfRange => 1,
            RejectReason::OutOfReach => 2,
            RejectReason::UnknownMaterial => 3,
            RejectReason::RateLimited => 4,
            RejectReason::VolumeLimited => 5,
            RejectReason::BadRotation => 6,
            RejectReason::TooSoon => 7,
            RejectReason::UnknownBody => 8,
        });
    }
}

impl Deref for Encoded {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes[..self.len]
    }
}

impl std::fmt::Debug for Encoded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

impl PartialEq for Encoded {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Encoded {}

/// The bytes of a message that are not yet read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        if bytes.len() > MAX_MESSAGE_BYTES {
            return Err(DecodeError::TooLong { len: bytes.len() });
        }
        Ok(Self(bytes))
    }

    /// `value`, if every byte was read in making it.
    fn finish<T>(self, value: T) -> Result<T, DecodeError> {
        if self.0.is_empty() {
            Ok(value)
        } else {
            Err(DecodeError::TrailingBytes)
        }
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let (taken, rest) = self
            .0
            .split_first_chunk::<N>()
            .ok_or(DecodeError::Truncated)?;
        self.0 = rest;
        Ok(*taken)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take::<1>()?[0])
    }

    fn i8(&mut self) -> Result<i8, DecodeError> {
        Ok(i8::from_le_bytes(self.take()?))
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.take()?))
    }

    fn i32(&mut self) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.take()?))
    }

    fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.take()?))
    }

    fn f64(&mut self) -> Result<f64, DecodeError> {
        Ok(f64::from_bits(self.u64()?))
    }

    fn point(&mut self) -> Result<[f64; 3], DecodeError> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }

    /// The entry of `values` that the next byte indexes.
    fn one_of<T: Copy>(&mut self, field: &'static str, values: &[T]) -> Result<T, DecodeError> {
        let value = self.u8()?;
        values
            .get(usize::from(value))
            .copied()
            .ok_or(DecodeError::UnknownValue { field, value })
    }

    /// The next byte as `count` flags, the rest of its bits clear.
    fn flags(&mut self, field: &'static str, count: u32) -> Result<u8, DecodeError> {
        let value = self.u8()?;
        if value >> count != 0 {
            return Err(DecodeError::UnknownValue { field, value });
        }
        Ok(value)
    }

    fn edit(&mut self) -> Result<EditOp, DecodeError> {
        // Each list is in the order of the numbers that the encoder gives.
        Ok(EditOp {
            body: BodyId(self.u16()?),
            mode: self.one_of(
                "Edit mode",
                &[
                    EditMode::Dig,
                    EditMode::Place,
                    EditMode::Smooth,
                    EditMode::Flatten,
                ],
            )?,
            brush: Brush {
                shape: self.one_of("shape", &[Shape::Sphere, Shape::Cube, Shape::Cylinder])?,
                radius: self.u16()?,
            },
            centre: VoxelCoord([self.i32()?, self.i32()?, self.i32()?]),
            material: Material(self.u16()?),
            alignment: self.one_of("alignment", &[Alignment::Local, Alignment::World])?,
            rotation: self.u8()?,
        })
    }

    fn input(&mut self) -> Result<MoveInput, DecodeError> {
        let forward = self.i8()?;
        let right = self.i8()?;
        let heading = self.point()?;
        let flags = self.flags("input flags", 4)?;
        Ok(MoveInput {
            forward,
            right,
            heading,
            jump: flags & 1 != 0,
            run: flags & 2 != 0,
            crouch: flags & 4 != 0,
            fly: flags & 8 != 0,
        })
    }

    fn body_state(&mut self) -> Result<BodyState, DecodeError> {
        let position = self.point()?;
        let velocity = self.point()?;
        let flags = self.flags("body flags", 2)?;
        Ok(BodyState {
            position,
            velocity,
            grounded: flags & 1 != 0,
            crouching: flags & 2 != 0,
            mode: self.one_of(
                "move mode",
                &[
                    MoveMode::Walk,
                    MoveMode::Swim,
                    MoveMode::Climb,
                    MoveMode::Fly,
                ],
            )?,
            stamina: self.f64()?,
        })
    }

    fn reason(&mut self) -> Result<RejectReason, DecodeError> {
        self.one_of(
            "reject reason",
            &[
                RejectReason::BrushTooLarge,
                RejectReason::OutOfRange,
                RejectReason::OutOfReach,
                RejectReason::UnknownMaterial,
                RejectReason::RateLimited,
                RejectReason::VolumeLimited,
                RejectReason::BadRotation,
                RejectReason::TooSoon,
                RejectReason::UnknownBody,
            ],
        )
    }
}

/// A message that has a wire format.
pub trait Wire: Sized {
    /// The message's bytes, in version [`PROTOCOL_VERSION`].
    fn encode(&self) -> Encoded;

    /// The message that `bytes` are, all of them, in version [`PROTOCOL_VERSION`]: the hello of
    /// a connection has settled that the sender speaks it. Never panics, whatever `bytes` are.
    fn decode(bytes: &[u8]) -> Result<Self, DecodeError>;
}

impl Wire for ClientMessage {
    fn encode(&self) -> Encoded {
        let mut out = Encoded::new();
        match *self {
            Self::Edit { client_seq, op } => {
                out.u8(EDIT);
                out.u64(client_seq);
                out.edit(&op);
            }
            Self::Spawn { spawn, position } => {
                out.u8(SPAWN);
                out.u64(spawn);
                out.point(position);
            }
            Self::Input { seq, input } => {
                out.u8(INPUT);
                out.u64(seq);
                out.input(&input);
            }
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut from = Reader::new(bytes)?;
        let message = match from.u8()? {
            EDIT => Self::Edit {
                client_seq: from.u64()?,
                op: from.edit()?,
            },
            SPAWN => Self::Spawn {
                spawn: from.u64()?,
                position: from.point()?,
            },
            INPUT => Self::Input {
                seq: from.u64()?,
                input: from.input()?,
            },
            value => {
                return Err(DecodeError::UnknownValue {
                    field: "client message tag",
                    value,
                });
            }
        };
        from.finish(message)
    }
}

impl Wire for ServerMessage {
    fn encode(&self) -> Encoded {
        let mut out = Encoded::new();
        match *self {
            Self::Applied {
                global_seq,
                op,
                ack,
            } => {
                out.u8(APPLIED);
                out.u64(global_seq);
                out.edit(&op);
                match ack {
                    None => out.u8(0),
                    Some(client_seq) => {
                        out.u8(1);
                        out.u64(client_seq);
                    }
                }
            }
            Self::Rejected { client_seq, reason } => {
                out.u8(REJECTED);
                out.u64(client_seq);
                out.reason(reason);
            }
            Self::Body {
                spawn,
                applied,
                state,
            } => {
                out.u8(BODY);
                out.u64(spawn);
                out.u64(applied);
                out.body_state(&state);
            }
            Self::Leash { spawn, from, leash } => {
                let Leash { centre, radius } = leash;
                out.u8(LEASH);
                out.u64(spawn);
                out.u64(from);
                out.point(centre);
                out.f64(radius);
            }
        }
        out
    }

    fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let mut from = Reader::new(bytes)?;
        let message = match from.u8()? {
            APPLIED => Self::Applied {
                global_seq: from.u64()?,
                op: from.edit()?,
                ack: match from.flags("ack presence", 1)? {
                    0 => None,
                    _ => Some(from.u64()?),
                },
            },
            REJECTED => Self::Rejected {
                client_seq: from.u64()?,
                reason: from.reason()?,
            },
            BODY => Self::Body {
                spawn: from.u64()?,
                applied: from.u64()?,
                state: from.body_state()?,
            },
            LEASH => Self::Leash {
                spawn: from.u64()?,
                from: from.u64()?,
                leash: Leash {
                    centre: from.point()?,
                    radius: from.f64()?,
                },
            },
            value => {
                return Err(DecodeError::UnknownValue {
                    field: "server message tag",
                    value,
                });
            }
        };
        from.finish(message)
    }
}

/// The hello that each end of a connection sends first.
pub fn encode_hello() -> Encoded {
    let mut out = Encoded::new();
    out.put(HELLO_MAGIC);
    out.u16(PROTOCOL_VERSION);
    out
}

/// Whether `bytes` are the hello of a peer that this build can talk to.
pub fn decode_hello(bytes: &[u8]) -> Result<(), DecodeError> {
    let mut from = Reader::new(bytes)?;
    if from.take()? != HELLO_MAGIC {
        return Err(DecodeError::NotHello);
    }
    // The version before anything else: another version's hello may be longer.
    let got = from.u16()?;
    if got != PROTOCOL_VERSION {
        return Err(DecodeError::UnsupportedVersion { got });
    }
    from.finish(())
}

/// One Journal entry: an Edit that the server applied as its `global_seq`, with the version it
/// is written in at its head.
pub fn encode_journal_entry(global_seq: u64, op: &EditOp) -> Encoded {
    let mut out = Encoded::new();
    out.u16(PROTOCOL_VERSION);
    out.u64(global_seq);
    out.edit(op);
    out
}

/// The `global_seq` and Edit of a Journal entry.
pub fn decode_journal_entry(bytes: &[u8]) -> Result<(u64, EditOp), DecodeError> {
    let mut from = Reader::new(bytes)?;
    let got = from.u16()?;
    if got != PROTOCOL_VERSION {
        return Err(DecodeError::UnsupportedVersion { got });
    }
    let entry = (from.u64()?, from.edit()?);
    from.finish(entry)
}
