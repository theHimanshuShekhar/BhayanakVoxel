//! The light: the Planet's air, or the colours of a sun, a gradient sky and a haze. Both views
//! read the same one, so they differ only by what ADR 0005 allows.
//!
//! The default is [`Look::PHYSICAL`], the game's (#486, `docs/look.md`): a sun and a sky of real
//! relative strength through the atmosphere ([`Look::atmosphere`], #53), which lets through the
//! sun's light and scatters the sky and the haze, with nothing tinted. [`Look::LEGACY`] is what
//! the renderer had at first (a neutral high sun and a pale blue sky, no haze): the tests whose
//! answer is worked out from the colours, and the bench's convergence phase, whose numbers are
//! compared across reports, use it. Without an atmosphere (`atmosphere: None`) the sky is a
//! gradient along the local up, which is the camera's `horizon_up` (the Planet's radial up once
//! the camera is carried over a Planet, the world's +y otherwise), with the haze that fades
//! distant surfaces to its horizon.

use bytemuck::{Pod, Zeroable};

use crate::atmosphere::Atmosphere;

/// The sun's and the sky's colours, and how thick the air is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The sun's light on a surface that faces it head on, as a multiple of the surface's colour
    /// (its irradiance divided by pi); linear RGB. May be above 1.
    pub sun: [f32; 3],
    /// The sky straight up, linear RGB.
    pub zenith: [f32; 3],
    /// The sky at the horizon and below it, linear RGB: also the colour that haze fades to.
    pub horizon: [f32; 3],
    /// Haze per metre, along the camera ray: a surface `d` metres away is seen as
    /// `exp(-haze * d)` of its own light and the rest of the horizon's colour. 0 for none.
    pub haze_per_metre: f32,
    /// The Planet's air, which makes the sun's light, the sky and the haze when there is one; the
    /// fields above are then the gradient it replaces, and are not used.
    pub atmosphere: Option<Atmosphere>,
}

impl Look {
    /// The game's light: [`Atmosphere::PHYSICAL`]. The gradient's colours are
    /// [`Look::LEGACY`]'s, which nothing reads while there is an atmosphere.
    pub const PHYSICAL: Look = Look {
        atmosphere: Some(Atmosphere::PHYSICAL),
        ..Self::LEGACY
    };

    /// The warm gradient and haze that were the game's light before the atmosphere (#148), which
    /// the look-dev sheet shows beside it.
    pub const HERO_B_GRADIENT: Look = Look {
        sun: [1.3, 0.80, 0.40],
        zenith: [0.12, 0.18, 0.45],
        horizon: [1.0, 0.55, 0.38],
        haze_per_metre: 1.0 / 300.0,
        atmosphere: None,
    };

    /// What the renderer had before #202: a neutral sun, a pale sky and no haze.
    pub const LEGACY: Look = Look {
        sun: [1.6, 1.5, 1.35],
        zenith: [0.25, 0.45, 0.85],
        horizon: [0.75, 0.82, 0.92],
        haze_per_metre: 0.0,
        atmosphere: None,
    };

    /// Haze per Voxel, which is what the shaders work in (distances along a ray are in Voxels).
    pub fn haze_per_voxel(&self) -> f32 {
        (f64::from(self.haze_per_metre) / brick_store::VOXELS_PER_METRE) as f32
    }
}

impl Default for Look {
    fn default() -> Self {
        Self::PHYSICAL
    }
}

/// The look as the shaders read it (`look_*` and `haze` fields of `Frame` in `common.wgsl`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable, PartialEq)]
pub struct LookUniform {
    /// The sun's radiance, then one unused.
    pub sun: [f32; 4],
    /// The sky at the zenith, then one unused.
    pub zenith: [f32; 4],
    /// The sky at the horizon, then the haze per Voxel.
    pub horizon_and_haze: [f32; 4],
}

impl Look {
    pub fn uniform(&self) -> LookUniform {
        let [sr, sg, sb] = self.sun;
        let [zr, zg, zb] = self.zenith;
        let [hr, hg, hb] = self.horizon;
        LookUniform {
            sun: [sr, sg, sb, 0.0],
            zenith: [zr, zg, zb, 0.0],
            horizon_and_haze: [hr, hg, hb, self.haze_per_voxel()],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_is_the_physical_air_under_a_white_sun() {
        let look = Look::default();
        assert_eq!(look, Look::PHYSICAL);
        assert_eq!(look.atmosphere.map(|a| a.sun_light), Some([4.87; 3]));
    }

    #[test]
    fn haze_is_told_to_the_shaders_per_voxel() {
        // 1/300 per metre at 20 Voxels to the metre.
        let per_voxel = Look::HERO_B_GRADIENT.uniform().horizon_and_haze[3];
        assert!((per_voxel - 1.0 / 6000.0).abs() < 1e-9, "{per_voxel}");
        assert_eq!(Look::LEGACY.uniform().horizon_and_haze[3], 0.0);
    }

    #[test]
    fn the_legacy_look_is_the_colours_the_shaders_had_hard_coded() {
        let u = Look::LEGACY.uniform();
        assert_eq!(u.sun[..3], [1.6, 1.5, 1.35]);
        assert_eq!(u.zenith[..3], [0.25, 0.45, 0.85]);
        assert_eq!(u.horizon_and_haze[..3], [0.75, 0.82, 0.92]);
    }
}
