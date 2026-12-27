//! The leafy crowns (#403): habits, fill, join, and the coarse masses and envelope.

use super::*;

/// How a leafy kind's crown is built. `limbs` is the number of primary limbs the trunk forks
/// into (decurrent), laterals along an excurrent trunk, or limbs of each stem (multi-stem).
/// `children` is the branches a limb forks into and the twigs a branch forks into. The other
/// fields are shares or metres.
#[derive(Clone, Copy)]
pub(super) struct CrownShape {
    pub(super) limbs: (u64, u64),
    pub(super) laterals: (u64, u64),
    pub(super) children: (u64, u64),
    /// The share of the height between which the trunk forks (decurrent) or the laterals start
    /// and end (excurrent).
    pub(super) fork_from: (f64, f64),
    pub(super) fork_to: (f64, f64),
    /// Length of a primary limb as a share of the height, and of a branch or twig as a share of
    /// its parent.
    pub(super) limb_len: (f64, f64),
    pub(super) order_len: (f64, f64),
    /// The radius of a leaf cluster, in metres, and its flatter shape (vertical/horizontal).
    pub(super) clump: (f64, f64),
    pub(super) flat: f64,
    /// The share of the open places of the crown's plan that get a cluster, at and below the
    /// first height of [`FILL_HEIGHTS`] and at and above the second: a taller tree's limbs are
    /// longer and its clusters no bigger, so it needs more.
    pub(super) fill: (f64, f64),
    /// The size of the coarse levels' masses against the usual rule, 1 for most crowns.
    pub(super) mass: f64,
    /// Whether the leaf put between two clusters gets a twig too, so that no clump hangs free of
    /// the wood.
    pub(super) twigs: bool,
}

/// Broadleaf: a rounded, open crown on a bending trunk; decurrent (most), excurrent or
/// multi-stem.
pub(super) const BROADLEAF_CROWN: CrownShape = CrownShape {
    limbs: (2, 4),
    laterals: (5, 9),
    children: (2, 3),
    fork_from: (0.35, 0.55),
    fork_to: (0.30, 0.90),
    limb_len: (0.20, 0.32),
    order_len: (0.60, 0.75),
    clump: (0.60, 1.00),
    flat: 0.92,
    fill: (0.12, 0.33),
    mass: 1.0,
    twigs: false,
};

/// Jungle: a tall buttressed clear bole with limbs only in its upper part and large clumps.
pub(super) const JUNGLE_CROWN: CrownShape = CrownShape {
    limbs: (2, 4),
    laterals: (4, 7),
    children: (2, 3),
    fork_from: (0.62, 0.62),
    fork_to: (0.90, 0.95),
    limb_len: (0.23, 0.36),
    order_len: (0.60, 0.75),
    clump: (0.90, 1.45),
    flat: 0.92,
    fill: (0.38, 0.38),
    mass: 1.0,
    twigs: false,
};

/// Savanna: a short trunk forking low into a flat, wide crown of sinuous limbs.
/// [`Habit::Umbrella`] draws its own limbs, so the fields of the branching habits are not read
/// (they are the broadleaf's).
pub(super) const SAVANNA_CROWN: CrownShape = CrownShape {
    fork_from: (0.30, 0.50),
    clump: (0.60, 1.00),
    flat: 0.58,
    fill: (0.55, 0.55),
    ..BROADLEAF_CROWN
};

/// How a leafy tree's trunk is built (R1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// No grower draws the first and the third since the old broadleaf kind went (#523); the new
// kinds of #524 may.
#[allow(dead_code)]
pub(super) enum Habit {
    /// The trunk ends at the fork in 2 to 4 leaders (oak, maple; savanna).
    Decurrent,
    /// A leader to near the top with 5 to 9 staggered laterals (ash, birch; broadleaf).
    Excurrent,
    /// Two or three trunks from the foot (rare broadleaf).
    MultiStem,
    /// The trunk forks low into limbs that climb and spread to one flat canopy (savanna).
    Umbrella,
}

pub(super) const MASS_FLAT: f64 = 0.85;
pub(super) const MASS_TARGET: f64 = 1.85;
pub(super) const ENVELOPE_FLAT: f64 = 0.9;
pub(super) const ENVELOPE_TARGET: f64 = 1.6;

/// `x` to the one third by bisection, with only `+ - * /` and comparisons (ADR 0003).
pub(super) fn cube_root(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let (mut lo, mut hi) = (0.0_f64, if x < 1.0 { 1.0 } else { x });
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if mid * mid * mid < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// A cluster's radius as a share of the crown's clump radius, and its height as a share of that
/// radius times the clump's flatness.
pub(super) const CLUSTER_SIZE: f64 = 0.95;
pub(super) const CLUSTER_SQUASH: f64 = 0.75;
/// The crown is filled where it is open seen from above (#403): the plan of the crown, out to
/// `FILL_REACH` of its radius, is laid with a jittered grid `FILL_CELL` cluster radii apart, and a
/// place no cluster covers (within `FILL_COVER` of its radius) may get one, if a cluster is within
/// `FILL_NEAR` cells to hang it from.
pub(super) const FILL_REACH: f64 = 0.8;
/// The heights in metres between which a crown's [`CrownShape::fill`] goes from its first share
/// to its second.
pub(super) const FILL_HEIGHTS: (f64, f64) = (10.0, 20.0);
pub(super) const FILL_CELL: f64 = 1.2;
pub(super) const FILL_COVER: f64 = 0.75;
pub(super) const FILL_NEAR: f64 = 3.0;
/// A tall crown's fill lies in a dome: its middle this far up from the lowest cluster to the
/// highest, its half depth at least this share of the crown radius.
pub(super) const FILL_MIDDLE: f64 = 0.45;
pub(super) const FILL_DEPTH: f64 = 0.8;
/// A flat crown's fill lies this many cluster radii at most off the height of its neighbour.
pub(super) const FILL_FLAT_DEPTH: f64 = 0.6;
/// A crown squashed less than this is tall enough for a domed fill.
pub(super) const TALL_CROWN: f64 = 0.6;

impl Builder<'_> {
    /// A leafy tree's crown: a leaning S-curved trunk in one of the habits, three orders of
    /// curving, drooping or turning-up limbs and twigs (R1), leaf clusters at their ends (R2,
    /// #403), and the level-aware leaf masses and envelope (R3). The [`Habit::Umbrella`] has
    /// limbs of its own ([`Builder::umbrella`]).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn leafy_crown(
        &mut self,
        height: f64,
        trunk: f64,
        lean: [f64; 2],
        leaf: Material,
        shape: &CrownShape,
        side_limit: f64,
        habit: Habit,
    ) {
        self.wood.reserve(160);
        self.leaf.reserve(96);
        self.clusters.reserve(96);
        let straightness = self.rnd_between((0.65, 1.35));
        let up_limit = (UP_REACH / M) - shape.clump.1 * 1.8;
        match habit {
            Habit::MultiStem => {
                let mut lim = 0usize;
                let stems = self.rnd_count((2, 3));
                for _ in 0..stems {
                    let stem_top = height * self.rnd_between((0.72, 0.88));
                    let turn = self.crown_heading();
                    let spread = self.rnd_between((0.10, 0.24));
                    let end_xy = [
                        lean[0] * stem_top / height + turn[0] * stem_top * spread,
                        lean[1] * stem_top / height + turn[1] * stem_top * spread,
                    ];
                    let path = self.trunk_path(height, (stem_top, end_xy), 4);
                    let stem_trunk = trunk * self.rnd_between((0.70, 0.85));
                    self.trunk_capsules(&path[..], stem_trunk, height);
                    let from = stem_top * 0.35;
                    let n = self.rnd_count(shape.limbs);
                    let mut roll = self.crown_heading();
                    for k in 0..n {
                        if k > 0 {
                            self.golden_step(&mut roll);
                        }
                        let z = from
                            + (stem_top - from)
                                * ((k as f64 + self.rnd_between((0.0, 0.65))) / n as f64)
                                    .clamp(0.0, 1.0);
                        let at = point_at_height(&path, z);
                        let pdir = unit3(
                            minus(
                                point_at_height(&path, (z + 0.25).min(stem_top)),
                                point_at_height(&path, (z - 0.25).max(-EMBED)),
                            ),
                            [0.0, 0.0, 1.0],
                        );
                        let dir = self.turn_dir(pdir, roll, TURN_LATERAL);
                        let len = height
                            * {
                                let u = self.rnd();
                                shape.limb_len.1 - (shape.limb_len.1 - shape.limb_len.0) * u * u
                            }
                            * 0.85;
                        let pr = trunk_radius(stem_trunk, height, z);
                        let r0 = (pr * (OTHER_SHARE / n as f64).sqrt()).max(TIP_RADIUS);
                        self.grow_branch(
                            at,
                            dir,
                            len,
                            r0,
                            2,
                            Tropism::Down,
                            straightness,
                            lim,
                            side_limit,
                            up_limit,
                            shape,
                        );
                        lim += 1;
                    }
                }
            }
            Habit::Umbrella => self.umbrella(height, trunk, lean, shape, side_limit),
            Habit::Decurrent => {
                let fork_z = height * self.rnd_between(shape.fork_from);
                let end_xy = [lean[0] * fork_z / height, lean[1] * fork_z / height];
                let path = self.trunk_path(height, (fork_z, end_xy), 4);
                self.trunk_capsules(&path[..], trunk, height);
                let (start, pdir, pr) = (
                    path[4],
                    unit3(minus(path[4], path[3]), [0.0, 0.0, 1.0]),
                    trunk_radius(trunk, height, fork_z),
                );
                let n = self.rnd_count(shape.limbs);
                let mut roll = self.crown_heading();
                for k in 0..n {
                    if k > 0 {
                        self.golden_step(&mut roll);
                    }
                    let dir = self.turn_dir(pdir, roll, TURN_LEADER);
                    let len = height * {
                        let u = self.rnd();
                        shape.limb_len.1 - (shape.limb_len.1 - shape.limb_len.0) * u * u
                    };
                    let share = if k == 0 {
                        DOMINANT_SHARE
                    } else {
                        OTHER_SHARE / (n - 1) as f64
                    };
                    let r0 = (pr * share.sqrt()).max(TIP_RADIUS);
                    self.grow_branch(
                        start,
                        dir,
                        len,
                        r0,
                        2,
                        Tropism::Up,
                        straightness,
                        k as usize,
                        side_limit,
                        up_limit,
                        shape,
                    );
                }
            }
            Habit::Excurrent => {
                let top = height * self.rnd_between((0.88, 0.95));
                let end_xy = [lean[0] * top / height, lean[1] * top / height];
                let path = self.trunk_path(height, (top, end_xy), 4);
                self.trunk_capsules(&path[..], trunk, height);
                let (from, to) = if shape.clump.0 >= 0.80 {
                    (height * shape.fork_from.0, top * shape.fork_to.1)
                } else {
                    (top * 0.30, top * 0.95)
                };
                let n = self.rnd_count(shape.laterals);
                let mut roll = self.crown_heading();
                for k in 0..n {
                    if k > 0 {
                        self.golden_step(&mut roll);
                    }
                    let z = from
                        + (to - from)
                            * ((k as f64 + self.rnd_between((0.0, 0.65))) / n as f64)
                                .clamp(0.0, 1.0);
                    let z = z.min(top * 0.98);
                    let at = point_at_height(&path, z);
                    let pdir = unit3(
                        minus(
                            point_at_height(&path, (z + 0.3).min(top)),
                            point_at_height(&path, (z - 0.3).max(-EMBED)),
                        ),
                        [0.0, 0.0, 1.0],
                    );
                    let dir = self.turn_dir(pdir, roll, TURN_LATERAL);
                    let len = height * {
                        let u = self.rnd();
                        shape.limb_len.1 - (shape.limb_len.1 - shape.limb_len.0) * u * u
                    };
                    let pr = trunk_radius(trunk, height, z);
                    let r0 = (pr * (OTHER_SHARE / n as f64).sqrt()).max(TIP_RADIUS);
                    self.grow_branch(
                        at,
                        dir,
                        len,
                        r0,
                        2,
                        Tropism::Down,
                        straightness,
                        k as usize,
                        side_limit,
                        up_limit,
                        shape,
                    );
                }
                // The leader ends in leaf, not in a bare end in the open middle of the crown.
                for c in [path[4], point_at_height(&path, top - shape.clump.1 * 1.1)] {
                    // It is of the limb that is nearest, which [`join_clusters`] joins it to.
                    let near = |s: &ClusterSite| length(std::array::from_fn(|x| s.c[x] - c[x]));
                    let limb = self
                        .clusters
                        .iter()
                        .min_by(|a, b| near(a).total_cmp(&near(b)))
                        .map_or(0, |s| s.limb);
                    self.add_cluster(limb, c, shape);
                }
            }
        }
        // A vertical axis through the foot, close to the leaning trunk, that the fill is laid
        // round.
        let axis = [[0.0, 0.0, -EMBED], [lean[0] * 0.5, lean[1] * 0.5, height]];
        self.finish_leafy_crown(leaf, shape, &axis);
    }

    /// A savanna's umbrella: a low fork into limbs that climb and spread to one flat canopy, as
    /// wide as the tree is high or wider, each limb and its two side branches ending in leaf.
    /// Returns how many limbs it has.
    pub(super) fn umbrella(
        &mut self,
        height: f64,
        trunk: f64,
        lean: [f64; 2],
        shape: &CrownShape,
        side_limit: f64,
    ) {
        let fork_z = height * self.rnd_between(shape.fork_from);
        let end_xy = [lean[0] * fork_z / height, lean[1] * fork_z / height];
        let path = self.trunk_path(height, (fork_z, end_xy), 4);
        self.trunk_capsules(&path[..], trunk, height);
        let start = path[4];
        let pr = trunk_radius(trunk, height, fork_z);
        let canopy = height * self.rnd_between((0.82, 0.90));
        let reach = (height * self.rnd_between(UMBRELLA_REACH)).min(side_limit);
        let n = self.rnd_count((3, 4));
        let r0 = (pr * 0.6).max(TIP_RADIUS);
        let mut roll = self.crown_heading();
        for k in 0..n {
            if k > 0 {
                self.golden_step(&mut roll);
            }
            let limb = k as usize;
            let rho = reach * self.rnd_between((0.75, 1.0));
            let z = canopy + height * self.rnd_between((-0.03, 0.04));
            // A point `out` along the limb's heading and `turn` to its side, at `z`.
            let at = |out: f64, turn: f64, z: f64| {
                [
                    start[0] + roll[0] * out - roll[1] * turn,
                    start[1] + roll[1] * out + roll[0] * turn,
                    z,
                ]
            };
            let rise = z - fork_z;
            // A sinuous limb: two bends that do not lie on one line.
            let low = at(
                rho * 0.20,
                rho * self.rnd_between((-0.14, 0.14)),
                fork_z + rise * self.rnd_between((0.35, 0.55)),
            );
            let knee = at(
                rho * 0.48,
                rho * self.rnd_between((-0.14, 0.14)),
                fork_z + rise * self.rnd_between((0.68, 0.82)),
            );
            self.bough(start, low, (r0, r0 * 0.8));
            self.bough(low, knee, (r0 * 0.8, r0 * 0.65));
            let end = at(rho, 0.0, z);
            self.bough(knee, end, (r0 * 0.6, TIP_RADIUS));
            self.add_cluster(limb, end, shape);
            for side in [-1.0, 1.0] {
                let out = rho * self.rnd_between((0.55, 0.90));
                let turn = side * rho * self.rnd_between((0.35, 0.60));
                let tip = at(
                    out,
                    turn,
                    canopy + height * self.rnd_between((-0.035, 0.04)),
                );
                self.bough(knee, tip, (r0 * 0.45, TIP_RADIUS));
                self.add_cluster(limb, tip, shape);
            }
        }
        // The middle of the umbrella, over the fork.
        let z = canopy + height * self.rnd_between((0.0, 0.06));
        let top = [start[0], start[1], z];
        self.bough(start, top, (r0, TIP_RADIUS));
        self.add_cluster(0, top, shape);
    }

    /// Add clusters where the crown is open seen from above (#403), each at the end of a thin
    /// twig from the nearest one (see [`FILL_REACH`]).
    pub(super) fn fill_crown(
        &mut self,
        clusters: &mut Vec<ClusterSite>,
        shape: &CrownShape,
        axis: &[[f64; 3]],
    ) {
        let axis_at = |z: f64| point_at_height(axis, z);
        let mut crown_r = 0.1_f64;
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in clusters.iter() {
            let ax = axis_at(s.c[2]);
            let d =
                ((s.c[0] - ax[0]) * (s.c[0] - ax[0]) + (s.c[1] - ax[1]) * (s.c[1] - ax[1])).sqrt();
            crown_r = crown_r.max(d);
            low = low.min(s.c[2]);
            high = high.max(s.c[2]);
        }
        let radius = 0.5 * (shape.clump.0 + shape.clump.1) * CLUSTER_SIZE;
        let cell = FILL_CELL * radius;
        let reach = FILL_REACH * crown_r;
        let n = (reach / cell) as i32 + 1;
        let tall = ((axis[axis.len() - 1][2] - FILL_HEIGHTS.0) / (FILL_HEIGHTS.1 - FILL_HEIGHTS.0))
            .clamp(0.0, 1.0);
        let fill = shape.fill.0 + (shape.fill.1 - shape.fill.0) * tall;
        // The plan's middle is halfway from the foot to the top of the axis.
        let top = axis[axis.len() - 1];
        let mid = [top[0] * 0.5, top[1] * 0.5];
        let middle = low + (high - low) * FILL_MIDDLE;
        let depth = ((high - low) * 0.5).max(FILL_DEPTH * reach);
        // A cluster's centre, under the trees' reach and, in a tall crown, not above the crown.
        let ceiling = (UP_REACH / M) - shape.clump.1 * 2.2;
        for iy in -n..=n {
            for ix in -n..=n {
                let a = self.rnd_u64();
                let f = |shift: u32| ((a >> shift) & 0xfff) as f64 * (1.0 / 4095.0);
                let x =
                    mid[0] + (f64::from(ix) + 0.5 * f64::from(iy & 1) + 0.6 * (f(0) - 0.5)) * cell;
                let y = mid[1] + (f64::from(iy) + 0.6 * (f(12) - 0.5)) * cell;
                let (dx, dy) = (x - mid[0], y - mid[1]);
                if dx * dx + dy * dy > reach * reach || f(24) > fill {
                    continue;
                }
                let mut near = (f64::INFINITY, 0);
                let mut covered = false;
                for (i, s) in clusters.iter().enumerate() {
                    let (ex, ey) = (s.c[0] - x, s.c[1] - y);
                    let d2 = ex * ex + ey * ey;
                    let r = s.r[0].min(s.r[1]) * FILL_COVER;
                    covered |= d2 < r * r;
                    if d2 < near.0 {
                        near = (d2, i);
                    }
                }
                if covered || near.0 > (FILL_NEAR * cell) * (FILL_NEAR * cell) {
                    continue;
                }
                let z = if shape.flat >= TALL_CROWN {
                    let rho2 = ((dx * dx + dy * dy) / (reach * reach)).min(0.9);
                    (middle + (2.0 * f(36) - 1.0) * depth * (1.0 - rho2).sqrt()).min(high)
                } else {
                    clusters[near.1].c[2] + (f(36) - 0.5) * 2.0 * FILL_FLAT_DEPTH * radius
                };
                let z = z.min(ceiling);
                let mut best = (f64::INFINITY, 0);
                for (i, s) in clusters.iter().enumerate() {
                    let (ex, ey, ez) = (s.c[0] - x, s.c[1] - y, s.c[2] - z);
                    let d2 = ex * ex + ey * ey + ez * ez;
                    if d2 < best.0 {
                        best = (d2, i);
                    }
                }
                let near = clusters[best.1];
                self.add_cluster(near.limb, [x, y, z], shape);
                let mut new = self.clusters.pop().expect("a cluster");
                // A cluster's middle is beside the wood that carries it: a twig from there would
                // hang free of the tree.
                let from = if shape.twigs { near.at } else { near.c };
                self.bough(from, new.c, (TIP_RADIUS, TIP_RADIUS));
                new.at = new.c;
                clusters.push(new);
            }
        }
    }

    /// Fill the crown where it is open seen from above, join each limb's clusters, and emit them
    /// at levels 0 to 5, one shrunk mass per primary limb at levels 6 and 7, and one envelope at
    /// level 8 (R3).
    pub(super) fn finish_leafy_crown(
        &mut self,
        leaf: Material,
        shape: &CrownShape,
        axis: &[[f64; 3]],
    ) {
        let mut kept = std::mem::take(&mut self.clusters);
        // A tree whose branches carried no cluster (all cut short at the reach) still has one at
        // the top of its axis: a leafy tree is never bare.
        if kept.is_empty() {
            let r = shape.clump.0;
            kept.push(ClusterSite {
                limb: 0,
                c: axis[axis.len() - 1],
                r: [r, r, r * shape.flat],
                at: axis[axis.len() - 1],
            });
        }
        self.fill_crown(&mut kept, shape, axis);
        // The wind thins the windward side; what that parts, the twigs below join again.
        for s in &mut kept {
            let keeps = super::habit::thinned(self.blown, s.c);
            s.r = s.r.map(|r| r * keeps);
        }
        let mut twigs = Vec::new();
        join_clusters(&mut kept, &mut twigs);
        if shape.twigs {
            for (from, to) in twigs {
                self.bough(from, to, (TIP_RADIUS, TIP_RADIUS));
            }
        }
        for s in &kept {
            self.blob_band(s.c, s.r, leaf, Some(CLUSTER_LEVELS));
        }
        self.coarse_crown(&kept, leaf, shape.flat, shape.mass);
    }

    /// A crown's shapes at the coarse levels: one shrunk mass for the clusters of each limb at
    /// levels 6 and 7, and one envelope round them all at level 8 (R3). `flat` is the clusters'
    /// flatness and `mass` the masses' size against the usual rule.
    pub(super) fn coarse_crown(
        &mut self,
        kept: &[ClusterSite],
        leaf: Material,
        flat: f64,
        mass: f64,
    ) {
        let limbs = kept.iter().map(|s| s.limb).max().unwrap_or(0) + 1;
        let mut mass_claimed = false;
        for limb in 0..limbs {
            let (mut low, mut high, mut vol, mut count) =
                ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0, 0);
            for s in kept.iter().filter(|s| s.limb == limb) {
                count += 1;
                vol += s.r[0] * s.r[1] * s.r[2];
                for a in 0..3 {
                    low[a] = low[a].min(s.c[a] - s.r[a]);
                    high[a] = high[a].max(s.c[a] + s.r[a]);
                }
            }
            if count == 0 {
                continue;
            }
            let c = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
            let rb: [f64; 3] = std::array::from_fn(|a| (high[a] - low[a]) * 0.5);
            let boxv = rb[0] * rb[1] * rb[2];
            if boxv <= 1e-9 {
                continue;
            }
            let mass_flat = flat.min(MASS_FLAT);
            // A flat crown's masses fill more 3.2 m Voxels than its clusters did 1.6 m ones.
            let mass_target = if flat < 0.6 {
                MASS_TARGET * 0.65
            } else {
                MASS_TARGET
            };
            let mass_target = mass_target * holes::COARSE_SHARE * mass;
            let ratio = (vol * mass_target / (boxv * mass_flat)).clamp(0.0, 1.0);
            let s = cube_root(ratio);
            let mut r = [rb[0] * s, rb[1] * s, rb[2] * s * mass_flat];
            let cap = (SIDE_REACH / M) - 0.5;
            let side = (c[0] * c[0] + c[1] * c[1]).sqrt();
            let maxr = r[0].max(r[1]);
            if side + maxr > cap && maxr > 1e-6 {
                let f = ((cap - side) / maxr).clamp(0.05, 1.0);
                r = r.map(|v| v * f);
            }
            let levels = if mass_claimed {
                MASS_LEVELS
            } else {
                mass_claimed = true;
                (MASS_LEVELS.0 | CENTER_CLAIM, MASS_LEVELS.1)
            };
            self.blob_band(c, r, leaf, Some(levels));
        }
        let (mut low, mut high, mut vol) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0);
        for s in kept {
            vol += s.r[0] * s.r[1] * s.r[2];
            for a in 0..3 {
                low[a] = low[a].min(s.c[a] - s.r[a]);
                high[a] = high[a].max(s.c[a] + s.r[a]);
            }
        }
        let c = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
        let rb: [f64; 3] = std::array::from_fn(|a| (high[a] - low[a]) * 0.5);
        let boxv = rb[0] * rb[1] * rb[2];
        if boxv > 1e-9 {
            let ratio = (vol * ENVELOPE_TARGET * holes::COARSE_SHARE / (boxv * ENVELOPE_FLAT))
                .clamp(0.0, 1.0);
            let s = cube_root(ratio);
            let mut r = [rb[0] * s, rb[1] * s, rb[2] * s * ENVELOPE_FLAT];
            let cap = (SIDE_REACH / M) - 0.5;
            let side = (c[0] * c[0] + c[1] * c[1]).sqrt();
            let maxr = r[0].max(r[1]);
            if side + maxr > cap && maxr > 1e-6 {
                let f = ((cap - side) / maxr).clamp(0.05, 1.0);
                r = r.map(|v| v * f);
            }
            self.blob_band(
                c,
                r,
                leaf,
                Some((ENVELOPE_LEVEL | CENTER_CLAIM, ENVELOPE_LEVEL)),
            );
        }
    }
}

/// Join each limb's clusters into one leafy mass: along every edge of the shortest tree over
/// them that is longer than [`JOIN`] allows, more clusters (#403).
pub(super) fn join_clusters(
    clusters: &mut Vec<ClusterSite>,
    twigs: &mut Vec<([f64; 3], [f64; 3])>,
) {
    // The distance of two centres as a share of their radii, height counting for more since a
    // cluster is flatter than it is wide.
    let apart = |a: &ClusterSite, b: &ClusterSite| {
        let d = [a.c[0] - b.c[0], a.c[1] - b.c[1], (a.c[2] - b.c[2]) * 1.4];
        length(d) / (a.r[0] + b.r[0])
    };
    // Whether `apart` is over `share`, for certain: the squares of its two sides, with a margin
    // far above their rounding. It turns most pairs away without the square root and the
    // division; what it lets through takes the exact test, so the result is the same.
    let over = |a: &ClusterSite, b: &ClusterSite, share: f64| {
        let d = [a.c[0] - b.c[0], a.c[1] - b.c[1], (a.c[2] - b.c[2]) * 1.4];
        let r = share * (a.r[0] + b.r[0]);
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > r * r * 1.000_001
    };
    let limbs = clusters.iter().map(|s| s.limb + 1).max().unwrap_or(0);
    let mut more = Vec::new();
    for limb in 0..limbs {
        let ids: Vec<&ClusterSite> = clusters.iter().filter(|s| s.limb == limb).collect();
        let Some(first) = ids.first() else { continue };
        let mut best: Vec<(f64, usize)> = ids.iter().map(|s| (apart(s, first), 0)).collect();
        let mut done = vec![false; ids.len()];
        done[0] = true;
        for _ in 1..ids.len() {
            let mut next = (f64::INFINITY, 0);
            for (i, &(d, _)) in best.iter().enumerate() {
                if !done[i] && d < next.0 {
                    next = (d, i);
                }
            }
            let (share, i) = next;
            done[i] = true;
            let (a, b) = (ids[best[i].1], ids[i]);
            bridge(&mut more, twigs, a, b, share);
            for (j, s) in ids.iter().enumerate() {
                if done[j] || over(s, b, best[j].0) {
                    continue;
                }
                let d = apart(s, b);
                if d < best[j].0 {
                    best[j] = (d, i);
                }
            }
        }
    }
    clusters.append(&mut more);
    // A few clusters that still touch no other, such as a lone one of a limb or a pair hanging
    // far out, are joined to the nearest of the rest.
    let mut group: Vec<usize> = (0..clusters.len()).collect();
    for i in 0..clusters.len() {
        for j in 0..i {
            if group[i] != group[j]
                && !over(&clusters[i], &clusters[j], TOUCH)
                && apart(&clusters[i], &clusters[j]) < TOUCH
            {
                let (from, to) = (group[i], group[j]);
                group
                    .iter_mut()
                    .filter(|g| **g == from)
                    .for_each(|g| *g = to);
            }
        }
    }
    // The groups' sizes, counted once: no group changes below.
    let mut sizes = vec![0usize; group.len()];
    for &g in &group {
        sizes[g] += 1;
    }
    for (id, &members) in sizes.iter().enumerate() {
        if members == 0 || members > JOIN_LOOSE || members * 2 >= group.len() {
            continue;
        }
        let mut near = (f64::INFINITY, 0, 0);
        for i in (0..group.len()).filter(|&i| group[i] == id) {
            for j in (0..group.len()).filter(|&j| group[j] != id) {
                if over(&clusters[i], &clusters[j], near.0) {
                    continue;
                }
                let d = apart(&clusters[i], &clusters[j]);
                if d < near.0 {
                    near = (d, i, j);
                }
            }
        }
        if near.0.is_finite() {
            let (a, b) = (&clusters[near.2], &clusters[near.1]);
            bridge(&mut more, twigs, a, b, near.0);
        }
    }
    clusters.append(&mut more);
}

/// The clusters between `a` and `b`, which are `share` of their radii apart, of `b`'s limb, and
/// the twig through them from the wood of the one to that of the other.
pub(super) fn bridge(
    more: &mut Vec<ClusterSite>,
    twigs: &mut Vec<([f64; 3], [f64; 3])>,
    a: &ClusterSite,
    b: &ClusterSite,
    share: f64,
) {
    let n = ((share / JOIN) as usize).min(JOIN_MOST);
    let mut from = a.at;
    for k in 1..=n {
        let t = k as f64 / (n + 1) as f64;
        let c = std::array::from_fn(|x| a.c[x] + (b.c[x] - a.c[x]) * t);
        more.push(ClusterSite {
            limb: b.limb,
            c,
            r: std::array::from_fn(|x| (a.r[x] + (b.r[x] - a.r[x]) * t) * JOIN_SIZE),
            at: c,
        });
        twigs.push((from, c));
        from = c;
    }
    if n > 0 {
        twigs.push((from, b.at));
    }
}
