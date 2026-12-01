//! Plates (#290, `docs/terrain.md` "World-map stages" 1): the hashed plates of the Planet, each
//! with a motion, and what each point of the sphere is to the plates around it.
//!
//! Ported from the landform prototype (#246, `landform_proto/model.rs`, C2), made deterministic
//! (no transcendentals: the prototype's Gaussian is [`bell`]) and metric: positions are in km from
//! the Planet's centre and the number of plates follows the Planet's area ([`plate_count`], a floor
//! of two), so a bigger Planet has more plates and not bigger ones.
//!
//! **A plate is a Voronoi cell** of a site on the sphere, found in the warped position of a point
//! (so the edges wander). **A continental plate** carries land and an oceanic one sea. Every edge
//! between two plates is **converging**, **separating** or **subducting** by their motions: the
//! relative velocity along the line between their sites. A converging edge between continents
//! raises a range, one between a continent and an ocean raises a coast range and a trench, between
//! oceans the overriding plate gets an island arc and the other a trench; a separating edge between oceans
//! raises a ridge at sea (the prototype's C2 has no rift on land, so neither has this).
//!
//! The sites, which plates are continental, and the motions are made once, serially, from the seed
//! with a small private generator (a few hundred draws, so not a stage that scales); what a point
//! is to the plates is a pure function of the point, evaluated in parallel by the caller.

use machine::par_fill;

use super::landform::{bell, smoothstep};
use super::{PIECE, area_weights, centre, join, split, step};
use crate::noise::Warp;

/// Plates of the reference Planet (320 km), as the prototype had: about 36 000 km² each, 190 km
/// across.
const REFERENCE_PLATES: f64 = 36.0;
const REFERENCE_RADIUS_KM: f64 = 320.0;

/// The most plates a Planet is made with: the loop over them is the cost of a texel, and 255
/// plates are a Planet of 850 km radius (more is a bigger Planet than the Voxel coordinates reach
/// at 5 cm anyway).
pub const MAX_PLATES: usize = 255;

/// Texels along a face of the grid on which the plates' areas and neighbours are counted. The
/// plates are 190 km across and a probe texel is 8 km at the reference radius, so this is fine
/// enough, and it is the same on every Planet, so the plates do not depend on the map's size.
const PROBE: u32 = 64;

/// The share of the Planet's area that the continental plates are grown to (the prototype's `LP_T`).
const CONTINENTAL_SHARE: f64 = 0.65;

/// Continents of the reference Planet: the continental plates are grown from this many seeds.
const REFERENCE_CONTINENTS: f64 = 8.0;

/// How wide a strait is between two continents that touch, in km (the prototype's `LP_S`).
const STRAIT_KM: f64 = 60.0;

/// How much deeper the strait is at the very edge between two continents, in km of the distance to
/// the coast, and the width of that deepening (sigma of its bell, km). The coast's noise moves a
/// coast by 50 km or more, which closes a plain strait of 60 km (so two continents were one land
/// mass); the deepening is what the noise cannot close, and it is narrow so that it takes little
/// land from the continents (a wide one lowers the sea level that keeps 55% of the Planet ocean
/// and the land creeps over the oceanic plates and joins the continents again). #290's
/// measurements are in `docs/terrain.md`.
const STRAIT_DEEPENING_KM: f64 = 150.0;
const STRAIT_DEEPENING_WIDTH_KM: f64 = 40.0;

/// The width over which a term that only one side of an edge has rises from zero at the edge, in km.
const EDGE_RAMP_KM: f64 = 30.0;

/// The farthest from an edge that it is felt, in km.
const EDGE_REACH_KM: f64 = 380.0;

/// The signed distance to the coast is cut to this, in km.
pub const COAST_LIMIT_KM: f64 = 420.0;

/// How many plates a Planet of `radius_km` has: the reference's, in proportion to the area, and at
/// least two (so that even a 40 km test Planet has a continental plate and an oceanic one).
pub fn plate_count(radius_km: f64) -> usize {
    let share = radius_km / REFERENCE_RADIUS_KM;
    let n = REFERENCE_PLATES * share * share + 0.5;
    (n as usize).clamp(2, MAX_PLATES)
}

/// A splitmix64 generator for the one serial setup: the same on every machine.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A unit vector, by rejection from the cube (a bounded number of draws in practice; the loop
    /// is the prototype's).
    fn unit(&mut self) -> [f64; 3] {
        loop {
            let v = [
                self.next() * 2.0 - 1.0,
                self.next() * 2.0 - 1.0,
                self.next() * 2.0 - 1.0,
            ];
            let l = length(v);
            if l > 0.1 && l <= 1.0 {
                return scale(v, 1.0 / l);
            }
        }
    }
}

pub(super) fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(super) fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

pub(super) fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub(super) fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

pub(super) fn normalise(a: [f64; 3]) -> [f64; 3] {
    scale(a, 1.0 / length(a).max(1e-300))
}

/// What the plates make of one point of the sphere. Each strength is in `[0, 1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PlateOut {
    /// Signed distance to the coast of the plates, in km: positive on a continental plate,
    /// negative on an oceanic one, cut to ±[`COAST_LIMIT_KM`].
    pub coast: f32,
    /// The belt of a collision (a range) on land.
    pub range: f32,
    /// A plateau on the overriding plate, behind a collision.
    pub plateau: f32,
    /// An island arc, on the overriding oceanic plate at a subduction.
    pub arc: f32,
    /// A trench, where a plate is overridden.
    pub trench: f32,
    /// A mid-ocean ridge, where two oceanic plates separate.
    pub ridge: f32,
    /// How hard the plates collide there, for the greatest ranges.
    pub conv: f32,
}

/// The plates of a Planet.
#[derive(Clone, Debug)]
pub struct Plates {
    /// The site of each plate on the sphere of the Planet, in km from its centre.
    sites: Vec<[f64; 3]>,
    continental: Vec<bool>,
    /// The continent each continental plate belongs to; plates of two continents that touch get a
    /// strait between them.
    group: Vec<u32>,
    /// A plate's motion: its velocity at a point is `motion × position`.
    motion: Vec<[f64; 3]>,
    /// Which of two plates overrides the other.
    rank: Vec<f64>,
    /// The distance between every two sites, row by row.
    apart: Vec<f64>,
}

impl Plates {
    /// The plates of a Planet of `radius_km` for `seed`. `warp` is the warp that moves the plates'
    /// edges (the same one the caller finds each point's plate with), `threads` the threads the
    /// plates' areas are counted on.
    pub fn new(seed: u64, radius_km: f64, warp: &Warp, threads: usize) -> Plates {
        let n = plate_count(radius_km);
        let mut rng = Rng(seed.wrapping_mul(7919).wrapping_add(13) ^ 0x706C_6174_6573);
        // Best-candidate sites: evenly spread, not a lattice.
        let mut sites: Vec<[f64; 3]> = vec![scale(rng.unit(), radius_km)];
        while sites.len() < n {
            let mut best = ([0.0; 3], -1.0);
            for _ in 0..24 {
                let c = scale(rng.unit(), radius_km);
                let d = sites
                    .iter()
                    .map(|s| length(sub(*s, c)))
                    .fold(f64::MAX, f64::min);
                if d > best.1 {
                    best = (c, d);
                }
            }
            sites.push(best.0);
        }
        let (area, adjacent) = probe(&sites, radius_km, warp, threads);
        let total: f64 = area.iter().sum();
        // Continents: grow seed plates through their nearest unassigned neighbours.
        let wanted = (REFERENCE_CONTINENTS * n as f64 / REFERENCE_PLATES + 0.5) as usize;
        let continents = wanted.clamp(1, (n - 1).max(1));
        let mut continental = vec![false; n];
        let mut group = vec![u32::MAX; n];
        let mut seeds: Vec<usize> = Vec::new();
        while seeds.len() < continents {
            let mut best: Option<(usize, f64)> = None;
            for i in 0..n {
                if seeds.contains(&i) || seeds.iter().any(|&s| adjacent[s * n + i]) {
                    continue;
                }
                let far = seeds
                    .iter()
                    .map(|&s| length(sub(sites[s], sites[i])))
                    .fold(f64::MAX, f64::min);
                let d = if seeds.is_empty() {
                    rng.next()
                } else {
                    far * (0.7 + 0.6 * rng.next())
                };
                if best.is_none_or(|b| d > b.1) {
                    best = Some((i, d));
                }
            }
            let Some((plate, _)) = best else { break };
            continental[plate] = true;
            group[plate] = seeds.len() as u32;
            seeds.push(plate);
        }
        let continents = seeds.len().max(1);
        let target = CONTINENTAL_SHARE * total;
        let mut have: f64 = seeds.iter().map(|&s| area[s]).sum();
        let mut turn = 0;
        // Grown one plate at a time, a continent in turn, towards its own centre; a continent stops
        // at its share of the target. The Planet keeps an oceanic plate at least.
        while have < target && continental.iter().filter(|&&c| c).count() < n - 1 {
            let g = turn % continents;
            turn += 1;
            if turn > 200 {
                break;
            }
            let members: Vec<usize> = (0..n).filter(|&j| group[j] == g as u32).collect();
            let garea: f64 = members.iter().map(|&j| area[j]).sum();
            if garea > target / continents as f64 {
                continue;
            }
            let centroid = normalise(
                members
                    .iter()
                    .fold([0.0; 3], |a, &j| add(a, normalise(sites[j]))),
            );
            let mut best: Option<(usize, f64)> = None;
            for i in (0..n).filter(|&i| !continental[i]) {
                for &j in &members {
                    let d = length(sub(sites[i], scale(centroid, radius_km)))
                        + 0.25 * length(sub(sites[i], sites[j]));
                    if best.is_none_or(|b| d < b.1) {
                        best = Some((i, d));
                    }
                }
            }
            let Some((plate, _)) = best else { break };
            continental[plate] = true;
            group[plate] = g as u32;
            have += area[plate];
        }
        let motion: Vec<[f64; 3]> = (0..n)
            .map(|_| scale(rng.unit(), 0.45 + 0.55 * rng.next()))
            .collect();
        let rank: Vec<f64> = (0..n).map(|_| rng.next()).collect();
        let apart: Vec<f64> = (0..n * n)
            .map(|k| length(sub(sites[k / n], sites[k % n])))
            .collect();
        Plates {
            sites,
            continental,
            group,
            motion,
            rank,
            apart,
        }
    }

    /// Whether plate `i` is continental.
    pub fn is_continental(&self, i: usize) -> bool {
        self.continental[i]
    }

    /// The plate of `warped`, a point in km from the centre (already moved by the edges' warp).
    pub fn plate_of(&self, warped: [f64; 3]) -> usize {
        let mut own = 0;
        let mut nearest = f64::MAX;
        for (i, s) in self.sites.iter().enumerate() {
            let d = sub(warped, *s);
            let d2 = dot(d, d);
            if d2 < nearest {
                nearest = d2;
                own = i;
            }
        }
        own
    }

    /// What the plates make of `warped`: the point, in km from the centre, that the edges' warp
    /// moved a texel's position to.
    pub fn at(&self, warped: [f64; 3]) -> PlateOut {
        let n = self.sites.len();
        let up = normalise(warped);
        let mut d2 = [0.0f64; MAX_PLATES];
        let mut own = 0;
        for (i, s) in self.sites.iter().enumerate() {
            let d = sub(warped, *s);
            d2[i] = dot(d, d);
            if d2[i] < d2[own] {
                own = i;
            }
        }
        let mut out = PlateOut::default();
        let mut coast = f64::MAX;
        let own_continental = self.continental[own];
        let v_own = cross(self.motion[own], up);
        for j in 0..n {
            if j == own {
                continue;
            }
            let sep = self.apart[own * n + j];
            // The distance of the point from the edge between the two plates, along the line
            // between their sites.
            let db = (d2[j] - d2[own]) / (2.0 * sep);
            let other_continental = self.continental[j];
            if other_continental != own_continental {
                coast = coast.min(db);
            } else if own_continental && self.group[j] != self.group[own] {
                // Touching continents get a strait between them, deepest at the edge.
                coast = coast.min(
                    db - STRAIT_KM - STRAIT_DEEPENING_KM * bell(db, 0.0, STRAIT_DEEPENING_WIDTH_KM),
                );
            }
            if db > EDGE_REACH_KM {
                continue;
            }
            let towards = sub(self.sites[j], self.sites[own]);
            let t = normalise(sub(towards, scale(up, dot(towards, up))));
            let v_j = cross(self.motion[j], up);
            let conv = (dot(sub(v_own, v_j), t) / 1.25).clamp(-1.0, 1.0);
            let over = self.rank[own] > self.rank[j];
            let (closing, opening) = (conv.max(0.0), (-conv).max(0.0));
            // Terms that only one side of an edge has are zero at the edge, so that the fields
            // are continuous across it (a jump there is a cliff along the plates' edge).
            let off_edge = |width: f64| smoothstep(0.0, width, db);
            match (own_continental, other_continental) {
                (true, true) => {
                    out.range = out.range.max((closing * bell(db, 0.0, 52.0)) as f32);
                    if over {
                        out.plateau = out
                            .plateau
                            .max((closing * bell(db, 150.0, 85.0) * off_edge(EDGE_RAMP_KM)) as f32);
                    }
                    out.conv = out.conv.max(closing as f32);
                }
                (true, false) => {
                    out.range = out
                        .range
                        .max((closing * bell(db, 40.0, 38.0) * off_edge(EDGE_RAMP_KM)) as f32);
                    out.plateau = out.plateau.max(
                        (0.7 * closing * bell(db, 150.0, 80.0) * off_edge(EDGE_RAMP_KM)) as f32,
                    );
                    out.conv = out.conv.max((0.7 * closing) as f32);
                }
                (false, true) => {
                    out.trench = out.trench.max((closing * bell(db, 22.0, 30.0)) as f32);
                }
                (false, false) => {
                    if over {
                        out.arc = out.arc.max((closing * bell(db, 72.0, 17.0)) as f32);
                    } else {
                        out.trench = out.trench.max((closing * bell(db, 20.0, 28.0)) as f32);
                    }
                    out.ridge = out.ridge.max((opening * bell(db, 0.0, 45.0)) as f32);
                }
            }
        }
        let signed = if own_continental { coast } else { -coast };
        out.coast = signed.clamp(-COAST_LIMIT_KM, COAST_LIMIT_KM) as f32;
        out
    }
}

/// The area (in the probe's weights) of each plate and which plates touch, from a coarse grid of
/// the sphere: `adjacent[a * n + b]` is whether a probe texel of `a` has a neighbour of `b`.
fn probe(sites: &[[f64; 3]], radius_km: f64, warp: &Warp, threads: usize) -> (Vec<f64>, Vec<bool>) {
    let n = sites.len();
    let count = 6 * (PROBE as usize).pow(2);
    let mut owner = vec![0u8; count];
    par_fill(&mut owner, PIECE, threads, |index| {
        let (face, i, j) = split(PROBE, index);
        let up = centre(PROBE, face, i, j);
        let warped = warp.apply(scale(up, radius_km), up);
        let mut best = (0usize, f64::MAX);
        for (k, s) in sites.iter().enumerate() {
            let d = sub(warped, *s);
            let d2 = dot(d, d);
            if d2 < best.1 {
                best = (k, d2);
            }
        }
        best.0 as u8
    });
    let weights = area_weights(PROBE, threads);
    let mut area = vec![0.0f64; n];
    let mut adjacent = vec![false; n * n];
    let face_texels = weights.len();
    for index in 0..count {
        let a = usize::from(owner[index]);
        // Whole-number weights summed as integers' worth of f64: exact below 2^53, so in any order.
        area[a] += f64::from(weights[index % face_texels]);
        let (face, i, j) = split(PROBE, index);
        for side in 0..4 {
            let (f, ni, nj) = step(PROBE, face, i, j, side);
            let b = usize::from(owner[join(PROBE, f, ni, nj)]);
            if a != b {
                adjacent[a * n + b] = true;
                adjacent[b * n + a] = true;
            }
        }
    }
    (area, adjacent)
}
