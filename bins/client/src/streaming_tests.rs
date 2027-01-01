//! The ring loader at work (#86): the loader, the world that takes in what it makes, and the scene
//! that is drawn from it, on the test world map. Bands of `d0` = 64 Voxels make a few levels fit in a
//! test; the Guard is levels 11 to 13.
//!
//! Most of these tests run **stepped** (#180, docs/agents/ci.md): [`Run::Stepped`] has no threads,
//! no sleeps and no machine clock. The loader's jobs and the scene thread's rounds are done on the
//! test's thread, a step each time the camera is told, by the code the threads run, and time is a
//! clock that the test moves ([`pace`]). They give the same run every time, so they gate merges.
//! The tests that are about real threads or real time ([`Run::Threads`]: how long the frame thread
//! waits, a thread that panics or is busy, the full-size runs) are listed in
//! `.github/real-thread-tests.txt` and run in the job that does not gate.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use brick_store::{BrickCoord, BrickStore, TableSize, VOXELS_PER_METRE, VoxelCoord};
use net::{ClientMessage, EditOp, RejectReason, ServerEnd, ServerMessage, loopback};
use planet_gen::planet::{Planet, tangents};
use planet_gen::world_map::WorldMap;
use render::lod::{Bands, LEVELS};
use render::reference::{Ray, trace};
use render::scene::{Bound, REGION_WORDS, Rebuild, SOLID_FLAG};
use render::{Camera, Mode, RingsFull, Scene, ScenePaging, SceneUpdate, camera};
use sim::Predictor;

use crate::intake::{self, Intake};
use crate::loader::{Arrival, COARSE_FIRST_OVER, Loader, hold_guard};
use crate::world::{STILL_FRAMES, SceneWork, Stillness, World, loading_paused_for};

const SEED: u64 = 0xB4A7_A9AC;
const RING: i32 = 160;
const D0: f64 = 64.0;
/// Two levels below the real Guard's (the test Planet is an eighth of the radius: level 11 holds a
/// quarter of a million bricks here, as level 13 does at 320 km; the Guard was at level 11 before
/// #167 raised the real one from 9 to 13, and the tests' sizes and budgets are made for it).
const GUARD_FIRST: usize = crate::loader::GUARD_FIRST - 2;

/// The test Planet, without Plants (#205): these tests count and compare what the scene holds and
/// draws, and their sizes and budgets are those of the ground alone (the Plants' bricks are
/// those of the stepped bench's counts, `bench::stream`, which has them).
fn planet() -> &'static Planet {
    static PLANET: OnceLock<Planet> = OnceLock::new();
    PLANET.get_or_init(|| {
        // Without the standing Formations (#302), whose rule moves the Spawn off a cliff coast.
        Planet::without_standing_kinds(WorldMap::for_tests(SEED)).without_plants()
    })
}

fn ground() -> [f64; 3] {
    static GROUND: OnceLock<[f64; 3]> = OnceLock::new();
    *GROUND.get_or_init(|| planet().spawn())
}

fn spawn_facing() -> [f64; 3] {
    planet().spawn_facing()
}

fn bands() -> Bands {
    Bands::with_d0(D0)
}

/// The turn of a real-thread test that builds a world, held until the guard is dropped: one has the
/// machine at a time (#510). Each builds a Planet on every thread and times what its own threads do,
/// and the loader's workers have the lowest priority there is, so beside another they get what it
/// leaves over. A test that panics hands the turn on.
pub(crate) fn machine_to_itself() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

fn bound() -> Bound {
    Bound {
        centre: [0; 3],
        radius: planet().max_radius(),
    }
}

/// The ring and the Guard: what the client has right after the spawn.
fn spawned_store() -> BrickStore {
    let mut store = planet().crust_around(ground(), RING, LEVELS - 1);
    hold_guard(&mut store, planet(), GUARD_FIRST);
    store
}

/// How the loader and the scene thread run in a test: on the test's thread a step at a time, with
/// a clock the test moves (see [`World::with_stepped_loader`]), or on real threads, `n` of them for
/// the loader.
#[derive(Clone, Copy)]
enum Run {
    Stepped,
    Threads(usize),
}

/// The world right after the spawn, with a loader that runs as `run` says.
fn spawned_world(run: Run) -> (World, ServerEnd, Camera) {
    let store = spawned_store();
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let (world, server) = streamed(store, scene, camera.position, run);
    (world, server, camera)
}

/// A world that streams `store`, `scene` being the packing of it, with a loader that runs as `run`
/// says.
fn streamed(store: BrickStore, scene: Scene, camera: [f64; 3], run: Run) -> (World, ServerEnd) {
    let source = store.source().unwrap();
    let (client, server) = loopback();
    let world = World::new(scene, Predictor::new(store), client);
    let world = match run {
        Run::Stepped => world.with_stepped_loader(Loader::stepped(source, camera, bands())),
        Run::Threads(workers) => world.with_loader(Loader::new(source, camera, bands(), workers)),
    };
    // The tests of following, the budget and eviction fly at speeds that the bands' speed scale
    // (ADR 0009, #168) changes: they are of the bands as they are. The tests of the scale turn it
    // on.
    world.worker().speed_scale(false);
    (world, server)
}

/// A frame at 60 a second.
const FRAME: Duration = Duration::from_micros(16_667);

/// Lets `time` go by: a stepped world's clock is moved on by it, and a world with threads sleeps.
fn pace(world: &World, time: Duration) {
    if world.is_stepped() {
        world.advance(time);
    } else {
        std::thread::sleep(time);
    }
}

/// The most steps that a test of a stepped world takes before it says that something never came.
const MOST_STEPS: usize = 50_000;

/// How long a test waits for something to happen, a wait at a time: a number of steps (each a frame
/// of the world's clock) for a stepped world, which has no wall clock to run out, and seconds of the
/// machine's time for one with threads.
struct Patience {
    steps: usize,
    began: Instant,
    limit: Duration,
}

impl Patience {
    fn new(limit: Duration) -> Self {
        Self {
            steps: 0,
            began: Instant::now(),
            limit,
        }
    }

    /// Lets a frame go by, or fails with `what` if the wait has gone on too long.
    fn wait(&mut self, world: &World, what: impl FnOnce() -> String) {
        self.steps += 1;
        if world.is_stepped() {
            assert!(self.steps < MOST_STEPS, "{}", what());
            pace(world, FRAME);
        } else {
            assert!(self.began.elapsed() < self.limit, "{}", what());
            pace(world, Duration::from_millis(1));
        }
    }
}

/// [`World::stream`] with no GPU to copy to, and the updates it made.
fn stream(world: &mut World, camera: [f64; 3]) -> Vec<SceneUpdate> {
    let mut updates = Vec::new();
    world
        .stream::<RingsFull>(camera, |_, update| {
            updates.push(update.clone());
            Ok(())
        })
        .unwrap();
    updates
}

fn idle(world: &World) -> bool {
    world.waiting() == 0 && world.loader().is_some_and(|l| l.pending == 0)
}

/// Streams with the camera at `camera` until the resident set is complete for the bands. Returns
/// how many frames that took.
fn fill(world: &mut World, camera: [f64; 3]) -> usize {
    let mut patience = Patience::new(Duration::from_secs(180));
    for frame in 0.. {
        stream(world, camera);
        if idle(world) {
            return frame;
        }
        patience.wait(world, || "the resident set does not fill".into());
    }
    unreachable!()
}

#[test]
fn with_the_camera_still_the_loader_makes_the_resident_set_complete_and_then_has_no_work() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    assert!(world.waiting() > 0, "the Guard stands in for everything");
    let frames = fill(&mut world, camera.position);
    assert!(frames > 3, "it takes frames, not one: {frames}");
    let loader = world.loader().unwrap();
    assert_eq!(loader.pending, 0);
    assert_eq!(world.waiting(), 0);
    let generated = loader.generated;
    assert!(generated > 1000, "{generated}");
    // Standing still, nothing more is asked for and nothing more is generated.
    for _ in 0..20 {
        assert!(stream(&mut world, camera.position).is_empty());
        pace(&world, Duration::from_millis(10));
    }
    assert_eq!(world.loader().unwrap().generated, generated);
    assert_eq!(world.loader().unwrap().pending, 0);
    assert_eq!(world.waiting(), 0);
}

/// The scene thread's counts of what it did (`Done`) after `frames` frames of a camera that creeps
/// by a tenth of a Voxel a frame once the resident set is complete: it follows the camera every
/// frame and changes nothing that is drawn.
fn work_after_creeping(exactly: bool, frames: usize) -> (crate::scene_worker::Done, usize) {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    if exactly {
        world.count_exactly();
    }
    fill(&mut world, camera.position);
    // Let it publish what it had left (its sizes are looked at by the second), then stand.
    pace(&world, Duration::from_secs(1));
    for _ in 0..5 {
        stream(&mut world, camera.position);
        pace(&world, FRAME);
    }
    let before = world.stats().work;
    let mut changed = 0;
    for i in 1..=frames {
        let mut at = camera.position;
        at[0] += 0.1 * i as f64;
        changed += stream(&mut world, at).len();
        pace(&world, FRAME);
    }
    let after = world.stats().work;
    assert!(after.follow_steps >= before.follow_steps);
    (
        crate::scene_worker::Done {
            follow_steps: after.follow_steps - before.follow_steps,
            ..Default::default()
        },
        changed,
    )
}

#[test]
fn a_round_that_changes_nothing_is_not_published_in_the_games_mode_but_is_when_counting_exactly() {
    // The game counts nothing exactly, so the scene thread's counts of what it did (which rise on
    // every round) must not make it publish: it publishes as it did before #181. The bench counts
    // exactly, and publishes for them.
    let (game, changed) = work_after_creeping(false, 20);
    assert_eq!(changed, 0, "the scene does not change in this creep");
    assert_eq!(
        game.follow_steps, 0,
        "a round that changed nothing was published in the game's mode"
    );
    let (bench, changed) = work_after_creeping(true, 20);
    assert_eq!(changed, 0, "the scene does not change in this creep");
    assert!(
        bench.follow_steps > 0,
        "the creep is rounds that change nothing, and the bench's counts see them"
    );
}

#[test]
fn a_scene_that_followed_the_camera_in_steps_that_changed_nothing_says_so_once_the_camera_stands() {
    use crate::world::CAUGHT_UP_LAG;
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    pace(&world, Duration::from_secs(1));
    for _ in 0..5 {
        stream(&mut world, camera.position);
        pace(&world, FRAME);
    }
    // A creep that the scene follows without changing (the test above): 20 steps of a tenth of a
    // Voxel, none of them published, so the frame thread has the scene 2 Voxels behind.
    let mut at = camera.position;
    for _ in 0..20 {
        at[0] += 0.1;
        assert!(stream(&mut world, at).is_empty());
        pace(&world, FRAME);
    }
    // The camera stands: the scene thread has long been at it, and the next frames are told so,
    // which a Still view waits for (`World::caught_up`).
    for _ in 0..3 {
        stream(&mut world, at);
        pace(&world, FRAME);
    }
    assert!(world.lag(at) < CAUGHT_UP_LAG, "{}", world.lag(at));
    assert!(world.caught_up(at));
}

#[test]
fn a_brick_the_camera_has_left_has_its_children_dropped_not_generated() {
    let store = spawned_store();
    let camera = crate::spawn_camera(ground(), spawn_facing()).position;
    let mut loader = Loader::stepped(store.source().unwrap(), camera, bands());
    // A brick of level 5 is split within 64 * 32 = 2048 Voxels; this one is 100 times that away.
    let far = (5, brick_store::BrickCoord([5000, 0, 0]));
    let near = (5, brick_store::BrickCoord(camera.map(|c| c as i32 >> 8)));
    loader.request(&store, [far, near], camera);
    loader.request(&store, [far], camera);
    assert_eq!(loader.pending(), 2, "asked for once");
    loader.sync(camera, bands());
    let mut got = Vec::new();
    let mut steps = 0;
    while got.len() < 2 {
        loader.step(10);
        got.extend(loader.receive(10));
        steps += 1;
        assert!(steps < MOST_STEPS, "{} of 2 came", got.len());
        loader.sync(camera, bands());
    }
    assert_eq!(loader.pending(), 0);
    assert!(
        got.iter()
            .any(|a| matches!(a, Arrival::Dropped(k) if *k == far))
    );
    assert!(
        got.iter()
            .any(|a| matches!(a, Arrival::Children { key, .. } if *key == near))
    );
    assert!(
        loader.generated() <= 8,
        "only the near brick's children were generated"
    );
}

/// A ray from `from` through the point `to`, both in Voxels.
fn ray_through(from: [f64; 3], to: [f64; 3]) -> Ray {
    let d: [f64; 3] = std::array::from_fn(|a| to[a] - from[a]);
    let length = d.iter().map(|c| c * c).sum::<f64>().sqrt();
    let (cell, origin) = camera::split(from);
    Ray {
        cell,
        origin,
        dir: d.map(|c| (c / length) as f32),
    }
}

/// `camera` pulled forward along its view to a point within reach of the ground it looks at
/// (the spawn is 4 m up, and the ground it looks at is further than 7.5 m), for a click.
/// `camera` pulled on to 8 Voxels from the ground it looks at, where everything that is drawn is
/// of level 0, as the ground in reach is in the game (its d0 is 51 m); the bands of these tests
/// are shorter. The rings are made for it.
fn up_close(world: &mut World, camera: &Camera) -> Camera {
    close_to_ground(world, camera, 8.0)
}

/// As [`up_close`], `gap` Voxels from the ground.
fn close_to_ground(world: &mut World, camera: &Camera, gap: f32) -> Camera {
    let reach = within_reach(world, camera);
    let distance = crate::world::centre_hit(world.scene(), &reach)
        .expect("ground")
        .t;
    let forward = reach.forward();
    let close = Camera {
        position: std::array::from_fn(|a| {
            reach.position[a] + forward[a] * f64::from(distance - gap)
        }),
        ..reach
    };
    // The scene thread follows the camera when it has the time: wait for it to have, and for the
    // bricks that come of it, which are now near.
    world.recentre(close.position).unwrap();
    world.sync().unwrap();
    fill(world, close.position);
    world.sync().unwrap();
    assert!(
        world.level_bricks(0) > 0,
        "the ground is drawn at level 0 where the camera is"
    );
    close
}

/// A dig where `camera` looks, as a click makes it, and the update that shows it once the scene
/// thread has published it (the click itself does not wait: see [`World::edit`]).
fn dig_and_wait(world: &mut World, camera: &Camera) -> SceneUpdate {
    world.edit(camera, &crate::tool::Tool::default()).unwrap();
    world.sync().unwrap().expect("there is ground to dig")
}

fn within_reach(world: &World, camera: &Camera) -> Camera {
    let forward = camera.forward();
    let distance = crate::world::centre_hit(world.scene(), camera)
        .expect("the camera looks at the ground")
        .t;
    Camera {
        position: std::array::from_fn(|a| {
            camera.position[a] + forward[a] * f64::from(distance - 40.0)
        }),
        ..*camera
    }
}

#[test]
fn a_dig_near_the_camera_shows_at_every_band_that_covers_it() {
    let (mut world, _server, spawn) = spawned_world(Run::Stepped);
    fill(&mut world, spawn.position);

    // Dig where the camera looks, as a click does.
    let aim = within_reach(&world, &spawn);
    let before = crate::world::centre_hit(world.scene(), &aim);
    dig_and_wait(&mut world, &aim);
    let at = before.expect("the camera looks at the ground").voxel;
    let target = at.map(f64::from);

    // Camera positions at 1.5 times the start of the band of level 0, 1, 2 and 3 from the
    // brick dug, in the direction up and away along the ground.
    let up = spawn.horizon_up;
    let (ahead, _) = tangents(up);
    let towards: [f64; 3] = std::array::from_fn(|a| 0.5 * up[a] - 0.87 * ahead[a]);
    let mut seen = 0;
    for level in 0..=3usize {
        let distance = if level == 0 {
            90.0
        } else {
            1.5 * D0 * f64::from(1u32 << level)
        };
        let from: [f64; 3] = std::array::from_fn(|a| target[a] + towards[a] * distance);
        world.recentre(from).unwrap();
        fill(&mut world, from);

        let ray = ray_through(from, target);
        let shown = trace(world.scene(), &ray);

        // The Planet with everything resident, dug and not: the Planet's own bricks, with the
        // same Edit applied to one.
        let mut dug = planet().crust_around(ground(), RING, LEVELS - 1);
        sim::apply(
            &mut dug,
            &EditOp::dig_sphere(VoxelCoord(at), crate::tool::DEFAULT_RADIUS),
        );
        let dug_scene = Scene::rings(&dug, from, bands(), bound()).unwrap();
        let whole = planet().crust_around(ground(), RING, LEVELS - 1);
        let whole_scene = Scene::rings(&whole, from, bands(), bound()).unwrap();
        let (hole, flat) = (trace(&dug_scene, &ray), trace(&whole_scene, &ray));
        let (hole, flat, shown) = (hole.unwrap(), flat.unwrap(), shown.unwrap());
        assert_eq!(
            whole_scene.level_at(flat.voxel),
            Some(level),
            "the camera is placed so that the ground at the dig is in the band of level {level}"
        );

        // The size of a Voxel here: the hole is 10 deep, which a Voxel of this level may blur.
        let voxel = f32::from(1u16 << level);
        assert!(
            (shown.t - hole.t).abs() <= voxel + 1.0,
            "level {level}: the scene hits at {} and the dug Planet at {}",
            shown.t,
            hole.t
        );
        if hole.t > flat.t + 2.0 * voxel {
            seen += 1;
            assert!(
                shown.t > flat.t + voxel,
                "level {level}: the hole is in the dug Planet ({} past the ground) and not in the \
                 scene ({})",
                hole.t - flat.t,
                shown.t - flat.t
            );
        }
    }
    assert!(seen >= 3, "the hole shows at {seen} levels");
}

/// The point 4 m above the ground, along the radial through `point`, as `store` reads the Planet.
fn over_the_ground(store: &BrickStore, point: [f64; 3]) -> [f64; 3] {
    let length = point.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = point.map(|c| c / length);
    let at = |r: f64| -> [f64; 3] { up.map(|u| u * r) };
    let solid = |r: f64| {
        let p = at(r).map(|c| c.round() as i32);
        store.voxel_at(0, VoxelCoord(p)).is_some()
    };
    // The ground is within 60 m of where `point` is, which it is walked along.
    let (mut below, mut above) = (length - 600.0, length + 800.0);
    while above - below > 1.0 {
        let middle = (below + above) / 2.0;
        if solid(middle) {
            below = middle;
        } else {
            above = middle;
        }
    }
    at(below + 40.0)
}

#[test]
fn after_walking_at_5_m_per_s_the_loader_fills_in_and_the_ground_under_the_camera_is_level_0() {
    let (mut world, _server, mut camera) = spawned_world(Run::Stepped);
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 / 60.0;
    let mut walked = camera.position;
    for _ in 0..360 {
        walked = std::array::from_fn(|a| walked[a] + ahead[a] * step);
        let position = over_the_ground(&world.store(), walked);
        camera.position = position;
        camera.carry_up(position);
        world.recentre(position).unwrap();
        stream(&mut world, position);
        pace(&world, FRAME);
    }
    // Left alone it fills in, and the ground under the camera is level 0.
    fill(&mut world, camera.position);
    let down = ray_through(
        camera.position,
        std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
    );
    let hit = trace(world.scene(), &down).expect("ground under the camera");
    assert_eq!(world.scene().level_at(hit.voxel), Some(0));
}

/// How many bricks the scene draws at each level, for the golden of
/// [`standing_and_walking_under_10_m_per_s_draw_exactly_what_they_drew_before_speed_scaling`].
fn drawn_by_level(world: &World) -> Vec<usize> {
    (0..LEVELS).map(|level| world.level_bricks(level)).collect()
}

/// Standing and walking (under 10 m/s) draw exactly what they drew before the camera's speed
/// scaled the bands (#168, ADR 0009: full detail up to 10 m/s). The golden is what the bricks
/// drawn at each level came to on main before that change (`b309516`): a stand of a second
/// and then a walk of six seconds at 6 m/s with the camera's velocity told to the scene thread (as
/// the game does), each ended by the resident set being complete. It is a count at each of the
/// 18 levels, a fingerprint of the cut of the pyramid that is drawn; the bands are also
/// compared whole, for the scale the speed puts on them.
#[test]
fn standing_and_walking_under_10_m_per_s_draw_exactly_what_they_drew_before_speed_scaling() {
    // The counts are those of the test Planet's ground of generator 26 (the terrain wave, #417: the
    // 4096² map, the Provinces, hardness and the one shared warp move every level's count); before
    // it generator 24 (#296's Spawn, the temperate
    // valley with a range in sight, on the #389 river ground; the Spawn moved, so level 9's count
    // is 1599 instead of 1598); before
    // that of generator 15 (the stand's levels 1 to 3 were 1512, 1587 and 1566 and the walk's
    // level 3 was 1538 with the bounds of the lattice box and the expansion, 1513, 1588, 1568 and
    // 1539 before them: the region's extent is from the bounds of the ring's heights, which are
    // tighter, and the Voxels of every non-uniform brick are the same, #295; the gradient octaves and the ridged layer of #295, which move the counts of levels 0 to 9 and leave those from level 10 up; before it generator 14's blended Biomes, #294; of generator 13: the climate and the Biome table of #293 change most levels, and the Spawn is another, clear of water now (its Spawn's counts moved again with it); before it, generator 11's rivers and lakes of #292 change one brick of the stand at level 6, 1636 to 1635, where the coarse tint and the carved gorge move a Voxel's solidity or a bound; the walk's levels 5 and 6, 1574 and 1613, are 1573 and 1612; that was the eroded ground, #291, eroded coarse to fine; of generator 9 before it, the plates and splines of #290: the
    // ground is another, so every level's count is another from level 1 on); the speed scale on or off
    // changes none of them, which is what is held.
    const STANDING: [usize; LEVELS] = [
        1424, 1644, 1655, 1658, 1661, 1634, 1713, 1656, 1690, 1732, 2014, 1616, 1611, 1561, 418, 0,
        0, 0,
    ];
    const WALKING: [usize; LEVELS] = [
        1915, 1579, 1559, 1563, 1629, 1665, 1730, 1655, 1687, 1732, 2014, 1616, 1611, 1561, 418, 0,
        0, 0,
    ];
    let (mut world, _server, mut camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    let (ahead, _) = tangents(camera.horizon_up);
    let speed = 6.0 * VOXELS_PER_METRE;
    let velocity = ahead.map(|c| c * speed);
    for _ in 0..60 {
        world.recentre_moving(camera.position, [0.0; 3]).unwrap();
        stream(&mut world, camera.position);
        pace(&world, FRAME);
        assert_eq!(world.bands(), Some(bands()));
    }
    fill(&mut world, camera.position);
    let standing = drawn_by_level(&world);
    let mut walked = camera.position;
    for _ in 0..360 {
        walked = std::array::from_fn(|a| walked[a] + ahead[a] * speed / 60.0);
        let position = over_the_ground(&world.store(), walked);
        camera.position = position;
        camera.carry_up(position);
        world.recentre_moving(position, velocity).unwrap();
        stream(&mut world, position);
        pace(&world, FRAME);
        assert_eq!(world.bands(), Some(bands()), "walking is not scaled");
    }
    fill(&mut world, camera.position);
    let walking = drawn_by_level(&world);
    assert!(
        standing == STANDING && walking == WALKING,
        "standing {standing:?} (golden {STANDING:?}), walking {walking:?} (golden {WALKING:?})"
    );
}

/// The load order puts what is more than [`COARSE_FIRST_OVER`] levels too coarse in view ahead of
/// the ground close behind (#562). Walking on must not add to that, or the ground behind would
/// wait for as long as the player walks: after the fill, no drawn brick that waits for the loader
/// is that coarse.
#[test]
fn walking_asks_for_nothing_far_too_coarse() {
    let (mut world, _server, mut camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let (ahead, _) = tangents(camera.horizon_up);
    let speed = 6.0 * VOXELS_PER_METRE;
    let velocity = ahead.map(|c| c * speed);
    let mut walked = camera.position;
    let mut frames_waiting = 0;
    for frame in 0..600 {
        walked = std::array::from_fn(|a| walked[a] + ahead[a] * speed / 60.0);
        let position = over_the_ground(&world.store(), walked);
        camera.position = position;
        camera.carry_up(position);
        world.recentre_moving(position, velocity).unwrap();
        stream(&mut world, position);
        pace(&world, FRAME);
        frames_waiting += usize::from(world.waiting() > 0);
        assert!(
            world
                .scene()
                .far_ring_within(0.0, f64::MAX, usize::from(COARSE_FIRST_OVER)),
            "frame {frame}: a brick is far too coarse"
        );
    }
    assert!(frames_waiting > 0, "the walk asked for bricks");
}

#[test]
fn walking_at_5_m_per_s_while_the_loader_runs_reports_the_scene_work_of_every_frame() {
    let _alone = machine_to_itself();
    let (mut world, _server, mut camera) = spawned_world(Run::Threads(2));
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 / 60.0;
    let mut work = SceneWork::default();
    let mut walked = camera.position;
    for _ in 0..360 {
        walked = std::array::from_fn(|a| walked[a] + ahead[a] * step);
        let position = over_the_ground(&world.store(), walked);
        camera.position = position;
        camera.carry_up(position);
        let started = Instant::now();
        world.recentre(position).unwrap();
        stream(&mut world, position);
        work.record(started.elapsed());
        std::thread::sleep(Duration::from_millis(3));
    }
    let (p99, worst) = (work.p99().unwrap(), work.worst().unwrap());
    eprintln!("{}", work.summary().unwrap());
    assert!(p99 <= worst && worst.is_finite());
    // Left alone it fills in, and the ground under the camera is level 0.
    fill(&mut world, camera.position);
    let down = ray_through(
        camera.position,
        std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
    );
    let hit = trace(world.scene(), &down).expect("ground under the camera");
    assert_eq!(world.scene().level_at(hit.voxel), Some(0));
}

/// What the scene changes came to over a run of frames.
#[derive(Default)]
struct Updates {
    /// The time following the camera took, and that taking in bricks took, frame by frame.
    recentre: SceneWork,
    stream: SceneWork,
    rebuilt: usize,
    patched: usize,
    worst_words: usize,
    /// How far the scene the world draws was behind the camera at each frame, in Voxels, and how
    /// long an Edit (that changes nothing) waited every so often, in milliseconds.
    lag: Vec<f64>,
    edit_waits: Vec<f64>,
    /// The most the store counted against its budget at the end of any frame, and the most bytes
    /// of words the scene used.
    held_peak: usize,
    scene_peak: u64,
}

/// The median, 99th percentile and largest of `values`, for a line of a report.
fn spread(values: &[f64]) -> String {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let at = |share: usize| sorted[(sorted.len() * share / 100).min(sorted.len() - 1)];
    format!("p50 {:.1}, p99 {:.1}, max {:.1}", at(50), at(99), at(100))
}

impl Updates {
    /// A line on how far behind the camera the drawn rings were and what an Edit waited, with
    /// the camera moving `step` Voxels a frame.
    fn report(&self, step: f64) -> String {
        format!(
            "  rings behind the camera, in Voxels ({step:.1} a frame): {}; an Edit waited, in ms: {}",
            spread(&self.lag),
            spread(&self.edit_waits)
        )
    }
}

impl Updates {
    /// Adds what `later` came to, which came after.
    fn merge(&mut self, later: Updates) {
        self.recentre.merge(later.recentre);
        self.stream.merge(later.stream);
        self.rebuilt += later.rebuilt;
        self.patched += later.patched;
        self.worst_words = self.worst_words.max(later.worst_words);
        self.lag.extend(later.lag);
        self.edit_waits.extend(later.edit_waits);
        self.held_peak = self.held_peak.max(later.held_peak);
        self.scene_peak = self.scene_peak.max(later.scene_peak);
    }

    fn add(&mut self, update: Option<render::SceneUpdate>) {
        match update {
            Some(render::SceneUpdate::Rebuilt) => self.rebuilt += 1,
            Some(render::SceneUpdate::Rings(patch)) => {
                self.patched += 1;
                self.worst_words = self.worst_words.max(patch.words());
            }
            _ => {}
        }
    }
}

/// The tables of the client, from the first frame: the room each was reserved with, the most
/// entries each held, and the growths and rebuilds there were. The tables are made roomy up front
/// (see `room_for` in `main.rs`), so none should grow.
struct Tables {
    /// As they were at the first frame.
    reserved: Vec<TableSize>,
    /// The most room each has had, as of the last frame (see `crate::growth::raised`).
    highest_room: Vec<TableSize>,
    /// The most entries each held, by name.
    peak: HashMap<String, usize>,
    /// `(frame, table, was, is)` for each growth.
    grown: Vec<(usize, String, usize, usize)>,
    /// The frames in which the scene was rebuilt, and why.
    rebuilt: Vec<(usize, Option<Rebuild>)>,
    frames: usize,
}

impl Tables {
    fn new(world: &World) -> Self {
        let sizes = world.table_sizes();
        Self {
            peak: sizes.iter().map(|t| (t.name.clone(), t.len)).collect(),
            reserved: sizes.clone(),
            highest_room: sizes,
            grown: Vec::new(),
            rebuilt: Vec::new(),
            frames: 0,
        }
    }

    /// Looks at the tables after a frame, and returns the names of the ones that grew in it.
    fn after_frame(&mut self, world: &World, rebuilt: bool) -> Vec<String> {
        self.frames += 1;
        let sizes = world.table_sizes();
        let grown = crate::growth::grown(&self.highest_room, &sizes);
        for (name, was, is) in &grown {
            self.grown.push((self.frames, name.clone(), *was, *is));
        }
        for size in &sizes {
            let peak = self.peak.entry(size.name.clone()).or_insert(0);
            *peak = (*peak).max(size.len);
        }
        if rebuilt {
            // The scene made its tables again: they are the ones to compare with from now on.
            self.rebuilt
                .push((self.frames, world.scene().rebuild_reason()));
            self.highest_room = sizes;
        } else {
            self.highest_room = crate::growth::raised(&self.highest_room, sizes);
        }
        grown.into_iter().map(|(name, ..)| name).collect()
    }

    /// Prints the room each table was reserved with against the most it held.
    fn report(&self) {
        eprintln!("tables: reserved room, peak entries, most room at the end");
        for reserved in &self.reserved {
            let room = self
                .highest_room
                .iter()
                .find(|t| t.name == reserved.name)
                .map_or(0, |t| t.capacity);
            eprintln!(
                "  {:<28} {:>11} {:>11} {:>11}",
                reserved.name,
                reserved.capacity,
                self.peak.get(&reserved.name).copied().unwrap_or(0),
                room
            );
        }
        eprintln!("the scene made again, in frames: {:?}", self.rebuilt);
    }

    /// Fails if a table grew since the first frame, or the scene was rebuilt for any reason but a
    /// jump of the camera (a step that is over `JUMP` is one, and makes its tables again: what is
    /// shown for a scene after it is not that a scene that is patched all the way does not grow).
    fn assert_only_jumps_rebuilt(&self) {
        assert!(
            self.grown.is_empty(),
            "tables grew in the middle of a frame, so their reservations are too small: {:?}",
            self.grown
        );
        assert!(
            self.rebuilt
                .iter()
                .all(|(_, why)| *why == Some(Rebuild::Jump)),
            "the scene was rebuilt but not for a jump: {:?}",
            self.rebuilt
        );
    }

    /// Fails if a table grew or the scene was rebuilt since the first frame.
    fn assert_none_grew(&self) {
        assert!(
            self.grown.is_empty(),
            "tables grew in the middle of a frame, so their reservations are too small: {:?}",
            self.grown
        );
        assert!(
            self.rebuilt.is_empty(),
            "the scene was rebuilt in frames {:?}: its buffers or regions ran out",
            self.rebuilt
        );
    }
}

/// The calling thread's time on a CPU and its time waiting for one while it could run, in
/// nanoseconds, from the kernel's scheduler (`/proc/thread-self/schedstat`), on Linux. A frame
/// that took long in wall time but little of either is a thread that was not scheduled (the
/// 11.4 ms frame of #142's flight).
fn schedstat() -> Option<(u64, u64)> {
    let text = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let mut fields = text.split_whitespace();
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}

/// One frame's scene work, timed, as the client does it.
fn scene_frame(
    world: &mut World,
    position: [f64; 3],
    work: &mut SceneWork,
    updates: &mut Updates,
    tables: &mut Tables,
) {
    let sched_before = schedstat();
    let started = Instant::now();
    let moved = world.recentre(position).unwrap();
    let recentred = started.elapsed();
    let streaming = Instant::now();
    let mut streamed = Vec::new();
    world
        .stream::<RingsFull>(position, |_, update| {
            streamed.push(update.clone());
            Ok(())
        })
        .unwrap();
    updates.recentre.record(recentred);
    updates.stream.record(streaming.elapsed());
    work.record(started.elapsed());
    let took = started.elapsed();
    let sched = schedstat()
        .zip(sched_before)
        .map(|((run, wait), (run0, wait0))| {
            ((run - run0) as f64 / 1e6, (wait - wait0) as f64 / 1e6)
        });
    let rebuilt = moved
        .as_ref()
        .is_some_and(|u| matches!(u, SceneUpdate::Rebuilt))
        || streamed.iter().any(|u| matches!(u, SceneUpdate::Rebuilt));
    let grown = tables.after_frame(world, rebuilt);
    // Over the 8 ms that the frame thread is held to (HELD), or `FULLSIZE_SLOW_MS` to look at the
    // tail of a run: where the time went. The 11.4 ms frame of #142's flight was one of these.
    static SLOW: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    let slow = *SLOW.get_or_init(|| {
        std::env::var("FULLSIZE_SLOW_MS")
            .ok()
            .and_then(|ms| ms.parse().ok())
            .map_or(Duration::from_millis(8), Duration::from_millis)
    });
    if took > slow {
        let words = |u: &Option<SceneUpdate>| match u {
            Some(SceneUpdate::Rings(patch)) => patch.words(),
            _ => 0,
        };
        let moved_words = words(&moved);
        let streamed_words: usize = streamed.iter().map(|u| words(&Some(u.clone()))).sum();
        eprintln!(
            "  slow frame: {took:.1?} (recentre {recentred:.1?}, stream {:.1?}), patch words {moved_words} + \
             {streamed_words}, rebuilt {rebuilt}, grew {grown:?}, {} batches shown, load {}; the \
             thread ran {:.1} ms and waited for a core {:.1} ms (ms, from the scheduler)",
            streaming.elapsed(),
            streamed.len(),
            std::fs::read_to_string("/proc/loadavg")
                .unwrap_or_default()
                .split_whitespace()
                .next()
                .unwrap_or("?"),
            sched.map_or(f64::NAN, |s| s.0),
            sched.map_or(f64::NAN, |s| s.1),
        );
    }
    updates.add(moved);
    for update in streamed {
        updates.add(Some(update));
    }
    updates.held_peak = updates.held_peak.max(world.store().streamed_len());
    updates.scene_peak = updates.scene_peak.max(world.used_bytes());
}

fn norm(v: [f64; 3]) -> f64 {
    v.iter().map(|c| c * c).sum::<f64>().sqrt()
}

/// The camera moving over the ground at `metres_per_s` for `frames` frames at
/// 60 a second, with the loader running: the scene work of each frame.
fn travel(
    world: &mut World,
    camera: &mut Camera,
    tables: &mut Tables,
    metres_per_s: f64,
    frames: usize,
) -> (SceneWork, Updates) {
    let frame = Duration::from_micros(16_667);
    let (mut work, mut updates) = (SceneWork::default(), Updates::default());
    let (ahead, _) = tangents(camera.horizon_up);
    let step = metres_per_s * VOXELS_PER_METRE / 60.0;
    let mut moved = camera.position;
    for _ in 0..frames {
        let tick = Instant::now();
        moved = std::array::from_fn(|a| moved[a] + ahead[a] * step);
        // On the sphere of the ground the camera is over, which a straight line leaves: a flight
        // of kilometres is far above the ground by its end.
        let (radius, length) = (norm(camera.position), norm(moved));
        moved = moved.map(|c| c / length * radius);
        camera.position = over_the_ground(&world.store(), moved);
        camera.carry_up(camera.position);
        scene_frame(world, camera.position, &mut work, &mut updates, tables);
        updates.lag.push(world.lag(camera.position));
        if updates.lag.len().is_multiple_of(60) {
            updates
                .edit_waits
                .push(world.edit_wait().unwrap().as_secs_f64() * 1e3);
        }
        std::thread::sleep(frame.saturating_sub(tick.elapsed()));
    }
    (work, updates)
}

/// A line on the host store and the process's resident memory, for the full-size test.
fn memory(world: &World, when: &str) -> String {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let mib = |key: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(key))
            .and_then(|line| line.split_whitespace().next()?.parse::<f64>().ok())
            .map_or(f64::NAN, |kib| kib / 1024.0)
    };
    // The peaks: of what was in memory, and of what was mapped (with what a table's growth
    // held twice over).
    let (rss_mib, hwm_mib, peak_mib) = (mib("VmRSS:"), mib("VmHWM:"), mib("VmPeak:"));
    let store = world.store();
    let bricks: usize = (0..store.level_count())
        .map(|l| store.level(l).map_or(0, |l| l.len()))
        .sum();
    format!(
        "memory {when}: store {bricks} bricks held, {} counted against the budget, {} evicted, {} \
         edited; scene {:.0} MiB used; process resident {rss_mib:.0} MiB, at most {hwm_mib:.0} MiB \
         (mapped {peak_mib:.0} MiB)",
        store.streamed_len(),
        store.evicted_len(),
        store.diverged_len(),
        world.used_bytes() as f64 / (1024.0 * 1024.0)
    )
}

/// What the full-size test holds the frame thread's scene work to, in milliseconds: the 99th
/// percentile and the worst frame. These are the targets of #127: 2 ms at the 99th percentile for
/// following the camera, 4 ms in all, and no frame over 8 ms, whether the camera is still (the
/// fill), walking at 5 m/s or flying at 48 m/s. The scene thread does the rest (see
/// [`crate::scene_worker`]); the 8-core dev box does it in a few tenths of a millisecond at the
/// 99th percentile, with a frame now and then of a few milliseconds when other programs are
/// running.
struct Held {
    /// Scene work in all, and following the camera alone, as (p99, worst).
    total: (f64, f64),
    following: (f64, f64),
}

const HELD: Held = Held {
    total: (4.0, 8.0),
    following: (2.0, 8.0),
};
const HELD_FILL: Held = HELD;
const HELD_WALK: Held = HELD;
const HELD_FLIGHT: Held = HELD;
/// The longest a full fill may take with the camera still, in seconds (it took 309 s before #113's
/// bricks were added, 411 to 424 s after with the frame thread taking them in, and 146 to 190 s
/// with the scene thread).
const HELD_FILL_SECS: f64 = 300.0;
/// The most the drawn scene may use per copy (the words of the bricks it draws, in MiB), near the
/// ground at the full bands of the 320 km Planet. With the horizon cap (#146) it is 498 to 510 MiB
/// for 3.18 million bricks, and 512 MiB with the camera 50 m up; without it, 792 MiB for 4.65
/// million (at about 178 bytes each: the words of the bricks and their regions), and 474 MiB for
/// 3.44 million on the 16 km Planet that this was first set for. The prefetch simulator's shell
/// at rest is 391 MB (`prefetch-sim`'s `shell_size`). The bands bound the scene whatever the
/// store holds, and the margins are not drawn, so this is a ceiling on the client, with little
/// room over what was measured. Raised from 512 to the gate's 704 on 2026-12-11 for the trees of
/// #205, then to 4096 on 2026-12-16 at the user's call: build the scope first, optimise after.
const SCENE_MIB_MOST: f64 = 4096.0;

impl Held {
    fn assert(&self, what: &str, work: &SceneWork, updates: &Updates) {
        let check = |label: &str, work: &SceneWork, (p99, worst): (f64, f64)| {
            let (got99, got_worst) = (work.p99().unwrap(), work.worst().unwrap());
            assert!(
                got99 <= p99 && got_worst <= worst,
                "{what}, {label}: p99 {got99:.2} ms (held to {p99}), worst {got_worst:.2} ms                  (held to {worst})"
            );
        };
        check("scene work in all", work, self.total);
        check("following the camera", &updates.recentre, self.following);
    }
}

/// The Planet at full size, streamed in as the client does it: the spawn ring and the Guard are
/// timed by `load`, then the resident set fills with the camera still (timed), and then the camera
/// walks at 5 m/s and then flies at 48 m/s with the loader running (the frame thread's scene work
/// per frame, worst and p99). Takes about four minutes (the fill is capped by
/// `FULLSIZE_FILL_CAP_SECS`, 5400 by default) and a lot of memory in a release build:
/// `cargo test --release -p client -- --ignored --nocapture full_size`. It prints each table's
/// reserved room against its peak (`room_for` in `main.rs` is sized from these) and fails if a
/// table grew or the scene was rebuilt in the fill or the walk (the flight asks for far more than
/// the loader makes, and only reports what grew), if the cap cut the fill short (a capped run is
/// for trying things out, and reports before it fails), or if the fill, the walk or the flight
/// is slower than [`Held`] says.
#[test]
#[ignore = "generates the full-size world map"]
fn the_full_size_planet_streams_in_and_walking_over_it_does_not_stall() {
    let _alone = machine_to_itself();
    let cores = machine::threads();
    eprintln!(
        "{cores} cores, {} workers, load average at the start: {}",
        crate::loader::workers_for(cores),
        std::fs::read_to_string("/proc/loadavg")
            .unwrap_or_default()
            .trim()
    );
    let mut loaded = crate::load_planet();
    // For comparing with a store that is not evicted from: `FULLSIZE_NO_BUDGET=1`.
    if std::env::var_os("FULLSIZE_NO_BUDGET").is_some() {
        loaded.store.set_budget(brick_store::Budget {
            bricks: usize::MAX / 4,
            overflow: 0.0,
        });
    }
    let (client, _server) = loopback();
    let mut world =
        World::new(loaded.scene, Predictor::new(loaded.store), client).with_loader(loaded.loader);
    let mut camera = loaded.camera;
    let mut tables = Tables::new(&world);
    let frame = Duration::from_micros(16_667);

    // The resident set fills with the camera still. Reported on the way: when the ground under the
    // camera is first drawn at level 0, which the spawn ring has held since it was generated.
    let mut level_0_at = None;
    let (mut fill_work, mut fill_updates) = (SceneWork::default(), Updates::default());
    let began = Instant::now();
    let mut frames = 0;
    let mut last_report = Instant::now();
    // For trying things out: stop filling after this many seconds and go on to walking.
    let cap = std::env::var("FULLSIZE_FILL_CAP_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(5400);
    // Whether the loader went idle, which is a full fill.
    let mut filled = false;
    loop {
        let tick = Instant::now();
        scene_frame(
            &mut world,
            camera.position,
            &mut fill_work,
            &mut fill_updates,
            &mut tables,
        );
        frames += 1;
        if level_0_at.is_none() {
            let down = ray_through(
                camera.position,
                std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
            );
            if let Some(hit) = trace(world.scene(), &down)
                && world.scene().level_at(hit.voxel) == Some(0)
            {
                level_0_at = Some(began.elapsed());
                eprintln!(
                    "  the ground under the camera is level 0 after {:.2?}",
                    began.elapsed()
                );
            }
        }
        if idle(&world) {
            filled = true;
            break;
        }
        if began.elapsed() > Duration::from_secs(cap) {
            eprintln!("  (filling stopped after {cap} s)");
            break;
        }
        if last_report.elapsed() > Duration::from_secs(30) {
            last_report = Instant::now();
            let drawn: usize = (0..LEVELS).map(|l| world.level_bricks(l)).sum();
            eprintln!(
                "  {:.0?}: {frames} frames, {} waiting, {} pending, {} generated, {drawn} drawn",
                began.elapsed(),
                world.waiting(),
                world.loader().unwrap().pending,
                world.loader().unwrap().generated
            );
        }
        std::thread::sleep(frame.saturating_sub(tick.elapsed()));
    }
    let fill_took = began.elapsed();
    let bricks: Vec<usize> = (0..LEVELS).map(|l| world.level_bricks(l)).collect();
    eprintln!(
        "resident set complete for the bands {:.1?} after the first frame ({frames} frames): {} \
         bricks generated, {} drawn (per level {bricks:?}), scene {:.0} MiB used of {:.0} MiB \
         reserved; {} patches, {} rebuilds, the largest patch {} words; level 0 under the camera \
         at {level_0_at:?}",
        began.elapsed(),
        world.loader().unwrap().generated,
        bricks.iter().sum::<usize>(),
        world.used_bytes() as f64 / (1024.0 * 1024.0),
        world.scene().reserved_bytes() as f64 / (1024.0 * 1024.0),
        fill_updates.patched,
        fill_updates.rebuilt,
        fill_updates.worst_words,
    );
    tables.report();
    eprintln!("{}", memory(&world, "after the fill"));
    eprintln!("filling: {}", fill_work.summary().unwrap());
    eprintln!(
        "  of which following the camera: {}; taking in bricks: {}",
        fill_updates.recentre.summary().unwrap(),
        fill_updates.stream.summary().unwrap()
    );

    // Then it walks, 5 m/s over the ground.
    let (walk_work, walk_updates) = travel(&mut world, &mut camera, &mut tables, 5.0, 1800);
    eprintln!(
        "walking 150 m: {}; {} patches, {} rebuilds, the largest patch {} words; {} waiting, {} \
         pending, {} bricks generated in all",
        walk_work.summary().unwrap(),
        walk_updates.patched,
        walk_updates.rebuilt,
        walk_updates.worst_words,
        world.waiting(),
        world.loader().unwrap().pending,
        world.loader().unwrap().generated,
    );
    eprintln!(
        "  of which following the camera: {}; taking in bricks: {}",
        walk_updates.recentre.summary().unwrap(),
        walk_updates.stream.summary().unwrap()
    );
    eprintln!("{}", walk_updates.report(5.0 * VOXELS_PER_METRE / 60.0));
    eprintln!("{}", memory(&world, "after the walk"));
    tables.report();
    // The reservations hold over the fill and the walk: no table grew and nothing was packed again.
    tables.assert_none_grew();
    HELD_FILL.assert("the fill", &fill_work, &fill_updates);
    HELD_WALK.assert("the walk", &walk_work, &walk_updates);
    assert!(
        fill_took.as_secs_f64() <= HELD_FILL_SECS,
        "the fill took {fill_took:.1?}, held to {HELD_FILL_SECS} s"
    );

    // Then it flies, 48 m/s over the ground: ten times the walk's distance a frame. The
    // reservations are for the fill and the walk, so the flight is not held to them. It goes on
    // for 5 km (#141), in legs, with the host store and the resident set reported after each.
    let (mut fly_work, mut fly_updates) = (SceneWork::default(), Updates::default());
    let scene_after_fill = world.used_bytes();
    let generated_before_flight = world.loader().unwrap().generated;
    for leg in 1..=6 {
        let (work, updates) = travel(&mut world, &mut camera, &mut tables, 48.0, 1050);
        eprintln!("{}", memory(&world, &format!("flight, {} m", leg * 840)));
        fly_work.merge(work);
        fly_updates.merge(updates);
    }
    eprintln!(
        "flying 5 km: {}; {} patches, {} rebuilds, the largest patch {} words",
        fly_work.summary().unwrap(),
        fly_updates.patched,
        fly_updates.rebuilt,
        fly_updates.worst_words,
    );
    eprintln!(
        "  of which following the camera: {}; taking in bricks: {}",
        fly_updates.recentre.summary().unwrap(),
        fly_updates.stream.summary().unwrap()
    );
    eprintln!(
        "  the flight generated {} bricks, {} drawn at the end",
        world.loader().unwrap().generated - generated_before_flight,
        (0..LEVELS).map(|l| world.level_bricks(l)).sum::<usize>()
    );
    eprintln!("{}", fly_updates.report(48.0 * VOXELS_PER_METRE / 60.0));
    tables.report();
    eprintln!(
        "  tables that grew in the flight (it asks for far more than the loader makes in a frame): {:?}",
        tables.grown
    );
    HELD_FLIGHT.assert("the flight", &fly_work, &fly_updates);
    // A look for holes at the end of the flight (#167): the scene thread's scan of every split
    // brick, which the soft misses do not count. The scan only runs, and counts, with the hole
    // count on (`measure_scene_thread`), so it is turned on for this one look and the look's own
    // counts are what is asserted.
    world.measure_scene_thread();
    let before = world.stats().work;
    world.look_now(true).unwrap();
    let after = world.stats().work;
    let (scans, holes) = (
        after.hole_scans - before.hole_scans,
        after.holes_found - before.holes_found,
    );
    eprintln!("holes after the 5 km flight: {holes} in {scans} scans");
    assert!(scans >= 1, "no look for holes was made after the flight");
    assert_eq!(holes, 0, "holes after the flight");
    // The host store stays within its budget and the overflow (#141): with the flight asking for
    // far more than the loader makes, the most it counted at the end of any frame is bounded by
    // the limit, not growing with the distance; and the scene, which the bands bound, does not
    // grow either.
    let store = world.store();
    let budget = store.budget().unwrap();
    let mib = |bytes: u64| bytes as f64 / (1024.0 * 1024.0);
    let eviction = world.stats().eviction;
    eprintln!(
        "the most the store counted at the end of a frame in the flight: {}; the budget {} with its \
         overflow {}; {} bricks evicted in {} passes",
        fly_updates.held_peak,
        budget.bricks,
        budget.limit(),
        store.evicted_len(),
        eviction.passes
    );
    eprintln!(
        "eviction: the last pass took {:.1?} to list the units, the longest {:.1?}; the store's read \
         lock was held {} times to look at units, {:.2?} at a time on average and {:.2?} at the \
         longest; its write lock {:.2?} at the longest",
        eviction.listing,
        eviction.longest_listing,
        eviction.reads,
        eviction.read_total / eviction.reads.max(1) as u32,
        eviction.longest_read,
        eviction.longest_write
    );
    eprintln!(
        "the scene: {:.0} MiB used after the fill, at most {:.0} MiB in the flight (the prefetch \
         simulator's horizon-capped shell at rest near the ground is 391 MB at 320 km)",
        mib(scene_after_fill),
        mib(fly_updates.scene_peak)
    );
    assert!(
        fly_updates.scene_peak <= scene_after_fill + scene_after_fill / 20,
        "the scene grew in the flight"
    );
    assert!(
        mib(scene_after_fill.max(fly_updates.scene_peak)) <= SCENE_MIB_MOST,
        "the scene used {:.0} MiB, held to {SCENE_MIB_MOST}",
        mib(scene_after_fill.max(fly_updates.scene_peak))
    );
    eprintln!(
        "steps of coarsening at the end: {}",
        world.stats().coarsening
    );
    if std::env::var_os("FULLSIZE_NO_BUDGET").is_none() {
        // The budget is the complete set with the margins: the bands are not coarsened to fit it.
        assert_eq!(world.stats().coarsening, 0);
        assert!(
            fly_updates.held_peak <= budget.limit(),
            "the store counted {} against a limit of {}",
            fly_updates.held_peak,
            budget.limit()
        );
        // Eviction runs once the store holds more than its limit, and the budget is sized from the
        // shell of the whole Planet (#167 sizes it again): with the horizon cap (#146) the 5 km
        // flight does not reach it, and then there is nothing to evict.
        assert!(
            store.evicted_len() > 0 || fly_updates.held_peak <= budget.bricks,
            "the flight held {} against a budget of {} and evicted nothing",
            fly_updates.held_peak,
            budget.bricks
        );
    }
    drop(store);
    // Last, so that a capped run reports the walk and the flight too.
    assert!(
        filled,
        "the fill stopped at the {cap} s cap before the loader went idle, so no growth over a \
         full fill was checked"
    );
}

#[test]
fn the_spawn_ring_is_drawn_at_level_0_within_seconds_and_before_the_far_bricks_are_resident() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    let down = ray_through(
        camera.position,
        std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
    );
    // The seconds are the world's clock, which a frame moves on by 1/60 s.
    let mut frames = 0u32;
    let level_0_at = loop {
        stream(&mut world, camera.position);
        let hit = trace(world.scene(), &down).expect("ground under the camera");
        if world.scene().level_at(hit.voxel) == Some(0) {
            break FRAME * frames;
        }
        assert!(
            FRAME * frames < Duration::from_secs(20),
            "still level {:?} under the camera",
            world.scene().level_at(hit.voxel)
        );
        pace(&world, FRAME);
        frames += 1;
    };
    // The ground under the camera comes before the set is complete: nearest first, end to end.
    assert!(
        world.waiting() > 100,
        "{} waiting after {level_0_at:?}",
        world.waiting()
    );
    eprintln!("level 0 under the camera after {level_0_at:?} of the clock");
}

/// Frames until the loader's workers have taken `MAX_AHEAD` jobs and finished every one they had
/// in flight, which leaves them nothing to do until something is taken in. None of the frames takes
/// anything in. Then nothing more is generated, however long it waits: this does not depend on how
/// fast the machine is.
fn let_the_workers_run_ahead(world: &mut World, camera: [f64; 3]) {
    // What the scene thread was taking in when loading was paused is done by now.
    world.sync().unwrap();
    let mut patience = Patience::new(Duration::from_secs(60));
    loop {
        assert!(stream(world, camera).is_empty());
        let loader = world.loader().unwrap();
        // `ahead` only goes up while nothing is taken in, so once it is at the most, the jobs in
        // flight can only finish.
        if loader.ahead == crate::loader::MAX_AHEAD && loader.in_flight == 0 {
            return;
        }
        patience.wait(world, || "no work ahead".into());
    }
}

#[test]
fn while_loading_is_held_nothing_is_taken_in_and_what_waits_is_bounded() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    let waiting = world.waiting();
    assert!(waiting > 0, "the Guard stands in for everything");
    world.pause_loading(true);
    assert!(world.loading_paused());
    let_the_workers_run_ahead(&mut world, camera.position);

    // The scene did not change, and with the camera still nor did the rings.
    assert_eq!(world.waiting(), waiting);
    assert!(world.recentre(camera.position).unwrap().is_none());
    // What was generated and not taken in is what the workers are ahead by, and they have
    // stopped: nothing more is generated however many frames pass.
    let loader = world.loader().unwrap();
    assert_eq!(loader.ahead, crate::loader::MAX_AHEAD);
    let generated = loader.generated;
    // Frames go by, with every chance for a worker that has not stopped to generate.
    for _ in 0..20 {
        assert!(stream(&mut world, camera.position).is_empty());
        pace(&world, Duration::from_millis(5));
    }
    assert_eq!(world.loader().unwrap().ahead, crate::loader::MAX_AHEAD);
    assert_eq!(world.loader().unwrap().generated, generated);
}

#[test]
fn letting_go_takes_in_what_was_held_and_the_bands_fill_as_before() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.pause_loading(true);
    let_the_workers_run_ahead(&mut world, camera.position);
    world.pause_loading(false);
    assert!(!world.loading_paused());
    // What was held is waiting, so the first frame to see a change has some taken in.
    let mut first = Vec::new();
    let mut patience = Patience::new(Duration::from_secs(60));
    while first.is_empty() {
        first = stream(&mut world, camera.position);
        patience.wait(&world, || "nothing was taken in".into());
    }
    // The scene thread takes in what was held a slice at a time, not all of it at once.
    assert!(world.waiting() > 0, "not all in one slice");
    fill(&mut world, camera.position);
    assert_eq!(world.waiting(), 0);
    assert_eq!(world.loader().unwrap().pending, 0);
}

#[test]
fn an_edit_while_loading_is_held_is_shown() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = within_reach(&world, &camera);
    let before = crate::world::centre_hit(world.scene(), &aim).expect("ground to dig");
    // The camera moves on, which gives the loader work again, and loading is paused.
    let (ahead, _) = tangents(camera.horizon_up);
    let moved: [f64; 3] = std::array::from_fn(|a| camera.position[a] + 100.0 * ahead[a]);
    world.recentre(moved).unwrap();
    world.pause_loading(true);
    world.sync().unwrap();
    for _ in 0..20 {
        assert!(stream(&mut world, moved).is_empty());
        pace(&world, Duration::from_millis(5));
    }
    assert!(world.loader().unwrap().pending > 0, "the loader has work");
    let update = dig_and_wait(&mut world, &aim);
    assert!(matches!(update, SceneUpdate::Rings(_)));
    // The Voxels that were dug are gone from the scene: the view hits something further on.
    let after = crate::world::centre_hit(world.scene(), &aim);
    assert!(
        after.is_none_or(|hit| hit.t > before.t),
        "{:?} then {:?}",
        before.t,
        after.map(|h| h.t)
    );
}

#[test]
fn flying_far_while_loading_is_paused_does_not_grow_the_queue_without_bound() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    world.pause_loading(true);
    let (ahead, _) = tangents(camera.horizon_up);
    let radius = camera.position.iter().map(|c| c * c).sum::<f64>().sqrt();
    // Out and back over several bands' worth, in steps that make the rings follow.
    let steps = 60;
    for step in 0..2 * steps {
        let along = if step < steps { step } else { 2 * steps - step };
        // Round the Planet, at the height of the spawn.
        let flat: [f64; 3] =
            std::array::from_fn(|a| camera.position[a] + 0.5 * D0 * along as f64 * ahead[a]);
        let scale = radius / flat.iter().map(|c| c * c).sum::<f64>().sqrt();
        let at = flat.map(|c| c * scale);
        world.recentre(at).unwrap();
        assert!(stream(&mut world, at).is_empty());
        let loader = world.loader().unwrap();
        let (queued, cancelled) = (loader.queued, loader.cancelled);
        // Jobs given up on are not kept past a share of the queue (with some room for a frame
        // that could not hand its cancels over).
        assert!(
            cancelled <= 2 * (queued / 4).max(256),
            "step {step}: {queued} queued, {cancelled} cancelled"
        );
        pace(&world, FRAME);
    }
}

/// One frame of the App's, with no GPU: the world holds the scene as [`World::hold_still`] says for
/// how long the view (here the camera, which is all that moves) has been still: first catching up
/// with the camera, then with loading paused; and what the loader has generated is taken in, or
/// not.
fn frame(
    world: &mut World,
    still: &mut Stillness<[f64; 3]>,
    mode: Mode,
    camera: [f64; 3],
) -> Vec<SceneUpdate> {
    world.hold_still(mode, still.observe(camera), camera);
    stream(world, camera)
}

/// One frame of the App's with no catching up: loading pauses at once, as [`loading_paused_for`]
/// says, which is what a hold that began at the cap (the scene still behind the camera) does.
fn frame_held_at_once(
    world: &mut World,
    still: &mut Stillness<[f64; 3]>,
    mode: Mode,
    camera: [f64; 3],
) -> Vec<SceneUpdate> {
    world.pause_loading(loading_paused_for(mode, still.observe(camera)));
    stream(world, camera)
}

#[test]
fn loading_pauses_only_for_a_reference_that_has_a_still_view() {
    assert!(!loading_paused_for(Mode::Reference, 0));
    assert!(!loading_paused_for(Mode::Reference, STILL_FRAMES - 1));
    assert!(loading_paused_for(Mode::Reference, STILL_FRAMES));
    assert!(loading_paused_for(Mode::Reference, 1000));
    // Primary is the playable view: it loads whatever the view does.
    assert!(!loading_paused_for(Mode::Primary, 1000));
}

#[test]
fn a_still_reference_takes_in_nothing_once_it_has_been_still_for_a_while() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    let mut still = Stillness::default();
    // The first frames of a view are not paused.
    for _ in 0..=STILL_FRAMES {
        frame(&mut world, &mut still, Mode::Reference, camera.position);
    }
    assert!(world.loading_paused());
    let_the_workers_run_ahead(&mut world, camera.position);
    for _ in 0..20 {
        let updates = frame(&mut world, &mut still, Mode::Reference, camera.position);
        assert!(updates.is_empty());
        assert!(world.loading_paused());
    }
    assert!(world.loader().unwrap().pending > 0, "the loader has work");
}

#[test]
fn a_moving_reference_takes_in_arrivals_and_the_ground_under_it_reaches_level_0() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    let (ahead, _) = tangents(camera.horizon_up);
    let mut still = Stillness::default();
    let mut patience = Patience::new(Duration::from_secs(60));
    let mut taken = 0;
    for step in 0u32.. {
        // Back and forth over a few metres: never the same view in two frames.
        let along = 3.0 * (f64::from(step) * 0.05).sin();
        let position = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| camera.position[a] + along * ahead[a]),
        );
        taken += usize::from(world.recentre(position).unwrap().is_some());
        taken += frame(&mut world, &mut still, Mode::Reference, position).len();
        assert!(!world.loading_paused(), "step {step}");
        let down = ray_through(
            position,
            std::array::from_fn(|a| position[a] - camera.horizon_up[a]),
        );
        let hit = trace(world.scene(), &down).expect("ground under the camera");
        if world.scene().level_at(hit.voxel) == Some(0) {
            break;
        }
        patience.wait(&world, || {
            format!(
                "still level {:?} under the camera",
                world.scene().level_at(hit.voxel)
            )
        });
    }
    assert!(taken > 0, "arrivals were taken in");
}

#[test]
fn still_then_moving_then_still_pauses_loading_resumes_it_the_frame_it_moves_and_pauses_again() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    let (ahead, _) = tangents(camera.horizon_up);
    let mut still = Stillness::default();
    let reference = |world: &mut World, still: &mut Stillness<[f64; 3]>, at: [f64; 3]| {
        frame(world, still, Mode::Reference, at)
    };

    // Still: paused after the first frames, with the workers run ahead.
    for _ in 0..=STILL_FRAMES {
        reference(&mut world, &mut still, camera.position);
    }
    let_the_workers_run_ahead(&mut world, camera.position);
    assert!(reference(&mut world, &mut still, camera.position).is_empty());
    assert!(world.loading_paused());

    // Moving: from the frame the camera moves, what was held is taken in (in the first frames,
    // not in the first if the thread is kept from running for a while).
    let step = |at: [f64; 3]| -> [f64; 3] { std::array::from_fn(|a| at[a] + 0.5 * ahead[a]) };
    let mut at = camera.position;
    let mut patience = Patience::new(Duration::from_secs(60));
    loop {
        at = step(at);
        let updates = reference(&mut world, &mut still, at);
        assert!(!world.loading_paused());
        if !updates.is_empty() {
            break;
        }
        patience.wait(&world, || "nothing taken in".into());
    }
    let moved_again = at;

    // Still again: loading goes on for the first frames of the new view, then pauses.
    for _ in 0..STILL_FRAMES {
        assert!(!world.loading_paused());
        reference(&mut world, &mut still, moved_again);
    }
    assert!(world.loading_paused());
    let_the_workers_run_ahead(&mut world, moved_again);
    for _ in 0..10 {
        assert!(reference(&mut world, &mut still, moved_again).is_empty());
    }
}

#[test]
fn stillness_counts_frames_with_an_equal_key_and_starts_over_for_another() {
    let mut still = Stillness::default();
    assert_eq!(still.observe(1), 0);
    assert_eq!(still.observe(1), 1);
    assert_eq!(still.observe(1), 2);
    assert_eq!(still.observe(2), 0);
    assert_eq!(still.observe(2), 1);
    assert_eq!(still.observe(1), 0);
}

/// Bricks that the copy of the scene lists at each level, from its regions.
fn listed(scene: &Scene) -> Vec<usize> {
    scene
        .levels
        .iter()
        .map(|l| {
            (l.table_base..=l.table_base + l.table_mask)
                .map(|slot| {
                    let entry = &scene.table[slot as usize * 4..][..4];
                    if entry[3] == 0 {
                        return 0;
                    }
                    let record = &scene.regions[(entry[3] as usize - 1) * REGION_WORDS..][..16];
                    record
                        .iter()
                        .map(|w| w.count_ones() as usize)
                        .sum::<usize>()
                })
                .sum()
        })
        .collect()
}

#[test]
fn what_the_scene_thread_counts_as_drawn_is_what_the_frame_threads_copy_lists() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    // Part way through the fill, and when it is done.
    for _ in 0..10 {
        stream(&mut world, camera.position);
        pace(&world, Duration::from_millis(3));
    }
    assert!(world.waiting() > 0, "the fill is not done yet");
    world.sync().unwrap();
    assert_eq!(listed(world.scene()), world.stats().level_bricks[..LEVELS]);
    fill(&mut world, camera.position);
    assert_eq!(listed(world.scene()), world.stats().level_bricks[..LEVELS]);
    // And after the rings have followed the camera, and the bands have filled again.
    let (ahead, _) = tangents(camera.horizon_up);
    let moved: [f64; 3] = std::array::from_fn(|a| camera.position[a] + 150.0 * ahead[a]);
    world.recentre(moved).unwrap();
    fill(&mut world, moved);
    assert_eq!(listed(world.scene()), world.stats().level_bricks[..LEVELS]);
    assert!(world.stats().level_bricks.iter().sum::<usize>() > 1000);
}

#[test]
fn an_edit_is_in_the_scene_the_frame_after_the_one_that_makes_it_while_the_camera_is_followed() {
    let (mut world, server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    let depth = |world: &World| {
        crate::world::centre_hit(world.scene(), &aim)
            .expect("ground")
            .t
    };
    let whole = depth(&world);

    // The camera is on the move, so the scene thread has the rings to follow when the Edit is
    // made.
    let (ahead, _) = tangents(camera.horizon_up);
    let at = |n: i32| -> [f64; 3] {
        std::array::from_fn(|a| aim.position[a] + 2.0 * f64::from(n) * ahead[a])
    };
    for n in 1..=5 {
        world.recentre(at(n)).unwrap();
        pace(&world, FRAME);
    }
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();
    // The frame of the click does not show it: the scene thread has not been looked at since.
    assert!(
        (depth(&world) - whole).abs() < 0.5,
        "the click does not show its own Edit"
    );
    pace(&world, FRAME);
    // The frame of the click goes on and looks at the scene, which has the Edit by then.
    world.recentre(at(6)).unwrap();
    pace(&world, FRAME);
    // And the frame after has it, in any case.
    world.recentre(at(7)).unwrap();
    let dug = depth(&world);
    assert!(dug > whole + 1.0, "the hole shows: {whole}, then {dug}");

    // The server turns it down: the ground is back in the call that hears of it.
    let Ok(ClientMessage::Edit { .. }) = server.try_recv() else {
        panic!("no Edit was sent");
    };
    server
        .send(ServerMessage::Rejected {
            client_seq: 0,
            reason: RejectReason::BrushTooLarge,
        })
        .unwrap();
    assert!(world.poll().unwrap().is_some());
    assert!(
        (depth(&world) - whole).abs() < 0.5,
        "{whole} before, {} after the undo",
        depth(&world)
    );
}

#[test]
fn an_edit_the_frame_after_does_not_wait_for_slow_coarse_levels_and_reads_of_the_store_wait_a_step_at_most()
 {
    let _alone = machine_to_itself();
    let (mut world, _server, camera) = spawned_world(Run::Threads(2));
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    let depth = |world: &World| {
        crate::world::centre_hit(world.scene(), &aim)
            .expect("ground")
            .t
    };
    let whole = depth(&world);
    // A build that is not optimised takes longer than a few milliseconds to pack the Edit.
    world.set_edit_wait(Duration::from_secs(20));

    // The camera is on the move, so the scene thread has the rings to follow when the Edit is
    // made, and it is busy for a while with that before it comes to the Edit.
    let (ahead, _) = tangents(camera.horizon_up);
    let at = |n: i32| -> [f64; 3] {
        std::array::from_fn(|a| aim.position[a] + 2.0 * f64::from(n) * ahead[a])
    };
    for n in 1..=5 {
        world.recentre(at(n)).unwrap();
    }
    // The coarse levels are slow to remake (each step of them sleeps), which must not hold up the
    // Edit that is seen, nor the frame thread's reads of the store. And the thread is busy for a
    // little when the Edit is made, so that it is not done in the frame that makes it, however
    // quick the machine: the frame after waits a few milliseconds for it, and has it.
    world.worker().slow_coarse(Duration::from_millis(40));
    world.worker().stall(Duration::from_millis(2));
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();
    // The frame of the click goes on and looks at the scene, which may have the Edit already.
    world.recentre(at(6)).unwrap();
    // And the frame after has it, waiting for the thread to have packed it and not for the coarse
    // levels, which take far longer here.
    let looking = Instant::now();
    world.recentre(at(7)).unwrap();
    assert!(
        looking.elapsed() < Duration::from_secs(2),
        "the coarse levels take seconds here: {:?}",
        looking.elapsed()
    );
    let dug = depth(&world);
    assert!(dug > whole + 1.0, "the hole shows: {whole}, then {dug}");
    // The frame thread reads the store (the character, the ghost) while the coarse levels are
    // remade in steps, and waits for no more than a step.
    let mut longest = Duration::ZERO;
    for _ in 0..40 {
        let asked = Instant::now();
        drop(world.store());
        longest = longest.max(asked.elapsed());
        std::thread::sleep(Duration::from_millis(3));
    }
    assert!(longest < Duration::from_millis(25), "{longest:?}");
    world.worker().slow_coarse(Duration::ZERO);
}

/// The frame thread waits [`EDIT_WAIT`] for an Edit the scene thread is too busy to pack, and no
/// more: the thread is stalled 300 ms, and each look returns well before that stall is over.
///
/// The loaded spread of the two looks, measured over 20 runs on the 12-thread dev box with 8 CPU
/// spinners and 4 copies of this test at once: the first look (no wait) took 0.003 to 0.008 ms,
/// and the second (the `EDIT_WAIT` 4 ms timeout) 4.0 to 7.5 ms. Windows' condition-variable tick
/// is 15.6 ms, and CI's full real-thread job once overshot the old 30 ms bound (>30 ms in job
/// 152553024630, no elapsed printed). The bound is 60 ms: eight times the loaded spread and about
/// twice the CI overshoot, while a fifth of the 300 ms stall, so waiting for the busy scene thread
/// still fails.
#[test]
fn an_edit_the_scene_thread_is_too_busy_to_pack_shows_when_it_has_and_the_frame_does_not_wait() {
    let _alone = machine_to_itself();
    let (mut world, _server, camera) = spawned_world(Run::Threads(2));
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    let depth = |world: &World| {
        crate::world::centre_hit(world.scene(), &aim)
            .expect("ground")
            .t
    };
    let whole = depth(&world);
    world.worker().stall(Duration::from_millis(300));
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();
    // The two looks of the frame and the frame after: the thread is busy, and the frame thread
    // waits a few milliseconds for it and goes on with the Edit not shown.
    for _ in 0..2 {
        let looking = Instant::now();
        world.recentre(aim.position).unwrap();
        let waited = looking.elapsed();
        assert!(
            waited < Duration::from_millis(60),
            "the frame thread waited for the busy scene thread: {waited:?}"
        );
    }
    assert!((depth(&world) - whole).abs() < 0.5, "not shown yet");
    // It shows once the thread has packed it.
    let started = Instant::now();
    while (depth(&world) - whole).abs() < 0.5 {
        assert!(started.elapsed() < Duration::from_secs(5), "never shown");
        std::thread::sleep(Duration::from_millis(10));
        world.recentre(aim.position).unwrap();
    }
}

/// ADR 0006's bound on the stepped clock: the frame thread waits `EDIT_WAIT` for an Edit and no
/// more, and the Edit is in the first look after the scene thread has packed it, with the result
/// kept until it is taken. (`an_edit_the_scene_thread_is_too_busy_to_pack_shows_when_it_has_and_
/// the_frame_does_not_wait` is the same on real threads, where the wait is a condition variable's.)
#[test]
fn an_edit_a_busy_scene_thread_has_not_packed_is_waited_for_edit_wait_and_shows_in_the_first_look_after_it_has()
 {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    let depth = |world: &World| {
        crate::world::centre_hit(world.scene(), &aim)
            .expect("ground")
            .t
    };
    let whole = depth(&world);
    // The thread is busy for 300 ms of the world's time from now, as a frame's worth of the camera
    // and the arrivals would keep it: it does nothing until then, the Edit's pack included.
    let busy = Duration::from_millis(300);
    let began = world.time();
    world.worker().busy_for(busy);
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();

    // The frame of the click looks without waiting. The frame after waits for the Edit, gives up
    // at `EDIT_WAIT` on the clock with the thread still busy, and has taken nothing.
    let waited = world.time();
    assert!(
        world.recentre(aim.position).unwrap().is_none(),
        "nothing is made while the thread is busy"
    );
    assert_eq!(world.time(), waited, "the first look does not wait");
    assert!(
        world.recentre(aim.position).unwrap().is_none(),
        "nothing is taken while the thread is busy"
    );
    assert_eq!(
        world.time() - waited,
        world.edit_wait_time(),
        "the second look waits for the Edit, no more"
    );
    assert!((depth(&world) - whole).abs() < 0.5, "not shown yet");

    // Frames go by. Every look until the thread is free takes nothing (never an empty result that
    // the Edit would be lost to), and the first look after it has packed the Edit shows it.
    let mut shown = None;
    for frame in 1..=40 {
        pace(&world, FRAME);
        let looked_at = world.time();
        let update = world.recentre(aim.position).unwrap();
        assert_eq!(world.time(), looked_at, "a later look does not wait");
        if (depth(&world) - whole).abs() >= 0.5 {
            assert!(update.is_some(), "the Edit comes in an update");
            shown = Some((frame, looked_at));
            break;
        }
        assert!(update.is_none(), "nothing is taken before the Edit is");
        assert!(
            looked_at < began + busy,
            "a thread that is free has packed it by the look after: {:?} of {busy:?}",
            looked_at - began
        );
    }
    let (frame, looked_at) = shown.expect("the Edit never showed");
    assert!(
        looked_at >= began + busy,
        "it shows only once the thread was free: {:?}",
        looked_at - began
    );
    assert!(
        looked_at - FRAME < began + busy,
        "and in the first look after: frame {frame}, at {:?}",
        looked_at - began
    );
    let dug = depth(&world);
    assert!(dug > whole + 1.0, "the hole shows: {whole}, then {dug}");
}

#[test]
fn changes_made_while_a_copy_of_the_whole_scene_waits_go_into_the_copy() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    world.sync().unwrap();
    // Other bands pack the scene again, and the camera then moves, with nothing taken in between:
    // what the thread made after the copy is pasted into it, and what is taken is one whole state.
    world.worker().set_bands(Bands::with_d0(D0 * 1.2)).unwrap();
    let (ahead, _) = tangents(camera.horizon_up);
    for n in 1..=3 {
        let at: [f64; 3] = std::array::from_fn(|a| camera.position[a] + 20.0 * n as f64 * ahead[a]);
        world.worker().follow_moving(at, [0.0; 3]);
        world.worker().sync().unwrap();
    }
    let ready = world.worker().take(true).unwrap();
    let copy = ready.mirror.expect("the copy waits");
    assert!(ready.patch.is_none());
    let stats = ready.stats.unwrap();
    assert_eq!(listed(&copy), stats.level_bricks[..LEVELS]);
}

#[test]
fn a_job_that_is_done_is_always_there_to_be_taken_even_as_the_thread_goes_on_publishing() {
    let _alone = machine_to_itself();
    let (mut world, _server, camera) = spawned_world(Run::Threads(2));
    let (ahead, _) = tangents(camera.horizon_up);
    for n in 0..30 {
        // The thread has the loader's arrivals and the camera to publish all the time.
        let at: [f64; 3] = std::array::from_fn(|a| camera.position[a] + 3.0 * n as f64 * ahead[a]);
        world.recentre(at).unwrap();
        let bands = Bands::with_d0(if n % 2 == 0 { D0 * 1.1 } else { D0 });
        let update = world.set_bands(bands).unwrap();
        assert!(update.is_some(), "set {n}");
    }
}

#[test]
#[should_panic(expected = "the scene thread panicked")]
fn a_panic_on_the_scene_thread_is_a_panic_on_the_frame_thread_not_a_wait() {
    let _alone = machine_to_itself();
    let (world, _server, _camera) = spawned_world(Run::Threads(1));
    world.worker().panic();
}

/// What the frame thread does for the largest Brush at the spawn, with every wait in it, as the
/// client's frame loop does: the click, the reads of the store that the character and the ghost
/// make while the scene thread remakes the coarse levels (which at the spawn are read from the
/// generator, and take tens of milliseconds), and the looks at the scene that wait for the Edit
/// and paste it. In release each is held to a few milliseconds; a build that is not optimised only
/// runs it, with a smaller Brush. `-- --nocapture` prints them. The ghost, which is made again
/// after a click (its plan, and its outline from the masks), is held to the same few milliseconds.
///
/// The frames' waits for an Edit can expire under load before the scene thread has packed it, so
/// the end of each Edit's frames waits for the scene thread: the next camera gap is then measured
/// on the scene with the previous Edit in it. Twenty loaded runs passed 20 of 20.
///
/// In release the click, the store read, the look and the ghost are timed apart into the frame
/// thread's CPU time and its time asleep waiting (off the CPU and off the run queue, from
/// `CLOCK_THREAD_CPUTIME_ID` and `/proc/thread-self/schedstat` on Linux, see [`thread_sched`] and
/// [`elapsed_sched`]): their own work and their waits are both held, and a loaded processor
/// preempting them reads as runqueue time, which is neither. Measured in release over 20 loaded
/// runs on the 12-thread dev box (4 copies of this test at once, other agents' tests running):
/// click CPU 2.9 to 5.4 ms median and 4.2 to 10.5 ms worst, wait 0.1 to 10.1 ms; store CPU 0.05
/// to 0.10 ms, wait 0.8 to 15.0 ms; look CPU 0.04 to 0.08 ms, wait 0.9 to 4.0 ms; ghost CPU 4.0
/// to 6.7 ms, wait 0.2 to 4.6 ms. The bounds are click CPU median 8 and worst 15 ms, click wait
/// 20 ms, store CPU 2 ms and wait 30 ms, look CPU 2 ms and wait 15 ms, ghost CPU and wait 15 ms;
/// all still catch the 40 ms Edit hitch the test was written for (#156): a 200 ms sleep in the
/// click fails the wait bound.
#[test]
fn the_frame_thread_takes_a_few_milliseconds_of_the_largest_edit_at_the_spawn_with_every_wait() {
    let _alone = machine_to_itself();
    use crate::tool::Tool;
    use net::{EditMode, Shape};

    let release = !cfg!(debug_assertions);
    let (mut world, _server, camera) = spawned_world(Run::Threads(2));
    fill(&mut world, camera.position);
    let radius = if release { sim::MAX_BRUSH_RADIUS } else { 12 };
    // Before each Edit the camera stands this far from the ground along the first view. A Place
    // is centred R + 1 out from the face it hits and turned to the local up, so how far it
    // reaches towards the camera depends on that turn: at this Spawn it stops about 45 Voxels
    // short, and a model of every turn and face at the Spawn's pitch never has it enclose the
    // camera (1 Voxel short at the worst, #290's review). Every centre is within the aim's reach
    // (138 at most, of 150). The asserts below hold that the camera is in the open, and that it
    // stands the gap from the ground to 3.1 Voxels: the eroded Spawn of #291 slopes more than
    // #290's, and the worst of the eight Edits is 2.47 off (the bound is that and a quarter).
    let gap = 2.0 * f32::from(radius) + 17.0;
    let tool = |mode| Tool {
        mode,
        shape: Shape::Cube,
        radius,
        ..Tool::default()
    };
    // The worst of each, over the Edits, in milliseconds.
    let (mut store_cpu, mut store_wait, mut ghost, mut look_cpu, mut look_wait) =
        (0f64, 0f64, 0f64, 0f64, 0f64);
    let (mut click_wait, mut ghost_wait) = (0f64, 0f64);
    let mut shown = 0;
    let mut clicks = Vec::new();
    // The most frames after a click that the ghost took to show.
    let mut latest = 0;
    for n in 0..8 {
        // Two Digs to a Place: a Dig takes the ground about R + 1 away and a Place brings it about
        // 2R + 1 nearer, so a Place lands on ground dug twice and leaves more room in front of the
        // camera (about 46 Voxels after a Place at this Spawn, against about 17 with one Dig and
        // one Place in turn).
        let mode = if n % 3 == 2 {
            EditMode::Place
        } else {
            EditMode::Dig
        };
        // The allowance is a tick's credit at a time: a rest of 10 seconds fills it. The rest is
        // before the camera is put the gap from the ground, so that the previous Edit's crater is
        // in the scene that it is measured on (on the steeper ground of the Spawn that is clear of
        // water it was not, and the gap came out 13 Voxels long, #293).
        for _ in 0..600 {
            world.walk(net::MoveInput::default()).unwrap();
        }
        world.hide_ghost();
        let aim = close_to_ground(&mut world, &camera, gap);
        let before = crate::world::centre_hit(world.scene(), &aim).map(|h| h.t);
        assert!(
            before.is_some_and(|t| (t - gap).abs() < 3.1),
            "the camera stands {gap} Voxels from the ground before Edit {n}: {before:?}"
        );
        let sched = thread_sched();
        let started = Instant::now();
        world.edit(&aim, &tool(mode)).unwrap();
        let (_, cpu, wait) = elapsed_sched(started, sched);
        clicks.push(cpu);
        click_wait = click_wait.max(wait);
        // The frames after: each reads the store as the character does, makes the ghost of the
        // next click, and looks at the scene, as the frame does, with the time of a frame between.
        // Six frames are timed, and then the frames go on until the ghost is there, up to a
        // second: it is made on other threads, a few frames after the click, and must come.
        let mut appeared = None;
        for frame in 0..64 {
            if frame >= 6 && appeared.is_some() {
                break;
            }
            let sched = thread_sched();
            let asked = Instant::now();
            drop(world.store());
            let (_, cpu, wait) = elapsed_sched(asked, sched);
            store_cpu = store_cpu.max(cpu);
            store_wait = store_wait.max(wait);
            let sched = thread_sched();
            let asked = Instant::now();
            world.show_ghost(&aim, &tool(mode));
            let (_, cpu, wait) = elapsed_sched(asked, sched);
            ghost = ghost.max(cpu);
            ghost_wait = ghost_wait.max(wait);
            // The ghost that counts is the one for the current aim and up to date, not the last.
            if appeared.is_none()
                && world
                    .ghost()
                    .is_some_and(|g| !g.dirty && Some(g.op) == world.aim(&aim, &tool(mode)))
            {
                appeared = Some(frame + 1);
            }
            let sched = thread_sched();
            let asked = Instant::now();
            world.recentre(aim.position).unwrap();
            let (_, cpu, wait) = elapsed_sched(asked, sched);
            look_cpu = look_cpu.max(cpu);
            look_wait = look_wait.max(wait);
            std::thread::sleep(Duration::from_millis(16));
        }
        let appeared = appeared.unwrap_or_else(|| panic!("no ghost after 64 frames (Edit {n})"));
        latest = latest.max(appeared);
        let after = crate::world::centre_hit(world.scene(), &aim).map(|h| h.t);
        assert!(
            after.is_some_and(|t| t > 1.0),
            "after Edit {n} the camera is buried (t at most 1) or looks at no ground: {after:?}"
        );
        shown += usize::from(before != after);
        // Wait for the scene thread to pack this Edit before the next iteration measures the ground
        // for its camera gap: under load the frames' waits can expire first, and the Edit would then
        // land in the next `close_to_ground`'s sync and move the ground after the gap was measured.
        world.sync().unwrap();
    }
    clicks.sort_by(f64::total_cmp);
    let (median, worst) = (clicks[clicks.len() / 2], clicks[clicks.len() - 1]);
    eprintln!(
        "frame thread, 8 Edits of a cube of {radius}, in ms: click CPU median {median:.2} worst \
         {worst:.2}, wait {click_wait:.2}; store CPU {store_cpu:.2} wait {store_wait:.2}, look \
         CPU {look_cpu:.2} wait {look_wait:.2}, ghost CPU made after a click {ghost:.2}, wait \
         {ghost_wait:.2}, shown at the latest {latest} frames after it"
    );
    assert!(shown >= 6, "the Edits show: {shown} of 8");
    if release {
        // The click is the plan, which reads bricks the generator makes the first time (the worst
        // click), and the write. The store is not held for more than a step of the coarse levels,
        // and the looks wait for the Edit's pack for a few milliseconds at the most.
        assert!(median < 8.0 && worst < 15.0, "a hitch in the click");
        assert!(click_wait < 20.0, "the click waited: {click_wait}");
        assert!(
            store_cpu < 2.0 && store_wait < 30.0,
            "the store: {store_cpu} cpu, {store_wait} waited"
        );
        assert!(
            look_cpu < 2.0 && look_wait < 15.0,
            "the look: {look_cpu} cpu, {look_wait} waited"
        );
        assert!(
            ghost < 15.0 && ghost_wait < 15.0,
            "the ghost: {ghost} and {ghost_wait}"
        );
    }
}

/// A large Brush swept over ground that nothing has made bricks for: the ghost is there at every
/// frame (the last one stays while the bricks of the next are made on another thread, #309), it
/// follows the aim as the bricks come, and when the aim rests it is the one for where it rests.
#[test]
fn the_ghost_stays_up_while_the_aim_sweeps_and_is_for_the_aim_when_it_rests() {
    let _alone = machine_to_itself();
    use crate::tool::Tool;
    use net::{EditMode, Shape};

    let (mut world, _server, camera) = spawned_world(Run::Threads(2));
    fill(&mut world, camera.position);
    let mut aim = up_close(&mut world, &camera);
    let (_, right) = tangents(aim.horizon_up);
    let tool = Tool {
        mode: EditMode::Dig,
        shape: Shape::Cube,
        radius: if cfg!(debug_assertions) {
            12
        } else {
            sim::MAX_BRUSH_RADIUS
        },
        ..Tool::default()
    };
    let step = 0.4 * VOXELS_PER_METRE;
    // The first ghost may take a few frames; after it, there is one at every frame.
    let mut up = false;
    let mut ops = std::collections::BTreeSet::new();
    let mut last_aimed = aim;
    for _ in 0..80 {
        aim.position = std::array::from_fn(|a| aim.position[a] + step * right[a]);
        world.show_ghost(&aim, &tool);
        // Where the ground is not in reach there is nothing to aim at, and no ghost.
        if world.aim(&aim, &tool).is_none() {
            break;
        }
        last_aimed = aim;
        up |= world.ghost().is_some();
        if up {
            let ghost = world.ghost().expect("the last ghost stays");
            ops.insert(format!("{:?}", ghost.op));
        }
        world.recentre(aim.position).unwrap();
        std::thread::sleep(Duration::from_millis(8));
    }
    assert!(up, "a ghost shows during the sweep");
    assert!(ops.len() > 1, "the ghost follows the aim: {}", ops.len());
    // At rest the ghost is the one for the aim, once the bricks are made.
    let aim = last_aimed;
    let want = world.aim(&aim, &tool).expect("something is aimed at");
    for _ in 0..200 {
        world.show_ghost(&aim, &tool);
        if world.ghost().is_some_and(|g| g.op == want) {
            return;
        }
        std::thread::sleep(Duration::from_millis(16));
    }
    panic!("the ghost is not for the aim after the aim rests");
}

/// A world like [`spawned_world`] whose store has the `budget`.
fn budgeted_world(run: Run, budget: brick_store::Budget) -> (World, ServerEnd, Camera) {
    let mut store = spawned_store();
    store.set_budget(budget);
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let (world, server) = streamed(store, scene, camera.position, run);
    (world, server, camera)
}

/// The camera moved `frames` frames of `step` Voxels along the ground in `direction`, streaming.
fn fly(
    world: &mut World,
    from: [f64; 3],
    direction: [f64; 3],
    step: f64,
    frames: usize,
) -> [f64; 3] {
    let mut moved = from;
    let mut position = from;
    for _ in 0..frames {
        moved = std::array::from_fn(|a| moved[a] + direction[a] * step);
        position = over_the_ground(&world.store(), moved);
        world.recentre(position).unwrap();
        stream(world, position);
        pace(world, FRAME);
    }
    position
}

/// Streams with the camera at `camera` until the resident set is complete and the store is within
/// its budget's limit.
fn settle(world: &mut World, camera: [f64; 3]) {
    let mut patience = Patience::new(Duration::from_secs(120));
    loop {
        stream(world, camera);
        world.sync().unwrap();
        if idle(world) && !world.store().over_limit() {
            return;
        }
        patience.wait(world, || {
            format!(
                "does not settle: idle {}, {} held of a limit of {}, {} evicted, {} edited",
                idle(world),
                world.store().streamed_len(),
                world.store().budget().unwrap().limit(),
                world.store().evicted_len(),
                world.store().diverged_len()
            )
        });
    }
}

/// Frames of 20 Voxels in each leg of the flight away and of the flight back: a shell holds fewer
/// bricks since #142 leaves the air and the buried bricks out of a unit, and what one shell adds to
/// the store beyond the ones before is a few per cent, so two legs take it over its limit.
const FLIGHT_FRAMES: usize = 1500;

#[test]
fn flying_away_and_back_keeps_the_store_within_its_budget_and_leaves_no_hole_or_stale_edit() {
    // The budget is what the complete set holds with the camera at the spawn, and 7 per cent over:
    // the complete set elsewhere is a few per cent more or less, and a store that cannot get under
    // its limit with everything wanted is left alone by eviction for a while (`EVICT_RETRY`), so
    // the margin is the most that the flight takes the store over (3 per cent a shell), less a little.
    let (mut first, _s, spawn) = spawned_world(Run::Stepped);
    fill(&mut first, spawn.position);
    first.sync().unwrap();
    let full = first.store().streamed_len();
    drop(first);
    let budget = brick_store::Budget {
        bricks: full * 107 / 100,
        overflow: 0.01,
    };
    let (mut world, _server, spawn) = budgeted_world(Run::Stepped, budget);
    fill(&mut world, spawn.position);

    // Dig at the spawn, so that there is an Edit to keep.
    let aim = up_close(&mut world, &spawn);
    let at = crate::world::centre_hit(world.scene(), &aim)
        .expect("ground")
        .voxel;
    assert!(world.store().voxel_at(0, VoxelCoord(at)).is_some());
    // The scene shows the crater: a ray at the Voxel goes deeper than it did.
    let ray = ray_through(aim.position, at.map(f64::from));
    let before_t = trace(world.scene(), &ray).expect("ground").t;
    dig_and_wait(&mut world, &aim);
    let dug_t = trace(world.scene(), &ray).expect("ground").t;
    assert!(dug_t > before_t + 2.0, "{before_t} {dug_t}");
    assert!(world.store().voxel_at(0, VoxelCoord(at)).is_none());
    assert!(world.store().diverged_len() > 0);
    // A brick of the ground 120 Voxels along from the crater, outside what the crater keeps (60
    // Voxels was in the crater's own unit at the Spawn that #293's review gave the test map).
    let (ahead, right) = tangents(spawn.horizon_up);
    let probe = {
        let store = world.store();
        let beside = over_the_ground(
            &store,
            std::array::from_fn(|a| at[a] as f64 + ahead[a] * 120.0),
        );
        let up = beside.map(|c| c / norm(beside));
        let brick = (0..80)
            .map(|i| {
                VoxelCoord(std::array::from_fn(|a| {
                    (beside[a] - up[a] * f64::from(i)).round() as i32
                }))
                .brick()
            })
            .find(|&b| store.holds(0, b))
            .expect("the ground beside the crater is held");
        assert!(store.children_resident(1, brick.parent()));
        brick
    };

    // Fly away far enough that the spawn's units are left behind, and then on to the side, so that
    // the shells that it passes through are three and more than the limit holds, and settle there.
    let turn = fly(&mut world, aim.position, ahead, 20.0, FLIGHT_FRAMES);
    let away = fly(&mut world, turn, right, 20.0, FLIGHT_FRAMES);
    settle(&mut world, away);
    {
        let store = world.store();
        eprintln!(
            "complete set {full}; after the flight {} (limit {}), {} bricks evicted",
            store.streamed_len(),
            budget.limit(),
            store.evicted_len()
        );
        assert!(store.streamed_len() <= budget.limit());
        assert!(store.evicted_len() > 0, "the flight left units to evict");
        assert!(store.diverged_len() > 0, "the Edit is still the store's");
        assert!(
            !store.children_resident(1, probe.parent()) && !store.holds(0, probe),
            "a unit near the spawn that nothing keeps was evicted"
        );
    }

    // Back at the spawn the area is streamed in again: ground at level 0 under the camera, and the
    // crater where it was dug.
    let turn = fly(&mut world, away, right.map(|c| -c), 20.0, FLIGHT_FRAMES);
    fly(&mut world, turn, ahead.map(|c| -c), 20.0, FLIGHT_FRAMES);
    let back = aim.position;
    world.recentre(back).unwrap();
    settle(&mut world, back);
    let down = ray_through(back, std::array::from_fn(|a| back[a] - spawn.horizon_up[a]));
    let hit = trace(world.scene(), &down).expect("ground under the camera");
    assert_eq!(world.scene().level_at(hit.voxel), Some(0));
    assert!(world.store().voxel_at(0, VoxelCoord(at)).is_none());
    assert!(
        world.store().holds(0, probe),
        "the unit that was evicted is streamed in again"
    );
    let again = trace(world.scene(), &ray).expect("ground").t;
    assert!(
        (again - dug_t).abs() <= 1.0,
        "the crater is in the scene: the ray hit at {dug_t} when it was dug and at {again} now"
    );
    assert!(world.store().streamed_len() <= budget.limit());
}

/// A world like [`spawned_world`] with the residency margins of ADR 0004 and a `budget` if given.
fn margined_world(run: Run, budget: Option<brick_store::Budget>) -> (World, ServerEnd, Camera) {
    margined_world_under(run, budget, true)
}

/// [`margined_world`] with the horizon cap (#146) if `capped`, or without it.
fn margined_world_under(
    run: Run,
    budget: Option<brick_store::Budget>,
    capped: bool,
) -> (World, ServerEnd, Camera) {
    let mut store = spawned_store();
    if let Some(budget) = budget {
        store.set_budget(budget);
    }
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let mut scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    if capped {
        scene.set_horizon(&store, crate::horizon(planet())).unwrap();
    }
    scene.set_margins(&store, render::lod::Margins::standard());
    let (world, server) = streamed(store, scene, camera.position, run);
    (world, server, camera)
}

#[test]
fn margins_make_more_of_the_store_resident_and_draw_no_more() {
    let (mut plain, _s, camera) = spawned_world(Run::Stepped);
    fill(&mut plain, camera.position);
    plain.sync().unwrap();
    let (mut margined, _s2, camera) = margined_world_under(Run::Stepped, None, false);
    margined.count_soft_misses();
    // The count is live: with the Guard standing in for what the bands split, bricks are drawn
    // coarser than they ask until the fill is done.
    let mut missed = 0;
    let mut patience = Patience::new(Duration::from_secs(180));
    while !idle(&margined) {
        stream(&mut margined, camera.position);
        missed = missed.max(margined.stats().soft_misses);
        patience.wait(&margined, || "the resident set does not fill".into());
    }
    assert!(missed > 0, "the fill has soft misses to count");
    margined.sync().unwrap();
    let drawn = |w: &World| (0..LEVELS).map(|l| w.level_bricks(l)).collect::<Vec<_>>();
    // A margin is not drawn: the bricks that are, are the bands'. It draws fewer, even, since the
    // bricks it makes resident are known to be full beside the ones that are drawn, which buries more.
    let (a, b) = (drawn(&plain), drawn(&margined));
    eprintln!("drawn per level {a:?} without margins, {b:?} with");
    assert!(a.iter().zip(&b).all(|(plain, margin)| margin <= plain));
    let (a, b) = (
        plain.store().streamed_len(),
        margined.store().streamed_len(),
    );
    eprintln!("store counted {a} without margins, {b} with");
    assert!(b > a + a / 50, "the margin adds units: {a} {b}");
    // Nothing the bands do not ask for yet is a soft miss. The scene thread counts every so often
    // (the world's clock moves on past that).
    pace(&margined, Duration::from_secs(1));
    stream(&mut margined, camera.position);
    assert_eq!(margined.stats().soft_misses, 0);
}

#[test]
fn flying_with_margins_evicts_the_trail_and_keeps_the_margin_the_camera_is_in() {
    let (mut first, _s, spawn) = margined_world(Run::Stepped, None);
    fill(&mut first, spawn.position);
    first.sync().unwrap();
    let full = first.store().streamed_len();
    drop(first);
    let budget = brick_store::Budget {
        bricks: full * 102 / 100,
        overflow: 0.01,
    };
    let (mut world, _server, spawn) = margined_world(Run::Stepped, Some(budget));
    world.count_soft_misses();
    fill(&mut world, spawn.position);
    let (ahead, right) = tangents(spawn.horizon_up);
    let turn = fly(&mut world, spawn.position, ahead, 20.0, FLIGHT_FRAMES);
    let away = fly(&mut world, turn, right, 20.0, FLIGHT_FRAMES);
    settle(&mut world, away);
    world.sync().unwrap();
    let store = world.store();
    eprintln!(
        "complete set {full}; after the flight {} (limit {}), {} bricks evicted",
        store.streamed_len(),
        budget.limit(),
        store.evicted_len()
    );
    assert!(store.evicted_len() > 0, "the flight left units to evict");
    assert!(store.streamed_len() <= budget.limit());
    drop(store);
    // Settled: nothing the margin wants is missing, and eviction left the units it wants alone
    // (else the scene thread would be generating them again, and the loader would not be idle).
    // The scene thread counts every so often: the world's clock moves on past that.
    pace(&world, Duration::from_secs(1));
    stream(&mut world, away);
    world.sync().unwrap();
    assert!(idle(&world));
    assert_eq!(world.stats().soft_misses, 0);
}

#[test]
fn a_hole_made_and_filled_between_two_sampled_looks_is_counted_at_the_publish() {
    // The real-time bench's sampled look is every 5 s and at the end of a path: a hole that opens
    // and fills between two looks is missed by it. The scene's own count is at every publish.
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_soft_misses();
    world.measure_scene_thread();
    fill(&mut world, camera.position);
    stream(&mut world, camera.position);
    let (level, coord) = world
        .worker()
        .split_near_for_test(camera.position)
        .expect("the spawn's scene splits a brick");
    let scans = world.stats().work.hole_scans;
    let found = world.stats().work.holes_found;
    assert_eq!(world.stats().holes, 0);
    // Make a hole: the children of a split brick are gone from the store, as eviction would leave
    // them if it took what the scene draws.
    assert!(
        world.worker().evict_children_for_test(level, coord),
        "eviction took the children of the split brick ({level}, {coord:?})"
    );
    stream(&mut world, camera.position);
    assert_eq!(
        world.stats().work.hole_scans,
        scans,
        "no sampled look was due"
    );
    assert_eq!(
        world.stats().work.holes_found,
        found,
        "the sampled look did not see it"
    );
    assert_eq!(world.stats().holes, 1, "the publish counted the hole");
    // Fill it before the next sampled look: its children are resident again.
    world
        .worker()
        .arrive_children_for_test(level, coord)
        .unwrap();
    stream(&mut world, camera.position);
    assert_eq!(
        world.stats().holes,
        0,
        "the publish counted the hole filled"
    );
    assert_eq!(
        world.stats().work.hole_scans,
        scans,
        "still no sampled look"
    );
}

#[test]
fn a_look_now_counts_the_soft_misses_and_looks_for_holes_whatever_the_clock_says() {
    // The look for holes is due every 5 s of the world's clock, which steps do not move by that
    // much: only a look that is asked for happens.
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    world.measure_scene_thread();
    let looks = world.stats().work.hole_scans;
    let (ahead, _) = tangents(camera.horizon_up);
    let moved = over_the_ground(
        &world.store(),
        std::array::from_fn(|a| camera.position[a] + ahead[a] * 2.0 * D0),
    );
    stream(&mut world, moved);
    // The soft misses are not counted yet, so what the scene thread said of them stands at its
    // first value while bricks wait: a count that is not of this camera (a settle time read from it
    // would be about 0).
    assert!(world.waiting() > 0, "the camera moved to where bricks wait");
    assert_eq!(world.stats().soft_misses, 0);
    world.count_soft_misses();
    assert_eq!(world.stats().work.hole_scans, looks, "no look is due");
    // A look for the count alone does not look for holes.
    world.look_now(false).unwrap();
    assert!(world.stats().soft_misses > 0, "the count was made now");
    assert_eq!(world.stats().work.hole_scans, looks);
    // A look for holes does, once, and then it is not due again until the clock says so.
    world.look_now(true).unwrap();
    assert_eq!(world.stats().work.hole_scans, looks + 1);
    stream(&mut world, moved);
    assert_eq!(world.stats().work.hole_scans, looks + 1);
    assert_eq!(world.stats().work.holes_found, 0);
}

/// A 25 km Planet, the smallest a player can set (#543), streams around its Spawn with no hole:
/// at the Spawn, and after the camera has gone on over the ground.
#[test]
fn a_planet_of_the_smallest_radius_streams_around_its_spawn_with_no_hole() {
    let radius =
        planet_gen::world_map::scaling::radius_voxels(planet_gen::world_map::MIN_RADIUS_KM);
    let planet = Planet::new(WorldMap::with_radius(SEED, 256, radius));
    let ground = planet.spawn();
    let mut store = planet.crust_around(ground, RING, LEVELS - 1);
    hold_guard(&mut store, &planet, GUARD_FIRST);
    let mut camera = crate::spawn_camera(ground, planet.spawn_facing());
    let bound = Bound {
        centre: [0; 3],
        radius: planet.max_radius(),
    };
    let scene = Scene::rings(&store, camera.position, bands(), bound).unwrap();
    let (mut world, _server) = streamed(store, scene, camera.position, Run::Stepped);
    world.measure_scene_thread();
    let (ahead, _) = tangents(camera.horizon_up);
    for leg in 0..3 {
        if leg > 0 {
            let on =
                std::array::from_fn(|a| camera.position[a] + ahead[a] * 100.0 * VOXELS_PER_METRE);
            camera.position = over_the_ground(&world.store(), on);
        }
        fill(&mut world, camera.position);
        let before = world.stats().work;
        world.look_now(true).unwrap();
        let after = world.stats().work;
        assert!(after.hole_scans > before.hole_scans, "leg {leg}: no look");
        assert_eq!(after.holes_found, 0, "leg {leg}: holes");
        assert_eq!(world.stats().holes, 0, "leg {leg}: holes");
    }
}

/// The count of the soft misses looks at every brick that waits, so it is spaced by what it takes,
/// and the bench still reads the full scan where it relies on it: after a look that is asked for,
/// and once nothing waits, over a stream of requests and arrivals with a camera that flies and
/// stops. In between, it is the last count.
#[test]
fn a_spaced_count_of_the_soft_misses_is_the_full_scan_wherever_it_is_relied_on() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_soft_misses();
    // A count of 40 ms of the thread's clock is not made again for 800 ms, or 48 frames.
    world.worker().slow_counts(Duration::from_millis(40));
    let (ahead, _) = tangents(camera.horizon_up);
    let mut patience = Patience::new(Duration::from_secs(180));
    let (mut stale, mut looks, mut empty) = (0, 0, 0);
    for frame in 0.. {
        let along = f64::from(frame.min(120)) * 0.05 * D0;
        let to = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| camera.position[a] + ahead[a] * along),
        );
        stream(&mut world, to);
        let (_, full) = world.worker().counted();
        stale += usize::from(world.stats().soft_misses_by_level != full);
        if world.waiting() == 0 {
            empty += 1;
            assert_eq!(world.stats().soft_misses, 0, "frame {frame}: nothing waits");
        }
        if frame % 17 == 5 {
            // Loading is held so that nothing arrives after the look, in the same round.
            world.pause_loading(true);
            world.look_now(false).unwrap();
            let (_, full) = world.worker().counted();
            assert_eq!(world.stats().soft_misses_by_level, full, "frame {frame}");
            assert_eq!(world.stats().soft_misses, full.iter().sum::<usize>());
            looks += usize::from(world.stats().soft_misses > 0);
            world.pause_loading(false);
        }
        if frame > 120 && idle(&world) {
            break;
        }
        patience.wait(&world, || "the resident set does not fill".into());
    }
    assert!(
        stale > 0,
        "the count is spaced: it is not the scan at every frame"
    );
    assert!(looks > 0 && empty > 0, "{looks} {empty}");
}

/// However long a count takes, the thread spends one part in twenty of its time on it at the most:
/// counted in counts of a given length, against the time that the clock has gone on.
#[test]
fn counting_the_soft_misses_takes_a_twentieth_of_the_time_at_the_most() {
    const COUNT: Duration = Duration::from_millis(40);
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_soft_misses();
    world.worker().slow_counts(COUNT);
    // Loading is held, so that the loader cannot keep up with the camera and end the waiting: a
    // count that is due because nothing waits is not one that is spaced.
    world.pause_loading(true);
    let (ahead, _) = tangents(camera.horizon_up);
    let frames = 300;
    for frame in 0..frames {
        let along = f64::from(frame) * 0.05 * D0;
        let to = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| camera.position[a] + ahead[a] * along),
        );
        stream(&mut world, to);
        assert!(
            world.waiting() > 0,
            "frame {frame}: a count has bricks to look at"
        );
        pace(&world, FRAME);
    }
    let (counts, _) = world.worker().counted();
    let time = FRAME * frames + COUNT * u32::try_from(counts).unwrap();
    assert!(counts > 2, "the counting goes on: {counts}");
    // The first may be made at once.
    assert!(
        COUNT * u32::try_from(counts - 1).unwrap() * 20 <= time,
        "{counts} counts in {time:?}"
    );
}

/// The look for holes that is only due (every 5 s of the world's clock) is not made while the
/// bands are speed-scaled: on the 4090 it held the store's read lock for 90 ms in a flight and the
/// camera had misses in the second after it (#168). It is made when the camera has slowed.
#[test]
fn a_look_for_holes_that_is_due_waits_for_a_camera_that_has_slowed() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    fill(&mut world, camera.position);
    world.measure_scene_thread();
    let looks = world.stats().work.hole_scans;
    let step = 50.0 * brick_store::VOXELS_PER_METRE / 60.0;
    let (ahead, _) = tangents(camera.horizon_up);
    let mut moved = camera.position;
    // 6 s of a flight at 50 m/s: the look is due after 5.
    for _ in 0..360 {
        moved = std::array::from_fn(|a| moved[a] + ahead[a] * step);
        let at = over_the_ground(&world.store(), moved);
        stream(&mut world, at);
        pace(&world, FRAME);
    }
    assert_eq!(
        world.stats().work.hole_scans,
        looks,
        "a look was made in the flight"
    );
    // Stopped: the depth is given back after its hold, and the look that was due is made.
    let at = over_the_ground(&world.store(), moved);
    let mut patience = Patience::new(Duration::from_secs(60));
    while world.stats().work.hole_scans == looks {
        stream(&mut world, at);
        patience.wait(&world, || "no look for holes after the stop".into());
    }
    assert_eq!(world.stats().work.hole_scans, looks + 1);
}

#[test]
fn a_prefetch_lead_makes_bricks_ahead_that_a_camera_without_one_does_not() {
    let (mut without, _s, camera) = spawned_world(Run::Stepped);
    fill(&mut without, camera.position);
    let (ahead, _) = tangents(camera.horizon_up);
    let (mut leading, _s2, _) = spawned_world(Run::Stepped);
    fill(&mut leading, camera.position);
    // Both stand at the same place 120 Voxels on, and the one that looks ahead is given a
    // velocity of 7.5 m/s (the test Planet is small, so the places a lead looks at are near its
    // ground only if it is short). The velocity is given, not worked out from the time of the
    // frames (the unit tests in world.rs cover that), and the path is not walked, so that what
    // is held does not depend on which frames the scene thread saw.
    let speed = 7.5 * VOXELS_PER_METRE;
    let velocity = ahead.map(|c| c * speed);
    let end: [f64; 3] = std::array::from_fn(|a| camera.position[a] + ahead[a] * 120.0);
    for (world, velocity) in [(&mut without, [0.0; 3]), (&mut leading, velocity)] {
        let mut patience = Patience::new(Duration::from_secs(180));
        loop {
            world.recentre_moving(end, velocity).unwrap();
            world.sync().unwrap();
            // `lag` is 0 once the scene thread has taken the update that moved it to `end`: the
            // thread can drop one that comes while it is busy, and then the world is idle at the
            // spawn.
            if idle(world) && world.lag(end) == 0.0 {
                break;
            }
            patience.wait(world, || "does not settle".into());
        }
    }
    // The bricks that only the leading world holds are ahead of the camera: the lead made them.
    let (plain, led) = (without.store(), leading.store());
    let mut only_led = Vec::new();
    for level in 0..LEVELS {
        let held = plain.level(level).unwrap().sorted_coords();
        for coord in led.level(level).unwrap().sorted_coords() {
            if held.binary_search(&coord).is_err() {
                only_led.push((level, coord));
            }
        }
    }
    eprintln!(
        "{} bricks are held with a lead and not without",
        only_led.len()
    );
    assert!(!only_led.is_empty(), "the lead makes bricks");
    let ahead_of_end = only_led
        .iter()
        .filter(|(level, coord)| {
            let edge = f64::from(brick_store::BRICK_SIZE << level);
            let along: f64 = (0..3)
                .map(|a| (f64::from(coord.0[a]) + 0.5) * edge - end[a])
                .zip(ahead)
                .map(|(d, t)| d * t)
                .sum();
            along > 0.0
        })
        .count();
    eprintln!("{ahead_of_end} of them are ahead of the camera");
    assert_eq!(
        ahead_of_end,
        only_led.len(),
        "what the lead made is all ahead of the camera: {ahead_of_end} of {}",
        only_led.len()
    );
}

#[test]
fn at_the_cap_the_farthest_bands_are_coarsened_instead_of_a_wanted_brick_dropped() {
    // The budget is a share of the complete set with the margins: less than the bands want.
    let (mut full, _s, camera) = margined_world(Run::Stepped, None);
    fill(&mut full, camera.position);
    full.sync().unwrap();
    let complete = full.store().streamed_len();
    let drawn: usize = (0..LEVELS).map(|l| full.level_bricks(l)).sum();
    drop(full);
    let budget = brick_store::Budget {
        bricks: complete * 90 / 100,
        overflow: 0.02,
    };
    let (mut world, _server, camera) = margined_world(Run::Stepped, Some(budget));
    world.count_soft_misses();
    let mut patience = Patience::new(Duration::from_secs(120));
    loop {
        stream(&mut world, camera.position);
        world.sync().unwrap();
        if idle(&world) && !world.store().over_limit() && world.stats().coarsening > 0 {
            break;
        }
        patience.wait(&world, || {
            format!(
                "does not settle: {} counted of {}, coarsening {}",
                world.store().streamed_len(),
                budget.limit(),
                world.stats().coarsening
            )
        });
    }
    let now: usize = (0..LEVELS).map(|l| world.level_bricks(l)).sum();
    eprintln!(
        "coarsening {} steps: {} counted of a limit of {}, {} bricks drawn of {drawn}",
        world.stats().coarsening,
        world.store().streamed_len(),
        budget.limit(),
        now
    );
    assert!(now < drawn, "the scene is coarser: {now} of {drawn}");
    // Coarser, not holes: the ground under the camera is still drawn, at level 0.
    let down = ray_through(
        camera.position,
        std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
    );
    let hit = trace(world.scene(), &down).expect("ground under the camera");
    assert_eq!(world.scene().level_at(hit.voxel), Some(0));
}

#[test]
fn coarsening_stands_while_what_is_wanted_does_not_fit_and_is_taken_back_when_it_does() {
    let (mut full, _s, camera) = margined_world(Run::Stepped, None);
    fill(&mut full, camera.position);
    full.sync().unwrap();
    let complete = full.store().streamed_len();
    drop(full);
    let budget = |share: usize| brick_store::Budget {
        bricks: complete * share / 100,
        overflow: 0.02,
    };
    let (mut world, _server, camera) = margined_world(Run::Stepped, Some(budget(90)));
    let mut patience = Patience::new(Duration::from_secs(240));
    let mut settle = |world: &mut World, done: &dyn Fn(&World) -> bool, what: &str| loop {
        stream(world, camera.position);
        world.sync().unwrap();
        if idle(world) && done(world) {
            return;
        }
        patience.wait(world, || {
            format!(
                "{what}: coarsening {}, {} held of a limit of {}",
                world.stats().coarsening,
                world.store().streamed_len(),
                world.store().budget().unwrap().limit()
            )
        });
    };
    // Less room than the bands want: it coarsens, and settles within the limit.
    settle(
        &mut world,
        &|w| w.stats().coarsening > 0 && !w.store().over_limit(),
        "does not coarsen under a budget it does not fit",
    );
    // It stands: what is wanted at the step before still does not fit, so a few holds later (300 ms
    // each in a test) the steps are what they were, not taken back and made again.
    let steps = world.stats().coarsening;
    for _ in 0..30 {
        pace(&world, Duration::from_millis(100));
        stream(&mut world, camera.position);
        world.sync().unwrap();
    }
    assert_eq!(world.stats().coarsening, steps, "the steps are not stable");
    eprintln!("stands at {steps} steps");
    // Room for it (what the camera wants fell, or the budget grew): the steps are taken back,
    // one each hold, to none, and it is not coarsened again.
    world.set_budget(budget(140));
    let mut patience = Patience::new(Duration::from_secs(60));
    while world.stats().coarsening > 0 {
        stream(&mut world, camera.position);
        patience.wait(&world, || {
            format!(
                "the steps are never taken back: {} steps",
                world.stats().coarsening
            )
        });
    }
    pace(&world, Duration::from_millis(1000));
    stream(&mut world, camera.position);
    world.sync().unwrap();
    assert_eq!(world.stats().coarsening, 0);
    assert!(!world.store().over_limit());
}

/// A device whose scene cap is below the complete resident set lowers the LOD bands instead of
/// returning a size error (#438): the farthest bands are coarsened, the scene stays within the
/// cap, and there are no holes.
#[test]
fn a_device_scene_cap_coarsens_the_farthest_bands_instead_of_a_size_error() {
    let (mut full, _s, camera) = margined_world(Run::Stepped, None);
    fill(&mut full, camera.position);
    full.sync().unwrap();
    let complete_words = (full.used_bytes() / 4) as usize;
    let drawn: usize = (0..LEVELS).map(|l| full.level_bricks(l)).sum();
    drop(full);
    let budget_words = complete_words * 80 / 100;
    let paging = ScenePaging {
        page_words: 1 << 25,
        page_shift: 25,
        pages: 4,
        single_buffer_words: complete_words,
        bricks_words: complete_words,
        budget_words,
    };
    let (mut world, _server, camera) = margined_world(Run::Stepped, None);
    world.set_scene_paging(paging);
    world.count_holes();
    let mut patience = Patience::new(Duration::from_secs(240));
    loop {
        stream(&mut world, camera.position);
        world.sync().unwrap();
        if idle(&world) && world.stats().coarsening > 0 && world.stats().soft_misses == 0 {
            break;
        }
        patience.wait(&world, || {
            format!(
                "does not coarsen at the device cap: {} words of {budget_words}, coarsening {}",
                world.used_bytes() / 4,
                world.stats().coarsening
            )
        });
    }
    let now: usize = (0..LEVELS).map(|l| world.level_bricks(l)).sum();
    assert!(world.stats().coarsening > 0);
    assert!(now < drawn, "the scene is coarser: {now} of {drawn}");
    assert!(
        (world.used_bytes() / 4) as usize <= budget_words,
        "the scene stayed within its device cap: {} words of {budget_words}",
        world.used_bytes() / 4
    );
    assert_eq!(world.stats().work.holes_found, 0, "holes at the device cap");
    world.look_now(true).unwrap();
    assert_eq!(world.stats().work.holes_found, 0, "holes at the cap's look");
    let down = ray_through(
        camera.position,
        std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
    );
    let hit = trace(world.scene(), &down).expect("ground under the camera");
    assert_eq!(world.scene().level_at(hit.voxel), Some(0));
}

/// A scene whose bricks grow into the limit of the pages' address space recovers by making the
/// scene again with coarser bands until it fits, instead of failing with a buffer-size error
/// (#438). The scene budget is above the scene's size, so the device cap of the previous test is
/// not what coarsens it: the `BufferLimit` is.
#[test]
fn a_buffer_limit_recovers_by_coarsening_and_keeps_the_pages_inside_their_limit() {
    let (mut full, _s, camera) = margined_world(Run::Stepped, None);
    fill(&mut full, camera.position);
    full.sync().unwrap();
    let complete_words = (full.used_bytes() / 4) as usize;
    let drawn: usize = (0..LEVELS).map(|l| full.level_bricks(l)).sum();
    drop(full);
    let bricks_words = complete_words * 60 / 100;
    let paging = ScenePaging {
        page_words: 1 << 25,
        page_shift: 25,
        pages: 4,
        single_buffer_words: complete_words * 2,
        bricks_words,
        budget_words: complete_words * 2,
    };
    let (mut world, _server, camera) = margined_world(Run::Stepped, None);
    world.set_scene_paging(paging);
    world.count_holes();
    let mut patience = Patience::new(Duration::from_secs(240));
    loop {
        stream(&mut world, camera.position);
        world.sync().unwrap();
        if idle(&world) && world.stats().coarsening > 0 {
            break;
        }
        patience.wait(&world, || {
            format!(
                "does not recover at the bricks limit: {} bricks words of {bricks_words}, \
                 coarsening {}",
                world.scene().bricks.len(),
                world.stats().coarsening
            )
        });
    }
    let now: usize = (0..LEVELS).map(|l| world.level_bricks(l)).sum();
    assert!(world.stats().coarsening > 0);
    assert!(now < drawn, "the scene is coarser: {now} of {drawn}");
    assert!(
        world.scene().bricks.len() <= bricks_words,
        "the recovered scene is inside the pages' limit: {} of {bricks_words}",
        world.scene().bricks.len()
    );
    world.look_now(true).unwrap();
    assert_eq!(
        world.stats().work.holes_found,
        0,
        "holes after the recovery"
    );
    let down = ray_through(
        camera.position,
        std::array::from_fn(|a| camera.position[a] - camera.horizon_up[a]),
    );
    let hit = trace(world.scene(), &down).expect("ground under the camera");
    assert_eq!(world.scene().level_at(hit.voxel), Some(0));
}

/// The steps of coarsening are held back while the view is Still, like following the camera (#217):
/// each is a rebuild of the scene, which would restart the Reference view. They are taken the
/// frame the view stops being Still.
#[test]
fn coarsening_steps_are_not_taken_back_while_the_view_is_still_and_are_when_it_is_not() {
    let (mut full, _s, camera) = margined_world(Run::Stepped, None);
    fill(&mut full, camera.position);
    full.sync().unwrap();
    let complete = full.store().streamed_len();
    drop(full);
    let budget = |share: usize| brick_store::Budget {
        bricks: complete * share / 100,
        overflow: 0.02,
    };
    let (mut world, _server, camera) = margined_world(Run::Stepped, Some(budget(90)));
    let mut patience = Patience::new(Duration::from_secs(240));
    loop {
        stream(&mut world, camera.position);
        world.sync().unwrap();
        if idle(&world) && world.stats().coarsening > 0 && !world.store().over_limit() {
            break;
        }
        patience.wait(&world, || "does not coarsen".into());
    }
    let steps = world.stats().coarsening;
    // Room for the steps to be taken back, and the view Still: for many holds nothing is taken
    // back and no update is taken in.
    world.set_budget(budget(140));
    let mut still = Stillness::default();
    let before = world.still_cuts();
    for _ in 0..30 {
        pace(&world, Duration::from_millis(100));
        let updates = frame(&mut world, &mut still, Mode::Reference, camera.position);
        world.sync().unwrap();
        assert!(updates.is_empty() || !world.loading_paused());
    }
    assert!(world.loading_paused());
    assert_eq!(world.stats().coarsening, steps, "a step was taken back");
    assert!(world.still_cuts().since(before).cuts <= 1);
    // The view changes: the steps are taken back, one each hold, as they are for any view.
    let mut patience = Patience::new(Duration::from_secs(60));
    let mut at = camera.position;
    while world.stats().coarsening > 0 {
        at = std::array::from_fn(|a| at[a] + 1e-3);
        frame(&mut world, &mut still, Mode::Reference, at);
        patience.wait(&world, || {
            format!("the steps are not taken back: {}", world.stats().coarsening)
        });
    }
}

/// A scene thread that is parked (nothing asked of it, the camera exactly still) wakes by itself
/// when a coarsening hold is over, and takes the steps back: that is the thread's wait, which a
/// stepped scene thread does not have, so this one runs with real threads.
#[test]
fn a_parked_scene_thread_takes_the_coarsening_steps_back_when_the_hold_is_over() {
    let _alone = machine_to_itself();
    let (mut full, _s, camera) = margined_world(Run::Threads(2), None);
    fill(&mut full, camera.position);
    full.sync().unwrap();
    let complete = full.store().streamed_len();
    drop(full);
    let budget = |share: usize| brick_store::Budget {
        bricks: complete * share / 100,
        overflow: 0.02,
    };
    let (mut world, _server, camera) = margined_world(Run::Threads(2), Some(budget(90)));
    let mut patience = Patience::new(Duration::from_secs(240));
    loop {
        stream(&mut world, camera.position);
        world.sync().unwrap();
        if idle(&world) && world.stats().coarsening > 0 && !world.store().over_limit() {
            break;
        }
        patience.wait(&world, || {
            format!(
                "does not coarsen: {} steps, {} units of a limit of {}, {} bricks waiting, {} jobs",
                world.stats().coarsening,
                world.store().streamed_len(),
                world.store().budget().map_or(0, |b| b.limit()),
                world.waiting(),
                world.loader().map_or(0, |l| l.pending),
            )
        });
    }
    // The camera is exactly still and nothing is waited for with `sync` (which wakes the scene
    // thread): the thread looks at the clock itself, or it stays coarse for good.
    world.set_budget(budget(140));
    let given_back = Instant::now();
    while world.stats().coarsening > 0 {
        stream(&mut world, camera.position);
        assert!(
            given_back.elapsed() < Duration::from_secs(60),
            "a parked scene thread never takes the steps back: {} steps",
            world.stats().coarsening
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(1000));
    stream(&mut world, camera.position);
    world.sync().unwrap();
    assert_eq!(world.stats().coarsening, 0);
    assert!(!world.store().over_limit());
}

/// What the world was after one frame of [`scenario`].
#[derive(Debug, PartialEq)]
struct FrameTrace {
    /// The bricks the store counts, the bricks drawn at each level, the soft misses the scene thread
    /// reported, the bricks waiting, and what the loader had generated.
    streamed: usize,
    drawn: [usize; LEVELS],
    soft_misses: usize,
    waiting: usize,
    generated: u64,
    /// The incremental hole count and what was published: publishes, those with a hole, and the
    /// holes at them summed.
    holes: usize,
    publishes: u64,
    hole_publishes: u64,
    holes_at_publish: u64,
}

/// What the world was after each frame of [`scenario`], and what was resident and drawn at its end.
#[derive(Debug, PartialEq)]
struct Trace {
    frames: Vec<FrameTrace>,
    /// A hash of every brick the store holds, level by level, and of the words that the drawn scene
    /// is made of.
    resident: u64,
    drawn: u64,
}

/// The camera standing at the spawn for a while and then walking, a frame at a time, with the soft
/// misses and the incremental hole count counted, and an Edit in the middle of it.
fn scenario(run: Run) -> Trace {
    use std::hash::{Hash, Hasher};
    let (mut world, _server, spawn) = spawned_world(run);
    world.count_soft_misses();
    world.measure_scene_thread();
    let (ahead, _) = tangents(spawn.horizon_up);
    let mut frames = Vec::new();
    let mut at = spawn.position;
    for frame in 0..240 {
        if frame >= 60 {
            at = over_the_ground(
                &world.store(),
                std::array::from_fn(|a| at[a] + ahead[a] * 0.4 * VOXELS_PER_METRE),
            );
        }
        if frame == 150 {
            world
                .edit(&within_reach(&world, &spawn), &crate::tool::Tool::default())
                .unwrap();
        }
        stream(&mut world, at);
        pace(&world, FRAME);
        let stats = world.stats();
        frames.push(FrameTrace {
            streamed: world.store().streamed_len(),
            drawn: stats.level_bricks,
            soft_misses: stats.soft_misses,
            waiting: stats.waiting,
            generated: stats.loader.generated,
            holes: stats.holes,
            publishes: stats.work.publishes,
            hole_publishes: stats.work.hole_publishes,
            holes_at_publish: stats.work.holes_at_publish,
        });
    }
    world.sync().unwrap();
    let mut resident = std::collections::hash_map::DefaultHasher::new();
    let store = world.store();
    for level in 0..LEVELS {
        store
            .level(level)
            .unwrap()
            .sorted_coords()
            .hash(&mut resident);
    }
    let mut drawn = std::collections::hash_map::DefaultHasher::new();
    world.scene().table.hash(&mut drawn);
    world.scene().regions.hash(&mut drawn);
    Trace {
        frames,
        resident: resident.finish(),
        drawn: drawn.finish(),
    }
}

/// A stepped scenario's counts are a function of its steps, whatever threads the machine gives the
/// selection and the guard (ADR 0003): the per-publish incremental hole count, the residency, the
/// drawn set and the soft misses are all part of that.
#[test]
fn the_incremental_hole_count_and_publish_counts_are_the_same_at_1_4_and_all_threads() {
    let mut runs = machine::thread_counts([1, 4, machine::threads()])
        .map(|cores| (cores, machine::with_cores(cores, || scenario(Run::Stepped))));
    let (first_cores, first) = runs.next().unwrap();
    for (cores, trace) in runs {
        assert_eq!(trace, first, "{cores} threads (first at {first_cores})");
    }
    // The scenario is not still: bricks come, the soft misses are counted, publishes happen and an
    // Edit is made.
    assert!(
        first.frames.iter().any(|frame| frame.soft_misses > 0),
        "soft misses are counted"
    );
    assert!(
        first.frames.last().unwrap().streamed > first.frames[0].streamed,
        "bricks come in"
    );
    assert!(
        first.frames.last().unwrap().publishes > 0,
        "the run published"
    );
}

/// One frame of a path at 60 a second, in real time: the camera is at `position`, the scene
/// thread is told, and what it made is taken. Returns the soft misses it reports (counted by the
/// scene thread, see [`crate::scene_worker::Stats::soft_misses`]).
fn path_frame(world: &mut World, position: [f64; 3]) -> usize {
    world.recentre(position).unwrap();
    world.stream::<RingsFull>(position, |_, _| Ok(())).unwrap();
    world.stats().soft_misses
}

/// What a path counted: frames with a soft miss, the bricks missed summed over the frames, and the
/// most at once.
struct Misses {
    name: &'static str,
    frames: usize,
    with_misses: usize,
    total: usize,
    peak: usize,
    /// The distance of the scene that is drawn from the camera, at each frame (see
    /// [`World::lag`]), in Voxels.
    lag: Vec<f64>,
}

/// Runs the camera along `position_at(t)` (seconds) for `seconds` at 60 frames a second, with the
/// loader running, counting soft misses.
fn run_path(
    world: &mut World,
    name: &'static str,
    seconds: f64,
    mut position_at: impl FnMut(&World, f64) -> [f64; 3],
) -> Misses {
    let frame = Duration::from_micros(16_667);
    let began = Instant::now();
    let mut misses = Misses {
        name,
        frames: 0,
        with_misses: 0,
        total: 0,
        peak: 0,
        lag: Vec::new(),
    };
    while began.elapsed().as_secs_f64() < seconds {
        let tick = Instant::now();
        let position = position_at(world, began.elapsed().as_secs_f64());
        let soft = path_frame(world, position);
        misses.frames += 1;
        misses.with_misses += usize::from(soft > 0);
        misses.total += soft;
        misses.peak = misses.peak.max(soft);
        misses.lag.push(world.lag(position));
        std::thread::sleep(frame.saturating_sub(tick.elapsed()));
    }
    let mut lags = misses.lag.clone();
    lags.sort_by(f64::total_cmp);
    let p99 = lags
        .get((lags.len() * 99).div_ceil(100).saturating_sub(1))
        .copied()
        .unwrap_or(0.0);
    eprintln!(
        "  {name}: {} frames, {} with soft misses, {} bricks missed in all, {} at most at once; \
         {} waiting at the end; the drawn scene was {:.0} Voxels behind the camera at most, {p99:.0} \
         at the 99th percentile, {:.0} at the end",
        misses.frames,
        misses.with_misses,
        misses.total,
        misses.peak,
        world.waiting(),
        lags.last().copied().unwrap_or(0.0),
        misses.lag.last().copied().unwrap_or(0.0),
    );
    misses
}

/// The soft misses (a drawn brick whose wanted level is not resident, CONTEXT.md) on the paths of
/// #143, in the real client at full size: a 50 m/s flight at 2 m and at 50 m, a 50 m/s vertical
/// take-off, and standing still. Each starts at the spawn, with the shell complete and the
/// camera still; the camera goes back to it and the loader catches up between paths. The runs differ
/// in what is on: `FULLSIZE_MARGINS=0` has no margins, `FULLSIZE_PREFETCH=0` no prefetch (both on
/// by default), and the counts are compared by hand. A 180 degree turn moves nothing the scene
/// reads, since neither the selection nor the horizon cap (which is on the camera's place, not its
/// view: ADR 0004) looks at the view, so that criterion is what it is: 2 s of the camera standing. About ten minutes at full size:
/// `FULLSIZE_MARGINS=0 FULLSIZE_PREFETCH=0 cargo test --release -p client -- --ignored --nocapture soft_misses`.
#[test]
#[ignore = "generates the full-size world map"]
fn soft_misses_on_the_flight_take_off_and_standing_paths() {
    let _alone = machine_to_itself();
    let off = |name: &str| std::env::var_os(name).is_some_and(|v| v == "0");
    let (margins, prefetch) = (!off("FULLSIZE_MARGINS"), !off("FULLSIZE_PREFETCH"));
    eprintln!("margins {margins}, prefetch {prefetch}");
    let loaded = crate::load_planet();
    let (client, _server) = loopback();
    let mut world =
        World::new(loaded.scene, Predictor::new(loaded.store), client).with_loader(loaded.loader);
    world.set_lead(prefetch);
    let spawn = loaded.camera;
    let began = Instant::now();
    wait_idle(&mut world, spawn.position, Duration::from_secs(5400), None);
    // Counted from here: looking at every brick that waits slows a fill down.
    world.count_soft_misses();
    eprintln!("filled after {:.0?}", began.elapsed());
    eprintln!("{}", memory(&world, "at rest"));

    let (ahead, right) = tangents(spawn.horizon_up);
    let up = spawn.horizon_up;
    let speed = 50.0 * VOXELS_PER_METRE;
    let radius = norm(spawn.position);
    // Along the sphere that the camera is over, `extra` Voxels above the 2 m flight.
    let along = move |world: &World, direction: [f64; 3], metres: f64, extra: f64| {
        let flat: [f64; 3] =
            std::array::from_fn(|a| spawn.position[a] + direction[a] * metres * VOXELS_PER_METRE);
        let on = flat.map(|c| c / norm(flat) * radius);
        let at = over_the_ground(&world.store(), on);
        let length = norm(at);
        std::array::from_fn(|a| at[a] + at[a] / length * extra)
    };
    let mut all = Vec::new();
    all.push(run_path(&mut world, "flight at 2 m", 10.0, |w, t| {
        along(w, ahead, 50.0 * t, 0.0)
    }));
    eprintln!("{}", memory(&world, "after the flight at 2 m"));
    wait_idle(&mut world, spawn.position, Duration::from_secs(1200), None);
    all.push(run_path(&mut world, "flight at 50 m", 10.0, |w, t| {
        along(w, right, 50.0 * t, 48.0 * VOXELS_PER_METRE)
    }));
    eprintln!("{}", memory(&world, "after the flight at 50 m"));
    wait_idle(&mut world, spawn.position, Duration::from_secs(1200), None);
    all.push(run_path(&mut world, "vertical take-off", 6.0, |_, t| {
        std::array::from_fn(|a| spawn.position[a] + up[a] * speed * t)
    }));
    eprintln!("{}", memory(&world, "after the take-off"));
    wait_idle(&mut world, spawn.position, Duration::from_secs(1200), None);
    all.push(run_path(&mut world, "standing still", 2.0, |_, _| {
        spawn.position
    }));
    eprintln!("margins {margins}, prefetch {prefetch}:");
    for m in &all {
        eprintln!(
            "  {:>18}: {:>4} of {} frames with soft misses, {:>8} brick-frames, peak {:>6}",
            m.name, m.with_misses, m.frames, m.total, m.peak
        );
    }
    eprintln!("coarsening steps: {}", world.stats().coarsening);
}

/// #146, in the real client at full size: what is drawn and held with the camera still at 2 m,
/// 50 m, 500 m, 2 km and 5 km over the spawn (#167 added 2 km, the holes, the rays and the table check), each with the loader's work done (the camera is put there,
/// and the scene follows it). Per height it prints the bricks drawn and the scene's MiB, the bricks
/// the store counts and holds, and the process's size. With the horizon cap the drawn scene is
/// the horizon's, and without it (`FULLSIZE_HORIZON=0`) it is the whole Planet's. A few minutes at
/// each height at full size:
/// `[FULLSIZE_HORIZON=0] cargo test --release -p client -- --ignored --nocapture resident_set_at`.
#[test]
#[ignore = "generates the full-size world map"]
fn the_resident_set_at_2_m_50_m_500_m_2_km_and_5_km_over_the_spawn() {
    let loaded = crate::load_planet();
    let (client, _server) = loopback();
    let mut world =
        World::new(loaded.scene, Predictor::new(loaded.store), client).with_loader(loaded.loader);
    let spawn = loaded.camera;
    // The scene thread counts the holes its looks find (and times its rounds).
    world.measure_scene_thread();
    // Every table, from the first frame to the 5 km height: none may grow (#167).
    let mut tables = Tables::new(&world);
    let began = Instant::now();
    wait_idle(
        &mut world,
        spawn.position,
        Duration::from_secs(5400),
        Some(&mut tables),
    );
    eprintln!("filled after {:.0?}", began.elapsed());
    let up = spawn.horizon_up;
    for metres in [2.0_f64, 50.0, 500.0, 2000.0, 5000.0] {
        // 2 m is the spawn; the others are that much higher over it.
        let camera: [f64; 3] = std::array::from_fn(|a| {
            spawn.position[a] + up[a] * (metres - 2.0).max(0.0) * VOXELS_PER_METRE
        });
        let from = Instant::now();
        wait_idle(
            &mut world,
            camera,
            Duration::from_secs(5400),
            Some(&mut tables),
        );
        // A look of the scene thread at every split brick for a hole (#167: none at the spawn, and
        // none from 2 km up, where the sea's horizon is about 36 km away and what is past it is
        // the Guard's and the cap's coarse bricks).
        let before = world.stats().work;
        world.look_now(true).unwrap();
        let after = world.stats().work;
        let (looked, holes) = (
            after.hole_scans - before.hole_scans,
            after.holes_found - before.holes_found,
        );
        assert!(looked >= 1, "AT {metres} m: no look for holes was made");
        assert_eq!(holes, 0, "AT {metres} m: {holes} holes");
        if metres >= 500.0 {
            let (hit, rays, farthest) = rays_at_the_horizon(world.scene(), camera, up);
            let r = camera.iter().map(|c| c * c).sum::<f64>().sqrt();
            let sea = f64::from(planet_gen::world_map::WORLD_RADIUS);
            eprintln!(
                "AT {metres} m: {hit} of {rays} rays just under the horizon hit, the farthest {:.1} km out (the sea's horizon is {:.1} km)",
                farthest / VOXELS_PER_METRE / 1000.0,
                (r * r - sea * sea).max(0.0).sqrt() / VOXELS_PER_METRE / 1000.0
            );
            assert_eq!(
                hit, rays,
                "AT {metres} m: a ray under the horizon sees the sky"
            );
        }
        let by_level: Vec<usize> = (0..LEVELS).map(|l| world.level_bricks(l)).collect();
        let store = world.store();
        let held: usize = (0..store.level_count())
            .map(|l| store.level(l).map_or(0, |l| l.len()))
            .sum();
        eprintln!(
            "AT {metres} m: {holes} holes; drawn {} bricks (per level {by_level:?}), scene {:.1} MiB used; store \
             counts {} streamed and holds {held}; {} waiting; reached in {:.0?}; {}",
            by_level.iter().sum::<usize>(),
            world.used_bytes() as f64 / (1024.0 * 1024.0),
            store.streamed_len(),
            world.waiting(),
            from.elapsed(),
            memory(&world, "then"),
        );
    }
    tables.report();
    // Each height is a step over `JUMP`, so it is a jump and makes its tables again: this shows the
    // reservations hold for each of those scenes. The climb that does not jump is the next test's.
    tables.assert_only_jumps_rebuilt();
}

/// The climb from the spawn to 5 km that is **one path**, in steps of a frame (0.8 m at 48 m/s,
/// far under `JUMP`'s 103 m): the scene is patched all the way, with the gaps in its buffers and the
/// deleted entries in its tables that a patched scene has and a fresh one has not (#167: the
/// resident-set test's heights are each a jump, and a scene after a jump is a fresh one). Every table is looked at
/// after every frame; none may grow and the scene may not be rebuilt. `CLIMB_M_PER_S` sets the
/// speed (48 m/s, as the flight and the take-off). A few minutes at full size:
/// `cargo test --release -p client -- --ignored --nocapture a_continuous_climb`.
#[test]
#[ignore = "generates the full-size world map"]
fn a_continuous_climb_from_2_m_to_5_km_grows_no_table_and_no_buffer() {
    let loaded = crate::load_planet();
    let (client, _server) = loopback();
    let mut world =
        World::new(loaded.scene, Predictor::new(loaded.store), client).with_loader(loaded.loader);
    let spawn = loaded.camera;
    world.measure_scene_thread();
    let mut tables = Tables::new(&world);
    let began = Instant::now();
    wait_idle(
        &mut world,
        spawn.position,
        Duration::from_secs(5400),
        Some(&mut tables),
    );
    eprintln!("filled after {:.0?}", began.elapsed());
    let speed: f64 = std::env::var("CLIMB_M_PER_S")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(48.0);
    let up = spawn.horizon_up;
    let at = |metres: f64| -> [f64; 3] {
        std::array::from_fn(|a| spawn.position[a] + up[a] * metres * VOXELS_PER_METRE)
    };
    let step = speed / 60.0;
    assert!(
        step * VOXELS_PER_METRE < render::scene::JUMP * world.bands().unwrap().d0(),
        "a step of the climb is a jump"
    );
    let velocity: [f64; 3] = std::array::from_fn(|a| up[a] * speed * VOXELS_PER_METRE);
    let frame = Duration::from_micros(16_667);
    let (mut frames, mut peak_used) = (0_u32, 0_u64);
    let climbing = Instant::now();
    while f64::from(frames) * step < 5000.0 {
        let tick = Instant::now();
        frames += 1;
        let camera = at(f64::from(frames) * step);
        let moved = world.recentre_moving(camera, velocity).unwrap();
        let rebuilt = matches!(moved, Some(SceneUpdate::Rebuilt));
        tables.after_frame(&world, rebuilt);
        peak_used = peak_used.max(world.used_bytes());
        if frames % 1250 == 0 {
            eprintln!(
                "  {:.0} m after {:.0?}: {:.0} MiB used, {} waiting, {} pending, lag {:.0} Voxels",
                f64::from(frames) * step,
                climbing.elapsed(),
                world.used_bytes() as f64 / (1024.0 * 1024.0),
                world.waiting(),
                world.loader().unwrap().pending,
                world.lag(camera)
            );
        }
        std::thread::sleep(frame.saturating_sub(tick.elapsed()));
    }
    eprintln!(
        "climbed 5 km at {speed} m/s in {frames} frames ({:.0?}); scene at most {:.1} MiB used",
        climbing.elapsed(),
        peak_used as f64 / (1024.0 * 1024.0)
    );
    wait_idle(
        &mut world,
        at(5000.0),
        Duration::from_secs(5400),
        Some(&mut tables),
    );
    eprintln!(
        "at 5 km, settled: scene {:.1} MiB used; {}",
        world.used_bytes() as f64 / (1024.0 * 1024.0),
        memory(&world, "then")
    );
    tables.report();
    tables.assert_none_grew();
}

/// Rays from `at` all round, 0.05, 0.1, 0.3, 1 and 3 degrees under the horizon of the sea (the
/// Planet's sphere: a ray above it escapes to the sky, and one under it must meet the ground or
/// the sea): how many hit, how many there are, and the farthest hit in Voxels. **What they cover:** the sea's surface from
/// the foot of the camera out to a little short of the horizon (from 2 km up, 0.3 degrees under
/// meets the sea about 26 km out, and the farthest hit is printed against the horizon's 36 km);
/// what is past the horizon (terrain over the sea, which a ray at grazing angles may or may not
/// hit, and which is the sky if it does not) is not asserted: the scene thread's hole scan, made
/// before the rays, covers every split brick there. A hole shows as a ray that sees the sky.
fn rays_at_the_horizon(scene: &Scene, at: [f64; 3], up: [f64; 3]) -> (usize, usize, f64) {
    let radius = |p: [f64; 3]| p.iter().map(|c| c * c).sum::<f64>().sqrt();
    // The horizon's dip from the camera's height over the sea: acos(R / r).
    let sea = f64::from(planet_gen::world_map::WORLD_RADIUS);
    let dip = (sea / radius(at)).min(1.0).acos();
    let (ahead, right) = tangents(up);
    let (cell, origin) = camera::split(at);
    let mut rays = 0;
    let mut hit = 0;
    let mut farthest = 0.0_f64;
    for turn in 0..24 {
        let angle = f64::from(turn) * std::f64::consts::TAU / 24.0;
        let along: [f64; 3] =
            std::array::from_fn(|a| angle.cos() * ahead[a] + angle.sin() * right[a]);
        for extra in [0.05_f64, 0.1, 0.3, 1.0, 3.0] {
            let under = dip + extra.to_radians();
            let dir: [f32; 3] =
                std::array::from_fn(|a| (under.cos() * along[a] - under.sin() * up[a]) as f32);
            rays += 1;
            if let Some(found) = trace(scene, &Ray { cell, origin, dir }) {
                hit += 1;
                farthest = farthest.max(f64::from(found.t));
            }
        }
    }
    (hit, rays, farthest)
}

/// Streams with the camera at `camera` until the loader has nothing left (or `cap` is over), with
/// the tables looked at after every frame if `watch` is given (a climb asks for far more than a
/// walk, and its peaks are in the frames, not at the end). A
/// jump back to a camera that no path counts, when it is not already there.
fn wait_idle(world: &mut World, camera: [f64; 3], cap: Duration, mut watch: Option<&mut Tables>) {
    let began = Instant::now();
    let mut last = Instant::now();
    // A camera that has only just moved is not seen by the scene thread yet, and what it asks for
    // is not in the loader yet: idle is only believed once the scene is at the camera and it has held
    // for a few seconds.
    let mut idle_since: Option<Instant> = None;
    loop {
        let moved = world.recentre_moving(camera, [0.0; 3]).unwrap();
        let mut rebuilt = matches!(moved, Some(SceneUpdate::Rebuilt));
        world
            .stream::<RingsFull>(camera, |_, update| {
                rebuilt |= matches!(update, SceneUpdate::Rebuilt);
                Ok(())
            })
            .unwrap();
        if let Some(tables) = watch.as_deref_mut() {
            tables.after_frame(world, rebuilt);
        }
        if idle(world) && world.lag(camera) < 1.0 {
            if idle_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3) {
                return;
            }
        } else {
            idle_since = None;
        }
        if last.elapsed() > Duration::from_secs(30) {
            last = Instant::now();
            eprintln!(
                "  {:.0?}: {} waiting, {} pending",
                began.elapsed(),
                world.waiting(),
                world.loader().unwrap().pending
            );
        }
        assert!(began.elapsed() < cap, "does not fill");
        std::thread::sleep(Duration::from_millis(16));
    }
}

/// A budget small enough that the fill of the test world's shell takes many frames to upload.
const SMALL_BUDGET: render::UploadCost = render::UploadCost {
    bytes: 48 << 10,
    writes: 12,
};

/// What a GPU copy of the scene holds, written to as the tracer writes (`Tracer::update_scene`):
/// the buffers that grew are made longer with what they had, and then the copies of a patch are
/// made from the frame thread's scene (words in the gaps between them as they are there), and the
/// header (the levels) if it changed.
struct GpuCopy {
    levels: Vec<render::scene::Level>,
    table: Vec<u32>,
    regions: Vec<u32>,
    brick_refs: Vec<u32>,
    bricks: Vec<u32>,
}

impl GpuCopy {
    fn of(scene: &Scene) -> Self {
        Self {
            levels: scene.levels.clone(),
            table: scene.table.clone(),
            regions: scene.regions.clone(),
            brick_refs: scene.brick_refs.clone(),
            bricks: scene.bricks.clone(),
        }
    }

    fn write(&mut self, scene: &Scene, update: &SceneUpdate) {
        match update {
            SceneUpdate::Rebuilt => *self = Self::of(scene),
            SceneUpdate::Rings(patch) => {
                if let Some(sizes) = patch.sizes {
                    self.table.resize(sizes.table, 0);
                    self.regions.resize(sizes.regions, 0);
                    self.brick_refs.resize(sizes.brick_refs, 0);
                    self.bricks.resize(sizes.bricks, 0);
                }
                for (part, range) in patch.copies() {
                    let (to, from) = match part {
                        render::scene::Part::Table => (&mut self.table, &scene.table),
                        render::scene::Part::Regions => (&mut self.regions, &scene.regions),
                        render::scene::Part::BrickRefs => (&mut self.brick_refs, &scene.brick_refs),
                        render::scene::Part::Bricks => (&mut self.bricks, &scene.bricks),
                    };
                    to[range.clone()].copy_from_slice(&from[range]);
                }
                if patch.levels {
                    self.levels.clone_from(&scene.levels);
                }
            }
            SceneUpdate::Patched { .. } => unreachable!("rings make rings"),
        }
    }

    /// That the GPU has every word the scene that is drawn has: so every brick that scene draws
    /// has its words (and the table, the records and the header that find them) in the GPU's
    /// buffers, and none is drawn from words that have not been copied.
    fn assert_is(&self, scene: &Scene, frame: usize) {
        assert_eq!(self.levels, scene.levels, "frame {frame}: the header");
        assert!(self.table == scene.table, "frame {frame}: the table");
        assert!(self.regions == scene.regions, "frame {frame}: the regions");
        assert!(
            self.brick_refs == scene.brick_refs,
            "frame {frame}: the brick refs"
        );
        assert!(self.bricks == scene.bricks, "frame {frame}: the bricks");
    }
}

/// What an update costs to upload (`upload_cost`, which is the tracer's count: see
/// `docs/agents/benchmarking.md`), and of it what the patch lists once each (the words and the
/// header) and the words that joining ranges put between them.
struct Uploaded {
    cost: render::UploadCost,
    listed: u64,
    gaps: u64,
    /// The most bytes joining ranges into copies may put between them: each join of two
    /// consecutive ranges is a gap of [`render::scene::COPY_GAP`] words or less, and there is one
    /// join for every range beyond the first of its copy.
    max_gaps: u64,
}

impl Uploaded {
    fn of(scene: &Scene, update: &SceneUpdate) -> Self {
        let SceneUpdate::Rings(patch) = update else {
            panic!("a rebuild where a patch was expected");
        };
        let cost = render::tracer::upload_cost(scene, update);
        let copied: u64 = patch.copies().iter().map(|(_, r)| r.len() as u64 * 4).sum();
        let header = cost.bytes - copied;
        let listed = patch.words() as u64 * 4 + header;
        let nonempty =
            |ranges: &[std::ops::Range<usize>]| ranges.iter().filter(|r| !r.is_empty()).count();
        let ranges = nonempty(&patch.bricks)
            + nonempty(&patch.brick_refs)
            + patch.regions.len()
            + patch.table.len();
        let joins = ranges.saturating_sub(patch.copies().len()) as u64;
        Self {
            cost,
            listed,
            gaps: cost.bytes - listed,
            max_gaps: joins * render::scene::COPY_GAP as u64 * 4,
        }
    }
}

/// What a fill with a budget came to (see [`fill_checked`]).
#[derive(Debug, Default)]
struct Filled {
    frames: usize,
    patch_frames: usize,
    /// Frames in which work was held back, and the most in a row.
    cut: usize,
    longest_backlog: usize,
    /// Frames in which a buffer grew with a frame before it and one after it that were cut.
    growths_in_a_backlog: usize,
    /// The most that one frame's upload passed the budget by, in bytes and in copies (the words
    /// that joining copies put between them not counted), and the frames that passed it.
    over: render::UploadCost,
    frames_over: usize,
    /// The most that one operation added.
    largest_op: render::UploadCost,
}

/// Streams a world with the camera still until the resident set is complete, with `budget` for
/// what is uploaded, and on every frame checks that a GPU copy that is written as the tracer
/// writes it (see [`GpuCopy`]) is what the frame thread's scene is, so that no brick drawn is
/// drawn from words that were not copied, whatever waits and whatever grew; that no frame has a
/// hole; and that the frame's upload is the budget and the operations that were not inside it
/// (`Stats::excess_ops`), and the words that joining copies puts between them, and no more.
///
/// **What the bound on `excess_ops` can and cannot catch:** `excess_ops` is worked out by the
/// scene thread (`Engine::note`) from what it saw when each operation began, so the bound holds
/// whatever the throttle decides: it catches an operation that adds to a patch without going
/// through `note()`, or a patch that is bigger than the operations that made it (merging adding
/// words), and it does not say that the throttle holds back when it should. That is what the
/// frames cut, `with_a_budget_well_over_one_operation…` (a still camera: the test that fails if the
/// throttle holds nothing back) and the flight's bound from patch sizes are for.
fn fill_checked(budget: render::UploadCost) -> Filled {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    world.worker().set_upload_budget(budget);
    let mut gpu = GpuCopy::of(world.scene());
    let mut filled = Filled::default();
    // Whether each frame was cut, and whether a buffer grew in it.
    let mut frames: Vec<(bool, bool)> = Vec::new();
    let mut patience = Patience::new(Duration::from_secs(180));
    loop {
        let update = world.recentre(camera.position).unwrap();
        let frame = frames.len();
        let mut grew = false;
        if let Some(update) = &update {
            gpu.write(world.scene(), update);
            filled.patch_frames += 1;
            let SceneUpdate::Rings(patch) = update else {
                panic!("frame {frame}: a rebuild in a fill");
            };
            grew = patch.sizes.is_some();
            // What the patch lists, once each: the bytes before words are put between copies.
            let Uploaded {
                cost,
                listed,
                gaps,
                max_gaps,
            } = Uploaded::of(world.scene(), update);
            let excess = world.stats().excess_ops;
            assert!(
                listed <= budget.bytes + excess.bytes,
                "frame {frame}: {listed} bytes listed, over the budget of {} and the {} bytes of \
                 the operations that were not inside it",
                budget.bytes,
                excess.bytes
            );
            assert!(
                cost.writes <= budget.writes + excess.writes,
                "frame {frame}: {} copies, over the budget of {} and the {} copies of the \
                 operations that were not inside it",
                cost.writes,
                budget.writes,
                excess.writes
            );
            assert!(
                gaps <= max_gaps,
                "frame {frame}: {gaps} bytes between copies, over the {max_gaps} the joins may put"
            );
            if cost.bytes > budget.bytes || cost.writes > budget.writes {
                filled.frames_over += 1;
                filled.over.bytes = filled
                    .over
                    .bytes
                    .max(cost.bytes.saturating_sub(budget.bytes));
                filled.over.writes = filled
                    .over
                    .writes
                    .max(cost.writes.saturating_sub(budget.writes));
            }
        }
        gpu.assert_is(world.scene(), frame);
        assert_eq!(world.stats().holes, 0, "frame {frame}: a hole");
        frames.push((world.stats().throttled, grew));
        if idle(&world) && !world.stats().throttled {
            break;
        }
        patience.wait(&world, || "the resident set does not fill".into());
    }
    filled.frames = frames.len();
    filled.cut = frames.iter().filter(|f| f.0).count();
    filled.longest_backlog = frames
        .split(|f| !f.0)
        .map(<[_]>::len)
        .max()
        .unwrap_or_default();
    filled.growths_in_a_backlog = (1..frames.len().saturating_sub(1))
        .filter(|&i| frames[i].1 && frames[i - 1].0 && frames[i + 1].0)
        .count();
    filled.largest_op = world.stats().largest_op;
    filled
}

#[test]
fn with_a_small_budget_no_frame_draws_a_brick_whose_words_have_not_been_copied_and_a_frame_passes_the_budget_by_the_operations_that_were_not_inside_it()
 {
    let filled = fill_checked(SMALL_BUDGET);
    eprintln!("{filled:?}");
    // The upload spans many frames, and a buffer grew with the backlog standing.
    assert!(filled.cut > 10 && filled.longest_backlog > 3, "{filled:?}");
    assert!(
        filled.growths_in_a_backlog > 0,
        "no buffer grew in the middle of a backlog: {filled:?}"
    );
    // The budget is so small that one operation is over it: the frames pass it, by what the
    // operations that were not inside it add, which `fill_checked` holds each of them to.
    assert!(filled.frames_over > 0, "{filled:?}");
    assert!(filled.largest_op.bytes > SMALL_BUDGET.bytes, "{filled:?}");
}

#[test]
fn with_a_budget_well_over_one_operation_the_budget_holds_in_every_frame_and_still_holds_work_back()
{
    // Two and a half times the most that one operation added, found out with a budget that holds
    // nothing back. (It was twice: the throttle expects a batch to add what the last one did, so
    // a batch a little bigger than the last can pass the budget by that much, and at the Spawn of
    // #293's review one did, by 4 268 bytes of 440 456; the margin has to hold that.)
    let one = fill_checked(render::UploadCost {
        bytes: 64 << 20,
        writes: 100_000,
    })
    .largest_op;
    assert!(one.bytes > 0 && one.writes > 0);
    let budget = render::UploadCost {
        bytes: one.bytes * 5 / 2,
        writes: one.writes * 5 / 2,
    };
    let filled = fill_checked(budget);
    eprintln!("one operation {one:?}, budget {budget:?}: {filled:?}");
    // It holds work back, but no frame is over it: what is added is checked against it before
    // each batch, with the most that a batch has added, so it is not taken over the budget.
    assert!(filled.cut > 0, "the budget holds nothing back: {filled:?}");
    assert_eq!(filled.frames_over, 0, "{filled:?}");
}

/// A stepped world with a camera still at the spawn that has filled in, an Edit in view, and the
/// frames that the Edit takes to be taken: made when there is a backlog (`budget`: a small one) or
/// when there is none (`None`). Returns the frames from the click to the frame that had it, whether
/// there was a backlog in the frame of the click, and whether work was still held back, and bricks
/// were still waiting, in the frame that had it.
fn edit_with_backlog(budget: Option<render::UploadCost>) -> (i32, bool, bool, bool) {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    let depth = |world: &World| {
        crate::world::centre_hit(world.scene(), &aim)
            .expect("ground")
            .t
    };
    let whole = depth(&world);
    let (ahead, _) = tangents(camera.horizon_up);
    let at = |n: i32| -> [f64; 3] {
        std::array::from_fn(|a| aim.position[a] + 8.0 * f64::from(n.min(6)) * ahead[a])
    };
    let mut frame = 0i32;
    if let Some(budget) = budget {
        // The camera is on the move, with a budget so small that what the loader makes for the
        // new places waits for frames: a backlog, which the Edit is made in the middle of.
        world.worker().set_upload_budget(budget);
        while !(world.stats().throttled && world.waiting() > 0) {
            frame += 1;
            assert!(frame <= 200, "no backlog formed in 200 frames");
            world.recentre(at(frame)).unwrap();
            pace(&world, FRAME);
        }
    }
    let backlog = world.stats().throttled && world.waiting() > 0;
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();
    // The frame of the click looks at the scene and does not have the Edit.
    assert!((depth(&world) - whole).abs() < 0.5);
    let mut taken_in = 0;
    while !world.edit_taken() {
        taken_in += 1;
        assert!(taken_in <= 3, "the Edit was not taken in 3 frames");
        pace(&world, FRAME);
        world.recentre(at(frame + taken_in)).unwrap();
    }
    assert!(depth(&world) > whole + 1.0, "the hole shows");
    (
        taken_in,
        backlog,
        world.stats().throttled,
        world.waiting() > 0,
    )
}

#[test]
fn an_edit_made_while_a_backlog_waits_is_taken_as_soon_as_one_made_without_a_backlog_is() {
    let (without, had_backlog, ..) = edit_with_backlog(None);
    assert!(!had_backlog, "the control had a backlog");
    let (with, had_backlog, still_held, still_waiting) = edit_with_backlog(Some(SMALL_BUDGET));
    // A backlog stood when the Edit was made, and when it was taken: work was held back for the
    // budget and bricks were waiting, so the Edit did not wait for the backlog to be gone.
    assert!(had_backlog, "no backlog stood when the Edit was made");
    assert!(
        still_held && still_waiting,
        "the backlog was gone by the frame that took the Edit"
    );
    // ADR 0006's bound: the frame after the click, as without a backlog.
    assert_eq!(
        without, 1,
        "the control takes the Edit in the frame after the click"
    );
    assert_eq!(with, without, "the Edit took longer behind a backlog");
}

/// What each update of a flight cost: what the patch lists (bytes), its copies, and the bytes
/// between joined ranges. Printed as a count.
#[derive(Default)]
struct Uploads(Vec<(u64, u32, u64, u64)>);

impl std::fmt::Debug for Uploads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} updates", self.0.len())
    }
}

/// What a flight along the ground came to (see [`fly_counting`]).
#[derive(Debug, Default)]
struct Flown {
    frames: usize,
    /// Updates that were a whole new scene (a jump).
    rebuilds: usize,
    /// Frames in which work was held back, and the longest run of them in a row.
    cut: usize,
    longest_backlog: usize,
    /// What the scene thread did over the flight.
    follow_steps: u64,
    pack_steps: u64,
    arrived_bricks: u64,
    /// The most bricks that waited for the bricks under them, and the most that the loader had on
    /// its way, in a frame of the flight.
    waiting_peak: usize,
    pending_peak: usize,
    /// The largest upload of a frame that was not a rebuild.
    worst: render::UploadCost,
    /// Frames, with the camera still at the end, until nothing waits.
    frames_to_drain: usize,
    holes: usize,
    /// What each update of the flight (not a rebuild) cost, and the most that one follow step and
    /// one batch of arrivals added over the run.
    uploads: Uploads,
    largest_follow: render::UploadCost,
    largest_batch: render::UploadCost,
    /// The most that the scene (as of the last update taken) was from the camera, in Voxels, in a
    /// frame of the flight.
    max_lag: f64,
    /// Changes of the bands' speed scale in the flight, and the bricks they changed.
    speed_changes: u64,
    speed_bricks: u64,
}

/// The camera flown `frames` frames of `step` Voxels along the ground from the spawn, in a stepped
/// world that has filled in, with `budget` for what the scene thread lets wait to be uploaded
/// (the default one, if none is given), and then left still until nothing waits.
fn fly_counting(
    budget: Option<render::UploadCost>,
    step: f64,
    frames: usize,
    filled: bool,
) -> Flown {
    fly_counting_busy(budget, step, frames, filled, Duration::ZERO)
}

/// [`fly_counting`] with the scene thread busy for `busy` of the flight (inside one long
/// operation, as the 4090's was for most of a second at a time), so that the camera is far ahead
/// of the scene when it looks again.
fn fly_counting_busy(
    budget: Option<render::UploadCost>,
    step: f64,
    frames: usize,
    filled: bool,
    busy: Duration,
) -> Flown {
    let (world, _server, camera) = spawned_world(Run::Stepped);
    let (ahead, _) = tangents(camera.horizon_up);
    let mut moved = camera.position;
    fly_counting_world(
        world,
        camera,
        budget,
        frames,
        filled,
        busy,
        move |store, _| {
            moved = std::array::from_fn(|a| moved[a] + ahead[a] * step);
            over_the_ground(store, moved)
        },
    )
}

/// [`fly_counting_busy`] in `world`, the camera at `position_at(store, frame)` in each frame.
fn fly_counting_world(
    mut world: World,
    camera: Camera,
    budget: Option<render::UploadCost>,
    frames: usize,
    filled: bool,
    busy: Duration,
    mut position_at: impl FnMut(&BrickStore, usize) -> [f64; 3],
) -> Flown {
    world.count_exactly();
    if filled {
        fill(&mut world, camera.position);
    }
    if let Some(budget) = budget {
        world.worker().set_upload_budget(budget);
    }
    // The largest operations are those of the flight (and the drain after it), not of the fill.
    world.worker().forget_largest();
    if !busy.is_zero() {
        world.worker().busy_for(busy);
    }
    let before = world.stats().work;
    let mut flown = Flown::default();
    let mut run = 0;
    let mut position = camera.position;
    let take = |world: &mut World, position: [f64; 3], flown: &mut Flown| {
        let update = world.recentre(position).unwrap();
        match &update {
            Some(SceneUpdate::Rebuilt) => flown.rebuilds += 1,
            Some(update) => {
                let Uploaded {
                    cost,
                    listed,
                    gaps,
                    max_gaps,
                } = Uploaded::of(world.scene(), update);
                flown.worst.bytes = flown.worst.bytes.max(cost.bytes);
                flown.worst.writes = flown.worst.writes.max(cost.writes);
                flown.uploads.0.push((listed, cost.writes, gaps, max_gaps));
            }
            None => {}
        }
        flown.holes += world.stats().holes;
        if let Some(at) = world.stats().camera {
            let lag = (0..3)
                .map(|a| (at[a] - position[a]).powi(2))
                .sum::<f64>()
                .sqrt();
            flown.max_lag = flown.max_lag.max(lag);
        }
        flown.waiting_peak = flown.waiting_peak.max(world.waiting());
        flown.pending_peak = flown
            .pending_peak
            .max(world.loader().map_or(0, |l| l.pending));
        world.stats().throttled
    };
    for frame in 0..frames {
        position = position_at(&world.store(), frame);
        let cut = take(&mut world, position, &mut flown);
        run = if cut { run + 1 } else { 0 };
        flown.cut += usize::from(cut);
        flown.longest_backlog = flown.longest_backlog.max(run);
        pace(&world, FRAME);
        flown.frames += 1;
    }
    let after = world.stats().work;
    flown.follow_steps = after.follow_steps - before.follow_steps;
    flown.pack_steps = after.pack_steps - before.pack_steps;
    flown.arrived_bricks = after.arrived_bricks - before.arrived_bricks;
    flown.speed_changes = after.speed_changes - before.speed_changes;
    flown.speed_bricks = after.speed_bricks - before.speed_bricks;
    let mut patience = Patience::new(Duration::from_secs(180));
    loop {
        let cut = take(&mut world, position, &mut flown);
        if idle(&world) && !cut {
            break;
        }
        flown.frames_to_drain += 1;
        patience.wait(&world, || "the backlog does not drain".into());
    }
    flown.largest_follow = world.stats().largest_follow;
    flown.largest_batch = world.stats().largest_batch;
    flown
}

#[test]
fn flying_with_more_work_than_the_budget_drains_the_backlog_takes_in_arrivals_and_does_not_jump() {
    // 8 Voxels a frame is 24 m/s, and a jump is 2 `d0`: 128 Voxels on these bands, 16 frames of
    // it. The flight is 240 frames, so a camera that was not followed for that long would jump.
    let (step, frames) = (8.0, 240);
    let control = fly_counting(None, step, frames, true);
    assert_eq!((control.cut, control.rebuilds), (0, 0), "{control:?}");
    for budget in [
        SMALL_BUDGET,
        render::UploadCost {
            bytes: 256 << 10,
            writes: 32,
        },
    ] {
        let flown = fly_counting(Some(budget), step, frames, true);
        eprintln!("{budget:?}: {flown:?}\n  control {control:?}");
        // Work is held back for the whole flight: the budget is under what following costs.
        assert!(flown.cut > frames / 2, "{flown:?}");
        // The camera is followed every frame, and no throttle makes it jump.
        assert_eq!(flown.rebuilds, 0, "{flown:?}");
        assert_eq!(flown.follow_steps, control.follow_steps, "{flown:?}");
        assert_eq!(flown.holes, 0, "{flown:?}");
        // Arrivals are taken in every frame that the loader has some (a batch each, at least), not
        // starved by following the camera, which comes first.
        assert!(
            flown.pack_steps as usize >= frames / 2,
            "{} batches of arrivals in {frames} frames: {flown:?}",
            flown.pack_steps
        );
        // And the backlog is bounded and drains: what waits in the flight is no more than a
        // few times what waits when nothing is held back, and is gone soon after it ends.
        assert!(
            flown.waiting_peak <= control.waiting_peak * 4 + 1000,
            "{flown:?} against {control:?}"
        );
        assert!(
            flown.pending_peak <= control.pending_peak * 4 + 1000,
            "{flown:?} against {control:?}"
        );
        // (1 036 frames, 4.3 times the flight, on the 40 km test Planet; it was 932, 3.9 times,
        // before the continents and the shaped detail. Both are stepped rounds, not a clock: the
        // same 1 036 with eight busy loops competing for the machine. The drain is what the
        // 12 copies a frame of `SMALL_BUDGET` leave to be made: the flight lists 18 877 copies
        // against 16 853 on the earlier ground, +12%, as the drain is +11%. Rougher ground
        // breaks the surface into more pieces; the generator's speed is not in it.)
        assert!(flown.frames_to_drain <= 5 * frames, "{flown:?}");
    }
}

/// A stepped world with the margins and the horizon cap (#146) that has filled in, and then
/// `frames` frames of the camera at `position_at(spawn, up, frame)`: what the flight came to.
fn fly_capped(frames: usize, position_at: impl Fn([f64; 3], [f64; 3], usize) -> [f64; 3]) -> Flown {
    let (world, _server, camera) = margined_world_under(Run::Stepped, None, true);
    let (spawn, up) = (camera.position, camera.horizon_up);
    fly_counting_world(
        world,
        camera,
        None,
        frames,
        true,
        Duration::ZERO,
        move |_, frame| position_at(spawn, up, frame),
    )
}

/// 50 m/s is 16.7 Voxels a frame at 60 a second (20 Voxels a metre).
const FIFTY_METRES_A_SECOND: f64 = 50.0 * VOXELS_PER_METRE / 60.0;

#[test]
fn a_50_m_s_flight_over_the_ground_leaves_no_hole_with_the_horizon_cap_and_the_margins() {
    // (#146, ADR 0004: "no holes, ever" on the 50 m/s flights.) The cap leaves what it does not
    // refine whole, so a split brick always has its children.
    let (world, _server, camera) = margined_world_under(Run::Stepped, None, true);
    let (ahead, _) = tangents(camera.horizon_up);
    let mut moved = camera.position;
    let flown = fly_counting_world(
        world,
        camera,
        None,
        180,
        true,
        Duration::ZERO,
        move |store, _| {
            moved = std::array::from_fn(|a| moved[a] + ahead[a] * FIFTY_METRES_A_SECOND);
            over_the_ground(store, moved)
        },
    );
    eprintln!("{flown:?}");
    assert_eq!(flown.holes, 0, "{flown:?}");
    assert_eq!(flown.rebuilds, 0, "{flown:?}");
    assert!(flown.follow_steps > 0, "the camera was followed: {flown:?}");
}

#[test]
fn a_50_m_s_vertical_take_off_leaves_no_hole_with_the_horizon_cap_and_the_margins() {
    // The horizon moves out a hundred metres for each metre the camera climbs: 6 s up from the
    // spawn, to 300 m. The spawn is on land and the camera only climbs, so the cap is on all the
    // way; what is covered is the resident set that the horizon opens ahead of the camera (the
    // cap's coming on and going off at sea level is `the_update_where_the_cap_goes_off…`).
    let flown = fly_capped(360, |spawn, up, frame| {
        std::array::from_fn(|a| spawn[a] + up[a] * FIFTY_METRES_A_SECOND * frame as f64)
    });
    eprintln!("{flown:?}");
    assert_eq!(flown.holes, 0, "{flown:?}");
    assert_eq!(flown.rebuilds, 0, "{flown:?}");
}

#[test]
fn a_180_degree_turn_leaves_no_hole_and_moves_nothing_with_the_horizon_cap() {
    // The selection does not read the view, so a turn is the camera standing: nothing is
    // selected again, uploaded or missing (the cap, like the bands, does not depend on the view).
    let flown = fly_capped(120, |spawn, _, _| spawn);
    eprintln!("{flown:?}");
    assert_eq!(flown.holes, 0, "{flown:?}");
    assert_eq!((flown.rebuilds, flown.follow_steps), (0, 0), "{flown:?}");
    assert!(flown.uploads.0.is_empty(), "{flown:?}");
}

#[test]
fn the_horizon_cap_is_in_force_in_the_capped_world_and_draws_fewer_bricks() {
    let drawn = |capped: bool| {
        let (mut world, _server, camera) = margined_world_under(Run::Stepped, None, capped);
        fill(&mut world, camera.position);
        world.sync().unwrap();
        (0..LEVELS).map(|l| world.level_bricks(l)).sum::<usize>()
    };
    let (with, without) = (drawn(true), drawn(false));
    eprintln!("drawn: {with} with the cap, {without} without");
    assert!(with < without, "{with} {without}");
}

/// The time this thread has been on a CPU, where Linux has `CLOCK_THREAD_CPUTIME_ID`, else the
/// wall clock: a round that is timed with it is not made longer by the machine being busy.
fn thread_cpu_time() -> Option<Duration> {
    #[cfg(target_os = "linux")]
    {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `CLOCK_THREAD_CPUTIME_ID` is a valid clock and `ts` is a valid timespec.
        if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0
            && ts.tv_sec >= 0
            && ts.tv_nsec >= 0
        {
            return Some(Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32));
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn thread_time() -> Duration {
    if let Some(cpu) = thread_cpu_time() {
        return cpu;
    }
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed()
}

/// The thread's time on the CPU (`CLOCK_THREAD_CPUTIME_ID`) and its time runnable waiting for a
/// CPU (schedstat's second field), where Linux has them; `None` elsewhere.
fn thread_sched() -> Option<(Duration, Duration)> {
    #[cfg(target_os = "linux")]
    {
        let cpu = thread_cpu_time()?;
        let stat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
        let runqueue = stat.split_whitespace().nth(1)?.parse().ok()?;
        Some((cpu, Duration::from_nanos(runqueue)))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The wall, CPU and wait time of an operation in milliseconds. The wait is the time the thread
/// was off the CPU and not on the run queue (asleep or blocked), on Linux; elsewhere CPU is the
/// wall time and the wait is zero.
fn elapsed_sched(started: Instant, before: Option<(Duration, Duration)>) -> (f64, f64, f64) {
    let wall = started.elapsed();
    match (before, thread_sched()) {
        (Some((cpu0, run0)), Some((cpu1, run1))) => {
            let cpu = cpu1.saturating_sub(cpu0);
            let runqueue = run1.saturating_sub(run0);
            let wait = wall.saturating_sub(cpu).saturating_sub(runqueue);
            let ms = |d: Duration| d.as_secs_f64() * 1e3;
            (ms(wall), ms(cpu), ms(wait))
        }
        _ => {
            let wall_ms = wall.as_secs_f64() * 1e3;
            (wall_ms, wall_ms, 0.0)
        }
    }
}

#[test]
fn the_update_where_the_cap_goes_off_and_on_at_sea_level_is_measured() {
    // (#146) The cap is off while the camera, raised by the margin, is under the sea sphere, and
    // comes on 50 m over it: each change looks at every node again, a batch in each update since
    // #213 (before it, all in the update that found the change, which was not bounded by what
    // moved). A pit: from the spawn down to 30 m under the sea
    // and back up to 80 m over it, at 50 m/s. The stepped world runs the scene thread's round in
    // `recentre`, on this thread, so a round is timed there (by the thread's own CPU time, which a
    // busy machine does not stretch), and the rounds where the raised camera crosses the two
    // heights are told from the rest. It reports, and asserts that both gates were crossed and that
    // there were no holes.
    let (mut world, _server, camera) = margined_world_under(Run::Stepped, None, true);
    world.count_exactly();
    fill(&mut world, camera.position);
    let sea = planet().sea_radius();
    let mut holes = 0;
    let raise = render::lod::Margins::standard().vertical;
    let radius = |p: [f64; 3]| p.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = camera.position.map(|c| c / radius(camera.position));
    let at = |r: f64| up.map(|u| u * r);
    let gate = |r: f64| r + raise - sea;
    let (bottom, top) = (sea - 30.0 * VOXELS_PER_METRE, sea + 80.0 * VOXELS_PER_METRE);
    let (mut r, mut step) = (radius(camera.position), -FIFTY_METRES_A_SECOND);
    // (the round's time, the raised camera's height over the sea, whether it crossed a gate)
    let mut rounds: Vec<(Duration, f64, bool)> = Vec::new();
    let nodes = world.worker().selection_nodes();
    loop {
        let before = r;
        r += step;
        if r <= bottom {
            step = FIFTY_METRES_A_SECOND;
        }
        let crossed = (gate(before) > 0.0) != (gate(r) > 0.0)
            || (gate(before) > CAP_ON_VOXELS) != (gate(r) > CAP_ON_VOXELS);
        let started = thread_time();
        world.recentre(at(r)).unwrap();
        rounds.push((thread_time() - started, gate(r), crossed));
        holes += world.stats().holes;
        pace(&world, FRAME);
        if r >= top && step > 0.0 {
            break;
        }
        assert!(rounds.len() < 4000, "the pit is crossed");
    }
    // The camera stands at the top (#213): no hole once the scene has settled either. The
    // revisiting of this world's flip ends during the climb, a long way under the top: the test
    // Planet has few nodes that change, and 800 revisits an update get through them (the backlog
    // that a small budget builds, and a camera that moves while it is worked off, are the
    // selection's own tests in `select.rs`).
    for _ in 0..120 {
        world.recentre(at(r)).unwrap();
        holes += world.stats().holes;
        pace(&world, FRAME);
    }
    let flips = rounds.iter().filter(|r| r.2).count();
    let mut sorted = rounds.iter().map(|r| r.0).collect::<Vec<_>>();
    sorted.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1e3;
    eprintln!(
        "{nodes} nodes at the start, {} after; {} rounds, median {:.2} ms, p99 {:.2} ms, worst {:.2} ms",
        world.worker().selection_nodes(),
        rounds.len(),
        ms(sorted[sorted.len() / 2]),
        ms(sorted[sorted.len() * 99 / 100]),
        ms(*sorted.last().unwrap()),
    );
    let others = rounds.iter().filter(|r| !r.2).map(|r| r.0).max().unwrap();
    eprintln!(
        "  the slowest round that is not at a gate: {:.2} ms",
        ms(others)
    );
    for r in rounds.iter().filter(|r| r.2) {
        eprintln!(
            "  gate round: {:.2} ms at {:.1} m over the sea",
            ms(r.0),
            r.1 / VOXELS_PER_METRE
        );
    }
    assert!(flips >= 2, "the pit crossed both gates: {flips}");
    assert_eq!(holes, 0, "the cap going off and on left holes");
}

/// A camera held under the sea has a cap of its own, not none (#226): it dives to 30 m under the
/// sea at 50 m/s and stands there for 600 frames (10 s), with the cap and the margins. The cap is
/// off there and the selection has the sea's cap in its place (`Reach::under`), so the bricks drawn
/// are fewer than the uncapped scene's (the whole Planet to its far side), and there is no hole on
/// the way down, in the hold, or when the resident set is complete.
#[test]
fn a_camera_held_under_the_sea_has_a_scene_of_its_own_and_no_hole() {
    let held = |capped: bool| {
        let (mut world, _server, camera) = margined_world_under(Run::Stepped, None, capped);
        world.count_exactly();
        fill(&mut world, camera.position);
        let sea = planet().sea_radius();
        let radius = |p: [f64; 3]| p.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up = camera.position.map(|c| c / radius(camera.position));
        let at = |r: f64| up.map(|u| u * r);
        let bottom = sea - 30.0 * VOXELS_PER_METRE;
        let mut holes = 0;
        let mut r = radius(camera.position);
        while r > bottom {
            r = (r - FIFTY_METRES_A_SECOND).max(bottom);
            world.recentre(at(r)).unwrap();
            holes += world.stats().holes;
            pace(&world, FRAME);
        }
        for _ in 0..600 {
            world.recentre(at(r)).unwrap();
            holes += world.stats().holes;
            pace(&world, FRAME);
        }
        // The resident set is complete there, and the cap is the one of a camera under the sea.
        fill(&mut world, at(r));
        holes += world.stats().holes;
        let reach = world.worker().selection_reach();
        let drawn: usize = (0..LEVELS).map(|l| world.level_bricks(l)).sum();
        (holes, drawn, reach, world.worker().selection_cap_is_off())
    };
    let (holes, drawn, reach, off) = held(true);
    let (_, uncapped, _, _) = held(false);
    eprintln!("held under the sea: {drawn} bricks drawn, {uncapped} with no cap; holes {holes}");
    assert_eq!(holes, 0, "the camera under the sea saw holes");
    assert!(off, "the cap went off under the sea");
    assert!(
        reach.horizon.is_none() && reach.under.is_some(),
        "{reach:?}"
    );
    // The cap has to be there, not only asked for: with no viewpoint to cap from the scene is as
    // the uncapped one's, 15 383 bricks against 15 527; with the sea's cap it is 12 294.
    assert!(
        drawn * 100 < uncapped * 95,
        "{drawn} bricks drawn, {uncapped} with no cap"
    );
}

/// The height over the sea at which the cap comes back on (`select::CAP_ON`), 50 m.
const CAP_ON_VOXELS: f64 = 50.0 * VOXELS_PER_METRE;

/// The most that one update of a flight lists (bytes, once each) and copies.
fn most_listed(flown: &Flown) -> (u64, u32) {
    let bytes = flown.uploads.0.iter().map(|u| u.0).max().unwrap_or(0);
    let writes = flown.uploads.0.iter().map(|u| u.1).max().unwrap_or(0);
    (bytes, writes)
}

/// A flight over ground that is still loading, held to a budget of one batch of arrivals.
///
/// **What it can catch:** the throttle in `stream()` (between batches) taken out or loosened, and
/// the follow steps not being cut to the budget (`Engine::next_place`). On the current ground the
/// unthrottled flight's worst update is 699 612 bytes in 65 copies and its largest follow step
/// 543 948 bytes; the throttled flight's follow steps are held to the budget (212 472 bytes in 28
/// copies), and its worst update is 243 376 bytes in 27 copies (1.145 times the budget: the budget
/// and the crossing/first operation the design allows), under two fifths of the unthrottled worst
/// in bytes and under half in copies, in messages that name the throttled flight. The bound was a
/// third at a9f182a (241 332 in 28 against 807 720 in 65, old main terrain, ratio 0.299); on main
/// with the current terrain and nearest-first order it is 211 396 in 27 against 669 012 in 62
/// (0.316). Merging main's #415/#416 terrain with #430's order (6007638) gives 243 376 in 27
/// against 699 612 in 65 (0.348), and #442/#446 in c25b44b leave those numbers unchanged: the
/// brick set of the moved Spawn (generator 24) decides the batches and how far the unthrottled
/// worst is above the one batch the budget is, not a larger throttle excess (and the two-fifths
/// bound is the one this test used for generator 15's 266 412 against 794 560). A partly broken
/// throttle that lets through fewer and smaller operations than the unthrottled flight, and stays
/// under both margins, is not caught by this test, and then nothing in it says it is wrong.
///
/// **What it cannot catch:** the throttle in `follow()` (the flight's numbers are the same without
/// it: `stream` stops before the outbox is over the budget when `follow` looks; see
/// `the_camera_is_not_followed_while_what_waits_is_over_the_budget_and_is_when_the_frame_thread_has_taken_it`),
/// and the bound's terms for the crossing operation and the round's first batch: the update
/// bound below (the budget and two batches, from the *unthrottled* flight's batch, so that a
/// broken throttle cannot widen it) is looser than the unthrottled flight's own worst update, so it
/// states the design's bound and has no power here. The terms are exercised by
/// `with_a_small_budget…`, where a budget under one operation puts every frame over it by the
/// operations that were not inside it, checked against `Stats::excess_ops` (the scene thread's own
/// count, which holds whatever the throttle decides).
#[test]
fn a_flight_over_ground_that_is_still_loading_has_follow_steps_within_the_budget_and_updates_far_under_the_unthrottled_flights()
 {
    // A flight of 24 Voxels a frame from the spawn with the resident set not yet filled in, so
    // that the loader has batches for every round, with nothing held back (the default budget).
    let (step, frames) = (24.0, 120);
    let control = fly_counting(None, step, frames, false);
    eprintln!(
        "control {control:?}, most listed {:?}",
        most_listed(&control)
    );
    assert_eq!(
        (control.cut, control.rebuilds, control.holes),
        (0, 0, 0),
        "the unthrottled flight held work back, jumped, or had a hole: {control:?}"
    );
    // The budget: what the largest batch of arrivals of the unthrottled flight costs.
    let budget = control.largest_batch;
    assert!(budget.bytes > 0 && budget.writes > 0, "{control:?}");
    let flown = fly_counting(Some(budget), step, frames, false);
    let (bytes, writes) = most_listed(&flown);
    let (control_bytes, control_writes) = most_listed(&control);
    eprintln!("{budget:?}: {flown:?}, most listed {:?}", (bytes, writes));
    assert_eq!(
        (flown.rebuilds, flown.holes),
        (0, 0),
        "the throttled flight jumped or had a hole: {flown:?}"
    );
    assert!(
        flown.cut > frames / 2,
        "the throttled flight held work back in {} of {frames} frames: {flown:?}",
        flown.cut
    );
    // The follow steps are cut to the budget: none costs more than it (the unthrottled flight's
    // largest is several times that), where the steps are the scene thread's, not the budget's.
    assert!(
        flown.largest_follow.bytes <= budget.bytes && flown.largest_follow.writes <= budget.writes,
        "the throttled flight has a follow step of {:?}, over the budget of {budget:?} (the \
         unthrottled flight's is {:?}): {flown:?}",
        flown.largest_follow,
        control.largest_follow
    );
    // And well under the unthrottled flight's worst update, in bytes and in copies.
    assert!(
        bytes * 5 < control_bytes * 2 && writes * 2 < control_writes,
        "the throttled flight's worst update ({bytes} bytes, {writes} copies) is not well under \
         the unthrottled flight's ({control_bytes} bytes, {control_writes} copies)"
    );
    // The design's bound on an update: the budget, the one operation (a follow step, cut to the
    // budget, or a batch) that took what waits to it, and the first batch of the round, from the
    // largest batch of the unthrottled flight. It is looser than that flight's own worst update, so
    // it does not say the throttle works; it says nothing is more than the design allows.
    let crossing = control.largest_batch;
    let first = control.largest_batch;
    let bound = (
        budget.bytes + crossing.bytes + first.bytes,
        budget.writes + crossing.writes + first.writes,
    );
    for (frame, &(listed, writes, gaps, max_gaps)) in flown.uploads.0.iter().enumerate() {
        assert!(
            listed <= bound.0 && writes <= bound.1,
            "the throttled flight's update {frame}: {listed} bytes, {writes} copies, over {bound:?} \
             (the budget {budget:?}, and the operations {crossing:?}, {first:?})"
        );
        assert!(
            gaps <= max_gaps,
            "the throttled flight's update {frame}: {gaps} bytes between copies, over the {max_gaps} \
             the joins may put"
        );
    }
}

/// A flight at 50 m/s with the speed scale on (ADR 0009, #168), which coarsens the bands by a
/// level and a half on the way: **a reband in a flight is inside the budget**. The camera goes
/// from the spawn at 50 m/s (16.7 Voxels a frame) in a world that has filled in, so that the
/// scene is to be selected again for the new `d0` while it follows. There is no hole, no jump, no
/// update that is more than the budget and the operations that crossed it (the bound of
/// `a_flight_over_ground_that_is_still_loading…`), and the scene follows the camera in every frame
/// (the lag that a reband adds is the real-time bench's, `scene_lag_d0_max`).
#[test]
fn a_reband_in_a_flight_at_fifty_metres_a_second_has_no_hole_and_uploads_inside_the_budget() {
    let (step, frames) = (50.0 * brick_store::VOXELS_PER_METRE / 60.0, 300);
    let fly = |scale: bool| {
        let (world, _server, camera) = spawned_world(Run::Stepped);
        world.worker().speed_scale(scale);
        let (ahead, _) = tangents(camera.horizon_up);
        let mut moved = camera.position;
        fly_counting_world(
            world,
            camera,
            None,
            frames,
            true,
            Duration::ZERO,
            move |store, _| {
                moved = std::array::from_fn(|a| moved[a] + ahead[a] * step);
                over_the_ground(store, moved)
            },
        )
    };
    let off = fly(false);
    let on = fly(true);
    eprintln!("off {off:?}\non {on:?}");
    assert_eq!(off.speed_changes, 0);
    assert!(on.speed_changes >= 1, "the scale never changed: {on:?}");
    assert!(on.speed_bricks > 0, "the reband changed nothing: {on:?}");
    assert_eq!((on.rebuilds, on.holes), (0, 0), "{on:?}");
    let budget = crate::scene_worker::UPLOAD_BUDGET;
    // The budget, the operation that took what waits over it, and the first batch of the round.
    let bound = (
        budget.bytes + 2 * on.largest_batch.bytes.max(budget.bytes / 4),
        budget.writes + 2 * on.largest_batch.writes.max(budget.writes / 4),
    );
    for (frame, &(listed, writes, _, _)) in on.uploads.0.iter().enumerate() {
        assert!(
            listed <= bound.0 && writes <= bound.1,
            "update {frame}: {listed} bytes, {writes} copies, over {bound:?}"
        );
    }
    // A stepped scene thread is at the camera after every round, so what lag a reband adds is the
    // real-time bench's to measure (`scene_lag_d0_max`); the scene walked every frame of it here.
    assert_eq!(on.follow_steps, frames as u64, "{on:?}");
}

/// A camera that is put somewhere is not at a speed (#168): after a flight at 50 m/s, a teleport
/// makes the scene again for the depth of the speed it has now (none), and the release of the
/// depth the flight had does not come half a second later and list the whole of the new scene to
/// look at again.
#[test]
fn a_teleport_after_a_flight_has_the_depth_of_its_speed_at_once_and_no_release_after_it() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    world.count_exactly();
    fill(&mut world, camera.position);
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 * brick_store::VOXELS_PER_METRE / 60.0;
    let mut moved = camera.position;
    for _ in 0..240 {
        moved = std::array::from_fn(|a| moved[a] + ahead[a] * step);
        let at = over_the_ground(&world.store(), moved);
        world.recentre(at).unwrap();
        pace(&world, FRAME);
    }
    let bands = world.stats().bands.expect("a scene with bands");
    assert!(
        bands.scale() < 0.5,
        "the flight is at depth: {}",
        bands.scale()
    );
    // Put the camera far away, and keep it there for a second and a half, a frame at a time.
    let there = over_the_ground(
        &world.store(),
        std::array::from_fn(|a| camera.position[a] - ahead[a] * 4.0 * render::scene::JUMP * D0),
    );
    let before = world.stats().work;
    let mut rebuilds = 0;
    let mut listed_after = 0;
    for frame in 0..90 {
        let update = world.recentre(there).unwrap();
        rebuilds += usize::from(matches!(update, Some(SceneUpdate::Rebuilt)));
        if frame > 0 {
            listed_after = listed_after.max(world.rebanding());
        }
        pace(&world, FRAME);
    }
    let after = world.stats().work;
    assert_eq!(rebuilds, 1, "the scene was made again once");
    let bands = world.stats().bands.expect("a scene with bands");
    assert_eq!(
        bands.scale(),
        1.0,
        "the depth is the speed's, which is none"
    );
    assert_eq!(
        listed_after, 0,
        "nothing is listed to look at after the jump"
    );
    assert_eq!(
        after.speed_bricks - before.speed_bricks,
        0,
        "no node was looked at again for the bands"
    );
    assert!(
        after.speed_changes - before.speed_changes <= 1,
        "one change of depth, at the jump: {}",
        after.speed_changes - before.speed_changes
    );
}

/// The scene thread notes the speed it was given whether or not it draws for it (the scale off, or
/// no bands): a thread that is idle waits while the inbox has what it looked at, so a speed that it
/// did not note would find the inbox different on every wake and the thread would never sleep.
#[test]
fn the_scene_thread_notes_the_speed_it_was_given_with_the_scale_off() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(false);
    let speed = 50.0 * brick_store::VOXELS_PER_METRE;
    world.recentre_at(camera.position, [0.0; 3], speed).unwrap();
    assert_eq!(world.worker().speed_looked_at(), speed);
    // And with it on, as before.
    world.worker().speed_scale(true);
    world.recentre_at(camera.position, [0.0; 3], 0.0).unwrap();
    assert_eq!(world.worker().speed_looked_at(), 0.0);
}

/// What `follow_with_an_outbox_that_is_not_taken` saw.
#[derive(Debug)]
struct Unseen {
    /// The five places the camera was put at, in order.
    path: [[f64; 3]; 5],
    /// Follow steps the scene thread took, and where it had moved the scene to, as of the frame
    /// after two rounds that the frame thread did not take what they published, and as of the
    /// frame after that. Follow steps are counted from the frame before the rounds.
    held: (u64, Option<[f64; 3]>),
    resumed: (u64, Option<[f64; 3]>),
    /// Where the scene was once nothing waited.
    end: Option<[f64; 3]>,
    /// The bricks drawn at each level at the end, as the table lists them, once nothing waits.
    listed: Vec<usize>,
}

/// A stepped world that has filled in, with the camera moved along a path in five places: the first
/// as a frame (the scene thread follows, the frame thread takes what it publishes), then two
/// rounds in which the scene thread is given the next places and the frame thread does not take
/// (a slow frame: what the scene thread published waits in the outbox), then two frames. Each frame
/// checks, as the tracer writes, that the GPU copy is the scene and that there is no hole. With
/// `budget`, a budget under any one patch, what waits in the outbox is over it from the first of
/// those rounds on, until a frame takes it; with `None`, the default one, it is not.
fn follow_with_an_outbox_that_is_not_taken(budget: Option<render::UploadCost>) -> Unseen {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    fill(&mut world, camera.position);
    if let Some(budget) = budget {
        world.worker().set_upload_budget(budget);
    }
    let mut gpu = GpuCopy::of(world.scene());
    let (ahead, _) = tangents(camera.horizon_up);
    let path: [[f64; 3]; 5] = std::array::from_fn(|n| {
        let moved = std::array::from_fn(|a| camera.position[a] + ahead[a] * 8.0 * (n + 1) as f64);
        over_the_ground(&world.store(), moved)
    });
    let mut frames = 0;
    let mut frame = |world: &mut World, position: [f64; 3]| {
        if let Some(update) = world.recentre(position).unwrap() {
            gpu.write(world.scene(), &update);
        }
        gpu.assert_is(world.scene(), frames);
        assert_eq!(world.stats().holes, 0, "frame {frames}: a hole");
        frames += 1;
    };
    frame(&mut world, path[0]);
    let before = world.stats().work.follow_steps;
    // The scene thread is given the next place twice, and publishes what following to the first
    // costs: that waits in the outbox, with nothing to take it.
    for place in &path[1..3] {
        world.worker().follow_moving(*place, [0.0; 3]);
        world.worker().step();
    }
    // Its round in this frame has the outbox as the two left it, then the frame takes it.
    frame(&mut world, path[3]);
    let stats = world.stats();
    let held = (stats.work.follow_steps - before, stats.camera);
    frame(&mut world, path[4]);
    let stats = world.stats();
    let resumed = (stats.work.follow_steps - before, stats.camera);
    let mut patience = Patience::new(Duration::from_secs(180));
    loop {
        frame(&mut world, path[4]);
        if idle(&world) && !world.stats().throttled {
            break;
        }
        patience.wait(&world, || "the backlog does not drain".into());
    }
    Unseen {
        path,
        held,
        resumed,
        end: world.stats().camera,
        listed: listed(world.scene()),
    }
}

/// The throttle in `follow()`: while what the scene thread has published (or packed since) is over
/// the budget, the camera is not followed, and it is when the frame thread has taken it, from where
/// the scene is, by a step each round, with no hole and the scene that following in every round
/// comes to.
///
/// Nothing else tests it: in the flights `stream` stops before the outbox is over the budget, so it
/// never is when `follow` looks, and the flight's numbers are the same without the early return.
/// Here the frame thread is slow on purpose, so the outbox is over the budget (any patch is over
/// one byte) when the next round's `follow` looks: removing only `return Ok(false)` from it makes
/// the held frame's counts those of the control and fails the first assertion on the throttled
/// run.
#[test]
fn the_camera_is_not_followed_while_what_waits_is_over_the_budget_and_is_when_the_frame_thread_has_taken_it()
 {
    let control = follow_with_an_outbox_that_is_not_taken(None);
    // The control follows in every round: the two that were not taken, and the frame after them.
    assert_eq!(
        (control.held.0, control.held.1),
        (3, Some(control.path[3])),
        "the unthrottled run did not follow in every round: {control:?}"
    );
    assert_eq!(
        (control.resumed.0, control.resumed.1),
        (4, Some(control.path[4])),
        "{control:?}"
    );
    // A budget of one byte: a round follows by one step of the least size (a Voxel, see
    // `Engine::next_place`) and is over the budget after it.
    let budget = render::UploadCost {
        bytes: 1,
        writes: 1,
    };
    let held = follow_with_an_outbox_that_is_not_taken(Some(budget));
    assert_eq!(held.path, control.path, "the runs' paths differ");
    // The first round followed (nothing waited), as far as a step that makes a change; the
    // second, and the frame's, found the outbox over the budget and did not: one follow step, and
    // the scene short of the camera. (The unthrottled run follows to the camera in all three.)
    assert_eq!(
        held.held.0, 1,
        "the camera was followed while what waited was over the budget and the frame thread had \
         not taken it: {held:?}"
    );
    assert_ne!(held.held.1, Some(held.path[3]), "{held:?}");
    // The frame after the one that took it follows again, and is not yet at the camera.
    assert_eq!(
        held.resumed.0, 2,
        "the camera was not followed once the frame thread had taken what waited: {held:?}"
    );
    assert_ne!(held.resumed.1, Some(held.path[4]), "{held:?}");
    // Nothing was lost to the hold: the scene walks on to the camera, with no hole in any frame
    // (`follow_with_an_outbox_that_is_not_taken` checks each), and draws what following in every
    // round comes to, within the hysteresis of the selection: no level has a percent more or
    // fewer bricks drawn.
    assert_eq!(held.end, Some(held.path[4]), "{held:?}");
    for (level, (&held, &control)) in held.listed.iter().zip(&control.listed).enumerate() {
        assert!(
            held.abs_diff(control) * 100 <= control,
            "level {level}: {held} bricks drawn against the unthrottled run's {control}"
        );
    }
}

/// A stepped world that has filled in, with `budget`, whose camera is put `far` Voxels along the
/// ground in one move (a teleport), or gets there in moves of 16 Voxels that the scene thread does
/// not look at until the last (it fell behind). Returns the rebuilds and the patches, the largest
/// follow step, the most that one update listed, the frames until nothing waits, and whether the
/// scene ended at the camera. Every frame checks the GPU copy against the scene and that there is
/// no hole.
fn put_the_camera_far_away(
    budget: render::UploadCost,
    far: f64,
    teleport: bool,
) -> (usize, usize, render::UploadCost, u64, usize, bool) {
    let (rebuilds, patches, follow, listed, frames, there, _) =
        put_the_camera_far_away_after(Before::Nothing, budget, far, teleport);
    (rebuilds, patches, follow, listed, frames, there)
}

/// What the scene thread has been through before the camera is put far away (see
/// [`put_the_camera_far_away_after`]), that the length of its follow steps learns from.
#[derive(Clone, Copy, Debug)]
enum Before {
    Nothing,
    /// 40 rounds in which the camera moves a Voxel (to and fro within one bucket of the
    /// selection) and nothing changes: each is a step that moved and cost nothing.
    QuietSteps,
    /// 20 teleports (to the far place and back), each a rebuild, which no patch's cost is of.
    Teleports,
}

/// [`put_the_camera_far_away`] after `before`, and the largest lag of the scene behind the camera
/// that a frame saw ([`World::lag`]) as the last of the tuple.
fn put_the_camera_far_away_after(
    before: Before,
    budget: render::UploadCost,
    far: f64,
    teleport: bool,
) -> (usize, usize, render::UploadCost, u64, usize, bool, f64) {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    fill(&mut world, camera.position);
    {
        let (ahead, _) = tangents(camera.horizon_up);
        let at = |metres: f64| -> [f64; 3] {
            std::array::from_fn(|a| camera.position[a] + ahead[a] * metres)
        };
        match before {
            Before::Nothing => {}
            Before::QuietSteps => {
                let patches_before = world.stats().work.follow_bricks;
                for n in 0..40 {
                    world.recentre(at((n % 2) as f64)).unwrap();
                }
                let changed = world.stats().work.follow_bricks - patches_before;
                // The steps were quiet: the bricks that changed are those of the first (the
                // selection settling on a camera that is a Voxel off the one it was filled at).
                assert!(changed < 200, "{changed} bricks changed in the quiet steps");
            }
            Before::Teleports => {
                let there = over_the_ground(&world.store(), at(far));
                for _ in 0..20 {
                    world.recentre(there).unwrap();
                    world.recentre(camera.position).unwrap();
                }
            }
        }
        world.recentre(camera.position).unwrap();
        fill(&mut world, camera.position);
    }
    world.worker().set_upload_budget(budget);
    world.worker().forget_largest();
    let mut gpu = GpuCopy::of(world.scene());
    let (ahead, _) = tangents(camera.horizon_up);
    let along = |world: &World, metres: f64| {
        let moved = std::array::from_fn(|a| camera.position[a] + ahead[a] * metres);
        over_the_ground(&world.store(), moved)
    };
    let target = along(&world, far);
    if !teleport {
        for n in 1..=(far / 16.0) as usize {
            let at = along(&world, 16.0 * n as f64);
            world.worker().follow_moving(at, [0.0; 3]);
        }
    }
    let (mut rebuilds, mut patches, mut listed_most) = (0, 0, 0);
    let (mut frames, mut lag) = (0, 0.0f64);
    let mut patience = Patience::new(Duration::from_secs(180));
    loop {
        let update = world.recentre(target).unwrap();
        lag = lag.max(world.lag(target));
        match update {
            Some(SceneUpdate::Rebuilt) => {
                rebuilds += 1;
                gpu.write(world.scene(), &SceneUpdate::Rebuilt);
            }
            Some(update) => {
                patches += 1;
                listed_most = listed_most.max(Uploaded::of(world.scene(), &update).listed);
                gpu.write(world.scene(), &update);
            }
            None => {}
        }
        gpu.assert_is(world.scene(), frames);
        assert_eq!(world.stats().holes, 0, "frame {frames}: a hole");
        frames += 1;
        if idle(&world) && !world.stats().throttled && world.stats().camera == Some(target) {
            break;
        }
        patience.wait(&world, || "the backlog does not drain".into());
    }
    (
        rebuilds,
        patches,
        world.stats().largest_follow,
        listed_most,
        frames,
        world.stats().camera == Some(target),
        lag,
    )
}

/// A budget over what a follow step of the least size costs here (a bucket of 4 Voxels of the
/// camera's travel: about 100 KB), and under what a walk of hundreds of Voxels does.
const WALKING_BUDGET: render::UploadCost = render::UploadCost {
    bytes: 256 << 10,
    writes: 32,
};

#[test]
fn a_camera_that_the_scene_fell_far_behind_is_walked_to_in_steps_within_the_budget_and_one_that_was_put_there_is_jumped_to()
 {
    // Four jumps (a jump is 2 `d0`: 128 Voxels on these bands) away.
    let far = 4.0 * render::scene::JUMP * D0;
    let (rebuilds, patches, follow, listed, frames, there) =
        put_the_camera_far_away(WALKING_BUDGET, far, false);
    eprintln!("walked: {rebuilds} rebuilds, {patches} patches, {follow:?}, {listed}, {frames}");
    assert!(there, "the scene did not reach the camera");
    // Never made again (which would upload the whole scene: 871 MB at full size), though it was
    // more than a jump behind.
    assert_eq!(
        rebuilds, 0,
        "the scene was made again: it fell behind by more than a jump"
    );
    // In many patches, each step of the follow within the budget: not in one operation of many
    // times it (the walk of 512 Voxels costs several MB here).
    assert!(
        patches > 8 && frames > 8,
        "{patches} patches in {frames} frames"
    );
    assert!(
        follow.bytes <= WALKING_BUDGET.bytes && follow.writes <= WALKING_BUDGET.writes,
        "a follow step of {follow:?} is over the budget of {WALKING_BUDGET:?}"
    );
    // A camera that was put there in one move is still jumped to: the scene is made again, as that
    // is cheaper than walking.
    let (rebuilds, ..) = put_the_camera_far_away(WALKING_BUDGET, far, true);
    assert_eq!(rebuilds, 1, "a teleport is not made again");
}

/// A small budget, so that the follow steps of a stepped scene thread are short (a Voxel or two:
/// the step that a share of this budget over the least cost of a Voxel comes to), and a camera
/// that goes at 24 Voxels a frame is not kept up with. A step costs 100 to 145 KB here, whatever its
/// length (the regions that it rewrites are written whole), which is within the budget. The stepped
/// runs are the same every time, so the margins hold. (On this Planet a step's cost does not depend
/// on its length enough for the limit on it to be what keeps it in the budget: at full size it
/// is, 34 KB a Voxel against 34 MB for half a jump; see
/// `a_follow_step_is_sized_by_how_its_cost_compared_to_its_share_and_is_never_over_the_limit`.)
const STEP_BUDGET: render::UploadCost = render::UploadCost {
    bytes: 192 << 10,
    writes: 32,
};

/// What a follow step costs after steps that cost nothing (a run of quiet ones, and teleports,
/// which are rebuilds and no patch's cost) and after none: it is within the budget whatever came
/// before. The length of a step is limited by [`crate::scene_worker`]'s `FOLLOW_MIN_COST`, and was
/// by a floor under a rate; the first 4090 run followed in one step of 17 to 34 MB.
#[test]
fn a_follow_step_is_within_the_budget_after_a_run_of_quiet_steps_and_after_teleports() {
    let far = 4.0 * render::scene::JUMP * D0;
    for before in [Before::Nothing, Before::QuietSteps, Before::Teleports] {
        let (rebuilds, patches, follow, _, frames, there, lag) =
            put_the_camera_far_away_after(before, STEP_BUDGET, far, false);
        eprintln!(
            "{before:?}: {rebuilds} rebuilds, {patches} patches, {follow:?}, {frames} frames, lag {lag}"
        );
        assert!(there, "{before:?}: the scene did not reach the camera");
        assert_eq!(rebuilds, 0, "{before:?}: the scene was made again");
        // Every step costs what the budget lets it, though the cap would let it be 64 Voxels
        // (over the budget here): the budget sized it.
        assert!(
            follow.bytes <= STEP_BUDGET.bytes && follow.writes <= STEP_BUDGET.writes,
            "{before:?}: a follow step of {follow:?} is over the budget of {STEP_BUDGET:?}"
        );
        assert!(patches > 8, "{before:?}: {patches} patches");
        // The scene was behind by about all of the way when it first published: what `World::lag`
        // is for, and it is a distance and not a count.
        assert!(
            lag > far * 0.5 && lag <= far + 1.0,
            "{before:?}: the scene was at most {lag} Voxels behind a camera {far} away"
        );
    }
}

/// What it costs the scene thread to follow a camera that it cannot keep up with is in
/// proportion to how far it walked the scene, not to how far the camera went. The selection looks
/// at the nodes that the camera's travel (and that of the places it looks ahead to) can have changed;
/// the places were the camera's plus its lead, so each round that was told a camera that had gone 24
/// Voxels counted 24 more travel, however far the round walked the scene: every call looked at what
/// 1 300 Voxels at full size (about 3 million nodes, 0.75 s) had made due, for a step of 64.
/// Now the places are the scene's own plus the lead. The test is the model of that: the selection's
/// travel (see [`render::Scene::travelled`]) is at most 2.5 times what the scene walked (2.0
/// times, against 3.5 with the places from the camera: the camera goes 2.4 times as far as the
/// scene walks here, and about 8 times at full size, where the difference is the 3 million nodes
/// of each call); it cannot show the time, since the stepped clock does not measure the work.
#[test]
fn the_selection_travels_as_far_as_the_scene_walks_when_the_camera_goes_faster() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    fill(&mut world, camera.position);
    world.worker().set_upload_budget(STEP_BUDGET);
    let (ahead, _) = tangents(camera.horizon_up);
    let along = |world: &World, voxels: f64| {
        let moved = std::array::from_fn(|a| camera.position[a] + ahead[a] * voxels);
        over_the_ground(&world.store(), moved)
    };
    // 40 Voxels a frame, 2 400 a second: the places looked ahead to are 2 400 and 4 800 Voxels on.
    let velocity: [f64; 3] = std::array::from_fn(|a| ahead[a] * 40.0 * 60.0);
    // The first look ahead counts the places' whole distance, once: it is not what is measured.
    world
        .recentre_moving(along(&world, 40.0), velocity)
        .unwrap();
    let (began_at, began) = (world.stats().camera.unwrap(), world.stats().travelled);
    for frame in 2..=60 {
        let there = along(&world, 40.0 * f64::from(frame));
        world.recentre_moving(there, velocity).unwrap();
    }
    let now = world.stats().camera.unwrap();
    let walked = (0..3)
        .map(|a| (now[a] - began_at[a]).powi(2))
        .sum::<f64>()
        .sqrt();
    let travelled = world.stats().travelled - began;
    let went = 40.0 * 59.0;
    eprintln!("walked {walked:.0} Voxels, travelled {travelled:.0}, the camera went {went}");
    assert!(
        walked > 60.0 && walked < went * 0.75,
        "the scene walked {walked} Voxels: it is to be well behind a camera that went {went}"
    );
    assert!(
        travelled <= 2.5 * walked,
        "the selection travelled {travelled} Voxels for a scene that walked {walked}"
    );
}

/// A camera that is put somewhere in one move (a teleport) but ends within a jump of where the
/// scene is (the scene was behind it, and it was put back toward it) is walked to, in steps
/// within the budget: it is not patched in one operation of up to two `d0`, outside the budget
/// (here 250 KB in one, against steps of 100 to 130 KB, and a budget of 192 KB between).
#[test]
fn a_teleport_that_ends_within_a_jump_of_the_scene_is_walked_to_within_the_budget() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    fill(&mut world, camera.position);
    world.worker().set_upload_budget(STEP_BUDGET);
    world.worker().forget_largest();
    let mut gpu = GpuCopy::of(world.scene());
    let (ahead, _) = tangents(camera.horizon_up);
    let jump = render::scene::JUMP * D0;
    let along = |world: &World, voxels: f64| {
        let moved = std::array::from_fn(|a| camera.position[a] + ahead[a] * voxels);
        over_the_ground(&world.store(), moved)
    };
    // The camera is told of a place a jump behind the scene, then put 0.9 of a jump ahead of it:
    // a move of 1.9 jumps, ending 0.9 jump from the scene, which has not looked.
    let behind = along(&world, -jump * 0.9);
    let target = along(&world, jump * 0.9);
    world.worker().follow_moving(behind, [0.0; 3]);
    world.worker().follow_moving(target, [0.0; 3]);
    let (mut rebuilds, mut patches, mut frames) = (0, 0, 0);
    let mut patience = Patience::new(Duration::from_secs(180));
    loop {
        match world.recentre(target).unwrap() {
            Some(SceneUpdate::Rebuilt) => {
                rebuilds += 1;
                gpu.write(world.scene(), &SceneUpdate::Rebuilt);
            }
            Some(update) => {
                patches += 1;
                gpu.write(world.scene(), &update);
            }
            None => {}
        }
        gpu.assert_is(world.scene(), frames);
        assert_eq!(world.stats().holes, 0, "frame {frames}: a hole");
        frames += 1;
        if idle(&world) && !world.stats().throttled && world.stats().camera == Some(target) {
            break;
        }
        patience.wait(&world, || "the backlog does not drain".into());
    }
    let follow = world.stats().largest_follow;
    eprintln!("{rebuilds} rebuilds, {patches} patches, {follow:?}");
    assert_eq!(
        rebuilds, 0,
        "the scene was made again for a move within a jump"
    );
    assert!(
        follow.bytes <= STEP_BUDGET.bytes && follow.writes <= STEP_BUDGET.writes,
        "a follow step of {follow:?} is over the budget of {STEP_BUDGET:?}"
    );
    assert!(patches > 2, "{patches} patches: it was not walked");
}

#[test]
fn a_scene_thread_that_is_busy_while_the_camera_flies_on_walks_to_it_after_and_does_not_end_in_a_rebuild()
 {
    // 24 Voxels a frame for 120 frames (2 s), with the scene thread inside one operation for the
    // first 1.5 s, as the 4090's were: the camera is 2 000 Voxels ahead of the scene when it
    // looks again (a jump is 128 here), and the scene is walked to it, not made again.
    let flown = fly_counting_busy(None, 24.0, 120, true, Duration::from_millis(1500));
    eprintln!("{flown:?}");
    assert!(
        flown.max_lag > render::scene::JUMP * D0,
        "the scene was only {} Voxels behind at the most, which is no more than a jump: {flown:?}",
        flown.max_lag
    );
    assert_eq!(
        flown.rebuilds, 0,
        "a flight that the scene fell {} Voxels behind in ended in a rebuild: {flown:?}",
        flown.max_lag
    );
    assert_eq!(flown.holes, 0, "{flown:?}");
}

#[test]
fn the_default_budget_is_over_what_a_baseline_fill_frame_uploaded_so_it_is_not_what_bounds_a_fill()
{
    // The #162 baseline's fill frames did about 2 MB in about 1 400 copies on the 4090 (frame time
    // p99 4.9 ms). A budget under that bounds the fill, which the first one (128 copies) did: the
    // 4090's fill took 1 035 s against 254 to 265 s. The stepped test planet cannot show it (its
    // frames are a few dozen copies), so the constants are held to the measurement.
    let budget = crate::scene_worker::UPLOAD_BUDGET;
    assert!(budget.writes >= 1_400, "{budget:?}");
    assert!(budget.bytes >= 2 << 20, "{budget:?}");
}

#[test]
fn with_the_default_budget_a_fill_takes_about_as_many_frames_as_one_with_no_budget() {
    let unbudgeted = fill_checked(render::UploadCost {
        bytes: u64::MAX,
        writes: u32::MAX,
    });
    let default = fill_checked(crate::scene_worker::UPLOAD_BUDGET);
    eprintln!("unbudgeted {unbudgeted:?}\ndefault {default:?}");
    assert!(
        default.frames * 5 <= unbudgeted.frames * 6,
        "a fill with the default budget takes {} frames, against {} with none",
        default.frames,
        unbudgeted.frames
    );
}

/// A scene thread that holds work back for the budget goes on as soon as the frame thread has
/// taken what waited, not when its own sleep ends. With a budget of one byte every round ends with
/// the thread holding work back and waiting for the frame thread, and a frame every 2 ms takes what
/// it published: the camera is still, so nothing but the take can wake it. The measure is how the
/// thread's waits ended (`SceneWorker::throttled_waits`): by the wake or by the timeout
/// (`THROTTLED_WAIT`, 20 ms). The share of frames that had an update, which this test counted
/// before, depends on how much CPU the scene thread gets (5 of 250 in the real-thread job, where
/// the other tests are running, and 270 of 287 alone), and a thread that is woken late looks like
/// one that slept out its wait. A wait that ends by the timeout is one that nothing woke in 20 ms,
/// which a frame every 2 ms does not allow unless the frame thread itself was stalled, so a loaded
/// machine adds few; the allowance is half. The loop goes on until the thread has waited 40 times
/// (or 8 s), as a starved thread waits few times in a short run. With the `notify_one` of
/// `SceneWorker::take` removed every wait ends by the timeout (10 of 10, 22 of 22 in scratch
/// runs). Real threads, so it is in `.github/real-thread-tests.txt`.
#[test]
fn a_throttled_scene_thread_goes_on_when_the_frame_thread_takes_what_waited() {
    let _alone = machine_to_itself();
    let (mut world, _server, camera) = spawned_world(Run::Threads(2));
    world.worker().set_upload_budget(render::UploadCost {
        bytes: 1,
        writes: 1,
    });
    let (mut frames, mut with_update) = (0, 0);
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(8)
        && world.worker().throttled_waits().0 < 40
        && !idle(&world)
    {
        // Updates counted only while the loader still has work: a world that has filled in
        // publishes nothing, whatever wakes the thread.
        let loading = world.loader().is_some_and(|l| l.pending > 0);
        let updated = world.recentre(camera.position).unwrap().is_some();
        if loading {
            frames += 1;
            with_update += usize::from(updated);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let (waits, timeouts) = world.worker().throttled_waits();
    eprintln!(
        "{with_update} of {frames} frames had an update; {timeouts} of {waits} waits timed out"
    );
    // (39 on the 40 km test Planet, whose ground has its detail; the smooth sphere's was 50 or
    // more. A slower generator would give more frames, not fewer: the fill here is smaller.)
    assert!(frames >= 30, "only {frames} frames while the loader worked");
    assert!(
        waits >= 10,
        "the thread waited {waits} times in {:?}: it did not hold work back, or was starved",
        began.elapsed()
    );
    assert!(
        timeouts * 2 <= waits,
        "{timeouts} of {waits} waits of the scene thread ended by the timeout: it slept on after \
         the frame thread took what waited"
    );
}

#[test]
fn after_one_batch_over_the_budget_further_batches_are_taken_again_once_the_backlog_has_drained() {
    // A budget under what the fill's biggest batch costs (72 KiB when the fill is taken in by
    // loading regions of 8 made bricks, #577), and over what a batch of a flight at a
    // walking pace does: the fill goes over it once or more, and the flight after is no reason
    // to take one batch a round. (The estimate that one more batch needs room for was the most a
    // batch had ever cost, so after the fill it was over the budget with nothing waiting, and
    // every round took the one batch that it is given and no more.)
    let budget = render::UploadCost {
        bytes: 64 << 10,
        writes: 200,
    };
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    world.worker().set_upload_budget(budget);
    let mut patience = Patience::new(Duration::from_secs(180));
    loop {
        world.recentre(camera.position).unwrap();
        if idle(&world) && !world.stats().throttled {
            break;
        }
        patience.wait(&world, || "the resident set does not fill".into());
    }
    let big = world.stats().largest_batch;
    assert!(
        big.bytes > budget.bytes,
        "no batch was over the budget: {big:?}"
    );
    // The backlog is gone: nothing waits, and nothing is held back.
    assert!(idle(&world) && !world.stats().throttled);
    let (ahead, _) = tangents(camera.horizon_up);
    let (mut moved, frames) = (camera.position, 120);
    let before = world.stats().work;
    for _ in 0..frames {
        moved = std::array::from_fn(|a| moved[a] + ahead[a] * 2.0);
        let position = over_the_ground(&world.store(), moved);
        world.recentre(position).unwrap();
        pace(&world, FRAME);
    }
    let batches = world.stats().work.pack_steps - before.pack_steps;
    eprintln!("{batches} batches in {frames} frames, after a batch of {big:?}");
    // More than the one a round is always given. (127 on the 40 km test Planet of generator 9
    // (#290), whose flight has fewer arrivals a frame again than generator 8's 139 and the smooth
    // sphere's 150 or more; 124, a quarter under the measured excess over the 120, was held. The
    // flight's arrivals a frame follow what the bricks are: 122 of generator 14 (#294: the
    // Biomes blended where they meet, each with its own strata) and 147 of generator 15 (#295: the
    // gradient octaves and the ridged layer), against the 120, so what is held now is more than
    // one a round: 121. The batches are counted in stepped rounds, not by a clock.)
    assert!(
        batches as usize > frames,
        "{batches} batches in {frames} frames: one a round, as if the budget were still over"
    );
}

/// An upload budget that a flight at 40 Voxels a frame cannot be followed within: the scene thread
/// falls behind the camera and walks to it in small steps (#217).
const SLOW_FOLLOW_BUDGET: render::UploadCost = render::UploadCost {
    bytes: 64 << 10,
    writes: 8,
};

/// A world that a flight of `frames` frames at 40 Voxels a frame has left with the scene behind
/// the camera, which is where the flight stopped (the camera is `at`, and still).
fn after_a_flight_the_scene_cannot_keep_up_with(
    frames: usize,
) -> (World, ServerEnd, Camera, [f64; 3]) {
    let (mut world, server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    world.worker().set_upload_budget(SLOW_FOLLOW_BUDGET);
    let (ahead, _) = tangents(camera.horizon_up);
    let velocity: [f64; 3] = std::array::from_fn(|a| ahead[a] * 40.0 * 60.0);
    let mut at = camera.position;
    for _ in 0..frames {
        at = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| at[a] + ahead[a] * 40.0),
        );
        world.recentre_moving(at, velocity).unwrap();
        pace(&world, FRAME);
    }
    assert!(world.lag(at) > 1000.0, "the scene is far behind the camera");
    (world, server, camera, at)
}

/// A frame of the game's, in `mode`, for the camera at `at`, and the updates it took, with loading
/// paused at once (see [`frame_held_at_once`]).
fn held(
    world: &mut World,
    still: &mut Stillness<[f64; 3]>,
    mode: Mode,
    at: [f64; 3],
) -> Vec<SceneUpdate> {
    let updates = frame_held_at_once(world, still, mode, at);
    pace(world, FRAME);
    updates
}

/// A frame of the game's, with the scene caught up first (see [`frame`]), and a frame's time gone.
fn caught_up_then_held(
    world: &mut World,
    still: &mut Stillness<[f64; 3]>,
    at: [f64; 3],
) -> Vec<SceneUpdate> {
    let updates = frame(world, still, Mode::Reference, at);
    pace(world, FRAME);
    updates
}

/// The cuts that [`render::still::Cuts`] would count for a view held Still: the updates taken in the
/// frames in which loading was paused (the Reference view is shown from the same frame).
fn hold_still(world: &mut World, at: [f64; 3], frames: usize) -> crate::world::StillCuts {
    let mut still = Stillness::default();
    let before = world.still_cuts();
    for _ in 0..frames {
        held(world, &mut still, Mode::Reference, at);
    }
    world.still_cuts().since(before)
}

#[test]
fn a_still_view_held_after_a_flight_gets_at_most_one_cut_from_scene_patches() {
    // The scene is 2 000 Voxels and more behind the camera when it stops, and following it would
    // go on for hundreds of frames: 118 cuts in the 120 frames of a held view before #217, all of
    // them the scene thread following the camera.
    let (mut world, _server, _camera, at) = after_a_flight_the_scene_cannot_keep_up_with(40);
    let lag = world.lag(at);
    let cuts = hold_still(&mut world, at, 120);
    assert!(cuts.frames >= 100, "the frames that were Still: {cuts:?}");
    assert!(cuts.cuts <= 1, "{cuts:?}");
    // The patches were held back, not made and not sent: the scene stands where it was.
    assert!(
        world.lag(at) >= lag - 100.0,
        "{} then {}",
        lag,
        world.lag(at)
    );
}

#[test]
fn leaving_still_after_a_held_flight_catches_up_with_no_hole_and_the_scene_a_view_that_never_held_has()
 {
    use crate::scene_worker::Cause;
    // The same flight twice: one world is held Still after it, the other never is.
    let (mut never, _s1, _c1, at) = after_a_flight_the_scene_cannot_keep_up_with(40);
    let (mut after, _s2, _c2, at_2) = after_a_flight_the_scene_cannot_keep_up_with(40);
    assert_eq!(at, at_2);
    never.count_exactly();
    after.count_exactly();
    let mut copy = GpuCopy::of(after.scene());
    let mut frames = 0;
    let mut write = |world: &mut World, copy: &mut GpuCopy, updates: Vec<SceneUpdate>| {
        for update in updates {
            copy.write(world.scene(), &update);
        }
        copy.assert_is(world.scene(), frames);
        assert_eq!(world.stats().holes, 0, "frame {frames}: a hole");
        frames += 1;
    };

    // Held: nothing is taken in, and nothing is a hole.
    let mut still = Stillness::default();
    for _ in 0..90 {
        let updates = held(&mut after, &mut still, Mode::Reference, at);
        write(&mut after, &mut copy, updates);
    }
    assert!(after.loading_paused());
    assert!(after.lag(at) > 1000.0, "the scene was not followed");
    // The view changes (an Edit, the sun: here the camera does, by a Voxel, as the player's mouse
    // would): from that frame the scene catches up, in the steps and with the budget of any other.
    let mut at_now = at;
    let mut patience = Patience::new(Duration::from_secs(120));
    let mut updates_taken = 0;
    loop {
        at_now = std::array::from_fn(|a| at_now[a] + 1e-3 * (a as f64 + 1.0));
        let updates = held(&mut after, &mut still, Mode::Reference, at_now);
        assert!(!after.loading_paused());
        updates_taken += updates.len();
        write(&mut after, &mut copy, updates);
        if idle(&after) && !after.stats().throttled && after.lag(at_now) < 1.0 {
            break;
        }
        patience.wait(&after, || {
            format!("does not catch up: lag {:.0}", after.lag(at_now))
        });
    }
    assert!(updates_taken > 0, "what was held back was done");
    assert_eq!(after.stats().soft_misses, 0);
    assert_eq!(after.stats().holes, 0);

    // The control never held: it follows as it always did, and ends where the held one does.
    let mut patience = Patience::new(Duration::from_secs(120));
    loop {
        stream(&mut never, at_now);
        if idle(&never) && !never.stats().throttled && never.lag(at_now) < 1.0 {
            break;
        }
        patience.wait(&never, || "the control does not settle".into());
    }
    // The bricks drawn at each level are those of the control, but for the few at the edge of a
    // ring that the order of the loader's arrivals decides (the two ended on different histories).
    for level in 0..LEVELS {
        let (held, control) = (after.level_bricks(level), never.level_bricks(level));
        assert!(
            held.abs_diff(control) <= 4.max(control / 100),
            "level {level}: {held} bricks drawn, {control} for the control"
        );
    }
    assert_eq!(after.waiting(), never.waiting());
    // The held view's cuts were all while it was held; after it, none is counted.
    assert!(after.still_cuts().of(Cause::Follow) <= 1);
}

#[test]
fn a_view_that_goes_still_after_a_flight_catches_up_with_the_camera_before_it_is_held() {
    use crate::world::CAUGHT_UP_LAG;
    let (mut world, _server, _camera, at) = after_a_flight_the_scene_cannot_keep_up_with(40);
    let lag = world.lag(at);
    assert!(!world.caught_up(at));
    // A budget that follows the camera in tens of frames, a lag that is under the cap: the flight's
    // was a slow one, to leave the scene behind.
    world.worker().set_upload_budget(render::UploadCost {
        bytes: 256 << 10,
        writes: 32,
    });
    let mut still = Stillness::default();
    let mut frames = 0;
    let (mut catching_up, mut updates) = (0, 0);
    let before = world.still_cuts();
    while world.still_hold().began().is_none() {
        let taken = caught_up_then_held(&mut world, &mut still, at);
        // The Reference view is not shown yet, so the scene thread loads and follows as it does
        // for any view that moves, and what it makes is no cut of anything.
        if world.still_hold().began().is_none() {
            catching_up += 1;
            updates += taken.len();
            assert!(!world.loading_paused());
        }
        frames += 1;
        assert!(frames < 250, "does not catch up: lag {:.0}", world.lag(at));
    }
    let cuts_while_catching_up = world.still_cuts().since(before).cuts;
    assert!(catching_up > 10, "{catching_up} frames of catching up");
    assert!(updates > 10, "{updates} updates while catching up");
    assert_eq!(cuts_while_catching_up, 0);
    // The hold began with the scene at the camera, after a wait that was not the cap.
    assert!(world.loading_paused());
    assert!(world.lag(at) < CAUGHT_UP_LAG, "{}", world.lag(at));
    let began = world.still_hold().began().expect("the hold has begun");
    assert!(!began.capped, "{began:?}");
    assert!(began.lag_when_still > 1000.0 && (began.lag_when_still - lag).abs() < 200.0);
    assert!(began.lag_when_held < CAUGHT_UP_LAG, "{began:?}");
    // And now the Reference view has a scene that stays: at most the cut that its start can be
    // (an update that was in flight), not the 47 of a scene that follows.
    let cuts = hold_still_catching_up(&mut world, &mut still, at, 180);
    assert!(cuts.frames >= 150, "{cuts:?}");
    assert!(cuts.cuts <= 1, "{cuts:?}");
}

/// Frames of the game's with the scene caught up first, from where `still` is, and the cuts in them.
fn hold_still_catching_up(
    world: &mut World,
    still: &mut Stillness<[f64; 3]>,
    at: [f64; 3],
    frames: usize,
) -> crate::world::StillCuts {
    let before = world.still_cuts();
    for _ in 0..frames {
        caught_up_then_held(world, still, at);
    }
    world.still_cuts().since(before)
}

/// How many batches of arrivals a round of the scene thread took in, and whether it ended because
/// its slice was spent, from a world with a backlog that a backed-up loader is on (#168): a stepped
/// thread whose every batch takes 5 ms of its clock (over an ordinary slice), a job from the frame
/// thread waiting after `job_after` of them, if there is one. A stepped loader makes 256 jobs a
/// round and a batch takes up to 128, so a round that is not cut has two.
fn batches_in_a_backed_up_round(job_after: Option<u32>) -> (u64, u64) {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.count_exactly();
    world
        .worker()
        .back_up_arrivals(Duration::from_millis(5), job_after);
    let before = world.stats().work;
    world.recentre(camera.position).unwrap();
    let work = world.stats().work;
    (
        work.pack_steps - before.pack_steps,
        work.stream_slices_used - before.stream_slices_used,
    )
}

/// The backed-up loader's long slice (`BACKED_UP_SLICE`, 32 ms) is cut short by a job from the frame
/// thread (an Edit, a new camera's jobs) that waits for the round to end, once an ordinary slice
/// has been spent: a long slice is not a delay on an Edit (#168). Without one, the round takes in
/// all that waits, though a batch took the time of the ordinary slice and more.
#[test]
fn a_waiting_frame_thread_job_cuts_the_backed_up_slice_short() {
    let (long, long_used) = batches_in_a_backed_up_round(None);
    let (cut, cut_used) = batches_in_a_backed_up_round(Some(1));
    assert_eq!((long, long_used), (2, 0), "no job waiting");
    assert_eq!(
        (cut, cut_used),
        (1, 1),
        "a job waiting after the first batch"
    );
}

/// A loader that stops being backed up in the middle of a long slice makes it an ordinary one,
/// which the time already spent is over: the slice was not used up (#168, P5), and a loader that
/// is backed up all the round, whose slice runs out, is.
#[test]
fn a_loader_that_stops_being_backed_up_mid_slice_has_not_used_the_slice_up() {
    let used = |catch_up: Option<u32>| {
        let (mut world, _server, camera) = spawned_world(Run::Stepped);
        world.count_exactly();
        // 20 ms a batch: the 32 ms slice is used up by the second batch if the loader stays so.
        world
            .worker()
            .back_up_arrivals(Duration::from_millis(20), None);
        if let Some(after) = catch_up {
            world.worker().catch_up_after(after);
        }
        let before = world.stats().work;
        world.recentre(camera.position).unwrap();
        let work = world.stats().work;
        (
            work.pack_steps - before.pack_steps,
            work.stream_slices_used - before.stream_slices_used,
        )
    };
    let (_, backed_up) = used(None);
    let (_, caught_up) = used(Some(1));
    assert_eq!((backed_up, caught_up), (1, 0));
}

/// The long slice gives way to a camera that has moved too (#168, P1): its lag rose with the
/// slice, as the scene thread is out of the round that follows the camera while it takes in. A
/// camera a quarter of the scaled `d0` from the scene is waited for, one that is nearer is not.
#[test]
fn a_camera_that_moves_cuts_the_backed_up_slice_short_and_one_that_hardly_moves_does_not() {
    let round = |move_by: Option<f64>| {
        let (mut world, _server, camera) = spawned_world(Run::Stepped);
        world.count_exactly();
        world
            .worker()
            .back_up_arrivals(Duration::from_millis(5), None);
        let d0 = world.stats().bands.expect("bands").d0();
        if let Some(by) = move_by {
            let mut to = camera.position;
            to[0] += by * d0;
            world.worker().move_camera_after(1, to);
        }
        let before = world.stats().work;
        world.recentre(camera.position).unwrap();
        let work = world.stats().work;
        work.pack_steps - before.pack_steps
    };
    assert_eq!(round(None), 2, "no camera moves");
    assert_eq!(round(Some(0.1)), 2, "a camera that moved a tenth of d0");
    assert_eq!(round(Some(0.5)), 1, "a camera that moved half of d0");
}

/// A reband that is pending at the stop is waited for before the hold (#168, #217): a flight at
/// 50 m/s with the speed scale on leaves the bands a level and a half coarser, the camera stops,
/// and the depth is given back half a second after (`RELEASE_HOLD`) and listed to be looked at
/// again, which moves what every ring selects. The scene is at the camera from the first frame
/// of the stop, so a hold that looked at the lag alone would begin at once and then be cut by the
/// reband; the hold waits for the bands, and then gets at most 1 cut.
fn stop_with_a_release_over(rebuild_over: usize) -> (World, bool) {
    use crate::world::{CATCH_UP_CAP, CAUGHT_UP_LAG, Hold};
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    world.worker().set_release_rebuild_over(rebuild_over);
    world.count_exactly();
    fill(&mut world, camera.position);
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 * brick_store::VOXELS_PER_METRE / 60.0;
    let velocity: [f64; 3] = std::array::from_fn(|a| ahead[a] * step * 60.0);
    let mut at = camera.position;
    for _ in 0..240 {
        at = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| at[a] + ahead[a] * step),
        );
        world.recentre_moving(at, velocity).unwrap();
        pace(&world, FRAME);
    }
    let deep = world.stats().bands.expect("a scene with bands").scale();
    assert!(deep < 0.5, "the flight is at depth: {deep}");

    // The stop: the scene is walked to the camera, and the view is Still after STILL_FRAMES frames.
    let mut still = Stillness::default();
    let mut lag_alone = 0;
    let mut frames = 0;
    let mut pending_at_hold = None;
    while world.still_hold().began().is_none() {
        let hold = world.hold_still(Mode::Reference, still.observe(at), at);
        stream(&mut world, at);
        pace(&world, FRAME);
        // Frames in which the scene is at the camera and the view is Still, and the hold waits
        // all the same: it is the reband that it waits for.
        if hold == Hold::CatchingUp && world.lag(at) < CAUGHT_UP_LAG && world.reband_pending() {
            lag_alone += 1;
        }
        pending_at_hold = Some(world.reband_pending());
        frames += 1;
        assert!(frames < 600, "never held: lag {:.0}", world.lag(at));
    }
    let began = world.still_hold().began().expect("the hold has begun");
    assert!(
        lag_alone >= 20,
        "{lag_alone} frames waited for a reband that the lag did not ask for: {began:?}"
    );
    let _ = CATCH_UP_CAP;
    // The hold began with nothing to reband, at the depth of a camera that stands.
    assert_eq!(pending_at_hold, Some(false));
    assert!(!world.reband_pending());
    assert_eq!(world.stats().bands.expect("bands").scale(), 1.0);
    (world, began.capped)
}

/// A release that would list more than the limit makes the scene again at the new depth, and the
/// hold after a flight is not capped (#168, C1 and C2): the stop's catch-up waits for the rebuild,
/// which is one update (`Rebuild::Release`) and a scene with nothing left to look at again, where
/// listing the nodes (the control, a limit that is not reached) is a relook that goes on.
#[test]
fn a_release_over_the_limit_makes_the_scene_again_and_the_hold_after_it_is_not_capped() {
    let (mut control, _) = stop_with_a_release_over(usize::MAX);
    assert_eq!(control.stats().work.release_rebuilds, 0);
    let (mut world, capped) = stop_with_a_release_over(0);
    assert!(!capped);
    // Both are let to fill in where the camera stands (the hold began with the scene at the
    // camera, not with the loader done).
    let at = world.stats().camera.expect("a camera");
    let at_control = control.stats().camera.expect("a camera");
    world.pause_loading(false);
    control.pause_loading(false);
    fill(&mut world, at);
    fill(&mut control, at_control);
    assert_eq!(
        world.stats().work.release_rebuilds,
        1,
        "{:?}",
        world.stats().work
    );
    assert_eq!(world.rebanding(), 0);
    assert!(!world.reband_pending());
    assert_eq!(
        world.scene().rebuild_reason(),
        Some(render::Rebuild::Release)
    );
    assert_eq!(world.stats().holes, 0);
    // The scene is what the control's is once both have settled: the same cut of the tree.
    for level in 0..LEVELS {
        let (rebuilt, relooked) = (world.level_bricks(level), control.level_bricks(level));
        assert!(
            rebuilt.abs_diff(relooked) <= 8.max(relooked / 50),
            "level {level}: {rebuilt} drawn after the rebuild, {relooked} after the relook"
        );
    }
}

/// A reband that is pending at the stop is waited for before the hold (#168, #217): a flight at
/// 50 m/s with the speed scale on leaves the bands a level and a half coarser, the camera stops,
/// and the depth is given back half a second after (`RELEASE_HOLD`) and listed to be looked at
/// again, which moves what every ring selects. The scene is at the camera from the first frame
/// of the stop, so a hold that looked at the lag alone would begin at once and then be cut by the
/// reband; the hold waits for the bands, and then gets at most 1 cut.
#[test]
fn a_reband_pending_at_the_stop_delays_the_hold_and_the_hold_then_gets_at_most_one_cut() {
    use crate::world::{CATCH_UP_CAP, CAUGHT_UP_LAG, Hold};
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    world.count_exactly();
    fill(&mut world, camera.position);
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 * brick_store::VOXELS_PER_METRE / 60.0;
    let velocity: [f64; 3] = std::array::from_fn(|a| ahead[a] * step * 60.0);
    let mut at = camera.position;
    for _ in 0..240 {
        at = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| at[a] + ahead[a] * step),
        );
        world.recentre_moving(at, velocity).unwrap();
        pace(&world, FRAME);
    }
    let deep = world.stats().bands.expect("a scene with bands").scale();
    assert!(deep < 0.5, "the flight is at depth: {deep}");

    // The stop: the scene is walked to the camera, and the view is Still after STILL_FRAMES frames.
    let mut still = Stillness::default();
    let mut lag_alone = 0;
    let mut frames = 0;
    let mut pending_at_hold = None;
    while world.still_hold().began().is_none() {
        let hold = world.hold_still(Mode::Reference, still.observe(at), at);
        stream(&mut world, at);
        pace(&world, FRAME);
        // Frames in which the scene is at the camera and the view is Still, and the hold waits
        // all the same: it is the reband that it waits for.
        if hold == Hold::CatchingUp && world.lag(at) < CAUGHT_UP_LAG && world.reband_pending() {
            lag_alone += 1;
        }
        pending_at_hold = Some(world.reband_pending());
        frames += 1;
        assert!(frames < 600, "never held: lag {:.0}", world.lag(at));
    }
    let began = world.still_hold().began().expect("the hold has begun");
    assert!(
        lag_alone >= 20,
        "{lag_alone} frames waited for a reband that the lag did not ask for: {began:?}"
    );
    assert!(!began.capped, "{began:?} (the cap is {CATCH_UP_CAP:?})");
    // The hold began with nothing to reband, at the depth of a camera that stands.
    assert_eq!(pending_at_hold, Some(false));
    assert!(!world.reband_pending());
    assert_eq!(world.stats().bands.expect("bands").scale(), 1.0);
    // And now the Reference view has a scene that stays.
    let before = world.still_cuts();
    for _ in 0..180 {
        world.hold_still(Mode::Reference, still.observe(at), at);
        stream(&mut world, at);
        pace(&world, FRAME);
    }
    let cuts = world.still_cuts().since(before);
    assert!(cuts.frames >= 150, "{cuts:?}");
    assert!(cuts.cuts <= 1, "{cuts:?}");
    assert_eq!(cuts.of(crate::scene_worker::Cause::Reband), 0, "{cuts:?}");
}

/// What a flight left to reband is not looked at while the view is Still, and is when it is not
/// (#168, #217): a scene thread that holds the scene does not make a reband's patches either,
/// and leaving Still catches up with no hole.
#[test]
fn a_reband_listed_while_the_scene_is_held_waits_for_the_view_to_leave_still() {
    use crate::scene_worker::Cause;
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    world.count_exactly();
    fill(&mut world, camera.position);
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 * brick_store::VOXELS_PER_METRE / 60.0;
    let velocity: [f64; 3] = std::array::from_fn(|a| ahead[a] * step * 60.0);
    let mut at = camera.position;
    for _ in 0..240 {
        at = over_the_ground(
            &world.store(),
            std::array::from_fn(|a| at[a] + ahead[a] * step),
        );
        world.recentre_moving(at, velocity).unwrap();
        pace(&world, FRAME);
    }
    // Held at once (the cap's case: no catching up), for two seconds, which is over the release.
    let mut still = Stillness::default();
    let before = world.still_cuts();
    let looked = world.stats().work.speed_bricks;
    for _ in 0..120 {
        held(&mut world, &mut still, Mode::Reference, at);
    }
    let cuts = world.still_cuts().since(before);
    assert!(cuts.of(Cause::Reband) == 0 && cuts.cuts <= 1, "{cuts:?}");
    assert_eq!(
        world.stats().work.speed_bricks,
        looked,
        "looked at while held"
    );
    let scale = world.stats().bands.expect("bands").scale();
    assert!(
        scale < 0.5,
        "the depth was not given back while held: {scale}"
    );
    // Leaving Still: the depth is given back and what it lists is looked at.
    let mut at_now = at;
    let mut patience = Patience::new(Duration::from_secs(120));
    loop {
        at_now = std::array::from_fn(|a| at_now[a] + 1e-3 * (a as f64 + 1.0));
        held(&mut world, &mut still, Mode::Reference, at_now);
        assert!(!world.loading_paused());
        if idle(&world) && !world.stats().throttled && !world.reband_pending() {
            break;
        }
        patience.wait(&world, || "does not catch up".into());
    }
    assert_eq!(world.stats().bands.expect("bands").scale(), 1.0);
    assert!(
        world.stats().work.speed_bricks > looked,
        "nothing was looked at"
    );
    assert_eq!(world.stats().holes, 0);
}

#[test]
fn a_scene_that_cannot_catch_up_is_held_at_the_cap_and_the_hold_says_so() {
    use crate::world::{CATCH_UP_CAP, CAUGHT_UP_LAG, Hold};
    let (mut world, _server, _camera, at) = after_a_flight_the_scene_cannot_keep_up_with(40);
    let mut still = Stillness::default();
    // A second to a frame: the cap goes by in a few frames, and the scene has not moved much.
    let second = Duration::from_secs(1);
    let mut waited = Duration::ZERO;
    let hold = loop {
        let hold = world.hold_still(Mode::Reference, still.observe(at), at);
        stream(&mut world, at);
        if hold == Hold::Held {
            break hold;
        }
        pace(&world, second);
        waited += second;
        assert!(waited < CATCH_UP_CAP * 3, "never held");
    };
    assert_eq!(hold, Hold::Held);
    let began = world.still_hold().began().expect("the hold has begun");
    assert!(began.capped, "{began:?}");
    assert!(began.waited >= CATCH_UP_CAP, "{began:?}");
    assert!(began.lag_when_held >= CAUGHT_UP_LAG, "{began:?}");
    assert!(world.loading_paused());
    // Held, the scene stays where it is: no cut after the start.
    let cuts = hold_still_catching_up(&mut world, &mut still, at, 100);
    assert!(cuts.cuts <= 1, "{cuts:?}");
}

#[test]
fn primary_mode_keeps_following_the_camera_after_a_flight_and_is_never_held() {
    let (mut world, _server, _camera, at) = after_a_flight_the_scene_cannot_keep_up_with(40);
    let lag = world.lag(at);
    let mut still = Stillness::default();
    let mut updates = 0;
    for _ in 0..120 {
        updates += held(&mut world, &mut still, Mode::Primary, at).len();
        assert!(!world.loading_paused());
    }
    // Every frame, nearly, brings a step of the walk to the camera, as it did before.
    assert!(updates >= 100, "{updates} updates in 120 frames");
    assert!(world.lag(at) < lag - 100.0, "{lag} then {}", world.lag(at));
    // And nothing is counted: the view is never Still.
    assert_eq!(world.still_cuts(), crate::world::StillCuts::default());
}

#[test]
fn an_edit_ends_the_still_view_and_the_hold_with_it() {
    use crate::world::Hold;
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    world.sync().unwrap();
    let at = aim.position;
    // What the client keeps still, the key it makes itself (CONTEXT.md: Still means that no Edit has
    // happened).
    let mut still = Stillness::default();
    let mut frame = |world: &mut World| {
        let frames = still.observe(world.still_key(at, 0.0));
        let hold = world.hold_still(Mode::Reference, frames, at);
        stream(world, at);
        pace(world, FRAME);
        hold
    };
    for _ in 0..=STILL_FRAMES {
        frame(&mut world);
    }
    assert_eq!(frame(&mut world), Hold::Held);
    assert!(world.loading_paused());

    let made = world.edits_made();
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();
    assert_eq!(world.edits_made(), made + 1, "the Edit was made");
    // The frame after the Edit: the view is not Still, so the scene is not held and the hold has to
    // begin again, with the scene caught up first.
    assert_eq!(frame(&mut world), Hold::Open);
    assert!(!world.loading_paused());
    assert!(world.still_hold().began().is_none());
    for _ in 0..=STILL_FRAMES {
        frame(&mut world);
    }
    assert!(world.loading_paused(), "the hold begins again");
}

#[test]
fn an_update_in_the_first_frames_of_a_hold_is_no_cut_and_one_after_a_quiet_while_is() {
    // The Reference view is shown from the frame after two frames of the same view and no update,
    // as `Still::plan` has it: so an update in the first frame of a hold, or fewer than 3 frames after
    // another, restarts nothing; one after a quiet while does.
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    world.sync().unwrap();
    let at = aim.position;
    let tool = crate::tool::Tool::default();
    // The frames in which an update was taken, by number.
    let mut arrivals: Vec<usize> = Vec::new();
    let mut frames = 0usize;
    macro_rules! frame {
        ($held:expr) => {{
            world.pause_loading($held);
            if !stream(&mut world, at).is_empty() {
                arrivals.push(frames);
            }
            pace(&world, FRAME);
            frames += 1;
        }};
    }
    // A quiet scene, then a dig: its patch is taken in a frame that is not paused, and the hold
    // begins in the next, with what the Edit made after that (the coarse levels are remade a step
    // at a time) still to come in the first frames of it.
    for _ in 0..10 {
        frame!(false);
    }
    assert!(arrivals.is_empty(), "the scene was quiet: {arrivals:?}");
    world.edit(&aim, &tool).unwrap();
    while arrivals.is_empty() {
        frame!(false);
        assert!(frames < 50, "the Edit was never taken in");
    }
    let began = arrivals[0] + 1;
    let before = world.still_cuts();
    // A second dig as the hold begins, taken in its first frame, and a third in the frame after,
    // taken in its second.
    let dig = |world: &mut World, wider: u16| {
        let made = world.edits_made();
        let tool = crate::tool::Tool {
            radius: tool.radius + wider,
            ..tool
        };
        world.edit(&aim, &tool).unwrap();
        assert_eq!(world.edits_made(), made + 1, "the Edit was made");
    };
    dig(&mut world, 4);
    frame!(true);
    dig(&mut world, 8);
    for _ in 0..40 {
        frame!(true);
    }
    let counted = world.still_cuts().since(before).cuts;
    assert!(
        arrivals.contains(&began) && arrivals.contains(&(began + 1)),
        "the Edits were taken in the first and the second frame of the hold: {arrivals:?}, from frame {began}"
    );
    // By the rule: an update after the first frame of the hold, 3 frames or more after the one
    // before it (the unpaused one that began it is the first). The first two of the hold are not.
    let mut expected = 0;
    for pair in arrivals.windows(2) {
        if pair[1] > began && pair[1] - pair[0] >= 3 {
            expected += 1;
        }
    }
    assert_eq!(
        counted, expected,
        "updates in frames {arrivals:?}, the hold from frame {began}"
    );

    // A quiet while later, a fourth dig is a cut.
    let last = *arrivals.last().unwrap();
    assert!(frames - last > 3, "the hold has been quiet: {arrivals:?}");
    let before = world.still_cuts();
    dig(&mut world, 12);
    let taken = arrivals.len();
    while arrivals.len() == taken {
        frame!(true);
        assert!(frames < 200, "the fourth Edit was never taken in");
    }
    assert!(
        world.still_cuts().since(before).cuts >= 1,
        "an update after a quiet while is a cut: {arrivals:?}"
    );
}

#[test]
fn updates_that_are_taken_while_the_view_is_not_still_are_not_cuts_and_an_edit_that_is_is_counted_by_its_cause()
 {
    use crate::scene_worker::Cause;
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    let aim = up_close(&mut world, &camera);
    world.sync().unwrap();
    // A view that is not Still: the camera moves in every frame, and the world is not told it is.
    let (ahead, _) = tangents(camera.horizon_up);
    let mut at = aim.position;
    for _ in 0..30 {
        at = std::array::from_fn(|a| at[a] + 0.5 * ahead[a]);
        world.recentre(at).unwrap();
        pace(&world, FRAME);
    }
    assert_eq!(world.still_cuts(), crate::world::StillCuts::default());

    // Still: the camera stands, and a click digs. The Edit's patch is taken as a cut of Edit; the
    // coarse levels that are remade after it are cuts of Coarse (counted under the same cut if it
    // was taken together with the packing).
    let aim = Camera {
        position: at,
        ..aim
    };
    let mut still = Stillness::default();
    for _ in 0..=STILL_FRAMES {
        world.pause_loading(loading_paused_for(Mode::Reference, still.observe(at)));
        stream(&mut world, at);
    }
    assert!(world.loading_paused());
    let before = world.still_cuts();
    world.edit(&aim, &crate::tool::Tool::default()).unwrap();
    for _ in 0..60 {
        world.pause_loading(loading_paused_for(Mode::Reference, still.observe(at)));
        stream(&mut world, at);
        pace(&world, FRAME);
    }
    let cuts = world.still_cuts().since(before);
    assert!(cuts.cuts >= 1, "{cuts:?}");
    assert!(cuts.of(Cause::Edit) >= 1, "{cuts:?}");
    assert!(
        cuts.of(Cause::Coarse) >= 1,
        "the coarse levels were remade: {cuts:?}"
    );
}

/// The bricks that the world's scene draws, in all.
fn drawn_in_all(world: &World) -> usize {
    (0..LEVELS).map(|level| world.level_bricks(level)).sum()
}

/// Flies `cycles` times at 50 m/s for `frames` frames and then stands until the scene has settled
/// (nothing waits, nothing is listed to look at again, the depth is the camera's at rest), in a
/// world that has filled in, with the speed scale on and the release made again once it would list
/// more than `rebuild_over` nodes. Returns the bricks drawn at rest before the flights, those
/// settled after each, the most drawn at any frame of each cycle, and the release rebuilds.
fn stop_and_go(
    cycles: usize,
    frames: usize,
    rebuild_over: usize,
) -> (usize, Vec<usize>, Vec<usize>, u64) {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    world.worker().speed_scale(true);
    world.worker().set_release_rebuild_over(rebuild_over);
    world.count_exactly();
    fill(&mut world, camera.position);
    let at_rest = drawn_in_all(&world);
    let (ahead, _) = tangents(camera.horizon_up);
    let step = 50.0 * brick_store::VOXELS_PER_METRE / 60.0;
    let velocity: [f64; 3] = std::array::from_fn(|a| ahead[a] * step * 60.0);
    let mut at = camera.position;
    let (mut settled, mut peaks) = (Vec::new(), Vec::new());
    for _ in 0..cycles {
        let mut peak = 0;
        for _ in 0..frames {
            at = over_the_ground(
                &world.store(),
                std::array::from_fn(|a| at[a] + ahead[a] * step),
            );
            world.recentre_moving(at, velocity).unwrap();
            peak = peak.max(drawn_in_all(&world));
            pace(&world, FRAME);
        }
        let mut patience = Patience::new(Duration::from_secs(300));
        loop {
            world.recentre_moving(at, [0.0; 3]).unwrap();
            peak = peak.max(drawn_in_all(&world));
            pace(&world, FRAME);
            if idle(&world)
                && !world.reband_pending()
                && !world.stats().throttled
                && world.lag(at) < 1.0
                && world
                    .stats()
                    .bands
                    .is_some_and(|bands| bands.scale() == 1.0)
            {
                break;
            }
            patience.wait(&world, || {
                format!(
                    "does not settle: lag {:.0}, {} to reband",
                    world.lag(at),
                    world.rebanding()
                )
            });
        }
        settled.push(drawn_in_all(&world));
        peaks.push(peak);
    }
    let rebuilds = world.stats().work.release_rebuilds;
    (at_rest, settled, peaks, rebuilds)
}

/// Stop-and-go flights do not stack the scene (#168, C3): what a flight leaves is not held by a
/// relook that has not reached it, and the release that would list more than the limit makes the
/// scene again, so after each stop the scene is what a camera at rest has, and the most it drew in
/// a cycle is no more than the first cycle's, which is at the rest set plus one band's worth.
#[test]
fn repeated_stop_and_go_flights_do_not_stack_the_scene_above_the_rest_set_plus_one_band() {
    for (name, over) in [("relook", usize::MAX), ("rebuild", 0)] {
        let (at_rest, settled, peaks, rebuilds) = stop_and_go(3, 240, over);
        eprintln!(
            "{name}: at rest {at_rest}, settled {settled:?}, peaks {peaks:?}, {rebuilds} rebuilds"
        );
        assert_eq!(rebuilds > 0, over == 0, "{name}: {rebuilds} rebuilds");
        for (cycle, &drawn) in settled.iter().enumerate() {
            assert!(
                drawn <= at_rest + at_rest / 10,
                "{name}: {drawn} drawn after stop {cycle}, {at_rest} at rest"
            );
        }
        // One band: the most the first cycle drew over what is at rest. The others are no more
        // than it (with a little for where the camera is).
        let band = peaks[0].saturating_sub(at_rest);
        for (cycle, &peak) in peaks.iter().enumerate().skip(1) {
            assert!(
                peak <= at_rest + band + at_rest / 20,
                "{name}: cycle {cycle} drew {peak}, {at_rest} at rest and a band of {band}"
            );
        }
    }
}

/// The pyramid of the stores of the Guard's tests (#220): 14 levels, the top being level 13, a
/// brick of which is 3.3 km across. The Guard is the levels `GUARD_FIRST` to it, in cells of that
/// size, of which the test Planet (40 km in radius) has some ten thousand, as the real Planet has
/// several hundred of the 52 km cells of its top, level 17 (a pyramid of 18 levels has four here).
const GUARD_LEVELS: usize = 14;
/// The ball that a flying camera is held to in these tests (#220): 8 km, where the game's is 2 km,
/// since the test Planet is an eighth of the radius and its horizon from 2 km is that much shorter
/// than the game's 36 km: a ball a fifth of the Planet's radius, as the game's is a sixteenth of
/// the 320 km, is the one whose edge sees cells that the Spawn does not.
const GUARD_REACH: f64 = 8000.0 * VOXELS_PER_METRE;
/// One voxel of the Guard's finest level, as the game has it ([`crate::loader::GUARD_MARGIN`]).
const GUARD_MARGIN: f64 = (1u64 << GUARD_FIRST) as f64;

/// A world right after the spawn whose Guard is held in part (#220): the cells `now` are held,
/// the cells `later` are asked of a stepped loader, as the game's `load` does them, and the world
/// holds a flying camera to the ball of `GUARD_REACH` around the Spawn until they are in.
fn guard_in_part(now: &[BrickCoord], later: &[BrickCoord]) -> (World, Camera) {
    let (world, camera, _) = guard_in_part_served(now, later);
    (world, camera)
}

/// [`guard_in_part`], with the server's end.
fn guard_in_part_served(now: &[BrickCoord], later: &[BrickCoord]) -> (World, Camera, ServerEnd) {
    let mut store = planet().crust_around(ground(), RING, GUARD_LEVELS - 1);
    crate::loader::hold_guard_cells(&mut store, planet(), GUARD_FIRST, now, later);
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let source = store.source().unwrap();
    let mut loader = Loader::stepped(source, camera.position, bands());
    loader.request_guard(GUARD_FIRST, GUARD_LEVELS - 1, later.iter().copied());
    let (client, server) = loopback();
    let world = World::new(scene, Predictor::new(store), client)
        .with_stepped_loader(loader)
        .with_guard_hold(camera.position, GUARD_REACH);
    world.worker().speed_scale(false);
    (world, camera, server)
}

/// Where a camera held to the Guard's ball may be, above the ground, to the edge of it: the Spawn,
/// the point of the ball's radius over it, the four along the Planet's tangents, and the four
/// between those and the one over it. (Under the ground a camera sees through the crust to the far
/// side of the hollow Planet, which is not a view that the Spawn has: see
/// [`crate::world::World::hold_to_guard`].)
fn points_in_the_ball(camera: &Camera) -> Vec<[f64; 3]> {
    let (ahead, right) = tangents(camera.horizon_up);
    let mut points = vec![camera.position];
    let mut push = |direction: [f64; 3]| {
        points.push(std::array::from_fn(|a| {
            camera.position[a] + direction[a] * GUARD_REACH
        }));
    };
    push(camera.horizon_up);
    for axis in [ahead, right] {
        for sign in [1.0, -1.0] {
            let along: [f64; 3] = std::array::from_fn(|a| axis[a] * sign);
            push(along);
            let half = std::f64::consts::FRAC_1_SQRT_2;
            push(std::array::from_fn(|a| {
                (along[a] + camera.horizon_up[a]) * half
            }));
        }
    }
    points
}

/// The rays from `points` all round (48 ways) that meet something in `scene`, as the tracer takes
/// them: from each point 30 and 10 degrees under its level, and at the angles round the horizon of
/// the sea (a sphere of radius `sea`), from 3 degrees under it to 3 over, which is where what the
/// Guard shows is, at the far edge of the horizon cap (a ray over the horizon meets only the
/// ground that rises over it).
fn rays_that_meet(scene: &Scene, points: &[[f64; 3]], sea: f64) -> Vec<Ray> {
    let mut rays = Vec::new();
    for &at in points {
        let (cell, origin) = camera::split(at);
        let radius = at.iter().map(|c| c * c).sum::<f64>().sqrt();
        let up: [f64; 3] = at.map(|c| c / radius);
        let (ahead, right) = tangents(up);
        let dip = (sea / radius).min(1.0).acos().to_degrees();
        let mut under = vec![30.0, 10.0];
        under.extend(
            [3.0, 1.0, 0.3, 0.1, 0.05, 0.0, -0.05, -0.1, -0.3, -1.0, -3.0].map(|e| dip + e),
        );
        for turn in 0..48 {
            let angle = f64::from(turn) * std::f64::consts::TAU / 48.0;
            let along: [f64; 3] =
                std::array::from_fn(|a| angle.cos() * ahead[a] + angle.sin() * right[a]);
            for &degrees in &under {
                let down = degrees.to_radians();
                let dir: [f32; 3] =
                    std::array::from_fn(|a| (down.cos() * along[a] - down.sin() * up[a]) as f32);
                let ray = Ray { cell, origin, dir };
                if trace(scene, &ray).is_some() {
                    rays.push(ray);
                }
            }
        }
    }
    rays
}

/// The rays from `points` to the middle of each brick of the Guard's finest level under the first
/// `cells` of `cells` (the nearest of the cells that are made later) that meet something in `scene`
/// at or past that brick: a brick that can be seen from the ball, as the tracer sees it, which a
/// scene that is without its cell does not show.
fn rays_at_the_bricks_of(scene: &Scene, points: &[[f64; 3]], cells: &[BrickCoord]) -> Vec<Ray> {
    let edge = f64::from(8u32 << GUARD_FIRST);
    let mut rays = Vec::new();
    for &cell in cells {
        let bricks = planet().guard_cell(GUARD_FIRST..=GUARD_LEVELS - 1, GUARD_LEVELS - 1, cell);
        for (level, coord, _, _) in bricks {
            if level != GUARD_FIRST {
                continue;
            }
            let centre: [f64; 3] = coord.0.map(|c| (f64::from(c) + 0.5) * edge);
            for &at in points {
                let to: [f64; 3] = std::array::from_fn(|a| centre[a] - at[a]);
                let away = to.iter().map(|c| c * c).sum::<f64>().sqrt();
                let (cell, origin) = camera::split(at);
                let dir: [f32; 3] = to.map(|c| (c / away) as f32);
                let ray = Ray { cell, origin, dir };
                if trace(scene, &ray).is_some_and(|hit| f64::from(hit.t) >= away - edge) {
                    rays.push(ray);
                }
            }
        }
    }
    rays
}

/// The indices of those of `rays` (that meet something in the scene that has every cell of the
/// Guard) that meet nothing in `scene`: sky where there is ground.
fn rays_that_see_sky(scene: &Scene, rays: &[Ray]) -> Vec<usize> {
    rays.iter()
        .enumerate()
        .filter(|(_, ray)| {
            trace(
                scene,
                &Ray {
                    cell: ray.cell,
                    origin: ray.origin,
                    dir: ray.dir,
                },
            )
            .is_none()
        })
        .map(|(i, _)| i)
        .collect()
}

/// The Guard built in the background (#220): the window opens with the cells that a camera within
/// 2 km of the Spawn could see and the ring, and the rest come in a few at a time. At every frame
/// from the first, nothing is sky that the whole Guard would show a camera in the ball, nothing is
/// a hole, and no cell that comes late makes the scene again; at the end the Guard is whole.
/// Without the visible cells held the same rays do see sky, so the test would notice.
#[test]
fn nothing_seen_from_the_spawn_is_sky_at_any_frame_while_the_rest_of_the_guard_is_made() {
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let (now, later) = crate::loader::plan_guard(
        planet(),
        GUARD_LEVELS,
        camera.position,
        GUARD_REACH,
        GUARD_MARGIN,
    );
    assert!(
        now.len() > 100 && later.len() > now.len(),
        "the test Planet's Guard is more later than now: {} now, {} later",
        now.len(),
        later.len()
    );
    let points = points_in_the_ball(&camera);
    // What the whole Guard shows, from the ball, once the ring is filled: the scene that the one
    // that is made in the background comes to.
    let all: Vec<BrickCoord> = now.iter().chain(&later).copied().collect();
    let (mut whole, _) = guard_in_part(&all, &[]);
    fill(&mut whole, camera.position);
    let mut rays = rays_that_meet(whole.scene(), &points, planet().sea_radius());
    let at_bricks = rays_at_the_bricks_of(whole.scene(), &points, &later[..later.len().min(2000)]);
    eprintln!(
        "{} rays all round, {} at the bricks of the later cells",
        rays.len(),
        at_bricks.len()
    );
    rays.extend(at_bricks);
    assert!(rays.len() > 1000, "{} rays meet something", rays.len());

    // The control: with none of the visible cells held, the rays see sky.
    let (empty, _) = guard_in_part(&[], &now);
    let missed = rays_that_see_sky(empty.scene(), &rays).len();
    eprintln!(
        "control: {missed} of {} rays see sky with no cell held",
        rays.len()
    );
    assert!(
        missed > 0,
        "the rays are not able to see the cells being held"
    );

    let (mut world, camera) = guard_in_part(&now, &later);
    world.measure_scene_thread();
    assert!(!world.guard_complete(), "the later cells are not made yet");
    // At control, before the loader has made a cell of the rest (a frame's step makes up to 256,
    // the nearest first, which are the ones that a ball too narrow would have left out): the rays
    // from the ball's edge see no sky and the scene has no hole.
    assert_eq!(world.loader().unwrap().guard_pending, later.len());
    // 3 of 5 273 rays see sky at control on the ground of generator 9 (#290; none did on
    // generator 8's): two from the Spawn that meet ground 110 and 147 m away, and one from the
    // ball's edge that meets ground 7.9 km away. The cells they meet are all held (they are in
    // `now`), so the Guard's selection is not what misses them; they meet what the filled scene
    // has and the Guard's coarse voxels (410 m) alone do not. No more than 4 (the 3 and a
    // quarter) may see sky at control, and later no ray that did not at control: a cell that the
    // Guard needs and does not hold would show as a ray more.
    let at_control = rays_that_see_sky(world.scene(), &rays);
    assert!(
        at_control.len() <= 4,
        "at control: {} of {} rays from the ball see sky",
        at_control.len(),
        rays.len()
    );
    assert_eq!(
        world.scene().look_for_holes(&world.store()),
        0,
        "at control: a hole"
    );
    let looks = world.stats().work.hole_scans;
    let mut patience = Patience::new(Duration::from_secs(60));
    let mut frames = 0;
    let mut left = later.len();
    loop {
        let updates = stream(&mut world, camera.position);
        assert!(
            !updates.iter().any(|u| matches!(u, SceneUpdate::Rebuilt)),
            "frame {frames}: a cell that came late made the scene again"
        );
        assert_eq!(world.stats().holes, 0, "frame {frames}: a hole");
        // Every frame: a look at every split brick, and the rays.
        let pending = world.loader().unwrap().guard_pending;
        {
            world.look_now(true).unwrap();
            assert_eq!(world.stats().work.holes_found, 0, "frame {frames}: holes");
            let sky = rays_that_see_sky(world.scene(), &rays);
            assert!(
                sky.iter().all(|i| at_control.contains(i)),
                "frame {frames}: {} of {} rays from the ball see sky, {sky:?} ({pending} cells of \
                 the Guard are not made)",
                sky.len(),
                rays.len()
            );
        }
        // A flying camera is held to the ball while the Guard is not whole, and free after.
        let far: [f64; 3] =
            std::array::from_fn(|a| camera.position[a] + camera.horizon_up[a] * 10.0 * GUARD_REACH);
        let held = world.hold_to_guard(far);
        if world.guard_complete() {
            assert_eq!(held, far, "frame {frames}: held with the Guard whole");
        } else {
            let from: f64 = (0..3)
                .map(|a| (held[a] - camera.position[a]).powi(2))
                .sum::<f64>()
                .sqrt();
            assert!(
                (from - GUARD_REACH).abs() < 1.0,
                "frame {frames}: held {from} from the Spawn"
            );
        }
        assert!(pending <= left, "cells are only taken in");
        left = pending;
        frames += 1;
        if world.guard_complete() && pending == 0 {
            break;
        }
        patience.wait(&world, || "the Guard is not made".into());
    }
    assert!(
        frames > 5,
        "the Guard comes over frames, not at once: {frames}"
    );
    assert!(
        world.stats().work.hole_scans > looks,
        "no look for holes was made"
    );
    eprintln!("the Guard came in {frames} frames");
    // The ring fills as it does with the Guard held whole, and then the two are the same to the
    // rays.
    fill(&mut world, camera.position);
    assert_eq!(
        rays_that_see_sky(world.scene(), &rays),
        Vec::<usize>::new(),
        "after the fill"
    );
    assert_eq!(world.waiting(), whole.waiting());
    // The Guard is whole: every brick of it is held.
    let store = world.store();
    assert_eq!(store.guard_pending(), 0);
    for (level, coord, _, _) in planet().guard(GUARD_FIRST..=GUARD_LEVELS - 1) {
        assert!(store.holds(level, coord), "level {level} {coord:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// The bed within reach (#367, ADR 0014): what is made and drawn beside water at each tier.

/// Where a world beside water stands: over a lake, a river or the sea's shelf of the test map.
#[derive(Clone, Copy, Debug)]
enum Place {
    Lake,
    River,
    Sea,
}

/// The test Planet with the bed drawn `metres` under its water (2 m at the floor, 8 m at the
/// ceiling), and a point on the ground (on the surface, for the sea) at `place` of its map.
fn water_planet(place: Place, metres: f64) -> (Planet, [f64; 3]) {
    use planet_gen::world_map::{NO_LAKE, NO_RECEIVER};
    let planet = planet().clone().with_water_reach(metres);
    let map = planet.map();
    let (face, i, j) = (0..6)
        .flat_map(|f| (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j))))
        .find(|&(f, i, j)| {
            let t = map.texel(f, i, j);
            match place {
                // A lake whose bed is 8 m or more under the water (32 units of 25 cm): at 2 m the
                // floor's reach stops short of it and at 8 m the ceiling's does not, so the two
                // sets differ.
                Place::Lake => {
                    t.lake != NO_LAKE
                        && t.elevation >= 0
                        && i32::from(t.lake) - i32::from(t.elevation) >= 32
                }
                Place::River => t.drainage >= 112 && t.receiver != NO_RECEIVER && t.elevation >= 0,
                Place::Sea => (-60..-6).contains(&t.elevation),
            }
        })
        .unwrap_or_else(|| panic!("the test map has {place:?}"));
    let d = map.texel_direction(face, i, j);
    let radius = planet.sea_radius()
        + match place {
            Place::Sea => 0.0,
            _ => planet.ground_height(d),
        };
    (planet, d.map(|c| c * radius))
}

/// What the scene draws, as a number: for each level the regions that hold a drawn brick, by
/// their coordinate, with the mask of which (the slot a region took is the order it arrived in, so
/// it is not in it).
fn drawn_hash(scene: &Scene) -> u64 {
    let mut regions = Vec::new();
    for (level, l) in scene.levels.iter().enumerate() {
        for slot in l.table_base..=l.table_base + l.table_mask {
            let entry = &scene.table[slot as usize * 4..][..4];
            if entry[3] != 0 {
                let record = &scene.regions[(entry[3] as usize - 1) * REGION_WORDS..][..16];
                regions.push((level, [entry[0], entry[1], entry[2]], record.to_vec()));
            }
        }
    }
    regions.sort();
    // FNV-1a.
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    let mut mix = |word: u32| {
        for byte in word.to_le_bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (level, key, record) in regions {
        mix(level as u32);
        key.into_iter().chain(record).for_each(&mut mix);
    }
    hash
}

/// Every brick the scene draws, by level, region and bit, with the words the GPU reads of it (the
/// Material alone for a brick that is one throughout), wherever the scene put them.
fn drawn_bricks(scene: &Scene) -> BTreeMap<(usize, [u32; 3], usize), Vec<u32>> {
    let mut bricks = BTreeMap::new();
    for (level, l) in scene.levels.iter().enumerate() {
        for slot in l.table_base..=l.table_base + l.table_mask {
            let entry = &scene.table[slot as usize * 4..][..4];
            if entry[3] == 0 {
                continue;
            }
            let record = &scene.regions[(entry[3] as usize - 1) * REGION_WORDS..][..REGION_WORDS];
            let (mask, first_ref) = (&record[..16], record[16]);
            let set = (0..512).filter(|bit| mask[bit / 32] >> (bit % 32) & 1 != 0);
            for (rank, bit) in set.enumerate() {
                let words = if first_ref & SOLID_FLAG != 0 {
                    vec![first_ref]
                } else {
                    let brick = scene.brick_refs[first_ref as usize + rank];
                    match brick & SOLID_FLAG {
                        0 => scene.brick_words(brick).to_vec(),
                        _ => vec![brick],
                    }
                };
                bricks.insert((level, [entry[0], entry[1], entry[2]], bit), words);
            }
        }
    }
    bricks
}

/// Asserts that two scenes draw the same bricks with the same words.
fn assert_same_bricks(got: &Scene, want: &Scene) {
    let (got, want) = (drawn_bricks(got), drawn_bricks(want));
    assert!(want.len() > 1000, "{}", want.len());
    let missing = want.keys().filter(|key| !got.contains_key(key)).count();
    let extra = got.keys().filter(|key| !want.contains_key(key)).count();
    let other = want
        .iter()
        .filter(|(key, words)| got.get(key).is_some_and(|got| got != *words))
        .count();
    assert_eq!((missing, extra, other), (0, 0, 0), "missing, extra, other");
}

/// The point on the ground inside the brick `key` asks for the children of, if the ground there
/// passes through it.
fn ground_in((level, coord): (usize, BrickCoord)) -> Option<VoxelCoord> {
    let edge = f64::from(8u32 << level);
    let middle = coord.0.map(|c| (f64::from(c) + 0.5) * edge);
    let surface = surface_towards(middle, -5.0);
    let voxel = VoxelCoord(surface.map(|c| c.floor() as i32));
    (voxel.brick().0.map(|c| c >> level) == coord.0).then_some(voxel)
}

/// A loading region is held while an Edit is made in a brick of it (#577): what is drawn and held
/// is what a world that never held it has.
#[test]
fn an_edit_while_a_loading_region_is_held_ends_as_if_it_had_not_been_held() {
    let (mut world, server, camera) = spawned_world(Run::Stepped);
    world.worker().hold_regions(Duration::MAX);
    let mut frames = 0;
    let (key, centre) = loop {
        assert!(frames < 200, "no region with ground in it was held");
        stream(&mut world, camera.position);
        pace(&world, FRAME);
        frames += 1;
        let held = world.worker().held_bricks();
        let found = held
            .into_iter()
            .filter_map(|key| Some((key, ground_in(key)?)))
            .min_by_key(|(key, _)| *key);
        if let Some(found) = found {
            break found;
        }
    };
    let (mut never, never_server, _) = spawned_world(Run::Stepped);
    never.worker().hold_regions(Duration::ZERO);
    for _ in 0..frames {
        stream(&mut never, camera.position);
        pace(&never, FRAME);
    }
    assert!(never.worker().held_bricks().is_empty());

    world.pause_loading(true);
    let op = EditOp::dig_sphere(centre, 20);
    let changed = remote_edit(&mut world, &server, op);
    assert!(!changed.is_empty(), "there is ground to dig");
    for _ in 0..50 {
        stream(&mut world, camera.position);
    }
    assert!(
        world.worker().held_bricks().contains(&key),
        "it is still held after the Edit"
    );
    world.pause_loading(false);
    assert_eq!(remote_edit(&mut never, &never_server, op), changed);
    fill(&mut world, camera.position);
    fill(&mut never, camera.position);

    assert!(world.worker().held_bricks().is_empty());
    let (got, want) = (
        over(&world.store(), &changed),
        over(&never.store(), &changed),
    );
    assert_eq!(first_difference(&got, &want), None, "the store");
    assert_same_bricks(world.scene(), never.scene());
}

/// The camera jumps 2 km while loading regions are held, and back (#577): what is drawn is what a
/// world that never held them draws, and nothing is left held.
#[test]
fn a_camera_jump_while_loading_regions_are_held_ends_as_if_they_had_not_been_held() {
    let (mut world, _server, camera) = spawned_world(Run::Stepped);
    let (mut never, _never_server, _) = spawned_world(Run::Stepped);
    world.worker().hold_regions(Duration::MAX);
    never.worker().hold_regions(Duration::ZERO);
    let mut frames = 0;
    while world.worker().held_bricks().is_empty() {
        assert!(frames < 200, "no region was held");
        for world in [&mut world, &mut never] {
            stream(world, camera.position);
            pace(world, FRAME);
        }
        frames += 1;
    }

    let (ahead, _) = tangents(camera.horizon_up);
    let away = std::array::from_fn(|a| camera.position[a] + 2000.0 * VOXELS_PER_METRE * ahead[a]);
    let there = surface_towards(away, 40.0);
    for position in [there, camera.position] {
        for world in [&mut world, &mut never] {
            world.recentre(position).unwrap();
            fill(world, position);
        }
        assert!(world.worker().held_bricks().is_empty());
        assert_same_bricks(world.scene(), never.scene());
    }
}

/// What a world at `place` draws and holds once the loader has made the resident set complete (as
/// `run` runs it): the drawn hash, the bricks drawn at each level and the bricks the store holds
/// at level 0.
fn beside_water(place: Place, metres: f64, run: Run) -> (u64, Vec<usize>, usize) {
    let (planet, ground) = water_planet(place, metres);
    let mut store = planet.crust_around(ground, RING, LEVELS - 1);
    hold_guard(&mut store, &planet, GUARD_FIRST);
    let camera = crate::spawn_camera(ground, spawn_facing());
    let scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let (mut world, _server) = streamed(store, scene, camera.position, run);
    fill(&mut world, camera.position);
    let drawn = (0..LEVELS).map(|level| world.level_bricks(level)).collect();
    let held = world.store().level(0).map_or(0, |l| l.len());
    (drawn_hash(world.scene()), drawn, held)
}

/// What is drawn at `place` is a function of the tier alone: at each tier it is the same set on a
/// machine of 1, 4 and all of the threads (the selection, the ring and the Guard all read the
/// machine's: [`machine::with_cores`]), and the ceiling draws no fewer than the floor. The one
/// committed counts hash is checked in `bench::stream`.
fn the_drawn_set_at(place: Place) {
    let mut totals = Vec::new();
    for metres in [2.0, 8.0] {
        let mut first = None;
        for cores in machine::thread_counts([1, 4, machine::threads()]) {
            let run = machine::with_cores(cores, || beside_water(place, metres, Run::Stepped));
            let first = first.get_or_insert_with(|| run.clone());
            assert_eq!(&run, first, "{place:?} {metres} m, {cores} threads");
        }
        let (_, drawn, _) = first.unwrap();
        totals.push(drawn.iter().sum::<usize>());
    }
    assert!(totals[0] <= totals[1], "{place:?}: {totals:?}");
}

#[test]
fn beside_a_lake_the_drawn_set_is_the_same_at_1_4_and_all_threads_at_each_tier() {
    the_drawn_set_at(Place::Lake);
}

#[test]
fn beside_a_river_the_drawn_set_is_the_same_at_1_4_and_all_threads_at_each_tier() {
    the_drawn_set_at(Place::River);
}

#[test]
fn beside_the_sea_the_drawn_set_is_the_same_at_1_4_and_all_threads_at_each_tier() {
    the_drawn_set_at(Place::Sea);
}

/// The reach draws the bed: beside a lake the ceiling draws more than no reach.
#[test]
fn beside_a_lake_the_reach_draws_more_and_the_ceiling_more_than_the_floor() {
    let drawn = |metres| {
        beside_water(Place::Lake, metres, Run::Stepped)
            .1
            .iter()
            .sum::<usize>()
    };
    let (none, floor, ceiling) = (drawn(0.0), drawn(2.0), drawn(8.0));
    assert!(
        none <= floor && floor <= ceiling,
        "{none} {floor} {ceiling}"
    );
    assert!(ceiling > none, "{none} {floor} {ceiling}");
}

/// The loader's workers, 1, 4 and all of the machine's, make what the stepped loader makes, and the
/// selection draws the same set from it, at each tier: the drawn set does not depend on how many
/// threads made the bricks or in what order they arrived.
#[test]
fn beside_a_lake_the_drawn_set_is_the_same_at_1_4_and_all_loader_workers_at_each_tier() {
    let _alone = machine_to_itself();
    for metres in [2.0, 8.0] {
        let stepped = beside_water(Place::Lake, metres, Run::Stepped);
        for workers in machine::thread_counts([1, 4, machine::threads()]) {
            assert_eq!(
                beside_water(Place::Lake, metres, Run::Threads(workers)),
                stepped,
                "{metres} m, {workers} workers"
            );
        }
    }
}

/// A dig by another client, as the server tells of it: in the Journal's order (#62). Returns the
/// bricks it changed.
fn remote_edit(world: &mut World, server: &ServerEnd, op: EditOp) -> Vec<BrickCoord> {
    world.take_edited();
    server
        .send(ServerMessage::Applied {
            global_seq: 1,
            op,
            ack: None,
        })
        .unwrap();
    world.poll().unwrap();
    world.sync().unwrap();
    world.take_edited()
}

/// Every brick over `changed`, at every level of the pyramid, as `store` reads it.
fn over(
    store: &BrickStore,
    changed: &[BrickCoord],
) -> Vec<(usize, BrickCoord, brick_store::Brick)> {
    let mut out = Vec::new();
    let mut coords: Vec<BrickCoord> = changed.to_vec();
    for level in 0..store.level_count() {
        coords.sort_unstable();
        coords.dedup();
        for &coord in &coords {
            out.push((level, coord, store.brick_at(level, coord).into_owned()));
        }
        coords = coords.iter().map(|c| c.parent()).collect();
    }
    out
}

type Over = Vec<(usize, BrickCoord, brick_store::Brick)>;

/// With loading paused and arrivals waiting: makes `op`, lets the scene thread remake the coarse
/// levels over it, and then lets the arrivals land. Returns the bricks over the Edit at every
/// level before and after they landed.
fn edit_then_land(
    world: &mut World,
    server: &ServerEnd,
    camera: [f64; 3],
    op: EditOp,
) -> (Over, Over) {
    let changed = remote_edit(world, server, op);
    assert!(!changed.is_empty(), "there is ground to dig");
    let arrived = world.stats().work.arrived_bricks;
    for _ in 0..50 {
        stream(world, camera);
    }
    assert!(world.loading_paused());
    assert_eq!(
        world.stats().work.arrived_bricks,
        arrived,
        "nothing lands before the coarse levels are remade"
    );
    let before = over(&world.store(), &changed);
    world.pause_loading(false);
    fill(world, camera);
    (before, over(&world.store(), &changed))
}

/// The first level (and brick) at which `got` is not `want`.
fn first_difference(
    got: &[(usize, BrickCoord, brick_store::Brick)],
    want: &[(usize, BrickCoord, brick_store::Brick)],
) -> Option<(usize, BrickCoord)> {
    assert_eq!(got.len(), want.len());
    got.iter()
        .zip(want)
        .find(|(a, b)| a != b)
        .map(|(a, _)| (a.0, a.1))
}

#[test]
fn an_arrival_generated_before_an_edit_and_landing_after_it_loses_to_it_at_every_level() {
    let (mut world, server, camera) = spawned_world(Run::Stepped);
    fill(&mut world, camera.position);
    // Ground 100 m from the Spawn, where only the arrivals bring level 0.
    let (ahead, _) = tangents(camera.horizon_up);
    let away: [f64; 3] =
        std::array::from_fn(|a| camera.position[a] + 100.0 * VOXELS_PER_METRE * ahead[a]);
    let moved = surface_towards(away, 30.0);
    let centre = VoxelCoord(surface_towards(away, -10.0).map(|c| c.floor() as i32));
    let unit = centre.brick().parent();
    world.recentre(moved).unwrap();
    world.pause_loading(true);
    let_the_workers_run_ahead(&mut world, moved);
    assert!(
        !world.store().children_resident(1, unit),
        "not yet taken in"
    );
    let stale = world.stats().work.stale_arrivals;
    // A dig of 1 m, which turns whole bricks to air.
    let (before, after) =
        edit_then_land(&mut world, &server, moved, EditOp::dig_sphere(centre, 20));
    assert!(
        world.stats().work.stale_arrivals > stale,
        "an arrival from before the dig is turned down"
    );
    assert!(
        world.store().children_resident(1, unit),
        "the arrivals landed"
    );
    assert!(
        before.iter().any(|(level, _, b)| *level == 0 && b.is_air()),
        "the dig turns a whole brick to air"
    );
    assert_eq!(first_difference(&after, &before), None);
}

/// The point of the ground, `up` Voxels over it, on the Planet's radius through `towards`.
fn surface_towards(towards: [f64; 3], up: f64) -> [f64; 3] {
    let length = towards.iter().map(|c| c * c).sum::<f64>().sqrt();
    let direction = towards.map(|c| c / length);
    let radius = planet().sea_radius() + planet().ground_height(towards) + up;
    direction.map(|d| d * radius)
}

/// A cell of the Guard that is made after the first frame (#220), generated before an Edit in it
/// (another client's, or one that a Save holds) and landing after it.
#[test]
fn a_guard_cell_generated_before_an_edit_and_landing_after_it_loses_to_it_at_every_level() {
    let top = GUARD_LEVELS - 1;
    let spawn = crate::spawn_camera(ground(), spawn_facing()).position;
    let (now, later) =
        crate::loader::plan_guard(planet(), GUARD_LEVELS, spawn, GUARD_REACH, GUARD_MARGIN);
    let edge = f64::from(8u32 << top);
    // The nearest of the cells made later that the ground passes through.
    let (cell, surface) = later
        .iter()
        .find_map(|&cell| {
            let surface = surface_towards(cell.0.map(|c| (f64::from(c) + 0.5) * edge), -20.0);
            let holds = VoxelCoord(surface.map(|c| c.floor() as i32)).brick().0;
            (BrickCoord(holds.map(|c| c >> top)) == cell).then_some((cell, surface))
        })
        .expect("a later cell with ground in it");
    let centre = VoxelCoord(surface.map(|c| c.floor() as i32));

    let (mut world, camera, server) = guard_in_part_served(&now, &later);
    world.pause_loading(true);
    for _ in 0..4 {
        stream(&mut world, camera.position);
    }
    assert!(
        world.loader().unwrap().ahead > 0,
        "cells wait to be taken in"
    );
    assert!(world.store().is_guard_cell_pending(cell));
    let (before, after) = edit_then_land(
        &mut world,
        &server,
        camera.position,
        EditOp::dig_sphere(centre, 20),
    );
    assert!(world.guard_complete());
    assert_eq!(first_difference(&after, &before), None);
}

/// Edits that are waiting together for their coarse levels get them in one pass (#144), and the
/// levels read as they do when each Edit has its own.
#[test]
fn the_edits_of_one_frame_remake_the_coarse_levels_once() {
    let run = |together: bool| {
        let (mut world, _server, camera) = spawned_world(Run::Stepped);
        fill(&mut world, camera.position);
        let aim = up_close(&mut world, &camera);
        let (_, right) = tangents(aim.horizon_up);
        let passes = world.stats().work.coarse_passes;
        world.take_edited();
        // Long enough for the clicks below to wait together.
        if together {
            world.worker().stall(Duration::from_millis(500));
        }
        // Four clicks 3 m apart, so that none of them changes where another one lands.
        for click in 0..4 {
            let at = Camera {
                position: std::array::from_fn(|a| {
                    aim.position[a] + f64::from(click) * 3.0 * VOXELS_PER_METRE * right[a]
                }),
                ..aim
            };
            world.edit(&at, &crate::tool::Tool::default()).unwrap();
            if !together {
                world.sync().unwrap();
            }
        }
        world.sync().unwrap();
        assert_eq!(world.edits_made(), 4);
        let changed = world.take_edited();
        let passes = world.stats().work.coarse_passes - passes;
        (passes, over(&world.store(), &changed))
    };
    let (one, together) = run(true);
    let (four, apart) = run(false);
    assert_eq!((one, four), (1, 4));
    assert_eq!(first_difference(&together, &apart), None);
}

/// Receives all that `loader` has been asked for and holds it in `store`, as the scene thread does.
/// Returns the bricks whose children came, in the order they came in.
fn receive_all(
    loader: &mut Loader,
    camera: [f64; 3],
    store: &mut BrickStore,
    scene: &mut Scene,
) -> Vec<intake::Key> {
    let began = Instant::now();
    let mut finished = Vec::new();
    while loader.pending() > 0 {
        // Hands the workers what was asked for, if they were busy the last time.
        loader.sync(camera, bands());
        for arrival in loader.receive(usize::MAX) {
            match arrival {
                Arrival::Children {
                    key,
                    bricks,
                    water,
                    plants,
                    answers,
                } => {
                    store.hold_ground_children_with_water(key.0, key.1, bricks, &water, &plants);
                    store.set_children_answers(key.0, key.1, answers);
                    finished.push(key);
                }
                Arrival::Dropped(key) => scene.unwant(key),
                Arrival::Plant { .. } | Arrival::Guard { .. } => unreachable!("not asked for"),
                Arrival::Stale(_) => unreachable!("no Edit is made"),
            }
        }
        assert!(began.elapsed() < Duration::from_secs(180), "nothing comes");
        std::thread::sleep(Duration::from_millis(1));
    }
    finished
}

/// Takes `finished` into `scene`, 64 bricks at a step.
fn arrive_all(scene: &mut Scene, store: &BrickStore, finished: &[intake::Key]) {
    for batch in finished.chunks(64) {
        scene.arrive(store, batch).unwrap();
    }
}

/// The scene right after the spawn once a loader of `workers` threads has made all the selection
/// asks for, a round of asking at a time: taken in by region, or in the order it came.
fn spawn_taken_in(workers: usize, by_region: bool, region_jobs: bool) -> Scene {
    let mut store = spawned_store();
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let mut scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let mut loader = Loader::new(store.source().unwrap(), camera.position, bands(), workers);
    loader.set_region_jobs(region_jobs);
    loop {
        let wanted = scene.take_wanted();
        if wanted.is_empty() {
            return scene;
        }
        loader.request(&store, wanted, camera.position);
        let mut finished = receive_all(&mut loader, camera.position, &mut store, &mut scene);
        if by_region {
            let mut intake = Intake::default();
            let now = Instant::now();
            for brick in finished.drain(..) {
                intake.push(brick, now);
            }
            while !intake.is_empty() {
                intake.take(
                    100,
                    0,
                    |_| Duration::ZERO,
                    |_| false,
                    |key| {
                        let urgency = loader.urgency(key, camera.position, Instant::now());
                        let near = urgency.near();
                        (urgency, near)
                    },
                    &mut finished,
                );
            }
        }
        arrive_all(&mut scene, &store, &finished);
    }
}

/// The region step (#577) draws the bricks that arrival order draws, and packs the same words
/// whatever the number of the loader's threads and so whatever order the bricks came in.
#[test]
fn taken_in_by_region_the_buffers_are_the_same_at_1_4_and_all_loader_workers() {
    let _alone = machine_to_itself();
    let first = spawn_taken_in(1, true, false);
    assert_eq!(
        drawn_hash(&first),
        drawn_hash(&spawn_taken_in(1, false, false))
    );
    // With region jobs (#768) on, the same buffers as with it off.
    for (workers, region_jobs) in [1, 4, machine::threads()]
        .into_iter()
        .flat_map(|workers| [(workers, false), (workers, true)])
        .skip(1)
    {
        let scene = spawn_taken_in(workers, true, region_jobs);
        assert!(
            scene.table == first.table,
            "{workers} workers, region jobs {region_jobs}: the table"
        );
        assert!(
            scene.regions == first.regions,
            "{workers} workers, region jobs {region_jobs}: the regions"
        );
        assert!(
            scene.brick_refs == first.brick_refs,
            "{workers} workers, region jobs {region_jobs}: the references"
        );
        assert!(
            scene.bricks == first.bricks,
            "{workers} workers, region jobs {region_jobs}: the bricks"
        );
    }
}

/// With the loader part way through what was asked for, what is near is taken in at once and what
/// has its whole region, and the rest after [`intake::HOLD`].
#[test]
fn a_region_that_fills_slowly_does_not_hold_back_the_near_ground() {
    let store = spawned_store();
    let camera = crate::spawn_camera(ground(), spawn_facing());
    let mut scene = Scene::rings(&store, camera.position, bands(), bound()).unwrap();
    let mut loader = Loader::stepped(store.source().unwrap(), camera.position, bands());
    loader.request(&store, scene.take_wanted(), camera.position);
    loader.sync(camera.position, bands());
    let asked = loader.pending();
    let made = loader.step(asked / 3);
    assert!(made > 0 && loader.pending() == asked, "{made} of {asked}");

    let mut intake = Intake::default();
    let now = Instant::now();
    for arrival in loader.receive(usize::MAX) {
        if let Arrival::Children { key, .. } = arrival {
            intake.push(key, now);
        }
    }
    let held = intake.len();
    let take = |intake: &mut Intake<crate::loader::Urgency>, age: Duration| {
        let mut out = Vec::new();
        intake.take(
            usize::MAX,
            0,
            |_| age,
            |region| loader.waiting_in(region),
            |key| {
                let urgency = loader.urgency(key, camera.position, Instant::now());
                let near = urgency.near();
                (urgency, near)
            },
            &mut out,
        );
        out
    };
    let at_once = take(&mut intake, Duration::ZERO);
    let near = |key| loader.urgency(key, camera.position, Instant::now()).near();
    assert!(at_once.iter().any(|brick| near(*brick)), "near ground");
    assert!(at_once.len() < held, "regions still coming are held");
    let after = take(&mut intake, intake::HOLD);
    assert!(after.iter().all(|brick| !near(*brick)));
    assert_eq!(at_once.len() + after.len(), held);
}
