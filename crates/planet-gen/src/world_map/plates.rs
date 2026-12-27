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

/// Plates of the reference Planet (`radius_km` is the feature radius the landform model works
/// in, see `scaling.rs`): at the tuned 320 km feature sphere, 36 plates, about 36 000 km² each,
/// 190 km across, and 8 continents. A 50 km Planet's feature sphere is 213 km (16 plates, 4
/// continents) and a 200 km one's 474 km (79 plates, 18 continents).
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
const CONTINENTAL_SHARE: f64 = 0.48;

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

/// How far from an edge the two plates' views of a point are mixed, as the difference of the
/// point's distances to their sites in km (about twice the distance to the edge, near it).
const BLEND_KM: f64 = 60.0;

/// The farthest from an edge that it is felt, in km: a plate's terms are exactly zero from here.
const EDGE_REACH_KM: f64 = 380.0;

/// How far before [`EDGE_REACH_KM`] a plate's terms start to fade out, in km. A cut-off at the
/// reach left the tail of the plateau belts (0.018 of the selector at the push of 0.5) and the
/// convergence (a whole 1 for a closing pair) to jump there; the terms fade smoothly to zero.
const EDGE_FADE_KM: f64 = 80.0;

/// The signed distance to the coast is cut to this, in km.
pub const COAST_LIMIT_KM: f64 = 420.0;

/// How many plates a Planet of feature radius `radius_km` has: the reference's, in proportion to
/// the area, and at least two (so that even the 40 km test Planet has a continental plate and an
/// oceanic one).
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
    ///
    /// Every field is continuous across every edge. The terms of the pairs `own`-`other` are
    /// (they are zero at the edge or the same on both sides), but the terms of the plates around
    /// are measured from `own`'s bisectors, and those differ on the two sides of an edge (a
    /// range, a plateau, the distance to a coast of a third plate: cliffs along the plates'
    /// edges). So within [`BLEND_KM`] of an edge (in the difference of the distances to the
    /// two sites) the point is worked out as each of the nearby plates would, as if it were in
    /// that plate, and the results are mixed by a smooth weight of that difference, the same
    /// whichever of the plates the point is in; far from every edge it is the plate's own, as it
    /// was.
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
        let near = d2[own].sqrt();
        let reach = (near + BLEND_KM) * (near + BLEND_KM);
        let mut total = 0.0f64;
        let mut sum = [0.0f64; 7];
        for j in 0..n {
            if d2[j] >= reach && j != own {
                continue;
            }
            let weight = if j == own {
                1.0
            } else {
                1.0 - smoothstep(0.0, BLEND_KM, d2[j].sqrt() - near)
            };
            if weight <= 0.0 {
                continue;
            }
            let out = self.as_if_in(j, &d2[..n], up);
            total += weight;
            for (s, v) in sum.iter_mut().zip(out) {
                *s += weight * v;
            }
        }
        let [coast, range, plateau, arc, trench, ridge, conv] = sum.map(|v| (v / total) as f32);
        PlateOut {
            coast,
            range,
            plateau,
            arc,
            trench,
            ridge,
            conv,
        }
    }

    /// What the plates make of a point if it were in plate `own`: `d2` the squared distances from
    /// the point to the sites, `up` its direction. The values, in the order of [`PlateOut`]'s
    /// fields. Continuous in the point for a given `own`, also where `own` is not the nearest
    /// plate (the distance to an edge is then negative).
    fn as_if_in(&self, own: usize, d2: &[f64], up: [f64; 3]) -> [f64; 7] {
        let n = self.sites.len();
        let (mut range, mut plateau, mut arc, mut trench, mut ridge, mut conv_out) =
            (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        let mut coast = f64::MAX;
        let own_continental = self.continental[own];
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
            // Every term of the pair fades to exactly zero at the reach, so no field jumps there.
            let reach = 1.0 - smoothstep(EDGE_REACH_KM - EDGE_FADE_KM, EDGE_REACH_KM, db);
            if reach <= 0.0 {
                continue;
            }
            // The relative velocity of the two plates along the line between their sites, at the
            // point: `(motion_own - motion_j) × up` along the tangent towards `j`. The tangent is
            // `towards` less its part along `up`, and `(a × up) · up = 0`, so the dot product
            // with the whole of `towards` is the one with the tangent.
            let towards = sub(self.sites[j], self.sites[own]);
            let along = dot(towards, up);
            let tangent = (dot(towards, towards) - along * along).max(1e-300).sqrt();
            let relative = cross(sub(self.motion[own], self.motion[j]), up);
            let conv = (dot(relative, towards) / (tangent * 1.25)).clamp(-1.0, 1.0);
            let over = self.rank[own] > self.rank[j];
            let (closing, opening) = (conv.max(0.0) * reach, (-conv).max(0.0) * reach);
            // Terms that only one side of an edge has are zero at the edge, so that the pair's
            // terms are continuous across it. A term is a product with `closing` or `opening`,
            // so it is not worked out when that is zero.
            let off_edge = |width: f64| smoothstep(0.0, width, db);
            match (own_continental, other_continental) {
                (true, true) => {
                    if closing > 0.0 {
                        range = range.max(closing * bell(db, 0.0, 52.0));
                        if over {
                            plateau = plateau
                                .max(closing * bell(db, 150.0, 85.0) * off_edge(EDGE_RAMP_KM));
                        }
                        conv_out = conv_out.max(closing);
                    }
                }
                (true, false) => {
                    if closing > 0.0 {
                        range = range.max(closing * bell(db, 40.0, 38.0) * off_edge(EDGE_RAMP_KM));
                        plateau = plateau
                            .max(0.7 * closing * bell(db, 150.0, 80.0) * off_edge(EDGE_RAMP_KM));
                        conv_out = conv_out.max(0.7 * closing);
                    }
                }
                (false, true) => {
                    if closing > 0.0 {
                        trench = trench.max(closing * bell(db, 22.0, 30.0));
                    }
                }
                (false, false) => {
                    if closing > 0.0 {
                        if over {
                            arc = arc.max(closing * bell(db, 72.0, 17.0));
                        } else {
                            trench = trench.max(closing * bell(db, 20.0, 28.0));
                        }
                    }
                    if opening > 0.0 {
                        ridge = ridge.max(opening * bell(db, 0.0, 45.0));
                    }
                }
            }
        }
        let signed = if own_continental { coast } else { -coast };
        [
            signed.clamp(-COAST_LIMIT_KM, COAST_LIMIT_KM),
            range,
            plateau,
            arc,
            trench,
            ridge,
            conv_out,
        ]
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::landform::plates_with_warp;

    /// The fields of a [`PlateOut`] that a cliff would show in, and `range` times `conv` (the
    /// crest of a range is made from both).
    fn fields(o: PlateOut) -> [f64; 8] {
        [
            f64::from(o.coast),
            f64::from(o.range),
            f64::from(o.plateau),
            f64::from(o.arc),
            f64::from(o.trench),
            f64::from(o.ridge),
            f64::from(o.conv),
            f64::from(o.range) * f64::from(o.conv),
        ]
    }

    /// Point `k` of `points` on a Fibonacci spiral on the sphere, and the point `step_km` away
    /// from it along a tangent that is not along a meridian or parallel (so that every kind of
    /// edge is crossed). The test places its points with `sin` and `cos`, which differ by a last
    /// bit between platforms; the crossings it counts are bounded, not pinned, so that does not
    /// matter here.
    #[allow(clippy::disallowed_methods)]
    fn spiral_step(k: usize, points: usize, radius_km: f64, step_km: f64) -> ([f64; 3], [f64; 3]) {
        let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
        let z = 1.0 - 2.0 * (k as f64 + 0.5) / points as f64;
        let r = (1.0 - z * z).sqrt();
        let a = golden * k as f64;
        let up = [r * a.cos(), r * a.sin(), z];
        let axis = if z.abs() < 0.9 {
            [0.0, 0.0, 1.0]
        } else {
            [1.0, 0.0, 0.0]
        };
        let e = normalise(cross(axis, up));
        let n = cross(up, e);
        let angle = a * 0.37;
        let dir = add(scale(e, angle.cos()), scale(n, angle.sin()));
        (up, normalise(add(up, scale(dir, step_km / radius_km))))
    }

    /// The largest jump of each field across an edge between two plates, over `points` points of
    /// a Fibonacci spiral on the sphere, each stepped `step_km` along the tangent: where the step
    /// changes the plate, the step is bisected to the edge and the fields on both sides of it
    /// are compared. Also the number of such crossings.
    fn edge_jumps(seed: u64, radius_km: f64, points: usize, step_km: f64) -> ([f64; 8], usize) {
        let (plates, warp) = plates_with_warp(seed, radius_km);
        let warped = |p: [f64; 3]| {
            let up = normalise(p);
            warp.apply(scale(up, radius_km), up)
        };
        let mut worst = [0.0f64; 8];
        let mut crossings = 0;
        for k in 0..points {
            let (mut lo, mut hi) = spiral_step(k, points, radius_km, step_km);
            let (a_plate, b_plate) = (plates.plate_of(warped(lo)), plates.plate_of(warped(hi)));
            if a_plate == b_plate {
                continue;
            }
            for _ in 0..40 {
                let mid = normalise(add(lo, hi));
                if plates.plate_of(warped(mid)) == a_plate {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            crossings += 1;
            let (x, y) = (fields(plates.at(warped(lo))), fields(plates.at(warped(hi))));
            for f in 0..8 {
                worst[f] = worst[f].max((x[f] - y[f]).abs());
            }
        }
        (worst, crossings)
    }

    /// The largest jump of each field of a plate's view of a point (`as_if_in`) across the
    /// reach of another plate ([`EDGE_REACH_KM`] from the edge between them), the number of such
    /// crossings, over `points` points of the spiral, each stepped `step_km` along the tangent:
    /// where the step crosses a reach, it is bisected to the reach and the fields on both sides of
    /// it are compared. The other plates' terms are continuous there and cancel out, so a jump
    /// is the faded plate's own.
    fn reach_jumps(seed: u64, radius_km: f64, points: usize, step_km: f64) -> ([f64; 8], usize) {
        let (plates, warp) = plates_with_warp(seed, radius_km);
        let n = plates.sites.len();
        let warped = |p: [f64; 3]| {
            let up = normalise(p);
            warp.apply(scale(up, radius_km), up)
        };
        let d2_of = |w: [f64; 3]| -> Vec<f64> {
            plates
                .sites
                .iter()
                .map(|s| {
                    let d = sub(w, *s);
                    dot(d, d)
                })
                .collect()
        };
        let db_of = |d2: &[f64], own: usize, j: usize| {
            (d2[j] - d2[own]) / (2.0 * plates.apart[own * n + j])
        };
        let view = |p: [f64; 3], own: usize| {
            let w = warped(p);
            let o = plates.as_if_in(own, &d2_of(w), normalise(w));
            [o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[1] * o[6]]
        };
        let mut worst = [0.0f64; 8];
        let mut crossings = 0;
        for k in 0..points {
            let (lo, hi) = spiral_step(k, points, radius_km, step_km);
            let (d_lo, d_hi) = (d2_of(warped(lo)), d2_of(warped(hi)));
            let own = (0..n).fold(0, |b, i| if d_lo[i] < d_lo[b] { i } else { b });
            for j in (0..n).filter(|&j| j != own) {
                let side = |d2: &[f64]| db_of(d2, own, j) > EDGE_REACH_KM;
                if side(&d_lo) == side(&d_hi) {
                    continue;
                }
                let (mut a, mut b) = (lo, hi);
                for _ in 0..40 {
                    let mid = normalise(add(a, b));
                    if side(&d2_of(warped(mid))) == side(&d_lo) {
                        a = mid;
                    } else {
                        b = mid;
                    }
                }
                crossings += 1;
                let (x, y) = (view(a, own), view(b, own));
                for f in 0..8 {
                    worst[f] = worst[f].max((x[f] - y[f]).abs());
                }
            }
        }
        (worst, crossings)
    }

    /// No field jumps across an edge between two plates, on three seeds at the reference radius.
    /// The jump is what the f32 outputs make of two values that are 1e-11 km apart: at most one
    /// ulp of the field's greatest value (420 km for the coast, 1 for the others). Before the
    /// plates' views were mixed near an edge (#290's review) the worst jumps were 210 km in the
    /// coast and 0.5 to 1.0 in every other field, on 8 500 to 8 800 crossings of 400 000 points of each
    /// seed; now it is 0 in every field but the coast and 6e-11 km in the coast, under that ulp, and
    /// the tolerance is the ulp (3.1e-5 km, 1.2e-7), which a different rounding would not break.
    #[test]
    fn no_field_jumps_across_an_edge_between_two_plates() {
        const ULP: [f64; 8] = [
            3.1e-5, 1.2e-7, 1.2e-7, 1.2e-7, 1.2e-7, 1.2e-7, 1.2e-7, 1.2e-7,
        ];
        const NAMES: [&str; 8] = [
            "coast",
            "range",
            "plateau",
            "arc",
            "trench",
            "ridge",
            "conv",
            "range x conv",
        ];
        for seed in [3_030_886_828u64, 7, 123_456_789] {
            let (worst, crossings) = edge_jumps(seed, 320.0, 150_000, 3.0);
            assert!(crossings > 2_000, "seed {seed}: only {crossings} crossings");
            for f in 0..8 {
                assert!(
                    worst[f] <= ULP[f],
                    "seed {seed}: {} jumps by {:e} across an edge ({crossings} crossings)",
                    NAMES[f],
                    worst[f]
                );
            }
        }
    }

    /// No field jumps where a plate's reach ends ([`EDGE_REACH_KM`]), on three seeds. The reach is
    /// never met on the 320 km reference Planet (the greatest distance to an edge is 342 km over 24
    /// seeds), so this runs on a Planet of 640 km, where its plates are 4 times as many and most
    /// are out of reach. The plate's view is compared (`as_if_in`, in f64, bisected to 3 km / 2^40 of the
    /// reach), where the other plates' terms are continuous and cancel out. Cut off hard (until
    /// round 3 of #290) the convergence jumped there by up to 0.44 and `range x conv` by 0.18, over
    /// about 68 000 crossings of each seed (the plateau belt's tail, 0.018 at the push of 0.5, is hidden by the nearer
    /// plates' belts in these samples, as it is in the map). Faded to exactly zero, the worst
    /// jump is what a slope makes of the bisection's gap: at most 2.6e-11 km in the coast (slope
    /// up to 11 km/km, the warp's) and 3.3e-13 in the other fields (slope under 1 a km); the
    /// tolerances are 1e-10 and 1e-12.
    #[test]
    fn no_field_jumps_at_the_reach_of_a_plate() {
        const NAMES: [&str; 8] = [
            "coast",
            "range",
            "plateau",
            "arc",
            "trench",
            "ridge",
            "conv",
            "range x conv",
        ];
        for seed in [3_030_886_828u64, 7, 123_456_789] {
            let (worst, crossings) = reach_jumps(seed, 640.0, 50_000, 3.0);
            assert!(
                crossings > 10_000,
                "seed {seed}: only {crossings} crossings"
            );
            for f in 0..8 {
                let tolerance = if f == 0 { 1e-10 } else { 1e-12 };
                assert!(
                    worst[f] <= tolerance,
                    "seed {seed}: {} jumps by {:e} at a reach ({crossings} crossings)",
                    NAMES[f],
                    worst[f]
                );
            }
        }
    }
}
