//! The builder of a Plant's shapes: its parts, its branches and its randomness.

use super::habit::{Bend, UPRIGHT};
use super::*;

/// What was built of a tree: the numbers its constructor checks against the reach.
#[derive(Default)]
pub(super) struct Extents {
    pub(super) bound: f64,
    pub(super) low: f64,
    pub(super) high: f64,
    pub(super) side: f64,
}

/// A leaf cluster waiting to be emitted: its tree-local centre and radii in metres, and the
/// primary limb it belongs to (for the limb mass at coarse levels).
#[derive(Clone, Copy)]
pub(super) struct ClusterSite {
    pub(super) limb: usize,
    pub(super) c: [f64; 3],
    pub(super) r: [f64; 3],
    /// The end of the wood that carries it: a branch's tip, or a twig's end.
    pub(super) at: [f64; 3],
}

/// Builds a tree's shapes in the frame at its anchor, with local coordinates in metres (x ahead,
/// y across, z up).
pub(super) struct Builder<'a> {
    pub(super) frame: [[f64; 3]; 3],
    pub(super) wood: Vec<Prim>,
    pub(super) leaf: Vec<Prim>,
    pub(super) clusters: Vec<ClusterSite>,
    pub(super) dice: &'a mut Dice,
    /// A fast per-tree stream for the crown's geometry, seeded from the tree's [`Dice`] so the
    /// shape is deterministic and independent of the thread; the placement and the other kinds
    /// keep drawing from `Dice`.
    pub(super) rng: u64,
    pub(super) extents: Extents,
    /// How much the ground rises along the frame's ahead and across, a metre a metre (the clump
    /// of ground cover follows it; zero for a tree).
    pub(super) tilt: [f64; 2],
    /// What its place does to the whole of a species' tree (#526): every shape is put where this
    /// has it.
    pub(super) bend: Bend,
    /// The path of the species' trunk, upright: what the mangrove's roots leave from (#533).
    pub(super) trunk_line: [[f64; 3]; 5],
    /// The wind on the crown ([`Shaping::blown`](super::habit::Shaping)).
    pub(super) blown: [f64; 2],
    /// Whether the tree is a very old one (#525).
    pub(super) old: bool,
    /// Whether the crown's sunlit top is gold, as a larch's is; the others keep their own hue.
    pub(super) gilt: bool,
    /// How far out and up, in metres, the tree's own layer lets a shape go (#528).
    pub(super) side_cap: f64,
    pub(super) up_cap: f64,
}

/// A bent limb is cut where it would be this far, in metres, from its straight piece, and by
/// more for thick wood.
const OFF_LEAST: f64 = 0.04;

pub(super) fn length(l: [f64; 3]) -> f64 {
    distance(l)
}

impl<'a> Builder<'a> {
    pub(super) fn new(frame: [[f64; 3]; 3], dice: &'a mut Dice) -> Builder<'a> {
        Builder {
            frame,
            wood: Vec::new(),
            leaf: Vec::new(),
            clusters: Vec::new(),
            dice,
            rng: 0,
            extents: Extents::default(),
            tilt: [0.0; 2],
            bend: UPRIGHT,
            trunk_line: [[0.0; 3]; 5],
            blown: [0.0; 2],
            old: false,
            gilt: false,
            side_cap: SIDE_REACH / M,
            up_cap: UP_REACH / M,
        }
    }

    pub(super) fn track(&mut self, l: [f64; 3], rx: f64, rz: f64) {
        let side = (l[0] * l[0] + l[1] * l[1]).sqrt() * M + rx * M;
        let e = &mut self.extents;
        e.side = e.side.max(side);
        e.low = e.low.min(l[2] * M - rz * M);
        e.high = e.high.max(l[2] * M + rz * M);
        e.bound = e.bound.max(length(l.map(|c| c * M)) + rx.max(rz) * M);
    }

    /// A capsule from `a` to `b`, `ra` and `rb` in radius.
    pub(super) fn limb(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        material: Material,
    ) {
        self.limb_rooted(a, b, (ra, rb), material, false);
    }

    /// A branch of a crown. A coarser level draws it only while it is at least half a Voxel
    /// wide, not the 1/8 of other wood: wood wins over leaves, so a twig drawn a whole coarse
    /// Voxel wide would turn a far crown brown.
    pub(super) fn bough(&mut self, a: [f64; 3], b: [f64; 3], radii: (f64, f64)) {
        let first = self.wood.len();
        self.limb(a, b, radii, BARK);
        for prim in &mut self.wood[first..] {
            prim.width *= BOUGH_WIDTH;
        }
    }

    pub(super) fn limb_rooted(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        material: Material,
        rooted: bool,
    ) {
        if !self.bend.bends() {
            self.capsule(a, b, (ra, rb), material, rooted);
            return;
        }
        // Cut where the bend is not straight, so that what grows from a point of the limb is still
        // joined to it: at the knots that the limb crosses where the bent point is further from
        // the straight piece than the wood is thick, in the order it meets them.
        let rise = b[2] - a[2];
        let ends = [self.bend.point(a), self.bend.point(b)];
        let mut cuts = self.bend.knots().map(|z| {
            let t = (z - a[2]) / rise;
            if !(t > 0.02 && t < 0.98) {
                return 1.0;
            }
            let bent = self
                .bend
                .point(std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t));
            let off: [f64; 3] =
                std::array::from_fn(|k| bent[k] - ends[0][k] - (ends[1][k] - ends[0][k]) * t);
            let thick = ra + (rb - ra) * t;
            if length(off) > thick.max(OFF_LEAST) {
                t
            } else {
                1.0
            }
        });
        cuts.sort_by(f64::total_cmp);
        let mut from = (self.bend.point(a), ra);
        let mut done = 0.0;
        for t in cuts.into_iter().chain([1.0]) {
            if t <= done {
                continue;
            }
            let p: [f64; 3] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
            let r = ra + (rb - ra) * t;
            let to = (self.bend.point(p), r);
            self.capsule(
                from.0,
                to.0,
                (from.1, to.1),
                material,
                rooted && done == 0.0,
            );
            (from, done) = (to, t);
        }
    }

    fn capsule(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        material: Material,
        rooted: bool,
    ) {
        self.track(a, ra, ra);
        self.track(b, rb, rb);
        let (a, b) = (a.map(|c| c * M), b.map(|c| c * M));
        let ab: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        self.wood.push(Prim::new(
            Shape::Limb {
                a: as_f32(a),
                ab: as_f32(ab),
                ra: (ra * M) as f32,
                rb: (rb * M) as f32,
                rooted,
            },
            material,
            false,
            (ra + rb) * M,
        ));
    }

    /// A broken piece of a fallen giant (#528) from `a` to `b`, `radii` thick at them: a
    /// [`Shape::Snapped`].
    pub(super) fn snapped(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        radii: (f64, f64),
        material: Material,
    ) {
        self.capsule(a, b, radii, material, false);
        let prim = self.wood.last_mut().expect("the piece");
        if let Shape::Limb { a, ab, ra, rb, .. } = prim.shape {
            prim.shape = Shape::Snapped { a, ab, ra, rb };
        }
        prim.trunk = true;
    }

    /// A clump of leaves: an ellipsoid with the radii `r` (x, y, z) at `c`.
    pub(super) fn blob(&mut self, c: [f64; 3], r: [f64; 3], material: Material) {
        self.blob_band(c, r, material, None);
    }

    /// A leaf ellipsoid with an explicit band of levels.
    pub(super) fn blob_band(
        &mut self,
        c: [f64; 3],
        r: [f64; 3],
        material: Material,
        levels: Option<(u8, u8)>,
    ) {
        let c = self.bend.point(c);
        // A blob of the coarse levels stands for a part of the crown, so it is as flat as a mat at
        // the tree line: its size is not bent with its place.
        let r = if levels.is_some_and(|(lo, _)| lo & !CENTER_CLAIM >= 5) {
            [r[0], r[1], r[2] * self.bend.squash]
        } else {
            r
        };
        // A clump that the bend has put at the edge is no wider than the room left there: a
        // giant's are larger than the edge room that the bend keeps (#528).
        let room = (self.side_cap - (c[0] * c[0] + c[1] * c[1]).sqrt()).max(0.5);
        let r = [r[0].min(room), r[1].min(room), r[2]];
        self.track(c, r[0].max(r[1]), r[2]);
        let mut prim = Prim::new(
            Shape::Blob {
                c: as_f32(c.map(|v| v * M)),
                r: as_f32(r.map(|v| v * M)),
            },
            material,
            true,
            2.0 * M * middle(r),
        );
        if let Some(levels) = levels {
            prim = prim.banded(levels);
        }
        self.leaf.push(prim);
    }

    /// A random direction along the ground, in the frame's x and y.
    pub(super) fn heading(&mut self) -> [f64; 2] {
        let (x, y) = (
            self.dice.between((-1.0, 1.0)),
            self.dice.between((-1.0, 1.0)),
        );
        let n = (x * x + y * y).sqrt();
        if n < 1e-6 { [1.0, 0.0] } else { [x / n, y / n] }
    }
}

/// How far down the base of a trunk goes: it is joined to the ground, in metres.
pub(super) const EMBED: f64 = 0.3;

/// The point of the trunk's bent path at height `z` (the path's heights rise).
pub(super) fn point_at_height(path: &[[f64; 3]], z: f64) -> [f64; 3] {
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if z <= b[2] {
            let t = ((z - a[2]) / (b[2] - a[2])).clamp(0.0, 1.0);
            return plus(a, minus(b, a), t);
        }
    }
    *path.last().expect("a path")
}

/// The radius of a trunk at height `z`: tapering from `trunk` at the base to 0.28 of it at the top.
pub(super) fn trunk_radius(trunk: f64, height: f64, z: f64) -> f64 {
    let t = (z / height).clamp(0.0, 0.98);
    (trunk * (1.0 - 0.72 * t)).max(0.04)
}

pub(super) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn scaled(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|c| c * s)
}

pub(super) fn add3(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0] + c[0], a[1] + b[1] + c[1], a[2] + b[2] + c[2]]
}

pub(super) fn unit3(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    unit(v).unwrap_or(fallback)
}

pub(super) fn turn_pair(roll: [f64; 2], pair: [f64; 2]) -> [f64; 2] {
    [
        roll[0] * pair[0] - roll[1] * pair[1],
        roll[0] * pair[1] + roll[1] * pair[0],
    ]
}

/// Which way a branch turns at its joints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tropism {
    Up,
    Down,
}

/// A branch's grown polyline (at most four segments): its points, each segment's direction and
/// its radius at each point, all in tree-local metres. Fixed-size, so growing a tree allocates
/// nothing for its branches.
#[derive(Clone, Copy)]
pub(super) struct Path {
    pub(super) points: [[f64; 3]; 5],
    pub(super) dirs: [[f64; 3]; 4],
    pub(super) radii: [f64; 5],
    pub(super) len: usize,
    pub(super) grown: f64,
}

impl Path {
    pub(super) fn new(start: [f64; 3], r0: f64) -> Path {
        Path {
            points: [start; 5],
            dirs: [[0.0, 0.0, 1.0]; 4],
            radii: [r0; 5],
            len: 1,
            grown: 0.0,
        }
    }

    pub(super) fn push(&mut self, point: [f64; 3], dir: [f64; 3], r: f64, len: f64) {
        let i = self.len;
        if i < self.points.len() {
            self.points[i] = point;
            self.radii[i] = r;
            if i > 0 && i - 1 < self.dirs.len() {
                self.dirs[i - 1] = dir;
            }
            self.len += 1;
            self.grown += len;
        }
    }

    /// The point, direction and radius at `t` of its length (0 to 1).
    pub(super) fn at(&self, t: f64) -> ([f64; 3], [f64; 3], f64) {
        let n = self.len.saturating_sub(1);
        if n == 0 {
            return (self.points[0], [0.0, 0.0, 1.0], self.radii[0]);
        }
        let f = t.clamp(0.0, 1.0) * n as f64;
        let i = (f.floor() as usize).min(n - 1);
        let u = f - i as f64;
        let (a, b) = (self.points[i], self.points[i + 1]);
        let p = plus(a, minus(b, a), u);
        let r = self.radii[i] + (self.radii[i + 1] - self.radii[i]) * u;
        (p, self.dirs[i], r)
    }
}

impl Builder<'_> {
    /// Seed the crown's stream from the tree's dice (two draws, in a fixed order).
    pub(super) fn seed_crown(&mut self) {
        let a = self.dice.next().to_bits();
        let b = self.dice.next().to_bits();
        self.rng = (a ^ b.rotate_left(17)) | 1;
    }

    /// The next 64 bits of the crown's stream: xorshift64* (deterministic, seeded from the
    /// tree's dice, and much cheaper than hashing a coordinate for every draw).
    pub(super) fn rnd_u64(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// The next value of the crown's stream, in [0, 1): exact 53 bits.
    pub(super) fn rnd(&mut self) -> f64 {
        (self.rnd_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    pub(super) fn rnd_between(&mut self, (lo, hi): (f64, f64)) -> f64 {
        lo + (hi - lo) * self.rnd()
    }

    pub(super) fn rnd_count(&mut self, (lo, hi): (u64, u64)) -> u64 {
        (lo + (self.rnd() * (hi - lo + 1) as f64) as u64).min(hi)
    }

    pub(super) fn crown_heading(&mut self) -> [f64; 2] {
        let (x, y) = (self.rnd_between((-1.0, 1.0)), self.rnd_between((-1.0, 1.0)));
        let n = (x * x + y * y).sqrt();
        if n < 1e-6 { [1.0, 0.0] } else { [x / n, y / n] }
    }

    /// Turn a roll by the golden angle and a jitter of up to plus or minus 25 degrees, both steps
    /// by a constant or rational pair (no trig).
    pub(super) fn golden_step(&mut self, roll: &mut [f64; 2]) {
        *roll = turn_pair(*roll, GOLDEN);
        let t = self.rnd_between((-TAN_12_5, TAN_12_5));
        let d = 1.0 + t * t;
        *roll = turn_pair(*roll, [(1.0 - t * t) / d, 2.0 * t / d]);
    }

    /// Turn `dir` away by an angle whose half-tangent is drawn from `band`, in the direction of
    /// `roll` around `dir`.
    pub(super) fn turn_dir(&mut self, dir: [f64; 3], roll: [f64; 2], band: (f64, f64)) -> [f64; 3] {
        let t = self.rnd_between(band);
        let d = 1.0 + t * t;
        let (cos, sin) = ((1.0 - t * t) / d, 2.0 * t / d);
        let [ahead, aside, _] = self.frame;
        let reference = if dot(dir, ahead).abs() < 0.85 {
            ahead
        } else {
            aside
        };
        let u = unit3(minus(reference, scaled(dir, dot(reference, dir))), aside);
        let v = cross(dir, u);
        let w = add3(scaled(u, roll[0]), scaled(v, roll[1]), [0.0; 3]);
        // dir, u and v are orthonormal and roll and (cos, sin) are unit, so the result is unit.
        add3(scaled(dir, cos), scaled(w, sin), [0.0; 3])
    }

    /// Make a branch from `start` in `dir` of `length` metres and radius `r0` metres, with
    /// `segments` capsules, a tropism at each joint and jitter, shortening only at the side or
    /// height limit. `order`: 2 limb, 1 branch, 0 twig; each ends in a leaf cluster.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn grow_branch(
        &mut self,
        start: [f64; 3],
        dir: [f64; 3],
        length: f64,
        r0: f64,
        order: u8,
        tropism: Tropism,
        straightness: f64,
        limb: usize,
        side_limit: f64,
        up_limit: f64,
        shape: &CrownShape,
    ) {
        let segments: usize = match order {
            2 => 4,
            1 => 3,
            _ => 2,
        };
        let step = length / f64::from(segments as u32);
        let mut path = Path::new(start, r0);
        let mut p = start;
        let mut r = r0;
        let mut d = unit3(dir, [0.0, 0.0, 1.0]);
        let mut side_from = (p[0] * p[0] + p[1] * p[1]).sqrt();
        for i in 0..segments {
            let mut f: f64 = 1.0;
            let p2 = plus(p, d, step);
            let side_to = (p2[0] * p2[0] + p2[1] * p2[1]).sqrt();
            if side_to > side_limit && side_to > side_from {
                f = f.min(((side_limit - side_from) / (side_to - side_from)).clamp(0.0, 1.0));
            }
            if p2[2] > up_limit && d[2] > 0.0 {
                f = f.min(((up_limit - p[2]) / (d[2] * step)).clamp(0.0, 1.0));
            }
            if f <= 1e-4 {
                break;
            }
            let len = step * f;
            let p2 = plus(p, d, len);
            let taper = self.rnd_between((0.10, 0.15));
            let r2 = (r * (1.0 - taper)).max(TIP_RADIUS);
            self.bough(p, p2, (r, r2));
            path.push(p2, d, r2, len);
            p = p2;
            r = r2;
            side_from = side_to;
            if f < 1.0 {
                break;
            }
            if i + 1 < segments {
                let frac = (i + 1) as f64 / segments as f64;
                let a = self.rnd_u64();
                let f = |shift: u32| ((a >> shift) & 0xfff) as f64 * (1.0 / 4095.0);
                let k = match tropism {
                    Tropism::Up => TROPISM_UP.0 + (TROPISM_UP.1 - TROPISM_UP.0) * f(0),
                    Tropism::Down => {
                        -(TROPISM_DOWN.0 + (TROPISM_DOWN.1 - TROPISM_DOWN.0) * f(0)) * frac
                    }
                } * straightness;
                let jitter = [
                    (-JOINT_JITTER + 2.0 * JOINT_JITTER * f(12)),
                    (-JOINT_JITTER + 2.0 * JOINT_JITTER * f(24)),
                    (-JOINT_JITTER + 2.0 * JOINT_JITTER * f(36)),
                ];
                d = unit3(add3(d, jitter, [0.0, 0.0, k]), d);
            }
        }
        // Leaf clusters at the tip of every limb, branch and twig, so that no end is bare.
        let (end, _, _) = path.at(1.0);
        self.add_cluster(limb, end, shape);
        if order > 0 && path.grown > 0.05 {
            let n = if self.rnd() < 0.45 {
                shape.children.1
            } else {
                shape.children.0
            };
            let mut roll = self.crown_heading();
            for k in 0..n {
                if k > 0 {
                    self.golden_step(&mut roll);
                }
                let t = 0.35
                    + 0.60
                        * ((k as f64 + self.rnd_between((0.0, 0.65))) / n as f64).clamp(0.0, 1.0);
                let (at, pdir, pr) = path.at(t);
                let band = if k == 0 { TURN_DOMINANT } else { TURN_LATERAL };
                let child_dir = self.turn_dir(pdir, roll, band);
                let child_len = path.grown * {
                    let u = self.rnd();
                    let u2 = u * u;
                    shape.order_len.1 - (shape.order_len.1 - shape.order_len.0) * u2 * u2
                };
                let share = if k == 0 {
                    DOMINANT_SHARE
                } else {
                    OTHER_SHARE / (n - 1) as f64
                };
                let child_r = (pr * share.sqrt()).max(TIP_RADIUS);
                let child_tropism = if k == 0 { Tropism::Up } else { Tropism::Down };
                self.grow_branch(
                    at,
                    child_dir,
                    child_len,
                    child_r,
                    order - 1,
                    child_tropism,
                    straightness,
                    limb,
                    side_limit,
                    up_limit,
                    shape,
                );
            }
        }
    }

    /// A leaf cluster's radii and centre: smaller and flattened, jittered, lifted a little.
    pub(super) fn add_cluster(&mut self, limb: usize, c: [f64; 3], shape: &CrownShape) {
        let (r, offset) = {
            let a = self.rnd_u64();
            let b = self.rnd_u64();
            let f = |bits: u64, shift: u32| ((bits >> shift) & 0xfff) as f64 * (1.0 / 4095.0);
            let base = shape.clump.1;
            let s = CLUSTER_VARY.0 + (CLUSTER_VARY.1 - CLUSTER_VARY.0) * f(a, 0);
            let size = base * s * CLUSTER_SIZE;
            let radii = [
                size * (0.99 + 0.15 * f(a, 24)),
                size * (0.99 + 0.15 * f(a, 36)),
                size * shape.flat * CLUSTER_SQUASH * (0.85 + 0.25 * f(a, 48)),
            ];
            let off = [
                (-0.18 + 0.36 * f(b, 0)) * base,
                (-0.18 + 0.36 * f(b, 12)) * base,
                (-0.12 + 0.24 * f(b, 24)) * base * shape.flat,
            ];
            (radii, off)
        };
        let at = c;
        let c = [
            c[0] + offset[0],
            c[1] + offset[1],
            c[2] + offset[2] + 0.2 * r[2],
        ];
        self.clusters.push(ClusterSite { limb, c, r, at });
    }

    /// The trunk's S-curved path from the ground (embedded) to `top_z`, ending at `end_xy`.
    pub(super) fn trunk_path(
        &mut self,
        height: f64,
        (top_z, end_xy): (f64, [f64; 2]),
        segments: usize,
    ) -> [[f64; 3]; 5] {
        let (d1, d2, a, b) = {
            let d = &mut *self;
            let d1 = [d.rnd_between((-1.0, 1.0)), d.rnd_between((-1.0, 1.0))];
            let n = (d1[0] * d1[0] + d1[1] * d1[1]).sqrt().max(1e-6);
            let d1 = [d1[0] / n, d1[1] / n];
            let d2 = [d.rnd_between((-1.0, 1.0)), d.rnd_between((-1.0, 1.0))];
            let n = (d2[0] * d2[0] + d2[1] * d2[1]).sqrt().max(1e-6);
            let d2 = [d2[0] / n, d2[1] / n];
            (
                d1,
                d2,
                d.rnd_between((0.02, 0.06)) * height,
                d.rnd_between((0.02, 0.06)) * height,
            )
        };
        let c1 = [d1[0] * a, d1[1] * a];
        let c2 = [end_xy[0] - d2[0] * b, end_xy[1] - d2[1] * b];
        let mut points = [[0.0; 3]; 5];
        for (i, point) in points.iter_mut().enumerate().take(segments.min(4) + 1) {
            let t = i as f64 / segments as f64;
            let mt = 1.0 - t;
            let w1 = 3.0 * mt * mt * t;
            let w2 = 3.0 * mt * t * t;
            let w3 = t * t * t;
            *point = [
                w1 * c1[0] + w2 * c2[0] + w3 * end_xy[0],
                w1 * c1[1] + w2 * c2[1] + w3 * end_xy[1],
                -EMBED + (top_z + EMBED) * t,
            ];
        }
        points
    }

    /// Add the trunk's capsules along `path`, tapering from `trunk` at the foot.
    pub(super) fn trunk_capsules(&mut self, path: &[[f64; 3]], trunk: f64, height: f64) {
        for (i, pair) in path.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let (ra, rb) = (
                trunk_radius(trunk, height, a[2]),
                trunk_radius(trunk, height, b[2]),
            );
            if i == 0 {
                self.limb_rooted(a, b, (ra, rb), BARK, true);
            } else {
                self.limb(a, b, (ra, rb), BARK);
            }
            if a[2] > TRUNK_HIDDEN_FROM * height {
                self.wood.last_mut().expect("the trunk").width *= BOUGH_WIDTH;
            }
        }
    }
}

/// How far a giant's buttresses go down below its foot, in Voxels (#528).
const GIANT_FIN_DIP: f64 = 40.0;

/// How big a jungle tree's buttresses are (#525): the prototype's B, C and A.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Buttress {
    /// Thick and rounded, on a small tree.
    Small,
    /// Thin walls that wave.
    Tree,
    /// Tall straight planks.
    Giant,
    /// The planks of an emergent jungle giant (#528), metres long and high.
    Emergent,
    /// A redwood giant's (#528): thin blades from its foot.
    Redwood,
}

/// Leaves in the sun at the top of a crown: the same hue, a shade lighter.
pub(super) fn sunlit(leaf: Material) -> Material {
    match leaf {
        LEAVES => bark::LIGHT_LEAVES,
        DEEP_LEAVES => bark::LIGHT_DEEP,
        BRIGHT_LEAVES => bark::LIGHT_BRIGHT,
        JUNGLE_LEAVES => bark::LIGHT_JUNGLE,
        SAVANNA_LEAVES => bark::LIGHT_SAVANNA,
        species::PALE_LEAVES => bark::LIGHT_PALE,
        species::WILLOW_LEAVES => bark::LIGHT_WILLOW,
        species::POPLAR_LEAVES => bark::LIGHT_POPLAR,
        species::SWAMP_CYPRESS_NEEDLES => bark::LIGHT_SWAMP_CYPRESS,
        species::PALM_FRONDS => bark::LIGHT_PALM,
        species::CYPRESS_NEEDLES => bark::LIGHT_CYPRESS,
        species::BAOBAB_LEAVES => bark::LIGHT_BAOBAB,
        bark::OAK_LEAVES => bark::LIGHT_OAK,
        bark::MAPLE_LEAVES => bark::LIGHT_MAPLE,
        bark::DEEP_MAPLE => bark::MAPLE_LEAVES,
        bark::BEECH_LEAVES => bark::LIGHT_BEECH,
        bark::DEEP_BEECH => bark::BEECH_LEAVES,
        CONIFER_NEEDLES => bark::LIGHT_NEEDLES,
        BLUE_NEEDLES => bark::LIGHT_BLUE_NEEDLES,
        species::FIR_NEEDLES => bark::LIGHT_FIR_NEEDLES,
        other => other,
    }
}

/// Leaves low in a crown or deep inside it, out of the sun. An oak's are dark already.
fn shaded(leaf: Material) -> Material {
    match leaf {
        bark::MAPLE_LEAVES => bark::DEEP_MAPLE,
        bark::BEECH_LEAVES => bark::DEEP_BEECH,
        LEAVES | BRIGHT_LEAVES | JUNGLE_LEAVES => DEEP_LEAVES,
        species::PALE_LEAVES | SAVANNA_LEAVES => LEAVES,
        species::WILLOW_LEAVES | species::BAOBAB_LEAVES => LEAVES,
        species::POPLAR_LEAVES => DEEP_LEAVES,
        DRY_LEAVES => bark::OLIVE_LEAVES,
        CONIFER_NEEDLES | BLUE_NEEDLES | species::FIR_NEEDLES => bark::DEEP_NEEDLES,
        other => other,
    }
}

impl Builder<'_> {
    /// Paints the wood that has the bark `from` with `to`.
    pub(super) fn rebark(&mut self, from: Material, to: Material) {
        for prim in self.wood.iter_mut().filter(|p| p.material == from) {
            prim.material = to;
        }
    }

    /// Shades the leaf clusters by where they are in the crown (#525, the prototype's C): a
    /// lighter sunlit top (gold for a gilt tree) and deep leaves low and inside. The coarse
    /// masses keep the tree's own shade.
    pub(super) fn shade_crown(&mut self) {
        let clusters = |p: &Prim| match p.shape {
            Shape::Blob { c, .. } if p.lo == CLUSTER_LEVELS.0 => Some(c.map(f64::from)),
            _ => None,
        };
        let (mut low, mut high, mut sum, mut n) = (f64::MAX, f64::MIN, [0.0; 2], 0.0);
        for c in self.leaf.iter().filter_map(clusters) {
            low = low.min(c[2]);
            high = high.max(c[2]);
            sum = [sum[0] + c[0], sum[1] + c[1]];
            n += 1.0;
        }
        if n < 1.0 || high <= low {
            return;
        }
        let axis = [sum[0] / n, sum[1] / n];
        let away = |c: [f64; 3]| {
            let d = [c[0] - axis[0], c[1] - axis[1]];
            (d[0] * d[0] + d[1] * d[1]).sqrt()
        };
        let wide = (self.leaf.iter().filter_map(clusters))
            .map(away)
            .fold(1e-6, f64::max);
        for k in 0..self.leaf.len() {
            let Some(c) = clusters(&self.leaf[k]) else {
                continue;
            };
            let up = (c[2] - low) / (high - low);
            let out = away(c) / wide;
            let leaf = self.leaf[k].material;
            // The top, and the rim of the upper half, are in the sun; the foot and the middle
            // are not.
            let sun = up > 0.68 || (up > 0.5 && out > 0.75);
            self.leaf[k].material = if sun && self.gilt {
                bark::GOLD_LEAVES
            } else if sun {
                sunlit(leaf)
            } else if up < 0.28 || (out < 0.45 && up < 0.6) {
                shaded(leaf)
            } else {
                leaf
            };
        }
    }

    /// The buttresses of a jungle tree with a trunk `r` metres in radius: walls from the trunk
    /// that fall to the ground.
    pub(super) fn buttresses(&mut self, size: Buttress, r: f64) {
        // How many, how far past the trunk and how high, the half thickness and how far each
        // snakes to the side, in Voxels.
        let (n, long, high, half, wave) = match size {
            Buttress::Small => (7, 19.0, 17.0, 1.7, 0.0),
            Buttress::Tree => (5, 36.0, 28.0, 0.9, 2.6),
            Buttress::Giant => (4, 30.0, 40.0, 0.9, 0.0),
            Buttress::Emergent => (5, 70.0, 100.0, 1.6, 3.0),
            Buttress::Redwood => (7, 80.0, 110.0, 2.2, 3.0),
        };
        // A giant's blades fall from its bark, not from its axis, and go down into a slope.
        let (start, dip) = match size {
            Buttress::Emergent | Buttress::Redwood => (r * M * 0.8, GIANT_FIN_DIP),
            _ => (0.0, 0.0),
        };
        let mut heading = self.crown_heading();
        for _ in 0..n {
            self.golden_step(&mut heading);
            let length = r * M + long * self.rnd_between((0.8, 1.2));
            let height = high * self.rnd_between((0.8, 1.2));
            let end = [
                heading[0] * length / M,
                heading[1] * length / M,
                -EMBED - dip / M,
            ];
            self.track(end, (wave + half) / M, 0.0);
            self.track([0.0, 0.0, height / M], half / M, 0.0);
            if start > 0.0 {
                // Where a giant's blade begins to fall, as high as at the trunk.
                let shoulder = [heading[0] * start, heading[1] * start, height];
                self.track(shoulder.map(|c| c / M), (wave + half) / M, 0.0);
            }
            let mut prim = Prim::new(
                Shape::Fin {
                    dir: [heading[0] as f32, heading[1] as f32],
                    length: length as f32,
                    height: (height + EMBED * M) as f32,
                    half: half as f32,
                    wave: wave as f32,
                    start: start as f32,
                    dip: dip as f32,
                },
                BARK,
                false,
                2.0 * half,
            );
            prim.trunk = true;
            self.wood.push(prim);
        }
    }
}
