//! The growers of the Plants that are no species: the cactus, the stump and the fallen log.

use super::*;

impl Builder<'_> {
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
            bark::GREY_WOOD,
            true,
        );
        self.limb(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height * 0.3],
            (r * 1.3, r * 1.1),
            bark::GREY_WOOD,
        );
    }

    /// A log lying along the ground from `from` to `to`, in local metres, `r` thick.
    pub(super) fn log(&mut self, from: [f64; 3], to: [f64; 3], r: f64) {
        self.limb(from, to, (r, r * 0.9), bark::GREY_WOOD);
    }
}
