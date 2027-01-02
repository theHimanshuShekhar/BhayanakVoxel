//! The light test set (#828): the stills and clips agreed on #819, drawn the same way
//! every time, with scores, so that a later path tracer and denoiser can be compared with today's.
//!
//! `client lookdev --out RUN --test-set` writes:
//!
//! - `RUN/run.json`: what the run is of and which stills and clips it holds.
//! - `RUN/stills/<name>/`: `primary.png`, `reference.png`, `scores.json`.
//! - `RUN/clips/<name>/`: `clip.mp4` (with ffmpeg on PATH), `frames/`, `reference/`, `scores.json`.
//!
//! The layout is read by the A and B page, so it does not change without it. For all scores lower
//! is better. It is test tooling: nothing here changes what the game draws.

mod clips;
mod metrics;
mod output;

use std::collections::BTreeMap;
use std::error::Error;
use std::path::PathBuf;

use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::daylight::SkyFit;
use render::{DaySky, LocalFrame, Offscreen, Resolution};
use serde::Deserialize;

use self::output::{Run, Sheet, Writer};
use super::at::{self, Shot};
use super::close;
use super::run::{CAVE_SPP_FACTOR, Options};
use super::scenes;
use super::tour::{self, Builds, Found, Settings, World};
use crate::bench::caves;
use crate::bench::gpu_ground::GpuGround;
use crate::showcase::places::PlanetPlaces;

/// The stills and clips of #819, as this build ships them.
const STILLS: &str = include_str!("../../../../../lighttest-stills.toml");
const CLIPS: &str = include_str!("../../../../../lighttest-clips.toml");

/// The image size of the set, unless `--size` says.
pub const SIZE: (u32, u32) = (2560, 1440);
/// The Reference's samples, unless `--spp` says. A cave takes more
/// ([`CAVE_SPP_FACTOR`]), and so does a built scene ([`scenes::Kind::spp_factor`]).
pub const SPP: u32 = 256;
/// The levels of detail the set is drawn coarser by, unless `--d0-shift` says: none, the game's own
/// (#819). The close shots that came before it (#497) used 2, to build a place sooner.
pub const D0_SHIFT: u32 = 0;
/// The latitude and the radius (voxels) of the sky over a built scene.
const SCENE_LATITUDE: f64 = 45.0;
const SCENE_RADIUS: f64 = scenes::ORIGIN[1] as f64;

/// What the flags ask of the test set.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub on: bool,
    /// The named small set: the pictures and clips the lists mark `small`.
    pub small: bool,
    pub label: Option<String>,
    /// Frames of each clip, for a quick check: the whole clip runs in that many.
    pub frames: Option<u32>,
    /// A clip list in place of the shipped one. `--shots` gives a still list.
    pub clips: Option<PathBuf>,
}

impl Request {
    /// Takes in `flag` and its value if it is one of this mode's; false if it is not.
    pub fn flag(
        &mut self,
        flag: &str,
        value: &mut dyn FnMut(&str) -> Result<String, String>,
    ) -> Result<bool, String> {
        match flag {
            "--test-set" => self.on = true,
            "--small" => self.small = true,
            "--label" => self.label = Some(value("a name")?),
            "--frames" => {
                let n: u32 = value("a count")?
                    .parse()
                    .map_err(|_| "--frames is a count")?;
                if n == 0 {
                    return Err("--frames is not zero".into());
                }
                self.frames = Some(n);
            }
            "--clips" => self.clips = Some(value("a file")?.into()),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether a flag that only means something with `--test-set` was given.
    pub fn is_refined(&self) -> bool {
        self.small || self.label.is_some() || self.frames.is_some() || self.clips.is_some()
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stills {
    shot: Vec<Shot>,
}

fn stills_of(text: &str) -> Result<Vec<Shot>, String> {
    let list: Stills = toml::from_str(text).map_err(|e| e.to_string())?;
    for shot in &list.shot {
        let name = shot.name.as_deref().ok_or("every still has a name")?;
        check_name(name)?;
    }
    Ok(list.shot)
}

/// A name of a still or a clip is a folder's: letters, digits and dashes.
fn check_name(name: &str) -> Result<(), String> {
    if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(())
    } else {
        Err(format!("{name:?}: a name is letters, digits and dashes"))
    }
}

/// Whether `name` is asked for: `--only` picks by name, `--small` the marked ones.
fn asked(name: &str, small: bool, only: &[String], small_only: bool) -> bool {
    (only.is_empty() || only.iter().any(|o| o == name)) && (!small_only || small)
}

/// The Planet of a run, made when the first place needs it: the built scenes do not.
pub(super) struct Land {
    pub planet: &'static Planet,
    pub world: World<'static>,
    pub guard_first: usize,
    /// The GPU's maker of ground, where the game would have the ground made there (#846).
    pub ground: Option<GpuGround>,
}

#[derive(Default)]
pub(super) struct Lands {
    land: Option<Land>,
    cave: Option<caves::Site>,
}

impl Lands {
    pub fn land(&mut self, short: bool) -> &mut Land {
        self.land.get_or_insert_with(|| {
            let (planet, guard_first) = if short {
                let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
                (Planet::new(map), crate::loader::GUARD_FIRST + 2)
            } else {
                eprintln!("making the world map (about 25 s)...");
                (
                    crate::planet_of(crate::world_map().0),
                    crate::loader::GUARD_FIRST,
                )
            };
            // One Planet a run, held to its end: the tour's world borrows it.
            let planet: &'static Planet = Box::leak(Box::new(planet));
            let world = World::new(planet, machine::bulk_threads());
            Land {
                planet,
                world,
                guard_first,
                ground: GpuGround::start(planet),
            }
        })
    }

    /// The bench's cave.
    pub fn cave(&mut self, short: bool) -> &caves::Site {
        self.land(short);
        let planet = self.land.as_ref().expect("made above").planet;
        self.cave.get_or_insert_with(|| caves::find_site(planet))
    }

    /// Where the camera of the still `shot` is and what it looks at.
    pub fn find(&mut self, shot: &Shot, short: bool) -> Result<Found, String> {
        if shot.tunnel {
            let cave = self.cave(short);
            return Ok(at::in_the_tunnel(shot, cave));
        }
        let land = self.land(short);
        let needs_tour = shot.at.tour.is_some() || shot.look.tour.is_some();
        let places = PlanetPlaces::new(&land.world, needs_tour);
        at::found_at(shot, land.planet, &places)
    }
}

/// The frame of the sky over a built scene: the noon sun stands at `toward` (a compass direction in
/// the scene's `x` and `z`).
/// It is the same at every hour, so that the sun moves as the clock does.
fn scene_frame(toward: [f64; 3]) -> LocalFrame {
    let noon = DaySky::on(
        &SkyFit::at_spawn(SCENE_LATITUDE),
        0.5,
        render::daylight::PINNED_DATE,
        SCENE_LATITUDE,
    );
    let [x, _, z] = noon.sun.map(f64::from);
    let turn = toward[0].atan2(toward[2]) - x.atan2(z);
    let (s, c) = turn.sin_cos();
    LocalFrame {
        side: [c, 0.0, -s],
        up: [0.0, 1.0, 0.0],
        back: [s, 0.0, c],
    }
}

/// Puts the sky of the World clock's `time` over a built scene.
pub(super) fn scene_sky(gpu: &mut Offscreen, kind: scenes::Kind, time: f64) {
    let sky = DaySky::on(
        &SkyFit::at_spawn(SCENE_LATITUDE),
        time,
        render::daylight::PINNED_DATE,
        SCENE_LATITUDE,
    );
    let frame = scene_frame(kind.sun_toward());
    gpu.set_sky_frame(Some(frame));
    gpu.set_day_sky(sky, true);
    gpu.set_moon_body(Some(render::MoonBody {
        phase: 1.0,
        ..sky.moon_body(&frame)
    }));
}

/// The GPU with a built scene, set up as the game draws it, at the World clock's `time`.
pub(super) fn scene_gpu(
    scene: &render::Scene,
    kind: scenes::Kind,
    time: f64,
    settings: &Settings,
) -> Result<Offscreen, Box<dyn Error>> {
    let mut gpu = Offscreen::with_full_reference(
        Resolution::scaled(settings.size, render::upscale::DEFAULT_SCALE),
        scene,
    )?;
    tour::dress(&mut gpu, settings);
    gpu.set_planet_radius(SCENE_RADIUS);
    gpu.set_look(render::Look::PHYSICAL);
    gpu.set_stages(render::Stages::default());
    gpu.set_night_look(render::night::NightLook::default());
    scene_sky(&mut gpu, kind, time);
    Ok(gpu)
}

/// Draws one still and scores it.
fn still(
    options: &Options,
    lands: &mut Lands,
    builds: &mut Builds,
    shot: &Shot,
    run: &mut Run,
) -> Result<(), Box<dyn Error>> {
    let name = shot.name.clone().ok_or("every still has a name")?;
    let settings = Settings::of(options);
    let (mut gpu, position, target, spp) = if let Some(kind) = shot.scene {
        let built = scenes::build(kind);
        let scene = render::Scene::new(&built.store, None);
        let gpu = scene_gpu(&scene, kind, shot.time.unwrap_or(0.5), &settings)?;
        let (from, to) = kind.view();
        let spp = options.spp * kind.spp_factor();
        (gpu, scenes::at(from), scenes::at(to), spp)
    } else {
        let found = lands.find(shot, options.short)?;
        eprintln!("    {}", found.note);
        let land = lands.land(options.short);
        let placed = builds.place(
            land.planet,
            &land.world,
            &found,
            land.guard_first,
            &settings,
            &shot.stamps(),
            render::upscale::DEFAULT_SCALE,
            land.ground.as_mut(),
        )?;
        let spp = if found.cave || shot.cave {
            options.spp * CAVE_SPP_FACTOR
        } else {
            options.spp
        };
        let (from, to) = (
            found.camera.resolve(&land.world),
            found.target.resolve(&land.world),
        );
        (placed.gpu, from, to, spp)
    };
    run.adapter(&gpu.gpu_info().name);
    gpu.set_keep_history(true);
    let (score, images) = close::shot(&mut gpu, &name, &at::walk(position, target), spp)?;
    let dir = run.dir.join("stills").join(&name);
    std::fs::create_dir_all(&dir)?;
    let writer = Writer::new(images.primary.rgba.len());
    writer.push(dir.join("primary.png"), images.primary)?;
    writer.push(dir.join("reference.png"), images.reference)?;
    writer.finish()?;
    let scores = [
        ("blotches", score.blotches),
        ("lost_texture", score.lost_texture),
        ("speckle", score.speckle),
        ("flip", score.flip),
        ("flip_p99", score.flip_p99),
        ("flicker", score.flicker),
        ("flicker_max", score.flicker_max),
    ];
    let times = [
        ("gi", score.gi_ms),
        ("denoise", score.denoise_ms),
        ("frame", score.frame_ms),
    ];
    Sheet {
        title: shot.title.clone().unwrap_or_else(|| name.clone()),
        scores: scores
            .into_iter()
            .map(|(k, v)| (k.to_string(), Some(v)))
            .collect(),
        times_ms: times
            .into_iter()
            .filter_map(|(k, v)| v.map(|v| (k.to_string(), v)))
            .collect::<BTreeMap<_, _>>(),
        name: name.clone(),
    }
    .write(&dir)?;
    run.still(&name)?;
    Ok(())
}

/// Draws what the flags ask of the test set into `--out` and returns `run.json`'s path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let request = &options.test_set;
    let text = match &options.at.list {
        Some(path) => {
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        None => STILLS.to_string(),
    };
    let stills = stills_of(&text)?;
    let text = match &request.clips {
        Some(path) => {
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?
        }
        None => CLIPS.to_string(),
    };
    let clips = clips::parse(&text, &stills)?;
    let known = |o: &String| {
        stills.iter().any(|s| s.name.as_ref() == Some(o)) || clips.iter().any(|c| &c.name == o)
    };
    if let Some(unknown) = options.only.iter().find(|o| !known(o)) {
        return Err(format!("--only {unknown}: no still or clip of that name").into());
    }
    let picked: Vec<&Shot> = stills
        .iter()
        .filter(|s| {
            let name = s.name.as_deref().unwrap_or_default();
            asked(name, s.small, &options.only, request.small)
        })
        .collect();
    let picked_clips: Vec<&clips::Clip> = clips
        .iter()
        .filter(|c| asked(&c.name, c.small, &options.only, request.small))
        .collect();
    std::fs::create_dir_all(&options.out)?;
    let mut run = Run::open(&options.out, request.label.as_deref(), options.size)?;
    let mut lands = Lands::default();
    let mut builds = Builds::default();
    // A place that fails does not stop the ones after it; the run fails at its end.
    let mut failed = Vec::new();
    for shot in &picked {
        let name = shot.name.clone().unwrap_or_default();
        eprintln!("still {name}");
        if let Err(e) = still(options, &mut lands, &mut builds, shot, &mut run) {
            eprintln!("still {name}: FAILED: {e}");
            failed.push(format!("still {name}: {e}"));
        }
    }
    // The last still's place is let go before the clips build their own.
    drop(builds);
    for clip in &picked_clips {
        eprintln!("clip {}", clip.name);
        if let Err(e) = clips::run(options, &mut lands, &stills, clip, &mut run) {
            eprintln!("clip {}: FAILED: {e}", clip.name);
            failed.push(format!("clip {}: {e}", clip.name));
        }
    }
    if !failed.is_empty() {
        return Err(failed.join("\n").into());
    }
    let path = options.out.join("run.json");
    eprintln!("wrote {}", path.display());
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SMALL_STILLS: [&str; 8] = [
        "ground-cover-golden",
        "rock-face-noon",
        "forest-half-shade-golden",
        "forest-deep-shade-noon",
        "cave-mouth-noon",
        "room-night",
        "red-wall-noon",
        "lamp-hall-night",
    ];

    #[test]
    fn the_still_list_holds_the_20_stills_and_the_small_set() {
        let stills = stills_of(STILLS).expect("the shipped list parses");
        assert_eq!(stills.len(), 20);
        let mut names: Vec<&str> = stills.iter().filter_map(|s| s.name.as_deref()).collect();
        let small: Vec<&str> = stills
            .iter()
            .filter(|s| s.small)
            .filter_map(|s| s.name.as_deref())
            .collect();
        assert_eq!(small.len(), SMALL_STILLS.len());
        assert!(SMALL_STILLS.iter().all(|n| small.contains(n)), "{small:?}");
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), 20, "each name once");
        for shot in &stills {
            assert!(shot.title.is_some(), "{:?}", shot.name);
            let lit = shot.scene.is_some() || shot.sun.is_some() || shot.time.is_some();
            assert!(lit, "{:?}", shot.name);
        }
        let scenes: Vec<&str> = stills
            .iter()
            .filter(|s| s.scene.is_some())
            .filter_map(|s| s.name.as_deref())
            .collect();
        assert_eq!(
            scenes,
            [
                "room-noon",
                "room-night",
                "red-wall-noon",
                "leak-rooms-noon",
                "lamp-hall-night"
            ]
        );
    }

    #[test]
    fn the_clip_list_holds_the_9_clips_and_the_small_set() {
        let stills = stills_of(STILLS).unwrap();
        let clips = clips::parse(CLIPS, &stills).expect("the shipped list parses");
        assert_eq!(clips.len(), 9);
        for clip in &clips {
            assert_eq!(clip.frames(), 300, "{}", clip.name);
        }
        let small: Vec<usize> = (0..clips.len()).filter(|&i| clips[i].small).collect();
        assert_eq!(small, [0, 1, 3, 6], "clips 1, 2, 4 and 7");
    }

    #[test]
    fn only_and_small_pick_by_name_and_mark() {
        let only = vec!["a".to_string()];
        assert!(asked("a", false, &only, false));
        assert!(!asked("b", false, &only, false));
        assert!(asked("b", true, &[], true));
        assert!(!asked("b", false, &[], true));
    }

    #[test]
    fn the_noon_sun_of_a_scene_stands_where_the_scene_asks() {
        for kind in scenes::Kind::ALL {
            let sky = DaySky::on(
                &SkyFit::at_spawn(SCENE_LATITUDE),
                0.5,
                render::daylight::PINNED_DATE,
                SCENE_LATITUDE,
            );
            let frame = scene_frame(kind.sun_toward());
            let [x, y, z] = sky.sun.map(f64::from);
            let world: [f64; 3] =
                std::array::from_fn(|a| frame.side[a] * x + frame.up[a] * y + frame.back[a] * z);
            let want = kind.sun_toward();
            let length = world[0].hypot(world[2]) * want[0].hypot(want[2]);
            let along = (world[0] * want[0] + world[2] * want[2]) / length;
            assert!(along > 0.999, "{kind:?}: {world:?}");
            assert!(world[1] > 0.0, "the sun is up at noon");
        }
    }
}
