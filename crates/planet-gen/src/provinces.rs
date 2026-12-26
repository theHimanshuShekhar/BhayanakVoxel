//! The Province kinds (#417, ADR 0016): the table of `provinces.toml`, compiled in and parsed
//! once, and the rules for reading it.
//!
//! Every row of `provinces.toml` is one kind of large geological area a Province can have. The
//! file is TOML with `deny_unknown_fields`: every property is required and an unknown property
//! is a load error. [`ProvinceTable::content_hash`] is pinned beside `GENERATOR_VERSION` in
//! `tests/golden.rs`, and is part of the world map cache's key (`world_map::cache::params_hash`).

use std::sync::OnceLock;

/// The table compiled into the crate.
pub const BUILT_IN: &str = include_str!("../provinces.toml");

/// The eight wave-1 Province kinds, in the order of `provinces.toml`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ProvinceKind {
    Alpine = 0,
    Fjordland = 1,
    CanyonCountry = 2,
    RollingLowland = 3,
    KarstTowers = 4,
    CoastalRanges = 5,
    Badlands = 6,
    HighlandMoor = 7,
}

impl ProvinceKind {
    pub const ALL: [ProvinceKind; 8] = [
        ProvinceKind::Alpine,
        ProvinceKind::Fjordland,
        ProvinceKind::CanyonCountry,
        ProvinceKind::RollingLowland,
        ProvinceKind::KarstTowers,
        ProvinceKind::CoastalRanges,
        ProvinceKind::Badlands,
        ProvinceKind::HighlandMoor,
    ];

    pub const fn number(self) -> u8 {
        self as u8
    }

    pub fn from_number(n: u8) -> Option<ProvinceKind> {
        Self::ALL.get(usize::from(n)).copied()
    }

    /// The kind called `name` (ignoring case and ASCII spaces/hyphens made one space), if there
    /// is one.
    pub fn from_name(name: &str) -> Option<ProvinceKind> {
        let normal = |s: &str| {
            s.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        };
        let name = normal(name);
        Self::ALL.into_iter().find(|k| normal(k.name()) == name)
    }

    pub const fn name(self) -> &'static str {
        match self {
            ProvinceKind::Alpine => "alpine",
            ProvinceKind::Fjordland => "fjordland",
            ProvinceKind::CanyonCountry => "canyon country",
            ProvinceKind::RollingLowland => "rolling lowland",
            ProvinceKind::KarstTowers => "karst towers",
            ProvinceKind::CoastalRanges => "coastal ranges",
            ProvinceKind::Badlands => "badlands",
            ProvinceKind::HighlandMoor => "highland moor",
        }
    }
}

/// How a Province's land was lifted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum UpliftStyle {
    Fold = 0,
    Block = 1,
    Plateau = 2,
    Swell = 3,
    Dome = 4,
}

impl UpliftStyle {
    pub const ALL: [UpliftStyle; 5] = [
        UpliftStyle::Fold,
        UpliftStyle::Block,
        UpliftStyle::Plateau,
        UpliftStyle::Swell,
        UpliftStyle::Dome,
    ];

    pub const fn number(self) -> u8 {
        self as u8
    }

    fn named(name: &str) -> Option<UpliftStyle> {
        Some(match name {
            "fold" => UpliftStyle::Fold,
            "block" => UpliftStyle::Block,
            "plateau" => UpliftStyle::Plateau,
            "swell" => UpliftStyle::Swell,
            "dome" => UpliftStyle::Dome,
            _ => return None,
        })
    }
}

/// A range `[min, max]` of a property: every row's values are ranges, and each Province draws its
/// own value from them from the seed.
pub type Range = (f64, f64);

/// The strata of a Province kind: thickness, hardness of a hard and of a soft layer, and dip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StrataRange {
    pub thickness_m: Range,
    pub hard: Range,
    pub soft: Range,
    pub dip_degrees: Range,
}

/// One parsed row of `provinces.toml`.
#[derive(Clone, Debug, PartialEq)]
pub struct ProvinceRow {
    pub kind: ProvinceKind,
    pub hardness: Range,
    pub uplift_style: UpliftStyle,
    pub uplift_strength: Range,
    pub valley_spacing_km: Range,
    pub strata: StrataRange,
    pub past_ice: Range,
    /// How strongly its beds step the Relief (#418): 0 to [`crate::strata::MOST_STRENGTH`].
    pub step: f64,
    /// Whether layered rock takes its colour bands from the beds' layers (#418): true for
    /// canyon country and badlands.
    pub bands: bool,
}

/// Why `provinces.toml` could not be loaded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    /// The TOML is malformed, has an unknown or missing property, or a wrong type.
    Malformed(String),
    /// A row's name is not one of the eight kinds, is empty, or repeats one.
    Kind(String),
    /// A property of the named row is out of range or its minimum is above its maximum.
    Property { name: String, problem: String },
    /// One of the eight kinds has no row.
    NoRow(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Malformed(s) => write!(f, "{s}"),
            LoadError::Kind(s) => write!(f, "{s}"),
            LoadError::Property { name, problem } => write!(f, "{name}: {problem}"),
            LoadError::NoRow(kind) => write!(f, "provinces.toml has no row for {kind}"),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    kind: Vec<RowDef>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct RowDef {
    name: String,
    hardness: [f64; 2],
    valley_spacing_km: [f64; 2],
    past_ice: [f64; 2],
    step: f64,
    bands: bool,
    uplift: UpliftDef,
    strata: StrataDef,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct UpliftDef {
    style: String,
    strength: [f64; 2],
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StrataDef {
    thickness_m: [f64; 2],
    hard: [f64; 2],
    soft: [f64; 2],
    dip_degrees: [f64; 2],
}

/// The Province kinds table, parsed once from `provinces.toml`.
#[derive(Clone, Debug)]
pub struct ProvinceTable {
    rows: [ProvinceRow; 8],
    hash: u64,
}

impl ProvinceTable {
    /// Parses a `provinces.toml`. A missing or unknown property is a [`LoadError`].
    pub fn parse(text: &str) -> Result<ProvinceTable, LoadError> {
        let File { kind: defs } =
            toml::from_str(text).map_err(|e| LoadError::Malformed(e.to_string()))?;
        let mut rows: [Option<ProvinceRow>; 8] = std::array::from_fn(|_| None);
        for def in &defs {
            let bad = |problem: &str| LoadError::Property {
                name: def.name.clone(),
                problem: problem.to_string(),
            };
            let kind = ProvinceKind::from_name(&def.name).ok_or_else(|| {
                LoadError::Kind(format!("\"{}\" is not a Province kind", def.name))
            })?;
            if rows[kind.number() as usize].is_some() {
                return Err(LoadError::Kind(format!(
                    "\"{}\" has more than one row",
                    def.name
                )));
            }
            let check = |r: [f64; 2], lo: f64, hi: f64, what: &str| -> Result<Range, LoadError> {
                if !(lo..=hi).contains(&r[0]) || !(lo..=hi).contains(&r[1]) {
                    return Err(bad(&format!("{what} must be from {lo} to {hi}")));
                }
                if r[0] > r[1] {
                    return Err(bad(&format!("{what}'s minimum is above its maximum")));
                }
                Ok((r[0], r[1]))
            };
            let style = UpliftStyle::named(&def.uplift.style)
                .ok_or_else(|| bad(&format!("\"{}\" is not an uplift style", def.uplift.style)))?;
            let row = ProvinceRow {
                kind,
                hardness: check(def.hardness, 0.0, 1.0, "hardness")?,
                uplift_style: style,
                uplift_strength: check(def.uplift.strength, 0.0, 2.0, "uplift strength")?,
                valley_spacing_km: check_with(
                    def.valley_spacing_km,
                    0.5,
                    40.0,
                    "valley spacing",
                    &bad,
                )?,
                strata: StrataRange {
                    thickness_m: check_with(
                        def.strata.thickness_m,
                        1.0,
                        500.0,
                        "strata thickness",
                        &bad,
                    )?,
                    hard: check(def.strata.hard, 0.0, 1.0, "hard stratum hardness")?,
                    soft: check(def.strata.soft, 0.0, 1.0, "soft stratum hardness")?,
                    dip_degrees: check(def.strata.dip_degrees, 0.0, 90.0, "strata dip")?,
                },
                past_ice: check(def.past_ice, 0.0, 1.0, "past ice")?,
                step: def.step,
                bands: def.bands,
            };
            if !(0.0..=crate::strata::MOST_STRENGTH).contains(&row.step) {
                return Err(bad(&format!(
                    "step must be from 0 to {}",
                    crate::strata::MOST_STRENGTH
                )));
            }
            if crate::strata::most_shift_m(row.step, row.strata.thickness_m.1)
                > crate::strata::STEP_REACH_M
            {
                return Err(bad(
                    "its beds would move the ground further than the step can",
                ));
            }
            if row.strata.hard.0 < row.strata.soft.1 {
                return Err(bad("the hard stratum is softer than the soft one"));
            }
            rows[kind.number() as usize] = Some(row);
        }
        for kind in ProvinceKind::ALL {
            if rows[kind.number() as usize].is_none() {
                return Err(LoadError::NoRow(kind.name().to_string()));
            }
        }
        let rows: [ProvinceRow; 8] =
            std::array::from_fn(|i| rows[i].clone().expect("every kind's row is present"));
        let table = ProvinceTable {
            hash: hash_rows(&rows),
            rows,
        };
        Ok(table)
    }

    /// The table the generator ships with, parsed on first use.
    pub fn built_in() -> &'static ProvinceTable {
        static TABLE: OnceLock<ProvinceTable> = OnceLock::new();
        TABLE.get_or_init(|| Self::parse(BUILT_IN).expect("provinces.toml is valid"))
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn get(&self, kind: ProvinceKind) -> &ProvinceRow {
        &self.rows[kind.number() as usize]
    }

    pub fn ids(&self) -> impl Iterator<Item = ProvinceKind> {
        ProvinceKind::ALL.into_iter()
    }

    /// FNV-1a hash of everything parsed: names, styles and every number as bits, in kind order.
    pub fn content_hash(&self) -> u64 {
        self.hash
    }
}

fn check_with(
    r: [f64; 2],
    lo: f64,
    hi: f64,
    what: &str,
    bad: &impl Fn(&str) -> LoadError,
) -> Result<Range, LoadError> {
    if !(lo..=hi).contains(&r[0]) || !(lo..=hi).contains(&r[1]) {
        return Err(bad(&format!("{what} must be from {lo} to {hi}")));
    }
    if r[0] > r[1] {
        return Err(bad(&format!("{what}'s minimum is above its maximum")));
    }
    Ok((r[0], r[1]))
}

fn hash_rows(rows: &[ProvinceRow; 8]) -> u64 {
    fn push(hash: &mut u64, bytes: &[u8]) {
        for &b in bytes {
            *hash = (*hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn range(hash: &mut u64, r: Range) {
        push(hash, &r.0.to_bits().to_le_bytes());
        push(hash, &r.1.to_bits().to_le_bytes());
    }
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    push(&mut hash, &(rows.len() as u64).to_le_bytes());
    for row in rows {
        let name = row.kind.name();
        push(&mut hash, &(name.len() as u64).to_le_bytes());
        push(&mut hash, name.as_bytes());
        range(&mut hash, row.hardness);
        push(&mut hash, &[row.uplift_style.number()]);
        range(&mut hash, row.uplift_strength);
        range(&mut hash, row.valley_spacing_km);
        range(&mut hash, row.strata.thickness_m);
        range(&mut hash, row.strata.hard);
        range(&mut hash, row.strata.soft);
        range(&mut hash, row.strata.dip_degrees);
        range(&mut hash, row.past_ice);
        push(&mut hash, &row.step.to_bits().to_le_bytes());
        push(&mut hash, &[u8::from(row.bands)]);
    }
    hash
}

/// The Planet's Province kinds table.
pub fn table() -> &'static ProvinceTable {
    ProvinceTable::built_in()
}

/// A hash of the table and the spatial rules that read it, for the world map cache's key.
pub(crate) fn key() -> u64 {
    let mix = |h: u64, w: u64| (h ^ w).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29);
    [
        table().content_hash(),
        PROVINCE_COUNT_AT_100_KM.to_bits(),
        MIN_PROVINCES as u64,
        MAX_PROVINCES as u64,
        PROVINCE_BLEND_KM.to_bits(),
    ]
    .into_iter()
    .fold(0xcbf2_9ce4_8422_2325u64, mix)
}

/// How many Provinces a Planet of 100 km radius has, scaled by the area and clamped to
/// [`MIN_PROVINCES`] and [`MAX_PROVINCES`].
const PROVINCE_COUNT_AT_100_KM: f64 = 40.0;
pub const MIN_PROVINCES: usize = 15;
pub const MAX_PROVINCES: usize = 40;
/// The width of the band over which two Provinces blend, in km (half-width about 0.5 of it from
/// the bisector, the weight of the farther Province falling to zero at the far edge).
pub const PROVINCE_BLEND_KM: f64 = 4.0;

/// How many Provinces a Planet of `radius_km` has: scaled by area, clamped 15 to 40 (#417).
pub fn province_count(radius_km: f64) -> usize {
    let share = radius_km / 100.0;
    let n = (PROVINCE_COUNT_AT_100_KM * share * share + 0.5) as usize;
    n.clamp(MIN_PROVINCES, MAX_PROVINCES)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text() -> String {
        BUILT_IN.replace("\r\n", "\n")
    }

    #[test]
    fn the_table_has_the_eight_kinds_of_wave_1() {
        let table = table();
        assert_eq!(table.len(), 8);
        for (i, kind) in ProvinceKind::ALL.into_iter().enumerate() {
            assert_eq!(kind.number() as usize, i);
            assert_eq!(table.get(kind).kind, kind);
            assert_eq!(ProvinceKind::from_name(kind.name()), Some(kind));
        }
    }

    #[test]
    fn the_counts_at_50_100_and_200_km_are_inside_the_clamps() {
        for (km, lo, hi) in [(50.0, MIN_PROVINCES, 20), (100.0, 40, 40), (200.0, 40, 40)] {
            let n = province_count(km);
            assert!((lo..=hi).contains(&n), "{km} km: {n}");
            assert!((MIN_PROVINCES..=MAX_PROVINCES).contains(&n));
        }
    }

    #[test]
    fn a_missing_row_is_a_load_error() {
        let text = text();
        let last = text.rfind("[[kind]]").expect("a row");
        let Err(error) = ProvinceTable::parse(&text[..last]) else {
            panic!("a missing row must be an error");
        };
        assert!(
            matches!(error, LoadError::NoRow(ref name) if name == "highland moor"),
            "{error:?}"
        );
    }

    #[test]
    fn a_missing_property_is_a_load_error() {
        let without = text().replace("past_ice = [0.35, 0.70]\n", "");
        assert!(matches!(
            ProvinceTable::parse(&without),
            Err(LoadError::Malformed(_))
        ));
        // The bands flag is required too.
        let without = text().replace("bands = true\n", "");
        assert!(matches!(
            ProvinceTable::parse(&without),
            Err(LoadError::Malformed(_))
        ));
        // And a missing nested property.
        let without = text().replace(", soft = [0.35, 0.55]", "");
        assert!(matches!(
            ProvinceTable::parse(&without),
            Err(LoadError::Malformed(_))
        ));
    }

    #[test]
    fn an_unknown_property_is_a_load_error() {
        for bad in [
            text().replace(
                "past_ice = [0.35, 0.70]",
                "past_ice = [0.35, 0.70]\nmystery = 1",
            ),
            text().replace(
                "dip_degrees = [10.0, 35.0]",
                "dip_degrees = [10.0, 35.0], angle = 2.0",
            ),
            text().replace("style = \"fold\"", "style = \"fold\", twist = 1"),
        ] {
            assert!(
                matches!(ProvinceTable::parse(&bad), Err(LoadError::Malformed(_))),
                "should reject: {bad}"
            );
        }
    }

    #[test]
    fn an_unknown_kind_or_out_of_range_value_is_a_load_error() {
        let text = text();
        assert!(matches!(
            ProvinceTable::parse(&text.replace("name = \"alpine\"", "name = \"lunar\"")),
            Err(LoadError::Kind(_))
        ));
        assert!(matches!(
            ProvinceTable::parse(
                &text.replace("hardness = [0.72, 0.96]", "hardness = [0.96, 0.72]")
            ),
            Err(LoadError::Property { .. })
        ));
        assert!(matches!(
            ProvinceTable::parse(
                &text.replace("hardness = [0.72, 0.96]", "hardness = [0.72, 1.5]")
            ),
            Err(LoadError::Property { .. })
        ));
    }

    #[test]
    fn the_content_hash_changes_when_a_parsed_number_changes() {
        let base = table().content_hash();
        let changed = ProvinceTable::parse(&text().replace("0.72, 0.96", "0.73, 0.96")).unwrap();
        assert_ne!(base, changed.content_hash());
        // The bands flag is part of the hash too, even when no number changes.
        let changed =
            ProvinceTable::parse(&text().replace("bands = true", "bands = false")).unwrap();
        assert_ne!(base, changed.content_hash());
    }

    #[test]
    fn only_canyon_country_and_badlands_take_the_beds_bands() {
        let flagged: Vec<_> = ProvinceKind::ALL
            .into_iter()
            .filter(|&kind| table().get(kind).bands)
            .map(|kind| kind.name())
            .collect();
        assert_eq!(flagged, ["canyon country", "badlands"]);
    }
}
