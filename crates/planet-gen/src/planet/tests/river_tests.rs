//! Rivers and lakes in the Planet (#292): the bounds that the shortcuts of `terrain` rest on hold
//! over bricks near them, at every level; a coarse brick's solidity is the untinted rule's, and
//! the tint (#266) only changes the Material; and the bricks are the same whatever the threads.

use super::*;
use crate::world_map::{NO_LAKE, NO_RECEIVER};
use brick_store::VOXELS_PER_METRE as VPM;

/// Bricks of level `level` near the river and lake texels of the test Planet's map, chosen by a
/// hash: the same ones every run. Each is over a place within a few bricks of a river or a lake,
/// at the ground, above it or under it.
pub(super) fn bricks_near_water(level: usize, count: usize, salt: i32) -> Vec<BrickCoord> {
    bricks_near_water_of(None, level, count, salt)
}

/// Which water of the map a brick is near.
#[derive(Clone, Copy, Debug)]
pub(super) enum Water {
    Lake,
    River,
}

/// [`bricks_near_water`] for the lakes alone or the rivers alone (`None`: both).
pub(super) fn bricks_near_water_of(
    kind: Option<Water>,
    level: usize,
    count: usize,
    salt: i32,
) -> Vec<BrickCoord> {
    let map = planet().map();
    let mut texels = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                let lake = t.lake != NO_LAKE;
                let river = t.drainage >= 112 && t.receiver != NO_RECEIVER;
                if match kind {
                    None => lake || river,
                    Some(Water::Lake) => lake,
                    Some(Water::River) => river && !lake,
                } {
                    texels.push((f, i, j));
                }
            }
        }
    }
    assert!(texels.len() > 50, "{} texels with water", texels.len());
    let size = f64::from(BRICK_SIZE << level);
    (0..count as i32)
        .map(|k| {
            let h = |n: i32| crate::hash(SEED ^ 0x292, [k, n, salt]);
            let (f, i, j) = texels[h(0) as usize % texels.len()];
            // Up to half a texel off the middle, so that the brick is at the bank and across.
            let spread = std::f64::consts::FRAC_PI_2 / f64::from(map.size()) * 0.5;
            let middle = map.texel_direction(f, i, j);
            let shifted: [f64; 3] = std::array::from_fn(|a| {
                middle[a] + ((h(1 + a as i32) % 2001) as f64 / 1000.0 - 1.0) * spread
            });
            let d = shifted.map(|c| c / distance(shifted));
            let height = planet().ground_height(d) + ((h(5) % 9) as f64 - 4.0) * size;
            ancestor_of(along(d, planet().sea_radius() + height).brick(), level)
        })
        .collect()
}

fn ancestor_of(coord: BrickCoord, levels: usize) -> BrickCoord {
    (0..levels).fold(coord, |c, _| c.parent())
}

/// The bounds that `terrain` is given for the brick, and the rivers it found for it.
fn bounds_and_near(samples: &Samples) -> ((f64, f64, f64), Option<Rc<Near>>) {
    let corners: [[f64; 3]; 8] =
        std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
    let near = Near::build(
        planet().map(),
        &samples.corners_with_neighbours(),
        samples.size,
    )
    .map(Rc::new);
    let b = planet().ground_range_water(&corners, samples.size, near.as_deref());
    ((b.low, b.high, b.water), near)
}

/// The ground and the water at every Voxel of a brick are within the bounds it is given, over
/// bricks near rivers and lakes at levels 0 to 8: the channel's depth is in the Relief bound, the
/// water's height in its own, and the thickened gorge of a coarse level in the same one.
#[test]
fn the_bounds_over_bricks_near_rivers_and_lakes_hold_at_every_level() {
    let (mut with_river, mut wet, mut cut) = (0, 0, 0);
    for level in 0..=8usize {
        for coord in bricks_near_water(level, 60, level as i32) {
            let samples = Samples::new(level, coord);
            let ((low, high, river_water), near) = bounds_and_near(&samples);
            let mut cache = detail::Cache::for_brick(samples.size).with_near(near.clone());
            with_river += usize::from(near.is_some());
            for k in 0..512usize {
                let local = [k & 7, k >> 3 & 7, k >> 6 & 7].map(|v| v as u8);
                let point = samples.at(local);
                let fields = planet().map().fields_at(point);
                let relief =
                    planet().relief_at(point, distance(point), fields, samples.size, &mut cache);
                let h = fields.elevation + relief.offset;
                assert!(
                    low - 1e-6 <= h && h <= high + 1e-6,
                    "level {level} {coord:?} {local:?}: {h} not in {low}..{high}"
                );
                if near.is_some() {
                    if relief.water > f64::NEG_INFINITY {
                        wet += 1;
                        assert!(
                            relief.water <= river_water + 1e-6,
                            "level {level} {coord:?}: water {} over {river_water}",
                            relief.water
                        );
                    }
                    cut += usize::from(relief.offset < -1.0);
                }
            }
        }
    }
    assert!(
        with_river > 100 && wet > 100 && cut > 100,
        "{with_river} {wet} {cut}"
    );
}

/// A coarse brick near a river is solid where the untinted rule says, Voxel by Voxel: the tint
/// takes the Material of a Voxel the river crosses, never its shape (ADR 0002).
#[test]
fn the_tint_of_a_river_changes_the_material_of_a_coarse_voxel_and_not_its_solidity() {
    let (mut tinted, mut solid) = (0, 0);
    for level in 1..=8usize {
        for coord in bricks_near_water(level, 40, 100 + level as i32) {
            let samples = Samples::new(level, coord);
            let (_, near) = bounds_and_near(&samples);
            let brick = planet().evaluate_without_tubes(&samples);
            let mut cache = detail::Cache::for_brick(samples.size).with_near(near);
            for k in 0..512usize {
                let local = [k & 7, k >> 3 & 7, k >> 6 & 7].map(|v| v as u8);
                let point = samples.at(local);
                let untinted = planet().ground_at(point, samples.size, &mut cache);
                assert_eq!(
                    brick.get(local).is_some(),
                    untinted.is_some(),
                    "level {level} {coord:?} {local:?}"
                );
                solid += usize::from(untinted.is_some());
                tinted += usize::from(brick.get(local) == Some(WATER) && untinted != Some(WATER));
            }
        }
    }
    assert!(solid > 1000 && tinted > 0, "{solid} solid, {tinted} tinted");
}

/// Bricks near rivers and lakes agree with their Voxels, whichever shortcut decided them.
#[test]
fn bricks_by_rivers_and_lakes_are_what_their_voxels_are() {
    let mut mixed = 0;
    for coord in bricks_near_water(0, 120, 200) {
        assert_brick_is_its_voxels(planet(), coord);
        mixed += usize::from(!planet().brick(coord).is_uniform());
    }
    assert!(mixed > 10, "{mixed}");
}

/// The bricks near rivers and lakes are the same at 1, 4 and all threads, level by level.
#[test]
fn the_bricks_by_rivers_and_lakes_are_the_same_at_1_4_and_all_threads() {
    let hashes = |threads: usize| -> Vec<u64> {
        let mut all = Vec::new();
        for level in [0usize, 2, 5] {
            let coords = bricks_near_water(level, 80, 300 + level as i32);
            all.extend(machine::par_map(&coords, 4, threads, |&coord| {
                planet().generate(level, coord).content_hash()
            }));
        }
        all
    };
    let alone = hashes(1);
    assert!(alone.iter().any(|&h| h != alone[0]));
    for threads in machine::thread_counts([4, machine::threads()]) {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}

/// The ground's height in Voxels above sea level and the water's surface at the unit direction
/// `dir` on `planet`, detail and all, for Voxels `size` apart.
fn ground_and_water(
    planet: &Planet,
    dir: [f64; 3],
    size: f64,
    cache: &mut detail::Cache,
) -> (f64, f64) {
    let point = dir.map(|c| c * planet.sea_radius());
    let fields = planet.map().fields_at_sized(point, size, &mut cache.warp);
    let relief = planet.relief_at(point, distance(point), fields, size, cache);
    (fields.elevation + relief.offset, relief.water)
}

/// Walks a profile from `from` along `side` (unit directions), `reach` steps either way of a
/// quarter of a metre, over the ground with the detail on, and counts what a cliff is: a slope
/// over a 2 m window of more than 5 m a metre, a single quarter-metre step of more than 2 m
/// (the old slope-8 limit), and a wall of water, where water ends against ground lower than its
/// surface by more than 4 m, or by more than half a metre at a lake's shore or a channel junction
/// (#334). No fall is excused; a fall's water must step down with the ground, not stand up.
/// Returns the worst of these and its place.
#[derive(Default)]
struct Walk {
    profiles: usize,
    cliffs: usize,
    steps: usize,
    walls: usize,
    deep: usize,
    worst: (f64, String),
}

impl Walk {
    fn add(&mut self, other: Walk) {
        self.profiles += other.profiles;
        self.cliffs += other.cliffs;
        self.steps += other.steps;
        self.walls += other.walls;
        self.deep += other.deep;
        if other.worst.0 > self.worst.0 {
            self.worst = other.worst;
        }
    }
}

/// The steepest slope, rise over a 2 m window, that the ground across a river may have (#334).
const CLIFF_SLOPE: f64 = 5.0;

fn walk(
    planet: &Planet,
    walk: &mut Walk,
    from: [f64; 3],
    side: [f64; 3],
    reach: i32,
    lakes: bool,
    name: &str,
) {
    let metres = f64::from(planet.map().radius()) / VPM;
    let step = 0.25 / metres;
    let mut cache = detail::Cache::default();
    // The ground a quarter of a metre apart, for the 2 m window.
    let mut past = [0.0_f64; 8];
    let mut last: Option<(f64, f64, bool, bool, bool)> = None;
    walk.profiles += 1;
    for (seen, m) in (-reach * 4..=reach * 4).enumerate() {
        // One cache for the whole walk: what a cache that is not a brick's holds is made for the
        // texel's corners and is made again when the walk leaves the points it covers.
        let q: [f64; 3] = std::array::from_fn(|a| from[a] + side[a] * f64::from(m) * step);
        let d = q.map(|c| c / distance(q));
        let (g, w) = ground_and_water(planet, d, 1.0, &mut cache);
        // The rivers and lakes here, for the rules of junctions, lakes and falls: ground that the
        // tiles give (#562) asks for none.
        cache.near_rc(planet.map(), d.map(|c| c * planet.sea_radius()), 1.0);
        let lake_now = cache.current_near().is_some_and(|near| near.at_a_lake(d));
        let junction = !lake_now
            && cache
                .current_near()
                .is_some_and(|near| near.near_two_channels(d));
        let slot = seen % past.len();
        if seen >= past.len() {
            let old_g = past[slot];
            let slope = (g - old_g).abs() / (2.0 * VPM);
            if slope > CLIFF_SLOPE {
                walk.cliffs += 1;
                if slope > walk.worst.0 {
                    walk.worst = (slope, format!("{name} at {} m", f64::from(m) * 0.25));
                }
            }
        }
        past[slot] = g;
        let by_fall = cache.current_near().is_some_and(|near| near.by_a_fall(d));
        if let Some((lg, lw, llake, ljunction, lfall)) = last {
            // The old check in a quarter of a metre: a step over 2 m (a slope of 8) is a cliff.
            let jump = (g - lg).abs() / VPM;
            if jump > 2.0 {
                walk.steps += 1;
                if jump > walk.worst.0 {
                    walk.worst = (jump, format!("{name} at {} m", f64::from(m) * 0.25));
                }
            }
            // At a fall the water surface steps down with the ground: the higher water does not
            // stand up over the lower channel (#389).
            // A ground that moves by under 10 cm is level: the shared warp (#417) puts a fall's
            // channel on ground that is flat to a centimetre or two, and no fall is to stand up
            // over ground that really drops.
            let ground_moved = if (g - lg).abs() < 0.1 * VPM {
                0.0
            } else {
                g - lg
            };
            if by_fall && w.is_finite() && lw.is_finite() && (w - lw).abs() > 0.5 * VPM {
                assert!(
                    (w - lw) * ground_moved >= -1e-6,
                    "fall water steps against the ground: {name} at {} m ({:.2}->{:.2} m, ground {:.2}->{:.2})",
                    f64::from(m) * 0.25,
                    lw / VPM,
                    w / VPM,
                    lg / VPM,
                    g / VPM
                );
            }
            // The water ends against a bank: the ground where it stops is not far under it, above
            // the sea, which fills what is under it. At a channel junction its surface is capped
            // at half a metre (#334); elsewhere a ledge is 4 m at most.
            let ledge: f64 = if lakes || lake_now || llake || junction || ljunction {
                0.5
            } else {
                4.0
            };
            // The ground that the wall is measured from is the higher of the two samples (the
            // wet one's and the dry one's): on a bank steeper than 1 (over a quarter of a metre
            // the ground rises more than that) the dry sample is lower by the bank's own drop,
            // which the cliff checks above bound (a slope of at most 5), and not water.
            let bank = g.max(lg);
            for (a, b, own_ground, fall) in [(lw, w, lg, lfall), (w, lw, g, by_fall)] {
                let wall = (a - bank.max(0.0)) / VPM;
                // A fall's curtain is a sheet `CURTAIN` Voxels deep that follows the face down
                // to the lower water; its side over a steep face is the sheet's edge, not a
                // wall of water standing over the ground below.
                let sheet = fall && a - own_ground <= rivers::CURTAIN + 1e-6;
                if a > 0.0 && b == f64::NEG_INFINITY && wall > ledge && !sheet {
                    walk.walls += 1;
                    if wall > walk.worst.0 {
                        walk.worst = (
                            wall,
                            format!("water wall {name} at {} m", f64::from(m) * 0.25),
                        );
                    }
                }
            }
        }
        // A river's water is no deeper than its channel (a lake's is its basin's).
        if !lakes && !lake_now && w > f64::NEG_INFINITY && (w - g) / VPM > 13.0 {
            walk.deep += 1;
        }
        last = Some((g, w, lake_now, junction, by_fall));
    }
}

/// Profiles across the rivers, a quarter of a metre apart over the whole reach of a channel and
/// beyond, with the detail on: no cliff (a slope over a 2 m window of at most 5 and no quarter-
/// metre step over 2 m, no fall excused), no wall of water (4 m at most, half a metre at a
/// junction), at a fall the water steps down with the ground and never stands up over the lower
/// channel, and no river deeper than its channel.
///
/// The beds of a Province may stand as cliffs beside a river (#418, your decision of 2026-12-25),
/// so the ground's cliffs are looked for on the same ground without the beds' steps, where every
/// one is the rivers' own; the water is held to its rules on both.
#[test]
fn the_ground_and_the_water_have_no_cliff_across_the_whole_reach_of_a_river() {
    let reach = rivers::REACH as i32 + 60;
    let mut texels = Vec::new();
    for f in 0..6 {
        for j in 0..planet().map().size() {
            for i in 0..planet().map().size() {
                let t = planet().map().texel(f, i, j);
                let threshold = planet().map().river_threshold();
                if t.drainage >= threshold && t.receiver != NO_RECEIVER && t.lake == NO_LAKE {
                    texels.push((f, i, j));
                }
            }
        }
    }
    // The places the review found cliffs at, among every seventh river texel.
    let places = [(1, 78, 233), (2, 189, 114)];
    let places: Vec<_> = places
        .into_iter()
        .chain(texels.into_iter().step_by(7))
        .collect();
    let plain = planet().clone().with_strata_scale(0.0);
    let walked = machine::par_map(&places, 1, machine::threads(), |&(f, i, j)| {
        let mut found = [Walk::default(), Walk::default()];
        let here = planet().map().texel_direction(f, i, j);
        let Some(near) = Near::build(planet().map(), &[here], 1.0) else {
            return found;
        };
        let lakes = near.has_lakes();
        for (n, (p, side)) in near.probes().into_iter().enumerate() {
            let name = format!("{f} {i} {j} probe {n}");
            for (planet, found) in [&plain, planet()].into_iter().zip(&mut found) {
                walk(planet, found, p, side, reach, lakes, &name);
            }
        }
        found
    });
    let (mut w, mut stepped) = (Walk::default(), Walk::default());
    for [a, b] in walked {
        w.add(a);
        stepped.add(b);
    }
    for (name, w) in [("without the beds", &w), ("with the beds", &stepped)] {
        eprintln!(
            "{name}: {} profiles: {} cliffs, {} steps, {} walls, {} deep, worst {:?}",
            w.profiles, w.cliffs, w.steps, w.walls, w.deep, w.worst
        );
    }
    assert_eq!(
        (stepped.walls, stepped.deep),
        (0, 0),
        "with the beds, worst {:?}",
        stepped.worst
    );
    assert!(w.profiles > 100, "{} profiles", w.profiles);
    assert_eq!(
        (w.cliffs, w.steps, w.walls, w.deep),
        (0, 0, 0, 0),
        "worst {:?}",
        w.worst
    );
}

/// Profiles across the lakes' shores, from the middle of a lake texel out past its reach: no
/// cliff, and the water stops against a bank, not a wall.
#[test]
fn the_water_of_a_lake_ends_against_a_bank_and_not_a_wall() {
    let reach = (1.25 * 245.0) as i32 + 260;
    let mut texels = Vec::new();
    for f in 0..6 {
        for j in 0..planet().map().size() {
            for i in 0..planet().map().size() {
                if planet().map().texel(f, i, j).lake != NO_LAKE {
                    texels.push((f, i, j));
                }
            }
        }
    }
    let mut w = Walk {
        profiles: 0,
        cliffs: 0,
        steps: 0,
        walls: 0,
        deep: 0,
        worst: (0.0, String::new()),
    };
    for (f, i, j) in texels.into_iter().step_by(3) {
        let here = planet().map().texel_direction(f, i, j);
        // Across, and along, the texel: eight ways out of it.
        let (up, _) = tangents(here);
        let side = up;
        walk(
            planet(),
            &mut w,
            here,
            side,
            reach,
            true,
            &format!("lake {f} {i} {j}"),
        );
    }
    eprintln!(
        "{} profiles: {} cliffs, {} steps, {} walls, worst {:?}",
        w.profiles, w.cliffs, w.steps, w.walls, w.worst
    );
    assert!(w.profiles > 30, "{} profiles", w.profiles);
    assert_eq!(
        (w.cliffs, w.steps, w.walls),
        (0, 0, 0),
        "worst {:?}",
        w.worst
    );
}

/// A river's bricks are decided by the bounds, as far as the bricks around a place with none are,
/// and not worked out Voxel by Voxel (#292): the bounds of each channel are over the brick's own
/// distance from it and place along it, and the floor in the channel, the banks' pull and the
/// levees' lips are what it can do there. A ring of bricks about a big river had better than half
/// of them evaluated when the bounds were those of everything the scan found, at about 28 times
/// the cost of a brick with none near.
#[test]
fn the_bricks_around_a_river_are_decided_by_bounds_and_not_worked_out() {
    let map = planet().map();
    let mut rivers = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(f, i, j);
                if t.drainage >= 160 && t.receiver != NO_RECEIVER && t.lake == NO_LAKE {
                    rivers.push((f, i, j));
                }
            }
        }
    }
    assert!(rivers.len() > 20, "{}", rivers.len());
    let (mut made, mut evaluated) = (0, 0);
    for &(f, i, j) in rivers.iter().step_by(rivers.len() / 6) {
        let up = map.texel_direction(f, i, j);
        let length = up.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = map.warp().inverse_direction(up.map(|c| c / length), 1.0);
        let at = up.map(|c| c * (planet().sea_radius() + planet().ground_height(up)));
        let before = EVALUATED.with(|made| made.get());
        let coords = planet().crust_coords(at, 160);
        for &coord in &coords {
            std::hint::black_box(planet().brick(coord));
        }
        made += coords.len();
        evaluated += EVALUATED.with(|made| made.get()) - before;
    }
    let share = evaluated as f64 / made as f64;
    println!("{evaluated} of {made} bricks worked out: {share:.3}");
    assert!(made > 20_000, "{made}");
    assert!(
        share < 0.2,
        "{evaluated} of {made} bricks worked out: {share:.3}"
    );
}

/// A brick under the ground by a river that the bounds on the ground and the fill's columns call
/// one stratum, with no Voxel worked out, is the brick that its Voxels make (#562). The test of
/// the shortcuts starts at level 1, so level 0 is asked here.
#[test]
fn a_brick_of_one_stratum_under_a_river_is_what_its_voxels_make() {
    let planet = planet();
    for level in 0..=4 {
        let size = f64::from(1u32 << level);
        let mut proven = 0;
        for near in bricks_near_water_of(Some(Water::River), level, 60, 562) {
            for under in [3.0, 6.0, 12.0, 24.0, 40.0] {
                let at = Samples::new(level, near).at([4, 4, 4]);
                let radius = at.iter().map(|c| c * c).sum::<f64>().sqrt();
                let deeper = at.map(|c| c * (radius - under * VPM) / radius);
                let coord = BrickCoord(deeper.map(|c| (c / (size * 8.0)).floor() as i32));
                let region = crate::planet::plain::Region::holding(level as u8, coord);
                if planet.plain(region).is_ok() {
                    continue;
                }
                let before = EVALUATED.with(|made| made.get());
                let brick = planet.terrain(level, coord);
                if EVALUATED.with(|made| made.get()) != before {
                    continue;
                }
                assert_eq!(
                    brick,
                    planet.evaluate(&Samples::new(level, coord)),
                    "level {level} {coord:?}"
                );
                let trivial = [Brick::AIR, Brick::solid(DEEP_ROCK), Brick::solid(WATER)];
                proven += usize::from(!trivial.contains(&brick));
            }
        }
        println!("level {level}: {proven} bricks of one stratum");
        assert!(proven > 5, "level {level}: {proven}");
    }
}

/// No bed under a lake's water has air beside it over the ground: with the bed a fraction of a
/// Voxel under the surface, the tilted grid left dry gravel steps in the water, a zigzag (#621).
#[test]
fn a_bed_under_a_lakes_water_has_no_air_beside_it() {
    let (planet, map) = (planet(), planet().map());
    let sea = planet.sea_radius();
    let relief = |point: [f64; 3], cache: &mut detail::Cache| {
        let fields = map.fields_at(point);
        let r = planet.relief_at(point, distance(point), fields, 1.0, cache);
        (fields.elevation + r.offset, r.water)
    };
    let mut lakes = Vec::new();
    for f in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                if map.texel(f, i, j).lake != NO_LAKE {
                    lakes.push((f, i, j));
                }
            }
        }
    }
    let (mut shallows, mut bed) = (0, 0);
    for (f, i, j) in lakes.into_iter().step_by(3) {
        // Out from the lake texel's middle to where its water gets shallow.
        let here = map.texel_direction(f, i, j);
        let (side, _) = tangents(here);
        let mut cache = detail::Cache::for_brick(1.0);
        let Some(shore) = (0..400).find_map(|k| {
            let out: [f64; 3] =
                std::array::from_fn(|a| here[a] * sea + side[a] * f64::from(k) * 2.0);
            let d = out.map(|c| c / distance(out));
            let ground = relief(d.map(|c| c * sea), &mut cache).0;
            let point = d.map(|c| c * (sea + ground));
            let (ground, water) = relief(point, &mut cache);
            (water.is_finite() && water - ground < 2.0).then_some(point)
        }) else {
            continue;
        };
        shallows += 1;
        let middle = shore.map(|c| c.floor() as i32);
        for k in 0..729 {
            let v = [k % 9, k / 9 % 9, k / 81].map(|n| n - 4);
            let at: [i32; 3] = std::array::from_fn(|a| middle[a] + v[a]);
            let point = at.map(f64::from);
            let (ground, water) = relief(point, &mut cache);
            let ground_voxel =
                water.is_finite() && planet.voxel(VoxelCoord(at)).is_some_and(|m| m != WATER);
            if !ground_voxel || distance(point) > sea + ground {
                continue;
            }
            bed += 1;
            for (axis, step) in (0..3).flat_map(|a| [(a, -1), (a, 1)]) {
                let mut next = at;
                next[axis] += step;
                let beside = next.map(f64::from);
                // Air under the ground is a cave's.
                let open = distance(beside) > sea + relief(beside, &mut cache).0;
                assert!(
                    !open || planet.voxel(VoxelCoord(next)).is_some(),
                    "lake {f} {i} {j}: the bed at {at:?} has air at {next:?}"
                );
            }
        }
    }
    assert!(
        shallows > 10 && bed > 500,
        "{shallows} shallows, {bed} of bed"
    );
}
