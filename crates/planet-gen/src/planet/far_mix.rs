//! Throwaway (#791): the Material of a coarse Voxel that touches air, where a Voxel may hold two
//! Materials in quarters ([`brick_store::mix`]): a few more samples of the ground's top within
//! it, and the river's and the canopy's tints by the share of it that they cover.

use brick_store::mix::{self, Shares};

use super::*;

/// Where the four samples are, in quarters of the Voxel's width from its middle, along the two
/// directions of the ground plane.
const PATTERN: [(f64, f64); 4] = [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)];

/// The loads of a canopy from which its cover, `1 - e^-load`, is at least 1/8, 3/8, 5/8 and 7/8:
/// the cover that rounds to 1, 2, 3 and 4 quarters.
const LOAD_QUARTERS: [f64; 4] = [
    0.133_531_392_624_522_63,
    0.470_003_629_245_735_6,
    0.980_829_253_011_726_2,
    2.079_441_541_679_835_7,
];

impl Planet {
    /// Whether the bricks of mip `level` may hold mixes.
    pub(super) fn mixes(&self, level: usize) -> bool {
        self.far.mix && level >= mix::FROM_LEVEL
    }

    /// The Material of the Voxel at `point`, `radius` from the centre and `size` wide, whose top
    /// is `surface` by the one sample of [`Planet::top_within`], before the tints.
    pub(super) fn mixed_top(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        surface: Material,
        cache: &mut detail::Cache,
    ) -> Material {
        let ground = if mix::is_ground(surface) {
            self.mixed_ground(point, radius, size, surface, cache)
        } else {
            surface
        };
        // A river takes the share of the Voxel that it is wide, and hides the trees' tint.
        let above_sea = radius - self.shape.sea;
        let river = cache
            .near(&self.map, point, size)
            .and_then(|near| near.share_of_river(point, above_sea, size));
        if let Some(share) = river {
            let quarters = (4.0 * share + 0.5) as u8;
            if quarters > 0 {
                return mix::tinted(ground, WATER, quarters);
            }
        }
        match self.canopy_over(point, radius, size, surface, cache) {
            Some((leaf, load)) => {
                let quarters = LOAD_QUARTERS.iter().filter(|&&from| load >= from).count();
                mix::tinted(ground, leaf, quarters as u8)
            }
            None => ground,
        }
    }

    /// The two commonest ground Materials, in quarters, of four points of the top of the ground
    /// within the Voxel. They stand on the ground's height at the Voxel's middle, so that each
    /// costs a column and not the Relief. `surface` alone if none of them is it: the middle is
    /// then in something that the columns do not know of, as a Formation or a Glacier.
    fn mixed_ground(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        surface: Material,
        cache: &mut detail::Cache,
    ) -> Material {
        let fields = self.map.fields_at_sized(point, size, &mut cache.warp);
        let (relief, steepening) =
            self.relief_and_steepening(point, radius, fields, size, cache);
        let height = fields.elevation + relief.offset;
        // Half a Voxel of level 0 under the ground.
        let top = self.shape.sea + height - 0.5;
        let up = point.map(|c| c / radius);
        // Two unit vectors square to `up`, from the axis that `up` is least along.
        let least = (0..3)
            .min_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
            .expect("three axes");
        let axis: [f64; 3] = std::array::from_fn(|k| if k == least { 1.0 } else { 0.0 });
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let across = cross(up, axis);
        let across = across.map(|c| c / distance(across));
        let along = cross(up, across);
        let mut shares = Shares::default();
        let mut seen = false;
        for (s, t) in PATTERN {
            let at: [f64; 3] = std::array::from_fn(|k| {
                up[k] * top + (across[k] * s + along[k] * t) * (size / 4.0)
            });
            let (fields, blend) = self
                .map
                .fields_and_blend_sized(at, size, &mut cache.warp);
            // A Glacier's ice stands over the ground: no column is its top.
            if fields.ice > height {
                continue;
            }
            let mut column = Column::new(
                &blend,
                &self.mixer,
                self,
                at,
                distance(at),
                size,
                height,
                relief.bank,
                None,
                cache,
            );
            column.steepening = steepening;
            let material = column.material(0.5);
            if mix::is_ground(material) {
                seen |= material == surface;
                shares.add(material, 1);
            }
        }
        if seen { shares.winner() } else { surface }
    }
}
