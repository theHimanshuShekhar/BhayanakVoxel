//! The landform model of the world map (#290, #246's C2): plates place the continents and the
//! lines of the great ranges, warped noise draws the coasts and the archipelagos, and monotone
//! splines turn the fields into elevation, the Landform family and its variant
//! (`docs/terrain.md`, "World-map stages" 1 to 3 and 6).
//!
//! Ported from the prototype (`prototype/landform-model` at 330ff37, `landform_proto/model.rs`) and
//! made **deterministic and parallel**:
//! - the arithmetic is `+ - * /`, `sqrt` and comparisons (ADR 0003): the prototype's Gaussian
//!   is [`bell`], its `powf` is a product, its great-circle distance a chord;
//! - the noise, the domain warp, the ridges and the splines are #289's toolkit (`crate::noise`);
//! - every stage is cut into pieces of a fixed size ([`PIECE`](super::PIECE)) and run with
//!   `machine::par_fill` and `par_fold`; what is folded is an integer sum, a least or a greatest
//!   (the rank of a value among the Planet's area is a histogram of integers), so the map is the
//!   same at any number of threads.
//!
//! **The stages**, each timed in [`Times`]:
//! 1. *plates*: the plates ([`Plates::new`]) and, for every texel, what the plates make of it, with
//!    the noise fields that the next stages need (coast, arcs, erosion field, plateau selector),
//!    kept as 16-bit numbers (24 bytes a texel) between the stages;
//! 2. *shape*: the continentalness is calibrated so that 55% of the area is below zero, and the
//!    other two fields are made uniform on `[-1, 1]` (the rank of a value among the area is a
//!    lookup in a histogram); then each texel's height, Landform family and variant follow from the
//!    splines and the ridges;
//! 3. *normalise*: sea level is placed so that [`OCEAN_SHARE`] of the area is below it and the
//!    summit and the deepest trench are brought within [`PEAK_UNITS`] and [`TRENCH_UNITS`].
//!
//! **Sizes are in km, whatever the radius** (ADR 0008), and so are the noise's wavelengths, so a
//! bigger Planet has more continents and not bigger ones, and the 40 km test Planet has one or two
//! land masses and a sea.

use std::time::{Duration, Instant};

use machine::{par_fill, par_fold};

use super::plates::{PlateOut, Plates, dot, length, scale, sub};
use super::{
    ELEVATION_UNITS_PER_METRE, PEAK_UNITS, PIECE, TRENCH_UNITS, area_weights, centre, split,
    units as elevation_units,
};
use crate::noise::{Fbm, Ridges, Spline, Warp, salt};

/// The share of the Planet's area that is ocean (#243: about 55%).
pub const OCEAN_SHARE: f64 = 0.55;

/// A Gaussian `exp(-((x - mu) / sigma)² / 2)` made of `+ - * /` alone, so that it is the same on
/// every machine: `1 / (1 + t / 16)^16` with `t = z² / 2`, which is within a few percent of the
/// Gaussian to three sigma and has a longer tail.
pub fn bell(x: f64, mu: f64, sigma: f64) -> f64 {
    let z = (x - mu) / sigma;
    let a = 1.0 / (1.0 + z * z * (1.0 / 32.0));
    let a2 = a * a;
    let a4 = a2 * a2;
    let a8 = a4 * a4;
    a8 * a8
}

/// Hermite's smooth step from 0 at `a` to 1 at `b`.
pub fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `x` to the power 1.25, for `x` in `[0, 1]`.
fn pow_1_25(x: f64) -> f64 {
    x * x.sqrt().sqrt()
}

/// The Landform families, as stored in a texel (`Family` in the parent module): the land's, which
/// the shape fields choose (the ocean is the height's, in the parent module).
pub const RANGE: u8 = 0;
pub const PLATEAU: u8 = 1;
pub const CANYON: u8 = 2;
pub const VALLEY: u8 = 3;
pub const PLAINS: u8 = 4;
pub const COAST: u8 = 5;

/// What the shape stage gives a texel besides its height.
#[derive(Clone, Copy, Debug, Default)]
struct Shaped {
    /// Height above sea level before the sea level is placed, in metres.
    height: f32,
    family: u8,
    variant: u8,
    /// How hard the plates push the land up here, as a share of 255: the collision belts
    /// (`range`, harder where `conv` says the plates collide hardest), shaped by the Province's
    /// uplift. The erosion's uplift.
    uplift: u8,
    /// The Province's hardness at the texel, 0 (soft) to 255 (hard) (#417).
    hardness: u8,
}

/// How long the stages of the model took.
#[derive(Clone, Copy, Debug, Default)]
pub struct Times {
    pub plates: Duration,
    pub shape: Duration,
    pub normalise: Duration,
}

/// What the model makes: a texel's elevation (units of 25 cm), the family the shape fields chose
/// for it if it is land, and its variant. Ocean is not decided here: the world map calls a texel
/// ocean when its eroded elevation is below the sea.
pub struct Landform {
    pub elevation: Vec<i16>,
    pub family: Vec<u8>,
    pub variant: Vec<u8>,
    /// The uplift of each texel (see [`Shaped::uplift`]): the plates' collision belts, shaped by
    /// the Province.
    pub uplift: Vec<u8>,
    /// The Province hardness of each texel, 0 (soft) to 255 (hard) (#417).
    pub hardness: Vec<u8>,
    /// The Provinces this land was made under.
    pub provinces: super::Provinces,
}

// ---------------------------------------------------------------------------------------------
// The noise of the model.

/// Fractal noise normalised as the prototype's was: the sum of `octaves` octaves of `gain` over
/// the sum of their amplitudes, times 0.8, so that it lies within ±0.98 and is mostly within ±0.5.
struct Field {
    fbm: Fbm,
    scale: f64,
}

impl Field {
    fn new(seed: u64, tag: u64, wavelength_km: f64, octaves: u32, gain: f64) -> Field {
        let mut amplitude = 1.0;
        let mut total = 0.0;
        for _ in 0..octaves {
            total += amplitude;
            amplitude *= gain;
        }
        Field {
            fbm: Fbm::new(salt(seed, tag), 1.0 / wavelength_km, octaves, gain, true),
            scale: 0.8 / total,
        }
    }

    fn at(&self, p: [f64; 3]) -> f64 {
        self.fbm.value(p) * self.scale
    }
}

/// Every noise the model uses, made once from the seed.
pub(super) struct Noises {
    /// Moves the plates' edges.
    pub(super) plates: Warp,
    /// Moves the coasts, the archipelagos' chains.
    coast: Warp,
    coast_noise: Field,
    /// Moves the chains of islands (their own, as the prototype's: the coast's warp is not).
    chain_warp: Warp,
    arc_line: Field,
    arc_mask: Field,
    arc_patch: Field,
    /// Moves the erosion field and the plateau selector.
    upland: Warp,
    erosion: Field,
    plateau: Field,
    ridges: Ridges,
    hills_fine: Field,
    hills_broad: Field,
    plateau_top: Field,
    canyon_warp: Warp,
    canyon_line: Field,
    canyon_gate: Field,
    valley_warp: Warp,
    valley_line: Field,
    variant: Field,
    base: Spline,
    amplitude: Spline,
}

impl Noises {
    pub(super) fn new(seed: u64) -> Noises {
        let s = seed ^ 0x6C61_6E64_666F_726D;
        let spline = |points: &[(f64, f64)]| Spline::pchip(0, points).expect("the model's splines");
        Noises {
            plates: Warp::new(salt(s, 1), 1.0 / 240.0, [2, 3], [40.0, 90.0]),
            coast: Warp::new(salt(s, 2), 1.0 / 250.0, [1, 3], [50.0, 55.0]),
            coast_noise: Field::new(s, 3, 115.0, 4, 0.5),
            chain_warp: Warp::new(salt(s, 21), 1.0 / 190.0, [1, 1], [10.0, 70.0]),
            arc_line: Field::new(s, 4, 165.0, 2, 0.4),
            arc_mask: Field::new(s, 5, 90.0, 2, 0.5),
            arc_patch: Field::new(s, 6, 85.0, 2, 0.5),
            upland: Warp::new(salt(s, 7), 1.0 / 260.0, [1, 2], [50.0, 70.0]),
            erosion: Field::new(s, 8, 270.0, 3, 0.5),
            plateau: Field::new(s, 9, 230.0, 3, 0.5),
            ridges: Ridges::new(
                Fbm::new(salt(s, 10), 1.0 / 190.0, 2, 0.4, true),
                Fbm::new(salt(s, 11), 1.0 / 62.0, 2, 0.45, true),
                900.0,
                0.6,
            ),
            hills_fine: Field::new(s, 12, 26.0, 3, 0.5),
            hills_broad: Field::new(s, 13, 110.0, 2, 0.5),
            plateau_top: Field::new(s, 14, 40.0, 2, 0.5),
            canyon_warp: Warp::new(salt(s, 15), 1.0 / 150.0, [1, 1], [20.0, 25.0]),
            canyon_line: Field::new(s, 16, 170.0, 2, 0.5),
            canyon_gate: Field::new(s, 17, 110.0, 2, 0.5),
            valley_warp: Warp::new(salt(s, 18), 1.0 / 170.0, [1, 1], [25.0, 30.0]),
            valley_line: Field::new(s, 19, 230.0, 2, 0.5),
            variant: Field::new(s, 20, 90.0, 3, 0.5),
            // Continentalness (uniform on [-1, 0] in the sea and [0, 1] on land) to the height of
            // the sea floor or the lowland, in metres.
            base: spline(&[
                (-1.0, -3000.0),
                (-0.62, -2550.0),
                (-0.34, -1900.0),
                (-0.20, -330.0),
                (-0.09, -130.0),
                (0.0, 0.0),
                (0.12, 110.0),
                (0.4, 260.0),
                (0.75, 420.0),
                (1.0, 520.0),
            ]),
            // The erosion field (low: young, rugged ranges; high: worn flat) to the crest height of
            // a range, in metres.
            amplitude: spline(&[
                (-2.2, 8300.0),
                (-1.6, 7500.0),
                (-1.2, 6100.0),
                (-0.92, 4900.0),
                (-0.7, 3700.0),
                (-0.45, 2500.0),
                (-0.2, 1200.0),
                (0.1, 300.0),
                (1.0, 0.0),
            ]),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Ranks: a value's place among the Planet's area.

/// A histogram of values weighted by the area of the texel they are at, over `[low, high)`, made
/// of integers so that it is the same however it is summed.
#[derive(Clone)]
struct Histogram {
    low: f64,
    width: f64,
    bins: Vec<u64>,
}

impl Histogram {
    fn new(low: f64, high: f64, bins: usize) -> Histogram {
        Histogram {
            low,
            width: (high - low) / bins as f64,
            bins: vec![0; bins],
        }
    }

    fn add(&mut self, x: f64, weight: u64) {
        let at = ((x - self.low) / self.width).max(0.0) as usize;
        let last = self.bins.len() - 1;
        self.bins[at.min(last)] += weight;
    }

    fn merge(&mut self, other: &Histogram) {
        for (a, b) in self.bins.iter_mut().zip(&other.bins) {
            *a += b;
        }
    }

    /// The cumulative area at the edges of the bins, as a share of the whole.
    fn into_rank(self) -> Rank {
        let total: u64 = self.bins.iter().sum();
        let mut sum = 0u64;
        let mut cumulative = Vec::with_capacity(self.bins.len() + 1);
        cumulative.push(0.0);
        for b in &self.bins {
            sum += b;
            cumulative.push(sum as f64 / total.max(1) as f64);
        }
        Rank {
            low: self.low,
            width: self.width,
            cumulative,
        }
    }
}

/// The share of the Planet's area whose value is below `x`: a continuous, non-decreasing lookup in
/// the histogram, so a value's rank is uniform on `[0, 1]`.
struct Rank {
    low: f64,
    width: f64,
    cumulative: Vec<f64>,
}

impl Rank {
    fn of(&self, x: f64) -> f64 {
        let t = (x - self.low) / self.width;
        let last = self.cumulative.len() - 1;
        if t <= 0.0 {
            return 0.0;
        }
        if t >= last as f64 {
            return 1.0;
        }
        let i = t as usize;
        let f = t - i as f64;
        self.cumulative[i] + f * (self.cumulative[i + 1] - self.cumulative[i])
    }
}

// ---------------------------------------------------------------------------------------------
// Stage 1: the plates and the noise fields.

/// What stage 1 keeps of a texel: 16-bit numbers, so that the model at the map's size needs 24
/// bytes a texel between the stages (`size`² × 6 texels).
#[derive(Clone, Copy, Debug, Default)]
struct Cell {
    /// The signed distance to the coast of the plates, in 1/64 km.
    coast: i16,
    /// The coasts' own noise, in 1/30000.
    wander: i16,
    /// The erosion field's and the plateau selector's raw noise, in 1/30000.
    erosion: i16,
    plateau_noise: i16,
    /// In 1/65535, each: the chains of islands the noise makes, the plates' own island arc (and
    /// the arc cut to patches), a trench, a mid-ocean ridge, a collision belt, a plateau behind
    /// it, and how hard the plates collide.
    chains: u16,
    island: u16,
    arc: u16,
    trench: u16,
    ridge: u16,
    range: u16,
    plateau: u16,
    conv: u16,
}

fn unit16(x: f64) -> u16 {
    (x.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

fn from16(x: u16) -> f64 {
    f64::from(x) / 65535.0
}

const SIGNED: f64 = 30000.0;

fn signed16(x: f64) -> i16 {
    (x.clamp(-1.0, 1.0) * SIGNED).round() as i16
}

fn from_signed16(x: i16) -> f64 {
    f64::from(x) / SIGNED
}

const COAST_SCALE: f64 = 64.0;

/// The model at one size: the noise, the plates and the geometry.
struct Model {
    size: u32,
    /// The feature radius: the physical radius divided by [`super::Scaling::horizontal`], so the
    /// model's km sizes scale gently with the Planet's radius (#397).
    radius_km: f64,
    /// The relief's scale ([`super::Scaling::height`]): peaks and trenches in metres.
    height_scale: f64,
    threads: usize,
    noises: Noises,
    plates: Plates,
}

impl Model {
    /// The position of texel `index`, in km from the centre, and its unit direction.
    fn place(&self, index: usize) -> ([f64; 3], [f64; 3]) {
        let (face, i, j) = split(self.size, index);
        let up = centre(self.size, face, i, j);
        (scale(up, self.radius_km), up)
    }

    fn cell(&self, index: usize) -> Cell {
        let n = &self.noises;
        let (p, up) = self.place(index);
        let out: PlateOut = self.plates.at(n.plates.apply(p, up));
        let q = n.coast.apply(p, up);
        let wander = n.coast_noise.at(q);
        let line = 1.0
            - (n.arc_line.at(n.chain_warp.apply(p, up)) * 3.6)
                .abs()
                .min(1.0);
        let chains = smoothstep(0.78, 0.93, line) * smoothstep(-0.25, 0.08, n.arc_mask.at(p));
        let patch = smoothstep(-0.12, 0.2, n.arc_patch.at(p));
        let u = n.upland.apply(p, up);
        Cell {
            coast: (f64::from(out.coast) * COAST_SCALE).round() as i16,
            wander: signed16(wander),
            erosion: signed16(n.erosion.at(u)),
            plateau_noise: signed16(n.plateau.at(u)),
            chains: unit16(chains),
            island: unit16(f64::from(out.arc)),
            arc: unit16(f64::from(out.arc) * patch),
            trench: unit16(f64::from(out.trench)),
            ridge: unit16(f64::from(out.ridge)),
            range: unit16(f64::from(out.range)),
            plateau: unit16(f64::from(out.plateau)),
            conv: unit16(f64::from(out.conv)),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Stage 2: the fields' ranks, then the shape.

/// What the continentalness is made of, at a cell: the plates' distance to the coast and the
/// coasts' noise (cut to unit spread by `spread`), before it is calibrated.
fn base_field(cell: &Cell, spread: f64) -> f64 {
    let sc = f64::from(cell.coast) / COAST_SCALE;
    0.9 * (sc / 190.0).clamp(-1.4, 1.4) + 0.25 * from_signed16(cell.wander) / spread
}

/// A band where the plates' coast is shallow sea, in which chains of islands rise.
fn island_band(base: f64, edge: (f64, f64)) -> f64 {
    smoothstep(-1.1, -0.6, base) * (1.0 - smoothstep(edge.0, edge.1, base))
}

/// The continentalness before it is calibrated: the plates and the noise, with chains of islands in
/// the shallows and the plates' own arcs lifting themselves clear of the sea.
fn raw_continentalness(cell: &Cell, spread: f64) -> f64 {
    let base = base_field(cell, spread);
    let band = island_band(base, (-0.6, -0.3));
    // The plates' island arcs lift themselves clear of the sea, but not in the shallows by a
    // coast: there an arc is a bridge that joins two continents (the prototype's arcs did not
    // fade, and 4 to 8 continents became 2 or 3 land masses; #290's measurements are in
    // `docs/terrain.md`).
    let offshore = 1.0 - smoothstep(-0.6, -0.3, base);
    base + 1.5 * band * from16(cell.chains) + 2.0 * from16(cell.island) * offshore
}

/// How the model sees a cell once the fields are calibrated.
struct Fields {
    c: f64,
    e: f64,
    plateau_selector: f64,
    arc: f64,
    trench: f64,
    ridge: f64,
    range: f64,
    conv: f64,
}

/// The ranks that calibrate the fields (stage 2).
struct Ranks {
    spread: f64,
    c: Rank,
    e: Rank,
    plateau: Rank,
}

impl Ranks {
    fn fields(&self, cell: &Cell) -> Fields {
        let r = self.c.of(raw_continentalness(cell, self.spread));
        // Uniform on [-1, 0] in the sea and on [0, 1] on land.
        let c = if r < OCEAN_SHARE {
            -1.0 + r / OCEAN_SHARE
        } else {
            (r - OCEAN_SHARE) / (1.0 - OCEAN_SHARE)
        };
        let base = base_field(cell, self.spread);
        let plate_arc = from16(cell.arc);
        let band = island_band(base, (-0.3, 0.2));
        let arc = plate_arc.max(band * from16(cell.chains));
        let belt = from16(cell.range).clamp(0.0, 1.0);
        let conv = from16(cell.conv);
        // The erosion field: worn flat where high, young and rugged where low, and pulled down
        // along the collision belts.
        let e0 = -1.0 + 2.0 * self.e.of(from_signed16(cell.erosion));
        let e = (e0 * 0.8 - 1.5 * belt * (0.5 + 0.5 * conv) + 0.1).clamp(-2.2, 1.0);
        let p0 = -1.0 + 2.0 * self.plateau.of(from_signed16(cell.plateau_noise));
        let plateau_selector = (p0 + PLATEAU_PUSH * from16(cell.plateau)).clamp(-1.0, 1.4);
        Fields {
            c,
            e,
            plateau_selector,
            arc,
            trench: from16(cell.trench),
            ridge: from16(cell.ridge),
            range: belt,
            conv,
        }
    }
}

/// The two greatest collisions, at least a quarter of the way round the Planet apart, which are
/// the ranges that reach 6 to 8 km.
struct Giants {
    at: [[f64; 3]; 2],
}

/// How much the plateau's belt behind a collision pushes the plateau selector. The prototype's
/// `LP_PW` is 1.2, which gives 13 to 18% of the land in the port; the owner fitted this one so
/// that plateaus are about 10% of the land (the median of 18 seeds is 10.2% at 0.5, 7.0 to 16.2%;
/// `docs/terrain.md`, ADR 0008, 2026-12-02).
const PLATEAU_PUSH: f64 = 0.5;
/// The crest of a range is cut to this height, in metres (the prototype's `min(4600)`).
const CREST_CAP: f64 = 4600.0;

/// How far a giant range reaches, in km (sigma of its bell).
const GIANT_REACH_KM: f64 = 85.0;
/// The height a giant range adds to its crest, in metres.
const GIANT_HEIGHT: f64 = 4700.0;

impl Giants {
    /// The weight of the giants at a point: 1 at the middle of one.
    fn near(&self, up: [f64; 3], radius_km: f64) -> f64 {
        let mut best = 0.0f64;
        for g in &self.at {
            // The chord, which is the arc for the few hundred km that the bell reaches.
            let d = length(sub(up, *g)) * radius_km;
            best = best.max(bell(d, 0.0, GIANT_REACH_KM));
        }
        best
    }
}

/// The most Provinces that are blended at one point. Three meet at a corner and the sites are tens
/// of kilometres apart, so this is never reached.
const MOST_PROVINCES_AT_A_POINT: usize = 8;

/// The share of a valley's full cut at a point, 0 to 1, among the Provinces `near` it (their weight
/// and valley spacing in km).
///
/// A Province's valley spacing stretches the valley noise's wavelength: wider spacing, farther
/// apart valleys (#417). Each Province samples the noise at its own FIXED width and the cuts are
/// blended by the weights, so that across a border one network of valleys fades out as the other
/// fades in (#511). Dividing the position by the blended spacing instead swept the noise through
/// many phases across a border, which drew straight ridges and trenches along it.
fn valley_cut(n: &Noises, p: [f64; 3], up: [f64; 3], near: &[(f64, f64)]) -> f64 {
    let vq = n.valley_warp.apply(p, up);
    let (mut cut, mut total) = (0.0, 0.0);
    for &(weight, spacing_km) in near {
        let wide = (spacing_km / 6.0).clamp(0.5, 1.8);
        let vg = n.valley_line.at(vq.map(|x| x / wide));
        cut += weight * (1.0 - smoothstep(0.0, 0.06, vg.abs()));
        total += weight;
    }
    cut / total
}

/// What a texel is made into, from its fields and the noise at its position.
fn shape(
    model: &Model,
    giants: &Giants,
    f: &Fields,
    p: [f64; 3],
    up: [f64; 3],
    provinces: &super::Provinces,
) -> Shaped {
    let n = &model.noises;
    // The Provinces that are blended here, with their weights, for the noise that each one samples
    // at its own width (#511). No more than a few meet at a point.
    let mut near = [(0.0, 0.0); MOST_PROVINCES_AT_A_POINT];
    let mut nears = 0;
    let province = provinces.sample_each(up, |weight, spacing_km| {
        if nears < near.len() {
            near[nears] = (weight, spacing_km);
            nears += 1;
        }
    });
    let hardness = (province.hardness.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    let c = f.c;
    let e = f.e;
    let ps = f.plateau_selector;
    // Open sea with no island arc over it: every land term below is a product with a factor that
    // is exactly 0 there (`land`, `inland`, the giants' `smoothstep(0, 0.08, c)`, the canyon and
    // valley masks), so only the sea floor's terms are worked out, and not the ridge, hill,
    // canyon, valley and plateau noise, which is more than half the stage on a Planet that is 55%
    // sea. The same heights, bit for bit, as the full sum.
    if c <= -0.02 && f.arc <= 0.0 {
        let mut h = n.base.eval(&[c]);
        let ocean = 1.0 - smoothstep(-0.12, -0.02, c);
        let trench =
            f.trench * ocean * smoothstep(-0.85, -0.4, c) * (1.0 - smoothstep(-0.3, -0.15, c));
        h -= 1750.0 * trench;
        h += 1300.0 * f.ridge * ocean * smoothstep(-0.9, -0.5, c);
        let variant = ((n.variant.at(p) / 0.8) * 0.5 + 0.5).clamp(0.0, 1.0);
        return Shaped {
            height: (h * model.height_scale) as f32,
            family: COAST,
            variant: (variant * 255.0 + 0.5) as u8,
            uplift: 0,
            hardness,
        };
    }
    let land = smoothstep(-0.02, 0.05, c);
    let inland = smoothstep(0.015, 0.22, c);
    // The mountain mask: rugged erosion field, away from the sea.
    let rugged = 1.0 - smoothstep(-0.8, -0.1, e);
    let mt = rugged * inland;
    // Ridges, from #289's slope-warped folded noise, as a share of the crest's height.
    let ridge_value = n.ridges.value(p, up);
    let rid = pow_1_25(((ridge_value + 1.2) / 1.4).clamp(0.0, 1.0));
    let amp = n.amplitude.eval(&[e]).min(CREST_CAP);
    let giant_weight = giants.near(up, model.radius_km) * f.range.sqrt().min(1.0);
    let giant = GIANT_HEIGHT * giant_weight * (0.15 + 0.85 * rid) * smoothstep(0.0, 0.08, c);
    let crest = mt * amp * (0.06 + 0.94 * rid) + giant;
    // A plateau: a raised tableland with a steep rim and terraces.
    let pm =
        smoothstep(0.42, 0.78, ps) * smoothstep(0.12, 0.35, c) * (1.0 - smoothstep(0.35, 0.8, mt));
    let terrace = smoothstep(0.62, 0.74, ps);
    let plat = pm * (1050.0 + 450.0 * terrace + 120.0 * n.plateau_top.at(p));
    // Canyons: narrow cuts along the zero line of a warped noise, inside tablelands and uplands.
    let cg = n.canyon_line.at(n.canyon_warp.apply(p, up));
    // A plateau Province (canyon country, badlands) opens the gate: its tablelands are cut by the
    // canyons wherever the cut noise runs, not only where the gate noise allows them (#417).
    let plateau_province = province.uplift[2].clamp(0.0, 1.2);
    let gate = (smoothstep(-0.3, -0.05, n.canyon_gate.at(p)) + 0.9 * plateau_province).min(1.0);
    let cmask = smoothstep(
        0.25,
        0.6,
        pm.max(0.7 * smoothstep(0.3, 0.7, c) * (1.0 - mt)),
    ) * gate;
    let canyon = cmask * (1.0 - smoothstep(0.0, 0.05, cg.abs()));
    // Valleys: broad cuts along the foot and through the middle of the ranges.
    let vmask = smoothstep(0.03, 0.2, rugged * inland) * (1.0 - smoothstep(0.55, 0.95, mt));
    let valley = if vmask > 0.0 {
        vmask * valley_cut(n, p, up, &near[..nears])
    } else {
        0.0
    };
    let base = n.base.eval(&[c]);
    let hills_broad = n.hills_broad.at(p);
    let hills = n.hills_fine.at(p) + 1.6 * hills_broad;
    let rough = 70.0 + 220.0 * (1.0 - smoothstep(-0.3, 0.2, e));
    let mut h = base + crest + plat * land + hills * rough * land
        - 1300.0 * canyon
        - 750.0 * valley * (1.0 - canyon);
    // The Province's uplift style and strength shape the land it lifted (#417): folds raise the
    // ridges, blocks step uplands, plateaus lift tablelands, swells and domes broaden the land.
    // The styles are blended continuously across a Province border, so the height is too.
    let [fold, block, plateau_style, swell, dome] = province.uplift;
    // Not at the coast: the plates alone decide where the coast is, so that a Province never
    // joins two land masses with a neck (ADR 0008's continents hold on the pinned seed).
    h += land
        * smoothstep(0.03, 0.14, c)
        * (fold * 280.0 * (0.35 + 0.65 * rid)
            + block * 210.0 * (0.4 + 0.6 * smoothstep(0.15, 0.7, c))
            + plateau_style * 300.0 * (0.4 + 0.6 * pm.max(smoothstep(0.12, 0.4, c)))
            + swell * 85.0
            + dome * 150.0 * (0.6 + 0.4 * hills_broad.max(0.0)));
    // Island arcs and trenches, and the ridges of the sea floor.
    h += f.arc * (700.0 + 900.0 * rid) * smoothstep(-0.2, 0.02, c).max(0.5);
    let ocean = 1.0 - smoothstep(-0.12, -0.02, c);
    let trench = f.trench * ocean * smoothstep(-0.85, -0.4, c) * (1.0 - smoothstep(-0.3, -0.15, c));
    h -= 1750.0 * trench;
    h += 1300.0 * f.ridge * ocean * smoothstep(-0.9, -0.5, c);
    // The family, from the same values that made the land.
    let range = (mt * (amp / 3200.0).min(1.0) * (0.3 + 0.7 * rid))
        .max(f.arc * 0.9)
        .min(1.0);
    let family = if canyon > 0.4 {
        CANYON
    } else if valley > 0.45 {
        VALLEY
    } else if range > 0.32 {
        RANGE
    } else if pm > 0.5 {
        PLATEAU
    } else if c < 0.08 {
        COAST
    } else {
        PLAINS
    };
    let variant = ((n.variant.at(p) / 0.8) * 0.5 + 0.5).clamp(0.0, 1.0);
    let plate_uplift = (f.range * (0.5 + 0.5 * f.conv)).clamp(0.0, 1.0) * land;
    let strength = province.uplift_strength.clamp(0.0, 1.5);
    let uplift = (plate_uplift * (0.7 + 0.4 * strength)).clamp(0.0, 1.0);
    Shaped {
        height: (h * model.height_scale) as f32,
        family,
        variant: (variant * 255.0 + 0.5) as u8,
        uplift: (uplift * 255.0 + 0.5) as u8,
        hardness,
    }
}

// ---------------------------------------------------------------------------------------------
// The build.

/// The size of the grid the model is run on for a map of `size` texels a face.
pub fn model_size(size: u32) -> u32 {
    size
}

/// Runs the model on a map of `size` texels a face: the elevation, family and variant of every
/// texel, `threads` threads at most. The result does not depend on `threads`.
#[cfg_attr(not(test), allow(dead_code))]
pub fn build(seed: u64, size: u32, radius_voxels: i32, threads: usize) -> (Landform, Times) {
    build_with_progress(seed, size, radius_voxels, threads, None)
}

/// [`build`], calling `progress` with a stage name and a fraction from 0 to 1 of this stage's
/// work at each stage boundary (#417): the client's progress screen while a new map builds.
pub fn build_with_progress(
    seed: u64,
    size: u32,
    radius_voxels: i32,
    threads: usize,
    progress: Option<&(dyn Fn(&'static str, f64) + Send + Sync)>,
) -> (Landform, Times) {
    let report = |stage: &'static str, fraction: f64| {
        if let Some(progress) = progress {
            progress(stage, fraction);
        }
    };
    report("Raising the plates", 0.0);
    let radius_km = f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE / 1000.0;
    let scaling = super::Scaling::for_radius_km(radius_km);
    let feature_radius = scaling.feature_radius_km(radius_km);
    let started = Instant::now();
    let noises = Noises::new(seed);
    let plates = Plates::new(seed, feature_radius, &noises.plates, threads);
    let provinces =
        super::Provinces::new(seed, radius_voxels, feature_radius, &plates, &noises.plates);
    let model = Model {
        size,
        radius_km: feature_radius,
        height_scale: scaling.height,
        threads,
        noises,
        plates,
    };
    let count = 6 * (size as usize).pow(2);
    let mut cells = vec![Cell::default(); count];
    par_fill(&mut cells, PIECE, threads, |index| model.cell(index));
    let plates_took = started.elapsed();
    report("Raising the plates", 0.25);

    let shape_started = Instant::now();
    let weights = area_weights(size, threads);
    let face = weights.len();
    // The ranks: histograms of the area at each value, folded on all threads (integers).
    let spread = spread_of(&cells, threads);
    let histograms = par_fold(
        count.div_ceil(PIECE),
        threads,
        || {
            (
                Histogram::new(-8.0, 8.0, 1 << 14),
                Histogram::new(-1.0, 1.0, 1 << 12),
                Histogram::new(-1.0, 1.0, 1 << 12),
            )
        },
        |(c, e, p), piece| {
            for index in piece * PIECE..((piece + 1) * PIECE).min(count) {
                let w = u64::from(weights[index % face]);
                let cell = &cells[index];
                c.add(raw_continentalness(cell, spread), w);
                e.add(from_signed16(cell.erosion), w);
                p.add(from_signed16(cell.plateau_noise), w);
            }
        },
    );
    let mut merged = (
        Histogram::new(-8.0, 8.0, 1 << 14),
        Histogram::new(-1.0, 1.0, 1 << 12),
        Histogram::new(-1.0, 1.0, 1 << 12),
    );
    for (c, e, p) in &histograms {
        merged.0.merge(c);
        merged.1.merge(e);
        merged.2.merge(p);
    }
    let ranks = Ranks {
        spread,
        c: merged.0.into_rank(),
        e: merged.1.into_rank(),
        plateau: merged.2.into_rank(),
    };
    let giants = find_giants(&model, &cells, &ranks);
    report("Shaping the land", 0.35);
    let mut shaped = vec![Shaped::default(); count];
    par_fill(&mut shaped, PIECE, threads, |index| {
        let (p, up) = model.place(index);
        shape(
            &model,
            &giants,
            &ranks.fields(&cells[index]),
            p,
            up,
            &provinces,
        )
    });
    drop(cells);
    let shape_took = shape_started.elapsed();
    report("Shaping the land", 0.85);

    let normalise_started = Instant::now();
    let elevation = place_sea(&shaped, &weights, threads);
    report("Placing sea level", 0.95);
    let (family, variant, uplift, hardness) = (
        shaped.iter().map(|s| s.family).collect(),
        shaped.iter().map(|s| s.variant).collect(),
        shaped.iter().map(|s| s.uplift).collect(),
        shaped.iter().map(|s| s.hardness).collect(),
    );
    report("Placing sea level", 1.0);
    (
        Landform {
            elevation,
            family,
            variant,
            uplift,
            hardness,
            provinces,
        },
        Times {
            plates: plates_took,
            shape: shape_took,
            normalise: normalise_started.elapsed(),
        },
    )
}

/// The spread (standard deviation) of the coasts' noise: the integers' sums of its 16-bit values,
/// exact in any order, so the same at any number of threads.
fn spread_of(cells: &[Cell], threads: usize) -> f64 {
    let parts = par_fold(
        cells.len().div_ceil(PIECE),
        threads,
        || (0i64, 0i64),
        |(sum, squares), piece| {
            for cell in &cells[piece * PIECE..((piece + 1) * PIECE).min(cells.len())] {
                let w = i64::from(cell.wander);
                *sum += w;
                *squares += w * w;
            }
        },
    );
    let (sum, squares) = parts
        .into_iter()
        .fold((0i64, 0i64), |a, b| (a.0 + b.0, a.1 + b.1));
    let n = cells.len() as f64;
    let mean = sum as f64 / n;
    let variance = (squares as f64 / n - mean * mean).max(0.0);
    (variance.sqrt() / SIGNED).max(1e-6)
}

/// The two strongest collisions on land, the second at least a quarter of the way round the
/// Planet from the first, by the greatest score and the lowest index among equals.
fn find_giants(model: &Model, cells: &[Cell], ranks: &Ranks) -> Giants {
    let score = |index: usize| -> f64 {
        let f = ranks.fields(&cells[index]);
        f.range * f.conv * smoothstep(-0.02, 0.1, f.c)
    };
    let best = |avoid: Option<[f64; 3]>| -> usize {
        let parts = par_fold(
            cells.len().div_ceil(PIECE),
            model.threads,
            || None::<(f64, usize)>,
            |best, piece| {
                for index in piece * PIECE..((piece + 1) * PIECE).min(cells.len()) {
                    if let Some(a) = avoid {
                        let (_, up) = model.place(index);
                        if dot(up, a) >= 0.15 {
                            continue;
                        }
                    }
                    let s = score(index);
                    if best.is_none_or(|(b, i)| s > b || (s == b && index < i)) {
                        *best = Some((s, index));
                    }
                }
            },
        );
        parts
            .into_iter()
            .flatten()
            .fold(None::<(f64, usize)>, |a, b| match a {
                Some(a) if a.0 > b.0 || (a.0 == b.0 && a.1 < b.1) => Some(a),
                _ => Some(b),
            })
            .map_or(0, |(_, i)| i)
    };
    let first = best(None);
    let a = model.place(first).1;
    let second = best(Some(a));
    Giants {
        at: [a, model.place(second).1],
    }
}

/// The shift that puts [`OCEAN_SHARE`] of the area below sea level, and the soft limits of the
/// summit and the trench: elevation in units of 25 cm.
fn place_sea(shaped: &[Shaped], weights: &[u32], threads: usize) -> Vec<i16> {
    // The elevation is an `i16`: the histogram of the heights is over what one holds, and the
    // limit is applied to the heights that are brought to sea level, after the shift.
    const LIMIT: i32 = 1 << 15;
    let raw = |h: f32| (f64::from(h) * f64::from(ELEVATION_UNITS_PER_METRE)).round() as i32;
    let face = weights.len();
    let parts = par_fold(
        shaped.len().div_ceil(PIECE),
        threads,
        || (vec![0u64; 2 * LIMIT as usize], i32::MAX, i32::MIN),
        |(area, lo, hi), piece| {
            for index in piece * PIECE..((piece + 1) * PIECE).min(shaped.len()) {
                let r = raw(shaped[index].height);
                area[(r.clamp(-LIMIT + 1, LIMIT - 1) + LIMIT) as usize] +=
                    u64::from(weights[index % face]);
                *lo = (*lo).min(r);
                *hi = (*hi).max(r);
            }
        },
    );
    let mut area = vec![0u64; 2 * LIMIT as usize];
    let (mut lowest, mut highest) = (i32::MAX, i32::MIN);
    for (part, lo, hi) in parts {
        for (a, b) in area.iter_mut().zip(part) {
            *a += b;
        }
        (lowest, highest) = (lowest.min(lo), highest.max(hi));
    }
    let wanted = (area.iter().sum::<u64>() as f64 * OCEAN_SHARE) as u64;
    let mut below = 0;
    let sea = area
        .iter()
        .position(|&a| {
            below += a;
            below >= wanted
        })
        .map_or(0, |bin| bin as i32 - LIMIT);
    let (top, bottom) = (highest - sea, sea - lowest);
    // Above the knee the summit is brought down to the map's peak if it is over it, and below
    // the (negative) knee the trench to the map's.
    let peak_knee = elevation_units(PEAK_KNEE);
    let trench_knee = elevation_units(TRENCH_KNEE);
    let squeeze = |v: i32, knee: i32, limit: i32, extreme: i32| -> i32 {
        if extreme <= limit || v <= knee {
            v
        } else {
            let (num, den) = (i64::from(limit - knee), i64::from(extreme - knee));
            knee + ((i64::from(v - knee) * num + den / 2) / den) as i32
        }
    };
    let mut out = vec![0i16; shaped.len()];
    par_fill(&mut out, PIECE, threads, |index| {
        let v = raw(shaped[index].height) - sea;
        let e = if v >= 0 {
            squeeze(v, peak_knee, PEAK_UNITS, top)
        } else {
            -squeeze(-v, trench_knee, TRENCH_UNITS, bottom)
        };
        e.clamp(-LIMIT + 1, LIMIT - 1) as i16
    });
    out
}

/// Heights from which a summit that is over the map's peak is squeezed down to it, in metres.
const PEAK_KNEE: f64 = 4_000.0;
/// Depths from which a trench that is over the map's is squeezed up to it, in metres.
const TRENCH_KNEE: f64 = 2_500.0;

/// The plates of a Planet of `radius_km` for `seed` with the warp that moves their edges, as the
/// build makes them (for the plates' tests).
#[cfg(test)]
pub(super) fn plates_with_warp(seed: u64, radius_km: f64) -> (Plates, Warp) {
    let noises = Noises::new(seed);
    let plates = Plates::new(seed, radius_km, &noises.plates, machine::threads());
    (plates, noises.plates)
}

/// A texel's plate and whether it is continental, for the debug images: the plates as the model
/// finds them.
pub fn plate_ids(seed: u64, size: u32, radius_voxels: i32, threads: usize) -> Vec<(u8, bool)> {
    let radius_km = f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE / 1000.0;
    let feature_radius = super::Scaling::for_radius_km(radius_km).feature_radius_km(radius_km);
    let noises = Noises::new(seed);
    let plates = Plates::new(seed, feature_radius, &noises.plates, threads);
    let mut out = vec![(0u8, false); 6 * (size as usize).pow(2)];
    par_fill(&mut out, PIECE, threads, |index| {
        let (face, i, j) = split(size, index);
        let up = centre(size, face, i, j);
        let plate = plates.plate_of(noises.plates.apply(scale(up, feature_radius), up));
        (plate as u8, plates.is_continental(plate))
    });
    out
}
