//! The umbrella: a low fork into limbs that climb to one thin, flat layer of leaves (the
//! acacia).

use super::*;

impl Builder<'_> {
    pub(super) fn umbrella_species(&mut self, shape: &CrownShape, g: &Grown, leaf: Material) {
        let (h, foot) = (g.height, g.foot);
        let young = g.age == Age::Young;
        let old = g.age == Age::Old;
        let fork_z = h * if young {
            0.7
        } else if old {
            0.26
        } else {
            0.36
        };
        let (path, lean) = self.species_trunk(g, fork_z);
        let fork = path[4];
        let pr = trunk_radius(g.trunk_r, h, fork_z);
        let r0 = (pr * 0.62).max(TIP_RADIUS);
        // The crown's radius at the far side of a cluster stays inside the reach.
        let radius = g.radius.min((SIDE_REACH / M) - g.clump.1 * 1.8 - 0.8);
        let mut heading = self.crown_heading();
        if young {
            // A small flat pad on three short limbs.
            for k in 0..3 {
                self.golden_step(&mut heading);
                let tip = [
                    fork[0] + heading[0] * radius * 0.7,
                    fork[1] + heading[1] * radius * 0.7,
                    h - 0.4,
                ];
                self.bough(fork, tip, (r0, TIP_RADIUS));
                self.add_cluster(k, tip, shape);
            }
        } else {
            let limbs = if old { 6 } else { 4 };
            for k in 0..limbs {
                self.golden_step(&mut heading);
                let out = radius * self.rnd_between((0.35, 0.72));
                // Up at a slant to under the flat canopy, then level.
                let knee = [
                    fork[0] + heading[0] * out * 0.6,
                    fork[1] + heading[1] * out * 0.6,
                    foot + (h - foot) * 0.2,
                ];
                let end = [
                    fork[0] + heading[0] * out,
                    fork[1] + heading[1] * out,
                    foot + (h - foot) * self.rnd_between((0.4, 0.65)),
                ];
                self.bough(fork, knee, (r0, r0 * 0.7));
                self.bough(knee, end, (r0 * 0.7, r0 * 0.45));
                for _ in 0..5 {
                    let turn = self.crown_heading();
                    let reach = radius * self.rnd_between((0.18, 0.5));
                    let mut tip = [
                        end[0] + turn[0] * reach,
                        end[1] + turn[1] * reach,
                        foot + (h - foot) * self.rnd_between((0.5, 0.72)),
                    ];
                    let d = (tip[0] * tip[0] + tip[1] * tip[1]).sqrt();
                    if d > radius - 0.8 {
                        let s = (radius - 0.8) / d;
                        tip = [tip[0] * s, tip[1] * s, tip[2]];
                    }
                    self.bough(end, tip, (r0 * 0.3, TIP_RADIUS));
                    self.add_cluster(k, tip, shape);
                    self.add_cluster(k, end, shape);
                }
            }
        }
        let axis = [[0.0, 0.0, -EMBED], [lean[0] * 0.5, lean[1] * 0.5, h]];
        self.finish_leafy_crown(leaf, shape, &axis);
    }
}
