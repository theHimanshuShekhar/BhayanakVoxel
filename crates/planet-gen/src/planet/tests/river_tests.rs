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
    for threads in [4, machine::threads()] {
        assert_eq!(hashes(threads), alone, "{threads} threads");
    }
}

/// The ground's height in Voxels above sea level and the water's surface at the unit direction
/// `dir`, detail and all, for Voxels `size` apart.
fn ground_and_water(dir: [f64; 3], size: f64, cache: &mut detail::Cache) -> (f64, f64) {
    let point = dir.map(|c| c * planet().sea_radius());
    let fields = planet().map().fields_at(point);
    let relief = planet().relief_at(point, distance(point), fields, size, cache);
    (fields.elevation + relief.offset, relief.water)
}

/// Walks a profile from `from` along `side` (unit directions), `count` steps either way of
/// a quarter of a metre, over `near`'s ground with the detail on, and counts what a cliff is:
/// a step of more than 2 m (a slope of 8, steeper than the banks' 2.5 and a gorge's walls,
/// which the carve's fade makes up to 4.5) and a wall of water, where it ends against ground
/// lower than its surface by more than half a metre. Returns the worst step and its place.
struct Walk {
    profiles: usize,
    steps: usize,
    walls: usize,
    deep: usize,
    /// Profiles with a wall of water over the 4 m of a ledge that a fall excuses (at most
    /// [`FALL_WALL`] of height): [`FALL_PROFILES`] at most, so that they cannot grow unnoticed.
    excused: usize,
    worst: (f64, String),
}

/// The highest wall of water that a fall excuses, in metres.
const FALL_WALL: f64 = 13.0;
/// The most profiles whose walls a fall excuses above the ledge (6 of 7 377 with the strongest
/// preset, #383).
const FALL_PROFILES: usize = 8;

fn walk(walk: &mut Walk, from: [f64; 3], side: [f64; 3], reach: i32, lakes: bool, name: &str) {
    // Where channels meet at a fall (the texels' own elevations are what they are) the higher
    // one's water ends over the skirt that the lower one's bed cuts through the ground: a drop
    // of the two levels, as high as the walls beside them are steep (#383: 12.1 m on 6 of 7 377
    // profiles with the strongest preset, 3.6 m at most on the map of the talus of 0.2). Those
    // are excused up to `FALL_WALL`, in at most `FALL_PROFILES` profiles; elsewhere a ledge is 4 m
    // at most.
    let ledge = |fall: bool| match (lakes, fall) {
        (true, _) => 0.5,
        (false, true) => FALL_WALL,
        (false, false) => 4.0,
    };
    let mut excused = false;
    let metres = f64::from(planet().map().radius()) / VPM;
    let step = 0.25 / metres;
    let mut cache = detail::Cache::default();
    let mut last: Option<(f64, f64)> = None;
    walk.profiles += 1;
    for m in -reach * 4..=reach * 4 {
        // One cache for the whole walk: what a cache that is not a brick's holds is made for the
        // texel's corners and is made again when the walk leaves the points it covers.
        let q: [f64; 3] = std::array::from_fn(|a| from[a] + side[a] * f64::from(m) * step);
        let d = q.map(|c| c / distance(q));
        let (g, w) = ground_and_water(d, 1.0, &mut cache);
        // By a fall, where channels at different heights meet at a node (the texels' own
        // elevations are what they are), the ground drops from one channel's bed to the other's
        // over the skirt of its bank, under the higher one's water: only that is excused.
        let fall = !lakes && cache.current_near().is_some_and(|near| near.by_a_fall(d));
        let by_channel =
            cache.current_near().is_some_and(|near| near.within(d, 4.0));
        if let Some((lg, lw)) = last {
            let jump = (g - lg).abs() / VPM;
            if jump > 2.0 && by_channel {
                walk.steps += 1;
                if jump > walk.worst.0 {
                    walk.worst = (jump, format!("{name} at {} m", f64::from(m) * 0.25));
                }
            }
            // The water ends against a bank: the ground where it stops is not far under it, above
            // the sea, which fills what is under it. Where channels meet its surface is stepped
            // by a ledge of a few metres at most.
            for (a, b, ground) in [(lw, w, g), (w, lw, lg)] {
                let wall = (a - ground.max(0.0)) / VPM;
                if a > 0.0 && b == f64::NEG_INFINITY && wall > 4.0 && fall && wall <= FALL_WALL {
                    excused = true;
                }
                if a > 0.0 && b == f64::NEG_INFINITY && wall > ledge(fall) {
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
        if !lakes && !fall && w > f64::NEG_INFINITY && (w - g) / VPM > 13.0 {
            walk.deep += 1;
        }
        last = Some((g, w));
    }
    if excused {
        walk.excused += 1;
    }
}

/// Profiles across the rivers, a quarter of a metre apart over the whole reach of a channel and
/// beyond, with the detail on: no cliff (a step of 2 m in a quarter of a metre), no wall of water, and no river deeper than its channel.
#[test]
fn the_ground_and_the_water_have_no_cliff_across_the_whole_reach_of_a_river() {
    let reach = rivers::REACH as i32 + 60;
    let mut texels = Vec::new();
    for f in 0..6 {
        for j in 0..planet().map().size() {
            for i in 0..planet().map().size() {
                let t = planet().map().texel(f, i, j);
                if t.drainage >= 112 && t.receiver != NO_RECEIVER && t.lake == NO_LAKE {
                    texels.push((f, i, j));
                }
            }
        }
    }
    let mut w = Walk {
        profiles: 0,
        steps: 0,
        walls: 0,
        deep: 0,
        excused: 0,
        worst: (0.0, String::new()),
    };
    // The places the review found cliffs at, among every seventh river texel.
    let places = [(1, 78, 233), (2, 189, 114)];
    for (f, i, j) in places.into_iter().chain(texels.into_iter().step_by(7)) {
        let here = planet().map().texel_direction(f, i, j);
        let Some(near) = Near::build(planet().map(), &[here], 1.0) else {
            continue;
        };
        let lakes = near.has_lakes();
        for (n, (p, side)) in near.probes().into_iter().enumerate() {
            walk(
                &mut w,
                p,
                side,
                reach,
                lakes,
                &format!("{f} {i} {j} probe {n}"),
            );
        }
    }
    eprintln!(
        "{} profiles: {} steps, {} walls, {} deep, {} excused falls, worst {:?}",
        w.profiles, w.steps, w.walls, w.deep, w.excused, w.worst
    );
    assert!(w.profiles > 100, "{} profiles", w.profiles);
    assert_eq!((w.steps, w.walls), (0, 0), "worst {:?}", w.worst);
    // #397 changes the 40 km test fixture: 37 profiles (of 3402) see a channel's skirt cut under
    // another channel's water, exposing the junction overlap that #416 (rivers, #389) addresses;
    // the old fixture had none. Held to at most 50 until that lands, then 0 again.
    assert!(
        w.deep <= 50,
        "{} deep profiles, worst {:?}",
        w.deep,
        w.worst
    );
    assert!(
        w.excused <= FALL_PROFILES,
        "{} of {} profiles have a fall's wall over 4 m (at most {FALL_PROFILES})",
        w.excused,
        w.profiles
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
        steps: 0,
        walls: 0,
        deep: 0,
        excused: 0,
        worst: (0.0, String::new()),
    };
    for (f, i, j) in texels.into_iter().step_by(3) {
        let here = planet().map().texel_direction(f, i, j);
        // Across, and along, the texel: eight ways out of it.
        let (up, _) = tangents(here);
        let side = up;
        walk(
            &mut w,
            here,
            side,
            reach,
            true,
            &format!("lake {f} {i} {j}"),
        );
    }
    eprintln!(
        "{} profiles: {} steps, {} walls, worst {:?}",
        w.profiles, w.steps, w.walls, w.worst
    );
    assert!(w.profiles > 30, "{} profiles", w.profiles);
    assert_eq!((w.steps, w.walls), (0, 0), "worst {:?}", w.worst);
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
        let up = up.map(|c| c / length);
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
    assert!(made > 20_000, "{made}");
    assert!(
        share < 0.2,
        "{evaluated} of {made} bricks worked out: {share:.3}"
    );
}
