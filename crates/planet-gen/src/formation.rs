//! Formations (ADR 0012, `docs/terrain.md`, "Formations and Landmarks" and "Caves", #297): the one
//! interface for what adds to the Relief or carves from it. A Voxel is solid when it is under the
//! Relief or inside an added Formation, and not inside a carved one. **Carving wins.**
//!
//! - A [`Kind`] is a family of shapes with a hashed site lattice ([`Lattice`]: cubes of a fixed
//!   edge), a declared reach, and an allowance that it reads from the world map ([`Kind::allowance`]:
//!   the Biome row's density scale for the kind, with the family, the steepness and the dryness of
//!   the ground, [`Ground`]). A brick asks a kind for the shapes near it ([`Kind::near`]); the
//!   cubes of sites are made once and kept per thread, in a cache whose size comes from
//!   `machine::profile()` ([`cache_cells`]: the floor is the 48 cubes the caves always kept, the
//!   ceiling 256).
//! - A [`Shape`] is a distance-like field: [`Shape::value`] is above zero inside it and falls at
//!   most [`Shape::slope`] for each Voxel of distance. **A brick's bound for a shape is the value
//!   at its centre plus or minus the slope times its half-diagonal** ([`Shape::bound_over`]), so
//!   whether a shape can touch a brick is a lookup and not a sampling of the brick. A shape's
//!   `value` may be an upper bound where the shape has a noise in its wall (the caves' roughness),
//!   and a shape may know a tighter test ([`Shape::reaches`]), as a tube does.
//! - Which Voxels a shape holds at a coarse level is [`Shape::covers`]: a Voxel of `half` (half its
//!   width less half a Voxel of level 0, see `Caves::carves`) is covered if the value at its middle
//!   is more than [`Effect::shrink`]: an added shape is sampled at the middle, as the Relief is, and
//!   a carved one must hold a ball of [`CARVE_BALL`] of `half` round the middle, which the tests
//!   measured as the closer to the pyramid than either the middle or the whole Voxel (see
//!   `caves.rs`).
//! - **The sea.** Carving never goes below sea level under water (ADR 0012): where the Relief is
//!   under the sea, a carving shape takes nothing at or below the sea's surface. See
//!   `Planet::carved`.
//!
//! The Planet holds its kinds as [`Formations`]: the tubes of the caves ([`crate::caves::Caves`])
//! first, then any others (`Planet::with_formations`). No kind adds yet; the test kind
//! (`formation::testing`) proves the path.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::caves::Tube;
use crate::world_map::{Family, Texel, WorldMap};
use crate::{Corners, biomes, distance};

/// What of a Voxel of half-width `half` a carving shape must hold, as a share of `half`: a ball of
/// this many `half`s round the Voxel's middle. At least 0.57, so that no tube carves a Voxel of
/// level 8 (12.8 m) or up (see `caves::carves_voxels_of`).
pub const CARVE_BALL: f64 = 0.6;

/// The kinds of allowance a Biome row may list in its `formations` (`biomes.toml`): the names the
/// table accepts. Kinds are added here as the tickets that build them land (#302, #300, #304).
pub const ALLOWANCE_KINDS: [&str; 2] = [TUBES, CRYSTALS];

/// The caves' tubes (`caves.rs`): a carving kind, everywhere there is land.
pub const TUBES: &str = "tubes";

/// Crystal clusters (`planet/crystals.rs`): the crystal country.
pub const CRYSTALS: &str = "crystals";

/// What a kind does to the Relief.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Its shapes are solid where they are, above the Relief or below it.
    Add,
    /// Its shapes are air where they are, in what is solid: the Relief and the added shapes.
    Carve,
}

impl Effect {
    /// How much of a Voxel's `half` a shape's value at the Voxel's middle must beat for it to cover
    /// the Voxel: 0 for an added shape, [`CARVE_BALL`] of it for a carved one.
    pub fn shrink(self, half: f64) -> f64 {
        match self {
            Effect::Add => 0.0,
            Effect::Carve => half * CARVE_BALL,
        }
    }
}

/// The middle of the box from `low` to `high` and half the length of its diagonal.
pub fn middle_and_half_diagonal(low: [f64; 3], high: [f64; 3]) -> ([f64; 3], f64) {
    let middle = std::array::from_fn(|k| (low[k] + high[k]) / 2.0);
    let half = distance(std::array::from_fn(|k| (high[k] - low[k]) / 2.0));
    (middle, half)
}

/// One shape of a kind: a distance-like field. See the module documentation.
pub trait Shape: Send + Sync {
    /// The field at `point`, in Voxels from the Planet's centre: above zero inside the shape and
    /// falling by at most [`Shape::slope`] for each Voxel of distance. Where the shape's wall has
    /// a noise, this is an upper bound on the wall's own value (the bound is of the shape without
    /// the noise's help; [`Shape::covers`] has the noise).
    fn value(&self, point: [f64; 3]) -> f64;

    /// The greatest slope of [`Shape::value`]: Voxels of value for each Voxel of distance.
    fn slope(&self) -> f64;

    /// Whether the Voxel sampled at `point`, whose [`Effect::shrink`] is `shrink`, is inside the
    /// shape. `seed` is the Planet's, for a shape with a noise in its wall, and `cache` holds that
    /// noise's lattice for the Voxels of a brick.
    fn covers(
        &self,
        _seed: u64,
        point: [f64; 3],
        shrink: f64,
        _cache: &mut Option<Corners>,
    ) -> bool {
        self.value(point) > shrink
    }

    /// The least and the greatest [`Shape::value`] over the box from `low` to `high`, grown by
    /// `margin`: the value at the box's middle, plus or minus the slope times the box's
    /// half-diagonal. The proof that a brick's bound holds is a test of this against sampling.
    fn bound_over(&self, low: [f64; 3], high: [f64; 3], margin: f64) -> (f64, f64) {
        let (middle, half) = middle_and_half_diagonal(low, high);
        let (value, spread) = (self.value(middle), self.slope() * (half + margin));
        (value - spread, value + spread)
    }

    /// Whether the shape may cover a Voxel sampled in the box from `low` to `high`, or within
    /// `margin` of it: false means that none does. A bound, not an exact test. The default is the
    /// bound over the box ([`Shape::bound_over`]) being above zero; a shape that knows a tighter
    /// one says it.
    fn reaches(&self, low: [f64; 3], high: [f64; 3], margin: f64) -> bool {
        self.bound_over(low, high, margin).1 > 0.0
    }

    /// How far `point`, which is inside the shape, is below its own top, along the line from the
    /// Planet's centre, in Voxels: what an added shape's Material is picked by (a sky island has
    /// topsoil on top and rock below). Carved shapes have none.
    fn depth(&self, _point: [f64; 3]) -> f64 {
        0.0
    }

    /// The tube of the caves that this is, if it is one: the crystal clusters of a cave are grown
    /// along its tubes' axes.
    fn tube(&self) -> Option<&Tube> {
        None
    }
}

/// The cubes of a kind's lattice of sites: a cube of `edge` Voxels holds the shapes made for it,
/// from the seed and the cube alone, and a shape reaches at most `overhang` Voxels outside it. So
/// the shapes near a box are those of the cubes that the box, grown by `overhang` and the margin
/// asked, touches.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lattice {
    pub edge: i32,
    pub overhang: f64,
}

impl Lattice {
    /// The index along an axis of the cube that holds the coordinate `c`.
    pub fn index(&self, c: f64) -> i32 {
        (c / f64::from(self.edge)).floor() as i32
    }

    /// The middle of the cube `cell`.
    pub fn middle(&self, cell: [i32; 3]) -> [f64; 3] {
        cell.map(|c| f64::from(c) * f64::from(self.edge) + f64::from(self.edge / 2))
    }

    /// The cubes that the box from `low` to `high` grown by `margin` touches, in the order x
    /// fastest, then y, then z: the order that a kind's shapes are found in.
    pub fn cells(
        &self,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
    ) -> impl Iterator<Item = [i32; 3]> {
        let grow = margin + self.overhang;
        let first = low.map(|c| self.index(c - grow));
        let last = high.map(|c| self.index(c + grow));
        (first[2]..=last[2]).flat_map(move |z| {
            (first[1]..=last[1]).flat_map(move |y| (first[0]..=last[0]).map(move |x| [x, y, z]))
        })
    }
}

/// What a kind reads of the world map to say how much it is allowed at a place (the allowance, 0 to
/// 1): the Biome row's density scale for the kind, if the row lists it, and the Landform family, the
/// steepness, the dryness and the climate of the ground there (#246, #249).
pub struct Ground<'a> {
    pub map: &'a WorldMap,
    /// The direction from the Planet's centre of the place.
    pub direction: [f64; 3],
    pub texel: Texel,
    /// The density the texel's Biome row gives the kind (`biomes.toml`, `formations`); `None` if it
    /// does not list it.
    pub density: Option<f64>,
}

impl<'a> Ground<'a> {
    /// The ground in the direction `direction` for the kind called `kind`.
    pub fn new(map: &'a WorldMap, kind: &str, direction: [f64; 3]) -> Ground<'a> {
        let texel = map.sample(direction);
        Ground {
            map,
            direction,
            density: row_density(&texel, kind),
            texel,
        }
    }

    /// The Landform family of the texel.
    pub fn family(&self) -> Family {
        self.texel.family
    }

    /// How dry the place is, from 0 (wet) to 1 (dry).
    pub fn dryness(&self) -> f64 {
        1.0 - f64::from(self.texel.moisture) / 255.0
    }

    /// The steepness of the map's ground here: the rise over the run of its elevation.
    pub fn steepness(&self) -> f64 {
        distance(self.map.grain_at(self.direction).slope)
    }
}

/// The density that the Biome row of `texel` gives the kind called `kind`, if it lists it.
pub fn row_density(texel: &Texel, kind: &str) -> Option<f64> {
    biomes::table()
        .get(texel.biome)
        .formations
        .iter()
        .find(|a| a.kind == kind)
        .map(|a| a.density)
}

/// How much crystal clusters are allowed at `texel`, from 0 to 1: its Biome row's density for
/// [`CRYSTALS`], if the row lists it, and until #300 and #304 add the crystal rows, **a stand-in**:
/// the crystal country that the world map's noise marks on the texel (`Extra::CRYSTALS`), which is
/// what the clusters grew in before allowances (`Regions::CRYSTAL_CAVES`).
pub fn crystal_allowance(texel: &Texel) -> f64 {
    row_density(texel, CRYSTALS).unwrap_or_else(|| {
        if texel.extra.contains(crate::world_map::Extra::CRYSTALS) {
            1.0
        } else {
            0.0
        }
    })
}

/// What the cave tubes and the other kinds need of the Planet to find their shapes.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub map: &'a WorldMap,
    /// Tells these Formations' cubes from another's in a thread's cache ([`cached`]).
    pub planet: u64,
    /// The kind's place among these Formations: its number in the cache.
    pub kind: u8,
}

/// A family of shapes. See the module documentation.
pub trait Kind: Send + Sync {
    /// The kind's name: what a Biome row's `formations` calls it (see [`ALLOWANCE_KINDS`]).
    fn name(&self) -> &'static str;

    fn effect(&self) -> Effect;

    /// For an added kind, how far above the map's elevation a shape reaches, in Voxels, at the
    /// most. The brick's bound on the ground is widened by it where the kind is allowed. 0 for a
    /// carving kind.
    fn reach_above(&self) -> f64 {
        0.0
    }

    /// For an added kind, how far to the side of the place it stands on a shape reaches, in Voxels.
    fn reach_aside(&self) -> f64 {
        0.0
    }

    /// For a carving kind, the depths below the Relief that it carves between, `(above, below)`: a
    /// shape carves from `above` Voxels above the Relief (0 for the caves, which are under the
    /// ground; more for a window through an added arch) down to `below` Voxels under it.
    fn band(&self) -> (f64, f64) {
        (0.0, 0.0)
    }

    /// For a carving kind, the radius of the largest ball that any of its shapes holds, in Voxels:
    /// a Voxel of `half` can be carved only if `half` times [`CARVE_BALL`] is less.
    fn inradius(&self) -> f64 {
        f64::INFINITY
    }

    /// How much of the kind the world map allows at `ground`, from 0 to 1.
    fn allowance(&self, ground: &Ground<'_>) -> f64;

    /// Calls `visit` for each shape of the kind that may cover a Voxel sampled in the box from `low`
    /// to `high` or within `margin` of it ([`Shape::reaches`]), in the order of the lattice's cubes,
    /// until it says `true`; whether it did.
    fn near(
        &self,
        at: Context<'_>,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
        visit: &mut dyn FnMut(&Arc<dyn Shape>) -> bool,
    ) -> bool;

    /// Whether a shape of the kind may cover a Voxel in the box, as [`Kind::near`] says. A kind that
    /// does not make shapes for a box too wide to ask for says `true`, and so does it for those.
    fn touches(&self, at: Context<'_>, low: [f64; 3], high: [f64; 3], margin: f64) -> bool {
        self.near(at, low, high, margin, &mut |_| true)
    }
}

/// A carving shape, with the depths its kind carves between ([`Kind::band`]).
#[derive(Clone)]
pub struct Carver {
    pub shape: Arc<dyn Shape>,
    pub band: (f64, f64),
}

/// What the cache of a thread holds, and what it makes room for. See [`cache_cells`].
pub const CACHE_CELLS: (usize, usize) = (48, 256);

/// A cube's shapes at most, in bytes, which [`cache_cells`] counts the cubes by: the most that a
/// cube of tubes holds, with their `Arc`s, is a little over 10 KiB (a test holds it to this).
pub const CELL_BYTES: u64 = 16 * 1024;

/// A thread's cache is this share of the machine's memory, divided among its threads.
const CACHE_SHARE: u64 = 512;

/// How many cubes of sites each thread keeps, for a machine with `profile`: its memory's 512th,
/// shared among its threads, in cubes of [`CELL_BYTES`], held between [`CACHE_CELLS`]'s floor (what
/// the caves always kept, and what a machine with next to no memory gets) and its ceiling (which
/// a machine of 64 GiB and 16 threads reaches). The low-end reference's 4 threads and 5 GiB give
/// 160 cubes, 2.5 MiB a thread.
pub fn cache_cells(profile: &machine::Profile) -> usize {
    let per_thread = profile.memory / CACHE_SHARE / profile.threads.max(1) as u64;
    ((per_thread / CELL_BYTES) as usize).clamp(CACHE_CELLS.0, CACHE_CELLS.1)
}

/// What a thread keeps, one ring for every kind and every type of cube: the next place to put one,
/// and each as (the Planet's id, the kind's number, the cube, what was made, with its type). One
/// ring, so the budget of [`cache_cells`] is what a thread keeps in all, not for each type.
struct Kept {
    next: usize,
    entries: Vec<Cube>,
}

/// One kept cube. See [`Kept`].
type Cube = (u64, u8, [i32; 3], TypeId, Arc<dyn Any + Send + Sync>);

impl Kept {
    fn find<T: Send + Sync + 'static>(
        &self,
        planet: u64,
        kind: u8,
        cell: [i32; 3],
    ) -> Option<Arc<T>> {
        let id = TypeId::of::<T>();
        let found = (self.entries.iter())
            .find(|e| e.0 == planet && e.1 == kind && e.2 == cell && e.3 == id)?;
        found.4.clone().downcast::<T>().ok()
    }

    /// Keeps `made`, the oldest entry replaced first once there are `capacity` in all.
    fn keep<T: Send + Sync + 'static>(
        &mut self,
        capacity: usize,
        planet: u64,
        kind: u8,
        cell: [i32; 3],
        made: Arc<T>,
    ) {
        let entry = (planet, kind, cell, TypeId::of::<T>(), made as Arc<_>);
        if self.entries.len() < capacity {
            self.entries.push(entry);
        } else {
            let at = self.next % self.entries.len();
            self.entries[at] = entry;
            self.next = (at + 1) % self.entries.len();
        }
    }
}

thread_local! {
    /// The cubes this thread made or asked for last, of every kind. It only saves work: a cube is
    /// the same however it is got.
    static KEPT: RefCell<Kept> = const { RefCell::new(Kept { next: 0, entries: Vec::new() }) };
}

/// The most cubes a thread keeps, in all: [`cache_cells`] of this machine's profile, read once.
fn capacity() -> usize {
    static CAPACITY: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *CAPACITY.get_or_init(|| cache_cells(&machine::profile()))
}

/// The cube `cell` of the kind numbered `kind` of the Planet `planet`, from this thread's kept
/// cubes, or made by `make` and kept (the oldest thrown out once the thread keeps [`cache_cells`]
/// cubes in all, of every kind and type). The cube is the same either way: `make` must be a
/// function of the seed and the cube alone.
pub fn cached<T: Send + Sync + 'static>(
    planet: u64,
    kind: u8,
    cell: [i32; 3],
    make: impl FnOnce() -> T,
) -> Arc<T> {
    if let Some(kept) = KEPT.with(|k| k.borrow().find::<T>(planet, kind, cell)) {
        return kept;
    }
    // `make` may itself ask for a cube: the borrow is not held across it.
    let made = Arc::new(make());
    let capacity = capacity();
    KEPT.with(|k| {
        k.borrow_mut()
            .keep(capacity, planet, kind, cell, made.clone())
    });
    made
}

/// How many cubes this thread keeps now, of every type: for the tests.
#[cfg(test)]
pub(crate) fn kept_now() -> usize {
    KEPT.with(|k| k.borrow().entries.len())
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// A kind with whether the map allows it anywhere, found when the Planet's Formations are made.
struct Entry {
    kind: Arc<dyn Kind>,
    /// Whether any texel of the map has a share of the kind that is above zero: a kind that no
    /// texel allows adds nothing, and widens no bound.
    anywhere: bool,
}

/// The kinds of a Planet's Formations. See the module documentation.
pub struct Formations {
    /// Tells these Formations' cubes from another Planet's in a thread's cache.
    id: u64,
    entries: Vec<Entry>,
    /// The greatest [`Kind::reach_above`] of an added kind that is allowed anywhere: what
    /// `Planet::max_radius` and the horizon cap's highest ground add.
    largest_reach: f64,
    /// The greatest `above` of a carving kind's band.
    carve_above: f64,
}

impl Formations {
    /// The Formations of a Planet of `map` with `kinds`, the first of which is the caves' tubes. For
    /// each added kind the map is read once, to see whether any texel allows it.
    pub fn new(map: &WorldMap, kinds: Vec<Arc<dyn Kind>>) -> Formations {
        let entries: Vec<Entry> = kinds
            .into_iter()
            .map(|kind| Entry {
                anywhere: kind.effect() == Effect::Carve || allowed_anywhere(kind.as_ref(), map),
                kind,
            })
            .collect();
        let largest_reach = (entries.iter())
            .filter(|e| e.kind.effect() == Effect::Add && e.anywhere)
            .map(|e| e.kind.reach_above())
            .fold(0.0, f64::max);
        let carve_above = (entries.iter())
            .filter(|e| e.kind.effect() == Effect::Carve)
            .map(|e| e.kind.band().0)
            .fold(0.0, f64::max);
        Formations {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            entries,
            largest_reach,
            carve_above,
        }
    }

    pub(crate) fn context<'a>(&self, map: &'a WorldMap, kind: usize) -> Context<'a> {
        Context {
            map,
            planet: self.id,
            kind: kind as u8,
        }
    }

    /// Whether any added kind is allowed anywhere on the map.
    pub fn adds(&self) -> bool {
        self.largest_reach > 0.0
            || self
                .entries
                .iter()
                .any(|e| e.kind.effect() == Effect::Add && e.anywhere)
    }

    /// The greatest reach above the map's elevation of an added kind that is allowed anywhere.
    pub fn largest_reach(&self) -> f64 {
        self.largest_reach
    }

    /// How far above the Relief a carving kind may carve, at the most (0 for the caves).
    pub fn carve_above(&self) -> f64 {
        self.carve_above
    }

    /// The names of the kinds, in order.
    pub fn names(&self) -> Vec<&'static str> {
        self.entries.iter().map(|e| e.kind.name()).collect()
    }

    /// The added shapes that may cover a Voxel sampled in the box from `low` to `high` or within
    /// `margin` of it, of the kinds that are allowed within reach of the box.
    pub fn adds_near(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
    ) -> Vec<Arc<dyn Shape>> {
        let mut found = Vec::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let kind = entry.kind.as_ref();
            if kind.effect() != Effect::Add
                || !entry.anywhere
                || !allowed_near(
                    kind,
                    map,
                    &box_corners(low, high),
                    kind.reach_aside() + margin,
                )
            {
                continue;
            }
            kind.near(self.context(map, at), low, high, margin, &mut |shape| {
                found.push(shape.clone());
                false
            });
        }
        found
    }

    /// The carving shapes that may cover a Voxel sampled in the box from `low` to `high` or
    /// within `margin` of it, kind by kind, each with its kind's band.
    pub fn carvers_near(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
    ) -> Vec<Carver> {
        let mut found = Vec::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let kind = entry.kind.as_ref();
            if kind.effect() != Effect::Carve {
                continue;
            }
            let band = kind.band();
            kind.near(self.context(map, at), low, high, margin, &mut |shape| {
                found.push(Carver {
                    shape: shape.clone(),
                    band,
                });
                false
            });
        }
        found
    }

    /// Whether a carving kind may carve a Voxel of the brick sampled with Voxels of `half`, whose
    /// ground is at least `shallowest` Voxels above it (below it if negative) and where the ground
    /// is at most `highest` above sea level: not if it is too far under the ground or the Relief is
    /// under the sea and the kind does not reach up (the sea rule), nor if the Voxels are wider
    /// than the kind's shapes can hold ([`Kind::inradius`]).
    pub fn may_carve(&self, half: f64, shallowest: f64, highest: f64, sea_level: f64) -> bool {
        self.entries.iter().any(|e| {
            let kind = e.kind.as_ref();
            let (above, below) = kind.band();
            kind.effect() == Effect::Carve
                && shallowest < below
                && (highest >= sea_level || above > 0.0)
                && half * CARVE_BALL < kind.inradius()
        })
    }

    /// Whether a carving kind may carve a Voxel of level 0 in the box, given only the depth of the
    /// box under the Relief ([`Formations::may_carve`] for Voxels that are points), and so whether
    /// a carving shape can be in it: `solid_below` is true where this is false.
    pub fn may_carve_box(
        &self,
        map: &WorldMap,
        (low, high): ([f64; 3], [f64; 3]),
        margin: f64,
        (shallowest, highest, sea_level): (f64, f64, f64),
    ) -> bool {
        self.entries.iter().enumerate().any(|(at, e)| {
            let kind = e.kind.as_ref();
            let (above, below) = kind.band();
            kind.effect() == Effect::Carve
                && shallowest < below
                && (highest >= sea_level || above > 0.0)
                && kind.touches(self.context(map, at), low, high, margin)
        })
    }

    /// How far an added shape can reach into the box from `low` to `high`, in Voxels: the greatest
    /// reach of the kinds that are allowed within reach of the box, 0 if none. It is the larger of
    /// a kind's reach above the map's elevation and its reach to the side, so that the box grown by
    /// it holds both the ground that a shape stands on, which it overhangs, and its top.
    pub fn reach_over(&self, map: &WorldMap, low: [f64; 3], high: [f64; 3]) -> f64 {
        let corners = box_corners(low, high);
        (self.entries.iter())
            .filter(|e| e.kind.effect() == Effect::Add && e.anywhere)
            .filter(|e| allowed_near(e.kind.as_ref(), map, &corners, e.kind.reach_aside()))
            .map(|e| e.kind.reach_above().max(e.kind.reach_aside()))
            .fold(0.0, f64::max)
    }

    /// Whether no added kind is allowed within reach of the places in `directions` (a Spawn's
    /// ring): so that there is no Formation allowed overhead.
    pub fn none_allowed_over(&self, map: &WorldMap, directions: &[[f64; 3]], reach: f64) -> bool {
        (self.entries.iter())
            .filter(|e| e.kind.effect() == Effect::Add && e.anywhere)
            .all(|e| {
                !allowed_near(
                    e.kind.as_ref(),
                    map,
                    directions,
                    e.kind.reach_aside() + reach,
                )
            })
    }
}

fn box_corners(low: [f64; 3], high: [f64; 3]) -> [[f64; 3]; 8] {
    std::array::from_fn(|i| std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] }))
}

/// Whether any texel of `map` allows `kind`: the whole map, read once, a row of texels a piece on
/// all the threads (ADR 0003: a flag, so the same at any thread count). Only a Planet with an
/// added kind reads it, when its Formations are set (`Planet::with_formations`).
fn allowed_anywhere(kind: &dyn Kind, map: &WorldMap) -> bool {
    let size = map.size();
    machine::par_pieces(6 * size as usize, machine::threads(), |row| {
        let (face, j) = (row / size as usize, (row % size as usize) as u32);
        (0..size).any(|i| {
            let texel = map.texel(face, i, j);
            let ground = Ground {
                map,
                direction: map.texel_direction(face, i, j),
                density: row_density(&texel, kind.name()),
                texel,
            };
            kind.allowance(&ground) > 0.0
        })
    })
    .into_iter()
    .any(|found| found)
}

/// Whether `kind` is allowed at any texel that a place within `grow` Voxels of the hull of
/// `directions` can be over (points, as rays from the Planet's centre). A texel is at least
/// [`TEXEL_EDGE`] of the radius over the map's size across, so the texels are a rectangle of the
/// face that the hull is on, grown by `grow` in texels. Where the hull is on more than one face, or
/// the rectangle goes over a face's edge, it is not known and the kind is taken to be allowed: a
/// wider bound is a bound still.
pub fn allowed_near(kind: &dyn Kind, map: &WorldMap, directions: &[[f64; 3]], grow: f64) -> bool {
    let size = map.size() as i32;
    let mut face = None;
    let (mut x, mut y) = (
        (f64::INFINITY, f64::NEG_INFINITY),
        (f64::INFINITY, f64::NEG_INFINITY),
    );
    for &d in directions {
        let (f, px, py) = map.position_of(d);
        if *face.get_or_insert(f) != f {
            return true;
        }
        x = (x.0.min(px), x.1.max(px));
        y = (y.0.min(py), y.1.max(py));
    }
    let Some(face) = face else {
        return false;
    };
    let edge = TEXEL_EDGE * f64::from(map.radius()) / f64::from(size);
    let margin = (grow / edge).ceil() + 1.0;
    let (i0, i1) = ((x.0 - margin).floor() as i32, (x.1 + margin).floor() as i32);
    let (j0, j1) = ((y.0 - margin).floor() as i32, (y.1 + margin).floor() as i32);
    // A box wider than the limit is not read texel by texel: the scan is of its width squared, and
    // the answer that holds for any map is "allowed".
    if i1 - i0 >= MAX_BOX_TEXELS || j1 - j0 >= MAX_BOX_TEXELS {
        return true;
    }
    if i0 < 0 || j0 < 0 || i1 >= size || j1 >= size {
        return true;
    }
    (j0..=j1).any(|j| {
        (i0..=i1).any(|i| {
            let texel = map.texel(face, i as u32, j as u32);
            let ground = Ground {
                map,
                direction: map.texel_direction(face, i as u32, j as u32),
                density: row_density(&texel, kind.name()),
                texel,
            };
            kind.allowance(&ground) > 0.0
        })
    })
}

/// The widest box, in texels, that [`allowed_near`] reads the map over (grown by `grow`): at most
/// this many texels across each way, so at most 4 096 reads of the map a call, however wide the
/// box. A wider box takes the kind to be allowed in it, which is a bound still, so a Formation of a
/// long reach (#302) widens a region's box and costs no more reads. On the game's map (2 048
/// texels a face, a texel about 3 100 Voxels) the limit is a box of about 200 000 Voxels, 10 km.
pub const MAX_BOX_TEXELS: i32 = 64;

/// The least a texel is across, as a share of the radius over the map's size in texels: a texel is
/// about `pi / 2 * 2 / 3` of that at the narrowest (`WorldMap::texel_area`).
pub(crate) const TEXEL_EDGE: f64 = 1.0;

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
