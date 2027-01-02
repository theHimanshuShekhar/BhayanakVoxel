//! The scores of a clip (#828): flicker, settle time and the GPU's frame times. For all of them
//! lower is better.

use std::collections::BTreeMap;

use render::Image;

use super::super::close::lightness;
use crate::bench::convergence::settled_at;

/// The side of the blocks of the blotch flicker, in pixels.
const BLOCK: usize = 8;
/// The frames the light before an event and at the end is the mean of.
const ENDS: usize = 10;

/// Flicker of a clip, fed a frame at a time: how far each frame's lightness is from the mean of
/// the frames before and after it (CIELAB L*, 0 to 100), over all pixels and all frames. Light
/// that changes at a steady rate counts nothing; light that jumps back and forth counts all of it.
/// A camera that moves adds to it too, so it compares two versions on one camera path.
#[derive(Default)]
pub struct Flicker {
    last: [Option<Vec<f32>>; 2],
    sum: f64,
    blotch: f64,
    frames: u32,
}

/// The sum over `pixels` of `|b - (a + c) / 2|`, in pieces of a fixed size added in order.
fn second_difference(a: &[f32], b: &[f32], c: &[f32]) -> f64 {
    const PIECE: usize = 1 << 16;
    let pieces = b.len().div_ceil(PIECE);
    machine::par_pieces(pieces, machine::bulk_threads(), |piece| {
        let from = piece * PIECE;
        (from..(from + PIECE).min(b.len()))
            .map(|i| f64::from((b[i] - (a[i] + c[i]) / 2.0).abs()))
            .sum::<f64>()
    })
    .into_iter()
    .sum()
}

/// The means of the `BLOCK`-pixel squares of an image `width` wide; what is left over at the right
/// and bottom edges counts in blocks of its own.
fn blocks(values: &[f32], width: usize) -> Vec<f32> {
    let height = values.len() / width;
    let (w, h) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    let mut out = vec![0.0; w * h];
    machine::par_fill(&mut out, 1 << 10, machine::bulk_threads(), |i| {
        let (bx, by) = (i % w, i / w);
        let (mut sum, mut n) = (0.0f32, 0.0f32);
        for y in by * BLOCK..((by + 1) * BLOCK).min(height) {
            for x in bx * BLOCK..((bx + 1) * BLOCK).min(width) {
                sum += values[y * width + x];
                n += 1.0;
            }
        }
        sum / n
    });
    out
}

impl Flicker {
    /// The next frame, as lightness, `width` pixels wide.
    fn push_values(&mut self, now: Vec<f32>, width: usize) {
        if let [Some(a), Some(b)] = &self.last {
            let n = now.len() as f64;
            self.sum += second_difference(a, b, &now) / n;
            let [a, b, c] = [a, b, &now].map(|v| blocks(v, width));
            self.blotch += second_difference(&a, &b, &c) / a.len() as f64;
            self.frames += 1;
        }
        self.last = [self.last[1].take(), Some(now)];
    }

    pub fn push(&mut self, image: &Image) {
        self.push_values(lightness(image), image.width as usize);
    }

    /// `(flicker, flicker of the block means)`; none with fewer than three frames.
    pub fn finish(&self) -> Option<(f64, f64)> {
        (self.frames > 0).then(|| {
            let n = f64::from(self.frames);
            (self.sum / n, self.blotch / n)
        })
    }
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

/// The light of one frame before the exposure, which takes seconds to follow a sudden change and
/// would hide how fast the light itself does: how many pixels have each luminance, in steps of a
/// quarter of a stop.
#[derive(Clone, Debug, PartialEq)]
pub struct Stops([u32; Stops::BINS]);

impl Stops {
    const BINS: usize = 256;
    const STEP: f64 = 0.25;
    /// The stop (log2 of the luminance) of the first step. Black counts there.
    const FIRST: f64 = -40.0;
    /// How far under the median of the brighter end of a change light still counts. Darker is
    /// black beside it.
    const SEEN: f64 = 8.0;

    /// The light of `pixels`, linear RGB.
    pub fn of(pixels: &[[f32; 3]]) -> Self {
        const PIECE: usize = 1 << 16;
        let pieces = pixels.len().div_ceil(PIECE);
        let counts = machine::par_pieces(pieces, machine::bulk_threads(), |piece| {
            let from = piece * PIECE;
            let mut counts = [0u32; Self::BINS];
            for [r, g, b] in &pixels[from..(from + PIECE).min(pixels.len())] {
                let y = 0.2126 * f64::from(*r) + 0.7152 * f64::from(*g) + 0.0722 * f64::from(*b);
                let step = if y > 0.0 {
                    ((y.log2() - Self::FIRST) / Self::STEP).clamp(0.0, Self::BINS as f64 - 1.0)
                } else {
                    0.0
                };
                counts[step as usize] += 1;
            }
            counts
        });
        let mut all = [0; Self::BINS];
        for counts in counts {
            for (sum, n) in all.iter_mut().zip(counts) {
                *sum += n;
            }
        }
        Self(all)
    }

    fn median(&self) -> usize {
        let half = self.0.iter().sum::<u32>() / 2;
        let mut sum = 0;
        self.0
            .iter()
            .position(|n| {
                sum += n;
                sum > half
            })
            .unwrap_or(0)
    }

    /// The mean stops above the step `floor`; a pixel under it counts 0.
    fn above(&self, floor: usize) -> f64 {
        let (mut sum, mut pixels) = (0.0, 0.0);
        for (step, &n) in self.0.iter().enumerate() {
            sum += step.saturating_sub(floor) as f64 * Self::STEP * f64::from(n);
            pixels += f64::from(n);
        }
        if pixels > 0.0 { sum / pixels } else { 0.0 }
    }
}

/// [`settle_ms`] of the light of a clip's frames: of the mean stops over what is seen in the
/// brighter of the light before the event and the light at the end.
pub fn light_settle_ms(frames: &[Stops], event: usize, until: usize) -> Option<f64> {
    let until = until.min(frames.len());
    let brighter = frames
        .get(event.checked_sub(1)?)?
        .median()
        .max(frames.get(until.checked_sub(1)?)?.median());
    let floor = brighter.saturating_sub((Stops::SEEN / Stops::STEP) as usize);
    let series: Vec<f64> = frames.iter().map(|f| f.above(floor)).collect();
    settle_ms(&series, event, until)
}

/// Milliseconds, at 60 frames a second, from the event at `event` until the mean light of
/// `series` (one value a frame) has come to stay near where it ends, before the frame `until`
/// (the next event, or the clip's end). `None`: the event changed too little to say, or the light
/// had not settled by then.
fn settle_ms(series: &[f64], event: usize, until: usize) -> Option<f64> {
    let until = until.min(series.len());
    if event == 0 || event + ENDS >= until {
        return None;
    }
    let before = mean(&series[event.saturating_sub(ENDS)..event]);
    let after = mean(&series[until - ENDS..until]);
    // The event's own frame is the first that can show it: one frame's time.
    settled_at(&series[event..until], before, after).map(|i| (i + 1) as f64 * 1000.0 / 60.0)
}

/// The mean, the 95th percentile (nearest rank) and the worst of `times`, as `NAME_mean`,
/// `NAME_p95` and `NAME_worst`; nothing for none.
pub fn times(name: &str, times: &[f64], out: &mut BTreeMap<String, f64>) {
    if times.is_empty() {
        return;
    }
    let mut sorted = times.to_vec();
    sorted.sort_by(f64::total_cmp);
    let p95 = sorted[(sorted.len() * 95).div_ceil(100) - 1];
    out.insert(format!("{name}_mean"), mean(times));
    out.insert(format!("{name}_p95"), p95);
    out.insert(format!("{name}_worst"), sorted[sorted.len() - 1]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flicker_of(frames: &[f32]) -> Option<(f64, f64)> {
        let mut f = Flicker::default();
        for &level in frames {
            f.push_values(vec![level; 64 * 32], 64);
        }
        f.finish()
    }

    #[test]
    fn steady_light_and_a_steady_ramp_do_not_flicker_and_a_pulse_does() {
        assert_eq!(flicker_of(&[5.0, 5.0]), None);
        assert_eq!(flicker_of(&[5.0; 8]), Some((0.0, 0.0)));
        assert_eq!(flicker_of(&[1.0, 2.0, 3.0, 4.0]), Some((0.0, 0.0)));
        // 10, 14, 10, 14: each middle frame is 4 from the mean of its neighbours.
        assert_eq!(flicker_of(&[10.0, 14.0, 10.0, 14.0]), Some((4.0, 4.0)));
    }

    #[test]
    fn the_blocks_are_means_and_noise_that_averages_out_is_no_blotch() {
        let checker: Vec<f32> = (0..64 * 16)
            .map(|i| ((i % 64 + i / 64) % 2) as f32)
            .collect();
        assert!(blocks(&checker, 64).iter().all(|&v| v == 0.5));
        let mut f = Flicker::default();
        let other: Vec<f32> = checker.iter().map(|v| 1.0 - v).collect();
        for frame in [&checker, &other, &checker] {
            f.push_values(frame.clone(), 64);
        }
        assert_eq!(f.finish(), Some((1.0, 0.0)));
    }

    #[test]
    fn settle_time_is_from_the_event_to_the_tail_that_stays() {
        // 60 frames at 1, then the event: 0.2, 0.5, 0.8, and 1.0 above from the fourth on.
        let mut series = vec![1.0; 60];
        series.extend([1.2, 1.5, 1.8]);
        series.extend(vec![2.0; 57]);
        // Within a tenth of the change (0.1) from the fourth frame of the event.
        let ms = settle_ms(&series, 60, 120).unwrap();
        assert!((ms - 4.0 * 1000.0 / 60.0).abs() < 1e-9, "{ms}");
        // No change, and a clip that ends while the light still moves.
        assert_eq!(settle_ms(&vec![1.0; 120], 60, 120), None);
        let ramp: Vec<f64> = (0..120).map(f64::from).collect();
        assert!(settle_ms(&ramp, 60, 120).unwrap_or(1000.0) >= 800.0);
        assert_eq!(settle_ms(&series, 115, 120), None);
    }

    #[test]
    fn light_settles_when_what_is_seen_of_it_does() {
        let frame = |y: f32| Stops::of(&vec![[y; 3]; 100]);
        // A lamp goes out: half the light is left after each frame. Ten stops down it is black
        // beside what was, however long it goes on falling.
        let mut frames = vec![frame(1.0); 60];
        frames.extend((1..=60).map(|i| frame(0.5f32.powi(i))));
        let ms = light_settle_ms(&frames, 60, 120).unwrap();
        assert!((ms - 8.0 * 1000.0 / 60.0).abs() < 17.0, "{ms}");
        // A lamp in the dark, there at once.
        let mut frames = vec![frame(0.0); 60];
        frames.extend(vec![frame(3.0); 60]);
        let ms = light_settle_ms(&frames, 60, 120).unwrap();
        assert!((ms - 1000.0 / 60.0).abs() < 1e-9, "{ms}");
        // Nothing but black.
        assert_eq!(light_settle_ms(&vec![frame(0.0); 120], 60, 120), None);
    }

    #[test]
    fn times_are_the_mean_the_95th_percentile_and_the_worst() {
        let mut out = BTreeMap::new();
        times("gi", &[], &mut out);
        assert!(out.is_empty());
        let values: Vec<f64> = (1..=100).rev().map(f64::from).collect();
        times("gi", &values, &mut out);
        assert_eq!(out["gi_mean"], 50.5);
        assert_eq!(out["gi_p95"], 95.0);
        assert_eq!(out["gi_worst"], 100.0);
    }
}
