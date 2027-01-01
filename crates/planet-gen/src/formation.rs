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
//! first, then the standing kinds ([`standing_kinds`], #302) or any others
//! (`Planet::with_formations`); the test kind (`formation::testing`) proves the path.

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::caves::Tube;
use crate::vines::Strand;
use crate::world_map::{Family, Texel, WorldMap};
use crate::{Corners, biomes, distance};
pub(crate) use cliff::CURTAIN_MARGIN;

/// What of a Voxel of half-width `half` a carving shape must hold, as a share of `half`: a ball of
/// this many `half`s round the Voxel's middle. At least 0.57, so that no tube carves a Voxel of
/// level 8 (12.8 m) or up (see `caves::carves_voxels_of`).
pub const CARVE_BALL: f64 = 0.6;

/// The kinds of allowance a Biome row may list in its `formations` (`biomes.toml`): the names the
/// table accepts. Kinds are added here as the tickets that build them land (#302, #300, #304).
pub const ALLOWANCE_KINDS: [&str; 6] =
    [TUBES, CRYSTALS, SPIRES, ARCHES, LEANING_CLIFFS, SEA_STACKS];

/// The caves' tubes (`caves.rs`): a carving kind, everywhere there is land.
pub const TUBES: &str = "tubes";

/// Crystal clusters (`planet/crystals.rs`): the crystal country.
pub const CRYSTALS: &str = "crystals";

/// Spires, alone or in groups (`formation/spire.rs`, #302).
pub const SPIRES: &str = "spires";

/// Arches and windows (`formation/arch.rs`, #302).
pub const ARCHES: &str = "arches";

/// Leaning cliffs: slabs on steep faces (`formation/cliff.rs`, #302).
pub const LEANING_CLIFFS: &str = "leaning cliffs";

/// Sea stacks, spires in the shallows off a cliff coast (`formation/spire.rs`, #302).
pub const SEA_STACKS: &str = "sea stacks";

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

    /// Whether the Voxel sampled at `point` is inside the added shape, for a Voxel `size` Voxels
    /// of level 0 across (1 at level 0): [`Shape::covers`] for an added shape, but for a thin kind
    /// that is kept at least a Voxel of each level across until it is under about 4 Voxels high
    /// (#302: spires, sea stacks and arch bands), which is where `size` is used. The thickening is
    /// part of the shape's bound too: the bricks ask for shapes with a margin of `size`
    /// (`Planet::adds_near`), which holds it.
    fn covers_sized(
        &self,
        seed: u64,
        point: [f64; 3],
        _size: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        self.covers(seed, point, Effect::Add.shrink(0.0), cache)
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

    /// Whether snow lies on the open tops inside this shape where the Biome's ground is snow: a
    /// leaning cliff's ledges (#593), which are steep ground's rock otherwise.
    fn holds_snow(&self) -> bool {
        false
    }

    /// How much the shape's rock is under vines (#530), 0 to 1: its own Biome's `vines`.
    fn vines(&self) -> f64 {
        0.0
    }

    /// Whether the skin of vines covers the shape's face at `point`; `sea` is the sea's radius.
    fn skinned(&self, _seed: u64, _point: [f64; 3], _sea: f64, _size: f64) -> bool {
        false
    }

    /// Calls `visit` for each cord of the shape's curtains (#530) that may have a Voxel `size`
    /// wide in the box from `low` to `high`.
    fn strands(
        &self,
        _seed: u64,
        _low: [f64; 3],
        _high: [f64; 3],
        _size: f64,
        _visit: &mut dyn FnMut(&Strand),
    ) {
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
    /// The face and texel coordinates of `texel` after the shared map warp (#417).
    pub(crate) location: (usize, u32, u32),
    /// The density the texel's Biome row gives the kind (`biomes.toml`, `formations`); `None` if it
    /// does not list it.
    pub density: Option<f64>,
    /// Whether this is a texel of the map itself (the per-texel allowed bits) rather than a place
    /// read through the shared warp.
    raw: bool,
}

impl<'a> Ground<'a> {
    /// The ground in the direction `direction` for the kind called `kind`: the warped texel, as
    /// the ground's Biome and strata are read there (#417).
    pub fn new(map: &'a WorldMap, kind: &str, direction: [f64; 3]) -> Ground<'a> {
        let location = map.warped_locate(direction);
        let texel = map.texel(location.0, location.1, location.2);
        Ground {
            map,
            direction,
            location,
            density: row_density(&texel, kind),
            texel,
            raw: false,
        }
    }

    /// The ground of the map's own texel `(face, i, j)`, with no warp: what the per-texel allowed
    /// bits of a kind are made from (`texel_allows`).
    pub(crate) fn at_texel(
        map: &'a WorldMap,
        kind: &str,
        face: usize,
        i: u32,
        j: u32,
    ) -> Ground<'a> {
        let texel = map.texel(face, i, j);
        Ground {
            map,
            direction: map.texel_direction(face, i, j),
            location: (face, i, j),
            density: row_density(&texel, kind),
            texel,
            raw: true,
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
        let grain = if self.raw {
            self.map.grain_at_unwarped(self.direction)
        } else {
            self.map.grain_at(self.direction)
        };
        distance(grain.slope)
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

/// The kinds that the game's Planet adds besides the caves' tubes (#302), in the order of their
/// numbers in a thread's cache: spires, sea stacks, arches, the windows that carve through them, and
/// leaning cliffs. Each is allowed where a Biome row lists it (`biomes.toml`).
pub fn standing_kinds() -> Vec<Arc<dyn Kind>> {
    vec![
        Arc::new(spire::Spires::land()),
        Arc::new(spire::Spires::sea_stacks()),
        Arc::new(arch::Arches::new()),
        Arc::new(arch::Windows::new()),
        Arc::new(cliff::LeaningCliffs::new()),
    ]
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

    /// A key for the test Planet cache if this kind is a built-in one in a configuration the
    /// cache can identify, or `None` for a kind with its own rule or state (which is then built
    /// fresh every time, never read from a cache file).
    #[doc(hidden)]
    fn cache_key(&self) -> Option<u64> {
        None
    }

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

    /// How much of the kind the world map allows at `ground`, from 0 to 1. It is the allowance of
    /// the **texel**, the same wherever in the texel `ground` is: the kind is read at the texel's
    /// centre by [`Allowed`] (the bound), and at a site by its own direction (the shapes), so a
    /// site is only placed where this is above zero. A kind that is stricter at a site says so
    /// there, not here.
    fn allowance(&self, ground: &Ground<'_>) -> f64;

    /// For a carving kind that cuts the shapes of an added kind (the windows of the arches), the name
    /// of that kind: the carving kind is asked only where that kind is allowed (its bits,
    /// [`Allowed`]), and `solid_below` is not held back by it elsewhere. `None` for the tubes, which
    /// ask their own cubes.
    fn allowed_as(&self) -> Option<&'static str> {
        None
    }

    /// Whether shapes of the kind can hang curtains of vines (#530). Only those are asked for
    /// cords, so that a brick pays nothing for the other kinds.
    fn hangs(&self) -> bool {
        false
    }

    /// Whether the kind can be allowed at `texel`: a cheap test, false meaning that
    /// [`Kind::allowance`] is zero there, which spares the map's scan the call. The default is yes.
    fn may_allow(&self, _texel: &Texel) -> bool {
        true
    }

    /// Where [`Kind::allowance`] can be over zero by the Biome rows, which spares the map's scan
    /// ([`Allowed`]) the call elsewhere. The default is anywhere.
    fn allowed_by(&self) -> AllowedBy {
        AllowedBy::Anywhere
    }

    /// Whether a shape of the kind can be seen at a level whose Voxels are `size` of a Voxel apart
    /// (a brick's [`Samples::size`]): the thickened kinds that stand up at most 4 of those Voxels
    /// are lost at the level, the arches' fins where a Voxel's volume is over the biggest fin's
    /// (#302), and the leaning cliffs from level 10, whose Voxels are thicker than a slab. So a
    /// coarse brick, whose box takes millions of the lattice's cubes, does not ask for them. It
    /// says what a brick's content holds, not what the bounds about the Voxels of level 0 hold
    /// ([`Formations::reach_over`]). The default is yes: the tubes and the crystals.
    fn seen_at(&self, _size: f64) -> bool {
        true
    }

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
    /// Where a cube was last seen in `entries`, by [`hint_of`] it: looked at first, so that a
    /// lookup does not read the whole ring (near a cliff a point asks for dozens of cubes). A
    /// hint that is stale, or another cube's, costs the search it would have saved.
    hints: [u16; HINTS],
}

/// The hints of [`Kept`]: a power of 2, several times the most cubes kept, 2 KiB a thread.
const HINTS: usize = 1024;

/// The slot of the hint for the cube `cell` of the kind `kind` of the Planet `planet`.
fn hint_of(planet: u64, kind: u8, cell: [i32; 3]) -> usize {
    let [x, y, z] = cell.map(|c| c as u32);
    let mixed = x.wrapping_mul(0x9E37_79B1)
        ^ y.wrapping_mul(0x85EB_CA77)
        ^ z.wrapping_mul(0xC2B2_AE3D)
        ^ (u32::from(kind) ^ (planet as u32) << 8).wrapping_mul(0x27D4_EB2F);
    (mixed >> (u32::BITS - HINTS.ilog2())) as usize
}

/// One kept cube. See [`Kept`].
type Cube = (u64, u8, [i32; 3], TypeId, Arc<dyn Any + Send + Sync>);

impl Kept {
    fn find<T: Send + Sync + 'static>(
        &mut self,
        planet: u64,
        kind: u8,
        cell: [i32; 3],
    ) -> Option<Arc<T>> {
        let id = TypeId::of::<T>();
        let is = |e: &Cube| e.2 == cell && e.1 == kind && e.0 == planet && e.3 == id;
        let slot = hint_of(planet, kind, cell);
        let mut at = usize::from(self.hints[slot]);
        if !self.entries.get(at).is_some_and(is) {
            at = self.entries.iter().position(is)?;
            self.hints[slot] = at as u16;
        }
        self.entries[at].4.clone().downcast::<T>().ok()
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
        let at = if self.entries.len() < capacity {
            self.entries.push(entry);
            self.entries.len() - 1
        } else {
            let at = self.next % self.entries.len();
            self.entries[at] = entry;
            self.next = (at + 1) % self.entries.len();
            at
        };
        self.hints[hint_of(planet, kind, cell)] = at as u16;
    }
}

thread_local! {
    /// The cubes this thread made or asked for last, of every kind. It only saves work: a cube is
    /// the same however it is got.
    static KEPT: RefCell<Kept> = const {
        RefCell::new(Kept {
            next: 0,
            entries: Vec::new(),
            hints: [0; HINTS],
        })
    };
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
    if let Some(kept) = KEPT.with(|k| k.borrow_mut().find::<T>(planet, kind, cell)) {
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

/// The edge of the cubes that a thread remembers being near a curtain or not, in Voxels: 25.6 m,
/// which every brick that has curtains lies wholly inside one of.
const HANG_CELL: f64 = 512.0;
/// How many of those cubes a thread remembers: 8 KB.
const HANG_CELLS: usize = 256;

/// A Planet's Formations and one of their cubes of [`HANG_CELL`], and whether it is near.
type Hanging = Option<((u64, [i32; 3]), bool)>;

/// What [`Formations::hanging_near`] calls for each shape, with its kind.
type HangingVisit<'a> = dyn FnMut(&dyn Kind, &Arc<dyn Shape>) -> bool + 'a;

thread_local! {
    static HANGING: [std::cell::Cell<Hanging>; HANG_CELLS] =
        const { [const { std::cell::Cell::new(None) }; HANG_CELLS] };
}

/// A kind with where the map allows it, found when the Planet's Formations are made.
struct Entry {
    kind: Arc<dyn Kind>,
    /// The texels that allow the kind: none for a kind that no texel allows, which adds nothing and
    /// widens no bound. Read for a carving kind as nothing (it asks its own cubes).
    allowed: Allowed,
}

/// Which texels a [`Kind`] can be allowed on, by their Biome rows ([`Kind::allowed_by`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllowedBy {
    /// Any texel (that [`Kind::may_allow`] does not refuse).
    Anywhere,
    /// Only a texel whose own Biome row gives the kind a density over 0.
    OwnRow,
    /// Only a texel with such a row in one of its eight neighbours.
    NeighbourRow,
    /// Exactly the texels whose own Biome row does so and that are steep, or have a steep
    /// neighbour ([`WorldMap::steepest_near`] of at least [`cliff::STEEP`]): the whole of the
    /// allowance of the leaning cliffs. The scan answers it itself ([`Steep`]), so that each
    /// texel's steepness is worked out once and not for each of the nine texels beside it.
    OwnRowSteep,
}

/// The rows of texels a piece of the map's scan ([`Allowed::of_each`]).
const SCAN_ROWS: u32 = 16;

/// Which texels about a piece of the map's scan are steep, each worked out when first asked and
/// kept: the piece's rows of one face and one more on each side, a texel past each edge.
struct Steep<'a> {
    map: &'a WorldMap,
    face: usize,
    /// The first row of the piece.
    first: i32,
    width: usize,
    known: Vec<Option<bool>>,
}

impl<'a> Steep<'a> {
    fn new(map: &'a WorldMap, face: usize, first: u32) -> Steep<'a> {
        let width = map.size() as usize + 2;
        Steep {
            map,
            face,
            first: first as i32,
            width,
            known: vec![None; width * (SCAN_ROWS as usize + 2)],
        }
    }

    /// Whether the texel `(i, j)` of the piece, or one of the eight around it, is steep.
    fn near(&mut self, i: u32, j: u32) -> bool {
        let (i, j) = (i as i32, j as i32);
        (-1..=1).any(|dj| (-1..=1).any(|di| self.at(i + di, j + dj)))
    }

    fn at(&mut self, i: i32, j: i32) -> bool {
        let at = (j - self.first + 1) as usize * self.width + (i + 1) as usize;
        let (map, face) = (self.map, self.face);
        *self.known[at].get_or_insert_with(|| map.steepness_beyond(face, i, j) >= cliff::STEEP)
    }
}

/// One added kind in the map's scan for its allowed texels ([`Allowed::of_each`]).
struct Scan<'a> {
    kind: &'a dyn Kind,
    by: AllowedBy,
    /// Whether each Biome's row gives the kind a density over 0, by the Biome's id.
    listed: [bool; 256],
}

impl<'a> Scan<'a> {
    fn new(kind: &'a dyn Kind) -> Scan<'a> {
        let table = biomes::table();
        let mut listed = [false; 256];
        for id in table.ids() {
            listed[usize::from(id.0)] = (table.get(id).formations.iter())
                .find(|a| a.kind == kind.name())
                .is_some_and(|a| a.density > 0.0);
        }
        Scan {
            kind,
            by: kind.allowed_by(),
            listed,
        }
    }

    /// Whether any texel of any map could allow the kind: not if it asks for a Biome row and no
    /// row lists it.
    fn possible(&self) -> bool {
        self.by == AllowedBy::Anywhere || self.listed.contains(&true)
    }

    /// Whether the texel `(face, i, j)`, which is `texel`, allows the kind: [`texel_allows`],
    /// with the Biome rows asked first.
    fn allows(&self, steep: &mut Steep, texel: &Texel, i: u32, j: u32) -> bool {
        let (map, face) = (steep.map, steep.face);
        let listed = |t: &Texel| self.listed[usize::from(t.biome.0)];
        let asked = || {
            self.kind
                .allowance(&Ground::at_texel(map, self.kind.name(), face, i, j))
                > 0.0
        };
        let may = || self.kind.may_allow(texel);
        // The row is asked first where the kind has to be in it: it is the cheaper question.
        match self.by {
            AllowedBy::Anywhere => may() && asked(),
            AllowedBy::OwnRow => listed(texel) && may() && asked(),
            AllowedBy::NeighbourRow => may() && map.any_neighbour(face, i, j, listed) && asked(),
            AllowedBy::OwnRowSteep => listed(texel) && may() && steep.near(i, j),
        }
    }
}

/// Which texels of the map allow a kind: a bit a texel, made once when the Planet's Formations are
/// made, so that a brick's question "is the kind allowed within reach of this box" is a few reads of
/// bits and not of the map, whatever the kind's allowance costs to work out (the leaning cliffs read
/// the steepness of nine texels, the sea stacks the Biomes beside them). A texel that
/// [`Kind::may_allow`] says no to is not asked.
#[derive(Clone)]
pub struct Allowed {
    size: u32,
    /// Row `face * size + j`, `words` words of bits, texel `i` at bit `i`.
    bits: Arc<Vec<u64>>,
    words: usize,
    any: bool,
}

impl Allowed {
    /// The texels of `map` that allow each of `kinds`: the map read once for all of them,
    /// [`SCAN_ROWS`] rows of texels a piece on `threads` threads (ADR 0003: bits, so the same at
    /// any thread count).
    /// Each texel was read and decoded once for each kind, which was 4 s of the load on the
    /// low-end profile (#417).
    fn of_each(kinds: &[&dyn Kind], map: &WorldMap, threads: usize) -> Vec<Allowed> {
        let size = map.size();
        let words = (size as usize).div_ceil(64);
        let texel_rows = 6 * size as usize;
        let scans: Vec<Scan> = kinds.iter().map(|&kind| Scan::new(kind)).collect();
        // A kind that no Biome row can allow is not looked for.
        let looked: Vec<&Scan> = scans.iter().filter(|s| s.possible()).collect();
        let per_face = size.div_ceil(SCAN_ROWS) as usize;
        let pieces = if looked.is_empty() {
            Vec::new()
        } else {
            machine::par_pieces(6 * per_face, threads, |piece| {
                let face = piece / per_face;
                let first = (piece % per_face) as u32 * SCAN_ROWS;
                let last = (first + SCAN_ROWS).min(size);
                let mut steep = Steep::new(map, face, first);
                // Each row's words for each looked-for kind, one after the other.
                let mut mine = vec![0u64; words * looked.len() * (last - first) as usize];
                for (j, row) in (first..last).zip(mine.chunks_exact_mut(words * looked.len())) {
                    for i in 0..size {
                        let texel = map.texel(face, i, j);
                        for (n, scan) in looked.iter().enumerate() {
                            if scan.allows(&mut steep, &texel, i, j) {
                                row[n * words + i as usize / 64] |= 1 << (i % 64);
                            }
                        }
                    }
                }
                mine
            })
        };
        // The pieces are in the order of the rows.
        let rows = pieces.concat();
        let mut next = 0;
        (scans.iter())
            .map(|scan| {
                let mut bits = vec![0u64; words * texel_rows];
                if scan.possible() {
                    let of_rows = rows.chunks_exact(words * looked.len());
                    for (into, row) in bits.chunks_exact_mut(words).zip(of_rows) {
                        into.copy_from_slice(&row[next * words..][..words]);
                    }
                    next += 1;
                }
                let any = bits.iter().any(|&w| w != 0);
                Allowed {
                    size,
                    bits: Arc::new(bits),
                    words,
                    any,
                }
            })
            .collect()
    }

    /// No texel: for a kind that carves, which asks its own cubes.
    fn none(map: &WorldMap) -> Allowed {
        Allowed {
            size: map.size(),
            bits: Arc::new(Vec::new()),
            words: 0,
            any: false,
        }
    }

    /// Whether the bits were made (the kind is asked where they are set), not `none`.
    fn made(&self) -> bool {
        !self.bits.is_empty()
    }

    /// Whether any texel of the map allows the kind.
    pub fn anywhere(&self) -> bool {
        self.any
    }

    /// The share of the Planet's area that the texels allowing the kind cover, from 0 to 1.
    pub fn share(&self, map: &WorldMap) -> f64 {
        // The faces are alike: the weights of a face's texels are the same for each face, and what
        // they add up to is the Planet's whole.
        let (mut share, mut whole) = (0.0, 0.0);
        for face in 0..6 {
            for j in 0..self.size {
                for i in 0..self.size {
                    let area = map.texel_area(i, j);
                    whole += area;
                    if self.get(face, i, j) {
                        share += area;
                    }
                }
            }
        }
        share / whole
    }

    /// How many texels allow the kind.
    pub fn count(&self) -> usize {
        self.bits.iter().map(|w| w.count_ones() as usize).sum()
    }

    fn get(&self, face: usize, i: u32, j: u32) -> bool {
        let row = (face * self.size as usize + j as usize) * self.words;
        self.bits[row + i as usize / 64] >> (i % 64) & 1 != 0
    }

    /// Whether any texel `i0` to `i1` (both ends included) of row `j` of `face` is allowed, a word
    /// at a time: a box a kind's reach wide is a few texels across at every brick.
    fn any_in_row(&self, face: usize, j: i32, (i0, i1): (i32, i32)) -> bool {
        let row = (face * self.size as usize + j as usize) * self.words;
        let (i0, i1) = (i0 as usize, i1 as usize);
        (i0 / 64..=i1 / 64).any(|w| {
            let first = if w == i0 / 64 { i0 % 64 } else { 0 };
            let last = if w == i1 / 64 { i1 % 64 } else { 63 };
            let mask = (u64::MAX >> (63 - (last - first))) << first;
            self.bits[row + w] & mask != 0
        })
    }

    /// [`Allowed::near`] for the corners of the box from `low` to `high`, whose texels on the map
    /// are found once for the kinds that ask about it one after the other.
    fn near_box(&self, map: &WorldMap, low: [f64; 3], high: [f64; 3], grow: f64) -> bool {
        if !self.any {
            return false;
        }
        match texels_of(map, hull_of_box(map, low, high), grow) {
            Near::Unknown(allowed) => allowed,
            Near::Box(face, is, (j0, j1)) => (j0..=j1).any(|j| self.any_in_row(face, j, is)),
        }
    }

    /// Whether the kind is allowed at any texel that a place within `grow` Voxels of the hull of
    /// `directions` can be over: [`allowed_near`] over the bits.
    pub fn near(&self, map: &WorldMap, directions: &[[f64; 3]], grow: f64) -> bool {
        self.near_within(map, directions, grow, MAX_BOX_TEXELS)
    }

    /// [`Allowed::near`] reading a box of fewer than `widest` texels across each way.
    fn near_within(&self, map: &WorldMap, directions: &[[f64; 3]], grow: f64, widest: i32) -> bool {
        // A kind that no texel allows is allowed nowhere near: no need to find the texels.
        if !self.any {
            return false;
        }
        match texels_within(map, hull_of(map, directions), grow, widest) {
            Near::Unknown(allowed) => allowed,
            Near::Box(face, is, (j0, j1)) => (j0..=j1).any(|j| self.any_in_row(face, j, is)),
        }
    }
}

/// Whether the texel `(face, i, j)` allows `kind`.
fn texel_allows(kind: &dyn Kind, map: &WorldMap, face: usize, i: u32, j: u32) -> bool {
    let texel = map.texel(face, i, j);
    if !kind.may_allow(&texel) {
        return false;
    }
    let ground = Ground::at_texel(map, kind.name(), face, i, j);
    kind.allowance(&ground) > 0.0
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
    /// The Formations of a Planet of `map` with `kinds`, the first of which is the caves' tubes.
    /// The map is read once, to see which texels allow each added kind; a carving kind that
    /// cuts an added kind's shapes (`Kind::allowed_as`) shares that kind's bits.
    pub fn new(map: &WorldMap, kinds: Vec<Arc<dyn Kind>>) -> Formations {
        let added: Vec<&dyn Kind> = (kinds.iter())
            .filter(|k| k.effect() != Effect::Carve)
            .map(|k| k.as_ref())
            .collect();
        let mut scanned = Allowed::of_each(&added, map, machine::threads()).into_iter();
        let mut entries: Vec<Entry> = kinds
            .into_iter()
            .map(|kind| Entry {
                allowed: if kind.effect() == Effect::Carve {
                    Allowed::none(map)
                } else {
                    scanned.next().expect("one for each added kind")
                },
                kind,
            })
            .collect();
        // A carving kind that cuts an added kind's shapes is allowed where that kind is.
        for at in 0..entries.len() {
            if let Some(name) = entries[at].kind.allowed_as()
                && let Some(of) = entries.iter().find(|e| e.kind.name() == name)
            {
                entries[at].allowed = of.allowed.clone();
            }
        }
        let largest_reach = (entries.iter())
            .filter(|e| e.kind.effect() == Effect::Add && e.allowed.anywhere())
            .map(|e| e.kind.reach_above())
            .fold(0.0, f64::max);
        let carve_above = (entries.iter())
            .filter(|e| {
                e.kind.effect() == Effect::Carve && (!e.allowed.made() || e.allowed.anywhere())
            })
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
                .any(|e| e.kind.effect() == Effect::Add && e.allowed.anywhere())
    }

    /// The greatest reach above the map's elevation of an added kind that is allowed anywhere.
    pub fn largest_reach(&self) -> f64 {
        self.largest_reach
    }

    /// How far above the Relief a carving kind that can be allowed somewhere may carve, at the most
    /// (0 for the caves, or a kind whose allowance is nowhere on the map).
    pub fn carve_above(&self) -> f64 {
        self.carve_above
    }

    /// Where the map allows the kind called `name`, if the Planet has it.
    pub fn allowed(&self, name: &str) -> Option<&Allowed> {
        (self.entries.iter())
            .find(|e| e.kind.name() == name)
            .map(|e| &e.allowed)
    }

    /// The names of the kinds, in order.
    pub fn names(&self) -> Vec<&'static str> {
        self.entries.iter().map(|e| e.kind.name()).collect()
    }

    /// A hash of the kinds and their configurations if all are built-in kinds in their default
    /// configuration (see [`Kind::cache_key`]), else `None`.
    pub(crate) fn cache_key(&self) -> Option<u64> {
        let mix_string = |hash: u64, text: &str| {
            let hash = crate::test_cache::mix(hash, text.len() as u64);
            crate::test_cache::mix_bytes(hash, text.as_bytes())
        };
        let mut hash = crate::test_cache::FNV_OFFSET;
        hash = crate::test_cache::mix_bytes(hash, b"formations-v1");
        hash = crate::test_cache::mix(hash, self.entries.len() as u64);
        for entry in &self.entries {
            let kind = entry.kind.as_ref();
            hash = mix_string(hash, kind.name());
            hash = crate::test_cache::mix(hash, kind.cache_key()?);
            let effect = match kind.effect() {
                Effect::Add => 0,
                Effect::Carve => 1,
            };
            hash = crate::test_cache::mix(hash, effect);
            let allowed_by = match kind.allowed_by() {
                AllowedBy::Anywhere => 0,
                AllowedBy::OwnRow => 1,
                AllowedBy::NeighbourRow => 2,
                AllowedBy::OwnRowSteep => 3,
            };
            hash = crate::test_cache::mix(hash, allowed_by);
            hash = crate::test_cache::mix(hash, kind.reach_above().to_bits());
            hash = crate::test_cache::mix(hash, kind.reach_aside().to_bits());
            let (above, below) = kind.band();
            hash = crate::test_cache::mix(hash, above.to_bits());
            hash = crate::test_cache::mix(hash, below.to_bits());
            hash = crate::test_cache::mix(hash, kind.inradius().to_bits());
            hash = crate::test_cache::mix(hash, u64::from(kind.hangs()));
            match kind.allowed_as() {
                Some(allowed_as) => {
                    hash = crate::test_cache::mix(hash, 1);
                    hash = mix_string(hash, allowed_as);
                }
                None => hash = crate::test_cache::mix(hash, 0),
            }
        }
        hash = crate::test_cache::mix(hash, self.largest_reach.to_bits());
        hash = crate::test_cache::mix(hash, self.carve_above.to_bits());
        Some(hash)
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
        for (at, kind) in self.added_near(map, low, high, margin) {
            kind.near(self.context(map, at), low, high, margin, &mut |shape| {
                found.push(shape.clone());
                false
            });
        }
        found
    }

    /// Whether an added shape, or a curtain of one, may have a Voxel in the box from `low` to
    /// `high`, at level 0 or at any level whose Voxels are `size` across or narrower: what
    /// [`crate::planet::Planet::air_below`] asks (#562). `false` leaves a brick unmade, so this
    /// must never say it where there is one.
    ///
    /// Unlike [`Formations::adds_near`] no kind is left out by [`Kind::seen_at`]: a kind that is
    /// lost at `size` still has Voxels in the finer bricks under the box. A margin of `size`
    /// holds the thickening of the thin kinds at each of those levels ([`Shape::covers_sized`]).
    /// The curtains (#530) hang from a shape, up to [`CURTAIN_MARGIN`] out of it.
    pub(crate) fn comes_to(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
    ) -> bool {
        let _part = crate::parts::whole(crate::parts::Part::Formations);
        let adds = self.entries.iter().enumerate().any(|(at, entry)| {
            let kind = entry.kind.as_ref();
            kind.effect() == Effect::Add
                && entry
                    .allowed
                    .near_box(map, low, high, kind.reach_aside() + size)
                && kind.near(self.context(map, at), low, high, size, &mut |_| true)
        });
        adds || self.hanging_near(map, low, high, &mut |_, shape| shape.vines() > 0.0)
    }

    /// Calls `visit` for each cord of a curtain (#530) that may have a Voxel `size` wide in the
    /// box from `low` to `high`, of the shapes within [`CURTAIN_MARGIN`] of it, in the order of
    /// the kinds and their cubes.
    pub(crate) fn strands_in(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
        visit: &mut dyn FnMut(&Strand),
    ) {
        // Every brick by the ground asks, and nearly all are far from any curtain.
        let cell = low.map(|c| (c / HANG_CELL).floor() as i32);
        let one_cell = cell == high.map(|c| (c / HANG_CELL).floor() as i32);
        if one_cell && !self.curtains_near(map, cell) {
            return;
        }
        self.hanging_near(map, low, high, &mut |kind, shape| {
            if kind.seen_at(size) {
                shape.strands(map.seed(), low, high, size, visit);
            }
            false
        });
    }

    /// Whether a shape under vines is within [`CURTAIN_MARGIN`] of the cube of [`HANG_CELL`] at
    /// `cell`, and so of any box inside it: asked once a cube on a thread, and remembered. It
    /// only saves work, as the answer is a function of the cube alone.
    fn curtains_near(&self, map: &WorldMap, cell: [i32; 3]) -> bool {
        let slot = crate::hash(self.id, cell) as usize % HANG_CELLS;
        let key = (self.id, cell);
        if let Some((kept, near)) = HANGING.with(|h| h[slot].get())
            && kept == key
        {
            return near;
        }
        let low = cell.map(|c| f64::from(c) * HANG_CELL);
        let high = low.map(|c| c + HANG_CELL);
        let near = self.hanging_near(map, low, high, &mut |_, shape| shape.vines() > 0.0);
        HANGING.with(|h| h[slot].set(Some((key, near))));
        near
    }

    /// Calls `visit` for each shape that can hang curtains within [`CURTAIN_MARGIN`] of the box
    /// from `low` to `high`, with its kind, until it says `true`; whether it did.
    pub(crate) fn hanging_near(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        visit: &mut HangingVisit<'_>,
    ) -> bool {
        self.entries.iter().enumerate().any(|(at, entry)| {
            let kind = entry.kind.as_ref();
            kind.hangs()
                && entry
                    .allowed
                    .near_box(map, low, high, kind.reach_aside() + CURTAIN_MARGIN)
                && kind.near(
                    self.context(map, at),
                    low,
                    high,
                    CURTAIN_MARGIN,
                    &mut |shape| visit(kind, shape),
                )
        })
    }

    /// The added kinds, with their numbers, that are seen at Voxels `margin` apart and allowed
    /// within reach of the box from `low` to `high`: those [`Formations::adds_near`] looks in.
    fn added_near<'a>(
        &'a self,
        map: &'a WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
    ) -> impl Iterator<Item = (usize, &'a dyn Kind)> {
        (self.entries.iter().enumerate())
            .map(|(at, entry)| (at, entry, entry.kind.as_ref()))
            .filter(move |&(_, entry, kind)| {
                kind.effect() == Effect::Add
                    && kind.seen_at(margin)
                    && entry
                        .allowed
                        .near_box(map, low, high, kind.reach_aside() + margin)
            })
            .map(|(at, _, kind)| (at, kind))
    }

    /// Whether no added kind is allowed within reach of the box from `low` to `high`:
    /// [`Formations::adds_near`] then finds nothing for it, nor for any box or point inside it,
    /// whose texels, cubes and reach are all within this box's. No cube is looked up.
    pub(crate) fn none_added_near(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
    ) -> bool {
        self.added_near(map, low, high, margin).next().is_none()
    }

    /// The carving shapes that may cover a Voxel sampled in the box from `low` to `high` or
    /// within `margin` of it, kind by kind, each with its kind's band, of the kinds that are seen
    /// at a level whose Voxels are `size` apart ([`Kind::seen_at`]).
    pub fn carvers_near(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
        size: f64,
    ) -> Vec<Carver> {
        let mut found = Vec::new();
        for (at, entry) in self.entries.iter().enumerate() {
            let kind = entry.kind.as_ref();
            if kind.effect() != Effect::Carve || !kind.seen_at(size) {
                continue;
            }
            // Where the kind it cuts is not allowed within reach of the box it has no shape here.
            if entry.allowed.made()
                && !entry
                    .allowed
                    .near_box(map, low, high, kind.reach_aside() + margin)
            {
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
    /// than the kind's shapes can hold ([`Kind::inradius`]), nor if its allowance is made but
    /// nowhere on the map.
    pub fn may_carve(&self, half: f64, shallowest: f64, highest: f64, sea_level: f64) -> bool {
        self.entries.iter().any(|e| {
            let kind = e.kind.as_ref();
            let (above, below) = kind.band();
            kind.effect() == Effect::Carve
                && (!e.allowed.made() || e.allowed.anywhere())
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
                && (!e.allowed.made() || e.allowed.anywhere())
                && shallowest < below
                && (highest >= sea_level || above > 0.0)
                && (!e.allowed.made()
                    || e.allowed
                        .near_box(map, low, high, kind.reach_aside() + margin))
                && kind.touches(self.context(map, at), low, high, margin)
        })
    }

    /// How far an added shape can reach into the box from `low` to `high`, in Voxels: the greatest
    /// reach of the kinds that are allowed within reach of the box, 0 if none. It is the larger of
    /// a kind's reach above the map's elevation and its reach to the side, so that the box grown by
    /// it holds both the ground that a shape stands on, which it overhangs, and its top.
    pub fn reach_over(&self, map: &WorldMap, low: [f64; 3], high: [f64; 3]) -> f64 {
        (self.entries.iter())
            .filter(|e| e.kind.effect() == Effect::Add)
            .filter(|e| e.allowed.near_box(map, low, high, e.kind.reach_aside()))
            .map(|e| e.kind.reach_above().max(e.kind.reach_aside()))
            .fold(0.0, f64::max)
    }

    /// Whether no added kind is allowed within reach of the places in `directions` (a Spawn's
    /// ring): so that there is no Formation allowed overhead.
    ///
    /// The box of texels is read whole, however wide: a box is never taken to be allowed for the
    /// texels it spans. A small Planet's texels are small, and a ring's box is more than
    /// [`MAX_BOX_TEXELS`] of them across, so the limit refused every place (#550). A box that
    /// leaves its face is still not known and taken to be allowed.
    pub fn none_allowed_over(&self, map: &WorldMap, directions: &[[f64; 3]], reach: f64) -> bool {
        (self.entries.iter())
            .filter(|e| e.kind.effect() == Effect::Add)
            .all(|e| {
                let grow = e.kind.reach_aside() + reach;
                !e.allowed.near_within(map, directions, grow, i32::MAX)
            })
    }
}

fn box_corners(low: [f64; 3], high: [f64; 3]) -> [[f64; 3]; 8] {
    std::array::from_fn(|i| std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] }))
}

/// Where the texels a place within `grow` Voxels of the hull of some directions can be over are:
/// the box of them on one face, or not known.
enum Near {
    /// The hull is on more than one face, or the texels go over a face's edge, or the box is as
    /// wide as the most the caller reads ([`MAX_BOX_TEXELS`]) or wider: whether the kind is
    /// allowed there is taken to be this.
    Unknown(bool),
    /// The face, and the texels `(i0, i1)` and `(j0, j1)` of it, both ends included.
    Box(usize, (i32, i32), (i32, i32)),
}

/// The texels that a place within `grow` Voxels of the hull of `directions` (points, as rays from
/// the Planet's centre) can be over. A texel is at least [`TEXEL_EDGE`] of the radius over the map's
/// size across, so the texels are a rectangle of the face that the hull is on, grown by `grow` in
/// texels. Where the hull is on more than one face, or the rectangle goes over a face's edge, it is
/// not known and the kind is taken to be allowed: a wider bound is a bound still. No directions
/// are over no texel.
fn texels_near(map: &WorldMap, directions: &[[f64; 3]], grow: f64) -> Near {
    texels_of(map, hull_of(map, directions), grow)
}

/// Where the hull of some directions is on the map: the face and its range of positions in texels
/// on each axis, or that it is on more than one face, or that there are none.
#[derive(Clone, Copy, PartialEq)]
enum Hull {
    Empty,
    Across,
    On(usize, (f64, f64), (f64, f64)),
}

fn hull_of(map: &WorldMap, directions: &[[f64; 3]]) -> Hull {
    let mut face = None;
    let (mut x, mut y) = (
        (f64::INFINITY, f64::NEG_INFINITY),
        (f64::INFINITY, f64::NEG_INFINITY),
    );
    for &d in directions {
        let (f, px, py) = map.position_of(d);
        if *face.get_or_insert(f) != f {
            return Hull::Across;
        }
        x = (x.0.min(px), x.1.max(px));
        y = (y.0.min(py), y.1.max(py));
    }
    match face {
        Some(face) => Hull::On(face, x, y),
        None => Hull::Empty,
    }
}

/// [`hull_of`] the corners of the box from `low` to `high`, the last one kept on this thread: a
/// brick asks the Formations a few times about the same box (the added kinds, the carving kinds, the
/// reach), and each of the kinds reads the same eight positions on the map.
fn hull_of_box(map: &WorldMap, low: [f64; 3], high: [f64; 3]) -> Hull {
    type Key = (u32, [f64; 3], [f64; 3]);
    thread_local! {
        static LAST: std::cell::Cell<Option<(Key, Hull)>> = const { std::cell::Cell::new(None) };
    }
    let key = (map.size(), low, high);
    if let Some((k, hull)) = LAST.with(|c| c.get())
        && k == key
    {
        return hull;
    }
    // A point is its own hull: one position and not eight.
    let hull = if low == high {
        hull_of(map, &[low])
    } else {
        hull_of(map, &box_corners(low, high))
    };
    LAST.with(|c| c.set(Some((key, hull))));
    hull
}

/// [`WorldMap::warp_box`], the last one kept on this thread: the kinds of Formations ask about
/// the same box one after another, and this is the dear part of finding its texels. It only
/// saves work, as the answer is a function of the key.
fn warped_texels(
    map: &WorldMap,
    face: usize,
    x: (f64, f64),
    y: (f64, f64),
) -> ((f64, f64), (f64, f64)) {
    type Key = (u64, i32, u32, usize, [u64; 4]);
    type Warped = ((f64, f64), (f64, f64));
    thread_local! {
        static LAST: std::cell::Cell<Option<(Key, Warped)>> = const { std::cell::Cell::new(None) };
    }
    let bits = [x.0, x.1, y.0, y.1].map(f64::to_bits);
    let key = (map.seed(), map.radius(), map.size(), face, bits);
    if let Some((k, warped)) = LAST.with(|c| c.get())
        && k == key
    {
        return warped;
    }
    let warped = map.warp_box(face, x, y);
    LAST.with(|c| c.set(Some((key, warped))));
    warped
}

/// The texels that a place within `grow` Voxels of a hull can be over ([`texels_near`]).
fn texels_of(map: &WorldMap, hull: Hull, grow: f64) -> Near {
    texels_within(map, hull, grow, MAX_BOX_TEXELS)
}

/// [`texels_of`] with the box not known from `widest` texels across.
fn texels_within(map: &WorldMap, hull: Hull, grow: f64, widest: i32) -> Near {
    let size = map.size() as i32;
    let (face, x, y) = match hull {
        Hull::Across => return Near::Unknown(true),
        Hull::Empty => return Near::Unknown(false),
        Hull::On(face, x, y) => (face, x, y),
    };
    let edge = TEXEL_EDGE * f64::from(map.radius()) / f64::from(size);
    // The shared map warp (#417) moves what a place reads; the box of texels that any point in
    // the hull can read is the warped box at that face position, not the widest texel's reach
    // everywhere.
    let (x, y) = warped_texels(map, face, x, y);
    let margin = (grow / edge).ceil() + 1.0;
    let (i0, i1) = ((x.0 - margin).floor() as i32, (x.1 + margin).floor() as i32);
    let (j0, j1) = ((y.0 - margin).floor() as i32, (y.1 + margin).floor() as i32);
    // A box wider than the limit is not read texel by texel: the scan is of its width squared, and
    // the answer that holds for any map is "allowed".
    if i64::from(i1) - i64::from(i0) >= i64::from(widest)
        || i64::from(j1) - i64::from(j0) >= i64::from(widest)
    {
        return Near::Unknown(true);
    }
    if i0 < 0 || j0 < 0 || i1 >= size || j1 >= size {
        return Near::Unknown(true);
    }
    Near::Box(face, (i0, i1), (j0, j1))
}

/// Whether `kind` is allowed at any texel that a place within `grow` Voxels of the hull of
/// `directions` can be over, reading the map's texels one at a time: what [`Allowed::near`] answers
/// from bits, for the tests that hold the two to each other.
pub fn allowed_near(kind: &dyn Kind, map: &WorldMap, directions: &[[f64; 3]], grow: f64) -> bool {
    match texels_near(map, directions, grow) {
        Near::Unknown(allowed) => allowed,
        Near::Box(face, (i0, i1), (j0, j1)) => {
            (j0..=j1).any(|j| (i0..=i1).any(|i| texel_allows(kind, map, face, i as u32, j as u32)))
        }
    }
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

pub mod arch;
pub mod cliff;
pub mod spire;
pub(crate) mod stand;

#[cfg(test)]
pub(crate) mod testing;
#[cfg(test)]
mod tests;
