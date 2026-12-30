//! The ground near a character: the level 0 bricks it can touch, held so that a collision query
//! reads them and never generates one.
//!
//! The client's predictor and the server each keep a [`Ground`] per character, generated from the
//! Planet's seed ([`BrickSource`]). Generation is deterministic, so both hold the same bricks.
//! Where an Edit has changed one, the store holds the changed brick instead, and [`Footing`] reads
//! that first.
//!
//! # The client makes only what a tick touches
//!
//! The server fills a ball ahead of the character (below), because its leash is what it has made.
//! The client does not: its store already holds nearly every level 0 brick near the camera, made
//! by the loader, and making a ball of its own on the frame thread stalled it for 30 to 200 ms
//! (#544). Instead a tick runs on a [`Footing::recording`], which notes every brick that the
//! tick asks for and neither the store nor the ground holds; those are made ([`Ground::make`]) and
//! the tick is run again from where it began, until it asks for nothing that is missing. So the
//! result is exactly that of a ground that held everything, whatever was held, and whatever
//! thread made a brick.
//!
//! # The window
//!
//! The bricks live in a ring buffer of [`SIDE`] bricks a side: a brick is in the slot of its
//! coordinate modulo [`SIDE`], and is held while no brick of another coordinate has taken the
//! slot. So the ground behind a character is evicted by the ground ahead of it, with nothing to
//! track, and the memory is the same however far it walks (see [`Ground::MAX_BYTES`]). A brick is a
//! function of its coordinate, so a slot that holds the coordinate asked for holds the right brick,
//! however old.
//!
//! # Filling it (the server's)
//!
//! The ground fills a ball of [`REACH`] Voxels around a centre brick, nearest brick first, at most
//! [`Ground::rate`] new bricks per [`Ground::fill`]: the server says when, which is once per input
//! (so what is ready is a function of the inputs, whatever the clock), and the cost of a tick
//! stays bounded. The centre follows the character, but
//! only once the ball is complete, and only when the character is [`RECENTRE`] bricks from it: a
//! character that outruns the generator waits at the edge of the ball, and a ball that is moved
//! mostly holds the bricks it needs already.
//!
//! # Sized from the speed and the machine
//!
//! A character that is faster than it runs (the flight's boost is 50 m/s) crosses the ball so
//! fast that a fixed [`RATE`] cannot keep the ground ahead of it: the leash is everything the ball
//! has made, and beyond it is solid, so at 1024 bricks a fill a boosted flier was held to about
//! 17 m/s (#355; 19 m/s with the lead and the smaller ball, at the same 1024). So above
//! [`FAST_FROM`] the ground is sized from the speed ([`Ground::follow_moving`]):
//!
//! * **The rate** is what the speed needs: the bricks of the ball's cross-section for each brick
//!   the character advances, with some headroom ([`HEADROOM`]), never fewer than [`RATE`] (the
//!   floor, which is what a walker needs and what the goldens were made at) and never more than
//!   the machine can give ([`Ground::ceiling_for`]: its threads, from [`machine::profile`], and
//!   the time a tick has). A machine that cannot give what the speed needs makes the ground at
//!   its ceiling and the character is held at the leash, as before: it is slower, not stalled.
//! * **The reach** of the ball shrinks from [`REACH`] to [`FAST_REACH`] as the speed goes up to
//!   [`FAST_TO`]: the cross-section, and so the bricks to be made, goes with its square. The
//!   ball is whole again, and fills to [`REACH`], when the character slows.
//! * **The centre leads** the character along its velocity (at most [`MAX_LEAD`]), so that the
//!   ground ahead is the ground that is made first.
//!
//! All three are functions of the character's velocity and of nothing else but the ceiling, which
//! only the server's leashes depend on (the client follows the leashes it is told). The bricks are made on the machine's threads in pieces
//! of a fixed size (`machine::par_map_joined`), so the ground is the same at any number of them.
//!
//! The order is what makes the ball's *ready radius* simple: every brick that a ball of that radius
//! touches comes before the first brick that is missing. [`Ground::ready`] is that ball, as the
//! [`Leash`] the server may hold the character to.

use std::cell::RefCell;
use std::mem::size_of;
use std::sync::{Arc, OnceLock};

use brick_store::{
    BRICK_SIZE, Brick, BrickCoord, BrickSource, BrickStore, BrickView, Material, VOXELS_PER_METRE,
    VoxelCoord, is_wet,
};
use materials::MaterialTable;
use net::Leash;

use crate::{Cell, Content, Occupancy};

/// The farthest a leash reaches from its centre, in Voxels: 8 m, the Edit reach. Bigger than a
/// character needs to stand in (2 m), so that it keeps going while the next ground is made. At 5 cm
/// Voxels the ball holds 8 times the bricks it did at 10 cm (ADR 0007), which [`SIDE`] and [`RATE`]
/// follow.
pub const REACH: i32 = (8.0 * VOXELS_PER_METRE) as i32;
/// Bricks along a side of the ring buffer: a ball of [`REACH`] is 41 across, and the rest is room
/// for the centre to move, and for a leash to trail it, without the two overwriting each other.
const SIDE: usize = 64;
const SLOTS: usize = SIDE * SIDE * SIDE;
/// Bricks the character may be from the centre of the ball before it is moved.
const RECENTRE: u32 = 3;
/// New bricks generated by one [`Ground::fill`], at the most. Running at 7 m/s on the Planet needed
/// 54 a tick in the mean at 10 cm Voxels, in bursts of the most there are while the ball is moved a
/// few bricks (at 64 it did not keep up, once in a kilometre). At 5 cm it is about 8 times as many
/// (the ball is 8 times the bricks, and a brick is half as wide): 768 left the character waiting a
/// tick in a kilometre. The client also has to cover a leash that the server has decided around a
/// centre a brick off its own ball's; the crescent a one-brick move of the full 160-Voxel ball adds
/// is at most 1 345 bricks (its cross-section along an axis), which one fill must make so that the
/// input is not lost to a tick of waiting (#166, #296). So it is 1 345. A tick of the server or the
/// client cost 2.2 ms in the mean at 10 cm and costs 12.8 ms at 5 cm for 1 024 (ADR 0007).
const RATE: usize = 1345;
/// Bricks of a piece of a fill: the next free thread takes the next piece, so a few bricks that
/// cost more (the surface, against the air above it) leave no thread idle at the end. The same
/// whatever the machine, as a fixed piece size must be.
const PIECE: usize = 16;
/// The fewest bricks that a thread of a fill is started for: 64 are 250 microseconds or more.
const PER_THREAD: usize = 64;
/// Bricks of a piece of [`Ground::make`], and the fewest that a thread of it is started for.
const MADE_PIECE: usize = 4;
const MADE_PER_THREAD: usize = 8;
/// The speed above which the ground leads the character and shrinks its ball, in Voxels a
/// second: 12 m/s, above a run (7) and the plain flight (10), so that walking and plain flying
/// are what they were.
const FAST_FROM: f64 = 12.0 * VOXELS_PER_METRE;
/// The speed at which the ball is at its smallest and the lead at its longest: the flight's boost,
/// 50 m/s.
const FAST_TO: f64 = 50.0 * VOXELS_PER_METRE;
/// The reach of the ball at [`FAST_TO`]: 6 m, which is the 2.4 m that a leash must clear the
/// character by ([`crate::server`]), its lead, and room to go on in while the next ground is made.
const FAST_REACH: f64 = 6.0 * VOXELS_PER_METRE;
/// The farthest the centre of the ball leads the character, in Voxels: 3 m.
const MAX_LEAD: f64 = 3.0 * VOXELS_PER_METRE;
// The least ball still holds what a leash must clear a character by (2.4 m, `server::CLEARANCE`)
// and the character's lead.
const _: () = assert!(FAST_REACH >= 2.4 * VOXELS_PER_METRE + MAX_LEAD);
/// What the rate is over what the speed needs by the count: the ball is moved a few bricks at a
/// time, and what is held of the old ball is not all of the new one's.
const HEADROOM: f64 = 1.25;
/// What the machine gives one ground in a tick, as the share of a tick on each of its bulk threads:
/// the server's ground and the client's both make bricks in the same tick, and the loader and
/// the renderer have the rest.
const SHARE: f64 = 0.5;
/// What a brick costs to generate on one thread at the surface of the Planet, in microseconds:
/// 12.5 (the 12.8 ms of a fill of 1 024, in the note on [`RATE`]); the air above it is a third of
/// that. It sets how many bricks the machine's threads make in a tick, so that the ceiling is bricks
/// and not time (a time budget would make the leash depend on the clock, and the sim's time is the
/// inputs).
const BRICK_MICROS: f64 = 12.5;
/// What a mixed brick takes besides its palette and its Voxels' indices: its occupancy mask, the
/// two vectors' headers and the rest of its fields.
const MIXED_HEADER: usize = 64 + 24 + 24 + 8;

type Slot = Option<(BrickCoord, Brick)>;

/// A brick of the ball around a centre brick, by where it is from it.
struct Offset {
    /// The square of the distance, in Voxels, from the middle of the centre brick to the nearest
    /// point of this brick.
    gap2: u32,
    brick: [i8; 3],
}

/// The bricks that a ball of [`REACH`] touches, nearest first, ties in coordinate order: the
/// order that every ground fills in.
fn offsets() -> &'static [Offset] {
    static OFFSETS: OnceLock<Vec<Offset>> = OnceLock::new();
    OFFSETS.get_or_init(|| {
        let bricks = REACH / BRICK_SIZE + 1;
        // From the middle of the centre brick (4 Voxels in) to a brick `d` away: the nearest face.
        let gap = |d: i32| {
            if d == 0 {
                0
            } else {
                BRICK_SIZE * d.abs() - BRICK_SIZE / 2
            }
        };
        let mut found = Vec::new();
        for x in -bricks..=bricks {
            for y in -bricks..=bricks {
                for z in -bricks..=bricks {
                    let gap2 = gap(x) * gap(x) + gap(y) * gap(y) + gap(z) * gap(z);
                    if gap2 <= REACH * REACH {
                        found.push(Offset {
                            gap2: gap2 as u32,
                            brick: [x as i8, y as i8, z as i8],
                        });
                    }
                }
            }
        }
        found.sort_by_key(|o| (o.gap2, o.brick));
        found
    })
}

/// The brick `offset` away from `centre`.
fn beside(centre: BrickCoord, offset: &Offset) -> BrickCoord {
    BrickCoord(std::array::from_fn(|a| {
        centre.0[a].saturating_add(i32::from(offset.brick[a]))
    }))
}

/// The brick that `point`, in Voxels, is in.
fn brick_of(point: [f64; 3]) -> BrickCoord {
    VoxelCoord(point.map(|c| c.floor() as i32)).brick()
}

/// The middle of a brick, in Voxels.
fn middle(brick: BrickCoord) -> [f64; 3] {
    brick
        .origin()
        .0
        .map(|o| f64::from(o) + f64::from(BRICK_SIZE) / 2.0)
}

fn slot_of(brick: BrickCoord) -> usize {
    let [x, y, z] = brick.0.map(|c| c.rem_euclid(SIDE as i32) as usize);
    x + y * SIDE + z * SIDE * SIDE
}

pub struct Ground {
    /// Where bricks come from. A Planet with no source is air where nothing is held.
    source: Option<Arc<dyn BrickSource>>,
    slots: Vec<Slot>,
    /// The brick the ball is around, once there is one.
    centre: Option<BrickCoord>,
    /// How many of [`offsets`] are held around the centre: all those before this one.
    next: usize,
    /// How many new bricks a fill makes at the most: [`Ground::set_budget`] sets it from the speed.
    rate: usize,
    /// Whether the rate was fixed by [`Ground::with_rate`]: the speed then changes neither the
    /// rate, the reach nor the lead.
    fixed: bool,
    /// The most that the speed may make the rate (the machine's), at least [`RATE`].
    ceiling: usize,
    /// How many of [`offsets`] the ball is to hold: those within the reach the speed leaves it.
    wanted: usize,
    /// Threads that [`Ground::fill`] makes bricks on.
    threads: usize,
    /// Bricks generated since this ground was made, for the client's frame breakdown.
    generated: u64,
}

impl Ground {
    /// The most memory one ground can take, in bytes: the slots, and in each a mixed brick at its
    /// largest (a palette of 256 Materials and a palette index for each Voxel). The ground of a
    /// walking character is a small part of this: see [`Ground::bytes`].
    pub const MAX_BYTES: usize = SLOTS * (size_of::<Slot>() + MIXED_HEADER + 512 + 512);

    /// A ground that generates from `source`: a store's [`BrickStore::source`].
    pub fn new(source: Option<Arc<dyn BrickSource>>) -> Self {
        Self {
            source,
            slots: vec![None; SLOTS],
            centre: None,
            next: 0,
            rate: RATE,
            fixed: false,
            ceiling: Self::ceiling_for(machine::threads()),
            wanted: offsets().len(),
            threads: machine::bulk_threads(),
            generated: 0,
        }
    }

    /// Generates at most `rate` bricks per [`Ground::fill`], whatever the speed (and the whole ball
    /// around the character, with no lead), instead of the usual.
    pub fn with_rate(mut self, rate: usize) -> Self {
        self.rate = rate;
        self.fixed = true;
        self
    }

    /// Lets the speed make the rate up to `ceiling` bricks (at least [`RATE`]) instead of what
    /// this machine gives ([`Ground::ceiling_for`]): for a test that must be the same on every
    /// machine.
    pub fn with_ceiling(mut self, ceiling: usize) -> Self {
        self.ceiling = ceiling.max(RATE);
        self
    }

    /// The most bricks a ground makes in a tick on a machine with `cores` threads, as the speed
    /// asks: the bulk threads' share of a tick, in bricks ([`BRICK_MICROS`] each). It is never
    /// less than [`RATE`], so a small machine does what it always did, and it goes up with the
    /// threads, so a big one makes the ground for a faster flier.
    pub fn ceiling_for(cores: usize) -> usize {
        let threads = machine::bulk_threads_for(cores) as f64;
        let tick_micros = 1e6 / f64::from(crate::TICK_RATE_HZ);
        ((threads * tick_micros * SHARE / BRICK_MICROS) as usize).max(RATE)
    }

    /// The most that the speed may make the rate.
    pub fn ceiling(&self) -> usize {
        self.ceiling
    }

    /// The reach, in Voxels, that the ball has for a character that goes at `speed` Voxels a
    /// second: [`REACH`] up to [`FAST_FROM`], then less, to [`FAST_REACH`] at [`FAST_TO`].
    pub fn reach_at(speed: f64) -> f64 {
        let reach = f64::from(REACH);
        reach - (reach - FAST_REACH) * ((speed - FAST_FROM) / (FAST_TO - FAST_FROM)).clamp(0.0, 1.0)
    }

    /// The bricks that a fill makes at the most for a character that goes at `speed` Voxels a
    /// second, on a machine whose ceiling is `ceiling`: what the speed needs, between [`RATE`] and
    /// the ceiling.
    pub fn rate_at(speed: f64, ceiling: usize) -> usize {
        // The bricks of the ball's cross-section (a brick more across each way, for the bricks
        // that it only touches), for each brick the character goes in a tick.
        let across = Self::reach_at(speed) / f64::from(BRICK_SIZE) + 1.0;
        let bricks_a_tick = speed / f64::from(BRICK_SIZE) / f64::from(crate::TICK_RATE_HZ);
        let needed = (std::f64::consts::PI * across * across * bricks_a_tick * HEADROOM).ceil();
        (needed as usize).clamp(RATE, ceiling.max(RATE))
    }

    /// How far ahead of a character that goes at `velocity` (Voxels a second) the centre of the
    /// ball is: along the velocity, none up to [`FAST_FROM`], then more, to [`MAX_LEAD`].
    fn lead(velocity: [f64; 3]) -> [f64; 3] {
        let speed = velocity.iter().map(|c| c * c).sum::<f64>().sqrt();
        if !speed.is_finite() || speed <= FAST_FROM {
            return [0.0; 3];
        }
        let lead = MAX_LEAD * ((speed - FAST_FROM) / (FAST_TO - FAST_FROM)).min(1.0);
        velocity.map(|c| c / speed * lead)
    }

    /// Sizes the ball and the fill for a character going at `speed` Voxels a second (see the
    /// module's "Sized from the speed and the machine"). A ground with a fixed rate is not.
    fn set_budget(&mut self, speed: f64) {
        if self.fixed || !speed.is_finite() {
            return;
        }
        self.rate = Self::rate_at(speed, self.ceiling);
        let reach = Self::reach_at(speed);
        self.wanted = offsets().partition_point(|o| f64::from(o.gap2) <= reach * reach);
    }

    /// Makes bricks on `threads` threads (at least one) instead of the machine's
    /// ([`machine::bulk_threads`]): the ground is the same at any number.
    pub fn with_threads(mut self, threads: usize) -> Self {
        self.threads = threads.max(1);
        self
    }

    /// Threads that [`Ground::fill`] makes bricks on.
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// New bricks one [`Ground::fill`] generates, at the most.
    pub fn rate(&self) -> usize {
        self.rate
    }

    /// Bricks generated so far (a brick made again after its slot was taken counts again). It
    /// only counts: nothing in the ground depends on it.
    pub fn generated(&self) -> u64 {
        self.generated
    }

    /// The brick at `coord`, if the ground holds it.
    pub fn get(&self, coord: BrickCoord) -> Option<&Brick> {
        match &self.slots[slot_of(coord)] {
            Some((held, brick)) if *held == coord => Some(brick),
            _ => None,
        }
    }

    /// Bricks held, and the bytes they and the slots take.
    pub fn bytes(&self) -> (usize, usize) {
        let held = self.slots.iter().flatten();
        let storage: usize = held
            .clone()
            .map(|(_, brick)| {
                brick.storage_bytes() + if brick.is_uniform() { 0 } else { MIXED_HEADER }
            })
            .sum();
        (held.count(), self.slots.len() * size_of::<Slot>() + storage)
    }

    /// Starts again around `position`, in Voxels, where a character is put down. Bricks that are
    /// held stay held, for as long as nothing else takes their slots.
    pub fn reset(&mut self, position: [f64; 3]) {
        self.centre = None;
        self.next = 0;
        self.follow(position);
    }

    /// Whether every brick of the ball around the centre that is wanted is held: the whole ball of
    /// [`REACH`], or the smaller one that a fast character is given.
    pub fn is_complete(&self) -> bool {
        self.next >= self.wanted
    }

    /// Moves the ball to be around the character at `position`, if it is [`RECENTRE`] bricks from
    /// the centre and the ball is complete. For a character that is at rest or walks: see
    /// [`Ground::follow_moving`].
    pub fn follow(&mut self, position: [f64; 3]) {
        self.follow_moving(position, [0.0; 3]);
    }

    /// [`Ground::follow`] for a character going at `velocity`, in Voxels a second: the fill, the
    /// reach and the centre are sized for its speed and lead it along its velocity (see the
    /// module's "Sized from the speed and the machine"). Both sides pass the character's own
    /// velocity, so the ground is a function of the inputs.
    pub fn follow_moving(&mut self, position: [f64; 3], velocity: [f64; 3]) {
        let speed = velocity.iter().map(|c| c * c).sum::<f64>().sqrt();
        self.set_budget(speed);
        let lead = if self.fixed {
            [0.0; 3]
        } else {
            Self::lead(velocity)
        };
        let brick = brick_of(std::array::from_fn(|a| position[a] + lead[a]));
        match self.centre {
            None => self.centre_on_brick(brick),
            Some(centre) => {
                let far = (0..3).any(|a| centre.0[a].abs_diff(brick.0[a]) > RECENTRE);
                if far && self.is_complete() {
                    self.centre_on_brick(brick);
                }
            }
        }
    }

    fn centre_on_brick(&mut self, brick: BrickCoord) {
        if self.centre != Some(brick) {
            self.centre = Some(brick);
            self.next = 0;
        }
    }

    /// Generates the bricks of the ball that are missing, nearest the centre first, at most
    /// [`Ground::rate`] of them, in pieces of [`PIECE`] on [`Ground::threads`] threads.
    ///
    /// Which bricks are made is decided first, on this thread, by walking [`offsets`]; making them
    /// is then a pure function of each coordinate (the [`BrickSource`]), so the ground is the same
    /// whatever the threads, which ADR 0003 needs, and they are put in their slots in order.
    pub fn fill(&mut self) {
        let Some(centre) = self.centre else { return };
        let mut missing = Vec::new();
        for offset in offsets().get(self.next..self.wanted).unwrap_or_default() {
            let coord = beside(centre, offset);
            if self.get(coord).is_none() {
                if missing.len() == self.rate {
                    break;
                }
                missing.push(coord);
            }
            self.next += 1;
        }
        let source = self.source.as_deref();
        // A pool worker is worth waking from a few hundred microseconds of bricks (64 bricks are
        // about 250 microseconds at the surface): a small fill, which is most of a walker's, is
        // made on this thread.
        let threads = self.threads.min(missing.len() / PER_THREAD).max(1);
        let made = machine::par_map_joined(&missing, PIECE, threads, |&coord| {
            source.map_or(Brick::AIR, |source| source.brick(0, coord))
        });
        self.generated += made.len() as u64;
        for (coord, brick) in missing.into_iter().zip(made) {
            self.slots[slot_of(coord)] = Some((coord, brick));
        }
    }

    /// Makes those of `coords` that neither the ground nor `store` holds, on up to
    /// [`Ground::threads`] threads, and puts them in their slots: for a tick that asked for them
    /// ([`Footing::recording`]). A brick is a function of its coordinate, so what is made does not
    /// depend on the threads.
    pub(crate) fn make(&mut self, store: &BrickStore, mut coords: Vec<BrickCoord>) {
        coords.sort_unstable_by_key(|c| c.0);
        coords.dedup();
        coords.retain(|&coord| store.brick(coord).is_none() && self.get(coord).is_none());
        let source = self.source.as_deref();
        // A brick is a few tens of microseconds, so a few are made here.
        let threads = self.threads.min(coords.len() / MADE_PER_THREAD).max(1);
        let made = machine::par_map_joined(&coords, MADE_PIECE, threads, |&coord| {
            source.map_or(Brick::AIR, |source| source.brick(0, coord))
        });
        self.generated += made.len() as u64;
        for (coord, brick) in coords.into_iter().zip(made) {
            self.slots[slot_of(coord)] = Some((coord, brick));
        }
    }

    /// The largest ball around the centre that is all held, whole bricks wide (the leash that the
    /// server may hold a character to), if there is one.
    pub fn ready(&self) -> Option<Leash> {
        let centre = self.centre?;
        let radius = match offsets().get(self.next) {
            // The ball is all of the bricks before this one, so it stops short of it.
            Some(first_missing) => i64::from(first_missing.gap2).checked_sub(1)?.isqrt() as i32,
            None => REACH,
        };
        let radius = radius / BRICK_SIZE * BRICK_SIZE;
        (radius > 0).then(|| Leash {
            centre: middle(centre),
            radius: f64::from(radius),
        })
    }

    /// Whether every brick that `leash` reaches is held.
    pub fn covers(&self, leash: &Leash) -> bool {
        if leash.radius.is_nan() || leash.radius > f64::from(REACH) {
            return false;
        }
        let centre = brick_of(leash.centre);
        offsets()
            .iter()
            .take_while(|o| f64::from(o.gap2) <= leash.radius * leash.radius)
            .all(|o| self.get(beside(centre, o)).is_some())
    }
}

/// The Voxels a character collides with: the bricks of the store (the Edits, and what the
/// client or server holds besides) and else the ground's. Nothing else is read, so no query ever
/// generates a brick: a Voxel that neither holds is [`Cell::Unloaded`], which is solid (a
/// [`Footing::recording`] notes the brick, for the client to make it and run its tick again). Water
/// ([`planet_gen::planet::WATER`], static until the Fluid Milestone) is [`Cell::Water`], which a
/// character swims in, and so is a Voxel that stands in water (a sea Plant, `waterlogged`, #531). A
/// Voxel of a walk-through Material (leaves and flowers: `materials.toml`,
/// `walk_through`, #205) is [`Cell::Air`] to a character: it is drawn and dug like any other, and
/// does not stop one.
pub struct Footing<'a> {
    store: &'a BrickStore,
    ground: &'a Ground,
    /// Where the bricks asked for that neither holds are noted, if anywhere.
    missed: Option<&'a RefCell<Vec<BrickCoord>>>,
}

impl<'a> Footing<'a> {
    pub fn new(store: &'a BrickStore, ground: &'a Ground) -> Self {
        Self {
            store,
            ground,
            missed: None,
        }
    }

    /// [`Footing::new`] that notes in `missed` every brick asked for that neither holds, so that
    /// it can be made ([`Ground::make`]). A brick may be noted more than once.
    pub(crate) fn recording(
        store: &'a BrickStore,
        ground: &'a Ground,
        missed: &'a RefCell<Vec<BrickCoord>>,
    ) -> Self {
        Self {
            store,
            ground,
            missed: Some(missed),
        }
    }

    fn brick(&self, coord: BrickCoord) -> Option<&'a Brick> {
        let brick = self.store.brick(coord).or_else(|| self.ground.get(coord));
        if brick.is_none()
            && let Some(missed) = self.missed
        {
            let mut missed = missed.borrow_mut();
            // A query asks Voxel by Voxel: a brick is noted once for a run of them.
            if missed.last() != Some(&coord) {
                missed.push(coord);
            }
        }
        brick
    }
}

impl Occupancy for Footing<'_> {
    fn cell(&self, voxel: VoxelCoord) -> Cell {
        match self.brick(voxel.brick()) {
            None => Cell::Unloaded,
            Some(brick) => match brick.get(voxel.local()) {
                Some(m) if is_wet(m) => Cell::Water,
                Some(m) if MaterialTable::walk_through(m) => Cell::Air,
                Some(_) => Cell::Solid,
                None => Cell::Air,
            },
        }
    }

    fn content(&self, coord: BrickCoord) -> Content<'_> {
        match self.brick(coord) {
            None => Content::Solid,
            Some(brick) => match brick.view() {
                BrickView::Air => Content::Air,
                BrickView::Solid(m) if is_wet(m) => Content::Water,
                BrickView::Solid(m) if MaterialTable::walk_through(m) => Content::Air,
                BrickView::Solid(_) => Content::Solid,
                BrickView::Mixed {
                    occupancy,
                    palette,
                    bits,
                    indices,
                } if palette
                    .iter()
                    .any(|&m| is_wet(m) || MaterialTable::walk_through(m)) =>
                {
                    wet(occupancy, palette, bits, indices)
                }
                BrickView::Mixed { occupancy, .. } => Content::Mixed(occupancy),
            },
        }
    }
}

/// The solid Voxels and the water ones of a mixed brick that has water or walk-through Voxels in
/// it: the walk-through ones are in neither mask, as air is.
fn wet(occupancy: &[u64; 8], palette: &[Material], bits: u32, indices: &[u8]) -> Content<'static> {
    let (mut solid, mut water) = (*occupancy, [0u64; 8]);
    // The palette indices cover only the set Voxels, in rank order (#380); a brick of one
    // palette entry stores no indices.
    let read = |rank: usize| -> usize {
        if palette.len() <= 1 {
            return 0;
        }
        match bits {
            16 => usize::from(u16::from_le_bytes([
                indices[2 * rank],
                indices[2 * rank + 1],
            ])),
            _ => {
                let at = rank * bits as usize;
                usize::from(indices[at / 8] >> (at % 8)) & ((1 << bits) - 1)
            }
        }
    };
    let mut rank = 0usize;
    for i in 0..BRICK_SIZE.pow(3) as usize {
        if occupancy[i / 64] >> (i % 64) & 1 == 0 {
            continue;
        }
        let index = read(rank);
        rank += 1;
        match palette.get(index) {
            Some(&m) if is_wet(m) => {
                solid[i / 64] &= !(1 << (i % 64));
                water[i / 64] |= 1 << (i % 64);
            }
            Some(&m) if MaterialTable::walk_through(m) => solid[i / 64] &= !(1 << (i % 64)),
            _ => {}
        }
    }
    Content::Wet { solid, water }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use brick_store::Material;
    use planet_gen::planet::WATER;

    use super::*;

    const STONE: Material = Material(7);

    /// Stone below y = 0 and air above, counting the bricks it is asked for.
    #[derive(Debug, Default)]
    struct Counting(AtomicUsize);

    impl BrickSource for Counting {
        fn brick(&self, level: usize, coord: BrickCoord) -> Brick {
            assert_eq!(level, 0);
            self.0.fetch_add(1, Ordering::SeqCst);
            if coord.0[1] < 0 {
                Brick::solid(STONE)
            } else {
                Brick::AIR
            }
        }
    }

    fn counting(rate: usize) -> (Arc<Counting>, Ground) {
        let source = Arc::new(Counting::default());
        let ground = Ground::new(Some(source.clone())).with_rate(rate);
        (source, ground)
    }

    fn made(source: &Counting) -> usize {
        source.0.load(Ordering::SeqCst)
    }

    fn complete(ground: &mut Ground) {
        while !ground.is_complete() {
            ground.fill();
        }
    }

    /// The distance from `point` to the nearest point of `brick`, worked out from the box.
    fn distance_to(brick: BrickCoord, point: [f64; 3]) -> f64 {
        let origin = brick.origin().0;
        (0..3)
            .map(|a| {
                let (lo, hi) = (f64::from(origin[a]), f64::from(origin[a] + BRICK_SIZE));
                let gap = point[a].clamp(lo, hi) - point[a];
                gap * gap
            })
            .sum::<f64>()
            .sqrt()
    }

    #[test]
    fn the_offsets_are_the_bricks_a_ball_touches_nearest_first() {
        let all = offsets();
        assert!(
            all.windows(2)
                .all(|w| (w[0].gap2, w[0].brick) < (w[1].gap2, w[1].brick))
        );
        assert_eq!(all[0].brick, [0, 0, 0]);
        let centre = BrickCoord([0; 3]);
        for x in -12..=12 {
            for y in -12..=12 {
                for z in -12..=12 {
                    let brick = BrickCoord([x, y, z]);
                    let touches = distance_to(brick, middle(centre)) <= f64::from(REACH);
                    let listed = all.iter().any(|o| beside(centre, o) == brick);
                    assert_eq!(listed, touches, "{brick:?}");
                }
            }
        }
    }

    #[test]
    fn every_brick_the_ready_ball_touches_is_held_however_far_the_filling_has_got() {
        let (_, mut ground) = counting(37);
        ground.reset([100.5, 3.0, -40.0]);
        let mut balls = 0;
        while !ground.is_complete() {
            ground.fill();
            let Some(ready) = ground.ready() else {
                continue;
            };
            balls += 1;
            assert!(ground.covers(&ready));
            let centre = brick_of(ready.centre);
            for x in -12..=12 {
                for y in -12..=12 {
                    for z in -12..=12 {
                        let brick = BrickCoord([centre.0[0] + x, centre.0[1] + y, centre.0[2] + z]);
                        if distance_to(brick, ready.centre) <= ready.radius {
                            assert!(ground.get(brick).is_some(), "{brick:?} in {ready:?}");
                        }
                    }
                }
            }
        }
        assert!(balls > 10, "the ready ball grew in {balls} steps");
        assert_eq!(ground.ready().unwrap().radius, f64::from(REACH));
    }

    #[test]
    fn a_fill_generates_at_most_its_rate_and_each_brick_once() {
        let (source, mut ground) = counting(50);
        ground.reset([0.0; 3]);
        ground.fill();
        assert_eq!(made(&source), 50);
        assert!(!ground.is_complete());
        complete(&mut ground);
        assert_eq!(made(&source), offsets().len());
        ground.fill();
        assert_eq!(made(&source), offsets().len());
    }

    #[test]
    fn the_ground_counts_the_bricks_it_generates() {
        let (source, mut ground) = counting(50);
        assert_eq!(ground.generated(), 0);
        ground.reset([0.0; 3]);
        ground.fill();
        assert_eq!(ground.generated(), 50);
        complete(&mut ground);
        assert_eq!(ground.generated(), made(&source) as u64);
        ground.fill();
        assert_eq!(ground.generated(), offsets().len() as u64);
    }

    #[test]
    fn the_centre_moves_with_the_character_only_when_the_ball_is_complete_and_it_is_far() {
        let (_, mut ground) = counting(1000);
        ground.reset([4.0; 3]);
        let start = ground.centre;
        ground.follow([100.0, 4.0, 4.0]);
        assert_eq!(ground.centre, start, "the ball is not complete");
        complete(&mut ground);
        // 3 bricks away is still near; 4 is not.
        ground.follow([31.0, 4.0, 4.0]);
        assert_eq!(ground.centre, start);
        ground.follow([32.0, 4.0, 4.0]);
        assert_eq!(ground.centre, Some(BrickCoord([4, 0, 0])));
        assert!(!ground.is_complete());
    }

    #[test]
    fn a_ground_walked_far_holds_no_more_than_its_slots_and_has_let_go_of_what_it_left() {
        let (_, mut ground) = counting(1000);
        ground.reset([0.0; 3]);
        let mut x = 0.0;
        for _ in 0..200 {
            complete(&mut ground);
            x += 32.0;
            ground.follow([x, 0.0, 0.0]);
        }
        complete(&mut ground);
        let (held, bytes) = ground.bytes();
        assert!(
            held <= SLOTS && bytes <= Ground::MAX_BYTES,
            "{held} {bytes}"
        );
        assert!(ground.get(BrickCoord([0; 3])).is_none(), "left behind");
        assert!(ground.get(BrickCoord([800, 0, 0])).is_some());
    }

    #[test]
    fn a_collision_query_never_generates_a_brick_and_what_is_not_held_is_solid() {
        let (source, mut ground) = counting(1000);
        ground.reset([0.0; 3]);
        complete(&mut ground);
        let store = BrickStore::new();
        let footing = Footing::new(&store, &ground);
        let before = made(&source);
        // Stone below the ground, air above, and what is far outside the ground not known.
        assert_eq!(footing.cell(VoxelCoord([5, -1, 5])), Cell::Solid);
        assert_eq!(footing.cell(VoxelCoord([5, 0, 5])), Cell::Air);
        assert_eq!(footing.cell(VoxelCoord([5, 70, 5])), Cell::Air);
        assert_eq!(footing.cell(VoxelCoord([5_000, 0, 5])), Cell::Unloaded);
        assert_eq!(footing.cell(VoxelCoord([5, -80_000, 5])), Cell::Unloaded);
        assert_eq!(made(&source), before);
    }

    #[test]
    fn what_the_store_holds_is_read_before_the_ground() {
        let (_, mut ground) = counting(1000);
        ground.reset([0.0; 3]);
        complete(&mut ground);
        let mut store = BrickStore::new();
        // An Edit dug the stone out of the brick below the origin.
        store.insert(BrickCoord([0, -1, 0]), Brick::AIR);
        let footing = Footing::new(&store, &ground);
        assert_eq!(footing.cell(VoxelCoord([5, -1, 5])), Cell::Air);
        assert_eq!(footing.cell(VoxelCoord([5, -9, 5])), Cell::Solid);
    }

    #[test]
    fn a_ground_with_no_source_is_air() {
        let mut ground = Ground::new(None);
        ground.reset([0.0; 3]);
        ground.fill();
        let store = BrickStore::new();
        assert_eq!(
            Footing::new(&store, &ground).cell(VoxelCoord([1, 1, 1])),
            Cell::Air
        );
    }

    #[test]
    fn a_leash_is_covered_only_if_all_its_bricks_are_held() {
        let (_, mut ground) = counting(1000);
        ground.reset([4.0; 3]);
        let wide = Leash {
            centre: [4.0; 3],
            radius: f64::from(REACH) - 16.0,
        };
        assert!(!ground.covers(&wide));
        complete(&mut ground);
        assert!(ground.covers(&wide));
        assert!(!ground.covers(&Leash {
            centre: [f64::from(REACH) + 20.0, 4.0, 4.0],
            radius: f64::from(REACH) - 16.0,
        }));
        assert!(!ground.covers(&Leash {
            radius: f64::from(REACH) + 1.0,
            ..wide
        }));
    }

    /// Voxels a second at `metres` m/s.
    fn at(metres: f64) -> f64 {
        metres * VOXELS_PER_METRE
    }

    #[test]
    fn the_rate_is_the_floor_for_a_walker_and_a_flier_and_what_the_speed_needs_above_it() {
        let ceiling = Ground::ceiling_for(32);
        // Standing, running and the plain flight need no more than they ever had.
        for speed in [0.0, 4.5, 7.0, 10.0, 12.0] {
            assert_eq!(Ground::rate_at(at(speed), ceiling), RATE, "{speed} m/s");
        }
        let rates: Vec<usize> = (12..=60)
            .map(|speed| Ground::rate_at(at(f64::from(speed)), ceiling))
            .collect();
        assert!(rates.windows(2).all(|w| w[0] <= w[1]), "{rates:?}");
        // The boost needs the bricks of the ball's cross-section for each brick it goes.
        let boost = Ground::rate_at(at(50.0), ceiling);
        assert!((1800..2400).contains(&boost), "{boost}");
        assert!(boost > 3 * RATE / 2);
        // Not a number, or no speed that a body has: the floor and the ceiling, never a panic.
        assert_eq!(Ground::rate_at(f64::MAX, ceiling), ceiling);
        assert_eq!(Ground::rate_at(f64::NAN, ceiling), RATE);
    }

    #[test]
    fn the_ceiling_has_a_floor_on_a_small_machine_and_grows_with_the_threads_of_a_big_one() {
        // One or two threads: the rate it always was, and never less.
        assert_eq!(Ground::ceiling_for(1), RATE);
        assert_eq!(Ground::ceiling_for(2), RATE);
        let ceilings: Vec<usize> = (1..=64).map(Ground::ceiling_for).collect();
        assert!(ceilings.windows(2).all(|w| w[0] <= w[1]), "{ceilings:?}");
        // The low end (4 threads) makes the ground of the boost, and so does the dev box's 8, which
        // also leaves it room; a machine of 32 makes it with a lot to spare, and the ceiling goes on
        // up with the threads, with no top of its own.
        let boost = Ground::rate_at(at(50.0), usize::MAX);
        assert!(
            Ground::ceiling_for(4) >= boost * 9 / 10,
            "{}",
            Ground::ceiling_for(4)
        );
        assert!(Ground::ceiling_for(8) > boost);
        assert!(Ground::ceiling_for(32) > 3 * boost);
        // A machine that cannot make it is held at its ceiling, which the ground is made at.
        let small = Ground::rate_at(at(50.0), Ground::ceiling_for(2));
        assert_eq!(small, RATE);
        // The default ground takes the ceiling of the machine it runs on.
        assert_eq!(
            Ground::new(None).ceiling(),
            Ground::ceiling_for(machine::threads())
        );
    }

    #[test]
    fn the_ball_shrinks_with_the_speed_and_the_centre_leads_only_a_fast_character() {
        assert_eq!(Ground::reach_at(0.0), f64::from(REACH));
        assert_eq!(Ground::reach_at(FAST_FROM), f64::from(REACH));
        assert_eq!(Ground::reach_at(FAST_TO), FAST_REACH);
        assert_eq!(Ground::reach_at(at(500.0)), FAST_REACH);
        assert!(Ground::reach_at(at(30.0)) < f64::from(REACH));
        assert!(Ground::reach_at(at(30.0)) > FAST_REACH);
        assert_eq!(Ground::lead([at(7.0), 0.0, 0.0]), [0.0; 3]);
        assert_eq!(Ground::lead([f64::NAN, 0.0, 0.0]), [0.0; 3]);
        assert_eq!(Ground::lead([f64::INFINITY, 0.0, 0.0]), [0.0; 3]);
        let lead = Ground::lead([0.0, -at(50.0), 0.0]);
        assert_eq!(lead, [0.0, -MAX_LEAD, 0.0]);
        let half = Ground::lead([at(31.0), 0.0, 0.0])[0];
        assert!(half > 0.0 && half < MAX_LEAD, "{half}");

        // A ground that is told of a fast character puts its centre ahead of it, and its ball is
        // the smaller one; a slow one is as it was, with the whole ball.
        let mut fast = Ground::new(None);
        fast.follow_moving([100.0, 3.0, 3.0], [at(50.0), 0.0, 0.0]);
        let slow = {
            let mut slow = Ground::new(None);
            slow.follow_moving([100.0, 3.0, 3.0], [at(5.0), 0.0, 0.0]);
            slow
        };
        assert_eq!(fast.centre, Some(brick_of([100.0 + MAX_LEAD, 3.0, 3.0])));
        assert_eq!(slow.centre, Some(brick_of([100.0, 3.0, 3.0])));
        assert!(fast.wanted < slow.wanted);
        assert_eq!(slow.wanted, offsets().len());
        assert_eq!(slow.rate, RATE);
        assert!(fast.rate > RATE);
    }

    #[test]
    fn a_fast_character_is_given_the_small_ball_and_the_whole_one_when_it_slows() {
        let source = Arc::new(Counting::default());
        let mut ground = Ground::new(Some(source)).with_ceiling(4096);
        ground.follow_moving([4.0; 3], [at(50.0), 0.0, 0.0]);
        while !ground.is_complete() {
            ground.fill();
        }
        let small = ground.ready().unwrap();
        assert!(
            small.radius <= FAST_REACH + f64::from(BRICK_SIZE) && small.radius > 0.0,
            "{small:?}"
        );
        assert!(!ground.covers(&Leash {
            radius: f64::from(REACH),
            ..small
        }));
        // Slowing down fills what the whole ball lacks.
        ground.follow_moving([4.0; 3], [at(5.0), 0.0, 0.0]);
        assert!(!ground.is_complete());
        while !ground.is_complete() {
            ground.fill();
        }
        assert_eq!(ground.ready().unwrap().radius, f64::from(REACH));
    }

    #[test]
    fn a_fixed_rate_is_what_it_was_whatever_the_speed() {
        let (_, mut ground) = counting(50);
        ground.follow_moving([4.0; 3], [at(50.0), 0.0, 0.0]);
        assert_eq!(ground.rate(), 50);
        assert_eq!(ground.wanted, offsets().len());
        assert_eq!(ground.centre, Some(brick_of([4.0; 3])));
    }

    /// A source of bricks that differ from one another all through: stone below a rolling
    /// surface, air above, and a bump, a pit or a wall in the brick that the surface is in.
    #[derive(Debug)]
    struct Rolling;

    impl BrickSource for Rolling {
        fn brick(&self, _: usize, coord: BrickCoord) -> Brick {
            let [x, y, z] = coord.0;
            let height = (x.rem_euclid(9) + z.rem_euclid(7)) / 3;
            if y < height - 1 {
                return Brick::solid(STONE);
            }
            if y > height {
                return Brick::AIR;
            }
            let mut brick = Brick::solid(STONE);
            for lx in 0..8u8 {
                for lz in 0..8u8 {
                    for ly in (lx ^ lz) % 5 + 1..8 {
                        brick.set([lx, ly, lz], None);
                    }
                }
            }
            brick
        }
    }

    /// The ground of a character that flies along +x at the speed of the boost, fed and filled as
    /// the server does, on `threads` threads: a hash of what it holds, how many bricks it made, and
    /// the leash it was ready to give, after each of its fills.
    fn flown_on(threads: usize) -> Vec<(u64, u64, [u64; 4])> {
        let mut ground = Ground::new(Some(Arc::new(Rolling)))
            .with_ceiling(4096)
            .with_threads(threads);
        let mut position = [100.0, 40.0, 7.0];
        ground.reset(position);
        let mut seen = Vec::new();
        for tick in 0..240 {
            // From rest, up to the boost in a second, and on.
            let speed = at(50.0).min(at(10.0) + tick as f64 * at(40.0) / 60.0);
            position[0] += speed / 60.0;
            ground.follow_moving(position, [speed, 0.0, 0.0]);
            ground.fill();
            // What it holds is hashed now and then, which takes a while; the rest, every fill.
            let held = if tick % 40 == 39 {
                let mut store = BrickStore::new();
                for slot in ground.slots.iter().flatten() {
                    store.insert(slot.0, slot.1.clone());
                }
                store.content_hash()
            } else {
                0
            };
            let ready = ground.ready().map_or([0; 4], |l| {
                [
                    l.centre[0].to_bits(),
                    l.centre[1].to_bits(),
                    l.centre[2].to_bits(),
                    l.radius.to_bits(),
                ]
            });
            seen.push((held, ground.generated(), ready));
        }
        seen
    }

    #[test]
    fn the_ground_of_a_boosted_flight_is_the_same_on_1_4_and_all_threads() {
        let one = flown_on(1);
        // It made a good deal, and went through a good many centres.
        assert!(one.last().unwrap().1 > 20_000, "{}", one.last().unwrap().1);
        for threads in machine::thread_counts([4, machine::threads().max(2)]) {
            assert_eq!(flown_on(threads), one, "{threads} threads");
        }
    }

    #[test]
    fn what_a_tick_asks_for_is_made_the_same_on_1_4_and_all_threads_and_only_once() {
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0; 3]), Brick::solid(STONE));
        // Out of order, each twice, and one that the store holds already.
        let asked: Vec<_> = (0..300)
            .rev()
            .map(|x| BrickCoord([x % 60, x / 60, 3]))
            .chain((0..300).map(|x| BrickCoord([x % 60, x / 60, 3])))
            .chain([BrickCoord([0; 3])])
            .collect();
        let mut reference = None;
        for threads in machine::thread_counts([1, 4, machine::threads().max(2)]) {
            let mut ground = Ground::new(Some(Arc::new(Rolling))).with_threads(threads);
            ground.make(&store, asked.clone());
            ground.make(&store, asked.clone());
            assert_eq!(ground.generated(), 300, "{threads} threads");
            assert!(ground.get(BrickCoord([0; 3])).is_none());
            let mut held = BrickStore::new();
            for &coord in &asked[..300] {
                held.insert(coord, ground.get(coord).expect("made").clone());
            }
            let hash = held.content_hash();
            assert_eq!(*reference.get_or_insert(hash), hash, "{threads} threads");
        }
    }

    /// Bricks of every kind: stone below y = 0, air above y = 8, and a mixed brick between that has
    /// a bump, a pit and a thin wall in it.
    #[derive(Debug)]
    struct Lumpy;

    impl BrickSource for Lumpy {
        fn brick(&self, _: usize, coord: BrickCoord) -> Brick {
            match coord.0[1] {
                ..0 => Brick::solid(STONE),
                0 => {
                    let mut brick = Brick::solid(STONE);
                    for x in 0..8u8 {
                        for z in 0..8u8 {
                            let bump = (x + z + coord.0[0].rem_euclid(3) as u8) % 5;
                            for y in 3 + bump / 2..8 {
                                brick.set([x, y, z], None);
                            }
                        }
                    }
                    if coord.0[2] % 2 == 0 {
                        for y in 0..8 {
                            brick.set([3, y, 4], Some(STONE));
                        }
                    }
                    brick
                }
                _ => Brick::AIR,
            }
        }
    }

    #[test]
    fn a_bricks_content_is_what_its_cells_are() {
        let mut ground = Ground::new(Some(Arc::new(Lumpy))).with_rate(100_000);
        ground.reset([0.0; 3]);
        complete(&mut ground);
        let mut store = BrickStore::new();
        store.insert(BrickCoord([1, 1, 0]), Brick::solid(STONE));
        let footing = Footing::new(&store, &ground);
        let (mut air, mut solid, mut mixed) = (0, 0, 0);
        // The ground, the Edit among it, and bricks that nothing holds.
        for coord in [
            [0, -1, 0],
            [0, 0, 0],
            [3, 0, 2],
            [0, 1, 0],
            [1, 1, 0],
            [90, 0, 0],
        ] {
            let coord = BrickCoord(coord);
            let content = footing.content(coord);
            let origin = coord.origin().0;
            for local in 0..BRICK_SIZE.pow(3) {
                let [x, y, z] = [local % 8, local / 8 % 8, local / 64];
                let voxel = VoxelCoord([origin[0] + x, origin[1] + y, origin[2] + z]);
                let solid_cell = footing.cell(voxel) != Cell::Air;
                let solid_content = match content {
                    Content::Air => false,
                    Content::Solid => true,
                    Content::Mixed(words) => words[local as usize / 64] >> (local % 64) & 1 == 1,
                    Content::Water | Content::Wet { .. } => unreachable!(),
                    Content::PerVoxel => unreachable!(),
                };
                assert_eq!(solid_content, solid_cell, "{voxel:?}");
            }
            match content {
                Content::Air => air += 1,
                Content::Solid => solid += 1,
                _ => mixed += 1,
            }
        }
        assert_eq!((air, solid, mixed), (1, 3, 2));
    }

    #[test]
    fn wet_content_reads_sparse_mixed_indices_and_one_entry_bricks() {
        let leaves = Material(MaterialTable::built_in().by_name("leaves").unwrap().id);
        // Palette [WATER, STONE, leaves] with set Voxels at bits 1, 2, 3 and 68. Rank order is
        // the same as bit order; the sparse slots are not the Voxel indices (bit 68 is rank 3).
        let mut mixed = Brick::AIR;
        mixed.set([1, 0, 0], Some(WATER));
        mixed.set([2, 0, 0], Some(STONE));
        mixed.set([3, 0, 0], Some(leaves));
        mixed.set([4, 0, 1], Some(WATER));
        let BrickView::Mixed {
            occupancy,
            palette,
            bits,
            indices,
        } = mixed.view()
        else {
            panic!("expected a mixed brick");
        };
        assert_eq!(palette, [WATER, STONE, leaves]);
        let Content::Wet { solid, water } = wet(occupancy, palette, bits, indices) else {
            panic!("expected wet content");
        };
        let bit = |m: &[u64; 8], i: usize| m[i / 64] >> (i % 64) & 1 == 1;
        assert_eq!(solid.iter().map(|w| w.count_ones()).sum::<u32>(), 1);
        assert_eq!(water.iter().map(|w| w.count_ones()).sum::<u32>(), 2);
        assert!(bit(&solid, 2), "stone stays solid");
        assert!(bit(&water, 1) && bit(&water, 68), "water moves to water");
        assert!(
            !bit(&solid, 3) && !bit(&water, 3),
            "leaves are walk-through"
        );

        // One palette entry with no indices: all water, and all walk-through.
        let mut all_water = Brick::solid(WATER);
        all_water.set([0, 0, 0], None);
        let BrickView::Mixed {
            occupancy,
            palette,
            bits,
            indices,
        } = all_water.view()
        else {
            panic!("expected a mixed brick");
        };
        assert_eq!(palette, [WATER]);
        assert!(indices.is_empty());
        let Content::Wet { solid, water } = wet(occupancy, palette, bits, indices) else {
            panic!("expected wet content");
        };
        assert_eq!(solid, [0; 8]);
        assert_eq!(water, *occupancy);

        let mut all_leaves = Brick::solid(leaves);
        all_leaves.set([7, 7, 7], None);
        let BrickView::Mixed {
            occupancy,
            palette,
            bits,
            indices,
        } = all_leaves.view()
        else {
            panic!("expected a mixed brick");
        };
        let Content::Wet { solid, water } = wet(occupancy, palette, bits, indices) else {
            panic!("expected wet content");
        };
        assert_eq!(solid, [0; 8]);
        assert_eq!(water, [0; 8]);
    }

    #[test]
    fn a_sea_plant_is_water_to_a_character() {
        let seagrass = brick_store::SEAGRASS_MATERIAL;
        // A brick of seagrass alone, one of water with a blade on stone, and nothing else.
        let mut shallow = Brick::solid(WATER);
        shallow.set([1, 0, 0], Some(STONE));
        shallow.set([2, 0, 0], Some(seagrass));
        shallow.set([3, 0, 0], None);
        let mut store = BrickStore::new();
        store.insert(BrickCoord([0, 0, 0]), shallow);
        store.insert(BrickCoord([1, 0, 0]), Brick::solid(seagrass));
        let ground = Ground::new(None);
        let footing = Footing::new(&store, &ground);
        for (x, cell) in [
            (0, Cell::Water),
            (1, Cell::Solid),
            (2, Cell::Water),
            (3, Cell::Air),
            (8, Cell::Water),
        ] {
            assert_eq!(footing.cell(VoxelCoord([x, 0, 0])), cell, "x {x}");
        }
        assert!(matches!(
            footing.content(BrickCoord([1, 0, 0])),
            Content::Water
        ));
        let Content::Wet { solid, water } = footing.content(BrickCoord([0, 0, 0])) else {
            panic!("expected wet content");
        };
        let bit = |m: &[u64; 8], i: usize| m[i / 64] >> (i % 64) & 1 == 1;
        assert!(bit(&solid, 1) && !bit(&solid, 2) && !bit(&solid, 3));
        assert!(bit(&water, 0) && bit(&water, 2) && !bit(&water, 1) && !bit(&water, 3));
    }
}
