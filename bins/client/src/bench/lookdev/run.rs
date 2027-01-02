//! `client lookdev --out DIR`: renders the eight look-dev shots (#148) with the real pipeline, as
//! the game draws them: the default Look. For each shot, a Primary image at the
//! game's settings (with the sun's shadows, #52: one frame, and the same view settled over frames of
//! a still camera), a **combination sheet** of Reference images (the smooth-normal settings, to
//! pick from, #202), and for the dark descent a Primary
//! frame sequence on a 60 Hz clock, so that the exposure's adaptation (tau 2.5 s) shows. Written
//! as PNGs, a folder for each shot, and an `index.html` contact sheet.
//!
//! The Reference image is accumulated once for each normal setting (the normals change what is
//! lit), and shown through the game's one tone curve and Grade (#486).
//!
//! The scene of a shot is set up as the prototype's was (`proto-148-lookdev`): the level 0 ring
//! round the place, the Guard, the hand-placed stamps ([`stamps`]), and every brick the bands ask
//! for. It is not a bench mode: nothing here is timed and the bench's paths do not call it.

use std::error::Error;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use brick_store::{BrickStore, VOXELS_PER_METRE};
use planet_gen::planet::Planet;
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::LocalFrame;
use render::daylight::{PINNED_DATE, SkyFit, YEAR_DAYS};
use render::lod::Bands;
use render::sun::DEFAULT_ANGULAR_RADIUS;
use render::{Camera, DaySky, Image, Look, NormalBias, Offscreen, Resolution, Stages, Sun};

use super::stamps;
use super::{Hue, PROVINCE_SHOTS, Place, SHOTS, Shot, Stamp};
use crate::bench::write_png;

/// Voxels round a shot's place that the level 0 ring holds: 30 m.
pub(super) const RING: i32 = (30.0 * VOXELS_PER_METRE) as i32;

/// The same ring for a `--short` run: 6 m. A short run is a smoke test at 64x36, and the ring is the
/// crust at its full depth, so its size goes with its area: on generator 26's steep ground the 30 m
/// ring took one test past 13 GiB, and with it the CI machine (16 GiB).
const SHORT_RING: i32 = (6.0 * VOXELS_PER_METRE) as i32;

/// The ring radius for this run: [`RING`], or [`SHORT_RING`] for a short one, unless the dev-only
/// `BHAYANAK_LOOKDEV_RING_M` asks for another (the terrain board's quick pictures: the full 30 m ring is slow on the new steep home
/// ground, and the board only needs the near foreground).
pub(super) fn ring(short: bool) -> i32 {
    std::env::var("BHAYANAK_LOOKDEV_RING_M")
        .ok()
        .and_then(|v| v.parse::<f64>().ok())
        .map_or(if short { SHORT_RING } else { RING }, |m| {
            (m.max(1.0) * VOXELS_PER_METRE) as i32
        })
}

/// The sun's elevation in a shot's own frame, in degrees (hero light B's).
const SUN_ELEVATION: f64 = 8.0;
/// The sun's angle from the shot's forward, in degrees, to the same side as the prototype's: the
/// side that is the camera's left (`cross(up, forward)`).
const SUN_FROM_FORWARD: f64 = 70.0;

/// The atmosphere sheet's time-of-day strip (#53): the sun's elevations, in degrees, night, dusk,
/// the horizon, the hero sun, the afternoon and midday; and the shots it is made of (outdoors, the
/// forest floor and the canyon with its haze).
const STRIP_ELEVATIONS: [f64; 6] = [-12.0, -4.0, 0.0, SUN_ELEVATION, 25.0, 60.0];
const STRIP_SHOTS: [&str; 2] = ["forest floor", "canyon with haze"];

/// The caves are lit by their crystals alone: four times the samples (the Reference samples the
/// crystals directly since #54, and the light that reaches the far side of a cave takes more).
pub(super) const CAVE_SPP_FACTOR: u32 = 4;

/// The day sheet's shots (#203): a meadow on the ground, the Zoom's far end (from orbit) and a crystal
/// cave, at each of [`day_times`].
const DAY_SHOTS: [&str; 3] = ["meadow", "pull-out to the Planet", "crystal cave, cyan"];

/// The day sheet's times of day, as fractions of the day: dawn, the golden hour (hero light B's
/// sun, on its way down: the Spawn's golden hour of the fit), noon, dusk and night.
fn day_times(fit: &SkyFit) -> [(&'static str, f64); 5] {
    [
        ("dawn", 0.255),
        ("golden hour", fit.hero_time()),
        ("noon", 0.5),
        ("dusk", 0.78),
        ("night", 0.92),
    ]
}

const USAGE: &str = "the light test set (#828): client lookdev --out RUN --test-set [--small] [--only NAME,NAME] [--label L] [--frames N] [--shots FILE] [--clips FILE] [--references DIR] [--references-only N] [--resume]  (2560x1440, 256 spp)\n\
usage: client lookdev --out DIR [--size WxH] [--spp N] [--compare DIR] [--atmosphere] [--day [--date N] [--latitude DEG]] [--shot NAME]...\n  \
--day (#203): instead of the combinations, the world clock's sky at dawn, the golden hour, noon, dusk and night\n  \
(Reference and settled Primary) at day 3 (late spring) and the Spawn of the Planet it runs on (the client's own, 36.3 degrees south), where the sun at\n  \
the golden hour is today's hero light B, or at --date N (0 to 15 from the Spawn hemisphere's spring equinox) and\n  \
--latitude DEG (#339: with --day only), from the meadow, from orbit (the Zoom's far end) and in the cyan crystal cave, or from the shots --shot names.\n  \
Look-dev pins the latitude for every shot (the sky of the shot is that of the latitude, whatever the Planet's) and fits\n  \
the sky to a Spawn at that latitude, so a --latitude is a Planet whose Spawn is there\n  \
(on lavapipe: client lookdev --out DIR --day --size 480x270 --spp 16)\n  \
the 4090: client.exe lookdev --out DIR [--compare OLD_SHEET_DIR]   (1280x720, 64 spp)\n  \
--gi (#54): instead of the combinations, each shot (and the emissive room) at the game's settings as the Reference\n  \
has it, as Primary was before the radiance cache (the flat ambient of 0.25), and as it is with the cache's GI\n  \
(on lavapipe: client lookdev --out DIR --gi --size 480x270 --spp 16)\n  \
--compare: the folder of the #148 sheet; each shot's OLD/NN-shot/hero-hero-b.png is shown first\n  \
--atmosphere (#53): instead of the combinations, each shot twice at the game's settings, with the old gradient\n  \
sky and haze, then with the game's atmosphere, in both views; then a time-of-day strip of the forest floor and\n  \
the canyon, the Reference view at sun elevations of -12, -4, 0, 8, 25 and 60 degrees\n  \
(on lavapipe: client lookdev --out DIR --atmosphere --size 480x270 --spp 16)\n  \
--shot: only the shots whose name has NAME in it (e.g. --shot canyon --shot forest), for a quick look\n  \
--shot province: the eight Province places (#420), one of each kind, picked only by a NAME with \"province\" in it (e.g. --shot \"province fjord\"); their sun is 25 degrees up\n  \
--at LAT,LON[,HEIGHT] | --at-brick X,Y,Z[,HEIGHT] [--look BEARING[,PITCH]] [--sun DEGREES] [--from ground|sea] | --shots FILE.toml (#364):\n  \
instead of all of the above, the Primary image (settled) and the Reference at those places (HEIGHT in metres over the\n  \
ground, 2 by default; a brick is the place under it, of the client's Planet). --at and --at-brick repeat.\n  \
The three sites (a Biome border, the steepest face, the highest summit) are in lookdev-sites.toml: client lookdev --out DIR --shots lookdev-sites.toml. See docs/showcase.md\n  \
--clouds (#338): instead of all of the above, the clouds' look pictures: the Primary view of the bench's cloud cases and a few\n  \
more, from the ground and at altitude, at the machine's ceiling at the hero light, at noon and at night (the moon), one PNG each and an index.html;\n  \
with --compare BEFORE_DIR (the folder of an earlier run) each is shown beside its before. Over the real Planet at the Spawn (the\n  \
320 km world map is made first, about 25 s), so there is land under the sky.\n  \
(--look BEARING, default 270: west; --size, default 1280x720; --shot NAME: only the views with NAME in theirs;;\n  \
on lavapipe: --clouds --size 480x270)\n  \
--tour (#288): instead of all of the above, the tour of shots that every terrain step is judged by: each shot\n  \
searches the world map for its feature (orbit, a range, a valley floor, a canyon rim, a crystal cave...) and\n  \
frames it; a shot whose feature is not there is reported and the tour goes on. Writes tour.png (a sheet), a PNG of\n  \
each shot and features.txt, 1280x720 at noon (the sun 60 degrees up), the Primary image settled and the Reference\n  \
(on the 4090: client.exe lookdev --tour --out DIR; --shot NAME or --only SLUG,SLUG for some, as --only canyon-rim,cliff-coast, which keep their numbers in the folders' names; on lavapipe: --tour --size 480x270 --spp 16)\n  \
a smoke test on any device: client lookdev --out DIR --short (with --tour: the tour on the test Planet)\n  \
--weather REGIME (#335): the Primary images (not the Reference's, which has no clouds until slice 4 of\n  \
docs/clouds.md) are drawn under a Weather override: cumulus, deck, tower or sea (clear, the default, is no\n  \
clouds). With it: --cover F (0 to 1, the regime's own if not given), --wind X,Z (metres a second in the\n  \
Planet's frame, a light breeze if not given) and --weather-time S (seconds, held: default 0)\n  \
--water-time S (#366): the water's time in seconds, held for every image (default 0)\n  \
--water-wind X,Z (#368): the wind the water's waves are weighted by, metres a second in the Planet's frame (the\n  \
Weather's, a light breeze under a clear sky, if not given); --water-tier floor|ceiling: the tier the water is\n  \
drawn at (the machine's if not given)\n  \
--specular-tier floor|ceiling (#404): whether very smooth surfaces get the traced mirror ray (the machine's\n  \
if not given)\n  \
--gi-rays 1..4 (#489): the bounce rays a 2x2 block traces near the camera, pinned (the machine's most if not)\n  \
--d0-shift LEVELS: test only, draw every level LEVELS coarser (d0 / 2^LEVELS; 0 to 10, default 0)\n  \
--cold T[,T...] (#432): instead of all of the above, the cold start's look: a cold start at the Spawn, level,\n  \
and at each T seconds of loading after control the frozen fill settled, then the last state (board.png, a PNG\n  \
each, stats.txt); --cold-hour H: the time of day (the game's start, the morning's golden hour, if not given).\n  \
On the 4090: client.exe lookdev --cold 5,15,30 --out DIR";

/// The smooth-normal settings of the combination sheet, in the order of its columns' groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Normals {
    /// Smoothing off: every hit has its face's normal, as the prototype's hero frames did.
    Faces,
    /// Smooth normals with a quarter of the face's normal added: the owner's pick, what the game has.
    Biased,
    /// Smooth normals with no face bias.
    Smooth,
}

const NORMALS: [Normals; 3] = [Normals::Faces, Normals::Biased, Normals::Smooth];
impl Normals {
    fn slug(self) -> &'static str {
        match self {
            Normals::Faces => "face-normals",
            Normals::Biased => "smooth-face-bias",
            Normals::Smooth => "smooth-no-bias",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Normals::Faces => "face normals",
            Normals::Biased => "smooth normals, 0.25 face bias (the game's)",
            Normals::Smooth => "smooth normals, no bias",
        }
    }

    /// Every stage on, with this normal setting.
    fn stages(self) -> Stages {
        Stages {
            smooth_normals: self != Normals::Faces,
            normal_bias: if self == Normals::Smooth {
                NormalBias::None
            } else {
                NormalBias::Face
            },
            ..Stages::default()
        }
    }
}

/// What to render, and where to put it.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub out: PathBuf,
    pub size: (u32, u32),
    /// Samples a pixel of a Reference image (four times that in the caves).
    pub spp: u32,
    /// The folder of the #148 sheet, whose hero B frame of each shot is shown beside the new ones.
    pub compare: Option<PathBuf>,
    /// Frames of the dark descent's sequence that are written, evenly over its length.
    pub descent_frames: u32,
    /// The atmosphere's sheet (#53): each shot in both views under hero light B's gradient (what
    /// the renderer had) and under the atmosphere, side by side, in place of the combinations.
    pub atmosphere: bool,
    /// The day sheet (#203): the sky of the world clock at dawn, the golden hour, noon, dusk and
    /// night, in both views, from the ground, from orbit and in a cave, in place of the combinations.
    pub day: bool,
    /// The date of the Year (0 to 15, counted from the spring equinox) and the latitude, in degrees,
    /// that the day sheet's sky is of (#339). They default to the pinned ones: day 3, late spring,
    /// at the Spawn of the Planet it runs on (`None`: the client's `spawn_latitude` of it), where the
    /// sun at the golden hour is today's hero light B to within a degree. The date is a jump of the World clock's date and the
    /// latitude is the point under the camera's, for a look at the winter sun or a sky over a pole.
    /// The sky is fitted to a Spawn at that latitude, as the game's is to the Planet's, and the
    /// latitude is pinned for every shot of the sheet.
    pub date: u32,
    pub latitude: Option<f64>,
    /// The GI sheet (#54): each shot, and the emissive room, as the Reference has it, as Primary was
    /// with the flat ambient, and as Primary is with the radiance cache, in place of the
    /// combinations.
    pub gi: bool,
    /// Only the shots whose names contain one of these (all of them if there are none): `--shot NAME`,
    /// and `--only A,B`, which for the tour also takes the folder's slug without its number (`canyon-rim`).
    pub only: Vec<String>,
    /// The look-dev tour (#288), in place of everything else: `lookdev::tour` searches the world map
    /// for each shot's feature and renders what it finds.
    pub tour: bool,
    /// The clouds' look pictures (#338), in place of everything else: `cloud_pairs`.
    pub clouds: bool,
    /// A smoke test: the test Planet (the shots' places are not there: the images are of nothing
    /// in particular), two shots, tiny.
    pub short: bool,
    /// The Weather the Primary images are drawn under (#335): the clear sky unless `--weather` says
    /// a regime. The Reference's images have no clouds until slice 4 of `docs/clouds.md`.
    pub weather: render::Weather,
    /// The water's time in seconds, held for every image (`--water-time`, #366).
    pub water_time: f64,
    /// The wind the water's waves are weighted by (`--water-wind`, #368): the Weather's if none.
    pub water_wind: Option<[f32; 3]>,
    /// The tier the water is drawn at (`--water-tier`, #368): the machine's if none.
    pub water_tier: Option<render::WaterTier>,
    /// The specular tier (`--specular-tier`, #404): the machine's if none.
    pub specular_tier: Option<render::SpecularTier>,
    /// A pinned Primary bounce reach (`--gi-reach`, #406): the machine's for the active backend
    /// if none.
    pub gi_reach: Option<render::GiReach>,
    /// Shots at given coordinates (#364): `--at`, `--at-brick`, `--shots`: drawn in place of the rest.
    pub at: super::at::Request,
    /// The light test set (#828): `--test-set`, in place of everything else.
    pub test_set: super::testset::Request,
    /// Test-only: divide `d0` by 2^this many levels, so every level is drawn that many levels
    /// coarser (look-dev's view of the coarse fill, #433).
    pub d0_shift: u32,
    /// The cold start's captures (#432, `lookdev::cold`), in place of everything else: the times after
    /// control, in seconds of loading, to draw the frozen fill at. Empty: not asked.
    pub cold: Vec<u32>,
    /// The capture's time of day in hours (`--cold-hour`): the game's start if none.
    pub cold_hour: Option<f64>,
}

pub(super) fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, String> {
    let mut options = Options {
        out: PathBuf::new(),
        size: (1280, 720),
        spp: 64,
        compare: None,
        descent_frames: 12,
        atmosphere: false,
        day: false,
        date: PINNED_DATE,
        latitude: None,
        gi: false,
        only: Vec::new(),
        tour: false,
        clouds: false,
        short: false,
        weather: render::Weather::Clear,
        water_time: 0.0,
        water_wind: None,
        water_tier: None,
        specular_tier: None,
        gi_reach: None,
        at: super::at::Request::default(),
        test_set: super::testset::Request::default(),
        d0_shift: 0,
        cold: Vec::new(),
        cold_hour: None,
    };
    let (mut have_out, mut size, mut spp, mut have_d0) = (false, None, None, false);
    let (mut have_date, mut have_latitude) = (false, false);
    // `--weather REGIME` and what refines it, put together after the loop.
    let (mut regime, mut cover, mut wind, mut weather_time) = (None, None, None, None);
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg} needs {what}\n{USAGE}"));
        if options.at.flag(&arg, &mut |what| value(what))?
            || options.test_set.flag(&arg, &mut |what| value(what))?
        {
            continue;
        }
        match arg.as_str() {
            "--out" => {
                options.out = value("a directory")?.into();
                have_out = true;
            }
            "--size" => {
                let v = value("WxH")?;
                let (w, h) = v.split_once('x').ok_or("--size is WxH")?;
                size = Some((
                    w.parse().map_err(|_| "--size is WxH")?,
                    h.parse().map_err(|_| "--size is WxH")?,
                ));
            }
            "--spp" => spp = Some(value("a count")?.parse().map_err(|_| "--spp is a count")?),
            "--compare" => options.compare = Some(value("a directory")?.into()),
            "--short" => options.short = true,
            "--atmosphere" => options.atmosphere = true,
            "--day" => options.day = true,
            "--date" => {
                have_date = true;
                let date: u32 = value("a day of the Year")?
                    .parse()
                    .map_err(|_| "--date is a day of the Year, 0 to 15")?;
                if date >= YEAR_DAYS {
                    return Err(format!("--date is a day of the Year, 0 to 15\n{USAGE}"));
                }
                options.date = date;
            }
            "--latitude" => {
                have_latitude = true;
                let latitude: f64 = value("degrees")?
                    .parse()
                    .map_err(|_| "--latitude is degrees, -90 to 90")?;
                if !(-90.0..=90.0).contains(&latitude) {
                    return Err(format!("--latitude is degrees, -90 to 90\n{USAGE}"));
                }
                options.latitude = Some(latitude);
            }
            "--gi" => options.gi = true,
            "--tour" => options.tour = true,
            "--clouds" => options.clouds = true,
            "--shot" => options.only.push(value("a name")?),
            // The same, as a comma-separated list, for the tour's folder names:
            // `--only canyon-rim,cliff-coast`.
            "--only" => {
                let list = value("a comma-separated list of names")?;
                let names = list.split(',').map(str::trim).filter(|n| !n.is_empty());
                options.only.extend(names.map(str::to_string));
            }
            "--weather" => {
                let v = value("a regime")?;
                regime = if v == "clear" {
                    None
                } else {
                    Some(render::Regime::from_name(&v).ok_or(format!(
                        "--weather is clear, cumulus, deck, tower or sea, not {v}\n{USAGE}"
                    ))?)
                };
            }
            "--cover" => {
                cover = Some(
                    value("a number from 0 to 1")?
                        .parse::<f32>()
                        .ok()
                        .filter(|c| (0.0..=1.0).contains(c))
                        .ok_or(format!("--cover is a number from 0 to 1\n{USAGE}"))?,
                );
            }
            "--wind" => {
                let v = value("X,Z")?;
                let bad = || format!("--wind is X,Z in metres a second\n{USAGE}");
                let (x, z) = v.split_once(',').ok_or_else(bad)?;
                let (x, z) = (
                    x.parse::<f32>().map_err(|_| bad())?,
                    z.parse::<f32>().map_err(|_| bad())?,
                );
                if !(x.is_finite() && z.is_finite()) {
                    return Err(bad());
                }
                wind = Some([x, 0.0, z]);
            }
            "--weather-time" => {
                weather_time = Some(
                    value("seconds")?
                        .parse::<f64>()
                        .ok()
                        .filter(|t| t.is_finite() && *t >= 0.0)
                        .ok_or(format!("--weather-time is seconds, not below 0\n{USAGE}"))?,
                );
            }
            "--water-time" => {
                options.water_time = value("seconds")?
                    .parse::<f64>()
                    .ok()
                    .filter(|t| t.is_finite() && *t >= 0.0)
                    .ok_or(format!("--water-time is seconds, not below 0\n{USAGE}"))?;
            }
            "--water-wind" => {
                let v = value("X,Z")?;
                let bad = || format!("--water-wind is X,Z in metres a second\n{USAGE}");
                let (x, z) = v.split_once(',').ok_or_else(bad)?;
                let (x, z) = (
                    x.parse::<f32>().map_err(|_| bad())?,
                    z.parse::<f32>().map_err(|_| bad())?,
                );
                if !(x.is_finite() && z.is_finite()) {
                    return Err(bad());
                }
                options.water_wind = Some([x, 0.0, z]);
            }
            "--water-tier" => {
                options.water_tier = Some(match value("floor|ceiling")?.as_str() {
                    "floor" => render::WaterTier::FLOOR,
                    "ceiling" => render::WaterTier::CEILING,
                    other => {
                        return Err(format!(
                            "--water-tier is floor or ceiling, not {other}\n{USAGE}"
                        ));
                    }
                });
            }
            "--specular-tier" => {
                options.specular_tier = Some(match value("floor|ceiling")?.as_str() {
                    "floor" => render::SpecularTier::FLOOR,
                    "ceiling" => render::SpecularTier::CEILING,
                    other => {
                        return Err(format!(
                            "--specular-tier is floor or ceiling, not {other}\n{USAGE}"
                        ));
                    }
                });
            }
            "--gi-reach" => {
                options.gi_reach = Some(crate::gi_reach::parse(&value(
                    crate::gi_reach::VALUE_HELP,
                )?)?);
            }
            "--gi-rays" => {
                let rays = value("1 to 4")?
                    .parse::<u32>()
                    .ok()
                    .filter(|n| (1..=4).contains(n))
                    .ok_or(format!("--gi-rays is 1 to 4\n{USAGE}"))?;
                render::set_process_gi_rays(Some(render::GiRays::new(rays)));
            }
            "--d0-shift" => {
                have_d0 = true;
                options.d0_shift = value("levels")?
                    .parse::<u32>()
                    .ok()
                    .filter(|k| *k <= 10)
                    .ok_or(format!("--d0-shift is levels, 0 to 10\n{USAGE}"))?;
            }
            "--cold" => {
                let v = value("times in seconds")?;
                options.cold = v
                    .split(',')
                    .map(|t| t.parse::<u32>().ok().filter(|t| (1..=600).contains(t)))
                    .collect::<Option<Vec<_>>>()
                    .filter(|times| times.windows(2).all(|w| w[0] < w[1]))
                    .ok_or(format!(
                        "--cold is seconds from 1 to 600, rising, with commas\n{USAGE}"
                    ))?;
            }
            "--cold-hour" => {
                options.cold_hour = Some(
                    value("hours")?
                        .parse::<f64>()
                        .ok()
                        .filter(|h| (0.0..24.0).contains(h))
                        .ok_or(format!("--cold-hour is 0 to 24\n{USAGE}"))?,
                );
            }
            "--help" | "-h" => return Err(USAGE.to_string()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    if !have_out {
        return Err(format!("--out is required\n{USAGE}"));
    }
    if (have_date || have_latitude) && !options.day {
        return Err(format!(
            "--date and --latitude are the day sheet's: they need --day\n{USAGE}"
        ));
    }
    if options.tour
        && (options.atmosphere || options.day || options.gi || options.compare.is_some())
    {
        return Err(format!(
            "--tour is a sheet of its own: not with --atmosphere, --day, --gi or --compare\n{USAGE}"
        ));
    }
    if options.clouds
        && (options.tour
            || options.atmosphere
            || options.day
            || options.gi
            || options.at.is_asked())
    {
        return Err(format!(
            "--clouds is a sheet of its own: not with --tour, --atmosphere, --day, --gi, --at or --shots\n{USAGE}"
        ));
    }
    if options.tour && options.at.is_asked() {
        return Err(format!(
            "--at, --at-brick and --shots draw shots of their own: not with --tour\n{USAGE}"
        ));
    }
    if !options.cold.is_empty()
        && (options.tour
            || options.clouds
            || options.atmosphere
            || options.day
            || options.gi
            || options.short
            || options.compare.is_some()
            || options.at.is_asked())
    {
        return Err(format!(
            "--cold is a capture of its own: only with --out, --size and --cold-hour\n{USAGE}"
        ));
    }
    if !options.test_set.on && options.test_set.is_refined() {
        return Err(format!(
            "--small, --label, --frames, --clips, --references, --references-only and --resume are the \
             test set's: they need --test-set\n{USAGE}"
        ));
    }
    if options.test_set.on {
        let other = options.tour
            || options.clouds
            || options.atmosphere
            || options.day
            || options.gi
            || options.compare.is_some()
            || !options.cold.is_empty()
            || !options.at.shots.is_empty();
        if other {
            return Err(format!(
                "--test-set draws its own lists: only with --shots for another still list\n{USAGE}"
            ));
        }
    }
    if options.cold_hour.is_some() && options.cold.is_empty() {
        return Err(format!("--cold-hour needs --cold\n{USAGE}"));
    }
    match regime {
        Some(regime) => {
            let mut w = render::WeatherOverride::new(regime);
            if let Some(cover) = cover {
                w = w.with_cover(cover);
            }
            if let Some(wind) = wind {
                w = w.with_wind(wind);
            }
            if let Some(time) = weather_time {
                w = w.at_time(time);
            }
            options.weather = render::Weather::Override(w);
        }
        None if cover.is_some() || wind.is_some() || weather_time.is_some() => {
            return Err(format!(
                "--cover, --wind and --weather-time refine --weather REGIME, which is not given\n{USAGE}"
            ));
        }
        None => {}
    }
    if options.short {
        options.size = (64, 36);
        options.spp = 1;
        options.descent_frames = 3;
    }
    if options.test_set.on {
        if !options.short {
            (options.size, options.spp) = (super::testset::SIZE, super::testset::SPP);
        }
        if !have_d0 {
            options.d0_shift = super::testset::D0_SHIFT;
        }
    }
    options.size = size.unwrap_or(options.size);
    options.spp = spp.unwrap_or(options.spp);
    if options.size.0 == 0 || options.size.1 == 0 || options.spp == 0 {
        return Err(format!("the size and the samples are not zero\n{USAGE}"));
    }
    Ok(options)
}

/// The exit code of `--test-set --references-only` while some References are still missing.
const REFERENCES_MISSING: u8 = 3;

/// Runs `client lookdev` with the arguments after `lookdev`.
pub fn main(args: impl IntoIterator<Item = String>) -> ExitCode {
    let mut args = args.into_iter().peekable();
    if args.next_if(|a| a == "judge").is_some() {
        return super::judge::main(args);
    }
    match parse(args) {
        Ok(options) => {
            if let Some(reach) = options.gi_reach {
                render::set_process_gi_reach(Some(reach));
            }
            // Its exit code says whether `--references-only` left any missing.
            if options.test_set.on {
                return match super::testset::run(&options) {
                    Ok(0) => ExitCode::SUCCESS,
                    Ok(_) => ExitCode::from(REFERENCES_MISSING),
                    Err(e) => {
                        eprintln!("lookdev: {e}");
                        ExitCode::FAILURE
                    }
                };
            }
            match if !options.cold.is_empty() {
                super::cold::run(&options)
            } else if options.clouds {
                super::cloud_pairs::run(&options).map(|()| options.out.join("index.html"))
            } else if options.at.is_asked() {
                super::at::run(&options)
            } else if options.tour {
                super::tour::run(&options)
            } else {
                run(&options)
            } {
                Ok(_) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("lookdev: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

/// The Province places' sun (#420) is higher than the other shots': at [`SUN_ELEVATION`] the floor
/// of a valley between walls hundreds of metres high is all shadow.
const PROVINCE_SUN_ELEVATION: f64 = 25.0;

/// The sun of `shot` seen from `camera`: [`sun_for`]'s, higher for a Province place.
fn sun_of(shot: &Shot, camera: &Camera) -> Sun {
    if PROVINCE_SHOTS.iter().any(|p| p.name == shot.name) {
        sun_at(camera, PROVINCE_SUN_ELEVATION)
    } else {
        sun_for(camera)
    }
}

/// The sun of a shot, in the shot's own frame: [`SUN_FROM_FORWARD`] degrees from `camera`'s
/// forward (flattened to the horizon), on the same side as the prototype's (`cross(up, forward)`,
/// the camera's left), [`SUN_ELEVATION`] degrees above the horizon, with the default radius (0.03).
/// "Up" is the camera's `horizon_up`, which is the Planet's radial up where the shot is, so the
/// sun is as high above the ground in every shot. (`Sun::local` measures from the frame's zero-yaw
/// heading, which is not where a shot looks.)
fn sun_for(camera: &Camera) -> Sun {
    sun_at(camera, SUN_ELEVATION)
}

/// [`sun_for`] at another elevation (degrees), under the same rules.
pub(super) fn sun_at(camera: &Camera, elevation: f64) -> Sun {
    let up = camera.horizon_up;
    let forward = camera.forward();
    let tilt = dot(forward, up);
    let flat = unit(std::array::from_fn(|a| forward[a] - up[a] * tilt));
    let side = cross(up, flat);
    let (az, el) = (SUN_FROM_FORWARD.to_radians(), elevation.to_radians());
    let direction: [f32; 3] = std::array::from_fn(|a| {
        (up[a] * el.sin() + (flat[a] * az.cos() + side[a] * az.sin()) * el.cos()) as f32
    });
    Sun::new(direction, DEFAULT_ANGULAR_RADIUS).expect("a camera has a direction")
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: [f64; 3]) -> [f64; 3] {
    let length = dot(a, a).sqrt();
    a.map(|c| c / length)
}

/// Writes the shot's stamps into the ring; how many Voxels were set.
fn place_stamps(store: &mut BrickStore, shot: &Shot) -> usize {
    let bed = shot.cave.map(|c| c.bed);
    let mut written = 0;
    // The daylight crystals: the meadow gets two clusters, so that the dev sees a crystal in the
    // sun as well as in a cave.
    if shot.name == "meadow" {
        let flowers = shot.places.iter().filter(|p| p.stamp == Stamp::Flowers);
        for (place, hue) in flowers.step_by(2).zip([Hue::Cyan, Hue::Magenta]) {
            let crystal = Place {
                stamp: Stamp::Crystal(hue),
                ..*place
            };
            written += stamps::stamp(store, &crystal, None);
        }
    }
    for place in shot.places {
        written += stamps::stamp(store, place, bed);
    }
    written
}

/// An image of the contact sheet.
struct Figure {
    path: String,
    label: String,
}

/// What the sheet says of a shot.
struct Section {
    name: &'static str,
    subject: &'static str,
    /// The Primary still, at the game's settings.
    stills: Vec<Figure>,
    /// The old pick's hero B frame (`--compare`), if the folder has one for the shot.
    old: Option<Figure>,
    /// The Reference combinations, the first of which is the configuration of the frames the owner
    /// liked.
    combinations: Vec<Figure>,
    descent: Vec<Figure>,
    /// The atmosphere's sheet: the Reference and the settled Primary under the gradient, then the
    /// same under the atmosphere.
    versus: Vec<Figure>,
    /// The time-of-day strip (outdoor shots only): under the game's atmosphere,
    /// the Reference view at each of [`STRIP_ELEVATIONS`], in that order.
    strip: Vec<Figure>,
}

fn slug(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// The columns of the combination sheet, left to right (after the shot's name): the old frame if
/// there is one, the three Reference combinations, the Primary still.
fn columns() -> Vec<String> {
    let column = |normals: Normals| {
        let mut label = normals.label().to_string();
        if normals == Normals::Faces {
            label.push_str("<br><b>face normals, as the #148 hero B frames</b>");
        }
        label
    };
    NORMALS.into_iter().map(column).collect()
}

fn write_sheet(
    out: &Path,
    sections: &[Section],
    options: &Options,
    took: Duration,
) -> Result<(), Box<dyn Error>> {
    let mut html = String::new();
    html.push_str(
        "<!doctype html><meta charset=utf-8><title>look-dev combinations (#202)</title>\
         <style>body{font:14px system-ui;margin:1.5em;background:#16171a;color:#ddd}\
         h1,h2,h3{font-weight:600}p.d{max-width:90ch;color:#aaa}code{color:#9cf}\
         table{border-collapse:collapse}th,td{vertical-align:top;padding:4px 6px;border-top:1px solid #444}\
         th{font-size:12px;font-weight:500;color:#aaa;text-align:left;max-width:320px}\
         td.name{max-width:190px;font-size:12px;color:#aaa;position:sticky;left:0;background:#16171a}\
         td.name b{color:#ddd;font-size:15px}img{display:block;width:320px;height:auto}\
         .small img{width:230px}.descent{display:flex;gap:8px}\
         figure{margin:0}figcaption{font-size:11px;color:#aaa;max-width:320px}</style>",
    );
    let (w, h) = options.size;
    let _ = write!(
        html,
        "<h1>Look-dev combinations (#202), by the renderer's own pipeline</h1>\
         <p class=d>Rendered at {w}&times;{h}: hero light B, the sun {SUN_FROM_FORWARD}&deg; from each shot's forward \
         ({SUN_ELEVATION}&deg; up, radius 0.03), auto-exposure and bloom on. Each row is a shot; the three Reference images \
         are three normal settings (face normals, as the prototype's hero frames; smooth normals with the game's \
         0.25 face bias; smooth normals with none) through the game's tone curve and Grade. A Reference image takes {} samples a pixel ({}&times; that in the \
         caves), accumulated once for each normal setting. The last column is Primary at the \
         game's settings (smooth normals with the bias), one frame, exposure settled at once, with the sun's \
         shadows (two shadow rays a pixel, each towards a point of the sun's disc, #52), so its penumbra is noisy; the one after \
         it is the same view after {} frames of a still camera, as the window shows a view that has stopped, \
         with the upscaler's history having smoothed that noise. Took {:.0} s.{}</p>",
        options.spp,
        CAVE_SPP_FACTOR,
        settle_frames(options),
        took.as_secs_f64(),
        if options.short {
            " <b>A smoke test: the test Planet, which the places are not on.</b>"
        } else {
            ""
        }
    );
    let compare = options.compare.is_some();
    html.push_str("<table><tr><th>shot</th>");
    if compare {
        html.push_str("<th>#148's hero B frame (the prototype, AgX-like, face normals)</th>");
    }
    for column in columns() {
        let _ = write!(html, "<th>{column}</th>");
    }
    html.push_str("<th>Primary, the game's settings, one frame</th><th>Primary, settled</th></tr>");
    let width = 1 + usize::from(compare) + NORMALS.len() + 2;
    for section in sections {
        let _ = write!(
            html,
            "<tr><td class=name><b>{}</b><br>{}</td>",
            section.name, section.subject
        );
        let cell = |html: &mut String, figure: &Figure| {
            let _ = write!(
                html,
                "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a></td>",
                figure.path
            );
        };
        // The old frame has a cell where the shot has one, and an empty one where it has not (the
        // prototype's caves were lit by hero A and night, not B).
        if compare {
            match &section.old {
                Some(old) => cell(&mut html, old),
                None => html.push_str("<td>no frame of the old sheet</td>"),
            }
        }
        for figure in &section.combinations {
            cell(&mut html, figure);
        }
        for figure in &section.stills {
            cell(&mut html, figure);
        }
        html.push_str("</tr>");
        if !section.descent.is_empty() {
            let _ = write!(
                html,
                "<tr><td class=name>the descent, at the game's settings, left to right</td>\
                 <td colspan={}><div class=descent>",
                width - 1
            );
            for figure in &section.descent {
                let _ = write!(
                    html,
                    "<figure class=small><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a><figcaption>{1}</figcaption></figure>",
                    figure.path, figure.label
                );
            }
            html.push_str("</div></td></tr>");
        }
    }
    html.push_str("</table>");
    std::fs::write(out.join("index.html"), html)?;
    Ok(())
}

/// Renders the shots, writes their images and the sheet, and returns the sheet's path.
pub fn run(options: &Options) -> Result<PathBuf, Box<dyn Error>> {
    let began = Instant::now();
    std::fs::create_dir_all(&options.out)?;
    let ground_level = if options.short {
        f64::from(TEST_RADIUS)
    } else {
        f64::from(crate::tool_planet().radius)
    };
    // The shot list, then the eight Province places (#420), which `--shot` picks by name.
    let all: Vec<&Shot> = SHOTS.iter().chain(&PROVINCE_SHOTS).collect();
    let (planet, guard_first, shots): (Planet, usize, Vec<usize>) = if options.short {
        // The shots' places are those of the home 100 km Planet. On the test one they are in
        // empty space, which is enough to run every step of the render.
        let descent = SHOTS.iter().position(|s| s.name == "dark descent").unwrap();
        (
            Planet::new(WorldMap::with_radius(
                crate::SEED,
                TEST_MAP_SIZE,
                TEST_RADIUS,
            )),
            crate::loader::GUARD_FIRST + 2,
            vec![0, descent],
        )
    } else {
        eprintln!("making the world map (about 25 s)...");
        let planet = crate::planet_of(crate::world_map().0);
        let first = crate::loader::GUARD_FIRST;
        (planet, first, (0..all.len()).collect())
    };
    // `--shot`: only the shots with those names in them, in a short run too.
    let shots: Vec<usize> = shots
        .into_iter()
        // A Province place only by a name that says so, so that `--shot canyon` and a run without
        // `--shot` stay the shot list's.
        .filter(|&n| n < SHOTS.len() || options.only.iter().any(|o| o.contains("province")))
        .filter(|&n| {
            // The day sheet has its own shots, unless some are asked for by name.
            !options.day
                || options.short
                || !options.only.is_empty()
                || DAY_SHOTS.contains(&all[n].name)
        })
        .filter(|&n| {
            options.only.is_empty()
                || options
                    .only
                    .iter()
                    .any(|o| all[n].name.contains(o.as_str()))
        })
        .collect();
    if shots.is_empty() {
        return Err(format!("no shot has {:?} in its name", options.only).into());
    }
    // The day sheet's latitude: its own, or the Spawn's of this Planet, which is where the game
    // fits its sky.
    let latitude = options
        .latitude
        .unwrap_or_else(|| crate::spawn_latitude(&planet));
    let (w, h) = options.size;
    let d0 = f64::from(h) / (2.0 * 35f64.to_radians().tan()) / f64::from(1u32 << options.d0_shift);
    let mut sections = Vec::new();
    for n in shots {
        let shot = all[n];
        let t = Instant::now();
        eprintln!("[{n}] {}: building the place", shot.name);
        let site = shot.keys[0].position;
        // The full run's ring is the shot's own place. A short run's sites are in empty space,
        // above whatever the test Planet has in that direction: where that is deep sea, a ring
        // about it is a column of water 2.7 km tall at a slant, whose bounding box has 32 billion
        // bricks (it took 461 s to make the first shot's, after #290 moved the test Planet's
        // sea), so the short run's ring is the test Planet's Spawn, as every other test's is.
        let ring_at = if options.short { planet.spawn() } else { site };
        let mut store = planet.crust_around(ring_at, ring(options.short), crate::RING_LEVELS - 1);
        crate::loader::hold_guard(&mut store, &planet, guard_first);
        let written = place_stamps(&mut store, shot);
        let mut scene = crate::planet_scene(&store, site, Bands::with_d0(d0), planet.max_radius())?;
        crate::bench::caves::fill(&mut scene, &mut store, site)?;
        // The shipped Materials and the prototype's eight crystals.
        let mut gpu = Offscreen::with_materials(Resolution::native(w, h), &scene, stamps::table())?;
        gpu.set_flat_ambient(false);
        gpu.set_denoise(render::Denoise::Full);
        gpu.set_sharpening(render::SHARPENING);
        eprintln!(
            "[{n}] {}: {written} stamp Voxels, ready in {:.0} s; {}",
            shot.name,
            t.elapsed().as_secs_f64(),
            gpu.gpu_info().name
        );
        let dir = format!("{n:02}-{}", slug(shot.name));
        std::fs::create_dir_all(options.out.join(&dir))?;
        let mut section = Section {
            name: shot.name,
            subject: shot.subject,
            stills: Vec::new(),
            old: None,
            combinations: Vec::new(),
            descent: Vec::new(),
            versus: Vec::new(),
            strip: Vec::new(),
        };
        gpu.set_planet_radius(ground_level);
        // The clouds draw at the machine's ceiling, as a kept picture must: the controller adapts to
        // this run's timings, and a contact sheet does not follow them (#337).
        gpu.pin_cloud_tier_to_machine();
        gpu.pin_gi_rays_to_machine();
        // The Primary images are drawn under the Weather the flags say (#335); clear by default.
        gpu.set_weather(options.weather);
        let position = still_camera(shot).position;
        gpu.set_falls(&brick_store::nearest_fall_feet(
            position,
            planet.map().mist_falls(),
            &machine::profile(),
        ));
        gpu.set_water_time(options.water_time);
        gpu.set_water_wind(options.water_wind);
        gpu.pin_water_tier(options.water_tier);
        gpu.pin_specular_tier(options.specular_tier);
        if options.gi {
            let camera = still_camera(shot);
            gpu.set_sun(sun_of(shot, &camera));
            let spp = if shot.cave.is_some() {
                options.spp * CAVE_SPP_FACTOR
            } else {
                options.spp
            };
            gi_versus(&mut gpu, &camera, &dir, spp, options, &mut section)?;
            eprintln!(
                "[{n}] {}: done in {:.0} s",
                shot.name,
                t.elapsed().as_secs_f64()
            );
            sections.push(section);
            continue;
        }
        if options.day {
            day_strip(&mut gpu, shot, &dir, options, latitude, &mut section)?;
            eprintln!(
                "[{n}] {}: done in {:.0} s",
                shot.name,
                t.elapsed().as_secs_f64()
            );
            sections.push(section);
            continue;
        }
        if options.atmosphere {
            versus(&mut gpu, shot, &dir, options, &mut section)?;
            if STRIP_SHOTS.contains(&shot.name) {
                time_of_day(&mut gpu, shot, &dir, options, &mut section)?;
            }
            eprintln!(
                "[{n}] {}: done in {:.0} s",
                shot.name,
                t.elapsed().as_secs_f64()
            );
            sections.push(section);
            continue;
        }
        // The game's settings first, for the Primary still and the descent; then the combinations.
        primary_still(&mut gpu, shot, &dir, options, &mut section)?;
        if shot.name == "dark descent" {
            descent(&mut gpu, shot, &dir, options, &mut section)?;
        }
        combinations(&mut gpu, shot, &dir, options, &mut section)?;
        eprintln!(
            "[{n}] {}: done in {:.0} s",
            shot.name,
            t.elapsed().as_secs_f64()
        );
        sections.push(section);
    }
    if options.gi {
        sections.push(emissive_room(options)?);
        write_gi_sheet(&options.out, &sections, options, began.elapsed())?;
    } else if options.day {
        write_day_sheet(&options.out, &sections, options, began.elapsed())?;
    } else if options.atmosphere {
        write_atmosphere_sheet(&options.out, &sections, options, began.elapsed())?;
    } else {
        write_sheet(&options.out, &sections, options, began.elapsed())?;
    }
    let sheet = options.out.join("index.html");
    eprintln!(
        "wrote {} ({:.0} s)",
        sheet.display(),
        began.elapsed().as_secs_f64()
    );
    Ok(sheet)
}

/// The GI sheet's three images of a view, in the order of its columns: the Reference, Primary with
/// the flat ambient it had before #54, and Primary with the radiance cache.
const GI_COLUMNS: [&str; 3] = [
    "the Reference (the truth)",
    "Primary before #54: the flat ambient of 0.25",
    "Primary with the radiance cache's GI",
];

/// The view at the game's settings as the Reference has it, then as Primary draws it, settled
/// (the window's view of a camera that has stopped), with the flat ambient and with GI.
fn gi_versus(
    gpu: &mut Offscreen,
    camera: &Camera,
    dir: &str,
    spp: u32,
    options: &Options,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    gpu.set_stages(Stages::default());
    let reference = gpu.render_reference(camera, spp);
    let mut images = vec![("reference", reference)];
    for (slug, flat) in [("primary-flat", true), ("primary-gi", false)] {
        gpu.set_flat_ambient(flat);
        // The flat baseline is main's Primary of before the denoiser; the GI image is the game's.
        gpu.set_denoise(if flat {
            render::Denoise::Off
        } else {
            render::Denoise::Full
        });
        gpu.set_sharpening(if flat { 0.0 } else { render::SHARPENING });
        // A new history, and a cache with nothing in it.
        gpu.reset_accumulation();
        let settled = still_settled(gpu, camera, options);
        images.push((slug, settled));
    }
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    for (slug, image) in images {
        let file = format!("{dir}/{slug}.png");
        write_png(&options.out.join(&file), &image)?;
        section.versus.push(Figure {
            path: file,
            label: String::new(),
        });
    }
    Ok(())
}

/// The emissive room of the bench's convergence phase (#54): a closed box of rock lit by one block
/// of warm light, in the three images of the GI sheet.
fn emissive_room(options: &Options) -> Result<Section, Box<dyn Error>> {
    let view = crate::bench::convergence::emissive_room();
    let (w, h) = options.size;
    let mut gpu = view.offscreen(Resolution::native(w, h))?;
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    gpu.pin_gi_rays_to_machine();
    let dir = "room";
    std::fs::create_dir_all(options.out.join(dir))?;
    let mut section = Section {
        name: "emissive room",
        subject: "a closed box of rock, lit by one block of warm light on the floor (the bench's room)",
        stills: Vec::new(),
        old: None,
        combinations: Vec::new(),
        descent: Vec::new(),
        versus: Vec::new(),
        strip: Vec::new(),
    };
    gi_versus(
        &mut gpu,
        &view.camera,
        dir,
        options.spp,
        options,
        &mut section,
    )?;
    Ok(section)
}

fn write_gi_sheet(
    out: &Path,
    sections: &[Section],
    options: &Options,
    took: Duration,
) -> Result<(), Box<dyn Error>> {
    let mut html = String::new();
    html.push_str(
        "<!doctype html><meta charset=utf-8><title>look-dev GI (#54)</title>\
         <style>body{font:14px system-ui;margin:1.5em;background:#16171a;color:#ddd}\
         h1{font-weight:600}p.d{max-width:90ch;color:#aaa}\
         table{border-collapse:collapse}th,td{vertical-align:top;padding:4px 6px;border-top:1px solid #444}\
         th{font-size:12px;font-weight:500;color:#aaa;text-align:left;max-width:420px}\
         td.name{max-width:190px;font-size:12px;color:#aaa;position:sticky;left:0;background:#16171a}\
         td.name b{color:#ddd;font-size:15px}img{display:block;width:420px;height:auto}</style>",
    );
    let (w, h) = options.size;
    let _ = write!(
        html,
        "<h1>Look-dev: GI and emissive Voxels (#54)</h1>\
         <p class=d>Rendered at {w}&times;{h} at the game's settings (smooth normals with the face bias, \
         auto-exposure and bloom, the game's look). Left to right: the Reference ({} samples a \
         pixel, {}&times; that in the caves), Primary as it was before the radiance cache (a flat ambient of 0.25 of \
         the surface's colour), and Primary with the cache's GI, both after {} frames of a still camera as the \
         window shows a view that has stopped. The Reference is the truth: the cache's image is the one to hold to it, \
         with the art direction where it was. Took {:.0} s.{}</p>",
        options.spp,
        CAVE_SPP_FACTOR,
        settle_frames(options),
        took.as_secs_f64(),
        if options.short {
            " <b>A smoke test: the test Planet, which the places are not on.</b>"
        } else {
            ""
        }
    );
    html.push_str("<table><tr><th>shot</th>");
    for column in GI_COLUMNS {
        let _ = write!(html, "<th>{column}</th>");
    }
    html.push_str("</tr>");
    for section in sections {
        let _ = write!(
            html,
            "<tr><td class=name><b>{}</b><br>{}</td>",
            section.name, section.subject
        );
        for figure in &section.versus {
            let _ = write!(
                html,
                "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a></td>",
                figure.path
            );
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    std::fs::write(out.join("index.html"), html)?;
    Ok(())
}

/// The looks of the atmosphere's sheet, in the order of its columns.
const VERSUS: [(&str, &str, Look); 2] = [
    (
        "gradient",
        "the old gradient sky and haze (1/300 per m)",
        Look::HERO_B_GRADIENT,
    ),
    ("atmosphere", "the game's atmosphere", Look::PHYSICAL),
];

/// The shot at the game's settings (smooth normals with the face bias, auto-exposure and
/// bloom) under each of [`VERSUS`]: the Reference image, then Primary settled (the window's view
/// of a camera that has stopped). The sun, the camera and everything but the look are the same.
fn versus(
    gpu: &mut Offscreen,
    shot: &Shot,
    dir: &str,
    options: &Options,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    let camera = still_camera(shot);
    gpu.set_sun(sun_of(shot, &camera));
    gpu.set_stages(Stages::default());
    let spp = if shot.cave.is_some() {
        options.spp * CAVE_SPP_FACTOR
    } else {
        options.spp
    };
    for (view, reference) in [("reference", true), ("primary", false)] {
        for (slug, _, look) in VERSUS {
            let t = Instant::now();
            gpu.set_look(look);
            let image = if reference {
                gpu.render_reference(&camera, spp)
            } else {
                gpu.reset_accumulation();
                still_settled(gpu, &camera, options)
            };
            let file = format!("{dir}/{view}-{slug}.png");
            write_png(&options.out.join(&file), &image)?;
            section.versus.push(Figure {
                path: file,
                label: String::new(),
            });
            eprintln!("    {view}, {slug}: {:.0} s", t.elapsed().as_secs_f64());
        }
    }
    Ok(())
}

/// The shot's Reference view at each of [`STRIP_ELEVATIONS`] under the game's atmosphere, at the
/// game's settings: only the sun's height changes.
fn time_of_day(
    gpu: &mut Offscreen,
    shot: &Shot,
    dir: &str,
    options: &Options,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    let camera = still_camera(shot);
    gpu.set_stages(Stages::default());
    let (slug, _, look) = VERSUS[1];
    gpu.set_look(look);
    for elevation in STRIP_ELEVATIONS {
        let t = Instant::now();
        gpu.set_sun(sun_at(&camera, elevation));
        let image = gpu.render_reference(&camera, options.spp);
        let file = format!("{dir}/strip-{elevation:+03}-{slug}.png");
        write_png(&options.out.join(&file), &image)?;
        section.strip.push(Figure {
            path: file,
            label: format!("{elevation:+.0}&deg;"),
        });
        eprintln!(
            "    time of day, {slug}, sun {elevation:+.0} deg: {:.0} s",
            t.elapsed().as_secs_f64()
        );
    }
    Ok(())
}

/// The camera of the day sheet's shot: its still camera, or for the Zoom's far end, the last frame of
/// its path, over 3 Planet radii out.
fn day_camera(shot: &Shot) -> Camera {
    if shot.name.starts_with("pull-out") {
        shot.path().camera_at(shot.frames - 1, shot.frames)
    } else {
        still_camera(shot)
    }
}

/// The frame that puts the day's sky in a shot's own: the evening's sun [`SUN_FROM_FORWARD`] degrees
/// from the camera's forward on its left (as [`sun_for`] has it), so that the golden hour is hero
/// light B's. At night, `face_moon` turns the frame about the up so that the moon is that many degrees
/// right of forward: the day's turn is where the stars are and not where the camera looks, so the night
/// is shown the way the player would turn to the moon.
pub(super) fn sky_frame(camera: &Camera, sky: &DaySky, face_moon: Option<f64>) -> LocalFrame {
    let up = camera.horizon_up;
    let forward = camera.forward();
    let tilt = dot(forward, up);
    // A camera looking straight down (from orbit) has no heading of its own: the frame's is the
    // zero-yaw one.
    let flat = if tilt.abs() > 0.999 {
        camera.back.map(|c| -c)
    } else {
        unit(std::array::from_fn(|a| forward[a] - up[a] * tilt))
    };
    let side = cross(up, flat);
    let mut frame = LocalFrame {
        side,
        up,
        back: flat.map(|c| -c),
    };
    if let Some(off) = face_moon {
        // `sky.moon` is in the frame's own axes: its azimuth from `back` towards `side` (the
        // camera's left), and the turn that puts it `off` degrees right of forward.
        let [x, _, z] = sky.moon.map(f64::from);
        let turn = (180.0 + off).to_radians() - x.atan2(z);
        let (s, c) = turn.sin_cos();
        let (back, side) = (frame.back, frame.side);
        frame.back = std::array::from_fn(|a| back[a] * c + side[a] * s);
        frame.side = std::array::from_fn(|a| side[a] * c - back[a] * s);
    }
    frame
}

/// The shot at each of [`day_times`], in both views at the game's settings: the Reference image,
/// and Primary settled (the window's view of a camera that has stopped), with the world clock
/// stopped at the time. The exposure is set at once for each (the Reference holds the one it meters,
/// and Primary's first frame has nothing to adapt from), so each image is the one a player
/// who has been there a few seconds sees.
fn day_strip(
    gpu: &mut Offscreen,
    shot: &Shot,
    dir: &str,
    options: &Options,
    latitude: f64,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    let camera = day_camera(shot);
    let fit = SkyFit::at_spawn(latitude);
    gpu.set_stages(Stages::default());
    let spp = if shot.cave.is_some() {
        options.spp * CAVE_SPP_FACTOR
    } else {
        options.spp
    };
    for (view, reference) in [("reference", true), ("primary", false)] {
        for (name, time) in day_times(&fit) {
            let t = Instant::now();
            let sky = DaySky::on(&fit, time, options.date, latitude);
            let face = (name == "night").then_some(25.0);
            gpu.set_sky_frame(Some(sky_frame(&camera, &sky, face)));
            gpu.set_day_sky(sky, true);
            let image = if reference {
                gpu.render_reference(&camera, spp)
            } else {
                gpu.reset_accumulation();
                // One frame with nothing carried over sets the exposure at once.
                gpu.render(&camera);
                still_settled(gpu, &camera, options)
            };
            let file = format!("{dir}/{view}-{}.png", slug(name));
            write_png(&options.out.join(&file), &image)?;
            section.strip.push(Figure {
                path: file,
                label: format!("{name} ({:.1} h)", time * 24.0),
            });
            eprintln!("    {view}, {name}: {:.0} s", t.elapsed().as_secs_f64());
        }
    }
    gpu.set_sky_frame(None);
    Ok(())
}

fn write_day_sheet(
    out: &Path,
    sections: &[Section],
    options: &Options,
    took: Duration,
) -> Result<(), Box<dyn Error>> {
    let mut html = String::new();
    html.push_str(
        "<!doctype html><meta charset=utf-8><title>look-dev: the day (#203)</title>\
         <style>body{font:14px system-ui;margin:1.5em;background:#16171a;color:#ddd}\
         h1{font-weight:600}p.d{max-width:90ch;color:#aaa}\
         table{border-collapse:collapse}th,td{vertical-align:top;padding:4px 6px;border-top:1px solid #444}\
         th{font-size:12px;font-weight:500;color:#aaa;text-align:left;max-width:300px}\
         td.name{max-width:190px;font-size:12px;color:#aaa;position:sticky;left:0;background:#16171a}\
         td.name b{color:#ddd;font-size:15px}img{display:block;width:300px;height:auto}</style>",
    );
    let (w, h) = options.size;
    let _ = write!(
        html,
        "<h1>The day (#203)</h1>\
         <p class=d>Rendered at {w}&times;{h} at the game's settings by the renderer's own pipeline, the world \
         clock stopped at each time of day: the sun through the art direction's palette (hero light B near the \
         golden hour, then dusk, then night), the moon (a dim, cool key light that is the one shadowed light \
         while the sun is down), the stars and the violet night sky. For each shot, the Reference ({} samples a \
         pixel, {}&times; that in the cave) over Primary settled after {} frames of a still camera. At night the \
         view is turned to the moon. Took {:.0} s.{}</p>",
        options.spp,
        CAVE_SPP_FACTOR,
        settle_frames(options),
        took.as_secs_f64(),
        if options.short {
            " <b>A smoke test: tiny images, of nothing in particular.</b>"
        } else {
            ""
        }
    );
    html.push_str("<table>");
    for section in sections {
        let columns = day_times(&SkyFit::at_spawn(0.0)).len();
        for (row, view) in ["Reference", "Primary (settled)"].iter().enumerate() {
            html.push_str("<tr>");
            if row == 0 {
                let _ = write!(
                    html,
                    "<td class=name rowspan=2><b>{}</b><br>{}</td>",
                    section.name, section.subject
                );
            }
            for figure in section.strip[row * columns..][..columns].iter() {
                let _ = write!(
                    html,
                    "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a>{1} &mdash; {2}</td>",
                    figure.path, view, figure.label
                );
            }
            html.push_str("</tr>");
        }
    }
    html.push_str("</table>");
    std::fs::write(out.join("index.html"), html)?;
    Ok(())
}

fn write_atmosphere_sheet(
    out: &Path,
    sections: &[Section],
    options: &Options,
    took: Duration,
) -> Result<(), Box<dyn Error>> {
    let mut html = String::new();
    html.push_str(
        "<!doctype html><meta charset=utf-8><title>look-dev: the atmosphere (#53)</title>\
         <style>body{font:14px system-ui;margin:1.5em;background:#16171a;color:#ddd}\
         h1{font-weight:600}p.d{max-width:90ch;color:#aaa}\
         table{border-collapse:collapse}th,td{vertical-align:top;padding:4px 6px;border-top:1px solid #444}\
         th{font-size:12px;font-weight:500;color:#aaa;text-align:left;max-width:420px}\
         td.name{max-width:190px;font-size:12px;color:#aaa;position:sticky;left:0;background:#16171a}\
         td.name b{color:#ddd;font-size:15px}img{display:block;width:420px;height:auto}</style>",
    );
    let (w, h) = options.size;
    let _ = write!(
        html,
        "<h1>The atmosphere against today's gradient (#53)</h1>\
         <p class=d>Rendered at {w}&times;{h} by the renderer's own pipeline: the game's look, the sun {SUN_FROM_FORWARD}&deg; \
         from each shot's forward ({SUN_ELEVATION}&deg; up), the game's settings (smooth normals with the face \
         bias, auto-exposure and bloom). Each row is a shot. The first two columns are the Reference view ({} samples a \
         pixel, {}&times; in the caves) under the old gradient sky and 1/300 per metre haze, then under the game's atmosphere; the \
         last two are Primary, settled after {} frames of a still camera, under each. Only the look changes between a \
         pair: the camera, the sun's direction, the Planet and the settings are the same. Below them, the time of day. \
         Took {:.0} s.{}</p>",
        options.spp,
        CAVE_SPP_FACTOR,
        settle_frames(options),
        took.as_secs_f64(),
        if options.short {
            " <b>A smoke test: the test Planet, which the places are not on.</b>"
        } else {
            ""
        }
    );
    html.push_str("<table><tr><th>shot</th>");
    for view in ["Reference", "Primary, settled"] {
        for (_, label, _) in VERSUS {
            let _ = write!(html, "<th>{view}: {label}</th>");
        }
    }
    html.push_str("</tr>");
    for section in sections {
        let _ = write!(
            html,
            "<tr><td class=name><b>{}</b><br>{}</td>",
            section.name, section.subject
        );
        for figure in &section.versus {
            let _ = write!(
                html,
                "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a></td>",
                figure.path
            );
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>");
    let strips: Vec<&Section> = sections.iter().filter(|s| !s.strip.is_empty()).collect();
    if !strips.is_empty() {
        let _ = write!(
            html,
            "<h1>The sky by the time of day (#53)</h1>\
             <p class=d>The Reference view at the game's settings, the sun {SUN_FROM_FORWARD}&deg; from each \
             shot's forward as above, at six elevations: night, dusk, the horizon, {SUN_ELEVATION}&deg;, the \
             afternoon and midday. The display's auto-exposure settles on each image, as it does in the game \
             after a moment, so a dark sky is not as dark here as it is in the first frames of a night.</p>"
        );
        html.push_str("<table><tr><th>shot</th><th>look</th>");
        for elevation in STRIP_ELEVATIONS {
            let _ = write!(html, "<th>sun {elevation:+.0}&deg;</th>");
        }
        html.push_str("</tr>");
        for section in strips {
            let _ = write!(
                html,
                "<tr><td class=name><b>{}</b></td><td class=name>{}</td>",
                section.name, VERSUS[1].1
            );
            for figure in &section.strip {
                let _ = write!(
                    html,
                    "<td><a href=\"{0}\"><img src=\"{0}\" loading=lazy></a></td>",
                    figure.path
                );
            }
            html.push_str("</tr>");
        }
        html.push_str("</table>");
    }
    std::fs::write(out.join("index.html"), html)?;
    Ok(())
}

/// The camera of a shot's stills: its second keyframe, or its first if it has one frame.
fn still_camera(shot: &Shot) -> Camera {
    let path = shot.path();
    let frames = path.keyframe_frames(shot.frames);
    let still = *frames.get(1).unwrap_or(&frames[0]);
    path.camera_at(still, shot.frames)
}

/// Frames of a still camera that the settled Primary image has. The upscaler's history (16 frames)
/// is full long before; the count is for the radiance cache, which light reaches last in deep
/// shade: under dense trees the dark half of the picture is 11% short at 32 frames, 2% at 64 and
/// within 0.1 of a display value of 256 frames at 128 (#486, a new renderer at each view).
const SETTLE_FRAMES: u32 = 128;

pub(super) fn settle_frames(options: &Options) -> u32 {
    if options.short { 2 } else { SETTLE_FRAMES }
}

/// What a window shows a view that has stopped: the Primary image after [`settle_frames`] frames of
/// a still camera whose exposure is where it settles. The exposure adapts over seconds (tau 2.5 s),
/// so frames alone would leave it a step of the way there (#486): it is set at once after a first
/// run of frames, which gathers the light it is measured from, and the histories then start over.
/// Set on the last frame instead, the upscaler's history is of the darker or brighter exposure and
/// its clamp keeps that in squares round every traced pixel that stands out (#489).
pub(super) fn still_settled(gpu: &mut Offscreen, camera: &Camera, options: &Options) -> Image {
    let frames = settle_frames(options);
    for _ in 1..frames {
        gpu.draw_upscaled(camera);
    }
    gpu.render_upscaled_first(camera);
    gpu.reset_accumulation();
    for _ in 1..frames {
        gpu.draw_upscaled(camera);
    }
    gpu.render_upscaled(camera)
}

/// The shot's Primary image from its still camera, at the game's settings: one frame, which has
/// the sun's shadows from two samples of the disc a pixel (#52) and goes through the denoiser's
/// filter with no history (#55: `render` has no denoiser, so the frame is drawn as a window draws
/// its first), and the same view after
/// [`SETTLE_FRAMES`] frames of a camera that has not moved, which is what a window shows a view that
/// has stopped.
fn primary_still(
    gpu: &mut Offscreen,
    shot: &Shot,
    dir: &str,
    options: &Options,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    let camera = still_camera(shot);
    gpu.set_stages(Stages::default());
    gpu.set_sun(sun_of(shot, &camera));
    gpu.reset_accumulation();
    let primary = gpu.render_upscaled(&camera);
    let file = format!("{dir}/primary.png");
    write_png(&options.out.join(&file), &primary)?;
    section.stills.push(Figure {
        path: file,
        label: String::new(),
    });
    // The upscaler's history starts with the first of these frames, whatever the last shot or the
    // single frame left in it, and the camera does not move.
    gpu.reset_accumulation();
    let settled = still_settled(gpu, &camera, options);
    let file = format!("{dir}/primary-settled.png");
    write_png(&options.out.join(&file), &settled)?;
    section.stills.push(Figure {
        path: file,
        label: String::new(),
    });
    Ok(())
}

/// The shot's Reference image under every normal setting. The old frame of the shot
/// (`--compare`) goes in first, if the folder has it.
fn combinations(
    gpu: &mut Offscreen,
    shot: &Shot,
    dir: &str,
    options: &Options,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    if let Some(old) = &options.compare {
        let from = old.join(dir).join("hero-hero-b.png");
        if from.exists() {
            let file = format!("{dir}/old-hero-b.png");
            std::fs::copy(&from, options.out.join(&file))?;
            section.old = Some(Figure {
                path: file,
                label: String::new(),
            });
        } else {
            eprintln!("    no {} in the old sheet", from.display());
        }
    }
    let camera = still_camera(shot);
    gpu.set_sun(sun_of(shot, &camera));
    let spp = if shot.cave.is_some() {
        options.spp * CAVE_SPP_FACTOR
    } else {
        options.spp
    };
    for normals in NORMALS {
        let t = Instant::now();
        gpu.set_stages(normals.stages());
        // The accumulation starts over here: the normals are part of what is lit.
        let image = gpu.render_reference(&camera, spp);
        let file = format!("{dir}/reference-{}.png", normals.slug());
        write_png(&options.out.join(&file), &image)?;
        section.combinations.push(Figure {
            path: file,
            label: String::new(),
        });
        eprintln!("    {}: {:.0} s", normals.slug(), t.elapsed().as_secs_f64());
    }
    Ok(())
}

/// The dark descent as a Primary sequence on a 60 Hz clock: every frame of the shot is drawn the
/// way a window draws one (`Offscreen::draw_frame`, which moves the exposure by the time since the
/// last frame), and `options.descent_frames` of them, evenly over the shot, are written.
fn descent(
    gpu: &mut Offscreen,
    shot: &Shot,
    dir: &str,
    options: &Options,
    section: &mut Section,
) -> Result<(), Box<dyn Error>> {
    let path = shot.path();
    let written = options.descent_frames.max(2);
    let last = shot.frames - 1;
    let at: Vec<u32> = (0..written)
        .map(|k| (f64::from(k) * f64::from(last) / f64::from(written - 1)).round() as u32)
        .collect();
    // The sun of the shot's first frame all the way: the light does not move, the eye adapts.
    gpu.set_sun(sun_for(&path.camera_at(0, shot.frames)));
    // The still before it left Primary's exposure at the still's metering. The strip starts from
    // frame 0's own, as the prototype's curve did: one frame of it, with nothing carried over,
    // sets the exposure at once.
    gpu.render(&path.camera_at(0, shot.frames));
    let t = Instant::now();
    for frame in 0..shot.frames {
        let camera = path.camera_at(frame, shot.frames);
        let now = Duration::from_secs_f64(f64::from(frame) / 60.0);
        gpu.draw_frame(&camera, false, now);
        if let Some(k) = at.iter().position(|&f| f == frame) {
            let file = format!("{dir}/descent-{k:02}.png");
            write_png(&options.out.join(&file), &gpu.shown())?;
            section.descent.push(Figure {
                path: file,
                label: format!("frame {frame} &middot; {:.2} s", f64::from(frame) / 60.0),
            });
        }
    }
    eprintln!(
        "    descent ({} frames): {:.0} s",
        shot.frames,
        t.elapsed().as_secs_f64()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_night_shot_turns_the_moon_to_the_side_asked() {
        for target in [[0.0, 0.0, -10.0], [7.0, 2.0, 3.0]] {
            let camera = Camera::looking_at([0.0; 3], target);
            let sky = DaySky::on(&SkyFit::at_spawn(45.0), 0.0, PINNED_DATE, 45.0);
            for off in [0.0f64, 25.0, -90.0] {
                let moon = sky_frame(&camera, &sky, Some(off)).to_world(sky.moon);
                // Level with the horizon, which is +y here.
                let level = |v: [f64; 3]| [v[0], v[2]].map(|c| c / v[0].hypot(v[2]));
                let m = level(moon.map(f64::from));
                let along = |v: [f64; 3]| m[0] * level(v)[0] + m[1] * level(v)[1];
                let (ahead, right) = (along(camera.forward()), along(camera.right()));
                let want = off.to_radians();
                assert!(
                    (ahead - want.cos()).abs() < 1e-4 && (right - want.sin()).abs() < 1e-4,
                    "{off} degrees right: {ahead} ahead, {right} right"
                );
            }
        }
    }

    #[test]
    fn the_arguments_are_out_size_and_spp_with_the_documented_defaults() {
        let o = parse(args(&["--out", "d"])).unwrap();
        assert_eq!((o.size, o.spp, o.short), ((1280, 720), 64, false));
        assert_eq!(o.compare, None);
        let o = parse(args(&["--out", "d", "--compare", "old"])).unwrap();
        assert_eq!(o.compare, Some(PathBuf::from("old")));
        let o = parse(args(&["--out", "d", "--size", "640x360", "--spp", "16"])).unwrap();
        assert_eq!((o.size, o.spp), ((640, 360), 16));
        let o = parse(args(&["--out", "d", "--short"])).unwrap();
        assert!(o.short && o.size.0 < 100 && o.spp == 1);
        let o = parse(args(&[
            "--out", "d", "--shot", "canyon", "--shot", "forest",
        ]))
        .unwrap();
        assert_eq!(o.only, ["canyon", "forest"]);
        assert!(parse(args(&["--out", "d"])).unwrap().only.is_empty());
        assert!(parse(args(&["--out", "d", "--shot"])).is_err());
        assert!(parse(args(&[])).is_err(), "--out is required");
        assert!(parse(args(&["--out", "d", "--size", "big"])).is_err());
        assert!(parse(args(&["--out", "d", "--spp", "0"])).is_err());
        assert!(parse(args(&["--out", "d", "--nope"])).is_err());
    }

    #[test]
    fn the_day_sheet_pins_late_spring_at_the_spawn_and_the_date_and_latitude_jump() {
        let o = parse(args(&["--out", "d", "--day"])).unwrap();
        assert_eq!((o.date, o.latitude), (3, None));
        let o = parse(args(&[
            "--out",
            "d",
            "--day",
            "--date",
            "12",
            "--latitude",
            "-45.5",
        ]))
        .unwrap();
        assert_eq!((o.date, o.latitude), (12, Some(-45.5)));
        // Without --day they would be silent: an error.
        for lonely in [&["--date", "12"][..], &["--latitude", "-45"]] {
            let mut a = vec!["--out", "d"];
            a.extend_from_slice(lonely);
            let error = parse(args(&a)).unwrap_err();
            assert!(error.contains("--day"), "{lonely:?}: {error}");
        }
        for bad in [
            &["--date", "16"][..],
            &["--date", "-1"],
            &["--date", "x"],
            &["--latitude", "91"],
            &["--latitude", "nan"],
        ] {
            let mut a = vec!["--out", "d"];
            a.extend_from_slice(bad);
            assert!(parse(args(&a)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_water_time_flag_is_seconds_not_below_zero_and_defaults_to_zero() {
        assert_eq!(parse(args(&["--out", "d"])).unwrap().water_time, 0.0);
        let o = parse(args(&["--out", "d", "--water-time", "12.5"])).unwrap();
        assert_eq!(o.water_time, 12.5);
        for bad in ["-1", "x", "inf"] {
            assert!(parse(args(&["--out", "d", "--water-time", bad])).is_err());
        }
    }

    #[test]
    fn the_gi_reach_flag_pins_the_tier_or_a_reach_and_defaults_to_none() {
        assert_eq!(parse(args(&["--out", "d"])).unwrap().gi_reach, None);
        let o = parse(args(&["--out", "d", "--gi-reach", "ceiling"])).unwrap();
        assert_eq!(o.gi_reach, Some(render::GiReach::CEILING));
        let o = parse(args(&["--out", "d", "--gi-reach", "3.3km"])).unwrap();
        assert_eq!(o.gi_reach.unwrap().voxels, 66_000);
        for bad in [["--gi-reach", "x"], ["--gi-reach", "-1"]] {
            assert!(
                parse(args(&["--out", "d", bad[0], bad[1]])).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_test_set_has_its_own_defaults_and_its_flags_need_it() {
        let o = parse(args(&["--out", "d", "--test-set"])).unwrap();
        assert!(o.test_set.on);
        assert_eq!((o.size, o.spp, o.d0_shift), ((2560, 1440), 256, 0));
        let o = parse(args(&[
            "--out",
            "d",
            "--test-set",
            "--small",
            "--label",
            "today",
            "--frames",
            "30",
            "--size",
            "320x180",
            "--d0-shift",
            "2",
        ]))
        .unwrap();
        assert_eq!((o.size, o.d0_shift), ((320, 180), 2));
        for alone in [
            &["--small"][..],
            &["--label", "x"],
            &["--frames", "3"],
            &["--clips", "f.toml"],
            &["--references", "r"],
            &["--references-only", "1"],
            &["--resume"],
        ] {
            let mut list = args(&["--out", "d"]);
            list.extend(args(alone));
            assert!(parse(list).is_err(), "{alone:?}");
        }
        for other in ["--tour", "--day", "--gi", "--clouds"] {
            assert!(
                parse(args(&["--out", "d", "--test-set", other])).is_err(),
                "{other}"
            );
        }
        assert!(parse(args(&["--out", "d", "--test-set", "--frames", "0"])).is_err());

        let o = parse(args(&[
            "--out",
            "d",
            "--test-set",
            "--references",
            "r",
            "--references-only",
            "0",
            "--resume",
        ]))
        .unwrap();
        assert_eq!(o.test_set.references, Some(PathBuf::from("r")));
        assert_eq!(o.test_set.references_only, Some(0));
        assert!(o.test_set.resume);
        assert!(
            parse(args(&[
                "--out",
                "d",
                "--test-set",
                "--references-only",
                "x"
            ]))
            .is_err()
        );
    }

    #[test]
    fn the_d0_shift_is_a_test_only_count_of_levels_from_zero_to_ten() {
        assert_eq!(parse(args(&["--out", "d"])).unwrap().d0_shift, 0);
        assert_eq!(
            parse(args(&["--out", "d", "--d0-shift", "5"]))
                .unwrap()
                .d0_shift,
            5
        );
        for bad in ["11", "-1", "x"] {
            assert!(parse(args(&["--out", "d", "--d0-shift", bad])).is_err());
        }
    }

    #[test]
    fn the_water_wind_and_tier_flags_pin_what_the_machine_would_choose() {
        let o = parse(args(&["--out", "d"])).unwrap();
        assert_eq!((o.water_wind, o.water_tier), (None, None));
        let o = parse(args(&[
            "--out",
            "d",
            "--water-wind",
            "6,-2.5",
            "--water-tier",
            "floor",
        ]))
        .unwrap();
        assert_eq!(o.water_wind, Some([6.0, 0.0, -2.5]));
        assert_eq!(o.water_tier, Some(render::WaterTier::FLOOR));
        let o = parse(args(&["--out", "d", "--water-tier", "ceiling"])).unwrap();
        assert_eq!(o.water_tier, Some(render::WaterTier::CEILING));
        let o = parse(args(&["--out", "d", "--specular-tier", "floor"])).unwrap();
        assert_eq!(o.specular_tier, Some(render::SpecularTier::FLOOR));
        for bad in [
            ["--water-wind", "3"],
            ["--water-wind", "a,b"],
            ["--water-wind", "inf,1"],
            ["--water-tier", "middle"],
        ] {
            let mut a = vec!["--out", "d"];
            a.extend_from_slice(&bad);
            assert!(parse(args(&a)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_weather_flags_make_an_override_and_the_default_is_the_clear_sky() {
        use render::{Regime, Weather, WeatherOverride};
        assert_eq!(
            parse(args(&["--out", "d"])).unwrap().weather,
            Weather::Clear
        );
        let o = parse(args(&["--out", "d", "--weather", "deck"])).unwrap();
        assert_eq!(
            o.weather,
            Weather::Override(WeatherOverride::new(Regime::Deck))
        );
        let o = parse(args(&[
            "--out",
            "d",
            "--weather",
            "tower",
            "--cover",
            "0.5",
            "--wind",
            "3,-4",
            "--weather-time",
            "900",
        ]))
        .unwrap();
        assert_eq!(
            o.weather,
            Weather::Override(
                WeatherOverride::new(Regime::Tower)
                    .with_cover(0.5)
                    .with_wind([3.0, 0.0, -4.0])
                    .at_time(900.0)
            )
        );
        assert_eq!(
            parse(args(&["--out", "d", "--weather", "clear"]))
                .unwrap()
                .weather,
            Weather::Clear
        );
        // A refinement with no regime, and values out of range, are refused.
        for bad in [
            &["--cover", "0.5"][..],
            &["--weather", "fog"],
            &["--weather", "sea", "--cover", "2"],
            &["--weather", "sea", "--wind", "3"],
            &["--weather", "sea", "--weather-time", "-1"],
        ] {
            let mut all = vec!["--out", "d"];
            all.extend_from_slice(bad);
            assert!(parse(args(&all)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_tour_flag_makes_the_tour_and_is_a_sheet_of_its_own() {
        let o = parse(args(&["--out", "d", "--tour"])).unwrap();
        assert!(o.tour && !o.short);
        assert_eq!((o.size, o.spp), ((1280, 720), 64));
        assert!(!parse(args(&["--out", "d"])).unwrap().tour);
        let o = parse(args(&[
            "--out", "d", "--tour", "--shot", "orbit", "--short",
        ]))
        .unwrap();
        assert!(o.tour && o.short && o.only == ["orbit"]);
        // `--only` is the same list, comma-separated, for the tour's folder names.
        let o = parse(args(&[
            "--out",
            "d",
            "--tour",
            "--only",
            "canyon-rim, cliff-coast,",
            "--shot",
            "orbit",
        ]))
        .unwrap();
        assert_eq!(o.only, ["canyon-rim", "cliff-coast", "orbit"]);
        assert!(parse(args(&["--out", "d", "--tour", "--only"])).is_err());
        for other in ["--atmosphere", "--day", "--gi"] {
            let e = parse(args(&["--out", "d", "--tour", other])).unwrap_err();
            assert!(e.contains("--tour is a sheet of its own"), "{other}: {e}");
        }
        assert!(parse(args(&["--out", "d", "--tour", "--compare", "old"])).is_err());
        for at in [
            &["--at", "1,2"][..],
            &["--at-brick", "1,2,3"],
            &["--shots", "f.toml"],
        ] {
            let mut all = vec!["--out", "d", "--tour"];
            all.extend(at);
            let e = parse(args(&all)).unwrap_err();
            assert!(e.contains("not with --tour"), "{at:?}: {e}");
        }
    }

    #[test]
    fn the_sun_is_70_degrees_from_each_shots_forward_on_its_left_and_8_degrees_up() {
        for shot in SHOTS {
            let camera = shot.path().camera_at(0, shot.frames);
            let (up, forward) = (camera.horizon_up, camera.forward());
            let sun = sun_for(&camera);
            let d = sun.direction().map(f64::from);
            // 8 degrees above the horizon of the shot's own frame.
            let elevation = dot(d, up).asin().to_degrees();
            assert!((elevation - 8.0).abs() < 1e-3, "{}: {elevation}", shot.name);
            // 70 degrees from the forward, the horizon's part of it.
            let flat = unit(std::array::from_fn(|a| {
                forward[a] - up[a] * dot(forward, up)
            }));
            let along = dot(
                unit(std::array::from_fn(|a| d[a] - up[a] * dot(d, up))),
                flat,
            );
            assert!(
                (along.acos().to_degrees() - 70.0).abs() < 1e-3,
                "{}",
                shot.name
            );
            // On the side that `cross(up, forward)` points to: the prototype's.
            assert!(dot(d, cross(up, flat)) > 0.0, "{}", shot.name);
            assert!((sun.angular_radius() - 0.03).abs() < 1e-6);
        }
    }

    /// The shot list's places are those of the home 100 km Planet, which a test does not build (25 s):
    /// the smoke test draws them on the test Planet, where they are empty space, which is enough
    /// to run every step. What it holds is that every file the sheet names is a PNG of the size
    /// asked for, in a folder for each shot, three Reference combinations and a Primary for each,
    /// the descent's frames, and the old sheet's frame (`--compare`) where the folder has one.
    #[test]
    fn a_short_run_writes_a_folder_for_each_shot_and_a_sheet_that_names_every_image() {
        let out = std::env::temp_dir().join(format!("lookdev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        // An old sheet that has the forest floor's hero B frame and not the descent's.
        let old = out.join("old");
        std::fs::create_dir_all(old.join("00-forest-floor")).unwrap();
        let frame = render::Image {
            width: 64,
            height: 36,
            rgba: vec![200; 64 * 36 * 4],
        };
        write_png(&old.join("00-forest-floor/hero-hero-b.png"), &frame).unwrap();
        let new = out.join("new");
        let options = parse(args(&[
            "--out",
            new.to_str().unwrap(),
            "--compare",
            old.to_str().unwrap(),
            "--short",
        ]))
        .unwrap();
        let sheet = run(&options).unwrap();
        let html = std::fs::read_to_string(&sheet).unwrap();
        let images: Vec<&str> = html
            .split("src=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        // Two shots, three combinations and two Primary stills each, the descent's three frames, and the
        // one old frame.
        assert_eq!(images.len(), 2 * (3 + 2) + 3 + 1, "{images:?}");
        for image in &images {
            let bytes = std::fs::read(new.join(image)).unwrap();
            let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
            let reader = decoder.read_info().unwrap();
            let info = reader.info();
            assert_eq!((info.width, info.height), (64, 36), "{image}");
        }
        // The first combination is the face normals, the frames the owner liked.
        let first = format!("00-forest-floor/reference-{}.png", Normals::Faces.slug());
        assert!(images.contains(&first.as_str()), "{images:?}");
        assert!(images.contains(&"00-forest-floor/old-hero-b.png"));
        assert!(html.contains("as the #148 hero B frames"));
        assert!(html.contains("no frame of the old sheet"));
        assert!(new.join("02-dark-descent/descent-02.png").exists());
        assert!(new.join("00-forest-floor/primary.png").exists());
        assert!(new.join("00-forest-floor/primary-settled.png").exists());
        // The atmosphere's sheet: each shot in two views under two looks, and the strip.
        let versus = out.join("versus");
        let options = parse(args(&[
            "--out",
            versus.to_str().unwrap(),
            "--short",
            "--atmosphere",
        ]))
        .unwrap();
        assert!(options.atmosphere);
        let html = std::fs::read_to_string(run(&options).unwrap()).unwrap();
        let images: Vec<&str> = html
            .split("src=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        // Each shot in two views under two looks, and the forest floor's strip: six sun
        // elevations.
        assert_eq!(images.len(), 2 * 4 + 6, "{images:?}");
        assert!(images.contains(&"00-forest-floor/strip-+08-atmosphere.png"));
        assert!(images.contains(&"00-forest-floor/strip--12-atmosphere.png"));
        assert!(images.contains(&"00-forest-floor/reference-gradient.png"));
        assert!(images.contains(&"00-forest-floor/primary-atmosphere.png"));
        assert!(images.contains(&"00-forest-floor/reference-atmosphere.png"));
        for image in &images {
            assert!(versus.join(image).exists(), "{image}");
        }
        // The day sheet (#203): each shot at five times of day, in both views.
        let day = out.join("day");
        let options = parse(args(&["--out", day.to_str().unwrap(), "--short", "--day"])).unwrap();
        assert!(options.day);
        let html = std::fs::read_to_string(run(&options).unwrap()).unwrap();
        let images: Vec<&str> = html
            .split("src=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        assert_eq!(images.len(), 2 * 2 * 5, "{images:?}");
        assert!(images.contains(&"00-forest-floor/reference-golden-hour.png"));
        assert!(images.contains(&"00-forest-floor/primary-night.png"));
        for image in &images {
            assert!(day.join(image).exists(), "{image}");
        }
        // The GI sheet (#54): each shot and the emissive room in three images.
        let gi = out.join("gi");
        let options = parse(args(&["--out", gi.to_str().unwrap(), "--short", "--gi"])).unwrap();
        assert!(options.gi);
        let html = std::fs::read_to_string(run(&options).unwrap()).unwrap();
        let images: Vec<&str> = html
            .split("src=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap())
            .collect();
        // Two shots and the room, each the Reference, Primary with the flat ambient and with GI.
        assert_eq!(images.len(), 3 * 3, "{images:?}");
        assert!(images.contains(&"00-forest-floor/primary-flat.png"));
        assert!(images.contains(&"00-forest-floor/primary-gi.png"));
        assert!(images.contains(&"room/reference.png"));
        for image in &images {
            assert!(gi.join(image).exists(), "{image}");
        }
        assert!(html.contains("emissive room"));
        let _ = std::fs::remove_dir_all(&out);
    }

    #[test]
    fn the_combinations_are_the_three_normal_settings() {
        assert_eq!(columns().len(), 3);
        assert_eq!(Normals::Biased.stages(), Stages::default());
        assert!(!Normals::Faces.stages().smooth_normals);
        let smooth = Normals::Smooth.stages();
        assert!(smooth.smooth_normals && smooth.normal_bias == NormalBias::None);
    }
}
