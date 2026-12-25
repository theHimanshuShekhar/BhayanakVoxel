//! The growers, one for each body plan.

use super::*;

impl Builder<'_> {
    pub(super) fn broadleaf(&mut self, leaf: Material) {
        self.seed_crown();
        let (height, trunk, lean) = {
            let d = &mut *self;
            let u = d.rnd();
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((8.0 + 22.0 * u * u) * scale).min(38.0);
            let trunk = 0.16 + 0.009 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
            ];
            (height, trunk, lean)
        };
        let habit_roll = self.rnd();
        let habit = if habit_roll < 0.65 {
            Habit::Decurrent
        } else if habit_roll < 0.95 {
            Habit::Excurrent
        } else {
            Habit::MultiStem
        };
        let side_limit = (SIDE_REACH / M) - BROADLEAF_CROWN.clump.1 * 1.8 - 0.8;
        self.leafy_crown(
            height,
            trunk,
            lean,
            leaf,
            &BROADLEAF_CROWN,
            side_limit,
            habit,
        );
    }

    pub(super) fn conifer(&mut self, leaf: Material) {
        self.seed_crown();
        self.wood.reserve(96);
        self.leaf.reserve(80);
        let (height, trunk, lean) = {
            let d = &mut *self;
            let u = d.rnd();
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((15.0 + 25.0 * u * u) * scale).min(39.5);
            let trunk = 0.15 + 0.009 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.02 * height,
                d.rnd_between((-1.0, 1.0)) * 0.02 * height,
            ];
            (height, trunk, lean)
        };
        let straightness = self.rnd_between((0.65, 1.35));
        let start = 0.16 * height + 1.5;
        let widest = (0.12 * height + 1.2).min(6.5);
        let tiers = CONE_TIERS + (height / CONE_TIER_EVERY) as u64;
        let top = height * 0.97;
        let end_xy = [lean[0], lean[1]];
        let path = self.trunk_path(height, (top, end_xy), 4);
        self.trunk_capsules(&path[..], trunk, height);
        let step = (height - start) * 0.90 / tiers as f64;
        let side_limit = (SIDE_REACH / M) - 1.2;
        let up_limit = (UP_REACH / M) - 1.0;
        for i in 0..tiers {
            let t = i as f64 / tiers as f64;
            let z = start + step * (i as f64 + self.rnd_between((-0.25, 0.25))).max(0.0);
            let wobble = 0.75 + 0.5 * self.rnd();
            let radius = (widest * (1.0 - t) * wobble * CONE_WIDTH + 0.3).max(0.6);
            let h = (step * self.rnd_between(CONE_DEPTH)).min(height + 0.4 - z);
            let turn = self.crown_heading();
            let off = radius * self.rnd_between((0.0, 0.18));
            let sway = [
                lean[0] * z / height + turn[0] * off,
                lean[1] * z / height + turn[1] * off,
                z,
            ];
            // The tier's fine core (notched per tier, see `carved`) and its coarse mass.
            self.cone_band(sway, h.max(0.8), radius * 0.98, leaf, Some((0, 4)));
            let mass_levels = if i == 0 {
                (5 | CENTER_CLAIM, 7)
            } else {
                (5, 7)
            };
            let mass_radius = radius * 0.97 * CONE_MASS;
            self.cone_band(sway, h.max(0.8), mass_radius, leaf, Some(mass_levels));
            // Needles round the trunk up to the next whorl, so that the upper half is not plates
            // on a bare pole.
            if 3 * i >= tiers && i + 1 < tiers {
                let above = [sway[0], sway[1], z + step * 0.75];
                let r = (radius * CONE_BETWEEN).max(trunk_radius(trunk, height, z) + 0.35);
                let half = (step * 0.5).min(height - above[2]).max(0.3);
                self.blob_band(above, [r, r, half], leaf, Some((0, 4)));
            }
            // A drooping whorl of 3 or 4 branches carrying flat needle pads at their outer halves.
            let branches = self.rnd_count((3, 4));
            let mut roll = self.crown_heading();
            let trunk_r = trunk_radius(trunk, height, z);
            for b in 0..branches {
                if b > 0 {
                    self.golden_step(&mut roll);
                }
                let at = [sway[0], sway[1], z + h * 0.25];
                let dir = self.turn_dir([0.0, 0.0, 1.0], roll, TURN_WHORL);
                let len = (radius * self.rnd_between((0.72, 0.98))).max(0.5);
                let r0 = (trunk_r * 0.25).max(TIP_RADIUS);
                let wpath =
                    self.conifer_whorl(at, dir, len, r0, straightness, side_limit, up_limit);
                let pad_t = self.rnd_between((0.55, 0.82));
                let (pc, _, _) = wpath.at(pad_t);
                let pr = {
                    let d = &mut *self;
                    let scale = 0.65 + 0.35 * (1.0 - t);
                    [
                        d.rnd_between((0.42, 0.72)) * scale,
                        d.rnd_between((0.42, 0.72)) * scale,
                        d.rnd_between((0.16, 0.28)),
                    ]
                };
                let pc = [
                    pc[0] + self.rnd_between((-0.2, 0.2)) * pr[0],
                    pc[1] + self.rnd_between((-0.2, 0.2)) * pr[1],
                    pc[2] + 0.15 * pr[2],
                ];
                self.blob_band(pc, pr, leaf, Some((0, 4)));
            }
        }
        // The leader: a narrow cone of needles from the top tier to past the trunk's tip.
        let z = start + step * (tiers as f64 - 1.8);
        let c = [lean[0] * z / height, lean[1] * z / height, z];
        let r = LEADER_RADIUS + 0.01 * height;
        self.cone_band(c, height + 0.5 - z, r, leaf, Some((0, 4)));
        self.cone_band(c, height + 0.5 - z, r * CONE_MASS, leaf, Some((5, 7)));
        // The crown envelope at level 8: one flattened mass over the whole tiered crown.
        let mid_z = (start + top) * 0.5;
        let c = [lean[0] * mid_z / height, lean[1] * mid_z / height, mid_z];
        let k = holes::CONE_SHRINK;
        let r = [widest * 0.72 * k, widest * 0.72 * k, (top - start) * 0.23];
        self.blob_band(
            c,
            r,
            leaf,
            Some((ENVELOPE_LEVEL | CENTER_CLAIM, ENVELOPE_LEVEL)),
        );
    }

    /// One drooping conifer whorl branch: two tapering capsules with a downward bend, shortened
    /// only at the reach.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn conifer_whorl(
        &mut self,
        start: [f64; 3],
        dir: [f64; 3],
        length: f64,
        r0: f64,
        straightness: f64,
        side_limit: f64,
        up_limit: f64,
    ) -> Path {
        let segments = 2;
        let step = length / segments as f64;
        let mut path = Path::new(start, r0);
        let mut p = start;
        let mut r = r0;
        let mut d = unit3(dir, [1.0, 0.0, 0.0]);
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
                let k = -self.rnd_between(TROPISM_DOWN) * straightness;
                let jitter = [
                    self.rnd_between((-JOINT_JITTER, JOINT_JITTER)),
                    self.rnd_between((-JOINT_JITTER, JOINT_JITTER)),
                    self.rnd_between((-JOINT_JITTER, JOINT_JITTER)),
                ];
                d = unit3(add3(d, jitter, [0.0, 0.0, k]), d);
            }
        }
        path
    }

    pub(super) fn jungle(&mut self, leaf: Material) {
        self.seed_crown();
        let (height, trunk, lean, fins) = {
            let d = &mut *self;
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((20.0 + 18.0 * d.rnd()) * scale).min(38.0);
            let trunk = 0.35 + 0.008 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
            ];
            let fins = d.rnd_count((4, 6));
            (height, trunk, lean, fins)
        };
        for _ in 0..fins {
            let dir = self.crown_heading();
            let (out, up) = {
                let d = &mut *self;
                (d.rnd_between((1.4, 2.4)), d.rnd_between((2.5, 5.0)))
            };
            self.limb(
                [dir[0] * out, dir[1] * out, -EMBED],
                [dir[0] * trunk * 0.6, dir[1] * trunk * 0.6, up],
                (0.3, 0.12),
                BARK,
            );
        }
        let side_limit = (SIDE_REACH / M) - JUNGLE_CROWN.clump.1 * 1.8 - 0.8;
        self.leafy_crown(
            height,
            trunk,
            lean,
            leaf,
            &JUNGLE_CROWN,
            side_limit,
            Habit::Excurrent,
        );
    }

    pub(super) fn savanna(&mut self, leaf: Material) {
        self.seed_crown();
        let (height, trunk, lean) = {
            let d = &mut *self;
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((6.0 + 8.0 * d.rnd()) * scale).min(18.0);
            let trunk = 0.2 + 0.012 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.06 * height,
                d.rnd_between((-1.0, 1.0)) * 0.06 * height,
            ];
            (height, trunk, lean)
        };
        let side_limit = (SIDE_REACH / M) - SAVANNA_CROWN.clump.1 * 1.8 - 0.8;
        self.leafy_crown(
            height,
            trunk,
            lean,
            leaf,
            &SAVANNA_CROWN,
            side_limit,
            Habit::Umbrella,
        );
    }

    pub(super) fn cactus(&mut self) {
        let d = &mut *self.dice;
        let height = 2.0 + 5.0 * d.next();
        let r = 0.2 + 0.03 * height;
        let arms = d.count((0, 3));
        self.limb_rooted(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height],
            (r, r * 0.85),
            CACTUS,
            true,
        );
        for _ in 0..arms {
            let dir = self.heading();
            let z = height * self.dice.between((0.3, 0.6));
            let out = self.dice.between((0.6, 1.3));
            let up = self.dice.between((0.8, height * 0.4));
            let elbow = [dir[0] * out, dir[1] * out, z];
            self.limb([0.0, 0.0, z], elbow, (r * 0.6, r * 0.6), CACTUS);
            self.limb(
                elbow,
                [elbow[0], elbow[1], z + up],
                (r * 0.6, r * 0.5),
                CACTUS,
            );
        }
    }

    /// A stump: a short trunk with a flare at its foot.
    pub(super) fn stump(&mut self) {
        let d = &mut *self.dice;
        let height = d.between((0.4, 1.1));
        let r = d.between((0.25, 0.5));
        self.limb_rooted(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height],
            (r, r * 0.85),
            BARK,
            true,
        );
        self.limb(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height * 0.3],
            (r * 1.3, r * 1.1),
            BARK,
        );
    }

    /// A log lying along the ground from `from` to `to`, in local metres, `r` thick.
    pub(super) fn log(&mut self, from: [f64; 3], to: [f64; 3], r: f64) {
        self.limb(from, to, (r, r * 0.9), BARK);
    }
}
