//! Provinces (#417, ADR 0016): a warped Voronoi over the sphere, each cell taking a Province
//! kind from `provinces.toml` that fits how the plates meet there, blended over a few kilometres.
//!
//! * The sites are spread evenly over the sphere (best-candidate): [`province_count`] of them,
//!   40 at 100 km, scaled by area and clamped to 15 to 40.
//! * A query point is moved by a two-level noise warp of a few kilometres, and the nearest site
//!   in that warped space gives the Province. Every site within [`PROVINCE_BLEND_KM`] of the
//!   nearest in distance takes a smooth weight, so every field made from the sites (hardness,
//!   uplift style and strength, valley spacing, strata, past ice) is continuous across borders.
//! * Each site's kind is drawn from the seed among the kinds that fit its plates: a collision
//!   belt takes alpine or coastal ranges; a cold passive coast fjordland; everywhere else canyon
//!   country, karst towers, badlands, highland moor or rolling lowland.
//! * The hardness field is the blended Province hardness range's base plus a small noise, clamped
//!   to the blended range.

use brick_store::VOXELS_PER_METRE;

use crate::noise::Warp;
use crate::provinces::{self, ProvinceKind, ProvinceRow, UpliftStyle, province_count};
use crate::value_noise;
use crate::world_map::landform::Noises;
use crate::world_map::plates::Plates;
use crate::world_map::{Scaling, VOXELS_PER_POINT};

/// The width of the band over which two Provinces blend, in km: a Province's weight falls from 1
/// at the bisector to 0 at [`PROVINCE_BLEND_KM`] beyond it. Half the band's width each side is
/// 2 km, a few kilometres.
pub const PROVINCE_BLEND_KM: f64 = provinces::PROVINCE_BLEND_KM;

/// How the plates meet at a Province site, which decides the kinds it can take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlateSetting {
    /// A collision belt (`PlateOut::range` or a closing collision): alpine or coastal ranges.
    Collision,
    /// A cold passive coast: fjordland.
    ColdCoast,
    /// A passive interior (or a warm coast): the interior kinds.
    Interior,
}

impl PlateSetting {
    /// The kinds a site of this setting can take.
    pub fn kinds(self) -> &'static [ProvinceKind] {
        match self {
            PlateSetting::Collision => &[ProvinceKind::Alpine, ProvinceKind::CoastalRanges],
            PlateSetting::ColdCoast => &[ProvinceKind::Fjordland],
            PlateSetting::Interior => &[
                ProvinceKind::CanyonCountry,
                ProvinceKind::KarstTowers,
                ProvinceKind::Badlands,
                ProvinceKind::HighlandMoor,
                ProvinceKind::RollingLowland,
            ],
        }
    }

    pub fn fits(self, kind: ProvinceKind) -> bool {
        self.kinds().contains(&kind)
    }

    pub fn name(self) -> &'static str {
        match self {
            PlateSetting::Collision => "collision belt",
            PlateSetting::ColdCoast => "cold passive coast",
            PlateSetting::Interior => "interior",
        }
    }
}

/// One Province site: where it is and what it drew from the seed.
#[derive(Clone, Debug)]
pub struct ProvinceSite {
    /// Unit direction of the site's centre.
    pub direction: [f64; 3],
    /// Its position in km from the centre.
    at: [f64; 3],
    pub kind: ProvinceKind,
    pub setting: PlateSetting,
    hardness_lo: f64,
    hardness_hi: f64,
    hardness: f64,
    uplift_style: UpliftStyle,
    uplift_strength: f64,
    valley_spacing_km: f64,
    strata_thickness_m: f64,
    strata_hard: f64,
    strata_soft: f64,
    strata_dip_degrees: f64,
    past_ice: f64,
}

impl ProvinceSite {
    /// Its position in km from the centre.
    pub(crate) fn at(&self) -> [f64; 3] {
        self.at
    }

    /// What it drew for its beds (#418): a pair of layers' thickness in metres, the hard and the
    /// soft layer's hardness, and the dip in degrees.
    pub fn strata(&self) -> [f64; 4] {
        [
            self.strata_thickness_m,
            self.strata_hard,
            self.strata_soft,
            self.strata_dip_degrees,
        ]
    }
}

/// The blended values of the Provinces at one point. All fields are continuous in the point
/// except `kind` and `dominant_style` (which name the nearest site for tests and tools).
#[derive(Clone, Copy, Debug)]
pub struct ProvinceSample {
    /// The dominant (nearest) Province at the point.
    pub kind: ProvinceKind,
    /// Rock hardness, 0 (soft) to 1 (hard): the blended Province base plus noise, clamped to the
    /// blended Province range.
    pub hardness: f64,
    /// The blended minimum and maximum of the Province rows' hardness ranges.
    pub hardness_range: (f64, f64),
    /// Blended uplift strength for each style, in [`UpliftStyle::ALL`] order.
    pub uplift: [f64; 5],
    /// Total blended uplift strength (the sum of `uplift`).
    pub uplift_strength: f64,
    /// The blended style with the greatest weight.
    pub dominant_style: UpliftStyle,
    /// Spacing between valleys, in km.
    pub valley_spacing_km: f64,
    /// The blended strata properties.
    pub strata_thickness_m: f64,
    pub strata_hard: f64,
    pub strata_soft: f64,
    pub strata_dip_degrees: f64,
    /// How much the past ice age carved, 0 to 1.
    pub past_ice: f64,
}

/// The Provinces of a Planet.
#[derive(Clone, Debug)]
pub struct Provinces {
    radius_km: f64,
    sea: f64,
    warp: Warp,
    hardness_salts: [u64; 2],
    sites: Vec<ProvinceSite>,
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }

    fn unit(&mut self) -> [f64; 3] {
        loop {
            let v = [
                self.next() * 2.0 - 1.0,
                self.next() * 2.0 - 1.0,
                self.next() * 2.0 - 1.0,
            ];
            let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            if (0.1..=1.0).contains(&l) {
                return v.map(|c| c / l);
            }
        }
    }

    fn range(&mut self, range: (f64, f64)) -> f64 {
        range.0 + (range.1 - range.0) * self.next()
    }
}

fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Provinces {
    /// The setup of the landform model's plates, for a Planet of `radius_voxels`: the feature
    /// radius, the noises and the plates, shared with the landform build so the plate setting at
    /// a Province site is the same plates that make the land.
    pub fn new(
        seed: u64,
        radius_voxels: i32,
        feature_radius: f64,
        platforms: &Plates,
        plate_warp: &Warp,
    ) -> Provinces {
        let radius_km = f64::from(radius_voxels) / VOXELS_PER_METRE / 1000.0;
        let n = province_count(radius_km);
        let table = provinces::table();
        let mut rng = Rng(seed.wrapping_mul(7919).wrapping_add(17) ^ 0x7072_6f76_696e_6365);
        // Best-candidate sites: evenly spread, not a lattice.
        let mut dirs: Vec<[f64; 3]> = vec![rng.unit()];
        while dirs.len() < n {
            let mut best = ([0.0; 3], -1.0);
            for _ in 0..24 {
                let c = rng.unit();
                let d = dirs
                    .iter()
                    .map(|s| {
                        let d = [s[0] - c[0], s[1] - c[1], s[2] - c[2]];
                        d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
                    })
                    .fold(f64::MAX, f64::min);
                if d > best.1 {
                    best = (c, d);
                }
            }
            dirs.push(best.0);
        }
        let mut sites = Vec::with_capacity(n);
        for dir in dirs {
            let p = dir.map(|c| c * feature_radius);
            let out = platforms.at(plate_warp.apply(p, dir));
            let collision = out.range > 0.2 || out.conv > 0.35;
            let cold = dir[1].abs() >= 0.45;
            let setting = if collision {
                PlateSetting::Collision
            } else if cold && out.coast >= 0.0 && out.coast <= 200.0 {
                PlateSetting::ColdCoast
            } else {
                PlateSetting::Interior
            };
            let kinds = setting.kinds();
            let pick = ((rng.next() * kinds.len() as f64) as usize).min(kinds.len() - 1);
            let kind = kinds[pick];
            let row: &ProvinceRow = table.get(kind);
            let hardness_lo = row.hardness.0;
            let hardness_hi = row.hardness.1;
            sites.push(ProvinceSite {
                direction: dir,
                at: dir.map(|c| c * radius_km),
                kind,
                setting,
                hardness_lo,
                hardness_hi,
                hardness: rng.range(row.hardness),
                uplift_style: row.uplift_style,
                uplift_strength: rng.range(row.uplift_strength),
                valley_spacing_km: rng.range(row.valley_spacing_km),
                strata_thickness_m: rng.range(row.strata.thickness_m),
                strata_hard: rng.range(row.strata.hard),
                strata_soft: rng.range(row.strata.soft),
                strata_dip_degrees: rng.range(row.strata.dip_degrees),
                past_ice: rng.range(row.past_ice),
            });
        }
        let salt = crate::noise::salt(seed, 0x5072_6f76);
        Provinces {
            radius_km,
            sea: f64::from(radius_voxels) / VOXELS_PER_POINT,
            warp: Warp::new(
                seed ^ 0x7072_6f76_696e_6365,
                1.0 / 140.0,
                [2, 2],
                [14.0, 6.0],
            ),
            hardness_salts: [salt ^ 0x11, salt ^ 0x22],
            sites,
        }
    }

    /// The Provinces of a Planet, making the landform model's plates itself (for a cache load,
    /// which has the map's texels but not the landform's temporary boxes, and for tests).
    pub fn for_planet(seed: u64, radius_voxels: i32, threads: usize) -> Provinces {
        let radius_km = f64::from(radius_voxels) / VOXELS_PER_METRE / 1000.0;
        let scaling = Scaling::of(radius_voxels);
        let feature_radius = scaling.feature_radius_km(radius_km);
        let noises = Noises::new(seed);
        let plates = Plates::new(seed, feature_radius, &noises.plates, threads);
        Provinces::new(seed, radius_voxels, feature_radius, &plates, &noises.plates)
    }

    /// The unit direction `up` as the Provinces' own warp moves it, in km from the centre: the
    /// Province there is the site nearest to it.
    pub(crate) fn warped(&self, up: [f64; 3]) -> [f64; 3] {
        self.warp.apply(up.map(|c| c * self.radius_km), up)
    }

    pub fn sites(&self) -> &[ProvinceSite] {
        &self.sites
    }

    pub fn len(&self) -> usize {
        self.sites.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sites.is_empty()
    }

    pub fn radius_km(&self) -> f64 {
        self.radius_km
    }

    /// The hardness noise at a unit direction: two octaves of value noise, in `[-1, 1]`.
    fn hardness_noise(&self, up: [f64; 3]) -> f64 {
        let at = up.map(|c| (c * self.sea).round() as i32);
        let mut kept = None;
        let a = value_noise(self.hardness_salts[0], at, 32_768, &mut kept);
        let mut kept = None;
        let b = value_noise(self.hardness_salts[1], at, 8_192, &mut kept);
        0.7 * a + 0.3 * b
    }

    /// The blended Provinces at the unit direction `up`.
    pub fn sample(&self, up: [f64; 3]) -> ProvinceSample {
        self.sample_each(up, |_, _| {})
    }

    /// [`Provinces::sample`], giving `each` the weight and the valley spacing (km) of every site
    /// that takes part in the blend, in the sites' order. A value that sets a noise's wavelength
    /// cannot be blended first (#511): the noise is sampled at each site's own fixed spacing and
    /// the results are blended by these weights.
    pub(super) fn sample_each(
        &self,
        up: [f64; 3],
        mut each: impl FnMut(f64, f64),
    ) -> ProvinceSample {
        let q = self.warped(up);
        // The nearest by the squared distance, so that one square root is taken and not one a
        // site: the root is monotonic, so it is the same distance.
        let squared = |s: &ProvinceSite| {
            let d = [q[0] - s.at[0], q[1] - s.at[1], q[2] - s.at[2]];
            d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
        };
        let d_min = self
            .sites
            .iter()
            .fold(f64::MAX, |least, s| least.min(squared(s)))
            .sqrt();
        // A site past this has no weight, and its root is not taken (the margin is far above the
        // rounding of the two sides).
        let beyond = (d_min + PROVINCE_BLEND_KM) * (d_min + PROVINCE_BLEND_KM) * (1.0 + 1e-9);
        let (mut total, mut hard, mut lo, mut hi) = (0.0, 0.0, 0.0, 0.0);
        let mut uplift = [0.0f64; 5];
        let mut valley = 0.0;
        let mut thickness = 0.0;
        let mut shard = 0.0;
        let mut ssoft = 0.0;
        let mut dip = 0.0;
        let mut ice = 0.0;
        let mut best = (f64::MIN, 0usize);
        for (index, s) in self.sites.iter().enumerate() {
            let d = squared(s);
            if d > beyond {
                continue;
            }
            let w = 1.0 - smoothstep((d.sqrt() - d_min) / PROVINCE_BLEND_KM);
            if w <= 0.0 {
                continue;
            }
            if w > best.0 || (w == best.0 && index < best.1) {
                best = (w, index);
            }
            each(w, s.valley_spacing_km);
            total += w;
            hard += w * s.hardness;
            lo += w * s.hardness_lo;
            hi += w * s.hardness_hi;
            uplift[s.uplift_style.number() as usize] += w * s.uplift_strength;
            valley += w * s.valley_spacing_km;
            thickness += w * s.strata_thickness_m;
            shard += w * s.strata_hard;
            ssoft += w * s.strata_soft;
            dip += w * s.strata_dip_degrees;
            ice += w * s.past_ice;
        }
        let total = total.max(1e-300);
        let norm = |v: f64| v / total;
        let hardness = (norm(hard) + 0.08 * self.hardness_noise(up)).clamp(norm(lo), norm(hi));
        let uplift = uplift.map(norm);
        let uplift_strength: f64 = uplift.iter().sum();
        let dominant_style = UpliftStyle::ALL
            .into_iter()
            .zip(uplift)
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.number().cmp(&a.0.number())))
            .map(|(s, _)| s)
            .unwrap_or(UpliftStyle::Swell);
        let owner = &self.sites[best.1];
        ProvinceSample {
            kind: owner.kind,
            hardness,
            hardness_range: (norm(lo), norm(hi)),
            uplift,
            uplift_strength,
            dominant_style,
            valley_spacing_km: norm(valley),
            strata_thickness_m: norm(thickness),
            strata_hard: norm(shard),
            strata_soft: norm(ssoft),
            strata_dip_degrees: norm(dip),
            past_ice: norm(ice),
        }
    }

    /// The Province kind at the unit direction `up` (the nearest site).
    pub fn kind_at(&self, up: [f64; 3]) -> ProvinceKind {
        self.sample(up).kind
    }

    /// The index of the site that [`Provinces::sample`] finds nearest at the unit direction `up`
    /// (in the Provinces' warped space).
    pub fn nearest_site(&self, up: [f64; 3]) -> usize {
        let q = self.warped(up);
        let mut best = (f64::INFINITY, 0usize);
        for (index, site) in self.sites.iter().enumerate() {
            let at = site.at();
            let d = [q[0] - at[0], q[1] - at[1], q[2] - at[2]];
            let d = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            if d < best.0 {
                best = (d, index);
            }
        }
        best.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::{TEST_RADIUS, WorldMap};

    #[test]
    fn every_kind_fits_its_plate_setting_and_appears_on_some_pinned_seed() {
        let mut seen = [false; 8];
        for seed in 0u64..64 {
            let provinces = Provinces::for_planet(seed ^ 0x417, TEST_RADIUS, 4);
            for site in provinces.sites() {
                assert!(
                    site.setting.fits(site.kind),
                    "{:?} cannot take {:?}",
                    site.setting,
                    site.kind
                );
                seen[site.kind.number() as usize] = true;
            }
        }
        for (i, kind) in ProvinceKind::ALL.into_iter().enumerate() {
            assert!(
                seen[i],
                "{kind:?} did not appear on any of the pinned seeds"
            );
        }
    }

    #[test]
    fn the_counts_at_50_100_and_200_km_are_inside_the_clamps() {
        for (km, lo, hi) in [(50, 15, 15), (100, 40, 40), (200, 40, 40)] {
            let radius = crate::world_map::scaling::radius_voxels(km);
            let p = Provinces::for_planet(0xB4A7_A9AC, radius, 4);
            assert_eq!(p.len(), provinces::province_count(f64::from(km)));
            assert!((lo..=hi).contains(&p.len()));
        }
        // And the test Planet's 40 km has the floor.
        let p = Provinces::for_planet(0xB4A7_A9AC, TEST_RADIUS, 4);
        assert_eq!(p.len(), 15);
    }

    #[test]
    fn the_blend_is_continuous_across_a_province_border() {
        // Walk all the way round a great circle through the first site, through many Provinces,
        // in steps of about 120 m on the test Planet: the blended fields never step.
        let p = Provinces::for_planet(0xB4A7_A9AC, TEST_RADIUS, 4);
        let a = p.sites()[0].direction;
        let seed = if a[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let dot: f64 = (0..3).map(|i| seed[i] * a[i]).sum();
        let raw: [f64; 3] = std::array::from_fn(|i| seed[i] - dot * a[i]);
        let len = (raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2]).sqrt();
        let side = raw.map(|c| c / len);
        // A test's own probe line, not the map: no hash depends on these.
        #[allow(clippy::disallowed_methods)]
        let at = |angle: f64| -> [f64; 3] {
            let (s, c) = angle.sin_cos();
            let up: [f64; 3] = std::array::from_fn(|i| a[i] * c + side[i] * s);
            let l = (up[0] * up[0] + up[1] * up[1] + up[2] * up[2]).sqrt();
            up.map(|v| v / l)
        };
        let fields = |up: [f64; 3]| {
            let s = p.sample(up);
            (
                s.kind,
                s.uplift_strength,
                s.valley_spacing_km,
                s.strata_thickness_m,
                s.strata_hard,
                s.strata_soft,
                s.strata_dip_degrees,
                s.past_ice,
                s.hardness_range,
            )
        };
        let steps = 2048;
        let mut prev = fields(at(0.0));
        let mut changes = 0;
        for k in 1..=steps {
            let now = fields(at(std::f64::consts::TAU * k as f64 / steps as f64));
            if now.0 != prev.0 {
                changes += 1;
            }
            let close = |a: f64, b: f64, tol: f64, what: &str| {
                assert!(
                    (a - b).abs() <= tol,
                    "{what} stepped at step {k}: {a} -> {b}"
                );
            };
            close(now.1, prev.1, 0.05, "uplift strength");
            close(now.2, prev.2, 1.0, "valley spacing");
            close(now.3, prev.3, 10.0, "strata thickness");
            close(now.4, prev.4, 0.05, "strata hard");
            close(now.5, prev.5, 0.05, "strata soft");
            close(now.6, prev.6, 3.0, "strata dip");
            close(now.7, prev.7, 0.05, "past ice");
            close(now.8.0, prev.8.0, 0.05, "hardness low");
            close(now.8.1, prev.8.1, 0.05, "hardness high");
            prev = now;
        }
        assert!(
            changes >= 2,
            "the path crossed only {changes} Province borders"
        );
    }

    #[test]
    fn the_world_map_exposes_the_province_and_hardness() {
        let map = WorldMap::with_radius(0xB4A7_A9AC, 64, TEST_RADIUS);
        let up = map.texel_direction(0, 8, 8);
        let kind = map.province_at(up);
        let sample = map.province_sample(up);
        assert_eq!(kind, sample.kind);
        assert!((0.0..=1.0).contains(&map.hardness_at(up)));
    }
}
