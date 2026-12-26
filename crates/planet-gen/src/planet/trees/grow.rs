//! The growers, one for each body plan.

use super::*;

impl Builder<'_> {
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
