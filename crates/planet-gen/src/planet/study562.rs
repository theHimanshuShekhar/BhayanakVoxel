//! Study (#562): which test of [`Planet::air_below`] says "not proven", and what a tighter test
//! of the added Formations would say. A copy of `air_below`, for `examples/air_study.rs`.
//! Not for `main`.

use super::*;

impl Planet {
    /// The brick as the loader makes it, at any level.
    pub fn study_brick(&self, level: usize, coord: BrickCoord) -> Brick {
        if level == 0 {
            self.brick(coord)
        } else {
            self.coarse_brick(level, coord)
        }
    }

    /// The kinds that add a Formation and are allowed near the box of the brick, with their
    /// reach, and the shapes of each that reach the box itself.
    pub fn study_kinds(&self, level: usize, coord: BrickCoord) -> Vec<(&'static str, f64, usize)> {
        let (low, high) = study_box(level, coord);
        self.formations.study_kinds(&self.map, low, high)
    }

    /// The reach that `air_below` takes for the Formations at this brick, in Voxels.
    pub fn study_formation_reach(&self, level: usize, coord: BrickCoord) -> f64 {
        let (low, high) = study_box(level, coord);
        self.formation_reach(low, high)
    }

    /// Whether an added shape, or a curtain of one, comes to the box itself (or within the width
    /// of a Voxel of this level of it).
    pub fn study_touched(&self, level: usize, low: [f64; 3], high: [f64; 3]) -> bool {
        let wide = f64::from(1u32 << level);
        !self
            .formations
            .adds_near(&self.map, low, high, 1.0)
            .is_empty()
            || (level > 0
                && !self
                    .formations
                    .adds_near(&self.map, low, high, wide)
                    .is_empty())
            || self
                .formations
                .hanging_near(&self.map, low, high, &mut |_, shape| shape.vines() > 0.0)
    }

    /// `air_below` with the test that decides it. With `tight` 1, the Formations' reach counts
    /// only where a shape of theirs comes to the box ([`Planet::study_touched`]). With 2, a Plant
    /// too counts only where one of its shapes does ([`Planet::study_plant_touched`]).
    pub fn study_air(&self, level: usize, coord: BrickCoord, tight: u8) -> (bool, &'static str) {
        let (low, high) = study_box(level, coord);
        let (near, _) = radii_of_box(low, high);
        if near >= f64::from(self.shape.max) {
            return (true, "air: past the Planet's highest");
        }
        if near < self.shape.sea {
            return (false, "under the sea");
        }
        let height = self.height_in(low, high);
        let into = |reach: f64| near < self.shape.sea + height + reach + SLACK - ROUNDING;
        if into(0.0) {
            return (false, "in or on the ground");
        }
        let above = |reach: f64, over_water: f64| {
            if into(reach) {
                return false;
            }
            let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
                std::array::from_fn(|a| {
                    if i >> a & 1 == 0 {
                        low[a] - reach
                    } else {
                        high[a] + reach
                    }
                })
            });
            if rivers::too_wide_to_cut(&corners, f64::from(self.map.radius()))
                && near
                    < self.shape.sea
                        + self.ground_range_water(&corners, 1.0, None).high
                        + reach
                        + SLACK
                        - 1.0
            {
                return false;
            }
            self.clears_ground_and_water(&corners, near, reach, over_water)
        };
        let allowed = self.formation_reach(low, high);
        let formation = if tight > 0 && allowed != 0.0 && !self.study_touched(level, low, high) {
            0.0
        } else {
            allowed
        };
        let crystal = self.crystal_reach(level, low, high);
        let crystals = crystal.max(formation);
        // Why `above(crystals)` failed.
        let held = || {
            if crystals == 0.0 {
                "ground or water bound, no reach"
            } else if !above(0.0, 0.0) {
                "ground or water bound, under a reach too"
            } else if formation >= crystal {
                "Formation reach"
            } else {
                "crystal reach"
            }
        };
        if !self.plants {
            let air = above(crystals, crystals);
            return (air, if air { "air" } else { held() });
        }
        let tallest = crystals.max(GIANT_UP_REACH);
        if above(tallest, tallest) {
            return (true, "air: above the giants' reach");
        }
        let near = |layer, level| {
            self.plant_reach(layer, level, low, high) != 0.0
                && (tight < 2 || self.study_plant_touched(layer, level, low, high))
        };
        let giants = || near(trees::Layer::Giants, level.min(self.plant_levels));
        let longest = crystals.max(PLANT_UP_REACH);
        if above(longest, longest) {
            return if giants() {
                (false, "a giant tree near")
            } else {
                (true, "air: above the trees' reach, no giant")
            };
        }
        let cover = crystals.max(COVER_UP_REACH);
        let clear_of_cover = above(cover, cover);
        if !clear_of_cover && !above(crystals, crystals) {
            return (false, held());
        }
        if near(trees::Layer::Trees, level.min(self.plant_levels)) {
            return (false, "a tree near");
        }
        if giants() {
            return (false, "a giant tree near");
        }
        let storey = crystals.max(MIDDLE_UP_REACH);
        if !(clear_of_cover && above(storey, storey))
            && near(trees::Layer::Middle, level.min(MIDDLE_MAX_LEVEL))
        {
            return (false, "a middle-storey Plant near");
        }
        if !clear_of_cover && self.blades_on() && !above(BLADE_REACH, 0.0) {
            return (false, "grass blades' reach");
        }
        if clear_of_cover || !near(trees::Layer::Undergrowth, level.min(COVER_MAX_LEVEL)) {
            (true, "air: near the ground, no Plant")
        } else {
            (false, "a clump of ground cover near")
        }
    }
}

fn study_box(level: usize, coord: BrickCoord) -> ([f64; 3], [f64; 3]) {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let low = coord.0.map(|c| f64::from(c) * width);
    (low, low.map(|l| l + width))
}
