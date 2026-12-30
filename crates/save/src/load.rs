//! Loading a Save and replaying its Journal (#62).

use std::collections::BTreeSet;

use brick_store::{BrickCoord, BrickStore};
use net::BodyId;
use sim::persist::PlayerRecord;

use crate::schema::{BodyRecord, ClockRecord, DivergedBrick, JournalRecord, Meta};
use crate::writer::SaveError;

/// Everything a Save holds: its metadata and bodies, the checkpoint's players, clock and diverged
/// bricks, and the Journal entries after the checkpoint.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadedSave {
    pub meta: Meta,
    pub bodies: Vec<BodyRecord>,
    pub players: Vec<(u8, PlayerRecord)>,
    pub clock: Option<ClockRecord>,
    pub bricks: Vec<DivergedBrick>,
    pub journal: Vec<JournalRecord>,
    /// How many damaged Journal rows were dropped from the tail when opening.
    pub dropped_journal: usize,
    /// The latest `global_seq` in the Save (checkpoint or Journal), for the server to continue
    /// numbering Edits from.
    pub last_seq: u64,
}

/// What the client restores into its own state from a loaded Save.
#[derive(Clone, Debug, PartialEq)]
pub struct Restored {
    pub player: Option<PlayerRecord>,
    pub clock: Option<ClockRecord>,
}

impl LoadedSave {
    /// The first player's record and the World clock, ready to restore into the game.
    pub fn restored(&self) -> Restored {
        Restored {
            player: self
                .players
                .iter()
                .find(|(id, _)| *id == 0)
                .map(|(_, record)| *record),
            clock: self.clock.clone(),
        }
    }
}

/// Applies a loaded Save to `store`: first the checkpoint's diverged bricks, then the Journal
/// replayed in order through the same `sim::apply` path a live session uses. The store must be
/// the world the Save's seed and generator make (for the home body).
pub fn apply_to_store(loaded: &LoadedSave, store: &mut BrickStore) -> Result<(), SaveError> {
    apply_to_store_collect(loaded, store).map(|_| ())
}

/// [`apply_to_store`], also returning every brick that became diverged (the checkpoint's bricks
/// and the bricks the replayed Journal touched), for the server to checkpoint later.
pub fn apply_to_store_collect(
    loaded: &LoadedSave,
    store: &mut BrickStore,
) -> Result<Vec<BrickCoord>, SaveError> {
    let mut changed = BTreeSet::new();
    for brick in &loaded.bricks {
        if brick.body != BodyId::HOME {
            return Err(SaveError::Corrupt(format!(
                "brick at {:?} belongs to body {} and cannot be applied to the home Planet",
                brick.coord, brick.body.0
            )));
        }
        store.insert(brick.coord, brick.brick.clone());
        changed.insert(brick.coord);
    }
    for entry in &loaded.journal {
        let (seq, op) = net::decode_journal_entry(&entry.bytes).map_err(|error| {
            SaveError::Corrupt(format!(
                "Journal entry {} does not decode: {error}",
                entry.seq
            ))
        })?;
        if seq != entry.seq || op.body != entry.body {
            return Err(SaveError::Corrupt(format!(
                "Journal entry {} does not match its row",
                entry.seq
            )));
        }
        if op.body != BodyId::HOME {
            return Err(SaveError::Corrupt(format!(
                "Journal entry {} edits body {}, not the home Planet",
                entry.seq, op.body.0
            )));
        }
        // Apply without refreshing the LOD for every entry; one refresh covers them all below.
        let plan = sim::plan_bricks(store, &op);
        let undo = sim::write_plan_from(store, &plan, None, None);
        changed.extend(undo.bricks());
    }
    if !changed.is_empty() {
        store.refresh_lod(changed.iter().copied());
    }
    Ok(changed.into_iter().collect())
}
