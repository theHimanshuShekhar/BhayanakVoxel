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

    /// A piece of a fallen giant (#528): the broken trunk along `heading`, `half` metres either
    /// way, lying on the ground with its ends `ends` above its middle, and a few stubs of its
    /// branches, every end snapped. A redwood's is thicker.
    pub(super) fn fallen_giant(
        &mut self,
        half: f64,
        heading: [f64; 2],
        ends: [f64; 2],
        redwood: bool,
    ) {
        let (thick, material) = if redwood {
            ((1.5, 2.6), bark::REDWOOD_BARK)
        } else {
            ((0.8, 1.3), species::JUNGLE_BARK)
        };
        let r = self.dice.between(thick);
        let at = |t: f64| {
            let z = ends[0] + (ends[1] - ends[0]) * (t + 1.0) * 0.5;
            [heading[0] * half * t, heading[1] * half * t, z + r * 0.6]
        };
        // It tapers from the end that was the foot.
        self.snapped(at(-1.0), at(1.0), (r * 1.1, r * 0.6), material);
        for _ in 0..self.dice.count((1, 3)) {
            let from = at(self.dice.between((-0.7, 0.9)));
            let side = if self.dice.next() < 0.5 { 1.0 } else { -1.0 };
            let out = r + self.dice.between((0.8, 2.5));
            let to = [
                from[0] - heading[1] * out * side,
                from[1] + heading[0] * out * side,
                from[2] + self.dice.between((0.2, 1.5)),
            ];
            self.snapped(from, to, (r * 0.35, r * 0.2), material);
        }
    }

    /// A log lying along the ground from `from` to `to`, in local metres, `r` thick.
    pub(super) fn log(&mut self, from: [f64; 3], to: [f64; 3], r: f64) {
        self.limb(from, to, (r, r * 0.9), bark::GREY_WOOD);
    }
}
