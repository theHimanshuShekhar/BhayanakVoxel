//! A seed is anything that is typed, a number or text (#543): the `--seed` flag and the Planet
//! panel both read it with [`seed_from_text`].

/// The seed that `text` means, or `None` if it is empty once trimmed. A whole number (decimal,
/// or hex after `0x`) that fits in a `u64` is that number. Anything else (a word, a negative
/// number, one too big, malformed hex) is hashed: the text trimmed and lowercased, so that
/// "Dragon" and "dragon" are one Planet.
pub(crate) fn seed_from_text(text: &str) -> Option<u64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(number(trimmed).unwrap_or_else(|| hash(&trimmed.to_lowercase())))
}

/// The line the log prints for a seed that was hashed, so that the text and the number it made
/// are both there; `None` for a number or an empty field.
pub(crate) fn hashed_note(text: &str) -> Option<String> {
    let trimmed = text.trim();
    let seed = seed_from_text(trimmed)?;
    number(trimmed)
        .is_none()
        .then(|| format!("planet: the seed {trimmed:?} is {seed:#x}"))
}

fn number(trimmed: &str) -> Option<u64> {
    match trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => trimmed.parse().ok(),
    }
}

/// FNV-1a 64 of the UTF-8 bytes, then splitmix64's finaliser. Written out here, and pinned by
/// the tests, so that a word names the same Planet on every machine and in every version: a
/// change moves every Planet that was named by text.
fn hash(text: &str) -> u64 {
    let mut z = text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
    });
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_or_hex_is_itself() {
        for (text, seed) in [
            ("0", 0),
            ("7", 7),
            ("  42  ", 42),
            ("+5", 5),
            ("0xB4A7A9AC", 0xB4A7_A9AC),
            ("0Xb4a7a9ac", 0xB4A7_A9AC),
            ("3030886828", 0xB4A7_A9AC),
            ("18446744073709551615", u64::MAX),
            ("0xffffffffffffffff", u64::MAX),
        ] {
            assert_eq!(seed_from_text(text), Some(seed), "{text:?}");
        }
    }

    #[test]
    fn any_other_text_is_a_pinned_hash_whatever_its_case() {
        // The values are FNV-1a 64 and the finaliser, worked out outside this code.
        for (text, seed) in [
            ("dragon", 0xa92a_ccf8_1b00_208c),
            ("earth two", 0x99ae_41f1_b276_8a36),
            ("straße", 0x392b_421b_74e8_61ba),
            ("éclair", 0x40e3_c97a_b67b_adc9),
            ("-5", 0xe9a1_d8b4_dd46_42de),
            ("18446744073709551616", 0x6542_9f6a_084d_e4e6),
            ("0xzz", 0x08af_10c3_7353_e1d2),
            ("0x", 0x4adc_ef11_146b_968d),
        ] {
            assert_eq!(seed_from_text(text), Some(seed), "{text:?}");
        }
        for (a, b) in [
            ("Dragon", "dragon"),
            ("DRAGON", "  dragon\t"),
            ("ÉCLAIR", "éclair"),
            ("Earth Two", "earth two"),
            ("0XZZ", "0xzz"),
        ] {
            assert_eq!(seed_from_text(a), seed_from_text(b), "{a:?} {b:?}");
        }
        // Spaces inside the text count.
        assert_ne!(seed_from_text("earth two"), seed_from_text("earthtwo"));
        assert_ne!(seed_from_text("earth two"), seed_from_text("earth  two"));
    }

    #[test]
    fn the_log_notes_only_a_hashed_seed() {
        assert_eq!(
            hashed_note(" Dragon "),
            Some("planet: the seed \"Dragon\" is 0xa92accf81b00208c".to_string())
        );
        for text in ["", "7", "0xB4A7A9AC"] {
            assert_eq!(hashed_note(text), None, "{text:?}");
        }
    }

    #[test]
    fn empty_text_is_no_seed() {
        for text in ["", "   ", "\t\n"] {
            assert_eq!(seed_from_text(text), None, "{text:?}");
        }
    }
}
