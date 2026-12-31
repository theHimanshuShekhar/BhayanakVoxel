//! Study (#562). Not for `main`.

use super::*;

impl Formations {
    /// The kinds that add a shape and are allowed near the box, with their reach and the number
    /// of their shapes that reach the box.
    pub(crate) fn study_kinds(
        &self,
        map: &WorldMap,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<(&'static str, f64, usize)> {
        (self.entries.iter().enumerate())
            .filter(|(_, e)| {
                e.kind.effect() == Effect::Add
                    && e.allowed.near_box(map, low, high, e.kind.reach_aside())
            })
            .map(|(at, e)| {
                let kind = e.kind.as_ref();
                let mut shapes = 0;
                kind.near(self.context(map, at), low, high, 1.0, &mut |_| {
                    shapes += 1;
                    false
                });
                (
                    kind.name(),
                    kind.reach_above().max(kind.reach_aside()),
                    shapes,
                )
            })
            .collect()
    }
}
