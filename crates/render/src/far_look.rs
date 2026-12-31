//! Throwaway (#791, #792): the far-view looks that are switched while the client runs. The default
//! is today's picture.

use std::sync::atomic::{AtomicU8, Ordering};

/// Which far-view look the next frame is drawn with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FarLook {
    /// Fade the Materials' colour variation where its patches are finer than a pixel.
    pub noise_fade: bool,
    /// The strength of the layered distance haze: 0 (today) to 3.
    pub haze: u8,
}

static LOOK: AtomicU8 = AtomicU8::new(0);

/// Sets the look of the frames drawn from now on.
pub fn set(look: FarLook) {
    assert!(look.haze <= 3, "haze is {}", look.haze);
    LOOK.store(u8::from(look.noise_fade) | look.haze << 1, Ordering::Relaxed);
}

/// The look of the next frame.
pub fn get() -> FarLook {
    let bits = LOOK.load(Ordering::Relaxed);
    FarLook {
        noise_fade: bits & 1 == 1,
        haze: bits >> 1,
    }
}
