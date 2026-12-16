//! How the Planet's big features follow its radius (ADR 0015, #397).
//!
//! The home Planet is [`HOME_RADIUS_KM`] in radius. A save draws a radius between [`MIN_RADIUS_KM`]
//! and [`MAX_RADIUS_KM`], and three of the world map's features scale gently with it, each with a
//! clamp, so a 50 km Planet is not one range and a 200 km one is not flat:
//!
//! * **`horizontal`** scales the landform model's sizes in km (the plates, the noises, the coasts
//!   and the giants). It is `sqrt(r / 100 km)` clamped to `[0.75, 1.35]`, so a 50 km Planet's
//!   continents are 0.75 times the 100 km ones (and the feature sphere and its plate count fall
//!   until the clamp), and a 200 km Planet's are 1.35 times (and it has more plates).
//! * **`height`** scales the relief the shape model makes, in metres: peaks and trenches. It is the
//!   three-quarter power of `r / 100 km` (`sqrt * root4`), clamped to `[0.60, 1.15]`: a 50 km
//!   Planet's summit is about 6.5 km and its trench about 3 km, while a 200 km one's reaches the
//!   map's 8 km peak and 4 km trench sooner. The clamps keep the 12 km column the rest of the
//!   generator is built around.
//! * **`climate`** scales the latitude of the Climate's bands (the temperature, the wind bands and
//!   the rain zones), as `sine * climate` clamped to the sphere: the fourth root of `r / 100 km`,
//!   clamped to `[0.90, 1.10]`. A 50 km Planet's bands reach less far poleward (milder poles, wider
//!   tropics in latitude), and a 200 km one's reach further.
//!
//! Everything that is not here stays metric: trees, caves, strata, river widths, Formations and
//! the detail are in metres at every radius (ADR 0015). At the home radius 100 km all three scales
//! are exactly 1, so the home Planet is the generator's reference layout.
//!
//! The landform model's constants are tuned on a sphere of [`MODEL_RADIUS_KM`] (the old 320 km
//! Planet): the model is run at a feature radius `MODEL_RADIUS_KM * (r / 100 km) / horizontal`,
//! so at the home 100 km radius it runs on the tuned sphere itself and the home map is the same
//! dimensionless layout as before, shrunk 3.2 times in metres. A 50 km Planet runs the model on a
//! sphere 0.667 times as large (the same layout on 0.667 the area, fewer continents) and a 200 km
//! one on 1.48 times (more continents).
//!
//! The curves use only `sqrt` and arithmetic (`+ - * /`), so they are bit-identical everywhere
//! (ADR 0003). Every number is generator input: a change needs a `GENERATOR_VERSION` bump.

/// The radius of the home Planet, in kilometres: 100 km, on the pinned seed (ADR 0015).
pub const HOME_RADIUS_KM: f64 = 100.0;

/// The radius in kilometres of the sphere the landform model's constants were tuned on (the old
/// 320 km Planet, ADR 0008).
pub const MODEL_RADIUS_KM: f64 = 320.0;

/// The smallest radius a save can draw, in kilometres.
pub const MIN_RADIUS_KM: u32 = 50;

/// The largest radius a save can draw, in kilometres.
pub const MAX_RADIUS_KM: u32 = 200;

/// The clamp on [`Scaling::horizontal`].
pub const HORIZONTAL_CLAMP: (f64, f64) = (0.75, 1.35);

/// The clamp on [`Scaling::height`].
pub const HEIGHT_CLAMP: (f64, f64) = (0.60, 1.15);

/// The clamp on [`Scaling::climate`].
pub const CLIMATE_CLAMP: (f64, f64) = (0.90, 1.10);

/// The environment variable that selects a development terrain look (#397 review's A-D board):
/// unset or `A` is the shipping look, `B` scales the heights to the 320 km median slope, `C`
/// scales them by `sqrt(r / 320 km)`, `D` keeps the relief features' widths in metres and `REF320`
/// is main's 320 km reference model. Not a shipped setting and not a default.
pub const LOOK_ENV: &str = "BHAYANAK_TERRAIN_LOOK";

/// The terrain look variants the board compares (`LOOK_ENV`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainLook {
    A,
    B,
    C,
    D,
    Ref320,
}

impl TerrainLook {
    pub fn key(self) -> u8 {
        match self {
            TerrainLook::A => 0,
            TerrainLook::B => 1,
            TerrainLook::C => 2,
            TerrainLook::D => 3,
            TerrainLook::Ref320 => 4,
        }
    }
}

/// The dev-only terrain look selected by [`LOOK_ENV`] (A when unset).
pub fn terrain_look() -> TerrainLook {
    match std::env::var(LOOK_ENV).ok().as_deref() {
        Some("B") | Some("b") => TerrainLook::B,
        Some("C") | Some("c") => TerrainLook::C,
        Some("D") | Some("d") => TerrainLook::D,
        Some("REF320") | Some("ref320") => TerrainLook::Ref320,
        _ => TerrainLook::A,
    }
}

/// The height multiplier variant B uses at the home radius, tuned so the 100 km map's median
/// slope matches the 320 km tuning's (see the PR's board).
pub const B_HEIGHT_MULTIPLIER: f64 = 0.3007;

/// The radius's scales for the three big features. See the module documentation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scaling {
    /// Scale of the landform model's horizontal sizes in km (plates, noises, coasts, giants).
    pub horizontal: f64,
    /// Scale of the relief in metres (peaks and trenches).
    pub height: f64,
    /// Scale of the sine of latitude that the Climate's bands read.
    pub climate: f64,
}

impl Scaling {
    /// The scales of a Planet of `radius_voxels` Voxels from its centre to sea level.
    pub fn of(radius_voxels: i32) -> Scaling {
        let radius_km = f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE / 1000.0;
        Scaling::for_radius_km(radius_km)
    }

    /// [`Scaling::of`] for a radius in kilometres. Below [`MIN_RADIUS_KM`] the scales are all
    /// exactly 1: that is the test Planet's 40 km fixture, which must stay the ground main had
    /// before ADR 0015's curves (#397 review).
    pub fn for_radius_km(radius_km: f64) -> Scaling {
        if radius_km < f64::from(MIN_RADIUS_KM) {
            return Scaling {
                horizontal: 1.0,
                height: 1.0,
                climate: 1.0,
            };
        }
        let look = terrain_look();
        if look == TerrainLook::Ref320 {
            return Scaling {
                horizontal: 1.0,
                height: 1.0,
                climate: 1.0,
            };
        }
        let ratio = radius_km / HOME_RADIUS_KM;
        let root2 = ratio.max(0.0).sqrt();
        let root4 = root2.sqrt();
        let mut height = (root2 * root4).clamp(HEIGHT_CLAMP.0, HEIGHT_CLAMP.1);
        match look {
            TerrainLook::B => height *= B_HEIGHT_MULTIPLIER,
            TerrainLook::C => height *= (radius_km / MODEL_RADIUS_KM).max(0.0).sqrt(),
            _ => {}
        }
        Scaling {
            horizontal: root2.clamp(HORIZONTAL_CLAMP.0, HORIZONTAL_CLAMP.1),
            height,
            climate: root4.clamp(CLIMATE_CLAMP.0, CLIMATE_CLAMP.1),
        }
    }

    /// The radius in km the landform model should work in: the tuned sphere scaled by the radius
    /// ratio and divided by the horizontal scale, so every km in the model becomes
    /// `(100 km / 320 km) * horizontal` km on the real sphere. At 100 km it is 320 km and the
    /// home Planet is the tuned layout. Below [`MIN_RADIUS_KM`] it is the radius itself, so the
    /// 40 km test fixture runs the model on its own sphere as main did.
    pub fn feature_radius_km(&self, radius_km: f64) -> f64 {
        if radius_km < f64::from(MIN_RADIUS_KM) {
            return radius_km;
        }
        if terrain_look() == TerrainLook::Ref320 {
            return radius_km;
        }
        MODEL_RADIUS_KM * (radius_km / HOME_RADIUS_KM) / self.horizontal
    }

    /// The radius in km the relief features (ranges, hills, canyons, valleys, plateaus and the
    /// giants) work in: [`Scaling::feature_radius_km`], but variant D keeps their widths in
    /// metres by running them on the Planet's own radius (#397 review).
    pub fn relief_radius_km(&self, radius_km: f64) -> f64 {
        if terrain_look() == TerrainLook::D {
            radius_km
        } else {
            self.feature_radius_km(radius_km)
        }
    }
}

/// The radius in kilometres of `radius_voxels` Voxels.
pub fn radius_km(radius_voxels: i32) -> f64 {
    f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE / 1000.0
}

/// The radius in Voxels of `km` kilometres.
pub const fn radius_voxels(km: u32) -> i32 {
    (km as f64 * 1000.0 * brick_store::VOXELS_PER_METRE + 0.5) as i32
}
