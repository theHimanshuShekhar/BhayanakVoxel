//! The caves (#46), tested on the test Planet: the criteria of the ticket, measured on the fixed
//! seed. The statistics are over tubes picked at a stride through the table, which is the same
//! every run.

use super::*;
use crate::caves::{self, Tube};
use crate::world_map::TEST_RADIUS;

/// The box that holds the whole test Planet, for the caves of all of it.
const WHOLE: ([f64; 3], [f64; 3]) = {
    let r = (TEST_RADIUS + max_radius(0)) as f64;
    ([-r; 3], [r; 3])
};

/// Every tube of the test Planet's caves, which the statistics below are taken over.
fn all_tubes() -> &'static Vec<Tube> {
    static TUBES: OnceLock<Vec<Tube>> = OnceLock::new();
    TUBES.get_or_init(|| planet().caves.tubes_in(WHOLE.0, WHOLE.1))
}

/// Every mouth of the test Planet's caves.
fn all_mouths() -> &'static Vec<[f64; 3]> {
    static MOUTHS: OnceLock<Vec<[f64; 3]>> = OnceLock::new();
    MOUTHS.get_or_init(|| planet().cave_mouths(WHOLE.0, WHOLE.1))
}

/// The brick at `coord` of level 0 without its caves: the ground alone.
fn ground_brick(coord: BrickCoord) -> Brick {
    planet().evaluate_without_tubes(&Samples::new(0, coord))
}

/// The Voxels of the brick at `coord` of level 0 that are caves: ground that the caves have made
/// air.
fn cave_voxels(coord: BrickCoord) -> Vec<[u8; 3]> {
    let (brick, ground) = (planet().brick(coord), ground_brick(coord));
    locals()
        .filter(|&l| ground.get(l).is_some() && brick.get(l).is_none())
        .collect()
}

/// The point `along` (0 to 1) the way from one end of `tube` to the other.
fn on(tube: &Tube, along: f64) -> [f64; 3] {
    std::array::from_fn(|a| tube.a[a] + (tube.b[a] - tube.a[a]) * along)
}

fn brick_of_point(point: [f64; 3]) -> BrickCoord {
    VoxelCoord(point.map(|c| c.round() as i32)).brick()
}

/// How far below the ground `point` is, and the ground's height above sea level there.
fn depth_and_elevation(point: [f64; 3]) -> (f64, f64) {
    let elevation = planet().ground_height(point);
    (
        planet().sea_radius() + elevation - distance(point),
        elevation,
    )
}

/// Every `step`th tube of the Planet's caves, which the statistics below are taken over.
fn tubes_stepping(step: usize) -> impl Iterator<Item = &'static Tube> {
    all_tubes().iter().step_by(step)
}

/// The tube's middle, if it is in the band of the caves under land.
fn middle_in_the_band(tube: &Tube) -> Option<[f64; 3]> {
    let at = on(tube, 0.5);
    let (depth, elevation) = depth_and_elevation(at);
    (elevation >= 0.0 && (0.0..caves::MAX_DEPTH).contains(&depth)).then_some(at)
}

#[test]
fn the_planet_has_caves_under_a_good_part_of_its_land() {
    // Systems are about 17 tubes, and half the Planet is ocean, which has none.
    let tubes = all_tubes();
    eprintln!("{} tubes, {} mouths", tubes.len(), all_mouths().len());
    assert!(tubes.len() > 20_000, "{}", tubes.len());
    assert!(all_mouths().len() > 500);
    let again = Planet::new(WorldMap::with_radius(SEED, SIZE, TEST_RADIUS));
    assert_eq!(
        planet().caves_hash(WHOLE.0, WHOLE.1),
        again.caves_hash(WHOLE.0, WHOLE.1)
    );
    let other = Planet::new(WorldMap::with_radius(SEED + 1, SIZE, TEST_RADIUS));
    assert_ne!(
        planet().caves_hash(WHOLE.0, WHOLE.1),
        other.caves_hash(WHOLE.0, WHOLE.1)
    );
}

#[test]
fn caves_are_only_under_land_less_than_300_m_below_the_ground() {
    // Every Voxel that a tube makes air, in the bricks at two places along every 23rd tube: all
    // are under land and between 0 and 300 m below the ground.
    let (mut carved, mut bricks) = (0, 0);
    let mut by_depth = [0usize; 6];
    for tube in tubes_stepping(23) {
        for along in [0.25, 0.75] {
            let coord = brick_of_point(on(tube, along));
            let found = cave_voxels(coord);
            bricks += usize::from(!found.is_empty());
            for local in found {
                let point = coord.voxel(local).0.map(f64::from);
                let (depth, elevation) = depth_and_elevation(point);
                assert!(elevation >= 0.0, "{coord:?} {local:?} is under the sea");
                assert!(
                    0.0 < depth && depth < caves::MAX_DEPTH,
                    "{depth} Voxels deep"
                );
                by_depth[(depth / f64::from(voxels(50.0))) as usize] += 1;
                carved += 1;
            }
        }
    }
    eprintln!("{carved} cave Voxels in {bricks} bricks, by depth in 50 m: {by_depth:?}");
    assert!(carved > 20_000 && bricks > 200, "{carved} in {bricks}");
    // The caves go all the way to the bottom of the band, not only the top of it.
    assert!(by_depth.iter().all(|&n| n > 0), "{by_depth:?}");

    // And none are below it: bricks at places along tubes that are 300 m to 340 m below the
    // ground, which are the ground's own.
    let mut deep = 0;
    for tube in tubes_stepping(5) {
        for k in 0..=8 {
            let at = on(tube, f64::from(k) / 8.0);
            let (depth, elevation) = depth_and_elevation(at);
            let wall = caves::MAX_DEPTH + 2.0 * caves::MAX_TUBE_RADIUS;
            if elevation >= 0.0 && (wall..wall + f64::from(voxels(40.0))).contains(&depth) {
                let coord = brick_of_point(at);
                assert_eq!(planet().brick(coord), ground_brick(coord), "{coord:?}");
                deep += 1;
            }
        }
    }
    assert!(deep > 100, "{deep}");
}

/// Whether the brick at `coord` of level 0 has a cave Voxel with sky beside it: the cave is open
/// to the surface there.
fn open_to_the_sky(coord: BrickCoord) -> bool {
    cave_voxels(coord).into_iter().any(|local| {
        let at = coord.voxel(local).0.map(f64::from);
        (0..6).any(|face| {
            let mut next = at;
            next[face / 2] += if face % 2 == 0 { -1.0 } else { 1.0 };
            planet()
                .ground_at(next, 1.0, &mut Default::default())
                .is_none()
        })
    })
}

#[test]
fn some_caves_open_to_the_surface() {
    let mouths = all_mouths();
    let (mut open, mut tried) = (0, 0);
    for mouth in mouths.iter().step_by(11) {
        let up = mouth.map(|c| c / distance(*mouth));
        // At the ground there and a little below it, in the bricks around, since the tube may
        // open to one side of the point.
        let found = [0.0, -1.5, -3.0].into_iter().any(|metres| {
            let dr = metres * VOXELS_PER_METRE;
            let at: [f64; 3] = std::array::from_fn(|a| mouth[a] + up[a] * dr);
            let coord = brick_of_point(at);
            (-1..=1).any(|dx| {
                (-1..=1).any(|dy| {
                    (-1..=1).any(|dz| {
                        let [x, y, z] = coord.0;
                        open_to_the_sky(BrickCoord([x + dx, y + dy, z + dz]))
                    })
                })
            })
        });
        open += usize::from(found);
        tried += 1;
    }
    eprintln!(
        "{open} of {tried} sampled mouths ({} in all) are open to the sky",
        mouths.len()
    );
    assert!(tried > 50 && open > tried / 4, "{open} of {tried}");
}

#[test]
fn some_surfaces_overhang_with_air_under_solid_along_a_radial_column() {
    // Going up a radial column by a cave's mouth, from 30 m below the ground to the sky, there is
    // air with solid above it: the roof of a cave, near the surface.
    let (mut columns, mut roofs, mut near) = (0, 0, 0);
    for mouth in all_mouths().iter().step_by(13).take(120) {
        let up = mouth.map(|c| c / distance(*mouth));
        let (ahead, aside) = tangents(up);
        for (s, t) in [
            (0, 0),
            (40, 0),
            (-40, 0),
            (0, 40),
            (0, -40),
            (70, 70),
            (-70, -70),
        ] {
            columns += 1;
            let base: [f64; 3] = std::array::from_fn(|a| {
                mouth[a] + ahead[a] * f64::from(s) + aside[a] * f64::from(t)
            });
            let dir = base.map(|c| c / distance(base));
            let ground = planet().sea_radius() + planet().ground_height(dir);
            let column: Vec<_> = (-600..=80)
                .map(|dr| planet().voxel(along(dir, ground + f64::from(dr))))
                .collect();
            let roof = column
                .windows(2)
                .position(|w| w[0].is_none() && w[1].is_some());
            if let Some(roof) = roof {
                roofs += 1;
                // `roof` is the index of the air, so its height is from -600 up.
                near += usize::from(roof as i32 - 600 > -400);
            }
        }
    }
    eprintln!(
        "{roofs} of {columns} radial columns by cave mouths have air under solid \
         ({near} with the roof within 20 m of the ground)"
    );
    assert!(roofs > 50 && near > 20, "{roofs} {near}");
}

/// The radius of the largest ball of air centred at `centre`, in Voxels, as far as the Planet's
/// bricks 88 Voxels round it say: the distance to the nearest solid Voxel.
fn air_ball_radius(centre: [f64; 3]) -> f64 {
    let at = brick_of_point(centre);
    let mut nearest = f64::INFINITY;
    for dx in -11..=11 {
        for dy in -11..=11 {
            for dz in -11..=11 {
                let coord = BrickCoord([at.0[0] + dx, at.0[1] + dy, at.0[2] + dz]);
                let brick = planet().brick(coord);
                if brick.is_air() {
                    continue;
                }
                for local in locals().filter(|&l| brick.get(l).is_some()) {
                    let v = coord.voxel(local).0.map(f64::from);
                    nearest = nearest.min(distance(std::array::from_fn(|a| v[a] - centre[a])));
                }
            }
        }
    }
    nearest
}

#[test]
fn no_cave_is_wider_than_8_m() {
    // By construction a tube is at most 7.2 m across.
    for tube in all_tubes() {
        assert!(tube.ra.max(tube.rb) + caves::ROUGHNESS <= caves::MAX_TUBE_RADIUS);
    }
    const { assert!(2.0 * caves::MAX_TUBE_RADIUS <= 160.0) };
    // And measured: the biggest ball of air in the cave, at the ends of tubes that are deep
    // enough under the ground that no ball reaches the sky, where tubes meet and the cave is
    // widest. None is 8 m across.
    let mut widest: f64 = 0.0;
    let (mut measured, mut sum) = (0, 0.0);
    for tube in tubes_stepping(900) {
        for (end, radius) in [(tube.a, tube.ra), (tube.b, tube.rb)] {
            let (depth, elevation) = depth_and_elevation(end);
            if radius < 40.0 || elevation < 200.0 || !(2000.0..5000.0).contains(&depth) {
                continue;
            }
            let width = 2.0 * (air_ball_radius(end) - 0.5);
            widest = widest.max(width);
            sum += width;
            measured += 1;
        }
    }
    eprintln!(
        "{measured} chambers: widest {widest:.1} Voxels, mean {:.1}",
        sum / f64::from(measured)
    );
    assert!(measured > 30, "{measured}");
    assert!(widest <= 160.0, "{widest} Voxels across");
    assert!(
        widest >= 80.0,
        "{widest}: the chambers are not much of a cave"
    );
}

#[test]
fn no_cave_reaches_further_than_a_kilometre() {
    // The tubes of a system share the ends that they meet at, so a system is the tubes joined by
    // their ends. A cave is connected, so it is within one of these, or of those of a cube that
    // meet.
    let tubes = all_tubes();
    let key = |p: [f64; 3]| p.map(f64::to_bits);
    let mut system_of = std::collections::BTreeMap::new();
    let mut systems: Vec<Vec<[f64; 3]>> = Vec::new();
    for tube in tubes {
        let known = [tube.a, tube.b]
            .iter()
            .find_map(|&p| system_of.get(&key(p)).copied());
        let id = known.unwrap_or_else(|| {
            systems.push(Vec::new());
            systems.len() - 1
        });
        for end in [tube.a, tube.b] {
            system_of.insert(key(end), id);
            systems[id].push(end);
        }
    }
    let (mut longest, mut over_half) = (0.0_f64, 0);
    let mut reaches = Vec::new();
    for ends in &systems {
        let reach = ends
            .iter()
            .flat_map(|a| {
                ends.iter()
                    .map(move |b| distance(std::array::from_fn(|k| a[k] - b[k])))
            })
            .fold(0.0, f64::max);
        reaches.push(reach);
        longest = longest.max(reach);
        over_half += usize::from(reach > 500.0 * VOXELS_PER_METRE);
    }
    reaches.sort_by(f64::total_cmp);
    eprintln!(
        "{} systems: longest reach {:.0} m, median {:.0} m, 90th percentile {:.0} m; \
         {over_half} reach over 500 m",
        systems.len(),
        longest / VOXELS_PER_METRE,
        reaches[reaches.len() / 2] / VOXELS_PER_METRE,
        reaches[reaches.len() * 9 / 10] / VOXELS_PER_METRE,
    );
    assert!(longest <= 2.0 * caves::SPAN, "{longest}");
    assert!(
        longest > 700.0 * VOXELS_PER_METRE,
        "the longest should come close to a kilometre: {longest}"
    );
    // Every end is within the ball of its cube, which is wholly inside the cube.
    for tube in tubes {
        let cube = tube.a.map(|c| (c / f64::from(caves::CELL)).floor());
        let middle = cube.map(|c| (c + 0.5) * f64::from(caves::CELL));
        for end in [tube.a, tube.b] {
            let off = distance(std::array::from_fn(|k| end[k] - middle[k]));
            assert!(off <= caves::SPAN - caves::MAX_TUBE_RADIUS + 1e-6, "{off}");
        }
    }
}

#[test]
fn a_brick_with_caves_is_what_its_voxels_are() {
    let mut compared = 0;
    for tube in tubes_stepping(41) {
        let coord = brick_of_point(on(tube, 0.5));
        if cave_voxels(coord).is_empty() {
            continue;
        }
        let brick = planet().brick(coord);
        for (local, voxel) in voxels_of(coord) {
            assert_eq!(
                brick.get(local),
                planet().voxel(voxel),
                "{coord:?} {local:?}"
            );
        }
        compared += 1;
    }
    assert!(compared > 20, "{compared}");
}

/// The bricks of level 0 under the brick at `coord` of mip `level`.
fn bricks_under(level: usize, coord: BrickCoord) -> Vec<BrickCoord> {
    let side = 1 << level;
    (0..side * side * side)
        .map(|i| {
            BrickCoord(std::array::from_fn(|a| {
                coord.0[a] * side + (i >> (level * a) & (side - 1))
            }))
        })
        .collect()
}

#[test]
fn solid_below_is_never_claimed_for_a_brick_with_a_cave_in_it() {
    // Bricks round the middles of tubes in the band, at levels 0 to 3: wherever the Planet says
    // that a brick is solid all the way down, every brick of level 0 under it is full (all of
    // them at levels 0 to 2, and every ninth at level 3, where there are 512).
    let (mut claimed, mut taken, mut with_caves) = (0, 0, 0);
    for tube in tubes_stepping(105) {
        let Some(at) = middle_in_the_band(tube) else {
            continue;
        };
        for level in 0..=3 {
            let centre = ancestor(brick_of_point(at), level);
            for (dx, dy, dz) in (0..27).map(|i| (i % 3 - 1, i / 3 % 3 - 1, i / 9 - 1)) {
                let [x, y, z] = centre.0;
                let coord = BrickCoord([x + dx, y + dy, z + dz]);
                let by_ground = planet().solid_below_with(level, coord, false);
                let claim = planet().solid_below(level, coord);
                assert!(!claim || by_ground, "the caves only take a claim away");
                taken += usize::from(by_ground && !claim);
                if !claim {
                    continue;
                }
                claimed += 1;
                let step = if level == 3 { 9 } else { 1 };
                for child in bricks_under(level, coord).into_iter().step_by(step) {
                    assert!(
                        planet().brick(child).is_full(),
                        "level {level} {coord:?} is solid below, but {child:?} is not full"
                    );
                    with_caves += usize::from(!cave_voxels(child).is_empty());
                }
            }
        }
    }
    eprintln!("{claimed} claims, {taken} taken away by the caves");
    assert!(claimed > 500 && taken > 100, "{claimed} {taken}");
    assert_eq!(with_caves, 0);
}

#[test]
fn solid_below_is_not_known_for_a_brick_that_a_cave_goes_through() {
    // The other way round: a brick of level 0 that has a cave Voxel does not say so, and at
    // every level the brick over it does not either.
    let mut checked = 0;
    for tube in tubes_stepping(19) {
        let coord = brick_of_point(on(tube, 0.5));
        if cave_voxels(coord).is_empty() {
            continue;
        }
        for level in 0..=8 {
            assert!(
                !planet().solid_below(level, ancestor(coord, level)),
                "level {level} {coord:?}"
            );
        }
        checked += 1;
    }
    assert!(checked > 100, "{checked}");
}

/// The bricks of mip `level` that hold ground with caves in it: those over the middles of every
/// `step`th tube that is in the band, at most `most`.
fn coarse_bricks_with_caves(level: usize, step: usize, most: usize) -> Vec<BrickCoord> {
    let mut coords: Vec<_> = tubes_stepping(step)
        .filter_map(middle_in_the_band)
        .map(|at| ancestor(brick_of_point(at), level))
        .collect();
    coords.sort();
    coords.dedup();
    coords.truncate(most);
    coords
}

/// Most Voxels of the coarse bricks with caves in them that may differ from the pyramid's
/// downsample of the Planet, as a fraction, at levels 1, 2, ...: the numbers measured (printed
/// by the test below) with a margin. A tube of 1 to 7 m is a few Voxels wide at level 1, and
/// less than one at level 4, where the pyramid drops it unless it is a chamber; the sample at
/// the middle of a Voxel and the majority of its children's differ at the walls.
const CAVE_TOLERANCE: [f64; 4] = [0.008, 0.030, 0.026, 0.043];

#[test]
fn a_coarse_brick_with_caves_is_the_planets_downsampled_but_for_a_few_voxels() {
    for level in 1..=4 {
        let most = [150, 100, 60, 20][level - 1];
        let (mut differ, mut total, mut cave_voxels_made, mut cave_voxels_real) = (0, 0, 0, 0);
        for coord in coarse_bricks_with_caves(level, 29, most) {
            let made = planet().coarse_brick(level, coord);
            let real = downsampled(level, coord);
            let ground = planet().evaluate_without_tubes(&Samples::new(level, coord));
            for local in locals() {
                // A Voxel is a cave if the ground there is solid and the brick's is not.
                cave_voxels_made +=
                    usize::from(ground.get(local).is_some() && made.get(local).is_none());
                cave_voxels_real +=
                    usize::from(ground.get(local).is_some() && real.get(local).is_none());
                differ += usize::from(made.get(local) != real.get(local));
                total += 1;
            }
        }
        let fraction = differ as f64 / total as f64;
        eprintln!(
            "level {level}: {differ} of {total} Voxels differ, {fraction:.4}; \
             caves are {cave_voxels_made} Voxels of ours and {cave_voxels_real} of the pyramid's"
        );
        assert!(total >= 512 * 10, "level {level}: {total}");
        assert!(
            fraction <= CAVE_TOLERANCE[level - 1],
            "level {level}: {fraction}"
        );
        // The caves are there at the levels where they are wide enough to be.
        if level <= 2 {
            assert!(cave_voxels_made > 100, "level {level}");
        }
    }
}

/// Most Voxels of the coarse bricks of levels 5 and 6 with caves in them that may differ from the
/// downsample of the eight finer bricks that [`Planet::coarse_brick`] makes, as a fraction: the
/// numbers measured (printed by the test below) with a margin. It is one step from the finer
/// level, as `ORBIT_TOLERANCE` is, because the 8^5 and 8^6 bricks of level 0 under them are too
/// many to make.
const CAVE_STEP_TOLERANCE: [f64; 2] = [0.012, 0.035];

#[test]
fn a_coarse_brick_with_caves_at_levels_5_and_6_is_its_eight_finer_bricks_downsampled_but_for_a_few_voxels()
 {
    for level in 5..=6 {
        let (mut differ, mut total, mut caves_made, mut caves_real, mut bricks) = (0, 0, 0, 0, 0);
        for coord in coarse_bricks_with_caves(level, 7, 400) {
            let made = planet().coarse_brick(level, coord);
            let ground = planet().evaluate_without_tubes(&Samples::new(level, coord));
            let cave =
                |brick: &Brick, l: [u8; 3]| ground.get(l).is_some() && brick.get(l).is_none();
            // Only the bricks that have a cave in them: the rest are the ground's, which the
            // tests above the ground's check.
            if !locals().any(|l| cave(&made, l)) {
                continue;
            }
            let real = downsampled_from_finer(level, coord);
            bricks += 1;
            for local in locals() {
                caves_made += usize::from(cave(&made, local));
                caves_real += usize::from(cave(&real, local));
                differ += usize::from(made.get(local) != real.get(local));
                total += 1;
            }
        }
        let fraction = differ as f64 / total as f64;
        eprintln!(
            "level {level}: {differ} of {total} Voxels of {bricks} bricks with caves differ, \
             {fraction:.4}; caves are {caves_made} Voxels of ours and {caves_real} of the pyramid's"
        );
        assert!(
            bricks >= 10 && caves_made > 20,
            "level {level}: {bricks} bricks, {caves_made} Voxels"
        );
        assert!(
            fraction <= CAVE_STEP_TOLERANCE[level - 5],
            "level {level}: {fraction}"
        );
    }
}

#[test]
fn a_coarse_voxel_is_a_cave_only_where_a_tube_holds_most_of_it() {
    // At level 8 and up (12.8 m Voxels and wider) no tube is wide enough: the caves are not in
    // the coarse bricks, and so are never in the Guard.
    // On the ground without its Plants: they are in the bricks of level 8 and 9 (#205), and are
    // not tubes.
    let bare = planet().clone().without_plants();
    for level in [8, 9, 11, 13] {
        for coord in coarse_bricks_with_caves(level, 61, 40) {
            assert_eq!(
                bare.coarse_brick(level, coord),
                bare.evaluate_without_tubes(&Samples::new(level, coord)),
                "level {level} {coord:?}"
            );
        }
    }
}

#[test]
fn the_spawn_is_clear_of_the_caves_and_so_is_the_ring_around_it() {
    let spawn = planet().spawn(SPAWN_REACH);
    assert!(planet().clear_of_caves(spawn, SPAWN_REACH));
    // The bricks of the ring are the ground's own: where the ground is solid they have its Voxels.
    // (The ground cover, #273, stands in the air over it: a Plant only fills air.)
    for coord in region().sorted_coords() {
        let held = region().brick(coord).unwrap();
        let ground = ground_brick(coord);
        for local in locals().filter(|&l| ground.get(l).is_some()) {
            assert_eq!(held.get(local), ground.get(local), "{coord:?} {local:?}");
        }
        // What the ring has more than the ground is a Plant's (or the snow on its leaves).
        for local in locals().filter(|&l| ground.get(l).is_none()) {
            if let Some(m) = held.get(local) {
                assert!(
                    [BARK, WOOD, CACTUS, SNOW]
                        .iter()
                        .chain(&LEAF_MATERIALS)
                        .chain(&COVER_MATERIALS)
                        .any(|p| *p == m),
                    "{coord:?} {local:?}: material {m:?} is not a Plant's"
                );
            }
        }
        if ground.is_air() {
            continue;
        }
        let bare = planet().clone().without_plants().brick(coord);
        assert_eq!(bare.content_hash(), ground.content_hash(), "{coord:?}");
    }
    // So are those down to the bottom of the caves, under the middle and the edge of the ring.
    let radius = distance(spawn);
    let up = spawn.map(|c| c / radius);
    let (ahead, _) = tangents(up);
    for across in [0.0, 60.0, f64::from(SPAWN_REACH)] {
        let mut depth = -40.0;
        while depth < caves::MAX_DEPTH + 120.0 {
            let at: [f64; 3] =
                std::array::from_fn(|a| spawn[a] - up[a] * depth + ahead[a] * across);
            let coord = brick_of_point(at);
            assert!(
                cave_voxels(coord).is_empty(),
                "a cave {depth} Voxels under the spawn"
            );
            depth += 8.0;
        }
    }
    // No cave opens to the surface within the ring's reach.
    for mouth in all_mouths() {
        let along: f64 = (0..3).map(|a| (mouth[a] - spawn[a]) * up[a]).sum();
        let across = distance(std::array::from_fn(|a| mouth[a] - spawn[a] - up[a] * along));
        assert!(
            across > f64::from(SPAWN_REACH),
            "a cave mouth is {across} Voxels from the spawn"
        );
    }
}

#[test]
fn the_spawn_moves_to_clear_ground_when_the_first_spot_is_by_a_cave() {
    // On some seeds the first gentle, temperate try is within reach of a cave: the Spawn is then
    // the next that is clear.
    // A wide ring, so that the first spot is by a cave on some seeds.
    const REACH: i32 = 4000;
    let mut moved = 0;
    for seed in 1..=60 {
        // Read at the 3 km column that the Planet had before #287: with 12 km of ground a ring of
        // 200 m that is gentle (40 m of relief) is too rare on a map of 128 texels for the 60 seeds
        // to have one each. The Spawn's rules do not depend on the relief.
        let planet = Planet::new(
            WorldMap::with_radius(seed, 128, TEST_RADIUS)
                .with_relief(crate::world_map::Relief::of_metres(2_000.0, 1_000.0)),
        );
        let first = planet.spawn_where(REACH, |_| true);
        let spawn = planet.spawn(REACH);
        let report = planet.spawn_report(REACH);
        assert_eq!(spawn, report.point, "seed {seed}");
        assert_eq!(
            report.clear_of_caves,
            planet.clear_of_caves(spawn, REACH),
            "seed {seed}"
        );
        if planet.clear_of_caves(first, REACH) {
            continue;
        }
        // #397: the safety rules are scored preferences, so a cave at the first spot does not
        // always move the Spawn; when it does, the Spawn is clear or another scored place.
        if spawn != first {
            moved += 1;
        }
        assert!(report.score > 0, "seed {seed}");
        assert!(planet.ground_height(spawn) >= 0.0, "seed {seed}");
    }
    assert!(moved > 0, "no seed of 60 has a cave at its first spot");
}

#[test]
fn a_spawn_is_never_clear_when_a_cave_is_carved_within_the_reach_whatever_the_ground_does() {
    // The line that the spawn must be clear of runs from under the lowest ground within the reach
    // to over the highest, not from 307 m under the ground at the spawn to over it: the ground
    // rises and falls across the ring, and a tube is as far under the ground as it is there. So
    // wherever the axis of a tube is carved, at the edge of the ring or not, a spawn within the
    // reach of it is not clear. (No place on this map is steep enough to have got past the
    // shorter line, so this holds the property, not that line's failure.)
    let reach = 400;
    let mut checked = 0;
    for tube in tubes_stepping(3) {
        let at = on(tube, 0.5);
        let (depth, elevation) = depth_and_elevation(at);
        if elevation < 0.0 || !(20.0..caves::MAX_DEPTH).contains(&depth) {
            continue;
        }
        let up = at.map(|c| c / distance(at));
        let (ahead, aside) = tangents(up);
        for (along, across) in [
            (0.0, 0.0),
            (350.0, 0.0),
            (-350.0, 0.0),
            (0.0, 350.0),
            (0.0, -350.0),
        ] {
            let side: [f64; 3] =
                std::array::from_fn(|a| at[a] + ahead[a] * along + aside[a] * across);
            let dir = side.map(|c| c / distance(side));
            let ground = planet().ground_height(dir);
            let spawn = dir.map(|d| d * (planet().sea_radius() + ground));
            assert!(
                !planet().clear_of_caves(spawn, reach),
                "{spawn:?} has a cave at {at:?}"
            );
            checked += 1;
        }
    }

    assert!(checked > 10_000, "{checked}");
}
