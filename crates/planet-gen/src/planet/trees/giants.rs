//! The giants (#528, `docs/plants.md` §2 and §6): where the redwood groves are, and the candidates
//! of the giants' own layer. A grove's candidates are redwoods; elsewhere a Biome's `giants` list
//! has its lone ones (the Jungle's). Some of either lie fallen. All of it is a function of the
//! place and the seed (ADR 0003).

use super::place::{SITE_SALT, Site, Stand, chord};
use super::*;
use crate::biomes;
use crate::detail;
use crate::world_map::Family;

/// The candidates for groves are the cells of a grid this many cells along an edge of each face of
/// the cube round the Planet: about 1 km.
const CELLS: u32 = 157;
/// The least and most groves in a world; a world with fewer candidates has fewer.
const LEAST: u64 = 3;
const MOST: u64 = 6;
/// A grove's radius, in metres.
const RADIUS: (f64, f64) = (80.0, 200.0);
/// A grove is within this far of the sea and below this height, in metres.
const COAST: f64 = 3000.0;
const HIGHEST: f64 = 500.0;
/// The least moisture (share) of a Rocky cliff coast that has a grove.
const WET: f64 = 0.55;
/// The least distance between two groves' centres, in metres.
pub(super) const APART: f64 = 5000.0;
/// The share of a grove's candidates that are a Plant in its middle; to its edge it fades.
const GROVE_CHANCE: f64 = 0.8;
/// The share of the ordinary trees' candidates that the middle of a grove leaves out.
const SHADE: f64 = 0.7;
/// The share of the giants that lie fallen.
const FALLEN: f64 = 0.08;
/// No two giants stand closer than this.
pub(super) const SPACE: f64 = 9.0 * M;

const GROVE_SALT: u64 = 0x7137_4491_b5c0_fbcf;

/// A redwood grove (#528): the direction of its middle and its radius in Voxels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grove {
    pub up: [f64; 3],
    pub radius: f64,
}

/// The direction of the point `(u, v)`, each -1 to 1, of a face of the cube round the Planet.
fn face_direction(face: u32, u: f64, v: f64) -> [f64; 3] {
    let p = match face {
        0 => [1.0, u, v],
        1 => [-1.0, u, v],
        2 => [u, 1.0, v],
        3 => [u, -1.0, v],
        4 => [u, v, 1.0],
        _ => [u, v, -1.0],
    };
    unit(p).expect("a point of a cube is off its centre")
}

/// A number from 0 to 1 from 21 bits of a hash.
fn share_of(hash: u64) -> f64 {
    (hash & 0x001f_ffff) as f64 / f64::from(1u32 << 21)
}

impl Planet {
    /// The world's redwood groves, picked once and kept.
    pub fn groves(&self) -> &[Grove] {
        self.groves
            .get_or_init(|| self.find_groves(machine::bulk_threads()))
    }

    /// Candidates are cells in a Temperate forest or a wet Rocky cliff coast near the sea and low:
    /// they are ranked by hash, and the best 3 to 6 that are far enough apart are taken.
    pub(super) fn find_groves(&self, threads: usize) -> Vec<Grove> {
        let seed = self.map.seed() ^ GROVE_SALT;
        let table = biomes::table();
        let forest = table.find("Temperate forest");
        let cliffs = table.find("Rocky cliff coast");
        let rows: Vec<(u32, u32)> = (0..6)
            .flat_map(|face| (0..CELLS).map(move |i| (face, i)))
            .collect();
        let found = machine::par_map(&rows, 4, threads, |&(face, i)| {
            let at = |k: u32| (f64::from(k) + 0.5) / f64::from(CELLS) * 2.0 - 1.0;
            let mut found = Vec::new();
            for j in 0..CELLS {
                let up = face_direction(face, at(i), at(j));
                let texel = self.map.warped_texel(up);
                let metres = texel.elevation_voxels() / M;
                let wet = biomes::moisture_share(texel.moisture) >= WET;
                let biome = Some(texel.biome);
                if (biome == forest || (biome == cliffs && wet)) && metres > 0.0 && metres < HIGHEST
                {
                    let cell = [face as i32, i as i32, j as i32];
                    found.push((crate::hash(seed, cell), up));
                }
            }
            found
        });
        let mut candidates: Vec<(u64, [f64; 3])> = found.into_iter().flatten().collect();
        // Ties are broken by the order of the cells, which a stable sort keeps.
        candidates.sort_by_key(|c| c.0);
        let want = LEAST + crate::hash(seed, [0; 3]) % (MOST - LEAST + 1);
        let radius = self.shape.sea;
        let mut groves: Vec<Grove> = Vec::new();
        for (hash, up) in candidates {
            if groves.len() as u64 == want {
                break;
            }
            let near = |g: &Grove| distance(minus(g.up, up)) * radius < APART * M;
            if groves.iter().any(near) || !self.near_sea(up) || self.plant_spot(up).is_none() {
                continue;
            }
            groves.push(Grove {
                up,
                radius: (RADIUS.0 + share_of(hash) * (RADIUS.1 - RADIUS.0)) * M,
            });
        }
        groves
    }

    fn near_sea(&self, up: [f64; 3]) -> bool {
        let (ahead, aside) = tangents(up);
        let at = up.map(|c| c * self.shape.sea);
        const WAYS: [[f64; 2]; 8] = [
            [1.0, 0.0],
            [0.707, 0.707],
            [0.0, 1.0],
            [-0.707, 0.707],
            [-1.0, 0.0],
            [-0.707, -0.707],
            [0.0, -1.0],
            [0.707, -0.707],
        ];
        (1..=3).any(|step| {
            let far = f64::from(step) / 3.0 * COAST * M;
            WAYS.iter().any(|w| {
                let p: [f64; 3] =
                    std::array::from_fn(|a| at[a] + far * (ahead[a] * w[0] + aside[a] * w[1]));
                unit(p).is_some_and(|p| self.map.warped_texel(p).family == Family::Ocean)
            })
        })
    }

    /// How much of a grove the direction `up` is: 1 in its middle, falling to 0 at its edge, and 0
    /// in none.
    pub(super) fn grove_share(&self, up: [f64; 3]) -> f64 {
        if !self.giants {
            return 0.0;
        }
        self.groves()
            .iter()
            .map(|g| {
                let away = distance(minus(g.up, up)) * self.shape.sea / g.radius;
                ((1.2 - away) / 0.5).clamp(0.0, 1.0)
            })
            .fold(0.0, f64::max)
    }

    /// Whether a grove may reach the box whose corners are `points`.
    pub(super) fn grove_near(&self, points: &[[f64; 3]]) -> bool {
        if !self.giants {
            return false;
        }
        let sum = points.iter().fold([0.0; 3], |s, &p| plus(s, p, 1.0));
        let middle = sum.map(|c| c / points.len() as f64);
        let half = points
            .iter()
            .map(|&p| distance(minus(p, middle)))
            .fold(0.0, f64::max);
        let Some(up) = unit(middle) else {
            return true;
        };
        self.groves()
            .iter()
            .any(|g| distance(minus(g.up, up)) * self.shape.sea < 1.2 * g.radius + half)
    }

    /// Whether the candidate `slot` of the trees' cube `cube`, in a grove by `share`, is left out
    /// for the giants' shade. Its own hash: it draws none of the candidate's dice.
    pub(super) fn shaded_out(&self, cube: [i32; 3], slot: u64, share: f64) -> bool {
        let seed = self.map.seed() ^ GROVE_SALT ^ slot.wrapping_mul(0x9e37_79b9_7f4a_7c15);
        share_of(crate::hash(seed, cube)) < SHADE * share
    }

    /// The dice of the candidate `slot` of the giants' cube `cube`.
    fn giant_dice(&self, cube: [i32; 3], slot: u64) -> Dice {
        Dice {
            seed: self.map.seed()
                ^ SITE_SALT
                ^ Layer::Giants.salt()
                ^ slot.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            cube,
            drawn: 0,
        }
    }

    /// The pick and the direction of the candidate `slot` of the giants' cube `cube`, if the cube
    /// keeps it, with the rest of its dice.
    fn giant_point(&self, cube: [i32; 3], slot: u64) -> Option<(f64, [f64; 3], Dice)> {
        let mut dice = self.giant_dice(cube, slot);
        let cell = f64::from(GIANT_CELL);
        let pick = dice.next();
        let point: [f64; 3] = std::array::from_fn(|a| (f64::from(cube[a]) + dice.next()) * cell);
        let weight = dice.next();
        let up = unit(point)?;
        let (near, far) = chord(up, cube.map(|c| f64::from(c) * cell), cell)?;
        // The density is the same whichever way the cube lies against up: a long chord keeps less.
        (weight * (far - near) < cell).then_some((pick, up, dice))
    }

    /// Whether a candidate with a lower pick is within [`SPACE`] of `up`: it has the ground.
    fn crowded_out(&self, cube: [i32; 3], slot: u64, pick: f64, up: [f64; 3]) -> bool {
        let at = |c: [i32; 3], s: u64| (c[2], c[1], c[0], s);
        (0..27).any(|i| {
            let other = [
                cube[0] + i % 3 - 1,
                cube[1] + i / 3 % 3 - 1,
                cube[2] + i / 9 - 1,
            ];
            (0..GIANT_SLOTS).any(|s| {
                (other, s) != (cube, slot)
                    && self.giant_point(other, s).is_some_and(|(p, o, _)| {
                        (p, at(other, s)) < (pick, at(cube, slot))
                            && distance(minus(o, up)) * self.shape.sea < SPACE
                    })
            })
        })
    }

    /// The giant of the candidate `slot` of the cube `cube` of the giants' sites, if it is one.
    pub(super) fn giant_candidate(
        &self,
        cube: [i32; 3],
        slot: u64,
        cache: &mut detail::Cache,
    ) -> Option<Site> {
        let (pick, up, mut dice) = self.giant_point(cube, slot)?;
        let grove = self.grove_share(up);
        if grove > 0.0 && pick >= GROVE_CHANCE * grove {
            return None;
        }
        // The lone giants' Biomes, before anything of the ground is worked out.
        if grove == 0.0 {
            let moved = self.map.warped_direction(up, 1.0, &mut cache.warp);
            let (_, blend) = self.map.fields_and_blend_on_map(moved);
            let frayed = self.map.frayed_blend(up, 1.0, &mut cache.warp);
            let table = biomes::table();
            let most = blend
                .biomes
                .iter()
                .chain(&frayed.biomes)
                .map(|&id| table.get(id).giants.iter().map(|g| g.density).sum::<f64>())
                .fold(0.0, f64::max);
            if pick >= most {
                return None;
            }
        }
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        let cell = f64::from(GIANT_CELL);
        let low = cube.map(|c| f64::from(c) * cell);
        let spot = self.plant_spot_with(up, fields, &blend, LAND_MIN, None, cache)?;
        let anchor = spot.anchor;
        if (0..3).any(|a| anchor[a] < low[a] || anchor[a] >= low[a] + cell) {
            return None;
        }
        let kind = if grove > 0.0 {
            Kind::Redwood
        } else {
            let mut left = pick;
            let row = biomes::table().get(spot.biome);
            row.giants.iter().find_map(|g| {
                let mine = left < g.density;
                left -= g.density;
                mine.then(|| Kind::parse(&g.kind).map(|k| k.0)).flatten()
            })?
        };
        if spot.slope > kind.max_slope() || self.crowded_out(cube, slot, pick, up) {
            return None;
        }
        let kind = if dice.next() < FALLEN {
            Kind::FallenGiant
        } else {
            kind
        };
        Some(Site {
            spot,
            kind,
            stand: Stand::Plain,
            dice,
        })
    }
}
