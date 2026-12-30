//! The past ice age's carved valleys and lakes (#418 slice 2a, `docs/terrain.md` "The past ice
//! age, fjords and Glaciers"): after the stream-power erosion and before the thermal pass, the
//! valleys that the rivers cut are widened into U-shaped troughs where ice lay, with cirques at
//! their heads, stairs along their floors and over-deepened basins that the routing later fills as
//! lakes.
//!
//! **Where the ice was**, on a coarse grid of about 1024 texels a face: snow falls where the past
//! temperature (today's lowered by [`PAST_COOLING`]) is below zero, by the latitude's rain, and
//! the ice flows down the valleys (the receivers of the eroded land), gaining where it is cold and
//! melting where it is not. A texel carries ice where enough of it arrives. How hard it carved is
//! the Province's `past_ice` and the relief around it (ice on a flat does not cut a valley).
//!
//! **What it carves.** Each length of valley with ice is a segment with a floor height, a half
//! width and a wall slope, and each head a cirque. The ground is lowered to the lower envelope of
//! all of their cross-sections (a flat floor, a short round foot, then straight walls of 47 to
//! 57°), so it is continuous and has no seams: nothing raises the ground, and the sea is not
//! touched. The envelope picks each place's sections on the coarse grid, and each of the map's
//! texels reads them at its own point, its distance to them roughened by position-seeded noise so
//! that walls and cirques are not clean curves. The carved walls are then held to [`WALL_LIMIT`]
//! towards all eight neighbours, and their texels marked for the thermal pass, which lets them
//! stand at up to [`WALL_TALUS_MILLI`].
//!
//! **Fjords** ([`fjord`]) are cut by sections of their own, which go below the sea; the side
//! valleys that meet their water are left to hang above it.
//!
//! Everything is a pass in pieces of a fixed size or a round of a river tree with integer sums, so
//! the map is the same at any number of threads (ADR 0003).
//!
//! A valley's floor is clamped at [`FLOOR_METRES`] above the sea, and a length of it ends at its
//! receiver's floor ([`end_floor`]), but never below the height its side valley hangs at.

mod fjord;

use std::sync::RwLock;
use std::sync::atomic::{AtomicI64, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};

use machine::{par_chunks, par_fill, par_pieces};

use super::climate;
use super::glacier::Head;
use super::grid::{Grid, NONE};
use super::province_map::Provinces;
use super::routing::{self, Scratch, Share, rounds};
use super::{ELEVATION_UNITS_PER_METRE, NO_LAKE, PIECE, area_weights, centre, join, split, step};
use crate::{noise, value_noise};

/// The coarse grid's texels a face that the carving aims at.
const COARSE_SIZE: u32 = 1024;
/// The most that the coarse grid is coarser than the map.
const COARSE_MOST: u32 = 4;

/// How much colder the past ice age was than today, in °C.
const PAST_COOLING: f64 = 6.5;
/// The degrees below zero at which all that falls stays as ice.
const FULL_COLD: f64 = 4.0;
/// What a texel of the ice's tongue melts for each degree above zero, in texels of full
/// accumulation.
const MELT: f64 = 0.5;
/// The share of the ice that arrives which a kilometre of flow melts for each degree above zero.
const DECAY_KM: f64 = 0.1;
/// The most degrees above zero that melt counts.
const MELT_MOST: f64 = 8.0;
/// Ice is counted in this many units to an average texel of full accumulation.
const UNIT: f64 = 1024.0;

/// The ice that makes a cirque, in km² of full accumulation.
const CIRQUE_KM2: f64 = 0.4;
/// The ice at which a valley is as wide and deep as they get.
const FULL_KM2: f64 = 40.0;
/// The share of [`CIRQUE_KM2`] over it at which a trough has come to its full shape.
const GROWN: f64 = 6.0;

/// The `past_ice` of a Province at which the ice carves as hard as it does anywhere.
const FULL_PAST_ICE: f64 = 0.5;
/// How far around a texel its relief is read, in metres.
const RELIEF_REACH: f64 = 900.0;
/// The relief (the highest ground within [`RELIEF_REACH`] above the texel) below which ice carves
/// nothing, and how much more gives it its full strength, in metres.
const RELIEF_LEAST: f64 = 80.0;
const RELIEF_SPAN: f64 = 170.0;
/// Below this strength a texel is not carved.
const STRENGTH_LEAST: f64 = 0.02;

/// A trough's floor: its half width in metres at the head, and what it grows to with the ice.
const HALF_WIDTH: [f64; 3] = [20.0, 60.0, 260.0];
/// A trough's depth below the river's valley, in metres: at the least size and what size adds.
const DEPTH: [f64; 2] = [20.0, 140.0];
/// The height of a glacial stair, in metres, and the share of it that is tread.
const STAIR: f64 = 80.0;
const TREAD: f64 = 0.65;
/// The greatest depth of an over-deepened basin below its valley's floor, in metres, for the
/// biggest ice.
const BASIN: f64 = 70.0;
/// The cell of the noise that picks the basins (about 1.6 km), of the stairs' offset (6.5 km) and
/// of the walls' slope (3.3 km), in lattice points.
const BASIN_CELL: i32 = 1 << 14;
const STAIR_CELL: i32 = 1 << 16;
const SLOPE_CELL: i32 = 1 << 15;
/// The rise over run of a wall: from 47° to 57°.
const WALL_SLOPE: [f64; 2] = [1.07, 1.54];
/// The distance from the floor's edge over which the wall turns up to its slope, in metres.
const FOOT: f64 = 60.0;
/// The distance over which the stairs and basins of a floor fade into the walls, which rise from
/// the smooth line of the valley: without it each stair scallops the walls.
const BLEND: f64 = 200.0;
/// The cross-fall of a floor to its middle, as rise over run.
const TILT: f64 = 0.02;
/// How far from its centreline a cross-section reaches, in metres; over its last [`BEND`] metres it
/// turns up steeply so that the envelope has no step where it ends.
const REACH: f64 = 1600.0;
const BEND: f64 = 500.0;
const BEND_CURVE: f64 = 0.012;
/// The lowest that a floor is carved, in metres above the sea. Slice 2b's fjords cut below it.
pub(super) const FLOOR_METRES: f64 = 3.0;

/// A cirque's radius in metres at no strength, and what strength adds.
const CIRQUE_RADIUS: [f64; 2] = [100.0, 150.0];
/// The most that a cirque's floor is below its head, in metres.
const CIRQUE_DEPTH: f64 = 220.0;
/// The depth of the bowl below its lip, at full strength, of a cirque that holds a tarn (the rest
/// are flat floored and drain), in metres, and the share that do.
const BOWL: f64 = 30.0;
const TARNS: f64 = 0.35;
/// A head is a cirque's only if it feeds a valley: this far downstream, in metres, this many
/// times [`CIRQUE_KM2`] of ice flows.
const FEEDS_M: f64 = 1200.0;
const FEEDS: i64 = 3;

/// The cells of the two noises that roughen the outlines (about 390 m and 100 m), in lattice
/// points, and the share of the first.
const ROUGH_CELLS: [i32; 2] = [1 << 12, 1 << 10];
const ROUGH_FIRST: f64 = 0.65;
/// How far the noise moves a trough's walls in and out, in metres, and the distance from the
/// floor's edge over which that comes in (the floor keeps its width).
const WALL_ROUGH: f64 = 60.0;
const WALL_ROUGH_FROM: f64 = 80.0;
/// The share of the distance from a cirque's middle that the noise adds or takes.
const CIRQUE_ROUGH: f64 = 0.45;
/// A texel this far below every section picked around it is not read any closer, in metres.
const SKIP_METRES: f64 = 250.0;

/// The rise over run that a carved wall holds to each of its eight neighbours: between two of
/// those directions it is at most 1.082 times it, which is 58°.
pub(super) const WALL_LIMIT: f64 = 1.45;

/// How far from its centreline a fjord's cross-section reaches, in metres, and the rise over run
/// of its walls: at the least and what a draw adds.
const FJORD_REACH: f64 = 2600.0;
const FJORD_SLOPE: [f64; 2] = [1.2, 0.23];
/// The mask's value for a texel cut below the floor, by a fjord.
pub(super) const FJORD_MASK: u8 = 2;

/// How far a texel must be lowered to stand at the carved walls' own slope limit, in metres.
const MARKED_METRES: f64 = 2.0;
/// The slope that carved rock holds, as rise over run in thousandths: 60°.
pub(super) const WALL_TALUS_MILLI: i32 = 1750;

/// What keys the map's cache: every number that shapes the carving.
pub(super) fn key() -> u64 {
    let numbers = [
        f64::from(COARSE_SIZE),
        f64::from(COARSE_MOST),
        PAST_COOLING,
        FULL_COLD,
        MELT,
        DECAY_KM,
        MELT_MOST,
        CIRQUE_KM2,
        FULL_KM2,
        GROWN,
        FULL_PAST_ICE,
        RELIEF_REACH,
        RELIEF_LEAST,
        RELIEF_SPAN,
        STRENGTH_LEAST,
        HALF_WIDTH[0],
        HALF_WIDTH[1],
        HALF_WIDTH[2],
        DEPTH[0],
        DEPTH[1],
        STAIR,
        TREAD,
        BASIN,
        f64::from(BASIN_CELL),
        f64::from(STAIR_CELL),
        f64::from(SLOPE_CELL),
        WALL_SLOPE[0],
        WALL_SLOPE[1],
        FOOT,
        TILT,
        REACH,
        BEND,
        BEND_CURVE,
        FLOOR_METRES,
        CIRQUE_RADIUS[0],
        CIRQUE_RADIUS[1],
        CIRQUE_DEPTH,
        BOWL,
        TARNS,
        FEEDS_M,
        FEEDS as f64,
        BLEND,
        MARKED_METRES,
        f64::from(WALL_TALUS_MILLI),
        f64::from(ROUGH_CELLS[0]),
        f64::from(ROUGH_CELLS[1]),
        ROUGH_FIRST,
        WALL_ROUGH,
        WALL_ROUGH_FROM,
        CIRQUE_ROUGH,
        SKIP_METRES,
        WALL_LIMIT,
        FJORD_REACH,
        FJORD_SLOPE[0],
        FJORD_SLOPE[1],
    ];
    numbers
        .iter()
        .chain(&fjord::numbers())
        .fold(0xcbf2_9ce4_8422_2325, |hash, n| {
            (hash ^ n.to_bits()).wrapping_mul(0x0000_0100_0000_01b3)
        })
}

/// What the ice carves in.
#[derive(Clone, Copy)]
pub(super) struct Setting<'a> {
    pub seed: u64,
    pub size: u32,
    /// The Planet's radius at sea level in Voxels.
    pub radius_voxels: i32,
    /// The same radius in lattice points, for the noise.
    pub noise_radius: i32,
    /// [`super::scaling::Scaling::climate`].
    pub band_scale: f64,
    pub provinces: &'a Provinces,
    pub threads: usize,
}

/// A fjord, for the counts and the pictures.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FjordReport {
    /// Its centreline from the mouth to the head, as directions.
    pub path: Vec<[f64; 3]>,
    /// The half width of its floor at each of those, in metres.
    pub half: Vec<f32>,
    /// Its deepest floor below the sea, in metres.
    pub depth_m: f64,
    /// Outside fjordland.
    pub rare: bool,
}

/// What the carving did.
#[derive(Default)]
pub(super) struct Carved {
    /// 1 for each texel of the map that was lowered by more than [`MARKED_METRES`], else 0; empty
    /// if nothing was carved.
    pub mask: Vec<u8>,
    /// The texels marked.
    pub texels: u64,
    /// The cirques.
    pub cirques: u64,
    /// Where they are, for the Glaciers they may keep today (#418).
    pub heads: Vec<Head>,
    pub fjords: Vec<FjordReport>,
}

/// A length of trough from `a` to `b`, or a cirque (`a == b`, `bowl > 0`): positions in metres
/// from the Planet's centre, floors in metres above the sea.
#[derive(Clone, Copy)]
struct Seed {
    a: [f32; 3],
    b: [f32; 3],
    floor: [f32; 2],
    /// The floor without stairs and basins, which the walls rise from.
    base: [f32; 2],
    half_width: [f32; 2],
    slope: f32,
    /// The radius of a cirque, and the depth of its bowl; 0 for a trough.
    radius: f32,
    bowl: f32,
    /// The lowest it cuts, and how far from its centreline it reaches.
    least: f32,
    reach: f32,
}

/// The height, in metres above the sea, of the cross-section of `seed` at the point `p`, where the
/// outlines' noise is `rough` (in `[-1, 1)`, 0 for a clean section).
fn section(seed: &Seed, p: [f64; 3], rough: f64) -> f64 {
    let a = seed.a.map(f64::from);
    let along: [f64; 3] = std::array::from_fn(|k| f64::from(seed.b[k]) - a[k]);
    let from: [f64; 3] = std::array::from_fn(|k| p[k] - a[k]);
    let length = along[0] * along[0] + along[1] * along[1] + along[2] * along[2];
    let run = if length > 0.0 {
        (from[0] * along[0] + from[1] * along[1] + from[2] * along[2]) / length
    } else {
        0.0
    };
    let t = run.clamp(0.0, 1.0);
    // How far past its upper end, in metres.
    let beyond = (-run).max(0.0) * length.sqrt();
    let off: [f64; 3] = std::array::from_fn(|k| from[k] - t * along[k]);
    let mut d = (off[0] * off[0] + off[1] * off[1] + off[2] * off[2]).sqrt();
    let lerp = |v: [f32; 2]| f64::from(v[0]) + (f64::from(v[1]) - f64::from(v[0])) * t;
    let mut floor = lerp(seed.floor);
    let half = lerp(seed.half_width);
    if seed.radius > 0.0 {
        d *= 1.0 + CIRQUE_ROUGH * rough;
    } else {
        // A wide floor's walls wander further.
        let wide = WALL_ROUGH * (half / 200.0).clamp(1.0, 2.0);
        d += wide * rough * smooth((d - half) / WALL_ROUGH_FROM);
    }
    if seed.radius > 0.0 {
        let r = d / f64::from(seed.radius);
        floor -= f64::from(seed.bowl) * (1.0 - r * r).max(0.0);
    } else {
        floor += TILT * d.min(half);
    }
    let slope = f64::from(seed.slope);
    let e = d - half;
    let wall = if e <= 0.0 {
        0.0
    } else if e < FOOT {
        slope * e * e / (2.0 * FOOT)
    } else {
        slope * (e - FOOT / 2.0)
    };
    floor += (lerp(seed.base) - lerp(seed.floor)) * (e / BLEND).clamp(0.0, 1.0);
    // Past its upper end a length rises as a wall does. A flat round end there would bite a step
    // into the length above, which has its own end there, and a valley would be a chain of beads.
    floor += slope * beyond;
    let past = (d - (f64::from(seed.reach) - BEND)).max(0.0);
    (floor + wall + BEND_CURVE * past * past).max(f64::from(seed.least))
}

/// The floor at which a length of valley ends: its receiver's own, if the ice reaches it, but not
/// below `hang`, the height a side valley of a fjord hangs at (0 elsewhere).
fn end_floor(own: f32, receivers: f32, hang: f32) -> f32 {
    if receivers.is_nan() {
        own.max(hang)
    } else {
        receivers.min(own).max(hang)
    }
}

/// 0 below 0, 1 above 1, smooth between.
fn smooth(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The coarse grid's factor for a map of `size` texels a face.
fn factor(size: u32) -> u32 {
    let factor = (size / COARSE_SIZE).clamp(1, COARSE_MOST);
    if size.is_multiple_of(factor) {
        factor
    } else {
        1
    }
}

/// The coarse grid: its size and, for each texel, the mean and the least height of the map's
/// texels in it, in storage units.
struct Coarse {
    size: u32,
    mean: Vec<i16>,
    least: Vec<i32>,
}

impl Coarse {
    fn of(heights: &[i16], size: u32, threads: usize) -> Coarse {
        let f = factor(size) as usize;
        let coarse = size / f as u32;
        let (s, c) = (size as usize, coarse as usize);
        let count = 6 * c * c;
        let block = |index: usize| {
            let (face, rest) = (index / (c * c), index % (c * c));
            let corner = face * s * s + (rest / c) * f * s + (rest % c) * f;
            (0..f * f).map(move |q| i32::from(heights[corner + (q / f) * s + q % f]))
        };
        let mut mean = vec![0i16; count];
        par_fill(&mut mean, PIECE, threads, |index| {
            (block(index).sum::<i32>() / (f * f) as i32) as i16
        });
        let mut least = vec![0i32; count];
        par_fill(&mut least, PIECE, threads, |index| {
            block(index).min().unwrap_or(0)
        });
        Coarse {
            size: coarse,
            mean,
            least,
        }
    }
}

/// The greatest of the least heights within `passes` texels of each texel.
fn highest_near(least: &[i32], grid: Grid, passes: usize, threads: usize) -> Vec<i32> {
    let mut high = least.to_vec();
    let mut next = vec![0i32; high.len()];
    for _ in 0..passes {
        let last = &high;
        par_fill(&mut next, PIECE, threads, |t| {
            grid.neighbours(t)
                .iter()
                .filter(|&&n| n != NONE)
                .fold(last[t], |most, &n| most.max(last[n as usize]))
        });
        std::mem::swap(&mut high, &mut next);
    }
    high
}

/// The ice that passes through each texel, in [`UNIT`]ths of an average texel of full
/// accumulation: summed down the river trees from their leaves. `melting(t, arriving)` is the
/// texel's own share of it.
pub(super) fn flux(
    surface: &[i32],
    receiver: &[u32],
    grid: Grid,
    threads: usize,
    melting: impl Fn(usize, i64) -> i64 + Sync,
) -> Vec<i64> {
    let count = surface.len();
    let mut arriving: Vec<AtomicI64> = Vec::with_capacity(count);
    arriving.extend((0..count).map(|_| AtomicI64::new(0)));
    let out: Vec<AtomicI64> = (0..count).map(|_| AtomicI64::new(0)).collect();
    let waiting: Vec<AtomicU8> = (0..count).map(|_| AtomicU8::new(0)).collect();
    let firsts: Vec<Vec<u32>> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut leaves = Vec::new();
        for t in piece * PIECE..((piece + 1) * PIECE).min(count) {
            if surface[t] < 0 {
                continue;
            }
            let donors = grid
                .neighbours(t)
                .iter()
                .filter(|&&n| n != NONE && receiver[n as usize] == t as u32)
                .count() as u8;
            waiting[t].store(donors, Ordering::Relaxed);
            if donors == 0 {
                leaves.push(t as u32);
            }
        }
        leaves
    });
    let order = RwLock::new(firsts.concat());
    drop(firsts);
    rounds(&order, false, count, threads, Share::DEFAULT, |t, next| {
        let t = t as usize;
        let q = melting(t, arriving[t].load(Ordering::Relaxed));
        out[t].store(q, Ordering::Relaxed);
        let r = receiver[t];
        if r == NONE || surface[r as usize] < 0 {
            return;
        }
        arriving[r as usize].fetch_add(q, Ordering::Relaxed);
        if waiting[r as usize].fetch_sub(1, Ordering::AcqRel) == 1 {
            next.push(r);
        }
    });
    out.into_iter().map(AtomicI64::into_inner).collect()
}

/// Carves the past ice age's valleys into `heights` (the map after the stream-power erosion, in
/// storage units) and returns which texels it lowered.
pub(super) fn carve(heights: &mut [i16], setting: Setting<'_>) -> Carved {
    let Setting {
        seed,
        size,
        radius_voxels,
        noise_radius,
        band_scale,
        provinces,
        threads,
    } = setting;
    let coarse = Coarse::of(heights, size, threads);
    let grid = Grid::new(coarse.size);
    let count = grid.count();
    let radius = f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE;
    let texel = radius * std::f64::consts::FRAC_PI_2 / f64::from(coarse.size);
    let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);

    // The way the ice flows: the receivers of the eroded land with its basins filled.
    let mut surface = vec![0i32; count];
    routing::fill(
        &coarse.least,
        grid,
        threads,
        &Scratch::new(count),
        &mut surface,
        false,
    );
    let mut receiver = vec![NONE; count];
    routing::receivers(&surface, grid, threads, &mut receiver);

    let direction = |t: usize| {
        let (face, i, j) = split(coarse.size, t);
        centre(coarse.size, face, i, j)
    };
    // The temperature of the ice age at each texel.
    let mut cold = vec![0f32; count];
    par_fill(&mut cold, PIECE, threads, |t| {
        let metres = f64::from(coarse.mean[t]) / per_metre;
        (climate::temperature_scaled(direction(t)[1], metres, band_scale) - PAST_COOLING) as f32
    });
    let units = routing::area_units(&area_weights(coarse.size, threads));
    let face_len = units.len();
    let texel_km2 = 4.0 * std::f64::consts::PI * radius * radius / count as f64 / 1e6;
    let of_km2 = |km2: f64| km2 / texel_km2 * UNIT;
    let half_width = |size: f64, strength: f64, fade: f64| {
        HALF_WIDTH[0] + fade * (HALF_WIDTH[1] + HALF_WIDTH[2] * size) * (0.5 + 0.5 * strength)
    };
    let size_of = |q: i64| (q as f64 / of_km2(FULL_KM2)).clamp(0.0, 1.0).sqrt();
    let q = flux(&surface, &receiver, grid, threads, |t, arriving| {
        let degrees = f64::from(cold[t]);
        let area = f64::from(units[t % face_len]) / 16.0;
        if degrees <= 0.0 {
            let snow = climate::past_snowfall(direction(t)[1], band_scale)
                * (-degrees / FULL_COLD).min(1.0);
            arriving + (area * snow * UNIT + 0.5) as i64
        } else {
            // A tongue of ice is as wide as its valley: it melts over that width.
            let degrees = degrees.min(MELT_MOST);
            let width = (2.0 * half_width(size_of(arriving), 1.0, 1.0) / texel).max(1.0);
            let kept = 1.0 - (degrees * DECAY_KM * texel / 1000.0).min(0.5);
            (((arriving as f64) * kept - degrees * MELT * width * area * UNIT) as i64).max(0)
        }
    });

    // How hard the ice carved: the Province's past ice and the relief around.
    let cirque_q = of_km2(CIRQUE_KM2) as i64;
    let passes = (RELIEF_REACH / texel).round().max(1.0) as usize;
    let high = highest_near(&coarse.least, grid, passes, threads);
    let mut strength = vec![0f32; count];
    par_fill(&mut strength, PIECE, threads, |t| {
        if q[t] < cirque_q || coarse.least[t] < 0 {
            return 0.0;
        }
        let rise = f64::from(high[t] - coarse.least[t]) / per_metre;
        let relief = ((rise - RELIEF_LEAST) / RELIEF_SPAN).clamp(0.0, 1.0);
        if relief == 0.0 {
            return 0.0;
        }
        let past = (provinces.sample(direction(t)).past_ice / FULL_PAST_ICE).clamp(0.0, 1.0);
        let strength = past * relief;
        if strength > STRENGTH_LEAST {
            strength as f32
        } else {
            0.0
        }
    });
    // The fjords: where the land drains to says where their trunks run.
    let area = {
        let face_len = units.len();
        flux(&surface, &receiver, grid, threads, |t, arriving| {
            arriving + (f64::from(units[t % face_len]) / 16.0 * UNIT + 0.5) as i64
        })
    };
    drop(units);

    // Each carved texel's floor, in metres; not a number where no ice carved.
    let salts = [
        noise::salt(seed, 0x6963_6562), // the basins
        noise::salt(seed, 0x6963_6573), // the stairs
        noise::salt(seed, 0x6963_6577), // the walls
    ];
    let lattice = |up: [f64; 3]| up.map(|c| (c * f64::from(noise_radius)) as i32);
    let shape = |t: usize| {
        let s = f64::from(strength[t]);
        let size = size_of(q[t]);
        let fade = smooth((q[t] - cirque_q) as f64 / (cirque_q as f64 * GROWN));
        (s, size, fade)
    };
    let mut floor = vec![(f32::NAN, f32::NAN); count];
    par_fill(&mut floor, PIECE, threads, |t| {
        if strength[t] == 0.0 {
            return (f32::NAN, f32::NAN);
        }
        let (s, size, fade) = shape(t);
        let point = lattice(direction(t));
        let z = f64::from(coarse.least[t]) / per_metre;
        // Stairs: flat treads and short risers, at or below the river's own floor.
        let offset = value_noise(salts[1], point, STAIR_CELL, &mut None) * STAIR;
        let u = (z + offset) / STAIR;
        let step = u.floor();
        let riser = ((u - step - TREAD) / (1.0 - TREAD)).clamp(0.0, 1.0);
        let stair = STAIR * (step + riser) - offset;
        let depth = fade * (DEPTH[0] + DEPTH[1] * size) * s;
        let basin = smooth((value_noise(salts[0], point, BASIN_CELL, &mut None) - 0.2) / 0.25);
        let scour = fade * BASIN * size.max(0.3) * s * basin;
        let least = FLOOR_METRES.min(z);
        let smooth_floor = (z - depth).max(least);
        let floor = (z - fade * s * (z - stair) - depth - scour).max(least);
        (floor as f32, smooth_floor as f32)
    });

    let land = fjord::Land {
        grid,
        surface: &surface,
        receiver: &receiver,
        least: &coarse.least,
        high: &high,
        ice: &q,
        area: &area,
        cold: &cold,
        provinces,
        radius,
        per_km2: UNIT / texel_km2,
        seed,
        noise_radius,
        threads,
    };
    let trunks = fjord::find(&land, &floor);
    let hang = fjord::hanging(&land, &trunks);
    drop((area, high));
    // A side valley of a fjord is not cut below where it hangs.
    par_chunks(&mut floor, PIECE, threads, |from, chunk| {
        for (k, f) in chunk.iter_mut().enumerate() {
            let hang = hang[from + k];
            if hang > 0.0 && !f.0.is_nan() {
                *f = (f.0.max(hang), f.1.max(hang));
            }
        }
    });

    // The cross-sections, in texel order.
    let position = |up: [f64; 3]| up.map(|c| (c * radius) as f32);
    let mut cut: Vec<(u32, Seed)> = Vec::new();
    for trunk in &trunks {
        let at = |p: &fjord::Point| position(direction(p.texel as usize));
        let slope = |p: &fjord::Point| {
            let draw = value_noise(
                salts[2],
                lattice(direction(p.texel as usize)),
                SLOPE_CELL,
                &mut None,
            );
            (FJORD_SLOPE[0] + FJORD_SLOPE[1] * (0.5 + 0.5 * draw)) as f32
        };
        let seed = |a: &fjord::Point, b: [f32; 3], floor: f32, half: f32| {
            (
                a.texel,
                Seed {
                    a: at(a),
                    b,
                    floor: [a.floor, floor],
                    base: [a.floor, floor],
                    half_width: [a.half, half],
                    slope: slope(a),
                    radius: 0.0,
                    bowl: 0.0,
                    least: f32::MIN,
                    reach: FJORD_REACH as f32,
                },
            )
        };
        let mouth = &trunk.points[0];
        cut.push(seed(mouth, position(trunk.beyond), mouth.floor, mouth.half));
        for w in trunk.points.windows(2) {
            cut.push(seed(&w[1], at(&w[0]), w[0].floor, w[0].half));
        }
    }
    // Stable: the sections of a texel keep their order.
    cut.sort_by_key(|s| s.0);
    /// A piece's seeds and heads of cirques.
    type Piece = (Vec<(u32, Seed)>, Vec<Head>);
    let pieces: Vec<Piece> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let mut seeds = Vec::new();
        let mut heads = Vec::new();
        let mut fjord = cut.partition_point(|s| (s.0 as usize) < piece * PIECE);
        for t in piece * PIECE..((piece + 1) * PIECE).min(count) {
            // A trunk's own sections take the place of its valley's.
            let mut trunk = false;
            while let Some(&s) = cut.get(fjord).filter(|s| s.0 as usize == t) {
                seeds.push(s);
                fjord += 1;
                trunk = true;
            }
            if floor[t].0.is_nan() {
                continue;
            }
            let (s, size, fade) = shape(t);
            let up = direction(t);
            let slope = WALL_SLOPE[0]
                + (WALL_SLOPE[1] - WALL_SLOPE[0])
                    * (0.5 + 0.5 * value_noise(salts[2], lattice(up), SLOPE_CELL, &mut None));
            let at = position(up);
            let width = half_width(size, s, fade) as f32;
            let r = receiver[t];
            if !trunk && r != NONE && surface[r as usize] >= 0 {
                let r = r as usize;
                let end = end_floor(floor[t].0, floor[r].0, hang[t]);
                let end_base = end_floor(floor[t].1, floor[r].1, hang[t]);
                let end_width = if floor[r].0.is_nan() {
                    width
                } else {
                    let (s, size, fade) = shape(r);
                    half_width(size, s, fade) as f32
                };
                seeds.push((
                    t as u32,
                    Seed {
                        a: at,
                        b: position(direction(r)),
                        floor: [floor[t].0, end],
                        base: [floor[t].1, end_base],
                        half_width: [width, end_width],
                        slope: slope as f32,
                        radius: 0.0,
                        bowl: 0.0,
                        least: FLOOR_METRES as f32,
                        reach: REACH as f32,
                    },
                ));
            }
            // A head: cold ground whose ice comes from no neighbour's.
            let flows = |from: usize, metres: f64| {
                let mut at = from;
                for _ in 0..(metres / texel).ceil() as usize {
                    let next = receiver[at];
                    if next == NONE || surface[next as usize] < 0 {
                        break;
                    }
                    at = next as usize;
                }
                at
            };
            let head = cold[t] < 0.0
                && s > 0.2
                && !grid.neighbours(t).iter().any(|&n| {
                    n != NONE && receiver[n as usize] == t as u32 && q[n as usize] >= cirque_q
                })
                && q[flows(t, FEEDS_M)] >= FEEDS * cirque_q;
            if head {
                let cirque = CIRQUE_RADIUS[0] + CIRQUE_RADIUS[1] * s;
                // The floor comes down to the lip, a little downstream.
                let lip = flows(t, cirque + 150.0);
                heads.push(Head {
                    at: up,
                    lip: direction(lip),
                    radius: cirque,
                });
                let head_z = f64::from(coarse.least[t]) / per_metre;
                let lip_z = f64::from(coarse.least[lip]) / per_metre;
                let level = lip_z
                    .max(head_z - CIRQUE_DEPTH * s)
                    .min(head_z)
                    .max(FLOOR_METRES.min(head_z)) as f32;
                // The noise at a fine cell is near even over [-1, 1).
                let draw = value_noise(salts[0], lattice(up), 1 << 6, &mut None);
                let bowl = if draw > 1.0 - 2.0 * TARNS {
                    BOWL * s
                } else {
                    0.0
                };
                seeds.push((
                    t as u32,
                    Seed {
                        a: at,
                        b: at,
                        floor: [level, level],
                        base: [level, level],
                        half_width: [cirque as f32, cirque as f32],
                        slope: slope as f32,
                        radius: cirque as f32,
                        bowl: bowl as f32,
                        least: FLOOR_METRES as f32,
                        reach: REACH as f32,
                    },
                ));
            }
        }
        (seeds, heads)
    });
    let heads: Vec<Head> = pieces.iter().flat_map(|p| p.1.iter().copied()).collect();
    let cirques = heads.len() as u64;
    let seeds: Vec<(u32, Seed)> = pieces.into_iter().flat_map(|p| p.0).collect();
    let fjords: Vec<FjordReport> = trunks
        .iter()
        .map(|trunk| FjordReport {
            path: trunk
                .points
                .iter()
                .map(|p| direction(p.texel as usize))
                .collect(),
            half: trunk.points.iter().map(|p| p.half).collect(),
            depth_m: trunk.depth,
            rare: trunk.rare,
        })
        .collect();
    drop((cut, hang, trunks));
    drop((
        q,
        cold,
        floor,
        strength,
        surface,
        receiver,
        coarse.mean,
        coarse.least,
    ));
    if seeds.is_empty() {
        return Carved::default();
    }
    let envelope = envelope(&seeds, grid, radius, texel, threads);
    let rough_salt = noise::salt(seed, 0x6963_6572);
    let rough = |up: [f64; 3]| {
        let point = lattice(up);
        ROUGH_FIRST * value_noise(rough_salt, point, ROUGH_CELLS[0], &mut None)
            + (1.0 - ROUGH_FIRST) * value_noise(rough_salt ^ 1, point, ROUGH_CELLS[1], &mut None)
    };
    let carving = Carving {
        seeds: &seeds,
        envelope: &envelope,
        coarse: coarse.size,
        radius,
    };
    let mut mask = apply(heights, size, &carving, rough, threads);
    drop((envelope, seeds));
    limit_walls(heights, &mut mask, size, radius, threads);
    let texels = par_pieces(mask.len().div_ceil(PIECE), threads, |piece| {
        let from = piece * PIECE;
        let part = &mask[from..(from + PIECE).min(mask.len())];
        part.iter().filter(|&&m| m != 0).count() as u64
    })
    .iter()
    .sum();
    Carved {
        mask,
        texels,
        cirques,
        heads,
        fjords,
    }
}

/// The lower envelope of the cross-sections at each texel of the coarse grid, as the height in
/// metres and the section's index ([`f32::MAX`] and [`NONE`] beyond their reach): each texel takes the lowest of its neighbours' sections at
/// its own point, pass by pass outward. `seeds` are in the order of their texels.
fn envelope(
    seeds: &[(u32, Seed)],
    grid: Grid,
    radius: f64,
    texel: f64,
    threads: usize,
) -> Vec<(f32, u32)> {
    let count = grid.count();
    let point = |t: usize| {
        let (face, i, j) = split(grid.size, t);
        centre(grid.size, face, i, j).map(|c| c * radius)
    };
    // Each texel's lowest section so far: its height and its seed, or NONE.
    let better = |best: &mut (f32, u32), seed: u32, p: [f64; 3]| {
        let z = section(&seeds[seed as usize].1, p, 0.0) as f32;
        if z < best.0 || (z == best.0 && seed < best.1) {
            *best = (z, seed);
        }
    };
    let mut lowest = vec![(f32::MAX, NONE); count];
    par_chunks(&mut lowest, PIECE, threads, |from, chunk| {
        let mut k = seeds.partition_point(|s| (s.0 as usize) < from);
        while let Some(&(t, _)) = seeds.get(k) {
            let t = t as usize;
            if t >= from + chunk.len() {
                break;
            }
            better(&mut chunk[t - from], k as u32, point(t));
            k += 1;
        }
    });
    let mut next = vec![(f32::MAX, NONE); count];
    for _ in 0..(FJORD_REACH / texel).ceil() as usize + 2 {
        let last = &lowest;
        par_fill(&mut next, PIECE, threads, |t| {
            let mut best = last[t];
            let mut here = None;
            let mut tried = best.1;
            for n in grid.neighbours(t) {
                if n == NONE {
                    continue;
                }
                let seed = last[n as usize].1;
                if seed == NONE || seed == tried || seed == best.1 {
                    continue;
                }
                tried = seed;
                better(&mut best, seed, *here.get_or_insert_with(|| point(t)));
            }
            best
        });
        std::mem::swap(&mut lowest, &mut next);
    }
    lowest
}

/// The sections picked on the coarse grid.
struct Carving<'a> {
    seeds: &'a [(u32, Seed)],
    envelope: &'a [(f32, u32)],
    /// The coarse grid's texels a face.
    coarse: u32,
    radius: f64,
}

/// Lowers each land texel of the map to the lowest of the sections picked at the nine coarse
/// texels around it, read at its own point (over the faces' edges), its outlines roughened by
/// `rough`. Returns the texels lowered by more than [`MARKED_METRES`] as a mask,
/// [`FJORD_MASK`] on those cut below the floor.
fn apply(
    heights: &mut [i16],
    size: u32,
    carving: &Carving<'_>,
    rough: impl Fn([f64; 3]) -> f64 + Sync,
    threads: usize,
) -> Vec<u8> {
    let Carving {
        seeds,
        envelope,
        coarse,
        radius,
    } = *carving;
    let width = size as usize;
    let f = (size / coarse) as usize;
    let last = coarse as i32 - 1;
    let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);
    let marked = (MARKED_METRES * per_metre) as i32;
    let lowest = |index: usize| -> i16 {
        let here = heights[index];
        let (face, rest) = (index / (width * width), index % (width * width));
        let (i, j) = (rest % width, rest / width);
        let (ci, cj) = ((i / f) as i32, (j / f) as i32);
        let mut near = [NONE; 9];
        let mut found = 0;
        let mut least = f32::MAX;
        for (di, dj) in (-1..=1).flat_map(|dj| (-1..=1).map(move |di| (di, dj))) {
            let (a, b) = (ci + di, cj + dj);
            let (a_in, b_in) = (a.clamp(0, last), b.clamp(0, last));
            let inside = (face, a_in as u32, b_in as u32);
            let (f, x, y) = match (a != a_in, b != b_in) {
                (false, false) => inside,
                (true, false) => step(coarse, face, inside.1, inside.2, usize::from(a > 0)),
                (false, true) => step(coarse, face, inside.1, inside.2, 2 + usize::from(b > 0)),
                // Off a corner of the face: the two edges' texels are enough.
                (true, true) => continue,
            };
            let (z, seed) = envelope[join(coarse, f, x, y)];
            if seed != NONE && !near[..found].contains(&seed) {
                near[found] = seed;
                found += 1;
                least = least.min(z);
            }
        }
        let here_m = f64::from(here) / per_metre;
        if found == 0 || f64::from(least) > here_m + SKIP_METRES {
            return here;
        }
        let up = centre(size, face, i as u32, j as u32);
        let p = up.map(|c| c * radius);
        let rough = rough(up);
        let z = near[..found].iter().fold(f64::MAX, |z, &seed| {
            z.min(section(&seeds[seed as usize].1, p, rough))
        });
        // Rounded to the nearest unit, below the sea too.
        let z = (z.min(20_000.0) * per_metre + 100_000.5) as i32 - 100_000;
        i32::from(here).min(z) as i16
    };
    let mut lowered = vec![0i16; heights.len()];
    par_fill(&mut lowered, PIECE, threads, lowest);
    let mut mask = vec![0u8; heights.len()];
    let before: &[i16] = heights;
    let floor = (FLOOR_METRES * per_metre) as i16;
    par_fill(&mut mask, PIECE, threads, |t| {
        if lowered[t] < before[t] && lowered[t] < floor {
            FJORD_MASK
        } else {
            u8::from(i32::from(before[t]) - i32::from(lowered[t]) > marked)
        }
    });
    par_chunks(heights, PIECE, threads, |from, chunk| {
        chunk.copy_from_slice(&lowered[from..from + chunk.len()]);
    });
    mask
}

/// The eight neighbours of a texel of the map, [`usize::MAX`] for the diagonals that would cross a
/// face's edge.
pub(super) fn around(size: u32, t: usize) -> [usize; 8] {
    let (face, i, j) = split(size, t);
    let last = i64::from(size) - 1;
    const OFFSETS: [(i64, i64); 8] = [
        (-1, 0),
        (1, 0),
        (0, -1),
        (0, 1),
        (-1, -1),
        (1, -1),
        (-1, 1),
        (1, 1),
    ];
    std::array::from_fn(|side| {
        let (di, dj) = OFFSETS[side];
        let (a, b) = (i64::from(i) + di, i64::from(j) + dj);
        if (0..=last).contains(&a) && (0..=last).contains(&b) {
            join(size, face, a as u32, b as u32)
        } else if side < 4 {
            let (f, a, b) = step(size, face, i, j, side);
            join(size, f, a, b)
        } else {
            usize::MAX
        }
    })
}

/// Lowers the carved walls (the texels of `mask` and those against them) until none stands more
/// than [`WALL_LIMIT`] over any of its eight neighbours, and marks what it lowers. Round by round,
/// each from the last round's heights, so the result is the same at any number of threads.
fn limit_walls(heights: &mut [i16], mask: &mut [u8], size: u32, radius: f64, threads: usize) {
    let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);
    let floor = (FLOOR_METRES * per_metre) as i32;
    let count = mask.len();
    let position = |t: usize| {
        let (face, i, j) = split(size, t);
        centre(size, face, i, j).map(|c| c * radius)
    };
    let mut active: Vec<u32> = par_pieces(count.div_ceil(PIECE), threads, |piece| {
        let from = piece * PIECE;
        (from..(from + PIECE).min(count))
            .filter(|&t| {
                mask[t] != 0
                    || around(size, t)
                        .iter()
                        .any(|&n| n != usize::MAX && mask[n] != 0)
            })
            .map(|t| t as u32)
            .collect::<Vec<_>>()
    })
    .concat();
    // The next round's active texels are marked in a bitset as the changes are found; the touched
    // words are listed when a word goes from empty to marked, so only those are read and cleared.
    let words = count.div_ceil(64);
    let marked: Vec<AtomicU64> = (0..words).map(|_| AtomicU64::new(0)).collect();
    let touched: Vec<AtomicU32> = (0..words).map(|_| AtomicU32::new(0)).collect();
    let touched_len = AtomicUsize::new(0);
    while !active.is_empty() {
        let last: &[i16] = heights;
        let changed: Vec<(u32, i16)> = par_pieces(active.len().div_ceil(PIECE), threads, |piece| {
            let from = piece * PIECE;
            let part = &active[from..(from + PIECE).min(active.len())];
            let limited = part.iter().filter_map(|&t| {
                let here = i32::from(last[t as usize]);
                if here <= floor {
                    return None;
                }
                let p = position(t as usize);
                let near = around(size, t as usize);
                let mut z = here;
                for &n in &near {
                    if n == usize::MAX {
                        continue;
                    }
                    // The least that the bound can be: the neighbours are over a metre apart.
                    let base = i32::from(last[n]).max(floor);
                    if base >= z {
                        continue;
                    }
                    let q = position(n);
                    let apart: [f64; 3] = std::array::from_fn(|k| p[k] - q[k]);
                    let d = apart.iter().map(|a| a * a).sum::<f64>().sqrt();
                    z = z.min(base + (WALL_LIMIT * d * per_metre) as i32);
                }
                if z >= here {
                    return None;
                }
                for &n in &near {
                    if n == usize::MAX {
                        continue;
                    }
                    let word = n >> 6;
                    if marked[word].fetch_or(1u64 << (n & 63), Ordering::Relaxed) == 0 {
                        let slot = touched_len.fetch_add(1, Ordering::Relaxed);
                        touched[slot].store(word as u32, Ordering::Relaxed);
                    }
                }
                Some((t, z as i16))
            });
            limited.collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect();
        for &(t, z) in &changed {
            heights[t as usize] = z;
            mask[t as usize] = mask[t as usize].max(1);
        }
        let mut next = Vec::new();
        let used = touched_len.swap(0, Ordering::Relaxed);
        for slot in &touched[..used] {
            let word = slot.load(Ordering::Relaxed) as usize;
            let mut bits = marked[word].swap(0, Ordering::Relaxed);
            while bits != 0 {
                let bit = bits.trailing_zeros() as usize;
                next.push((word * 64 + bit) as u32);
                bits &= bits - 1;
            }
        }
        active = next;
    }
}

/// Dries the slivers of lake that the carving left: the lakes that touch carved ground and are
/// nowhere three texels wide are filled to their own level, so the water still crosses them.
/// Returns the texels filled.
pub(super) fn dry_slivers(
    heights: &mut [i16],
    lake: &mut [i16],
    mask: &[u8],
    size: u32,
    threads: usize,
) -> u64 {
    if mask.is_empty() {
        return 0;
    }
    let grid = Grid::new(size);
    let level: &[i16] = lake;
    let same = |t: usize| {
        grid.neighbours(t)
            .into_iter()
            .filter(move |&n| n != NONE && level[n as usize] == level[t])
            .map(|n| n as usize)
    };
    // 0 for dry ground, 1 for a lake's texel, 2 for one with lake on every side of it.
    let mut state = vec![0u8; level.len()];
    par_fill(&mut state, PIECE, threads, |t| {
        if level[t] == NO_LAKE {
            return 0;
        }
        let all = grid.neighbours(t).iter().filter(|&&n| n != NONE).count();
        1 + u8::from(same(t).count() == all)
    });
    // The lakes that are wide somewhere reach out from there: only their shores are walked.
    let mut wide: Vec<usize> = par_pieces(state.len().div_ceil(PIECE), threads, |piece| {
        let from = piece * PIECE;
        (from..(from + PIECE).min(state.len()))
            .filter(|&t| state[t] == 1 && same(t).any(|n| state[n] == 2))
            .collect::<Vec<_>>()
    })
    .concat();
    for &t in &wide {
        state[t] = 2;
    }
    while let Some(t) = wide.pop() {
        for n in same(t) {
            if state[n] == 1 {
                state[n] = 2;
                wide.push(n);
            }
        }
    }
    let thin: Vec<usize> = par_pieces(state.len().div_ceil(PIECE), threads, |piece| {
        let from = piece * PIECE;
        (from..(from + PIECE).min(state.len()))
            .filter(|&t| state[t] == 1)
            .collect::<Vec<_>>()
    })
    .concat();
    let mut dried = Vec::new();
    for &first in &thin {
        if state[first] != 1 {
            continue;
        }
        state[first] = 0;
        let mut body = vec![first];
        let mut k = 0;
        while k < body.len() {
            for n in same(body[k]) {
                if state[n] == 1 {
                    state[n] = 0;
                    body.push(n);
                }
            }
            k += 1;
        }
        if body.iter().any(|&t| mask[t] != 0) {
            dried.append(&mut body);
        }
    }
    for &t in &dried {
        heights[t] = heights[t].max(lake[t]);
        lake[t] = NO_LAKE;
    }
    dried.len() as u64
}
