//! Look-dev shots by coordinates (#364): `client lookdev --out DIR --at LAT,LON[,HEIGHT] [--look
//! BEARING[,PITCH]]`, or a shot list (`--shots FILE.toml`), draw the Primary image (settled) and the
//! Reference at any place of the Planet, as the tour draws its found ones ([`super::tour::draw`]):
//! the level 0 ring built round the camera, the Guard, the game's look.
//!
//! - `--at LAT,LON[,HEIGHT]`: degrees, degrees and metres over the ground (default 2 m, eye height); `--from
//!   sea` makes the height over sea level.
//! - `--at-brick X,Y,Z[,HEIGHT]`: the place under a brick coordinate of the client's Planet: the brick's
//!   direction from the Planet's centre, at a height over the ground there. (The generator's golden bricks
//!   are of the golden test's own seed, not this Planet's.) The three sites of `lookdev-sites.toml` are
//!   found on the client's map by `tour/sites.rs`.
//! - `--look BEARING[,PITCH]`: degrees clockwise from north and degrees up (default: north, level at eye
//!   height, 25 degrees down from 300 m up).
//! - `--sun DEGREES`: the sun's elevation (default 60, the tour's noon).
//!
//! A shot list is TOML: `[[shot]]` with `name`, `at` and `look` as in `docs/showcase.md` (a `brick` or
//! `voxel` here is the direction, and takes a `height`), and optionally `sun`. A night shot gives a
//! `time` of day instead, and may give the `moon`'s phase, its `moon_bearing`, `lamps` and a `night`
//! look variant (`{ limit, violet, mute, glow }`) (#490). A shot may also put `cubes` of a
//! Material on the ground, stand in the cave with `tunnel = true` or at the Spawn with
//! `spawn = true` (#489).
//!
//! - `--scores`: each shot is drawn at the game's render scale, walked and scored against the
//!   Reference ([`super::close`]), in `scores.md` and `scores.json`.

use std::error::Error;
use std::path::PathBuf;
use std::time::Instant;

use brick_store::BRICK_SIZE;
use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use serde::Deserialize;

use super::close;
use super::run::{CAVE_SPP_FACTOR, Options};
use super::stamps::Cube;
use super::tour::{
    Builds, Found, Row, Settings, Spot as TourSpot, Stamps, Sun, Tone, World, camera_of,
    contact_sheet, draw,
};
use crate::bench::{caves, write_png};
use crate::showcase::places::PlanetPlaces;
use crate::showcase::script::{self, Places, Spot};

/// The tour's noon.
const NOON: f64 = 60.0;
/// Where a night shot turns the Moon to unless it says: in view, to the side.
const MOON_BEARING: f64 = 25.0;
/// Metres at which a camera is "at eye height", and so looks level, not down.
const EYE_BELOW: f64 = 300.0;

/// A shot, as the list or the flags say it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Shot {
    pub name: Option<String>,
    /// The plain words for a person (the test set, #828).
    pub title: Option<String>,
    /// A scene built by code, in place of a place of the Planet (the test set only).
    pub scene: Option<super::scenes::Kind>,
    /// In the test set's named small set.
    #[serde(default)]
    pub small: bool,
    /// A view into or in a cave: its Reference takes more samples.
    #[serde(default)]
    pub cave: bool,
    #[serde(default)]
    pub at: Spot,
    #[serde(default)]
    pub look: Spot,
    pub sun: Option<f64>,
    /// The World clock's time of day (0 is midnight, 0.5 noon): the shot is drawn under that sky,
    /// its sun, Moon, night and stars (#490), in place of `sun`.
    pub time: Option<f64>,
    /// The Moon's lit fraction, 0 (new) to 1 (full, the default). With `time` only.
    pub moon: Option<f64>,
    /// Degrees to the right of the way the camera looks that the Moon is turned to (default 25).
    /// With `time` only.
    pub moon_bearing: Option<f64>,
    /// Warm lamps on posts, each `[ahead, right]` in metres from the camera over the ground.
    #[serde(default)]
    pub lamps: Vec<[f64; 2]>,
    /// A variant of the night look ([`render::night::NightLook`]); what it leaves out is the
    /// game's. With `time` only.
    #[serde(default)]
    pub night: Night,
    /// Cubes of a Material on the ground, for the faces of blocks.
    #[serde(default)]
    pub cubes: Vec<Cube>,
    /// Stands in the bench's cave, looking down it with the mouth behind, in place of `at` and
    /// `look`.
    #[serde(default)]
    pub tunnel: bool,
    /// Stands at the Spawn, in place of the `lat` and `lon` of `at`.
    #[serde(default)]
    pub spawn: bool,
}

impl Shot {
    pub(super) fn stamps(&self) -> Stamps {
        Stamps {
            lamps: self.lamps.clone(),
            cubes: self.cubes.clone(),
        }
    }
}

/// The night look's variants, as a shot says them: `night = { limit = -2, violet = 1.5 }`.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Night {
    /// The night limit, EV100.
    pub limit: Option<f32>,
    pub violet: Option<f32>,
    pub mute: Option<f32>,
    pub glow: Option<f32>,
    pub moon_tint: Option<f32>,
}

impl Night {
    fn look(self) -> render::night::NightLook {
        let game = render::night::NightLook::default();
        render::night::NightLook {
            moon_tint: self.moon_tint.unwrap_or(game.moon_tint),
            limit_ev100: self.limit.unwrap_or(game.limit_ev100),
            violet: self.violet.unwrap_or(game.violet),
            mute: self.mute.unwrap_or(game.mute),
            glow: self.glow.unwrap_or(game.glow),
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct List {
    shot: Vec<Shot>,
}

/// What `--at`, `--at-brick`, `--look`, `--sun`, `--from` and `--shots` ask for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Request {
    pub shots: Vec<Shot>,
    pub list: Option<PathBuf>,
    look: Option<(f64, f64)>,
    sun: Option<f64>,
    from_sea: bool,
    scores: bool,
}

fn numbers(text: &str, what: &str, min: usize, max: usize) -> Result<Vec<f64>, String> {
    let parts: Result<Vec<f64>, _> = text.split(',').map(|p| p.trim().parse::<f64>()).collect();
    match parts {
        Ok(p) if (min..=max).contains(&p.len()) && p.iter().all(|v| v.is_finite()) => Ok(p),
        _ => Err(format!(
            "{what} takes {min} to {max} numbers separated by commas"
        )),
    }
}

impl Request {
    /// The bearing `--look` gave (degrees clockwise from north), for the cloud pictures.
    pub fn bearing(&self) -> Option<f64> {
        self.look.map(|(bearing, _)| bearing)
    }

    /// Whether any place was asked for.
    pub fn is_asked(&self) -> bool {
        !self.shots.is_empty() || self.list.is_some()
    }

    /// Takes in `flag` and its value if it is one of this mode's; false if it is not.
    pub fn flag(
        &mut self,
        flag: &str,
        value: &mut dyn FnMut(&str) -> Result<String, String>,
    ) -> Result<bool, String> {
        match flag {
            "--at" => {
                let n = numbers(&value("LAT,LON[,HEIGHT]")?, "--at", 2, 3)?;
                self.shots.push(Shot {
                    name: Some(format!(
                        "at {}",
                        n.iter().map(f64::to_string).collect::<Vec<_>>().join(", ")
                    )),
                    at: Spot {
                        lat: Some(n[0]),
                        lon: Some(n[1]),
                        height: n.get(2).copied(),
                        ..Spot::default()
                    },
                    ..Shot::default()
                });
            }
            "--at-brick" => {
                let n = numbers(&value("X,Y,Z[,HEIGHT]")?, "--at-brick", 3, 4)?;
                self.shots.push(Shot {
                    name: Some(format!("brick {}, {}, {}", n[0], n[1], n[2])),
                    at: Spot {
                        brick: Some([n[0] as i32, n[1] as i32, n[2] as i32]),
                        height: n.get(3).copied(),
                        ..Spot::default()
                    },
                    ..Shot::default()
                });
            }
            "--look" => {
                let n = numbers(&value("BEARING[,PITCH]")?, "--look", 1, 2)?;
                self.look = Some((n[0], n.get(1).copied().unwrap_or(f64::NAN)));
            }
            "--sun" => self.sun = Some(numbers(&value("DEGREES")?, "--sun", 1, 1)?[0]),
            "--from" => match value("ground|sea")?.as_str() {
                "ground" => self.from_sea = false,
                "sea" => self.from_sea = true,
                other => return Err(format!("--from is ground or sea, not {other}")),
            },
            "--scores" => self.scores = true,
            "--shots" => self.list = Some(value("a file")?.into()),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The shots asked for: the flags', with the global `--look`, `--sun` and `--from` put in, and the
    /// list's.
    pub fn all(&self) -> Result<Vec<Shot>, String> {
        let mut shots: Vec<Shot> = self
            .shots
            .iter()
            .map(|s| {
                let mut s = s.clone();
                if let Some((bearing, pitch)) = self.look {
                    s.look.bearing = Some(bearing);
                    s.look.pitch = pitch.is_finite().then_some(pitch);
                }
                s.sun = s.sun.or(self.sun);
                if self.from_sea {
                    s.at.from = Some("sea".into());
                }
                s
            })
            .collect();
        if let Some(path) = &self.list {
            let text =
                std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let list: List =
                toml::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            shots.extend(list.shot);
        }
        if shots.is_empty() {
            return Err("no shot".into());
        }
        Ok(shots)
    }
}

fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / n)
}

/// A shot found: where the camera is and what it looks at, in the tour's terms.
pub fn found(shot: &Shot, places: &dyn Places) -> Result<Found, String> {
    let mut at = shot.at.clone();
    // A brick or a voxel is the place under it, at a height over the ground.
    let point = at
        .voxel
        .or_else(|| at.brick.map(|b| b.map(|c| f64::from(c * BRICK_SIZE) + 4.0)));
    if let Some(p) = point {
        let (lat, lon) = script::lat_lon(unit(p));
        at = Spot {
            lat: Some(lat),
            lon: Some(lon),
            height: at.height,
            from: at.from.clone(),
            ..Spot::default()
        };
    }
    let metres = at.height.unwrap_or(2.0);
    let position = script::place(&at, places, false)?;
    let mut look = shot.look.clone();
    let has_look = look.bearing.is_some()
        || look.pitch.is_some()
        || look.lat.is_some()
        || look.voxel.is_some()
        || look.brick.is_some()
        || look.tour.is_some();
    if !has_look || (look.bearing.is_some() && look.pitch.is_none()) {
        look.bearing = Some(look.bearing.unwrap_or(0.0));
        look.pitch = Some(if metres < EYE_BELOW { 0.0 } else { -25.0 });
    }
    let forward = script::look(&look, position, places)?;
    let target: [f64; 3] = std::array::from_fn(|a| position[a] + forward[a] * 1_000.0);
    Ok(Found {
        note: format!(
            "{} m over the {}, looking {}",
            metres,
            if at.from.as_deref() == Some("sea") {
                "sea"
            } else {
                "ground"
            },
            shot.look
                .bearing
                .map_or("as the shot list says".to_string(), |b| format!(
                    "{b} degrees"
                ))
        ),
        camera: TourSpot::At(position),
        target: TourSpot::At(target),
        site: TourSpot::At(position),
        sun: sun(shot),
        cave: false,
    })
}

fn sun(shot: &Shot) -> Sun {
    match shot.time {
        Some(time) => Sun::Day {
            time,
            moon: shot.moon.unwrap_or(1.0),
            moon_bearing: shot.moon_bearing.unwrap_or(MOON_BEARING),
            look: shot.night.look(),
        },
        None => Sun::Elevation(shot.sun.unwrap_or(NOON)),
    }
}

/// The shot in the cave: the bench's still inside it, which looks away from the mouth.
pub(super) fn in_the_tunnel(shot: &Shot, cave: &caves::Site) -> Found {
    let key = cave.stills[1].key;
    Found {
        note: "in the cave, the mouth behind".into(),
        camera: TourSpot::At(key.position),
        target: TourSpot::At(key.target),
        site: TourSpot::At(key.position),
        sun: sun(shot),
        cave: true,
    }
}

/// The shot found on `planet`: one at the Spawn stands there.
pub(super) fn found_at(shot: &Shot, planet: &Planet, places: &dyn Places) -> Result<Found, String> {
    if !shot.spawn {
        return found(shot, places);
    }
    let (lat, lon) = script::lat_lon(unit(planet.spawn()));
    let mut at_spawn = shot.clone();
    (at_spawn.at.lat, at_spawn.at.lon) = (Some(lat), Some(lon));
    found(&at_spawn, places)
}

/// The cameras of a shot's slow walk: the shot's own, then forward over the ground.
pub(super) fn walk(position: [f64; 3], target: [f64; 3]) -> Vec<render::Camera> {
    let up = unit(position);
    let look: [f64; 3] = std::array::from_fn(|a| target[a] - position[a]);
    let climb: f64 = (0..3).map(|a| look[a] * up[a]).sum();
    let ahead = unit(std::array::from_fn(|a| look[a] - up[a] * climb));
    (0..=close::WALK_FRAMES)
        .map(|frame| {
            let step = frame as f64 * close::STEP_VOXELS;
            let at = |p: [f64; 3]| std::array::from_fn(|a| p[a] + ahead[a] * step);
            camera_of(at(position), at(target))
        })
        .collect()
}

fn slug(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Draws the shots, writes `NN-name/primary-settled.png` and `reference.png` for each and a sheet
/// `shots.png`, and returns the sheet's path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    draw_shots(options).map(|(sheet, _)| sheet)
}

/// [`run`], and the shots it could not find, each as a line: its place in the list, its name and why.
pub fn draw_shots(options: &Options) -> Result<(PathBuf, Vec<String>), Box<dyn Error>> {
    let began = Instant::now();
    let shots = options.at.all()?;
    std::fs::create_dir_all(&options.out)?;
    let (planet, guard_first) = if options.short {
        let map = WorldMap::with_radius(crate::SEED, TEST_MAP_SIZE, TEST_RADIUS);
        (Planet::new(map), crate::loader::GUARD_FIRST + 2)
    } else {
        eprintln!("making the world map (about 25 s)...");
        (
            crate::planet_of(crate::world_map().0),
            crate::loader::GUARD_FIRST,
        )
    };
    let world = World::new(&planet, machine::bulk_threads());
    let needs_tour = shots
        .iter()
        .any(|s| s.at.tour.is_some() || s.look.tour.is_some());
    let places = PlanetPlaces::new(&world, needs_tour);
    let mut rows = Vec::new();
    let mut missing = Vec::new();
    let mut builds = Builds::default();
    let mut cave = None;
    let mut scores = Vec::new();
    for (n, shot) in shots.iter().enumerate() {
        let name = shot.name.clone().unwrap_or_else(|| format!("shot {n}"));
        let mut label = vec![(Tone::Heading, name.clone())];
        let found = if shot.scene.is_some() {
            Err("a built scene is drawn by --test-set".to_string())
        } else if shot.tunnel && !shot.spawn {
            let cave = cave.get_or_insert_with(|| caves::find_site(&planet));
            Ok(in_the_tunnel(shot, cave))
        } else {
            found_at(shot, &planet, &places)
        };
        let image = match found {
            Ok(found) => {
                eprintln!("[{n}] {name}: {}", found.note);
                let dir = options.out.join(format!("{n:02}-{}", slug(&name)));
                std::fs::create_dir_all(&dir)?;
                let began = Instant::now();
                let primary = if options.at.scores {
                    let mut placed = builds.place(
                        &planet,
                        &world,
                        &found,
                        guard_first,
                        &Settings::of(options),
                        &shot.stamps(),
                        render::upscale::DEFAULT_SCALE,
                        None,
                    )?;
                    let cameras = walk(found.camera.resolve(&world), found.target.resolve(&world));
                    let spp = if found.cave {
                        options.spp * CAVE_SPP_FACTOR
                    } else {
                        options.spp
                    };
                    placed.gpu.set_keep_history(true);
                    let (score, images) =
                        close::shot(&mut placed.gpu, &name, &cameras, spp, &mut |g, c, s| {
                            Ok(g.render_reference(c, s))
                        })?;
                    write_png(&dir.join("primary-settled.png"), &images.primary)?;
                    write_png(&dir.join("reference.png"), &images.reference)?;
                    write_png(&dir.join("walk.png"), &images.walk)?;
                    write_png(&dir.join("walk-settled.png"), &images.walk_settled)?;
                    scores.push(score);
                    // After each shot, so that a run that is stopped keeps what it has.
                    std::fs::write(options.out.join("scores.md"), close::table(&scores))?;
                    std::fs::write(
                        options.out.join("scores.json"),
                        serde_json::to_string_pretty(&scores)?,
                    )?;
                    images.primary
                } else {
                    let drawn = draw(
                        &mut builds,
                        &planet,
                        &world,
                        &found,
                        guard_first,
                        options,
                        &shot.stamps(),
                    )?;
                    write_png(&dir.join("primary-settled.png"), &drawn.primary)?;
                    write_png(&dir.join("reference.png"), &drawn.reference)?;
                    drawn.primary
                };
                label.push((Tone::Text, found.note));
                label.push((
                    Tone::Text,
                    format!("drawn in {:.0} s", began.elapsed().as_secs_f64()),
                ));
                eprintln!("    drawn in {:.0} s", began.elapsed().as_secs_f64());
                Some(primary)
            }
            Err(why) => {
                eprintln!("[{n}] {name}: MISSING: {why}");
                missing.push(format!("[{n}] {name}: {why}"));
                label.push((Tone::Missing, format!("MISSING: {why}")));
                None
            }
        };
        rows.push(Row { label, image });
    }
    let title = vec![format!(
        "Look-dev shots by coordinates (#364): {} shots, {:.0} s",
        rows.len(),
        began.elapsed().as_secs_f64()
    )];
    let path = options.out.join("shots.png");
    write_png(&path, &contact_sheet(&title, &rows, 560, 640))?;
    eprintln!("wrote {}", path.display());
    Ok((path, missing))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::showcase::script::Above;

    struct Sphere;

    impl Places for Sphere {
        fn sea_voxels(&self) -> f64 {
            6_400_000.0
        }

        fn lat_lon(&self, lat: f64, lon: f64, metres: f64, _: Above) -> [f64; 3] {
            let (lat, lon) = (lat.to_radians(), lon.to_radians());
            let r = 6_400_000.0 + metres * 20.0;
            [
                r * lat.cos() * lon.cos(),
                r * lat.sin(),
                r * lat.cos() * lon.sin(),
            ]
        }

        fn tour(&self, name: &str, _: bool) -> Result<[f64; 3], String> {
            Err(format!("no shot {name}"))
        }
    }

    fn request(args: &[&str]) -> Request {
        let mut r = Request::default();
        let mut it = args.iter().map(|s| s.to_string());
        while let Some(flag) = it.next() {
            let mut value = |_: &str| it.next().ok_or("needs a value".to_string());
            assert!(r.flag(&flag, &mut value).unwrap(), "{flag}");
        }
        r
    }

    fn height(p: [f64; 3]) -> f64 {
        (p.iter().map(|c| c * c).sum::<f64>().sqrt() - 6_400_000.0) / 20.0
    }

    /// The shot list that ships (#294's three golden sites) parses, and each shot is a place.
    #[test]
    fn the_shipped_golden_site_list_parses_and_every_shot_is_a_place() {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../lookdev-sites.toml"
        ))
        .unwrap();
        let list: List = toml::from_str(&text).unwrap();
        assert_eq!(list.shot.len(), 6);
        for shot in &list.shot {
            found(shot, &Sphere).unwrap_or_else(|e| panic!("{:?}: {e}", shot.name));
        }
    }

    #[test]
    fn the_shipped_close_shot_list_parses_and_names_each_shot_once() {
        let text = include_str!("../../../../../lookdev-close.toml");
        let list: List = toml::from_str(text).unwrap();
        let mut names: Vec<&str> = list.shot.iter().filter_map(|s| s.name.as_deref()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), list.shot.len());
        for shot in &list.shot {
            // A shot stands at a tour place, at the Spawn, in the cave or at a latitude and longitude.
            let somewhere = shot.tunnel || shot.spawn || shot.at.tour.is_some();
            assert!(somewhere || shot.at.lat.is_some(), "{:?}", shot.name);
        }
    }

    #[test]
    fn at_is_a_place_at_eye_height_looking_north_level_by_default() {
        let shots = request(&["--at", "10,20"]).all().unwrap();
        let f = found(&shots[0], &Sphere).unwrap();
        let TourSpot::At(p) = f.camera else { panic!() };
        assert!((height(p) - 2.0).abs() < 1e-6);
        let TourSpot::At(t) = f.target else { panic!() };
        // Level: the target is as high as the camera, to a metre of the 50 m look.
        assert!(
            (height(t) - height(p)).abs() < 2.0,
            "{} {}",
            height(t),
            height(p)
        );
        assert_eq!(f.sun, Sun::Elevation(60.0));
    }

    #[test]
    fn from_up_high_the_default_look_is_down() {
        let shots = request(&["--at", "10,20,500"]).all().unwrap();
        let f = found(&shots[0], &Sphere).unwrap();
        let (TourSpot::At(p), TourSpot::At(t)) = (f.camera, f.target) else {
            panic!()
        };
        assert!(height(t) < height(p) - 10.0);
    }

    #[test]
    fn a_brick_is_the_place_under_it_at_a_height_over_the_ground() {
        let shots = request(&[
            "--at-brick",
            "571715,-553954,-92504,30",
            "--look",
            "90,-10",
            "--sun",
            "8",
        ])
        .all()
        .unwrap();
        let f = found(&shots[0], &Sphere).unwrap();
        let TourSpot::At(p) = f.camera else { panic!() };
        // Straight above the brick's own direction.
        let brick = [
            571715.0 * 8.0 + 4.0,
            -553954.0 * 8.0 + 4.0,
            -92504.0 * 8.0 + 4.0,
        ];
        let (a, b) = (unit(p), unit(brick));
        assert!(a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9));
        assert!((height(p) - 30.0).abs() < 1e-6);
        assert_eq!(f.sun, Sun::Elevation(8.0));
    }

    #[test]
    fn a_shot_list_gives_named_shots_and_mistakes_are_refused() {
        let dir = std::env::temp_dir().join(format!("at-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("shots.toml");
        std::fs::write(
            &file,
            "[[shot]]\nname = \"a\"\nat = { brick = [1, 2, 3], height = 2 }\nsun = 30\nnight = { limit = -2.0 }\n[[shot]]\nat = { lat = 1, lon = 2 }\nlook = { bearing = 45, pitch = 5 }\n",
        )
        .unwrap();
        let shots = request(&["--shots", file.to_str().unwrap()]).all().unwrap();
        assert_eq!(shots.len(), 2);
        assert_eq!(shots[0].name.as_deref(), Some("a"));
        assert_eq!(shots[0].night.look().limit_ev100, -2.0);
        assert_eq!(shots[1].night.look(), render::night::NightLook::default());
        std::fs::write(&file, "[[shot]]\nat = { lat = 1, lon = 2 }\nbogus = 1\n").unwrap();
        assert!(request(&["--shots", file.to_str().unwrap()]).all().is_err());
        assert!(request(&[]).all().is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let mut r = Request::default();
        assert!(r.flag("--at", &mut |_| Ok("1".to_string())).is_err());
        assert!(!r.flag("--out", &mut |_| Ok("x".to_string())).unwrap());
    }

    /// The three sites of `lookdev-sites.toml` are land of the kind they name, on the real map and
    /// read as the generator reads it: the summit is a local top of the map and high, the steep face a
    /// slope of over 30 degrees on the Planet's own ground, and the Biome border has another Biome
    /// within 150 m. (#294's golden bricks are of the golden test's seed, not the client's, and were
    /// sea here: the file once held them.)
    #[test]
    #[ignore = "makes the world map (25 s cold, from the cache after)"]
    fn the_recorded_sites_are_land_of_the_kind_they_name() {
        use crate::bench::lookdev::tour::sites::{SLOPE_BASE_M, ground_m, slope_degrees};
        let planet = Planet::new(crate::world_map().0);
        let world = World::new(&planet, machine::bulk_threads());
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../lookdev-sites.toml"
        ))
        .unwrap();
        let list: List = toml::from_str(&text).unwrap();
        assert_eq!(list.shot.len(), 6);
        let peak_m = f64::from(world.map.relief().peak) / brick_store::VOXELS_PER_METRE;
        let mut kinds = Vec::new();
        for shot in &list.shot {
            let name = shot.name.clone().unwrap();
            let (lat, lon) = (
                shot.at.lat.expect("a latitude").to_radians(),
                shot.at.lon.expect("a longitude").to_radians(),
            );
            let d = [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()];
            let height = ground_m(&world, d);
            assert!(height > 20.0, "{name}: {height} m over the sea: not land");
            let ring =
                |km: f64| (0..12).map(move |n| (f64::from(n) * std::f64::consts::TAU / 12.0, km));
            if name.starts_with("summit") {
                let top = world.height(d);
                assert!(
                    top > 0.5 * peak_m,
                    "{name}: {top} m is not high (the peak is {peak_m} m)"
                );
                for (bearing, km) in ring(0.25).chain(ring(0.5)) {
                    let around = world.height(world.walk(d, bearing, km));
                    assert!(
                        around <= top + 1.0,
                        "{name}: {around} m at {km} km is above the summit's {top} m"
                    );
                }
            } else if name.starts_with("steep face") {
                let slope = slope_degrees(&world, d, SLOPE_BASE_M, &|p| ground_m(&world, p));
                assert!(slope > 30.0, "{name}: a slope of only {slope} degrees");
            } else if name.starts_with("biome border") {
                let here = world.map.sample(d).biome;
                let other = ring(0.15).any(|(bearing, km)| {
                    world.map.sample(world.walk(d, bearing, km)).biome != here
                });
                assert!(other, "{name}: one Biome for 150 m all round");
            } else {
                panic!("{name}: of no known kind");
            }
            kinds.push(name);
        }
        assert_eq!(kinds.len(), 6);
    }

    /// A shot that names a place the tour does not have is reported as missing, with its place in the
    /// list and why, and the sheet is still written. No GPU: nothing is drawn, so this gates anywhere.
    #[test]
    fn a_shot_that_names_a_tour_place_that_is_not_there_is_reported_missing_and_the_sheet_is_written()
     {
        use crate::bench::lookdev::run::parse;
        let out = std::env::temp_dir().join(format!("lookdev-at-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        let list = out.join("list.toml");
        std::fs::write(
            &list,
            "[[shot]]\nname = \"nowhere\"\nat = { tour = \"no such shot\" }\n",
        )
        .unwrap();
        let args = [
            "--out",
            out.to_str().unwrap(),
            "--short",
            "--shots",
            list.to_str().unwrap(),
        ]
        .map(String::from);
        let (sheet, missing) = draw_shots(&parse(args).unwrap()).unwrap();
        assert_eq!(sheet, out.join("shots.png"));
        assert!(sheet.exists());
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(
            missing[0].starts_with("[0] nowhere:") && missing[0].contains("no such shot"),
            "{missing:?}"
        );
        let folders = std::fs::read_dir(&out)
            .unwrap()
            .filter(|e| e.as_ref().unwrap().path().is_dir())
            .count();
        assert_eq!(folders, 0, "nothing was drawn for it");
        let _ = std::fs::remove_dir_all(&out);
    }

    /// A place on the test Planet, small: a folder with its two images and the sheet. It builds the
    /// place directly (no loader, no streaming, so nothing to step) and needs a GPU (lavapipe in CI):
    /// `windows-tests` skips it by name.
    #[test]
    fn a_short_run_draws_the_place_asked_for() {
        use crate::bench::lookdev::run::parse;
        let out = std::env::temp_dir().join(format!("lookdev-at-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let args = [
            "--out",
            out.to_str().unwrap(),
            "--short",
            "--at",
            "0,0,3000",
            "--from",
            "sea",
            "--look",
            "90,-20",
        ]
        .map(String::from);
        let (sheet, missing) = draw_shots(&parse(args).unwrap()).unwrap();
        assert_eq!(sheet, out.join("shots.png"));
        assert!(missing.is_empty(), "{missing:?}");
        let folders: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        assert_eq!(folders.len(), 1);
        for file in ["primary-settled.png", "reference.png"] {
            assert!(folders[0].join(file).exists(), "{file}");
        }
        let _ = std::fs::remove_dir_all(&out);
    }
}
