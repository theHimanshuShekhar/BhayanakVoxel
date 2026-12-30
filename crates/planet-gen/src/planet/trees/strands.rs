//! Strands of leaves: thin capsules in chains, as the willow's curtains hang (vines will hang
//! the same way) and the palm's fronds spread. A leaf capsule has no holes, so a chain of them is
//! one piece.

use super::habit::UPRIGHT;
use super::*;

/// A hanging strand's segments are about this long, in metres.
const SEGMENT: f64 = 0.9;
/// How far a joint of a hanging strand sways from the line down, in metres.
const SWAY: f64 = 0.1;
/// A hanging strand's radius at one end of a segment and the other, in metres: never under 0.87
/// of a level-0 Voxel, so the strand is one piece.
const STRAND_RADII: (f64, f64) = (0.07, 0.05);
/// The most strands that hang from one cluster.
const STRANDS: u64 = 3;
/// The range of the height that a willow's strands stop at, in metres over the ground.
const FLOOR: (f64, f64) = (0.6, 2.6);
/// The levels that draw each strand. Above them a strand thinner than the Voxel would be drawn a
/// whole Voxel thick, so each clump's strands are one thin curtain.
const STRAND_LEVELS: (u8, u8) = (0, 2);
const CURTAIN_LEVELS: (u8, u8) = (3, 5);
/// The leaf volume of a curtain against its strands': more than theirs, so that it still hides
/// the sky behind it.
const CURTAIN_FILL: f64 = 3.0;

impl Builder<'_> {
    /// A capsule of leaves from `a` to `b`, `ra` and `rb` in radius, at `levels` or else at the
    /// levels that its width shows. It goes where the tree's place bends it, as the wood does.
    pub(super) fn leaf_limb(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        leaf: Material,
        levels: Option<(u8, u8)>,
    ) {
        let (a, b) = (self.bend.point(a), self.bend.point(b));
        self.track(a, ra, ra);
        self.track(b, rb, rb);
        let (a, b) = (a.map(|c| c * M), b.map(|c| c * M));
        let ab: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        let mut prim = Prim::new(
            Shape::Limb {
                a: as_f32(a),
                ab: as_f32(ab),
                ra: (ra * M) as f32,
                rb: (rb * M) as f32,
                rooted: false,
            },
            leaf,
            true,
            (ra + rb) * M,
        );
        if let Some(levels) = levels {
            prim = prim.banded(levels);
        }
        self.leaf.push(prim);
    }

    /// A strand of leaves hanging `length` metres from `from`: one chain that sways a little on
    /// its way down.
    pub(super) fn hanging_strand(&mut self, from: [f64; 3], length: f64, leaf: Material) {
        let steps = (length / SEGMENT) as usize + 1;
        let drop = length / steps as f64;
        let mut p = from;
        for i in 0..steps {
            let q = [
                p[0] + self.rnd_between((-SWAY, SWAY)),
                p[1] + self.rnd_between((-SWAY, SWAY)),
                p[2] - drop,
            ];
            let radii = if i % 2 == 0 {
                STRAND_RADII
            } else {
                (STRAND_RADII.1, STRAND_RADII.0)
            };
            self.leaf_limb(p, q, radii, leaf, Some(STRAND_LEVELS));
            p = q;
        }
    }

    /// Curtains of strands, at most `longest` metres, from the finished crown's leaf clusters,
    /// and the thin curtains that they are at the coarse levels.
    pub(super) fn weeping(&mut self, longest: f64, leaf: Material) {
        let sites: Vec<([f64; 3], [f64; 3])> = (self.leaf.iter())
            .filter(|p| (p.lo, p.hi) == CLUSTER_LEVELS)
            .filter_map(|p| match p.shape {
                Shape::Blob { c, r } => {
                    let metres = |v: [f32; 3]| v.map(|v| f64::from(v) / M);
                    Some((metres(c), metres(r)))
                }
                _ => None,
            })
            .collect();
        // The clumps are where the place has them, and the strands hang straight down from them.
        let bend = std::mem::replace(&mut self.bend, UPRIGHT);
        for (c, r) in sites {
            // The length of this clump's strands, all of them and the longest.
            let (mut all, mut deepest) = (0.0, 0.0f64);
            for _ in 0..self.rnd_count((0, STRANDS)) {
                let dir = self.crown_heading();
                let out = self.rnd_between((0.5, 1.0));
                let from = [c[0] + dir[0] * r[0] * out, c[1] + dir[1] * r[1] * out, c[2]];
                let floor = self.rnd_between(FLOOR);
                let length = (longest * self.rnd_between((0.45, 1.0))).min(from[2] - floor);
                if length < 0.5 {
                    continue;
                }
                // Out from the cluster's heart, which has no holes, to where it falls.
                self.leaf_limb(c, from, STRAND_RADII, leaf, Some(STRAND_LEVELS));
                self.hanging_strand(from, length, leaf);
                all += length;
                deepest = deepest.max(length);
            }
            if deepest > 0.0 {
                let half = 0.5 * deepest;
                let strand = 0.5 * (STRAND_RADII.0 + STRAND_RADII.1);
                // A cylinder of the strands' volume, then the ellipsoid of the same volume.
                let wide = (CURTAIN_FILL * strand * strand * all * 0.75 / half).sqrt();
                self.blob_band(
                    [c[0], c[1], c[2] - half],
                    [wide, wide, half],
                    leaf,
                    Some(CURTAIN_LEVELS),
                );
            }
        }
        self.bend = bend;
    }
}
