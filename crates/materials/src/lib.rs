//! The Materials of the game, defined in one data file (`materials.toml`, decision in #15).
//!
//! `planet-gen`, `sim` and `render` all read the same [`MaterialTable`], so a Material is added by
//! adding a table to the file and nothing else. CPU-only: no GPU types live here, so the server
//! can link it. The renderer packs the table for the GPU itself.
//!
//! A Voxel stores only a [`Material`] id (`brick-store`); everything about what that Material
//! looks like or how it behaves is looked up here.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt;
use std::sync::OnceLock;

use brick_store::Material;
use serde::Deserialize;

/// The data file the game ships with, compiled in so that every binary has it.
const BUILT_IN: &str = include_str!("../materials.toml");

/// Which part of the palette a Material belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Natural,
    Building,
    Light,
}

/// How a Material flows once Fluids exist. Static in M1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FluidKind {
    None,
    Water,
    Sand,
    Lava,
}

/// One Material's properties, as written in the data file. Colours are linear RGB.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaterialDef {
    /// The id Voxels store. Stable: never renumbered or reused.
    pub id: u16,
    pub name: String,
    pub category: Category,
    /// Base albedo, each channel 0..=1.
    pub colour: [f32; 3],
    /// Edge, in Voxels, of the patches the variation changes over. Above zero.
    pub noise_scale: f32,
    /// Most the hue is turned either way per patch, in degrees: up to half a turn (180).
    pub hue_jitter: f32,
    /// Most the brightness is scaled either way per patch, as a fraction (0..=1).
    pub value_jitter: f32,
    /// 0 mirror-smooth to 1 fully diffuse.
    pub roughness: f32,
    /// 0 dielectric to 1 metal. Stored now; only M1b shades it.
    pub metalness: f32,
    /// Colour of the light given off, each channel 0..=1.
    pub emissive: [f32; 3],
    /// Multiplier on `emissive`; zero for a Material that gives off no light.
    pub emissive_intensity: f32,
    /// 0 opaque to 1 clear. Stored now; only M1b shades it.
    pub transparency: f32,
    /// 0 opaque to 1 clear: the share of direct light that passes through a Voxel of this
    /// Material, and the Material's diffuse transmission lobe (#402). Foliage uses it; glass and
    /// water are `transparency`'s own rows.
    pub transmission: f32,
    /// Index of refraction, at least 1. Stored now; only M1b shades it.
    pub ior: f32,
    /// How long it takes to dig: 0 (none) to 10 (slowest).
    pub hardness: f32,
    /// In kg/m³: the mass of Debris made of it.
    pub density: f32,
    pub fluid: FluidKind,
    /// Whether a character walks through a Voxel of it (#205): leaves, grass and flowers. It is
    /// drawn, diggable and casts shadows like any Material; only collision reads this, on the
    /// client and on the server.
    pub walk_through: bool,
}

/// The shape of the data file.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    material: Vec<MaterialDef>,
}

/// Why a data file could not be loaded.
#[derive(Debug)]
pub enum LoadError {
    /// Not valid TOML, or a table is missing a property, has an unknown one, or one of the wrong
    /// type or out of range for it (for instance an id above 65535).
    Malformed(toml::de::Error),
    /// Two Materials share an id.
    DuplicateId {
        id: u16,
        first: String,
        second: String,
    },
    /// Two Materials have names that differ at most in case.
    DuplicateName { first: String, second: String },
    /// A property is outside what it can be.
    OutOfRange {
        material: String,
        property: &'static str,
        allowed: &'static str,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed(e) => write!(f, "malformed material table: {e}"),
            Self::DuplicateId { id, first, second } => {
                write!(
                    f,
                    "materials \"{first}\" and \"{second}\" both have id {id}"
                )
            }
            Self::DuplicateName { first, second } => write!(
                f,
                "materials \"{first}\" and \"{second}\" have the same name, ignoring case"
            ),
            Self::OutOfRange {
                material,
                property,
                allowed,
            } => write!(f, "material \"{material}\": {property} must be {allowed}"),
        }
    }
}

impl Error for LoadError {}

/// Checks one Material's numbers; the first one wrong is the error. NaN and infinity are in no
/// range.
fn check(def: &MaterialDef) -> Result<(), LoadError> {
    let between = |v: f32, lo: f32, hi: f32| (lo..=hi).contains(&v);
    let unit = |v: f32| between(v, 0.0, 1.0);
    let at_least = |v: f32, lo: f32| between(v, lo, f32::MAX);
    let checks = [
        (
            !def.name.trim().is_empty(),
            "name",
            "at least one character",
        ),
        (
            def.colour.into_iter().all(unit),
            "colour",
            "three numbers from 0 to 1",
        ),
        (
            def.emissive.into_iter().all(unit),
            "emissive",
            "three numbers from 0 to 1",
        ),
        (
            at_least(def.noise_scale, f32::MIN_POSITIVE),
            "noise_scale",
            "above 0",
        ),
        (
            between(def.hue_jitter, 0.0, 180.0),
            "hue_jitter",
            "from 0 to 180",
        ),
        (unit(def.value_jitter), "value_jitter", "from 0 to 1"),
        (unit(def.roughness), "roughness", "from 0 to 1"),
        (unit(def.metalness), "metalness", "from 0 to 1"),
        (
            at_least(def.emissive_intensity, 0.0),
            "emissive_intensity",
            "at least 0",
        ),
        (unit(def.transparency), "transparency", "from 0 to 1"),
        (unit(def.transmission), "transmission", "from 0 to 1"),
        (
            def.colour[0].max(def.colour[1]).max(def.colour[2]) * (1.0 + def.transmission)
                + def.transmission
                <= 1.0,
            "transmission",
            "within the energy bound: max(colour) * (1 + transmission) + transmission <= 1",
        ),
        (at_least(def.ior, 1.0), "ior", "at least 1"),
        (between(def.hardness, 0.0, 10.0), "hardness", "from 0 to 10"),
        (at_least(def.density, 0.0), "density", "at least 0"),
    ];
    match checks.into_iter().find(|(ok, ..)| !ok) {
        Some((_, property, allowed)) => Err(LoadError::OutOfRange {
            material: def.name.clone(),
            property,
            allowed,
        }),
        None => Ok(()),
    }
}

/// Every Material, by id.
#[derive(Clone, Debug)]
pub struct MaterialTable {
    /// Ascending by id.
    defs: Vec<MaterialDef>,
}

impl MaterialTable {
    /// Reads a data file. Ids and names must be unique and every number in range.
    pub fn parse(text: &str) -> Result<Self, LoadError> {
        let File { material: mut defs } = toml::from_str(text).map_err(LoadError::Malformed)?;
        defs.sort_by_key(|d| d.id);
        // Lower-cased name to the name as written, so that "Rock" and "rock" collide.
        let mut names = BTreeMap::new();
        for (i, def) in defs.iter().enumerate() {
            if let Some(first) = i
                .checked_sub(1)
                .map(|p| &defs[p])
                .filter(|p| p.id == def.id)
            {
                return Err(LoadError::DuplicateId {
                    id: def.id,
                    first: first.name.clone(),
                    second: def.name.clone(),
                });
            }
            check(def)?;
            if let Some(first) = names.insert(def.name.to_lowercase(), def.name.as_str()) {
                return Err(LoadError::DuplicateName {
                    first: first.to_string(),
                    second: def.name.clone(),
                });
            }
        }
        Ok(Self { defs })
    }

    /// The table the game ships with, parsed on first use.
    ///
    /// # Panics
    ///
    /// If `materials.toml` is invalid, which a test rules out.
    pub fn built_in() -> &'static Self {
        static TABLE: OnceLock<MaterialTable> = OnceLock::new();
        TABLE.get_or_init(|| Self::parse(BUILT_IN).expect("materials.toml is valid"))
    }

    /// Look-dev only (#469): the built-in table with the proposed real-world albedos of research
    /// #466, colour only. Roughness, metalness, emission, transmission
    /// and every other property are the shipped table's, and `materials.toml` is not touched.
    /// Each row is checked (`check`) and must match a built-in Material's id and name.
    pub fn lookdev_real_albedos() -> Result<Self, LoadError> {
        const REAL_ALBEDOS: [(u16, &str, [f32; 3]); 79] = [
            (1, "rock", [0.22, 0.21, 0.19]),
            (2, "soil", [0.17, 0.12, 0.08]),
            (3, "grassy soil", [0.08, 0.17, 0.035]),
            (4, "clay", [0.29, 0.16, 0.1]),
            (5, "gravel", [0.25, 0.24, 0.22]),
            (6, "sand", [0.42, 0.36, 0.22]),
            (7, "sandstone", [0.38, 0.25, 0.14]),
            (8, "limestone", [0.45, 0.43, 0.37]),
            (9, "shale", [0.12, 0.12, 0.13]),
            (10, "granite", [0.27, 0.22, 0.2]),
            (11, "basalt", [0.08, 0.08, 0.085]),
            (12, "obsidian", [0.02, 0.02, 0.025]),
            (13, "deep rock", [0.12, 0.11, 0.115]),
            (14, "snow", [0.82, 0.84, 0.87]),
            (15, "ice", [0.55, 0.7, 0.8]),
            (16, "molten core", [0.05, 0.03, 0.025]),
            (17, "crystal", [0.3, 0.52, 0.85]),
            (18, "bark", [0.09, 0.06, 0.04]),
            (19, "wood", [0.32, 0.2, 0.1]),
            (20, "leaves", [0.05, 0.13, 0.03]),
            (21, "dry grass", [0.3, 0.23, 0.09]),
            (22, "moss", [0.04, 0.1, 0.025]),
            (23, "flowers", [0.55, 0.1, 0.2]),
            (24, "cactus", [0.05, 0.13, 0.05]),
            (25, "glowing mushroom", [0.15, 0.28, 0.3]),
            (26, "glowing moss", [0.04, 0.1, 0.03]),
            (27, "water", [0.016, 0.0648, 0.0953]),
            (28, "lava", [0.05, 0.03, 0.025]),
            (29, "red sand", [0.38, 0.17, 0.08]),
            (30, "coal", [0.04, 0.04, 0.045]),
            (31, "mud", [0.07, 0.05, 0.035]),
            (32, "peat", [0.045, 0.03, 0.02]),
            (33, "planks", [0.38, 0.25, 0.12]),
            (34, "dark planks", [0.1, 0.06, 0.035]),
            (35, "stone bricks", [0.25, 0.25, 0.26]),
            (36, "clay bricks", [0.27, 0.1, 0.065]),
            (37, "concrete", [0.36, 0.36, 0.35]),
            (38, "marble", [0.75, 0.73, 0.7]),
            (39, "iron", [0.53, 0.51, 0.49]),
            (40, "steel", [0.67, 0.64, 0.6]),
            (41, "copper", [0.93, 0.62, 0.52]),
            (42, "clear glass", [0.9, 0.95, 0.95]),
            (43, "blue glass", [0.3, 0.5, 0.9]),
            (44, "amber glass", [0.9, 0.6, 0.15]),
            (45, "roof tiles", [0.28, 0.1, 0.06]),
            (46, "white cloth", [0.7, 0.7, 0.66]),
            (47, "red cloth", [0.38, 0.03, 0.03]),
            (48, "rope", [0.3, 0.22, 0.12]),
            (49, "thatch", [0.28, 0.21, 0.1]),
            (50, "white light", [0.8, 0.8, 0.8]),
            (51, "warm light", [0.8, 0.6, 0.36]),
            (52, "red light", [0.8, 0.16, 0.12]),
            (53, "green light", [0.2, 0.8, 0.24]),
            (54, "blue light", [0.2, 0.36, 0.8]),
            (55, "purple light", [0.52, 0.2, 0.8]),
            (56, "crystal blue", [0.08, 0.2, 0.75]),
            (57, "crystal cyan", [0.05, 0.55, 0.65]),
            (58, "crystal green", [0.1, 0.6, 0.12]),
            (59, "crystal magenta", [0.65, 0.08, 0.55]),
            (60, "crystal red", [0.7, 0.06, 0.06]),
            (61, "crystal amber", [0.75, 0.38, 0.04]),
            (62, "crystal white", [0.85, 0.85, 0.9]),
            (63, "crystal violet", [0.35, 0.1, 0.75]),
            (64, "podzol", [0.11, 0.09, 0.07]),
            (65, "packed ice", [0.5, 0.62, 0.7]),
            (66, "reef", [0.4, 0.2, 0.17]),
            (67, "conifer needles", [0.03, 0.075, 0.03]),
            (68, "jungle leaves", [0.035, 0.1, 0.02]),
            (69, "savanna leaves", [0.12, 0.15, 0.04]),
            (70, "dry leaves", [0.19, 0.2, 0.04]),
            (71, "grass tuft", [0.07, 0.16, 0.03]),
            (72, "dry grass tuft", [0.3, 0.23, 0.09]),
            (73, "fern", [0.035, 0.12, 0.04]),
            (74, "yellow flowers", [0.65, 0.42, 0.03]),
            (75, "white flowers", [0.75, 0.75, 0.7]),
            (76, "blue flowers", [0.12, 0.15, 0.5]),
            (77, "mushroom stem", [0.55, 0.5, 0.4]),
            (78, "red cap", [0.4, 0.03, 0.025]),
            (79, "brown cap", [0.16, 0.09, 0.05]),
        ];
        let mut table = Self::built_in().clone();
        for (id, name, colour) in REAL_ALBEDOS {
            let def = table
                .defs
                .iter_mut()
                .find(|d| d.id == id && d.name == name)
                .ok_or_else(|| LoadError::OutOfRange {
                    material: name.to_string(),
                    property: "id and name",
                    allowed: "a built-in Material with this id and name",
                })?;
            def.colour = colour;
            check(def)?;
        }
        Ok(table)
    }

    /// The Material with this id, or `None` if the table does not define it.
    pub fn get(&self, material: Material) -> Option<&MaterialDef> {
        self.defs
            .binary_search_by_key(&material.0, |d| d.id)
            .ok()
            .map(|i| &self.defs[i])
    }

    /// The Material called `name`, if any.
    pub fn by_name(&self, name: &str) -> Option<&MaterialDef> {
        self.defs.iter().find(|d| d.name == name)
    }

    /// Whether a character walks through a Voxel of `material`: its [`MaterialDef::walk_through`],
    /// from a table of the built-in Materials made once, so that collision asks it per Voxel.
    /// A Material the table does not define is solid.
    pub fn walk_through(material: Material) -> bool {
        static WORDS: OnceLock<Vec<u64>> = OnceLock::new();
        let words = WORDS.get_or_init(|| {
            let mut words = vec![0u64; 1 << 10];
            for def in Self::built_in().defs().iter().filter(|d| d.walk_through) {
                words[usize::from(def.id) >> 6] |= 1 << (def.id & 63);
            }
            words
        });
        words[usize::from(material.0) >> 6] >> (material.0 & 63) & 1 == 1
    }

    /// Every Material, ascending by id.
    pub fn defs(&self) -> &[MaterialDef] {
        &self.defs
    }

    /// The Materials whose name contains `query`, ignoring case and any space round the query: the
    /// ones whose name starts with it first, then the rest, each group ascending by id. An empty
    /// query finds them all. This is the palette's search.
    pub fn search(&self, query: &str) -> Vec<&MaterialDef> {
        let query = query.trim().to_lowercase();
        let (mut found, rest): (Vec<_>, Vec<_>) = self
            .defs
            .iter()
            .filter(|d| d.name.to_lowercase().contains(&query))
            .partition(|d| d.name.to_lowercase().starts_with(&query));
        found.extend(rest);
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_finds_names_containing_the_query_whatever_the_case_those_starting_with_it_first() {
        let names = |query: &str| -> Vec<&str> {
            MaterialTable::built_in()
                .search(query)
                .iter()
                .map(|d| d.name.as_str())
                .collect()
        };
        let sand = names("SAND");
        assert_eq!(&sand[..2], ["sand", "sandstone"]);
        assert!(sand.contains(&"red sand"));
        assert!(sand.iter().position(|&n| n == "red sand") > Some(1));
        assert_eq!(names("bsid"), ["obsidian"]);
        assert!(names("zzz").is_empty());
    }

    /// A `[[material]]` table with every property, `extra` lines after them (to test overrides
    /// and unknown properties, which TOML rejects as duplicates or `deny_unknown_fields`).
    fn entry(id: u32, name: &str, extra: &str) -> String {
        format!(
            r#"[[material]]
id = {id}
name = "{name}"
category = "natural"
colour = [0.5, 0.5, 0.5]
noise_scale = 1.0
hue_jitter = 0.0
value_jitter = 0.1
roughness = 0.9
metalness = 0.0
emissive = [0.0, 0.0, 0.0]
emissive_intensity = 0.0
transparency = 0.0
transmission = 0.0
ior = 1.0
hardness = 6.0
density = 2700.0
fluid = "none"
walk_through = false
{extra}
"#
        )
    }

    /// `entry` with the line starting `property` replaced.
    fn with(property: &str, line: &str) -> String {
        entry(1, "rock", "")
            .lines()
            .map(|l| {
                if l.starts_with(&format!("{property} =")) {
                    line
                } else {
                    l
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn load_error(text: &str) -> String {
        MaterialTable::parse(text).unwrap_err().to_string()
    }

    /// Every id and name of the shipped table. Saved Planets and Edits store ids, so an id keeps
    /// its meaning for good: this list only ever grows. Materials added to the file need no entry.
    const IDS: [(u16, &str); 79] = [
        (1, "rock"),
        (2, "soil"),
        (3, "grassy soil"),
        (4, "clay"),
        (5, "gravel"),
        (6, "sand"),
        (7, "sandstone"),
        (8, "limestone"),
        (9, "shale"),
        (10, "granite"),
        (11, "basalt"),
        (12, "obsidian"),
        (13, "deep rock"),
        (14, "snow"),
        (15, "ice"),
        (16, "molten core"),
        (17, "crystal"),
        (18, "bark"),
        (19, "wood"),
        (20, "leaves"),
        (21, "dry grass"),
        (22, "moss"),
        (23, "flowers"),
        (24, "cactus"),
        (25, "glowing mushroom"),
        (26, "glowing moss"),
        (27, "water"),
        (28, "lava"),
        (29, "red sand"),
        (30, "coal"),
        (31, "mud"),
        (32, "peat"),
        (33, "planks"),
        (34, "dark planks"),
        (35, "stone bricks"),
        (36, "clay bricks"),
        (37, "concrete"),
        (38, "marble"),
        (39, "iron"),
        (40, "steel"),
        (41, "copper"),
        (42, "clear glass"),
        (43, "blue glass"),
        (44, "amber glass"),
        (45, "roof tiles"),
        (46, "white cloth"),
        (47, "red cloth"),
        (48, "rope"),
        (49, "thatch"),
        (50, "white light"),
        (51, "warm light"),
        (52, "red light"),
        (53, "green light"),
        (54, "blue light"),
        (55, "purple light"),
        (56, "crystal blue"),
        (57, "crystal cyan"),
        (58, "crystal green"),
        (59, "crystal magenta"),
        (60, "crystal red"),
        (61, "crystal amber"),
        (62, "crystal white"),
        (63, "crystal violet"),
        (64, "podzol"),
        (65, "packed ice"),
        (66, "reef"),
        (67, "conifer needles"),
        (68, "jungle leaves"),
        (69, "savanna leaves"),
        (70, "dry leaves"),
        (71, "grass tuft"),
        (72, "dry grass tuft"),
        (73, "fern"),
        (74, "yellow flowers"),
        (75, "white flowers"),
        (76, "blue flowers"),
        (77, "mushroom stem"),
        (78, "red cap"),
        (79, "brown cap"),
    ];

    #[test]
    fn leaves_and_flowers_are_walk_through_and_the_ground_and_wood_are_not() {
        let table = MaterialTable::built_in();
        let walk = |name: &str| table.by_name(name).unwrap().walk_through;
        for name in [
            "leaves",
            "conifer needles",
            "jungle leaves",
            "savanna leaves",
            "dry leaves",
            "flowers",
            "grass tuft",
            "dry grass tuft",
            "fern",
            "yellow flowers",
            "white flowers",
            "blue flowers",
            "mushroom stem",
            "red cap",
            "brown cap",
        ] {
            assert!(walk(name), "{name}");
        }
        // Wood, logs and cactus stay solid, and so does every Material that a Biome's ground is.
        for name in [
            "bark",
            "wood",
            "cactus",
            "rock",
            "soil",
            "grassy soil",
            "dry grass",
            "moss",
            "snow",
            "water",
            "crystal blue",
            "planks",
        ] {
            assert!(!walk(name), "{name}");
        }
    }

    #[test]
    fn the_fast_lookup_agrees_with_the_table_for_every_id() {
        let table = MaterialTable::built_in();
        for id in 0..=u16::MAX {
            let want = table.get(Material(id)).is_some_and(|d| d.walk_through);
            assert_eq!(MaterialTable::walk_through(Material(id)), want, "id {id}");
        }
    }

    #[test]
    fn a_material_without_walk_through_is_a_malformed_error() {
        let text = entry(1, "rock", "").replace("walk_through = false\n", "");
        assert!(load_error(&text).contains("walk_through"));
    }

    #[test]
    fn foliage_transmits_and_every_other_material_is_opaque() {
        let table = MaterialTable::built_in();
        // Every foliage and ground-cover Material of `trees.rs`'s LEAF_MATERIALS and
        // COVER_MATERIALS, and no other Material, transmits.
        let foliage = [
            "leaves",
            "conifer needles",
            "jungle leaves",
            "savanna leaves",
            "dry leaves",
            "flowers",
            "grass tuft",
            "dry grass tuft",
            "fern",
            "yellow flowers",
            "white flowers",
            "blue flowers",
            "mushroom stem",
            "red cap",
            "brown cap",
        ];
        for def in table.defs() {
            let should = foliage.contains(&def.name.as_str());
            if should {
                assert!(
                    def.transmission > 0.0 && def.transmission <= 0.30,
                    "{}: transmission {}",
                    def.name,
                    def.transmission
                );
            } else {
                assert_eq!(def.transmission, 0.0, "{}", def.name);
            }
        }
        for name in foliage {
            assert!(table.by_name(name).is_some(), "{name} is in the table");
        }
        // The largest transmission bounds the shadow-ray depth cap's error (ADR 0005).
        let most = table
            .defs()
            .iter()
            .map(|d| d.transmission)
            .fold(0.0f32, f32::max);
        assert!(most <= 0.30, "{most}");
        // Every Material conserves energy: reflection rho, back glow rho*T, shadow pass-through T.
        for def in table.defs() {
            let rho = def.colour[0].max(def.colour[1]).max(def.colour[2]);
            let energy = rho * (1.0 + def.transmission) + def.transmission;
            assert!(energy <= 1.0, "{}: energy {energy}", def.name);
        }
    }

    #[test]
    fn a_material_over_the_energy_bound_is_an_error() {
        let text = entry(1, "bright", "")
            .replace("colour = [0.5, 0.5, 0.5]", "colour = [0.9, 0.9, 0.9]")
            .replace("transmission = 0.0", "transmission = 0.2");
        let message = load_error(&text);
        assert!(
            message.contains("energy bound"),
            "expected an energy-bound error, got: {message}"
        );
    }

    #[test]
    fn a_material_without_transmission_is_a_malformed_error() {
        let text = entry(1, "rock", "").replace("transmission = 0.0\n", "");
        assert!(load_error(&text).contains("transmission"));
    }

    #[test]
    fn a_transmission_out_of_range_is_an_error() {
        let message = load_error(&with("transmission", "transmission = 1.5"));
        assert!(
            message.contains("transmission must be from 0 to 1"),
            "{message}"
        );
    }

    #[test]
    fn the_shipped_table_loads() {
        assert_eq!(MaterialTable::built_in().defs().len(), IDS.len());
    }

    #[test]
    fn every_id_keeps_its_meaning() {
        let table = MaterialTable::built_in();
        for (id, name) in IDS {
            let def = table.get(Material(id)).unwrap_or_else(|| panic!("id {id}"));
            assert_eq!(def.name, name, "id {id}");
        }
    }

    #[test]
    fn the_table_has_the_decided_mix_of_materials() {
        let count = |category| {
            MaterialTable::built_in()
                .defs()
                .iter()
                .filter(|d| d.category == category)
                .count()
        };
        // 32 of the decided mix, the eight crystal hues of #204 and the Materials that the terrain's
        // Biomes add (#294: podzol, packed ice and reef; "a Material as a Biome needs it"), the leaves of
        // the trees (#205) and the nine of the ground cover (#273).
        assert!((28..=60).contains(&count(Category::Natural)));
        assert!((14..=18).contains(&count(Category::Building)));
        assert!((5..=7).contains(&count(Category::Light)));
    }

    #[test]
    fn water_sand_and_lava_are_placeable_fluids() {
        let table = MaterialTable::built_in();
        for (name, kind) in [
            ("water", FluidKind::Water),
            ("sand", FluidKind::Sand),
            ("lava", FluidKind::Lava),
        ] {
            assert_eq!(table.by_name(name).unwrap().fluid, kind, "{name}");
        }
        assert_eq!(table.by_name("rock").unwrap().fluid, FluidKind::None);
    }

    #[test]
    fn light_sources_crystal_and_the_molten_core_emit_and_rock_does_not() {
        let table = MaterialTable::built_in();
        for def in table.defs() {
            let emits = def.emissive_intensity > 0.0;
            let should = def.category == Category::Light
                || ["crystal", "molten core", "lava"].contains(&def.name.as_str());
            assert!(!should || emits, "{} should emit", def.name);
        }
        assert_eq!(table.by_name("rock").unwrap().emissive_intensity, 0.0);
    }

    #[test]
    fn the_eight_crystal_hues_are_opaque_emissive_natural_and_follow_the_decided_materials() {
        let table = MaterialTable::built_in();
        let hues = [
            "crystal blue",
            "crystal cyan",
            "crystal green",
            "crystal magenta",
            "crystal red",
            "crystal amber",
            "crystal white",
            "crystal violet",
        ];
        for (n, name) in hues.into_iter().enumerate() {
            let def = table.by_name(name).unwrap_or_else(|| panic!("no {name}"));
            // Ids are stored in saved Planets: these are the ones the generator places.
            assert_eq!(usize::from(def.id), 56 + n, "{name}");
            assert_eq!(def.category, Category::Natural, "{name}");
            assert!(def.emissive_intensity > 0.0, "{name} gives off light");
            // One-layer glass is M1b-2: until then a crystal is opaque.
            assert_eq!(def.transparency, 0.0, "{name}");
        }
    }

    #[test]
    fn glass_is_transparent_with_a_refractive_index() {
        let glass = MaterialTable::built_in().by_name("clear glass").unwrap();
        assert!(glass.transparency > 0.9 && glass.ior > 1.4);
    }

    #[test]
    fn an_id_the_table_does_not_define_is_none() {
        assert!(MaterialTable::built_in().get(Material(0)).is_none());
        assert!(MaterialTable::built_in().get(Material(60_000)).is_none());
    }

    #[test]
    fn materials_are_found_by_id_whatever_order_the_file_lists_them() {
        let text = format!("{}{}", entry(9, "nine", ""), entry(3, "three", ""));
        let table = MaterialTable::parse(&text).unwrap();
        assert_eq!(table.get(Material(3)).unwrap().name, "three");
        assert_eq!(table.get(Material(9)).unwrap().name, "nine");
        assert_eq!(table.defs()[0].id, 3);
    }

    #[test]
    fn a_new_material_in_the_file_needs_no_code() {
        let text = format!("{}{}", entry(1, "rock", ""), entry(500, "moonstone", ""));
        let table = MaterialTable::parse(&text).unwrap();
        assert_eq!(table.get(Material(500)).unwrap().name, "moonstone");
    }

    #[test]
    fn text_that_is_not_toml_is_a_malformed_error() {
        let message = load_error("[[material]\nid = ");
        assert!(message.starts_with("malformed material table"), "{message}");
    }

    #[test]
    fn a_missing_property_is_a_malformed_error_naming_it() {
        let text = entry(1, "rock", "").replace("ior = 1.0\n", "");
        let message = load_error(&text);
        assert!(message.starts_with("malformed material table"), "{message}");
        assert!(message.contains("ior"), "{message}");
    }

    #[test]
    fn an_unknown_property_is_a_malformed_error_naming_it() {
        let message = load_error(&entry(1, "rock", "shininess = 3.0"));
        assert!(message.contains("shininess"), "{message}");
    }

    #[test]
    fn an_id_that_does_not_fit_in_16_bits_is_a_malformed_error() {
        let message = load_error(&entry(70_000, "huge", ""));
        assert!(message.starts_with("malformed material table"), "{message}");
    }

    #[test]
    fn an_unknown_fluid_or_category_is_a_malformed_error() {
        assert!(load_error(&with("fluid", "fluid = \"steam\"")).contains("steam"));
        assert!(load_error(&with("category", "category = \"magic\"")).contains("magic"));
    }

    #[test]
    fn a_file_with_no_materials_is_a_malformed_error() {
        assert!(load_error("").starts_with("malformed material table"));
    }

    #[test]
    fn a_duplicate_id_is_an_error_naming_both_materials() {
        let text = format!("{}{}", entry(4, "clay", ""), entry(4, "mud", ""));
        assert_eq!(
            load_error(&text),
            "materials \"clay\" and \"mud\" both have id 4"
        );
    }

    #[test]
    fn a_duplicate_name_is_an_error() {
        let text = format!("{}{}", entry(1, "rock", ""), entry(2, "rock", ""));
        assert_eq!(
            load_error(&text),
            "materials \"rock\" and \"rock\" have the same name, ignoring case"
        );
    }

    #[test]
    fn names_that_differ_only_in_case_are_a_duplicate() {
        let text = format!("{}{}", entry(1, "Rock", ""), entry(2, "rock", ""));
        assert_eq!(
            load_error(&text),
            "materials \"Rock\" and \"rock\" have the same name, ignoring case"
        );
    }

    #[test]
    fn an_empty_name_is_an_error() {
        for name in ["", "  "] {
            assert_eq!(
                load_error(&entry(1, name, "")),
                format!("material \"{name}\": name must be at least one character")
            );
        }
    }

    #[test]
    fn a_hue_jitter_above_half_a_turn_is_an_error() {
        let message = load_error(&with("hue_jitter", "hue_jitter = 180.5"));
        assert!(
            message.contains("hue_jitter must be from 0 to 180"),
            "{message}"
        );
        // Half a turn itself is the most there can be.
        assert!(MaterialTable::parse(&with("hue_jitter", "hue_jitter = 180.0")).is_ok());
    }

    #[test]
    fn a_number_out_of_range_is_an_error_naming_the_material_and_property() {
        for (line, property) in [
            ("colour = [1.5, 0.5, 0.5]", "colour"),
            ("emissive = [0.0, -0.1, 0.0]", "emissive"),
            ("noise_scale = 0.0", "noise_scale"),
            ("value_jitter = 2.0", "value_jitter"),
            ("roughness = -0.5", "roughness"),
            ("metalness = 1.5", "metalness"),
            ("transparency = 3.0", "transparency"),
            ("transmission = 3.0", "transmission"),
            ("ior = 0.5", "ior"),
            ("hardness = 11.0", "hardness"),
            ("density = -1.0", "density"),
            ("emissive_intensity = nan", "emissive_intensity"),
            ("noise_scale = inf", "noise_scale"),
        ] {
            let name = line.split(' ').next().unwrap();
            let message = load_error(&with(name, line));
            assert!(
                message.starts_with("material \"rock\":") && message.contains(property),
                "{line}: {message}"
            );
        }
    }

    #[test]
    fn the_lookdev_real_albedo_table_changes_colour_only_and_keeps_every_id_and_name() {
        let real = MaterialTable::lookdev_real_albedos().unwrap();
        let base = MaterialTable::built_in();
        assert_eq!(real.defs().len(), base.defs().len());
        let mut changed = 0;
        for (a, b) in real.defs().iter().zip(base.defs()) {
            assert_eq!((a.id, a.name.as_str()), (b.id, b.name.as_str()));
            // Nothing but colour moves: roughness, metalness, emission and transmission stay.
            assert_eq!(a.category, b.category);
            assert_eq!(a.noise_scale, b.noise_scale);
            assert_eq!(a.hue_jitter, b.hue_jitter);
            assert_eq!(a.value_jitter, b.value_jitter);
            assert_eq!(a.roughness, b.roughness);
            assert_eq!(a.metalness, b.metalness);
            assert_eq!(a.emissive, b.emissive);
            assert_eq!(a.emissive_intensity, b.emissive_intensity);
            assert_eq!(a.transparency, b.transparency);
            assert_eq!(a.transmission, b.transmission);
            assert_eq!(a.ior, b.ior);
            assert_eq!(a.hardness, b.hardness);
            assert_eq!(a.density, b.density);
            assert_eq!(a.fluid, b.fluid);
            assert_eq!(a.walk_through, b.walk_through);
            check(a).unwrap();
            if a.colour != b.colour {
                changed += 1;
            }
        }
        assert!(changed > 50, "{changed}");
        let rock = real.by_name("rock").unwrap();
        assert_eq!(rock.colour, [0.22, 0.21, 0.19]);
        assert_eq!(real.by_name("snow").unwrap().colour, [0.82, 0.84, 0.87]);
        // The shipped table itself is untouched.
        assert_ne!(
            MaterialTable::built_in().by_name("rock").unwrap().colour,
            rock.colour
        );
    }
}
