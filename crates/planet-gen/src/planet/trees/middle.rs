//! The middle storey of a forest (#435, `docs/research/voxel-trees-2026-12-16.md` §7 D4): young
//! trees of 2 to 5 m, and bushes round the trunks. It is a layer of Plants of its
//! own ([`Layer::Middle`]), since the trees' cubes of sites have no room for more and the ground
//! cover stops under its height.
//!
//! A candidate is what its neighbouring trees make of it, read as the sites of the trees' layer
//! are for [`habit`](super::habit), so it is the same at every level and in any order (ADR 0003):
//!
//! - none where no crowned tree is within [`habit::NEAR`](super::habit::NEAR) metres (open land
//!   has no middle storey, the strip just outside a forest's edge does);
//! - a **young tree** of the kind of the nearest trunk, with the row's `young` share in a gap or
//!   at an edge (no crown over it), less under one crown and less again under more;
//! - a **bush** with the row's `bushes` share by a trunk, and [`BUSH_AWAY`] of it elsewhere.
//!
//! The young trees are Plants that every machine has; the bushes are walked through like the
//! ground cover's, and a low-end machine thins them as it thins the cover.

use super::build::length;
use super::place::{Site, Stand};
use super::*;
use crate::biomes;
use crate::detail;

/// The share of the row's `young` where one crown covers the place, and where two or more do.
const ONE_CROWN: f64 = 0.35;
const CLOSED: f64 = 0.12;
/// A crown covers the ground within this share of its radius: its dense middle.
const CORE: f64 = 0.75;
/// A young tree stands this far from a trunk or further, in metres.
const YOUNG_CLEAR: f64 = 1.5;
/// A bush is this far from a trunk or further, and by it within [`BUSH_BY`], in metres.
const BUSH_CLEAR: f64 = 0.7;
pub(super) const BUSH_BY: f64 = 1.8;
/// The share of the row's `bushes` that a place away from every trunk has.
const BUSH_AWAY: f64 = 0.08;

/// What stands over and beside a place.
pub(super) struct Over {
    /// How far off the nearest trunk is, in metres, and its kind.
    pub(super) nearest: Option<(f64, Kind)>,
    /// How many crowns cover the place.
    pub(super) crowns: usize,
}

impl Planet {
    /// The trees over and beside `anchor`, of up `up`.
    pub(super) fn over(&self, anchor: [f64; 3], up: [f64; 3], cache: &mut detail::Cache) -> Over {
        let mut over = Over {
            nearest: None,
            crowns: 0,
        };
        self.for_neighbours(anchor, up, cache, |n, d| {
            // Along the ground: without the height between the two.
            let flat = minus(d, up.map(|u| u * dot(d, up)));
            let away = length(flat) / M;
            if away < n.crown * CORE {
                over.crowns += 1;
            }
            if over.nearest.is_none_or(|(least, _)| away < least) {
                over.nearest = Some((away, n.kind));
            }
        });
        over
    }

    /// What the candidate `site` of the middle storey is among its neighbours, if anything.
    pub(super) fn middle_site(&self, mut site: Site, cache: &mut detail::Cache) -> Option<Site> {
        let row = biomes::table().get(site.spot.biome);
        // The candidate's pick and rank, as `plant_candidate` drew them.
        let mut draws = site.dice_from_start();
        let pick = draws.next();
        for _ in 0..4 {
            draws.next();
        }
        let rank = draws.next();
        let over = self.over(site.spot.anchor, site.spot.up, cache);
        let (away, kind) = over.nearest?;
        let young = if away < YOUNG_CLEAR {
            0.0
        } else {
            row.young
                * match over.crowns {
                    0 => 1.0,
                    1 => ONE_CROWN,
                    _ => CLOSED,
                }
        };
        let bushes = if away < BUSH_CLEAR {
            0.0
        } else if away <= BUSH_BY {
            row.bushes
        } else {
            row.bushes * BUSH_AWAY
        };
        if pick < young {
            site.kind = kind;
            site.stand = Stand::Under;
        } else if pick < young + bushes && rank < self.cover_density && !site.spot.snowy {
            // A row whose cover has no bush has its low shrub.
            if !row.cover.iter().any(|a| a.kind == "bush") {
                site.kind = Kind::Shrub;
            }
        } else {
            return None;
        }
        (site.spot.slope <= site.kind.max_slope()).then_some(site)
    }
}
