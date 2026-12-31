//! Study (#562). Not for `main`.

use super::*;

impl Planet {
    /// Whether a shape of a Plant of `layer` comes to the box, at any level down from `level`:
    /// the test that the generation itself makes before it writes a Voxel.
    pub(in crate::planet) fn study_plant_touched(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> bool {
        let mut live = Vec::new();
        (0..=level.min(self.layer_levels(layer))).any(|l| {
            let size = f64::from(1u32 << l);
            let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
            self.plants_reaching(layer, l, low, high)
                .iter()
                .flat_map(|cube| cube.iter())
                .filter(|t| t.reaches(reach_low, reach_high, size))
                .any(|t| {
                    t.shapes_in(low, high, size, &mut live);
                    !live.is_empty()
                })
        })
    }
}
