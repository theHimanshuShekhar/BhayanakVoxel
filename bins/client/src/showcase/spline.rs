//! The splines of the showcase's camera path: cubic Hermite curves through keyframes at given
//! times, with Catmull-Rom tangents taken over the real times (so a long hop followed by a short one
//! does not jerk the speed at the key), and zero speed at the two ends if the path eases.
//!
//! Everything is a function of the keyframes and `t`, in f64, with no clock, no random numbers and
//! no order that depends on a thread: the same path gives the same camera on every machine
//! (ADR 0003).

/// A curve of `N` numbers through `values`, which are at `times` (strictly increasing).
#[derive(Clone, Debug, PartialEq)]
pub struct Track<const N: usize> {
    times: Vec<f64>,
    values: Vec<[f64; N]>,
    /// The velocity at each key, per second.
    tangents: Vec<[f64; N]>,
}

impl<const N: usize> Track<N> {
    /// The curve through `values` at `times`. With `ease`, it starts and ends at rest; without it
    /// the end tangents are the chord of the first and the last hop.
    ///
    /// # Panics
    /// If there are fewer than one value, the lengths differ, or the times do not increase.
    pub fn new(times: Vec<f64>, values: Vec<[f64; N]>, ease: bool) -> Self {
        Self::with_tangents(times, values, ease, false)
    }

    /// [`Track::new`] with tangents that keep each number between the two keys of a hop (a
    /// monotone cubic: Fritsch and Butland's, the weighted harmonic mean of the two hops' slopes, and
    /// zero where the number turns round at a key). A Catmull-Rom curve through a low key between two
    /// high ones swings under it; this one never goes lower than the lower of the two keys of a hop,
    /// which is what a camera that keeps over the ground needs of its height.
    pub fn monotone(times: Vec<f64>, values: Vec<[f64; N]>, ease: bool) -> Self {
        Self::with_tangents(times, values, ease, true)
    }

    fn with_tangents(times: Vec<f64>, values: Vec<[f64; N]>, ease: bool, monotone: bool) -> Self {
        assert!(!values.is_empty(), "a track needs a key");
        assert_eq!(times.len(), values.len(), "a time for each value");
        assert!(
            times.windows(2).all(|t| t[1] > t[0]),
            "the times of a track increase"
        );
        let n = values.len();
        let tangents = (0..n)
            .map(|i| {
                let slope = |a: usize, b: usize| {
                    std::array::from_fn(|k| (values[b][k] - values[a][k]) / (times[b] - times[a]))
                };
                if n == 1 || (ease && (i == 0 || i == n - 1)) {
                    [0.0; N]
                } else if i == 0 {
                    slope(0, 1)
                } else if i == n - 1 {
                    slope(n - 2, n - 1)
                } else if monotone {
                    let (before, after) = (slope(i - 1, i), slope(i, i + 1));
                    let (h0, h1) = (times[i] - times[i - 1], times[i + 1] - times[i]);
                    std::array::from_fn(|k| {
                        let (d0, d1) = (before[k], after[k]);
                        if d0 * d1 <= 0.0 {
                            0.0
                        } else {
                            let (w0, w1) = (2.0 * h1 + h0, h1 + 2.0 * h0);
                            (w0 + w1) / (w0 / d0 + w1 / d1)
                        }
                    })
                } else {
                    slope(i - 1, i + 1)
                }
            })
            .collect();
        Self {
            times,
            values,
            tangents,
        }
    }

    /// The curve at `t`: the first key before the first time and the last after the last, and
    /// exactly a key's value at a key's time.
    pub fn at(&self, t: f64) -> [f64; N] {
        let n = self.values.len();
        if t <= self.times[0] {
            return self.values[0];
        }
        if t >= self.times[n - 1] {
            return self.values[n - 1];
        }
        // The hop `t` is in: the last key at or before it.
        let i = self.times.partition_point(|&k| k <= t) - 1;
        let h = self.times[i + 1] - self.times[i];
        let u = (t - self.times[i]) / h;
        let (u2, u3) = (u * u, u * u * u);
        let (h00, h10, h01, h11) = (
            2.0 * u3 - 3.0 * u2 + 1.0,
            u3 - 2.0 * u2 + u,
            -2.0 * u3 + 3.0 * u2,
            u3 - u2,
        );
        std::array::from_fn(|k| {
            h00 * self.values[i][k]
                + h10 * h * self.tangents[i][k]
                + h01 * self.values[i + 1][k]
                + h11 * h * self.tangents[i + 1][k]
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(ease: bool) -> Track<1> {
        Track::new(
            vec![0.0, 2.0, 3.0, 7.0],
            vec![[0.0], [4.0], [5.0], [1.0]],
            ease,
        )
    }

    #[test]
    fn the_curve_is_exactly_the_keys_at_their_times() {
        let t = track(true);
        for (time, want) in [(0.0, 0.0), (2.0, 4.0), (3.0, 5.0), (7.0, 1.0)] {
            assert_eq!(t.at(time), [want], "{time}");
        }
    }

    #[test]
    fn before_the_start_and_after_the_end_it_stays_on_the_end_keys() {
        let t = track(false);
        assert_eq!(t.at(-5.0), [0.0]);
        assert_eq!(t.at(100.0), [1.0]);
    }

    #[test]
    fn eased_ends_start_and_finish_at_rest_and_unconstrained_ones_do_not() {
        let rate = |t: &Track<1>, at: f64| (t.at(at + 1e-6)[0] - t.at(at)[0]) / 1e-6;
        let eased = track(true);
        assert!(rate(&eased, 0.0).abs() < 1e-4);
        assert!(rate(&eased, 7.0 - 1e-6).abs() < 1e-4);
        assert!(rate(&track(false), 0.0) > 1.0);
    }

    #[test]
    fn the_speed_is_continuous_through_a_key_between_hops_of_different_lengths() {
        // Hop lengths of 2 s and 1 s meet at t = 2: the velocity must not jump.
        let t = track(true);
        let before = (t.at(2.0)[0] - t.at(2.0 - 1e-6)[0]) / 1e-6;
        let after = (t.at(2.0 + 1e-6)[0] - t.at(2.0)[0]) / 1e-6;
        assert!((before - after).abs() < 1e-3, "{before} {after}");
    }

    #[test]
    fn a_straight_line_of_keys_is_a_straight_line_without_easing() {
        let t = Track::new(
            vec![0.0, 1.0, 3.0],
            vec![[0.0, 1.0], [1.0, 2.0], [3.0, 4.0]],
            false,
        );
        for time in [0.25, 0.5, 1.0, 1.5, 2.9] {
            let p = t.at(time);
            assert!((p[0] - time).abs() < 1e-12 && (p[1] - (time + 1.0)).abs() < 1e-12);
        }
    }

    #[test]
    fn a_monotone_track_never_leaves_the_two_keys_of_a_hop_and_turns_flat_at_a_low_key() {
        // A high key, a low one, a much higher one: the Catmull-Rom curve comes to the low key from
        // under it (its slope there is the chord of the two keys round it, which is up).
        let (times, values) = (vec![0.0, 1.0, 2.0], vec![[10.0], [0.0], [1000.0]]);
        let smooth = Track::new(times.clone(), values.clone(), false);
        assert!(
            (0..=200).any(|n| smooth.at(f64::from(n) * 0.01)[0] < -1.0),
            "the control: the Catmull-Rom curve is under the low key"
        );
        let held = Track::monotone(times, values, false);
        for n in 0..=200 {
            let t = f64::from(n) * 0.01;
            let v = held.at(t)[0];
            let (lo, hi) = if t < 1.0 { (0.0, 10.0) } else { (0.0, 1000.0) };
            assert!(v >= lo - 1e-12 && v <= hi + 1e-12, "{t}: {v}");
        }
        let rate = (held.at(1.0 + 1e-6)[0] - held.at(1.0)[0]) / 1e-6;
        assert!(rate.abs() < 1e-2, "flat at the low key: {rate}");
        // And the speed is continuous through a key that is not a turn.
        let line = Track::monotone(vec![0.0, 1.0, 3.0], vec![[0.0], [1.0], [3.0]], false);
        for time in [0.25, 1.0, 2.0] {
            assert!((line.at(time)[0] - time).abs() < 1e-12, "{time}");
        }
    }

    #[test]
    fn a_single_key_is_a_still_camera() {
        let t = Track::new(vec![0.0], vec![[3.0, 4.0]], true);
        assert_eq!(t.at(10.0), [3.0, 4.0]);
    }

    #[test]
    #[should_panic(expected = "increase")]
    fn keys_at_the_same_time_are_refused() {
        let _ = Track::new(vec![0.0, 0.0], vec![[0.0], [1.0]], true);
    }
}
