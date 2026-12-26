//! Strands of leaves: thin capsules in chains, as the willow's curtains hang (vines will hang
//! the same way) and the palm's fronds spread. A leaf capsule has no holes, so a chain of them is
//! one piece.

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
/// The levels at which the curtains are one solid skirt: their strands are too thin for them.
const SKIRT_LEVELS: (u8, u8) = (5, 7);

impl Builder<'_> {
    /// A capsule of leaves from `a` to `b`, `ra` and `rb` in radius, at `levels` or else at the
    /// levels that its width shows.
    pub(super) fn leaf_limb(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        leaf: Material,
        levels: Option<(u8, u8)>,
    ) {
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
            self.leaf_limb(p, q, radii, leaf, None);
            p = q;
        }
    }

    /// Curtains of strands, at most `longest` metres, from the finished crown's leaf clusters,
    /// and the skirt that they are at the coarse levels.
    pub(super) fn weeping(&mut self, longest: f64, radius: f64, foot: f64, leaf: Material) {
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
        let mut lowest = foot;
        for (c, r) in sites {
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
                self.leaf_limb(c, from, STRAND_RADII, leaf, None);
                self.hanging_strand(from, length, leaf);
                lowest = lowest.min(from[2] - length);
            }
        }
        let half = 0.5 * (foot - lowest);
        if half > 0.3 {
            self.blob_band(
                [0.0, 0.0, lowest + half],
                [radius * 0.8, radius * 0.8, half],
                leaf,
                Some(SKIRT_LEVELS),
            );
        }
    }
}
