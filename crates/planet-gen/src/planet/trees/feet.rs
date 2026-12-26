//! What a trunk stands on where it is not the plain flare of `species`: the jungle tree's
//! buttress planks, the swamp cypress's fluted foot and knees, and the baobab's bottle.

use super::*;

/// The struts of one buttress plank.
const STRUTS: u32 = 14;

impl Builder<'_> {
    /// A limb of the foot: part of the trunk.
    fn foot_limb(&mut self, a: [f64; 3], b: [f64; 3], radii: (f64, f64)) {
        self.limb(a, b, radii, BARK);
        self.wood.last_mut().expect("the limb").trunk = true;
    }

    /// Thin planks out from the trunk, each of struts side by side from it down to the ground.
    pub(super) fn buttresses(&mut self, g: &Grown) {
        let r = g.trunk_r;
        let planks = if r > 0.75 { 7 } else { 5 };
        let wider = if g.age == Age::Old { 1.25 } else { 1.0 };
        let mut heading = self.crown_heading();
        for _ in 0..planks {
            self.golden_step(&mut heading);
            let out = r * self.rnd_between((2.6, 3.8)) * wider;
            let tall = r * self.rnd_between((3.5, 5.0));
            for i in 0..STRUTS {
                let left = 1.0 - f64::from(i) / f64::from(STRUTS);
                self.foot_limb(
                    [heading[0] * out * left, heading[1] * out * left, -0.1],
                    [0.0, 0.0, tall * left],
                    (0.16, 0.14),
                );
            }
        }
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

    /// The baobab's trunk: a bottle that keeps its girth to its neck, and its path.
    pub(super) fn bottle_trunk(&mut self, g: &Grown) -> [[f64; 3]; 5] {
        let (r, top) = (g.trunk_r, 0.66 * g.height);
        let rings = [
            (-EMBED, r),
            (0.18 * top, r * 1.08),
            (0.55 * top, r * 0.98),
            (0.82 * top, r * 0.72),
            (top, r * 0.45),
        ];
        for (i, w) in rings.windows(2).enumerate() {
            let (a, b) = ([0.0, 0.0, w[0].0], [0.0, 0.0, w[1].0]);
            self.limb_rooted(a, b, (w[0].1, w[1].1), BARK, i == 0);
            self.wood.last_mut().expect("the trunk").trunk = true;
        }
        std::array::from_fn(|i| [0.0, 0.0, rings[i].0])
    }
}
