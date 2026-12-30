//! The Biome table (#293, `docs/terrain.md`, "Biomes" and "Data files"): every Biome of the Planet,
//! read once from `biomes.toml`.
//!
//! A texel of the world map stores the [`BiomeId`] of its centre, the row of the table that its
//! Landform family, temperature and moisture choose ([`BiomeTable::choose`]); the ground under it
//! (`planet::strata`), the roughness of the detail and the sea ice read the row. **The table is
//! generator input**: it is compiled in with `include_str!` and parsed on first use, never read
//! from disk at run time, so every machine has the same one. [`BiomeTable::content_hash`] hashes
//! what was parsed, a test pins it beside `GENERATOR_VERSION`, and the world map's cache key holds
//! it, so an edit to the data file without a version bump fails CI and never loads a stale cache.
//!
//! The file is in the style of `materials.toml`: every property is required and a missing or
//! unknown one is a load error; Materials are named as `materials.toml` names them and resolved to
//! ids when the table is loaded.

use std::fmt;
use std::sync::OnceLock;

use crate::planet::{Mode, PlantKind};

use brick_store::{Material, VOXELS_PER_METRE};
use materials::MaterialTable;
use serde::Deserialize;

use crate::planet::STRATA_DEPTH;
use crate::world_map::{Family, units, voxels};

/// The data file the Planet ships with.
const BUILT_IN: &str = include_str!("../biomes.toml");

/// The coldest and the hottest temperature a texel stores, in degrees Celsius: a byte spans them.
/// Colder (a polar summit) and hotter clamp.
pub const TEMPERATURE_MIN: f64 = -50.0;
pub const TEMPERATURE_MAX: f64 = 50.0;

/// A row of the table, by its position in `biomes.toml`: what a texel of the world map stores.
/// Rows are only ever appended, so an id means the same Biome in every saved Planet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BiomeId(pub u8);

/// What a row allows or grows: a kind and a density scale (a Formation's is how much of the kind the
/// row allows, from 0 to 1, which `formation::Ground` gives the kind with the family, steepness
/// and dryness of the ground, #297; a Plant's is a share of the ground's candidate places, #205).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Allowance {
    pub kind: String,
    pub density: f64,
    /// What a `cover` row's name means, read once ([`Allowance::cover_kind`]).
    #[serde(skip)]
    cover_read: OnceLock<Option<(PlantKind, Mode)>>,
}

impl Allowance {
    /// The ground cover that a `cover` row names and where it grows: read from the name once,
    /// not at each candidate that asks.
    pub(crate) fn cover_kind(&self) -> Option<(PlantKind, Mode)> {
        *self
            .cover_read
            .get_or_init(|| PlantKind::parse_cover(&self.kind))
    }
}

/// A kind of tree that a Biome's `plants` name, and how much of it (see the header of
/// `biomes.toml`; `planet::trees::mix` reads it).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plant {
    pub kind: String,
    pub density: f64,
    /// Whether the kind leads patches of the forest (#523).
    #[serde(default)]
    pub lead: bool,
    /// How much more of it there is where the place is colder, and drier, than the Biome's own
    /// Climate (negative: less).
    #[serde(default)]
    pub cool: f64,
    #[serde(default)]
    pub dry: f64,
    /// The kind of `docs/plants.md` that this one stands in for until it grows (#524).
    #[serde(default)]
    pub wants: Option<String>,
    /// What the name means, read once ([`Plant::kind_and_mode`]).
    #[serde(skip)]
    read: OnceLock<Option<(PlantKind, Mode)>>,
}

impl Plant {
    /// The kind that the row names and where it grows: read from the name once, not at each
    /// candidate that asks.
    pub(crate) fn kind_and_mode(&self) -> Option<(PlantKind, Mode)> {
        *self.read.get_or_init(|| PlantKind::parse(&self.kind))
    }
}

/// The blades of grass on a Biome's ground (#434, `planet::trees::blades`).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Blades {
    /// The share of the columns of its surface that have a blade, at most 0.9; 0 for none.
    pub chance: f64,
    /// The share of the blades whose top Voxel is a flower.
    pub flowers: f64,
    /// Whether they are the blades of dry ground.
    pub dry: bool,
}

/// One band of the strata below the subsoil, as the file writes it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Band {
    /// Metres below the ground where the band ends.
    to: f64,
    material: String,
}

/// One pair of colour bands of layered rock, as the file writes it (#418): the Material of the
/// hard layer and of the soft layer.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BandDef {
    hard: String,
    soft: String,
}

/// One `[[biome]]` table, as the file writes it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RowDef {
    name: String,
    /// The middle storey (#435); none where the file says nothing.
    #[serde(default)]
    young: f64,
    #[serde(default)]
    bushes: f64,
    /// Vines on the Biome's steep rock (#530), from 0 (none) to 1; 0 where the file says nothing.
    #[serde(default)]
    vines: f64,
    family: String,
    /// A row the world map puts on a shore, never chosen by its Climate ([`Biome::shore`]).
    #[serde(default)]
    shore: bool,
    temperature: f64,
    moisture: f64,
    variant: Vec<u8>,
    min_depth: f64,
    surface: String,
    surface_depth: f64,
    subsoil: String,
    subsoil_depth: f64,
    strata: Vec<Band>,
    bands: Vec<BandDef>,
    bedrock: String,
    bank: String,
    roughness: f64,
    sea_ice: bool,
    reef_depth: f64,
    formations: Vec<Allowance>,
    plants: Vec<Plant>,
    #[serde(default)]
    giants: Vec<Plant>,
    blades: Blades,
    cover: Vec<Allowance>,
    #[serde(default = "one")]
    dead: f64,
    #[serde(default)]
    dead_lies: bool,
    #[serde(default)]
    fire: bool,
    /// Higher ground of a shore row that is not its bare surface; none where the file says
    /// nothing.
    #[serde(default)]
    turf: Option<TurfDef>,
}

/// [`Turf`] as the file writes it, in metres.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TurfDef {
    material: String,
    from: f64,
    ragged: f64,
    depth: f64,
}

/// The ground of a shore row away from the water (#533): from `from` over the sea, moved up or
/// down by at most `ragged` by a noise of the place, the top `depth` of the surface is `material`,
/// and the grass and the ground cover grow on it only. Under that the row's bare surface shows.
/// Heights in Voxels over sea level, and the depth in Voxels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turf {
    pub material: Material,
    pub from: f64,
    pub ragged: f64,
    pub depth: f64,
}

fn one() -> f64 {
    1.0
}

/// The shape of the data file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    biome: Vec<RowDef>,
}

/// One Biome.
#[derive(Clone, Debug)]
pub struct Biome {
    pub name: String,
    /// The Landform family whose texels may take the row (plateau land and canyon land take the
    /// plains and valley rows until wave 2: [`BiomeTable::choose`]).
    pub family: Family,
    /// The row's Climate point, as a texel stores its own (see [`temperature_byte`]).
    pub temperature: u8,
    pub moisture: u8,
    /// The band of the variant field of a rare row; none in wave 1.
    pub variant: Option<(u8, u8)>,
    /// The shallowest depth below the sea, in elevation units, that an ocean row is for.
    pub min_depth: i32,
    pub surface: Material,
    pub subsoil: Material,
    pub bedrock: Material,
    pub bank: Material,
    /// Whether the surface is snow: the rows that land above the snowline takes
    /// ([`BiomeTable::choose`]).
    pub snowy: bool,
    /// The ground: (the depth in Voxels at which each layer ends, Material), topmost first: the
    /// surface, the subsoil, the bands, and the bedrock to [`STRATA_DEPTH`]. Deep rock is below.
    pub strata: Vec<(i32, Material)>,
    /// The colour bands of layered rock (#418): pairs `(hard, soft)` for the Biomes of a Province
    /// whose kind has the beds' bands (`provinces.toml` `bands`); empty for a row that always
    /// keeps its bands by depth.
    pub bands: Vec<(Material, Material)>,
    /// A share of 0 to 1 of the detail's roughness (`detail`).
    pub roughness: f64,
    /// Whether the water over it is frozen with 60 cm of sea ice.
    pub sea_ice: bool,
    /// How shallow the sea floor must be for a reef to grow on it, in Voxels: 0 for a row with no
    /// reef (#294).
    pub reef_depth: i32,
    pub formations: Vec<Allowance>,
    pub plants: Vec<Plant>,
    /// The giants that stand alone here (#528), in their own layer.
    pub giants: Vec<Plant>,
    /// The blades of grass on its ground (#434).
    pub blades: Blades,
    /// The ground cover and undergrowth it grows (#273): clumps of grass, flowers, ferns, bushes and
    /// mushrooms, a share of the ground's cover candidates each, together at most 1.
    pub cover: Vec<Allowance>,
    /// The middle storey of its forest (#435, `planet::trees::middle`): the share of its
    /// candidates that are young trees in a gap or at an edge, and that are bushes by a trunk.
    pub young: f64,
    /// How much of the Biome's steep rock is under vines, and how thick its cliffs' curtains hang
    /// (#530): 0 is none.
    pub vines: f64,
    pub bushes: f64,
    /// Whether the world map puts it on a shore by its own rule, never by its Climate point.
    pub shore: bool,
    /// The ground away from the water, of a shore row that has one.
    pub turf: Option<Turf>,
    /// Its place in the order that a blend of Biomes is picked in: the order of the rows, but a
    /// shore row stands before the sea's, where the coast rows that it takes over are. Were it
    /// after them, the mixing noise would swap land and sea floor along every shore it takes.
    pub blend_order: u16,
    /// How much dead wood its trees have, as a multiple of a forest's (#527, `docs/plants.md`
    /// §5), and whether more of it lies than stands.
    pub dead: f64,
    pub dead_lies: bool,
    /// Whether fire scars its trees.
    pub fire: bool,
}

/// Why the table could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    /// Not valid TOML, or a row is missing a property, has an unknown one or one of the wrong type.
    Malformed(String),
    /// A row is wrong in some way; the first one found.
    Row { name: String, problem: String },
    /// More rows than a texel's byte holds.
    TooMany(usize),
    /// A family the generator makes has no row, so a texel of it would have no Biome.
    NoRow(Family),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(e) => write!(f, "malformed Biome table: {e}"),
            Self::Row { name, problem } => write!(f, "Biome \"{name}\": {problem}"),
            Self::TooMany(n) => write!(f, "{n} Biomes is more than a byte holds (256)"),
            Self::NoRow(family) => write!(f, "no Biome for the {family:?} family"),
        }
    }
}

impl std::error::Error for LoadError {}

/// The byte that stores `celsius`: 0 at [`TEMPERATURE_MIN`] to 255 at [`TEMPERATURE_MAX`], clamped.
pub fn temperature_byte(celsius: f64) -> u8 {
    let t = (celsius - TEMPERATURE_MIN) / (TEMPERATURE_MAX - TEMPERATURE_MIN);
    (t.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The temperature a byte stands for, in degrees Celsius.
pub fn temperature_celsius(byte: u8) -> f64 {
    TEMPERATURE_MIN + f64::from(byte) * (TEMPERATURE_MAX - TEMPERATURE_MIN) / 255.0
}

/// The byte that stores a moisture of `share`, 0 (dry) to 1 (wet), clamped.
pub fn moisture_byte(share: f64) -> u8 {
    (share.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

/// The moisture a byte stands for, 0 to 1.
pub fn moisture_share(byte: u8) -> f64 {
    f64::from(byte) / 255.0
}

/// What one byte of moisture weighs against one of temperature in the distance of
/// [`BiomeTable::choose`], as a fraction, `MOISTURE_WEIGHT / TEMPERATURE_WEIGHT` of the two
/// squares below. A temperature byte is 100 / 255 = 0.39 °C and a moisture byte 1 / 255, so a
/// weight of 0.3 makes the whole moisture range (255 bytes) count as 76 temperature bytes, about
/// 30 °C (owner, #293's review): a gap of 0.1 in moisture is 3 °C, and not 10 °C as with equal
/// weights per byte.
const TEMPERATURE_WEIGHT: i32 = 100;
const MOISTURE_WEIGHT: i32 = 9;

/// The snowline (#293's review, owner): land that is colder than 0 °C and at least this high above
/// the sea, in metres, takes a snow Biome whatever its moisture, if its family has one (the range
/// and the plains do: Glacial peaks, Snowy plains). Cold low land, as at the poles, is chosen by
/// its Climate point, so that the cold steppe and the tundra are still there.
pub const SNOWLINE_METRES: f64 = 1000.0;

/// Where the world map puts the `shore` row ([`BiomeTable::on_shore`], #533): on land beside the
/// sea that is at least this warm (°C) and wet (share), at most this high (metres) and steep (a
/// rise over a run).
pub const SHORE_WARM: f64 = 20.0;
pub const SHORE_WET: f64 = 0.4;
pub const SHORE_HEIGHT: f64 = 4.0;
pub const SHORE_SLOPE: f64 = 0.1;

/// A number that holds the choice rule's constants, for the world map's cache key: the tiny map
/// the key also holds may not have a texel that the rule moves.
pub fn choice_key() -> u64 {
    [
        TEMPERATURE_WEIGHT as u64,
        MOISTURE_WEIGHT as u64,
        SNOWLINE_METRES.to_bits(),
        u64::from(temperature_byte(0.0)),
        u64::from(temperature_byte(SHORE_WARM)),
        u64::from(moisture_byte(SHORE_WET)),
        SHORE_HEIGHT.to_bits(),
        SHORE_SLOPE.to_bits(),
    ]
    .into_iter()
    .fold(0xcbf2_9ce4_8422_2325u64, |h, v| {
        (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// How thick the snow is above the snowline, in Voxels: 60 cm, as the Glacial peaks' own (#294).
pub const SNOW_DEPTH: i32 = voxels(0.6);

/// The family whose rows a texel of `family` chooses among: a plateau takes the plains and a
/// canyon the valley until wave 2 has rows of its own (owner, 2026-11-28).
pub fn stand_in(family: Family) -> Family {
    match family {
        Family::Plateau => Family::Plains,
        Family::Canyon => Family::Valley,
        other => other,
    }
}

/// Every Biome, by [`BiomeId`].
#[derive(Clone, Debug)]
pub struct BiomeTable {
    rows: Vec<Biome>,
    /// The ids of the rows of each family, by [`Family::number`], ascending.
    by_family: [Vec<u8>; 7],
    hash: u64,
}

fn family_named(name: &str) -> Option<Family> {
    Some(match name {
        "range" => Family::Range,
        "plateau" => Family::Plateau,
        "canyon" => Family::Canyon,
        "valley" => Family::Valley,
        "plains" => Family::Plains,
        "coast" => Family::Coast,
        "ocean" => Family::Ocean,
        _ => return None,
    })
}

impl BiomeTable {
    /// Reads a data file, naming its Materials as `materials` does. Names must be unique ignoring
    /// case, every number in range, depths increasing, and every family the generator makes must
    /// have a row.
    pub fn parse(text: &str, materials: &MaterialTable) -> Result<BiomeTable, LoadError> {
        let File { biome: defs } =
            toml::from_str(text).map_err(|e| LoadError::Malformed(e.to_string()))?;
        if defs.len() > 256 {
            return Err(LoadError::TooMany(defs.len()));
        }
        let mut rows: Vec<Biome> = Vec::with_capacity(defs.len());
        for def in &defs {
            let bad = |problem: String| LoadError::Row {
                name: def.name.clone(),
                problem,
            };
            let material = |name: &str| {
                materials
                    .by_name(name)
                    .map(|d| Material(d.id))
                    .ok_or_else(|| bad(format!("no Material called \"{name}\"")))
            };
            if def.name.trim().is_empty() {
                return Err(bad("the name is empty".into()));
            }
            if let Some(first) = rows
                .iter()
                .find(|r| r.name.to_lowercase() == def.name.to_lowercase())
            {
                return Err(bad(format!("the name is also \"{}\"", first.name)));
            }
            let family = family_named(&def.family)
                .ok_or_else(|| bad(format!("\"{}\" is not a family", def.family)))?;
            let within = |v: f64, lo: f64, hi: f64| (lo..=hi).contains(&v);
            if def.shore && family != Family::Coast {
                return Err(bad("only a coast row may be a shore row".into()));
            }
            if !within(def.temperature, TEMPERATURE_MIN, TEMPERATURE_MAX) {
                return Err(bad("temperature must be from -50 to 50".into()));
            }
            if !within(def.moisture, 0.0, 1.0) {
                return Err(bad("moisture must be from 0 to 1".into()));
            }
            if !within(def.roughness, 0.0, 1.0) {
                return Err(bad("roughness must be from 0 to 1".into()));
            }
            let variant = match def.variant.as_slice() {
                [] => None,
                &[low, high] if low < high => Some((low, high)),
                _ => return Err(bad("variant is [] or [low, high] with low < high".into())),
            };
            if !within(def.min_depth, 0.0, 12_000.0)
                || (family != Family::Ocean && def.min_depth != 0.0)
            {
                return Err(bad("min_depth is 0, or for an ocean row up to 12000".into()));
            }
            if def.sea_ice && family != Family::Ocean {
                return Err(bad("only an ocean row can have sea ice".into()));
            }
            if !within(def.reef_depth, 0.0, 12_000.0)
                || (family != Family::Ocean && def.reef_depth != 0.0)
            {
                return Err(bad(
                    "reef_depth is 0, or for an ocean row up to 12000".into()
                ));
            }
            // The Formations (#297): known kinds, each listed once, with a density scale of 0 to 1.
            for (at, formation) in def.formations.iter().enumerate() {
                if !crate::formation::ALLOWANCE_KINDS.contains(&formation.kind.as_str()) {
                    return Err(bad(format!(
                        "\"{}\" is not a Formation kind ({})",
                        formation.kind,
                        crate::formation::ALLOWANCE_KINDS.join(", ")
                    )));
                }
                if def.formations[..at]
                    .iter()
                    .any(|f| f.kind == formation.kind)
                {
                    return Err(bad(format!("\"{}\" is listed twice", formation.kind)));
                }
                if !within(formation.density, 0.0, 1.0) {
                    return Err(bad("a Formation's density is from 0 to 1".into()));
                }
            }
            // The Plants (#205): known kinds, each with a share of 0 to 1. Those that stand add up
            // to at most 1, and so do the riverside, the grove and the planting ones (#523), which
            // are shares of their own.
            for plant in def.plants.iter().chain(&def.giants) {
                if !crate::planet::is_plant_kind(&plant.kind) {
                    return Err(bad(format!(
                        "\"{}\" is not a Plant kind ({})",
                        plant.kind,
                        crate::planet::PLANT_KINDS.join(", ")
                    )));
                }
                if !within(plant.density, 0.0, 1.0) {
                    return Err(bad("a Plant's density is from 0 to 1".into()));
                }
            }
            let of = |prefix: Option<&str>| -> f64 {
                def.plants
                    .iter()
                    .filter(|p| {
                        let own = p.kind.split_once(':').map(|(prefix, _)| prefix);
                        own.filter(|o| ["bank", "grove", "row"].contains(o)) == prefix
                    })
                    .map(|p| p.density)
                    .sum()
            };
            if [None, Some("bank"), Some("grove"), Some("row")]
                .into_iter()
                .any(|prefix| of(prefix) > 1.0)
            {
                return Err(bad("the Plants' densities add up to at most 1".into()));
            }
            let blades = def.blades;
            if !(0.0..=0.9).contains(&blades.chance) || !(0.0..=1.0).contains(&blades.flowers) {
                return Err(bad(
                    "the blades' chance is from 0 to 0.9 and their flowers from 0 to 1".into(),
                ));
            }
            // The ground cover (#273): known kinds, shares of 0 to 1, together at most 1.
            for plant in &def.cover {
                if !crate::planet::COVER_KINDS.contains(&plant.kind.as_str()) {
                    return Err(bad(format!(
                        "\"{}\" is not a ground cover kind ({})",
                        plant.kind,
                        crate::planet::COVER_KINDS.join(", ")
                    )));
                }
                if !within(plant.density, 0.0, 1.0) {
                    return Err(bad("a cover's density is from 0 to 1".into()));
                }
            }
            // The middle storey (#435): two shares of its candidates, together at most 1.
            if !within(def.young, 0.0, 1.0) || !within(def.bushes, 0.0, 1.0 - def.young) {
                return Err(bad(
                    "young and bushes are shares from 0 to 1 that add up to at most 1".into(),
                ));
            }
            if def.cover.iter().map(|p| p.density).sum::<f64>() > 1.0 {
                return Err(bad("the cover's densities add up to at most 1".into()));
            }
            let mut strata = vec![
                (voxels(def.surface_depth), material(&def.surface)?),
                (voxels(def.subsoil_depth), material(&def.subsoil)?),
            ];
            for band in &def.strata {
                strata.push((voxels(band.to), material(&band.material)?));
            }
            let bedrock = material(&def.bedrock)?;
            strata.push((STRATA_DEPTH, bedrock));

            // Each layer must end below the one above, in whole Voxels, and above the strata's end;
            // the bedrock is what is left, so the one before it ends before the end.
            let mut above = 0;
            for &(end, _) in &strata {
                if end <= above {
                    return Err(bad(
                        "depths must increase: surface < subsoil < each band < 48 m".into(),
                    ));
                }
                above = end;
            }
            if !within(def.vines, 0.0, 1.0) {
                return Err(bad("vines must be from 0 to 1".into()));
            }
            if !within(def.dead, 0.0, 2.0) {
                return Err(bad("dead must be from 0 to 2".into()));
            }
            let bands: Vec<(Material, Material)> = def
                .bands
                .iter()
                .map(|band| Ok((material(&band.hard)?, material(&band.soft)?)))
                .collect::<Result<_, LoadError>>()?;
            let turf = match &def.turf {
                None => None,
                Some(t) => {
                    if !def.shore
                        || !within(t.ragged, 0.0, 10.0)
                        || !within(t.from, t.ragged, 10.0)
                        || !within(t.depth, 0.05, def.surface_depth)
                    {
                        return Err(bad(
                            "turf is of a shore row, with ragged <= from <= 10 m and \
                             0.05 m <= depth <= surface_depth"
                                .into(),
                        ));
                    }
                    Some(Turf {
                        material: material(&t.material)?,
                        from: t.from * VOXELS_PER_METRE,
                        ragged: t.ragged * VOXELS_PER_METRE,
                        depth: f64::from(voxels(t.depth)),
                    })
                }
            };
            rows.push(Biome {
                name: def.name.clone(),
                family,
                temperature: temperature_byte(def.temperature),
                moisture: moisture_byte(def.moisture),
                variant,
                min_depth: units(def.min_depth),
                surface: strata[0].1,
                subsoil: strata[1].1,
                bedrock,
                bank: material(&def.bank)?,
                snowy: strata[0].1 == material("snow")?,
                strata,
                bands,
                roughness: def.roughness,
                sea_ice: def.sea_ice,
                reef_depth: voxels(def.reef_depth),
                formations: def.formations.clone(),
                plants: def.plants.clone(),
                giants: def.giants.clone(),
                blades: def.blades,
                cover: def.cover.clone(),
                young: def.young,
                vines: def.vines,
                bushes: def.bushes,
                shore: def.shore,
                turf,
                blend_order: 2 * rows.len() as u16,
                dead: def.dead,
                dead_lies: def.dead_lies,
                fire: def.fire,
            });
        }
        if let Some(sea) = rows.iter().position(|row| row.family == Family::Ocean) {
            for row in rows.iter_mut().filter(|row| row.shore) {
                row.blend_order = (2 * sea as u16).saturating_sub(1);
            }
        }
        let mut by_family: [Vec<u8>; 7] = Default::default();
        // A shore row is not among them: it is never chosen by its Climate point.
        for (id, row) in rows.iter().enumerate().filter(|(_, row)| !row.shore) {
            by_family[usize::from(row.family.number())].push(id as u8);
        }
        // Every family the generator makes must be able to choose a row.
        for family in Family::ALL {
            if by_family[usize::from(stand_in(family).number())].is_empty() {
                return Err(LoadError::NoRow(family));
            }
        }
        let hash = hash_rows(&defs, &rows);
        Ok(BiomeTable {
            rows,
            by_family,
            hash,
        })
    }

    /// The table the Planet ships with, parsed on first use.
    ///
    /// # Panics
    ///
    /// If `biomes.toml` is invalid, which a test rules out.
    pub fn built_in() -> &'static BiomeTable {
        static TABLE: OnceLock<BiomeTable> = OnceLock::new();
        TABLE.get_or_init(|| {
            Self::parse(BUILT_IN, MaterialTable::built_in()).expect("biomes.toml is valid")
        })
    }

    /// How many Biomes there are.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// The Biome with this id. Panics if the table has no such row: a map read from the cache has
    /// had its ids checked ([`BiomeTable::contains`]).
    pub fn get(&self, id: BiomeId) -> &Biome {
        &self.rows[usize::from(id.0)]
    }

    /// Whether `id` is a row.
    pub fn contains(&self, id: BiomeId) -> bool {
        usize::from(id.0) < self.rows.len()
    }

    /// Every id, in order.
    pub fn ids(&self) -> impl Iterator<Item = BiomeId> + use<> {
        (0..self.rows.len() as u8).map(BiomeId)
    }

    /// The id of the Biome called `name` (ignoring case), if there is one.
    pub fn find(&self, name: &str) -> Option<BiomeId> {
        self.rows
            .iter()
            .position(|r| r.name.eq_ignore_ascii_case(name))
            .map(|i| BiomeId(i as u8))
    }

    /// The Biome of a texel of Landform `family` at the Climate point (`temperature`, `moisture`:
    /// the bytes a texel stores), under `depth` elevation units of sea (0 or less on land): the row
    /// of the family nearest the point (the distance weighs a moisture byte at 0.3 of a temperature
    /// byte: [`MOISTURE_WEIGHT`]), and a tie goes to the first row. Land colder than 0 °C and
    /// [`SNOWLINE_METRES`] high takes the nearest snow row of its family, if it has one. A plateau takes the
    /// nearest plains row and a canyon the nearest valley row ([`stand_in`]). In the ocean the
    /// rows are those of the deepest class (`min_depth`) that `depth` reaches, so the shelf and the
    /// deep sea are told apart before the climate is.
    pub fn choose(&self, family: Family, depth: i32, temperature: u8, moisture: u8) -> BiomeId {
        let candidates = &self.by_family[usize::from(stand_in(family).number())];
        // The class of an ocean row: the greatest `min_depth` that is not below `depth`.
        let class = candidates
            .iter()
            .map(|&id| self.rows[usize::from(id)].min_depth)
            .filter(|&d| d <= depth.max(0))
            .max()
            .unwrap_or(0);
        let distance = |row: &Biome| {
            let dt = i32::from(temperature) - i32::from(row.temperature);
            let dm = i32::from(moisture) - i32::from(row.moisture);
            TEMPERATURE_WEIGHT * dt * dt + MOISTURE_WEIGHT * dm * dm
        };
        // Above the snowline only the snow rows are in the running, if the family has any.
        let above_the_snowline = stand_in(family) != Family::Ocean
            && temperature < temperature_byte(0.0)
            && depth <= -units(SNOWLINE_METRES)
            && candidates
                .iter()
                .any(|&id| self.rows[usize::from(id)].snowy);
        let mut best = (i32::MAX, candidates[0]);
        for &id in candidates {
            let row = &self.rows[usize::from(id)];
            if row.min_depth != class || (above_the_snowline && !row.snowy) {
                continue;
            }
            let d = distance(row);
            if d < best.0 {
                best = (d, id);
            }
        }
        BiomeId(best.1)
    }

    /// `chosen`, or the shore row where a texel of Landform `family` is a shore for it (#533):
    /// land beside the sea (`by_sea`), of a coast, a plain or a valley's mouth, `elevation` units
    /// above the sea and of slope `slope`, both low, that is warm and wet. So it takes over only
    /// shores, and a warm Planet keeps the beaches that are dry, steep or high.
    #[allow(clippy::too_many_arguments)]
    pub fn on_shore(
        &self,
        chosen: BiomeId,
        family: Family,
        elevation: i32,
        temperature: u8,
        moisture: u8,
        slope: f64,
        by_sea: bool,
    ) -> BiomeId {
        let shore = by_sea
            && matches!(family, Family::Coast | Family::Plains | Family::Valley)
            && (0..=units(SHORE_HEIGHT)).contains(&elevation)
            && temperature >= temperature_byte(SHORE_WARM)
            && moisture >= moisture_byte(SHORE_WET)
            && slope <= SHORE_SLOPE;
        match self.rows.iter().position(|row| row.shore) {
            Some(row) if shore => BiomeId(row as u8),
            _ => chosen,
        }
    }

    /// FNV-1a hash of everything that was parsed, in the order of the rows: what the world map's
    /// cache key and the test beside `GENERATOR_VERSION` hold. Materials count by id, as the
    /// output does, and so does the file's own numbers (not their formatting or comments).
    pub fn content_hash(&self) -> u64 {
        self.hash
    }
}

/// The hash of the parsed rows: the file's numbers as bits and the Materials as ids.
fn hash_rows(defs: &[RowDef], rows: &[Biome]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut push = |bytes: &[u8]| {
        for &b in bytes {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    push(&(rows.len() as u64).to_le_bytes());
    for (def, row) in defs.iter().zip(rows) {
        push(&(def.name.len() as u64).to_le_bytes());
        push(def.name.as_bytes());
        push(&[row.family.number(), row.temperature, row.moisture]);
        push(&def.temperature.to_bits().to_le_bytes());
        push(&def.moisture.to_bits().to_le_bytes());
        push(&def.variant);
        push(&def.min_depth.to_bits().to_le_bytes());
        push(&(row.strata.len() as u64).to_le_bytes());
        for &(end, material) in &row.strata {
            push(&end.to_le_bytes());
            push(&material.0.to_le_bytes());
        }
        push(&(row.bands.len() as u64).to_le_bytes());
        for &(hard, soft) in &row.bands {
            push(&hard.0.to_le_bytes());
            push(&soft.0.to_le_bytes());
        }
        push(&row.bank.0.to_le_bytes());
        push(&def.roughness.to_bits().to_le_bytes());
        push(&[u8::from(row.sea_ice)]);
        push(&def.reef_depth.to_bits().to_le_bytes());
        push(&def.blades.chance.to_bits().to_le_bytes());
        push(&def.blades.flowers.to_bits().to_le_bytes());
        push(&[u8::from(def.blades.dry)]);
        push(&def.young.to_bits().to_le_bytes());
        push(&def.bushes.to_bits().to_le_bytes());
        push(&def.vines.to_bits().to_le_bytes());
        push(&[u8::from(row.shore)]);
        push(&def.dead.to_bits().to_le_bytes());
        push(&[u8::from(def.dead_lies), u8::from(def.fire)]);
        if let (Some(t), Some(turf)) = (&def.turf, row.turf) {
            push(&turf.material.0.to_le_bytes());
            for n in [t.from, t.ragged, t.depth] {
                push(&n.to_bits().to_le_bytes());
            }
        }
        push(&(row.plants.len() as u64).to_le_bytes());
        push(&(row.giants.len() as u64).to_le_bytes());
        for p in row.plants.iter().chain(&row.giants) {
            push(&(p.kind.len() as u64).to_le_bytes());
            push(p.kind.as_bytes());
            for n in [p.density, p.cool, p.dry] {
                push(&n.to_bits().to_le_bytes());
            }
            push(&[u8::from(p.lead)]);
        }
        for list in [&row.formations, &row.cover] {
            push(&(list.len() as u64).to_le_bytes());
            for a in list {
                push(&(a.kind.len() as u64).to_le_bytes());
                push(a.kind.as_bytes());
                push(&a.density.to_bits().to_le_bytes());
            }
        }
    }
    hash
}

/// The Planet's table: [`BiomeTable::built_in`].
pub fn table() -> &'static BiomeTable {
    BiomeTable::built_in()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table's text with Unix line endings: a checkout on Windows may have CRLF, and the
    /// edits below match text that has a line break in it. The loader reads either (see
    /// `crlf_and_lf_are_the_same_table`).
    fn built_in_text() -> String {
        BUILT_IN.replace("\r\n", "\n")
    }

    fn parse(text: &str) -> Result<BiomeTable, LoadError> {
        BiomeTable::parse(text, MaterialTable::built_in())
    }

    #[test]
    fn the_table_has_27_rows_in_five_families() {
        let table = table();
        assert_eq!(table.len(), 27);
        let count = |family| {
            table
                .ids()
                .filter(|&id| table.get(id).family == family)
                .count()
        };
        assert_eq!(count(Family::Range), 5);
        assert_eq!(count(Family::Valley), 5);
        assert_eq!(count(Family::Plains), 7);
        assert_eq!(count(Family::Coast), 4);
        assert_eq!(count(Family::Ocean), 6);
        // Wave 2's families have no rows yet: a plateau and a canyon stand in for others.
        assert_eq!(count(Family::Plateau) + count(Family::Canyon), 0);
    }

    #[test]
    fn the_shore_row_is_only_on_low_gentle_warm_wet_land_beside_the_sea() {
        let table = table();
        let mangroves = table.find("Mangrove coast").expect("a row");
        let beach = table.find("Sandy beach").expect("a row");
        // By Climate it is never chosen, even at its own point.
        let row = table.get(mangroves);
        assert!(row.shore);
        // In a blend it stands where the beach does: after it, and before every row of the sea.
        assert!(table.get(beach).blend_order < row.blend_order);
        for id in table.ids() {
            let other = table.get(id);
            if other.family == Family::Ocean {
                assert!(row.blend_order < other.blend_order, "{}", other.name);
            }
        }
        assert_ne!(
            table.choose(Family::Coast, 0, row.temperature, row.moisture),
            mangroves
        );
        let at = |family, elevation, celsius, wet, slope, by_sea| {
            let (t, m) = (temperature_byte(celsius), moisture_byte(wet));
            table.on_shore(beach, family, elevation, t, m, slope, by_sea)
        };
        for family in [Family::Coast, Family::Plains, Family::Valley] {
            assert_eq!(at(family, 0, 24.0, 0.6, 0.02, true), mangroves);
            assert_eq!(at(family, units(4.0), 20.5, 0.41, 0.1, true), mangroves);
        }
        for family in [
            Family::Range,
            Family::Plateau,
            Family::Canyon,
            Family::Ocean,
        ] {
            assert_eq!(at(family, 0, 24.0, 0.6, 0.02, true), beach);
        }
        // Inland, high, below the sea, cool, dry or steep.
        assert_eq!(at(Family::Coast, 0, 24.0, 0.6, 0.02, false), beach);
        assert_eq!(at(Family::Coast, units(4.5), 24.0, 0.6, 0.02, true), beach);
        assert_eq!(at(Family::Coast, -1, 24.0, 0.6, 0.02, true), beach);
        assert_eq!(at(Family::Coast, 0, 17.0, 0.6, 0.02, true), beach);
        assert_eq!(at(Family::Coast, 0, 24.0, 0.3, 0.02, true), beach);
        assert_eq!(at(Family::Coast, 0, 24.0, 0.6, 0.15, true), beach);
    }

    #[test]
    fn every_material_of_every_row_is_in_the_materials_table() {
        let materials = MaterialTable::built_in();
        for id in table().ids() {
            let row = table().get(id);
            for material in row
                .strata
                .iter()
                .map(|&(_, m)| m)
                .chain(row.bands.iter().flat_map(|&(h, s)| [h, s]))
                .chain([row.surface, row.subsoil, row.bedrock, row.bank])
            {
                assert!(
                    materials.get(material).is_some(),
                    "{}: Material {material:?}",
                    row.name
                );
            }
            // The ground is as deep as the strata, and a Voxel is a whole one.
            assert_eq!(row.strata.last().unwrap().0, STRATA_DEPTH, "{}", row.name);
            assert!(
                row.strata.windows(2).all(|w| w[0].0 < w[1].0),
                "{}",
                row.name
            );
        }
    }

    #[test]
    fn every_family_has_a_biome_for_every_climate_point() {
        let table = table();
        for family in Family::ALL {
            let depths: &[i32] = if family == Family::Ocean {
                &[0, units(100.0), units(150.0), units(3000.0)]
            } else {
                &[0]
            };
            for &depth in depths {
                for t in (0..=255).step_by(5) {
                    for m in (0..=255).step_by(5) {
                        let id = table.choose(family, depth, t as u8, m as u8);
                        assert!(table.contains(id));
                        assert_eq!(table.get(id).family, stand_in(family));
                    }
                }
            }
        }
    }

    #[test]
    fn a_biome_is_the_row_of_its_family_nearest_the_point_and_the_sea_splits_at_150_m() {
        let table = table();
        // A point on a row's own Climate point chooses that row; a shore row is never chosen so.
        for id in table.ids().filter(|&id| !table.get(id).shore) {
            let row = table.get(id);
            let depth = if row.family == Family::Ocean {
                row.min_depth
            } else {
                0
            };
            assert_eq!(
                table.choose(row.family, depth, row.temperature, row.moisture),
                id
            );
        }
        let name = |id| table.get(id).name.as_str();
        let warm = temperature_byte(25.0);
        let wet = moisture_byte(0.5);
        assert_eq!(
            name(table.choose(Family::Ocean, units(149.0), warm, wet)),
            "Warm shelf"
        );
        assert_eq!(
            name(table.choose(Family::Ocean, units(150.0), warm, wet)),
            "Warm deep"
        );
        assert_eq!(
            name(table.choose(Family::Ocean, units(500.0), temperature_byte(-20.0), wet)),
            "Polar deep"
        );
        // A plateau takes the nearest plains Biome and a canyon the nearest valley Biome.
        let (t, m) = (temperature_byte(12.0), moisture_byte(0.45));
        assert_eq!(
            table.choose(Family::Plateau, 0, t, m),
            table.choose(Family::Plains, 0, t, m)
        );
        assert_eq!(
            table.choose(Family::Canyon, 0, t, m),
            table.choose(Family::Valley, 0, t, m)
        );
        assert_eq!(name(table.choose(Family::Plains, 0, t, m)), "Meadow");
    }

    #[test]
    fn moisture_weighs_its_whole_range_as_about_30_c_of_temperature() {
        // The weights make the span of the moisture bytes count as 255 * 0.3 = 76 temperature
        // bytes = 30 degrees (owner, #293's review).
        let span = 255.0 * (f64::from(MOISTURE_WEIGHT) / f64::from(TEMPERATURE_WEIGHT)).sqrt();
        let degrees = span * 100.0 / 255.0;
        assert!((29.0..=31.0).contains(&degrees), "{degrees}");
        let table = table();
        let name = |id| table.get(id).name.as_str();
        // Low land at -10 degrees and a moisture of 0.7: with a weight per byte that is equal
        // the nearest plains row was the Temperate forest, 19 degrees warmer (a wet point is not
        // a warm one); at 0.3 it is the Snowy plains, 8 degrees colder.
        let (t, m) = (temperature_byte(-10.0), moisture_byte(0.7));
        assert_eq!(name(table.choose(Family::Plains, 0, t, m)), "Snowy plains");
    }

    #[test]
    fn above_the_snowline_a_snow_biome_is_chosen_whatever_the_moisture() {
        let table = table();
        let name = |id| table.get(id).name.as_str();
        let high = -units(SNOWLINE_METRES);
        let below_zero = temperature_byte(-1.0);
        for m in (0..=255).step_by(5) {
            // A summit of the tropics (its temperature is below 0 at the snowline: the lapse
            // rate puts it there; the choice takes the byte it is given) and a cold range.
            for t in [temperature_byte(-25.0), temperature_byte(-10.0), below_zero] {
                let id = table.choose(Family::Range, high, t, m as u8);
                assert!(table.get(id).snowy, "{} at {t}, {m}", name(id));
                let id = table.choose(Family::Plains, high - units(500.0), t, m as u8);
                assert!(table.get(id).snowy, "{} at {t}, {m}", name(id));
            }
        }
        // Not above the line: warmer than 0 degrees, lower than the snowline, or in the sea.
        let alpine = table.choose(
            Family::Range,
            high,
            temperature_byte(2.0),
            moisture_byte(0.7),
        );
        assert_eq!(name(alpine), "Alpine highlands");
        let low_cold = table.choose(
            Family::Plains,
            -units(SNOWLINE_METRES - 1.0),
            temperature_byte(-2.0),
            moisture_byte(0.2),
        );
        assert_eq!(name(low_cold), "Cold steppe");
        // A family with no snow row (a valley, a coast) is chosen by distance as before.
        let valley = table.choose(
            Family::Valley,
            high,
            temperature_byte(-10.0),
            moisture_byte(0.5),
        );
        assert!(!table.get(valley).snowy);
        // The snow rows are the ones whose surface is snow.
        let snowy: Vec<_> = table
            .ids()
            .filter(|&id| table.get(id).snowy)
            .map(name)
            .collect();
        assert_eq!(snowy, ["Glacial peaks", "Snowy plains"]);
    }

    #[test]
    fn the_hash_follows_every_edit_of_the_table() {
        let base = parse(&built_in_text()).unwrap().content_hash();
        assert_eq!(base, table().content_hash());
        for (from, to) in [
            (
                "temperature = 12.0\nmoisture = 0.45",
                "temperature = 12.5\nmoisture = 0.45",
            ),
            ("surface = \"sand\"", "surface = \"red sand\""),
            (
                "{ to = 12.0, material = \"clay\" }",
                "{ to = 13.0, material = \"clay\" }",
            ),
            ("roughness = 0.65", "roughness = 0.66"),
            (
                "{ hard = \"limestone\", soft = \"clay\" }",
                "{ hard = \"sandstone\", soft = \"clay\" }",
            ),
            ("name = \"Meadow\"", "name = \"Meadows\""),
            (
                "chance = 0.6, flowers = 0.025",
                "chance = 0.5, flowers = 0.025",
            ),
            ("flowers = 0.025", "flowers = 0.03"),
            (
                "flowers = 0.025, dry = false",
                "flowers = 0.025, dry = true",
            ),
        ] {
            assert!(built_in_text().contains(from), "{from}");
            let edited = built_in_text().replacen(from, to, 1);
            assert_ne!(parse(&edited).unwrap().content_hash(), base, "{from}");
        }
    }

    #[test]
    fn a_row_lists_the_formation_kinds_it_allows_with_a_density_and_nothing_else() {
        let text = built_in_text();
        let with =
            |list: &str| text.replacen("formations = []", &format!("formations = {list}"), 1);
        // A known kind with a density scale loads, and is the row's allowance.
        let table = parse(&with("[{ kind = \"crystals\", density = 0.5 }]")).unwrap();
        // (The first row that lists none: Glacial peaks lists leaning cliffs, #302.)
        let row = table.get(table.find("Alpine highlands").unwrap());
        assert_eq!(row.formations.len(), 1);
        assert_eq!(row.formations[0].kind, crate::formation::CRYSTALS);
        assert_eq!(row.formations[0].density, 0.5);
        // It is part of the hash, so that an edit of it is a new generator version.
        assert_ne!(table.content_hash(), parse(&text).unwrap().content_hash());
        // An unknown kind, one listed twice and a density out of range do not.
        for bad in [
            "[{ kind = \"unicorns\", density = 0.5 }]",
            "[{ kind = \"tubes\", density = 0.5 }, { kind = \"tubes\", density = 0.2 }]",
            "[{ kind = \"tubes\", density = 1.5 }]",
            "[{ kind = \"tubes\", density = -0.1 }]",
        ] {
            assert!(parse(&with(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn crlf_and_lf_are_the_same_table() {
        let lf = built_in_text();
        let crlf = lf.replace('\n', "\r\n");
        assert_eq!(
            parse(&crlf).expect("CRLF loads").content_hash(),
            parse(&lf).unwrap().content_hash()
        );
    }

    #[test]
    fn a_missing_unknown_or_wrong_property_is_a_load_error() {
        // The whole file with a property taken out of a row, put in that is not one, or made wrong.
        let text = built_in_text();
        for edited in [
            text.replacen("bank = \"gravel\"\n", "", 1),
            text.replacen("roughness = 0.8\n", "roughness = 0.8\nshine = 1\n", 1),
            text.replacen("bank = \"gravel\"", "bank = \"granite dust\"", 1),
            text.replacen("family = \"range\"", "family = \"mountain\"", 1),
            text.replacen("moisture = 0.4\n", "moisture = 1.4\n", 1),
            text.replacen("subsoil_depth = 4.0", "subsoil_depth = 0.2", 1),
            text.replacen("name = \"Alpine highlands\"", "name = \"glacial PEAKS\"", 1),
            text.replacen("sea_ice = false", "sea_ice = true", 1),
            text.replacen("variant = []", "variant = [200, 100]", 1),
            text.replacen("min_depth = 0.0", "min_depth = 20.0", 1),
            text.replacen("bands = []\n", "", 1),
        ] {
            assert!(parse(&edited).is_err(), "{}", &edited[..400]);
        }
        // A family with no row would leave texels with no Biome.
        // Its shore row too, which only a coast may have.
        let no_coast: String = text
            .replace("shore = true\n", "")
            .replace("turf = {", "# {")
            .replace("family = \"coast\"", "family = \"plains\"");
        assert!(matches!(
            parse(&no_coast),
            Err(LoadError::NoRow(Family::Coast))
        ));
    }
}
