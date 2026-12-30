//! What the simulation hands to a Save (#62): the Journal entry of every accepted Edit and the
//! diverged bricks of a checkpoint, plus the frame thread's player and clock records.
//!
//! The types live here, in `sim`, so that the server can send them without depending on the
//! `save` crate's SQLite code; the `save` crate owns the writer thread and the database.

use std::sync::mpsc::Sender;

use brick_store::{Brick, BrickCoord, Material};
use net::{Alignment, BodyId, EditMode};

/// How often the server checkpoints, in ticks: about once a minute at [`crate::TICK_RATE_HZ`].
pub const CHECKPOINT_TICKS: u64 = crate::TICK_RATE_HZ as u64 * 60;

/// The most diverged bricks the server copies for a checkpoint in one tick. Bounds the tick's
/// share of a checkpoint so that it never stalls a tick past its budget.
pub const CHECKPOINT_BRICKS_PER_TICK: usize = 32;

/// Which camera the player was using when the Save was last written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CameraMode {
    /// Walking as the character.
    Walking,
    /// The noclip debug camera.
    Noclip,
}

/// One player's saved record: its body, place, orientation, flight, tool and camera mode (#62).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerRecord {
    pub body: BodyId,
    pub position: [f64; 3],
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    pub fly: bool,
    pub tool: EditMode,
    pub shape: net::Shape,
    pub radius: u16,
    pub alignment: Alignment,
    pub material: Material,
    pub camera_mode: CameraMode,
}

/// The bricks a checkpoint writes, and the Journal sequence number it covers.
#[derive(Clone, Debug, PartialEq)]
pub struct Checkpoint {
    /// Every Edit with `global_seq <= through_seq` is covered by these bricks.
    pub through_seq: u64,
    /// All diverged bricks, ascending by coordinate.
    pub bricks: Vec<(BrickCoord, Brick)>,
}

/// What the simulation and the frame thread send to the Save writer thread.
#[derive(Debug)]
pub enum SaveCommand {
    /// One accepted Edit as the wire codec's bytes (ADR 0010, #182), appended as it is applied.
    Append {
        body: BodyId,
        global_seq: u64,
        bytes: Vec<u8>,
    },
    /// A checkpoint's diverged bricks; the writer writes them and truncates the Journal in one
    /// transaction with the player and clock records it was last sent.
    Checkpoint(Checkpoint),
    /// The player's latest record (the last place played, tool, flight, camera mode).
    Player { player: u8, record: PlayerRecord },
    /// The World clock's absolute seconds and day length.
    Clock {
        body: BodyId,
        seconds: f64,
        day_length: f64,
    },
    /// Flushes the pending Journal entries now, replying with the result.
    Flush(Sender<Result<(), String>>),
    /// Checkpoints and closes the writer, replying with the result.
    Shutdown(Sender<Result<(), String>>),
}
