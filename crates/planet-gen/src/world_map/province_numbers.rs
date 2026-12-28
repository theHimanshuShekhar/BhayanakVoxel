//! The numbers of the terrain wave's look gate (#420, `docs/terrain.md` "The look gate"): what
//! the land of each Province kind is like on the map. The land's share over 30 and 45 degrees,
//! the spacing of its valleys, its lakes and its Glaciers' area.
//!
//! All of it is read from the map's own texels, a texel at a time, in pieces of [`PIECE`] texels
//! whatever the number of threads, and summed in integers in piece order, so it is the same at
//! any thread count.

use machine::{par_fill, par_pieces};

use super::{
    ELEVATION_UNITS_PER_METRE, NO_LAKE, NO_RECEIVER, PIECE, Texel, WorldMap, area_weights, join,
    split, step,
};
use crate::provinces::ProvinceKind;
use crate::rivers;
use brick_store::VOXELS_PER_METRE;

/// The catchment, in km², from which a texel counts as the floor of a valley for the valley
/// spacing.
pub const VALLEY_CATCHMENT_KM2: f64 = 1.0;

/// The slope (rise over run) of 30 degrees; 45 degrees is 1.
const TAN_30: f64 = 0.577_350_269_189_625_8;

/// The kinds, and one more for the whole Planet.
const KINDS: usize = ProvinceKind::ALL.len();

/// The land of one Province kind, or of the whole Planet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LandNumbers {
    pub land_km2: f64,
    /// The share of the land (by area, 0 to 1) whose steepest step to one of its four neighbours
    /// is over 30 degrees, and over 45.
    pub over_30: f64,
    pub over_45: f64,
    /// The land's area over the length of its valley floors ([`VALLEY_CATCHMENT_KM2`]), in km:
    /// parallel valleys `s` apart have `1 / s` of floor per unit of area. `None` with no floor.
    pub valley_spacing_km: Option<f64>,
    /// Lakes: bodies of one level joined by their eight neighbours, each counted for the kind
    /// most of its texels are in.
    pub lakes: u32,
    /// The area under Glacier ice that stands over the ground.
    pub glacier_km2: f64,
}

/// [`LandNumbers`] for each Province kind, in [`ProvinceKind::ALL`]'s order, and for the whole
/// Planet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ProvinceNumbers {
    pub kinds: [LandNumbers; KINDS],
    pub planet: LandNumbers,
}

/// The integer sums of one kind: areas in the weights of `area_weights`, lengths in millimetres.
#[derive(Clone, Copy, Default)]
struct Sums {
    land: u64,
    over_30: u64,
    over_45: u64,
    floor_mm: u64,
    glacier: u64,
    lakes: u32,
}

impl Sums {
    fn add(&mut self, other: &Sums) {
        self.land += other.land;
        self.over_30 += other.over_30;
        self.over_45 += other.over_45;
        self.floor_mm += other.floor_mm;
        self.glacier += other.glacier;
        self.lakes += other.lakes;
    }

    fn numbers(&self, km2_per_weight: f64) -> LandNumbers {
        let land_km2 = self.land as f64 * km2_per_weight;
        let share = |part: u64| {
            if self.land == 0 {
                0.0
            } else {
                part as f64 / self.land as f64
            }
        };
        LandNumbers {
            land_km2,
            over_30: share(self.over_30),
            over_45: share(self.over_45),
            valley_spacing_km: (self.floor_mm > 0)
                .then(|| land_km2 / (self.floor_mm as f64 / 1.0e6)),
            lakes: self.lakes,
            glacier_km2: self.glacier as f64 * km2_per_weight,
        }
    }
}

impl WorldMap {
    /// The land of each Province kind on this map (#420).
    pub fn province_numbers(&self, threads: usize) -> ProvinceNumbers {
        let size = self.size();
        let face_texels = (size as usize).pow(2);
        let count = 6 * face_texels;
        let weights = area_weights(size, threads);
        let total: u64 = 6 * weights.iter().map(|&w| u64::from(w)).sum::<u64>();
        let radius_km = f64::from(self.radius()) / VOXELS_PER_METRE / 1000.0;
        let km2_per_weight =
            4.0 * std::f64::consts::PI * radius_km * radius_km / total.max(1) as f64;

        // The kind of every texel.
        let provinces = self.provinces();
        let mut kinds = vec![0u8; count];
        par_fill(&mut kinds, PIECE, threads, |index| {
            let (face, i, j) = split(size, index);
            let site = provinces.nearest_site(self.texel_direction(face, i, j));
            provinces.sites()[site].kind.number()
        });

        let run = f64::from(self.radius()) * f64::from(ELEVATION_UNITS_PER_METRE)
            / VOXELS_PER_METRE
            * std::f64::consts::FRAC_PI_2
            / f64::from(size);
        let floor = rivers::code_for(VALLEY_CATCHMENT_KM2, self.texel_area_km2());
        // Each piece's sums, and its lake texels in order.
        let pieces = par_pieces(count.div_ceil(PIECE), threads, |piece| {
            let mut sums = [Sums::default(); KINDS];
            let mut lakes = Vec::new();
            for index in piece * PIECE..((piece + 1) * PIECE).min(count) {
                let texel: Texel = self.texel_at(index);
                if texel.lake != NO_LAKE {
                    lakes.push((index, texel.lake));
                }
                if texel.is_ocean() {
                    continue;
                }
                let (face, i, j) = split(size, index);
                let w = u64::from(weights[index % face_texels]);
                let sum = &mut sums[usize::from(kinds[index])];
                sum.land += w;
                let rise = (0..4)
                    .map(|side| {
                        let (f, a, b) = step(size, face, i, j, side);
                        let there = self.texel_at(join(size, f, a, b)).elevation;
                        (i32::from(texel.elevation) - i32::from(there)).abs()
                    })
                    .max()
                    .unwrap_or(0);
                let slope = f64::from(rise) / run;
                if slope > TAN_30 {
                    sum.over_30 += w;
                }
                if slope > 1.0 {
                    sum.over_45 += w;
                }
                if texel.lake == NO_LAKE && texel.receiver != NO_RECEIVER && texel.drainage >= floor
                {
                    // One step to the receiver: a texel's width, or its diagonal.
                    let width_km = (w as f64 * km2_per_weight).sqrt();
                    let steps = if texel.receiver < 4 {
                        1.0
                    } else {
                        std::f64::consts::SQRT_2
                    };
                    sum.floor_mm += (width_km * steps * 1.0e6).round() as u64;
                }
            }
            (sums, lakes)
        });

        let mut sums = [Sums::default(); KINDS];
        let mut lakes = Vec::new();
        for (piece, mut wet) in pieces {
            for (to, from) in sums.iter_mut().zip(&piece) {
                to.add(from);
            }
            lakes.append(&mut wet);
        }
        for (kind, bodies) in lake_bodies(size, &lakes, &kinds).into_iter().enumerate() {
            sums[kind].lakes = bodies;
        }
        for (face, i, j, top) in self.glaciers().texels() {
            if i >= size || j >= size {
                continue;
            }
            let index = join(size, face, i, j);
            if top > self.texel_at(index).elevation && !self.texel_at(index).is_ocean() {
                sums[usize::from(kinds[index])].glacier += u64::from(weights[index % face_texels]);
            }
        }

        let mut planet = Sums::default();
        for kind in &sums {
            planet.add(kind);
        }
        ProvinceNumbers {
            kinds: sums.map(|s| s.numbers(km2_per_weight)),
            planet: planet.numbers(km2_per_weight),
        }
    }
}

/// The number of lake bodies of each kind: `lakes` is every lake texel's index and level, in the
/// order of the index.
fn lake_bodies(size: u32, lakes: &[(usize, i16)], kinds: &[u8]) -> [u32; KINDS] {
    let grid = super::grid::Grid::new(size);
    let mut parent: Vec<usize> = (0..lakes.len()).collect();
    fn root(parent: &mut [usize], mut at: usize) -> usize {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    }
    for (at, &(index, level)) in lakes.iter().enumerate() {
        for n in grid.neighbours(index) {
            if n == super::grid::NONE {
                continue;
            }
            let Ok(other) = lakes.binary_search_by_key(&(n as usize), |&(i, _)| i) else {
                continue;
            };
            if lakes[other].1 != level {
                continue;
            }
            let (a, b) = (root(&mut parent, at), root(&mut parent, other));
            parent[a.max(b)] = a.min(b);
        }
    }
    // The texels of each body in each kind.
    let mut members: Vec<(usize, u8)> = (0..lakes.len())
        .map(|at| (root(&mut parent, at), kinds[lakes[at].0]))
        .collect();
    members.sort_unstable();
    let mut bodies = [0u32; KINDS];
    for body in members.chunk_by(|a, b| a.0 == b.0) {
        let mut most = [0u32; KINDS];
        for &(_, kind) in body {
            most[usize::from(kind)] += 1;
        }
        // The most texels; the first kind of the table on a tie.
        let kind = (0..KINDS)
            .max_by_key(|&k| (most[k], KINDS - k))
            .unwrap_or(0);
        bodies[kind] += 1;
    }
    bodies
}

#[cfg(test)]
mod tests {
    use super::super::{TEST_MAP_SIZE, TEST_RADIUS};
    use super::*;

    #[test]
    fn the_province_numbers_are_the_same_at_1_4_and_all_threads_and_add_up() {
        let map = WorldMap::for_tests(0x417);
        assert_eq!((map.size(), map.radius()), (TEST_MAP_SIZE, TEST_RADIUS));
        let all = map.province_numbers(machine::threads());
        assert_eq!(map.province_numbers(1), all);
        assert_eq!(map.province_numbers(4), all);

        let land: f64 = all.kinds.iter().map(|k| k.land_km2).sum();
        assert!((land - all.planet.land_km2).abs() < 1e-9 * land);
        assert_eq!(
            all.kinds.iter().map(|k| k.lakes).sum::<u32>(),
            all.planet.lakes
        );
        let km = f64::from(TEST_RADIUS) / VOXELS_PER_METRE / 1000.0;
        let sphere = 4.0 * std::f64::consts::PI * km * km;
        assert!(
            land > 0.2 * sphere && land < 0.7 * sphere,
            "{land} of {sphere}"
        );
        assert!(all.planet.over_45 <= all.planet.over_30);
    }
}
