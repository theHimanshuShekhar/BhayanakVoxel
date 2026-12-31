//! The fill of plain ground bricks in whole numbers (#562). **This code is the definition**; the
//! GPU shader (`render`'s `fill.wgsl`) copies it, and gives the same bytes.
//!
//! It takes the ground's height at the points of the height tiles (see [`crate::heights`]), and
//! at every [`STEP`]th point a [`Column`]: the Biomes there, what rules their top, and the bed
//! whose colour layers the rock shows. A brick is placed among the points by its eight corner
//! Voxels ([`Place`]), and each Voxel blends between them. No river, lake, sea, Glacier, Cave or
//! Formation is here: `Planet::plain` says which regions have none.
//!
//! Units: a place along a face in 1/65536 point of the brick's level; heights and altitudes in
//! 1/256 Voxel of level 0 over the sea.

use std::collections::BTreeMap;

use brick_store::{Brick, BrickCoord, Material, VoxelMask};

use crate::biomes;
use crate::fixed::mix;
use crate::heights::{TileHeights, TileKey};
use crate::strata::whole;
use crate::world_map::voxels;

/// Points between two columns that are asked about their Biomes and beds.
pub const STEP: usize = 4;
/// Columns along a tile's side, its far edge included.
pub const SIDE: usize = 64 / STEP + 1;
/// Words of one Biome's row in [`rows`].
pub const ROW_WORDS: usize = 32;
const LAYERS_MOST: usize = 6;
const BANDS_MOST: usize = 8;
/// One point, in the units of a [`Place`].
pub const CELL: i64 = 1 << 16;

/// [`Column::flags`]: steep ground strips this column to its rock.
pub const ROCKY: u32 = 1;
/// [`Column::flags`]: cold enough for snow, where the ground is above the snowline.
pub const COLD: u32 = 2;

pub const DEEP_ROCK: u16 = 13;
pub const SNOW: u16 = 14;
/// In Voxels.
pub const STRATA_DEPTH: i32 = voxels(48.0);
pub const SNOW_DEPTH: i32 = biomes::SNOW_DEPTH;
/// The snowline in 1/256 Voxel.
pub const SNOWLINE: i32 = voxels(biomes::SNOWLINE_METRES) * 256;
/// The depth, in Voxels, above which the Biomes' wide border moves a column's top.
pub const FRAYED_DEPTH: i32 = voxels(2.0);

/// What is known of one column of the ground, as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Column {
    /// The column's own Biome, the Biome of its top (in bits 8 to 15), and [`ROCKY`] and
    /// [`COLD`] from bit 16.
    pub flags: u32,
    /// The height, in 1/256 Voxel, from which the top Biome's turf grows.
    pub turf_from: i32,
    /// The bed whose colour layers the rock shows, or -1.
    pub site: i32,
    /// How far the bed's layers are raised here, in 1/256 Voxel.
    pub dip: i32,
}

/// The Biomes' ground as the fill and the shader read it, [`ROW_WORDS`] words a Biome: the count
/// of layers, the count of colour band pairs, where the subsoil ends, the bedrock, the turf's
/// depth and Material (-1 with no turf), two words unused, the layers' ends and Materials, and the
/// band pairs (hard, and soft from bit 16). Depths are in 1/256 Voxel.
pub fn rows() -> Vec<i32> {
    let table = biomes::table();
    let mut out = Vec::new();
    for id in table.ids() {
        let row = table.get(id);
        assert!(row.strata.len() <= LAYERS_MOST && row.bands.len() <= BANDS_MOST);
        let mut words = [0_i32; ROW_WORDS];
        words[0] = row.strata.len() as i32;
        words[1] = row.bands.len() as i32;
        words[2] = row.strata[1].0 * 256;
        words[3] = i32::from(row.bedrock.0);
        (words[4], words[5]) = row.turf.map_or((-1, -1), |turf| {
            (
                (turf.depth * 256.0).round() as i32,
                i32::from(turf.material.0),
            )
        });
        for (k, &(end, material)) in row.strata.iter().enumerate() {
            words[8 + k] = end * 256;
            words[8 + LAYERS_MOST + k] = i32::from(material.0);
        }
        for (k, &(hard, soft)) in row.bands.iter().enumerate() {
            words[8 + 2 * LAYERS_MOST + k] = i32::from(hard.0) | i32::from(soft.0) << 16;
        }
        out.extend(words);
    }
    out
}

/// `atan(x)` from IEEE basic operations only, so that it is the same everywhere (ADR 0003): the
/// angle is halved twice, then the series.
fn atan(x: f64) -> f64 {
    let half = |x: f64| x / (1.0 + (1.0 + x * x).sqrt());
    let t = half(half(x));
    let square = t * t;
    let series = (0..11)
        .rev()
        .fold(0.0, |sum, k| 1.0 / f64::from(2 * k + 1) - square * sum);
    4.0 * t * series
}

/// Where a brick is among the points of the height tiles.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// The corner Voxels, `x` fastest: along the face's two axes from `origin`, the altitude, 0.
    pub corners: [[i32; 4]; 8],
    /// The point that the corners' places are counted from.
    pub origin: [i32; 2],
    pub face: u32,
    pub level: u32,
}

impl Place {
    /// Where the brick at `coord` of mip `level` is, on a sea sphere of radius `sea` Voxels.
    pub fn new(sea: f64, level: u8, coord: BrickCoord) -> Place {
        Place::with(sea, level, coord, |along, major| atan(along / major))
    }

    /// [`Place::new`] for each of `coords`. Bricks near each other ask for the same angles again
    /// and again, and each is worked only once: much faster, and the same places.
    pub fn many(sea: f64, level: u8, coords: &[BrickCoord]) -> Vec<Place> {
        const KEPT_BITS: u32 = 12;
        // (along, major, angle). No point has a `major` of 0, as an empty entry has.
        let mut kept = vec![(0_u64, 0_u64, 0.0_f64); 1 << KEPT_BITS];
        (coords.iter())
            .map(|&coord| {
                Place::with(sea, level, coord, |along, major| {
                    let key = (along.to_bits(), major.to_bits());
                    let mixed = (key.0 ^ key.1.rotate_left(29)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
                    let entry = &mut kept[(mixed >> (64 - KEPT_BITS)) as usize];
                    if (entry.0, entry.1) != key {
                        *entry = (key.0, key.1, atan(along / major));
                    }
                    entry.2
                })
            })
            .collect()
    }

    /// The place, with `angle` for `atan(along / major)`.
    fn with(
        sea: f64,
        level: u8,
        coord: BrickCoord,
        mut angle: impl FnMut(f64, f64) -> f64,
    ) -> Place {
        let size = f64::from(1u32 << level);
        let first: [f64; 3] = coord
            .0
            .map(|c| f64::from(c) * 8.0 * size + (size - 1.0) / 2.0);
        let middle: [f64; 3] = first.map(|f| f + 3.5 * size);
        let major = (0..3).fold(0, |m, a| {
            if middle[a].abs() > middle[m].abs() {
                a
            } else {
                m
            }
        });
        let face = (2 * major + usize::from(middle[major] < 0.0)) as u32;
        let scale = sea / size * CELL as f64;
        let mut at = [[0_i64; 3]; 8];
        for (i, corner) in at.iter_mut().enumerate() {
            let p: [f64; 3] =
                std::array::from_fn(|a| first[a] + f64::from((i >> a & 1) as u8) * 7.0 * size);
            let mut along =
                |a: usize| (angle(p[(major + a) % 3], p[major].abs()) * scale).round() as i64;
            let radius = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            *corner = [along(1), along(2), ((radius - sea) * 256.0).round() as i64];
        }
        let origin: [i64; 2] = std::array::from_fn(|a| {
            at.iter().map(|c| c[a]).min().unwrap_or(0).div_euclid(CELL) - 1
        });
        Place {
            corners: at.map(|c| {
                [
                    (c[0] - origin[0] * CELL) as i32,
                    (c[1] - origin[1] * CELL) as i32,
                    c[2] as i32,
                    0,
                ]
            }),
            origin: origin.map(|o| o as i32),
            face,
            level: u32::from(level),
        }
    }

    /// The tiles whose points the brick's Voxels blend between: at most four.
    pub fn tiles(&self) -> Vec<TileKey> {
        let span: [(i32, i32); 2] = std::array::from_fn(|a| {
            let cells = self.corners.map(|c| self.origin[a] + (c[a] >> 16));
            let (low, high) = (
                cells.iter().copied().min().unwrap_or(0),
                cells.iter().copied().max().unwrap_or(0),
            );
            // The next point too, and one for the blend's rounding.
            ((low - 1).div_euclid(64), (high + 2).div_euclid(64))
        });
        let mut out = Vec::new();
        for y in span[1].0..=span[1].1 {
            for x in span[0].0..=span[0].1 {
                out.push(TileKey {
                    face: self.face as u8,
                    level: self.level as u8,
                    at: [x, y],
                });
            }
        }
        out
    }
}

/// The heights and columns that bricks are filled from.
pub trait Ground {
    /// The ground, without any Glacier's ice, at point `(i, j)` of `tile`, `i` and `j` below 64.
    fn height(&self, tile: TileKey, i: usize, j: usize) -> i32;
    /// The column at point `(i * STEP, j * STEP)` of `tile`, `i` and `j` below [`SIDE`].
    fn column(&self, tile: TileKey, i: usize, j: usize) -> Column;
}

/// What a brick holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Filled {
    Air,
    /// Every Voxel is this Material.
    Solid(u16),
    /// The Material of each Voxel, `x` fastest, 0 for air.
    Mixed(Box<[u16; 512]>),
}

impl Filled {
    pub fn of(voxels: &[u16; 512]) -> Filled {
        if voxels.iter().all(|&v| v == voxels[0]) {
            match voxels[0] {
                0 => Filled::Air,
                material => Filled::Solid(material),
            }
        } else {
            Filled::Mixed(Box::new(*voxels))
        }
    }

    pub fn brick(&self) -> Brick {
        match self {
            Filled::Air => Brick::AIR,
            &Filled::Solid(material) => Brick::solid(Material(material)),
            Filled::Mixed(voxels) => {
                let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
                for (i, &voxel) in voxels.iter().enumerate() {
                    if voxel == 0 {
                        continue;
                    }
                    let material = Material(voxel);
                    let at = masks
                        .iter()
                        .position(|m| m.0 == material)
                        .unwrap_or_else(|| {
                            masks.push((material, [0; 8]));
                            masks.len() - 1
                        });
                    masks[at].1[i / 64] |= 1 << (i % 64);
                }
                Brick::from_masks(&masks)
            }
        }
    }
}

/// `from` moved `t` sevenths of the way to `to`.
fn mix7(from: i32, to: i32, t: i32) -> i32 {
    let d = i64::from(to) - i64::from(from);
    from + (d * i64::from(t)).div_euclid(7) as i32
}

/// The place of Voxel `local` of the brick.
fn voxel_at(place: &Place, local: [i32; 3]) -> [i32; 3] {
    std::array::from_fn(|k| {
        let c = |i: usize| place.corners[i][k];
        let x = |i: usize| mix7(c(i), c(i + 1), local[0]);
        let y = |i: usize| mix7(x(i), x(i + 2), local[1]);
        mix7(y(0), y(4), local[2])
    })
}

/// The blend of four values at `(u, v)`, both in 1/65536.
fn blend4(a: [i32; 4], u: u32, v: u32) -> i32 {
    let a = a.map(i64::from);
    let (u, v) = (i64::from(u), i64::from(v));
    let low = a[0] * (CELL - u) + a[1] * u;
    let high = a[2] * (CELL - u) + a[3] * u;
    ((low * (CELL - v) + high * v) >> 32) as i32
}

/// The height and the column's words at the place `at` of a brick.
fn ground_at(place: &Place, ground: &impl Ground, at: [i32; 3]) -> (i32, Column) {
    let cell: [i32; 2] = std::array::from_fn(|a| place.origin[a] + (at[a] >> 16));
    let [u, v] = [at[0] as u32 & 0xffff, at[1] as u32 & 0xffff];
    let tile_of = |g: [i32; 2]| TileKey {
        face: place.face as u8,
        level: place.level as u8,
        at: g.map(|g| g.div_euclid(64)),
    };
    let heights = std::array::from_fn(|n| {
        let g = [cell[0] + (n & 1) as i32, cell[1] + (n >> 1) as i32];
        let [i, j] = g.map(|g| g.rem_euclid(64) as usize);
        ground.height(tile_of(g), i, j)
    });
    // The columns are every STEPth point: the four round this place, within its tile.
    let tile = tile_of(cell);
    let step = STEP as i32;
    let within = cell.map(|g| g.rem_euclid(64));
    let [i, j] = within.map(|c| (c / step) as usize);
    let [du, dv] = [(within[0] % step, u), (within[1] % step, v)]
        .map(|(c, f)| (((c as u32) << 16) + f) / STEP as u32);
    let columns: [Column; 4] =
        std::array::from_fn(|n| ground.column(tile, i + (n & 1), j + (n >> 1)));
    let mut near = columns[usize::from(du >= 32768) + 2 * usize::from(dv >= 32768)];
    if near.site >= 0 && columns.iter().all(|c| c.site == near.site) {
        near.dip = blend4(columns.map(|c| c.dip), du, dv);
    }
    (blend4(heights, u, v), near)
}

/// The Material of the beds' colour layers at altitude `alt`, for the Biome row `row`.
fn banded(bed: &[i32], row: &[i32], alt: i32) -> u16 {
    let key = |at: usize| u64::from(bed[at] as u32) | u64::from(bed[at + 1] as u32) << 32;
    let pair = whole::pair(key(6), bed[4] as u32, bed[5] as u32, alt.wrapping_mul(16));
    let half = pair.soft >> 1;
    let hard = pair.u >= half && pair.u <= (1 << 24) - half;
    let hash = mix(key(11) ^ u64::from(pair.index as u32));
    let pick = (((mix(hash) >> 32) * u64::from(row[1] as u32)) >> 32) as usize;
    let both = row[8 + 2 * LAYERS_MOST + pick] as u32;
    (if hard { both } else { both >> 16 }) as u16
}

/// The Material of the ground `depth` (above 0) under its top, at altitude `alt`.
fn material(
    rows: &[i32],
    beds: &[i32],
    column: Column,
    height: i32,
    depth: i32,
    alt: i32,
    cut: i32,
) -> u16 {
    if depth >= STRATA_DEPTH * 256 {
        return DEEP_ROCK;
    }
    let flags = column.flags >> 16;
    let rocky = flags & ROCKY != 0;
    let id = if !rocky && depth < cut {
        column.flags >> 8 & 255
    } else {
        column.flags & 255
    };
    let row = &rows[id as usize * ROW_WORDS..][..ROW_WORDS];
    let bed = (column.site >= 0 && row[1] > 0)
        .then(|| &beds[column.site as usize * whole::BED_WORDS..][..whole::BED_WORDS]);
    let layers = |bed: &[i32]| banded(bed, row, alt.wrapping_sub(column.dip));
    if rocky && depth < row[2] {
        return bed.map_or(row[3] as u16, layers);
    }
    if flags & COLD != 0 && depth < SNOW_DEPTH * 256 && height >= SNOWLINE {
        return SNOW;
    }
    if depth < row[4] && height >= column.turf_from {
        return row[5] as u16;
    }
    if depth >= row[2]
        && let Some(bed) = bed
    {
        return layers(bed);
    }
    (0..row[0] as usize)
        .find(|&k| depth < row[8 + k])
        .map_or(DEEP_ROCK, |k| row[8 + LAYERS_MOST + k] as u16)
}

/// Fills the brick at `place`. `rows` is [`rows`], `beds` the beds' words
/// (`strata::whole::Tables::beds`).
pub fn fill(rows: &[i32], beds: &[i32], place: &Place, ground: &impl Ground) -> Filled {
    let size = 1_i32 << place.level;
    let cut = FRAYED_DEPTH.max(size) * 256;
    if over_the_ground(place, ground) {
        return Filled::Air;
    }
    let voxels: [u16; 512] = std::array::from_fn(|n| {
        let local = [n & 7, n >> 3 & 7, n >> 6].map(|c| c as i32);
        let at = voxel_at(place, local);
        let (height, column) = ground_at(place, ground, at);
        let depth = height - at[2];
        if depth <= 0 {
            return 0;
        }
        // A coarse Voxel with air over it shows the top of the ground within it.
        let shown = if place.level > 0 && depth <= size * 256 {
            1
        } else {
            depth
        };
        material(rows, beds, column, height, shown, at[2], cut)
    });
    Filled::of(&voxels)
}

/// Is the lowest Voxel of the brick at or over all the ground it can read? Then it is all air, and
/// its 512 Voxels need no work. A Voxel is between the brick's corners, and reads the four points
/// round it.
fn over_the_ground(place: &Place, ground: &impl Ground) -> bool {
    let ends = |k: usize| {
        let all = place.corners.map(|c| c[k]);
        (
            all.into_iter().fold(i32::MAX, i32::min),
            all.into_iter().fold(i32::MIN, i32::max),
        )
    };
    let lowest = ends(2).0;
    let [x, y] = [0, 1].map(|a| {
        let (low, high) = ends(a);
        place.origin[a] + (low >> 16)..=place.origin[a] + (high >> 16) + 1
    });
    y.into_iter().all(|y| {
        x.clone().all(|x| {
            let g = [x, y];
            let tile = TileKey {
                face: place.face as u8,
                level: place.level as u8,
                at: g.map(|g| g.div_euclid(64)),
            };
            let [i, j] = g.map(|g| g.rem_euclid(64) as usize);
            ground.height(tile, i, j) <= lowest
        })
    })
}

/// Heights and columns made on the CPU: the ground that [`fill`] reads when no GPU does. It takes
/// the ground and never a Glacier's ice over it.
#[derive(Default)]
pub struct Made(pub BTreeMap<TileKey, (TileHeights, Vec<Column>)>);

impl Ground for Made {
    fn height(&self, tile: TileKey, i: usize, j: usize) -> i32 {
        self.0[&tile].0.ground[j * 64 + i]
    }

    fn column(&self, tile: TileKey, i: usize, j: usize) -> Column {
        self.0[&tile].1[j * SIDE + i]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bricks_placed_together_are_placed_as_one_by_one() {
        let sea = 2_000_000.0;
        // Round a cube's edge, where the major axis changes, at three levels.
        for level in [0, 3, 8] {
            let edge = (sea / 2.0_f64.sqrt() / 8.0) as i32 >> level;
            let coords: Vec<BrickCoord> = (0..1000)
                .map(|n| BrickCoord([edge - 5 + n % 10, edge - 5 + n / 10 % 10, n / 100 - 5]))
                .collect();
            let one_by_one: Vec<Place> = (coords.iter())
                .map(|&c| Place::new(sea, level, c))
                .collect();
            assert_eq!(Place::many(sea, level, &coords), one_by_one);
        }
    }

    fn made(column: Column, ground: i32, ice: i32, place: &Place) -> Made {
        Made(
            place
                .tiles()
                .into_iter()
                .map(|key| {
                    let heights = TileHeights {
                        ground: vec![ground; 4096],
                        ice: vec![ice; 4096],
                    };
                    (key, (heights, vec![column; SIDE * SIDE]))
                })
                .collect(),
        )
    }

    #[test]
    fn the_fill_stops_at_the_ground_under_a_glacier() {
        let sea = 2_000_000.0;
        let place = Place::new(sea, 0, BrickCoord([250_000, 0, 0]));
        let column = Column {
            site: -1,
            turf_from: i32::MAX,
            ..Column::default()
        };
        // The brick is at altitude 0 to 7 Voxels: the ground is at 3, the ice at 1000.
        let filled = fill(
            &rows(),
            &[],
            &place,
            &made(column, 3 * 256 + 128, 1000 * 256, &place),
        );
        let Filled::Mixed(voxels) = filled else {
            panic!("the ground is in the brick: {filled:?}");
        };
        assert!(voxels[0] != 0, "solid at the bottom");
        assert!(voxels[7] == 0, "air over the ground, though under the ice");
    }
}
