//! Relief drama (#383): how steep and how craggy the ranges are, in one knob with three presets.
//!
//! The owner (2026-12-12): the terrain "looks very flat compared to Tectonic and PlanetSmith and
//! Jon Lin's game". The ranges came out as smooth domes for three reasons, and each is a number of
//! a [`Look`]:
//!
//! 1. **The talus.** The thermal pass (`world_map::erode`) held every slope to 0.2. It now holds
//!    the *young* ground (high ground, most of all in a collision belt) to
//!    the preset's [`Look::talus_milli`], and everything else to today's 0.2 ([`BASE_TALUS_MILLI`]).
//! 2. **The ridged layer** (`detail/ridged.rs`) is stronger: a share of each octave's cell, a
//!    wider octave and a finer one, and a strength that is whole at a lower slope and a lower height.
//! 3. **Bare rock** shows from a lower slope of the map: [`Look::rock`].
//!
//! **The knob.** [`current`] reads `BHAYANAK_RELIEF=mild|medium|strong` once, and nothing else
//! reads the environment. The default is `strong` (the owner's pick from the look board, #383). A [`Strength`] is a value that a map carries
//! (`WorldMap::drama`), so a test can build a map of each and everything downstream reads the
//! map's, not the process's. The preset is in the map cache's key ([`key`]).
//!
//! Every number here is generator input: a change needs a `GENERATOR_VERSION` bump.

use std::sync::OnceLock;

/// The environment variable that picks the preset.
pub const ENV: &str = "BHAYANAK_RELIEF";

/// Today's talus, in thousandths of a slope (rise over run across a texel): the plains and the
/// lowland keep it.
pub const BASE_TALUS_MILLI: i64 = 200;

/// The cells of the ridged layer's octaves, in lattice points (10 cm): 410 m, 102 m, 26 m, 6.4 m
/// and 1.6 m. A preset gives each its share ([`Look::ridged_share`]); 0 leaves it out.
pub const RIDGED_CELLS: [i32; 5] = [4096, 1024, 256, 64, 16];

/// One preset's numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The talus of the youngest ground, in thousandths of a slope.
    pub talus_milli: i64,
    /// Each ridged octave's amplitude as a share of its cell ([`RIDGED_CELLS`]).
    pub ridged_share: [f64; 5],
    /// The map's slope below which a ridged corner has no strength and from which it has all of it.
    pub ridged_slope: (f64, f64),
    /// The height in metres below which a ridged corner has no strength and from which it has all.
    pub ridged_height_m: (f64, f64),
    /// The map's slope from which the ground shows its bedrock in patches, and from which it is
    /// wholly bedrock (`planet::surface`).
    pub rock: (f64, f64),
}

/// How strong the relief is. See the module documentation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default)]
pub enum Strength {
    Mild,
    Medium,
    #[default]
    Strong,
}

const MILD: Look = Look {
    talus_milli: 450,
    ridged_share: [0.0, 0.12, 0.12, 0.12, 0.0],
    ridged_slope: (0.06, 0.30),
    ridged_height_m: (200.0, 1200.0),
    rock: (0.40, 0.75),
};

const MEDIUM: Look = Look {
    talus_milli: 700,
    ridged_share: [0.06, 0.16, 0.18, 0.18, 0.12],
    ridged_slope: (0.04, 0.24),
    ridged_height_m: (150.0, 900.0),
    rock: (0.32, 0.65),
};

const STRONG: Look = Look {
    talus_milli: 1000,
    ridged_share: [0.10, 0.22, 0.26, 0.26, 0.18],
    ridged_slope: (0.03, 0.18),
    ridged_height_m: (100.0, 600.0),
    rock: (0.26, 0.55),
};

impl Strength {
    /// The presets, mildest first.
    pub const ALL: [Strength; 3] = [Strength::Mild, Strength::Medium, Strength::Strong];

    /// The preset's name, as `BHAYANAK_RELIEF` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Strength::Mild => "mild",
            Strength::Medium => "medium",
            Strength::Strong => "strong",
        }
    }

    /// The preset of a name (any case), if it is one.
    pub fn parse(name: &str) -> Option<Strength> {
        Strength::ALL
            .into_iter()
            .find(|s| s.name().eq_ignore_ascii_case(name.trim()))
    }

    /// The preset's numbers.
    pub const fn look(self) -> &'static Look {
        match self {
            Strength::Mild => &MILD,
            Strength::Medium => &MEDIUM,
            Strength::Strong => &STRONG,
        }
    }
}

/// The preset the process runs: `BHAYANAK_RELIEF`, read once; `strong` if it is not set. A value
/// that is not a preset is said on stderr (once) and `strong` is kept, so that a typo is not a
/// silent look.
pub fn current() -> Strength {
    static CURRENT: OnceLock<Strength> = OnceLock::new();
    *CURRENT.get_or_init(|| from_env(std::env::var(ENV).ok().as_deref()))
}

fn from_env(value: Option<&str>) -> Strength {
    match value {
        None => Strength::default(),
        Some(v) => Strength::parse(v).unwrap_or_else(|| {
            eprintln!("{ENV}={v:?} is not mild, medium or strong: using strong");
            Strength::default()
        }),
    }
}

/// The most the ridged layer raises the ground of any preset, in Voxels: the declared reach of
/// ADR 0012, so that the Planet's radii and the shortcuts do not move with the preset.
pub const RIDGED_REACH: f64 = {
    let strong = STRONG.ridged_share;
    let mut sum = 0.0;
    let mut k = 0;
    while k < RIDGED_CELLS.len() {
        sum += strong[k] * RIDGED_CELLS[k] as f64;
        k += 1;
    }
    // Lattice points to Voxels: 2 Voxels (5 cm) to a point (10 cm). The ridged layer's own tests
    // hold this to the amplitudes it uses (`ridged::REACH`).
    sum * 2.0
};

/// A number for the map cache's key: the preset in use and every number of its [`Look`], with the
/// young ground's and the ridged octaves' (the other presets' are not in it: a map made with
/// another preset has its own key, see `WorldMap::with_drama`). The probe of the key is a map of 16
/// texels, which the talus reaches, but the ridged layer and the rock do not reach a texel, so the
/// numbers are in the key and not only what they make.
pub fn key() -> u64 {
    key_of(current())
}

pub(super) fn key_of(strength: Strength) -> u64 {
    let look = strength.look();
    let mut words: Vec<u64> = vec![strength as u64, look.talus_milli as u64];
    words.extend(look.ridged_share.map(f64::to_bits));
    words.extend([look.ridged_slope.0, look.ridged_slope.1].map(f64::to_bits));
    words.extend([look.ridged_height_m.0, look.ridged_height_m.1].map(f64::to_bits));
    words.extend([look.rock.0, look.rock.1].map(f64::to_bits));
    words.extend(RIDGED_CELLS.map(|c| c as u64));
    words.extend([
        BASE_TALUS_MILLI as u64,
        YOUNG_BELT.0.to_bits(),
        YOUNG_BELT.1.to_bits(),
        YOUNG_HEIGHT_M.0.to_bits(),
        YOUNG_HEIGHT_M.1.to_bits(),
        YOUNG_OFF_BELT.to_bits(),
    ]);
    words.into_iter().fold(0xcbf2_9ce4_8422_2325u64, |h, w| {
        (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29)
    })
}

// ---- Young ground: where the talus is steep -----------------------------------------------------

/// The height in metres below which ground is not young and from which it is (before the belt).
const YOUNG_HEIGHT_M: (f64, f64) = (150.0, 1000.0);
/// The collision belt's uplift (of 1) below which a high ground has [`YOUNG_OFF_BELT`] of its youth
/// and from which it has all of it.
const YOUNG_BELT: (f64, f64) = (0.0, 0.60);
/// The share of its youth that high ground has outside the plates' collision belts.
const YOUNG_OFF_BELT: f64 = 0.6;

fn smooth(from: f64, to: f64, x: f64) -> f64 {
    let t = ((x - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How young the ground of a texel is, from 0 (the plains and the lowland: today's talus) to 255
/// (high ground in a collision belt: the preset's), from its height above the sea in whole metres
/// and the plates' uplift byte there (`belt`, of 255).
///
/// **Why not "how little the rivers cut it".** The first design (the issue's "low erosion") made the
/// ground that the stream power erosion cut deeply worn, and so held to today's talus. Measured on
/// the client's seed (#383), the land that is steeper than 30 degrees before the thermal pass is
/// the ground that the rivers cut: 37% of it has lost 80% of its height or more, and 60% of it is
/// outside the collision belts (a fifth is under 500 m). The walls of the incised valleys are the
/// crags, so cutting them is the one thing this must not do: the height decides, and the belt
/// raises it.
///
/// Only sums, products and quotients, each factor monotone in its input.
pub fn young(belt: u8, height_m: i32) -> u8 {
    if height_m <= 0 {
        return 0;
    }
    let high = smooth(YOUNG_HEIGHT_M.0, YOUNG_HEIGHT_M.1, f64::from(height_m));
    let belt = smooth(YOUNG_BELT.0, YOUNG_BELT.1, f64::from(belt) / 255.0);
    (high * (YOUNG_OFF_BELT + (1.0 - YOUNG_OFF_BELT) * belt) * 255.0 + 0.5) as u8
}

impl Look {
    /// The talus of ground of the given youth, in thousandths of a slope, whole: today's
    /// [`BASE_TALUS_MILLI`] at 0, the preset's at 255, and in between in a straight line.
    pub fn talus_milli_of(&self, young: u8) -> i64 {
        BASE_TALUS_MILLI + (self.talus_milli - BASE_TALUS_MILLI) * i64::from(young) / 255
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_a_preset_in_any_case_and_the_default_is_strong() {
        for s in Strength::ALL {
            assert_eq!(Strength::parse(s.name()), Some(s));
            assert_eq!(Strength::parse(&s.name().to_uppercase()), Some(s));
        }
        assert_eq!(Strength::parse(" Strong "), Some(Strength::Strong));
        assert_eq!(Strength::parse("extreme"), None);
        assert_eq!(from_env(None), Strength::Strong);
        assert_eq!(from_env(Some("strong")), Strength::Strong);
        assert_eq!(from_env(Some("nonsense")), Strength::Strong);
    }

    #[test]
    fn the_presets_rise_in_every_number_and_every_key_is_its_own() {
        let [a, b, c] = Strength::ALL.map(|s| *s.look());
        assert!(a.talus_milli < b.talus_milli && b.talus_milli < c.talus_milli);
        for k in 0..5 {
            assert!(
                a.ridged_share[k] <= b.ridged_share[k] && b.ridged_share[k] <= c.ridged_share[k]
            );
        }
        // Strength comes at a lower slope and a lower height, and rock at a lower slope.
        assert!(a.ridged_slope.1 > b.ridged_slope.1 && b.ridged_slope.1 > c.ridged_slope.1);
        assert!(
            a.ridged_height_m.1 > b.ridged_height_m.1 && b.ridged_height_m.1 > c.ridged_height_m.1
        );
        assert!(a.rock.0 > b.rock.0 && b.rock.0 > c.rock.0);
        let keys = Strength::ALL.map(key_of);
        assert!(keys[0] != keys[1] && keys[1] != keys[2] && keys[0] != keys[2]);
        assert_eq!(key(), key_of(current()));
    }

    /// Every preset's talus is above today's (or the plains would not be today's) and its rock
    /// starts below where it is whole.
    #[test]
    fn the_talus_and_the_rock_are_ordered() {
        for s in Strength::ALL {
            let look = s.look();
            assert!(look.talus_milli > BASE_TALUS_MILLI);
            assert!(look.rock.0 < look.rock.1);
            assert!(look.ridged_slope.0 < look.ridged_slope.1);
            assert!(look.ridged_height_m.0 < look.ridged_height_m.1);
        }
    }

    #[test]
    fn the_talus_follows_the_youth_of_the_ground_from_today_s_to_the_presets() {
        for s in Strength::ALL {
            let look = s.look();
            assert_eq!(look.talus_milli_of(0), BASE_TALUS_MILLI);
            assert_eq!(look.talus_milli_of(255), look.talus_milli);
            let mut last = 0;
            for y in 0..=255u8 {
                let t = look.talus_milli_of(y);
                assert!(t >= last && (BASE_TALUS_MILLI..=look.talus_milli).contains(&t));
                last = t;
            }
        }
    }

    /// The plains and the lowland keep today's talus, high ground gets the preset's in a collision
    /// belt and most of it outside one.
    #[test]
    fn plains_stay_at_today_s_talus_and_high_ranges_get_the_presets() {
        assert_eq!(young(255, 0), 0, "at sea level");
        assert_eq!(young(255, -50), 0, "under it");
        assert_eq!(young(255, 100), 0, "the lowland, in a belt");
        assert_eq!(young(0, 120), 0, "the lowland, outside one");
        assert_eq!(young(255, 3000), 255, "a high range in a belt");
        assert_eq!(young(255, 1000), 255);
        let off = young(0, 3000);
        assert!(
            (150..=156).contains(&off),
            "{off}: 0.6 of the youth off the belts"
        );
        assert!(
            young(40, 3000) > off && young(40, 3000) < 255,
            "the edge of a belt"
        );
    }

    #[test]
    fn youth_rises_with_the_belt_and_the_height() {
        for belt in (0..=250u8).step_by(5) {
            for height in (-100..=3000).step_by(50) {
                let y = young(belt, height);
                assert!(young(belt + 5, height) >= y, "belt {belt} {height}");
                assert!(young(belt, height + 50) >= y, "height {belt} {height}");
            }
        }
    }

    /// The reach is the strongest preset's amplitudes, and no preset goes over it.
    #[test]
    fn the_declared_reach_is_the_strongest_presets_and_the_others_are_under_it() {
        let reach = |look: &Look| -> f64 {
            (0..5)
                .map(|k| look.ridged_share[k] * f64::from(RIDGED_CELLS[k]) * 2.0)
                .sum()
        };
        assert!((RIDGED_REACH - reach(Strength::Strong.look())).abs() < 1e-9);
        for s in Strength::ALL {
            assert!(reach(s.look()) <= RIDGED_REACH + 1e-9);
        }
    }
}
