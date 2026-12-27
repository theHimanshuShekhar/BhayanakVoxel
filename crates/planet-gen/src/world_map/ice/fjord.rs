//! Where the fjords are cut (#418 slice 2b, `docs/terrain.md` "The past ice age, fjords and
//! Glaciers"): the largest glacial valleys that reach the sea, mostly in fjordland Provinces, and
//! rare single ones in other cold ranges.
//!
//! A **trunk** is walked from a river's mouth up its largest branches, for 11 to 25 km of
//! drainage. Its floor is cut below the sea: a shallow sill at the mouth, deepest inland, and up
//! again to the valley's own floor at the head. The side valleys that meet the flooded part are not
//! cut down to it: they **hang** above the water, and their rivers fall down the wall.
//!
//! The trunks are picked one after another so that no two run side by side: every one of
//! fjordland, the largest first, and then the highest walled of the other ranges, each alone, until
//! the Planet has at least one of those and [`FEWEST`] in all (fjordland lies only on cold passive
//! coasts, and on most Planets little or none of it was under ice);
//! everything before that is a pass in pieces of a fixed size, and the result is the same at any
//! number of threads.

use std::cmp::Reverse;

use machine::{par_map, par_pieces};

use super::super::grid::{Grid, NONE};
use super::super::province_map::Provinces;
use super::super::{ELEVATION_UNITS_PER_METRE, PIECE, centre, split};
use super::{FLOOR_METRES, smooth};
use crate::provinces::ProvinceKind;
use crate::{noise, value_noise};

/// The drainage, in km², below which a mouth is no fjord's and above which a trunk goes on.
const MOUTH_KM2: f64 = 8.0;
const BRANCH_KM2: f64 = 1.0;
/// A trunk's length in metres: at the least, and what a draw adds.
const LENGTH: [f64; 2] = [11_000.0, 14_000.0];
/// A trunk ends where its valley's floor is this high above the sea, in metres.
const HEAD_MOST: f64 = 350.0;
/// The ice, in km² of full accumulation, that a fjordland fjord and a rare one must have had.
const ICE_KM2: f64 = 3.0;
const RARE_ICE_KM2: f64 = 15.0;
/// The fjords a Planet has at the least, where its valleys allow, and how far in metres one outside
/// fjordland keeps from any other.
const FEWEST: usize = 3;
const ALONE: f64 = 20_000.0;
/// A fjord has land on both sides: at most one in [`OPEN_MOST`] of the points looked at, past the
/// first [`MOUTH_LENGTH`] metres, may have sea within [`SHORE`] metres.
const SHORE: f64 = 1_500.0;
const MOUTH_LENGTH: f64 = 3_000.0;
const OPEN_MOST: usize = 8;
/// The mean height of the ground over the valley that a fjord needs, in metres.
const RISE: f64 = 120.0;
/// Trunks are kept this far apart, in metres.
const SPACING: f64 = 2_500.0;
/// The depth of the water inland, in metres: at the least, and the most.
const DEPTH: [f64; 2] = [150.0, 400.0];
/// The sill's depth, its length from the mouth and the length over which the floor then deepens,
/// in metres.
const SILL: f64 = 40.0;
const SILL_LENGTH: f64 = 800.0;
const DEEPEN: f64 = 2_500.0;
/// The length at the head over which the floor comes up to the valley's own, in metres.
const HEAD_LENGTH: f64 = 3_000.0;
/// The half width of the floor, in metres: at the least, the most, and at the head.
const HALF: [f64; 2] = [150.0, 550.0];
const HEAD_HALF: f64 = 100.0;
/// The cell of the noise that varies the width along a fjord (about 3 km), in lattice points.
const WIDTH_CELL: i32 = 1 << 15;
/// How far the sill's trough runs on beyond the mouth, in metres.
const BEYOND: f64 = 1_200.0;
/// The height a hanging valley's floor stays above the sea, in metres: at the least and the most,
/// and how far up the side valley that holds.
const HANG: [f64; 2] = [80.0, 220.0];
const HANG_LENGTH: f64 = 2_000.0;

/// What keys the map's cache of what is here.
pub(super) fn numbers() -> [f64; 28] {
    [
        MOUTH_KM2,
        BRANCH_KM2,
        LENGTH[0],
        LENGTH[1],
        HEAD_MOST,
        ICE_KM2,
        RARE_ICE_KM2,
        FEWEST as f64,
        ALONE,
        SHORE,
        MOUTH_LENGTH,
        OPEN_MOST as f64,
        RISE,
        SPACING,
        DEPTH[0],
        DEPTH[1],
        SILL,
        SILL_LENGTH,
        DEEPEN,
        HEAD_LENGTH,
        HALF[0],
        HALF[1],
        HEAD_HALF,
        f64::from(WIDTH_CELL),
        BEYOND,
        HANG[0],
        HANG[1],
        HANG_LENGTH,
    ]
}

/// The coarse grid's land, as the carving has it.
pub(super) struct Land<'a> {
    pub grid: Grid,
    /// The filled heights, negative on the sea.
    pub surface: &'a [i32],
    pub receiver: &'a [u32],
    /// The least height of the map's texels in each, in storage units.
    pub least: &'a [i32],
    /// The greatest of those near each.
    pub high: &'a [i32],
    /// The ice that passes and the land that drains through each, in units.
    pub ice: &'a [i64],
    pub area: &'a [i64],
    /// The ice age's temperature.
    pub cold: &'a [f32],
    pub provinces: &'a Provinces,
    /// The Planet's radius at sea level, in metres.
    pub radius: f64,
    /// The units of `ice` and `area` in a km².
    pub per_km2: f64,
    pub seed: u64,
    pub noise_radius: i32,
    pub threads: usize,
}

impl Land<'_> {
    fn direction(&self, t: usize) -> [f64; 3] {
        let (face, i, j) = split(self.grid.size, t);
        centre(self.grid.size, face, i, j)
    }

    fn apart(&self, a: usize, b: usize) -> f64 {
        let (p, q) = (self.direction(a), self.direction(b));
        let d: [f64; 3] = std::array::from_fn(|k| (p[k] - q[k]) * self.radius);
        (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
    }

    /// A draw in `[0, 1]` for the texel `t`, near even.
    fn draw(&self, salt: u64, t: usize, cell: i32) -> f64 {
        let point = self
            .direction(t)
            .map(|c| (c * f64::from(self.noise_radius)) as i32);
        let salt = noise::salt(self.seed, salt);
        0.5 + 0.5 * value_noise(salt, point, cell, &mut None)
    }

    fn metres(&self, t: usize) -> f64 {
        f64::from(self.least[t]) / f64::from(ELEVATION_UNITS_PER_METRE)
    }

    /// The land texels that drain straight into `t`.
    fn donors(&self, t: usize) -> impl Iterator<Item = usize> + '_ {
        self.grid
            .neighbours(t)
            .into_iter()
            .filter(move |&n| {
                n != NONE && self.receiver[n as usize] == t as u32 && self.surface[n as usize] >= 0
            })
            .map(|n| n as usize)
    }
}

/// A point of a trunk: a coarse texel, the floor cut there (metres over the sea) and its half
/// width in metres.
#[derive(Clone, Copy)]
pub(super) struct Point {
    pub texel: u32,
    pub floor: f32,
    pub half: f32,
}

/// A fjord's trunk.
pub(super) struct Trunk {
    /// From the mouth up.
    pub points: Vec<Point>,
    /// Where the sill's trough ends beyond the mouth, as a direction.
    pub beyond: [f64; 3],
    /// Its deepest floor below the sea, in metres.
    pub depth: f64,
    /// Outside fjordland.
    pub rare: bool,
}

/// A valley from a mouth that could be a fjord.
struct Candidate {
    path: Vec<usize>,
    rare: bool,
    ice: i64,
    /// The mean height of the ground over its path, in storage units.
    walls: i64,
}

/// The valley from `mouth` up its largest branches, if it could be a fjord.
fn candidate(land: &Land<'_>, mouth: usize) -> Option<Candidate> {
    let length = LENGTH[0] + LENGTH[1] * land.draw(0x666a_6c65, mouth, 1 << 6);
    let mut path = vec![mouth];
    let (mut run, mut at) = (0.0, mouth);
    while run < length {
        let Some(next) = land.donors(at).max_by_key(|&n| (land.area[n], Reverse(n))) else {
            break;
        };
        if (land.area[next] as f64) < BRANCH_KM2 * land.per_km2 || land.metres(next) > HEAD_MOST {
            break;
        }
        run += land.apart(at, next);
        path.push(next);
        at = next;
    }
    judge(land, path)
}

/// Whether the trunk along `path` is long, high walled and icy enough, and where it is.
fn judge(land: &Land<'_>, path: Vec<usize>) -> Option<Candidate> {
    let run: f64 = path.windows(2).map(|w| land.apart(w[0], w[1])).sum();
    if run < LENGTH[0] {
        return None;
    }
    let ice = path.iter().map(|&t| land.ice[t]).max().unwrap_or(0);
    let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);
    let rise: i64 = path
        .iter()
        .map(|&t| i64::from(land.high[t] - land.least[t]))
        .sum();
    if (rise as f64) / per_metre / (path.len() as f64) < RISE {
        return None;
    }
    let middle = land.direction(path[path.len() / 2]);
    let rare = land.provinces.sample(middle).kind != ProvinceKind::Fjordland;
    let icy = |km2: f64| ice as f64 >= km2 * land.per_km2;
    let taken = if rare {
        icy(RARE_ICE_KM2) && land.cold[path[path.len() - 1]] < 0.0
    } else {
        icy(ICE_KM2)
    };
    if !taken || !walled(land, &path) {
        return None;
    }
    let walls = path.iter().map(|&t| i64::from(land.high[t])).sum::<i64>() / path.len() as i64;
    Some(Candidate {
        path,
        rare,
        ice,
        walls,
    })
}

/// Whether the sea keeps away from the sides of the valley along `path`, so that it has two walls.
fn walled(land: &Land<'_>, path: &[usize]) -> bool {
    let texel = land.radius * std::f64::consts::FRAC_PI_2 / f64::from(land.grid.size);
    let rings = (SHORE / texel).round() as usize;
    let (mut run, mut looked, mut open) = (0.0, 0, 0);
    for k in 1..path.len() {
        run += land.apart(path[k - 1], path[k]);
        if run < MOUTH_LENGTH || !k.is_multiple_of(4) {
            continue;
        }
        looked += 1;
        let mut seen = vec![path[k]];
        let mut ring = 0;
        let mut from = 0;
        let sea = loop {
            let to = seen.len();
            if seen[from..].iter().any(|&t| land.surface[t] < 0) {
                break true;
            }
            if ring == rings {
                break false;
            }
            for at in from..to {
                for n in land.grid.neighbours(seen[at]) {
                    if n != NONE && !seen.contains(&(n as usize)) {
                        seen.push(n as usize);
                    }
                }
            }
            (from, ring) = (to, ring + 1);
        };
        open += usize::from(sea);
    }
    open * OPEN_MOST <= looked
}

/// Whether all of `path` keeps [`ALONE`] from every fjord.
fn alone(land: &Land<'_>, fjords: &[Trunk], path: &[usize]) -> bool {
    fjords.iter().flat_map(|f| &f.points).all(|p| {
        path.iter()
            .all(|&t| land.apart(t, p.texel as usize) >= ALONE)
    })
}

/// The fjords of the land, fjordland's first; `valley` is the floor that the ice cut at a texel
/// without them (metres, not a number where it cut nothing).
pub(super) fn find(land: &Land<'_>, valley: &[(f32, f32)]) -> Vec<Trunk> {
    let count = land.grid.count();
    let mouths: Vec<usize> = par_pieces(count.div_ceil(PIECE), land.threads, |piece| {
        (piece * PIECE..((piece + 1) * PIECE).min(count))
            .filter(|&t| {
                let r = land.receiver[t];
                land.surface[t] >= 0
                    && r != NONE
                    && land.surface[r as usize] < 0
                    && land.area[t] as f64 >= MOUTH_KM2 * land.per_km2
            })
            .collect::<Vec<_>>()
    })
    .concat();
    let mut candidates: Vec<Candidate> =
        par_map(&mouths, 16, land.threads, |&mouth| candidate(land, mouth))
            .into_iter()
            .flatten()
            .collect();
    candidates.sort_by_key(|c| {
        let first = if c.rare {
            c.walls
        } else {
            land.area[c.path[0]]
        };
        (c.rare, Reverse(first), c.path[0])
    });

    let mut taken = vec![false; count];
    let mut fjords = Vec::new();
    // How many there are to be, set when the first range outside fjordland is reached.
    let mut wanted = None;
    let reach = (SPACING / (land.radius * std::f64::consts::FRAC_PI_2 / f64::from(land.grid.size)))
        .ceil() as usize;
    for candidate in candidates {
        if candidate.rare {
            if fjords.len() >= *wanted.get_or_insert((fjords.len() + 1).max(FEWEST)) {
                break;
            }
            if !alone(land, &fjords, &candidate.path) {
                continue;
            }
        }
        // As far up as it keeps clear of the others.
        let clear = candidate
            .path
            .iter()
            .position(|&t| taken[t])
            .unwrap_or(candidate.path.len());
        let candidate = if clear == candidate.path.len() {
            candidate
        } else {
            let mut path = candidate.path;
            path.truncate(clear);
            match (!path.is_empty()).then(|| judge(land, path)).flatten() {
                Some(shorter) => shorter,
                None => continue,
            }
        };
        let mut front = candidate.path.clone();
        for &t in &front {
            taken[t] = true;
        }
        for _ in 0..reach {
            let mut next = Vec::new();
            for &t in &front {
                for n in land.grid.neighbours(t) {
                    if n != NONE && !taken[n as usize] {
                        taken[n as usize] = true;
                        next.push(n as usize);
                    }
                }
            }
            front = next;
        }
        fjords.push(shape(land, valley, &candidate));
    }
    fjords
}

/// The floor and width along a fjord.
fn shape(land: &Land<'_>, valley: &[(f32, f32)], candidate: &Candidate) -> Trunk {
    let path = &candidate.path;
    let (mouth, head) = (path[0], path[path.len() - 1]);
    let size = (candidate.ice as f64 / (super::FULL_KM2 * land.per_km2))
        .clamp(0.0, 1.0)
        .sqrt();
    let draw = land.draw(0x666a_6465, mouth, 1 << 6);
    let depth = DEPTH[0] + (DEPTH[1] - DEPTH[0]) * (0.6 * size + 0.4 * draw);
    let head_floor = if valley[head].0.is_nan() {
        land.metres(head)
    } else {
        f64::from(valley[head].0)
    }
    .max(FLOOR_METRES);
    let length: f64 = path.windows(2).map(|w| land.apart(w[0], w[1])).sum();
    let mut run = 0.0;
    let points = path
        .iter()
        .enumerate()
        .map(|(k, &t)| {
            if k > 0 {
                run += land.apart(path[k - 1], t);
            }
            let into = smooth((run - SILL_LENGTH) / DEEPEN);
            let cut = -(SILL + (depth - SILL) * into);
            let inland = smooth((length - run) / HEAD_LENGTH);
            let floor = head_floor + (cut - head_floor) * inland;
            let wide =
                (0.5 * size + 0.8 * land.draw(0x666a_7769, t, WIDTH_CELL) - 0.15).clamp(0.0, 1.0);
            let half = HALF[0] + (HALF[1] - HALF[0]) * wide;
            Point {
                texel: t as u32,
                floor: floor as f32,
                half: (HEAD_HALF + (half - HEAD_HALF) * inland) as f32,
            }
        })
        .collect();
    // On beyond the mouth, the way the lower fjord runs.
    let (at, up) = (
        land.direction(mouth),
        land.direction(path[(path.len() - 1).min(10)]),
    );
    let way: [f64; 3] = std::array::from_fn(|k| at[k] - up[k]);
    let step = BEYOND
        / land.radius
        / (way[0] * way[0] + way[1] * way[1] + way[2] * way[2])
            .sqrt()
            .max(1e-12);
    let on: [f64; 3] = std::array::from_fn(|k| at[k] + way[k] * step);
    let norm = (on[0] * on[0] + on[1] * on[1] + on[2] * on[2]).sqrt();
    Trunk {
        points,
        beyond: on.map(|c| c / norm),
        depth,
        rare: candidate.rare,
    }
}

/// For each texel of a side valley near a fjord's water, the height its floor is not cut below, in
/// metres; 0 elsewhere.
pub(super) fn hanging(land: &Land<'_>, fjords: &[Trunk]) -> Vec<f32> {
    let mut hang = vec![0f32; land.grid.count()];
    let mut trunk = vec![false; land.grid.count()];
    for point in fjords.iter().flat_map(|f| &f.points) {
        trunk[point.texel as usize] = true;
    }
    for fjord in fjords {
        for point in fjord.points.iter().filter(|p| p.floor < 0.0) {
            for side in land.donors(point.texel as usize) {
                if trunk[side] {
                    continue;
                }
                let height = HANG[0] + (HANG[1] - HANG[0]) * land.draw(0x666a_6861, side, 1 << 6);
                let mut front = vec![(side, 0.0)];
                while let Some((t, run)) = front.pop() {
                    hang[t] = height as f32;
                    for up in land.donors(t) {
                        let run = run + land.apart(t, up);
                        if run < HANG_LENGTH && !trunk[up] {
                            front.push((up, run));
                        }
                    }
                }
            }
        }
    }
    hang
}
