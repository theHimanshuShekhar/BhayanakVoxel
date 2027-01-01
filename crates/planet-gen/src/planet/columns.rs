//! What the fill (#562, `crate::fill`) is told of each column: its Biomes, the rules of its top
//! and its bed. Worked out on the CPU with the generator's own noise (IEEE basic operations only,
//! ADR 0003), so the GPU and the CPU fill read the same words.

use super::{Column, Planet};
use crate::fill;
use crate::heights::TileKey;
use crate::strata::{self, whole};

impl Planet {
    /// The beds' words that [`fill::fill`] reads.
    pub fn fill_beds(&self) -> Vec<i32> {
        whole::Tables::view(&self.map, &self.strata).beds()
    }

    /// The columns of `tile`, row by row, [`fill::SIDE`] along each side.
    pub fn fill_columns(&self, tile: TileKey) -> Vec<fill::Column> {
        let size = f64::from(1u32 << tile.level);
        let major = usize::from(tile.face / 2);
        let sign = if tile.face.is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let sea = self.shape.sea;
        let tangent = |a: usize, step: usize| {
            let point = i64::from(tile.at[a]) * 64 + (step * fill::STEP) as i64;
            tangent(point as f64 * size / sea)
        };
        let across: [f64; fill::SIDE] = std::array::from_fn(|i| tangent(0, i));
        let mut cache = crate::detail::Cache::for_brick(size);
        let mut beds = strata::Cache::default();
        let mut out = Vec::with_capacity(fill::SIDE * fill::SIDE);
        for j in 0..fill::SIDE {
            let up = tangent(1, j);
            for x in across {
                let mut through = [0.0; 3];
                through[major] = sign;
                through[(major + 1) % 3] = x;
                through[(major + 2) % 3] = up;
                let length = through.iter().map(|c| c * c).sum::<f64>().sqrt();
                let unit = through.map(|c| c / length);
                let point = unit.map(|c| c * sea);
                let (_, blend) = self
                    .map
                    .fields_and_blend_sized(point, size, &mut cache.warp);
                let (flags, turf_from) = Column::new(
                    &blend,
                    &self.mixer,
                    self,
                    point,
                    sea,
                    size,
                    0.0,
                    false,
                    None,
                    &mut cache,
                )
                .fill_words();
                let (site, dip) = self.fill_bed(unit, point, size, &mut beds, &mut cache);
                out.push(fill::Column {
                    flags,
                    turf_from,
                    site,
                    dip,
                });
            }
        }
        out
    }

    /// The bed whose colour layers the rock under `point` shows, as today's columns take them
    /// (#418), or -1, and how far its layers are raised there.
    fn fill_bed(
        &self,
        up: [f64; 3],
        point: [f64; 3],
        size: f64,
        beds: &mut strata::Cache,
        cache: &mut crate::detail::Cache,
    ) -> (i32, i32) {
        if !self.strata.bands_visible(size) {
            return (-1, 0);
        }
        let place = self.strata.place(&self.map, up, beds);
        let bed = self.strata.bed(place.site);
        if !bed.bands || !bed.layers_visible(size) {
            return (-1, 0);
        }
        if place.inside < 1.0
            && self
                .mixer
                .fade(point, self.shape.sea, size, &mut cache.fade)
                >= place.inside
        {
            return (-1, 0);
        }
        (place.site as i32, (bed.plane(up) * 256.0).round() as i32)
    }
}

/// `tan(x)` from IEEE basic operations only, for `x` within 1.2: sine over cosine by their series.
fn tangent(x: f64) -> f64 {
    let square = x * x;
    let series = |first: u32| {
        (0..10).rev().fold(1.0, |rest, k| {
            let n = f64::from(2 * k + first);
            1.0 - square / (n * (n + 1.0)) * rest
        })
    };
    x * series(2) / series(1)
}
