//! What a tool needs to keep a finished Reference and show it again later: its mean, before any
//! exposure or tone curve, and what that mean was made of (`client lookdev --test-set`, #828).
//!
//! The game draws nothing from here.

use crate::shaders;

/// The Reference view's mean as the display transform reads it: the light in linear units times
/// the pre-exposure, four half floats for each pixel (the fourth is the moonlight's share that the
/// tone curve tints), rows from the top. Showing it again gives the same picture, byte for byte.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReferenceMean {
    pub width: u32,
    pub height: u32,
    /// The stops of the pre-exposure that `texels` are stored with.
    pub pre_exposure: u32,
    pub texels: Vec<u8>,
}

/// The bytes of a texel of [`ReferenceMean::texels`].
pub const MEAN_TEXEL_BYTES: u32 = 8;

/// Where the exposure that a mean is shown with comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReferenceExposure {
    /// Metered on this mean, as a still view of the Reference meters itself.
    Metered,
    /// The one Primary has now ([`crate::Offscreen::reshow_reference_as_primary`]).
    Primary,
}

/// FNV-1a, 64 bits: a hash that is the same on every machine and toolchain.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The hash of the shader sources that the Reference's light comes from, on the hardware or the
/// compute backend. Primary's own shaders, the denoiser, the upscaler and the display transform
/// are not in it.
pub(crate) fn reference_code(hardware: bool) -> u64 {
    let mut text = String::new();
    for source in shaders::reference_sources(hardware) {
        text.push_str(source);
        text.push('\0');
    }
    fnv1a(text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hash_is_fnv1a() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }

    #[test]
    fn the_hardware_backend_is_other_code() {
        assert_ne!(reference_code(false), reference_code(true));
        assert_eq!(reference_code(false), reference_code(false));
    }
}
