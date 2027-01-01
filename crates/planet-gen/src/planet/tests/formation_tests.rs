//! The Formation interface on the test Planet (#297, ADR 0012), with the test kind
//! (`formation::testing`): an added sphere and a carved sphere on a lattice, each proved against
//! sampling. The standing kinds have their own tests (`standing_tests`); these hold the
//! interface's code path: the rule (a Voxel is solid when it is under the Relief or inside an
//! added shape, and not inside a carved one: carving wins), the sea rule, the bricks' shortcuts
//! and the reach in them (`max_radius`, `air_below`, `solid_below`, the sky and water shortcuts of
//! `terrain`), and that the Spawn reads the allowances.

use super::*;
use crate::caves::Dice;
use crate::formation::testing::{Ball, Balls};
use crate::formation::{
    Context, Effect, Ground, Kind, MAX_BOX_TEXELS, Shape, TEXEL_EDGE, allowed_near,
};
use std::sync::atomic::{AtomicI16, Ordering};

/// The greatest radius of a ball, in Voxels: 15 m.
const RADIUS: f64 = 300.0;
/// A band that is all depths.
const EVERYWHERE: (f64, f64) = (1e9, 1e9);

fn anywhere(_: &Texel) -> bool {
    true
}

fn nowhere(_: &Texel) -> bool {
    false
}

/// Half the texels, in the patches of the variant noise.
fn in_patches(texel: &Texel) -> bool {
    texel.variant & 0x80 != 0
}

fn adder(allowed: fn(&Texel) -> bool) -> Arc<Balls> {
    Arc::new(Balls {
        name: "test add",
        effect: Effect::Add,
        edge: 1600,
        radius: RADIUS,
        allowed,
        salt: 0x5eed,
        band: (0.0, 0.0),
    })
}

/// A carving kind with the same sites as [`adder`]'s: its balls are the added ones' centres
/// lowered by three quarters of their radius, so they overlap.
fn carver(band: (f64, f64)) -> Arc<Balls> {
    Arc::new(Balls {
        name: "test carve",
        effect: Effect::Carve,
        edge: 1600,
        radius: RADIUS,
        allowed: anywhere,
        salt: 0x5eed,
        band,
    })
}

/// The Planet of the tests without Plants, with the kinds `kinds` besides the caves.
fn with(kinds: &[&Arc<Balls>]) -> Planet {
    let kinds = kinds
        .iter()
        .map(|&kind| -> Arc<dyn Kind> { kind.clone() })
        .collect();
    Planet::from_shared_map(planet().shared_map())
        .without_plants()
        .with_formations(kinds)
}

/// The Planet without any added kind (the standing kinds of #302 are in `terrain_planet`), which
/// the interface's tests compare the test kinds' with.
fn base() -> &'static Planet {
    static BASE: OnceLock<Planet> = OnceLock::new();
    BASE.get_or_init(|| Planet::without_standing_kinds(planet().shared_map()).without_plants())
}

fn sea_level() -> f64 {
    f64::from(SEA_LEVEL)
}

/// The balls of `kind`, number `index` of `planet`'s kinds, over the ground whose elevation
/// (in Voxels above sea level, after the shared warp) `wanted` says, each once, in the order of
/// the map: at most `limit`.
fn balls_over(
    planet: &Planet,
    (index, kind): (usize, &Balls),
    wanted: fn(f64) -> bool,
    limit: usize,
) -> Vec<Ball> {
    let map = planet.map();
    let at = planet.formations.context(map, index);
    let mut found: Vec<Ball> = Vec::new();
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let d = map.texel_direction(face, i, j);
                let elevation = map.elevation_at(d);
                if !wanted(elevation) {
                    continue;
                }
                let on = d.map(|c| c * (planet.sea_radius() + elevation));
                let (low, high) = (on.map(|c| c - 2500.0), on.map(|c| c + 2500.0));
                for ball in kind.balls_near(at, low, high, 0.0) {
                    if !found.contains(&ball) && found.len() < limit {
                        found.push(*ball);
                    }
                }
                if found.len() >= limit {
                    return found;
                }
            }
        }
    }
    found
}

/// Points round the ball: `n` of them at random in the box of 1.6 radii round its centre, which
/// is the same for every run.
fn points_round(ball: &Ball, n: usize) -> Vec<[f64; 3]> {
    let mut dice = Dice {
        seed: 0xba11,
        cube: ball.centre.map(|c| c as i32),
        drawn: 0,
    };
    let reach = 1.6 * ball.radius;
    (0..n)
        .map(|_| std::array::from_fn(|k| ball.centre[k] + dice.between((-reach, reach))))
        .collect()
}

/// An added ball and the carved one of its site.
type Pairs = Vec<(Ball, Ball)>;

/// The balls over land and over the shallow sea that the tests share: (land, shallow sea).
fn scenes() -> &'static (Pairs, Pairs) {
    static SCENES: OnceLock<(Pairs, Pairs)> = OnceLock::new();
    SCENES.get_or_init(|| {
        let (add, carve) = (adder(anywhere), carver(EVERYWHERE));
        let planet = with(&[&add, &carve]);
        // The pairs: an added ball and the carved one of the same site, which is its centre
        // lowered by three quarters of the radius along the same line.
        let pairs = |wanted: fn(f64) -> bool, limit: usize| -> Vec<(Ball, Ball)> {
            let added = balls_over(&planet, (1, add.as_ref()), wanted, limit);
            let carved = balls_over(&planet, (2, carve.as_ref()), wanted, limit);
            added
                .into_iter()
                .filter_map(|a| {
                    let c = carved.iter().find(|c| {
                        distance(std::array::from_fn(|k| a.centre[k] - c.centre[k]))
                            < 0.76 * a.radius
                            && c.radius == a.radius
                    })?;
                    Some((a, *c))
                })
                .collect()
        };
        // Elevation in Voxels: the thresholds of `Texel::elevation` (units of 25 cm, 5 Voxels each).
        let land = pairs(|e| e >= 40.0 * 5.0, 14);
        let shallow = pairs(|e| (-24.0 * 5.0..=-2.0 * 5.0).contains(&e), 14);
        assert!(land.len() >= 6, "{} balls over land", land.len());
        assert!(
            shallow.len() >= 4,
            "{} balls over the shallow sea",
            shallow.len()
        );
        (land, shallow)
    })
}

/// Where the Voxel at `point` is: whether it is under the Relief (the water of the sea, a lake or a
/// river over the ground is not), and the Planet's material there without a Formation and with
/// the caves.
fn relief_and_base(point: [f64; 3]) -> (bool, Option<Material>) {
    let under = base().sea_radius() + base().ground_height(point) > distance(point);
    (under, base().terrain_sized(point, 1.0))
}

fn inside(ball: &Ball, point: [f64; 3]) -> bool {
    ball.value(point) > 0.0
}

/// The kinds that the oracle asks for the balls at a point, apart from the Planets under test
/// (and the caches they have): the same sites as the ones in the Planets, from the seed.
fn oracle() -> &'static (Arc<Balls>, Arc<Balls>) {
    static KINDS: OnceLock<(Arc<Balls>, Arc<Balls>)> = OnceLock::new();
    KINDS.get_or_init(|| (adder(anywhere), carver(EVERYWHERE)))
}

/// The balls of `kind` (number `number` in the oracle's own cache) that hold `point`.
fn holding(kind: &Balls, number: u8, point: [f64; 3]) -> Vec<Ball> {
    let at = Context {
        map: planet().map(),
        planet: 0x0bac_1e00,
        kind: number,
    };
    (kind.balls_near(at, point, point, 0.0).into_iter())
        .filter(|ball| inside(ball, point))
        .map(|ball| *ball)
        .collect()
}

/// The added balls that hold `point`, and the carved ones.
fn added_here(point: [f64; 3]) -> Vec<Ball> {
    holding(&oracle().0, 77, point)
}

fn carved_here(point: [f64; 3]) -> Vec<Ball> {
    holding(&oracle().1, 78, point)
}

#[test]
fn an_added_ball_is_solid_where_it_is_and_changes_nothing_else() {
    let planet = with(&[&adder(anywhere)]);
    let (land, shallow) = scenes();
    let (mut above, mut below_sea) = (0, 0);
    for (ball, _) in land.iter().chain(shallow) {
        for point in points_round(ball, 1500) {
            let (relief, before) = relief_and_base(point);
            let after = planet.terrain_sized(point, 1.0);
            if added_here(point).is_empty() || relief {
                // Outside the shapes, or under the Relief where the strata are the Relief's.
                assert_eq!(after, before, "{point:?} {ball:?}");
                continue;
            }
            // Above the Relief and inside the ball: solid, with a Material of the ground's
            // strata, and not the water that the sea would have had there.
            let material = after.unwrap_or_else(|| panic!("{point:?} {ball:?}"));
            assert_ne!(material, WATER, "{point:?}");
            assert_ne!(Some(material), before, "{point:?}");
            if distance(point) < planet.sea_radius() {
                below_sea += 1;
            }
            above += 1;
        }
    }
    assert!(above > 1000, "{above} Voxels of a ball above the Relief");
    assert!(below_sea > 100, "{below_sea} of them in the sea");
}

#[test]
fn a_ball_takes_its_materials_by_depth_below_its_own_top() {
    // The Biome's strata (ADR 0012: a sky island has topsoil on top and rock below): the Material
    // of a Voxel of a ball above the Relief is the one that the ground has at the same depth below
    // the Relief on the same line from the centre (the same Biome there, but for where Biomes mix).
    let planet = with(&[&adder(anywhere)]);
    let (land, _) = scenes();
    let (mut same, mut checked, mut layers) = (0, 0, std::collections::BTreeSet::new());
    for (ball, _) in land {
        for point in points_round(ball, 800) {
            let holding = added_here(point);
            if relief_and_base(point).0 || holding != [*ball] {
                continue;
            }
            let depth = ball.depth(point);
            assert!(depth >= 0.0 && depth <= 2.0 * ball.radius + 1.0, "{depth}");
            let up = point.map(|c| c / distance(point));
            let ground = planet.sea_radius() + planet.ground_height(point);
            let q = up.map(|c| c * (ground - depth));
            let want = base().ground_at(q, 1.0, &mut detail::Cache::default());
            let got = planet.terrain_sized(point, 1.0);
            checked += 1;
            same += usize::from(got == want);
            layers.insert(got.map(|m| m.0));
        }
    }
    assert!(checked > 200, "{checked}");
    assert!(same * 10 >= checked * 9, "{same} of {checked}");
    assert!(
        layers.len() >= 2,
        "{layers:?}: more than one stratum in the balls"
    );
}

#[test]
fn carving_wins_over_adding_and_the_sea_rule_holds() {
    let (add, carve) = (adder(anywhere), carver(EVERYWHERE));
    let adds = with(&[&add]);
    let both = with(&[&add, &carve]);
    let sea = both.sea_radius();
    let (land, shallow) = scenes();
    // [carved out of an added ball above the Relief on land, left in the sea by the sea rule,
    // carved out of the part of an added ball that is above the sea, carved out of the ground]
    let mut seen = [0usize; 4];
    for (a, c) in land.iter().chain(shallow) {
        for point in points_round(a, 1500) {
            let (relief, _) = relief_and_base(point);
            let solid = adds.terrain_sized(point, 1.0);
            let got = both.terrain_sized(point, 1.0);
            // The sea rule: where the Relief is under the sea, nothing at or below the sea's
            // surface is carved.
            let allowed = base().ground_height(point) >= sea_level() || distance(point) >= sea;
            let in_c = !carved_here(point).is_empty();
            let in_a = !added_here(point).is_empty();
            let carved = solid.is_some() && in_c && allowed;
            let want = if carved { None } else { solid };
            assert_eq!(got, want, "{point:?} {a:?} {c:?}");
            if solid.is_some() && in_c {
                let on_land = base().ground_height(point) >= sea_level();
                if !allowed {
                    seen[1] += 1;
                } else if !relief && in_a && on_land {
                    seen[0] += 1;
                } else if !relief && in_a {
                    seen[2] += 1;
                } else if relief {
                    seen[3] += 1;
                }
            }
        }
    }
    assert!(seen.iter().all(|&n| n > 20), "{seen:?}");
}

#[test]
fn the_caves_style_band_never_goes_above_the_relief_or_below_the_sea() {
    // A kind that carves from the Relief down only, as the tubes do (band 0 above): an added
    // ball is left whole, and nothing is carved where the Relief is under the sea.
    let (add, carve) = (adder(anywhere), carver((0.0, 1e9)));
    let both = with(&[&add, &carve]);
    let adds = with(&[&add]);
    let (land, shallow) = scenes();
    let (mut carved_under, mut left_in_sea) = (0, 0);
    for (a, _) in land.iter().chain(shallow) {
        for point in points_round(a, 1500) {
            let solid = adds.terrain_sized(point, 1.0);
            let (relief, _) = relief_and_base(point);
            let got = both.terrain_sized(point, 1.0);
            let sea_floor = base().ground_height(point) < sea_level();
            let in_c = !carved_here(point).is_empty();
            let carved = solid.is_some() && in_c && relief && !sea_floor;
            assert_eq!(got, if carved { None } else { solid }, "{point:?}");
            carved_under += usize::from(carved);
            left_in_sea += usize::from(solid.is_some() && in_c && sea_floor);
        }
    }
    assert!(carved_under > 100, "{carved_under}");
    assert!(left_in_sea > 100, "{left_in_sea}");
}

/// Bricks round `ball`: of `level`, `n` of them at random of those that touch the ball's box of
/// 1.6 radii, which is the same for every run.
fn bricks_round(ball: &Ball, level: usize, n: usize) -> Vec<BrickCoord> {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let mut dice = Dice {
        seed: 0xb41c,
        cube: [level as i32, 0, 0],
        drawn: 0,
    };
    let reach = 1.6 * ball.radius;
    (0..n)
        .map(|_| {
            BrickCoord(std::array::from_fn(|k| {
                ((ball.centre[k] + dice.between((-reach, reach))) / width).floor() as i32
            }))
        })
        .collect()
}

#[test]
fn bricks_agree_with_sampling_with_every_kind_in() {
    // Every brick near a ball, at four levels, is what its Voxels sampled one at a time say: the
    // sky and the water shortcuts of `terrain` that a ball must stop, and the Voxels that it adds
    // and carves.
    let (add, carve) = (adder(anywhere), carver(EVERYWHERE));
    let planet = with(&[&add, &carve]);
    let (land, shallow) = scenes();
    let mut with_ball = [0usize; 4];
    for (a, _) in land.iter().take(3).chain(shallow.iter().take(3)) {
        for (level, seen) in with_ball.iter_mut().enumerate() {
            for coord in bricks_round(a, level, 120) {
                let brick = planet.terrain(level, coord);
                let samples = Samples::new(level, coord);
                for z in 0..8u8 {
                    for y in 0..8u8 {
                        for x in 0..8u8 {
                            let point = samples.at([x, y, z]);
                            let want = planet.terrain_sized(point, samples.size);
                            assert_eq!(
                                brick.get([x, y, z]).is_some(),
                                want.is_some(),
                                "level {level} {coord:?} {x},{y},{z}"
                            );
                            if want.is_some() && inside(a, point) && !relief_and_base(point).0 {
                                *seen += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(with_ball.iter().all(|&n| n > 50), "{with_ball:?}");
}

#[test]
fn the_highest_ground_and_the_sky_shortcuts_take_the_reach_of_a_kind_where_it_is_allowed() {
    let patch = adder(in_patches);
    let planet = with(&[&patch]);
    let reach = patch.reach_above().ceil() as i32;
    assert_eq!(planet.max_radius(), base().max_radius() + reach);
    // A kind that is allowed nowhere widens nothing.
    let never = with(&[&adder(nowhere)]);
    assert_eq!(never.max_radius(), base().max_radius());
    // Every Voxel of every ball is within the highest ground.
    let (land, shallow) = scenes();
    for (ball, _) in land.iter().chain(shallow) {
        assert!(
            distance(ball.centre) + ball.radius <= f64::from(planet.max_radius()),
            "{ball:?}"
        );
    }
    // The sky shortcut `air_below`: never claimed for a brick with a ball's Voxels in it or under
    // it (checked on the Voxels), where the base Planet does claim it (so the balls are asked
    // about)... It asks where a ball stands, not only where the map allows one (#562), so the
    // balls of this Planet, which stand in the patches only, are looked round too.
    let (mut widened, mut kept) = (0, 0);
    let (land, shallow) = scenes();
    let standing = balls_over(&planet, (1, patch.as_ref()), |e| e >= 40.0 * 5.0, 14);
    assert!(standing.len() >= 6, "{} balls stand", standing.len());
    for ball in land.iter().chain(shallow).map(|(a, _)| a).chain(&standing) {
        for level in 0..3 {
            for coord in bricks_round(ball, level, 200) {
                let claimed = planet.air_below(level, coord);
                let by_base = base().air_below(level, coord);
                if claimed {
                    assert!(
                        is_air_below(&planet, level, coord),
                        "level {level} {coord:?} {ball:?}"
                    );
                }
                widened += usize::from(by_base && !claimed);
            }
        }
    }
    // And the sky above every reach is still claimed: a grid of bricks just under the Planet's
    // highest ground, away from the face edges the warp's box reaches across.
    let map = planet.map();
    let size = map.size();
    let margin = (map.warp().most(1.0) * f64::from(size)).ceil() as u32 + 4;
    for face in 0..6 {
        for j in (margin..size - margin).step_by(16) {
            for i in (margin..size - margin).step_by(16) {
                let d = map.texel_direction(face, i, j);
                let at = d.map(|c| c * (f64::from(planet.max_radius()) - 1000.0));
                let coord = VoxelCoord(at.map(|c| c.round() as i32)).brick();
                let claimed = planet.air_below(0, coord);
                assert!(is_air_below(&planet, 0, coord));
                kept += usize::from(claimed);
            }
        }
    }
    assert!(
        widened > 20,
        "{widened} bricks that the balls take the claim from"
    );
    assert!(kept > 100, "{kept} claims kept");
}

/// Whether every Voxel of level 0 under the brick, sampled, is air: the brick's own corners and
/// 200 points of it at random.
fn is_air_below(planet: &Planet, level: usize, coord: BrickCoord) -> bool {
    let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
    let low = coord.0.map(|c| f64::from(c) * width);
    let mut dice = Dice {
        seed: 0xa1c,
        cube: coord.0,
        drawn: 0,
    };
    (0..200)
        .map(|_| std::array::from_fn(|k| (low[k] + dice.next() * width).floor()))
        .all(|point| planet.terrain_sized(point, 1.0).is_none())
}

#[test]
fn the_reach_is_widened_only_where_the_kind_is_allowed() {
    // Over texels with no allowed one within a few texels, `air_below` is the base Planet's, in
    // the sky above the ground as in the ground's own bricks.
    let patch = adder(in_patches);
    let planet = with(&[&patch]);
    let map = planet.map();
    // The shared map warp widens `Allowed::near`'s box by its reach in texels; the
    // neighbourhood here is wider still, and the margin includes the rounding at the texel's
    // edge (#417, #362).
    let reach = (map.warp().most(1.0) * f64::from(map.size())).ceil() as i32 + 3;
    let (mut same, mut near_allowed_differs) = (0, 0);
    for face in 0..6 {
        for j in (reach..map.size() as i32 - reach).step_by(9) {
            for i in (reach..map.size() as i32 - reach).step_by(9) {
                let d = map.texel_direction(face, i as u32, j as u32);
                let neighbourhood =
                    (-reach..=reach).flat_map(|dj| (-reach..=reach).map(move |di| (di, dj)));
                let all_not = neighbourhood.clone().all(|(di, dj)| {
                    !in_patches(&map.texel(face, (i + di) as u32, (j + dj) as u32))
                });
                let on = d.map(|c| c * (planet.sea_radius() + map.elevation_at(d)));
                for height in [0.0, 100.0, 300.0, 500.0] {
                    let at = on.map(|c| c + c / distance(on) * height);
                    let coord = VoxelCoord(at.map(|c| c.round() as i32)).brick();
                    let (a, b) = (planet.air_below(0, coord), base().air_below(0, coord));
                    if all_not {
                        assert_eq!(a, b, "face {face} {i},{j} at {height}");
                        same += 1;
                    } else if a != b {
                        near_allowed_differs += 1;
                    }
                }
            }
        }
    }
    assert!(same > 200, "{same}");
    assert!(near_allowed_differs > 5, "{near_allowed_differs}");
}

#[test]
fn a_carving_kind_stops_the_solid_claim_where_it_carves_and_nowhere_else() {
    // `solid_below` is never claimed for a brick with a carved Voxel in it, and every claim is
    // right, with the caves' kind of band (from the Relief down) and the sea rule.
    let carve = carver((0.0, 1e9));
    let planet = with(&[&carve]);
    let (land, shallow) = scenes();
    let (mut claims, mut refused_with_air) = (0, 0);
    for (_, c) in land.iter().chain(shallow) {
        for level in 0..3 {
            for coord in bricks_round(c, level, 120) {
                let claimed = planet.solid_below(level, coord);
                let by_base = base().solid_below(level, coord);
                let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let low = coord.0.map(|k| f64::from(k) * width);
                // Level 0 of the brick: every Voxel sampled.
                let mut dice = Dice {
                    seed: 0x5011d,
                    cube: coord.0,
                    drawn: 0,
                };
                let carved_somewhere = (0..300).any(|_| {
                    let point = std::array::from_fn(|k| (low[k] + dice.next() * width).floor());
                    let solid_without = base().terrain_sized(point, 1.0).is_some();
                    solid_without && planet.terrain_sized(point, 1.0).is_none()
                });
                if claimed {
                    claims += 1;
                    assert!(!carved_somewhere, "level {level} {coord:?} {c:?}");
                }
                // What the base claims, and ours does not, is where the kind may carve.
                refused_with_air += usize::from(by_base && !claimed);
            }
        }
    }
    assert!(claims > 100, "{claims}");
    assert!(refused_with_air > 10, "{refused_with_air}");
}

#[test]
fn the_spawn_is_not_under_an_allowed_formation() {
    let patch = adder(in_patches);
    let planet = with(&[&patch]);
    let spawn = planet.spawn();
    assert!(planet.clear_of_formations(spawn, SPAWN_REACH));
    assert!(planet.clear_of_caves(spawn, SPAWN_REACH));
    // And the search reads the allowances: where the kind is allowed everywhere no place is
    // clear of it, the search falls through to a fallback, and the Spawn is still on land.
    let everywhere = with(&[&adder(anywhere)]);
    assert!(!everywhere.clear_of_formations(spawn, SPAWN_REACH));
    // Only the Formation rule is given up for that: the other safety rules still hold (#550).
    let fallback = crate::planet::spawn::find(&everywhere, machine::threads());
    assert_eq!(
        fallback.step,
        SpawnStep::Dropped(SafetyRule::Formation),
        "{}",
        fallback.step
    );
    assert!(everywhere.ground_height(fallback.point) >= 0.0);
    assert!(!everywhere.water_in_reach(fallback.point, SPAWN_REACH));
    assert!(everywhere.clear_of_caves(fallback.point, SPAWN_REACH));
    // The game's Planet allows none, so its Spawn has no Formation overhead.
    assert!(base().clear_of_formations(spawn, SPAWN_REACH));
}

#[test]
fn the_allowance_over_a_box_is_never_less_than_the_places_in_it() {
    // `allowed_near` holds the texels that a place within `grow` of the box can be over: checked
    // against points drawn from the grown box, where the kind's allowance is read one at a time.
    let patch = adder(in_patches);
    let map = planet().map();
    let sea = planet().sea_radius();
    let mut dice = Dice {
        seed: 0xa110,
        cube: [1, 2, 3],
        drawn: 0,
    };
    let (mut allowed, mut not_allowed) = (0, 0);
    for _ in 0..400 {
        let direction: [f64; 3] = [0; 3].map(|_| dice.between((-1.0, 1.0)));
        let length = distance(direction);
        if length < 0.3 {
            continue;
        }
        let up = direction.map(|c| c / length);
        let size = dice.between((200.0, 9000.0));
        let grow = dice.between((0.0, 6000.0));
        let low = up.map(|c| c * sea - size / 2.0);
        let high = low.map(|c| c + size);
        let corners: Vec<[f64; 3]> = (0..8)
            .map(|i| std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] }))
            .collect();
        let got = allowed_near(patch.as_ref(), map, &corners, grow);
        let any = (0..300).any(|_| {
            let p: [f64; 3] =
                std::array::from_fn(|a| low[a] - grow + dice.next() * (size + 2.0 * grow));
            // A point within `grow` of the box can be anywhere in its grown box: the box is grown
            // on every side, and its corners are on the ground's side of the sphere.
            let outside: [f64; 3] =
                std::array::from_fn(|a| (low[a] - p[a]).max(p[a] - high[a]).max(0.0));
            distance(outside) <= grow && patch.allowance(&Ground::new(map, "x", p)) > 0.0
        });
        if any {
            assert!(got, "{low:?} {size} {grow}");
            allowed += 1;
        } else {
            not_allowed += usize::from(!got);
        }
    }
    assert!(allowed > 20, "{allowed}");
    assert!(not_allowed > 10, "{not_allowed}");
}

/// The hash of the bricks round the balls, made by `threads` threads a piece at a time.
fn bricks_hash(planet: &Planet, threads: usize) -> u64 {
    let (land, shallow) = scenes();
    let coords: Vec<(usize, BrickCoord)> = land
        .iter()
        .chain(shallow)
        .take(8)
        .flat_map(|(a, _)| {
            (0..3).flat_map(move |level| {
                bricks_round(a, level, 40)
                    .into_iter()
                    .map(move |coord| (level, coord))
            })
        })
        .collect();
    let hashes = machine::par_pieces(coords.len(), threads, |k| {
        let (level, coord) = coords[k];
        let brick = planet.terrain(level, coord);
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..512usize {
            let voxel = brick.get([(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8]);
            let word = voxel.map_or(0xffff, |m| u64::from(m.0));
            hash = (hash ^ word).wrapping_mul(0x0000_0100_0000_01b3);
        }
        hash
    });
    hashes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, v| {
        (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

#[test]
fn the_bricks_with_formations_in_are_the_same_at_1_4_and_all_threads() {
    let (add, carve) = (adder(anywhere), carver(EVERYWHERE));
    let planet = with(&[&add, &carve]);
    let one = bricks_hash(&planet, 1);
    assert_eq!(one, bricks_hash(&planet, 4));
    assert_eq!(one, bricks_hash(&planet, machine::threads().max(16)));
    // And not what the base Planet has there.
    assert_ne!(one, bricks_hash(base(), 4));
}

/// The corners of the box of edge `size` centred on the sea level over the direction `up`.
fn box_over(planet: &Planet, up: [f64; 3], size: f64) -> Vec<[f64; 3]> {
    let low = up.map(|c| c * planet.sea_radius() - size / 2.0);
    let high = low.map(|c| c + size);
    (0..8)
        .map(|i| std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] }))
        .collect()
}

#[test]
fn a_box_wider_than_the_limit_is_taken_to_be_allowed_and_a_narrower_one_is_read() {
    // A kind that no texel allows: a box that is read says no, and one that is too wide to be read
    // says yes, a bound still. The limit is `MAX_BOX_TEXELS` texels across.
    let never = adder(nowhere);
    let planet = planet();
    let map = planet.map();
    let texel = TEXEL_EDGE * f64::from(map.radius()) / f64::from(map.size());
    // Over the middle of a face, which a box this wide stays within.
    let up = map.texel_direction(0, map.size() / 2, map.size() / 2);
    let limit = f64::from(MAX_BOX_TEXELS) * texel;
    let read = |size: f64| allowed_near(never.as_ref(), map, &box_over(planet, up, size), 0.0);
    assert!(!read(0.25 * limit), "a quarter of the limit is read");
    assert!(!read(0.5 * limit), "half of it is read");
    assert!(read(2.0 * limit), "twice the limit is not");
    assert!(read(4.0 * limit), "four times is not");
    // The limit is on the box grown by `grow` too.
    let grown = |grow: f64| {
        allowed_near(
            never.as_ref(),
            map,
            &box_over(planet, up, 0.25 * limit),
            grow,
        )
    };
    assert!(!grown(0.0));
    assert!(grown(2.0 * limit));
    // And a wide box is never less than the narrow one it holds: where the kind is allowed, the
    // answer is yes at every width.
    let patch = adder(anywhere);
    for size in [0.25 * limit, limit, 4.0 * limit] {
        assert!(allowed_near(
            patch.as_ref(),
            map,
            &box_over(planet, up, size),
            0.0
        ));
    }
}

#[test]
fn the_spawns_formation_question_reads_a_box_wider_than_the_limit() {
    // A small Planet's texels are small, so the ring's box grown by the warp and a kind's reach
    // is well over `MAX_BOX_TEXELS` across (at 25 km on the full map about 200 texels), and it
    // was taken to be allowed for that alone (#550). The same width on the test map takes a
    // reach of some km: here a kind that only the highest texel allows, asked about a box three
    // times the limit wide on another face.
    static PEAK: AtomicI16 = AtomicI16::new(0);
    fn on_the_peak(texel: &Texel) -> bool {
        texel.elevation >= PEAK.load(Ordering::Relaxed)
    }
    let base = planet();
    let map = base.map();
    let size = map.size();
    let (mut highest, mut peak_face) = (i16::MIN, 0);
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let elevation = map.texel(face, i, j).elevation;
                if elevation > highest {
                    (highest, peak_face) = (elevation, face);
                }
            }
        }
    }
    PEAK.store(highest, Ordering::Relaxed);
    let kind = adder(on_the_peak);
    let planet = with(&[&kind]);
    let map = planet.map();
    let up = map.texel_direction((peak_face + 1) % 6, size / 2, size / 2);
    let texel = TEXEL_EDGE * f64::from(map.radius()) / f64::from(size);
    let reach = 1.5 * f64::from(MAX_BOX_TEXELS) * texel;
    assert!(allowed_near(kind.as_ref(), map, &[up], reach), "the limit");
    assert!(planet.formations.none_allowed_over(map, &[up], reach));
    // Where a texel of the box does allow the kind, it is found.
    let everywhere = with(&[&adder(anywhere)]);
    assert!(
        !everywhere
            .formations
            .none_allowed_over(everywhere.map(), &[up], reach)
    );
}

#[test]
fn a_regions_top_takes_the_reach_of_an_added_kind_where_it_is_allowed_and_holds_its_shapes() {
    let across = f64::from(SPAWN_REACH + BRICK_SIZE) + REACH;
    let patch = adder(anywhere);
    let planet = with(&[&patch]);
    let reach = patch.reach_above().max(patch.reach_aside());
    assert!(reach > 0.0);
    let never = with(&[&adder(nowhere)]);
    let (land, shallow) = scenes();
    let mut checked = 0;
    for (ball, _) in land.iter().chain(shallow).take(10) {
        let up = ball.centre.map(|c| c / distance(ball.centre));
        let map = planet.map();
        let high = map.elevation_at(up).max(0.0);
        let spawn = up.map(|c| c * (planet.sea_radius() + high));
        let plain = planet.sea_radius() + high + f64::from(BRICK_SIZE);
        let base_top = base().region_top(high, spawn, across);
        let top = planet.region_top(high, spawn, across);
        // The base Planet's top is the brick above the highest ground and what its clusters and
        // trees add; a kind that is allowed adds its reach to the box only if that is more.
        assert!(base_top >= plain, "{base_top} {plain}");
        assert_eq!(top, base_top.max(plain + reach), "{ball:?}");
        // A kind that is allowed nowhere takes nothing.
        assert_eq!(never.region_top(high, spawn, across), base_top);
        // The top is above the ball that stands on the ground of the region.
        assert!(top >= distance(ball.centre) + ball.radius, "{ball:?}");
        checked += 1;
    }
    assert!(checked >= 6, "{checked} regions");
    // The region round the spawn is as tall as its top says, so that the balls' bricks are in it:
    // a brick over the top of the highest ball is not made.
    let spawn = planet.spawn();
    let region = planet.region(spawn, SPAWN_REACH);
    let (high, _) = (planet.heights_near(spawn, SPAWN_REACH).1, ());
    assert_eq!(region.top, planet.region_top(high, spawn, across));
}
