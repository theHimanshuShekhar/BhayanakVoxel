//! The second warp, of the Biomes alone (#362): where the ground of two Biomes meets, the two
//! interleave in patches, over a band from tens of metres to a few hundred metres wide.
//!
//! The shared warp ([`super::warp`]) bends the map for everything, so it cannot break a border up
//! without moving the Relief with it. This one moves only the place where a column's Biome is
//! read, on top of the shared warp: the elevation, the slope and the temperature stay where they
//! are. It is a vector of value noises of four sizes, from 205 m down to 3 m, so the edge is
//! irregular at every scale in between. The 51 m one is the strongest, several times its own
//! size, so it folds the map over: that is what leaves islands and tongues of either side, fewer
//! the further from the border. A warp that does not fold only makes the edge wavy. How far it
//! moves a place varies with a fifth noise of 410 m cells, between [`BAND`]'s two ends, which is
//! how wide the band is there.
//!
//! The sea floor and the valleys do not take part: a column whose Biome is a sea or a valley
//! row, at its own place or at the moved one, keeps the one of its own place ([`crate::planet`]'s
//! `Column::biome`). A valley is a strip too thin to shift.

use super::VOXELS_PER_POINT;
use super::warp::noise_range_box;
use crate::{Corners, distance, value_noise};
use brick_store::VOXELS_PER_METRE;

/// The width of the band where both Biomes show, in metres, about: where it is narrowest and
/// where it is widest. It sets how far the Biome lookup moves (`OCTAVES`' shares are of it).
pub const BAND: (f64, f64) = (60.0, 480.0);

/// The cell, in lattice points (10 cm), of the noise that says how wide the band is.
const WIDTH_CELL: i32 = 4096;
/// How much the width's noise is stretched about its middle.
const WIDTH_GAIN: f64 = 0.8;
/// The noises of the displacement: (cell in lattice points, share of the band's width, metres
/// whatever the width). The 205 m one bends the edge; the 51 m one breaks it into patches; the
/// 13 m and 3 m ones ragged the patches' edges.
const OCTAVES: [(i32, f64, f64); 4] = [
    (2_048, 0.7, 0.0),
    (512, 1.1, 0.0),
    (128, 0.25, 3.0),
    (32, 0.0, 1.8),
];
/// The cached lattice cells: each octave of each of the three parts, and the width's.
const SLOTS: usize = 3 * OCTAVES.len() + 1;

/// Whether the noise of `cell` lattice points is kept for Voxels `size` wide: those with at
/// least two Voxels to a cell, so a coarse level shows the same patches as long as it can show
/// them at all.
fn has(cell: i32, size: f64) -> bool {
    f64::from(cell) * VOXELS_PER_POINT >= 2.0 * size
}

/// The last lattice cells of the noises and, for a level-0 brick, the displacement at each
/// lattice point. It only saves work; the result is the same with any cache.
#[derive(Default)]
pub(crate) struct Cache {
    corners: [Option<Corners>; SLOTS],
    /// The salt and band that `points` and `corners` are of.
    of: (u64, u64, u64),
    points: Vec<([i32; 3], u32, [f64; 3])>,
    last: Option<([i32; 3], u32, [f64; 3])>,
    caching: bool,
}

impl Cache {
    /// A cache for the Voxels of one brick `size` Voxels apart.
    pub fn for_brick(size: f64) -> Cache {
        Cache {
            caching: size < VOXELS_PER_POINT,
            ..Cache::default()
        }
    }
}

/// The Biomes' warp of the Planet of one world map.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fray {
    seed: u64,
    /// The radius of sea level in lattice points.
    sea: f64,
    /// One over the radius in metres: radians of the unit sphere for a metre.
    inv_radius: f64,
    band: (f64, f64),
}

impl Fray {
    /// The warp of the map of `seed` of a Planet of `radius` Voxels, with a band from `band.0`
    /// to `band.1` metres ([`BAND`], but for tools that show others).
    pub fn new(seed: u64, radius: i32, band: (f64, f64)) -> Fray {
        Fray {
            seed: seed ^ 0x0362_f2a7_b10e_0002,
            sea: f64::from(radius) / VOXELS_PER_POINT,
            inv_radius: 1.0 / (f64::from(radius) / VOXELS_PER_METRE),
            band,
        }
    }

    fn salt(&self, part: usize, k: usize) -> u64 {
        self.seed
            ^ (part as u64 + 1).wrapping_mul(0xd6e8_feb8_6659_fd93)
            ^ (k as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15)
    }

    /// The band's width, in metres, where the width's noise is `noise` (in `[-1, 1]`).
    fn width(&self, noise: f64) -> f64 {
        let t = (0.5 + WIDTH_GAIN * noise).clamp(0.0, 1.0);
        self.band.0 + (self.band.1 - self.band.0) * t
    }

    /// The vector to add to the (warped) unit direction of `point` to find where its Biome is
    /// read, for Voxels `size` wide.
    pub fn displacement(&self, point: [f64; 3], size: f64, cache: &mut Cache) -> [f64; 3] {
        let scale = self.sea / distance(point);
        let at = point.map(|c| crate::round_i32(c * scale));
        // The sizes that keep the same noises (the width's too) have the same displacement.
        let kept = OCTAVES.iter().filter(|o| has(o.0, size)).count() as u32
            + 8 * u32::from(has(WIDTH_CELL, size));
        let of = (self.seed, self.band.0.to_bits(), self.band.1.to_bits());
        if cache.of != of {
            cache.of = of;
            cache.corners = Default::default();
            cache.points.clear();
            cache.last = None;
        }
        let same = |p: &([i32; 3], u32, [f64; 3])| p.0 == at && p.1 == kept;
        if let Some(last) = cache.last.filter(same) {
            return last.2;
        }
        if cache.caching
            && let Some(&hit) = cache.points.iter().find(|p| same(p))
        {
            cache.last = Some(hit);
            return hit.2;
        }
        let width = self.width(if has(WIDTH_CELL, size) {
            value_noise(
                self.salt(3, 0),
                at,
                WIDTH_CELL,
                &mut cache.corners[SLOTS - 1],
            )
        } else {
            0.0
        });
        let mut total = [0.0f64; 3];
        for (k, &(cell, share, metres)) in OCTAVES.iter().enumerate() {
            if has(cell, size) {
                let reach = share * width + metres;
                for (part, total) in total.iter_mut().enumerate() {
                    let slot = &mut cache.corners[part * OCTAVES.len() + k];
                    *total += reach * value_noise(self.salt(part, k), at, cell, slot);
                }
            }
        }
        let point = (at, kept, total.map(|t| t * self.inv_radius));
        if cache.caching {
            cache.points.push(point);
        }
        cache.last = Some(point);
        point.2
    }

    /// The least and the greatest that each part of [`Fray::displacement`] can be for any point
    /// whose unit direction is in the box `(unit_low, unit_high)`, for Voxels `size` wide.
    pub fn range(
        &self,
        unit_low: [f64; 3],
        unit_high: [f64; 3],
        size: f64,
    ) -> ([f64; 3], [f64; 3]) {
        let margin = 0.001;
        let low = unit_low.map(|v| crate::round_i32(v * self.sea - margin));
        let high = unit_high.map(|v| crate::round_i32(v * self.sea + margin));
        // `noise_range_box` keeps the noises with four Voxels to a cell, so half the size keeps
        // those with two, which are the displacement's.
        let range =
            |cell: i32, salt: u64| noise_range_box(low, high, &[(cell, 1.0)], |_| salt, size / 2.0);
        let (narrow, wide) = if has(WIDTH_CELL, size) {
            range(WIDTH_CELL, self.salt(3, 0))
        } else {
            (0.0, 0.0)
        };
        let (narrow, wide) = (self.width(narrow), self.width(wide));
        let mut least = [0.0f64; 3];
        let mut most = [0.0f64; 3];
        for (k, &(cell, share, metres)) in OCTAVES.iter().enumerate() {
            if !has(cell, size) {
                continue;
            }
            let (from, to) = (share * narrow + metres, share * wide + metres);
            for part in 0..3 {
                let (a, b) = range(cell, self.salt(part, k));
                // A reach is not negative: the product is least at the greatest reach if the
                // noise is below 0, at the least if above, and the other way for the most.
                least[part] += if a < 0.0 { to * a } else { from * a };
                most[part] += if b > 0.0 { to * b } else { from * b };
            }
        }
        (
            least.map(|v| v * self.inv_radius),
            most.map(|v| v * self.inv_radius),
        )
    }
}

/// The warp alone, against a border that is a ruler line without it: what it does to the edge
/// does not depend on a world map.
#[cfg(test)]
mod tests {
    use super::*;

    /// The game's Planet: 100 km, in Voxels.
    const RADIUS: i32 = 2_000_000;

    fn fray() -> Fray {
        Fray::new(7, RADIUS, BAND)
    }

    fn unit(v: [f64; 3]) -> [f64; 3] {
        let n = distance(v);
        v.map(|c| c / n)
    }

    /// Which side of the warped border a place is on: `along` metres down a straight border and
    /// `across` metres off it, on the `line`th of the borders tried, for Voxels `size` wide.
    fn beyond(line: usize, along: f64, across: f64, size: f64, cache: &mut Cache) -> bool {
        // Borders at different places and angles to the lattice.
        let up = unit([[0.36, 0.48, 0.8], [-0.8, 0.36, 0.48], [0.48, -0.8, 0.36]][line % 3]);
        let east = unit([up[2], 0.0, -up[0]]);
        let north = [
            up[1] * east[2] - up[2] * east[1],
            up[2] * east[0] - up[0] * east[2],
            up[0] * east[1] - up[1] * east[0],
        ];
        let (cos, sin) = [(1.0, 0.0), (0.8, 0.6), (0.28, 0.96)][line / 3 % 3];
        let ahead: [f64; 3] = std::array::from_fn(|a| east[a] * cos + north[a] * sin);
        let aside: [f64; 3] = std::array::from_fn(|a| north[a] * cos - east[a] * sin);
        let metre = 1.0 / (f64::from(RADIUS) / VOXELS_PER_METRE);
        let at = unit(std::array::from_fn(|a| {
            up[a] + (ahead[a] * along + aside[a] * across) * metre
        }));
        let moved = fray().displacement(at.map(|c| c * f64::from(RADIUS)), size, cache);
        (0..3).map(|a| (at[a] + moved[a]) * aside[a]).sum::<f64>() > 0.0
    }

    /// The first and the last metre across the border, `step` metres apart, where the two sides
    /// are not yet, and are no longer, mixed.
    fn mixed(line: usize, along: f64, step: f64, cache: &mut Cache) -> (f64, f64) {
        // More than the warp can move a place along one axis.
        let reach = 1200.0;
        let n = (2.0 * reach / step) as i32;
        let at = |k: i32| f64::from(k) * step - reach;
        let mut side = |k: i32| beyond(line, along, at(k), 1.0, cache);
        assert!(!side(0) && side(n), "the warp moves a place under 1200 m");
        let first = (0..=n).find(|&k| side(k)).expect("the far side");
        let last = (0..=n).rev().find(|&k| !side(k)).expect("the near side");
        (at(first), at(last))
    }

    /// The root mean square of the distance of `points` (evenly spaced) from their best line.
    fn bend(points: &[f64]) -> f64 {
        let n = points.len() as f64;
        let mid = (n - 1.0) / 2.0;
        let mean = points.iter().sum::<f64>() / n;
        let (mut num, mut den) = (0.0, 0.0);
        for (k, &p) in points.iter().enumerate() {
            let dk = k as f64 - mid;
            num += dk * (p - mean);
            den += dk * dk;
        }
        let slope = num / den;
        (points
            .iter()
            .enumerate()
            .map(|(k, &p)| {
                let d = p - mean - slope * (k as f64 - mid);
                d * d
            })
            .sum::<f64>()
            / n)
            .sqrt()
    }

    fn median(mut v: Vec<f64>) -> f64 {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    }

    #[test]
    fn a_straight_border_comes_out_bent_at_every_scale_and_along_no_axis() {
        // The edge: the first metre of the far side, every 2 m along 9 borders of 3 km each.
        let mut edges = Vec::new();
        for line in 0..9 {
            let mut cache = Cache::default();
            let edge: Vec<f64> = (0..1500)
                .map(|k| mixed(line, f64::from(k) * 2.0, 2.0, &mut cache).0)
                .collect();
            edges.push(edge);
        }
        // Irregular from metres to hundreds of metres: over a stretch of any of these lengths
        // the edge is off a straight line by a good part of that length.
        for (length, least) in [(16.0, 0.8), (64.0, 4.0), (256.0, 12.0)] {
            let samples = (length / 2.0) as usize;
            let bends: Vec<f64> = edges
                .iter()
                .flat_map(|e| e.chunks_exact(samples).map(bend))
                .collect();
            let straight = bends.iter().filter(|&&b| b < least / 4.0).count() as f64;
            let (share, middle) = (straight / bends.len() as f64, median(bends));
            println!(
                "{length} m: median bend {middle:.1} m, {:.1}% straight",
                share * 100.0
            );
            assert!(middle > least, "{length} m: median bend {middle} m");
            assert!(
                share < 0.08,
                "{length} m: {share} of the stretches are straight"
            );
        }
        // Over 40 m, the edge runs within 5 degrees of the border it came from no more often
        // than it would if it had no liking for any direction much.
        let runs: Vec<f64> = edges
            .iter()
            .flat_map(|e| {
                e.windows(21)
                    .step_by(20)
                    .map(|w| (w[20] - w[0]).abs() / 40.0)
            })
            .collect();
        let along = runs.iter().filter(|&&slope| slope < 0.087).count() as f64 / runs.len() as f64;
        println!(
            "{:.1}% of 40 m stretches within 5 degrees of the border",
            along * 100.0
        );
        assert!(along < 0.25, "{along}");
    }

    /// How wide the zone is where both sides show along a 200 m stretch of the `line`th border:
    /// from the least to the greatest distance across it at which the far side has between a
    /// twentieth and nineteen twentieths of the places.
    fn zone(line: usize, stretch: usize, cache: &mut Cache) -> f64 {
        const ALONG: usize = 40;
        let mut both = (f64::INFINITY, f64::NEG_INFINITY);
        for k in -500..=500 {
            let across = f64::from(k) * 2.0;
            let far = (0..ALONG)
                .filter(|&i| {
                    let along = (stretch * ALONG + i) as f64 * 5.0;
                    beyond(line, along, across, 1.0, cache)
                })
                .count();
            if far > ALONG / 20 && far < ALONG - ALONG / 20 {
                both = (both.0.min(across), both.1.max(across));
            }
        }
        (both.1 - both.0).max(0.0)
    }

    #[test]
    fn the_two_sides_mix_in_patches_over_a_band_of_tens_to_hundreds_of_metres() {
        let mut widths = Vec::new();
        for line in 0..9 {
            let mut cache = Cache::default();
            widths.extend((0..20).map(|stretch| zone(line, stretch, &mut cache)));
        }
        widths.sort_by(f64::total_cmp);
        let at = |q: f64| widths[((widths.len() - 1) as f64 * q) as usize];
        println!(
            "band: {:.0} m at the 10th percentile, {:.0} median, {:.0} 90th, {:.0} most",
            at(0.1),
            at(0.5),
            at(0.9),
            at(1.0)
        );
        // No wider than the warp can move a place each way, and as wide as asked for.
        let reach = OCTAVES.iter().map(|o| o.1 * BAND.1 + o.2).sum::<f64>();
        let most = 2.0 * 3f64.sqrt() * reach;
        assert!(at(1.0) <= most, "{} of {most}", at(1.0));
        assert!((BAND.0..=BAND.1).contains(&at(0.5)), "median {}", at(0.5));
        assert!(at(0.9) > 3.0 * at(0.1).max(1.0), "the width does not vary");

        // Patches: many lines across a border go back and forth, not once from side to side (an
        // edge that only waves would), and the runs of one ground between are no speckle.
        let (mut lines, mut folded, mut runs) = (0, 0, Vec::new());
        for line in 0..9 {
            let mut cache = Cache::default();
            for k in 0..100 {
                let along = f64::from(k) * 61.0;
                let (first, last) = mixed(line, along, 1.0, &mut cache);
                let (mut length, mut side, mut changes) = (0.0, true, 1);
                let mut t = first;
                while t <= last {
                    let now = beyond(line, along, t, 1.0, &mut cache);
                    if now != side {
                        runs.push(length);
                        (side, length) = (now, 0.0);
                        changes += 1;
                    }
                    length += 1.0;
                    t += 1.0;
                }
                if first <= last {
                    // The near side's last run, and the change out of it.
                    runs.push(length);
                    changes += 1;
                }
                lines += 1;
                folded += usize::from(changes >= 3);
            }
        }
        let long = runs.iter().filter(|&&r| r >= 20.0).count();
        let usual = median(runs.clone());
        println!(
            "{folded} of {lines} lines cross 3 times or more; {} runs, median {usual:.0} m, \
             {long} of 20 m or more",
            runs.len()
        );
        assert!(folded * 4 > lines, "{folded} of {lines} lines");
        assert!(usual >= 3.0, "median run {usual} m");
        assert!(long * 10 > runs.len(), "{long} long runs of {}", runs.len());
    }

    #[test]
    fn the_coarser_levels_show_the_same_patches() {
        // Level 4 (80 cm Voxels) to level 9 (25.6 m): the side that a coarse Voxel takes is
        // nearly always the one that the finest takes at the same place, and the share of each
        // side in the band stays the same.
        for (level, least) in [(4, 0.99), (6, 0.97), (7, 0.95), (9, 0.88)] {
            let size = f64::from(1u32 << level);
            let (mut same, mut fine, mut coarse, mut all) = (0, 0i32, 0i32, 0);
            let (mut a, mut b) = (Cache::default(), Cache::default());
            for k in 0..20_000 {
                let along = (k % 1000) as f64 * 7.3;
                let across = (k / 1000) as f64 * 11.0 - 105.0;
                let finest = beyond(k % 9, along, across, 1.0, &mut a);
                let here = beyond(k % 9, along, across, size, &mut b);
                same += usize::from(finest == here);
                fine += i32::from(finest);
                coarse += i32::from(here);
                all += 1;
            }
            let agree = same as f64 / f64::from(all);
            let shift = f64::from(fine - coarse).abs() / f64::from(all);
            println!("level {level}: {agree:.3} agree, share off by {shift:.3}");
            assert!(agree > least, "level {level}: {agree} agree");
            assert!(shift < 0.03, "level {level}: the share moves by {shift}");
        }
    }

    #[test]
    fn the_range_over_a_box_holds_every_displacement_in_it() {
        let fray = fray();
        let mut state = 0x362u64;
        let mut next = || {
            state = state.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        for level in [0, 3, 6, 9, 11, 13] {
            let size = f64::from(1u32 << level);
            for _ in 0..200 {
                let low = unit([next() - 0.5, next() - 0.5, next() - 0.5]);
                let points: Vec<[f64; 3]> = (0..40)
                    .map(|_| {
                        let p: [f64; 3] = std::array::from_fn(|a| {
                            low[a] * f64::from(RADIUS) + next() * 8.0 * size
                        });
                        p
                    })
                    .collect();
                let mut least = [f64::INFINITY; 3];
                let mut most = [f64::NEG_INFINITY; 3];
                for p in &points {
                    let u = unit(*p);
                    for a in 0..3 {
                        least[a] = least[a].min(u[a]);
                        most[a] = most[a].max(u[a]);
                    }
                }
                let (from, to) = fray.range(least, most, size);
                for p in points {
                    let moved = fray.displacement(p, size, &mut Cache::default());
                    for a in 0..3 {
                        assert!(
                            from[a] <= moved[a] && moved[a] <= to[a],
                            "level {level}: {} not in {}..{}",
                            moved[a],
                            from[a],
                            to[a]
                        );
                    }
                }
            }
        }
    }
}
