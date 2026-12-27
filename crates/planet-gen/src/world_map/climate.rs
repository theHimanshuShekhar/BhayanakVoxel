//! Climate on the world map (#245, #293): the temperature and the moisture of every texel, which
//! the Biome table's rows are chosen by (`docs/terrain.md`, "Climate (#245)").
//!
//! It runs once, after the erosion, on the land that is left.
//!
//! * **Temperature** is about 30 °C at the equator and -30 °C at the poles (a spline over the
//!   *sine* of the latitude, which is the unit direction's component along the axis: no angle, no
//!   `asin`, ADR 0003), less 6.5 °C for each kilometre of height. Where the snowline falls
//!   follows: 0 °C is 4.6 km up at the equator, so an 8 km summit in the tropics is far past it.
//! * **Moisture** is carried by the Earth's wind bands (trade winds out of the east to 30°,
//!   westerlies from 30° to 60°, polar easterlies beyond) off the sea. A parcel of air picks
//!   water up over the sea until it is nearly saturated at that temperature, and over the land it
//!   rains some of it out for every step it takes (so the interiors are dry) and all that the air
//!   cannot hold when the ground rises under it (the air is colder up there, and holds less): the
//!   windward side of a range is wet, and the air that comes down the lee is dry, which makes a
//!   rain shadow. The rain a texel gets is scaled by the bands' own dry and wet zones: a wet
//!   equator and dry subtropics at about 25 to 35°.
//! * **Noise** moves both by up to about 15% (of the temperature's span and of the moisture's).
//! * **Stored** as a byte each ([`crate::biomes::temperature_byte`] and
//!   [`crate::biomes::moisture_byte`]) on the texel.
//!
//! The wind pass is not run on the texels. It is run on a grid of the sphere in sine of latitude
//! and a pseudo-angle of longitude ([`Grid`]; 512 rows and 1024 columns for the real map, a
//! quarter of the map's size in rows for a smaller one), where the wind of every row blows along
//! the row, and the texels read it back with a bilinear sample. **The rows are the pieces**: every
//! row is a ring of cells that the air goes round twice (the second time with the moisture it had
//! left from the first), in a fixed order, and no row reads another, so the rows are made in
//! parallel by [`par_pieces`] in pieces of [`ROWS`] rows and the grid is the same at every thread
//! count. Only `+ - * /`, `sqrt` and comparisons are used (the longitude is a pseudo-angle on the
//! diamond `|x| + |z| = 1`, normalised with a `sqrt`).

use machine::par_pieces;

use super::{ELEVATION_UNITS_PER_METRE, join, locate};

/// Degrees Celsius that the air cools for each kilometre of height (#245).
pub const LAPSE_RATE: f64 = 6.5;

/// The temperature of the sea level, in °C, by the sine of the latitude (`|y|` of the unit
/// direction): 30 at the equator, -30 at the poles, about 20 at 30° and 0 at about 55° (a sine of
/// 0.82). Linear between the knots.
const SEA_LEVEL_TEMPERATURE: [(f64, f64); 7] = [
    (0.0, 30.0),
    (0.2, 28.0),
    (0.4, 23.0),
    (0.55, 16.0),
    (0.7, 9.0),
    (0.8, 2.0),
    (1.0, -30.0),
];

/// The most water a parcel of air holds at a temperature, as a share of what it holds at 30 °C: it
/// doubles about every 10 °C (Clausius-Clapeyron). Linear between the knots (°C, share).
const CAPACITY: [(f64, f64); 8] = [
    (-50.0, 0.004),
    (-30.0, 0.03),
    (-10.0, 0.09),
    (0.0, 0.17),
    (10.0, 0.3),
    (20.0, 0.55),
    (30.0, 1.0),
    (50.0, 2.0),
];

/// How much of the rain that the bands make a place get, by the sine of the latitude: the wet
/// equator, the dry subtropics (25 to 35° is a sine of 0.42 to 0.57), the wetter storm tracks, the
/// dry poles.
const ZONES: [(f64, f64); 8] = [
    (0.0, 1.3),
    (0.25, 1.15),
    (0.4, 0.8),
    (0.5, 0.55),
    (0.6, 0.7),
    (0.75, 1.0),
    (0.9, 0.85),
    (1.0, 0.6),
];

/// The band's wind is out of the east (the air goes towards the smaller longitude) where the sine
/// of the latitude is below the first, the west between the two, the east again from the second:
/// the trade winds to 30°, the westerlies to 60° (a sine of 0.866), the polar easterlies.
pub const TRADE_WINDS_END: f64 = 0.5;
pub const WESTERLIES_END: f64 = 0.866;

/// How far, in radians of the unit sphere, the air goes over the sea to fill by a share of the way
/// to what it can hold there, and over land to lose a share by the base rain.
const SEA_REACH: f64 = 0.12;
const LAND_REACH: f64 = 0.7;
/// The most that the air over the sea comes to hold, as a share of its capacity.
const SATURATION: f64 = 0.9;
/// What rain, as a share of the air's capacity (at least [`CAPACITY_FLOOR`]) for each radian of the
/// sphere, is a moisture of 1.
const WET: f64 = 1.5;
/// The least capacity that rain is measured against, so that cold country is wet or dry by its own
/// rain and not by how little the cold air holds (a cold place with little rain is a wet one).
const CAPACITY_FLOOR: f64 = 0.3;

/// Rows of the grid in a piece of the wind pass.
const ROWS: usize = 8;

/// How much the noise moves the temperature (a share of the 60 °C that it spans, 15%) and the
/// moisture (15% of 1).
pub const TEMPERATURE_NOISE: f64 = 0.15 * 60.0;
pub const MOISTURE_NOISE: f64 = 0.15;

/// The rise over run, in metres of climb per metre of ground, at which the air's uplift is 1:
/// a 25% slope, so a windward range has a strong uplift and a plain almost none.
const UPLIFT_SLOPE: f64 = 0.25;

/// A table of knots read at `x`, linear between them and flat beyond.
fn linear(knots: &[(f64, f64)], x: f64) -> f64 {
    let last = knots[knots.len() - 1];
    if x <= knots[0].0 {
        return knots[0].1;
    }
    for pair in knots.windows(2) {
        let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
        if x <= x1 {
            return y0 + (y1 - y0) * (x - x0) / (x1 - x0);
        }
    }
    last.1
}

/// The snow that fell on a place in the past ice age (`super::ice`), by the sine of its latitude:
/// the bands' rain alone, since the carving runs before the wind pass.
pub(super) fn past_snowfall(sine: f64, band_scale: f64) -> f64 {
    linear(&ZONES, (sine * band_scale).abs().min(1.0))
}

/// The temperature at sea level where the sine of the latitude is `sine`, in °C.
pub fn sea_level_temperature(sine: f64) -> f64 {
    linear(&SEA_LEVEL_TEMPERATURE, sine.abs())
}

/// The temperature at `sine` of the latitude and `metres` above the sea (the sea's own is the
/// surface's: below sea level the air is not warmer or colder), before noise.
pub fn temperature(sine: f64, metres: f64) -> f64 {
    temperature_scaled(sine, metres, 1.0)
}

/// [`temperature`] with the Climate's latitude bands scaled by `band_scale` (ADR 0015, #397): the
/// sine of latitude the bands read is multiplied by the scale, clamped to the sphere. A scale of 1
/// is the home Planet's own.
pub fn temperature_scaled(sine: f64, metres: f64, band_scale: f64) -> f64 {
    let banded = (sine * band_scale).clamp(-1.0, 1.0);
    sea_level_temperature(banded) - LAPSE_RATE * metres.max(0.0) / 1000.0
}

/// A hash of every number of the climate, for the world map's cache key: the grid's size and the
/// splines are not seen by the tiny map that the key is made from.
pub fn key() -> u64 {
    let mut words: Vec<u64> = vec![ROWS as u64, MAX_ROWS as u64];
    for table in [&SEA_LEVEL_TEMPERATURE[..], &CAPACITY[..], &ZONES[..]] {
        words.extend(table.iter().flat_map(|&(x, y)| [x.to_bits(), y.to_bits()]));
    }
    words.extend(
        [
            LAPSE_RATE,
            TRADE_WINDS_END,
            WESTERLIES_END,
            SEA_REACH,
            LAND_REACH,
            SATURATION,
            WET,
            CAPACITY_FLOOR,
            TEMPERATURE_NOISE,
            MOISTURE_NOISE,
        ]
        .map(f64::to_bits),
    );
    words.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, w| {
        (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29)
    })
}

/// The rows of the grid for a map of `size` texels a face: a quarter of it, from 16 to
/// [`MAX_ROWS`]. A cell of the real map's grid is about 1.2 km tall.
const MAX_ROWS: usize = 512;

fn rows_for(size: u32) -> usize {
    (size as usize / 4).clamp(16, MAX_ROWS)
}

/// The pseudo-angle of longitude of the horizontal part `(x, z)` of a direction, in `[0, 4)`: the
/// position along the diamond `|x| + |z| = 1`, from +x (0) through +z (1) and -x (2) and -z (3).
/// It grows to the east. Not an angle, but it goes round once and is monotone in the angle, with no
/// transcendental. Zero for `(0, 0)`.
fn pseudo_angle(x: f64, z: f64) -> f64 {
    let d = x.abs() + z.abs();
    if d == 0.0 {
        return 0.0;
    }
    let a = x / d;
    if z >= 0.0 { 1.0 - a } else { 3.0 + a }
}

/// The direction on the unit sphere at the sine of latitude `sine` and the pseudo-angle `t`.
pub(super) fn direction(sine: f64, t: f64) -> [f64; 3] {
    let (a, b) = if t < 2.0 {
        let a = 1.0 - t;
        (a, 1.0 - a.abs())
    } else {
        let a = t - 3.0;
        (a, -(1.0 - a.abs()))
    };
    let flat = (1.0 - sine * sine).max(0.0).sqrt() / (a * a + b * b).sqrt();
    [a * flat, sine, b * flat]
}

/// The distance between two points of the unit sphere.
fn chord(a: [f64; 3], b: [f64; 3]) -> f64 {
    let square = |k: usize| (a[k] - b[k]) * (a[k] - b[k]);
    (square(0) + square(1) + square(2)).sqrt()
}

/// How much rain falls, as a moisture of 0 to 1, on a grid of the sphere (see the module
/// documentation): read by [`Grid::at`].
pub struct Grid {
    rows: usize,
    cols: usize,
    moisture: Vec<f64>,
    /// The moisture the air held when it arrived at the cell, as a share of what it could hold
    /// there (its relative humidity, 0 to 1): what the wind brought before it rained out (#321).
    arriving: Vec<f64>,
    /// The air's ascent along the band wind at the cell, 0 to 1 ([`UPLIFT_SLOPE`]): the lift that
    /// forms cloud on a windward range (#321).
    uplift: Vec<f64>,
}

impl Grid {
    /// The grid for the eroded `heights` of a map of `size` texels a face at `radius` Voxels from
    /// the centre to sea level, on at most `threads` threads, with the latitude bands scaled by
    /// `band_scale` ([`temperature_scaled`], #397).
    pub fn build(
        heights: &(dyn Fn(usize) -> i16 + Sync),
        size: u32,
        radius: i32,
        threads: usize,
        band_scale: f64,
    ) -> Grid {
        let rows = rows_for(size);
        let cols = 2 * rows;
        let radius_m = f64::from(radius) / brick_store::VOXELS_PER_METRE;
        let pieces = rows.div_ceil(ROWS);
        // Fixed pieces of ROWS rows; each piece makes its own three rows and they are joined in
        // piece order, so the grid is the same at any thread count (ADR 0003).
        let made = par_pieces(pieces, threads, |p| {
            let first = p * ROWS;
            let last = (first + ROWS).min(rows);
            let len = (last - first) * cols;
            let mut moisture = vec![0.0f64; len];
            let mut arriving = vec![0.0f64; len];
            let mut uplift = vec![0.0f64; len];
            for (k, r) in (first..last).enumerate() {
                let at = k * cols;
                sweep(
                    heights,
                    size,
                    rows,
                    cols,
                    r,
                    radius_m,
                    band_scale,
                    Row {
                        moisture: &mut moisture[at..at + cols],
                        arriving: &mut arriving[at..at + cols],
                        uplift: &mut uplift[at..at + cols],
                    },
                );
            }
            (moisture, arriving, uplift)
        });
        let count = rows * cols;
        let mut grid = Grid {
            rows,
            cols,
            moisture: Vec::with_capacity(count),
            arriving: Vec::with_capacity(count),
            uplift: Vec::with_capacity(count),
        };
        for (moisture, arriving, uplift) in made {
            grid.moisture.extend(moisture);
            grid.arriving.extend(arriving);
            grid.uplift.extend(uplift);
        }
        grid
    }

    /// The moisture, from 0 (dry) to 1 (wet), of the unit `direction`, interpolated between the
    /// grid's cells (and round the sphere's longitude).
    pub fn at(&self, direction: [f64; 3]) -> f64 {
        self.bilinear(&self.moisture, direction)
    }

    /// The relative humidity of the air arriving at `direction`, 0 to 1 (#321).
    pub fn arriving_at(&self, direction: [f64; 3]) -> f64 {
        self.bilinear(&self.arriving, direction)
    }

    /// The air's ascent along the band wind at `direction`, 0 to 1 (#321).
    pub fn uplift_at(&self, direction: [f64; 3]) -> f64 {
        self.bilinear(&self.uplift, direction)
    }

    fn bilinear(&self, values: &[f64], direction: [f64; 3]) -> f64 {
        let (rows, cols) = (self.rows, self.cols);
        let sine = direction[1].clamp(-1.0, 1.0);
        let t = pseudo_angle(direction[0], direction[2]);
        let y = (sine + 1.0) * 0.5 * rows as f64 - 0.5;
        let x = t * 0.25 * cols as f64 - 0.5;
        let (y0, x0) = (y.floor(), x.floor());
        let (fy, fx) = (y - y0, x - x0);
        let row = |r: f64| (r.max(0.0) as usize).min(rows - 1);
        let col = |c: f64| (c as i64).rem_euclid(cols as i64) as usize;
        let cell = |r: f64, c: f64| values[row(r) * cols + col(c)];
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        lerp(
            lerp(cell(y0, x0), cell(y0, x0 + 1.0), fx),
            lerp(cell(y0 + 1.0, x0), cell(y0 + 1.0, x0 + 1.0), fx),
            fy,
        )
    }

    /// Rows and columns, for the tests and the debug images.
    pub fn shape(&self) -> (usize, usize) {
        (self.rows, self.cols)
    }
}

/// The three fields a ring's air makes for one row.
struct Row<'a> {
    moisture: &'a mut [f64],
    arriving: &'a mut [f64],
    uplift: &'a mut [f64],
}

/// One row of the grid: the air goes twice round the ring of its cells along the band's wind, and
/// the rain that it makes on the second lap is the row's moisture.
#[allow(clippy::too_many_arguments)]
fn sweep(
    heights: &(dyn Fn(usize) -> i16 + Sync),
    size: u32,
    rows: usize,
    cols: usize,
    r: usize,
    radius_m: f64,
    band_scale: f64,
    out: Row<'_>,
) {
    let sine = -1.0 + (r as f64 + 0.5) * 2.0 / rows as f64;
    let at = |c: usize, d: f64| (c as f64 + 0.5 + d) * 4.0 / cols as f64;
    let dsine = 1.0 / rows as f64;
    // The cell's height in metres: the mean of four places in it. Whether it is sea: below 0.
    let metres: Vec<f64> = (0..cols)
        .map(|c| {
            let sum: f64 = [(-0.25, -0.25), (0.25, -0.25), (-0.25, 0.25), (0.25, 0.25)]
                .into_iter()
                .map(|(ds, dc)| {
                    let direction = direction(sine + ds * dsine, at(c, dc));
                    let (face, i, j) = locate(size, direction);
                    f64::from(heights(join(size, face, i, j)))
                })
                .sum();
            sum / 4.0 / f64::from(ELEVATION_UNITS_PER_METRE)
        })
        .collect();
    // The distance between a cell's centre and the next cell's, on the unit sphere.
    let centres: Vec<[f64; 3]> = (0..cols).map(|c| direction(sine, at(c, 0.0))).collect();
    let step: Vec<f64> = (0..cols)
        .map(|c| chord(centres[c], centres[(c + 1) % cols]))
        .collect();
    march(
        &metres,
        &step,
        sine,
        radius_m,
        band_scale,
        out.moisture,
        out.arriving,
        out.uplift,
    );
}

/// The wind pass over one ring of cells at the sine of latitude `sine`, with the cells' heights in
/// `metres`, `step[c]` the distance on the unit sphere from cell `c` to cell `c + 1` (and round),
/// and the latitude bands scaled by `band_scale` ([`temperature_scaled`], #397). The air goes twice
/// round, and `out` is the moisture that the second lap makes.
#[allow(clippy::too_many_arguments)]
fn march(
    metres: &[f64],
    step: &[f64],
    sine: f64,
    radius_m: f64,
    band_scale: f64,
    out: &mut [f64],
    arriving: &mut [f64],
    uplift: &mut [f64],
) {
    let cols = metres.len();
    let banded = (sine * band_scale).clamp(-1.0, 1.0);
    let sea_temperature = sea_level_temperature(banded);
    let zone = linear(&ZONES, banded.abs());
    // The wind goes east (to the larger column) in the westerlies and west elsewhere.
    let east = banded.abs() >= TRADE_WINDS_END && banded.abs() < WESTERLIES_END;
    let mut held = 0.0f64;
    for lap in 0..2 {
        for k in 0..cols {
            let c = if east { k } else { cols - 1 - k };
            // The distance the air came, from the cell upwind.
            let came = if east {
                step[(c + cols - 1) % cols]
            } else {
                step[c]
            };
            let height = metres[c];
            let air = sea_temperature - LAPSE_RATE * height.max(0.0) / 1000.0;
            let capacity = linear(&CAPACITY, air);
            if lap == 1 {
                // What the air brought when it arrived (before the ground it is over rains it
                // out), and the lift along the wind from the cell it came from.
                arriving[c] = (held / capacity).clamp(0.0, 1.0);
                let upwind = if east {
                    (c + cols - 1) % cols
                } else {
                    (c + 1) % cols
                };
                let run = (came * radius_m).max(1.0);
                let rise = (height - metres[upwind]).max(0.0);
                uplift[c] = (rise / run / UPLIFT_SLOPE).clamp(0.0, 1.0);
            }
            let mut rain = 0.0;
            if height < 0.0 {
                // Over the sea the air fills towards what it can hold there.
                let fill = (came / SEA_REACH).min(1.0);
                held += (SATURATION * capacity - held) * fill;
            } else {
                // Over land: what the colder air cannot hold falls, and a share of the rest.
                if held > capacity {
                    rain += held - capacity;
                    held = capacity;
                }
                let base = held * (came / LAND_REACH).min(1.0);
                rain += base;
                held -= base;
            }
            if lap == 1 {
                let scale = WET * linear(&CAPACITY, sea_temperature).max(CAPACITY_FLOOR);
                out[c] = (rain / came.max(1e-9) * zone / scale).clamp(0.0, 1.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_temperature_runs_from_30_at_the_equator_to_minus_30_at_the_poles() {
        assert_eq!(sea_level_temperature(0.0), 30.0);
        assert_eq!(sea_level_temperature(1.0), -30.0);
        assert_eq!(sea_level_temperature(-1.0), -30.0);
        // About 20 °C at 30 degrees (a sine of a half) and colder going poleward, monotonically.
        assert!((sea_level_temperature(0.5) - 19.0).abs() < 2.0);
        let mut last = f64::INFINITY;
        for i in 0..=100 {
            let t = sea_level_temperature(f64::from(i) / 100.0);
            assert!(t <= last);
            last = t;
        }
    }

    #[test]
    fn the_air_cools_by_6_5_degrees_a_kilometre_and_a_tropical_summit_is_past_the_snowline() {
        assert_eq!(temperature(0.0, 1000.0), 23.5);
        assert_eq!(temperature(0.3, -500.0), sea_level_temperature(0.3));
        // The snowline (0 °C) is about 5 km at the equator and lower at higher latitudes.
        let snowline = |sine: f64| sea_level_temperature(sine) / LAPSE_RATE * 1000.0;
        assert!(
            (4000.0..5500.0).contains(&snowline(0.0)),
            "{}",
            snowline(0.0)
        );
        assert!(snowline(0.5) < snowline(0.0) && snowline(0.7) < snowline(0.5));
        // An 8 km summit at the equator is 22 °C below freezing.
        assert!(temperature(0.0, 8000.0) < -20.0);
    }

    #[test]
    fn the_longitude_goes_round_once_and_the_direction_comes_back() {
        for i in 0..400 {
            let t = f64::from(i) * 0.01;
            let d = direction(0.3, t);
            let norm = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            assert!((norm - 1.0).abs() < 1e-12);
            assert!((pseudo_angle(d[0], d[2]) - t).abs() < 1e-9, "{t}");
        }
    }

    /// One ring of the westerlies' band (the air goes east): sea for the first third, then land,
    /// with a ridge of `rise` metres across it, and the moisture it makes.
    fn ridge_row(rise: f64) -> Vec<f64> {
        let cols = 256;
        let metres: Vec<f64> = (0..cols)
            .map(|c| match c {
                0..96 => -100.0,
                96..110 => rise * (c - 95) as f64 / 14.0,
                110..130 => rise,
                130..144 => rise * (144 - c) as f64 / 14.0,
                _ => 1.0,
            })
            .collect();
        let mut out = vec![0.0; cols];
        let mut arriving = vec![0.0; cols];
        let mut uplift = vec![0.0; cols];
        march(
            &metres,
            &vec![0.0245; cols],
            0.6,
            40_000.0,
            1.0,
            &mut out,
            &mut arriving,
            &mut uplift,
        );
        out
    }

    #[test]
    fn rain_falls_on_the_windward_side_of_a_range_and_leaves_a_shadow_behind_it() {
        let flat = ridge_row(1.0);
        let ranged = ridge_row(3000.0);
        let mean = |row: &[f64], range: std::ops::Range<usize>| {
            row[range.clone()].iter().sum::<f64>() / range.len() as f64
        };
        // The windward slope is wetter than flat land is there, and the lee is drier.
        assert!(mean(&ranged, 96..110) > 1.15 * mean(&flat, 96..110));
        assert!(mean(&ranged, 146..170) < 0.7 * mean(&flat, 146..170));
    }
}
