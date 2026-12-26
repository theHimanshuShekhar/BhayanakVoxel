//! Small Glaciers in high, cold cirques (#418, slice 3b): the bowls at the heads of the past ice
//! age's valleys that still keep their own ice, apart from the valley Glaciers of the mass balance.
//! Each is short, from the headwall to just over the lip, and they keep apart, so no row of
//! parallel tongues comes of them.

use machine::par_map;

use super::{ELEVATION_UNITS_PER_METRE, Land, Node, Segment, climate, water_over};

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

pub(super) fn numbers() -> [u64; 6] {
    [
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
        let head_top = floor + thick;
        let low_top = (low_floor + 0.4 * thick).min(head_top);
        let line = firn_of(low_top, head_top, firn);
        let node = |at: [f64; 3], top: f64, thick: f64| Node {
            at: at.map(|c| c * radius),
            top,
            thick,
            half: 0.5 * head.radius,
            firn: line,
        };
        let segment = Segment {
            a: node(top_end, head_top, thick),
            b: node(low_end, low_top, 0.6 * thick),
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
