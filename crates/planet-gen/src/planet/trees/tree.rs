//! A Plant: how it is grown from its kind, and what it says of a Voxel.

use super::*;

/// A Plant: its anchor on the ground, its frame (the way ahead, the way across and up) and its
/// shapes, wood first.
#[derive(Clone, Debug)]
pub(crate) struct Tree {
    pub(super) anchor: [f64; 3],
    pub(super) frame: [[f64; 3]; 3],
    pub(super) kind: Kind,
    /// Whether the ground it grows on is snow.
    pub(super) snowy: bool,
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

/// How many shapes one of [`Tree::runs`] is round: the builder adds a branch's shapes together,
/// so a run is small.
const RUN: usize = 8;

/// A box of a tree's local frame, its least corner and its greatest, in Voxels.
#[derive(Clone, Copy, Debug)]
struct Bounds([f32; 3], [f32; 3]);

impl Bounds {
    const NONE: Bounds = Bounds([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);

    /// The box round the spheres of `prims`, rounded outward.
    fn of(prims: &[Prim]) -> Bounds {
        prims.iter().fold(Bounds::NONE, |b, prim| {
            let (c, r) = prim.sphere();
            let low = c.map(|v| (v - r - 0.01) as f32);
            let high = c.map(|v| (v + r + 0.01) as f32);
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

/// What a Plant's grower is given besides its kind: a fallen log's half length, heading and rise, or
/// the tilt of the ground under a clump of cover.
#[derive(Clone, Copy, Debug)]
pub(super) enum Extra {
    Nothing,
    Log(f64, [f64; 2], f64),
    Tilt([f64; 2]),
    /// How crowded a species' tree stands, 0 in the open to 1 in a forest.
    Crowd(f64),
    /// A species' tree that stands out of its forest, by the same crowding (#522).
    Spire(f64),
}

impl Tree {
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
        let mut b = Builder::new(frame, dice);
        if let Extra::Tilt(tilt) = extra {
            b.tilt = tilt;
        }
        let leaf = leaf.unwrap_or(LEAVES);
        match kind {
            Kind::Broadleaf => b.broadleaf(leaf),
            Kind::Conifer => b.conifer(leaf),
            Kind::Cactus => b.cactus(),
            Kind::Log => match extra {
                Extra::Log(half, heading, rise) => {
                    let r = b.dice.between((0.2, 0.45));
                    let l = [heading[0] * half, heading[1] * half];
                    b.log(
                        [-l[0], -l[1], r * 0.5 - rise * 0.5],
                        [l[0], l[1], r * 0.5 + rise * 0.5],
                        r,
                    );
                }
                _ => b.stump(),
            },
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
            | Kind::Palm => {
                let (crowd, spire) = match extra {
                    Extra::Crowd(crowd) => (crowd, false),
                    Extra::Spire(crowd) => (crowd, true),
                    _ => (0.5, false),
                };
                b.species(
                    kind.form().expect("a species has a row"),
                    crowd,
                    spire,
                    leaf,
                );
            }
        }
        let Builder {
            wood,
            leaf: leaves,
            extents,
            ..
        } = b;
        let reach = kind.layer().reach();
        debug_assert!(extents.side <= reach.side, "{kind:?} {}", extents.side);
        debug_assert!(extents.high <= reach.up, "{kind:?} {}", extents.high);
        debug_assert!(extents.low >= -reach.down, "{kind:?} {}", extents.low);
        let mut prims = Vec::with_capacity(wood.len() + leaves.len());
        prims.extend(wood);
        prims.extend(leaves);
        let runs: Vec<Bounds> = prims.chunks(RUN).map(Bounds::of).collect();
        let whole = runs.iter().fold(Bounds::NONE, Bounds::join);
        Tree {
            anchor,
            frame,
            kind,
            snowy,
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
                (q <= r).then_some(r - q)
            }
            Shape::Blob { c, r } => {
                let (c, mut r) = (c.map(f64::from), r.map(f64::from));
                if prim.leaf
                    && prim.lo == CLUSTER_LEVELS.0
                    && prim.hi == CLUSTER_LEVELS.1
                    && size > CLUMP_UP_TO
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
                let (base, height, mut radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                let d = minus(p, base);
                let z = d[2];
                if z < 0.0 || z > height {
                    return None;
                }
                // A conifer's fine tier where it is too coarse for holes.
                if self.kind == Kind::Conifer && prim.leaf && prim.lo == 0 && size > CLUMP_UP_TO {
                    radius *= if size < 16.0 { CONE_FAR.0 } else { CONE_FAR.1 };
                }
                // A conifer's mass cone at level 5, the first it is drawn at.
                if self.kind == Kind::Conifer
                    && prim.leaf
                    && prim.lo & !CENTER_CLAIM == CONE_MASS_FROM
                    && size < 64.0
                {
                    radius *= FIFTH_CONE;
                }
                let radius = if prim.leaf { radius } else { radius.max(half) };
                let q = (d[0] * d[0] + d[1] * d[1]).sqrt();
                let at = radius * (1.0 - z / height);
                let slant = height / (height * height + radius * radius).sqrt();
                (q <= at).then(|| ((at - q) * slant).min(z))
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
        self.parts(p, size)
    }

    /// [`Tree::claim`] without the early answer that the point is beyond the tree's bound: what
    /// the shapes say, which the tests hold the bound to.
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
                if !prim.leaf || !self.holed() || size > CLUMP_UP_TO {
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
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                if self.kind != Kind::Conifer || !prim.leaf || prim.lo != 0 {
                    return false;
                }
                let (base, height, radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                let d = minus(p, base);
                let z = d[2];
                let across = (radius * (1.0 - z / height)).max(1.0);
                let rho2 = (d[0] * d[0] + d[1] * d[1]) / (across * across);
                if size <= CLUMP_UP_TO
                    && holes::hole(p, self.hole_key(base), self.tunnel_key(), rho2)
                {
                    return true;
                }
                if z < 0.0 || z > height {
                    return false;
                }
                let at = radius * (1.0 - z / height);
                if at <= 1e-9 {
                    return false;
                }
                let x = d[0] / at;
                let y = d[1] / at;
                let rho = (x * x + y * y).sqrt();
                if rho <= 1e-9 {
                    return false;
                }
                let key = [
                    (base[0] * 8.0) as i32,
                    (base[1] * 8.0) as i32,
                    (base[2] * 8.0) as i32,
                ];
                let h = crate::hash(self.seed ^ CONE_SALT, key);
                let mut ux = ((h & 0xffff) as f64) * (1.0 / 32767.5) - 1.0;
                let mut uy = (((h >> 16) & 0xffff) as f64) * (1.0 / 32767.5) - 1.0;
                let n = (ux * ux + uy * uy).sqrt();
                if n < 1e-6 {
                    ux = 1.0;
                    uy = 0.0;
                } else {
                    ux /= n;
                    uy /= n;
                }
                let frac = (((h >> 32) & 0xfff) as f64) * (1.0 / 4095.0);
                let depth = RAGGED_DEPTH.0 + (RAGGED_DEPTH.1 - RAGGED_DEPTH.0) * frac;
                if rho <= depth {
                    return false;
                }
                let width = RAGGED_WIDTH.0 + (RAGGED_WIDTH.1 - RAGGED_WIDTH.0) * frac;
                let (px, py) = (x / rho, y / rho);
                let count = 5 + ((h >> 44) % 5) as usize;
                let step = NOTCH_TURNS[count - 5];
                for _ in 0..count {
                    let along = ux * px + uy * py;
                    let across = (ux * py - uy * px).abs();
                    if along > 0.0 && across < width {
                        return true;
                    }
                    let (nx, ny) = (ux * step[0] - uy * step[1], ux * step[1] + uy * step[0]);
                    ux = nx;
                    uy = ny;
                }
                false
            }
            Shape::Limb { .. } => false,
        }
    }

    /// Whether the kind's leaf clusters have holes (the ground cover's leaves have none).
    pub(super) fn holed(&self) -> bool {
        matches!(self.kind, Kind::Broadleaf | Kind::Conifer) || self.kind.form().is_some()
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
            .map(|prim| (prim.material, prim.leaf))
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
        let slack = 3.0 * size;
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
