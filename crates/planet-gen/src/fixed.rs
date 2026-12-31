//! Whole-number maths that gives the same bytes on every CPU and GPU. Tile heights
//! ([`crate::heights`]) and the strata step are made with it.

/// `(a * b) >> s`, rounded half up, for `0 < s < 32` and a result that fits.
pub(crate) fn mul_shift(a: u32, b: u32, s: u32) -> u32 {
    ((u64::from(a) * u64::from(b) + (1 << (s - 1))) >> s) as u32
}

/// [`mul_shift`] of the sizes, with the sign of the product.
pub(crate) fn signed_mul(a: i32, b: i32, s: u32) -> i32 {
    let size = mul_shift(a.unsigned_abs(), b.unsigned_abs(), s) as i32;
    if (a < 0) != (b < 0) { -size } else { size }
}

/// `floor(num * 2^30 / den)`, for `num <= den < 2^31`.
pub(crate) fn ratio_q30(num: u32, den: u32) -> u32 {
    ((u64::from(num) << 30) / u64::from(den)) as u32
}

/// `t² (3 − 2t)` in Q16, for `t <= 65536`.
pub(crate) fn smooth_q16(t: u32) -> u32 {
    if t >= 65536 {
        return 65536;
    }
    let t2 = (t * t + 0x8000) >> 16;
    ((u64::from(t2) * u64::from(196_608 - 2 * t) + 0x8000) >> 16) as u32
}

/// `floor((d * t + 0x8000) / 65536)`.
pub(crate) fn scale_q16(d: i32, t: u32) -> i32 {
    ((i64::from(d) * i64::from(t) + 0x8000) >> 16) as i32
}

/// `a + (b - a) * t`, `t` in Q16.
pub(crate) fn blend(a: i32, b: i32, t: u32) -> i32 {
    a + scale_q16(b - a, t)
}

/// SplitMix64's finalizer.
pub(crate) fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}
