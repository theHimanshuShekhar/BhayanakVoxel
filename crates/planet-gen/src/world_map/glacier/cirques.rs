//! Small Glaciers in high, cold cirques (#418, slice 3b): the bowls at the heads of the past ice
//! age's valleys that still keep their own ice, apart from the valley Glaciers of the mass balance.
//! Each is short, from the headwall to just over the lip, and they keep apart, so no row of
//! parallel tongues comes of them.

use machine::par_map;

use super::marks::Bowl;
use super::{ELEVATION_UNITS_PER_METRE, Land, Node, Segment, UNDER_METRES, climate, water_over};

/// A cirque of the past ice age: its middle and the lip it drains over, as unit directions, and
/// its radius in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::world_map) struct Head {
    pub at: [f64; 3],
    pub lip: [f64; 3],
    pub radius: f64,
}

/// The yearly temperature of its floor past which a cirque keeps no ice: just below the
/// snowline.
pub(super) const DEGREES: f64 = 0.5;
/// The most cirque Glaciers of a Planet, and the least metres between two of them.
pub(super) const MOST: usize = 450;
const APART: f64 = 900.0;
/// The least metres from a valley Glacier's node to a cirque's middle.
const FROM_VALLEYS: f64 = 450.0;
/// The ice's thickness, metres: the least, and what cold adds.
const THICK: [f64; 2] = [22.0, 22.0];
/// The half width of the ice, as a share of the bowl's radius.
const WIDE: f64 = 0.65;
/// The most the ice stands over the ground, as a share of its thickness.
const FILL: f64 = 1.3;
/// The shares of its length, from under the headwall to its front: over how far it thins out
/// behind its head and to its front, and where the front is.
const BACK: f64 = 0.45;
const THINS: f64 = 0.45;
const FRONT: f64 = 1.05;

pub(super) fn numbers() -> [u64; 11] {
    [
        WIDE.to_bits(),
        FILL.to_bits(),
        BACK.to_bits(),
        THINS.to_bits(),
        FRONT.to_bits(),
        DEGREES.to_bits(),
        MOST as u64,
        APART.to_bits(),
        FROM_VALLEYS.to_bits(),
        THICK[0].to_bits(),
        THICK[1].to_bits(),
    ]
}

/// A cirque Glacier: its centreline and where its snow ends.
pub(super) struct Cirque {
    pub segment: Segment,
    /// The middle of its bowl, metres from the Planet's centre.
    pub middle: [f64; 3],
}

impl Cirque {
    /// The ground its ice may be on, as the marks keep it.
    pub(super) fn bowl(&self) -> Bowl {
        Bowl {
            at: self.middle.map(|c| c as f32),
            radius: (1.4 * self.segment.a.half) as f32,
        }
    }
}

/// The height, in metres above the sea, of a cirque Glacier's top at `p` (on the map's sphere),
/// where the map's ground is `ground` high: `None` well away from it. It is a surface that comes
/// down from the headwall, steeply first, to its low front, and the ice is between it and the
/// ground, but never thicker than a room that is greatest in the middle and comes to nothing at
/// the sides and at the front. So it fills the bowl, and outside it the top goes on under the
/// ground, with no step at the edge.
pub(super) fn top(segment: &Segment, p: [f64; 3], ground: f64) -> Option<f64> {
    let (a, b) = (segment.a, segment.b);
    let ab: [f64; 3] = std::array::from_fn(|n| b.at[n] - a.at[n]);
    let ap: [f64; 3] = std::array::from_fn(|n| p[n] - a.at[n]);
    let dot: f64 = (0..3).map(|n| ab[n] * ap[n]).sum();
    let length = distance2(b.at, a.at).sqrt();
    if length == 0.0 {
        return None;
    }
    // Down the bowl from under the headwall (0) towards the lip (1), and to the side.
    let along = dot / (length * length);
    let off = distance2(ap, ab.map(|c| c * along)).sqrt() / a.half;
    let behind = (-along).max(0.0) / BACK;
    let out = off * off + behind * behind;
    if out > 3.0 || along > FRONT + 2.0 * THINS {
        return None;
    }
    let room = FILL * a.thick * (1.0 - out).min(((FRONT - along) / THINS).min(1.0));
    let fall = 1.0 - along.clamp(0.0, 1.0);
    let surface = b.top + (a.top - b.top) * fall * fall + (-along).max(0.0) * length * 0.3;
    Some(
        (ground + room.max(-UNDER_METRES))
            .min(surface)
            .max(ground - UNDER_METRES),
    )
}

fn distance2(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|n| (a[n] - b[n]) * (a[n] - b[n])).sum()
}

/// The cirques of `heads` that keep ice, the coldest and dampest first, none near the valley
/// Glaciers' nodes `valleys` (metres from the centre) or another of them.
pub(super) fn choose(
    land: &Land<'_>,
    heads: &[Head],
    valleys: &[[f64; 3]],
    firn: f64,
) -> Vec<Cirque> {
    let per_metre = f64::from(ELEVATION_UNITS_PER_METRE);
    let (size, radius) = (land.size, land.radius);
    let texel = |direction: [f64; 3]| {
        let (face, i, j) = super::super::locate(size, direction);
        face * (size as usize).pow(2) + j as usize * size as usize + i as usize
    };
    let elevation = |at: usize| f64::from((land.texel)(at).elevation) / per_metre;
    let candidates: Vec<Option<(f64, usize, Cirque)>> = par_map(heads, 64, land.threads, |head| {
        let at = texel(head.at);
        let ground = (land.texel)(at);
        if water_over(&ground).is_some() {
            return None;
        }
        let floor = elevation(at);
        let degrees = climate::temperature_scaled(head.at[1], floor, land.band_scale);
        if degrees > DEGREES {
            return None;
        }
        let middle = head.at.map(|c| c * radius);
        if valleys
            .iter()
            .any(|&v| distance2(v, middle) < FROM_VALLEYS * FROM_VALLEYS)
        {
            return None;
        }
        let out: [f64; 3] = std::array::from_fn(|n| head.lip[n] * radius - middle[n]);
        let length = distance2(out, [0.0; 3]).sqrt();
        if length == 0.0 {
            return None;
        }
        let along = |m: f64| -> [f64; 3] {
            let p: [f64; 3] = std::array::from_fn(|n| middle[n] + out[n] / length * m);
            let l = distance2(p, [0.0; 3]).sqrt();
            p.map(|c| c / l)
        };
        // From under the headwall to just over the lip.
        let (top_end, low_end) = (along(-0.45 * head.radius), along(0.55 * head.radius));
        let cold = ((DEGREES - degrees) / 4.0).clamp(0.0, 1.0);
        let thick = THICK[0] + THICK[1] * cold;
        let low_floor = elevation(texel(low_end)).min(floor);
        // Highest against the headwall, up which it climbs some way.
        let wall = elevation(texel(top_end));
        let head_top = (floor + 1.5 * thick).max((wall + 0.5 * thick).min(floor + 3.0 * thick));
        let low_top = (low_floor + 0.3 * thick).min(floor + 0.7 * thick);
        let line = firn_of(low_top, head_top, firn);
        let node = |at: [f64; 3], top: f64| Node {
            at: at.map(|c| c * radius),
            top,
            thick,
            half: WIDE * head.radius,
            firn: line,
        };
        let segment = Segment {
            a: node(top_end, head_top),
            b: node(low_end, low_top),
            texels: [texel(top_end), texel(low_end)],
            front: false,
        };
        let damp = f64::from(ground.moisture) / 255.0;
        Some((cold + damp, at, Cirque { segment, middle }))
    });
    let mut candidates: Vec<(f64, usize, Cirque)> = candidates.into_iter().flatten().collect();
    // Coldest and dampest first; the texel tells equals apart.
    candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut chosen: Vec<Cirque> = Vec::new();
    for (_, _, cirque) in candidates {
        if chosen.len() == MOST {
            break;
        }
        if chosen
            .iter()
            .all(|c| distance2(c.middle, cirque.middle) >= APART * APART)
        {
            chosen.push(cirque);
        }
    }
    chosen
}

/// The snow line of a cirque's Glacier: `share` of the way up it, a little less than a valley's.
fn firn_of(low: f64, head: f64, share: f64) -> f64 {
    low + 0.8 * share * (head - low)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cirque's Glacier 200 m long and 260 m wide on level ground, its head 40 m up.
    fn level() -> Segment {
        let node = |x: f64, top: f64| Node {
            at: [x, 0.0, 100_000.0],
            top,
            thick: 30.0,
            half: 130.0,
            firn: 0.0,
        };
        Segment {
            a: node(0.0, 40.0),
            b: node(200.0, 9.0),
            texels: [0; 2],
            front: false,
        }
    }

    #[test]
    fn a_cirques_ice_is_highest_at_its_head_and_thins_to_nothing_at_its_sides_and_front() {
        let segment = level();
        let at = |x: f64, y: f64| top(&segment, [x, y, 100_000.0], 0.0).unwrap_or(-UNDER_METRES);
        // Down the middle it only falls.
        for x in (0..220).step_by(10) {
            assert!(at(f64::from(x) + 10.0, 0.0) <= at(f64::from(x), 0.0), "{x}");
        }
        assert!(at(0.0, 0.0) > 30.0 && at(100.0, 0.0) > 10.0);
        // Across it, it comes to nothing at the sides.
        assert!(at(60.0, 100.0) > 0.0 && at(60.0, 100.0) < at(60.0, 0.0));
        assert!(at(60.0, 131.0) <= 0.0 && at(60.0, -131.0) <= 0.0);
        // And at the front and behind the head.
        assert!(at(212.0, 0.0) <= 0.0 && at(-91.0, 0.0) <= 0.0);
        // No step: what is over the ground changes by no more than a metre a metre.
        for x in -80..260 {
            for y in -200..200 {
                let (x, y) = (f64::from(x), f64::from(y));
                let here = at(x, y).max(0.0);
                assert!((at(x + 1.0, y).max(0.0) - here).abs() <= 1.0, "{x} {y}");
                assert!((at(x, y + 1.0).max(0.0) - here).abs() <= 1.0, "{x} {y}");
            }
        }
    }
}
