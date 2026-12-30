//! The graphics card the game draws with, and how much memory it has (#646).
//!
//! This crate has no graphics library, so the program that draws reads the card (`render::
//! read_card`, which asks the adapter that its renderers will use) and hands what it said in here:
//! [`expect_card`] before the first read of the profile, [`CardReport::report`] when the answer is
//! in. A program that never asks (the server, a test) knows no card, and nothing waits.
//!
//! [`crate::profile`] waits for the report, so that every budget is worked out with the card known.
//! The thread counts do not (they do not depend on it), so the program goes on loading meanwhile.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::{GIB, MIB};

/// What sort of adapter a card is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardKind {
    /// A card with memory of its own.
    Discrete,
    /// A GPU that shares the PC's memory.
    Integrated,
    /// A renderer on the processor (llvmpipe).
    Software,
    /// A virtual GPU, or one that does not say.
    Other,
}

/// One heap of memory that the adapter shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Heap {
    /// Its size in bytes: all of it, not what is free.
    pub bytes: u64,
    /// Whether it is the card's own memory (Vulkan's `DEVICE_LOCAL`).
    pub device_local: bool,
}

/// What the adapter the game draws with says of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub kind: CardKind,
    pub heaps: Vec<Heap>,
}

/// A card's memory is counted in whole multiples of this, so that a 4 GB card that reports a
/// little under 4 GiB (a 4090's 24564 MiB, or what is left beside a 256 MiB window that the
/// processor sees) is not a card short of 4 GiB.
const STEP: u64 = 512 * MIB;

impl Card {
    /// The memory of the card's own, in bytes, as it says it: the biggest device-local heap, so
    /// that the small one that a card shows the processor (the BAR) does not count twice. `None`
    /// for anything but a discrete card (an integrated one shares the PC's memory, and a software
    /// one has none), and for a card with no such heap.
    pub fn dedicated_bytes(&self) -> Option<u64> {
        if self.kind != CardKind::Discrete {
            return None;
        }
        self.heaps
            .iter()
            .filter(|heap| heap.device_local)
            .map(|heap| heap.bytes)
            .max()
            .filter(|&bytes| bytes > 0)
    }

    /// What the profile counts the card's memory as: [`Card::dedicated_bytes`] up to the next
    /// 512 MiB, so that a threshold at a card's size is not missed by what the driver keeps.
    pub fn video_memory(&self) -> Option<u64> {
        self.dedicated_bytes()
            .map(|bytes| bytes.next_multiple_of(STEP))
    }

    /// The card in a few words, for the log.
    pub fn describe(&self) -> String {
        match (self.dedicated_bytes(), self.video_memory()) {
            (Some(own), Some(counted)) => format!(
                "{}, {} MiB of its own (counted as {:.1} GiB)",
                self.name,
                own / MIB,
                counted as f64 / GIB as f64
            ),
            _ => {
                let why = match self.kind {
                    CardKind::Discrete => "does not say how much memory it has",
                    CardKind::Integrated => "integrated, shares the PC's memory",
                    CardKind::Software => "a software renderer",
                    CardKind::Other => "not a discrete card",
                };
                format!("{} ({why}), video memory not known", self.name)
            }
        }
    }
}

/// Where the card is handed in. One for the process; the tests make their own.
pub(crate) struct Slot {
    expected: AtomicBool,
    card: OnceLock<Option<Card>>,
}

impl Slot {
    pub(crate) const fn new() -> Slot {
        Slot {
            expected: AtomicBool::new(false),
            card: OnceLock::new(),
        }
    }

    pub(crate) fn expect(&self) -> CardReport<'_> {
        self.expected.store(true, Ordering::SeqCst);
        CardReport { slot: self }
    }

    /// The card, waiting for the report if one was promised.
    pub(crate) fn get(&self) -> Option<&Card> {
        if self.expected.load(Ordering::SeqCst) {
            self.card.wait().as_ref()
        } else {
            self.card.get().and_then(Option::as_ref)
        }
    }
}

static SLOT: Slot = Slot::new();

/// The promise of [`expect_card`]. Dropped without a report (the read failed or panicked), it says
/// that the card is not known, so that nothing waits for ever.
pub struct CardReport<'a> {
    slot: &'a Slot,
}

impl CardReport<'_> {
    /// What the adapter said (`None`: there is none). The first report is the one that counts.
    pub fn report(self, card: Option<Card>) {
        // A second report (two calls of `expect_card`) changes nothing.
        let _ = self.slot.card.set(card);
    }
}

impl Drop for CardReport<'_> {
    fn drop(&mut self) {
        let _ = self.slot.card.set(None);
    }
}

/// Says that the card is being read: from here [`crate::profile`] waits for the report. Call it
/// before the profile is first read, or the report comes too late to count.
pub fn expect_card() -> CardReport<'static> {
    SLOT.expect()
}

/// The card that was reported, waiting for it if one was promised.
pub fn card() -> Option<&'static Card> {
    SLOT.get()
}
