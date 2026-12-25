//! The Weather on the CPU (`docs/clouds.md`, slice 3a of #331; #320, #321): the base weather map
//! from the Climate grid, and the travelling Weather systems from a space-time lattice. It is a
//! pure function of the seed, the place and the World clock: no saved state, no simulation, and
//! every field bit-identical on every client and at every thread count (ADR 0003).
//!
//! **Arithmetic.** Only `+ - * /`, `sqrt`, `abs`, comparisons, casts and integer hashes with
//! `wrapping_*` are used. There are no transcendentals and no `mul_add`; the base noise is the
//! terrain's gradient-noise toolkit (`crate::noise::gradient`) under Weather salts, and the
//! systems use a splitmix64 lattice hash under salts distinct from the terrain's.
//!
//! **The fields exposed** ([`WeatherSample`]): cloud cover, the four regime weights (cumulus,
//! deck, tower, sea of clouds), precipitation amount and kind, the wind vector, fog density and
//! storm strength (for lightning). The same sample is what the cloud renderer's
//! `WeatherOverride` takes, so the seeded Weather feeds the pass through the override's interface.
//!
//! **The time.** [`WeatherTime`] is a whole day count since the spring equinox and the day's
//! fraction, as the World clock keeps it. Its seconds are at the default 30-minute day
//! (`DEFAULT_DAY_SECONDS`), so a front crosses 100 km in about an hour at the default pace and a
//! changed day length rescales the Weather's timing as it does the sun's.

use brick_store::VOXELS_PER_METRE;
use machine::{Profile, par_chunks};

use crate::noise;
use crate::world_map::climate::{TRADE_WINDS_END, WESTERLIES_END};
use crate::world_map::{ClimateCell, ClimateGrid, Family, Scaling, WorldMap, cube_direction};

/// The seconds of a World clock day used for the Weather's speeds (the default 30-minute day).
pub const DEFAULT_DAY_SECONDS: f64 = 1800.0;

/// Salt of the Weather's seed, apart from the terrain's noise and salts, so that a change to the
/// terrain's generation never re-rolls the sky.
pub const WEATHER_SALT: u64 = 0x5745_4154_4845_5233;

const SALT_NOISE_COVER: u64 = 0x434c_4f55_445f_3031;
const SALT_NOISE_RAIN: u64 = 0x5241_494e_5f5f_3032;
const SALT_FRONT: u64 = 0x4652_4f4e_545f_3033;
const SALT_CELL: u64 = 0x4345_4c4c_5f5f_3034;

/// The four regimes (`docs/clouds.md`, "The regimes and their altitudes").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Regime {
    /// A. Pastel cumulus, the default fair sky.
    Cumulus,
    /// B. A stratocumulus deck with cirrus.
    Deck,
    /// C. Towers with anvils: storms and the tropics.
    Tower,
    /// D. A sea of clouds: dawn, valleys, cold coasts.
    Sea,
}

impl Regime {
    pub const ALL: [Regime; 4] = [Regime::Cumulus, Regime::Deck, Regime::Tower, Regime::Sea];

    pub fn index(self) -> usize {
        match self {
            Regime::Cumulus => 0,
            Regime::Deck => 1,
            Regime::Tower => 2,
            Regime::Sea => 3,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Regime::Cumulus => "cumulus",
            Regime::Deck => "deck",
            Regime::Tower => "tower",
            Regime::Sea => "sea",
        }
    }

    pub fn from_name(name: &str) -> Option<Regime> {
        Self::ALL.into_iter().find(|r| r.name() == name)
    }
}

/// The least precipitation amount that counts as falling: below it the kind is
/// [`Precipitation::None`] even if the amount is a small nonzero value.
pub const PRECIPITATION_MIN: f64 = 0.05;

/// What falls from a Cloud, from the ground temperature: rain above 2 °C, sleet or wet snow at
/// 0 to 2 °C, snow below 0 °C, or nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Precipitation {
    None,
    Rain,
    Snow,
    Sleet,
}

impl Precipitation {
    fn number(self) -> u8 {
        match self {
            Precipitation::None => 0,
            Precipitation::Rain => 1,
            Precipitation::Snow => 3,
            Precipitation::Sleet => 2,
        }
    }
}

/// The World clock's time as the Weather reads it: whole days since the spring equinox and the
/// day's fraction. There is no day length here: the Weather advances with the World clock's day
/// fraction, so changing the day length rescales its pace as it does the sun's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherTime {
    day: u64,
    time_of_day: f64,
}

impl WeatherTime {
    /// The Weather's time on `day` at `time_of_day` (wrapped into `[0, 1)`; not-finite is 0).
    pub fn new(day: u64, time_of_day: f64) -> Self {
        let time_of_day = if time_of_day.is_finite() {
            let wrapped = time_of_day.rem_euclid(1.0);
            if wrapped >= 1.0 { 0.0 } else { wrapped }
        } else {
            0.0
        };
        Self { day, time_of_day }
    }

    /// The same time from a World clock's `day()` and `time_of_day()`.
    pub fn from_clock(day: u64, time_of_day: f64) -> Self {
        Self::new(day, time_of_day)
    }

    pub fn day(self) -> u64 {
        self.day
    }

    pub fn time_of_day(self) -> f64 {
        self.time_of_day
    }

    /// Seconds since the spring equinox at the default day length (`DEFAULT_DAY_SECONDS`): the
    /// clock the systems travel on. It stays small enough for exact fractional steps for
    /// millions of days (a day is 1800 s, 2^53 s is about 285 million years).
    pub fn seconds(self) -> f64 {
        (self.day as f64 + self.time_of_day) * DEFAULT_DAY_SECONDS
    }
}

/// One place's Weather: the fields the cloud pass, the ground, the audio and the tests read.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherSample {
    /// Cloud cover over the place, 0 (clear) to 1 (overcast).
    pub cover: f64,
    /// Weights of the regimes, in [`Regime::ALL`] order, summing to 1.
    pub regimes: [f64; 4],
    /// Precipitation amount, 0 to 1 (at least [`PRECIPITATION_MIN`] it is falling).
    pub precipitation: f64,
    /// Whether it is rain, snow or sleet.
    pub precipitation_kind: Precipitation,
    /// The wind's velocity in metres a second in the Planet's frame (tangent to the ground).
    pub wind: [f64; 3],
    /// Fog density, 0 to 1.
    pub fog: f64,
    /// Storm strength for lightning, 0 to 1.
    pub storm: f64,
}

impl WeatherSample {
    /// A clear, still sample: what a blank map cell holds before it is evaluated.
    pub const CLEAR: WeatherSample = WeatherSample {
        cover: 0.0,
        regimes: [1.0, 0.0, 0.0, 0.0],
        precipitation: 0.0,
        precipitation_kind: Precipitation::None,
        wind: [0.0; 3],
        fog: 0.0,
        storm: 0.0,
    };

    /// The regime with the greatest weight (the lowest index on a tie).
    pub fn dominant_regime(&self) -> Regime {
        let mut best = 0;
        for k in 1..4 {
            if self.regimes[k] > self.regimes[best] {
                best = k;
            }
        }
        Regime::ALL[best]
    }

    fn mix_hash(&self, mut hash: u64) -> u64 {
        fn word(h: u64, w: u64) -> u64 {
            (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29)
        }
        for v in [
            self.cover,
            self.regimes[0],
            self.regimes[1],
            self.regimes[2],
            self.regimes[3],
            self.precipitation,
            self.wind[0],
            self.wind[1],
            self.wind[2],
            self.fog,
            self.storm,
        ] {
            hash = word(hash, v.to_bits());
        }
        word(hash, u64::from(self.precipitation_kind.number()))
    }
}

/// How far around the camera the weather map is evaluated, how fine the coarse Planet map is for
/// orbit, and how often each is refreshed (`docs/clouds.md`, "Open in the build": the slice 3a
/// questions). All three come from the machine with a floor and a ceiling (`AGENTS.md`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherPlan {
    camera_side: u32,
    camera_extent_km: f64,
    planet_side: u32,
    update_interval_s: f64,
    planet_update_interval_s: f64,
}

impl WeatherPlan {
    /// The camera map's side in cells on the low end, ordinary machine and ceiling.
    pub const FLOOR_CAMERA_SIDE: u32 = 32;
    pub const DEFAULT_CAMERA_SIDE: u32 = 64;
    pub const CEILING_CAMERA_SIDE: u32 = 128;
    /// The coarse Planet map's cells along a cube face's edge at the three classes.
    pub const FLOOR_PLANET_SIDE: u32 = 32;
    pub const DEFAULT_PLANET_SIDE: u32 = 64;
    pub const CEILING_PLANET_SIDE: u32 = 128;
    /// The camera map's square extent in kilometres at the spec's 320 km reference radius: 128 km
    /// either way covers the systems near a ground camera (fronts are 50 to 150 km across), scaled
    /// with the Planet's radius ([`WeatherPlan::camera_extent_km`]); the coarse Planet map covers
    /// all 360 degrees.
    pub const CAMERA_EXTENT_KM: f64 = 128.0;
    /// The camera refresh intervals: 2 Hz at the floor, 4 Hz ordinary and 10 Hz at the ceiling.
    pub const FLOOR_UPDATE_S: f64 = 0.5;
    pub const DEFAULT_UPDATE_S: f64 = 0.25;
    pub const CEILING_UPDATE_S: f64 = 0.1;
    /// The coarse Planet map for orbit refreshes more slowly: 0.5, 1 and 2 Hz.
    pub const FLOOR_PLANET_UPDATE_S: f64 = 2.0;
    pub const DEFAULT_PLANET_UPDATE_S: f64 = 1.0;
    pub const CEILING_PLANET_UPDATE_S: f64 = 0.5;
    /// The big-machine class, shared with the cloud plans: 12 threads and 24 GiB free.
    pub const CEILING_THREADS: usize = 12;
    pub const CEILING_MEMORY: u64 = 24 * machine::GIB;

    pub fn floor() -> Self {
        Self {
            camera_side: Self::FLOOR_CAMERA_SIDE,
            camera_extent_km: Self::CAMERA_EXTENT_KM,
            planet_side: Self::FLOOR_PLANET_SIDE,
            update_interval_s: Self::FLOOR_UPDATE_S,
            planet_update_interval_s: Self::FLOOR_PLANET_UPDATE_S,
        }
    }

    pub fn ceiling() -> Self {
        Self {
            camera_side: Self::CEILING_CAMERA_SIDE,
            camera_extent_km: Self::CAMERA_EXTENT_KM,
            planet_side: Self::CEILING_PLANET_SIDE,
            update_interval_s: Self::CEILING_UPDATE_S,
            planet_update_interval_s: Self::CEILING_PLANET_UPDATE_S,
        }
    }

    /// The plan for a machine: the low end gets the floor, a big machine the ceiling, and anything
    /// between the default. The Climate grid itself is fixed at 2 km on every machine.
    pub fn for_machine(profile: &Profile) -> Self {
        if profile.is_low_end() {
            Self::floor()
        } else if profile.threads >= Self::CEILING_THREADS && profile.memory >= Self::CEILING_MEMORY
        {
            Self::ceiling()
        } else {
            Self {
                camera_side: Self::DEFAULT_CAMERA_SIDE,
                camera_extent_km: Self::CAMERA_EXTENT_KM,
                planet_side: Self::DEFAULT_PLANET_SIDE,
                update_interval_s: Self::DEFAULT_UPDATE_S,
                planet_update_interval_s: Self::DEFAULT_PLANET_UPDATE_S,
            }
        }
    }

    /// A plan with the sizes and camera interval a test or a tool pins; the orbit interval is
    /// four times slower.
    pub fn with_sizes(camera_side: u32, planet_side: u32, update_interval_s: f64) -> Self {
        assert!(camera_side > 0 && planet_side > 0 && update_interval_s > 0.0);
        Self {
            camera_side,
            camera_extent_km: Self::CAMERA_EXTENT_KM,
            planet_side,
            update_interval_s,
            planet_update_interval_s: update_interval_s * 4.0,
        }
    }

    pub fn camera_side(self) -> u32 {
        self.camera_side
    }

    pub fn camera_extent_km(self) -> f64 {
        self.camera_extent_km
    }

    pub fn planet_side(self) -> u32 {
        self.planet_side
    }

    /// The camera map's refresh interval in seconds.
    pub fn update_interval_s(self) -> f64 {
        self.update_interval_s
    }

    /// The coarse Planet map's refresh interval in seconds: slower than the camera's.
    pub fn planet_update_interval_s(self) -> f64 {
        self.planet_update_interval_s
    }
}

/// The seeded Weather: the Climate grid and the Planet's seed and radius, from which every field
/// at every place and time is a pure function.
#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    seed: u64,
    radius_km: f64,
    band_scale: f64,
    climate: ClimateGrid,
}

impl Weather {
    /// The Weather of a world map: its seed, its radius and its baked Climate grid.
    pub fn from_map(map: &WorldMap) -> Self {
        Self {
            seed: map.seed(),
            radius_km: f64::from(map.radius()) / VOXELS_PER_METRE / 1000.0,
            band_scale: Scaling::of(map.radius()).climate,
            climate: map.climate_grid().clone(),
        }
    }

    /// The Weather of `seed` and `radius_km` over `climate` (for the tests that hold the Weather
    /// to a fixed grid at the real Planet's scale).
    pub fn new(seed: u64, radius_km: f64, climate: ClimateGrid) -> Self {
        assert!(
            radius_km > 0.0 && radius_km.is_finite(),
            "a Planet has a radius"
        );
        Self {
            seed,
            radius_km,
            band_scale: 1.0,
            climate,
        }
    }

    /// The Weather with the Climate's latitude bands scaled as #425's smaller and larger Planets
    /// scale them (`docs/terrain.md`; a scale of 1 is the home Planet's).
    pub fn with_band_scale(mut self, band_scale: f64) -> Self {
        assert!(band_scale > 0.0 && band_scale.is_finite());
        self.band_scale = band_scale;
        self
    }

    pub fn seed(&self) -> u64 {
        self.seed
    }

    pub fn radius_km(&self) -> f64 {
        self.radius_km
    }

    pub fn climate(&self) -> &ClimateGrid {
        &self.climate
    }

    /// The Weather at `direction` (need not be unit) and `time`.
    pub fn sample(&self, direction: [f64; 3], time: WeatherTime) -> WeatherSample {
        let d = normalize(direction);
        let cell = self.climate.at(d);
        let (front, cell_storm) = self.systems(d, time);
        self.evaluate(d, cell, time, front, cell_storm)
    }

    /// The weather map around a camera at `center` (a direction on the Planet), evaluated on
    /// `threads` threads in fixed pieces.
    pub fn around(
        &self,
        center: [f64; 3],
        time: WeatherTime,
        plan: &WeatherPlan,
        threads: usize,
    ) -> WeatherMap {
        WeatherMap::around(self, center, time, plan, threads)
    }

    /// The coarse weather map of the whole Planet for orbit, on `threads` threads in fixed
    /// pieces.
    pub fn planet_map(
        &self,
        time: WeatherTime,
        plan: &WeatherPlan,
        threads: usize,
    ) -> PlanetWeatherMap {
        PlanetWeatherMap::evaluate(self, time, plan, threads)
    }

    /// A hash of the samples over `directions` (in order) at each of `times` (in order), for the
    /// Weather's own determinism test (`golden_weather_hash`): a change to the Weather model
    /// changes it and not every golden (#328).
    pub fn sample_hash(&self, directions: &[[f64; 3]], times: &[WeatherTime]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &time in times {
            for &dir in directions {
                hash = self.sample(dir, time).mix_hash(hash);
            }
        }
        hash
    }

    /// The two kinds of travelling system at `d` and `time`: the fronts and lows and the storm
    /// cells, each 0 to 1. Pure in `seed`, `radius_km`, place and time, independent of the
    /// Climate grid (which only shapes what they rain).
    pub(crate) fn systems(&self, d: [f64; 3], time: WeatherTime) -> (f64, f64) {
        let p = d.map(|c| c * self.radius_km);
        let seconds = time.seconds();
        // Fronts follow the Planet's radius (the spec's 50 to 150 km sizes are for the 320 km
        // reference); storm cells keep their real 5 to 10 km, as the spec says.
        let front = system_field(
            self.seed ^ WEATHER_SALT,
            SALT_FRONT,
            p,
            seconds,
            FRONT.scaled(self.radius_km / SPEC_RADIUS_KM),
            self.band_scale,
        );
        let cell = system_field(
            self.seed ^ WEATHER_SALT,
            SALT_CELL,
            p,
            seconds,
            CELL,
            self.band_scale,
        );
        (front, cell)
    }

    fn evaluate(
        &self,
        d: [f64; 3],
        cell: ClimateCell,
        time: WeatherTime,
        front: f64,
        cell_storm: f64,
    ) -> WeatherSample {
        let temp = cell.temperature_celsius();
        let moisture = cell.moisture_share();
        let arriving = cell.arriving_share();
        let uplift = cell.uplift_share();

        // The band wind at the point: the trades and polar easterlies westward, the westerlies
        // eastward, blended smoothly across 30 and 60 degrees (so the two-phase noise sees no
        // jump) and scaled to metres a second.
        let wind_base = band_wind_scaled(d, self.band_scale);
        let wind_speed = length(wind_base);
        let wind_unit = if wind_speed > 1e-6 {
            wind_base.map(|c| c / wind_speed)
        } else {
            east_tangent(d)
        };
        let origin = d.map(|c| c * self.radius_km);
        let seconds = time.seconds();
        let weather_seed = self.seed ^ WEATHER_SALT;
        let n_cover = advected_noise(
            weather_seed ^ SALT_NOISE_COVER,
            origin,
            wind_unit,
            wind_speed,
            seconds,
        );
        let n_rain = advected_noise(
            weather_seed ^ SALT_NOISE_RAIN,
            origin,
            wind_unit,
            wind_speed,
            seconds,
        );

        // What the air has for clouds and rain: the ground's moisture, the moisture arriving
        // before rain-out, and the windward lift a range adds (so a wet windward range is cloudy
        // and wet even where its rain-out left the stored moisture at odds, #321).
        let windward = arriving * uplift;
        let em = (0.72 * moisture + 0.20 * arriving + 0.65 * windward).clamp(0.0, 1.0);
        let cloudiness = smoothstep(0.12, 0.78, em);
        let wetness = smoothstep(0.10, 0.72, em);
        let lift = smoothstep(0.12, 0.65, windward);
        let dry = 1.0 - wetness;
        let hot = smoothstep(14.0, 24.0, temp);
        let cold = 1.0 - smoothstep(-5.0, 5.0, temp);
        let lat = (d[1].abs() * self.band_scale).clamp(0.0, 1.0);

        let tod = time.time_of_day();
        let afternoon = smoothstep(0.30, 0.48, tod) * (1.0 - smoothstep(0.78, 0.92, tod));
        let dawn = smoothstep(0.04, 0.18, tod) * (1.0 - smoothstep(0.28, 0.42, tod));

        let ocean = if cell.family == Family::Ocean {
            1.0
        } else {
            0.0
        };
        let coast = if cell.family == Family::Coast {
            1.0
        } else {
            0.0
        };
        let valley = if cell.family == Family::Valley {
            1.0
        } else {
            0.0
        };
        let range = if cell.family == Family::Range {
            1.0
        } else {
            0.0
        };
        // The subtropical ocean (about 15 to 35 degrees) downwind of land is the cold-current
        // proxy of #321: stratocumulus decks and sea fog.
        let subtropics = smoothstep(0.40 * TRADE_WINDS_END, 0.64 * TRADE_WINDS_END, lat)
            * (1.0 - smoothstep(1.04 * TRADE_WINDS_END, 1.28 * TRADE_WINDS_END, lat));
        let cold_ocean_deck =
            ocean * subtropics * smoothstep(5.0, 15.0, temp) * (1.0 - smoothstep(22.0, 28.0, temp));

        // The base regime weights from temperature, moisture and Landform.
        let mut weights = [
            (0.42 + 0.18 * hot * wetness - 0.10 * cold).max(0.01),
            (0.18
                + 0.42 * cold
                + 0.12 * dry * (1.0 - cold)
                + 0.55 * cold_ocean_deck
                + 0.12 * coast)
                .max(0.01),
            (0.04 + 0.60 * hot * wetness * (0.55 + 0.45 * afternoon) + 0.15 * range * wetness)
                .max(0.01),
            (0.02
                + 0.65 * valley * dawn * smoothstep(0.25, 0.70, em)
                + 0.20 * cold_ocean_deck * dawn)
                .max(0.01),
        ];

        // Base clouds: a share from the Climate's moisture, drifted with the band wind and
        // varied by the day's sun (fair cumulus grows in the afternoon, dry air is mostly clear).
        let base_cover = (0.84 * cloudiness * (0.60 + 0.55 * n_cover)
            + 0.10 * hot * wetness * afternoon)
            .clamp(0.0, 1.0);

        // What the air can rain: nothing in the dry air of deserts and rain shadows, a little in
        // temperate moist air, a lot in the wet tropics and on windward ranges.
        let rain_land = smoothstep(0.30, 0.72, em);
        let convective = smoothstep(0.30, 0.72, em) * (0.68 + 0.22 * hot + 0.35 * lift).min(1.0);
        let orographic = 1.0 + 1.2 * lift;

        let front_cover = front * 0.55;
        let cell_cover = cell_storm * 0.38 * convective;
        let cover = (base_cover + front_cover + cell_cover).clamp(0.0, 1.0);

        let base_rain = smoothstep(0.56, 0.90, base_cover)
            * smoothstep(0.28, 0.70, em)
            * 0.205
            * smoothstep(0.40, 0.82, n_rain);
        let orographic_rain = 0.050
            * smoothstep(0.45, 0.85, lift)
            * smoothstep(0.50, 0.80, em)
            * smoothstep(0.20, 0.70, n_rain);
        let front_rain = front * (0.26 + 0.34 * em) * orographic;
        let cell_rain =
            cell_storm * convective * (0.50 + 0.45 * n_rain) * (0.42 + 0.12 * hot + 0.38 * lift);
        let precipitation =
            ((base_rain + orographic_rain + front_rain + cell_rain) * rain_land).clamp(0.0, 1.0);
        let precipitation_kind = if precipitation < PRECIPITATION_MIN {
            Precipitation::None
        } else if temp < 0.0 {
            Precipitation::Snow
        } else if temp < 2.0 {
            Precipitation::Sleet
        } else {
            Precipitation::Rain
        };

        let fog = ((0.70 * dawn + 0.15 * (1.0 - afternoon))
            * smoothstep(0.35, 0.80, em)
            * (0.30 + 0.70 * (valley + coast + cold_ocean_deck).min(1.0))
            + 0.18 * front * (1.0 - afternoon))
            .clamp(0.0, 1.0);
        let storm = (cell_storm * convective * (0.40 + 0.60 * hot)
            + 0.15 * front * wetness * (0.30 + 0.70 * hot))
            .clamp(0.0, 1.0);

        // A front lifts the deck's weight, and a convective cell lifts the towers'.
        weights[Regime::Deck.index()] += 0.55 * front * (0.4 + 0.6 * wetness);
        weights[Regime::Tower.index()] += 0.60 * cell_storm * convective;
        weights[Regime::Sea.index()] += 0.25 * fog * valley;
        let total: f64 = weights.iter().sum();
        let regimes = weights.map(|w| w / total);

        let gust = 1.0 + 0.6 * front + 0.8 * cell_storm;
        let wind = wind_base.map(|c| c * gust);

        WeatherSample {
            cover,
            regimes,
            precipitation,
            precipitation_kind,
            wind,
            fog,
            storm,
        }
    }
}

/// The weather map around a camera (`docs/clouds.md`: "a weather map around the camera, spread
/// over the machine's threads"): a square on the tangent plane at the camera's ground point,
/// [`WeatherPlan::camera_side`] cells across.
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherMap {
    frame: MapFrame,
    time: WeatherTime,
    cells: Vec<WeatherSample>,
}

/// The camera map's tangent-plane frame: where it is, its side and extent and the Planet's
/// radius.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MapFrame {
    center: [f64; 3],
    east: [f64; 3],
    north: [f64; 3],
    radius_km: f64,
    extent_km: f64,
    side: u32,
}

impl MapFrame {
    fn direction(&self, i: u32, j: u32) -> [f64; 3] {
        let fx = (f64::from(i) + 0.5) / f64::from(self.side) * 2.0 - 1.0;
        let fy = (f64::from(j) + 0.5) / f64::from(self.side) * 2.0 - 1.0;
        let x = fx * 0.5 * self.extent_km;
        let y = fy * 0.5 * self.extent_km;
        let p = std::array::from_fn(|k| {
            self.center[k] * self.radius_km + self.east[k] * x + self.north[k] * y
        });
        normalize(p)
    }
}

impl WeatherMap {
    const PIECE_CELLS: usize = 64;

    fn around(
        weather: &Weather,
        center: [f64; 3],
        time: WeatherTime,
        plan: &WeatherPlan,
        threads: usize,
    ) -> Self {
        let center = normalize(center);
        let (east, north) = tangent_basis(center);
        let side = plan.camera_side();
        let frame = MapFrame {
            center,
            east,
            north,
            radius_km: weather.radius_km(),
            extent_km: plan.camera_extent_km() * weather.radius_km() / SPEC_RADIUS_KM,
            side,
        };
        let mut cells = vec![WeatherSample::CLEAR; (side as usize).pow(2)];
        par_chunks(&mut cells, Self::PIECE_CELLS, threads, |from, part| {
            for (k, slot) in part.iter_mut().enumerate() {
                let index = from + k;
                let i = (index % side as usize) as u32;
                let j = (index / side as usize) as u32;
                *slot = weather.sample(frame.direction(i, j), time);
            }
        });
        Self { frame, time, cells }
    }

    pub fn side(&self) -> u32 {
        self.frame.side
    }

    pub fn extent_km(&self) -> f64 {
        self.frame.extent_km
    }

    pub fn time(&self) -> WeatherTime {
        self.time
    }

    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    pub fn cells(&self) -> &[WeatherSample] {
        &self.cells
    }

    /// The unit direction of cell `(i, j)`'s centre.
    pub fn direction_at(&self, i: u32, j: u32) -> [f64; 3] {
        self.frame.direction(i, j)
    }

    pub fn cell(&self, i: u32, j: u32) -> WeatherSample {
        assert!(i < self.frame.side && j < self.frame.side);
        self.cells[(j * self.frame.side + i) as usize]
    }

    pub fn content_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &cell in &self.cells {
            hash = cell.mix_hash(hash);
        }
        hash
    }
}

/// The coarse weather map of the whole Planet for orbit: six cube faces of
/// [`WeatherPlan::planet_side`] cells a side, evaluated in fixed pieces.
#[derive(Clone, Debug, PartialEq)]
pub struct PlanetWeatherMap {
    side: u32,
    time: WeatherTime,
    cells: Vec<WeatherSample>,
}

impl PlanetWeatherMap {
    const PIECE_CELLS: usize = 64;

    fn evaluate(weather: &Weather, time: WeatherTime, plan: &WeatherPlan, threads: usize) -> Self {
        let side = plan.planet_side();
        let mut cells = vec![WeatherSample::CLEAR; 6 * (side as usize).pow(2)];
        par_chunks(&mut cells, Self::PIECE_CELLS, threads, |from, part| {
            let face_cells = (side as usize).pow(2);
            for (k, slot) in part.iter_mut().enumerate() {
                let index = from + k;
                let face = index / face_cells;
                let rest = index % face_cells;
                let i = (rest % side as usize) as u32;
                let j = (rest / side as usize) as u32;
                let direction = cube_direction(side, face, i, j);
                *slot = weather.sample(direction, time);
            }
        });
        Self { side, time, cells }
    }

    pub fn side(&self) -> u32 {
        self.side
    }

    pub fn time(&self) -> WeatherTime {
        self.time
    }

    pub fn cell_count(&self) -> usize {
        self.cells.len()
    }

    pub fn cells(&self) -> &[WeatherSample] {
        &self.cells
    }

    pub fn direction_at(&self, face: usize, i: u32, j: u32) -> [f64; 3] {
        cube_direction(self.side, face, i, j)
    }

    pub fn cell(&self, face: usize, i: u32, j: u32) -> WeatherSample {
        assert!(face < 6 && i < self.side && j < self.side);
        self.cells[face * (self.side as usize).pow(2) + (j * self.side + i) as usize]
    }

    pub fn content_hash(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for &cell in &self.cells {
            hash = cell.mix_hash(hash);
        }
        hash
    }
}

// ---------------------------------------------------------------------------------------------
// The arithmetic helpers.

/// The smoothstep from 0 at `a` to 1 at `b`, cubic Hermite; 0 or 1 flat beyond.
fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    if a == b {
        return if x < a { 0.0 } else { 1.0 };
    }
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn length(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let l = length(v);
    if l > 1e-12 {
        v.map(|c| c / l)
    } else {
        [1.0, 0.0, 0.0]
    }
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The unit tangent pointing east (increasing longitude) at `d`: `d × +y` normalised, with a
/// fallback at the poles.
fn east_tangent(d: [f64; 3]) -> [f64; 3] {
    let e = cross(d, [0.0, 1.0, 0.0]);
    let l = length(e);
    if l > 1e-9 {
        e.map(|c| c / l)
    } else {
        [1.0, 0.0, 0.0]
    }
}

/// An orthonormal tangent basis `(east, north)` around `center`: east across the surface, north
/// its quarter turn.
fn tangent_basis(center: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    // Pick the world axis least aligned with the centre for a stable east.
    let abs = center.map(f64::abs);
    let axis = if abs[1] <= abs[0] && abs[1] <= abs[2] {
        [0.0, 1.0, 0.0]
    } else {
        [0.0, 0.0, 1.0]
    };
    let east = normalize(cross(center, axis));
    let north = normalize(cross(east, center));
    (east, north)
}

/// The 320 km reference radius in km the weather spec's front sizes and camera extent were
/// written for (#340); a Planet's Weather scales them from it.
pub const SPEC_RADIUS_KM: f64 = 320.0;

/// The band wind at `d` with the Climate's bands at scale 1, east-positive as metres a second.
pub fn band_wind(d: [f64; 3]) -> [f64; 3] {
    band_wind_scaled(d, 1.0)
}

/// The band wind at `d`, east-positive as metres a second: the trades westward at about 8 m/s,
/// the westerlies eastward at 12, the polar easterlies westward at 5, smoothly blended across the
/// Climate's band edges (`TRADE_WINDS_END`, `WESTERLIES_END`).
fn band_wind_scaled(d: [f64; 3], band_scale: f64) -> [f64; 3] {
    let lat = (d[1].abs() * band_scale).clamp(0.0, 1.0);
    let westerly = smoothstep(TRADE_WINDS_END - 0.05, TRADE_WINDS_END + 0.05, lat);
    let polar = smoothstep(WESTERLIES_END - 0.046, WESTERLIES_END + 0.034, lat);
    let signed = -8.0 + 20.0 * westerly - 17.0 * polar;
    east_tangent(d).map(|c| c * signed)
}

/// The two-phase advected noise of the base weather map: two gradient-noise samples half a phase
/// apart, drifting with the band wind, blended by the triangle weight so that the offset stays
/// bounded however long the Planet has run (Valve's flow-map trick, #318 §2.3). In `[0, 1]`.
fn advected_noise(
    seed: u64,
    origin_km: [f64; 3],
    wind_unit: [f64; 3],
    wind_speed: f64,
    seconds: f64,
) -> f64 {
    const PHASE_S: f64 = 3600.0;
    const CELL_KM: f64 = 28.0;
    let u = (seconds / PHASE_S).rem_euclid(1.0);
    let weight0 = if u < 0.5 { 2.0 * u } else { 2.0 * (1.0 - u) };
    let u1 = (u + 0.5).rem_euclid(1.0);
    // Each phase takes a fresh seed for each cycle; it changes while that phase's weight is 0,
    // so the base clouds do not repeat every hour.
    let cycle0 = (seconds / PHASE_S).floor() as i64;
    let cycle1 = (seconds / PHASE_S + 0.5).floor() as i64;
    let cycle_seed =
        |cycle: i64, salt: u64| seed ^ salt ^ (cycle as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let drift = |phase: f64, phase_seed: u64| {
        let offset = wind_unit.map(|c| c * wind_speed * phase * PHASE_S / 1000.0);
        let p = std::array::from_fn(|k| (origin_km[k] - offset[k]) / CELL_KM);
        noise::gradient(phase_seed, p)
    };
    let n = drift(u, cycle_seed(cycle0, 0x51a7_3057_0000_0001)) * weight0
        + drift(u1, cycle_seed(cycle1, 0x51a7_3057_0000_0002)) * (1.0 - weight0);
    (0.5 + 0.55 * n).clamp(0.0, 1.0)
}

/// The parameters of one kind of travelling Weather system on its space-time lattice.
struct SystemKind {
    /// The lattice cube's edge, km; larger than the greatest radius plus the most a system can
    /// travel in its lifetime, so the 27 cells around a place hold every system that can reach it.
    cell_km: f64,
    /// The length of a time slot, seconds; a system's life is at most this, so only the current
    /// and the previous slot can be alive.
    slot_s: f64,
    /// The shortest life as a share of `slot_s`.
    min_life_frac: f64,
    radius_min_km: f64,
    radius_max_km: f64,
    speed_min_ms: f64,
    speed_max_ms: f64,
    /// The chance that a lattice cell and slot has a system.
    presence: f64,
}

/// Fronts and lows: 50 to 150 km across, 90 to 150 minutes at 48x (3 to 5 World clock days at
/// the default day), crossing a place in about an hour; the lattice cell and slot hold every
/// system that can reach a place in the 27 cells and 2 slots.
const FRONT: SystemKind = SystemKind {
    cell_km: 216.0,
    slot_s: 9000.0,
    min_life_frac: 0.60,
    radius_min_km: 25.0,
    radius_max_km: 75.0,
    speed_min_ms: 9.0,
    speed_max_ms: 15.0,
    presence: 0.90,
};

impl SystemKind {
    fn scaled(self, scale: f64) -> SystemKind {
        SystemKind {
            cell_km: self.cell_km * scale,
            slot_s: self.slot_s,
            min_life_frac: self.min_life_frac,
            radius_min_km: self.radius_min_km * scale,
            radius_max_km: self.radius_max_km * scale,
            speed_min_ms: self.speed_min_ms * scale,
            speed_max_ms: self.speed_max_ms * scale,
            presence: self.presence,
        }
    }
}

/// Storm cells: their real 5 to 10 km, 5 to 8 minutes at about 8x, on a fine lattice.
const CELL: SystemKind = SystemKind {
    cell_km: 9.0,
    slot_s: 480.0,
    min_life_frac: 0.625,
    radius_min_km: 2.5,
    radius_max_km: 5.0,
    speed_min_ms: 5.0,
    speed_max_ms: 8.0,
    presence: 0.95,
};

struct Draw {
    state: u64,
}

impl Draw {
    fn new(hash: u64) -> Draw {
        Draw {
            state: if hash == 0 { 1 } else { hash },
        }
    }

    /// One well-mixed 64-bit number from a cheap xorshift* step (the lattice hash already
    /// mixed the seed, salt, cell and slot).
    fn next(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * self.unit()
    }
}

fn mix_hash(seed: u64, salt: u64, cell: [i64; 3], slot: i64) -> u64 {
    let mut h = seed
        ^ salt
        ^ (cell[0] as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (cell[1] as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ (cell[2] as u64).wrapping_mul(0x94d0_49bb_1331_11eb)
        ^ (slot as u64).wrapping_mul(0xd6e8_feb8_6659_fd93);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^ (h >> 31)
}

/// The greatest contribution of the systems of `kind` at `p` (km from the Planet's centre) and
/// `seconds`, in 0 to 1: a Worley-like space-time lattice where each cell and slot hashes to a
/// system that starts, lives, moves with the band wind and fades.
fn system_field(
    seed: u64,
    salt: u64,
    p: [f64; 3],
    seconds: f64,
    kind: SystemKind,
    band_scale: f64,
) -> f64 {
    let slot = (seconds / kind.slot_s).floor() as i64;
    let cell = [
        (p[0] / kind.cell_km).floor() as i64,
        (p[1] / kind.cell_km).floor() as i64,
        (p[2] / kind.cell_km).floor() as i64,
    ];
    let mut strongest = 0.0f64;
    // Each cell and slot hashes to one system with its own birth time in the slot and life up to
    // the slot's length. Both the current and the previous slot are checked, with a reach bound
    // for the latest age a system of that slot could have, so the share of the Planet under
    // weather is steady across slot boundaries.
    for ds in [slot - 1, slot] {
        let slot_start = ds as f64 * kind.slot_s;
        let max_age = (seconds - slot_start).clamp(0.0, kind.slot_s);
        if max_age <= 0.0 {
            continue;
        }
        let reach = kind.radius_max_km + kind.speed_max_ms * 0.001 * max_age;
        let reach2 = reach * reach;
        for dz in -1..=1 {
            for dy in -1..=1 {
                for dx in -1..=1 {
                    let c = [cell[0] + dx, cell[1] + dy, cell[2] + dz];
                    let mut min2 = 0.0;
                    for k in 0..3 {
                        let lo = c[k] as f64 * kind.cell_km;
                        let hi = lo + kind.cell_km;
                        let gap = if p[k] < lo {
                            lo - p[k]
                        } else if p[k] > hi {
                            p[k] - hi
                        } else {
                            0.0
                        };
                        min2 += gap * gap;
                    }
                    if min2 > reach2 {
                        continue;
                    }
                    let mut draw = Draw::new(mix_hash(seed, salt, c, ds));
                    if draw.unit() > kind.presence {
                        continue;
                    }
                    let birth = draw.unit() * kind.slot_s;
                    let life = kind.slot_s
                        * (kind.min_life_frac + draw.unit() * (1.0 - kind.min_life_frac));
                    let age = seconds - (slot_start + birth);
                    if age < 0.0 || age >= life {
                        continue;
                    }
                    let center0 = [
                        (c[0] as f64 + draw.unit()) * kind.cell_km,
                        (c[1] as f64 + draw.unit()) * kind.cell_km,
                        (c[2] as f64 + draw.unit()) * kind.cell_km,
                    ];
                    let radius = draw.range(kind.radius_min_km, kind.radius_max_km);
                    let speed = draw.range(kind.speed_min_ms, kind.speed_max_ms);
                    // The system drifts along the band wind at its centre, east or west.
                    let len = length(center0);
                    let direction = center0.map(|v| v / len);
                    let lat = (direction[1].abs() * band_scale).clamp(0.0, 1.0);
                    let sign = if (TRADE_WINDS_END..WESTERLIES_END).contains(&lat) {
                        1.0
                    } else {
                        -1.0
                    };
                    let east = east_tangent(direction);
                    let step = speed * 0.001 * age * sign;
                    let center: [f64; 3] = std::array::from_fn(|k| center0[k] + east[k] * step);
                    let dx = p[0] - center[0];
                    let dy = p[1] - center[1];
                    let dz = p[2] - center[2];
                    let dist2 = dx * dx + dy * dy + dz * dz;
                    let r2 = radius * radius;
                    if dist2 >= r2 {
                        continue;
                    }
                    let d = dist2.sqrt() / radius;
                    let u = age / life;
                    let envelope = smoothstep(0.0, 0.15, u) * (1.0 - smoothstep(0.75, 1.0, u));
                    let core = 1.0 - smoothstep(0.0, 1.0, d);
                    let strength = core * envelope;
                    if strength > strongest {
                        strongest = strength;
                    }
                }
            }
        }
    }
    strongest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world_map::ClimateCell;

    fn grid(fill: impl Fn(usize) -> ClimateCell) -> ClimateGrid {
        let size = 8;
        let cells = (0..6 * (size as usize).pow(2)).map(fill).collect();
        ClimateGrid::from_cells(size, cells)
    }

    #[test]
    fn a_terrain_change_does_not_re_roll_the_sky() {
        let seed = 0x1234_5678_9abc_def0u64;
        let cold = grid(|k| ClimateCell {
            temperature: (k % 200) as u8,
            moisture: (k % 255) as u8,
            arriving: 90,
            uplift: 20,
            elevation: 100,
            family: Family::Plains,
            biome: crate::biomes::BiomeId(0),
        });
        let warm = grid(|_| ClimateCell {
            temperature: 200,
            moisture: 3,
            arriving: 10,
            uplift: 240,
            elevation: -40,
            family: Family::Range,
            biome: crate::biomes::BiomeId(10),
        });
        let a = Weather::new(seed, 320.0, cold);
        let b = Weather::new(seed, 320.0, warm);
        for k in 0..32 {
            let x = -1.0 + 2.0 * f64::from(k % 8) / 7.0;
            let y = -1.0 + 2.0 * f64::from((k / 8) % 4) / 3.0;
            let d = normalize([x, y, 0.3 + 0.1 * f64::from(k % 3)]);
            for time in [
                WeatherTime::new(3, 0.2),
                WeatherTime::new(17, 0.7),
                WeatherTime::new(90, 0.4),
            ] {
                let sa = a.systems(d, time);
                let sb = b.systems(d, time);
                assert_eq!(sa.0.to_bits(), sb.0.to_bits(), "front at {k}");
                assert_eq!(sa.1.to_bits(), sb.1.to_bits(), "cell at {k}");
            }
        }
        // Another seed's systems are another sky, at some place and time.
        let other = Weather::new(seed + 1, 320.0, a.climate().clone());
        let mut differs = false;
        for k in 0..32 {
            let x = -1.0 + 2.0 * f64::from(k % 8) / 7.0;
            let y = -1.0 + 2.0 * f64::from((k / 8) % 4) / 3.0;
            let d = normalize([x, y, 0.3 + 0.1 * f64::from(k % 3)]);
            for time in [
                WeatherTime::new(3, 0.2),
                WeatherTime::new(17, 0.7),
                WeatherTime::new(90, 0.4),
            ] {
                if a.systems(d, time) != other.systems(d, time) {
                    differs = true;
                }
            }
        }
        assert!(differs, "another seed has other systems");
    }

    #[test]
    fn precipitation_kind_follows_the_ground_temperature() {
        let climate = grid(|_| ClimateCell {
            temperature: crate::biomes::temperature_byte(10.0),
            moisture: 230,
            arriving: 220,
            uplift: 0,
            elevation: 0,
            family: Family::Plains,
            biome: crate::biomes::BiomeId(0),
        });
        let weather = Weather::new(7, 320.0, climate);
        let time = WeatherTime::new(3, 0.5);
        let d = normalize([0.4, 0.2, -0.8]);
        let base = weather.climate.at(d);
        let evaluate = |celsius: f64| {
            let mut cell = base;
            cell.temperature = crate::biomes::temperature_byte(celsius);
            let (front, cell_storm) = weather.systems(d, time);
            weather.evaluate(d, cell, time, front, cell_storm)
        };
        let warm = evaluate(12.0);
        if warm.precipitation >= PRECIPITATION_MIN {
            assert_eq!(warm.precipitation_kind, Precipitation::Rain);
        } else {
            assert_eq!(warm.precipitation_kind, Precipitation::None);
        }
        let cold = evaluate(-12.0);
        if cold.precipitation >= PRECIPITATION_MIN {
            assert_eq!(cold.precipitation_kind, Precipitation::Snow);
        } else {
            assert_eq!(cold.precipitation_kind, Precipitation::None);
        }
        // Zero precipitation is no kind at all.
        let mut empty = base;
        empty.temperature = crate::biomes::temperature_byte(-40.0);
        let dry = grid(|_| ClimateCell {
            moisture: 0,
            arriving: 0,
            ..empty
        });
        let dry_weather = Weather::new(7, 320.0, dry);
        let dry_d = normalize([0.4, 0.2, -0.8]);
        let sample = dry_weather.sample(dry_d, time);
        assert_eq!(sample.precipitation, 0.0);
        assert_eq!(sample.precipitation_kind, Precipitation::None);
    }

    #[test]
    fn the_share_of_the_planet_under_weather_is_steady_over_slots() {
        let climate = grid(|_| ClimateCell {
            temperature: 200,
            moisture: 160,
            arriving: 160,
            uplift: 70,
            elevation: 0,
            family: Family::Plains,
            biome: crate::biomes::BiomeId(0),
        });
        let weather = Weather::new(9, 320.0, climate);
        let side = 16u32;
        let dirs: Vec<[f64; 3]> = (0..6)
            .flat_map(|face| {
                (0..side).flat_map(move |j| {
                    (0..side).map(move |i| crate::world_map::cube_direction(side, face, i, j))
                })
            })
            .collect();
        let share = |time: WeatherTime| {
            let mut front = 0usize;
            let mut cell = 0usize;
            for &d in &dirs {
                let (f, c) = weather.systems(d, time);
                if f > 0.02 {
                    front += 1;
                }
                if c > 0.02 {
                    cell += 1;
                }
            }
            (
                front as f64 / dirs.len() as f64,
                cell as f64 / dirs.len() as f64,
            )
        };
        // Across three front slots (9 000 s each), including the boundaries, and three cell
        // slots (480 s): neither share falls to zero at a period's start or end.
        let mut fronts = Vec::new();
        for k in 0..15 {
            let t = WeatherTime::new(3, 0.5);
            let seconds = t.seconds() + f64::from(k) * 9_000.0 / 14.0;
            let day = (seconds / DEFAULT_DAY_SECONDS).floor() as u64;
            let frac = (seconds / DEFAULT_DAY_SECONDS) % 1.0;
            fronts.push(share(WeatherTime::new(day, frac)).0);
        }
        let cells: Vec<f64> = (0..15)
            .map(|k| {
                let t = WeatherTime::new(3, 0.5);
                let seconds = t.seconds() + f64::from(k) * 480.0 / 14.0;
                let day = (seconds / DEFAULT_DAY_SECONDS).floor() as u64;
                let frac = (seconds / DEFAULT_DAY_SECONDS) % 1.0;
                share(WeatherTime::new(day, frac)).1
            })
            .collect();
        for (what, shares) in [("front", &fronts), ("cell", &cells)] {
            let mean = shares.iter().sum::<f64>() / shares.len() as f64;
            assert!(mean > 0.0, "{what}: none");
            for &s in shares.iter() {
                assert!(
                    s > 0.15 * mean && s < 2.5 * mean,
                    "{what}: share {s:.3} against mean {mean:.3}: {shares:?}"
                );
            }
        }
    }

    #[test]
    fn time_keeps_the_day_and_wraps_the_fraction() {
        let t = WeatherTime::new(3, 1.25);
        assert_eq!((t.day(), t.time_of_day()), (3, 0.25));
        assert_eq!(WeatherTime::new(3, f64::NAN).time_of_day(), 0.0);
        assert!((t.seconds() - 3.25 * DEFAULT_DAY_SECONDS).abs() < 1e-12);
    }
}
