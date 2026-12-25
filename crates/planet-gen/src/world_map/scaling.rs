//! How the Planet's big features follow its radius (ADR 0015, #397).
//!
//! The home Planet is [`HOME_RADIUS_KM`] in radius. A player can set a radius between
//! [`MIN_RADIUS_KM`] and [`MAX_RADIUS_KM`]; a seed alone draws one between
//! [`MIN_DRAWN_RADIUS_KM`] and [`MAX_RADIUS_KM`] (#543). Three of the world map's features scale gently with the radius, each with
//! a clamp, so a 50 km Planet is not one range and a 200 km one is not flat:
//!
//! * **`horizontal`** scales the landform model's sizes in km (the plates, the noises, the coasts
//!   and the giants). It is `sqrt(r / 100 km)` clamped to `[0.75, 1.35]`, so a 50 km Planet's
//!   continents are 0.75 times the 100 km ones (and the feature sphere and its plate count fall
//!   until the clamp), and a 200 km Planet's are 1.35 times (and it has more plates).
//! * **`height`** scales the relief the shape model makes, in metres: peaks and trenches. It is
//!   `clamp((r / 100 km)^0.75, 0.60, 1.15) * sqrt(r / 320 km)`: the old three-quarter-power curve
//!   times the square root of the radius relative to the 320 km model the landform was tuned on.
//!   This is the #397 review's board variant C, picked so the home 100 km terrain sits halfway
//!   between the first cut and the 320 km tuning: on the pinned 512² map its median slope is 0.099,
//!   3.8% of the land is steeper than 0.6 and the highest peak is 4.1 km, against the first cut's
//!   0.182 / 11.9% / 7.3 km and the 320 km reference's 0.054 / 2.0% / 7.3 km. The clamps keep the
//!   12 km column the rest of the generator is built around.
//! * **`climate`** scales the latitude of the Climate's bands (the temperature, the wind bands and
//!   the rain zones), as `sine * climate` clamped to the sphere: the fourth root of `r / 100 km`,
//!   clamped to `[0.90, 1.10]`. A 50 km Planet's bands reach less far poleward (milder poles, wider
//!   tropics in latitude), and a 200 km one's reach further.
//!
//! Everything that is not here stays metric: trees, caves, strata, river widths, Formations and
//! the detail are in metres at every radius (ADR 0015). At the home radius 100 km `horizontal`
//! and `climate` are exactly 1 and `height` is `sqrt(100 / 320) = 0.559`; the landform model itself
//! still runs on the tuned 320 km sphere, as it did before ADR 0015, while the relief is lower.
//!
//! The landform model's constants are tuned on a sphere of [`MODEL_RADIUS_KM`] (the old 320 km
//! Planet): the model is run at a feature radius `MODEL_RADIUS_KM * (r / 100 km) / horizontal`,
//! so at the home 100 km radius it runs on the tuned sphere itself and the home map is the same
//! dimensionless layout as before, shrunk 3.2 times in metres. A 50 km Planet runs the model on a
//! sphere 0.667 times as large (the same layout on 0.667 the area, fewer continents) and a 200 km
//! one on 1.48 times (more continents).
//!
//! **Under 50 km** (down to [`MIN_RADIUS_KM`], set by the player, never drawn) the same curves run
//! on: `horizontal` and `climate` are already on their lower clamps at 50 km and stay there, and
//! `height` goes on falling with `sqrt(r)`, so peaks are lower on a smaller Planet (a 25 km one's
//! highest is about a quarter of a 100 km one's). The feature sphere of a 25 km one is about
//! 107 km across its radius: few plates, but the noise and the coasts still make several land
//! masses.
//!
//! **The test fixture** is the one exception: the Planet of exactly [`super::TEST_RADIUS`] Voxels
//! has all its scales at 1 and runs the model on its own sphere ([`Scaling::FIXTURE`]), so that the
//! test Planet's ground stays what it was before ADR 0015. That radius is reserved: a Planet
//! given in km is never the fixture, because [`radius_voxels`] makes a 40 km Planet one Voxel
//! (5 cm) bigger than it.
//!
//! The curves use only `sqrt` and arithmetic (`+ - * /`), so they are bit-identical everywhere
//! (ADR 0003). Every number is generator input: a change needs a `GENERATOR_VERSION` bump.

/// The radius of the home Planet, in kilometres: 100 km, on the pinned seed (ADR 0015).
pub const HOME_RADIUS_KM: f64 = 100.0;

/// The radius in kilometres of the sphere the landform model's constants were tuned on (the old
/// 320 km Planet, ADR 0008).
pub const MODEL_RADIUS_KM: f64 = 320.0;

/// The smallest radius a player can set, in kilometres (#543).
pub const MIN_RADIUS_KM: u32 = 25;

/// The smallest radius a seed draws, in kilometres: what a launch with no radius, or a save,
/// gets ([`super::radius_km_from_seed`]).
pub const MIN_DRAWN_RADIUS_KM: u32 = 50;

/// The largest radius a Planet can be, in kilometres: set or drawn.
pub const MAX_RADIUS_KM: u32 = 200;

/// The clamp on [`Scaling::horizontal`].
pub const HORIZONTAL_CLAMP: (f64, f64) = (0.75, 1.35);

/// The clamp on [`Scaling::height`].
pub const HEIGHT_CLAMP: (f64, f64) = (0.60, 1.15);

/// The clamp on [`Scaling::climate`].
pub const CLIMATE_CLAMP: (f64, f64) = (0.90, 1.10);

/// The radius's scales for the three big features. See the module documentation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scaling {
    /// Scale of the landform model's horizontal sizes in km (plates, noises, coasts, giants).
    pub horizontal: f64,
    /// Scale of the relief in metres (peaks and trenches).
    pub height: f64,
    /// Scale of the sine of latitude that the Climate's bands read.
    pub climate: f64,
    /// The test fixture: every scale is 1 and the model runs on the Planet's own sphere.
    pub fixture: bool,
}

impl Scaling {
    /// The scales of the test fixture, the Planet of exactly [`super::TEST_RADIUS`] Voxels.
    pub const FIXTURE: Scaling = Scaling {
        horizontal: 1.0,
        height: 1.0,
        climate: 1.0,
        fixture: true,
    };

    /// The scales of a Planet of `radius_voxels` Voxels from its centre to sea level.
    pub fn of(radius_voxels: i32) -> Scaling {
        if radius_voxels == super::TEST_RADIUS {
            return Scaling::FIXTURE;
        }
        Scaling::for_radius_km(radius_km(radius_voxels))
    }

    /// The curves for a Planet of `radius_km` kilometres: never the fixture's ([`Scaling::of`]
    /// knows it by its Voxels).
    pub fn for_radius_km(radius_km: f64) -> Scaling {
        let ratio = radius_km / HOME_RADIUS_KM;
        let root2 = ratio.max(0.0).sqrt();
        let root4 = root2.sqrt();
        let height = (root2 * root4).clamp(HEIGHT_CLAMP.0, HEIGHT_CLAMP.1)
            * (radius_km / MODEL_RADIUS_KM).max(0.0).sqrt();
        Scaling {
            horizontal: root2.clamp(HORIZONTAL_CLAMP.0, HORIZONTAL_CLAMP.1),
            height,
            climate: root4.clamp(CLIMATE_CLAMP.0, CLIMATE_CLAMP.1),
            fixture: false,
        }
    }

    /// The radius in km the landform model should work in: the tuned sphere scaled by the radius
    /// ratio and divided by the horizontal scale, so every km in the model becomes
    /// `(100 km / 320 km) * horizontal` km on the real sphere. At 100 km it is 320 km and the
    /// home Planet is the tuned layout. For the test fixture it is the radius itself, so it runs
    /// the model on its own sphere as main did.
    pub fn feature_radius_km(&self, radius_km: f64) -> f64 {
        if self.fixture {
            return radius_km;
        }
        MODEL_RADIUS_KM * (radius_km / HOME_RADIUS_KM) / self.horizontal
    }
}

/// The radius in kilometres of `radius_voxels` Voxels.
pub fn radius_km(radius_voxels: i32) -> f64 {
    f64::from(radius_voxels) / brick_store::VOXELS_PER_METRE / 1000.0
}

/// The radius in Voxels of `km` kilometres, for a Planet a player or a seed asks for: a 40 km one
/// is one Voxel bigger than [`super::TEST_RADIUS`], which is the test fixture's alone (#543).
pub const fn radius_voxels(km: u32) -> i32 {
    let voxels = (km as f64 * 1000.0 * brick_store::VOXELS_PER_METRE + 0.5) as i32;
    if voxels == super::TEST_RADIUS {
        voxels + 1
    } else {
        voxels
    }
}
