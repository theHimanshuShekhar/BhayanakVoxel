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
use render::lod::Bands;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Image, Look, Offscreen, Resolution, Stages};

use super::sheet::{Row, Tone, contact_sheet};
use super::world::{World, norm};
use super::{Found, Report, Sun, find};
use crate::bench::caves;
use crate::bench::lookdev::run::{CAVE_SPP_FACTOR, Options, ring, settle_frames, sun_at};
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;

/// How much of the air's thick low Mie layer a shot keeps (see [`look`]), and the gradient
/// fallback's haze: the Mie layer is a 35 m layer that is opaque to a ground-level ray within about
/// 400 m, which is right for a forest floor and wrong for a range 20 km away, so a shot thins it by
/// its share of the prototype's #246 settings. The extra haze is the game's picked D layer
/// (#422: 1 km scale height, 18 km midday half-fade), clear enough for the ground shots as it is;
/// orbit keeps none of it. `HAZE_SCALE` only scales the unused gradient look's haze, which the
/// atmosphere replaces.
const HAZE_SCALE: f32 = 0.3;
const MIE_SCALE: f32 = 0.7;

/// How much of the sun's light the orbit has: from space most of the frame is black, which the
/// auto-exposure would meter as dark and open up until the Planet is white, so the orbit is shot at
/// a fixed exposure, with a dimmer sun to match it.
const ORBIT_LIGHT: f32 = 0.2;

/// The look of a shot: the game's hero light B, with the exposure the tour sets for itself
/// (spec's decision 9) and the thick low Mie layer thinned by the shot's share;
/// the extra haze is the game's D layer as it is, and none from orbit. By the look's own settings
/// and no change to a shader.
pub fn look(found: &Found, untinted: bool) -> Look {
    let base = if untinted {
        Look::HERO_B_UNTINTED
    } else {
        Look::HERO_B
    };
    let Some(haze) = found.haze else {
        return base;
    };
    let light = if matches!(found.sun, Sun::From(_)) {
        ORBIT_LIGHT
    } else {
        1.0
    };
    let mut air = base.atmosphere.expect("hero light B has an atmosphere");
    if haze <= 0.0 {
        for key in &mut air.tint.keys {
            key.haze_visibility = 0.0;
        }
    }
    air.sun_light = air.sun_light.map(|c| c * light);
    if haze > 0.0 {
        let mie = (haze * MIE_SCALE).min(1.0);
        air.mie_scattering = air.mie_scattering.map(|c| c * mie);
        air.mie_absorption = air.mie_absorption.map(|c| c * mie);
    }
    Look {
        haze_per_metre: base.haze_per_metre * haze * HAZE_SCALE,
        sun: base.sun.map(|c| c * light),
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
#[derive(Clone, Copy)]
pub struct Settings {
    pub size: (u32, u32),
    pub weather: render::Weather,
    pub water_time: f64,
    pub water_wind: Option<[f32; 3]>,
    pub water_tier: Option<render::WaterTier>,
    pub untinted: bool,
    pub d0_shift: u32,
}

impl Settings {
    fn of(options: &Options) -> Self {
        Self {
            size: options.size,
            weather: options.weather,
            water_time: options.water_time,
            water_wind: options.water_wind,
            water_tier: options.water_tier,
            untinted: options.untinted,
            d0_shift: options.d0_shift,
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
pub fn build(
    planet: &Planet,
    world: &World,
    found: &Found,
    guard_first: usize,
    settings: &Settings,
) -> Result<(brick_store::BrickStore, render::Scene), Box<dyn Error>> {
    let size = settings.size;
    let d0 =
        f64::from(size.1) / (2.0 * 35f64.to_radians().tan()) / f64::from(1u32 << settings.d0_shift);
    let site = found.site.resolve(world);
    let mut store = planet.crust_around(site, ring(), crate::RING_LEVELS - 1);
    crate::loader::hold_guard(&mut store, planet, guard_first);
    let mut scene = crate::planet_scene(&store, site, Bands::with_d0(d0), planet.max_radius())?;
    caves::fill(&mut scene, &mut store, site)?;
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
    let (w, h) = settings.size;
    let (position, target) = (found.camera.resolve(world), found.target.resolve(world));
    let (store, scene) = build(planet, world, found, guard_first, settings)?;
    let (water_entries, water_bytes) = (store.water_len(), store.water_bytes());
    let drawn_bricks = (0..render::lod::LEVELS)
        .map(|l| scene.level_bricks(l))
        .sum();
    let scene_words = scene.used_words().unwrap_or_default();
    let mut gpu = Offscreen::with_resolution(Resolution::native(w, h), &scene)?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_planet_radius(planet.sea_radius());
    // Kept pictures are of the machine's ceiling, not of what the controller made of this run's timings (#337).
    gpu.pin_cloud_tier_to_machine();
    // The Primary image is under the Weather the flags say (#335): the clear sky unless asked.
    gpu.set_weather(settings.weather);
    gpu.set_water_time(settings.water_time);
    gpu.set_water_wind(settings.water_wind);
    gpu.pin_water_tier(settings.water_tier);
    gpu.set_look(look(found, settings.untinted));
    gpu.set_stages(stages(found));
    let key = Keyframe { position, target };
    let camera = CameraPath::new(vec![key, key]).radial().camera_at(0, 1);
    gpu.set_sun(match found.sun {
        Sun::From(d) => render::Sun::new(norm(d).map(|c| c as f32), DEFAULT_ANGULAR_RADIUS)
            .expect("a direction"),
        Sun::Elevation(degrees) => sun_at(&camera, degrees),
    });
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
    planet: &Planet,
    world: &World,
    found: &Found,
    guard_first: usize,
    options: &Options,
) -> Result<Drawn, Box<dyn Error>> {
    let began = Instant::now();
    let Placed {
        mut gpu, camera, ..
    } = place(planet, world, found, guard_first, &Settings::of(options))?;
    eprintln!(
        "    place ready in {:.0} s; {}",
        began.elapsed().as_secs_f64(),
        gpu.gpu_info().name
    );
    gpu.reset_accumulation();
    let mut primary = gpu.render_upscaled(&camera);
    for _ in 1..settle_frames(options) {
        primary = gpu.render_upscaled(&camera);
    }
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
                let drawn = draw(&planet, &world, found, guard_first, options)?;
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

    fn found(haze: Option<f32>, sun: Sun) -> Found {
        Found {
            note: String::new(),
            camera: Spot::At([0.0, 0.0, 1.0]),
            target: Spot::At([0.0; 3]),
            site: Spot::At([0.0; 3]),
            sun,
            haze,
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
    fn a_shot_with_no_haze_setting_has_the_games_look_untouched() {
        let cave = found(None, Sun::Elevation(60.0));
        assert_eq!(look(&cave, false), Look::HERO_B);
        assert_eq!(look(&cave, true), Look::HERO_B_UNTINTED);
    }

    #[test]
    fn the_ground_shots_keep_the_games_extra_haze_and_thin_the_thick_mie_layer() {
        let vista = look(&found(Some(0.0075), Sun::Elevation(60.0)), false);
        let game = Look::HERO_B;
        // The unused gradient fallback's haze is still thinned for the look's old path.
        assert!(vista.haze_per_metre < game.haze_per_metre / 100.0);
        let (air, game_air) = (vista.atmosphere.unwrap(), game.atmosphere.unwrap());
        // The game's picked extra haze (D) is kept as it is; the thick 35 m Mie layer is thinned,
        // and nothing else of the atmosphere is touched: the sun's colour, the sky's tint.
        for (a, b) in air.tint.keys.iter().zip(&game_air.tint.keys) {
            assert_eq!(a.haze_visibility, b.haze_visibility);
            assert_eq!(a.haze_height, b.haze_height);
            assert_eq!(a.haze_cool, b.haze_cool);
            assert_eq!(a.haze_far, b.haze_far);
            assert_eq!(a.sky_horizon, b.sky_horizon);
        }
        assert!(air.mie_scattering[0] < game_air.mie_scattering[0] / 100.0);
        assert_eq!(air.sun_light, game_air.sun_light);
        assert_eq!(air.rayleigh, game_air.rayleigh);
        // Eye height in a valley still has the gradient fallback's more haze than a vista.
        let valley = look(&found(Some(0.015), Sun::Elevation(60.0)), false);
        assert!(valley.haze_per_metre > vista.haze_per_metre);
        assert!(valley.haze_per_metre < game.haze_per_metre / 50.0);
    }

    #[test]
    fn the_orbit_has_no_haze_a_dimmer_sun_and_a_fixed_exposure() {
        let orbit = found(Some(0.0), Sun::From([0.0, 0.0, 1.0]));
        let thin = look(&orbit, false);
        assert_eq!(thin.haze_per_metre, 0.0);
        assert!(thin.sun[0] < Look::HERO_B.sun[0] / 4.0);
        assert!(
            thin.atmosphere
                .unwrap()
                .tint
                .keys
                .iter()
                .all(|k| k.haze_visibility == 0.0)
        );
        let fixed = stages(&orbit);
        assert!(!fixed.exposure && !fixed.bloom);
        let ground = stages(&found(Some(0.01), Sun::Elevation(60.0)));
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
