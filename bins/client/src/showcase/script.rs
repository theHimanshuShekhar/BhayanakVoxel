//! The flight script (`client flythrough PATH.toml`): the keyframes the camera visits, and what the
//! sky does between them. See `docs/showcase.md` for the file, and `showcase.toml` for one.
//!
//! ```toml
//! [flight]
//! fps = 60                    # offline frames a second (default 60)
//! size = [1920, 1080]         # offline frame size (default 1920x1080)
//! weather = "cumulus"         # cumulus, deck, tower or sea: the clouds that `cover` is of
//! clearance = 30              # metres the camera keeps over the ground (default 30; 0 for none)
//! ease = true                 # start and end at rest (default true)
//! settle = 32                 # frames of a still camera each offline frame is drawn over
//! scale = 1.0                 # the share of the frame traced; 0.5 is the game's, the upscaler does the rest
//!
//! [[key]]
//! at = { lat = 12.5, lon = -40.0, height = 2.0 }   # metres over the ground (from = "sea": over sea level)
//! look = { bearing = 90, pitch = -10 }              # or a place to look at: { lat, lon, height }
//! time = 0.45                                       # time of day, 0.5 is noon (default: as the key before)
//! cover = 0.3                                       # cloud cover, 0 to 1 (default: as the key before)
//! duration = 8                                      # seconds from the key before (not on the first)
//! ```
//!
//! A place is one of: `{ lat, lon, height }` (degrees, degrees, metres), `{ voxel = [x, y, z] }` or
//! `{ brick = [x, y, z] }` (from the Planet's centre, as the generator's golden bricks are), or
//! `{ tour = "greatest range, noon" }`: where the look-dev tour's search of that name put its camera
//! (and as a `look`, what it aimed at), which follows the terrain whatever the generator makes. A
//! `tour` place may take a `height` of its own.

use std::collections::BTreeMap;

use brick_store::{BRICK_SIZE, VOXELS_PER_METRE};
use serde::Deserialize;

use super::flight::{ResolvedKey, Settings, V3};

/// The seconds a flight may not be shorter than.
const SHORTEST_HOP: f64 = 0.05;

/// A place or a way to look, as the script writes it.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Spot {
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    /// Metres: over the ground (`from` is absent or "ground") or over the sea ("sea").
    pub height: Option<f64>,
    pub from: Option<String>,
    pub voxel: Option<[f64; 3]>,
    pub brick: Option<[i32; 3]>,
    pub tour: Option<String>,
    /// Degrees clockwise from north, and degrees up from the horizon: a way to look, not a place.
    pub bearing: Option<f64>,
    pub pitch: Option<f64>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct FlightDef {
    pub fps: Option<u32>,
    pub size: Option<[u32; 2]>,
    pub weather: Option<String>,
    pub clearance: Option<f64>,
    pub ease: Option<bool>,
    /// The day of the Year (0 to 15, from the spring equinox) that the sun is of.
    pub date: Option<u32>,
    /// Frames of a still camera that an offline frame is drawn over (default 32, the look-dev's).
    pub settle: Option<u32>,
    /// The share of the frame traced (0.25 to 1, default 1): below 1 the upscaler fills in the rest, as
    /// the game does at 0.5.
    pub scale: Option<f32>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct KeyDef {
    pub at: Spot,
    pub look: Spot,
    pub time: Option<f64>,
    pub cover: Option<f64>,
    pub duration: Option<f64>,
}

/// A flight script, as parsed.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Script {
    #[serde(default)]
    pub flight: FlightDef,
    pub key: Vec<KeyDef>,
}

/// Which surface a height is over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Above {
    Ground,
    Sea,
}

/// The Planet, as far as a script needs it: where a place is.
pub trait Places {
    /// Sea level's distance from the centre, in Voxels.
    fn sea_voxels(&self) -> f64;
    /// The point at `lat`, `lon` (degrees) and `metres` over the ground or the sea, in Voxels from the
    /// centre.
    fn lat_lon(&self, lat: f64, lon: f64, metres: f64, above: Above) -> V3;
    /// The camera (or, with `target`, the aim) of the tour's shot called `name`.
    fn tour(&self, name: &str, target: bool) -> Result<V3, String>;
}

/// The renderer's settings a script asks for, with their defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct Render {
    pub fps: u32,
    pub size: (u32, u32),
    pub regime: render::Regime,
    pub date: Option<u32>,
    pub settle: u32,
    /// The share of the frame's width and height that is traced, the rest by the upscaler (1: all,
    /// the default for a video; 0.5 is the game's).
    pub scale: f32,
}

impl Script {
    pub fn parse(text: &str) -> Result<Script, String> {
        let script: Script = toml::from_str(text).map_err(|e| e.to_string())?;
        if script.key.is_empty() {
            return Err("the script has no [[key]]".into());
        }
        let first = &script.key[0];
        if first.duration.is_some_and(|d| d != 0.0) {
            return Err("key 1 is where the flight starts: it has no duration".into());
        }
        for (n, key) in script.key.iter().enumerate().skip(1) {
            match key.duration {
                Some(d) if d.is_finite() && d >= SHORTEST_HOP => {}
                _ => {
                    return Err(format!(
                        "key {} needs a duration of at least {SHORTEST_HOP} seconds from the key before",
                        n + 1
                    ));
                }
            }
        }
        for (n, key) in script.key.iter().enumerate() {
            if let Some(c) = key.cover
                && !(0.0..=1.0).contains(&c)
            {
                return Err(format!("key {}: cover is 0 to 1, not {c}", n + 1));
            }
        }
        script.render()?;
        Ok(script)
    }

    /// The offline renderer's settings.
    pub fn render(&self) -> Result<Render, String> {
        let f = &self.flight;
        let regime = match &f.weather {
            None => render::Regime::Cumulus,
            Some(name) => render::Regime::from_name(name)
                .ok_or_else(|| format!("weather is cumulus, deck, tower or sea, not {name:?}"))?,
        };
        let size = f.size.unwrap_or([1920, 1080]);
        let fps = f.fps.unwrap_or(60);
        if size[0] == 0 || size[1] == 0 || fps == 0 {
            return Err("size and fps are not zero".into());
        }
        if f.date.is_some_and(|d| d >= render::daylight::YEAR_DAYS) {
            return Err(format!(
                "date is a day of the Year, 0 to {}",
                render::daylight::YEAR_DAYS - 1
            ));
        }
        let scale = f.scale.unwrap_or(1.0);
        if !(0.25..=1.0).contains(&scale) {
            return Err(format!("scale is 0.25 to 1, not {scale}"));
        }
        Ok(Render {
            fps,
            scale,
            size: (size[0], size[1]),
            regime,
            date: f.date,
            settle: f.settle.unwrap_or(32).max(1),
        })
    }

    /// The names of the tour's shots that the script's places use, so that the searches run only
    /// if some key needs them.
    pub fn tour_names(&self) -> Vec<&str> {
        let mut names: BTreeMap<&str, ()> = BTreeMap::new();
        for key in &self.key {
            for spot in [&key.at, &key.look] {
                if let Some(name) = &spot.tour {
                    names.insert(name, ());
                }
            }
        }
        names.into_keys().collect()
    }

    /// The flight's settings.
    pub fn settings(&self, places: &dyn Places) -> Settings {
        Settings {
            sea_voxels: places.sea_voxels(),
            voxels_per_metre: VOXELS_PER_METRE,
            ease: self.flight.ease.unwrap_or(true),
            clearance_m: self.flight.clearance.unwrap_or(30.0),
        }
    }

    /// The keys with their places found: where each is, and what it looks along.
    pub fn resolve(&self, places: &dyn Places) -> Result<Vec<ResolvedKey>, String> {
        let mut at = 0.0;
        let mut time = 0.5;
        let mut keys = Vec::new();
        for (n, def) in self.key.iter().enumerate() {
            let tag = |e: String| format!("key {}: {e}", n + 1);
            at += def.duration.unwrap_or(0.0);
            let position = place(&def.at, places, false).map_err(tag)?;
            let forward = look(&def.look, position, places).map_err(tag)?;
            time = def.time.unwrap_or(time);
            keys.push(ResolvedKey {
                at,
                position,
                forward,
                time_of_day: time,
                cover: def.cover,
            });
        }
        Ok(keys)
    }
}

/// The point a place is, in Voxels from the centre. `target`: a `tour` place is the shot's aim.
pub fn place(spot: &Spot, places: &dyn Places, target: bool) -> Result<V3, String> {
    let above = match spot.from.as_deref() {
        None | Some("ground") => Above::Ground,
        Some("sea") => Above::Sea,
        Some(other) => return Err(format!("from is \"ground\" or \"sea\", not {other:?}")),
    };
    let named = [
        spot.lat.is_some() || spot.lon.is_some(),
        spot.voxel.is_some(),
        spot.brick.is_some(),
        spot.tour.is_some(),
    ];
    if named.iter().filter(|&&n| n).count() != 1 {
        return Err("a place is one of lat and lon, voxel, brick, or tour".into());
    }
    if spot.height.is_some() && (spot.voxel.is_some() || spot.brick.is_some()) {
        return Err(
            "a height goes with lat and lon, or with a tour place; voxel and brick are points"
                .into(),
        );
    }
    let finite = |v: [f64; 3]| v.iter().all(|c| c.is_finite());
    if let Some(v) = spot.voxel {
        return finite(v)
            .then_some(v)
            .ok_or_else(|| "voxel is finite numbers".to_string());
    }
    if let Some(b) = spot.brick {
        // The middle of the brick.
        return Ok(b.map(|c| f64::from(c * BRICK_SIZE) + f64::from(BRICK_SIZE) / 2.0));
    }
    if let Some(name) = &spot.tour {
        let p = places.tour(name, target)?;
        let Some(height) = spot.height else {
            return Ok(p);
        };
        let d = unit(p);
        let (lat, lon) = lat_lon(d);
        return Ok(places.lat_lon(lat, lon, height, above));
    }
    let (Some(lat), Some(lon)) = (spot.lat, spot.lon) else {
        return Err("lat and lon go together".into());
    };
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return Err(format!(
            "lat is -90 to 90 and lon is -180 to 180, not {lat}, {lon}"
        ));
    }
    let height = spot.height.unwrap_or(2.0);
    Ok(places.lat_lon(lat, lon, height, above))
}

fn unit(v: V3) -> V3 {
    let n = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / n)
}

/// Latitude and longitude of a direction, in degrees (the pole axis is y).
pub fn lat_lon(d: V3) -> (f64, f64) {
    (d[1].asin().to_degrees(), d[2].atan2(d[0]).to_degrees())
}

/// East and north at a unit direction. **East is the tour's** (the look-dev tour's headings are clockwise
/// from north in this frame, and a shot's `bearing` here means what its `--look` does there): longitude
/// is `atan2(z, x)` and east is `pole x position`, which is toward *decreasing* longitude. A bearing of
/// 90 at longitude 0 looks along -z. It is kept so that a bearing means one thing in both tools.
fn frame(d: V3) -> (V3, V3) {
    let cross = |a: V3, b: V3| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let reference = if d[1].abs() > 0.99 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let east = unit(cross(reference, d));
    (east, cross(d, east))
}

/// The direction to look from `from`: at a place, or along a bearing and a pitch.
pub fn look(spot: &Spot, from: V3, places: &dyn Places) -> Result<V3, String> {
    if spot.bearing.is_some() || spot.pitch.is_some() {
        if spot.lat.is_some() || spot.voxel.is_some() || spot.brick.is_some() || spot.tour.is_some()
        {
            return Err("look is a place or a bearing and a pitch, not both".into());
        }
        let (bearing, pitch) = (
            spot.bearing.unwrap_or(0.0).to_radians(),
            spot.pitch.unwrap_or(0.0).to_radians(),
        );
        let up = unit(from);
        let (east, north) = frame(up);
        return Ok(std::array::from_fn(|a| {
            (north[a] * bearing.cos() + east[a] * bearing.sin()) * pitch.cos() + up[a] * pitch.sin()
        }));
    }
    let to = place(spot, places, true).map_err(|e| format!("look: {e}"))?;
    let d: V3 = std::array::from_fn(|a| to[a] - from[a]);
    if d.iter().all(|c| c.abs() < 1e-6) {
        return Err("look is where the camera is".into());
    }
    Ok(unit(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The starter path that ships is a valid script, and every key has a duration or is the first.
    #[test]
    fn the_starter_showcase_parses() {
        let text =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../showcase.toml"))
                .unwrap();
        let script = Script::parse(&text).unwrap();
        assert_eq!(script.key.len(), 7);
        assert_eq!(script.tour_names().len(), 7);
        assert!(script.render().is_ok());
    }

    /// A smooth sphere of 6.4 million Voxels, with no ground, and two shots of a tour.
    struct Sphere;

    impl Places for Sphere {
        fn sea_voxels(&self) -> f64 {
            6_400_000.0
        }

        fn lat_lon(&self, lat: f64, lon: f64, metres: f64, _: Above) -> V3 {
            let (lat, lon) = (lat.to_radians(), lon.to_radians());
            let r = 6_400_000.0 + metres * VOXELS_PER_METRE;
            [
                r * lat.cos() * lon.cos(),
                r * lat.sin(),
                r * lat.cos() * lon.sin(),
            ]
        }

        fn tour(&self, name: &str, target: bool) -> Result<V3, String> {
            match (name, target) {
                ("range", false) => Ok(self.lat_lon(10.0, 20.0, 5_000.0, Above::Sea)),
                ("range", true) => Ok(self.lat_lon(10.0, 20.2, 4_000.0, Above::Sea)),
                _ => Err(format!("no shot {name:?} was found")),
            }
        }
    }

    const SCRIPT: &str = r#"
        [flight]
        fps = 30
        size = [640, 360]
        weather = "deck"
        clearance = 0

        [[key]]
        at = { lat = 0.0, lon = 0.0, height = 5000000.0, from = "sea" }
        look = { voxel = [0.0, 0.0, 0.0] }

        [[key]]
        at = { tour = "range", height = 800.0 }
        look = { tour = "range" }
        time = 0.3
        cover = 0.6
        duration = 6

        [[key]]
        at = { brick = [800000, 0, 0] }
        look = { bearing = 90, pitch = -10 }
        duration = 4.5
    "#;

    #[test]
    fn a_script_parses_with_its_settings_and_the_keys_in_order() {
        let s = Script::parse(SCRIPT).unwrap();
        assert_eq!(s.key.len(), 3);
        let r = s.render().unwrap();
        assert_eq!(
            (r.fps, r.size, r.regime),
            (30, (640, 360), render::Regime::Deck)
        );
        assert_eq!(r.settle, 32);
        assert_eq!(s.tour_names(), ["range"]);
        assert_eq!(s.settings(&Sphere).clearance_m, 0.0);
        assert!(s.settings(&Sphere).ease);
    }

    #[test]
    fn the_defaults_are_a_1080p_60_cumulus_with_clearance_and_easing() {
        let s =
            Script::parse("[[key]]\nat = { lat = 1, lon = 2 }\nlook = { bearing = 0 }\n").unwrap();
        let r = s.render().unwrap();
        assert_eq!(
            (r.fps, r.size, r.regime),
            (60, (1920, 1080), render::Regime::Cumulus)
        );
        assert_eq!(s.settings(&Sphere).clearance_m, 30.0);
    }

    #[test]
    fn keys_resolve_to_times_places_and_directions() {
        let keys = Script::parse(SCRIPT).unwrap().resolve(&Sphere).unwrap();
        assert_eq!(
            keys.iter().map(|k| k.at).collect::<Vec<_>>(),
            [0.0, 6.0, 10.5]
        );
        // The first looks at the centre from 5 000 km up: straight down.
        let up = unit(keys[0].position);
        assert!(
            keys[0]
                .forward
                .iter()
                .zip(up)
                .all(|(f, u)| (f + u).abs() < 1e-9)
        );
        // The second is the tour's direction at 800 m, aimed at the tour's aim.
        let (lat, lon) = lat_lon(unit(keys[1].position));
        assert!((lat - 10.0).abs() < 1e-9 && (lon - 20.0).abs() < 1e-9);
        let height = (keys[1].position.iter().map(|c| c * c).sum::<f64>().sqrt() - 6_400_000.0)
            / VOXELS_PER_METRE;
        assert!((height - 800.0).abs() < 1e-6, "{height}");
        // A time and a cover are kept, and a time that is not said is the key before's.
        assert_eq!((keys[1].time_of_day, keys[1].cover), (0.3, Some(0.6)));
        assert_eq!((keys[2].time_of_day, keys[2].cover), (0.3, None));
        assert_eq!(keys[0].time_of_day, 0.5);
        // A brick is the point at its middle, in Voxels.
        assert_eq!(keys[2].position, [800_000.0 * 8.0 + 4.0, 4.0, 4.0]);
    }

    #[test]
    fn a_bearing_and_a_pitch_are_a_heading_over_the_ground_east_is_90() {
        // At latitude 0, longitude 0 the camera is on the +x axis and the pole is +y, so up is +x
        // and north is +y, written here and not taken from `frame`. East is the tour's, which is
        // toward decreasing longitude (longitude is `atan2(z, x)`): -z there.
        let forward = |bearing: f64, pitch: f64| {
            let text = format!(
                "[[key]]\nat = {{ lat = 0, lon = 0, height = 100 }}\nlook = {{ bearing = {bearing}, pitch = {pitch} }}\n"
            );
            Script::parse(&text).unwrap().resolve(&Sphere).unwrap()[0].forward
        };
        let near = |got: V3, want: V3| {
            assert!(
                (0..3).all(|a| (got[a] - want[a]).abs() < 1e-9),
                "{got:?} {want:?}"
            );
        };
        near(forward(0.0, 0.0), [0.0, 1.0, 0.0]);
        near(forward(90.0, 0.0), [0.0, 0.0, -1.0]);
        near(forward(180.0, 0.0), [0.0, -1.0, 0.0]);
        near(forward(270.0, 0.0), [0.0, 0.0, 1.0]);
        let (down, level) = ((-10f64).to_radians().sin(), (-10f64).to_radians().cos());
        near(forward(90.0, -10.0), [down, 0.0, -level]);
        near(forward(0.0, 90.0), [1.0, 0.0, 0.0]);
    }

    fn err(text: &str) -> String {
        Script::parse(text)
            .and_then(|s| s.resolve(&Sphere).map(|_| ()))
            .unwrap_err()
    }

    #[test]
    fn mistakes_are_named_with_the_key_they_are_in() {
        let at = "at = { lat = 0, lon = 0 }\nlook = { bearing = 0 }\n";
        assert!(err("").contains("no [[key]]") || err("").contains("missing"));
        assert!(err(&format!("[[key]]\n{at}[[key]]\n{at}")).contains("key 2 needs a duration"));
        assert!(err(&format!("[[key]]\n{at}duration = 3\n")).contains("key 1"));
        assert!(
            err(&format!(
                "[[key]]\n{at}[[key]]\n{at}duration = 1\ncover = 2\n"
            ))
            .contains("cover is 0 to 1")
        );
        assert!(
            err("[[key]]\nat = { lat = 95, lon = 0 }\nlook = { bearing = 0 }\n").contains("key 1")
        );
        assert!(
            err("[[key]]\nat = { tour = \"volcano\" }\nlook = { bearing = 0 }\n")
                .contains("no shot \"volcano\"")
        );
        assert!(err("[[key]]\nat = { lat = 0 }\nlook = { bearing = 0 }\n").contains("lat and lon"));
        assert!(
            err("[[key]]\nat = { lat = 0, lon = 0, voxel = [1, 2, 3] }\nlook = { bearing = 0 }\n")
                .contains("one of")
        );
        assert!(err("[flight]\nweather = \"fog\"\n[[key]]\nat = { lat = 0, lon = 0 }\nlook = { bearing = 0 }\n").contains("cumulus"));
        assert!(err("[flight]\nsurprise = 1\n[[key]]\nat = { lat = 0, lon = 0 }\nlook = { bearing = 0 }\n").contains("surprise"));
        // Where the camera looks is not where it is.
        assert!(
            err("[[key]]\nat = { voxel = [1, 2, 3] }\nlook = { voxel = [1, 2, 3] }\n")
                .contains("where the camera is")
        );
    }
}
