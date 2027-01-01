//! What kinds there are, what a Biome's names mean, and the layers of Plants.

use super::*;

/// Whether a Biome's `plants` may name it.
pub(crate) fn is_plant_kind(name: &str) -> bool {
    Kind::parse(name).is_some()
}

/// The names that a Biome's `plants` use. "copse" is oak in patches, and "riparian" is oak
/// only within [`BAND`] of water; either before a colon and another tree's name places
/// that tree so ("copse:birch"). "spire:", "bank:", "grove:" and "row:" go before a tree's name
/// too ([`Mode`]).
pub const KIND_NAMES: [&str; 24] = [
    "oak",
    "maple",
    "birch",
    "beech",
    "pine",
    "spruce",
    "fir",
    "larch",
    "willow",
    "poplar",
    "cherry",
    "swamp_cypress",
    "column_cypress",
    "acacia",
    "baobab",
    "jungle_tree",
    "small_jungle_tree",
    "palm",
    "mangrove",
    "redwood",
    "jungle_giant",
    "cactus",
    "copse",
    "riparian",
];

/// The names that a Biome's `cover` uses: "flowers" and "mushroom" are in drifts and patches of a
/// noise, with a few outside them.
pub const COVER_KINDS: [&str; 7] = [
    "grass",
    "dry_grass",
    "flowers",
    "fern",
    "bush",
    "shrub",
    "mushroom",
];

/// A Plant kind: what grows (see the module's text).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    // (0 to 3 were the old conifer, broadleaf, jungle and savanna trees.)
    Cactus = 4,
    // Ground cover (#273): a clump of each. (5 was the fallen logs and flat stumps.)
    Grass = 6,
    DryGrass,
    Flowers,
    Fern,
    /// A bush: leaves on solid twigs, as high as a person's chest.
    Bush,
    /// A shrub: a low bush, dry-leaved or needled.
    Shrub,
    Mushroom,
    // The species of #522 (`species`), in the order of its rows. They are last, so that the
    // others keep the number that the Plants' hash takes.
    Oak,
    Maple,
    Birch,
    Beech,
    Pine,
    Spruce,
    Fir,
    Larch,
    // The species of #524.
    Willow,
    Poplar,
    Cherry,
    SwampCypress,
    ColumnCypress,
    Acacia,
    Baobab,
    JungleTree,
    SmallJungleTree,
    Palm,
    // The Mangrove coast's tree (#533).
    Mangrove,
    // The giants (#528): their own layer.
    Redwood,
    JungleGiant,
    /// A piece of a fallen giant.
    FallenGiant,
}

/// Where a kind of a Biome's list is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Anywhere,
    /// A species' tree grown taller than its forest, singly and in small groups (#522): the
    /// spires over a broadleaf canopy.
    Spire,
    /// In patches (a noise of the place).
    Copse,
    /// Within [`BAND`] of water.
    Riparian,
    /// A share of the trees that grow within [`BAND`] of water are this one (#523).
    Bank,
    /// A share of the small groves, and their trees, are this one (#523).
    Grove,
    /// A share of the ground's cells have this one alone, as a pair or in a row (#523).
    Row,
    /// In the drifts of a noise of the place (flowers) or its patches (mushrooms), and a few
    /// outside them.
    Drift,
    Patch,
}

impl Kind {
    /// The kind and where of a name in a Biome's `plants`, if it is one of [`KIND_NAMES`].
    pub(crate) fn parse(name: &str) -> Option<(Kind, Mode)> {
        if let Some((mode, tree)) = name.split_once(':') {
            let mode = match mode {
                "copse" => Mode::Copse,
                "riparian" => Mode::Riparian,
                "spire" => Mode::Spire,
                "bank" => Mode::Bank,
                "grove" => Mode::Grove,
                "row" => Mode::Row,
                _ => return None,
            };
            let (kind, plain) = Kind::parse(tree)?;
            // Only a species has a height to raise.
            let grows = mode != Mode::Spire || kind.form().is_some();
            return (plain == Mode::Anywhere && grows && kind.leaf().is_some())
                .then_some((kind, mode));
        }
        Some(match name {
            "oak" => (Kind::Oak, Mode::Anywhere),
            "maple" => (Kind::Maple, Mode::Anywhere),
            "birch" => (Kind::Birch, Mode::Anywhere),
            "beech" => (Kind::Beech, Mode::Anywhere),
            "pine" => (Kind::Pine, Mode::Anywhere),
            "spruce" => (Kind::Spruce, Mode::Anywhere),
            "fir" => (Kind::Fir, Mode::Anywhere),
            "larch" => (Kind::Larch, Mode::Anywhere),
            "willow" => (Kind::Willow, Mode::Anywhere),
            "poplar" => (Kind::Poplar, Mode::Anywhere),
            "cherry" => (Kind::Cherry, Mode::Anywhere),
            "swamp_cypress" => (Kind::SwampCypress, Mode::Anywhere),
            "column_cypress" => (Kind::ColumnCypress, Mode::Anywhere),
            "acacia" => (Kind::Acacia, Mode::Anywhere),
            "baobab" => (Kind::Baobab, Mode::Anywhere),
            "jungle_tree" => (Kind::JungleTree, Mode::Anywhere),
            "small_jungle_tree" => (Kind::SmallJungleTree, Mode::Anywhere),
            "palm" => (Kind::Palm, Mode::Anywhere),
            "mangrove" => (Kind::Mangrove, Mode::Anywhere),
            "redwood" => (Kind::Redwood, Mode::Anywhere),
            "jungle_giant" => (Kind::JungleGiant, Mode::Anywhere),
            "cactus" => (Kind::Cactus, Mode::Anywhere),
            "copse" => (Kind::Oak, Mode::Copse),
            "riparian" => (Kind::Oak, Mode::Riparian),
            _ => return None,
        })
    }

    /// The kind and where of a name in a Biome's `cover`, if it is one of [`COVER_KINDS`].
    pub(crate) fn parse_cover(name: &str) -> Option<(Kind, Mode)> {
        Some(match name {
            "grass" => (Kind::Grass, Mode::Anywhere),
            "dry_grass" => (Kind::DryGrass, Mode::Anywhere),
            "flowers" => (Kind::Flowers, Mode::Drift),
            "fern" => (Kind::Fern, Mode::Anywhere),
            "bush" => (Kind::Bush, Mode::Anywhere),
            "shrub" => (Kind::Shrub, Mode::Anywhere),
            "mushroom" => (Kind::Mushroom, Mode::Patch),
            _ => return None,
        })
    }

    /// The layer of the kind: a tree or a cactus, or ground cover.
    pub(super) fn layer(self) -> Layer {
        match self {
            Kind::Redwood | Kind::JungleGiant | Kind::FallenGiant => Layer::Giants,
            Kind::Cactus => Layer::Trees,
            _ if self.form().is_some() => Layer::Trees,
            _ => Layer::Undergrowth,
        }
    }

    /// How many candidates a unit of the Biome's density is: a tree's crown covers some of the
    /// ground and trees overlap, so the chance of a candidate is the cover wanted times this, and
    /// tests measure that the cover is what the row says (`tests::the_canopy_is_...`).
    pub(super) fn pack(self) -> f64 {
        self.form().map_or(1.0, |form| form.pack)
    }

    /// The ground, in square metres, that the crown of a tree of the kind covers on average.
    pub(super) fn crown_area(self) -> f64 {
        self.form().map_or(0.0, |form| form.crown_area)
    }

    /// The steepest ground (the map's slope: a rise over a run) a Plant of the kind grows on.
    pub(super) fn max_slope(self) -> f64 {
        if let Some(form) = self.form() {
            return form.max_slope;
        }
        match self {
            Kind::Cactus => 0.25,
            Kind::FallenGiant => 0.4,
            Kind::Grass | Kind::DryGrass | Kind::Shrub => 0.6,
            Kind::Flowers | Kind::Mushroom => 0.45,
            Kind::Fern | Kind::Bush => 0.5,
            _ => 0.0,
        }
    }

    /// The two or three leaf Materials of a tree of the kind, for the per-tree shade (R5).
    pub(super) fn leaf_shades(self) -> &'static [Material] {
        if let Some(form) = self.form() {
            return form.shades;
        }
        match self {
            Kind::Bush => &[LEAVES, BRIGHT_LEAVES, DEEP_LEAVES],
            Kind::Shrub => &[CONIFER_NEEDLES, BLUE_NEEDLES],
            _ => &[],
        }
    }

    /// The Material of the kind's leaves, if it has any.
    pub(super) fn leaf(self) -> Option<Material> {
        if let Some(form) = self.form() {
            return form.shades.first().copied();
        }
        match self {
            Kind::Grass => Some(GRASS_TUFT),
            Kind::DryGrass => Some(DRY_GRASS_TUFT),
            Kind::Fern => Some(FERN),
            Kind::Bush => Some(LEAVES),
            Kind::Shrub => Some(CONIFER_NEEDLES),
            _ => None,
        }
    }
}

/// A layer of the Plants: each has its own lattice of candidates, reach and cache of sites. The
/// trees are the first; the ground cover (#273) the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::planet) enum Layer {
    /// Trees and cacti.
    Trees,
    /// Ground cover and undergrowth: clumps of grass, flowers, ferns, bushes and mushrooms.
    Undergrowth,
    /// The middle storey of a forest (#435, `middle`): young trees, and bushes round trunks.
    Middle,
    /// Redwoods, jungle giants and their fallen pieces (#528).
    Giants,
}

/// How far a layer's Plants reach from their anchors, in Voxels.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reach {
    pub(super) up: f64,
    pub(super) side: f64,
    pub(super) down: f64,
}

impl Layer {
    /// The candidates in each cube of sites.
    pub(super) fn slots(self) -> u64 {
        match self {
            Layer::Trees => SLOTS,
            Layer::Undergrowth => COVER_SLOTS,
            Layer::Middle => MIDDLE_SLOTS,
            Layer::Giants => GIANT_SLOTS,
        }
    }

    pub(super) fn reach(self) -> Reach {
        match self {
            Layer::Trees => Reach {
                up: UP_REACH,
                side: SIDE_REACH,
                down: DOWN_REACH,
            },
            Layer::Undergrowth => Reach {
                up: COVER_UP_REACH,
                side: COVER_SIDE_REACH,
                down: COVER_DOWN_REACH,
            },
            Layer::Middle => Reach {
                up: MIDDLE_UP_REACH,
                side: MIDDLE_SIDE_REACH,
                down: DOWN_REACH,
            },
            Layer::Giants => Reach {
                up: GIANT_UP_REACH,
                side: GIANT_SIDE_REACH,
                down: GIANT_DOWN_REACH,
            },
        }
    }

    /// What tells the layer's streams of randomness from the other's (none for the trees, whose
    /// streams are what they were).
    pub(super) fn salt(self) -> u64 {
        match self {
            Layer::Trees => 0,
            Layer::Undergrowth => UNDERGROWTH_SALT,
            Layer::Middle => MIDDLE_SALT,
            Layer::Giants => GIANT_SALT,
        }
    }

    /// Voxels along a cube of the layer's sites.
    pub(super) fn cell(self) -> i32 {
        match self {
            Layer::Trees | Layer::Middle | Layer::Undergrowth => SITE_CELL,
            Layer::Giants => GIANT_CELL,
        }
    }
}

/// What a Biome's row grows in the `layer`, as [`Kind::parse`] and [`Kind::parse_cover`] read it.
pub(super) fn layer_entries(
    layer: Layer,
    row: &crate::biomes::Biome,
) -> impl Iterator<Item = (Kind, Mode, f64)> + '_ {
    let trees: &[crate::biomes::Plant] = match layer {
        Layer::Trees => &row.plants,
        // The middle storey's row has two shares and no list (`middle`).
        Layer::Undergrowth | Layer::Middle => &[],
        Layer::Giants => &row.giants,
    };
    let cover: &[crate::biomes::Allowance] = match layer {
        Layer::Trees | Layer::Middle | Layer::Giants => &[],
        Layer::Undergrowth => &row.cover,
    };
    let trees = trees.iter().map(|p| (p.kind_and_mode(), p.density));
    let cover = cover.iter().map(|a| (a.cover_kind(), a.density));
    trees
        .chain(cover)
        .filter_map(|(read, density)| read.map(|(k, m)| (k, m, density)))
}

/// What a Biome's row grows as trees, as [`Kind::parse`] reads it.
pub(super) fn entries(row: &crate::biomes::Biome) -> impl Iterator<Item = (Kind, Mode, f64)> + '_ {
    layer_entries(Layer::Trees, row)
}

/// The kind of tree whose leaves a Biome's canopy gives a coarse ground Voxel, if its trees cover
/// more than half the ground: the kind that covers the most. The cover is read from the row
/// as the places' share of a crown's area over a cube's (`crown_area`), and a tree's crown covers
/// more than half the ground where the load, which is the cover that would be if crowns did not
/// overlap, is over `ln 2` (the share left bare of Poisson crowns is `e` to the minus load).
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn canopy_of(row: &crate::biomes::Biome) -> Option<Kind> {
    canopy_load(row)
        .filter(|&(_, load)| load >= std::f64::consts::LN_2)
        .map(|(kind, _)| kind)
}

/// The kind of tree that covers the most of a Biome, and the load of all its trees: `None` for a
/// Biome that grows none with leaves.
pub(super) fn canopy_load(row: &crate::biomes::Biome) -> Option<(Kind, f64)> {
    let cell = f64::from(SITE_CELL) / M;
    let load = |kind: Kind, density: f64| {
        density * kind.pack() * SLOTS as f64 * kind.crown_area() / (cell * cell)
    };
    let trees: Vec<(Kind, f64)> = entries(row)
        .filter(|(kind, mode, _)| *mode == Mode::Anywhere && kind.leaf().is_some())
        .map(|(kind, _, density)| (kind, load(kind, density)))
        .collect();
    let total: f64 = trees.iter().map(|t| t.1).sum();
    trees
        .iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|t| (t.0, total))
}

/// What the ground cover's streams of randomness and noises are salted with.
pub(super) const UNDERGROWTH_SALT: u64 = 0x6b9d_12e7_c05a_43f1;
/// The middle storey's (#435).
pub(super) const MIDDLE_SALT: u64 = 0x3e1c_90ad_5b72_6f19;
/// And the giants' (#528).
pub(super) const GIANT_SALT: u64 = 0x2b7e_1516_28ae_d2a6;
