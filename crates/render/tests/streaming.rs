//! A Planet whose bricks are streamed in (`BrickStore::stream_from`) is drawn from what is resident,
//! with a coarser level standing in for what is not, and never a hole. A CPU oracle, the same
//! Planet with everything resident, says what a ray should hit, and the Planet's own Voxels say
//! how deep a ray may go before it does. No GPU needed.

use std::collections::HashMap;
use std::sync::OnceLock;

use brick_store::{Brick, BrickCoord, BrickStore, VOXELS_PER_METRE, VoxelCoord, children_from};
use planet_gen::formation::{ARCHES, LEANING_CLIFFS, SEA_STACKS};
use planet_gen::planet::{
    BARK_MATERIALS, CACTUS, COVER_MATERIALS, COVER_MAX_LEVEL, LEAF_MATERIALS, PLANT_MAX_LEVEL,
    Planet, WOOD, tangents,
};
use planet_gen::world_map::WorldMap;
use render::lod::{Bands, brick_distance};
use render::reference::{Hit, Ray, trace};
use render::scene::Bound;
use render::{Camera, Scene, camera};

const SEED: u64 = 0xB4A7_A9AC;
/// Levels above level 0 that the pyramid has: levels 0 to 13.
const PYRAMID: usize = 13;
/// The Guard of these tests is levels 11 to 13; the real one is 9 to 13.
const GUARD: std::ops::RangeInclusive<usize> = 11..=13;
const FLOOR: usize = 11;
/// Voxels around the spawn that the ring has: 8 m.
const RING: i32 = 160;
/// Level 1 from 128 Voxels, level 2 from 256, and so on: a scale that fits in a test.
const D0: f64 = 64.0;

type Guard = Vec<(usize, BrickCoord, Brick, bool)>;

struct World {
    planet: Planet,
    /// The Guard's bricks, made once.
    guard: OnceLock<Guard>,
    /// The same Planet without Plants: what the ground is, which the holes are measured against
    /// (a Plant is thinner than a stand-in's Voxel, and is not ground).
    bare: Planet,
    ground: [f64; 3],
}

thread_local! {
    /// The place a test has put the world at instead of the Spawn (see [`beside_a_formation`]).
    static SITE: std::cell::Cell<Option<&'static World>> = const { std::cell::Cell::new(None) };
}

fn world() -> &'static World {
    if let Some(site) = SITE.with(std::cell::Cell::get) {
        return site;
    }
    static WORLD: OnceLock<World> = OnceLock::new();
    WORLD.get_or_init(|| {
        let planet = Planet::new(WorldMap::for_tests(SEED));
        let ground = planet.spawn();
        let bare = Planet::new(WorldMap::for_tests(SEED)).without_plants();
        World {
            planet,
            guard: OnceLock::new(),
            bare,
            ground,
        }
    })
}

/// A world on the same Planet, with its ground at a standing Formation instead of at the Spawn
/// (#302): the first texel in the map's order where a standing kind is allowed and that has a
/// shape of one within 500 Voxels (25 m) of a point 400 Voxels (20 m) ahead of it, so that the
/// walk over it meets the Formation with the loader behind. The Spawn is clear of them by rule, so
/// without this no streaming test would draw one.
fn beside_a_formation() -> &'static World {
    static SITE: OnceLock<World> = OnceLock::new();
    SITE.get_or_init(|| {
        let planet = Planet::new(WorldMap::for_tests(SEED));
        let map = planet.map();
        let mut found = None;
        'scan: for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let direction = map.texel_direction(face, i, j);
                    let allowed = [LEANING_CLIFFS, ARCHES, SEA_STACKS].iter().any(|name| {
                        planet
                            .formations()
                            .allowed(name)
                            .is_some_and(|bits| bits.near(map, &[direction], 0.0))
                    });
                    if !allowed {
                        continue;
                    }
                    let up =
                        direction.map(|d| d / direction.iter().map(|c| c * c).sum::<f64>().sqrt());
                    if planet.ground_height(up) < 4.0 * VOXELS_PER_METRE {
                        continue;
                    }
                    // The top of what stands there: a Glacier's ice (#418) over the ground.
                    let top = planet.ground_height(up).max(map.fields_at(up).ice);
                    let at = up.map(|u| u * (planet.sea_radius() + top));
                    let (ahead, _) = tangents(up);
                    let middle: [f64; 3] = std::array::from_fn(|a| at[a] + ahead[a] * 400.0);
                    let (low, high) = (middle.map(|c| c - 500.0), middle.map(|c| c + 500.0));
                    if !planet
                        .formations()
                        .adds_near(map, low, high, 1.0)
                        .is_empty()
                    {
                        found = Some(at);
                        break 'scan;
                    }
                }
            }
        }
        let ground = found.expect("a standing Formation on the test Planet");
        world_at(planet, ground)
    })
}

/// A world on the same Planet with its ground on a Glacier (#418), so that the walk is on the ice:
/// the first texel in the map's order with 10 m of ice or more.
fn on_a_glacier() -> &'static World {
    static SITE: OnceLock<World> = OnceLock::new();
    SITE.get_or_init(|| {
        let planet = Planet::new(WorldMap::for_tests(SEED));
        let map = planet.map();
        let ground = map
            .glaciers()
            .texels()
            .find_map(|(face, i, j, _)| {
                let up = unit(map.texel_direction(face, i, j));
                let ice = map.fields_at(up).ice;
                (ice > planet.ground_height(up) + 10.0 * VOXELS_PER_METRE)
                    .then(|| up.map(|u| u * (planet.sea_radius() + ice)))
            })
            .expect("a Glacier on the test Planet");
        world_at(planet, ground)
    })
}

/// The world of `planet` with its ground at `ground`.
fn world_at(planet: Planet, ground: [f64; 3]) -> World {
    World {
        planet,
        guard: OnceLock::new(),
        bare: Planet::new(WorldMap::for_tests(SEED)).without_plants(),
        ground,
    }
}

/// Puts the thread's world back at the Spawn when dropped, however a walk elsewhere ends.
struct At;

impl At {
    fn site(world: &'static World) -> At {
        SITE.with(|s| s.set(Some(world)));
        At
    }
}

impl Drop for At {
    fn drop(&mut self) {
        SITE.with(|s| s.set(None));
    }
}

fn bands() -> Bands {
    Bands::with_d0(D0)
}

fn bound() -> Bound {
    Bound {
        centre: [0; 3],
        radius: world().planet.max_radius(),
    }
}

/// The Planet with everything resident: the ring, and every other brick read as the Planet gives it
/// when it is asked for.
fn oracle_store() -> BrickStore {
    let w = world();
    w.planet.crust_around(w.ground, RING, PYRAMID)
}

/// The Planet as the client has it right after the spawn: the ring and the Guard, and nothing else.
fn spawned_store() -> BrickStore {
    spawned_from(oracle_store())
}

/// [`spawned_store`] made of `store`, an [`oracle_store`] that nothing has changed: a test that
/// needs both gives it a copy of its oracle's, so that the ring is generated once.
fn spawned_from(mut store: BrickStore) -> BrickStore {
    let w = world();
    for (level, coord, brick, solid) in w
        .guard
        .get_or_init(|| planet_gen::test_cache::guard(&w.planet, GUARD))
    {
        store.hold(*level, *coord, brick.clone(), *solid);
    }
    store.stream_from(FLOOR);
    store
}

/// Loads, a few at a time, what the scene is waiting for: what a loader does, with nothing but
/// the calling thread.
#[derive(Default)]
struct Loader {
    pending: Vec<(usize, BrickCoord)>,
    resident: Vec<(usize, BrickCoord)>,
    generated: usize,
}

impl Loader {
    /// Holds the children of the `most` nearest bricks `camera` has asked for. Returns how many
    /// bricks it did that for.
    fn pump(
        &mut self,
        store: &mut BrickStore,
        scene: &mut Scene,
        camera: [f64; 3],
        most: usize,
    ) -> usize {
        self.pending.extend(scene.take_wanted());
        let near = |&(l, c): &(usize, BrickCoord)| brick_distance(camera, l, c);
        self.pending.sort_by(|a, b| near(b).total_cmp(&near(a)));
        let source = store.source().expect("a source");
        let mut done = Vec::new();
        for _ in 0..most {
            let Some((level, coord)) = self.pending.pop() else {
                break;
            };
            let bricks = children_from(&*source, level, coord, |c| store.holds(level - 1, c));
            self.generated += 8;
            store.hold_children(level, coord, bricks);
            done.push((level, coord));
        }
        scene.arrive(store, &done).unwrap();
        self.resident.extend(&done);
        done.len()
    }

    fn idle(&self, scene: &Scene) -> bool {
        self.pending.is_empty() && scene.waiting() == 0
    }
}

/// A camera 4 m over the ground, `along` Voxels ahead of the spawn.
fn camera_at(along: f64) -> Camera {
    camera_over(along, 4.0)
}

/// A camera `metres` over the ground, `along` Voxels ahead of the spawn.
fn camera_over(along: f64, metres: f64) -> Camera {
    let ground = world().ground;
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = ground.map(|c| c / length);
    let (ahead, _) = tangents(up);
    let position =
        std::array::from_fn(|a| ground[a] + up[a] * metres * VOXELS_PER_METRE + ahead[a] * along);
    let mut camera = Camera::looking_at(position, std::array::from_fn(|a| position[a] + ahead[a]));
    camera.carry_up(position);
    camera
}

/// Rays from `camera` all round, from steeply down to a little above the horizon.
fn fan(camera: &Camera) -> Vec<Ray> {
    let up = camera.horizon_up;
    let (ahead, aside) = tangents(up);
    let (cell, origin) = camera::split(camera.position);
    let mut rays = Vec::new();
    for azimuth in (0..360).step_by(20) {
        for pitch in [-70.0f64, -35.0, -15.0, -6.0, -2.5, -1.0, 0.0, 2.0] {
            let (a, p) = (f64::from(azimuth).to_radians(), pitch.to_radians());
            let dir = std::array::from_fn(|k| {
                p.cos() * (a.cos() * ahead[k] + a.sin() * aside[k]) + p.sin() * up[k]
            });
            rays.push(Ray {
                cell,
                origin,
                dir: dir.map(|c: f64| c as f32),
            });
        }
    }
    rays
}

/// Rays that hit further than this many Voxels of the level they hit in beyond the first solid
/// Voxel of the Planet along them have gone through ground: a coarse stand-in may be that fat
/// (up to half a coarse Voxel of ground is missed where it is sampled at the middle), but not
/// more. The landform model's ground (#290) is steeper where the flight at 20 m/s crosses the
/// test Planet's Spawn: a ray that grazes a slope there went 4.86 coarse Voxels through ground
/// (a level 7 stand-in 622 Voxels late, on a ray rising 11 degrees from the ground ahead of a
/// camera 4 m over it), so 6 is held: measured plus a quarter, and not 4.
const DEEPER: f64 = 6.0;

/// Rays further than this many Voxels are not checked against the Planet's Voxels, which takes a
/// step for each Voxel along them.
const TRUTH_REACH: f64 = 1500.0;

/// The first Voxel of level 0 along the ray that `solid` says is solid, by stepping Voxel to
/// Voxel: its distance from the ray's origin and where it is, if it is within `max`.
fn first_solid(
    ray: &Ray,
    max: f64,
    mut solid: impl FnMut([i32; 3]) -> bool,
) -> Option<(f64, [i32; 3])> {
    let origin: [f64; 3] =
        std::array::from_fn(|a| f64::from(ray.cell[a]) + f64::from(ray.origin[a]));
    let dir = ray.dir.map(f64::from);
    let mut cell = origin.map(|c| c.floor() as i32);
    let step = dir.map(|d| if d > 0.0 { 1 } else { -1 });
    let mut next: [f64; 3] = std::array::from_fn(|a| {
        if dir[a].abs() < 1e-12 {
            f64::INFINITY
        } else {
            (f64::from(cell[a] + i32::from(dir[a] > 0.0)) - origin[a]) / dir[a]
        }
    });
    let delta = dir.map(|d| {
        if d.abs() < 1e-12 {
            f64::INFINITY
        } else {
            1.0 / d.abs()
        }
    });
    let mut t = 0.0;
    while t <= max {
        if solid(cell) {
            return Some((t, cell));
        }
        let axis = (0..3).min_by(|&i, &j| next[i].total_cmp(&next[j])).unwrap();
        t = next[axis];
        cell[axis] += step[axis];
        next[axis] += delta[axis];
    }
    None
}

/// The first solid Voxel of level 0 of the Planet (`Planet::voxel`) along the ray, within `max`.
fn truth(ray: &Ray, max: f64) -> Option<(f64, [i32; 3])> {
    let planet = &world().bare;
    first_solid(ray, max, |cell| planet.voxel(VoxelCoord(cell)).is_some())
}

/// The level of the brick that stands where the Voxel of level 0 at `voxel` is, drawn or air.
fn level_standing(scene: &Scene, voxel: [i32; 3]) -> Option<usize> {
    scene
        .level_at(voxel)
        .or_else(|| scene.whole_level_at(voxel))
}

/// The first solid Voxel along the ray of the Planet **as the scene draws it**, within `max`: each
/// place along the ray is the Planet at the level of the brick that stands there (the Voxel of
/// level 0 where none does). Returns its distance and that level.
fn truth_as_drawn(scene: &Scene, ray: &Ray, max: f64) -> Option<(f64, usize)> {
    let planet = &world().bare;
    let mut bricks = HashMap::new();
    let found = first_solid(ray, max, |cell| match level_standing(scene, cell) {
        Some(level) if level > 0 => {
            let voxel = VoxelCoord(cell.map(|c| c >> level));
            bricks
                .entry((level, voxel.brick()))
                .or_insert_with(|| planet.coarse_brick(level, voxel.brick()))
                .get(voxel.local())
                .is_some()
        }
        _ => planet.voxel(VoxelCoord(cell)).is_some(),
    });
    found.map(|(t, cell)| (t, level_standing(scene, cell).unwrap_or(0)))
}

/// Panics on a ray that the scene hits deeper than the first solid Voxel of the Planet along it
/// (see [`DEEPER`]): ground that is not drawn, a hole in the surface that shows what is under it.
/// A ray that grazes a slope can go a long way on a coarse stand-in, so this is for the rays of a
/// camera over the ground, as the walk's and the flight's are. Returns how many rays it compared
/// with the Planet: those that hit within reach, from a camera that is not inside the ground.
///
/// With `stand_ins` (the oracle's scene, for a scene mid-walk), a ray that goes past that Voxel
/// where a brick coarser than the oracle's stands is judged at the levels that are drawn
/// (#418): it is a hole only if it goes deeper than the first solid Voxel of the Planet as it
/// is drawn ([`truth_as_drawn`]). A coarse Voxel is the Planet at its middle, so a ray that grazes
/// a slope passes through ground that the finer level has; a stand-in that lacks what the Planet
/// has at its own level is still a hole.
fn not_deeper_than_the_planet(
    scene: &Scene,
    rays: &[Ray],
    label: &str,
    stand_ins: Option<&Scene>,
) -> usize {
    let mut compared = 0;
    for ray in rays {
        let Some(got) = trace(scene, ray) else {
            continue;
        };
        let t = f64::from(got.t);
        if t > TRUTH_REACH {
            continue;
        }
        // A camera inside the ground has no surface to hit: the first Voxel is its own.
        let Some((first, at)) = truth(ray, t + 1.0).filter(|&(first, _)| first > 0.0) else {
            continue;
        };
        compared += 1;
        let level = scene
            .level_at(got.voxel)
            .expect("a hit is in a drawn brick");
        if t - first <= DEEPER * f64::from(1u32 << level) {
            continue;
        }
        let stand_in = stand_ins.is_some_and(|oracle| {
            level_standing(scene, at)
                .zip(level_standing(oracle, at))
                .is_some_and(|(there, want)| there > want)
        });
        if stand_in
            && truth_as_drawn(scene, ray, t + 1.0)
                .is_none_or(|(drawn, l)| t - drawn <= DEEPER * f64::from(1u32 << l))
        {
            continue;
        }
        panic!(
            "{label}: a hole: the scene hits level {level} at {t:.1}, the Planet's first Voxel along the ray is at {first:.1}, where level {:?} is drawn ({ray:?})",
            level_standing(scene, at)
        );
    }
    compared
}

/// The finest level of the oracle's at which a ray may show sky past a far tip (see
/// [`is_far_tip`]). The measured case is a level 10 Voxel of a mountain tip, 77,463 Voxels (3.9 km)
/// away, that the level 11 stand-in does not have. The level 10 boundary is at 65,536 Voxels in
/// these tests (`D0` is 64), and with the bands' 5% margin (`HYSTERESIS`) level 10 can start at
/// about 62,260 Voxels, so nothing nearer is let through; in the game it starts about 50 km away.
const FAR_TIP_LEVEL: usize = 10;

/// The far tips that one check of the fan's 144 rays may have: the one that was measured.
const FAR_TIPS_A_CHECK: usize = 1;

/// Whether a ray that the oracle hits at `want`, and that the scene shows as sky, is a far tip that
/// the stand-in does not have (#673; the real fix is to be weighed in #563). A coarse Voxel is the
/// Planet at its middle, so a thin mountain tip that a level has can be air one level up. The levels
/// are the oracle's and the scene's where `want` is, and [`far_tip`] has the rule; anything else is
/// a hole. The Planet's own brick is asked, not the scene's, so a brick that is wrongly missing is
/// still a hole.
fn is_far_tip(scene: &Scene, oracle: &Scene, ray: &Ray, want: &Hit) -> bool {
    let Some(want_level) = oracle.level_at(want.voxel) else {
        return false;
    };
    let Some(there) = level_standing(scene, want.voxel) else {
        return false;
    };
    far_tip(
        want_level,
        there,
        || !solid_at(there, want.voxel),
        || truth_as_drawn(scene, ray, leaves_the_planet(ray)).is_none(),
    )
}

/// The far-tip rule. All of these must hold:
///
/// - the oracle draws the hit at `FAR_TIP_LEVEL` or coarser, so it is far;
/// - the scene draws exactly one level coarser there;
/// - `air_there`: the Planet's own brick at that coarser level is air at the hit;
/// - `nothing_along_the_ray`: the Planet as the scene draws it has nothing solid anywhere along the
///   ray, so no ground behind the tip is missing either.
///
/// The two answers are asked only when the levels allow it, as the second walks the whole ray.
fn far_tip(
    want_level: usize,
    there: usize,
    air_there: impl FnOnce() -> bool,
    nothing_along_the_ray: impl FnOnce() -> bool,
) -> bool {
    want_level >= FAR_TIP_LEVEL && there == want_level + 1 && air_there() && nothing_along_the_ray()
}

/// Counts one more far tip of a check, and panics past `FAR_TIPS_A_CHECK`.
fn count_far_tip(far_tips: &mut usize, label: &str) {
    *far_tips += 1;
    assert!(
        *far_tips <= FAR_TIPS_A_CHECK,
        "{label}: a hole: {far_tips} rays show sky past a far tip"
    );
}

/// Whether the Planet's own brick of mip `level` is solid where the Voxel of level 0 at `voxel` is.
fn solid_at(level: usize, voxel: [i32; 3]) -> bool {
    let voxel = VoxelCoord(voxel.map(|c| c >> level));
    world()
        .planet
        .coarse_brick(level, voxel.brick())
        .get(voxel.local())
        .is_some()
}

/// How far along the ray it leaves the ball that has the whole Planet in it.
fn leaves_the_planet(ray: &Ray) -> f64 {
    let origin: [f64; 3] =
        std::array::from_fn(|a| f64::from(ray.cell[a]) + f64::from(ray.origin[a]));
    let along: f64 = (0..3).map(|a| origin[a] * f64::from(ray.dir[a])).sum();
    let square: f64 = origin.iter().map(|c| c * c).sum();
    let radius = f64::from(world().planet.max_radius());
    -along + (along * along - square + radius * radius).max(0.0).sqrt()
}

/// What the scene hits that the oracle does, ray by ray. Panics on a ray that the oracle hits and
/// the scene does not (a hole), or that the scene hits in a brick of a finer level than the
/// oracle draws there (the scene may hit a coarse brick where the oracle's finer ones are air, a
/// stand-in that is too fat, but never a finer one than the oracle).
/// Nor may the scene hit deeper than the Planet's own first Voxel along the ray (see
/// [`not_deeper_than_the_planet`]), which the oracle's picture might be wrong about too.
/// With `fresh` false (a live scene mid-walk) a finer brick than the oracle's is allowed: the live
/// scene keeps a brick at the level it had within the hysteresis of a boundary, and where the
/// ground the walk crosses has a boundary under the ray (the Spawn of #293's last choice) it does.
/// A Plant that a brick above `PLANT_MAX_LEVEL` does not have (ADR 0002: a stand-in coarser than
/// that has no shapes, the canopy tints its ground instead) is the one miss that is allowed, and
/// only where the oracle hit a Plant: the ray goes on to sky or ground behind it, in a brick that
/// is above that level. They are counted, and the caller bounds them. Any other ray that the oracle
/// hits and the scene does not is a hole, and so is a Plant missed in a brick at or below the level.
/// With `by_level` (the Formation walk mid-walk), the depth of a ray past a stand-in is judged at
/// the levels drawn (see [`not_deeper_than_the_planet`]), and a ray may show sky past a far tip
/// ([`is_far_tip`]), `FAR_TIPS_A_CHECK` rays at most.
/// Returns what the comparison counted.
fn compare(
    scene: &Scene,
    oracle: &Scene,
    camera: &Camera,
    label: &str,
    fresh: bool,
    by_level: bool,
) -> Counts {
    compare_rays(scene, oracle, &fan(camera), label, fresh, by_level)
}

/// [`compare`] on the given rays (a test of the far-tip rule uses one).
fn compare_rays(
    scene: &Scene,
    oracle: &Scene,
    rays: &[Ray],
    label: &str,
    fresh: bool,
    by_level: bool,
) -> Counts {
    let mut counts = Counts {
        compared: not_deeper_than_the_planet(scene, rays, label, by_level.then_some(oracle)),
        ..Counts::default()
    };
    for ray in rays {
        let Some(want) = trace(oracle, ray) else {
            continue;
        };
        counts.hits += 1;
        let oracle_level = oracle.level_at(want.voxel);
        // Ground cover (#273) has all its kinds to `COVER_MAX_LEVEL` only (bushes and shrubs go
        // further, #790): a Voxel of the oracle's that is
        // a clump's (`Planet::cover_at`, at the Voxel's own level), or of a Material that only
        // ground cover is made of (the blades of grass fur, #434, are made with the ground and are
        // no clump's), is counted apart from the trees': a brick above that level has no tufts,
        // and that is thin tufts, not trees lost.
        let cover = is_plant(want.material)
            && (COVER_MATERIALS.iter().any(|m| m.0 == want.material)
                || oracle_level.is_some_and(|o| is_cover(want.voxel, o)));
        counts.plant_hits += usize::from(is_plant(want.material) && !cover);
        counts.cover_hits += usize::from(cover);
        let formation_hit = oracle_level.is_some_and(|o| is_formation(want.voxel, o));
        counts.formation_hits += usize::from(formation_hit);
        let got = trace(scene, ray);
        // A Plant that the scene's brick is too coarse to have: the ray hits what is behind it, or
        // nothing, and the brick at the Plant's Voxel is above the last level with shapes.
        if is_plant(want.material)
            && got
                .as_ref()
                .is_none_or(|g| !is_plant(g.material) && g.t > want.t + 1.0)
        {
            // (An air brick draws nothing, so its level is the one it is whole at.)
            let there = scene
                .level_at(want.voxel)
                .or_else(|| scene.whole_level_at(want.voxel));
            // Too coarse to have it: above the last level with shapes (of the cover, for a clump's
            // Voxel), or (a stand-in mid-walk) coarser than the brick that the oracle has there, a
            // Voxel that a trunk is thinner than.
            assert!(
                there.is_some_and(|level| {
                    level > PLANT_MAX_LEVEL
                        || oracle_level.is_some_and(|o| level > o)
                        || (cover && level > COVER_MAX_LEVEL)
                }),
                "{label}: a Plant is missed in a brick of level {there:?} (the oracle's is {oracle_level:?}, and the last with shapes is {PLANT_MAX_LEVEL}): the oracle hits material {} at {:?} and the scene {got:?} ({ray:?})",
                want.material,
                want.t
            );
            if cover {
                counts.cover_missed += 1;
            } else {
                counts.plants_missed += 1;
            }
            if got.is_none() {
                continue;
            }
        }
        // A standing Formation (#302) that the scene's brick is too coarse to have: a stand-in
        // coarser than the oracle's brick (a catch-up) has the Formations that are 4 Voxels of its
        // level across or more (thickened, or the 1.5x volume rule), and loses a smaller one, as it
        // does a Plant's trunk; and a brick above level 10 has none, nor a leaning cliff one above
        // level 9 (`Kind::seen_at`). Where the
        // oracle's Voxel is a Formation's, in a coarser brick of the scene, it is counted and the
        // caller bounds them; the levels' own rules are tested in `planet-gen` (`standing_tests`).
        if got.is_none() && oracle_level.is_some_and(|o| is_formation(want.voxel, o)) {
            let there = scene
                .level_at(want.voxel)
                .or_else(|| scene.whole_level_at(want.voxel));
            assert!(
                there.is_some_and(|level| oracle_level.is_none_or(|o| level > o)),
                "{label}: a Formation is missed in a brick of level {there:?} (the oracle's is {oracle_level:?}): the oracle hits {want:?} ({ray:?})",
            );
            counts.formations_missed += 1;
            continue;
        }
        let Some(got) = got else {
            if by_level && is_far_tip(scene, oracle, ray, &want) {
                println!(
                    "{label}: a far tip: the oracle's level {oracle_level:?} at t {:.1}, drawn at level {:?} as sky ({ray:?})",
                    want.t,
                    level_standing(scene, want.voxel)
                );
                count_far_tip(&mut counts.far_tips, label);
                continue;
            }
            panic!(
                "{label}: a hole: the oracle hits at {want:?} and the scene is sky ({ray:?}); levels {:?} (scene) {oracle_level:?} (oracle), formation {}",
                scene.level_at(want.voxel),
                oracle_level.is_some_and(|o| is_formation(want.voxel, o))
            )
        };
        let level = scene
            .level_at(got.voxel)
            .expect("a hit is in a drawn brick");
        // Where the oracle draws nothing, the scene's brick has no finer one to be compared to.
        if let Some(there) = oracle.level_at(got.voxel) {
            assert!(
                !fresh || level >= there,
                "{label}: the scene hits level {level}, finer than the oracle's {there} there ({ray:?})"
            );
            counts.coarser += usize::from(level > there);
        }
    }
    counts
}

/// What a [`compare`] counted.
#[derive(Default, Debug)]
struct Counts {
    /// Rays that hit in the oracle.
    hits: usize,
    /// Rays that the scene hits in a coarser brick than the oracle's.
    coarser: usize,
    /// Rays that were compared with the Planet's Voxels.
    compared: usize,
    /// Rays that hit a Plant in the oracle, in a brick of the scene that is too coarse to have it.
    plants_missed: usize,
    /// The rays that hit a Plant (a tree, a cactus, a log) in the oracle.
    plant_hits: usize,
    /// The rays that hit ground cover in the oracle (#273).
    cover_hits: usize,
    /// Rays that hit ground cover in the oracle, in a brick of the scene above `COVER_MAX_LEVEL`
    /// (the only miss of it that is allowed).
    cover_missed: usize,
    /// Rays that hit a standing Formation's Voxel in the oracle, in a brick of the scene that is
    /// coarser than the oracle's and too coarse to have it (#302): the only miss of one allowed.
    formations_missed: usize,
    /// Rays that hit a standing Formation's Voxel in the oracle (#302).
    formation_hits: usize,
    /// Rays that hit in the oracle and show sky past a far tip ([`is_far_tip`]).
    far_tips: usize,
}

/// Whether the Voxel of level `level` that holds the Voxel of level 0 at `voxel` is one that an added
/// shape of a standing kind may cover, as the Planet has it (the point that brick samples, and a
/// margin of the Voxel's size, for the thickening of a thin one at a coarse level).
fn is_formation(voxel: [i32; 3], level: usize) -> bool {
    let planet = &world().planet;
    let size = f64::from(1u32 << level);
    let point = voxel.map(|c| (f64::from(c) / size).floor() * size + (size - 1.0) / 2.0);
    !planet
        .formations()
        .adds_near(planet.map(), point, point, size)
        .is_empty()
}

/// Whether the Material is one of a Plant's, the ground cover's included.
fn is_plant(material: u16) -> bool {
    [WOOD, CACTUS]
        .iter()
        .chain(&BARK_MATERIALS)
        .chain(&LEAF_MATERIALS)
        .chain(&COVER_MATERIALS)
        .any(|m| m.0 == material)
}

/// Whether the Voxel of level `level` that holds the Voxel of level 0 at `voxel` is a clump of
/// ground cover's, as the Planet has it (`Planet::cover_at`, at the point that brick samples it).
fn is_cover(voxel: [i32; 3], level: usize) -> bool {
    let size = f64::from(1u32 << level);
    let point = voxel.map(|c| {
        let index = (f64::from(c) / size).floor();
        index * size + (size - 1.0) / 2.0
    });
    world().planet.cover_at(point, size)
}

#[test]
fn the_horizon_has_no_sky_gaps_right_after_spawn() {
    let store = spawned_store();
    // 40 m from the Spawn (25 m before #293's review chose the Biomes by a weight on the moisture
    // and a snowline, which moved the test Planet's Spawn: no ray ended in a stand-in at 20 to 35 m): from the Spawn itself, on this Planet's ground (with its detail), the ground
    // within the ring hides all that is beyond it, so no ray ends in a stand-in and the test would
    // have nothing to compare.
    // At 30 m up (4 m before #302: the Spawn is clear of the standing Formations, which moved it
    // into a hollow of the 40 km Planet whose rim hides all that is beyond it from 4 m, 8 m and
    // up to 20 m: 2 rays reached 100 m at 4 m, 27 reach it at 30 m).
    let camera = camera_over(800.0, 30.0);
    let scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let oracle_store = oracle_store();
    let oracle = Scene::rings(&oracle_store, camera.position, bands(), bound()).unwrap();
    // Nothing but the Guard is refined: the rays are drawn from coarse bricks.
    assert!(scene.waiting() > 0);
    let Counts { hits, coarser, .. } =
        compare(&scene, &oracle, &camera, "after spawn", true, false);
    // The rays that go on to the horizon are among them: the ground is hit hundreds of metres
    // away, and the oracle is not looking at sky either.
    let far = fan(&camera)
        .into_iter()
        .filter_map(|ray| trace(&oracle, &ray))
        .filter(|hit| f64::from(hit.t) > 100.0 * VOXELS_PER_METRE)
        .count();
    assert!(far >= 10, "{far} rays reach a hundred metres");
    // (113 on the 40 km Planet: the Spawn of its ground, which has its detail, has hills in some
    // of the fan; the smooth sphere had 120 or more.)
    assert!(hits >= 100, "{hits} rays hit the ground");
    assert!(coarser > 0, "{coarser} of {hits} are stand-ins");
}

#[test]
fn walking_at_5_m_per_s_while_the_loader_keeps_up_a_little_at_a_time_leaves_no_hole() {
    walk_without_a_hole(false, Some(COVER_MISSED_OF_40), SPAWN_SETTLED_COMPARED);
}

/// The ground cover that the 5 m/s walk may miss, in fortieths of the rays that hit: a limit of
/// its own, apart from the trees' 1 in 16. It is today's level, so that it cannot get worse
/// unnoticed: 346 of 1605 hits since grass grew fur blades (#569), and 9 in 40 is 361. A run
/// gives the same count every time; the room of 15 rays is about one standard deviation of a
/// count that size (16), for a change that moves the grass under the walk and no more.
const COVER_MISSED_OF_40: usize = 9;

/// The least rays that the settled scene at the end of a walk must have compared with the bare
/// Planet. At the Spawn, grass and trees cover nearly all the ground that the rays see: 8 of 131
/// hits reach bare ground.
const SPAWN_SETTLED_COMPARED: usize = 5;
/// The same for the walks elsewhere (75 at the standing Formation).
const SETTLED_COMPARED: usize = 21;

/// The same walk, from a place with a standing Formation ahead of it (#302): the Formations' reach
/// in `air_below` and `region_top`, the thickened far shapes and the coarse bricks of the cliffs
/// are in the scene and the oracle both, and the stepped bench's hole check that CI gates on is
/// on the test Planet without them.
#[test]
fn walking_toward_a_standing_formation_while_the_loader_keeps_up_leaves_no_hole() {
    let _at = At::site(beside_a_formation());
    walk_without_a_hole(true, None, SETTLED_COMPARED);
}

#[test]
fn walking_on_a_glacier_while_the_loader_keeps_up_leaves_no_hole() {
    let _at = At::site(on_a_glacier());
    let ground = world().ground;
    let ice = world().planet.map().fields_at(unit(ground)).ice;
    assert!(
        ice > world().planet.ground_height(unit(ground)),
        "not on the ice"
    );
    walk_without_a_hole(false, None, SETTLED_COMPARED);
}

/// The Formation walk's rule for a stand-in (#418) still finds a real hole: a scene mid-walk has
/// stand-ins dug out of it, brick by brick under the rays that hit them, until a ray goes through
/// into what is under it, past a place where a stand-in coarser than the oracle's stands.
#[test]
#[should_panic(expected = "a hole")]
fn a_hole_dug_in_a_stand_in_is_still_a_hole_when_judged_at_the_level_drawn() {
    let mut store = spawned_store();
    let oracle_store = oracle_store();
    let camera = camera_at(0.0);
    let position = camera.position;
    let mut scene = Scene::rings(&store, position, bands(), bound()).unwrap();
    let oracle = Scene::rings(&oracle_store, position, bands(), bound()).unwrap();
    let mut loader = Loader::default();
    for _ in 0..40 {
        loader.pump(&mut store, &mut scene, position, 6);
    }
    let mut holed = Scene::rings(&store, position, bands(), bound()).unwrap();
    let through = fan(&camera).into_iter().find(|ray| {
        let Some(hit) = trace(&holed, ray) else {
            return false;
        };
        let level = holed.level_at(hit.voxel).expect("a drawn brick");
        // A small stand-in's brick: digging it leaves the ground beyond it.
        if level > 6 || oracle.level_at(hit.voxel).is_none_or(|want| level <= want) {
            return false;
        }
        let coord = BrickCoord(hit.voxel.map(|c| c >> (level + 3)));
        store.hold(level, coord, Brick::AIR, false);
        holed = Scene::rings(&store, position, bands(), bound()).unwrap();
        let Some(got) = trace(&holed, ray) else {
            return false;
        };
        let t = f64::from(got.t);
        let deep = DEEPER * f64::from(1u32 << holed.level_at(got.voxel).expect("a drawn brick"));
        t <= TRUTH_REACH
            && truth(ray, t).is_some_and(|(first, at)| {
                first > 0.0
                    && t - first > deep
                    && level_standing(&holed, at) > level_standing(&oracle, at)
            })
    });
    let ray = through.expect("no ray went through a dug stand-in");
    not_deeper_than_the_planet(&holed, &[ray], "dug", Some(&oracle));
}

/// `store` with the bricks that `ray` hits dug to air, one at a time, until the scene shows sky
/// there: that scene, or `None` if it takes more than 48 bricks.
fn dug_to_sky(store: &BrickStore, position: [f64; 3], ray: &Ray) -> Option<Scene> {
    let mut store = store.clone();
    let mut scene = Scene::rings(&store, position, bands(), bound()).unwrap();
    for _ in 0..48 {
        let Some(hit) = trace(&scene, ray) else {
            return Some(scene);
        };
        let level = scene
            .level_at(hit.voxel)
            .expect("a hit is in a drawn brick");
        let coord = BrickCoord(hit.voxel.map(|v| v >> (level + 3)));
        store.hold(level, coord, Brick::AIR, false);
        scene = Scene::rings(&store, position, bands(), bound()).unwrap();
    }
    trace(&scene, ray).is_none().then_some(scene)
}

/// The far-tip rule (#673) still fails where it must, at the standing Formation right after spawn:
///
/// - ground that is missing far away, where the Planet has it solid at the level drawn;
/// - a near miss. First a natural one that is like a far tip at the Planet (a stand-in that is air
///   where the Planet's finer level is solid, and nothing behind it) but nearer than the distance
///   floor. None right after spawn is one level apart, so the step refuses it too; the floor on its
///   own is tested in `the_far_tip_rule_refuses_when_any_one_of_its_conditions_fails`. The natural
///   ones are all on the Formation, which the walk counts on its own, so then one on the ground: a
///   hole dug near the camera.
#[test]
fn a_hole_in_ground_or_a_near_miss_still_fails_when_far_tips_are_allowed() {
    let _at = At::site(beside_a_formation());
    let oracle_store = oracle_store();
    let store = spawned_from(oracle_store.clone());
    let camera = camera_at(0.0);
    let position = camera.position;
    let oracle = Scene::rings(&oracle_store, position, bands(), bound()).unwrap();
    let scene = Scene::rings(&store, position, bands(), bound()).unwrap();
    // The rays that the oracle hits in a finer brick than the scene's, nearest hit first.
    let mut stand_ins: Vec<(Ray, Hit, usize, usize)> = fan(&camera)
        .into_iter()
        .filter_map(|ray| {
            let want = trace(&oracle, &ray)?;
            let level = oracle.level_at(want.voxel)?;
            let there = level_standing(&scene, want.voxel)?;
            (there > level && !is_plant(want.material)).then_some((ray, want, level, there))
        })
        .collect();
    stand_ins.sort_by(|a, b| a.1.t.total_cmp(&b.1.t));
    let ground = |want: &Hit, level: usize| !is_formation(want.voxel, level);

    let (holed, ray, want) = stand_ins
        .iter()
        .filter(|&&(_, want, level, there)| {
            level >= FAR_TIP_LEVEL && ground(&want, level) && solid_at(there, want.voxel)
        })
        .find_map(|&(ray, want, ..)| Some((dug_to_sky(&store, position, &ray)?, ray, want)))
        .expect("a far ground ray to dig a hole in");
    assert!(!is_far_tip(&holed, &oracle, &ray, &want));
    assert_hole(&holed, &oracle, &ray, &format!("far ground, t {}", want.t));

    let (ray, want, level, there) = stand_ins
        .iter()
        .copied()
        .find(|&(ray, want, level, there)| {
            level < FAR_TIP_LEVEL
                && !solid_at(there, want.voxel)
                && trace(&scene, &ray).is_none()
                && truth_as_drawn(&scene, &ray, leaves_the_planet(&ray)).is_none()
        })
        .expect("a near ray that shows sky past a stand-in");
    println!(
        "near miss: level {level} at t {}, drawn at level {there}",
        want.t
    );
    assert!(!is_far_tip(&scene, &oracle, &ray, &want));

    let (holed, ray, want) = stand_ins
        .iter()
        .filter(|&&(_, want, level, _)| level < FAR_TIP_LEVEL && ground(&want, level))
        .find_map(|&(ray, want, ..)| Some((dug_to_sky(&store, position, &ray)?, ray, want)))
        .expect("a near ground ray to dig a hole in");
    assert!(!is_far_tip(&holed, &oracle, &ray, &want));
    assert_hole(&holed, &oracle, &ray, &format!("near ground, t {}", want.t));
}

/// Each condition of the far-tip rule on its own: with the others held, it alone refuses.
#[test]
fn the_far_tip_rule_refuses_when_any_one_of_its_conditions_fails() {
    let yes = || true;
    let no = || false;
    assert!(far_tip(10, 11, yes, yes), "all conditions hold");
    assert!(far_tip(11, 12, yes, yes), "coarser than the floor too");
    assert!(!far_tip(9, 10, yes, yes), "level 9 is too near");
    assert!(!far_tip(10, 10, yes, yes), "no stand-in");
    assert!(!far_tip(11, 10, yes, yes), "a finer stand-in");
    assert!(!far_tip(10, 12, yes, yes), "two levels coarser");
    assert!(!far_tip(10, 11, no, yes), "solid at the coarser level");
    assert!(!far_tip(10, 11, yes, no), "something solid along the ray");
}

/// The limit is `FAR_TIPS_A_CHECK` (one) far tip a check: the first passes, the second is a hole.
#[test]
#[should_panic(expected = "a hole: 2 rays show sky past a far tip")]
fn a_second_far_tip_in_one_check_is_a_hole() {
    let mut far_tips = 0;
    count_far_tip(&mut far_tips, "check");
    assert_eq!(far_tips, 1);
    count_far_tip(&mut far_tips, "check");
}

/// Panics unless [`compare_rays`] on `ray`, judged as the Formation walk judges it, fails with a
/// hole.
fn assert_hole(scene: &Scene, oracle: &Scene, ray: &Ray, label: &str) {
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        compare_rays(scene, oracle, &[*ray], label, false, true);
    }))
    .expect_err("a hole must still fail");
    let message = panic.downcast_ref::<String>().map_or("", String::as_str);
    assert!(message.contains("a hole"), "{label}: {message}");
}

/// The walk over the world's ground. `cover_missed_of_40` is the ground cover's own limit, in
/// fortieths; `None` counts the cover with the trees, in the 1 in 16. `settled_compared` is the
/// least rays that the settled scene at the end compares with the bare Planet.
fn walk_without_a_hole(
    expect_formations: bool,
    cover_missed_of_40: Option<usize>,
    settled_compared: usize,
) {
    let oracle_store = oracle_store();
    let mut store = spawned_from(oracle_store.clone());
    let mut camera = camera_at(0.0);
    let mut scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let mut oracle = Scene::rings(&oracle_store, camera.position, bands(), bound()).unwrap();
    let mut loader = Loader::default();
    let ahead = tangents(camera.horizon_up).0;
    // 5 m/s at 60 frames a second; 8 seconds, past the ring and its 8 m.
    let step = 5.0 * VOXELS_PER_METRE / 60.0;
    let (mut hits, mut coarser, mut compared, mut checks) = (0, 0, 0, 0);
    let (mut trees_missed, mut cover_gone) = (0, 0);
    let (mut formations, mut formation_hits) = (0, 0);
    let mut far_tips = 0;
    for frame in 0..480 {
        // Along the ground, 4 m over it, as a walker is: a camera that goes straight on is in
        // the hill ahead of it before the walk is over.
        let ahead_of =
            |p: [f64; 3]| -> [f64; 3] { std::array::from_fn(|a| p[a] + ahead[a] * step) };
        let moved = ahead_of(camera.position);
        let length = moved.iter().map(|c| c * c).sum::<f64>().sqrt();
        let target = ground_radius(moved) + 4.0 * VOXELS_PER_METRE;
        let position = moved.map(|c| c * target / length);
        camera.position = position;
        camera.carry_up(position);
        scene.recentre(&store, position).unwrap();
        oracle.recentre(&oracle_store, position).unwrap();
        loader.pump(&mut store, &mut scene, position, 6);
        if frame % 40 == 0 {
            let label = format!("frame {frame}");
            let c = compare(&scene, &oracle, &camera, &label, false, expect_formations);
            hits += c.hits;
            coarser += c.coarser;
            compared += c.compared;
            trees_missed += c.plants_missed;
            cover_gone += c.cover_missed;
            formations += c.formations_missed;
            formation_hits += c.formation_hits;
            far_tips += c.far_tips;
            checks += 1;
        }
    }
    assert!(checks == 12 && hits > 1000, "{checks} checks, {hits} hits");
    if expect_formations {
        assert!(
            formation_hits > 0,
            "no ray hit a standing Formation in the oracle"
        );
    }
    // (More than 200: the Spawn's hollow of #302 gives 260; the Spawn before it, over 400.)
    assert!(compared > 200, "{compared} rays compared with the Planet");
    // The loader is slow enough that some of the rays are on a stand-in, and fast enough that
    // not all of them are.
    assert!(coarser > 0 && coarser < hits, "{coarser} of {hits}");
    println!("walk: {far_tips} far tips shown as sky, in {checks} checks");
    // The Plants that a stand-in above the last level with shapes does not have, or that a stand-in
    // coarser than the oracle's brick (a catch-up) has dropped, are a few of the rays, not a forest
    // gone: a small share of those that hit (1.1 % measured at the last level 8; 8.3 % at 7, which
    // is why the owner's far trees go to 8). The bands are squeezed (`D0`) here, so a level 9
    // stand-in is 330 m away, where the real one is 26 km.
    // A sixteenth since the open crowns of #403 met the terrain wave's ground: the walk looks over
    // dry-leaf forest there, where `main`'s trees miss 66 of 1627 (4.1 %) and these 85 of 1641
    // (5.2 %), 50 of them in bricks above level 8, each checked by `compare` as above.
    println!(
        "walk: {trees_missed} trees and {cover_gone} ground cover missed of {hits} hits, {coarser} on a stand-in, {formation_hits} Formation hits"
    );
    match cover_missed_of_40 {
        Some(fortieths) => {
            assert!(
                trees_missed * 16 <= hits,
                "{trees_missed} trees missed of {hits} hits"
            );
            assert!(
                cover_gone * 40 <= hits * fortieths,
                "{cover_gone} ground cover missed of {hits} hits"
            );
        }
        None => {
            let missed = trees_missed + cover_gone;
            assert!(missed * 16 <= hits, "{missed} Plants missed of {hits} hits");
        }
    }
    // The Formations that a stand-in above the last level that has them does not have (#302).
    println!("walk: {formations} Formation rays missed of {hits} hits");
    assert!(
        formations * 20 <= hits,
        "{formations} Formation rays missed of {hits} hits"
    );
    // Left alone it finishes, and then the picture is the oracle's.
    while !loader.idle(&scene) {
        loader.pump(&mut store, &mut scene, camera.position, 200);
    }
    // The live scene keeps a brick at the level it had within the hysteresis of a boundary, which
    // a walk over hills leaves finer than the oracle's: it is a scene made afresh from what is
    // resident that is the oracle's picture.
    let mut scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let mut loader = Loader::default();
    while !loader.idle(&scene) {
        loader.pump(&mut store, &mut scene, camera.position, 200);
    }
    let oracle = Scene::rings(&oracle_store, camera.position, bands(), bound()).unwrap();
    let Counts {
        hits,
        coarser,
        compared,
        plants_missed,
        cover_missed,
        formations_missed,
        ..
    } = compare(&scene, &oracle, &camera, "done", true, false);
    println!("done: {hits} hits, {compared} compared");
    assert!(
        hits > 100 && compared >= settled_compared,
        "{hits} hits, {compared} compared"
    );
    assert_eq!(coarser, 0, "every ray is at the level the bands say");
    // A scene at the level the bands say has every Plant that its level has.
    assert_eq!(
        plants_missed, 0,
        "a Plant is missed at the level of the bands"
    );
    // Nor a clump of ground cover: the loader's descent (`children_to_generate`, `air_below`)
    // leaves no hole in it.
    assert_eq!(
        cover_missed, 0,
        "ground cover is missed at the level of the bands"
    );
    // Nor a Formation, where the scene is at the level of the bands: the oracle's bricks are the
    // same ones, so what the scene does not have there, the oracle does not.
    assert_eq!(
        formations_missed, 0,
        "a Formation is missed at the level of the bands"
    );
}

#[test]
fn a_settled_scene_misses_only_thin_parts_of_the_plants_that_a_finer_one_has_up_to_the_last_level_with_shapes()
 {
    // The game's rule, scaled (`D0` here, 51.4 m there), with the scene made whole and the camera
    // still. The oracle is the same rule at four times the distance: two levels finer all round.
    // What it has that the scene does not is what a coarser brick drops, and no ray that hits a
    // Plant in the oracle may miss it in a brick of level `PLANT_MAX_LEVEL` (8) or finer (`compare` fails on it). The
    // Plants that are missed are above that, where the canopy tints the ground (ADR 0002).
    let store = oracle_store();
    let camera = camera_at(0.0);
    let scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let finer = Bands::with_d0(D0 * 4.0);
    let oracle = Scene::rings(&store, camera.position, finer, bound()).unwrap();
    let counts = compare(&scene, &oracle, &camera, "settled", true, false);
    assert!(counts.hits > 100, "{counts:?}");
    // The test is of Plants: the oracle's rays do hit them, and the scene has nearly all of them.
    // What it lacks is a thin part (a trunk, a limb) in a brick coarser than the oracle's, which
    // `compare` allows and counts: a sixth of the rays that hit a Plant at most (1 of 32
    // measured, 3 of 27 on the terrain wave's ground, #417: the same kind of miss, each one
    // checked by `compare`, on a Spawn with fewer trees in sight), and never a Plant in a brick
    // as fine as the oracle's.
    assert!(counts.plant_hits >= 20, "{counts:?}");
    assert!(counts.plants_missed * 6 <= counts.plant_hits, "{counts:?}");
    // Most cover is thin tufts, which a brick above `COVER_MAX_LEVEL` (0.8 m Voxels) has none of:
    // `compare` allows only that miss of it (a Voxel of the oracle's that is a clump's, in a brick
    // of the scene above that level), and counts them. The oracle's rays do hit cover.
    assert!(counts.cover_hits >= 5, "{counts:?}");
    assert!(counts.cover_missed <= counts.cover_hits, "{counts:?}");
    println!("{counts:?}");
}

#[test]
fn with_the_camera_still_the_loader_fills_the_bands_and_then_has_nothing_to_do() {
    let mut store = spawned_store();
    let camera = camera_at(0.0);
    let mut scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let mut loader = Loader::default();
    let mut rounds = 0;
    while !loader.idle(&scene) {
        loader.pump(&mut store, &mut scene, camera.position, 50);
        rounds += 1;
        assert!(rounds < 10_000, "it does not end");
    }
    let generated = loader.generated;
    assert!(generated > 1000, "{generated}");
    // The bands that filled in draw about what a scene made whole draws: a few more, where the
    // hysteresis keeps a brick as it was, and where a brick's neighbours were not all there when
    // it was looked at. (Up to 14 in 10 since #417: the ground is more broken, and the far levels
    // keep 30% over at level 10 and 10% over at level 9, against 5% at the middle levels.)
    let fresh = Scene::rings(&oracle_store(), camera.position, bands(), bound()).unwrap();
    for l in 0..13 {
        let (got, whole) = (scene.level_bricks(l), fresh.level_bricks(l));
        assert!(
            got * 10 <= whole * 14 + 20 && got * 10 + 200 >= whole * 8,
            "level {l}: {got} bricks drawn, {whole} in a scene made whole"
        );
    }
    // Nothing is wanted, and asking again generates nothing.
    assert_eq!(scene.waiting(), 0);
    for _ in 0..5 {
        assert_eq!(loader.pump(&mut store, &mut scene, camera.position, 50), 0);
        assert!(scene.take_wanted().is_empty());
    }
    assert_eq!(loader.generated, generated);
    // It never went beyond the bands: every brick whose children were made resident is one that the
    // bands split, nearer than its level is used from.
    let b = bands();
    assert!(!loader.resident.is_empty());
    for &(level, coord) in &loader.resident {
        let d = brick_distance(camera.position, level, coord);
        assert!(d < b.floor(level), "level {level} {coord:?} at {d}");
    }
}

/// Rays in front of a camera that looks along `heading` over the ground: a grid from 45 degrees
/// either side and from steeply down to a little above the horizon.
fn ahead_fan(position: [f64; 3], heading: [f64; 3]) -> Vec<Ray> {
    let up = unit(position);
    let aside = unit(cross(heading, up));
    let (cell, origin) = camera::split(position);
    let mut rays = Vec::new();
    for azimuth in (-30..=30).step_by(2) {
        for pitch in (-40..=2).step_by(2) {
            let (a, p) = (
                (f64::from(azimuth) * 1.5).to_radians(),
                (f64::from(pitch) * 0.75).to_radians(),
            );
            let dir = unit(std::array::from_fn(|k| {
                p.cos() * (a.cos() * heading[k] + a.sin() * aside[k]) + p.sin() * up[k]
            }));
            rays.push(Ray {
                cell,
                origin,
                dir: dir.map(|c| c as f32),
            });
        }
    }
    rays
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / length)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The radius of the ground under `position`: where the Voxels on the line to the centre are
/// first solid, looking down from a little above.
fn ground_radius(position: [f64; 3]) -> f64 {
    let planet = &world().bare;
    let up = unit(position);
    let length = position.iter().map(|c| c * c).sum::<f64>().sqrt();
    let at = |r: f64| VoxelCoord(up.map(|u| (u * r).floor() as i32));
    let mut r = length + 8.0 * VOXELS_PER_METRE;
    while planet.voxel(at(r)).is_none() {
        r -= 1.0;
    }
    r + 1.0
}

#[test]
fn flying_at_20_m_per_s_leaves_no_hole_in_the_ground_ahead_of_the_camera() {
    // 4 m over the ground and 20 m/s, with the loader reading six
    // bricks' children a frame. A coarse brick just over a slope can be air at the middle of its
    // Voxels with ground under it that pokes into it: if it is not drawn, a ray goes through the
    // ground and hits what is under it.
    let mut store = spawned_store();
    let start = camera_at(0.0);
    let mut position = start.position;
    let (ahead, _) = tangents(start.horizon_up);
    let mut scene = Scene::rings(&store, position, bands(), bound()).unwrap();
    let mut loader = Loader::default();
    let mut checked = 0;
    for frame in 0..300 {
        let up = unit(position);
        let along: f64 = ahead.iter().zip(&up).map(|(f, u)| f * u).sum();
        let heading = unit(std::array::from_fn(|a| ahead[a] - up[a] * along));
        position =
            std::array::from_fn(|a| position[a] + heading[a] * 20.0 * VOXELS_PER_METRE / 60.0);
        let length = position.iter().map(|c| c * c).sum::<f64>().sqrt();
        let target = ground_radius(position) + 4.0 * VOXELS_PER_METRE;
        position = position.map(|c| c * target / length);
        scene.recentre(&store, position).unwrap();
        loader.pump(&mut store, &mut scene, position, 6);
        if frame % 30 == 29 {
            let rays = ahead_fan(position, heading);
            let label = format!("frame {frame}");
            checked += not_deeper_than_the_planet(&scene, &rays, &label, None);
        }
    }
    // (669 with the open crowns of #403: more rays go through a crown to the sky, or past the
    // oracle's reach. 758 on #296's Spawn, 901 on the 40 km Planet's eroded ground (#291),
    // 1 111 on generator 9's: the terrain around the Spawn has fewer rays reaching it than the
    // smooth sphere's 1 500+. The bound is the count less about a twelfth.)
    assert!(checked > 610, "{checked} rays compared with the Planet");
}

#[test]
#[ignore = "prints the scene's bricks and words by level with and without Plants"]
fn print_the_scenes_size_with_and_without_plants() {
    let w = world();
    let map = w.planet.map();
    let table = planet_gen::biomes::table();
    let name = std::env::var("BIOME").unwrap_or_else(|_| "Temperate forest".to_string());
    let id = table.find(&name).expect("a Biome");
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..map.size() {
            for i in 0..map.size() {
                let t = map.texel(face, i, j);
                if t.biome == id && t.elevation > 8 {
                    found.push(map.texel_direction(face, i, j));
                }
            }
        }
    }
    let up = found[found.len() / 2];
    let ground = up.map(|u| u * (w.planet.sea_radius() + w.planet.ground_height(up)));
    for (label, planet) in [("with", &w.planet), ("without", &w.bare)] {
        let store = planet.crust_around(ground, RING, PYRAMID);
        for metres in [4.0, 50.0] {
            let position: [f64; 3] =
                std::array::from_fn(|a| ground[a] + up[a] * metres * VOXELS_PER_METRE);
            let scene = Scene::rings(&store, position, bands(), bound()).unwrap();
            let words = scene.words_by_level();
            println!(
                "{label} at {metres} m over {name}: used {} KiB",
                scene.used_bytes() / 1024
            );
            for (l, (refs, data)) in words.iter().enumerate().take(10) {
                println!(
                    "  level {l}: {} bricks, {refs} refs, {data} words",
                    scene.level_bricks(l)
                );
            }
        }
    }
}
