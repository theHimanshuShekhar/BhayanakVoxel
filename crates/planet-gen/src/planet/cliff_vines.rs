//! The vines of cliffs in a brick (#530): the curtains' Voxels, and the skin on an added
//! Formation's face. The ground's own skin is in `surface.rs`, and what a cord and the skin are
//! made of is in `vines.rs`.

use brick_store::{Brick, BrickCoord, Material, VoxelMask};

use super::surface::Column;
use super::{Planet, Samples, biomes};
use crate::formation::Shape;
use crate::vines::{CLIFF_VINE, CLIFF_VINE_LEAVES, STRAND_MAX_LEVEL, Strand};
use crate::world_map::voxels;

/// No skin this near the sea.
const ABOVE_SEA: f64 = voxels(1.0) as f64;
/// The height of the ledge's moss that is asked for.
const LEDGE: f64 = voxels(0.15) as f64;

impl Planet {
    /// The Material of a shape that is under vines, below the soil of its top, at `point`: the
    /// skin's patches on its face, the Biome's moss on its ledges, and bedrock. `None` in its top
    /// soil, which the shape takes as any shape does.
    pub(super) fn vined_shape(
        &self,
        shape: &dyn Shape,
        point: [f64; 3],
        radius: f64,
        size: f64,
        column: &mut Column<'_>,
    ) -> Option<Material> {
        let row = biomes::table().get(column.biome());
        if shape.depth(point) < f64::from(row.strata[0].0).max(size) {
            return None;
        }
        let seed = self.map.seed();
        let sea = self.sea_radius();
        if radius > sea + ABOVE_SEA && shape.skinned(seed, point, sea, size) {
            return Some(CLIFF_VINE);
        }
        let rise = LEDGE.max(size / 2.0) / radius;
        let above = point.map(|c| c + c * rise);
        if !shape.covers_sized(seed, above, size, &mut None) {
            return Some(row.surface);
        }
        Some(row.bedrock)
    }

    /// The cords of curtains that may have a Voxel `size` wide in the box from `low` to `high`.
    pub(super) fn strands(&self, low: [f64; 3], high: [f64; 3], size: f64) -> Vec<Strand> {
        let mut found = Vec::new();
        if size <= f64::from(1u32 << STRAND_MAX_LEVEL) && self.formations.adds() {
            self.formations
                .strands_in(&self.map, low, high, size, &mut |strand| {
                    found.push(*strand)
                });
        }
        found
    }

    /// Hangs the curtains in the air of the brick at `coord` of mip `level`.
    pub(super) fn grow_curtains(&self, level: usize, coord: BrickCoord, brick: &mut Brick) {
        if level > STRAND_MAX_LEVEL || brick.solid_mask() == [u64::MAX; 8] {
            return;
        }
        let samples = Samples::new(level, coord);
        let (near, far) = samples.radii();
        if near >= f64::from(self.shape.max) || far < self.shape.sea {
            return;
        }
        use crate::planet::trees::count;
        let strands = {
            let _clock = count::scope(None, count::FIND);
            self.strands(samples.corner([0; 3]), samples.corner([1; 3]), samples.size)
        };
        if strands.is_empty() {
            return;
        }
        let _clock = count::scope(None, count::TEST);
        let solid = brick.solid_mask();
        let mut leaves: VoxelMask = [0; 8];
        let mut stems: VoxelMask = [0; 8];
        for at in 0..512usize {
            let (word, bit) = (at / 64, 1u64 << (at % 64));
            if solid[word] & bit != 0 {
                continue;
            }
            let point = samples.at([at % 8, at / 8 % 8, at / 64].map(|c| c as u8));
            match material_of(&strands, point, samples.size) {
                Some(CLIFF_VINE_LEAVES) => leaves[word] |= bit,
                Some(_) => stems[word] |= bit,
                None => {}
            }
        }
        let masks: Vec<(Material, VoxelMask)> = [
            (CLIFF_VINE_LEAVES, leaves),
            (crate::planet::trees::LIANA, stems),
        ]
        .into_iter()
        .filter(|(_, mask)| *mask != [0; 8])
        .collect();
        if !masks.is_empty() {
            brick.fill_masks(&masks);
        }
    }

    /// `now`, or where it is air the Material that a curtain gives the Voxel of `level` at
    /// `point`.
    pub(super) fn curtain_at(
        &self,
        level: usize,
        point: [f64; 3],
        now: Option<Material>,
    ) -> Option<Material> {
        if now.is_some() || level > STRAND_MAX_LEVEL {
            return now;
        }
        let size = f64::from(1u32 << level);
        material_of(&self.strands(point, point, size), point, size)
    }
}

/// What the cords give the Voxel at `point`: the first that holds it.
fn material_of(strands: &[Strand], point: [f64; 3], size: f64) -> Option<Material> {
    strands
        .iter()
        .filter(|s| s.may_be_in(point, point))
        .find_map(|s| s.material(point, size))
}
