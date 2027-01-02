//! Drawing the tour (#288): the search's answers, each place built and rendered as the game draws
//! it, and the contact sheet `tour.png`.
//!
//! The scene of a shot is set up as the other look-dev shots' are (`run::run`): the level 0 ring
//! round the place, the Guard, and every brick the bands ask for; the place build is the loader's
//! own, on all the threads (`Planet::crust_around`, `hold_guard`, and `caves::fill` on
//! `machine::bulk_threads()`). It is not a bench mode: nothing here is timed but for the line on
//! the sheet.

use std::error::Error;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::daylight::SkyFit;
use render::lod::Bands;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{DaySky, Image, Look, Offscreen, Resolution, Stages};

use super::sheet::{Row, Tone, contact_sheet};
use super::world::{World, norm};
use super::{Found, Report, Sun, find};
use crate::bench::caves;
use crate::bench::gpu_ground::GpuGround;
use crate::bench::lookdev::run::{
    CAVE_SPP_FACTOR, Options, ring, settle_frames, sky_frame, still_settled, sun_at,
};
use crate::bench::lookdev::stamps;
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;

/// How much of the sun's light the orbit has: from space most of the frame is black, which the
/// auto-exposure would meter as dark and open up until the Planet is white, so the orbit is shot at
/// a fixed exposure, with a dimmer sun to match it.
const ORBIT_LIGHT: f32 = 0.2;

/// The look of a shot: the game's, in the game's air. From orbit the sun is dimmed to go with the
/// fixed exposure ([`stages`]).
pub fn look(found: &Found) -> Look {
    let base = Look::PHYSICAL;
    if !matches!(found.sun, Sun::From(_)) {
        return base;
    }
    let mut air = base.atmosphere.expect("the game's look has an atmosphere");
    air.sun_light = air.sun_light.map(|c| c * ORBIT_LIGHT);
    Look {
        sun: base.sun.map(|c| c * ORBIT_LIGHT),
        atmosphere: Some(air),
        ..base
    }
}

/// The stages of a shot: the game's, except from orbit, where the exposure and the bloom are off.
pub fn stages(found: &Found) -> Stages {
    let fixed = matches!(found.sun, Sun::From(_));
    Stages {
        exposure: !fixed,
        bloom: !fixed,
        ..Stages::default()
    }
}

/// The lines for stderr and `features.txt`: what each shot found, or why it did not.
pub fn lines(reports: &[Report]) -> Vec<String> {
    reports
        .iter()
        .map(|r| match &r.found {
            Ok(found) => format!("found {}: {}", r.name, found.note),
            Err(why) => format!("MISSING {}: {why}", r.name),
        })
        .collect()
}

/// A shot, drawn.
pub struct Drawn {
    pub primary: Image,
    pub reference: Image,
    pub seconds: f64,
}

/// What a place is built with.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub size: (u32, u32),
    pub weather: render::Weather,
    pub water_time: f64,
    pub water_wind: Option<[f32; 3]>,
    pub water_tier: Option<render::WaterTier>,
    pub specular_tier: Option<render::SpecularTier>,
    pub d0_shift: u32,
    /// The date a [`Sun::Day`] shot is on.
    pub date: u32,
    /// A `--short` run: the small ring.
    pub short: bool,
}

impl Settings {
    pub fn of(options: &Options) -> Self {
        Self {
            size: options.size,
            weather: options.weather,
            water_time: options.water_time,
            water_wind: options.water_wind,
            water_tier: options.water_tier,
            specular_tier: options.specular_tier,
            d0_shift: options.d0_shift,
            date: options.date,
            short: options.short,
        }
    }
}

/// A place built: the GPU with its scene, the camera of the shot, and how many water entries the
/// store held.
pub struct Placed {
    pub gpu: Offscreen,
    pub camera: render::Camera,
    pub water_entries: usize,
    pub water_bytes: usize,
    /// The bricks the scene draws, in all (each is a box of the hardware path), and the words of its
    /// `brick_refs` and `bricks` buffers that are in use (4 bytes each): what the bed within reach
    /// of the water adds (ADR 0014, ticket 3a).
    pub drawn_bricks: usize,
    pub scene_words: (usize, usize),
}

/// The store and the scene of the place of `found`, for an image of `size`: the level 0 ring round
/// it, the Guard, and the rings' bricks the camera asks for. No GPU is touched.
#[cfg(test)]
pub fn build(
    planet: &Planet,
    world: &World,
    found: &Found,
    guard_first: usize,
    settings: &Settings,
) -> Result<(brick_store::BrickStore, render::Scene), Box<dyn Error>> {
    build_stamped(
        planet,
        world,
        found,
        guard_first,
        settings,
        &Stamps::default(),
        None,
    )
}

/// What is put into the store of a place before its scene is built.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stamps {
    /// A lamp on a post at each, `[ahead, right]` metres from the camera.
    pub lamps: Vec<[f64; 2]>,
    pub cubes: Vec<stamps::Cube>,
}

/// [`build`], with `put` stamped into the store and the ground made by `ground`, the GPU, where
/// one is given ([`caves::fill_with`]).
pub fn build_stamped(
    planet: &Planet,
    world: &World,
    found: &Found,
    guard_first: usize,
    settings: &Settings,
    put: &Stamps,
    ground: Option<&mut GpuGround>,
) -> Result<(brick_store::BrickStore, render::Scene), Box<dyn Error>> {
    let size = settings.size;
    let d0 =
        f64::from(size.1) / (2.0 * 35f64.to_radians().tan()) / f64::from(1u32 << settings.d0_shift);
    let site = found.site.resolve(world);
    let mut store = planet.crust_around(site, ring(settings.short), crate::RING_LEVELS - 1);
    crate::loader::hold_guard(&mut store, planet, guard_first);
    if *put != Stamps::default() {
        let (from, to) = (found.camera.resolve(world), found.target.resolve(world));
        stamps::lamps(&mut store, from, to, &put.lamps);
        stamps::cubes(&mut store, from, to, &put.cubes)?;
    }
    let mut scene = crate::planet_scene(&store, site, Bands::with_d0(d0), planet.max_radius())?;
    caves::fill_with(&mut scene, &mut store, site, ground)?;
    Ok((store, scene))
}

/// Builds the place of `found`: the level 0 ring round it, the Guard, and the GPU set up as the
/// game draws it (the look, the sun, the Weather and the water time of `settings`).
pub fn place(
    planet: &Planet,
    world: &World,
    found: &Found,
    guard_first: usize,
    settings: &Settings,
) -> Result<Placed, Box<dyn Error>> {
    let none = Stamps::default();
    let (store, scene) = build_stamped(planet, world, found, guard_first, settings, &none, None)?;
    set_up(planet, world, found, settings, 1.0, &store, &scene)
}

/// The places built, the last one kept: shots of one place with the same stamps are built once.
#[derive(Default)]
pub struct Builds {
    last: Option<(BuildKey, brick_store::BrickStore, render::Scene)>,
}

/// What a built place is of. The stamps are put where the camera looks, so with any, the camera and
/// its target are part of it.
#[derive(PartialEq)]
struct BuildKey {
    site: [f64; 3],
    stamps: Stamps,
    view: Option<[[f64; 3]; 2]>,
}

impl Builds {
    /// The store and the scene of the place last built.
    pub fn last_built(&self) -> Option<(&brick_store::BrickStore, &render::Scene)> {
        self.last.as_ref().map(|(_, store, scene)| (store, scene))
    }

    /// The place of `found` with `put` in it, traced at `scale` of the image's size.
    #[allow(clippy::too_many_arguments)]
    pub fn place(
        &mut self,
        planet: &Planet,
        world: &World,
        found: &Found,
        guard_first: usize,
        settings: &Settings,
        put: &Stamps,
        scale: f32,
        ground: Option<&mut GpuGround>,
    ) -> Result<Placed, Box<dyn Error>> {
        let key = BuildKey {
            site: found.site.resolve(world),
            stamps: put.clone(),
            view: (*put != Stamps::default())
                .then(|| [found.camera.resolve(world), found.target.resolve(world)]),
        };
        if !matches!(&self.last, Some((last, ..)) if *last == key) {
            // Let the old one go first: two places at once are a lot of memory.
            self.last = None;
            let (store, scene) =
                build_stamped(planet, world, found, guard_first, settings, put, ground)?;
            self.last = Some((key, store, scene));
        }
        let (_, store, scene) = self.last.as_ref().ok_or("a place was built")?;
        set_up(planet, world, found, settings, scale, store, scene)
    }
}

/// The camera of a shot that stands at `position` and looks at `target`.
pub fn camera_of(position: [f64; 3], target: [f64; 3]) -> render::Camera {
    let key = Keyframe { position, target };
    CameraPath::new(vec![key, key]).radial().camera_at(0, 1)
}

/// The settings that every kept picture of the game is drawn with.
pub fn dress(gpu: &mut Offscreen, settings: &Settings) {
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    // Kept pictures are of the machine's ceiling, not of what the controller made of this run's timings (#337).
    gpu.pin_cloud_tier_to_machine();
    gpu.pin_gi_rays_to_machine();
    // The Primary image is under the Weather the flags say (#335): the clear sky unless asked.
    gpu.set_weather(settings.weather);
    gpu.set_water_time(settings.water_time);
    gpu.set_water_wind(settings.water_wind);
    gpu.pin_water_tier(settings.water_tier);
    gpu.pin_specular_tier(settings.specular_tier);
}

/// The GPU with the scene of a place, set up as the game draws it.
pub fn set_up(
    planet: &Planet,
    world: &World,
    found: &Found,
    settings: &Settings,
    scale: f32,
    store: &brick_store::BrickStore,
    scene: &render::Scene,
) -> Result<Placed, Box<dyn Error>> {
    let (w, h) = settings.size;
    let (position, target) = (found.camera.resolve(world), found.target.resolve(world));
    let (water_entries, water_bytes) = (store.water_len(), store.water_bytes());
    let drawn_bricks = (0..render::lod::LEVELS)
        .map(|l| scene.level_bricks(l))
        .sum();
    let scene_words = scene.used_words().unwrap_or_default();
    // The Reference at the output size, as the window's is (ADR 0005): an upscaled Primary is
    // scored against it pixel for pixel. At scale 1 the two sizes are the same.
    let mut gpu = Offscreen::with_full_reference(Resolution::scaled((w, h), scale), scene)?;
    dress(&mut gpu, settings);
    gpu.set_planet_radius(planet.sea_radius());
    gpu.set_falls(&brick_store::nearest_fall_feet(
        position,
        planet.map().mist_falls(),
        &machine::profile(),
    ));
    gpu.set_look(look(found));
    gpu.set_stages(stages(found));
    let camera = camera_of(position, target);
    match found.sun {
        Sun::From(d) => gpu.set_sun(
            render::Sun::new(norm(d).map(|c| c as f32), DEFAULT_ANGULAR_RADIUS)
                .expect("a direction"),
        ),
        Sun::Elevation(degrees) => gpu.set_sun(sun_at(&camera, degrees)),
        Sun::Day {
            time,
            moon,
            moon_bearing,
            look,
        } => {
            gpu.set_night_look(look);
            let latitude = render::daylight::latitude_degrees(camera.position);
            let fit = SkyFit::at_spawn(latitude);
            let sky = DaySky::on(&fit, time, settings.date, latitude);
            let frame = sky_frame(&camera, &sky, Some(moon_bearing));
            gpu.set_sky_frame(Some(frame));
            gpu.set_day_sky(sky, true);
            gpu.set_moon_body(Some(render::MoonBody {
                phase: moon.clamp(0.0, 1.0) as f32,
                ..sky.moon_body(&frame)
            }));
            eprintln!(
                "    sky at {:.1} h, latitude {latitude:.0}: sun {:+.0} deg, Moon {:+.0} deg, phase {moon}",
                time * 24.0,
                sky.sun_elevation_degrees(),
                sky.moon_elevation_degrees(),
            );
        }
    }
    Ok(Placed {
        gpu,
        camera,
        water_entries,
        water_bytes,
        drawn_bricks,
        scene_words,
    })
}

/// Builds the place of `found` and draws it twice: the Primary image, settled over the frames that
/// the window shows a view that has stopped over, and the Reference.
pub fn draw(
    builds: &mut Builds,
    planet: &Planet,
    world: &World,
    found: &Found,
    guard_first: usize,
    options: &Options,
    put: &Stamps,
) -> Result<Drawn, Box<dyn Error>> {
    let began = Instant::now();
    let Placed {
        mut gpu, camera, ..
    } = builds.place(
        planet,
        world,
        found,
        guard_first,
        &Settings::of(options),
        put,
        1.0,
        None,
    )?;
    eprintln!(
        "    place ready in {:.0} s; {}",
        began.elapsed().as_secs_f64(),
        gpu.gpu_info().name
    );
    gpu.reset_accumulation();
    let primary = still_settled(&mut gpu, &camera, options);
    let spp = if found.cave {
        options.spp * CAVE_SPP_FACTOR
    } else {
        options.spp
    };
    let reference = gpu.render_reference(&camera, spp);
    Ok(Drawn {
        primary,
        reference,
        seconds: began.elapsed().as_secs_f64(),
    })
}

/// Whether the shot `name` is one that `--shot` or `--only` asks for (all of them, if none is asked
/// for): the asked word is in its name (`canyon`) or in its folder's slug without the number
/// (`canyon-rim`, as `--only canyon-rim,cliff-coast` gives them).
fn wanted(only: &[String], name: &str) -> bool {
    only.is_empty()
        || only
            .iter()
            .any(|o| name.contains(o.as_str()) || slug(name).contains(o.as_str()))
}

fn slug(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Renders the tour, writes its images, `features.txt` and `tour.png`, and returns the sheet's
/// path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let began = Instant::now();
    std::fs::create_dir_all(&options.out)?;
    let (planet, guard_first, map_s) = if options.short {
        // The test Planet: the searches run on it as on the real one, and the images are of
        // whatever they find there.
        let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
        (Planet::new(map), crate::loader::GUARD_FIRST + 2, 0.0)
    } else {
        eprintln!("making the world map (about 25 s)...");
        let (map, took) = crate::world_map();
        (
            crate::planet_of(map),
            crate::loader::GUARD_FIRST,
            took.as_secs_f64(),
        )
    };
    let world = World::new(&planet, machine::bulk_threads());
    let t = Instant::now();
    // A shot keeps its place in the tour in its folder's name, whichever shots `--shot` asks for.
    let reports: Vec<(usize, Report)> = find(&world)
        .into_iter()
        .enumerate()
        .filter(|(_, r)| wanted(&options.only, r.name))
        .collect();
    let search_s = t.elapsed().as_secs_f64();
    if reports.is_empty() {
        return Err(format!("no shot has {:?} in its name", options.only).into());
    }
    let report = lines(&reports.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>());
    for line in &report {
        eprintln!("{line}");
    }
    eprintln!(
        "the searches took {search_s:.1} s on {} threads",
        world.threads
    );
    std::fs::write(options.out.join("features.txt"), report.join("\n") + "\n")?;

    let mut rows = Vec::new();
    let mut drawn_s = 0.0;
    let mut builds = Builds::default();
    let (mut found_count, mut missing_count) = (0, 0);
    for (n, r) in &reports {
        let mut label = vec![
            (Tone::Heading, r.name.to_string()),
            (Tone::Text, r.subject.to_string()),
        ];
        let mut image = None;
        match &r.found {
            Ok(found) => {
                found_count += 1;
                eprintln!("[{n}] {}: building the place", r.name);
                let drawn = draw(
                    &mut builds,
                    &planet,
                    &world,
                    found,
                    guard_first,
                    options,
                    &Stamps::default(),
                )?;
                eprintln!("[{n}] {}: done in {:.0} s", r.name, drawn.seconds);
                drawn_s += drawn.seconds;
                let dir = format!("{n:02}-{}", slug(r.name));
                std::fs::create_dir_all(options.out.join(&dir))?;
                write_png(
                    &options.out.join(&dir).join("primary-settled.png"),
                    &drawn.primary,
                )?;
                write_png(
                    &options.out.join(&dir).join("reference.png"),
                    &drawn.reference,
                )?;
                label.push((Tone::Text, format!("found: {}", found.note)));
                label.push((Tone::Text, format!("drawn in {:.0} s", drawn.seconds)));
                image = Some(drawn.primary);
            }
            Err(why) => {
                missing_count += 1;
                label.push((Tone::Missing, format!("MISSING: {why}")));
            }
        }
        rows.push(Row { label, image });
    }
    let (w, h) = options.size;
    let total = began.elapsed().as_secs_f64();
    let mut head = String::new();
    let _ = write!(
        head,
        "world map {map_s:.0} s, searches {search_s:.1} s on {} threads, places and images {drawn_s:.0} s, the tour {total:.0} s",
        world.threads
    );
    let title = vec![
        format!(
            "Look-dev tour (#288): {found_count} of {} shots found, {missing_count} missing",
            reports.len()
        ),
        format!(
            "{w}x{h}, the Primary image settled over {} frames; the Reference ({} spp) is beside it in each shot's folder",
            settle_frames(options),
            options.spp
        ),
        head,
    ];
    let sheet = contact_sheet(&title, &rows, 560, 640);
    let path = options.out.join("tour.png");
    write_png(&path, &sheet)?;
    eprintln!("wrote {} ({total:.0} s)", path.display());
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bench::lookdev::tour::Spot;

    fn found(sun: Sun) -> Found {
        Found {
            note: String::new(),
            camera: Spot::At([0.0, 0.0, 1.0]),
            target: Spot::At([0.0; 3]),
            site: Spot::At([0.0; 3]),
            sun,
            cave: false,
        }
    }

    #[test]
    fn only_picks_shots_by_a_word_of_their_name_or_by_their_folders_slug() {
        let ask = |words: &[&str]| -> Vec<String> { words.iter().map(|w| w.to_string()).collect() };
        for name in ["canyon rim", "cliff coast", "orbit"] {
            assert!(wanted(&[], name), "none asked is all");
        }
        let two = ask(&["canyon-rim", "cliff-coast"]);
        assert!(wanted(&two, "canyon rim") && wanted(&two, "cliff coast"));
        assert!(!wanted(&two, "orbit") && !wanted(&two, "plateau edge"));
        // `--shot canyon` still works, and a slug of a name with a comma has two dashes.
        assert!(wanted(&ask(&["canyon"]), "canyon rim"));
        assert!(wanted(&ask(&["range--noon"]), "greatest range, noon"));
        assert!(!wanted(&ask(&["range--noon"]), "greatest range, dusk"));
    }

    #[test]
    fn a_ground_shot_has_the_games_look_untouched() {
        assert_eq!(look(&found(Sun::Elevation(60.0))), Look::PHYSICAL);
    }

    #[test]
    fn the_orbit_has_a_dimmer_sun_and_a_fixed_exposure() {
        let orbit = found(Sun::From([0.0, 0.0, 1.0]));
        let dim = look(&orbit);
        let game = Look::PHYSICAL;
        assert!(dim.sun[0] < game.sun[0] / 4.0);
        let (air, game_air) = (dim.atmosphere.unwrap(), game.atmosphere.unwrap());
        assert!(air.sun_light[0] < game_air.sun_light[0] / 4.0);
        assert_eq!(air.mie_scattering, game_air.mie_scattering);
        let fixed = stages(&orbit);
        assert!(!fixed.exposure && !fixed.bloom);
        let ground = stages(&found(Sun::Elevation(60.0)));
        assert!(ground.exposure && ground.bloom);
    }

    /// The tour on the test Planet, small, as the other look-dev sheets' smoke test is: it needs a
    /// GPU (lavapipe in CI), so `windows-tests` skips it by name. The real Planet's shots are the
    /// 4090's.
    #[test]
    fn a_short_tour_writes_the_sheet_the_report_and_an_image_for_each_shot_it_draws() {
        use crate::bench::lookdev::run::parse;
        let out = std::env::temp_dir().join(format!("tour-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let args = ["--out", out.to_str().unwrap(), "--tour", "--short"]
            .into_iter()
            .chain([
                "--shot",
                "orbit",
                "--shot",
                "range, noon",
                "--shot",
                "volcano",
            ])
            .map(String::from);
        let options = parse(args).unwrap();
        let sheet = run(&options).unwrap();
        assert_eq!(sheet, out.join("tour.png"));
        let decoded = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(&sheet).unwrap(),
        ))
        .read_info()
        .unwrap();
        let info = decoded.info();
        // The title, a row for each of the two shots (a missing one has no image), and the
        // label's column beside the image's.
        assert!(
            info.width > 64 && info.height > 3 * 36,
            "{}x{}",
            info.width,
            info.height
        );
        let features = std::fs::read_to_string(out.join("features.txt")).unwrap();
        let lines: Vec<&str> = features.lines().collect();
        assert_eq!(lines.len(), 3, "{features}");
        assert!(lines[0].starts_with("found orbit: "), "{features}");
        assert!(
            lines[1].starts_with("found greatest range, noon: "),
            "{features}"
        );
        assert!(lines[2].starts_with("MISSING volcano: "), "{features}");
        // Each shot that was found is in a folder, as a Primary image and a Reference of the size
        // asked for; the one that was not has none.
        for dir in ["00-orbit"] {
            for file in ["primary-settled.png", "reference.png"] {
                let path = out.join(dir).join(file);
                let image =
                    png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()))
                        .read_info()
                        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                assert_eq!(
                    (image.info().width, image.info().height),
                    (64, 36),
                    "{dir}/{file}"
                );
            }
        }
        assert!(!out.join("09-volcano").exists());
        // The orbit's folder is the only one.
        assert_eq!(
            std::fs::read_dir(&out).unwrap().count(),
            4,
            "{:?}",
            std::fs::read_dir(&out).unwrap().collect::<Vec<_>>()
        );
        let _ = std::fs::remove_dir_all(&out);
    }
}
