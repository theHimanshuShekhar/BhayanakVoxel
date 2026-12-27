//! The palm: one bent trunk with leaf-scar rings and a single tuft of long fronds.

use super::habit::{Shaping, towards};
use super::species::Grown;
use super::*;

/// A frond's midrib and its leaflets, in radius, in metres.
const MIDRIB: f64 = 0.06;
const LEAFLET: f64 = 0.055;
/// A frond at the levels too coarse for its leaflets: one thick capsule along it.
const COARSE_RADIUS: f64 = 0.16;
/// The levels of the leaflets, of the thick frond, of the crown as one flat pad and of the
/// tuft's one mass. A shape thinner than a Voxel is drawn half a Voxel wide, so each gives way
/// before that makes the crown much bigger than it is.
const FINE_LEVELS: (u8, u8) = (0, 1);
const FROND_LEVELS: (u8, u8) = (2, 3);
/// At level 3 a frond is drawn thicker than it is, so only every other one is there.
const ODD_FROND_LEVELS: (u8, u8) = (2, 2);
const PAD_LEVELS: (u8, u8) = (4, 5);
const TUFT_LEVELS: (u8, u8) = (6, 8);
/// The segments of the trunk and of a frond.
const TRUNK_STEPS: u32 = 8;
const FROND_STEPS: u32 = 12;

impl Builder<'_> {
    pub(super) fn palm_species(&mut self, f: &Form, g: &Grown, shaping: &Shaping, leaf: Material) {
        let (young, old) = (g.age == Age::Young, g.age == Age::Old);
        // A palm of the middle storey (#435) is as high as its height says, with fronds that
        // its trunk holds clear of the ground.
        let frond = if g.under {
            (0.45 * g.height).clamp(1.2, 2.2)
        } else if young {
            2.8
        } else {
            4.6
        };
        // A young palm is a tuft near the ground.
        let height = match () {
            _ if g.under => 0.75 * g.height,
            _ if young => 0.6 * g.height,
            _ => g.height,
        };
        let crown = (height - frond * 0.45).max(0.8);
        // The trunk curves: out at the foot, then straight up to the light.
        let way = self.crown_heading();
        let bend = self.rnd_between((0.06, 0.16)) * crown;
        let at = |s: f64| {
            let out = bend * s * (2.0 - s);
            [way[0] * out, way[1] * out, -EMBED + (crown + EMBED) * s]
        };
        let r = 0.5
            * f.trunk
            * if young {
                0.9
            } else if old {
                0.85
            } else {
                1.0
            };
        let swell = |s: f64| r * if s < 0.1 { 1.5 } else { 1.0 - 0.25 * s };
        for i in 0..TRUNK_STEPS {
            let (s0, s1) = (
                f64::from(i) / f64::from(TRUNK_STEPS),
                f64::from(i + 1) / f64::from(TRUNK_STEPS),
            );
            // Leaf-scar rings: the trunk steps in and out.
            let radii = (swell(s0) * 1.12, swell(s1) * 0.9);
            let first = self.wood.len();
            self.limb_rooted(at(s0), at(s1), radii, BARK, i == 0);
            self.wood[first..].iter_mut().for_each(|p| p.trunk = true);
        }
        let head = at(1.0);
        // The wind leaves the windward fronds short: none is longer for it.
        let short = shaping.reach.map(|r| r - 1.0);
        let fronds = if g.under {
            11
        } else if old {
            14
        } else {
            19
        };
        let mut heading = self.crown_heading();
        for k in 0..fronds {
            self.golden_step(&mut heading);
            // From the newest frond, nearly upright, to the oldest, hanging.
            let grown = f64::from(k) / f64::from(fronds - 1);
            let out = 0.35
                + 0.65
                    * (1.0 - (2.0 * grown - 1.3) * (2.0 * grown - 1.3))
                        .max(0.0)
                        .sqrt();
            let up = 0.95 - 1.35 * grown;
            let mut dir = unit3([heading[0] * out, heading[1] * out, up], [0.0, 0.0, 1.0]);
            let kept = 1.0 + towards(&short, [heading[0], heading[1]]).min(0.0);
            let length = frond * self.rnd_between((0.8, 1.05)) * kept;
            let step = length / f64::from(FROND_STEPS);
            let side = [-heading[1], heading[0]];
            let coarse = if k % 2 == 0 {
                FROND_LEVELS
            } else {
                ODD_FROND_LEVELS
            };
            let mut p = head;
            let mut bend_at = head;
            let mut rib = head;
            for i in 0..FROND_STEPS {
                let q = add3(p, scaled(dir, step), [0.0; 3]);
                // One capsule of midrib for two steps: the leaflets between start inside it.
                if i % 2 == 1 {
                    self.leaf_limb(rib, q, (MIDRIB, MIDRIB), leaf, Some(FINE_LEVELS));
                    rib = q;
                }
                let s = f64::from(i + 1) / f64::from(FROND_STEPS);
                let leaflet = (1.0 - (2.0 * s - 0.9) * (2.0 * s - 0.9) * 0.6).max(0.2);
                for way in [-1.0, 1.0] {
                    let tip = [
                        q[0] + side[0] * leaflet * way + dir[0] * leaflet * 0.5,
                        q[1] + side[1] * leaflet * way + dir[1] * leaflet * 0.5,
                        q[2] - leaflet * 0.45 + dir[2] * leaflet * 0.5,
                    ];
                    self.leaf_limb(q, tip, (LEAFLET, LEAFLET), leaf, Some(FINE_LEVELS));
                }
                // The thick frond bends once, at its middle.
                if i + 1 == FROND_STEPS / 2 {
                    bend_at = q;
                    self.leaf_limb(head, q, (COARSE_RADIUS, COARSE_RADIUS), leaf, Some(coarse));
                }
                p = q;
                dir = unit3(add3(dir, [0.0, 0.0, -0.15], [0.0; 3]), dir);
            }
            self.leaf_limb(bend_at, p, (COARSE_RADIUS, LEAFLET), leaf, Some(coarse));
        }
        // The heart of the crown, the pad the fronds make, and the tuft's one mass at the far
        // levels.
        self.blob_band(head, [0.45, 0.45, 0.7], leaf, Some(CLUSTER_LEVELS));
        self.blob_band(
            head,
            [frond * 0.37, frond * 0.37, frond * 0.14],
            leaf,
            Some((PAD_LEVELS.0 | CENTER_CLAIM, PAD_LEVELS.1)),
        );
        self.blob_band(
            [head[0], head[1], head[2] + 0.2],
            [frond * 0.45, frond * 0.45, frond * 0.22],
            leaf,
            Some((TUFT_LEVELS.0 | CENTER_CLAIM, TUFT_LEVELS.1)),
        );
    }
}
