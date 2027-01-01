//! The fill of plain ground bricks in whole numbers (#562). **This code is the definition**; the
//! GPU shader (`render`'s `fill.wgsl`) copies it, and gives the same bytes.
//!
//! It takes the ground's height at the points of the height tiles (see [`crate::heights`]), and
//! at every [`STEP`]th point a [`Column`]: the Biomes there, what rules their top, and the bed
//! whose colour layers the rock shows. A brick is placed among the points by its eight corner
//! Voxels ([`Place`]), and each Voxel blends between them. A Voxel over the ground and under sea
//! level is the sea's water, or its ice. No river, lake, Glacier, Cave or Formation is here:
//! `Planet::plain` says which regions have none.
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
/// [`Column::flags`], from this bit up: the noise of the patches that a reef grows in, from 0 to
/// [`PATCH_ONE`] - 1. It is blended between the four columns round a Voxel.
pub const PATCH_SHIFT: u32 = 18;
pub const PATCH_ONE: u32 = 1 << (32 - PATCH_SHIFT);
/// A reef grows where the blended noise is under this: in 0.6 of [`PATCH_ONE`].
pub const REEF_PATCHES: u32 = PATCH_ONE * 6 / 10;
pub const REEF: u16 = 66;

pub const DEEP_ROCK: u16 = 13;
pub const SNOW: u16 = 14;
pub const ICE: u16 = 15;
pub const WATER: u16 = brick_store::WATER_MATERIAL.0;
/// Thickness of the ice on the top of a sea that freezes, in Voxels: 0.6 m.
pub const ICE_THICKNESS: i32 = voxels(0.6);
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
/// depth and Material (-1 with no turf), whether its sea freezes (0 or 1), how deep its sea has
/// reefs (0 with none), the layers' ends and Materials, and the band pairs (hard, and soft from bit 16). Depths are in 1/256 Voxel.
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
        words[6] = i32::from(row.sea_ice);
        words[7] = row.reef_depth * 256;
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

/// The cube face of the brick at `coord` of mip `level`: the face that its middle is over.
pub(crate) fn face(level: u8, coord: BrickCoord) -> usize {
    let size = f64::from(1u32 << level);
    let middle: [f64; 3] = coord
        .0
        .map(|c| f64::from(c) * 8.0 * size + (size - 1.0) / 2.0 + 3.5 * size);
    let major = (0..3).fold(0, |m, a| {
        if middle[a].abs() > middle[m].abs() {
            a
        } else {
            m
        }
    });
    2 * major + usize::from(middle[major] < 0.0)
}

/// The point `p`, in Voxels from the centre, along the two axes of `face`, `scale` to a radian,
/// with `angle` for `atan(along / major)`.
fn along(
    face: usize,
    p: [f64; 3],
    scale: f64,
    angle: &mut impl FnMut(f64, f64) -> f64,
) -> [i64; 2] {
    let major = face / 2;
    [1, 2].map(|a| (angle(p[(major + a) % 3], p[major].abs()) * scale).round() as i64)
}

/// The first and the last point that the Voxels of `face` within the box from `low` to `high`
/// are at or after, along each axis of the face. Each place along an axis rises or falls with
/// each axis of the box, so the corners bound it.
pub(crate) fn cells_over(
    sea: f64,
    level: u8,
    face: usize,
    low: [f64; 3],
    high: [f64; 3],
) -> [[i64; 2]; 2] {
    let scale = sea / f64::from(1u32 << level) * CELL as f64;
    let mut out = [[i64::MAX, i64::MIN]; 2];
    for i in 0..8 {
        let p = std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] });
        let at = along(face, p, scale, &mut |along, major| atan(along / major));
        for (range, at) in out.iter_mut().zip(at) {
            let cell = at.div_euclid(CELL);
            *range = [range[0].min(cell), range[1].max(cell)];
        }
    }
    out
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
        let face = face(level, coord);
        let scale = sea / size * CELL as f64;
        let mut at = [[0_i64; 3]; 8];
        for (i, corner) in at.iter_mut().enumerate() {
            let p: [f64; 3] =
                std::array::from_fn(|a| first[a] + f64::from((i >> a & 1) as u8) * 7.0 * size);
            let [first_axis, second_axis] = along(face, p, scale, &mut angle);
            let radius = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
            *corner = [
                first_axis,
                second_axis,
                ((radius - sea) * 256.0).round() as i64,
            ];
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
            face: face as u32,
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

/// The most, in Voxels, that [`voxel_at`]'s altitude lies under the Voxel's own: the corners are
/// rounded to 1/256 and each of the three blends rounds down.
pub(crate) const ALT_ROUNDING: f64 = 4.0 / 256.0;

/// The place of Voxel `local` of the brick.
pub(crate) fn voxel_at(place: &Place, local: [i32; 3]) -> [i32; 3] {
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
    (blend4(heights, u, v), column_at(place, ground, at))
}

/// The column's words at the place `at` of a brick.
pub(crate) fn column_at(place: &Place, ground: &impl Ground, at: [i32; 3]) -> Column {
    let cell: [i32; 2] = std::array::from_fn(|a| place.origin[a] + (at[a] >> 16));
    let [u, v] = [at[0] as u32 & 0xffff, at[1] as u32 & 0xffff];
    // The columns are every STEPth point: the four round this place, within its tile.
    let tile = TileKey {
        face: place.face as u8,
        level: place.level as u8,
        at: cell.map(|g| g.div_euclid(64)),
    };
    let step = STEP as i32;
    let within = cell.map(|g| g.rem_euclid(64));
    let [i, j] = within.map(|c| (c / step) as usize);
    let [du, dv] = [(within[0] % step, u), (within[1] % step, v)]
        .map(|(c, f)| (((c as u32) << 16) + f) / STEP as u32);
    let columns: [Column; 4] =
        std::array::from_fn(|n| ground.column(tile, i + (n & 1), j + (n >> 1)));
    between(columns, du, dv)
}

/// The column at `(du, dv)`, both in 1/65536, between four: the nearest one's words, with the
/// reefs' noise blended, and the bed's dip too where the four are of one bed.
fn between(four: [Column; 4], du: u32, dv: u32) -> Column {
    let mut near = four[usize::from(du >= 32768) + 2 * usize::from(dv >= 32768)];
    if near.site >= 0 && four.iter().all(|c| c.site == near.site) {
        near.dip = blend4(four.map(|c| c.dip), du, dv);
    }
    let patch = blend4(four.map(|c| (c.flags >> PATCH_SHIFT) as i32), du, dv);
    near.flags = near.flags & ((1 << PATCH_SHIFT) - 1) | (patch as u32) << PATCH_SHIFT;
    near
}

/// The 64-bit word of `bed` from `at`.
fn bed_key(bed: &[i32], at: usize) -> u64 {
    u64::from(bed[at] as u32) | u64::from(bed[at + 1] as u32) << 32
}

/// The pair of layers of `bed` at altitude `alt`, in 1/256 Voxel.
fn bed_pair(bed: &[i32], alt: i32) -> whole::Pair {
    let w = alt.wrapping_mul(16);
    whole::pair(bed_key(bed, 6), bed[4] as u32, bed[5] as u32, w)
}

/// The Material of the beds' colour layers at altitude `alt`, for the Biome row `row`.
fn banded(bed: &[i32], row: &[i32], alt: i32) -> u16 {
    let pair = bed_pair(bed, alt);
    let half = pair.soft >> 1;
    let hard = pair.u >= half && pair.u <= (1 << 24) - half;
    let hash = mix(bed_key(bed, 11) ^ u64::from(pair.index as u32));
    let pick = (((mix(hash) >> 32) * u64::from(row[1] as u32)) >> 32) as usize;
    let both = row[8 + 2 * LAYERS_MOST + pick] as u32;
    (if hard { both } else { both >> 16 }) as u16
}

/// The Material of the ground `depth` (above 0) under its top, at altitude `alt`.
pub(crate) fn material(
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
    // A reef in patches on the shallow floor of a warm sea, in its surface layer.
    if depth < row[8]
        && height < 0
        && height > -row[7]
        && column.flags >> PATCH_SHIFT < REEF_PATCHES
    {
        return REEF;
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

/// The Material of Voxel `local` of the brick at `place`, 0 for air: **the definition** of the
/// fill. `rows` is [`rows`], `beds` the beds' words (`strata::whole::Tables::beds`).
pub(crate) fn voxel(
    rows: &[i32],
    beds: &[i32],
    place: &Place,
    ground: &impl Ground,
    local: [i32; 3],
) -> u16 {
    let at = voxel_at(place, local);
    let (height, column) = ground_at(place, ground, at);
    shown(rows, beds, place.level, column, height, at[2])
}

/// [`voxel`] once the ground at the Voxel is known.
fn shown(rows: &[i32], beds: &[i32], level: u32, column: Column, height: i32, alt: i32) -> u16 {
    let size = 1_i32 << level;
    let depth = height - alt;
    if depth <= 0 {
        return over_ground(rows, level, column, alt);
    }
    let depth = seen_depth(level, depth);
    let cut = FRAYED_DEPTH.max(size) * 256;
    material(rows, beds, column, height, depth, alt, cut)
}

/// How far under sea level, in 1/256 Voxel, a sea that freezes is ice: [`ICE_THICKNESS`], and a
/// whole Voxel of a coarse level that is thicker, so that the ice at the top is seen.
pub(crate) fn ice_depth(level: u32) -> i32 {
    ICE_THICKNESS.max(1 << level) * 256
}

/// The Material of a Voxel of `level` at altitude `alt` that is over the ground: air, and under
/// the sea's level water, with ice at the top of a sea that freezes.
pub(crate) fn over_ground(rows: &[i32], level: u32, column: Column, alt: i32) -> u16 {
    if alt >= 0 {
        return 0;
    }
    let freezes = rows[(column.flags & 255) as usize * ROW_WORDS + 6] != 0;
    if freezes && alt >= -ice_depth(level) {
        ICE
    } else {
        WATER
    }
}

/// The depth whose Material a Voxel of `level` shows, `depth` (above 0) under the ground: a
/// coarse Voxel with air over it shows the top of the ground within it.
pub(crate) fn seen_depth(level: u32, depth: i32) -> i32 {
    if level > 0 && depth <= 256 << level {
        1
    } else {
        depth
    }
}

/// The least depth, in 1/256 Voxel, from which every Voxel of `level` in the ground is deep rock.
pub(crate) fn deep_from(level: u32) -> i32 {
    (STRATA_DEPTH * 256).max((256 << level) + 1)
}

/// The most points along a side of the patch of one brick: its eight Voxels span 17 at most.
const PATCH: usize = 24;
const PATCH_COLUMNS: usize = PATCH / STEP + 3;

/// Where the altitude `alt` is in the beds' layers: the pair, and whether it is in the soft layer
/// under the hard one, in the hard one or in the soft one over it. It never goes back as the
/// altitude rises, so two altitudes with the same answer have it at every altitude between.
///
/// Why: in [`whole::pair`], `index × 2²⁴ + f` never falls as `w` rises. The boundary under pair
/// `k` is `k × 2²⁴ + jitter(k)`, with a jitter of at most 0.3 × 2²⁴, so the boundaries rise, and
/// the pair is the one between whose boundaries that sum is. Within a pair `u` never falls, and
/// the zone counts the two limits that `u` is past. This needs `alt × 16` to fit an `i32`: 52 km
/// each way, far over any ground.
fn bed_zone(bed: &[i32], alt: i32) -> (i32, u8) {
    let pair = bed_pair(bed, alt);
    let half = pair.soft >> 1;
    let zone = u8::from(pair.u >= half) + u8::from(pair.u > (1 << 24) - half);
    (pair.index, zone)
}

/// The one Material of every Voxel of a brick in the ground under `columns`, if the rules for the
/// top of the ground and the beds' layers cannot tell them apart. The Voxels are at the altitudes
/// `bottom` to `top`, all under the ground, which is at `lowest` to `highest`.
fn one_stratum(
    rows: &[i32],
    beds: &[i32],
    columns: &[Column],
    level: u32,
    (bottom, top): (i32, i32),
    (lowest, highest): (i32, i32),
) -> Option<u16> {
    let size = 1_i32 << level;
    let (least, most) = (lowest.saturating_sub(top), highest.saturating_sub(bottom));
    let own = columns[0].flags & 255;
    let row = &rows[own as usize * ROW_WORDS..][..ROW_WORDS];
    // Below the top Biome's reach, the bare rock's and the turf's; and no Voxel is shown the top.
    let reach = (FRAYED_DEPTH.max(size) * 256).max(row[2]).max(row[4]);
    if least < reach || (level > 0 && least <= size * 256) {
        return None;
    }
    let snow = least < SNOW_DEPTH * 256 && highest >= SNOWLINE;
    // Under a Biome with beds, the columns must be of one bed, or all of none.
    let beds_show = row[1] > 0;
    let site = columns[0].site;
    if columns.iter().any(|c| {
        c.flags & 255 != own || (snow && c.flags >> 16 & COLD != 0) || (beds_show && c.site != site)
    }) {
        return None;
    }
    if beds_show && site >= 0 {
        if most >= STRATA_DEPTH * 256 {
            return None;
        }
        let bed = &beds[site as usize * whole::BED_WORDS..][..whole::BED_WORDS];
        let dips = columns.iter().map(|c| c.dip);
        let (flat, steep) = dips.fold((i32::MAX, i32::MIN), |(a, b), d| (a.min(d), b.max(d)));
        let low = bottom.wrapping_sub(steep);
        return (bed_zone(bed, low) == bed_zone(bed, top.wrapping_sub(flat)))
            .then(|| banded(bed, row, low));
    }
    let layer = |depth: i32| {
        if depth >= STRATA_DEPTH * 256 {
            return (row[0] as usize, DEEP_ROCK);
        }
        (0..row[0] as usize)
            .find(|&k| depth < row[8 + k])
            .map_or((row[0] as usize, DEEP_ROCK), |k| {
                (k, row[8 + LAYERS_MOST + k] as u16)
            })
    };
    let (first, last) = (layer(least), layer(most));
    (first == last).then_some(first.1)
}

/// The first point under the brick at `place`, and how many there are along each axis: its
/// corners bound every Voxel, and the next point each way.
fn span(place: &Place) -> ([i32; 2], [usize; 2]) {
    let span: [(i32, i32); 2] = std::array::from_fn(|a| {
        let cells = place.corners.map(|c| place.origin[a] + (c[a] >> 16));
        (
            cells.iter().copied().min().unwrap_or(0),
            cells.iter().copied().max().unwrap_or(0) + 1,
        )
    });
    let low = [span[0].0, span[1].0];
    let size = [span[0].1, span[1].1].map(|h| h as isize);
    let wide = std::array::from_fn(|a| (size[a] - low[a] as isize + 1) as usize);
    (low, wide)
}

/// The columns round the points of [`span`], in `held`: every STEPth point, each read from the
/// tile of the points before it, so that the far edge of the last tile is read as that tile's.
/// With them, the first of them in columns and how many there are along each axis.
fn columns_under<'a>(
    place: &Place,
    ground: &impl Ground,
    low: [i32; 2],
    wide: [usize; 2],
    held: &'a mut [Column; PATCH_COLUMNS * PATCH_COLUMNS],
) -> (&'a [Column], [i32; 2], [usize; 2]) {
    let step = STEP as i32;
    let first = low.map(|l| l.div_euclid(step));
    let count: [usize; 2] = std::array::from_fn(|a| {
        ((low[a] + wide[a] as i32 - 2).div_euclid(step) + 2 - first[a]) as usize
    });
    let per_tile = 64 / step;
    for y in 0..count[1] {
        for x in 0..count[0] {
            let at: [(i32, usize); 2] = std::array::from_fn(|a| {
                let n = [x, y][a] as i32;
                let k = first[a] + n;
                let tile = (k - i32::from(n > 0)).div_euclid(per_tile);
                (tile, (k - tile * per_tile) as usize)
            });
            let key = TileKey {
                face: place.face as u8,
                level: place.level as u8,
                at: [at[0].0, at[1].0],
            };
            held[y * count[0] + x] = ground.column(key, at[0].1, at[1].1);
        }
    }
    (&held[..count[0] * count[1]], first, count)
}

/// Whether `holds` for a column that a Voxel of the brick at `place` can take: `true` too for a
/// brick with too many columns round it to tell.
pub(crate) fn any_column(
    place: &Place,
    ground: &impl Ground,
    holds: impl Fn(&Column) -> bool,
) -> bool {
    let (low, wide) = span(place);
    if wide.iter().any(|&w| w > PATCH) {
        return true;
    }
    let mut held = [Column::default(); PATCH_COLUMNS * PATCH_COLUMNS];
    let (columns, ..) = columns_under(place, ground, low, wide, &mut held);
    columns.iter().any(holds)
}

/// The one Material of every Voxel of the brick at `place`, all of it in the ground, for any
/// ground from `lowest` to `highest`, if the columns round it can tell. For a brick whose ground
/// is not the fill's own, such as one by a river. `None` says nothing about the brick.
pub(crate) fn one_material(
    rows: &[i32],
    beds: &[i32],
    place: &Place,
    ground: &impl Ground,
    (lowest, highest): (i32, i32),
) -> Option<u16> {
    let alts = place.corners.map(|c| c[2]);
    let bottom = alts.iter().copied().min().unwrap_or(0);
    let top = alts.iter().copied().max().unwrap_or(0);
    let (low, wide) = span(place);
    if lowest <= top || wide.iter().any(|&w| w > PATCH) {
        return None;
    }
    if lowest.saturating_sub(top) >= deep_from(place.level) {
        return Some(DEEP_ROCK);
    }
    let mut held = [Column::default(); PATCH_COLUMNS * PATCH_COLUMNS];
    let (columns, ..) = columns_under(place, ground, low, wide, &mut held);
    one_stratum(
        rows,
        beds,
        columns,
        place.level,
        (bottom, top),
        (lowest, highest),
    )
}

/// Fills the brick at `place`: [`voxel`] for each of its Voxels, with the points it reads taken
/// from `ground` once, and a brick that is all one thing told without its Voxels.
pub fn fill(rows: &[i32], beds: &[i32], place: &Place, ground: &impl Ground) -> Filled {
    let (low, wide) = span(place);
    if wide.iter().any(|&w| w > PATCH) {
        return Filled::of(&std::array::from_fn(|n| {
            let local = [n & 7, n >> 3 & 7, n >> 6].map(|c| c as i32);
            voxel(rows, beds, place, ground, local)
        }));
    }
    let key = |g: [i32; 2]| TileKey {
        face: place.face as u8,
        level: place.level as u8,
        at: g,
    };
    let mut heights = [0_i32; PATCH * PATCH];
    let (mut least, mut most) = (i32::MAX, i32::MIN);
    for y in 0..wide[1] {
        for x in 0..wide[0] {
            let g = [low[0] + x as i32, low[1] + y as i32];
            let tile = key(g.map(|g| g.div_euclid(64)));
            let [i, j] = g.map(|g| g.rem_euclid(64) as usize);
            let height = ground.height(tile, i, j);
            heights[y * PATCH + x] = height;
            (least, most) = (least.min(height), most.max(height));
        }
    }
    let alts = place.corners.map(|c| c[2]);
    let (bottom, top) = (
        alts.iter().copied().min().unwrap_or(0),
        alts.iter().copied().max().unwrap_or(0),
    );
    // Over all the ground: air over the sea, and all water under its ice.
    if bottom >= most {
        if bottom >= 0 {
            return Filled::Air;
        }
        if top < -ice_depth(place.level) {
            return Filled::Solid(WATER);
        }
    }
    if least.saturating_sub(top) >= deep_from(place.level) {
        return Filled::Solid(DEEP_ROCK);
    }
    let step = STEP as i32;
    let mut held = [Column::default(); PATCH_COLUMNS * PATCH_COLUMNS];
    let (columns, first, count) = columns_under(place, ground, low, wide, &mut held);
    if least > top
        && let Some(material) = one_stratum(
            rows,
            beds,
            columns,
            place.level,
            (bottom, top),
            (least, most),
        )
    {
        return Filled::Solid(material);
    }
    let mut voxels = [0_u16; 512];
    for ly in 0..8 {
        for lx in 0..8 {
            // [`voxel_at`]: along the four edges first, then across the two faces.
            let ends: [[i32; 3]; 2] = std::array::from_fn(|f| {
                std::array::from_fn(|k| {
                    let c = |i: usize| place.corners[4 * f + i][k];
                    mix7(mix7(c(0), c(1), lx), mix7(c(2), c(3), lx), ly)
                })
            });
            for lz in 0..8 {
                let at: [i32; 3] = std::array::from_fn(|k| mix7(ends[0][k], ends[1][k], lz));
                let cell: [i32; 2] = std::array::from_fn(|a| place.origin[a] + (at[a] >> 16));
                let [u, v] = [at[0] as u32 & 0xffff, at[1] as u32 & 0xffff];
                let h = (cell[1] - low[1]) as usize * PATCH + (cell[0] - low[0]) as usize;
                let height = blend4(
                    [
                        heights[h],
                        heights[h + 1],
                        heights[h + PATCH],
                        heights[h + PATCH + 1],
                    ],
                    u,
                    v,
                );
                if height <= at[2] && at[2] >= 0 {
                    continue;
                }
                let [du, dv] = [(cell[0], u), (cell[1], v)]
                    .map(|(c, f)| (((c.rem_euclid(step) as u32) << 16) + f) / STEP as u32);
                let k = (cell[1].div_euclid(step) - first[1]) as usize * count[0]
                    + (cell[0].div_euclid(step) - first[0]) as usize;
                let four = [k, k + 1, k + count[0], k + count[0] + 1].map(|k| columns[k]);
                let near = between(four, du, dv);
                let n = lx as usize | (ly as usize) << 3 | (lz as usize) << 6;
                voxels[n] = shown(rows, beds, place.level, near, height, at[2]);
            }
        }
    }
    Filled::of(&voxels)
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

    /// The words of one bed with pairs `thickness` Voxels thick, its layers drawn from `seed`.
    fn bed_of(thickness: f64, seed: u64) -> [i32; whole::BED_WORDS] {
        let units = (thickness * 4096.0).round() as u64;
        let (key, bands) = (mix(seed), mix(!seed));
        let mut words = [0; whole::BED_WORDS];
        words[4] = units as i32;
        words[5] = ((1_u64 << 40) / units) as i32;
        words[6..8].copy_from_slice(&[key as i32, (key >> 32) as i32]);
        words[11..14].copy_from_slice(&[bands as i32, (bands >> 32) as i32, 1]);
        words
    }

    /// The beds' words of a Planet, and made up beds with pairs from half a Voxel to 40 Voxels.
    /// The Planet is the small test one: a whole World map takes minutes to make, for 40 rows.
    fn beds() -> Vec<[i32; whole::BED_WORDS]> {
        use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
        let map = WorldMap::with_radius(1, TEST_MAP_SIZE, TEST_RADIUS);
        let table = whole::Tables::new(&map).beds();
        let made = [0.5, 1.0, 2.5, 8.0, 40.0]
            .into_iter()
            .enumerate()
            .map(|(n, thickness)| bed_of(thickness, n as u64 + 1));
        made.chain(table.as_chunks::<{ whole::BED_WORDS }>().0.iter().copied())
            .collect()
    }

    /// The altitudes from `from`, over `pairs` pairs of `bed`, at which the zone changes. Every
    /// altitude is asked between two samples whose zones differ, and the zone may not go back.
    fn zone_changes(bed: &[i32], from: i32, pairs: i32) -> Vec<i32> {
        // One pair in units of altitude, and about 2,000 samples of it.
        let pair = bed[4] / 16;
        let stride = (pair / 2000).max(1);
        let mut out = Vec::new();
        let (mut at, mut zone) = (from, bed_zone(bed, from));
        while at < from + pairs * pair {
            let next = bed_zone(bed, at + stride);
            assert!(next >= zone, "back from {zone:?} to {next:?} at {at}");
            if next != zone {
                let mut last = zone;
                for alt in at + 1..=at + stride {
                    let here = bed_zone(bed, alt);
                    assert!(here >= last, "back from {last:?} to {here:?} at {alt}");
                    if here != last {
                        out.push(alt);
                    }
                    last = here;
                }
            }
            (at, zone) = (at + stride, next);
        }
        out
    }

    /// [`one_stratum`] rests on this, for every bed: the made up thin ones and every row of a
    /// Planet's table, under the sea, at it and 3 km over it.
    #[test]
    fn a_beds_zone_never_goes_back_as_the_altitude_rises() {
        for bed in beds() {
            for from in [-3_000_000, -40_000, 0, 7_680_000] {
                let changes = zone_changes(&bed, from, 6);
                // Six pairs of three zones, less the pairs that jitter makes long.
                assert!(changes.len() >= 6, "{} changes", changes.len());
            }
        }
    }

    /// Ground that is made up: a column everywhere but for its dip, and a height that steps a
    /// little from point to point.
    struct Stepped {
        column: Column,
        /// The dips run from `column.dip` to this much over it.
        spread: i32,
        height: i32,
    }

    impl Ground for Stepped {
        fn height(&self, _: TileKey, i: usize, j: usize) -> i32 {
            self.height + ((i * 3 + j * 5) % 7) as i32 * 64
        }

        fn column(&self, _: TileKey, i: usize, j: usize) -> Column {
            let along = ((i + 2 * j) % 5) as i32;
            Column {
                dip: self.column.dip + self.spread * along / 4,
                ..self.column
            }
        }
    }

    /// A brick of `level` among the first points of a tile, from altitude `bottom` to `top`.
    fn brick_between(level: u32, bottom: i32, top: i32) -> Place {
        let cell = CELL as i32;
        Place {
            corners: std::array::from_fn(|n| {
                [
                    cell / 3 + (n & 1) as i32 * 9 * cell + (n >> 1 & 1) as i32 * cell / 2,
                    cell / 5 + (n >> 1 & 1) as i32 * 9 * cell,
                    if n < 4 { bottom } else { top },
                    0,
                ]
            }),
            origin: [0, 0],
            face: 0,
            level,
        }
    }

    /// The one-bed shortcut gives the bytes of [`voxel`] for every Voxel: under every banded
    /// Biome, in thin beds and thick ones, with the columns' dips level and apart, and with the
    /// lowest and the highest altitude of the beds just under, at and just over a change of zone.
    #[test]
    fn a_brick_told_from_one_bed_has_the_bytes_of_its_voxels() {
        let rows = rows();
        let banded: Vec<u32> = (0..rows.len() / ROW_WORDS)
            .filter(|&id| rows[id * ROW_WORDS + 1] > 0)
            .map(|id| id as u32)
            .collect();
        assert!(!banded.is_empty(), "no Biome with colour bands");
        let all = beds();
        let (mut told, mut mixed) = (0, 0);
        for (n, bed) in all.iter().enumerate() {
            let id = banded[n % banded.len()];
            let row = &rows[id as usize * ROW_WORDS..][..ROW_WORDS];
            let level = (n % 3) as u32;
            let tall = (7 * 256) << level;
            // Deeper than the subsoil and the turf, and above the deep rock.
            let under = row[2].max(row[4]).max(FRAYED_DEPTH.max(1 << level) * 256) + 256;
            let changes = zone_changes(bed, -20_000, 4);
            for &change in changes.iter().step_by((changes.len() / 6).max(1)) {
                for (spread, e) in [0, 1, 600, 5000]
                    .into_iter()
                    .flat_map(|spread| [-1, 0, 1].map(|e| (spread, e)))
                {
                    let dip = 300 - spread / 2;
                    // The change at the low end of the beds' range, then at the high end.
                    let low = change + e + dip + spread;
                    let high = change + e + dip;
                    for (bottom, top) in [(low, low + tall), (high - tall, high)] {
                        let column = Column {
                            flags: id | id << 8,
                            turf_from: i32::MAX,
                            site: 0,
                            dip,
                        };
                        let ground = Stepped {
                            column,
                            spread,
                            height: top + under,
                        };
                        let place = brick_between(level, bottom, top);
                        let voxels = std::array::from_fn(|i| {
                            let local = [i & 7, i >> 3 & 7, i >> 6].map(|c| c as i32);
                            voxel(&rows, bed, &place, &ground, local)
                        });
                        let filled = fill(&rows, bed, &place, &ground);
                        assert!(
                            filled == Filled::of(&voxels),
                            "bed {n}, level {level}, {bottom} to {top}, dips {dip}+{spread}"
                        );
                        match filled {
                            Filled::Solid(_) => told += 1,
                            _ => mixed += 1,
                        }
                    }
                }
            }
        }
        // Both answers must have been met, or one of the two paths was not tried.
        assert!(
            told > 100 && mixed > 100,
            "{told} of one Material, {mixed} mixed"
        );
    }
}
