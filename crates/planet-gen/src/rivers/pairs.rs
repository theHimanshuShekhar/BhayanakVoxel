//! The two questions [`Near::bounds_moved`](super::Near::bounds_moved) asks about pairs of
//! channels, answered without comparing every pair (#660): a coarse brick's box can have tens of
//! thousands of channels, and billions of pairs.
//!
//! Both answers are exactly the plain loop's. A short list takes the plain loop. A long one first
//! tries a few likely channels, which is nearly always enough, and else sorts them and asks of
//! each channel only its best possible partner: `n log n` at worst. Every test of the sorted way
//! is one of the plain loop's comparisons, or relies only on rounded sums, differences and
//! products keeping the order of what goes in, so no rounding can make the two disagree.

use super::{LEDGE, depth};

/// Lists this short take the plain loop, which is faster there and allocates nothing.
const PLAIN_BELOW: usize = 64;

/// The channels tried one by one in a long list, each against all the others, before sorting.
const TRIES: usize = 8;

/// A channel's lowest and highest water level over a box, in metres.
pub(super) type Levels = (f64, f64);

/// A channel that reaches a box: its least distance from it, its lowest and highest level and its
/// widest half-width, all in metres.
pub(super) type Falling = (f64, f64, f64, f64);

/// Whether any two channels' level ranges overlap, give or take [`LEDGE`].
pub(super) fn film(levels: &[Levels]) -> bool {
    film_tuned(levels, PLAIN_BELOW, TRIES)
}

fn close((lo, hi): Levels, (other_lo, other_hi): Levels) -> bool {
    (hi > other_lo || other_hi > lo) && lo <= other_hi + LEDGE && other_lo <= hi + LEDGE
}

/// [`film`], with the plain loop up to `plain_below` channels and `tries` of them tried first.
fn film_tuned(levels: &[Levels], plain_below: usize, tries: usize) -> bool {
    // The plain loop's first `count` rounds from `from`.
    let plain = |from: usize, count: usize| {
        levels
            .iter()
            .enumerate()
            .skip(from)
            .take(count)
            .any(|(i, &a)| levels[i + 1..].iter().any(|&b| close(a, b)))
    };
    let tries = if levels.len() <= plain_below {
        levels.len()
    } else {
        tries.min(levels.len())
    };
    if plain(0, tries) {
        return true;
    }
    if tries == levels.len() {
        return false;
    }
    // The sorted way relies on comparisons with numbers: without them, the rest of the loop.
    if levels
        .iter()
        .any(|&(lo, hi)| !lo.is_finite() || !hi.is_finite())
    {
        return plain(tries, levels.len());
    }
    // By rising low level, so that the channels a condition on the low level allows are the
    // first few, and of those the highest level alone tells.
    let mut sorted = levels.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut highest = Vec::with_capacity(sorted.len() + 1);
    highest.push(f64::NEG_INFINITY);
    for &(_, hi) in &sorted {
        highest.push(hi.max(*highest.last().expect("not empty")));
    }
    sorted.iter().enumerate().any(|(j, &(lo, hi))| {
        // Against the channels before this one, whose low level is no higher than its own.
        let before = &sorted[..j];
        // One of them rises above this one's low level.
        let within = before.partition_point(|b| b.0 <= hi + LEDGE);
        // Or this one rises above one of their low levels, and that one comes up to this one's.
        let under = before.partition_point(|b| b.0 < hi);
        highest[within] > lo || (under > 0 && lo <= highest[under] + LEDGE)
    })
}

/// For the curtains of junction drops: the highest level of a channel that holds its curtain over
/// some other channel, and the lowest level of a channel that has one held over it (negative and
/// positive infinity with no such pair). The face's water is above the lower river's level
/// wherever the curtain runs (`shape`), so the lowest it can be is the least such lower level.
pub(super) fn curtain(falling: &[Falling], size_m: f64) -> (f64, f64) {
    curtain_tuned(falling, size_m, PLAIN_BELOW, TRIES)
}

/// How far from the box the face of a fall from `q` onto a bed at `bed` can be: the face lies
/// within the lower channel's core and the higher channel's cap ease, at most its thickened
/// half-width and `0.4` of its height over the lower channel's bed (or 2 m). Never longer for a
/// higher bed.
fn reach((_, _, w_hi, hw_q): Falling, bed: f64, size_m: f64) -> f64 {
    hw_q.max(0.5 * size_m) + (0.4 * (w_hi - bed)).max(2.0)
}

fn bed((_, w_lo, _, hw): Falling) -> f64 {
    w_lo - depth(hw)
}

/// Whether the higher channel `q` can hold a curtain over the lower channel `r`.
fn holds(q: Falling, r: Falling, size_m: f64) -> bool {
    let (s_q, _, w_hi, hw_q) = q;
    let (s_r, w_lo_r, _, _) = r;
    if w_hi <= w_lo_r + LEDGE {
        return false;
    }
    // As wide as the higher river's true half-width around the lower channel.
    s_q <= reach(q, bed(r), size_m) && s_r <= hw_q
}

fn curtain_plain(falling: &[Falling], size_m: f64) -> (f64, f64) {
    let (mut high, mut low) = (f64::NEG_INFINITY, f64::INFINITY);
    for (i, &q) in falling.iter().enumerate() {
        for (j, &r) in falling.iter().enumerate() {
            if i != j && holds(q, r, size_m) {
                high = high.max(q.2);
                low = low.min(r.1);
            }
        }
    }
    (high, low)
}

/// [`curtain`], with the plain loop up to `plain_below` channels and `tries` of them tried first.
fn curtain_tuned(falling: &[Falling], size_m: f64, plain_below: usize, tries: usize) -> (f64, f64) {
    // A value that is no number, endless or minus zero takes the plain loop: the shortcuts
    // compare values, and which of two zeros is the greater is the plain loop's order to say.
    let odd = |v: f64| !v.is_finite() || (v == 0.0 && v.is_sign_negative());
    if falling.len() <= plain_below
        || !size_m.is_finite()
        || falling
            .iter()
            .any(|&(s, lo, hi, hw)| odd(s) || odd(lo) || odd(hi) || odd(hw))
    {
        return curtain_plain(falling, size_m);
    }
    // The channels that could be the higher or the lower of a pair at all, against the best
    // value any partner could have.
    let (mut min_low, mut min_bed) = (f64::INFINITY, f64::INFINITY);
    let (mut max_high, mut max_hw) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for &c in falling {
        min_low = min_low.min(c.1);
        min_bed = min_bed.min(bed(c));
        max_high = max_high.max(c.2);
        max_hw = max_hw.max(c.3);
    }
    let all = 0..falling.len() as u32;
    let at = |i: u32| falling[i as usize];
    let tops: Vec<u32> = all
        .clone()
        .filter(|&i| {
            let q = at(i);
            q.2 > min_low + LEDGE && q.0 <= reach(q, min_bed, size_m)
        })
        .collect();
    let feet: Vec<u32> = all
        .filter(|&i| {
            let r = at(i);
            max_high > r.1 + LEDGE && r.0 <= max_hw
        })
        .collect();

    // The highest top with a partner is the answer; the lowest foot likewise.
    let high = first_paired(
        tops.clone(),
        tries,
        |i| -at(i).2,
        |q| feet.iter().any(|&r| r != q && holds(at(q), at(r), size_m)),
    )
    .map(|found| found.map_or(f64::NEG_INFINITY, |q| at(q).2))
    .unwrap_or_else(|| highest_top(falling, &tops, &feet, size_m));
    if high == f64::NEG_INFINITY {
        // No pair at all.
        return (high, f64::INFINITY);
    }
    let low = first_paired(
        feet.clone(),
        tries,
        |i| at(i).1,
        |r| tops.iter().any(|&q| q != r && holds(at(q), at(r), size_m)),
    )
    .map(|found| found.map_or(f64::INFINITY, |r| at(r).1))
    .unwrap_or_else(|| lowest_foot(falling, &tops, &feet, size_m));
    (high, low)
}

/// The first of `from`, by least `key`, that is `paired`: `Some(None)` when none of them is, and
/// `None` when `tries` of them were not enough to tell.
fn first_paired(
    mut from: Vec<u32>,
    tries: usize,
    key: impl Fn(u32) -> f64,
    paired: impl Fn(u32) -> bool,
) -> Option<Option<u32>> {
    for _ in 0..tries {
        let Some(best) = (0..from.len()).min_by(|&a, &b| key(from[a]).total_cmp(&key(from[b])))
        else {
            return Some(None);
        };
        let i = from.swap_remove(best);
        if paired(i) {
            return Some(Some(i));
        }
    }
    from.is_empty().then_some(None)
}

/// The highest level of a channel of `tops` that holds a curtain over one of `feet`, by sorting.
fn highest_top(falling: &[Falling], tops: &[u32], feet: &[u32], size_m: f64) -> f64 {
    let at = |i: u32| falling[i as usize];
    // The feet a top can take: close enough for its width (added as it grows), and low enough
    // under its level (the first few by rising low level). Of those the lowest bed is the one
    // the face reaches farthest to, so if that one is no partner none is.
    let tops = sorted_by(tops, |i| at(i).3);
    let near = sorted_by(feet, |i| at(i).0);
    let by_low = sorted_by(feet, |i| at(i).1);
    let mut place = vec![0; falling.len()];
    for (p, &i) in by_low.iter().enumerate() {
        place[i as usize] = p;
    }
    let mut lowest_beds = Best::new(by_low.len());
    let mut added = near.iter().peekable();
    let mut high = f64::NEG_INFINITY;
    for &q in &tops {
        while let Some(&r) = added.next_if(|&&r| at(r).0 <= at(q).3) {
            lowest_beds.add(place[r as usize], bed(at(r)), r);
        }
        let under = by_low.partition_point(|&r| at(q).2 > at(r).1 + LEDGE);
        if let Some(r) = lowest_beds.least_of_first(under, q)
            && holds(at(q), at(r), size_m)
        {
            high = high.max(at(q).2);
        }
    }
    high
}

/// The lowest level of a channel of `feet` that one of `tops` holds a curtain over, by sorting.
fn lowest_foot(falling: &[Falling], tops: &[u32], feet: &[u32], size_m: f64) -> f64 {
    let at = |i: u32| falling[i as usize];
    // The tops a foot can take: wide enough to reach it (added as the foot is farther out), and
    // high enough over it (the first few by falling high level). Of those the one whose face
    // reaches down to the most of the beds is a partner if any is.
    let beds: Vec<f64> = sorted_by(feet, |i| bed(at(i)))
        .iter()
        .map(|&i| bed(at(i)))
        .collect();
    let feet = sorted_by(feet, |i| -at(i).0);
    let wide = sorted_by(tops, |i| -at(i).3);
    let by_high = sorted_by(tops, |i| -at(i).2);
    let mut place = vec![0; falling.len()];
    for (p, &i) in by_high.iter().enumerate() {
        place[i as usize] = p;
    }
    let mut most_beds = Best::new(by_high.len());
    let mut added = wide.iter().peekable();
    let mut low = f64::INFINITY;
    for &r in &feet {
        while let Some(&q) = added.next_if(|&&q| at(r).0 <= at(q).3) {
            let reached = beds.partition_point(|&b| at(q).0 <= reach(at(q), b, size_m));
            most_beds.add(place[q as usize], -(reached as f64), q);
        }
        let over = by_high.partition_point(|&q| at(q).2 > at(r).1 + LEDGE);
        if let Some(q) = most_beds.least_of_first(over, r)
            && holds(at(q), at(r), size_m)
        {
            low = low.min(at(r).1);
        }
    }
    low
}

fn sorted_by(list: &[u32], key: impl Fn(u32) -> f64) -> Vec<u32> {
    let mut sorted = list.to_vec();
    sorted.sort_unstable_by(|&a, &b| key(a).total_cmp(&key(b)).then(a.cmp(&b)));
    sorted
}

/// A Fenwick tree for the channel with the least value among the first few places. Each node
/// keeps the two least, so that one channel can be left out.
struct Best(Vec<[(f64, u32); 2]>);

impl Best {
    const NONE: (f64, u32) = (f64::INFINITY, u32::MAX);

    fn new(places: usize) -> Self {
        Self(vec![[Self::NONE; 2]; places + 1])
    }

    /// Puts `channel` in at `place`; each channel once.
    fn add(&mut self, place: usize, value: f64, channel: u32) {
        let mut node = place + 1;
        while node < self.0.len() {
            let two = &mut self.0[node];
            if value < two[0].0 {
                *two = [(value, channel), two[0]];
            } else if value < two[1].0 {
                two[1] = (value, channel);
            }
            node += node.isolate_lowest_one();
        }
    }

    /// The channel with the least value in the first `count` places, other than `not`.
    fn least_of_first(&self, count: usize, not: u32) -> Option<u32> {
        let mut least = Self::NONE;
        let mut node = count;
        while node > 0 {
            for &entry in &self.0[node] {
                if entry.1 != not && entry.0 < least.0 {
                    least = entry;
                }
            }
            node &= node - 1;
        }
        (least.1 != u32::MAX).then_some(least.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The loop `bounds_moved` had for the wet film, as it was.
    fn film_oracle(fall_levels: &[Levels]) -> bool {
        fall_levels.iter().enumerate().any(|(i, &(lo, hi))| {
            fall_levels[i + 1..].iter().any(|&(other_lo, other_hi)| {
                (hi > other_lo || other_hi > lo) && lo <= other_hi + LEDGE && other_lo <= hi + LEDGE
            })
        })
    }

    /// The loop `bounds_moved` had for the curtains, as it was.
    fn curtain_oracle(falling: &[Falling], size_m: f64) -> (f64, f64) {
        let mut curtain_high = f64::NEG_INFINITY;
        let mut curtain_low = f64::INFINITY;
        for (i, &(s_q, _, w_hi, hw_q)) in falling.iter().enumerate() {
            for (j, &(s_r, w_lo_r, _, hw_r)) in falling.iter().enumerate() {
                if i == j || w_hi <= w_lo_r + LEDGE {
                    continue;
                }
                let bed_r = w_lo_r - depth(hw_r);
                let reach_q = hw_q.max(0.5 * size_m) + (0.4 * (w_hi - bed_r)).max(2.0);
                if s_q <= reach_q && s_r <= hw_q {
                    curtain_high = curtain_high.max(w_hi);
                    curtain_low = curtain_low.min(w_lo_r);
                }
            }
        }
        (curtain_high, curtain_low)
    }

    /// The plain loop, the sorted way alone, one and a few tries first, and as it is used.
    const WAYS: [(usize, usize); 4] = [(0, 0), (0, 1), (0, TRIES), (PLAIN_BELOW, TRIES)];

    fn check(falling: &[Falling], size_m: f64) -> (bool, bool) {
        let want = curtain_oracle(falling, size_m);
        let levels: Vec<Levels> = falling.iter().map(|c| (c.1, c.2)).collect();
        let want_film = film_oracle(&levels);
        for (plain_below, tries) in WAYS {
            let got = curtain_tuned(falling, size_m, plain_below, tries);
            assert_eq!(
                (got.0.to_bits(), got.1.to_bits()),
                (want.0.to_bits(), want.1.to_bits()),
                "curtain {got:?} for {want:?}, {plain_below} {tries}, size {size_m}: {falling:?}"
            );
            assert_eq!(
                film_tuned(&levels, plain_below, tries),
                want_film,
                "film, {plain_below} {tries}: {levels:?}"
            );
        }
        (want.0.is_finite(), want_film)
    }

    /// SplitMix64.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }

        fn unit(&mut self) -> f64 {
            (self.next() >> 11) as f64 / (1u64 << 53) as f64
        }

        fn between(&mut self, a: f64, b: f64) -> f64 {
            a + (b - a) * self.unit()
        }
    }

    #[test]
    fn no_channel_or_one_is_no_pair() {
        assert_eq!(check(&[], 1.0), (false, false));
        // A channel that falls further than a ledge is not its own partner.
        assert_eq!(check(&[(0.0, 0.0, 50.0, 10.0)], 1.0), (false, false));
    }

    #[test]
    fn generated_lists_answer_as_the_plain_loop_does() {
        let mut rng = Rng(660);
        let (mut none, mut some) = (0, 0);
        for case in 0..6000 {
            let n = match case % 4 {
                0 => rng.below(4),
                1 => rng.below(20),
                2 => 60 + rng.below(12),
                _ => 1 + rng.below(250),
            } as usize;
            // How high the water differs, how far out the channels are and how wide they are:
            // from lists where nearly every pair matches to lists where none does.
            let relief = [0.4, 1.0, 2.5, 6.0, 40.0, 900.0][rng.below(6) as usize];
            let far = [1.0, 10.0, 100.0, 3000.0, 1e5][rng.below(5) as usize];
            let wide = [1.0, 12.0, 80.0][rng.below(3) as usize];
            let size_m = [0.1, 0.8, 25.6, 3276.8][rng.below(4) as usize];
            let coarse = rng.below(2) == 0;
            // The share of channels over the box itself.
            let over = [0, 1, 3][rng.below(3) as usize];
            let falling: Vec<Falling> = (0..n)
                .map(|_| {
                    // Whole values make levels, distances and widths that are exactly equal or
                    // exactly a ledge apart.
                    let round = |v: f64| if coarse { v.round() } else { v };
                    let s = if rng.below(10) < over {
                        0.0
                    } else {
                        round(rng.between(0.0, far))
                    };
                    let lo = round(rng.between(-relief, relief));
                    // Mostly a channel's highest level is no lower than its lowest.
                    let hi = lo + round(rng.between(-0.2 * relief, relief));
                    (s, lo, hi, round(rng.between(0.5, wide)).max(0.5))
                })
                .collect();
            let (pair, _) = check(&falling, size_m);
            if n > PLAIN_BELOW {
                if pair {
                    some += 1;
                } else {
                    none += 1;
                }
            }
        }
        assert!(none > 100 && some > 100, "{none} without, {some} with");
    }

    #[test]
    fn one_pair_among_many_is_found() {
        let mut rng = Rng(661);
        for case in 0..400 {
            let size_m = 0.8;
            // Far out and narrow: none reaches another.
            let n = 70 + rng.below(100) as usize;
            let mut falling: Vec<Falling> = (0..n)
                .map(|_| {
                    let lo = rng.between(0.0, 500.0);
                    (rng.between(1e5, 2e5), lo, lo + rng.between(0.0, 30.0), 3.0)
                })
                .collect();
            assert!(!check(&falling, size_m).0);
            let q = rng.below(n as u64) as usize;
            let r = (q + 1 + rng.below(n as u64 - 1) as usize) % n;
            // The levels of the one pair sit anywhere among the others'.
            let lo = rng.between(0.0, 500.0);
            falling[r] = (rng.between(0.0, 4.0), lo, lo + 1.0, 3.0);
            let up = if case % 3 == 0 { LEDGE } else { 20.0 };
            falling[q] = (rng.between(0.0, 4.0), lo, lo + up, 4.0);
            let want = curtain_oracle(&falling, size_m);
            assert_eq!(want.0.is_finite(), case % 3 != 0);
            check(&falling, size_m);
        }
    }

    #[test]
    fn values_at_the_thresholds_answer_as_the_plain_loop_does() {
        let size_m = 0.8;
        let r = (7.0, 3.0, 3.0, 5.0);
        let w_hi = 40.0;
        let hw_q = 7.0;
        let at = reach((0.0, 0.0, w_hi, hw_q), bed(r), size_m);
        for s_q in [at.next_down(), at, at.next_up()] {
            for s_r in [hw_q.next_down(), hw_q, hw_q.next_up()] {
                let r = (s_r, r.1, r.2, r.3);
                let q = (s_q, 30.0, w_hi, hw_q);
                check(&[q, r], size_m);
                // And with enough others, out of reach, for the long way.
                let mut many = vec![(1e9, 3.0, 3.0, 1.0); 100];
                many.extend([q, r]);
                check(&many, size_m);
            }
        }
        let edge = r.1 + LEDGE;
        for w_hi in [edge.next_down(), edge, edge.next_up()] {
            let mut many = vec![(1e9, 3.0, 3.0, 1.0); 100];
            many.extend([(0.0, r.1, w_hi, hw_q), (0.0, r.1, r.2, 5.0)]);
            check(&many, size_m);
        }
    }

    /// In the sorted way only the best partner of a channel is asked, so one that is exactly a
    /// ledge away, and so none, must not be the best and hide another.
    #[test]
    fn a_channel_exactly_a_ledge_away_hides_no_partner() {
        let far = vec![(1e9, 3.0, 3.0, 1.0); 100];
        // Under `q`: one with the lower bed but exactly a ledge down, and one further down.
        let q = (0.0, 10.0, 10.0, 8.0);
        let edge = (0.0, 10.0 - LEDGE, 9.0, 8.0);
        let below = (0.0, 7.5, 7.5, 0.6);
        assert!(bed(edge) < bed(below));
        let mut many = far.clone();
        // A far one higher up, so that the one at the edge is low enough to be sorted at all.
        many.extend([q, edge, below, (1e9, 20.0, 20.0, 1.0)]);
        assert_eq!(curtain_oracle(&many, 0.8), (10.0, 7.5));
        check(&many, 0.8);
        // Over `r`: a wide one exactly a ledge up, and a narrower one further up.
        let r = (0.0, 8.0, 8.5, 5.0);
        let mut many = far;
        many.extend([
            (0.0, 8.0 + LEDGE, 8.0 + LEDGE, 20.0),
            (0.0, 11.0, 11.0, 8.0),
            r,
        ]);
        assert_eq!(curtain_oracle(&many, 0.8), (11.0, 8.0));
        check(&many, 0.8);
    }

    #[test]
    fn odd_values_answer_as_the_plain_loop_does() {
        let mut rng = Rng(662);
        let odd = [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, -0.0, 0.0];
        for _ in 0..600 {
            let n = 65 + rng.below(30) as usize;
            let mut falling: Vec<Falling> = (0..n)
                .map(|_| {
                    let lo = -rng.between(0.0, 5.0).round();
                    (rng.between(0.0, 30.0).round(), lo, 0.0, 6.0)
                })
                .collect();
            for _ in 0..1 + rng.below(4) {
                let c = &mut falling[rng.below(n as u64) as usize];
                let v = odd[rng.below(odd.len() as u64) as usize];
                match rng.below(4) {
                    0 => c.0 = v,
                    1 => c.1 = v,
                    2 => c.2 = v,
                    _ => c.3 = v,
                }
            }
            check(&falling, 0.8);
        }
    }
}
