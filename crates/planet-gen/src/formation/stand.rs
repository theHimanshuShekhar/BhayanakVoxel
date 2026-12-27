//! What the standing kinds share (#302: spires, sea stacks, arches, windows and leaning cliffs):
//! the place a site stands on, the test that it is not in water, the bands of a Biome's strata
//! that a shape's sides step along, and the thickening that keeps a thin shape a Voxel across at
//! a coarse level (docs/terrain.md, "Formations and Landmarks", "Far away").
//!
//! Everything is from the seed and the world map alone, with `+ - * /`, `sqrt`, comparisons and the
//! integer hash (ADR 0003): no `sin`, `cos` or `powf`, and directions are normalised vectors.

use crate::biomes::{self, BiomeId};
use crate::caves::Dice;
use crate::rivers::Near;
use crate::world_map::{SEA_LEVEL, WorldMap, voxels};
use crate::{distance, hash};

/// The size of `metres`, in Voxels, as a float.
pub(crate) const fn v(metres: f64) -> f64 {
    voxels(metres) as f64
}

/// How far from the middle of a thin shape a Voxel of a coarse level is taken to be inside it, as
/// a share of the Voxel's edge: 0.87, above the 0.866 (half the diagonal of a cube) that is the
/// farthest any point is from the middle of the nearest Voxel, so a ball of this radius holds a Voxel's
/// middle wherever it is, and a thickened column is never broken along its height, nor a band
/// along its curve.
pub(crate) const THICK: f64 = 0.87;

/// A thin shape is thickened while its height is at least this many Voxels of the level: under it
/// the shape is under about 4 Voxels high, and a coarse level may lose it.
pub(crate) const THICK_UNTIL: f64 = 4.0;

/// The half-width that a thin shape of true half-width `half` and height `height` has at Voxels
/// `size` across (0 for the shape itself, which is never thickened): at least [`THICK`] of a Voxel
/// while the shape is at least [`THICK_UNTIL`] Voxels high.
pub(crate) fn thickened(half: f64, size: f64, height: f64) -> f64 {
    if size > 0.0 && height >= THICK_UNTIL * size {
        half.max(THICK * size)
    } else {
        half
    }
}

/// The place that a cube's try lands on: the ground under a point of the cube, if that is in it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Anchor {
    /// The direction from the Planet's centre.
    pub up: [f64; 3],
    /// The map's elevation there, in Voxels above the sea.
    pub elevation: f64,
    /// The point of the ground, in Voxels from the Planet's centre.
    pub point: [f64; 3],
}

/// The ground at the direction `up`: its elevation, and the point on the map's ground.
pub(crate) fn ground_at(map: &WorldMap, up: [f64; 3]) -> Anchor {
    let elevation = map.elevation_at(up);
    let radius = f64::from(map.radius()) + f64::from(SEA_LEVEL) + elevation;
    Anchor {
        up,
        elevation,
        point: up.map(|c| c * radius),
    }
}

/// Whether a Glacier's ice (#418) is over the ground at `ground`: nothing stands there.
pub(crate) fn iced(map: &WorldMap, ground: &Anchor) -> bool {
    !map.glaciers().is_empty() && map.fields_at(ground.up).ice > ground.elevation
}

/// The ground under a random point of the cube `cell` of `edge` Voxels, if the ground point is in
/// the cube too (so that it is the one cube's, whichever way the ground slopes through the
/// lattice) and no Glacier's ice is over it. The first two numbers of `dice` are not the point's: it takes three.
pub(crate) fn anchor_in_cube(
    map: &WorldMap,
    dice: &mut Dice,
    cell: [i32; 3],
    edge: i32,
) -> Option<Anchor> {
    let edge = f64::from(edge);
    let low = cell.map(|c| f64::from(c) * edge);
    let point: [f64; 3] = std::array::from_fn(|k| low[k] + dice.next() * edge);
    let length = distance(point);
    if length < edge {
        return None;
    }
    let anchor = ground_at(map, point.map(|c| c / length));
    (0..3)
        .all(|k| anchor.point[k] >= low[k] && anchor.point[k] < low[k] + edge)
        .then_some(anchor)
        .filter(|anchor| !iced(map, anchor))
}

/// Whether the water of a river or a lake is within `band` Voxels of the ground in the direction
/// `up` (a shape that skips water is not placed there).
pub(crate) fn near_water(map: &WorldMap, up: [f64; 3], band: f64) -> bool {
    let metres = band / v(1.0);
    Near::build(map, &[up], 1.0).is_some_and(|near| near.within(up, metres))
}

/// How many of a Biome's layers the sides of a shape step along at most.
pub(crate) const LAYERS: usize = 8;

/// The depths below its own top at which the sides of a shape of a Biome step, in Voxels: the ends
/// of the Biome's strata (the surface, the subsoil, the bands: `strata`, to the bedrock's), at
/// most [`LAYERS`] of them, then [`BEDROCK_LAYER`] apart down to the shape's foot, which the
/// shape's `layer` adds (it does not store them).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Layers {
    ends: [f32; LAYERS],
    n: u8,
}

/// How thick the layers below the Biome's strata are, in Voxels: 8 m.
pub(crate) const BEDROCK_LAYER: f64 = v(8.0);

impl Layers {
    pub(crate) fn of(biome: BiomeId) -> Layers {
        let strata = &biomes::table().get(biome).strata;
        let mut ends = [0f32; LAYERS];
        let mut n = 0;
        for &(end, _) in strata.iter().take(LAYERS) {
            ends[n] = end as f32;
            n += 1;
        }
        Layers { ends, n: n as u8 }
    }

    /// The number of the layer at `depth` below the shape's top (0 on top).
    pub(crate) fn index(&self, depth: f64) -> u32 {
        let n = usize::from(self.n);
        let found = self.ends[..n]
            .iter()
            .take_while(|&&e| f64::from(e) <= depth);
        let counted = found.count();
        if counted < n || n == 0 {
            return counted as u32;
        }
        let last = f64::from(self.ends[n - 1]);
        n as u32 + ((depth - last) / BEDROCK_LAYER) as u32
    }
}

/// A number in `[-1, 1)` for layer `layer` of the site `salt`: how far that layer's side stands out
/// of the shape's nominal one (a hard layer stands out and a soft one is cut back).
pub(crate) fn layer_step(salt: u64, layer: u32) -> f64 {
    let draw = hash(salt, [layer as i32, 7, 11]) >> 11;
    (draw as f64) * (2.0 / 9_007_199_254_740_992.0) - 1.0
}

/// The unit vector `a` crossed with `b`.
pub(crate) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(crate) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(crate) fn plus(a: [f64; 3], b: [f64; 3], by: f64) -> [f64; 3] {
    std::array::from_fn(|k| a[k] + b[k] * by)
}

pub(crate) fn minus(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}
