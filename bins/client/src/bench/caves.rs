//! The cave stills of `client bench` (#46): still cameras at a cave mouth on a slope and inside a
//! tunnel, each timed over a few dozen frames and photographed.
//!
//! The flight is over the small test sphere, which has no caves (they are the real Planet's:
//! `planet_gen::planet`). So the stills are of the real Planet, on a coarse world map that takes
//! a second to make, around the cave that [`find_site`] picks: a ring of level 0 round it, the
//! Guard from level 10 and a loader that fills in what the bands ask for, on this thread. The
//! bands are for a `d0` of [`D0`], a tenth of the flight's, so that the view is made in seconds
//! and not minutes: what is timed is the cave, not the Planet's far ground.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::error::Error;
use std::path::Path;
use std::time::Instant;

use brick_store::{BrickStore, VOXELS_PER_METRE, VoxelCoord, children_water, children_with_solid};
use planet_gen::planet::{Planet, tangents};
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::lod::{Bands, brick_distance};
use render::{Mode, Offscreen, Resolution, Scene};

use super::budget::Budgets;
use super::gpu_ground::GpuGround;
use super::path::{CameraPath, Keyframe};
use super::report::CaveStill;
use super::{Flight, ModePlan, draw, pass_stats, run_mode, write_png};

/// Texels along a face of the world map the stills use.
const MAP_SIZE: u32 = TEST_MAP_SIZE;
/// Voxels round the cave that the level 0 ring holds: 30 m.
const RING: i32 = (30.0 * VOXELS_PER_METRE) as i32;
/// Where the Guard begins: two levels above the real Guard's, so that the stills are made in
/// seconds.
const GUARD_FIRST: usize = crate::loader::GUARD_FIRST + 2;
/// Voxels at which a Voxel of level 0 covers one output pixel, for the stills: 5 m.
const D0: f64 = 100.0;
/// Samples of a reference screenshot, which is not timed.
const SHOT_SPP: u32 = 16;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn length(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    a.map(|c| c / length(a))
}

/// A still camera.
pub struct Still {
    pub name: &'static str,
    pub key: Keyframe,
}

/// The cave the stills are of.
pub struct Site {
    /// Where it opens to the surface, on the ground.
    pub mouth: [f64; 3],
    /// A camera at the mouth, and one inside, in that order.
    pub stills: [Still; 2],
}

/// How much the ground rises across 6 m at `point`, at the most along the two ways.
fn slope(planet: &Planet, point: [f64; 3]) -> f64 {
    let (ahead, aside) = tangents(unit(point));
    let rise = |way: [f64; 3]| {
        let at =
            |side: f64| planet.ground_height(std::array::from_fn(|a| point[a] + way[a] * side));
        (at(3.0 * VOXELS_PER_METRE) - at(-3.0 * VOXELS_PER_METRE)).abs()
    };
    rise(ahead).max(rise(aside)) / (6.0 * VOXELS_PER_METRE)
}

/// The Voxels of air under the ground within 8 m or so of the mouth `point`, on a lattice 80 cm
/// apart: the cave that the mouth leads into.
fn air_under_the_ground(planet: &Planet, point: [f64; 3]) -> Vec<[f64; 3]> {
    let up = unit(point);
    let (ahead, aside) = tangents(up);
    let mut found = Vec::new();
    let step = 0.8 * VOXELS_PER_METRE;
    for i in -10..=10 {
        for j in -10..=10 {
            for k in -8..=0 {
                let at: [f64; 3] = std::array::from_fn(|a| {
                    point[a]
                        + ahead[a] * f64::from(i) * step
                        + aside[a] * f64::from(j) * step
                        + up[a] * f64::from(k - 1) * step
                });
                let voxel = at.map(f64::round);
                let ground = planet.sea_radius() + planet.ground_height(voxel);
                if planet.voxel(VoxelCoord(voxel.map(|c| c as i32))).is_none()
                    && length(voxel) < ground - 0.4 * VOXELS_PER_METRE
                {
                    found.push(voxel);
                }
            }
        }
    }
    found
}

/// The cave for the stills: of the steepest mouths of the Planet, the first with a good deal of
/// cave under the ground by it. The camera at the mouth is on the ground on the downhill side
/// (the cave goes into the hill), 9 m off and 2 m up, looking at the mouth; the one inside is in
/// the air nearest the middle of the cave, looking away from the mouth, down the tunnel.
pub fn find_site(planet: &Planet) -> Site {
    // Within 5 km of the Spawn: the caves are made as they are asked for (a few milliseconds a
    // kilometre of ground), and the test Planet is 40 km across its radius.
    let spawn = planet.spawn();
    let reach = 100_000.0;
    let mut mouths: Vec<([f64; 3], f64)> = planet
        .cave_mouths(spawn.map(|c| c - reach), spawn.map(|c| c + reach))
        .into_iter()
        .map(|m| (m, slope(planet, m)))
        .collect();
    // Steepest first; the sort is stable, so ties keep the order of the table.
    mouths.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (mouth, air) = mouths
        .iter()
        .take(60)
        .map(|&(m, _)| (m, air_under_the_ground(planet, m)))
        .find(|(_, air)| air.len() >= 150)
        .expect("a Planet with caves has a steep mouth with some cave by it");
    let middle: [f64; 3] =
        std::array::from_fn(|a| air.iter().map(|p| p[a]).sum::<f64>() / air.len() as f64);
    let inside = *air
        .iter()
        .min_by(|a, b| {
            let from_middle = |p: &[f64; 3]| length(std::array::from_fn(|k| p[k] - middle[k]));
            from_middle(a).total_cmp(&from_middle(b))
        })
        .expect("there is air");
    // The way into the hill: along the ground, from the mouth to the cave.
    let up = unit(mouth);
    let to_cave: [f64; 3] = std::array::from_fn(|a| inside[a] - mouth[a]);
    let level: [f64; 3] = std::array::from_fn(|a| to_cave[a] - up[a] * dot(to_cave, up));
    let inward = if length(level) < 1.0 {
        tangents(up).0
    } else {
        unit(level)
    };
    let outside: [f64; 3] = std::array::from_fn(|a| mouth[a] - inward[a] * 9.0 * VOXELS_PER_METRE);
    let ground = planet.sea_radius() + planet.ground_height(outside);
    let eye = unit(outside).map(|c| c * (ground + 2.0 * VOXELS_PER_METRE));
    Site {
        mouth,
        stills: [
            Still {
                name: "mouth",
                key: Keyframe {
                    position: eye,
                    target: std::array::from_fn(|a| mouth[a] - up[a] * VOXELS_PER_METRE),
                },
            },
            Still {
                name: "tunnel",
                key: Keyframe {
                    position: inside,
                    target: std::array::from_fn(|a| inside[a] - (mouth[a] - inside[a])),
                },
            },
        ],
    }
}

/// Loads what `scene` asks for, nearest `position` first, until it asks for nothing: what the
/// client's loader does, with the machine's threads. A round takes the 400 nearest, makes their
/// children on all the threads (each brick is a pure function of the seed and its place, so the
/// bricks are the same whatever the threads) and holds them in the order the 400 were taken in.
///
/// It was one thread making every child of every brick, in turn: on the 4090 and on the dev box
/// the look-dev's shot build sat on one core for minutes after its tree was made (#264: 363 s
/// of one core at the first shot, where the ring and the Guard before it took 6 s on all of them).
pub(super) fn fill(
    scene: &mut Scene,
    store: &mut BrickStore,
    position: [f64; 3],
) -> Result<(), Box<dyn Error>> {
    fill_with(scene, store, position, None)
}

/// [`fill`], with the families that `ground`, the GPU, takes made there, and the rest of a round
/// on the threads. A family of the GPU's is held as the game's loader holds it: its ground first,
/// then the Plant passes, which the threads make.
pub(super) fn fill_with(
    scene: &mut Scene,
    store: &mut BrickStore,
    position: [f64; 3],
    mut ground: Option<&mut GpuGround>,
) -> Result<(), Box<dyn Error>> {
    // A heap, not a list sorted each round: the steep ground of generator 35 asks for so many
    // bricks that the sorts were most of the build.
    let mut pending = BinaryHeap::new();
    let mut asked: u64 = 0;
    let (began, mut making, mut holding) = (Instant::now(), 0.0, 0.0);
    loop {
        for (level, coord) in scene.take_wanted() {
            let distance = brick_distance(position, level, coord);
            // Nearest first, and at one distance the last asked, as the sort had it. The bits of
            // a number that is not negative order as it does.
            pending.push(Reverse((distance.to_bits(), Reverse(asked), level, coord)));
            asked += 1;
        }
        if pending.is_empty() && scene.waiting() == 0 {
            let gpu = ground.map_or_else(String::new, |g| {
                format!(
                    " (the GPU so far: {} families, {} left to the processor)",
                    g.made, g.left
                )
            });
            eprintln!(
                "    filled {asked} bricks in {:.0} s: {making:.0} s making them, {holding:.0} s holding them{gpu}",
                began.elapsed().as_secs_f64()
            );
            return Ok(());
        }
        let source = store.source().expect("the ring's store has a source");
        let mut done = Vec::new();
        for _ in 0..ROUND {
            let Some(Reverse((_, _, level, coord))) = pending.pop() else {
                break;
            };
            done.push((level, coord));
        }
        let at = Instant::now();
        let mut families = match &mut ground {
            Some(ground) => ground.families(store, &done),
            None => HashMap::new(),
        };
        let made = {
            let store: &BrickStore = store;
            machine::par_map(&done, 1, machine::bulk_threads(), |&(level, coord)| {
                if families.contains_key(&(level, coord)) {
                    return None;
                }
                let skip = |c| store.holds(level - 1, c);
                let bricks = children_with_solid(&*source, level, coord, skip);
                // As the game's loader does: a brick made on demand has its water's entry too.
                let water = children_water(&*source, level - 1, &bricks);
                Some((bricks, water))
            })
        };
        making += at.elapsed().as_secs_f64();
        let at = Instant::now();
        let mut plants = Vec::new();
        for (&(level, coord), made) in done.iter().zip(made) {
            if let Some((bricks, water)) = made {
                store.hold_children_with_water(level, coord, bricks, &water);
            } else if let Some(family) = families.remove(&(level, coord)) {
                let jobs = store.hold_ground_children_with_water(
                    level,
                    coord,
                    family.bricks,
                    &family.water,
                    &family.plants,
                );
                store.set_children_answers(level, coord, family.answers);
                plants.extend(jobs.into_iter().map(|child| (level - 1, child)));
            }
        }
        holding += at.elapsed().as_secs_f64();
        let at = Instant::now();
        let grown = machine::par_map(&plants, 1, machine::bulk_threads(), |&(level, coord)| {
            let brick = source.plant_brick(level, coord);
            (brick, level > 0 && source.solid_below(level, coord))
        });
        making += at.elapsed().as_secs_f64();
        let at = Instant::now();
        for (&(level, coord), (brick, solid)) in plants.iter().zip(grown) {
            store.apply_plant(level, coord, brick, solid);
        }
        scene.arrive(store, &done)?;
        holding += at.elapsed().as_secs_f64();
    }
}

/// How many of the nearest bricks [`fill`] makes the children of in a round.
const ROUND: usize = 400;

/// What the stills time: frames of each mode.
pub struct Shares {
    pub primary: ModePlan,
    pub reference: ModePlan,
}

/// Times and photographs the stills of `site`: both modes' passes over `shares` frames, with a
/// screenshot of each mode (`primary-cave-NAME.png`, `reference-cave-NAME.png`) in `out`, whose
/// names are returned with the times. Takes the report's width and height for the traced image.
pub fn run(
    planet: &Planet,
    site: &Site,
    size: (u32, u32),
    shares: &Shares,
    budgets: &Budgets,
    out: &Path,
) -> Result<(Vec<CaveStill>, Vec<String>), Box<dyn Error>> {
    let resolution = Resolution {
        internal: size,
        output: (size.0 * 2, size.1 * 2),
    };
    let bands = Bands::with_d0(D0);
    let mut store = planet.crust_around(site.mouth, RING, crate::RING_LEVELS - 1);
    crate::loader::hold_guard(&mut store, planet, GUARD_FIRST);
    let (mut stills, mut names) = (Vec::new(), Vec::new());
    let mut scene: Option<Scene> = None;
    for still in &site.stills {
        let mut current = match scene.take() {
            Some(mut scene) => {
                scene.recentre(&store, still.key.position)?;
                scene
            }
            None => crate::planet_scene(&store, still.key.position, bands, planet.max_radius())?,
        };
        fill(&mut current, &mut store, still.key.position)?;
        let mut gpu = Offscreen::with_resolution(resolution, &current)?;
        gpu.set_flat_ambient(false);
        gpu.set_denoise(render::Denoise::Full);
        gpu.set_sharpening(render::SHARPENING);
        gpu.pin_gi_rays_to_machine();
        gpu.set_planet_radius(f64::from(TEST_RADIUS));
        gpu.set_keep_history(true);
        let mut flight = Flight {
            scene: current,
            store: Some(store),
            diag: Default::default(),
            accel: Default::default(),
        };
        let path = CameraPath::new(vec![still.key, still.key]).radial();
        eprintln!("cave still: {}", still.name);
        let primary = run_mode(
            &mut gpu,
            &mut flight,
            &path,
            shares.primary,
            Mode::Primary,
            budgets,
            None,
        )?;
        let bricks = (0..render::lod::LEVELS)
            .map(|level| flight.scene.level_bricks(level))
            .collect();
        let reference = run_mode(
            &mut gpu,
            &mut flight,
            &path,
            shares.reference,
            Mode::Reference,
            budgets,
            None,
        )?;
        let camera = path.camera_at(0, 1);
        for (mode, spp) in [(Mode::Primary, 1), (Mode::Reference, SHOT_SPP)] {
            let image =
                draw(&mut gpu, mode, &camera, spp, true).expect("a screenshot is read back");
            let kind = if matches!(mode, Mode::Primary) {
                "primary"
            } else {
                "reference"
            };
            let file = format!("{kind}-cave-{}.png", still.name);
            write_png(&out.join(&file), &image)?;
            names.push(file);
        }
        stills.push(CaveStill {
            name: still.name.to_string(),
            bricks,
            primary: pass_stats(&primary, "primary"),
            upscale: pass_stats(&primary, "upscale"),
            reference: pass_stats(&reference, "reference"),
        });
        store = flight.store.take().expect("the flight has the store");
        scene = Some(flight.scene);
    }
    Ok((stills, names))
}

/// The Planet and cave that the stills of a run are of.
pub fn site() -> (Planet, Site) {
    let planet = Planet::new(WorldMap::with_radius(crate::SEED, MAP_SIZE, TEST_RADIUS));
    let site = find_site(&planet);
    (planet, site)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stills_are_in_the_air_at_a_steep_mouth_and_inside_the_cave() {
        let (planet, site) = site();
        // The mouth is on a slope (0.091 measured at generator 9, whose test Planet has gentler
        // ground by its caves than generator 8's 0.2: 0.07 is held), and opens to the surface: sky
        // just above it.
        assert!(
            slope(&planet, site.mouth) > 0.07,
            "{}",
            slope(&planet, site.mouth)
        );
        let up = unit(site.mouth);
        let above: [f64; 3] = std::array::from_fn(|a| site.mouth[a] + up[a] * 30.0);
        assert!(
            planet
                .voxel(VoxelCoord(above.map(|c| c.round() as i32)))
                .is_none()
        );
        for still in &site.stills {
            let at = still.key.position.map(|c| c.round() as i32);
            assert!(
                planet.voxel(VoxelCoord(at)).is_none(),
                "{}: not in air",
                still.name
            );
        }
        // The camera at the mouth is above ground, the other under it, near the mouth.
        let ground = |p: [f64; 3]| planet.sea_radius() + planet.ground_height(p);
        let [mouth, tunnel] = &site.stills;
        assert!(length(mouth.key.position) > ground(mouth.key.position));
        assert!(length(tunnel.key.position) < ground(tunnel.key.position) - 0.4 * VOXELS_PER_METRE);
        let near = |p: [f64; 3]| length(std::array::from_fn(|a| p[a] - site.mouth[a]));
        let reach = 15.0 * VOXELS_PER_METRE;
        assert!(near(mouth.key.position) < reach && near(tunnel.key.position) < reach);
    }

    #[test]
    fn the_stills_are_timed_and_photographed() {
        let (planet, site) = site();
        let out = std::env::temp_dir().join(format!("cave-stills-{}", std::process::id()));
        std::fs::create_dir_all(&out).unwrap();
        let share = |frames, spp| ModePlan {
            frames,
            warmup: 1,
            spp,
        };
        let shares = Shares {
            primary: share(2, 1),
            reference: share(1, 1),
        };
        let budgets = Budgets::parse(super::super::budget::EMBEDDED).unwrap();
        let (stills, names) = run(&planet, &site, (80, 45), &shares, &budgets, &out).unwrap();
        assert_eq!(
            stills.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["mouth", "tunnel"]
        );
        assert_eq!(names.len(), 4);
        for name in &names {
            assert!(out.join(name).exists(), "{name}");
        }
        // Bricks are drawn at level 0, where the cave is.
        assert!(
            stills.iter().all(|s| s.bricks[0] > 100),
            "{:?}",
            stills[0].bricks
        );
        let _ = std::fs::remove_dir_all(&out);
    }
}
