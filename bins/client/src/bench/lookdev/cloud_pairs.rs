//! The clouds' look pictures (#338, slice 1d of `docs/clouds.md`): `client lookdev --out DIR --clouds`
//! draws the Primary view of the bench's cloud cases (and a few more views from the ground and at
//! altitude) at the machine's ceiling, as the game draws them: the game's look (hero light B and the
//! hazy, pastel sky), the Weather's time held at 0.
//!
//! **Before and after.** The owner judges the look by eye and there is no automatic gate (#328), so
//! the pictures come in pairs: run it on the code as it was, and again on the change with
//! `--compare BEFORE_DIR`, and `index.html` shows each view's before beside its after. The kept
//! pictures are of a held Weather, so a run on the same machine draws the same bytes, and every picture
//! starts the cloud pass over ([`render::Offscreen::reset_accumulation`]: the frame counter, the history, the
//! shadow map and the density cache, which the first frame fills whole), so the clouds of a view are of
//! its own time and place and not of the views drawn before it. What is left of one view in the next is
//! the renderer's world-space radiance cache (a view drawn alone differs from the same view in a whole run by
//! up to 15 levels of 255 by day and 50 at night, with the sky clear as well). It is not a bench mode: nothing here is timed.
//!
//! **The ground is the real Planet's** (the world map is made, about 25 s, and the level 0 ring is
//! built round the Spawn), so a cloud has a land to shade and a horizon to stand on. Each view is a
//! bench case's regime, cover, height and pitch at the Spawn, looking west by default (`--look` says another bearing): the height is over the
//! ground from the ground and over sea level at altitude (the layers' altitudes are over sea level).
//! The sun is the tour's, 70 degrees to the left of where the camera looks: 8 degrees up (the hero
//! light, the look that is kept), 60 degrees up (noon) and the world clock's night (the day sheet's, with the moon); the haze is the tour's for the height.

use std::error::Error;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::daylight::{PINNED_DATE, SkyFit};
use render::{DaySky, Regime, Weather};

use super::at::{self, Shot};
use super::run::{Options, sky_frame, sun_at};
use super::tour::{self, Settings, World};
use crate::bench::clouds::{CASES, Case, weather_of};
use crate::bench::path::{CameraPath, Keyframe};
use crate::bench::write_png;
use crate::showcase::places::PlanetPlaces;
use crate::showcase::script::{self, Spot};

/// The direction the views look in (west: the Spawn's sky there has clouds of every size over the land), degrees clockwise from north unless `--look BEARING` says another.
const BEARING: f64 = 270.0;

/// A light of the pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Light {
    /// The tour's sun this many degrees up (the hero light of the art direction, and noon).
    Sun(f64),
    /// The world clock's night at the Spawn on the pinned date (the day sheet's, 0.92 of the day): the
    /// moon, the stars and the violet sky, with the view turned to the moon.
    Night,
}

/// The sun's elevation the hero shot's look and place are made for.
const HERO_ELEVATION: f64 = 8.0;

/// The lights of the pictures, and the name each one's files have.
const LIGHTS: [(&str, Light); 3] = [
    ("hero", Light::Sun(HERO_ELEVATION)),
    ("noon", Light::Sun(60.0)),
    ("night", Light::Night),
];

fn bearing_of(options: &Options) -> f64 {
    options.at.bearing().unwrap_or(BEARING)
}

/// The night's time of day, as the day sheet's.
const NIGHT_TIME: f64 = 0.92;
/// A view whose camera is at least this high is at altitude: its height is over sea level.
const ALTITUDE_M: f64 = 300.0;

/// A view of the pictures: the bench's case of that name, or one of the added ones below.
#[derive(Clone, Copy, Debug)]
pub struct View {
    pub name: &'static str,
    /// Standing on the ground or at altitude, for the sheet's grouping.
    pub altitude: bool,
    pub case: Case,
}

const fn extra(
    name: &'static str,
    regime: Regime,
    cover: Option<f32>,
    height_m: f64,
    pitch_deg: f64,
) -> Case {
    Case {
        name,
        regime,
        cover,
        height_m,
        pitch_deg,
    }
}

/// The views: the bench's `broken-cumulus`, `overcast`, `towers` (from the ground), `inside`, `gap`
/// and `peak` (at altitude), and the cumulus and the towers seen low over the horizon and from above
/// their tops.
pub fn views() -> Vec<View> {
    let bench = |name: &str| *CASES.iter().find(|c| c.name == name).expect("a bench case");
    let at = |name: &'static str, case: Case| View {
        name,
        altitude: case.height_m >= ALTITUDE_M,
        case,
    };
    vec![
        at("broken-cumulus", bench("broken-cumulus")),
        at(
            "cumulus-horizon",
            extra("cumulus-horizon", Regime::Cumulus, None, 2.0, 3.0),
        ),
        at("overcast", bench("overcast")),
        at("inside", bench("inside")),
        at("towers", bench("towers")),
        at(
            "cumulus-above",
            extra("cumulus-above", Regime::Cumulus, None, 2000.0, -2.0),
        ),
        at(
            "cumulus-below",
            extra("cumulus-below", Regime::Cumulus, None, 400.0, 6.0),
        ),
        at("gap", bench("gap")),
        at(
            "towers-above",
            extra("towers-above", Regime::Tower, Some(0.5), 3000.0, 4.0),
        ),
        at("peak", bench("peak")),
    ]
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / n)
}

/// The shot of a view at the Spawn (`lat`, `lon`) under a sun `elevation` degrees up.
fn shot_of(view: &View, lat: f64, lon: f64, bearing: f64, elevation: f64) -> Shot {
    Shot {
        name: Some(format!("{} ({})", view.name, elevation)),
        at: Spot {
            lat: Some(lat),
            lon: Some(lon),
            height: Some(view.case.height_m),
            from: view.altitude.then(|| "sea".to_string()),
            ..Spot::default()
        },
        time: None,
        moon: None,
        moon_bearing: None,
        lamps: Vec::new(),
        night: at::Night::default(),
        look: Spot {
            bearing: Some(bearing),
            pitch: Some(view.case.pitch_deg),
            ..Spot::default()
        },
        sun: Some(elevation),
        cubes: Vec::new(),
        tunnel: false,
        spawn: false,
    }
}

/// Draws the views and writes `NAME-LIGHT.png` for each, and `index.html`.
pub fn run(options: &Options) -> Result<(), Box<dyn Error>> {
    let began = Instant::now();
    std::fs::create_dir_all(&options.out)?;
    let (planet, guard_first) = if options.short {
        let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
        (Planet::new(map), crate::loader::GUARD_FIRST + 2)
    } else {
        eprintln!("making the 320 km world map (about 25 s)...");
        (
            crate::planet_of(crate::world_map().0),
            crate::loader::GUARD_FIRST,
        )
    };
    let world = World::new(&planet, machine::bulk_threads());
    let places = PlanetPlaces::new(&world, false);
    let (lat, lon) = script::lat_lon(unit(planet.spawn()));
    let bearing = bearing_of(options);
    // `--shot NAME`: only the views with NAME in theirs.
    let fit = SkyFit::at_spawn(lat);
    let all = views();
    // The place is the first view's of all of them, so a `--shot` subset has the ground that a whole run has.
    let anchor = all[0];
    let views: Vec<View> = all
        .into_iter()
        .filter(|v| {
            options.only.is_empty() || options.only.iter().any(|o| v.name.contains(o.as_str()))
        })
        .collect();
    if views.is_empty() {
        return Err(format!("no view has {:?} in its name", options.only).into());
    }
    // The place is built once, at the Spawn on the ground (the anchor): the others are cameras
    // over it, in the same scene, so the level 0 ring and the bands are the same in every picture.
    let found_of = |view: &View, elevation: f64| {
        at::found(&shot_of(view, lat, lon, bearing, elevation), &places)
            .map_err(|e| format!("{}: {e}", view.name))
    };
    let first = found_of(&anchor, HERO_ELEVATION)?;
    let settings = Settings {
        size: options.size,
        weather: Weather::Clear,
        water_time: 0.0,
        water_wind: None,
        water_tier: None,
        specular_tier: None,
        d0_shift: options.d0_shift,
        date: options.date,
        short: options.short,
    };
    let t = Instant::now();
    let mut gpu = tour::place(&planet, &world, &first, guard_first, &settings)?.gpu;
    eprintln!(
        "clouds: the look pictures, {}x{}, on {}: the place at the Spawn ({lat:.1}, {lon:.1}), looking {bearing:.0} deg, ready in {:.0} s (the tier: {:?})",
        options.size.0,
        options.size.1,
        gpu.gpu_info().name,
        t.elapsed().as_secs_f64(),
        gpu.cloud_tier()
    );
    let mut rows: Vec<(View, Vec<(&'static str, String)>)> = Vec::new();
    for view in views {
        gpu.set_weather(weather_of(&view.case));
        let mut files = Vec::new();
        for (light, kind) in LIGHTS {
            let t = Instant::now();
            // The night is lit by the sky of the clock and not by a sun: its look is the hero shot's.
            let found = found_of(
                &view,
                match kind {
                    Light::Sun(elevation) => elevation,
                    Light::Night => HERO_ELEVATION,
                },
            )?;
            let key = Keyframe {
                position: found.camera.resolve(&world),
                target: found.target.resolve(&world),
            };
            let camera = CameraPath::new(vec![key, key]).radial().camera_at(0, 1);
            gpu.set_look(tour::look(&found));
            match kind {
                Light::Sun(elevation) => {
                    gpu.set_sky_frame(None);
                    gpu.set_sun(sun_at(&camera, elevation));
                }
                Light::Night => {
                    let sky = DaySky::on(&fit, NIGHT_TIME, PINNED_DATE, lat);
                    gpu.set_sky_frame(Some(sky_frame(&camera, &sky, Some(25.0))));
                    gpu.set_day_sky(sky, true);
                }
            }
            gpu.reset_accumulation();
            // One frame with nothing carried over sets the exposure at once; then the view settles
            // as a window's does over a camera that has stopped.
            gpu.render(&camera);
            let image = super::run::still_settled(&mut gpu, &camera, options);
            let file = format!("{}-{light}.png", view.name);
            write_png(&options.out.join(&file), &image)?;
            eprintln!(
                "  {}, {light}: {:.1} s",
                view.name,
                t.elapsed().as_secs_f64()
            );
            files.push((light, file));
        }
        rows.push((view, files));
    }
    gpu.set_weather(Weather::Clear);
    let took = began.elapsed();
    write_sheet(&options.out, &rows, options, took.as_secs_f64())?;
    eprintln!(
        "wrote {} pictures and index.html in {:.0} s",
        rows.iter().map(|r| r.1.len()).sum::<usize>(),
        took.as_secs_f64()
    );
    Ok(())
}

fn write_sheet(
    out: &Path,
    rows: &[(View, Vec<(&'static str, String)>)],
    options: &Options,
    seconds: f64,
) -> Result<(), Box<dyn Error>> {
    let before = options.compare.as_deref();
    let mut html = String::new();
    html.push_str(
        "<!doctype html><meta charset=utf-8><title>look-dev: the clouds (#338)</title>\
         <style>body{font:14px system-ui;margin:1.5em;background:#16171a;color:#ddd}\
         h1{font-weight:600}h2{font-weight:500;margin-top:1.6em}p.d{max-width:100ch;color:#aaa}\
         table{border-collapse:collapse}td{vertical-align:top;padding:4px 6px;border-top:1px solid #444}\
         td.name{max-width:210px;font-size:12px;color:#aaa}td.name b{color:#ddd;font-size:15px}\
         img{display:block;width:560px;height:auto}</style>",
    );
    let (w, h) = options.size;
    let bearing = bearing_of(options);
    let _ = write!(
        html,
        "<h1>The clouds' look (#338)</h1><p class=d>The Primary view at {w}&times;{h} at the machine's \
         ceiling over the real Planet at the Spawn, looking {bearing:.0}&deg; (clockwise from north), the game's look, the Weather's time held at 0, \
         the sun 8&deg; up (the hero light), 60&deg; up (noon) and the world clock's night with the moon (the day sheet's), 70&deg; left of where the camera looks. {} Took {seconds:.0} s.</p>",
        if before.is_some() {
            "Each row is a view: the picture before, then after."
        } else {
            "Each row is a view."
        }
    );
    for altitude in [false, true] {
        let _ = write!(
            html,
            "<h2>{}</h2><table>",
            if altitude {
                "At altitude"
            } else {
                "From the ground"
            }
        );
        for (view, files) in rows.iter().filter(|r| r.0.altitude == altitude) {
            let c = &view.case;
            for (n, (light, file)) in files.iter().enumerate() {
                html.push_str("<tr>");
                if n == 0 {
                    let _ = write!(
                        html,
                        "<td class=name rowspan={}><b>{}</b><br>{}, cover {}, {} m up, {}&deg; pitch</td>",
                        files.len(),
                        view.name,
                        c.regime.name(),
                        c.cover.unwrap_or(c.regime.default_cover()),
                        c.height_m,
                        c.pitch_deg
                    );
                }
                if let Some(dir) = before {
                    if dir.join(file).exists() {
                        let _ = write!(
                            html,
                            "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a>before &mdash; {1}</td>",
                            relative(out, dir, file),
                            light
                        );
                    } else {
                        let _ = write!(html, "<td>no before picture of {file}</td>");
                    }
                }
                let _ = write!(
                    html,
                    "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a>{1} &mdash; {2}</td>",
                    file,
                    if before.is_some() { "after" } else { "" },
                    light
                );
                html.push_str("</tr>");
            }
        }
        html.push_str("</table>");
    }
    std::fs::write(out.join("index.html"), html)?;
    Ok(())
}

/// `dir/file` as a link from a page in `out`.
fn relative(out: &Path, dir: &Path, file: &str) -> String {
    let abs = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let (out, dir) = (abs(out), abs(dir));
    // The same parent is the usual case: `../before/file`.
    match (out.parent(), dir.parent(), dir.file_name()) {
        (Some(a), Some(b), Some(name)) if a == b => {
            format!("../{}/{file}", name.to_string_lossy())
        }
        _ => format!(
            "file:///{}/{file}",
            dir.to_string_lossy()
                .replace('\\', "/")
                .trim_start_matches("//?/")
                .trim_matches('/')
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_views_are_the_benchs_cases_and_the_added_ones_and_each_is_from_where_it_says() {
        let views = views();
        let names: Vec<&str> = views.iter().map(|v| v.name).collect();
        // Every one of the owner's four cases is there, from the ground and at altitude, and inside a
        // cloud.
        for case in [
            "broken-cumulus",
            "towers",
            "gap",
            "overcast",
            "inside",
            "peak",
        ] {
            assert!(names.contains(&case), "{case}");
        }
        assert!(views.iter().any(|v| !v.altitude) && views.iter().any(|v| v.altitude));
        let mut unique = names.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "names are file names");
        for v in &views {
            // From the ground is under the lowest layer, at altitude is not.
            assert_eq!(v.altitude, v.case.height_m >= ALTITUDE_M, "{}", v.name);
        }
    }

    #[test]
    fn the_pictures_are_of_the_hero_light_noon_and_night() {
        assert_eq!(LIGHTS[0], ("hero", Light::Sun(HERO_ELEVATION)));
        assert_eq!(LIGHTS[1].1, Light::Sun(60.0));
        assert_eq!(LIGHTS[2].1, Light::Night);
    }

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_clouds_flag_is_a_sheet_of_its_own_and_takes_a_bearing() {
        let o =
            super::super::run::parse(args(&["--out", "d", "--clouds", "--look", "90"])).unwrap();
        assert!(o.clouds && !o.tour && !o.day);
        assert_eq!(o.at.bearing(), Some(90.0));
        assert!(!o.at.is_asked(), "--look alone asks for no place");
        assert_eq!(
            super::super::run::parse(args(&["--out", "d", "--clouds"]))
                .unwrap()
                .at
                .bearing(),
            None
        );
        for other in ["--tour", "--atmosphere", "--day", "--gi"] {
            let e = super::super::run::parse(args(&["--out", "d", "--clouds", other])).unwrap_err();
            assert!(e.contains("--clouds is a sheet of its own"), "{other}: {e}");
        }
        assert!(
            super::super::run::parse(args(&["--out", "d", "--clouds", "--at", "1,2"])).is_err()
        );
    }

    /// A short run (the test Planet, tiny images) draws each light of a view, writes a sheet that names
    /// every picture, and with a folder to compare with shows each beside its before.
    #[test]
    fn a_short_run_writes_a_picture_for_each_light_and_a_sheet_that_pairs_them() {
        let out = std::env::temp_dir().join(format!("cloud-pairs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let (before, after) = (out.join("before"), out.join("after"));
        let run = |dir: &Path, compare: Option<&Path>| {
            let mut a = vec![
                "--out",
                dir.to_str().unwrap(),
                "--clouds",
                "--short",
                "--shot",
                "broken",
            ];
            if let Some(c) = compare {
                a.extend(["--compare", c.to_str().unwrap()]);
            }
            run(&super::super::run::parse(args(&a)).unwrap()).unwrap();
        };
        run(&before, None);
        run(&after, Some(&before));
        for (name, _) in LIGHTS {
            let mut drawn = Vec::new();
            for dir in [&before, &after] {
                let bytes = std::fs::read(dir.join(format!("broken-cumulus-{name}.png"))).unwrap();
                let reader = png::Decoder::new(std::io::Cursor::new(&bytes))
                    .read_info()
                    .unwrap();
                assert_eq!((reader.info().width, reader.info().height), (64, 36));
                drawn.push(bytes);
            }
            assert_eq!(
                drawn[0], drawn[1],
                "{name}: the same view and light drawn again is the same picture"
            );
        }
        let html = std::fs::read_to_string(after.join("index.html")).unwrap();
        assert_eq!(
            html.matches("before &mdash;").count(),
            LIGHTS.len(),
            "{html}"
        );
        assert_eq!(html.matches("after &mdash;").count(), LIGHTS.len());
        assert!(
            html.contains("looking 270&deg;"),
            "the bearing used is named: {html}"
        );
        let _ = std::fs::remove_dir_all(&out);
    }
}
