//! What a trunk stands on where it is not the plain flare of `species`: the swamp cypress's
//! fluted foot and knees, and the baobab's bottle (the jungle tree's buttress planks are
//! `build`'s).

use super::*;

/// The thickest a flute round a bottle's foot is, in metres: its end stays inside
/// [`DOWN_REACH`] from the ground.
const FLUTE_RADIUS: f64 = 1.4;
/// Twelve even headings, written out: the generator uses no trigonometry.
const TWELVE: [[f64; 2]; 12] = [
    [1.0, 0.0],
    [0.866, 0.5],
    [0.5, 0.866],
    [0.0, 1.0],
    [-0.5, 0.866],
    [-0.866, 0.5],
    [-1.0, 0.0],
    [-0.866, -0.5],
    [-0.5, -0.866],
    [0.0, -1.0],
    [0.5, -0.866],
    [0.866, -0.5],
];

/// The stilt roots of a grown mangrove and of a young one, how high up the trunk they leave it
/// (metres), how far under its foot they end, and the thinnest they are (a Voxel is 5 cm).
const STILTS: usize = 11;
const STILTS_YOUNG: usize = 5;
const STILT_HIGH: f64 = 2.6;
const STILT_HIGH_YOUNG: f64 = 0.9;
const STILT_DEPTH: f64 = 1.0;
const STILT_THINNEST: f64 = 0.07;
/// Where on the trunk a stilt leaves it, as shares of the height about which they do.
const STILT_LEAST: f64 = 0.6;
const STILT_MOST: f64 = 1.4;

/// A baobab trunk's radius at its foot, at 0.18, 0.55 and 0.82 of its top and at the top, as
/// shares of the trunk's: a gentle taper, not a belly and a neck.
const BOTTLE_RINGS: [f64; 5] = [1.05, 1.0, 0.86, 0.74, 0.6];
/// The same for a very old one, which swells above its foot; an old one is in between
/// ([`Grown::elder`]).
const ANCIENT_RINGS: [f64; 5] = [1.03, 1.04, 0.92, 0.73, 0.52];
impl Builder<'_> {
    /// A limb of the foot: part of the trunk.
    fn foot_limb(&mut self, a: [f64; 3], b: [f64; 3], radii: (f64, f64)) {
        let first = self.wood.len();
        self.limb(a, b, radii, BARK);
        self.wood[first..].iter_mut().for_each(|p| p.trunk = true);
    }

    /// A swollen, fluted foot, and knees round it that stand on roots from it.
    pub(super) fn knees(&mut self, g: &Grown) {
        let r = g.trunk_r;
        let mut heading = self.crown_heading();
        for _ in 0..8 {
            self.golden_step(&mut heading);
            self.foot_limb(
                [heading[0] * r * 1.5, heading[1] * r * 1.5, -0.2],
                [0.0, 0.0, r * 4.5],
                (r * 0.4, r * 0.45),
            );
        }
        let knees = if g.age == Age::Old { 26 } else { 16 };
        for _ in 0..knees {
            self.golden_step(&mut heading);
            let out = r * self.rnd_between((2.4, 6.0));
            let tall = self.rnd_between((0.25, 1.1));
            let p = [heading[0] * out, heading[1] * out, -0.05];
            let root = [heading[0] * r, heading[1] * r, -0.05];
            self.foot_limb(root, p, (0.12, 0.12));
            self.foot_limb(p, [p[0], p[1], tall], (0.2, 0.07));
        }
    }

    /// The mangrove's stilt roots: from about 2.5 m up the trunk they arch out and down into
    /// the bed. They go a metre under the trunk's foot, where a bed that falls away still takes
    /// them; a young one has a few low ones.
    pub(super) fn stilts(&mut self, g: &Grown) {
        let path = self.trunk_line;
        let young = g.age == Age::Young;
        let n = if young { STILTS_YOUNG } else { STILTS };
        let high = if young {
            (0.3 * g.height).min(STILT_HIGH_YOUNG)
        } else {
            STILT_HIGH
        };
        // A tree that its place stunts has a short trunk, which every root still leaves.
        let high = high.min(path[4][2] / STILT_MOST);
        let r = g.trunk_r;
        let mut heading = self.crown_heading();
        for _ in 0..n {
            self.golden_step(&mut heading);
            let out = high * self.rnd_between((0.7, 1.35));
            let from = high * self.rnd_between((STILT_LEAST, STILT_MOST));
            // The point of the trunk at `from`.
            let [a, b] = path
                .windows(2)
                .map(|w| [w[0], w[1]])
                .find(|w| w[1][2] >= from)
                .unwrap_or([path[3], path[4]]);
            let t = ((from - a[2]) / (b[2] - a[2])).clamp(0.0, 1.0);
            let start: [f64; 3] = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t);
            let at =
                |far: f64, z: f64| [start[0] + heading[0] * far, start[1] + heading[1] * far, z];
            let knee = at(out * 0.7, from * 0.72);
            let foot = at(out * 1.08, -STILT_DEPTH);
            let radius = |share: f64| (r * share).max(STILT_THINNEST);
            self.foot_limb(start, knee, (radius(0.42), radius(0.34)));
            self.foot_limb(knee, foot, (radius(0.34), radius(0.26)));
        }
    }

    /// The baobab's trunk: a thick bole that tapers gently to where its limbs leave, and its
    /// path.
    pub(super) fn bottle_trunk(&mut self, g: &Grown) -> [[f64; 3]; 5] {
        let (r, top) = (g.trunk_r, 0.66 * g.height);
        // The end of a capsule this thick is round and reaches a whole radius below it, past
        // [`DOWN_REACH`]: the two lowest rings are lifted to stay inside, which tucks the foot in.
        let above = |radius: f64, z: f64| z.max(radius - DOWN_REACH / M + 0.05);
        let [foot, lower, mid, high, neck] = std::array::from_fn(|i| {
            r * (BOTTLE_RINGS[i] + (ANCIENT_RINGS[i] - BOTTLE_RINGS[i]) * g.elder)
        });
        let low = above(foot, -EMBED);
        let belly = above(lower, 0.18 * top);
        let rings = [
            (low, foot),
            (belly, lower),
            (0.55 * top, mid),
            (0.82 * top, high),
            (top, neck),
        ];
        for (i, w) in rings.windows(2).enumerate() {
            let (a, b) = ([0.0, 0.0, w[0].0], [0.0, 0.0, w[1].0]);
            let first = self.wood.len();
            self.limb_rooted(a, b, (w[0].1, w[1].1), BARK, i == 0);
            self.wood[first..].iter_mut().for_each(|p| p.trunk = true);
        }
        if low > -EMBED {
            // Thinner flutes round the foot, whose own ends stay inside the reach, keep the
            // trunk's full girth on the ground.
            let thick = (0.5 * r).min(FLUTE_RADIUS);
            let bottom = (thick - DOWN_REACH / M + 0.05).max(-EMBED);
            for [x, y] in TWELVE {
                let at = |d: f64, z: f64| [d * x, d * y, z];
                self.foot_limb(
                    at(foot - thick, bottom),
                    at(lower - thick, belly),
                    (thick, thick),
                );
            }
        }
        std::array::from_fn(|i| [0.0, 0.0, rings[i].0])
    }
}
