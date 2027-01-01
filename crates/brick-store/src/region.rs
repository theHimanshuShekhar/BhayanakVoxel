//! Ground made by region (#768, #562): a region is an aligned cube of bricks of one level, 8 a
//! side by default. This is what the loader and a maker of regions say to each other.
//!
//! **Who makes ground.** The CPU always can: it is the loader's own queue and workers, which make
//! a region one [`Family`] at a time ([`Family::make`]), so that near ground comes first and a slow
//! region holds nothing back. A [`RegionMaker`] is another maker, such as the GPU, that the loader
//! offers regions to first. What it cannot make, or no longer can, the CPU makes. A maker changes
//! who makes the ground, never what the ground is (ADR 0003).
//!
//! **What a maker is asked.** A [`Region`] and the families of it that are wanted: the eight
//! bricks under one brick of the level above. A region of 8 bricks a side holds 4³ of them. Only
//! the wanted ones are in the ask.
//!
//! **What it answers.** A [`Family`] for each one asked: the bricks that are not air and can be
//! seen (each is one Material or mixed), whether each is solid all the way down, which of the
//! eight are air or solid. A maker that has the bricks
//! already gets the rules that leave bricks out exactly right by calling [`Family::make`] with a
//! source that hands back its bricks and passes every other question to the CPU's source.

use std::fmt::Debug;
use std::sync::Arc;

use crate::brick::Brick;
use crate::coord::BrickCoord;
use crate::lod::{BrickSource, ChildAnswers, children_generated_plants, children_water};
use crate::water::WaterEntry;

/// A cube of bricks of one level: `1 << shift` bricks a side, `coord` counted in regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Region {
    /// The level of the bricks made.
    pub level: usize,
    pub coord: [i32; 3],
    /// Bricks along each edge, as a shift (3 for 8).
    pub shift: u32,
}

impl Region {
    /// The region of `1 << shift` bricks a side (at least 2) that holds the family under
    /// `parent`, a brick of level `level` (at least 1).
    pub fn of_family(level: usize, parent: BrickCoord, shift: u32) -> Self {
        assert!(level > 0 && shift > 0, "a region holds whole families");
        Self {
            level: level - 1,
            coord: parent.0.map(|c| c >> (shift - 1)),
            shift,
        }
    }
}

/// One family that a region's ask wants: the eight bricks under `parent`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FamilyAsk {
    /// A brick of the level above the region's.
    pub parent: BrickCoord,
    /// The children that are held already, which are not to be made: bit `i` for the `i`th of
    /// [`BrickCoord::children`].
    pub held: u8,
}

/// A region to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionAsk {
    /// Names this ask: the answer and a cancel say it back. Never used twice.
    pub id: u64,
    pub region: Region,
    /// The Edit epoch at the ask (#144). Ground comes from the seed, not from Edits, so a maker
    /// need not look at it: the loader throws away an answer that an Edit has overtaken.
    pub epoch: u64,
    /// Less is sooner. It compares asks of one batch and of later ones.
    pub urgency: u64,
    /// The families wanted, at least one.
    pub families: Vec<FamilyAsk>,
}

/// What a source says of the eight bricks under one brick, and what there is of them.
#[derive(Clone, Debug)]
pub struct Family {
    pub parent: BrickCoord,
    /// The bricks that are not air, were not held and can be drawn, each with whether it is solid
    /// all the way down ([`crate::BrickStore::hold_ground_children_with_water`]).
    pub bricks: Vec<(BrickCoord, Brick, bool)>,
    /// The water entries of those bricks that have one (#366).
    pub water: Vec<(BrickCoord, WaterEntry)>,
    /// The children that have a Plant pass to come (#431).
    pub plants: Vec<BrickCoord>,
    /// Which of the eight are solid or air all the way down, held or not.
    pub answers: ChildAnswers,
    /// How many bricks were built for it, kept or not: a counter, not part of the ground.
    pub generated: usize,
}

impl Family {
    /// The family under `parent`, a brick of level `level` (at least 1), as `source` gives it,
    /// leaving out the children in the bit mask `held`. It reads only the source, so it can run on
    /// any thread.
    pub fn make(source: &dyn BrickSource, level: usize, parent: BrickCoord, held: u8) -> Self {
        let children = parent.children();
        let skip = |c: BrickCoord| {
            children
                .iter()
                .position(|&k| k == c)
                .is_some_and(|i| held >> i & 1 == 1)
        };
        let (bricks, plants, generated) = children_generated_plants(source, level, parent, skip);
        let water = children_water(source, level - 1, &bricks);
        Self {
            parent,
            water,
            plants,
            // Asked here, where what generated the bricks has just asked most of it, and not by
            // the thread that holds them (#544).
            answers: ChildAnswers::of(source, level, parent),
            bricks,
            generated,
        }
    }
}

/// An answer to one [`RegionAsk`].
#[derive(Clone, Debug)]
pub struct RegionDone {
    /// The ask's id.
    pub id: u64,
    /// One family for each one asked, in any order; `None` if this maker cannot make the region
    /// (it holds a river, say), which the CPU then does.
    pub families: Option<Vec<Family>>,
}

/// Asks a maker for one of its asks back, by id, from any thread: true if the maker had not begun
/// to make it, and then it never does ([`RegionMaker::withdraw`]).
pub type Withdraw = Arc<dyn Fn(u64) -> bool + Send + Sync>;

/// What [`RegionMaker::poll`] found.
#[derive(Debug)]
pub enum MakerPoll {
    /// A region is finished, or refused. Answers come in any order.
    Done(RegionDone),
    /// Nothing is finished **yet**: ask again later.
    NotYet,
    /// The maker is **gone** (its device is lost, or its thread ended) and answers nothing more.
    /// The loader drops it, and the CPU makes all it had not answered.
    Gone,
}

/// Something that makes ground by region and answers later. No call may block: the loader makes
/// them on the thread that the frames wait for.
///
/// A maker that cannot go on must say [`MakerPoll::Gone`], not [`MakerPoll::NotYet`] for ever: the
/// loader waits for an answer as long as the maker says it is coming.
pub trait RegionMaker: Debug + Send {
    /// How many regions it wants in flight at once. The loader asks for no more.
    fn wanted_in_flight(&self) -> usize;

    /// Whether it may be asked for regions of bricks of `level` at all. The loader keeps the
    /// others for the CPU, without the round trip of a refusal.
    fn takes(&self, _level: usize) -> bool {
        true
    }

    /// Takes a batch of regions, the most urgent first. A maker that works on them in turn takes
    /// the one of the least [`RegionAsk::urgency`] next, of this batch and of earlier ones.
    fn ask(&mut self, batch: Vec<RegionAsk>);

    /// How the loader asks for an ask back before a worker that has nothing else to do makes it
    /// (#562), so that no worker makes what the maker is making. `None`: any ask may be taken
    /// back.
    fn withdraw(&self) -> Option<Withdraw> {
        None
    }

    /// The asks of these ids are no longer wanted. A maker may still answer them; the answer is
    /// ignored.
    fn cancel(&mut self, ids: &[u64]);

    /// The next answer, if one is ready.
    fn poll(&mut self) -> MakerPoll;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_holds_the_families_of_its_cube() {
        // 8 bricks a side are 4 parents a side, and a region coordinate counts regions.
        let at = |x| Region::of_family(1, BrickCoord([x, 0, -1]), 3);
        assert_eq!(at(0), at(3));
        assert_ne!(at(3), at(4));
        assert_eq!(at(-4), at(-1));
        assert_eq!(at(0).level, 0);
        assert_eq!(at(5).coord, [1, 0, -1]);
    }
}
