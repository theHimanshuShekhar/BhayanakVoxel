//! A Plant: how it is grown from its kind, and what it says of a Voxel.

use super::dead::{self, Dead, Hollow, Scar, Snag};
use super::habit::Shaping;
use super::place::Stand;
use super::*;
use brick_store::{FarBricks, Trunks};
use std::f64::consts::TAU;

/// A Plant: its anchor on the ground, its frame (the way ahead, the way across and up) and its
/// shapes, wood first.
#[derive(Clone, Debug)]
pub(crate) struct Tree {
    pub(super) anchor: [f64; 3],
    pub(super) frame: [[f64; 3]; 3],
    pub(super) kind: Kind,
    /// Whether the ground it grows on is snow.
    pub(super) snowy: bool,
    /// The moss on its trunk (#525).
    pub(super) moss: bark::Moss,
    /// Whether it is an old tree, which moss likes.
    old: bool,
    /// Whether it is dead wood (#527): no leaves.
    pub(super) dead: bool,
    /// The Material of its own leaves, which thin far wood takes ([`Tree::thinned`]); `None` for a
    /// Plant without leaves. Kept, so that no Voxel searches the shapes for it.
    pub(super) leaf: Option<Material>,
    /// Of dead wood: the mean of the bark that its trunk had, and whether it fell.
    pub(super) bark: Material,
    fallen: bool,
    /// Whether great age took a limb or the top of it (#527).
    pub(super) broken: bool,
    /// The cavity in its trunk, and the scar a fire left on it (#527).
    pub(super) hollow: Option<Hollow>,
    pub(super) scar: Option<Scar>,
    /// The widest Voxel that shows the holes in its leaves ([`CLUMP_UP_TO`], less on a weak
    /// machine).
    carve_up_to: f64,
    /// The radius of its trunk at the foot in Voxels, round which its bark is unrolled.
    pub(super) girth: f32,
    /// How deep the broken shell of its leaves goes, in Voxels.
    pub(super) shell: f64,
    pub(super) seed: u64,
    pub(super) prims: Vec<Prim>,
    /// A box in the local frame round the spheres of each run of [`RUN`] shapes, and one round
    /// all of them: [`Tree::shapes_in`] leaves out a whole run, or the whole tree, by it.
    runs: Vec<Bounds>,
    whole: Bounds,
    /// How far from the anchor any Voxel of the Plant is at level 0.
    pub(super) bound: f64,
    /// How high above the anchor and how far to its side the Plant reaches, in Voxels.
    pub(super) height: f64,
    pub(super) width: f64,
}

/// The salt of the draw of [`Tree::thinned`].
const THIN_SALT: u64 = 0x7468_696e_6e65_6421;
/// How far under its surface a trunk is cut wood, not bark, in Voxels.
const CUT_UNDER: f64 = 3.0;
/// The widest Voxel that shows a snapped log's splinters and furrows: levels 0 to 3.
const SNAPPED_FINE: f64 = 8.0;
/// A snapped end: how deep its splinters are cut, in its radius; and how many long ones go round
/// it ([`splinter::cut`]).
const SPLINTER_DEEP: f64 = 1.6;
const SPLINTERS: f64 = 13.0;
/// The ridges round a fallen log and how deep the furrows between them go, in its radius
/// ([`splinter::furrow`]).
const LOG_RIDGES: f64 = 22.0;
const LOG_FURROW: f64 = 0.1;
/// The least radius of wood that a bark's pattern is painted on, and that its relief moves, in
/// Voxels: thinner wood shows the mean.
const PATTERN_FROM: f64 = 3.0;
/// And of a trunk, which is known by its bark when it is thin: a birch's.
const TRUNK_PATTERN_FROM: f64 = 1.2;
const RELIEF_FROM: f64 = 4.0;
/// The farthest that a relief stands out: within a shape's margin.
const RELIEF_OUT: f64 = 1.9;
/// The widest Voxel that takes a bark's pattern, in Voxels: levels 0 and 1.
const FINE_UP_TO: f64 = 2.0;
/// Moss grows in a wet place, or in a damp one in the shade of a forest: the moisture and the
/// crowding.
const MOSS_WET: f64 = 0.75;
const MOSS_DAMP: f64 = 0.5;
const MOSS_SHADE: f64 = 0.75;
const MOSS_SALT: u64 = 0x6d6f_7373;
const UNDER_SALT: u64 = 0x756e_6465;

/// Where a point is on a shape's unrolled bark.
pub(super) struct Unrolled {
    /// The point's distance from the shape's axis and the shape's radius there.
    pub(super) q: f64,
    pub(super) r: f64,
    pub(super) wrap: bark::Wrap,
    /// Voxels round the trunk, up it in the pattern's count and above the anchor.
    pub(super) u: f64,
    pub(super) v: f64,
    pub(super) h: f64,
    /// 1 on the upper side of wood that lies and -1 under it.
    up: f64,
    /// 1 on the mossy side and -1 on the dry one.
    side: f64,
    /// Whether the wood lies rather than stands: a root on the ground.
    lies: bool,
}

/// How far outside its sphere a shape can have a Voxel `size` wide: a part is at least half a
/// Voxel wide, and a trunk's base goes down a Voxel, with room to spare.
fn slack(size: f64) -> f64 {
    3.0 * size
}

/// How many shapes one of [`Tree::runs`] is round: the builder adds a branch's shapes together,
/// so a run is small.
const RUN: usize = 8;

/// Two directions across the axis `w`: the tree's ahead (its across for an axis that lies along
/// ahead), made square to `w`, and the one square to both.
fn across(w: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let k = usize::from(w[0].abs() > 0.9);
    let e1: [f64; 3] = std::array::from_fn(|i| f64::from(u8::from(i == k)) - w[i] * w[k]);
    let n = distance(e1);
    let e1 = e1.map(|c| c / n);
    (e1, cross(w, e1))
}

/// A box of a tree's local frame, its least corner and its greatest, in Voxels.
#[derive(Clone, Copy, Debug)]
struct Bounds([i16; 3], [i16; 3]);

impl Bounds {
    const NONE: Bounds = Bounds([i16::MAX; 3], [i16::MIN; 3]);

    /// The box round the spheres of `prims`, rounded outward.
    fn of(prims: &[Prim]) -> Bounds {
        prims.iter().fold(Bounds::NONE, |b, prim| {
            let (c, r) = prim.sphere();
            // `as` saturates, and no Plant is as long as an `i16` of Voxels.
            let low = c.map(|v| (v - r - 0.01).floor() as i16);
            let high = c.map(|v| (v + r + 0.01).ceil() as i16);
            b.join(&Bounds(low, high))
        })
    }

    fn join(self, other: &Bounds) -> Bounds {
        Bounds(
            std::array::from_fn(|a| self.0[a].min(other.0[a])),
            std::array::from_fn(|a| self.1[a].max(other.1[a])),
        )
    }

    /// Whether the local point `p` is within `near` of the box.
    fn within(&self, p: [f64; 3], near: f64) -> bool {
        let off: [f64; 3] = std::array::from_fn(|a| {
            (f64::from(self.0[a]) - p[a])
                .max(p[a] - f64::from(self.1[a]))
                .max(0.0)
        });
        dot(off, off) <= near * near
    }
}

/// A Plant as the tools and the tests see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantSite {
    pub anchor: [f64; 3],
    pub up: [f64; 3],
    pub kind: Kind,
    pub snowy: bool,
    /// How far from the anchor its farthest Voxel is, at level 0, in Voxels.
    pub bound: f64,
    /// How high it is, in Voxels above the anchor.
    pub height: f64,
    /// Its widest reach to the side of the way up through the anchor, in Voxels.
    pub width: f64,
}

/// What a Plant's grower is given besides its kind: the tilt of the ground under a clump of cover.
#[derive(Clone, Copy, Debug)]
// Handed to the grower on the stack and not kept, so its size costs nothing.
#[allow(clippy::large_enum_variant)]
pub(super) enum Extra {
    Nothing,
    Tilt([f64; 2]),
    /// A species' tree as its place has it (#526), dead or living (#527).
    Placed(Shaping, Stand, Option<Dead>),
    /// A piece of a fallen giant (#528): half its length, its heading, its ends' height above
    /// its middle (metres), and whether it is a redwood's.
    Fallen(f64, [f64; 2], [f64; 2], bool),
}

/// The Material of the first leaf shape of `prims`, if any is a leaf.
fn leaf_of(prims: &[Prim]) -> Option<Material> {
    prims
        .iter()
        .find(|prim| prim.leaf)
        .map(|prim| prim.material)
}

impl Tree {
    /// Lifts the crown clear of water that stands `floor` Voxels over the anchor (#533): a clump
    /// of leaves whose middle is under it is left out, and the rest lose what hangs under it.
    pub(super) fn crown_above(mut self, floor: f64) -> Tree {
        self.prims.retain(|p| !p.leaf || p.sphere().0[2] >= floor);
        self.leaf = leaf_of(&self.prims);
        for prim in self.prims.iter_mut().filter(|p| p.leaf) {
            if let Some(far) = prim.hold_above(floor as f32) {
                self.bound = self.bound.max(far);
            }
        }
        self.runs = self.prims.chunks(RUN).map(Bounds::of).collect();
        self.whole = self.runs.iter().fold(Bounds::NONE, Bounds::join);
        self
    }

    /// Whether it is alive and great age took nothing from it.
    #[cfg(test)]
    pub(super) fn whole(&self) -> bool {
        !self.dead && !self.broken
    }

    pub(super) fn new(
        anchor: [f64; 3],
        up: [f64; 3],
        kind: Kind,
        snowy: bool,
        leaf: Option<Material>,
        dice: &mut Dice,
        extra: Extra,
    ) -> Tree {
        let (ahead, aside) = tangents(up);
        let frame = [ahead, aside, up];
        let seed = dice.seed ^ crate::hash(dice.seed, dice.cube);
        let shell = dice.between(SHELL);
        let cube = dice.cube;
        let mut b = Builder::new(frame, dice);
        if let Extra::Tilt(tilt) = extra {
            b.tilt = tilt;
        }
        let leaf = leaf.unwrap_or(LEAVES);
        match kind {
            Kind::Cactus => b.cactus(),
            Kind::FallenGiant => {
                if let Extra::Fallen(half, heading, ends, redwood) = extra {
                    b.fallen_giant(half, heading, ends, redwood);
                }
            }
            Kind::Grass => b.grass(leaf, 1.0),
            Kind::DryGrass => b.grass(leaf, 1.5),
            Kind::Flowers => b.flowers(leaf),
            Kind::Fern => b.fern(leaf),
            Kind::Bush => b.bush(leaf, false),
            Kind::Shrub => b.bush(leaf, true),
            Kind::Mushroom => b.mushrooms(leaf),
            Kind::Oak
            | Kind::Maple
            | Kind::Birch
            | Kind::Beech
            | Kind::Pine
            | Kind::Spruce
            | Kind::Fir
            | Kind::Larch
            | Kind::Willow
            | Kind::Poplar
            | Kind::Cherry
            | Kind::SwampCypress
            | Kind::ColumnCypress
            | Kind::Acacia
            | Kind::Baobab
            | Kind::JungleTree
            | Kind::SmallJungleTree
            | Kind::Palm
            | Kind::Mangrove
            | Kind::Redwood
            | Kind::JungleGiant => {
                let (shaping, stand) = match extra {
                    Extra::Placed(shaping, stand, _) => (shaping, stand),
                    _ => (Shaping::even(0.5), Stand::Plain),
                };
                b.species(
                    kind.form().expect("a species has a row"),
                    &shaping,
                    stand,
                    leaf,
                );
            }
        }
        // One jungle tree in three has vines on it.
        if matches!(kind, Kind::JungleTree | Kind::SmallJungleTree) && seed.is_multiple_of(3) {
            b.rebark(species::JUNGLE_BARK, bark::VINED_BARK);
        }
        let Builder {
            mut wood,
            leaf: mut leaves,
            mut extents,
            old,
            ..
        } = b;
        let girth = wood
            .iter()
            .find_map(|p| match p.shape {
                Shape::Limb { ra, .. }
                | Shape::Snag(Snag { ra, .. })
                | Shape::Snapped { ra, .. } => Some(ra),
                _ => None,
            })
            .unwrap_or(1.0);
        // Dead wood and the harm of great age take parts of the grown tree away (#527).
        let (mut hollow, mut broken) = (None, false);
        let own = wood.iter().find(|p| p.trunk).map_or(BARK, |p| p.material);
        let death = match extra {
            Extra::Placed(_, _, death) => death,
            _ => None,
        };
        if let Some(death) = death {
            dead::strip(&mut wood, &mut leaves, death, seed, cube);
            extents = dead::extents_of(&wood);
        } else if old
            && !matches!(
                kind,
                Kind::Palm | Kind::Mangrove | Kind::Redwood | Kind::JungleGiant
            )
            && kind.form().is_some()
        {
            (hollow, broken) = dead::age(&mut wood, &mut leaves, seed, cube);
        }
        let reach = kind.layer().reach();
        debug_assert!(extents.side <= reach.side, "{kind:?} {}", extents.side);
        debug_assert!(extents.high <= reach.up, "{kind:?} {}", extents.high);
        // A tree that its place stunts or flattens keeps its fronds, its leaf masses and its bole
        // as wide as they were, so they can hang below the reach (#526): that part is cut away.
        if extents.low < -reach.down {
            for prim in wood.iter_mut().chain(leaves.iter_mut()) {
                if let Some(far) = prim.hold_above(-reach.down as f32) {
                    extents.bound = extents.bound.max(far);
                }
            }
            extents.low = -reach.down;
        }
        debug_assert!(extents.low >= -reach.down, "{kind:?} {}", extents.low);
        let mut prims = Vec::with_capacity(wood.len() + leaves.len());
        prims.extend(wood);
        prims.extend(leaves);
        let leaf = leaf_of(&prims);
        let runs: Vec<Bounds> = prims.chunks(RUN).map(Bounds::of).collect();
        let whole = runs.iter().fold(Bounds::NONE, Bounds::join);
        Tree {
            anchor,
            frame,
            kind,
            snowy,
            moss: bark::Moss::None,
            old,
            dead: death.is_some(),
            leaf,
            bark: own,
            fallen: matches!(death, Some(dead::Dead::Fallen(_))),
            broken,
            hollow,
            carve_up_to: CLUMP_UP_TO,
            scar: None,
            girth,
            shell,
            seed,
            prims,
            runs,
            whole,
            bound: extents.bound,
            height: extents.high,
            width: extents.side,
        }
    }

    /// The bytes its lists hold on the heap, as the sites caches count them.
    pub(super) fn heap_bytes(&self) -> usize {
        self.prims.capacity() * std::mem::size_of::<Prim>()
            + self.runs.capacity() * std::mem::size_of::<Bounds>()
    }

    /// A copy of the tree with only the shapes that show at the far levels ([`FAR_FROM`] to
    /// [`MAX_LEVEL`]), for the compact coarse cache: a far brick draws no other shape, and the
    /// copy holds far less on the heap. Its other fields are kept, so its site, reach and hollow
    /// room are the whole tree's.
    pub(super) fn far(&self) -> Tree {
        let mut prims: Vec<Prim> = self
            .prims
            .iter()
            .copied()
            .filter(|prim| (FAR_FROM..=MAX_LEVEL).any(|level| prim.shows(level as u8)))
            .collect();
        prims.shrink_to_fit();
        let mut runs: Vec<Bounds> = prims.chunks(RUN).map(Bounds::of).collect();
        runs.shrink_to_fit();
        let whole = runs.iter().fold(Bounds::NONE, Bounds::join);
        Tree {
            anchor: self.anchor,
            frame: self.frame,
            kind: self.kind,
            snowy: self.snowy,
            moss: self.moss,
            old: self.old,
            dead: self.dead,
            // The whole tree's: the first leaf shape of the copy may be another.
            leaf: self.leaf,
            bark: self.bark,
            fallen: self.fallen,
            broken: self.broken,
            hollow: self.hollow,
            scar: self.scar,
            carve_up_to: self.carve_up_to,
            girth: self.girth,
            shell: self.shell,
            seed: self.seed,
            prims,
            runs,
            whole,
            bound: self.bound,
            height: self.height,
            width: self.width,
        }
    }

    pub(super) fn site(&self) -> PlantSite {
        PlantSite {
            anchor: self.anchor,
            up: self.frame[2],
            kind: self.kind,
            snowy: self.snowy,
            bound: self.bound,
            height: self.height,
            width: self.width,
        }
    }

    /// Whether the tree can have a Voxel of the level whose Voxels are `size` wide in the box
    /// from `low` to `high`: the anchor is within the tree's bound, a Voxel's width more for the
    /// parts made thicker and the base made longer at a coarse level, of the box.
    pub(super) fn reaches(&self, low: [f64; 3], high: [f64; 3], size: f64) -> bool {
        let near = distance(std::array::from_fn(|a| {
            self.anchor[a].clamp(low[a], high[a]) - self.anchor[a]
        }));
        near <= self.bound + 1.5 * size
    }

    /// A point of the Planet in the tree's local frame: Voxels along the frame's ahead, across
    /// and up from the anchor.
    pub(super) fn local_of(&self, p: [f64; 3]) -> [f64; 3] {
        let d = minus(p, self.anchor);
        [
            dot(d, self.frame[0]),
            dot(d, self.frame[1]),
            dot(d, self.frame[2]),
        ]
    }

    /// A point of the tree's local frame in Voxels, in the Planet's coordinates.
    pub(super) fn world_of_local(&self, l: [f64; 3]) -> [f64; 3] {
        let [a, s, u] = self.frame;
        plus(plus(plus(self.anchor, a, l[0]), s, l[1]), u, l[2])
    }

    /// How deep inside `prim` the local point `p` is, if it is, for Voxels `size` wide at `level`.
    /// Wood keeps the old rule (a part at least 1/8 of a Voxel wide, and then at least half a
    /// Voxel in radius); leaves are at their true size within their band of levels, with a fine
    /// cluster drawn smaller where it is not carved (R3).
    pub(super) fn depth_local(&self, prim: &Prim, p: [f64; 3], size: f64) -> Option<f64> {
        let half = size * 0.5;
        match prim.shape {
            Shape::Snag(snag) => {
                let (mut a, mut ab) = (snag.a.map(f64::from), snag.ab.map(f64::from));
                if prim.rooted && size > 1.0 {
                    a[2] -= size;
                    ab[2] += size;
                }
                let thick = if prim.trunk && size > 1.0 {
                    size * SOLID
                } else {
                    half
                };
                let fine = self.dead && prim.trunk && size <= 1.0;
                snag.depth(a, ab, p, (thick, size), |q, r| {
                    if fine && r >= RELIEF_FROM && (q - r).abs() <= bark::RELIEF_REACH {
                        self.relief(prim, p)
                    } else {
                        0.0
                    }
                })
            }
            Shape::Snapped { a, ab, ra, rb } => self.snapped_depth(
                prim,
                (a.map(f64::from), ab.map(f64::from)),
                (f64::from(ra), f64::from(rb)),
                p,
                size,
            ),
            Shape::Limb {
                a,
                ab,
                ra,
                rb,
                rooted,
            } => {
                let (mut a, mut ab) = (a.map(f64::from), ab.map(f64::from));
                let (ra, rb) = (f64::from(ra), f64::from(rb));
                if rooted && size > 1.0 {
                    a[2] -= size;
                    ab[2] += size * 2.0;
                }
                let len2 = dot(ab, ab);
                let t = if len2 > 0.0 {
                    (dot(minus(p, a), ab) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let mut r = (ra + (rb - ra) * t).max(half);
                // Half a Voxel in radius leaves gaps in a thin trunk (#522).
                if prim.trunk && size > 1.0 {
                    r = r.max(size * SOLID);
                }
                let q = distance(minus(p, plus(a, ab, t)));
                // The thick lip round the opening of a hollow (#527).
                if size <= 1.0
                    && prim.trunk
                    && let Some(hollow) = self.hollow
                {
                    r += hollow.lip(p);
                }
                // The bark's relief (#525), at level 0 alone. Not on the rounded end of the
                // foot, under the ground: a groove there cuts the end cap off the trunk.
                if size <= 1.0
                    && prim.trunk
                    && !(rooted && t <= 0.0)
                    && r >= RELIEF_FROM
                    && (q - r).abs() <= bark::RELIEF_REACH
                {
                    r = (r + self.relief(prim, p)).max(0.7 * r);
                }
                (q <= r).then_some(r - q)
            }
            Shape::Blob { c, r } => {
                let (c, mut r) = (c.map(f64::from), r.map(f64::from));
                if prim.leaf
                    && prim.lo == CLUSTER_LEVELS.0
                    // The last level of a cluster, or the one before on a tree whose masses
                    // start a level earlier ([`Tree::fitted`]).
                    && (CLUSTER_LEVELS.1 - 1..=CLUSTER_LEVELS.1).contains(&prim.hi)
                    && size > self.carve_up_to
                {
                    // At level 5 a Voxel is as wide as a cluster, and one drawn as small as
                    // at levels 3 and 4 misses most of them.
                    let shrink = if size < 32.0 {
                        holes::SHRINK
                    } else {
                        FIFTH_SHRINK
                    };
                    r = r.map(|v| v * shrink);
                }
                if !prim.leaf {
                    r = r.map(|v| v.max(half));
                }
                let d = minus(p, c);
                let (x, y, z) = (d[0] / r[0], d[1] / r[1], d[2] / r[2]);
                let rho2 = x * x + y * y + z * z;
                (rho2 <= 1.0).then(|| (1.0 - rho2.sqrt()) * r[0].min(r[1]).min(r[2]))
            }
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                let (base, height, radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                let d = minus(p, base);
                let z = d[2];
                if z < 0.0 || z > height {
                    return None;
                }
                let radius = if prim.leaf { radius } else { radius.max(half) };
                let q = (d[0] * d[0] + d[1] * d[1]).sqrt();
                let at = radius * (1.0 - z / height);
                let slant = height / (height * height + radius * radius).sqrt();
                (q <= at).then(|| ((at - q) * slant).min(z))
            }
            Shape::Fin {
                dir,
                length,
                height,
                half: wall,
                wave,
                start,
                dip,
            } => {
                let dir = dir.map(f64::from);
                let d = [p[0], p[1]];
                let z = p[2] - f64::from(FIN_FOOT);
                let x = (d[0] * dir[0] + d[1] * dir[1]) / f64::from(length);
                let dip = f64::from(dip);
                if !(0.0..=1.0).contains(&x) || z < -dip {
                    return None;
                }
                // It falls in a hollow curve to the ground, where its tip is buried.
                let ground = EMBED * M;
                // The curve starts at a giant's bark, not at its axis.
                let fall = if start > 0.0 {
                    let start = f64::from(start / length);
                    ((x - start) / (1.0 - start)).clamp(0.0, 1.0)
                } else {
                    x
                };
                let top = ground + (f64::from(height) - ground) * (1.0 - fall) * (1.0 - fall);
                // One wave to the side and back over its length.
                let bend = if x < 0.5 {
                    16.0 * x * (0.5 - x)
                } else {
                    -16.0 * (x - 0.5) * (1.0 - x)
                };
                let across = (dir[0] * d[1] - dir[1] * d[0] - f64::from(wave) * bend).abs();
                // Thick enough for its Voxels to hold together whichever way it runs.
                let mut depth = (f64::from(wall).max(size * SOLID) - across).min(top - z);
                if dip > 0.0 {
                    depth = depth.min(z + dip);
                }
                (depth >= 0.0).then_some(depth)
            }
        }
    }

    /// The Material of the part of the tree at `p`, a Voxel `size` wide, with whether it is a
    /// leaf: wood before leaves, which are broken in their shell.
    pub(super) fn claim(&self, p: [f64; 3], size: f64) -> Option<(Material, bool)> {
        let d = minus(p, self.anchor);
        let reach = self.bound + 1.5 * size;
        if dot(d, d) > reach * reach {
            return None;
        }
        // Only the runs of shapes near the point: a voxel query asks every tree in reach, and
        // most of a tree's shapes are metres from any one point of it.
        let local = self.local_of(p);
        let near = slack(size) + 0.01;
        if !self.whole.within(local, near) {
            return None;
        }
        let which = (self.runs.iter().enumerate())
            .filter(|(_, bounds)| bounds.within(local, near))
            .flat_map(|(run, _)| run * RUN..self.prims.len().min((run + 1) * RUN));
        self.parts_of(which, p, size)
    }

    /// [`Tree::claim`] without the early answer that the point is beyond the tree's bound: what
    /// the shapes say, which the tests hold the bound to.
    #[cfg(test)]
    pub(super) fn parts(&self, p: [f64; 3], size: f64) -> Option<(Material, bool)> {
        self.parts_of(0..self.prims.len(), p, size)
    }

    /// Whether the leaf shape `prim` has no leaf at the local point `p` (#403), at the levels
    /// whose Voxels are up to 20 cm wide: past that the holes are too small to show. A leafy
    /// tree's clusters and a conifer's tiers have the holes of [`holes`], a cluster its ragged
    /// outline too, and a conifer's fine tier 5 to 9 V-notches round its rim, at the tier's own
    /// yaw.
    pub(super) fn carved(&self, prim: &Prim, p: [f64; 3], size: f64) -> bool {
        match prim.shape {
            Shape::Blob { c, r } => {
                if !prim.leaf || !self.holed() || size > self.carve_up_to {
                    return false;
                }
                let (c, r) = (c.map(f64::from), r.map(f64::from));
                let key = self.hole_key(c);
                let d: [f64; 3] = std::array::from_fn(|a| (p[a] - c[a]) / r[a]);
                let rho2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                // A species' cluster is whole round its middle, where its wood ends: a hole there
                // cut its leaves loose from the tree (#522).
                if self.kind.form().is_some() && rho2 < HEART {
                    return false;
                }
                holes::hole(p, key, self.tunnel_key(), rho2) || holes::past_outline(p, key, rho2)
            }
            Shape::Cone { .. } => false,
            Shape::Limb { .. } => prim.leaf && curtains::between_clumps(self.seed, prim, p, size),
            Shape::Fin { .. } | Shape::Snag(_) | Shape::Snapped { .. } => false,
        }
    }

    /// How deep inside a snapped log ([`Shape::Snapped`]) the local point `p` is, if it is, for
    /// Voxels `size` wide. Its ends are cut flat and, in a Voxel fine enough, into splinters; its
    /// bark stands in ridges along it.
    fn snapped_depth(
        &self,
        prim: &Prim,
        (a, ab): ([f64; 3], [f64; 3]),
        (ra, rb): (f64, f64),
        p: [f64; 3],
        size: f64,
    ) -> Option<f64> {
        let len = distance(ab);
        if len <= 0.0 {
            return None;
        }
        let w = ab.map(|c| c / len);
        let along = dot(minus(p, a), w);
        if !(0.0..=len).contains(&along) {
            return None;
        }
        let t = along / len;
        let out = minus(p, plus(a, ab, t));
        let q = distance(out);
        let mut r = (ra + (rb - ra) * t).max(size * 0.5);
        if prim.trunk && size > 1.0 {
            r = r.max(size * SOLID);
        }
        // Outside the widest that its bark reaches: the usual answer, without the angle.
        if q > r + RELIEF_OUT {
            return None;
        }
        let mut ends = along.min(len - along);
        if size <= SNAPPED_FINE {
            let (e1, e2) = across(w);
            let turn = bark::turns(dot(out, e1), dot(out, e2));
            for (end, (from, radius)) in [(along, ra), (len - along, rb)].into_iter().enumerate() {
                let deep = radius * SPLINTER_DEEP;
                if from >= deep {
                    continue;
                }
                let cut = deep * splinter::cut(self.seed, end as i32, turn, q, SPLINTERS);
                if from < cut {
                    return None;
                }
                ends = ends.min(from - cut);
            }
            // The furrows between the ridges, which wander along the log.
            r *= 1.0 - LOG_FURROW * splinter::furrow(self.seed, turn, along, LOG_RIDGES);
        }
        if size <= 1.0 && prim.trunk && r >= RELIEF_FROM && (q - r).abs() <= bark::RELIEF_REACH {
            r = (r + self.relief(prim, p)).max(0.7 * r);
        }
        (q <= r).then_some((r - q).min(ends))
    }

    /// Whether the kind's leaf clusters have holes (the ground cover's leaves have none).
    pub(super) fn holed(&self) -> bool {
        self.kind.form().is_some()
    }

    /// Where in the mask the crown's tunnels are: one set for the whole tree.
    pub(super) fn tunnel_key(&self) -> u64 {
        self.hole_key([0.0; 3])
    }

    /// Where in the masks the cluster with its middle (or foot) at `at` reads its holes.
    pub(super) fn hole_key(&self, at: [f64; 3]) -> u64 {
        crate::hash(
            self.seed ^ HOLE_SALT,
            [at[0], at[1], at[2]].map(|v| (v * 0.125) as i32),
        )
    }

    /// Whether `prim` has the local point `p`, a Voxel `size` wide at `level`, and the Planet
    /// point `world` (for the shell's hash).
    pub(super) fn prim_has_at(
        &self,
        prim: &Prim,
        p: [f64; 3],
        world: [f64; 3],
        level: u8,
        size: f64,
    ) -> bool {
        if !prim.shows(level) {
            return false;
        }
        // A hollow is air in the trunk (#527).
        if !prim.leaf && self.hollow.is_some_and(|h| h.holds(p, size)) {
            return false;
        }
        if prim.claims_center()
            && level >= 5
            && let Some(center) = prim.center_local()
        {
            let center = self.world_of_local(center);
            if (0..3).all(|a| (world[a] / size).floor() == (center[a] / size).floor()) {
                return true;
            }
        }
        let Some(depth) = self.depth_local(prim, p, size) else {
            return false;
        };
        if prim.leaf && self.carved(prim, p, size) {
            return false;
        }
        let shell = self.shell;
        if prim.leaf && size <= BREAKS_UP_TO && depth < shell && !self.holed() {
            // A Voxel in the shell is there with the chance `depth` over the shell's depth.
            let cell = world.map(|c| (c / size).floor() as i32);
            let h = crate::hash(self.seed, cell) >> 11;
            if (h as f64 * (1.0 / 9_007_199_254_740_992.0)) * shell >= depth {
                return false;
            }
        }
        true
    }

    /// Whether `prim` has the point `p`, a Voxel `size` wide.
    pub(super) fn prim_has(&self, prim: &Prim, p: [f64; 3], size: f64) -> bool {
        let local = self.local_of(p);
        self.prim_has_at(prim, local, p, level_of(size), size)
    }

    /// What the shapes numbered `which` (in order) say of the point `p`, a Voxel `size` wide.
    pub(super) fn parts_of(
        &self,
        which: impl Iterator<Item = usize>,
        p: [f64; 3],
        size: f64,
    ) -> Option<(Material, bool)> {
        let level = level_of(size);
        let local = self.local_of(p);
        which
            .map(|k| &self.prims[k])
            .find(|prim| self.prim_has_at(prim, local, p, level, size))
            .map(|prim| (self.painted(prim, local, p, size), prim.leaf))
    }

    /// The numbers of the shapes that can be at a point of the box from `low` to `high`, or a
    /// Voxel `size` wide above one (snow looks a Voxel up), in order: the others are left out
    /// without changing what any point says, because a shape is within a sphere that this tests
    /// with 2 Voxels to spare (a part is at least half a Voxel wide, and a trunk's base goes down
    /// a Voxel).
    pub(super) fn shapes_in(
        &self,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
        live: &mut Vec<usize>,
    ) {
        live.clear();
        let level = level_of(size);
        let slack = slack(size);
        // A sphere in the tree's frame that holds the box: a run of shapes farther from it than
        // the slack has no shape near the box.
        let middle = self.local_of(plus(low, minus(high, low), 0.5));
        let near = slack + 0.5 * distance(minus(high, low)) + 0.01;
        if !self.whole.within(middle, near) {
            return;
        }
        for (run, (bounds, prims)) in self.runs.iter().zip(self.prims.chunks(RUN)).enumerate() {
            if !bounds.within(middle, near) {
                continue;
            }
            for (k, prim) in prims.iter().enumerate() {
                if !prim.shows(level) {
                    continue;
                }
                let (local_c, r) = prim.sphere();
                let c = self.world_of_local(local_c);
                let off = distance(std::array::from_fn(|a| c[a].clamp(low[a], high[a]) - c[a]));
                if off <= r + slack {
                    live.push(run * RUN + k);
                }
            }
        }
    }

    /// Hangs more shapes on the finished tree, its curtains (`curtains`), which reach as far
    /// as `extents` has them.
    pub(super) fn hang(&mut self, prims: Vec<Prim>, extents: &Extents) {
        self.prims.extend(prims);
        self.prims.shrink_to_fit();
        self.runs = self.prims.chunks(RUN).map(Bounds::of).collect();
        self.whole = self.runs.iter().fold(Bounds::NONE, Bounds::join);
        let reach = self.kind.layer().reach();
        debug_assert!(
            extents.side <= reach.side,
            "{:?} {}",
            self.kind,
            extents.side
        );
        debug_assert!(
            extents.low >= -reach.down,
            "{:?} {}",
            self.kind,
            extents.low
        );
        self.bound = self.bound.max(extents.bound);
        self.width = self.width.max(extents.side);
    }

    /// The tree as a machine draws it (#534): the holes in its leaves up to Voxels `carve_up_to`
    /// wide, and, on a tree or a giant that has masses, those from level `mass_from` in place of
    /// its clusters. Level 0 does not change: `carve_up_to` is at least 2, and its Voxels are 1
    /// wide.
    pub(super) fn fitted(mut self, layer: Layer, mass_from: u8, carve_up_to: f64) -> Tree {
        self.carve_up_to = carve_up_to;
        let masses = |p: &Prim| p.leaf && p.lo & !CENTER_CLAIM == MASS_LEVELS.0;
        if matches!(layer, Layer::Trees | Layer::Giants)
            && mass_from < MASS_LEVELS.0
            && self.prims.iter().any(masses)
        {
            for prim in &mut self.prims {
                if masses(prim) {
                    prim.lo = mass_from | (prim.lo & CENTER_CLAIM);
                } else if prim.leaf && (prim.lo, prim.hi) == CLUSTER_LEVELS {
                    prim.hi = mass_from - 1;
                }
            }
        }
        self
    }

    /// The moss that the tree takes where it grows: cushions on an old temperate tree, a skirt
    /// round a foot in a wet or a shady place, none elsewhere (#525).
    pub(super) fn mossy(mut self, moisture: f64, crowd: f64) -> Tree {
        // A mangrove's roots stand in salt water, where no moss grows.
        let woody = self.kind.layer() != Layer::Undergrowth
            && !matches!(
                self.kind,
                Kind::Cactus | Kind::Acacia | Kind::Baobab | Kind::Mangrove
            );
        if !woody || self.snowy {
            return self;
        }
        let temperate = matches!(self.kind, Kind::Oak | Kind::Maple | Kind::Beech);
        let wet = moisture >= MOSS_WET || (crowd >= MOSS_SHADE && moisture >= MOSS_DAMP);
        // One draw of the tree's own, apart from those that shape it.
        let draw = crate::hash(self.seed ^ MOSS_SALT, [0; 3]) % 100;
        // Dead wood takes more moss than living, and a fallen trunk in cushions.
        let more = if self.dead { 30 } else { 0 };
        let aged = (self.old || self.dead) && temperate && moisture >= MOSS_DAMP;
        if self.fallen && moisture >= MOSS_DAMP && draw < 90 {
            self.moss = bark::Moss::Top;
        } else if (aged && draw < 70) || (self.dead && wet && draw < 90) {
            self.moss = bark::Moss::Cushions;
        } else if wet && draw < 60 + more {
            self.moss = bark::Moss::Skirt;
        }
        self
    }

    /// Where the local point `p` is on the unrolled bark of the wood `prim`.
    fn unrolled(&self, prim: &Prim, p: [f64; 3]) -> Option<Unrolled> {
        let wrap = bark::Wrap {
            around: TAU * f64::from(self.girth).max(1.0),
        };
        // Each tree reads the patterns from a place of its own.
        let du = (self.seed & 1023) as f64 * (1.0 / 1024.0) * wrap.around;
        let dv = ((self.seed >> 10) & 1023) as f64 * 0.25;
        // The mossy side: a direction of the tree's own.
        let mx = ((self.seed >> 20) & 255) as f64 - 127.5;
        let my = ((self.seed >> 28) & 255) as f64 - 127.5;
        let toward = (mx * mx + my * my).sqrt();
        match prim.shape {
            Shape::Limb { a, ab, ra, rb, .. }
            | Shape::Snag(Snag { a, ab, ra, rb, .. })
            | Shape::Snapped { a, ab, ra, rb } => {
                let (a, ab) = (a.map(f64::from), ab.map(f64::from));
                let (ra, rb) = (f64::from(ra), f64::from(rb));
                let len = distance(ab);
                if len <= 0.0 {
                    return None;
                }
                let t = (dot(minus(p, a), ab) / (len * len)).clamp(0.0, 1.0);
                let out = minus(p, plus(a, ab, t));
                let q = distance(out);
                let mut w = ab.map(|c| c / len);
                if self.dead && w[2].abs() <= 0.7 && (w[0] < 0.0 || (w[0] == 0.0 && w[1] < 0.0)) {
                    w = w.map(|c| -c);
                }
                let (e1, e2) = across(w);
                // Up the tree for a trunk, along a limb that lies.
                let v = if w[2].abs() > 0.7 {
                    p[2]
                } else if self.dead && prim.trunk {
                    // One count down a fallen trunk, whose pieces follow each other.
                    dot(p, w)
                } else {
                    dot(minus(p, a), w)
                };
                Some(Unrolled {
                    q,
                    r: ra + (rb - ra) * t,
                    wrap,
                    u: bark::turns(dot(out, e1), dot(out, e2)) * wrap.around + du,
                    v: v + dv,
                    h: p[2],
                    up: out[2] / q.max(1e-9),
                    side: (out[0] * mx + out[1] * my) / (toward * q.max(1e-9)),
                    lies: w[2].abs() <= 0.7,
                })
            }
            Shape::Fin { dir, half, .. } => {
                let d = [p[0], p[1]];
                let (x, y) = (f64::from(dir[0]), f64::from(dir[1]));
                let out = x * d[1] - y * d[0];
                let face = if out >= 0.0 { 1.0 } else { -1.0 };
                Some(Unrolled {
                    q: out.abs(),
                    // A wall is painted whatever its thickness.
                    r: f64::from(half).max(PATTERN_FROM),
                    wrap,
                    u: d[0] * x + d[1] * y + du,
                    v: p[2] + dv,
                    h: p[2],
                    up: 0.0,
                    side: face * (x * my - y * mx) / toward,
                    lies: false,
                })
            }
            _ => None,
        }
    }

    /// What the bark and the moss of `prim` say at the place `at`, in a Voxel fine enough for the
    /// pattern or not.
    fn skin(&self, prim: &Prim, at: &Unrolled, fine: bool) -> bark::Skin {
        let mut skin = bark::Skin {
            relief: 0.0,
            material: prim.material,
        };
        let from = if prim.trunk {
            TRUNK_PATTERN_FROM
        } else {
            PATTERN_FROM
        };
        if at.r < from {
            return skin;
        }
        if self.dead && prim.trunk {
            skin = self.weathered(at, fine);
        } else if fine && let Some(style) = bark::style(prim.material) {
            skin = bark::pattern(style, at.wrap, at.u, at.v, at.h);
        } else if !fine && prim.material == species::BIRCH_BARK && at.h < bark::BIRCH_FOOT_HIGH {
            skin.material = bark::BIRCH_FOOT;
        }
        // Moss on a root grows in patches: whole, it would be a green log.
        // Dead wood that lies has more of it.
        let patches = if self.dead { 0.4 } else { 0.55 };
        let top = self.moss == bark::Moss::Top;
        if prim.trunk && (top || !at.lies || at.wrap.noise(at.u, at.v, 5.0, 5.0, 174) > patches) {
            let place = (at.u, at.v, at.h);
            let side = if top { at.up } else { at.side };
            skin = bark::mossed(self.moss, at.wrap, place, side, skin, fine);
        }
        skin
    }

    /// How far the bark of the wood `prim` stands out at the local point `p`, in Voxels.
    fn relief(&self, prim: &Prim, p: [f64; 3]) -> f64 {
        match self.unrolled(prim, p) {
            // No farther out than a shape's margin ([`Prim::margin`]).
            Some(at) => {
                // Shallower on a thin trunk, whose plates and ridges would twist it into a rope.
                let depth = ((at.r - 3.0) * 0.25).min(1.0);
                (self.skin(prim, &at, true).relief * depth).clamp(-bark::RELIEF_REACH, RELIEF_OUT)
            }
            None => 0.0,
        }
    }

    /// The Material of a Voxel that `prim` has: its bark's pattern or its moss at the fine
    /// levels and its mean beyond them, cut wood inside a trunk at level 0, and the lighter
    /// undersides of broad leaves. `p` is the point in the tree's frame and `world` on the
    /// Planet.
    pub(super) fn painted(&self, prim: &Prim, p: [f64; 3], world: [f64; 3], size: f64) -> Material {
        let fine = size <= FINE_UP_TO;
        if prim.leaf {
            if fine && self.pale_under(prim, p, world, size) {
                return sunlit(prim.material);
            }
            return prim.material;
        }
        if let Some(leaf) = self.thinned(prim, p, world, size) {
            return leaf;
        }
        // A fire's scar, and the dark inside of a hollow (#527).
        if size <= FINE_UP_TO {
            if prim.trunk && self.scar.is_some_and(|s| s.chars([p[0], p[1]], p[2])) {
                return dead::CHAR;
            }
            // Bare worn wood round a hollow's opening, and dark within.
            if let Some(hollow) = self.hollow {
                if prim.trunk
                    && let Some(streak) = hollow.rim(p)
                {
                    let inner = bark::style(prim.material).map_or(prim.material, |s| s.wood);
                    return match () {
                        _ if streak < 0.4 => bark::GREY_WOOD,
                        _ if streak < 0.8 => inner,
                        _ => bark::DARK_WOOD,
                    };
                }
                if hollow.lines(p, size) {
                    return bark::DARK_WOOD;
                }
            }
        }
        if let Shape::Snag(snag) = prim.shape
            && size <= 1.0
            && let Some(out) = snag.on_the_break(p)
        {
            if self.dead {
                // The kind's own wood where it tore, round a rotten heart.
                let grain = self
                    .unrolled(prim, p)
                    .map_or(0.5, |at| at.wrap.noise(at.u, at.q, 3.0, 4.0, 186));
                return match () {
                    _ if out < 0.3 || grain > 0.72 => bark::DARK_WOOD,
                    _ if grain < 0.38 => bark::GREY_WOOD,
                    _ => bark::style(self.bark).map_or(prim.material, |s| s.wood),
                };
            }
            return bark::style(prim.material).map_or(prim.material, |s| s.wood);
        }
        let mossy = prim.trunk && self.moss != bark::Moss::None;
        let weathered = self.dead && prim.trunk;
        // Dead wood is weathered all through.
        let style = if weathered {
            None
        } else {
            bark::style(prim.material)
        };
        if style.is_none() && !mossy && !weathered {
            return prim.material;
        }
        let Some(at) = self.unrolled(prim, p) else {
            return prim.material;
        };
        if size <= 1.0
            && prim.trunk
            && at.r - at.q
                > match prim.shape {
                    // Under its furrows, so that they are bark.
                    Shape::Snapped { .. } => CUT_UNDER + LOG_FURROW * at.r,
                    _ => CUT_UNDER,
                }
            && let Some(style) = style
        {
            return style.wood;
        }
        self.skin(prim, &at, fine).material
    }

    /// The leaf Material that a far Voxel of wood takes in place of its bark (#790). From a
    /// Voxel of 20 cm up, wood is drawn at least half a Voxel thick ([`SOLID`] of one for a
    /// trunk), so a thin pale trunk stood as a wide white post. The share `1 - true radius /
    /// drawn radius` of the wood's Voxels, chosen by the seed and the cell, is the tree's own
    /// leaves. Wood as thick as it is drawn keeps its bark, and so does a Plant without leaves.
    fn thinned(&self, prim: &Prim, p: [f64; 3], world: [f64; 3], size: f64) -> Option<Material> {
        // Prototype switch: without it, today's bark.
        if FarBricks::get().trunks == Trunks::Bark || size <= FINE_UP_TO {
            return None;
        }
        let leaf = self.leaf?;
        // The wood that is drawn thicker than it is: a limb, and the torn piece that is left of a
        // limb or of a trunk that great age broke.
        let (Shape::Limb { a, ab, ra, rb, .. } | Shape::Snag(Snag { a, ab, ra, rb })) = prim.shape
        else {
            return None;
        };
        let (a, ab) = (a.map(f64::from), ab.map(f64::from));
        let t = (dot(minus(p, a), ab) / dot(ab, ab).max(1e-9)).clamp(0.0, 1.0);
        let true_radius = f64::from(ra) + (f64::from(rb) - f64::from(ra)) * t;
        let drawn = size * if prim.trunk { SOLID } else { 0.5 };
        if true_radius >= drawn {
            return None;
        }
        // The cell of the level's lattice: the same for every point of one Voxel.
        let cell = world.map(|c| (c / size).floor() as i32);
        let draw = (crate::hash(self.seed ^ THIN_SALT, cell) % 1000) as f64 / 1000.0;
        (draw >= true_radius / drawn).then_some(leaf)
    }

    /// Whether the Voxel at `p` is on the lighter underside of a broad-leaved tree's clump.
    fn pale_under(&self, prim: &Prim, p: [f64; 3], world: [f64; 3], size: f64) -> bool {
        let broad = matches!(
            self.kind,
            Kind::Oak | Kind::Maple | Kind::Birch | Kind::Beech
        );
        let Shape::Blob { c, r } = prim.shape else {
            return false;
        };
        broad
            && prim.material != DRY_LEAVES
            && p[2] - f64::from(c[2]) < -0.24 * f64::from(r[2])
            && crate::hash(
                self.seed ^ UNDER_SALT,
                world.map(|c| (c / size).floor() as i32),
            ) % 100
                < 55
    }

    /// The Material of the tree at `p`, a Voxel `size` wide: [`Tree::claim`], and snow on a leaf
    /// with nothing of the tree above it if the ground is snow.
    #[cfg(test)]
    pub(super) fn material_at(&self, p: [f64; 3], size: f64) -> Option<Material> {
        self.material_with(p, size, &|_| false)
    }

    /// [`Tree::material_at`], where snow lies only on a leaf with open sky over it: `covered`
    /// says whether another Plant (a neighbour's crown) has the point.
    pub(super) fn material_with(
        &self,
        p: [f64; 3],
        size: f64,
        covered: &dyn Fn([f64; 3]) -> bool,
    ) -> Option<Material> {
        let (material, leaf) = self.claim(p, size)?;
        if leaf && self.snowy {
            let above = plus(p, self.frame[2], size.max(1.0));
            if self.claim(above, size).is_none() && !covered(above) {
                return Some(SNOW);
            }
        }
        Some(material)
    }

    /// The Material of a Voxel of the tree at `p` that the shapes `live` give as `(material,
    /// leaf)`: snow on a leaf of a tree on snow with open sky over it.
    pub(super) fn with_snow(
        &self,
        live: &[usize],
        p: [f64; 3],
        size: f64,
        (material, leaf): (Material, bool),
        covered: &dyn Fn([f64; 3]) -> bool,
    ) -> Material {
        if leaf && self.snowy {
            let reach = self.bound + 1.5 * size;
            let above = plus(p, self.frame[2], size.max(1.0));
            let d = minus(above, self.anchor);
            if (dot(d, d) > reach * reach
                || self.parts_of(live.iter().copied(), above, size).is_none())
                && !covered(above)
            {
                return SNOW;
            }
        }
        material
    }
}

/// Whether a Plant other than `me` has `point`, a Voxel `size` wide: what keeps snow off a leaf
/// that a neighbour's crown is over.
pub(super) fn covered_by_other(trees: &[&Tree], me: &Tree, point: [f64; 3], size: f64) -> bool {
    trees
        .iter()
        .any(|t| !std::ptr::eq(*t, me) && t.claim(point, size).is_some())
}
