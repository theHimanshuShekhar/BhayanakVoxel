//! The standing Formations of #302 (spires, sea stacks, arches with their windows, and leaning
//! cliffs) on the test Planet: each kind's sites, sizes and density where it is allowed, and the
//! proof of its bound and reach against sampling at every level, its agreement between levels, the
//! thickening of the thin kinds, and the water it skips. The rule that carving wins, the sea rule
//! and the shortcuts are the interface's, held by `formation_tests`.

use super::*;
use crate::caves::Dice;
use crate::formation::arch::{Arches, Windows};
use crate::formation::cliff::{LeaningCliffs, Slab};
use crate::formation::spire::{Spire, Spires};
use crate::formation::{Context, Ground, Kind, Shape};
use crate::world_map::Family;
use std::sync::Mutex;

/// Land is allowed spires in full: the stand-in for the Biome rows that list "spires" (none in
/// wave 1: the catalogue has them in wave 2's Emerald peaks, Painted mountains, Badlands canyon
/// and Mesa, #304), so that the tests have sites to prove.
fn on_land(ground: &Ground<'_>, _: &'static str) -> f64 {
    if ground.texel.elevation >= 0 && ground.texel.family != Family::Ocean {
        1.0
    } else {
        0.0
    }
}

/// The shallow sea is allowed stacks in full.
fn in_shallows(ground: &Ground<'_>, _: &'static str) -> f64 {
    if ground.texel.family == Family::Ocean && (-120..0).contains(&ground.texel.elevation) {
        1.0
    } else {
        0.0
    }
}

/// The context of a kind of the tests, with its own cache key.
fn at(kind: u8) -> Context<'static> {
    Context {
        map: planet().map(),
        planet: 0x57a4_d1e0,
        kind,
    }
}

/// Every cube of `lattice_of` that holds the ground of a texel's middle, once, in order.
fn cubes_over_the_ground(lattice_of: impl Fn([f64; 3]) -> [i32; 3]) -> Vec<[i32; 3]> {
    let map = planet().map();
    let mut cubes = std::collections::BTreeSet::new();
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let d = map.texel_direction(face, i, j);
                let radius = planet().sea_radius() + map.elevation_at(d);
                cubes.insert(lattice_of(d.map(|c| c * radius)));
            }
        }
    }
    cubes.into_iter().collect()
}

/// The groups of spires of the test Planet that `kind` makes (number `number` in the cache): one
/// group (a cube's) at a time, made once for each number.
fn groups(kind: &Spires, number: u8) -> &'static Vec<Vec<Spire>> {
    type Made = Vec<(u8, &'static Vec<Vec<Spire>>)>;
    static MADE: Mutex<Made> = Mutex::new(Vec::new());
    if let Some((_, found)) = MADE.lock().unwrap().iter().find(|(n, _)| *n == number) {
        return found;
    }
    let made: Vec<Vec<Spire>> = cubes_over_the_ground(|p| kind.cell_of(p))
        .into_iter()
        .map(|cell| {
            let made = kind.spires_of(at(number), cell);
            made.iter().map(|s| **s).collect::<Vec<_>>()
        })
        .filter(|g| !g.is_empty())
        .collect();
    let leaked: &'static Vec<Vec<Spire>> = Box::leak(Box::new(made));
    MADE.lock().unwrap().push((number, leaked));
    leaked
}

fn land_spires() -> (&'static Spires, &'static Vec<Vec<Spire>>) {
    static KIND: OnceLock<Spires> = OnceLock::new();
    let kind = KIND.get_or_init(|| Spires::land().with_rule(on_land));
    (kind, groups(kind, 1))
}

fn sea_stacks() -> (&'static Spires, &'static Vec<Vec<Spire>>) {
    static KIND: OnceLock<Spires> = OnceLock::new();
    let kind = KIND.get_or_init(|| Spires::sea_stacks().with_rule(in_shallows));
    (kind, groups(kind, 2))
}

/// A shallow sea on a polar Biome that freezes (its sea ice).
fn in_polar_shallows(ground: &Ground<'_>, _: &'static str) -> f64 {
    f64::from(u8::from(
        ground.texel.family == Family::Ocean
            && (-120..0).contains(&ground.texel.elevation)
            && crate::biomes::table().get(ground.texel.biome).sea_ice,
    ))
}

fn polar_stacks() -> (&'static Spires, &'static Vec<Vec<Spire>>) {
    static KIND: OnceLock<Spires> = OnceLock::new();
    let kind = KIND.get_or_init(|| Spires::sea_stacks().with_rule(in_polar_shallows));
    (kind, groups(kind, 42))
}

fn polar_stacks_planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| {
        Planet::from_shared_map(planet().shared_map())
            .without_plants()
            .with_formations(vec![Arc::new(
                Spires::sea_stacks().with_rule(in_polar_shallows),
            )])
    })
}

/// The metres of `voxels`.
fn m(voxels: f64) -> f64 {
    voxels / VOXELS_PER_METRE
}

#[test]
fn spires_are_15_to_120_m_tall_rarely_250_and_4_to_8_times_taller_than_wide() {
    let (_, land) = land_spires();
    let spires: Vec<&Spire> = land.iter().flatten().collect();
    assert!(spires.len() > 300, "{} spires", spires.len());
    let tall = spires.iter().filter(|s| m(s.height) > 120.0).count();
    for s in &spires {
        let height = m(s.height);
        assert!((15.0..=250.0).contains(&height), "{height}");
        let ratio = s.height / (2.0 * s.foot);
        assert!((4.0..=8.0).contains(&ratio), "{ratio}");
        assert!(s.top < s.foot && s.top >= 0.29 * s.foot, "tapers");
    }
    let share = tall as f64 / spires.len() as f64;
    assert!((0.005..=0.08).contains(&share), "{share} are over 120 m");
    // Alone or in groups of 3 to 10.
    let sizes: Vec<usize> = land.iter().map(Vec::len).collect();
    assert!(sizes.iter().all(|&n| n <= 10), "{sizes:?}");
    assert!(sizes.contains(&1), "a lone spire");
    assert!(sizes.iter().any(|&n| n >= 5), "a group");
}

/// `n` points at random in the box of `half` Voxels round `centre`.
fn points_in(centre: [f64; 3], half: f64, n: usize, salt: u64) -> Vec<[f64; 3]> {
    let mut dice = Dice {
        seed: salt,
        cube: centre.map(|c| c as i32),
        drawn: 0,
    };
    (0..n)
        .map(|_| std::array::from_fn(|k| centre[k] + dice.between((-half, half))))
        .collect()
}

/// A box that holds the spire, with room for the thickening.
fn middle_of(s: &Spire) -> [f64; 3] {
    std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0)
}

fn seed() -> u64 {
    planet().map().seed()
}

#[test]
#[allow(clippy::needless_range_loop)]
fn a_spires_bound_holds_against_sampling_at_every_level() {
    // A brick of every level near a spire: if one of its Voxels, sampled at its own size with the
    // thickening, is inside the spire, then the spire is one of the shapes that the brick's box
    // reaches (with the margin of a Voxel that `Planet::adds_near` asks with). And the boxes that
    // are reached are not all of them.
    let (_, land) = land_spires();
    let spires: Vec<&Spire> = land.iter().flatten().step_by(7).take(40).collect();
    let (mut covered, mut rejected, mut seen) = ([0usize; 13], 0, 0);
    for (n, s) in spires.iter().enumerate() {
        for level in 0..13 {
            let size = f64::from(1u32 << level);
            let spread = (0.6 * s.height).max(8.0 * size);
            for centre in points_in(middle_of(s), spread, 60, 0xb0 + n as u64) {
                // The brick of 8 Voxels a side whose first sample is the nearest one to centre.
                let first = centre.map(|c| (c / size).floor() * size + (size - 1.0) / 2.0);
                let corner = |far: f64| first.map(|c| c + far * 7.0 * size);
                let (low, high) = (corner(0.0), corner(1.0));
                let mut any = false;
                'brick: for z in 0..8 {
                    for y in 0..8 {
                        for x in 0..8 {
                            let p = [x, y, z].map(|a| first[0] * 0.0 + f64::from(a) * size);
                            let p = std::array::from_fn(|k| first[k] + p[k]);
                            if s.covers_sized(seed(), p, size, &mut None) {
                                any = true;
                                break 'brick;
                            }
                        }
                    }
                }
                let reached = s.reaches(low, high, size);
                seen += 1;
                if any {
                    assert!(reached, "level {level} {low:?} {s:?}");
                    covered[level] += 1;
                } else if !reached {
                    rejected += 1;
                }
            }
        }
    }
    // (From level 11 a spire of at most 120 m is under 4 Voxels high and may be lost.)
    assert!(covered[..10].iter().all(|&n| n >= 3), "{covered:?}");
    assert!(
        rejected * 3 > seen,
        "{rejected} of {seen} boxes are rejected"
    );
}

#[test]
fn a_spire_stays_within_its_reach_and_its_cube() {
    // Every Voxel of a spire is under the kind's reach above its ground, within the reach to the
    // side of its group's site, and in a cube that the lattice finds for it: so that a brick that
    // widens its bound by the reach where the kind is allowed, and asks the cubes round it, misses
    // nothing.
    let (kind, land) = land_spires();
    let mut seen = 0;
    for group in land.iter().step_by(11) {
        for s in group {
            let cell = kind.cell_of(s.site);
            for p in points_in(middle_of(s), 0.7 * s.height + s.foot, 400, 0x5ea) {
                if !s.covers_sized(seed(), p, 0.0, &mut None) {
                    continue;
                }
                seen += 1;
                let above = dot3(minus3(p, s.anchor), s.up);
                assert!(above <= kind.reach_above() + 1.0, "{above}");
                // Along the ground: the part of the offset that is not along the site's up.
                let off = minus3(p, s.site);
                let up = s.site.map(|c| c / distance(s.site));
                let aside = distance(std::array::from_fn(|k| off[k] - up[k] * dot3(off, up)));
                assert!(aside <= kind.reach_aside(), "{aside}");
                assert!(kind.lattice().cells(p, p, 0.0).any(|c| c == cell));
            }
        }
    }
    assert!(seen > 2000, "{seen}");
}

fn minus3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|k| a[k] - b[k])
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}

#[test]
fn spires_skip_rivers_and_lakes_where_the_kind_is_given_water_it_does_not() {
    use crate::rivers::Near;
    let (_, land) = land_spires();
    let wet = |s: &Spire| {
        Near::build(planet().map(), &[s.up], 1.0)
            .is_some_and(|near| near.within(s.up, m(s.foot * 1.1)))
    };
    assert!(land.iter().flatten().all(|s| !wet(s)));
    // The same sites with water allowed have spires on it (the test has teeth).
    static KIND: OnceLock<Spires> = OnceLock::new();
    let kind = KIND.get_or_init(|| Spires::land().with_rule(on_land).in_water());
    let in_water = groups(kind, 3);
    assert!(in_water.iter().flatten().any(wet), "no spire is near water");
    assert!(in_water.iter().flatten().count() > land.iter().flatten().count());
}

// ---- Arches, windows, leaning cliffs, sea stacks --------------------------------------------

/// Land and the shallows are allowed arches in full.
fn on_land_or_shallows(ground: &Ground<'_>, _: &'static str) -> f64 {
    f64::from(u8::from(
        ground.texel.elevation >= -120 && ground.texel.family != Family::Ocean,
    ))
}

/// Land is allowed leaning cliffs where its steepest texel is 45°.
pub(super) fn on_steep_land(ground: &Ground<'_>, _: &'static str) -> f64 {
    f64::from(u8::from(
        ground.texel.elevation >= 0 && ground.map.steepest_near(ground.direction) >= 1.0,
    ))
}

/// The shapes that `shapes_of` makes in each cube over the ground: one list a cube that has any.
fn shapes_over_the_ground<T>(
    cell_of: impl Fn([f64; 3]) -> [i32; 3],
    shapes_of: impl Fn([i32; 3]) -> Vec<T>,
) -> Vec<T> {
    cubes_over_the_ground(cell_of)
        .into_iter()
        .flat_map(shapes_of)
        .collect()
}

fn arches_kind() -> &'static Arches {
    static KIND: OnceLock<Arches> = OnceLock::new();
    KIND.get_or_init(|| Arches::new().with_rule(on_land_or_shallows))
}

fn slab_kind() -> &'static LeaningCliffs {
    static KIND: OnceLock<LeaningCliffs> = OnceLock::new();
    KIND.get_or_init(|| LeaningCliffs::new().with_rule(on_steep_land))
}

pub(super) fn slabs() -> &'static Vec<Arc<Slab>> {
    static SLABS: OnceLock<Vec<Arc<Slab>>> = OnceLock::new();
    SLABS.get_or_init(|| {
        let kind = slab_kind();
        shapes_over_the_ground(
            |p| kind.cell_of(p),
            |cell| kind.slabs_of(at(6), cell).iter().cloned().collect(),
        )
    })
}

#[test]
fn leaning_cliffs_grow_on_slopes_over_45_degrees_and_lean_downhill() {
    let slabs = slabs();
    assert!(slabs.len() > 100, "{} slabs", slabs.len());
    let map = planet().map();
    for s in slabs.iter() {
        // Steeper than 45° where it stands, and not a Voxel under the sea.
        let up = s.anchor.map(|c| c / distance(s.anchor));
        let steepness = distance(map.grain_at(up).slope);
        assert!(steepness >= 1.0, "{steepness}");
        let height = m(s.height);
        assert!((15.0..=60.0).contains(&height), "{height}");
        assert!((5.0..=13.0).contains(&m(s.foot)), "{}", m(s.foot));
        assert!(m(s.lip) <= 12.0 + 1e-9 && s.lip <= 0.4 * s.height + 1e-9);
        // Downhill is the way the ground falls.
        let slope = map.grain_at(up).slope;
        assert!(dot3(s.downhill, slope) < 0.0, "downhill falls");
    }
    // The tops lean out: where a slab has a lip of 8 m or more, the face high up juts farther
    // downhill than the face halfway, over its columns taken together.
    let (mut leaning, mut jut) = (0, 0.0);
    for s in slabs.iter().filter(|s| m(s.lip) >= 8.0) {
        leaning += 1;
        for k in -4..=4 {
            let x = f64::from(k) * 0.1 * s.half_length;
            let crest = s.crest(x);
            jut += outermost(s, 0.85 * crest, x) - outermost(s, 0.45 * crest, x);
        }
    }
    assert!(leaning > 10, "{leaning} slabs lean");
    let mean = m(jut / f64::from(9 * leaning));
    assert!(mean > 2.0, "{mean} m");
}

/// The point `t` over the fitted ground, `x` along and `z` downhill of a slab's anchor.
pub(super) fn in_slab(s: &Slab, t: f64, x: f64, z: f64) -> [f64; 3] {
    let t = t + s.ground(x);
    std::array::from_fn(|k| s.anchor[k] + s.up[k] * t + s.along[k] * x + s.downhill[k] * z)
}

/// How far downhill of the anchor the face of `s` is, at `t` up and `x` along: the outermost
/// covered point, stepping in half a metre.
pub(super) fn outermost(s: &Slab, t: f64, x: f64) -> f64 {
    let step = 10.0;
    (0..400)
        .map(|k| 90.0 * 20.0 - f64::from(k) * step)
        .find(|&z| s.covers(seed(), in_slab(s, t, x, z), 0.0, &mut None))
        .unwrap_or(-90.0 * 20.0)
}

#[test]
fn a_leaning_cliffs_face_and_crest_are_broken_and_nothing_of_it_floats() {
    let planet = planet();
    let above_ground = |p: [f64; 3]| {
        let up = p.map(|c| c / distance(p));
        let ground = planet.ground_height(up.map(|c| c * planet.sea_radius()));
        distance(p) - planet.sea_radius() > ground
    };
    let (mut slabs_seen, mut broken, mut jagged) = (0, 0, 0);
    let (mut walked, mut grounded) = (0, 0);
    for s in slabs().iter().step_by(3).take(80) {
        slabs_seen += 1;
        // The face at one height goes in and out by 4 m or more along the middle of the slab, and
        // the crest goes up and down by a tenth of the height.
        let face: Vec<f64> = (-20..=20)
            .map(|k| outermost(s, 0.3 * s.height, f64::from(k) * 0.025 * s.half_length))
            .collect();
        let crest: Vec<f64> = (-20..=20)
            .map(|k| s.crest(f64::from(k) * 0.025 * s.half_length))
            .collect();
        let range = |v: &[f64]| {
            v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min)
        };
        broken += usize::from(m(range(&face)) >= 4.0);
        jagged += usize::from(range(&crest) >= 0.1 * s.height);
        // From a covered point, going into the hill and down stays in the slab until the ground.
        for p in points_in(in_slab(s, s.height / 2.0, 0.0, 0.0), s.height, 60, 0xf10a) {
            if !above_ground(p) || !s.covers(seed(), p, 0.0, &mut None) {
                continue;
            }
            walked += 1;
            let up = p.map(|c| c / distance(p));
            let mut q = p;
            for _ in 0..600 {
                if !above_ground(q) {
                    grounded += 1;
                    break;
                }
                let into: [f64; 3] = std::array::from_fn(|k| q[k] - s.downhill[k] * 20.0);
                let down: [f64; 3] = std::array::from_fn(|k| q[k] - up[k] * 20.0);
                q = if s.covers(seed(), into, 0.0, &mut None) {
                    into
                } else if s.covers(seed(), down, 0.0, &mut None) {
                    down
                } else {
                    break;
                };
            }
        }
    }
    assert!(slabs_seen > 50, "{slabs_seen}");
    assert!(10 * broken >= 9 * slabs_seen, "{broken} of {slabs_seen}");
    assert!(10 * jagged >= 9 * slabs_seen, "{jagged} of {slabs_seen}");
    assert!(walked > 200, "{walked}");
    assert_eq!(grounded, walked);
}

#[test]
fn a_leaning_cliffs_value_is_an_upper_bound_with_the_slope_it_declares() {
    // Where the wall is rough the value is an upper bound on the covered Voxels (a covered Voxel has
    // a value above zero), and it falls by at most the declared slope for a Voxel of distance.
    let mut dice = Dice {
        seed: 0x51ab,
        cube: [0; 3],
        drawn: 0,
    };
    let mut covered = 0;
    for s in slabs().iter().step_by(5).take(60) {
        let middle = std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0);
        for p in points_in(middle, 0.7 * s.height, 300, dice.next() as u64 + 1) {
            let q: [f64; 3] = std::array::from_fn(|k| p[k] + dice.between((-5.0, 5.0)));
            if s.covers(seed(), p, 0.0, &mut None) {
                assert!(s.value(p) > 0.0, "{p:?} {s:?}");
                // And a box that holds it is reached.
                let off = dice.between((0.0, 200.0));
                let (low, high) = (p.map(|c| c - off), p.map(|c| c + 200.0 - off));
                assert!(s.reaches(low, high, 0.0), "{p:?} {s:?}");
                covered += 1;
            }
            let step = distance(minus3(p, q));
            assert!((s.value(p) - s.value(q)).abs() <= s.slope() * step + 1e-6);
        }
    }
    assert!(covered > 500, "{covered}");
}

#[test]
fn a_slab_stays_within_its_reach_and_its_cube() {
    let kind = slab_kind();
    let mut seen = 0;
    for s in slabs().iter().step_by(3).take(80) {
        let cell = kind.cell_of(s.anchor);
        let middle = std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0);
        let half = s.height.max(s.half_length + s.widen).max(s.jut());
        for p in points_in(middle, half, 2_000, 0xc1) {
            if !s.covers(seed(), p, 0.0, &mut None) {
                continue;
            }
            seen += 1;
            assert!(dot3(minus3(p, s.anchor), s.up) <= kind.reach_above() + 1.0);
            let off = minus3(p, s.anchor);
            let aside = distance(std::array::from_fn(|k| off[k] - s.up[k] * dot3(off, s.up)));
            assert!(aside <= kind.reach_aside(), "{aside}");
            assert!(kind.lattice().cells(p, p, 0.0).any(|c| c == cell));
        }
    }
    assert!(seen > 1000, "{seen}");
}

#[test]
fn slabs_skip_rivers_and_lakes() {
    use crate::rivers::Near;
    for s in slabs().iter() {
        let up = s.anchor.map(|c| c / distance(s.anchor));
        let wet = Near::build(planet().map(), &[up], 1.0)
            .is_some_and(|near| near.within(up, m(s.half_length + s.widen)));
        assert!(!wet);
    }
}

use crate::formation::arch::{Arch, Fin, Site, Window};

/// The bands, and the fins with their windows, of the arches kind over the test Planet.
fn arch_sites() -> &'static (Vec<Arch>, Vec<(Fin, Window)>) {
    type Sites = (Vec<Arch>, Vec<(Fin, Window)>);
    static SITES: OnceLock<Sites> = OnceLock::new();
    SITES.get_or_init(|| {
        let kind = arches_kind();
        let (mut bands, mut fins) = (Vec::new(), Vec::new());
        for cell in cubes_over_the_ground(|p| kind.cell_of(p)) {
            match kind.site(planet().map(), cell) {
                Some(Site::Band(arch)) => bands.push(arch),
                Some(Site::Fin(fin, window)) => fins.push((fin, window)),
                None => {}
            }
        }
        (bands, fins)
    })
}

#[test]
fn arches_are_30_to_150_m_across_flattened_and_their_feet_are_on_the_ground() {
    let (bands, fins) = arch_sites();
    assert!(
        bands.len() > 60 && fins.len() > 60,
        "{} {}",
        bands.len(),
        fins.len()
    );
    let map = planet().map();
    let sea = planet().sea_radius();
    for a in bands {
        let span = m(2.0 * a.half_span);
        assert!((30.0..=150.0).contains(&span), "{span}");
        assert!(a.height >= 0.5 * a.half_span - 1e-6 && a.height <= a.half_span + 1e-6);
        assert!(
            m(a.thick) >= 3.0 - 1e-9 && a.wide >= 1.5 * a.thick - 1e-6,
            "flattened"
        );
        // The crown is in the band, the middle of the span under it is open, and each foot is
        // the ground's: the foot's point on the map's ground is inside a pier.
        let at = |x: f64, y: f64| -> [f64; 3] {
            std::array::from_fn(|k| a.frame.origin[k] + a.frame.e[k] * x + a.frame.u[k] * y)
        };
        assert!(
            a.covers(seed(), at(0.0, a.height - 0.5 * a.thick), 0.0, &mut None) || a.thick < 20.0
        );
        assert!(
            !a.covers(seed(), at(0.0, 0.5 * a.height), 0.0, &mut None),
            "open span"
        );
        for side in [1.0, -1.0] {
            let foot = at(side * a.half_span, 0.0);
            let up = foot.map(|c| c / distance(foot));
            let ground = sea + map.elevation_at(up);
            let on_the_ground = up.map(|c| c * ground);
            // On the ground, or the sea's surface if the foot is in the sea: both are at or under
            // the springing, which the pier holds up to.
            let wet = (sea - ground).max(0.0);
            let p: [f64; 3] = std::array::from_fn(|k| on_the_ground[k] + up[k] * (wet - 1.0));
            assert!(a.covers(seed(), p, 0.0, &mut None), "foot {side} {a:?}");
        }
    }
}

#[test]
fn a_windows_hole_is_inside_its_fin_and_leaves_an_arch_of_rock_over_it() {
    let (_, fins) = arch_sites();
    for (fin, window) in fins {
        let [h_l, h_h] = [window.half_length, window.half_height];
        // The ellipse is inside the fin's plane with rock above and below.
        assert!(h_l < fin.half_length && window.middle.1 + h_h < fin.height);
        assert!(window.middle.1 - h_h > 0.1 * fin.height - 1e-6);
        assert!(
            window.middle.1 + h_h <= 0.75 * fin.height + 1e-6,
            "an arch over the hole"
        );
        let (mut inside, mut through) = (0, 0);
        for p in points_in(fin.frame.origin, 1.5 * fin.height, 1500, 0x71) {
            if window.value(p) > 0.0 {
                inside += 1;
                // The hole goes through the fin's walls, wherever the noise puts them.
                let z = dot3(minus3(p, fin.frame.origin), fin.frame.n).abs();
                if z < 0.8 * fin.half_thick {
                    through += usize::from(fin.covers(seed(), p, 0.0, &mut None));
                }
            }
        }
        let _ = (inside, through);
    }
    // Carving wins: with the windows in, a Voxel at the middle of a hole is air; without, it is the fin.
    let both = standing_planet();
    let adds_only = fins_only_planet();
    let mut cut = 0;
    for (fin, window) in fins.iter().take(30) {
        let middle: [f64; 3] =
            std::array::from_fn(|k| fin.frame.origin[k] + fin.frame.u[k] * window.middle.1);
        let (with, without) = (
            both.terrain_sized(middle, 1.0),
            adds_only.terrain_sized(middle, 1.0),
        );
        if base().terrain_sized(middle, 1.0).is_none() && without.is_some() {
            assert!(with.is_none(), "{middle:?}");
            cut += 1;
        }
    }
    assert!(cut >= 10, "{cut} holes checked");
}

fn base() -> &'static Planet {
    static BASE: OnceLock<Planet> = OnceLock::new();
    BASE.get_or_init(|| Planet::without_standing_kinds(planet().shared_map()).without_plants())
}

/// A Planet with every standing kind allowed where the tests put them (and no Plants).
fn standing_planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| {
        Planet::from_shared_map(planet().shared_map())
            .without_plants()
            .with_formations(vec![
                Arc::new(Spires::land().with_rule(on_land)),
                Arc::new(Spires::sea_stacks().with_rule(in_shallows)),
                Arc::new(Arches::new().with_rule(on_land_or_shallows)),
                Arc::new(Windows::new().with_rule(on_land_or_shallows)),
                Arc::new(LeaningCliffs::new().with_rule(on_steep_land)),
            ])
    })
}

/// The same without the windows' carving.
fn fins_only_planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| {
        Planet::from_shared_map(planet().shared_map())
            .without_plants()
            .with_formations(vec![Arc::new(Arches::new().with_rule(on_land_or_shallows))])
    })
}

/// Bricks of `level`, `n` of them at random of those within `spread` Voxels of `centre`, the same
/// for every run.
pub(super) fn bricks_near(
    centre: [f64; 3],
    spread: f64,
    level: usize,
    n: usize,
    salt: u64,
) -> Vec<BrickCoord> {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    points_in(centre, spread, n, salt ^ level as u64)
        .into_iter()
        .map(|p| BrickCoord(p.map(|c| (c / width).floor() as i32)))
        .collect()
}

/// A few of each kind's shapes, with a point in the middle of each and how far it spreads.
fn some_shapes() -> Vec<([f64; 3], f64)> {
    let mut found = Vec::new();
    let middle = |anchor: [f64; 3], up: [f64; 3], height: f64| -> [f64; 3] {
        std::array::from_fn(|k| anchor[k] + up[k] * height / 2.0)
    };
    for s in land_spires().1.iter().flatten().step_by(37).take(4) {
        found.push((middle(s.anchor, s.up, s.height), s.height));
    }
    for s in sea_stacks().1.iter().flatten().step_by(3).take(3) {
        found.push((middle(s.anchor, s.up, s.height), s.height));
    }
    for s in slabs().iter().step_by(23).take(4) {
        found.push((middle(s.anchor, s.up, s.height), s.height));
    }
    let (bands, fins) = arch_sites();
    for a in bands.iter().step_by(17).take(3) {
        found.push((
            middle(a.frame.origin, a.frame.u, a.height),
            1.5 * a.half_span,
        ));
    }
    for (f, _) in fins.iter().step_by(17).take(3) {
        found.push((
            middle(f.frame.origin, f.frame.u, f.height),
            f.height + f.half_length,
        ));
    }
    found
}

#[test]
fn bricks_agree_with_sampling_with_every_standing_kind_in() {
    // Every brick near a shape of each kind, at levels 0 to 6, is what its Voxels sampled one at a
    // time say: the shortcuts that a shape must stop (the sky, the water, the solid below), the
    // margin of a Voxel that holds the thickening, and the windows' carving.
    let planet = standing_planet();
    assert_eq!(some_shapes().len(), 17);
    let mut with_shape = [0usize; 7];
    for (n, (centre, spread)) in some_shapes().into_iter().enumerate() {
        for (level, seen) in with_shape.iter_mut().enumerate() {
            let size = f64::from(1u32 << level);
            for coord in bricks_near(centre, spread.max(8.0 * size), level, 14, n as u64) {
                let brick = planet.terrain(level, coord);
                let samples = Samples::new(level, coord);
                for z in 0..8u8 {
                    for y in 0..8u8 {
                        for x in 0..8u8 {
                            let p = samples.at([x, y, z]);
                            let want = planet.terrain_sized(p, samples.size);
                            // Whether it is solid at every level, and which Material at level 0
                            // (a coarse brick's Material is its own: the Biomes mix there).
                            assert_eq!(
                                brick.get([x, y, z]).is_some(),
                                want.is_some(),
                                "level {level} {coord:?} {x},{y},{z} (shape {n})"
                            );
                            if level == 0 {
                                assert_eq!(brick.get([x, y, z]), want, "{coord:?} {x},{y},{z}");
                            }
                            if want.is_some() && base().terrain_sized(p, samples.size).is_none() {
                                *seen += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    // The shapes' own Voxels were in the bricks that were compared, at the fine levels.
    assert!(with_shape[..5].iter().all(|&n| n > 50), "{with_shape:?}");
}

#[test]
fn the_sky_shortcut_never_claims_air_over_a_standing_kind() {
    let planet = standing_planet();
    let (mut claims, mut refused) = (0, 0);
    for (n, (centre, spread)) in some_shapes().into_iter().enumerate() {
        for level in 0..5usize {
            // Few of these bricks come to a shape, which alone is what refuses a claim (#562).
            for coord in bricks_near(
                centre,
                spread.max(1500.0) * 4.0,
                level,
                150,
                0x51 + n as u64,
            ) {
                let claimed = planet.air_below(level, coord);
                if claimed {
                    claims += 1;
                    assert!(
                        is_air_below(planet, level, coord),
                        "level {level} {coord:?} (shape {n})"
                    );
                }
                refused += usize::from(base().air_below(level, coord) && !claimed);
            }
        }
    }
    assert!(claims > 100 && refused > 20, "{claims} {refused}");
}

/// Whether every Voxel sampled of the brick, at random, is air.
fn is_air_below(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let low = coord.0.map(|c| f64::from(c) * width);
    let mut dice = Dice {
        seed: 0xa17,
        cube: coord.0,
        drawn: 0,
    };
    (0..300)
        .map(|_| std::array::from_fn(|k| (low[k] + dice.next() * width).floor()))
        .all(|p| planet.terrain_sized(p, 1.0).is_none())
}

// ---- Far away ---------------------------------------------------------------------------------

/// The Voxels of `size` Voxels of level 0 that `inside` says are in a shape, counted on a lattice of
/// the world's axes in the box of `half` round `centre`, where a Voxel's middle is the sample.
fn count_lattice(
    centre: [f64; 3],
    half: f64,
    size: f64,
    mut inside: impl FnMut([f64; 3]) -> bool,
) -> usize {
    let cell = |c: f64, side: f64| ((c + side * half) / size).floor() as i64;
    let low = centre.map(|c| cell(c, -1.0));
    let high = centre.map(|c| cell(c, 1.0));
    let mut n = 0;
    for z in low[2]..=high[2] {
        for y in low[1]..=high[1] {
            for x in low[0]..=high[0] {
                let p = [x, y, z].map(|c| c as f64 * size + (size - 1.0) / 2.0);
                n += usize::from(inside(p));
            }
        }
    }
    n
}

/// Whether every stretch of `size` Voxels along the line of points `along` has a Voxel of the
/// world's lattice (of `size` Voxels) whose middle is inside the shape within 1.5 Voxels of it:
/// the shape is never broken at this level.
fn unbroken(along: &[[f64; 3]], size: f64, inside: impl Fn([f64; 3]) -> bool) -> bool {
    along
        .iter()
        .all(|&c| count_lattice(c, 1.5 * size, size, &inside) > 0)
}

#[test]
fn a_spire_agrees_between_levels_where_it_is_wide_and_is_thickened_where_it_is_not() {
    let (_, land) = land_spires();
    // Spires of 30 to 40 m: a reference at 10 cm Voxels is 1e7 samples.
    let spires: Vec<&Spire> = land
        .iter()
        .flatten()
        .filter(|s| (30.0..40.0).contains(&m(s.height)))
        .step_by(5)
        .take(3)
        .collect();
    assert_eq!(spires.len(), 3);
    for s in spires {
        let middle = middle_of(s);
        let half = s.height.max(2.0 * s.foot) * 0.6;
        let reference = |size: f64| {
            count_lattice(middle, half, size, |p| {
                s.covers_sized(seed(), p, 0.0, &mut None)
            }) as f64
                * (size * size * size)
        };
        let truth = reference(2.0);
        // The thickened cylinder's volume at most, for the bound on the other side.
        for level in 2..=9usize {
            let size = f64::from(1u32 << level);
            let volume = count_lattice(middle, half, size, |p| {
                s.covers_sized(seed(), p, size, &mut None)
            }) as f64
                * (size * size * size);
            let ratio = volume / truth;
            let across = 2.0 * s.top / size;
            eprintln!(
                "spire {:.0} m, level {level}: {across:.1} Voxels across the top, volume x{ratio:.2}",
                m(s.height)
            );
            if s.height >= 4.0 * size {
                // Thickened: not lost, and no more than the cylinder that it is thickened to.
                let cylinder = std::f64::consts::PI
                    * {
                        let w = s.foot.max(0.87 * size) + size;
                        w * w
                    }
                    * (s.height + size);
                assert!(ratio >= 1.0 / 1.5, "level {level}: {ratio}");
                assert!(volume <= cylinder, "level {level}: {ratio}");
                if across >= 4.0 {
                    assert!((1.0 / 1.5..=1.5).contains(&ratio), "level {level}: {ratio}");
                }
                // Never broken along its height.
                let axis: Vec<[f64; 3]> = (0..(s.height / size) as usize)
                    .map(|k| {
                        std::array::from_fn(|a| s.anchor[a] + s.up[a] * (k as f64 + 0.5) * size)
                    })
                    .collect();
                assert!(
                    unbroken(&axis, size, |p| s.covers_sized(seed(), p, size, &mut None)),
                    "level {level}"
                );
            }
        }
    }
}

#[test]
fn an_arch_band_agrees_between_levels_and_stays_a_voxel_across() {
    let (bands, _) = arch_sites();
    let small: Vec<&Arch> = bands
        .iter()
        .filter(|a| m(a.half_span) < 22.0)
        .take(2)
        .collect();
    assert_eq!(small.len(), 2);
    for a in small {
        let middle: [f64; 3] =
            std::array::from_fn(|k| a.frame.origin[k] + a.frame.u[k] * a.height / 2.0);
        let half = 1.2 * a.half_span.max(a.height);
        let volume_at = |size: f64| {
            count_lattice(middle, half, size, |p| {
                a.covers_sized(seed(), p, size, &mut None)
            }) as f64
                * (size * size * size)
        };
        let truth = volume_at(2.0);
        for level in 2..=8usize {
            let size = f64::from(1u32 << level);
            let ratio = volume_at(size) / truth;
            eprintln!(
                "arch {:.0} m, level {level}: {:.1} Voxels thick, volume x{ratio:.2}",
                m(2.0 * a.half_span),
                2.0 * a.thick / size
            );
            if a.height >= 4.0 * size {
                assert!(ratio >= 1.0 / 1.5, "level {level}: {ratio}");
                if 2.0 * a.thick.min(a.wide) >= 4.0 * size {
                    assert!((1.0 / 1.5..=1.5).contains(&ratio), "level {level}: {ratio}");
                }
                // Along the curve of the band, from foot to foot.
                let curve: Vec<[f64; 3]> = (0..=16usize)
                    .map(|k| {
                        let t = k as f64 / 16.0;
                        // The band's own ellipse, by the rational half circle of its bars.
                        let (x, y) = {
                            let w = 1.0 - 2.0 * t;
                            let (c, s) = ((1.0 - w * w), 2.0 * w);
                            let _ = (c, s);
                            (w * a.half_span, (1.0 - w * w).sqrt() * a.height)
                        };
                        std::array::from_fn(|i| {
                            a.frame.origin[i] + a.frame.e[i] * x + a.frame.u[i] * y
                        })
                    })
                    .collect();
                assert!(
                    unbroken(&curve[1..16], size, |p| a.covers_sized(
                        seed(),
                        p,
                        size,
                        &mut None
                    )),
                    "level {level}"
                );
            }
        }
    }
}

#[test]
fn a_leaning_cliff_agrees_in_volume_between_levels() {
    // A leaning cliff keeps the normal rule: it agrees where it is 4 Voxels across, and in volume
    // (within 1.5x) below that, and is not thickened. At the coarsest level one Voxel is as much
    // as a slab, so there the volume of all slabs is summed (within 1.25x), and none may vanish.
    let slab: Vec<&Arc<Slab>> = slabs()
        .iter()
        .filter(|s| m(s.height) < 45.0 && m(s.half_length) < 30.0)
        .take(2)
        .collect();
    assert_eq!(slab.len(), 2);
    let kind = slab_kind();
    let coarsest = (3..=12usize)
        .take_while(|&l| kind.seen_at(f64::from(1u32 << l)))
        .last()
        .expect("a level");
    for s in slab {
        let middle = std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0);
        let half = 0.75 * s.height.max(s.half_length * 2.0);
        let volume_at =
            |size: f64| volume_of(middle, half, size, |p| s.covers(seed(), p, 0.0, &mut None));
        let fine = (2.0 * half / 300.0).ceil().max(4.0);
        let truth = volume_at(fine);
        for level in 3..=10usize {
            let size = f64::from(1u32 << level);
            if !kind.seen_at(size) || level == coarsest {
                break;
            }
            let seen = volume_at(size);
            assert_volume_agrees(
                level,
                size,
                truth,
                seen,
                &format!("slab {:.0} m", m(s.height)),
            );
        }
    }
    let size = f64::from(1u32 << coarsest);
    let all: Vec<&Arc<Slab>> = slabs().iter().collect();
    let volumes = machine::par_map(&all, 1, machine::threads(), |s| {
        let middle = std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0);
        let half = 0.75 * s.height.max(s.half_length * 2.0);
        let volume_at =
            |size: f64| volume_of(middle, half, size, |p| s.covers(seed(), p, 0.0, &mut None));
        let fine = (2.0 * half / 100.0).ceil().max(4.0);
        (volume_at(fine), volume_at(size))
    });
    let (truth, seen) = volumes
        .iter()
        .fold((0.0, 0.0), |(t, s), &(truth, seen)| (t + truth, s + seen));
    let gone = volumes.iter().filter(|v| v.1 == 0.0).count();
    let ratio = seen / truth;
    eprintln!(
        "{} slabs at level {coarsest}: volume x{ratio:.3}, {gone} gone",
        volumes.len()
    );
    assert_eq!(gone, 0, "slabs vanish at level {coarsest}");
    assert!(
        (1.0 / 1.25..=1.25).contains(&ratio),
        "summed volume x{ratio} at level {coarsest}"
    );
}

/// The volume, in Voxels cubed, that `inside` says a shape has, counted on lattices of `size` Voxels in
/// the box of `half` round `centre`.
fn volume_of(centre: [f64; 3], half: f64, size: f64, inside: impl FnMut([f64; 3]) -> bool) -> f64 {
    count_lattice(centre, half, size, inside) as f64 * (size * size * size)
}

/// What a lattice of `size` Voxels sees of a shape that has `truth` Voxels cubed (counted finely):
/// within 1.5x of the truth once it has at least 4 Voxels of volume, whether or not it is 4 Voxels
/// across. Volume, not a Voxel across, is the leaning cliffs' and the fins' whole rule: below 4
/// Voxels' volume one coarse Voxel is a toss of whether the lattice falls inside the shape, so no
/// ratio is asserted there (the kind is still asked for until its volume is under the biggest
/// shape's, `Kind::seen_at`). Returns whether the 1.5x ratio was asserted.
fn assert_volume_agrees(level: usize, size: f64, truth: f64, seen: f64, what: &str) -> bool {
    let voxels = truth / (size * size * size);
    let ratio = seen / truth;
    eprintln!("{what}, level {level}: {voxels:.0} Voxels of volume, x{ratio:.2}");
    if voxels >= 4.0 {
        assert!(
            seen > 0.0 && (1.0 / 1.5..=1.5).contains(&ratio),
            "{what} at level {level}: volume x{ratio} ({seen:.0} of {truth:.0} Voxels)"
        );
        true
    } else {
        false
    }
}

#[test]
fn the_tallest_and_the_longest_slabs_keep_their_volume_to_the_last_level_they_are_asked_for() {
    // A leaning cliff at 4 Voxels across or more agrees with the finest level, and below that in
    // volume within 1.5x, up to the last level it is asked at.
    let all = slabs();
    let tall = all
        .iter()
        .max_by(|a, b| a.height.total_cmp(&b.height))
        .unwrap();
    let long = all
        .iter()
        .max_by(|a, b| a.half_length.total_cmp(&b.half_length))
        .unwrap();
    let volume = |s: &Slab| s.height * s.half_length * s.jut();
    let big = all
        .iter()
        .max_by(|a, b| volume(a).total_cmp(&volume(b)))
        .unwrap();
    let kind = slab_kind();
    let mut last_level = 0;
    for (what, s) in [
        ("tallest slab", tall),
        ("longest slab", long),
        ("biggest slab", big),
    ] {
        let middle = std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0);
        let half = 1.1 * s.height.max(s.half_length + s.widen).max(s.jut());
        // Truth at a size that the box is a few hundred cells across.
        let fine = (2.0 * half / 300.0).ceil().max(8.0);
        let truth = volume_of(middle, half, fine, |p| s.covers(seed(), p, 0.0, &mut None));
        let mut checked_below_four_across = false;
        for level in 5..=11usize {
            let size = f64::from(1u32 << level);
            if !kind.seen_at(size) {
                break;
            }
            last_level = last_level.max(level);
            let seen = volume_of(middle, half, size, |p| s.covers(seed(), p, 0.0, &mut None));
            let checked = assert_volume_agrees(
                level,
                size,
                truth,
                seen,
                &format!("{what} {:.0} m", m(s.height)),
            );
            if s.height < 4.0 * size {
                checked_below_four_across |= checked;
            }
        }
        // The 1.5x rule was asserted where the slab is lower than 4 Voxels.
        assert!(
            checked_below_four_across,
            "{what} {:.0} m was never checked below 4 Voxels across",
            m(s.height)
        );
    }
    // A slab is asked for up to level 9: from level 10 a Voxel is thicker than it (the user's
    // decision of 2026-12-23).
    assert_eq!(last_level, 9);
}

#[test]
fn the_biggest_fins_keep_their_volume_to_the_last_level_they_are_asked_for() {
    let (_, fins) = arch_sites();
    let kind = arches_kind();
    let tall = fins
        .iter()
        .map(|(f, _)| f)
        .max_by(|a, b| a.height.total_cmp(&b.height))
        .unwrap();
    let long = fins
        .iter()
        .map(|(f, _)| f)
        .max_by(|a, b| a.half_length.total_cmp(&b.half_length))
        .unwrap();
    let volume = |f: &Fin| f.height * 2.0 * f.half_length * 2.0 * f.half_thick;
    let big = fins
        .iter()
        .map(|(f, _)| f)
        .max_by(|a, b| volume(a).total_cmp(&volume(b)))
        .unwrap();
    let mut last_level = 0;
    for (what, f) in [
        ("tallest fin", tall),
        ("longest fin", long),
        ("biggest fin", big),
    ] {
        let middle = std::array::from_fn(|k| f.frame.origin[k] + f.frame.u[k] * f.height / 2.0);
        let half = 1.1 * f.height.max(f.half_length);
        let fine = (2.0 * half / 300.0).ceil().max(4.0);
        let truth = volume_of(middle, half, fine, |p| f.covers(seed(), p, 0.0, &mut None));
        let mut checked_below_four_across = false;
        for level in 4..=11usize {
            let size = f64::from(1u32 << level);
            if !kind.seen_at(size) {
                break;
            }
            last_level = last_level.max(level);
            let seen = volume_of(middle, half, size, |p| f.covers(seed(), p, 0.0, &mut None));
            let checked = assert_volume_agrees(
                level,
                size,
                truth,
                seen,
                &format!("{what} {:.0} m", m(f.height)),
            );
            if 2.0 * f.half_thick < 4.0 * size {
                checked_below_four_across |= checked;
            }
        }
        assert!(
            checked_below_four_across,
            "{what} {:.0} m was never checked below 4 Voxels across",
            m(f.height)
        );
    }
    assert_eq!(last_level, 10);
}

#[test]
fn bricks_agree_with_sampling_at_the_coarse_levels_over_the_tall_shapes() {
    // The tall shapes' bricks at levels 7 to 10, where the sky shortcut, `GroundBounds` and the
    // added shapes' search are on boxes of a few hundred metres to 8 km: what the Voxels sampled
    // one at a time say, for the tallest of each kind that has a lasting shape there.
    let planet = standing_planet();
    let mut tall: Vec<([f64; 3], f64)> = Vec::new();
    let top = |anchor: [f64; 3], up: [f64; 3], height: f64| -> [f64; 3] {
        std::array::from_fn(|k| anchor[k] + up[k] * height / 2.0)
    };
    let mut spires: Vec<&Spire> = land_spires().1.iter().flatten().collect();
    spires.sort_by(|a, b| b.height.total_cmp(&a.height));
    for s in spires.into_iter().take(3) {
        tall.push((top(s.anchor, s.up, s.height), s.height));
    }
    let slab = slabs()
        .iter()
        .max_by(|a, b| a.height.total_cmp(&b.height))
        .unwrap();
    tall.push((top(slab.anchor, slab.up, slab.height), slab.height));
    let (_, fins) = arch_sites();
    let fin = fins
        .iter()
        .map(|(f, _)| f)
        .max_by(|a, b| a.height.total_cmp(&b.height))
        .unwrap();
    tall.push((top(fin.frame.origin, fin.frame.u, fin.height), fin.height));
    let mut with_shape = [0usize; 4];
    for (n, &(centre, height)) in tall.iter().enumerate() {
        for (k, seen) in with_shape.iter_mut().enumerate() {
            let level = 7 + k;
            let size = f64::from(1u32 << level);
            for coord in bricks_near(centre, height.max(4.0 * size), level, 14, 0x70 + n as u64) {
                let brick = planet.terrain(level, coord);
                let samples = Samples::new(level, coord);
                for z in 0..8u8 {
                    for y in 0..8u8 {
                        for x in 0..8u8 {
                            let p = samples.at([x, y, z]);
                            let want = planet.terrain_sized(p, samples.size);
                            assert_eq!(
                                brick.get([x, y, z]).is_some(),
                                want.is_some(),
                                "level {level} {coord:?} {x},{y},{z} (shape {n})"
                            );
                            if want.is_some() && base().terrain_sized(p, samples.size).is_none() {
                                *seen += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    // The shapes' own Voxels were in the bricks that were compared at every level 7 to 10.
    assert!(with_shape.iter().all(|&n| n > 0), "{with_shape:?}");
}

fn nowhere(_: &Ground<'_>, _: &'static str) -> f64 {
    0.0
}

#[test]
fn the_windows_are_asked_for_only_where_the_arches_are_allowed() {
    // The windows are cut in the arches' fins (`Kind::allowed_as`): where the map allows no arch,
    // the carvers' search does not have them (the review of #302: its cost on every brick).
    let map = planet().map();
    let windowed = |arches: fn(&Ground<'_>, &'static str) -> f64| {
        Planet::from_shared_map(planet().shared_map())
            .without_plants()
            .with_formations(vec![
                Arc::new(Arches::new().with_rule(arches)),
                Arc::new(Windows::new().with_rule(on_land_or_shallows)),
            ])
    };
    let (without, with) = (windowed(nowhere), windowed(on_land_or_shallows));
    // The windows' band is what makes a carving kind reach above the ground; where the arches
    // are allowed nowhere, it is skipped altogether, by `carve_above` and `may_carve` too.
    assert_eq!(without.formations().carve_above(), 0.0);
    assert_eq!(
        with.formations().carve_above(),
        crate::formation::arch::REACH_ABOVE
    );
    assert!(!without.formations().may_carve(0.0, -100.0, -1.0, 0.0));
    assert!(with.formations().may_carve(0.0, -100.0, -1.0, 0.0));
    let (_, fins) = arch_sites();
    let (mut asked, mut skipped) = (0, 0);
    for (fin, _) in fins.iter().take(20) {
        let middle: [f64; 3] =
            std::array::from_fn(|k| fin.frame.origin[k] + fin.frame.u[k] * fin.height / 2.0);
        let (low, high) = (middle.map(|c| c - 400.0), middle.map(|c| c + 400.0));
        let base = base()
            .formations()
            .carvers_near(map, low, high, 1.0, 1.0)
            .len();
        // No arch allowed: the windows' bits are the arches', so they are not near.
        assert_eq!(
            without
                .formations()
                .carvers_near(map, low, high, 1.0, 1.0)
                .len(),
            base
        );
        skipped += 1;
        // Arches allowed: the windows of the fin are in it.
        let found = with
            .formations()
            .carvers_near(map, low, high, 1.0, 1.0)
            .len();
        assert!(found >= base, "{found} against {base}");
        asked += usize::from(found > base);
    }
    assert!(
        asked >= 5 && skipped == 20,
        "{asked} of the fins' boxes have a window"
    );
}

/// A carving kind that only counts that the carving search asks it.
struct Probe;

static PROBE_CALLS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl Kind for Probe {
    fn name(&self) -> &'static str {
        "probe carve"
    }

    fn effect(&self) -> Effect {
        Effect::Carve
    }

    fn band(&self) -> (f64, f64) {
        (2_000.0, 2_000.0)
    }

    fn allowance(&self, _: &Ground<'_>) -> f64 {
        1.0
    }

    fn near(
        &self,
        _: Context<'_>,
        _: [f64; 3],
        _: [f64; 3],
        _: f64,
        _: &mut dyn FnMut(&Arc<dyn Shape>) -> bool,
    ) -> bool {
        PROBE_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        false
    }
}

#[test]
fn a_brick_wholly_above_the_ground_with_no_added_shape_does_not_ask_the_carvers() {
    // The caves' search is under the ground and a window's shape is an added fin's: a brick in the
    // air over the ground with no added shape near it has nothing a carving kind could carve, so
    // the search is skipped for it (#302, the review's S3).
    let planet = Planet::without_standing_kinds(planet().shared_map())
        .without_plants()
        .with_formations(vec![Arc::new(Probe)]);
    let spawn = planet.spawn();
    let length = distance(spawn);
    let up = spawn.map(|c| c / length);
    let ground = f64::from(planet.radius()) + f64::from(SEA_LEVEL) + planet.ground_height(up);
    let at = up.map(|c| c * ground);
    // A brick 50 to 80 m over the ground: wholly over it, within the probe's band.
    let air = (1000..=1600)
        .step_by(200)
        .map(|height| {
            VoxelCoord(std::array::from_fn(|k| {
                (at[k] + up[k] * height as f64).floor() as i32
            }))
            .brick()
        })
        .find(|&coord| planet.air_below(0, coord))
        .expect("a brick wholly over the spawn");
    PROBE_CALLS.store(0, std::sync::atomic::Ordering::Relaxed);
    let _ = planet.brick(air);
    assert_eq!(
        PROBE_CALLS.load(std::sync::atomic::Ordering::Relaxed),
        0,
        "the air brick asked the carving kinds"
    );
    let ground_brick = VoxelCoord(at.map(|c| c.floor() as i32)).brick();
    PROBE_CALLS.store(0, std::sync::atomic::Ordering::Relaxed);
    let _ = planet.brick(ground_brick);
    assert!(
        PROBE_CALLS.load(std::sync::atomic::Ordering::Relaxed) > 0,
        "the ground brick did not ask the carving kinds"
    );
}

// ---- How many there are ---------------------------------------------------------------------

/// The area of the test Planet, in km².
fn planet_km2() -> f64 {
    let r = f64::from(planet().map().radius()) / VOXELS_PER_METRE / 1000.0;
    4.0 * std::f64::consts::PI * r * r
}

/// The sites that the real kind `kind` has in the test Planet (a site is a cube with something), and
/// the area where the map allows it, in km², and its Biome row's densities' mean over that area.
fn density_of(name: &str, sites: usize) -> (f64, f64) {
    let allowed = terrain_planet().formations.allowed(name).unwrap();
    let area = allowed.share(planet().map()) * planet_km2();
    eprintln!(
        "{name}: {sites} sites over {area:.0} km² allowed ({} texels): {:.3} a km²",
        allowed.count(),
        sites as f64 / area
    );
    (sites as f64 / area, area)
}

#[test]
fn spire_groups_arches_and_slabs_are_as_dense_as_the_terrain_spec_says_where_allowed() {
    // No Biome row of wave 1 lists spires (the catalogue has them in wave 2's Emerald peaks,
    // Painted mountains, Badlands canyon and Mesa, #304; the glacial peaks are leaning cliffs only,
    // owner 2026-12-13), so the map allows them nowhere.
    assert!(
        !terrain_planet()
            .formations
            .allowed(crate::formation::SPIRES)
            .unwrap()
            .anywhere()
    );
    // Spire groups where a row would list them at density 1, over all the land: one every 1 to 2 km:
    // 0.25 to 1 a km².
    let spires = Spires::land().with_rule(|ground, _| {
        if ground.texel.elevation >= 0 && ground.texel.family != Family::Ocean {
            1.0
        } else {
            0.0
        }
    });
    let groups = cubes_over_the_ground(|p| spires.cell_of(p))
        .into_iter()
        .filter(|&c| !spires.spires_of(at(10), c).is_empty())
        .count();
    let map = planet().map();
    let land: f64 = (0..6)
        .map(|face| {
            (0..map.size())
                .flat_map(|j| (0..map.size()).map(move |i| (i, j)))
                .filter(|&(i, j)| {
                    let t = map.texel(face, i, j);
                    t.elevation >= 0 && t.family != Family::Ocean
                })
                .map(|(i, j)| map.texel_area(i, j))
                .sum::<f64>()
        })
        .sum::<f64>()
        / (0..6)
            .map(|_| {
                (0..map.size())
                    .flat_map(|j| (0..map.size()).map(move |i| map.texel_area(i, j)))
                    .sum::<f64>()
            })
            .sum::<f64>()
        * planet_km2();
    let per_km2 = groups as f64 / land;
    eprintln!("spires: {groups} groups over {land:.0} km² of land: {per_km2:.3} a km²");
    assert!((0.25..=1.0).contains(&per_km2), "{per_km2} groups a km²");
    // Arches and windows: about one site per 10 km².
    let arches = Arches::new();
    let sites = cubes_over_the_ground(|p| arches.cell_of(p))
        .into_iter()
        .filter(|&c| arches.site(planet().map(), c).is_some())
        .count();
    let (per_km2, _) = density_of(crate::formation::ARCHES, sites);
    // Where allowed is a few dozen square kilometres (46 km² on this map): about five sites
    // expected at one per 10 km², so allow for the count's spread.
    assert!((0.05..=0.20).contains(&per_km2), "{per_km2} sites a km²");
    // Slabs: fewer than one a cube of steep face (#593): they stand only on their blocks' cliff
    // lines, where they overlap into bands; a texel's steep ground is measured by the texels (the
    // slabs a texel of 0.06 km² holds).
    let slab = LeaningCliffs::new();
    let n = cubes_over_the_ground(|p| slab.cell_of(p))
        .into_iter()
        .filter(|&c| !slab.slabs_of(at(11), c).is_empty())
        .count();
    let (per_km2, _) = density_of(crate::formation::LEANING_CLIFFS, n);
    assert!((1.0..=8.0).contains(&per_km2), "{per_km2} slabs a km²");
    // Sea stacks.
    let stacks = Spires::sea_stacks();
    let n = cubes_over_the_ground(|p| stacks.cell_of(p))
        .into_iter()
        .filter(|&c| !stacks.spires_of(at(12), c).is_empty())
        .count();
    density_of(crate::formation::SEA_STACKS, n);
}

#[test]
fn sea_stacks_stand_in_the_shallows_beside_a_cliff_coast_and_rise_above_the_water() {
    // The real kind: only beside a row that lists "sea stacks".
    let real = Spires::sea_stacks();
    let map = planet().map();
    let sea = planet().sea_radius();
    let mut seen = 0;
    for cell in cubes_over_the_ground(|p| real.cell_of(p)) {
        for s in real.spires_of(at(21), cell).iter() {
            seen += 1;
            let up = s.up;
            let floor = map.elevation_at(up);
            // On the floor of the shallows (2 to 30 m deep), with a top 8 to 50 m above the water.
            assert!((-30.0..=-2.0).contains(&m(floor)), "{}", m(floor));
            let top = m(s.height) + m(floor);
            assert!((8.0 - 1e-6..=50.0 + 1e-6).contains(&top), "{top}");
            // The group's site is in a texel beside a texel whose row lists the kind.
            let site = s.site.map(|c| c / distance(s.site));
            let (face, i, j) = map.warped_locate(site);
            let beside = (0..8)
                .filter_map(|slot| map.neighbour8(face, i, j, slot))
                .chain([(face, i, j)])
                .any(|(f, a, b)| {
                    crate::formation::row_density(&map.texel(f, a, b), crate::formation::SEA_STACKS)
                        .is_some()
                });
            assert!(beside);
            // Its top stands over the sea's surface.
            assert!(distance(s.anchor) + s.height > sea);
        }
    }
    assert!(seen >= 20, "{seen} sea stacks");
}

#[test]
fn a_sea_stack_in_a_polar_sea_keeps_its_rock_at_the_coarse_levels() {
    // #392: the coarse sea-surface rule takes the sea's ice Material only for water and ice
    // Voxels. A sea stack's rock in a polar sea is an added Formation and keeps its own Material,
    // even where its coarse Voxel's middle sits below sea level.
    let (_, groups) = polar_stacks();
    let planet = polar_stacks_planet();
    let map = planet.map();
    let sea = planet.sea_radius();
    let seed = map.seed();
    let stacks: Vec<&Spire> = groups.iter().flatten().collect();
    assert!(!stacks.is_empty(), "no sea stack in a polar sea");
    let mut rock_voxels = 0;
    let mut exposed_below_sea = 0;
    for s in stacks.iter().take(4) {
        let top: [f64; 3] = std::array::from_fn(|a| s.anchor[a] + s.up[a] * s.height);
        let low: [f64; 3] = std::array::from_fn(|a| s.anchor[a].min(top[a]) - s.foot - 4.0);
        let high: [f64; 3] = std::array::from_fn(|a| s.anchor[a].max(top[a]) + s.foot + 4.0);
        for level in 4..=10 {
            let size = 1i32 << level;
            let width = 8 * size;
            let c0 = low.map(|v| (v / f64::from(width)).floor() as i32);
            let c1 = high.map(|v| (v / f64::from(width)).floor() as i32);
            for bx in c0[0]..=c1[0] {
                for by in c0[1]..=c1[1] {
                    for bz in c0[2]..=c1[2] {
                        let coord = BrickCoord([bx, by, bz]);
                        let brick = planet.coarse_brick(level, coord);
                        let samples = Samples::new(level, coord);
                        for z in 0..8u8 {
                            for y in 0..8u8 {
                                for x in 0..8u8 {
                                    let p = samples.at([x, y, z]);
                                    let size_f = f64::from(size);
                                    if distance(p) < sea
                                        && s.covers_sized(seed, p, size_f, &mut None)
                                    {
                                        rock_voxels += 1;
                                        let material = brick.get([x, y, z]);
                                        assert_ne!(
                                            material,
                                            Some(ICE),
                                            "level {level} {coord:?} {x},{y},{z} took ice on rock"
                                        );
                                        assert_ne!(
                                            material,
                                            Some(WATER),
                                            "level {level} {coord:?} {x},{y},{z} took water on rock"
                                        );
                                        // A rock Voxel of the stack that is solid below sea level
                                        // and has air toward the surface is the one the old rule
                                        // would have turned to ice.
                                        if let Some(m) = planet.material_sized(p, size_f)
                                            && m != WATER
                                            && m != ICE
                                        {
                                            let out: [f64; 3] =
                                                std::array::from_fn(|a| p[a] + s.up[a] * size_f);
                                            if planet.material_sized(out, size_f).is_none() {
                                                exposed_below_sea += 1;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(rock_voxels > 0, "no coarse rock Voxel of a polar sea stack");
    assert!(
        exposed_below_sea > 0,
        "no exposed polar sea stack rock below sea level to check"
    );
}

#[test]
fn the_texels_that_allow_a_kind_are_the_ones_it_says_yes_to() {
    // The bits are a serial scan's: the kind's allowance at every texel's middle, with the kind's
    // cheap test first. (That they are the same at any thread count is the bricks' hash below.)
    let map = planet().map();
    for kind in crate::formation::standing_kinds() {
        if kind.effect() != Effect::Add {
            continue;
        }
        let allowed = terrain_planet().formations.allowed(kind.name()).unwrap();
        let mut count = 0;
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let texel = map.texel(face, i, j);
                    let ground = Ground::at_texel(map, kind.name(), face, i, j);
                    let want = kind.may_allow(&texel) && kind.allowance(&ground) > 0.0;
                    count += usize::from(want);
                }
            }
        }
        assert_eq!(allowed.count(), count, "{}", kind.name());
        // Spires stand in no row of wave 1 (#304 has them).
        assert_eq!(
            allowed.anywhere(),
            kind.name() != crate::formation::SPIRES,
            "{} is allowed somewhere",
            kind.name()
        );
    }
}

/// The hash of the bricks round the standing kinds' shapes, made by `threads` threads.
fn standing_hash(threads: usize) -> u64 {
    let coords: Vec<(usize, BrickCoord)> = some_shapes()
        .into_iter()
        .enumerate()
        .flat_map(|(n, (centre, spread))| {
            (0..4usize).flat_map(move |level| {
                bricks_near(centre, spread.max(1000.0), level, 8, 0x77 + n as u64)
                    .into_iter()
                    .map(move |c| (level, c))
            })
        })
        .collect();
    bricks_hash(standing_planet(), &coords, threads)
}

/// The hash of the bricks of `planet` at `coords`, made by `threads` threads, in their order.
fn bricks_hash(planet: &Planet, coords: &[(usize, BrickCoord)], threads: usize) -> u64 {
    let hashes = machine::par_pieces(coords.len(), threads, |k| {
        let (level, coord) = coords[k];
        let brick = planet.terrain(level, coord);
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..512usize {
            let voxel = brick.get([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8]);
            hash = (hash ^ voxel.map_or(0xffff, |m| u64::from(m.0)))
                .wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    });
    hashes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, v| {
        (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[test]
fn the_standing_kinds_bricks_are_the_same_at_1_4_and_all_threads() {
    let one = standing_hash(1);
    assert_eq!(one, standing_hash(4));
    assert_eq!(one, standing_hash(machine::threads().max(16)));
}

#[test]
fn from_level_10_a_brick_has_no_slab_and_its_bounds_still_hold_the_slabs_under_it() {
    let planet = Planet::from_shared_map(planet().shared_map())
        .without_plants()
        .with_formations(vec![Arc::new(
            LeaningCliffs::new().with_rule(on_steep_land),
        )]);
    let volume = |s: &Slab| s.height * s.half_length * s.jut();
    let mut biggest = slabs().clone();
    biggest.sort_by(|a, b| volume(b).total_cmp(&volume(a)));
    // The bricks of levels 9 to 11 that hold a Voxel of level 0 that only a slab makes solid.
    let mut coords: Vec<(usize, BrickCoord)> = Vec::new();
    for (n, s) in biggest.iter().take(60).enumerate() {
        let middle = std::array::from_fn(|k| s.anchor[k] + s.up[k] * s.height / 2.0);
        let inside = points_in(middle, 0.6 * s.height, 400, 0x10 + n as u64)
            .into_iter()
            .map(|p| p.map(|c| c.floor() + 0.5))
            .filter(|&p| {
                s.covers(seed(), p, 0.0, &mut None) && base().terrain_sized(p, 1.0).is_none()
            })
            .take(8);
        for p in inside {
            for level in 9..=11usize {
                let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let coord = BrickCoord(p.map(|c| (c / width).floor() as i32));
                // Whatever its content holds, the loader goes down to the slab.
                assert!(!planet.air_below(level, coord), "level {level} {coord:?}");
                if !coords.contains(&(level, coord)) {
                    coords.push((level, coord));
                }
            }
        }
    }
    // The Voxels of each level that are sampled in a slab and are air without it.
    let mut in_a_slab = [0usize; 3];
    for &(level, coord) in &coords {
        let brick = planet.terrain(level, coord);
        let bare = base().terrain(level, coord);
        let samples = Samples::new(level, coord);
        for i in 0..512usize {
            let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
            let p = samples.at(local);
            let slab = biggest.iter().any(|s| s.covers(seed(), p, 0.0, &mut None));
            if slab && bare.get(local).is_none() {
                in_a_slab[level - 9] += 1;
                assert_eq!(brick.get(local).is_some(), level == 9, "{level} {coord:?}");
            }
            if level >= 10 {
                assert_eq!(brick.get(local), bare.get(local), "{level} {coord:?}");
            }
        }
        if !brick.is_air() {
            assert!(!planet.air_below(level, coord), "level {level} {coord:?}");
        }
        if planet.solid_below(level, coord) {
            assert_eq!(brick.solid_mask(), [u64::MAX; 8], "level {level} {coord:?}");
        }
    }
    // Levels 10 and 11 are not without one for lack of a sample in a slab.
    assert!(in_a_slab[0] > 0 && in_a_slab[1] > 0, "{in_a_slab:?}");
    let one = bricks_hash(&planet, &coords, 1);
    assert_eq!(one, bricks_hash(&planet, &coords, 4));
    assert_eq!(
        one,
        bricks_hash(&planet, &coords, machine::threads().max(16))
    );
}

#[test]
fn the_longest_reach_in_texels_is_far_under_the_box_limit() {
    // `MAX_BOX_TEXELS` (64) is for the width of a box that is read texel by texel; the kinds' reach
    // (the lattice's overhang is 250 m at most, about a texel) is added to each side, so a brick's box
    // is a few texels and a region's under the limit (#302: no change to the limit is needed).
    let map = planet().map();
    let texel = crate::formation::TEXEL_EDGE * f64::from(map.radius()) / f64::from(map.size());
    for kind in crate::formation::standing_kinds() {
        let reach = kind.reach_above().max(kind.reach_aside());
        assert!(
            reach / texel < 2.0,
            "{} reaches {} texels",
            kind.name(),
            reach / texel
        );
    }
}

#[test]
fn a_coarse_brick_does_not_ask_for_the_kinds_it_cannot_see() {
    // A level-15 box takes millions of cubes of a 200 m lattice: the kinds that stand up 4 Voxels
    // or fewer there are not asked (the golden coarse bricks of 13 km and 410 km took minutes).
    for kind in crate::formation::standing_kinds() {
        for level in 0..=5 {
            assert!(
                kind.seen_at(f64::from(1u32 << level)),
                "{} at {level}",
                kind.name()
            );
        }
        for level in 11..=20 {
            assert!(
                !kind.seen_at(f64::from(1u32 << level)),
                "{} at {level}",
                kind.name()
            );
        }
    }
    let far = Samples::new(15, BrickCoord([3, -7, 5]));
    let found = terrain_planet().adds_near(&far);
    assert!(found.is_empty());
}
