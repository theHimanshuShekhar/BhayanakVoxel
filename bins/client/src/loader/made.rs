//! What the workers and an outside maker of regions have made and the frame thread has not taken in
//! (#562): taken the most urgent first, whoever made it. A maker that is faster than the frame
//! thread always has something ready, so one source must not come before the other.

use std::collections::BTreeMap;

use super::{MAX_AHEAD, Sent};

/// Every this many takes is of the one that has waited longest, so that none waits for ever behind a
/// stream of more urgent ones: a worker's counts against [`MAX_AHEAD`] until it is taken.
const OLDEST_EVERY: u64 = 8;

/// The families of an outside maker that may wait here, by the machine's memory: a family is 8 bricks
/// of at most about 1 KiB each, and one region's answer may pass it.
pub(super) fn most_outside(profile: &machine::Profile) -> usize {
    let by_memory = usize::try_from(profile.memory / (16 * machine::MIB)).unwrap_or(usize::MAX);
    by_memory.clamp(MAX_AHEAD, 8 * MAX_AHEAD)
}

#[derive(Default)]
pub(super) struct Made {
    /// By urgency, less being sooner, then by the order they came.
    waiting: BTreeMap<(u64, u64), Sent>,
    /// The urgency of each, by the order they came.
    oldest: BTreeMap<u64, u64>,
    came: u64,
    taken: u64,
    /// Those that do not count in `ahead`: an outside maker's, and what was dropped for it.
    outside: usize,
}

impl Made {
    pub fn push(&mut self, sent: Sent) {
        self.outside += usize::from(!sent.ahead);
        self.oldest.insert(self.came, sent.urgency);
        self.waiting.insert((sent.urgency, self.came), sent);
        self.came += 1;
    }

    pub fn pop(&mut self) -> Option<Sent> {
        self.taken += 1;
        let at = if self.taken.is_multiple_of(OLDEST_EVERY) {
            let (&came, &urgency) = self.oldest.first_key_value()?;
            (urgency, came)
        } else {
            *self.waiting.first_key_value()?.0
        };
        self.oldest.remove(&at.1);
        let sent = self.waiting.remove(&at)?;
        self.outside -= usize::from(!sent.ahead);
        Some(sent)
    }

    /// How many wait that an outside maker made.
    pub fn outside(&self) -> usize {
        self.outside
    }
}
