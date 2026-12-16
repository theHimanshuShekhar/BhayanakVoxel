//! Plants that stand on the ground: trees, cacti, and fallen logs and stumps (#205, M1b-1). Each
//! Biome's row of `biomes.toml` lists the Plant kinds it grows and how densely (`plants`); the
//! Planet grows each Plant from the seed alone, so every brick, at any level, and the server agree
//! on it (ADR 0002, ADR 0003). A Plant's Voxels are ordinary Voxels: the Planet does not remember
//! which belong to which Plant, and a cut crown floats until Debris exists.
//!
//! **Growers.** A Plant kind has a parametric grower, seeded per Plant by a [`Dice`] of the cube
//! of sites it is in, so every tree differs and nothing is authored: a trunk of tapering capsules
//! that leans, branches that are capsules, and crowns of leaf clumps (an ellipsoid or a cone),
//! with a **broken leafy shell** 2 to 4 Voxels deep at the fine levels (a Voxel at depth `d` in
//! the shell is there with the chance `d` over the shell's depth, by a hash of the Voxel).
//! **Crown gaps (#403):** the leafy kinds (broadleaf, jungle, savanna) grow a bending, tapering
//! trunk of bark, forking at staggered heights up its upper part into several curved limbs at
//! uneven headings. Each limb forks into thinner curved branches and twigs toward the top and
//! the outside, all the same bark, tapering to a Voxel or two at the tips. Leaf clusters hang at
//! the ends and along the limbs; at the levels whose Voxels are up to 0.8 m wide each cluster is
//! carved on a jittered 1.2 m cell lattice into bush-scale clumps (about 0.8 to 1.2 m across with
//! the air between them), so a big tree reads as a mass of bushes with the sky and sun through
//! the gaps and the wood showing through, and its silhouette is wider and irregular. Coarser
//! levels show the leaf clusters themselves along the branches, with the gaps between them. A
//! conifer keeps its stacked cones, with shorter ragged tiers (offset and rim-notched) and air
//! between them. The trees are denser than before (`Kind::pack`). Wood (trunks, branches, logs,
//! cactus) is first in a tree's list, so it wins over leaves. A [`Kind`] is each grower: a
//! conifer (stacked cones), a broadleaf (a trunk, branches to leaf clusters), a jungle tree
//! (buttress roots, a wide flatter crown), a flat-topped savanna tree, a cactus, and a fallen log
//! or a stump.
//!
//! **Where the Plants are** is a lattice of cubes of [`SITE_CELL`] Voxels, as the crystal
//! clusters' (`crystals`): [`SLOTS`] candidates a cube, each a point of the cube whose direction
//! from the centre is where it grows; it is kept only if the ground there, which is made from the
//! world map alone (the Relief with its detail, the Biome's column, the river's water), has its
//! anchor in the same cube, so each Plant is made in exactly one cube whatever brick asks. The
//! chance is weighed by how long the ray through the candidate is inside the cube, so the density
//! on the ground does not depend on how the cubes lie against the way up. A candidate's Biome
//! (the column's, as the ground's Material is) says which of its entries it can be: the chances
//! of the entries are laid end to end under one draw, so a Biome that lists a conifer at 0.6 and
//! fallen logs at 0.08 has a tree in 60% of its candidates and a log in 8%. The anchor is the
//! ground's height at level 0, whatever the level of the brick asks, and the Plant is a function of
//! it: a coarse brick sees the same trees as a fine one.
//!
//! **Where they are not:** under water, below [`LAND_MIN`], on slopes steeper than the kind's, on
//! bare rock that steep ground shows, and in Biomes whose row lists none. A dry Biome lists
//! "riparian" broadleaf trees, which are placed only within [`BAND`] of a river or a lake.
//! "Copse" broadleaf trees are placed in patches of a low-frequency noise (Meadows have a few
//! lone trees and copses).
//!
//! **A Plant only fills air**, as a crystal cluster does: the ground, the water and the caves are
//! what the terrain says, so every shortcut that proves a brick solid stays true and the ones
//! that prove it air know the reach ([`Planet::tree_reach`], [`UP_REACH`]).
//!
//! **Levels (ADR 0002, ADR 0012).** A Voxel of level `L` is sampled at its middle, `size` Voxels
//! of level 0 across. A part of a Plant (a trunk, a branch, a clump) is there while it is at least
//! 1/8 of the Voxel wide, and is then at least half a Voxel in radius (so a line never shows
//! thinner than a Voxel and is never more than 8 times its width), as a river's line is
//! (#266). Beyond [`MAX_LEVEL`] the Plants' shapes are gone and a coarse ground Voxel takes the
//! canopy Material wherever the Biome's canopy covers more than half the ground
//! ([`Planet::canopy_tint`]), so a forest reads as forest from orbit. The shell's breaks are for
//! the levels whose Voxels are no wider than 2; the clumps and notches are at every level.
//!
//! **Snow.** A leaf Voxel of a tree whose ground is snow, with open sky over it, is snow: the cap
//! of a conifer. Open sky is nothing of its own tree above it and no neighbour's crown above it
//! either (a leaf under another tree's crown stays a leaf), so the rule reads the other trees
//! that reach the Voxel ([`covered_by_other`]).
//!
//! **Ground cover and undergrowth (#273)** is a second layer of the same machinery (`Layer`): clumps of
//! grass tufts, dry grass, flowers, ferns, bushes, shrubs and mushrooms (`cover.rs`, which has the
//! growers and the text of the layer), from each Biome's `cover` list, on a lattice of the same
//! cubes with more candidates ([`COVER_SLOTS`]) and its own cache of sites. A clump is a `Tree` of
//! small parts of its own, and fills only the air that no tree has.
//!
//! The floats are `+ - * /`, `sqrt` and comparisons only (ADR 0003).

use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use brick_store::{Material, VOXELS_PER_METRE, VoxelMask};

use super::crystals::{dot, minus, plus, unit};
use super::*;
use crate::caves::Dice;
use crate::detail::Detail;
use crate::rivers::Near;

mod cover;

/// Metres to Voxels.
const M: f64 = VOXELS_PER_METRE;

/// The Materials of the Plants: ids 18, 19, 20, 24 and 67 to 70 of `materials.toml` (a test checks
/// them against it), and snow, which is [`SNOW`].
pub const BARK: Material = Material(18);
pub const WOOD: Material = Material(19);
pub const LEAVES: Material = Material(20);
pub const CACTUS: Material = Material(24);
pub const CONIFER_NEEDLES: Material = Material(67);
pub const JUNGLE_LEAVES: Material = Material(68);
pub const SAVANNA_LEAVES: Material = Material(69);
pub const DRY_LEAVES: Material = Material(70);
/// The Materials of the ground cover (#273): ids 71 to 79 of `materials.toml`, and the flowers (23).
pub const GRASS_TUFT: Material = Material(71);
pub const DRY_GRASS_TUFT: Material = Material(72);
pub const FERN: Material = Material(73);
pub const PINK_FLOWERS: Material = Material(23);
pub const YELLOW_FLOWERS: Material = Material(74);
pub const WHITE_FLOWERS: Material = Material(75);
pub const BLUE_FLOWERS: Material = Material(76);
pub const MUSHROOM_STEM: Material = Material(77);
pub const RED_CAP: Material = Material(78);
pub const BROWN_CAP: Material = Material(79);

/// Every Material that only ground cover is made of: what a Voxel of the cover can be besides the
/// leaves and twigs of the bushes (the tests read the cover through it).
pub const COVER_MATERIALS: [Material; 10] = [
    GRASS_TUFT,
    DRY_GRASS_TUFT,
    FERN,
    PINK_FLOWERS,
    YELLOW_FLOWERS,
    WHITE_FLOWERS,
    BLUE_FLOWERS,
    MUSHROOM_STEM,
    RED_CAP,
    BROWN_CAP,
];

/// Every Material that is a leaf of a Plant: the walk-through ones that a tree is made of.
pub const LEAF_MATERIALS: [Material; 5] = [
    LEAVES,
    CONIFER_NEEDLES,
    JUNGLE_LEAVES,
    SAVANNA_LEAVES,
    DRY_LEAVES,
];

/// The coarsest mip level that has Plants' shapes: 12.8 m Voxels. The owner's decision of
/// 2026-12-11 is to keep far trees: a forest reads as trees on a distant hill and a single tree
/// does not vanish at a level's border, so the shapes go to the last level where a tree is about
/// a Voxel across (a tree of 12 to 20 m is one to one and a half Voxels across at level 8 and
/// under a Voxel at level 9, and a part of it shows down to 1/8 of a Voxel, 1.6 m). Level 9 has
/// them for 6 times the cost a brick and a catch-up that is 85% longer; both are in
/// `docs/perf/resource-audit.md`, "The Plants (#205)". Above this the canopy is a tint
/// ([`Planet::canopy_tint`]).
pub const MAX_LEVEL: usize = 8;

/// The middle one of three radii: a blob is as wide as that, so that a flat crown (the savanna's
/// umbrella, 19 m across and 2 m thick) shows at the coarse levels as the disk that it is and does
/// not go from the levels where it is thinner than 1/8 of a Voxel (a tree must not vanish).
fn middle(r: [f64; 3]) -> f64 {
    r[0].min(r[1]).max(r[0].max(r[1]).min(r[2]))
}

/// Voxels along a cube of the lattice of sites: 6.4 m.
pub const SITE_CELL: i32 = voxels(6.4);
/// Candidates in each cube: with [`SITE_CELL`] about one to every 20 m squared of ground.
pub const SLOTS: u64 = 2;

/// How far above its anchor a Voxel of a Plant of level 0 can be, in Voxels: 42 m.
pub const UP_REACH: f64 = 42.0 * M;
/// How far to the side of the way up through its anchor: 12.5 m.
pub const SIDE_REACH: f64 = 12.5 * M;
/// How far below its anchor: the roots' embedding, 30 cm, and the foot of a trunk or a buttress,
/// up to a metre across.
pub const DOWN_REACH: f64 = 1.5 * M;

/// How far above its anchor a Voxel of a clump of ground cover can be: a bush's top and the rise of
/// the ground under the clump's far side (at most half a metre, see `cover::Builder::spread`),
/// 2.8 m.
pub const COVER_UP_REACH: f64 = 2.8 * M;
/// How far to the side of the way up through a clump's anchor: its scatter and the width of the
/// biggest part, 3 m.
pub const COVER_SIDE_REACH: f64 = 3.0 * M;
/// How far below it: the embedding of a tuft's base and the fall of the ground under the clump,
/// 90 cm.
pub const COVER_DOWN_REACH: f64 = 0.9 * M;
/// The coarsest mip level with ground cover's shapes: level 2, 20 cm Voxels (a tuft is a few
/// Voxels there). Above it the ground is what it is: the cover is the near ground's detail, and a
/// coarse brick over it would only be a brick of air kept for a hand's height of grass.
pub const COVER_MAX_LEVEL: usize = 2;
/// Candidates in each cube for the ground cover: about one to every 5 m squared of ground.
pub const COVER_SLOTS: u64 = 8;
/// The share of the ground cover's candidates that a machine keeps, from the floor (the low-end
/// reference, 4 threads and under) to the ceiling (12 threads and over): see
/// [`Planet::cover_density_for`].
pub const COVER_DENSITY: (f64, f64) = (0.35, 1.0);

/// The least height of ground that has a Plant above the sea, in Voxels: 2 m.
const LAND_MIN: f64 = 2.0 * M;
/// How far from a river's or a lake's water the band of riparian trees reaches: 40 m.
pub const BAND: f64 = 40.0;
/// How far into the shell a leaf clump's breaks go, in Voxels: from 2 to 4.
const SHELL: (f64, f64) = (2.0, 4.0);
/// The Voxel size, in Voxels, up to which the shell is broken.
const BREAKS_UP_TO: f64 = 2.0;
/// The depth (share of a cone tier's radius) and width (of the ratio of its cross-section's
/// axes) of the notches that make a conifer's tier ragged.
const RAGGED_DEPTH: (f64, f64) = (0.72, 0.88);
const RAGGED_WIDTH: (f64, f64) = (0.05, 0.10);

// The crowns of the leafy kinds (#403): a tree's trunk bends and forks into limbs, the limbs fork
// into thinner branches toward the top and outside, and each branch carries clusters of leaves
// that the carve below splits into bush-scale clumps. The numbers are named so the structure is
// easy to tune.
const TRUNK_BEND: f64 = 0.045;
const LIMB_BEND: f64 = 0.10;
const TRUNK_TOP: f64 = 0.94;
const LIMB_START_RADIUS: f64 = 0.68;
const LIMB_END_RADIUS: f64 = 0.42;
const FORK_START_RADIUS: f64 = 0.72;
const FORK_END_RADIUS: f64 = 0.45;
const TIP_RADIUS: f64 = 0.032;
/// A fine leaf cluster is carved into bush-scale clumps on a jittered cell lattice, in Voxels
/// (1.2 m cells, clump radii 0.34 to 0.48 of a cell, about 0.8 to 1.2 m across). The carve is for
/// the levels whose Voxels are no wider than 0.8 m (level 4): past that a clump is under a Voxel
/// and the leaf clusters themselves, many along the branches, are the clumps that read.
const CLUMP_CELL: f64 = 24.0;
const CLUMP_UP_TO: f64 = 16.0;
const CLUMP_SALT: u64 = 0x9e4b_c3a7_5d21_8f63;
const CLUMP_RADIUS: (f64, f64) = (0.38, 0.50);
/// How a leafy kind's crown is built. `limbs` is the number of primary limbs the trunk forks
/// into, `forks` the branches each limb forks into, and `twigs` the twigs each branch forks into
/// (all inclusive ranges from the tree's dice). The other fields are shares or metres.
#[derive(Clone, Copy)]
struct CrownShape {
    limbs: (u64, u64),
    forks: (u64, u64),
    twigs: (u64, u64),
    /// The share of the height between which the trunk forks into its limbs, and the top of the
    /// leaning trunk at the end.
    fork_from: (f64, f64),
    fork_to: (f64, f64),
    /// Horizontal length of a limb, as a share of the kind's reach, and of a branch or twig as a
    /// share of its parent.
    limb_len: (f64, f64),
    fork_len: (f64, f64),
    twig_len: (f64, f64),
    /// How far up a limb, branch or twig rises, as a share of the height left above its start.
    limb_rise: (f64, f64),
    fork_rise: (f64, f64),
    twig_rise: (f64, f64),
    /// The radius of a leaf cluster, in metres, and its flatter shape (vertical/horizontal).
    clump: (f64, f64),
    flat: f64,
}

/// Broadleaf: a rounded, open crown on a bending trunk that forks into spreading limbs.
const BROADLEAF_CROWN: CrownShape = CrownShape {
    limbs: (3, 4),
    forks: (1, 2),
    twigs: (1, 2),
    fork_from: (0.20, 0.30),
    fork_to: (0.48, 0.64),
    limb_len: (0.75, 1.0),
    fork_len: (0.45, 0.68),
    twig_len: (0.45, 0.70),
    limb_rise: (0.38, 0.88),
    fork_rise: (0.12, 0.38),
    twig_rise: (0.05, 0.25),
    clump: (1.15, 1.80),
    flat: 0.88,
};

/// Jungle: a tall buttressed trunk that forks high into wide, flatter limbs and a broad top.
const JUNGLE_CROWN: CrownShape = CrownShape {
    limbs: (3, 5),
    forks: (1, 2),
    twigs: (1, 2),
    fork_from: (0.34, 0.46),
    fork_to: (0.60, 0.76),
    limb_len: (0.75, 1.0),
    fork_len: (0.45, 0.70),
    twig_len: (0.45, 0.72),
    limb_rise: (0.32, 0.78),
    fork_rise: (0.10, 0.30),
    twig_rise: (0.04, 0.20),
    clump: (1.80, 2.60),
    flat: 0.78,
};

/// Savanna: a short trunk forking low into a flat, wide umbrella of branches.
const SAVANNA_CROWN: CrownShape = CrownShape {
    limbs: (2, 3),
    forks: (1, 2),
    twigs: (1, 2),
    fork_from: (0.32, 0.44),
    fork_to: (0.55, 0.70),
    limb_len: (0.75, 1.0),
    fork_len: (0.45, 0.70),
    twig_len: (0.40, 0.65),
    limb_rise: (0.16, 0.46),
    fork_rise: (0.04, 0.18),
    twig_rise: (0.02, 0.12),
    clump: (1.40, 2.15),
    flat: 0.60,
};

/// The names that a Biome's `plants` use. "copse" is broadleaf in patches, and "riparian" is
/// broadleaf only within [`BAND`] of water.
pub const KIND_NAMES: [&str; 8] = [
    "conifer",
    "broadleaf",
    "jungle",
    "savanna",
    "cactus",
    "log",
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
    Conifer,
    Broadleaf,
    Jungle,
    Savanna,
    Cactus,
    /// A fallen log or a stump.
    Log,
    // Ground cover (#273): a clump of each.
    Grass,
    DryGrass,
    Flowers,
    Fern,
    /// A bush: leaves on solid twigs, as high as a person's chest.
    Bush,
    /// A shrub: a low bush, dry-leaved or needled.
    Shrub,
    Mushroom,
}

/// Where a kind of a Biome's list is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Anywhere,
    /// In patches (a noise of the place).
    Copse,
    /// Within [`BAND`] of water.
    Riparian,
    /// In the drifts of a noise of the place (flowers) or its patches (mushrooms), and a few
    /// outside them.
    Drift,
    Patch,
}

impl Kind {
    /// The kind and where of a name in a Biome's `plants`, if it is one of [`KIND_NAMES`].
    fn parse(name: &str) -> Option<(Kind, Mode)> {
        Some(match name {
            "conifer" => (Kind::Conifer, Mode::Anywhere),
            "broadleaf" => (Kind::Broadleaf, Mode::Anywhere),
            "jungle" => (Kind::Jungle, Mode::Anywhere),
            "savanna" => (Kind::Savanna, Mode::Anywhere),
            "cactus" => (Kind::Cactus, Mode::Anywhere),
            "log" => (Kind::Log, Mode::Anywhere),
            "copse" => (Kind::Broadleaf, Mode::Copse),
            "riparian" => (Kind::Broadleaf, Mode::Riparian),
            _ => return None,
        })
    }

    /// The kind and where of a name in a Biome's `cover`, if it is one of [`COVER_KINDS`].
    fn parse_cover(name: &str) -> Option<(Kind, Mode)> {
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

    /// The layer of the kind: a tree, a cactus or a log, or ground cover.
    fn layer(self) -> Layer {
        match self {
            Kind::Conifer
            | Kind::Broadleaf
            | Kind::Jungle
            | Kind::Savanna
            | Kind::Cactus
            | Kind::Log => Layer::Trees,
            _ => Layer::Undergrowth,
        }
    }

    /// How many candidates a unit of the Biome's density is: a tree's crown covers some of the
    /// ground and trees overlap, so the chance of a candidate is the cover wanted times this, and
    /// tests measure that the cover is what the row says (`tests::the_canopy_is_...`).
    fn pack(self) -> f64 {
        match self {
            Kind::Conifer => 1.35,
            Kind::Broadleaf => 1.8,
            Kind::Jungle => 2.7,
            Kind::Savanna => 2.3,
            Kind::Cactus => 1.0,
            _ => 1.0,
        }
    }

    /// The ground, in square metres, that the crown of a tree of the kind covers on average.
    fn crown_area(self) -> f64 {
        match self {
            Kind::Conifer => 40.0,
            Kind::Broadleaf => 60.0,
            Kind::Jungle => 220.0,
            Kind::Savanna => 120.0,
            _ => 0.0,
        }
    }

    /// The steepest ground (the map's slope: a rise over a run) a Plant of the kind grows on.
    fn max_slope(self) -> f64 {
        match self {
            Kind::Conifer => 0.5,
            Kind::Broadleaf => 0.4,
            Kind::Jungle => 0.55,
            Kind::Savanna => 0.3,
            Kind::Cactus => 0.25,
            Kind::Log => 0.4,
            Kind::Grass | Kind::DryGrass | Kind::Shrub => 0.6,
            Kind::Flowers | Kind::Mushroom => 0.45,
            Kind::Fern | Kind::Bush => 0.5,
        }
    }

    /// The Material of the kind's leaves, if it has any.
    fn leaf(self) -> Option<Material> {
        match self {
            Kind::Conifer => Some(CONIFER_NEEDLES),
            Kind::Broadleaf => Some(LEAVES),
            Kind::Jungle => Some(JUNGLE_LEAVES),
            Kind::Savanna => Some(SAVANNA_LEAVES),
            Kind::Grass => Some(GRASS_TUFT),
            Kind::DryGrass => Some(DRY_GRASS_TUFT),
            Kind::Fern => Some(FERN),
            Kind::Bush => Some(LEAVES),
            Kind::Shrub => Some(CONIFER_NEEDLES),
            Kind::Cactus | Kind::Log | Kind::Flowers | Kind::Mushroom => None,
        }
    }
}

/// A layer of the Plants: each has its own lattice of candidates, reach and cache of sites. The
/// trees are the first; the ground cover (#273) the second.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Layer {
    /// Trees, cacti, logs and stumps.
    Trees,
    /// Ground cover and undergrowth: clumps of grass, flowers, ferns, bushes and mushrooms.
    Undergrowth,
}

/// How far a layer's Plants reach from their anchors, in Voxels.
#[derive(Clone, Copy, Debug)]
struct Reach {
    up: f64,
    side: f64,
    down: f64,
}

impl Layer {
    /// The candidates in each cube of sites.
    fn slots(self) -> u64 {
        match self {
            Layer::Trees => SLOTS,
            Layer::Undergrowth => COVER_SLOTS,
        }
    }

    fn reach(self) -> Reach {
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
        }
    }

    /// What tells the layer's streams of randomness from the other's (none for the trees, whose
    /// streams are what they were).
    fn salt(self) -> u64 {
        match self {
            Layer::Trees => 0,
            Layer::Undergrowth => UNDERGROWTH_SALT,
        }
    }
}

/// What a Biome's row grows in the `layer`, as [`Kind::parse`] and [`Kind::parse_cover`] read it.
fn layer_entries(
    layer: Layer,
    row: &crate::biomes::Biome,
) -> impl Iterator<Item = (Kind, Mode, f64)> + '_ {
    let parse: fn(&str) -> Option<(Kind, Mode)> = match layer {
        Layer::Trees => Kind::parse,
        Layer::Undergrowth => Kind::parse_cover,
    };
    let list = match layer {
        Layer::Trees => &row.plants,
        Layer::Undergrowth => &row.cover,
    };
    list.iter()
        .filter_map(move |a| parse(&a.kind).map(|(k, m)| (k, m, a.density)))
}

/// What a Biome's row grows as trees, as [`Kind::parse`] reads it.
fn entries(row: &crate::biomes::Biome) -> impl Iterator<Item = (Kind, Mode, f64)> + '_ {
    layer_entries(Layer::Trees, row)
}

/// The kind of tree whose leaves a Biome's canopy gives a coarse ground Voxel, if its trees cover
/// more than half the ground: the kind that covers the most. The cover is read from the row
/// as the places' share of a crown's area over a cube's (`crown_area`), and a tree's crown covers
/// more than half the ground where the load, which is the cover that would be if crowns did not
/// overlap, is over `ln 2` (the share left bare of Poisson crowns is `e` to the minus load).
fn canopy_of(row: &crate::biomes::Biome) -> Option<Kind> {
    let cell = f64::from(SITE_CELL) / M;
    let load = |kind: Kind, density: f64| {
        density * kind.pack() * SLOTS as f64 * kind.crown_area() / (cell * cell)
    };
    let trees: Vec<(Kind, f64)> = entries(row)
        .filter(|(kind, mode, _)| *mode == Mode::Anywhere && kind.leaf().is_some())
        .map(|(kind, _, density)| (kind, load(kind, density)))
        .collect();
    let total: f64 = trees.iter().map(|t| t.1).sum();
    if total < std::f64::consts::LN_2 {
        return None;
    }
    trees.iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|t| t.0)
}

// ---- The shapes ---------------------------------------------------------------------------

/// One solid of a Plant, in Voxels from the Planet's centre.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// A capsule whose radius goes from `ra` at `a` to `rb` at `a + ab`.
    Limb {
        a: [f64; 3],
        ab: [f64; 3],
        ra: f64,
        rb: f64,
        /// A trunk's base goes down by a Voxel of a coarse level, to the ground that the level
        /// has under it.
        rooted: bool,
    },
    /// An ellipsoid of leaves, along the tree's frame.
    Blob { c: [f64; 3], r: [f64; 3] },
    /// A cone of leaves, apex up: its base's middle, its height and its base's radius.
    Cone {
        base: [f64; 3],
        height: f64,
        radius: f64,
    },
}

impl Shape {
    /// A sphere (centre, radius) that holds the shape at level 0, `up` being the way up of the
    /// tree's frame (the axis of a cone).
    fn sphere(&self, up: [f64; 3]) -> ([f64; 3], f64) {
        match *self {
            Shape::Limb { a, ab, ra, rb, .. } => {
                (plus(a, ab, 0.5), 0.5 * distance(ab) + ra.max(rb))
            }
            Shape::Blob { c, r } => (c, r[0].max(r[1]).max(r[2])),
            // The least sphere on the axis that holds the apex and the base's rim: through both
            // where the cone is taller than wide, and the base's own where it is not.
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                if height > radius {
                    let z = (height * height - radius * radius) / (2.0 * height);
                    (plus(base, up, z), height - z)
                } else {
                    (base, radius)
                }
            }
        }
    }
}

impl Prim {
    fn new(shape: Shape, up: [f64; 3], material: Material, leaf: bool, width: f64) -> Prim {
        Prim {
            shape,
            sphere: shape.sphere(up),
            material,
            leaf,
            width,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Prim {
    shape: Shape,
    /// A sphere that holds the shape at level 0: its centre and radius (see [`Shape::sphere`]).
    sphere: ([f64; 3], f64),
    material: Material,
    leaf: bool,
    /// How wide the part is, in Voxels, which says at which levels it is there (1/8 of a Voxel).
    width: f64,
}

/// A Plant: its anchor on the ground, its frame (the way ahead, the way across and up) and its
/// shapes, wood first.
#[derive(Clone, Debug)]
pub(crate) struct Tree {
    anchor: [f64; 3],
    frame: [[f64; 3]; 3],
    kind: Kind,
    /// Whether the ground it grows on is snow.
    snowy: bool,
    /// How deep the broken shell of its leaves goes, in Voxels.
    shell: f64,
    seed: u64,
    /// The yaw of its crowns' clump pattern, in the frame's ahead and across.
    yaw: [f64; 2],
    prims: Vec<Prim>,
    /// How far from the anchor any Voxel of the Plant is at level 0.
    bound: f64,
    /// How high above the anchor and how far to its side the Plant reaches, in Voxels.
    height: f64,
    width: f64,
}

/// A Plant as the tools and the tests see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlantSite {
    pub anchor: [f64; 3],
    pub up: [f64; 3],
    pub kind: Kind,
    pub snowy: bool,
    /// How far from the anchor its farthest Voxel is, at level 0, in Voxels.
    pub bound: f64,
    /// How high it is, in Voxels above the anchor.
    pub height: f64,
    /// Its widest reach to the side of the way up through the anchor, in Voxels.
    pub width: f64,
}

/// What was built of a tree: the numbers its constructor checks against the reach.
#[derive(Default)]
struct Extents {
    bound: f64,
    low: f64,
    high: f64,
    side: f64,
}

/// Builds a tree's shapes in the frame at its anchor, with local coordinates in metres (x ahead,
/// y across, z up).
struct Builder<'a> {
    anchor: [f64; 3],
    frame: [[f64; 3]; 3],
    wood: Vec<Prim>,
    leaf: Vec<Prim>,
    dice: &'a mut Dice,
    extents: Extents,
    /// How much the ground rises along the frame's ahead and across, a metre a metre (the clump
    /// of ground cover follows it; zero for a tree).
    tilt: [f64; 2],
}

fn length(l: [f64; 3]) -> f64 {
    distance(l)
}

impl<'a> Builder<'a> {
    fn new(anchor: [f64; 3], frame: [[f64; 3]; 3], dice: &'a mut Dice) -> Builder<'a> {
        Builder {
            anchor,
            frame,
            wood: Vec::new(),
            leaf: Vec::new(),
            dice,
            extents: Extents::default(),
            tilt: [0.0; 2],
        }
    }

    /// A local point in metres as a point of the Planet, in Voxels.
    fn at(&self, l: [f64; 3]) -> [f64; 3] {
        let [a, s, u] = self.frame;
        let mut p = self.anchor;
        p = plus(p, a, l[0] * M);
        p = plus(p, s, l[1] * M);
        plus(p, u, l[2] * M)
    }

    fn track(&mut self, l: [f64; 3], rx: f64, rz: f64) {
        let side = (l[0] * l[0] + l[1] * l[1]).sqrt() * M + rx * M;
        let e = &mut self.extents;
        e.side = e.side.max(side);
        e.low = e.low.min(l[2] * M - rz * M);
        e.high = e.high.max(l[2] * M + rz * M);
        e.bound = e.bound.max(length(l.map(|c| c * M)) + rx.max(rz) * M);
    }

    /// A capsule from `a` to `b`, `ra` and `rb` in radius.
    fn limb(&mut self, a: [f64; 3], b: [f64; 3], (ra, rb): (f64, f64), material: Material) {
        self.limb_rooted(a, b, (ra, rb), material, false);
    }

    fn limb_rooted(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        material: Material,
        rooted: bool,
    ) {
        let (pa, pb) = (self.at(a), self.at(b));
        self.track(a, ra, ra);
        self.track(b, rb, rb);
        let up = self.frame[2];
        self.wood.push(Prim::new(
            Shape::Limb {
                a: pa,
                ab: minus(pb, pa),
                ra: ra * M,
                rb: rb * M,
                rooted,
            },
            up,
            material,
            false,
            (ra + rb) * M,
        ));
    }

    /// A clump of leaves: an ellipsoid with the radii `r` (x, y, z) at `c`.
    fn blob(&mut self, c: [f64; 3], r: [f64; 3], material: Material) {
        self.track(c, r[0].max(r[1]), r[2]);
        let up = self.frame[2];
        self.leaf.push(Prim::new(
            Shape::Blob {
                c: self.at(c),
                r: r.map(|r| r * M),
            },
            up,
            material,
            true,
            2.0 * M * middle(r),
        ));
    }

    /// A cone of leaves, apex up, from its base at `base`.
    fn cone(&mut self, base: [f64; 3], height: f64, radius: f64, material: Material) {
        self.track(base, radius, 0.0);
        self.track([base[0], base[1], base[2] + height], 0.0, 0.0);
        let up = self.frame[2];
        self.leaf.push(Prim::new(
            Shape::Cone {
                base: self.at(base),
                height: height * M,
                radius: radius * M,
            },
            up,
            material,
            true,
            2.0 * M * radius,
        ));
    }

    /// A random direction along the ground, in the frame's x and y.
    fn heading(&mut self) -> [f64; 2] {
        let (x, y) = (
            self.dice.between((-1.0, 1.0)),
            self.dice.between((-1.0, 1.0)),
        );
        let n = (x * x + y * y).sqrt();
        if n < 1e-6 { [1.0, 0.0] } else { [x / n, y / n] }
    }
}

/// How far down the base of a trunk goes: it is joined to the ground, in metres.
const EMBED: f64 = 0.3;

/// The point of the trunk's bent path at height `z` (the path's heights rise).
fn point_at_height(path: &[[f64; 3]], z: f64) -> [f64; 3] {
    for pair in path.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if z <= b[2] {
            let t = ((z - a[2]) / (b[2] - a[2])).clamp(0.0, 1.0);
            return plus(a, minus(b, a), t);
        }
    }
    *path.last().expect("a path")
}

/// The radius of a trunk at height `z`: tapering from `trunk` at the base to 0.28 of it at the top.
fn trunk_radius(trunk: f64, height: f64, z: f64) -> f64 {
    let t = (z / height).clamp(0.0, 0.98);
    (trunk * (1.0 - 0.72 * t)).max(0.04)
}

impl Builder<'_> {
    /// A random heading with its neighbours: `n` directions spread round the trunk, but unevenly
    /// (each from the dice and kept from clustering), not on an even fan.
    fn spread_headings(&mut self, n: u64) -> Vec<[f64; 2]> {
        let mut dirs: Vec<[f64; 2]> = Vec::with_capacity(n as usize);
        for _ in 0..n {
            let mut chosen = self.heading();
            for _ in 0..8 {
                if dirs
                    .iter()
                    .all(|v| v[0] * chosen[0] + v[1] * chosen[1] < 0.45)
                {
                    break;
                }
                chosen = self.heading();
            }
            dirs.push(chosen);
        }
        dirs
    }

    /// A limb or branch from `a` to `b`, in `segments` straight capsules with the middle points
    /// bent sideways and up a little (`bend` of the length), and the radius tapering from `ra` to
    /// `rb`. All wood is bark.
    fn curved_limb(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        material: Material,
        segments: usize,
        bend: f64,
    ) {
        if segments <= 1 {
            self.limb(a, b, (ra, rb), material);
            return;
        }
        let length = length(minus(b, a));
        let mut prev = a;
        let mut prev_r = ra;
        for i in 1..=segments {
            let t = i as f64 / segments as f64;
            let p = if i == segments {
                b
            } else {
                let base = plus(a, minus(b, a), t);
                let amp = length * bend * (1.0 - 0.3 * t);
                let (ox, oy, oz) = {
                    let d = &mut *self.dice;
                    (
                        d.between((-amp, amp)),
                        d.between((-amp, amp)),
                        d.between((0.0, amp * 1.35)),
                    )
                };
                [base[0] + ox, base[1] + oy, base[2] + oz]
            };
            let r = ra + (rb - ra) * t;
            self.limb(prev, p, (prev_r, r), material);
            prev = p;
            prev_r = r;
        }
    }

    /// A leaf cluster: an ellipsoid a little flattened and jittered, which the fine-level carve
    /// breaks into the bush-scale clumps.
    fn leaf_cluster(&mut self, c: [f64; 3], radius: f64, material: Material, flat: f64) {
        let ([rx, ry, rz], jitter) = {
            let d = &mut *self.dice;
            let s = d.between((0.88, 1.12));
            (
                [
                    radius * s * d.between((0.9, 1.1)),
                    radius * s * d.between((0.9, 1.1)),
                    radius * s * flat * d.between((0.85, 1.1)),
                ],
                [
                    d.between((-0.22, 0.22)) * radius,
                    d.between((-0.22, 0.22)) * radius,
                    d.between((-0.15, 0.15)) * radius * flat,
                ],
            )
        };
        self.blob(
            [c[0] + jitter[0], c[1] + jitter[1], c[2] + jitter[2]],
            [rx, ry, rz],
            material,
        );
    }

    /// One branch of a leafy crown: a curved, tapering limb in bark, a leaf cluster at its end
    /// (and one along the first limbs), and its forks into thinner branches toward the top.
    /// `depth` 2 is a primary limb (forks into branches), 1 a branch (forks into twigs), 0 a twig.
    #[allow(clippy::too_many_arguments)]
    fn grow_branch(
        &mut self,
        start: [f64; 3],
        dir: [f64; 2],
        len: f64,
        rise: f64,
        (ra, rb): (f64, f64),
        depth: u8,
        height: f64,
        side_limit: f64,
        leaf: Material,
        shape: &CrownShape,
    ) {
        let mut end = [
            start[0] + dir[0] * len,
            start[1] + dir[1] * len,
            (start[2] + rise).min(height),
        ];
        let side = (end[0] * end[0] + end[1] * end[1]).sqrt();
        if side > side_limit {
            let s = side_limit / side;
            end[0] *= s;
            end[1] *= s;
        }
        let segments = if depth == 0 { 1 } else { 2 };
        self.curved_limb(start, end, (ra, rb), BARK, segments, LIMB_BEND);
        let tip_r = {
            let d = &mut *self.dice;
            d.between(shape.clump)
        };
        self.leaf_cluster(end, tip_r, leaf, shape.flat);
        if depth >= 1 {
            let (t, r) = {
                let d = &mut *self.dice;
                let t = if depth == 2 {
                    d.between((0.45, 0.72))
                } else {
                    d.between((0.50, 0.80))
                };
                (t, d.between(shape.clump) * 0.8)
            };
            let at = plus(start, minus(end, start), t);
            self.leaf_cluster(at, r, leaf, shape.flat);
        }
        if depth > 0 {
            let forks = {
                let d = &mut *self.dice;
                d.count(if depth == 2 { shape.forks } else { shape.twigs })
            };
            for _ in 0..forks {
                let t = {
                    let d = &mut *self.dice;
                    if depth == 2 {
                        d.between((0.42, 0.80))
                    } else {
                        d.between((0.45, 0.85))
                    }
                };
                let at = plus(start, minus(end, start), t);
                let turn = self.heading();
                let mix = if depth == 2 { 0.65 } else { 0.45 };
                let nx = dir[0] * mix + turn[0];
                let ny = dir[1] * mix + turn[1];
                let n = (nx * nx + ny * ny).sqrt().max(1e-6);
                let child_dir = [nx / n, ny / n];
                let (len_share, rise_share, r0, r1) = {
                    let d = &mut *self.dice;
                    let share = if depth == 2 {
                        d.between(shape.fork_len)
                    } else {
                        d.between(shape.twig_len)
                    };
                    let rise_share = if depth == 2 {
                        d.between(shape.fork_rise)
                    } else {
                        d.between(shape.twig_rise)
                    };
                    let parent_r = ra + (rb - ra) * t;
                    let r0 = (parent_r * FORK_START_RADIUS).max(TIP_RADIUS);
                    let r1 = (r0 * FORK_END_RADIUS).max(TIP_RADIUS);
                    (share, rise_share, r0, r1)
                };
                let lift = (height - at[2]).max(0.3) * rise_share;
                self.grow_branch(
                    at,
                    child_dir,
                    len * len_share,
                    lift,
                    (r0, r1),
                    depth - 1,
                    height,
                    side_limit,
                    leaf,
                    shape,
                );
            }
        }
    }

    /// A leafy tree of a kind: a bending, tapering trunk (in bark), the trunk staggered up its
    /// upper half into several limbs at uneven heights and headings, each limb forking into
    /// thinner branches and twigs toward the top, with leaf clusters at their ends and along them.
    #[allow(clippy::too_many_arguments)]
    fn leafy_crown(
        &mut self,
        height: f64,
        trunk: f64,
        lean: [f64; 2],
        reach: f64,
        leaf: Material,
        shape: &CrownShape,
        side_limit: f64,
    ) {
        let (fork_lo, fork_hi) = {
            let d = &mut *self.dice;
            let a = height * d.between(shape.fork_from);
            let b = height * d.between(shape.fork_to);
            (a.min(b - 0.06 * height).max(0.35), b)
        };
        let top = height * TRUNK_TOP;
        let zs = [-EMBED, fork_lo * 0.55, fork_lo, fork_hi, top];
        let mut path = Vec::with_capacity(zs.len());
        let mut p = [0.0, 0.0, -EMBED];
        path.push(p);
        for i in 1..zs.len() {
            let dz = zs[i] - zs[i - 1];
            let (kx, ky) = {
                let d = &mut *self.dice;
                (
                    d.between((-TRUNK_BEND, TRUNK_BEND)),
                    d.between((-TRUNK_BEND, TRUNK_BEND)),
                )
            };
            p = [
                p[0] + lean[0] * (dz / height) + kx * dz,
                p[1] + lean[1] * (dz / height) + ky * dz,
                zs[i],
            ];
            path.push(p);
        }
        for i in 0..path.len() - 1 {
            let (a, b) = (path[i], path[i + 1]);
            let (ra, rb) = (
                trunk_radius(trunk, height, a[2]),
                trunk_radius(trunk, height, b[2]),
            );
            if i == 0 {
                self.limb_rooted(a, b, (ra, rb), BARK, true);
            } else {
                self.limb(a, b, (ra, rb), BARK);
            }
        }
        let limbs = {
            let d = &mut *self.dice;
            d.count(shape.limbs)
        };
        let headings = self.spread_headings(limbs);
        for (k, dir) in headings.iter().enumerate() {
            let z = {
                let d = &mut *self.dice;
                let phase = (k as f64 + d.between((0.0, 0.75))) / limbs as f64;
                (fork_lo + (fork_hi - fork_lo) * phase.clamp(0.0, 1.0)).min(top * 0.96)
            };
            let start = point_at_height(&path, z);
            let (len, rise, r0, r1) = {
                let d = &mut *self.dice;
                let len = reach * d.between(shape.limb_len);
                let rem = (height - z).max(0.4);
                let rise = rem * d.between(shape.limb_rise);
                let trunk_r = trunk_radius(trunk, height, z);
                let r0 = (trunk_r * LIMB_START_RADIUS).max(TIP_RADIUS);
                let r1 = (r0 * LIMB_END_RADIUS).max(TIP_RADIUS);
                (len, rise, r0, r1)
            };
            self.grow_branch(
                start,
                *dir,
                len,
                rise,
                (r0, r1),
                2,
                height,
                side_limit,
                leaf,
                shape,
            );
        }
        let top_r = {
            let d = &mut *self.dice;
            d.between(shape.clump) * 0.9
        };
        self.leaf_cluster(p, top_r, leaf, shape.flat);
    }

    fn broadleaf(&mut self, leaf: Material) {
        let (height, trunk, lean) = {
            let d = &mut *self.dice;
            let u = d.next();
            let height = 8.0 + 22.0 * u * u;
            let trunk = 0.16 + 0.009 * height;
            let lean = [
                d.between((-1.0, 1.0)) * 0.03 * height,
                d.between((-1.0, 1.0)) * 0.03 * height,
            ];
            (height, trunk, lean)
        };
        let crown = (0.2 * height + 1.5).min(8.0);
        let reach = crown * 0.60;
        let side_limit = (SIDE_REACH / M) - BROADLEAF_CROWN.clump.1 * 1.55 - 1.3;
        self.leafy_crown(
            height,
            trunk,
            lean,
            reach,
            leaf,
            &BROADLEAF_CROWN,
            side_limit,
        );
    }

    fn conifer(&mut self, leaf: Material) {
        let d = &mut *self.dice;
        let u = d.next();
        let height = 15.0 + 25.0 * u * u;
        let trunk = 0.15 + 0.009 * height;
        let lean = [
            d.between((-1.0, 1.0)) * 0.02 * height,
            d.between((-1.0, 1.0)) * 0.02 * height,
        ];
        let start = 0.16 * height + 1.5;
        let widest = (0.12 * height + 1.2).min(6.5);
        let tiers = 6 + (height / 6.0) as u64;
        let mid = [lean[0] * 0.5, lean[1] * 0.5, height * 0.5];
        self.limb_rooted([0.0, 0.0, -EMBED], mid, (trunk, trunk * 0.6), BARK, true);
        self.limb(
            mid,
            [lean[0], lean[1], height * 0.97],
            (trunk * 0.6, 0.06),
            BARK,
        );
        let step = (height - start) * 0.93 / tiers as f64;
        for i in 0..tiers {
            let t = i as f64 / tiers as f64;
            let z = start + step * i as f64;
            let wobble = 0.8 + 0.4 * self.dice.next();
            let radius = (widest * (1.0 - t) * wobble * 1.16).max(0.6);
            let h = (step * self.dice.between((0.66, 0.82))).min(height - z);
            let turn = self.heading();
            let off = radius * self.dice.between((0.0, 0.18));
            let sway = [
                lean[0] * z / height + turn[0] * off,
                lean[1] * z / height + turn[1] * off,
                z,
            ];
            self.cone(sway, h.max(0.8), radius, leaf);
        }
    }

    fn jungle(&mut self, leaf: Material) {
        let (height, trunk, lean, fins, reach) = {
            let d = &mut *self.dice;
            let height = 20.0 + 18.0 * d.next();
            let trunk = 0.35 + 0.008 * height;
            let lean = [
                d.between((-1.0, 1.0)) * 0.03 * height,
                d.between((-1.0, 1.0)) * 0.03 * height,
            ];
            let fins = d.count((4, 6));
            let reach = (0.27 * height + 2.0).min(10.0);
            (height, trunk, lean, fins, reach)
        };
        // Buttress roots: capsules from the ground, out to the side, up to the trunk.
        for _ in 0..fins {
            let dir = self.heading();
            let (out, up) = {
                let d = &mut *self.dice;
                (d.between((1.4, 2.4)), d.between((2.5, 5.0)))
            };
            self.limb(
                [dir[0] * out, dir[1] * out, -EMBED],
                [dir[0] * trunk * 0.6, dir[1] * trunk * 0.6, up],
                (0.3, 0.12),
                BARK,
            );
        }
        let side_limit = (SIDE_REACH / M) - JUNGLE_CROWN.clump.1 * 1.55 - 1.3;
        self.leafy_crown(
            height,
            trunk,
            lean,
            reach * 0.58,
            leaf,
            &JUNGLE_CROWN,
            side_limit,
        );
    }

    fn savanna(&mut self, leaf: Material) {
        let (height, trunk, lean, width) = {
            let d = &mut *self.dice;
            let height = 6.0 + 8.0 * d.next();
            let trunk = 0.2 + 0.012 * height;
            let lean = [
                d.between((-1.0, 1.0)) * 0.06 * height,
                d.between((-1.0, 1.0)) * 0.06 * height,
            ];
            let width = (0.55 * height + 2.0).min(9.5);
            (height, trunk, lean, width)
        };
        let side_limit = (SIDE_REACH / M) - SAVANNA_CROWN.clump.1 * 1.55 - 1.3;
        self.leafy_crown(
            height,
            trunk,
            lean,
            width * 0.54,
            leaf,
            &SAVANNA_CROWN,
            side_limit,
        );
    }

    fn cactus(&mut self) {
        let d = &mut *self.dice;
        let height = 2.0 + 5.0 * d.next();
        let r = 0.2 + 0.03 * height;
        let arms = d.count((0, 3));
        self.limb_rooted(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height],
            (r, r * 0.85),
            CACTUS,
            true,
        );
        for _ in 0..arms {
            let dir = self.heading();
            let z = height * self.dice.between((0.3, 0.6));
            let out = self.dice.between((0.6, 1.3));
            let up = self.dice.between((0.8, height * 0.4));
            let elbow = [dir[0] * out, dir[1] * out, z];
            self.limb([0.0, 0.0, z], elbow, (r * 0.6, r * 0.6), CACTUS);
            self.limb(
                elbow,
                [elbow[0], elbow[1], z + up],
                (r * 0.6, r * 0.5),
                CACTUS,
            );
        }
    }

    /// A stump: a short trunk with a flare at its foot.
    fn stump(&mut self) {
        let d = &mut *self.dice;
        let height = d.between((0.4, 1.1));
        let r = d.between((0.25, 0.5));
        self.limb_rooted(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height],
            (r, r * 0.85),
            BARK,
            true,
        );
        self.limb(
            [0.0, 0.0, -EMBED],
            [0.0, 0.0, height * 0.3],
            (r * 1.3, r * 1.1),
            BARK,
        );
    }

    /// A log lying along the ground from `from` to `to`, in local metres, `r` thick.
    fn log(&mut self, from: [f64; 3], to: [f64; 3], r: f64) {
        self.limb(from, to, (r, r * 0.9), BARK);
    }
}

/// What a Plant's grower is given besides its kind: a fallen log's half length, heading and rise, or
/// the tilt of the ground under a clump of cover.
#[derive(Clone, Copy, Debug)]
enum Extra {
    Nothing,
    Log(f64, [f64; 2], f64),
    Tilt([f64; 2]),
}

impl Tree {
    fn new(
        anchor: [f64; 3],
        up: [f64; 3],
        kind: Kind,
        snowy: bool,
        leaf: Option<Material>,
        dice: &mut Dice,
        extra: Extra,
    ) -> Tree {
        let (ahead, aside) = tangents(up);
        let frame = [ahead, aside, up];
        let seed = dice.seed ^ crate::hash(dice.seed, dice.cube);
        let shell = dice.between(SHELL);
        let yaw = if matches!(
            kind,
            Kind::Conifer | Kind::Broadleaf | Kind::Jungle | Kind::Savanna
        ) {
            let a =
                (crate::hash(seed, [1, 0, 0]) >> 11) as f64 * (2.0 / 9_007_199_254_740_992.0) - 1.0;
            let b =
                (crate::hash(seed, [0, 1, 0]) >> 11) as f64 * (2.0 / 9_007_199_254_740_992.0) - 1.0;
            let n = (a * a + b * b).sqrt().max(1e-6);
            [a / n, b / n]
        } else {
            [1.0, 0.0]
        };
        let mut b = Builder::new(anchor, frame, dice);
        if let Extra::Tilt(tilt) = extra {
            b.tilt = tilt;
        }
        let leaf = leaf.unwrap_or(LEAVES);
        match kind {
            Kind::Broadleaf => b.broadleaf(leaf),
            Kind::Conifer => b.conifer(leaf),
            Kind::Jungle => b.jungle(leaf),
            Kind::Savanna => b.savanna(leaf),
            Kind::Cactus => b.cactus(),
            Kind::Log => match extra {
                Extra::Log(half, heading, rise) => {
                    let r = b.dice.between((0.2, 0.45));
                    let l = [heading[0] * half, heading[1] * half];
                    b.log(
                        [-l[0], -l[1], r * 0.5 - rise * 0.5],
                        [l[0], l[1], r * 0.5 + rise * 0.5],
                        r,
                    );
                }
                _ => b.stump(),
            },
            Kind::Grass => b.grass(leaf, 1.0),
            Kind::DryGrass => b.grass(leaf, 1.5),
            Kind::Flowers => b.flowers(leaf),
            Kind::Fern => b.fern(leaf),
            Kind::Bush => b.bush(leaf, false),
            Kind::Shrub => b.bush(leaf, true),
            Kind::Mushroom => b.mushrooms(leaf),
        }
        let Builder {
            mut wood,
            leaf: leaves,
            extents,
            ..
        } = b;
        let reach = kind.layer().reach();
        debug_assert!(extents.side <= reach.side, "{kind:?} {}", extents.side);
        debug_assert!(extents.high <= reach.up, "{kind:?} {}", extents.high);
        debug_assert!(extents.low >= -reach.down, "{kind:?} {}", extents.low);
        wood.extend(leaves);
        Tree {
            anchor,
            frame,
            kind,
            snowy,
            shell,
            seed,
            yaw,
            prims: wood,
            bound: extents.bound,
            height: extents.high,
            width: extents.side,
        }
    }

    fn site(&self) -> PlantSite {
        PlantSite {
            anchor: self.anchor,
            up: self.frame[2],
            kind: self.kind,
            snowy: self.snowy,
            bound: self.bound,
            height: self.height,
            width: self.width,
        }
    }

    /// Whether the tree can have a Voxel of the level whose Voxels are `size` wide in the box
    /// from `low` to `high`: the anchor is within the tree's bound, a Voxel's width more for the
    /// parts made thicker and the base made longer at a coarse level, of the box.
    fn reaches(&self, low: [f64; 3], high: [f64; 3], size: f64) -> bool {
        let near = distance(std::array::from_fn(|a| {
            self.anchor[a].clamp(low[a], high[a]) - self.anchor[a]
        }));
        near <= self.bound + 1.5 * size
    }

    /// How deep inside `prim` the point `p` is, if it is, for Voxels `size` wide. A part thinner
    /// than 1/8 of a Voxel is not there, and a part is at least half a Voxel in radius.
    fn depth(&self, prim: &Prim, p: [f64; 3], size: f64) -> Option<f64> {
        let half = size * 0.5;
        let [ahead, aside, up] = self.frame;
        match prim.shape {
            Shape::Limb {
                a,
                ab,
                ra,
                rb,
                rooted,
            } => {
                let (a, ab) = if rooted && size > 1.0 {
                    (plus(a, up, -size), plus(ab, up, size))
                } else {
                    (a, ab)
                };
                let len2 = dot(ab, ab);
                let t = if len2 > 0.0 {
                    (dot(minus(p, a), ab) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let r = (ra + (rb - ra) * t).max(half);
                let q = distance(minus(p, plus(a, ab, t)));
                (q <= r).then_some(r - q)
            }
            Shape::Blob { c, r } => {
                let d = minus(p, c);
                let r = r.map(|r| r.max(half));
                let (x, y, z) = (
                    dot(d, ahead) / r[0],
                    dot(d, aside) / r[1],
                    dot(d, up) / r[2],
                );
                let rho2 = x * x + y * y + z * z;
                (rho2 <= 1.0).then(|| (1.0 - rho2.sqrt()) * r[0].min(r[1]).min(r[2]))
            }
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                let d = minus(p, base);
                let z = dot(d, up);
                if z < 0.0 || z > height {
                    return None;
                }
                let radius = radius.max(half);
                let q = (dot(d, ahead).powi_2() + dot(d, aside).powi_2()).sqrt();
                let at = radius * (1.0 - z / height);
                let slant = height / (height * height + radius * radius).sqrt();
                (q <= at).then(|| ((at - q) * slant).min(z))
            }
        }
    }

    /// The Material of the part of the tree at `p`, a Voxel `size` wide, with whether it is a
    /// leaf: wood before leaves, which are broken in their shell.
    fn claim(&self, p: [f64; 3], size: f64) -> Option<(Material, bool)> {
        let d = minus(p, self.anchor);
        let reach = self.bound + 1.5 * size;
        if dot(d, d) > reach * reach {
            return None;
        }
        self.parts(p, size)
    }

    /// [`Tree::claim`] without the early answer that the point is beyond the tree's bound: what
    /// the shapes say, which the tests hold the bound to.
    fn parts(&self, p: [f64; 3], size: f64) -> Option<(Material, bool)> {
        self.parts_of(0..self.prims.len(), p, size)
    }

    /// Whether the leaf ellipsoid `prim` has no leaf at `p` (#403): a leafy tree's leaf clusters
    /// are carved on a jittered 1.2 m cell lattice into bush-scale clumps (each cell has an
    /// ellipsoid clump of its own random radii and a little jitter, so the air between the clumps
    /// is the sky and sun through the crown), for the levels whose Voxels are up to 0.8 m wide;
    /// past that the clump is under a Voxel and the leaf clusters themselves read. A conifer's
    /// cone tier has eight ragged V-notches round its rim.
    fn carved(&self, prim: &Prim, p: [f64; 3], size: f64) -> bool {
        let half = size * 0.5;
        let [ahead, aside, up] = self.frame;
        let [cy, sy] = self.yaw;
        match prim.shape {
            Shape::Blob { .. } => {
                if !matches!(self.kind, Kind::Broadleaf | Kind::Jungle | Kind::Savanna)
                    || size > CLUMP_UP_TO
                {
                    return false;
                }
                let d = minus(p, self.anchor);
                let x = dot(d, ahead);
                let y = dot(d, aside);
                let z = dot(d, up);
                // Turn the lattice by the tree's yaw, into the clump cells.
                let lx = x * cy + y * sy;
                let ly = x * sy - y * cy;
                let cell = CLUMP_CELL;
                let q = [
                    (lx / cell).floor() as i32,
                    (ly / cell).floor() as i32,
                    (z / cell).floor() as i32,
                ];
                let f = [
                    lx / cell - f64::from(q[0]),
                    ly / cell - f64::from(q[1]),
                    z / cell - f64::from(q[2]),
                ];
                let h = crate::hash(self.seed ^ CLUMP_SALT, q);
                let v = |shift: u32| ((h >> shift) & 0x3ff) as f64 * (1.0 / 1023.0);
                let (lo, hi) = CLUMP_RADIUS;
                let span = hi - lo;
                let rx = lo + span * v(0);
                let ry = lo + span * v(10);
                let rz = lo + span * v(20);
                let c = [
                    0.5 + (v(30) * 2.0 - 1.0) * (0.5 - rx),
                    0.5 + (v(40) * 2.0 - 1.0) * (0.5 - ry),
                    0.5 + (v(50) * 2.0 - 1.0) * (0.5 - rz),
                ];
                let dx = (f[0] - c[0]) / rx;
                let dy = (f[1] - c[1]) / ry;
                let dz = (f[2] - c[2]) / rz;
                dx * dx + dy * dy + dz * dz > 1.0
            }
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                if self.kind != Kind::Conifer {
                    return false;
                }
                let d = minus(p, base);
                let z = dot(d, up);
                if z < 0.0 || z > height {
                    return false;
                }
                let at = (radius.max(half)) * (1.0 - z / height);
                if at <= 1e-9 {
                    return false;
                }
                let x = dot(d, ahead) / at;
                let y = dot(d, aside) / at;
                let xr = x * cy + y * sy;
                let yr = x * sy - y * cy;
                let (ax, ay) = (xr.abs(), yr.abs());
                let hi = ax.max(ay);
                let lo = ax.min(ay);
                let rho2 = ax * ax + ay * ay;
                if hi > 1e-9 {
                    let ratio = lo / hi;
                    let depth = RAGGED_DEPTH.0 + (RAGGED_DEPTH.1 - RAGGED_DEPTH.0) * sy.abs();
                    let width = RAGGED_WIDTH.0 + (RAGGED_WIDTH.1 - RAGGED_WIDTH.0) * cy.abs();
                    if rho2 > depth * depth && (ratio - 0.414_213_562_373_095_1).abs() < width {
                        return true;
                    }
                }
                false
            }
            Shape::Limb { .. } => false,
        }
    }

    /// Whether `prim` has the point `p`, a Voxel `size` wide: inside it, and not in a hole of the
    /// broken shell of the leaves or between the clumps of a crown.
    fn prim_has(&self, prim: &Prim, p: [f64; 3], size: f64) -> bool {
        if size > 1.0 && prim.width * 8.0 < size {
            return false;
        }
        let Some(depth) = self.depth(prim, p, size) else {
            return false;
        };
        if prim.leaf && self.carved(prim, p, size) {
            return false;
        }
        if prim.leaf && size <= BREAKS_UP_TO && depth < self.shell {
            // A Voxel in the shell is there with the chance `depth` over the shell's depth.
            let cell = p.map(|c| (c / size).floor() as i32);
            let h = crate::hash(self.seed, cell) >> 11;
            if (h as f64 * (1.0 / 9_007_199_254_740_992.0)) * self.shell >= depth {
                return false;
            }
        }
        true
    }

    /// What the shapes numbered `which` (in order) say of the point `p`, a Voxel `size` wide.
    fn parts_of(
        &self,
        which: impl Iterator<Item = usize>,
        p: [f64; 3],
        size: f64,
    ) -> Option<(Material, bool)> {
        which
            .map(|k| &self.prims[k])
            .find(|prim| self.prim_has(prim, p, size))
            .map(|prim| (prim.material, prim.leaf))
    }

    /// The numbers of the shapes that can be at a point of the box from `low` to `high`, or a
    /// Voxel `size` wide above one (snow looks a Voxel up), in order: the others are left out
    /// without changing what any point says, because a shape is within a sphere that this tests
    /// with 2 Voxels to spare (a part is at least half a Voxel wide, and a trunk's base goes down
    /// a Voxel).
    fn shapes_in(&self, low: [f64; 3], high: [f64; 3], size: f64, live: &mut Vec<usize>) {
        live.clear();
        let slack = 3.0 * size;
        for (k, prim) in self.prims.iter().enumerate() {
            // A part thinner than 1/8 of a Voxel is not there (see `parts_of`).
            if size > 1.0 && prim.width * 8.0 < size {
                continue;
            }
            let (c, r) = prim.sphere;
            let near = distance(std::array::from_fn(|a| c[a].clamp(low[a], high[a]) - c[a]));
            if near <= r + slack {
                live.push(k);
            }
        }
    }

    /// The Material of the tree at `p`, a Voxel `size` wide: [`Tree::claim`], and snow on a leaf
    /// with nothing of the tree above it if the ground is snow.
    #[cfg(test)]
    fn material_at(&self, p: [f64; 3], size: f64) -> Option<Material> {
        self.material_with(p, size, &|_| false)
    }

    /// [`Tree::material_at`], where snow lies only on a leaf with open sky over it: `covered`
    /// says whether another Plant (a neighbour's crown) has the point.
    fn material_with(
        &self,
        p: [f64; 3],
        size: f64,
        covered: &dyn Fn([f64; 3]) -> bool,
    ) -> Option<Material> {
        let (material, leaf) = self.claim(p, size)?;
        if leaf && self.snowy {
            let above = plus(p, self.frame[2], size.max(1.0));
            if self.claim(above, size).is_none() && !covered(above) {
                return Some(SNOW);
            }
        }
        Some(material)
    }

    /// The Material of a Voxel of the tree at `p` that the shapes `live` give as `(material,
    /// leaf)`: snow on a leaf of a tree on snow with open sky over it.
    fn with_snow(
        &self,
        live: &[usize],
        p: [f64; 3],
        size: f64,
        (material, leaf): (Material, bool),
        covered: &dyn Fn([f64; 3]) -> bool,
    ) -> Material {
        if leaf && self.snowy {
            let reach = self.bound + 1.5 * size;
            let above = plus(p, self.frame[2], size.max(1.0));
            let d = minus(above, self.anchor);
            if (dot(d, d) > reach * reach
                || self.parts_of(live.iter().copied(), above, size).is_none())
                && !covered(above)
            {
                return SNOW;
            }
        }
        material
    }
}

/// Whether a Plant other than `me` has `point`, a Voxel `size` wide: what keeps snow off a leaf
/// that a neighbour's crown is over.
fn covered_by_other(trees: &[&Tree], me: &Tree, point: [f64; 3], size: f64) -> bool {
    trees
        .iter()
        .any(|t| !std::ptr::eq(*t, me) && t.claim(point, size).is_some())
}

/// `x * x`, for the floats of a tree's shapes, which `powi` may not be (`clippy.toml`).
trait Square {
    fn powi_2(self) -> f64;
}

impl Square for f64 {
    fn powi_2(self) -> f64 {
        self * self
    }
}

// ---- The sites ----------------------------------------------------------------------------

/// Cubes of sites along an axis of a block: the cache knows a block's cubes empty in one word,
/// and has one ground range for the block, so that a brick's tall reach through the air and the
/// rock (which have no Plants) is a hundred lookups and not thousands.
const BLOCK: i32 = 4;
/// A box of more blocks than this has the blocks that the ground cannot be in found a part at a
/// time (see [`Planet::trees_in_box_pruned`]).
const PRUNE_FROM: usize = 64;
/// A part of the box of this many blocks or fewer is not cut further.
const PRUNE_LEAF: i32 = 8;

/// What the cache of sites may hold in all, in bytes: a 128th of the machine's memory (see
/// [`SiteBudget::of`]), from the floor (32 MiB: a low-end machine's 5 GiB gives 40 MiB) to the
/// ceiling (512 MiB, which a machine with 64 GiB to use reaches). The cache is one for all the
/// threads, since a cube of sites is what every brick near it reads, and not one for each.
pub const SITE_MEMORY: (u64, u64) = (32 * machine::MIB, 512 * machine::MIB);

/// What a cube of sites with Plants holds at most, in bytes, which [`SiteBudget`] counts the
/// cubes it may keep by: the most that a cube of the test Planet's countries holds is under
/// 31 KiB (a test holds it to this).
pub const CUBE_BYTES: u64 = 32 * 1024;

/// What the cache of the ground cover's sites may hold in all: a 128th of the machine's memory from
/// 48 MiB to 512 MiB, its own cache beside the trees' (the cover is read by the bricks near the
/// ground only, and a cube of it has 8 candidates).
pub const COVER_SITE_MEMORY: (u64, u64) = (48 * machine::MIB, 512 * machine::MIB);

/// What a cube of the cover's sites holds at most, in bytes (a test holds the test Planet's cubes
/// to it).
pub const COVER_CUBE_BYTES: u64 = 20 * 1024;

/// How many cubes and blocks of sites the cache keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteBudget {
    /// Cubes with Plants, each [`CUBE_BYTES`].
    pub cubes: usize,
    /// Blocks of [`BLOCK`] cubed cubes, each a word of what is known of them.
    pub blocks: usize,
}

impl SiteBudget {
    /// The budget of the cache of a layer on a machine with `profile`: the trees', or the ground
    /// cover's own (a clump is small and a cube has more of them, [`COVER_SITE_MEMORY`] and
    /// [`COVER_CUBE_BYTES`]).
    pub(super) fn of_layer(layer: Layer, profile: &machine::Profile) -> SiteBudget {
        match layer {
            Layer::Trees => SiteBudget::of(profile),
            Layer::Undergrowth => {
                let total = (profile.memory / 128).clamp(COVER_SITE_MEMORY.0, COVER_SITE_MEMORY.1);
                SiteBudget {
                    cubes: (total * 7 / 8 / COVER_CUBE_BYTES) as usize,
                    blocks: (total / 8 / std::mem::size_of::<Option<Block>>() as u64) as usize,
                }
            }
        }
    }

    /// The budget of a machine with `profile`: a 128th of its memory, held between
    /// [`SITE_MEMORY`]'s floor and ceiling, seven eighths of it for the cubes' Plants and an eighth
    /// for the blocks.
    pub fn of(profile: &machine::Profile) -> SiteBudget {
        let total = (profile.memory / 128).clamp(SITE_MEMORY.0, SITE_MEMORY.1);
        SiteBudget {
            cubes: (total * 7 / 8 / CUBE_BYTES) as usize,
            blocks: (total / 8 / std::mem::size_of::<Option<Block>>() as u64) as usize,
        }
    }
}

/// What is known of the [`BLOCK`] cubed cubes of sites that start at `at` (in blocks): bit
/// `x + 4 y + 16 z` of `known` is set for a cube whose sites have been made, and of `empty` if it
/// has none.
#[derive(Clone, Copy)]
struct Block {
    planet: u64,
    at: [i32; 3],
    known: u64,
    empty: u64,
}

type Slot = Option<(u64, [i32; 3], Arc<Vec<Tree>>)>;

/// How many parts the cache is cut into, each behind its own lock.
const SHARDS: usize = 64;

/// The cubes of sites with Plants, and what is known of the blocks, that every thread reads and
/// makes: only a saving of work, since a cube is the same however it is got. Direct-mapped by
/// the hash of the Planet and the cube, and the key is compared whole.
struct Sites {
    cubes: Vec<Mutex<Vec<Slot>>>,
    blocks: Vec<Mutex<Vec<Option<Block>>>>,
    /// The slots in each shard of `cubes` and of `blocks`, the same for every shard, kept here so
    /// that a lookup does not take a lock to read it (shard 0's, on every thread, was a serial
    /// path).
    cube_slots: usize,
    block_slots: usize,
}

impl Sites {
    fn new(budget: SiteBudget) -> Sites {
        let part = |n: usize| (n / SHARDS).max(4);
        let (cube_slots, block_slots) = (part(budget.cubes), part(budget.blocks));
        Sites {
            cubes: (0..SHARDS)
                .map(|_| Mutex::new(vec![None; cube_slots]))
                .collect(),
            blocks: (0..SHARDS)
                .map(|_| Mutex::new(vec![None; block_slots]))
                .collect(),
            cube_slots,
            block_slots,
        }
    }

    /// The cache of a layer in this process, sized from the machine's profile when it is first
    /// used.
    fn of(layer: Layer) -> &'static Sites {
        static TREES: OnceLock<Sites> = OnceLock::new();
        static COVER: OnceLock<Sites> = OnceLock::new();
        let cell = match layer {
            Layer::Trees => &TREES,
            Layer::Undergrowth => &COVER,
        };
        cell.get_or_init(|| Sites::new(SiteBudget::of_layer(layer, &machine::profile())))
    }

    /// The cube's Plants, if the cache has them.
    fn cube(&self, id: u64, cube: [i32; 3]) -> Option<Arc<Vec<Tree>>> {
        let (shard, at) = slot_of(crate::hash(id, cube), self.cubes.len(), self.cube_slots);
        locked(&self.cubes[shard])[at]
            .as_ref()
            .filter(|(planet, held, _)| *planet == id && *held == cube)
            .map(|(.., made)| made.clone())
    }

    fn keep_cube(&self, id: u64, cube: [i32; 3], made: Arc<Vec<Tree>>) {
        let (shard, at) = slot_of(crate::hash(id, cube), self.cubes.len(), self.cube_slots);
        locked(&self.cubes[shard])[at] = Some((id, cube, made));
    }

    fn block(&self, id: u64, at: [i32; 3]) -> Option<Block> {
        let (shard, slot) = slot_of(block_hash(id, at), self.blocks.len(), self.block_slots);
        locked(&self.blocks[shard])[slot].filter(|b| b.planet == id && b.at == at)
    }

    fn keep_block(&self, block: Block) {
        let (shard, slot) = slot_of(
            block_hash(block.planet, block.at),
            self.blocks.len(),
            self.block_slots,
        );
        locked(&self.blocks[shard])[slot] = Some(block);
    }
}

fn block_hash(id: u64, at: [i32; 3]) -> u64 {
    crate::hash(id ^ BLOCK_SALT, at)
}

/// The lock of a shard, whether or not a thread that held it panicked: what it holds is only
/// ever whole entries.
fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shard and the slot in it of `hash`.
fn slot_of(hash: u64, shards: usize, slots: usize) -> (usize, usize) {
    (
        (hash % shards as u64) as usize,
        (hash / shards as u64 % slots as u64) as usize,
    )
}

const BLOCK_SALT: u64 = 0x7a1c_d4e9_3b52_f608;

thread_local! {
    /// What the ground's detail and the rivers that this thread worked out last, shared by the
    /// candidates it makes in a row: a cache only saves work, as [`detail::Cache`] says.
    static SCRATCH: RefCell<detail::Cache> = RefCell::new(detail::Cache::default());
}

/// The block, along an axis, that holds the cube `c`.
fn block_of(c: i32) -> i32 {
    c.div_euclid(BLOCK)
}

/// The bit of a cube in its block's words.
fn bit_of(cube: [i32; 3]) -> u32 {
    let at = cube.map(|c| c.rem_euclid(BLOCK) as u32);
    at[0] + 4 * at[1] + 16 * at[2]
}

/// The least and greatest distance from the centre of the points of the box from `low` to `high`.
fn radii_of_box(low: [f64; 3], high: [f64; 3]) -> (f64, f64) {
    let nearest: [f64; 3] = std::array::from_fn(|a| 0.0f64.clamp(low[a], high[a]));
    let farthest: [f64; 3] = std::array::from_fn(|a| low[a].abs().max(high[a].abs()));
    (distance(nearest), distance(farthest))
}

/// What is known of a block while a box is read, and whether it is to be kept again.
struct State {
    block: Block,
    dirty: bool,
}

/// The index along an axis of the cube of sites that holds the coordinate `c`.
fn cube_of(c: f64) -> i32 {
    (c / f64::from(SITE_CELL)).floor() as i32
}

/// The part of the ray from the centre along `up` that is in the cube whose corner is `low`:
/// the distances along it where it enters and leaves, if it does.
fn chord(up: [f64; 3], low: [f64; 3]) -> Option<(f64, f64)> {
    let cell = f64::from(SITE_CELL);
    let (mut near, mut far) = (f64::NEG_INFINITY, f64::INFINITY);
    for a in 0..3 {
        if up[a].abs() < 1e-12 {
            if low[a] > 0.0 || low[a] + cell <= 0.0 {
                return None;
            }
            continue;
        }
        let (t0, t1) = (low[a] / up[a], (low[a] + cell) / up[a]);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
    }
    (far > near).then_some((near, far))
}

/// What the map and the column say of the ground at a place that a Plant could grow on.
struct Spot {
    up: [f64; 3],
    anchor: [f64; 3],
    slope: f64,
    biome: BiomeId,
    snowy: bool,
    moisture: f64,
    /// Whether the ground is the Biome's own surface (not a bank, snow or steep bare rock).
    own: bool,
}

/// Salts that tell the Plants' streams of randomness from the other generators'.
const SITE_SALT: u64 = 0x2d71_c3a4_90b5_e861;
const COPSE_SALT: u64 = 0x58e3_0f1d_a2c6_47b9;
/// What the ground cover's streams of randomness and noises are salted with.
const UNDERGROWTH_SALT: u64 = 0x6b9d_12e7_c05a_43f1;
const DRIFT_SALT: u64 = 0x31c7_a9e2_5d08_b64f;
const PATCH_SALT: u64 = 0x74a2_e1b8_09cd_35f6;
/// How wide a drift of flowers is, in Voxels: 25.6 m, and a patch of mushrooms 12.8 m.
const DRIFT_CELL: i32 = 512;
const PATCH_CELL: i32 = 256;
/// Drifts and patches are where their noise is above this, and the share of a flower's or a
/// mushroom's chance that a place outside them has.
const DRIFT_FROM: f64 = 0.3;
const PATCH_FROM: f64 = 0.45;
const STRAY: f64 = 0.08;
/// Ground that the map says is under this slope has no tilt probed under a clump of cover (a
/// rise over a run), and the distance at which the probes are taken, in metres.
const FLAT: f64 = 0.05;
const PROBE: f64 = 1.5;
/// How wide a copse noise's patches are, in Voxels: a power of two, 102 m.
const COPSE_CELL: i32 = 2048;
/// A copse's patches are where the noise is above this; elsewhere only lone trees.
const COPSE_FROM: f64 = 0.18;
/// The share of a copse's chance that a lone tree outside a patch has.
const LONE: f64 = 0.04;

impl Planet {
    /// Whether the Biomes that can weigh at any point in the hull of `points` grow Plants of a
    /// `layer` that stand (for the trees: those with a tree kind, a cactus or logs): where a brick
    /// may have one (the ground cover's: those with a `cover` list). A Plant's Biome is one of the
    /// four texels' of the blend, which weighs over [`BLEND_FLOOR`](crate::world_map::BLEND_FLOOR) up
    /// to a texel and a half from its centre, not the nearest texel's only
    /// ([`WorldMap::ground_over`](crate::world_map::WorldMap::ground_over), which reads the texels'
    /// weights). A box over more than three cells, or over two faces, may.
    fn country(&self, layer: Layer, points: &[[f64; 3]]) -> bool {
        let table = biomes::table();
        self.map.ground_over(points).is_none_or(|set| {
            set.biomes()
                .iter()
                .any(|&b| layer_entries(layer, table.get(b)).next().is_some())
        })
    }

    /// The ground at the direction `up` and what grows there: its height with the detail and the
    /// rivers' channels, the column's Biome, the map's slope, and whether the ground is snow.
    /// `None` where it is under water or bare rock that steep ground shows.
    #[cfg(test)]
    fn plant_spot(&self, up: [f64; 3]) -> Option<Spot> {
        let (fields, blend) = self.map.fields_and_blend_at(up);
        self.plant_spot_with(up, fields, &blend, None, &mut detail::Cache::default())
    }

    /// [`Planet::plant_spot`] with the map's fields and blend at `up` already read, and, if `cube`
    /// is the corner of a cube of sites, `None` before the rest is worked out if the ground there
    /// is not in that cube (the anchor of a Plant is in its own cube).
    fn plant_spot_with(
        &self,
        up: [f64; 3],
        fields: crate::world_map::Fields,
        blend: &crate::world_map::Blend,
        cube: Option<[f64; 3]>,
        cache: &mut detail::Cache,
    ) -> Option<Spot> {
        let relief = self.relief_at(up, 1.0, fields, 1.0, cache);
        let height = fields.elevation + relief.offset;
        if height < LAND_MIN || relief.water > height {
            return None;
        }
        let radius = self.shape.sea + height;
        let anchor = up.map(|u| u * radius);
        if let Some(low) = cube {
            let cell = f64::from(SITE_CELL);
            if (0..3).any(|a| anchor[a] < low[a] || anchor[a] >= low[a] + cell) {
                return None;
            }
        }
        let mut column = Column::new(
            blend,
            &self.mixer,
            anchor,
            radius,
            1.0,
            height,
            relief.bank,
            None,
            cache,
        );
        let biome = column.biome();
        let top = column.material(0.5);
        let row = biomes::table().get(biome);
        // Steep ground shows the Biome's bedrock in place of its surface, and nothing grows in it.
        if top == row.bedrock && row.surface != row.bedrock {
            return None;
        }
        let moisture = biomes::moisture_share(self.map.sample(up).moisture);
        Some(Spot {
            up,
            anchor,
            slope: blend.slope,
            biome,
            snowy: top == SNOW,
            moisture,
            own: top == row.surface,
        })
    }

    /// What keys the cubes of a `layer` in its cache: the Planet, and for the ground cover the
    /// share of its candidates that this Planet keeps (a thin Planet's clumps are not a full one's
    /// cubes, and the cache is the process's).
    fn sites_id(&self, layer: Layer) -> u64 {
        let id = self.caves.id();
        let bits = self.cover_density.to_bits();
        match layer {
            Layer::Trees => id,
            Layer::Undergrowth => {
                crate::hash(id ^ UNDERGROWTH_SALT, [bits as i32, (bits >> 32) as i32, 0])
            }
        }
    }

    /// The cubes of sites from the one with `low` to the one with `high`: each as the Plants that
    /// are anchored in it, those cubes that have any, in the order of the cubes (x fastest, then y,
    /// then z).
    #[cfg(test)]
    fn trees_in_box(&self, low: [f64; 3], high: [f64; 3]) -> Vec<Arc<Vec<Tree>>> {
        self.plants_in_box(Layer::Trees, low, high)
    }

    /// [`Planet::trees_in_box`] for the Plants of a `layer`, through that layer's cache.
    fn plants_in_box(&self, layer: Layer, low: [f64; 3], high: [f64; 3]) -> Vec<Arc<Vec<Tree>>> {
        self.plants_in_box_pruned(layer, Sites::of(layer), low, high, true)
    }

    /// [`Planet::trees_in_box`] through the cache `sites`.
    #[cfg(test)]
    fn trees_in_box_from(
        &self,
        sites: &Sites,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        self.trees_in_box_pruned(sites, low, high, true)
    }

    /// [`Planet::trees_in_box_from`], with `prune` for whether the blocks that the ground cannot
    /// be in are found a part of the box at a time (the same cubes, in the same order, either way:
    /// a test holds it to that).
    #[cfg(test)]
    fn trees_in_box_pruned(
        &self,
        sites: &Sites,
        low: [f64; 3],
        high: [f64; 3],
        prune: bool,
    ) -> Vec<Arc<Vec<Tree>>> {
        self.plants_in_box_pruned(Layer::Trees, sites, low, high, prune)
    }

    /// [`Planet::trees_in_box_pruned`] for the Plants of a `layer`.
    fn plants_in_box_pruned(
        &self,
        layer: Layer,
        sites: &Sites,
        low: [f64; 3],
        high: [f64; 3],
        prune: bool,
    ) -> Vec<Arc<Vec<Tree>>> {
        let (first, last) = (low.map(cube_of), high.map(cube_of));
        let id = self.sites_id(layer);
        // What is known of each block of the box that the ground can be in, in the order of the
        // blocks (x fastest, then y, then z). The blocks that the ground cannot be in are found a
        // part of the box at a time where the box is more than a few blocks: a wide box (a brick
        // of a coarse level is hundreds of cubes across) is mostly sky and rock, and asking each
        // block of it the same (and keeping what is asked) is the dear part, and floods the cache.
        let (b0, b1) = (first.map(block_of), last.map(block_of));
        let total = [0, 1, 2].map(|a| (b1[a] - b0[a] + 1) as usize);
        let mut at = Vec::new();
        if prune && total[0] * total[1] * total[2] > PRUNE_FROM {
            self.mark_blocks(b0, b1, &mut at);
        } else {
            for z in b0[2]..=b1[2] {
                for y in b0[1]..=b1[1] {
                    for x in b0[0]..=b1[0] {
                        at.push([x, y, z]);
                    }
                }
            }
        }
        at.sort_unstable_by_key(|b| (b[2], b[1], b[0]));
        let mut blocks: Vec<State> = at.iter().map(|&b| self.block_state(sites, id, b)).collect();
        let mut cubes = Vec::new();
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                // The blocks of this row of cubes, along x.
                let row = (block_of(z), block_of(y));
                let from = blocks.partition_point(|s| (s.block.at[2], s.block.at[1]) < row);
                for state in blocks[from..].iter_mut() {
                    let at = state.block.at;
                    if (at[2], at[1]) != row {
                        break;
                    }
                    let xs = first[0].max(at[0] * BLOCK);
                    let xe = last[0].min(at[0] * BLOCK + BLOCK - 1);
                    for x in xs..=xe {
                        let cube = [x, y, z];
                        let bit = 1u64 << bit_of(cube);
                        if state.block.empty & bit != 0 {
                            continue;
                        }
                        let kept = if state.block.known & bit != 0 {
                            sites.cube(id, cube)
                        } else {
                            None
                        };
                        let trees = match kept {
                            Some(trees) => trees,
                            None => {
                                let made = self.make_plants(layer, cube);
                                state.block.known |= bit;
                                state.dirty = true;
                                if made.is_empty() {
                                    state.block.empty |= bit;
                                    continue;
                                }
                                let made = Arc::new(made);
                                sites.keep_cube(id, cube, made.clone());
                                made
                            }
                        };
                        cubes.push(trees);
                    }
                }
            }
        }
        for state in blocks.iter().filter(|s| s.dirty) {
            sites.keep_block(state.block);
        }
        cubes
    }

    /// Whether any Plant in the box of cubes from `low` to `high` is one that `reaches`: found a
    /// block at a time, and stops at the first that does, so that a box with a Plant that reaches
    /// it (most boxes in a forest) is not read to the end. The answer is that of asking
    /// [`Planet::trees_in_box`] for them all.
    fn any_plant_in_box(
        &self,
        layer: Layer,
        low: [f64; 3],
        high: [f64; 3],
        reaches: impl Fn(&Tree) -> bool,
    ) -> bool {
        let sites = Sites::of(layer);
        let (first, last) = (low.map(cube_of), high.map(cube_of));
        let id = self.sites_id(layer);
        let (b0, b1) = (first.map(block_of), last.map(block_of));
        let mut at = Vec::new();
        self.mark_blocks(b0, b1, &mut at);
        for b in at {
            let mut state = self.block_state(sites, id, b);
            let mut found = false;
            'cubes: for i in 0..64u32 {
                let cube = [
                    b[0] * BLOCK + (i % 4) as i32,
                    b[1] * BLOCK + (i / 4 % 4) as i32,
                    b[2] * BLOCK + (i / 16) as i32,
                ];
                if (0..3).any(|a| cube[a] < first[a] || cube[a] > last[a]) {
                    continue;
                }
                if let Some(trees) = self.cube_in(layer, sites, id, &mut state, cube)
                    && trees.iter().any(&reaches)
                {
                    found = true;
                    break 'cubes;
                }
            }
            if state.dirty {
                sites.keep_block(state.block);
            }
            if found {
                return true;
            }
        }
        false
    }

    /// The Plants of the cube from the cache, or made and kept (and `state`, the cube's block, says
    /// what is known of it now); `None` if it has none.
    fn cube_in(
        &self,
        layer: Layer,
        sites: &Sites,
        id: u64,
        state: &mut State,
        cube: [i32; 3],
    ) -> Option<Arc<Vec<Tree>>> {
        let bit = 1u64 << bit_of(cube);
        if state.block.empty & bit != 0 {
            return None;
        }
        if state.block.known & bit != 0
            && let Some(trees) = sites.cube(id, cube)
        {
            return Some(trees);
        }
        let made = self.make_plants(layer, cube);
        state.block.known |= bit;
        state.dirty = true;
        if made.is_empty() {
            state.block.empty |= bit;
            return None;
        }
        let made = Arc::new(made);
        sites.keep_cube(id, cube, made.clone());
        Some(made)
    }

    /// Adds to `found` the blocks from `b0` to `b1` that the ground can be in, found a part of the
    /// box at a time: a part that the ground cannot be in, by the bounds on the ground over the
    /// whole of it, has none, and a part of a few blocks is left to each block's own test
    /// ([`Planet::block_may_hold`], which these bounds only spare asking).
    fn mark_blocks(&self, b0: [i32; 3], b1: [i32; 3], found: &mut Vec<[i32; 3]>) {
        let cell = f64::from(SITE_CELL);
        let low = b0.map(|b| f64::from(b * BLOCK) * cell);
        let high = b1.map(|b| f64::from((b + 1) * BLOCK) * cell);
        let (near, far) = radii_of_box(low, high);
        let size = [0, 1, 2].map(|a| b1[a] - b0[a] + 1);
        let blocks = size[0] * size[1] * size[2];
        // Nothing grows at the origin (see `make_trees`).
        if far < cell * 2.0 {
            return;
        }
        if blocks > 1 && near >= self.sea_radius() / 2.0 {
            let (under, over) = self.ground_range(&Self::box_points(low, high), 1.0);
            let slack = 2.0;
            if far < self.shape.sea + under - slack
                || near > self.shape.sea + over + slack
                || self.shape.sea + over + slack < self.shape.sea + LAND_MIN
            {
                return;
            }
        }
        if blocks <= PRUNE_LEAF {
            for z in b0[2]..=b1[2] {
                for y in b0[1]..=b1[1] {
                    for x in b0[0]..=b1[0] {
                        found.push([x, y, z]);
                    }
                }
            }
            return;
        }
        // Halve the longest side.
        let axis = (0..3).max_by_key(|&a| size[a]).unwrap_or(0);
        let mid = b0[axis] + size[axis] / 2;
        let (mut first_hi, mut second_lo) = (b1, b0);
        first_hi[axis] = mid - 1;
        second_lo[axis] = mid;
        self.mark_blocks(b0, first_hi, found);
        self.mark_blocks(second_lo, b1, found);
    }

    /// What is known of the block at `at`, from the cache or made: a block that the ground cannot
    /// be in, by the bounds that a brick is decided by, has every cube known to be empty.
    fn block_state(&self, sites: &Sites, id: u64, at: [i32; 3]) -> State {
        if let Some(block) = sites.block(id, at) {
            return State {
                block,
                dirty: false,
            };
        }
        let none = !self.block_may_hold(at);
        let block = Block {
            planet: id,
            at,
            known: if none { !0 } else { 0 },
            empty: if none { !0 } else { 0 },
        };
        State { block, dirty: true }
    }

    /// Whether a Plant may be anchored in the block of cubes at `at` (in blocks): the ground over
    /// it, by the bounds on the Planet's ground (the detail's, the map's and the channels'), is
    /// within a cube's reach (the slack of a candidate's own test) of the block's radii.
    fn block_may_hold(&self, at: [i32; 3]) -> bool {
        let cell = f64::from(SITE_CELL);
        let low = at.map(|b| f64::from(b * BLOCK) * cell);
        let high = low.map(|c| c + f64::from(BLOCK) * cell);
        let (near, far) = radii_of_box(low, high);
        // Nothing grows at the origin (see `make_trees`), and the bounds are of directions.
        if far < cell * 2.0 {
            return false;
        }
        if near < self.sea_radius() / 2.0 {
            return true;
        }
        let corners = Self::box_points(low, high);
        let (under, over) = self.ground_range(&corners, 1.0);
        let slack = 2.0;
        !(far < self.shape.sea + under - slack
            || near > self.shape.sea + over + slack
            || self.shape.sea + over + slack < self.shape.sea + LAND_MIN)
    }

    /// Makes the Plants anchored in the cube: nothing in it depends on the order it is asked in,
    /// or on the mip level of the brick that asks.
    #[cfg(test)]
    fn make_trees(&self, cube: [i32; 3]) -> Vec<Tree> {
        self.make_plants(Layer::Trees, cube)
    }

    /// [`Planet::make_trees`] for the Plants of a `layer`.
    fn make_plants(&self, layer: Layer, cube: [i32; 3]) -> Vec<Tree> {
        let low = cube.map(|c| f64::from(c) * f64::from(SITE_CELL));
        // The origin has no direction, and nothing grows there.
        if distance(low) < f64::from(SITE_CELL) * 2.0 {
            return Vec::new();
        }
        SCRATCH.with(|scratch| {
            let cache = &mut *scratch.borrow_mut();
            // The Plants of a cube are the same whatever this thread made before it.
            cache.forget_near();
            (0..layer.slots())
                .filter_map(|slot| self.plant_candidate(layer, cube, low, slot, cache))
                .collect()
        })
    }

    /// The Plant of the candidate `slot` of the cube `cube` of sites of the `layer` (`low` its
    /// corner), if the candidate is one (see the module's text; the ground cover's has the rank
    /// that a machine's density thins by, and stands only on the Biome's own ground).
    fn plant_candidate(
        &self,
        layer: Layer,
        cube: [i32; 3],
        low: [f64; 3],
        slot: u64,
        cache: &mut detail::Cache,
    ) -> Option<Tree> {
        let mut dice = Dice {
            seed: self.map.seed()
                ^ SITE_SALT
                ^ layer.salt()
                ^ slot.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            cube,
            drawn: 0,
        };
        let cell = f64::from(SITE_CELL);
        let pick = dice.next();
        let point: [f64; 3] = std::array::from_fn(|a| low[a] + dice.next() * cell);
        let weight = dice.next();
        // The ground cover's candidate has a rank, always drawn at the same place, so that the
        // candidates that a thin machine keeps are a subset of what a full one has, bit for bit.
        let rank = (layer == Layer::Undergrowth).then(|| dice.next());
        let radius = distance(point);
        let up = point.map(|c| c / radius);
        let (near, far) = chord(up, low)?;
        // The density is the same whichever way the cube lies against up: a long chord keeps less.
        if weight * (far - near) >= cell {
            return None;
        }
        if rank.is_some_and(|rank| rank >= self.cover_density) {
            return None;
        }
        let fields = self.map.fields_at(up);
        let ground = self.shape.sea + fields.elevation;
        let slack = f64::from(DETAIL_REACH) + 2.0;
        if far < ground - slack
            || near > ground + slack
            || ground + slack < self.shape.sea + LAND_MIN
        {
            return None;
        }
        // The ground at `up` is within the detail's bounds at the map's fields of the map's
        // elevation, and the channels' of the rivers and lakes that reach it (the bounds that a
        // brick is decided by): a few metres where the ground is calm, and not the whole reach of
        // the detail. A cube that the ground cannot be in is left out here, before its height is
        // worked out (the dearest part of a candidate).
        let window = |(down, above): (f64, f64), cache: &mut detail::Cache| {
            let (under, over) = match cache
                .near(&self.map, up, 1.0)
                .map(|near| near.bounds(&[up], (fields.elevation, fields.elevation), (down, above)))
            {
                Some(b) if b.reached => (b.low, b.high),
                _ => (fields.elevation + down, fields.elevation + above),
            };
            (self.shape.sea + under - 2.0, self.shape.sea + over + 2.0)
        };
        let (under, over) = window(Detail::height_bounds_at(fields), cache);
        if far < under || near > over || over < self.shape.sea + LAND_MIN {
            return None;
        }
        let (fields, blend) = self.map.fields_and_blend_at(up);
        let table = biomes::table();
        let most = blend
            .biomes
            .iter()
            .map(|&id| {
                layer_entries(layer, table.get(id))
                    .map(|(kind, _, d)| d * kind.pack())
                    .sum::<f64>()
            })
            .fold(0.0, f64::max);
        // The least pick of any of the Biomes' chances is under the most any of them has.
        if pick >= most * 1.3 {
            return None;
        }
        // Closer still: the coarse octaves of the detail as they are at `up`, and only the fine
        // ones as their bounds, a few metres, before the whole height is worked out.
        let (under, over) = window(
            self.detail.height_bounds_near(up, 1.0, fields, cache),
            cache,
        );
        if far < under || near > over || over < self.shape.sea + LAND_MIN {
            return None;
        }
        let spot = self.plant_spot_with(up, fields, &blend, Some(low), cache)?;
        let anchor = spot.anchor;
        if (0..3).any(|a| anchor[a] < low[a] || anchor[a] >= low[a] + cell) {
            return None;
        }
        // Cover stands on the Biome's own ground, not on snow, a bank or steep bare rock.
        if layer == Layer::Undergrowth && (!spot.own || spot.snowy) {
            return None;
        }
        let row = table.get(spot.biome);
        let entries: Vec<(Kind, Mode, f64)> = layer_entries(layer, row).collect();
        let chance = |kind: Kind, mode: Mode, density: f64| {
            density
                * kind.pack()
                * match mode {
                    Mode::Copse => self.copse_share(anchor),
                    Mode::Drift => self.drift_share(anchor, DRIFT_SALT, DRIFT_CELL, DRIFT_FROM),
                    Mode::Patch => self.drift_share(anchor, PATCH_SALT, PATCH_CELL, PATCH_FROM),
                    _ => 1.0,
                }
        };
        let total: f64 = entries
            .iter()
            .map(|&(kind, mode, density)| chance(kind, mode, density))
            .sum();
        if pick >= total.min(1.0) {
            return None;
        }
        // The chances can add to more than one where a Biome is dense: the pick still accepts
        // every candidate then, and the kind is drawn in proportion to its chance.
        let sel = if total > 1.0 {
            dice.next() * total
        } else {
            pick
        };
        let mut acc = 0.0;
        for (kind, mode, density) in entries {
            acc += chance(kind, mode, density);
            if sel >= acc {
                continue;
            }
            // This entry's: the place must be one it grows in.
            if spot.slope > kind.max_slope() {
                return None;
            }
            if mode == Mode::Riparian && !self.by_water(up) {
                return None;
            }
            if spot.snowy && kind == Kind::Cactus {
                return None;
            }
            return Some(self.grow(kind, &spot, &mut dice));
        }
        None
    }

    /// The share of a copse's chance at `anchor`: all of it in a patch of the noise, and a few
    /// lone trees outside.
    fn copse_share(&self, anchor: [f64; 3]) -> f64 {
        let at = anchor.map(|c| c.round() as i32);
        let n = crate::value_noise(self.map.seed() ^ COPSE_SALT, at, COPSE_CELL, &mut None);
        if 0.5 + 0.5 * n > COPSE_FROM + 0.5 {
            1.0
        } else {
            LONE
        }
    }

    /// The share of a flower's or a mushroom's chance at `anchor`: all of it in a drift (or patch) of
    /// the noise of `salt`, `cell` Voxels wide, where the noise is over `from`, and [`STRAY`] of it
    /// outside.
    fn drift_share(&self, anchor: [f64; 3], salt: u64, cell: i32, from: f64) -> f64 {
        let at = anchor.map(|c| c.round() as i32);
        let n = crate::value_noise(self.map.seed() ^ salt, at, cell, &mut None);
        if n > from { 1.0 } else { STRAY }
    }

    /// Whether the direction `up` is within [`BAND`] metres of the water of a river or a lake.
    fn by_water(&self, up: [f64; 3]) -> bool {
        Near::build(&self.map, &[up], 1.0).is_some_and(|near| near.within(up, BAND))
    }

    /// Grows the Plant of `kind` at `spot` from `dice`.
    fn grow(&self, kind: Kind, spot: &Spot, dice: &mut Dice) -> Tree {
        // Leaves are yellower in a dry Climate: a draw against how dry the place is.
        let dry = ((0.65 - spot.moisture) / 0.35).clamp(0.0, 1.0);
        let yellow = dice.next() < dry;
        let flower = if kind.layer() == Layer::Undergrowth {
            dice.next()
        } else {
            0.0
        };
        let leaf = kind.leaf().map(|m| {
            if matches!(kind, Kind::Broadleaf | Kind::Bush) && yellow {
                DRY_LEAVES
            } else if kind == Kind::Shrub && yellow {
                SAVANNA_LEAVES
            } else {
                m
            }
        });
        // The colour of a clump of flowers and the caps of a clump of mushrooms are one draw.
        let leaf = leaf.or(match kind {
            Kind::Flowers => Some(cover::flower_of(flower)),
            Kind::Mushroom => Some(cover::cap_of(flower)),
            _ => None,
        });
        let log = (kind == Kind::Log && dice.next() < 0.7).then(|| {
            let half = dice.between((1.5, 4.0));
            let (x, y) = (dice.between((-1.0, 1.0)), dice.between((-1.0, 1.0)));
            let n = (x * x + y * y).sqrt().max(1e-6);
            let heading = [x / n, y / n];
            (half, heading, self.log_rise(spot, heading, half))
        });
        let extra = match log {
            Some((half, heading, rise)) => Extra::Log(half, heading, rise),
            None if kind.layer() == Layer::Undergrowth => Extra::Tilt(self.ground_tilt(spot)),
            None => Extra::Nothing,
        };
        Tree::new(spot.anchor, spot.up, kind, spot.snowy, leaf, dice, extra)
    }

    /// How much the ground rises along the frame's ahead and across at the clump of cover at `spot`,
    /// a metre a metre, from the ground a metre and a half away (none on ground that the map says is
    /// nearly flat, and no more than 0.4 either way: a steeper clump has a smaller scatter, see
    /// `cover::Builder::spread`).
    fn ground_tilt(&self, spot: &Spot) -> [f64; 2] {
        if spot.slope < FLAT {
            return [0.0; 2];
        }
        let (ahead, aside) = tangents(spot.up);
        let here = self.ground_height(spot.anchor);
        let probe = |way: [f64; 3]| {
            let rise = self.ground_height(plus(spot.anchor, way, PROBE * M)) - here;
            (rise / (PROBE * M)).clamp(-0.4, 0.4)
        };
        [probe(ahead), probe(aside)]
    }

    /// How far, in metres, the ground is higher at the far end of a log than at its near end: the
    /// log lies along `heading` (in the frame's ahead and across), `half` metres either way from
    /// its middle, and its ends follow the ground's slope, within a metre (so it is a lean, not a
    /// ramp).
    fn log_rise(&self, spot: &Spot, heading: [f64; 2], half: f64) -> f64 {
        let (ahead, aside) = tangents(spot.up);
        let along = plus(
            [
                ahead[0] * heading[0],
                ahead[1] * heading[0],
                ahead[2] * heading[0],
            ],
            aside,
            heading[1],
        );
        let at = |d: f64| self.ground_height(plus(spot.anchor, along, d * half * M));
        ((at(1.0) - at(-1.0)) / M).clamp(-1.0, 1.0)
    }

    /// Whether a Plant may reach the box from `low` to `high`: the box widened by [`UP_REACH`], the
    /// most that a Plant is high, is over a country that has Plants (`plant_country`).
    #[cfg(test)]
    fn plants_may_reach(&self, low: [f64; 3], high: [f64; 3]) -> bool {
        self.layer_may_reach(Layer::Trees, low, high)
    }

    /// [`Planet::plants_may_reach`] for the Plants of a `layer`: the box widened by the layer's
    /// own reach, over a country that has any.
    fn layer_may_reach(&self, layer: Layer, low: [f64; 3], high: [f64; 3]) -> bool {
        let up = layer.reach().up;
        let (wide_low, wide_high) = (low.map(|c| c - up), high.map(|c| c + up));
        self.country(layer, &Self::box_points(wide_low, wide_high))
    }

    /// The last level with the shapes of a `layer`'s Plants on this Planet.
    fn layer_levels(&self, layer: Layer) -> usize {
        match layer {
            Layer::Trees => self.plant_levels,
            Layer::Undergrowth => COVER_MAX_LEVEL,
        }
    }

    /// The Plants whose bound can reach a Voxel of the brick of mip `level` in the box from `low`
    /// to `high` (the Voxels sampled), in the order of the cubes of sites and of each cube's list.
    #[cfg(test)]
    pub(super) fn trees_reaching(
        &self,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        self.plants_reaching(Layer::Trees, level, low, high)
    }

    /// [`Planet::trees_reaching`] for the Plants of a `layer`.
    fn plants_reaching(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> Vec<Arc<Vec<Tree>>> {
        let size = f64::from(1u32 << level);
        let (lo, hi) = Self::plant_box(layer, low, high, size);
        self.plants_in_box(layer, lo, hi)
    }

    /// The box of cubes that can hold the anchor of a Plant with a Voxel in the box from `low` to
    /// `high` at a level of Voxels `size` wide: the Plant is up to [`UP_REACH`] above its anchor
    /// along the way up and [`SIDE_REACH`] to its side, so the box is the one swept by the
    /// cylinder along up, at each corner (and more for how much up turns across the box).
    /// [`Planet::plant_box`] for the Plants of a `layer`, by the layer's reach.
    fn plant_box(layer: Layer, low: [f64; 3], high: [f64; 3], size: f64) -> ([f64; 3], [f64; 3]) {
        let reach = layer.reach();
        let (up_reach, side_reach, down_reach) = (
            reach.up + 1.5 * size,
            reach.side + 1.5 * size,
            reach.down + 1.5 * size,
        );
        let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) / 2.0);
        let half = distance(std::array::from_fn(|a| (high[a] - low[a]) / 2.0));
        let near = (distance(centre) - half).max(1.0);
        // Up turns by at most this many radians across the box, so it moves the top of a Plant
        // by this much of its height.
        let turn = (half / near).min(2.0);
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for i in 0..8 {
            let corner: [f64; 3] =
                std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] });
            let up = unit(corner).unwrap_or([0.0, 1.0, 0.0]);
            for a in 0..3 {
                let lateral = (1.0 - up[a] * up[a]).max(0.0).sqrt() * side_reach;
                // The anchor is `t` below the point along up, for t from -down to up_reach.
                let (t_lo, t_hi) = (-down_reach * up[a], up_reach * up[a]);
                lo[a] = lo[a].min(corner[a] - t_lo.max(t_hi) - lateral);
                hi[a] = hi[a].max(corner[a] - t_lo.min(t_hi) + lateral);
            }
        }
        let margin = up_reach * turn;
        (lo.map(|c| c - margin), hi.map(|c| c + margin))
    }

    /// How far above the ground a Voxel of the brick or box from `low` to `high` of mip `level`
    /// may be and still be a Plant's: the most that a Plant with a Voxel there is high, and 0 if
    /// none can be. A brick of a level with shapes, in a country with Plants, within reach of one.
    pub(super) fn tree_reach(&self, level: usize, low: [f64; 3], high: [f64; 3]) -> f64 {
        self.plant_reach(Layer::Trees, level, low, high)
    }

    /// [`Planet::tree_reach`] for the Plants of a `layer`: the layer's own up reach.
    pub(super) fn plant_reach(
        &self,
        layer: Layer,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> f64 {
        if !self.plants || level > self.layer_levels(layer) {
            return 0.0;
        }
        let size = f64::from(1u32 << level);
        if !self.layer_may_reach(layer, low, high) {
            return 0.0;
        }
        let (near_low, near_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let (lo, hi) = Self::plant_box(layer, low, high, size);
        let blocks: usize = (0..3)
            .map(|a| (block_of(cube_of(hi[a])) - block_of(cube_of(lo[a])) + 1) as usize)
            .product();
        // A wide box is read a block at a time up to the first Plant that reaches it; a narrow
        // one is a few blocks, and is read whole.
        let reached = if blocks > PRUNE_FROM {
            self.any_plant_in_box(layer, lo, hi, |t| t.reaches(near_low, near_high, size))
        } else {
            self.plants_in_box(layer, lo, hi)
                .iter()
                .flat_map(|cube| cube.iter())
                .any(|t| t.reaches(near_low, near_high, size))
        };
        if reached { layer.reach().up } else { 0.0 }
    }

    /// [`Planet::tree_reach`], worked out from every Plant that can reach the box (the test's
    /// answer for it).
    #[cfg(test)]
    pub(super) fn tree_reach_of_every_tree(
        &self,
        level: usize,
        low: [f64; 3],
        high: [f64; 3],
    ) -> f64 {
        if !self.plants || level > self.plant_levels {
            return 0.0;
        }
        let size = f64::from(1u32 << level);
        if !self.plants_may_reach(low, high) {
            return 0.0;
        }
        let (near_low, near_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let reached = self
            .trees_reaching(level, low, high)
            .iter()
            .flat_map(|cube| cube.iter())
            .any(|t| t.reaches(near_low, near_high, size));
        if reached { UP_REACH } else { 0.0 }
    }

    /// Makes plant of the air Voxels of `brick`, the brick at `coord` of mip `level`, that a Plant
    /// has: the middle of a Voxel of the brick is in one. Does nothing above [`MAX_LEVEL`], or
    /// where no Plant is within reach: only air Voxels change.
    pub(super) fn plant_trees(&self, level: usize, coord: BrickCoord, brick: &mut Brick) {
        self.plant_layer(Layer::Trees, level, coord, brick);
    }

    /// [`Planet::plant_trees`] for the Plants of a `layer`: the ground cover is made after the
    /// trees, in the air that they leave.
    pub(super) fn plant_layer(
        &self,
        layer: Layer,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        if !self.plants || level > self.layer_levels(layer) {
            return;
        }
        let samples = Samples::new(level, coord);
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let (near, far) = samples.radii();
        if near >= f64::from(self.shape.max) || far < f64::from(self.shape.interior) {
            return;
        }
        if !self.layer_may_reach(layer, low, high) {
            return;
        }
        let size = samples.size;
        let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let cubes = self.plants_reaching(layer, level, low, high);
        let near: Vec<&Tree> = cubes
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| t.reaches(reach_low, reach_high, size))
            .collect();
        let mut live = Vec::new();
        let mut claimed = [None; 512];
        let mut occupied = brick.solid_mask();
        let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
        for &tree in &near {
            tree.shapes_in(low, high, size, &mut live);
            if live.is_empty() {
                continue;
            }
            // The Voxels that the tree's bound can touch.
            let reach = tree.bound + 1.5 * size;
            let range = |c: f64, margin: f64, a: usize| {
                let first = ((c - margin - samples.first[a]) / size).ceil();
                let last = ((c + margin - samples.first[a]) / size).floor();
                (first.max(0.0) as i32, last.clamp(-1.0, 7.0) as i32)
            };
            let bound = [0, 1, 2].map(|a| range(tree.anchor[a], reach, a));
            // The shapes in order, each over the Voxels in its own sphere (a part is at most a
            // Voxel and a half further out than the sphere that holds it at level 0, see
            // `Shape::sphere`): a Voxel is the first shape's that has it, as it is when each Voxel
            // asks the shapes in turn, and most Voxels are in none of a crown's hundreds of shapes.
            claimed.fill(None);
            for &k in &live {
                let prim = &tree.prims[k];
                let (c, r) = prim.sphere;
                let margin = r + 2.0 * size;
                let [sx, sy, sz] = [0, 1, 2].map(|a| {
                    let own = range(c[a], margin, a);
                    (own.0.max(bound[a].0), own.1.min(bound[a].1))
                });
                for z in sz.0..=sz.1 {
                    for y in sy.0..=sy.1 {
                        for x in sx.0..=sx.1 {
                            let at = (x + 8 * y + 64 * z) as usize;
                            let local = [x as u8, y as u8, z as u8];
                            if claimed[at].is_some() || occupied[at / 64] >> (at % 64) & 1 != 0 {
                                continue;
                            }
                            let p = samples.at(local);
                            let d = minus(p, tree.anchor);
                            if dot(d, d) > reach * reach {
                                continue;
                            }
                            if tree.prim_has(prim, p, size) {
                                claimed[at] = Some((prim.material, prim.leaf));
                            }
                        }
                    }
                }
            }
            for (at, claim) in claimed.iter().enumerate() {
                let Some(claim) = *claim else { continue };
                let local = [(at & 7) as u8, (at >> 3 & 7) as u8, (at >> 6) as u8];
                let covered = |above| covered_by_other(&near, tree, above, size);
                let material = tree.with_snow(&live, samples.at(local), size, claim, &covered);
                add_mask(&mut masks, at, material);
                occupied[at / 64] |= 1 << (at % 64);
            }
        }
        brick.fill_masks(&masks);
    }

    /// The Material of the Plant that `point` is in, a Voxel `size` Voxels wide (see
    /// [`Planet::terrain_sized`] for the terrain): `None` if it is in none. Level 0 is `size` 1.
    pub fn plant_at(&self, point: [f64; 3], size: f64) -> Option<Material> {
        self.plant_in(Layer::Trees, point, size)
            .or_else(|| self.plant_in(Layer::Undergrowth, point, size))
    }

    /// Whether the Voxel `size` wide sampled at `point` is ground cover's (#273): a clump has it
    /// and no tree does (the cover is made after the trees, in the air they leave). `false` above
    /// [`COVER_MAX_LEVEL`], which has no cover: the test of a stand-in that is too coarse to have a
    /// bush reads it.
    pub fn cover_at(&self, point: [f64; 3], size: f64) -> bool {
        self.plant_in(Layer::Trees, point, size).is_none()
            && self.plant_in(Layer::Undergrowth, point, size).is_some()
    }

    /// [`Planet::plant_at`] for the Plants of one `layer` (the ground cover is under the trees: air
    /// that no tree has).
    pub(super) fn plant_in(&self, layer: Layer, point: [f64; 3], size: f64) -> Option<Material> {
        if !self.plants || !(1.0..=f64::from(1u32 << self.layer_levels(layer))).contains(&size) {
            return None;
        }
        if !self.layer_may_reach(layer, point, point) {
            return None;
        }
        let (box_low, box_high) = Self::plant_box(layer, point, point, size);
        let cubes = self.plants_in_box(layer, box_low, box_high);
        let trees: Vec<&Tree> = cubes.iter().flat_map(|cube| cube.iter()).collect();
        trees.iter().find_map(|t| {
            t.material_with(point, size, &|above| {
                covered_by_other(&trees, t, above, size)
            })
        })
    }

    /// The Plants whose anchor is in the box from `low` to `high`, in the order of the cubes of
    /// sites (x fastest, then y, then z) and of the cube's list: for the tools that look for
    /// one and the tests.
    pub fn plant_sites(&self, low: [f64; 3], high: [f64; 3]) -> Vec<PlantSite> {
        self.layer_sites(Layer::Trees, low, high)
    }

    /// The clumps of ground cover whose anchor is in the box, as [`Planet::plant_sites`] has the
    /// trees: for the tools and the tests.
    pub fn cover_sites(&self, low: [f64; 3], high: [f64; 3]) -> Vec<PlantSite> {
        self.layer_sites(Layer::Undergrowth, low, high)
    }

    fn layer_sites(&self, layer: Layer, low: [f64; 3], high: [f64; 3]) -> Vec<PlantSite> {
        self.plants_in_box(layer, low, high)
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| (0..3).all(|a| t.anchor[a] >= low[a] && t.anchor[a] <= high[a]))
            .map(Tree::site)
            .collect()
    }

    /// The Material that a coarse ground Voxel takes where the canopy covers more than half the
    /// ground (see the module's text): `None` at the levels that have Plants' shapes, and where
    /// the ground at `point` is not the Biome's own surface, or too steep for its trees. `size` is
    /// the Voxel's width, `radius` the point's distance from the centre and `surface` the Material
    /// that the Voxel has without the tint.
    pub(super) fn canopy_tint(
        &self,
        point: [f64; 3],
        radius: f64,
        size: f64,
        surface: Material,
        cache: &mut detail::Cache,
    ) -> Option<Material> {
        if !self.plants || size <= f64::from(1u32 << self.plant_levels) {
            return None;
        }
        let (_, blend) = self.map.fields_and_blend_at(point);
        let mut column = Column::new(
            &blend,
            &self.mixer,
            point,
            radius,
            size,
            self.shape.sea.max(radius) - self.shape.sea,
            false,
            None,
            cache,
        );
        let biome = column.biome();
        let row = biomes::table().get(biome);
        let kind = canopy_of(row)?;
        // Only the Biome's own ground: snow, water, bedrock and banks stay what they are. And only
        // where the canopy's own kind grows (`Kind::max_slope`), as the levels with shapes do: a
        // slope that is bare at level 8 is not green at level 9.
        if surface != row.surface || blend.slope > kind.max_slope() {
            return None;
        }
        kind.leaf()
    }

    /// FNV-1a hash of the Plants whose anchor is in the box from `low` to `high`, bit for bit
    /// (their anchors, kinds and every shape), in the order of [`Planet::plant_sites`]: what the
    /// golden test holds the placement and the growers to, on every platform.
    pub fn plants_hash(&self, low: [f64; 3], high: [f64; 3]) -> u64 {
        self.layer_hash(Layer::Trees, low, high)
    }

    /// [`Planet::plants_hash`] of the clumps of ground cover: what the golden test holds the cover's
    /// placement, growers and Materials to.
    pub fn cover_hash(&self, low: [f64; 3], high: [f64; 3]) -> u64 {
        self.layer_hash(Layer::Undergrowth, low, high)
    }

    fn layer_hash(&self, layer: Layer, low: [f64; 3], high: [f64; 3]) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed =
            |byte: u8| hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
        for tree in self
            .plants_in_box(layer, low, high)
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| (0..3).all(|a| t.anchor[a] >= low[a] && t.anchor[a] <= high[a]))
        {
            let mut numbers: Vec<f64> = tree.anchor.to_vec();
            numbers.push(tree.bound);
            numbers.push(tree.shell);
            if matches!(
                tree.kind,
                Kind::Conifer | Kind::Broadleaf | Kind::Jungle | Kind::Savanna
            ) {
                numbers.extend(tree.yaw);
            }
            for prim in &tree.prims {
                numbers.push(prim.width);
                match prim.shape {
                    Shape::Limb { a, ab, ra, rb, .. } => {
                        numbers.extend(a.into_iter().chain(ab).chain([ra, rb]));
                    }
                    Shape::Blob { c, r } => numbers.extend(c.into_iter().chain(r)),
                    Shape::Cone {
                        base,
                        height,
                        radius,
                    } => numbers.extend(base.into_iter().chain([height, radius])),
                }
            }
            for n in numbers {
                n.to_bits().to_le_bytes().into_iter().for_each(&mut feed);
            }
            for byte in [tree.kind as u8, u8::from(tree.snowy)] {
                feed(byte);
            }
            for prim in &tree.prims {
                prim.material
                    .0
                    .to_le_bytes()
                    .into_iter()
                    .for_each(&mut feed);
            }
        }
        hash
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::planet::tests::planet;
    use brick_store::VoxelCoord;
    use std::sync::OnceLock;

    /// The directions of up to `n` texels of land of the test Planet whose Biome is `name`,
    /// spread over the Planet.
    pub(in crate::planet) fn texels_of(name: &str, n: usize) -> Vec<[f64; 3]> {
        let map = planet().map();
        let id = biomes::table().find(name).expect(name);
        let mut found = Vec::new();
        for face in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(face, i, j);
                    if t.biome == id && t.elevation > 8 {
                        found.push(map.texel_direction(face, i, j));
                    }
                }
            }
        }
        let step = (found.len() / n.max(1)).max(1);
        found.into_iter().step_by(step).take(n).collect()
    }

    /// A box of `half` Voxels round the ground in the direction `up`.
    pub(in crate::planet) fn box_at(up: [f64; 3], half: f64) -> ([f64; 3], [f64; 3]) {
        let planet = planet();
        let at = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
        (at.map(|c| c - half), at.map(|c| c + half))
    }

    /// The Biomes the tests look in: forests, the dry ones with their riparian trees and cacti,
    /// the snowy conifers and the meadows' copses.
    const COUNTRIES: [&str; 10] = [
        "Temperate forest",
        "Jungle",
        "Boreal valley",
        "Savanna",
        "Meadow",
        "Desert dunes",
        "Snowy plains",
        "Wetlands",
        "Sandstone valley",
        "Lush valley",
    ];

    /// Where the test Planet has Plants: boxes round texels of the Biomes of [`COUNTRIES`], and
    /// the Plants anchored in them.
    pub(in crate::planet) struct Scan {
        pub boxes: Vec<([f64; 3], [f64; 3])>,
        pub sites: Vec<PlantSite>,
    }

    pub(in crate::planet) fn scan() -> &'static Scan {
        static SCAN: OnceLock<Scan> = OnceLock::new();
        SCAN.get_or_init(|| {
            let (mut boxes, mut sites) = (Vec::new(), Vec::new());
            for name in COUNTRIES {
                for up in texels_of(name, 3) {
                    let (low, high) = box_at(up, 1280.0);
                    sites.extend(planet().plant_sites(low, high));
                    boxes.push((low, high));
                }
            }
            Scan { boxes, sites }
        })
    }

    fn kind_count(kind: Kind) -> usize {
        scan().sites.iter().filter(|s| s.kind == kind).count()
    }

    /// The brick of mip `level` that holds `point`.
    fn brick_of(point: [f64; 3], level: usize) -> BrickCoord {
        let mut coord = VoxelCoord(point.map(|c| c.round() as i32)).brick();
        for _ in 0..level {
            coord = coord.parent();
        }
        coord
    }

    /// A point on a site's trunk, a metre above the anchor.
    fn on_trunk(site: &PlantSite) -> [f64; 3] {
        plus(site.anchor, site.up, M)
    }

    /// Every Plant of the scan, made again, with its sites, for the tests that look inside.
    fn trees() -> Vec<Tree> {
        scan()
            .boxes
            .iter()
            .flat_map(|&(low, high)| planet().trees_in_box(low, high))
            .flat_map(|cube| cube.iter().cloned().collect::<Vec<_>>())
            .collect()
    }

    #[test]
    fn the_kind_names_are_parsed_and_the_materials_are_the_files() {
        for name in KIND_NAMES {
            assert!(Kind::parse(name).is_some(), "{name}");
        }
        assert!(Kind::parse("oak").is_none());
        let by_name = |name: &str| {
            Material(
                materials::MaterialTable::built_in()
                    .by_name(name)
                    .unwrap()
                    .id,
            )
        };
        assert_eq!(BARK, by_name("bark"));
        assert_eq!(WOOD, by_name("wood"));
        assert_eq!(LEAVES, by_name("leaves"));
        assert_eq!(CACTUS, by_name("cactus"));
        assert_eq!(CONIFER_NEEDLES, by_name("conifer needles"));
        assert_eq!(JUNGLE_LEAVES, by_name("jungle leaves"));
        assert_eq!(SAVANNA_LEAVES, by_name("savanna leaves"));
        assert_eq!(DRY_LEAVES, by_name("dry leaves"));
        assert_eq!(SNOW, by_name("snow"));
        for leaf in LEAF_MATERIALS {
            assert!(materials::MaterialTable::walk_through(leaf), "{leaf:?}");
        }
        for solid in [BARK, WOOD, CACTUS] {
            assert!(!materials::MaterialTable::walk_through(solid), "{solid:?}");
        }
    }

    #[test]
    fn every_kind_of_plant_grows_in_the_biomes_that_list_it() {
        for kind in [
            Kind::Conifer,
            Kind::Broadleaf,
            Kind::Jungle,
            Kind::Savanna,
            Kind::Cactus,
            Kind::Log,
        ] {
            assert!(kind_count(kind) > 0, "{kind:?} is in no box of the scan");
        }
    }

    #[test]
    fn no_plant_is_higher_or_wider_than_the_reach_or_has_a_voxel_past_its_bound() {
        let sites = &scan().sites;
        assert!(sites.len() > 1000, "{}", sites.len());
        for site in sites {
            assert!(site.height <= UP_REACH, "{site:?}");
            assert!(site.width <= SIDE_REACH, "{site:?}");
            assert!(site.bound >= site.height.max(site.width) - 1.0, "{site:?}");
        }
        // The bound is where the Voxels are: no part of a tree is further, at any level.
        for tree in trees().iter().step_by(7) {
            let gap = 2.0 * tree.bound + 8.0;
            for level in [0, 1, 3, 5, 7] {
                let size = f64::from(1u32 << level);
                let steps = (gap / (size * 4.0)).ceil() as i32;
                for k in 0..steps.pow(3).min(40_000) {
                    let (i, j, h) = (k % steps, k / steps % steps, k / steps / steps);
                    let local = [i, j, h].map(|c| (f64::from(c) + 0.5) * size * 4.0 - gap / 2.0);
                    let point = plus(
                        plus(
                            plus(tree.anchor, tree.frame[0], local[0]),
                            tree.frame[1],
                            local[1],
                        ),
                        tree.frame[2],
                        local[2] + gap / 2.0 - 4.0,
                    );
                    if tree.parts(point, size).is_some() {
                        let d = distance(minus(point, tree.anchor));
                        assert!(
                            d <= tree.bound + 1.5 * size,
                            "{:?} level {level}: {d} beyond {}",
                            tree.kind,
                            tree.bound
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_plant_only_fills_air() {
        let planet = planet();
        let (mut plant, mut bricks) = (0, 0);
        for site in scan().sites.iter().step_by(40) {
            for level in [0, 2] {
                let coord = brick_of(on_trunk(site), level);
                let made = planet.generate(level, coord);
                let terrain = planet.terrain(level, coord);
                bricks += 1;
                for z in 0..8u8 {
                    for y in 0..8u8 {
                        for x in 0..8u8 {
                            let local = [x, y, z];
                            match terrain.get(local) {
                                Some(m) => assert_eq!(made.get(local), Some(m)),
                                None => plant += usize::from(made.get(local).is_some()),
                            }
                        }
                    }
                }
            }
        }
        assert!(
            bricks > 30 && plant > 1000,
            "{bricks} bricks, {plant} Voxels"
        );
    }

    /// A part is within a sphere that holds it at level 0, and a margin of two Voxels of any
    /// level: what `plant_trees` goes through a shape's Voxels by.
    #[test]
    fn a_shape_has_no_point_further_than_two_voxels_from_its_sphere() {
        let mut had = 0;
        for tree in trees().iter().step_by(4) {
            for level in 0..=MAX_LEVEL {
                let size = f64::from(1u32 << level);
                for prim in tree.prims.iter().step_by(3) {
                    let (c, r) = prim.sphere;
                    // A box of points round the sphere, at the step of the level and a part of it.
                    let reach = r + 4.0 * size;
                    let step = (size * 0.7).max(reach / 24.0);
                    let n = (2.0 * reach / step) as i32;
                    for k in 0..=n * n * n {
                        let at = [k % (n + 1), k / (n + 1) % (n + 1), k / ((n + 1) * (n + 1))];
                        let p: [f64; 3] =
                            std::array::from_fn(|a| c[a] - reach + f64::from(at[a]) * step);
                        if tree.depth(prim, p, size).is_some() {
                            had += 1;
                            let away = distance(minus(p, c));
                            assert!(
                                away <= r + 2.0 * size,
                                "{:?} level {level}: {away} from the centre, radius {r}",
                                tree.kind
                            );
                        }
                    }
                }
            }
        }
        assert!(had > 1000, "{had}");
    }

    /// `plant_trees` goes through the shapes' Voxels; a Voxel is still what it is when it asks every
    /// Plant in turn (`plant_at`, which has no list of shapes and no ranges).
    #[test]
    fn the_bricks_with_plants_have_the_voxels_that_each_asks_of_the_plants() {
        let planet = planet();
        let bare = planet.clone().without_plants();
        let (mut plant, mut checked) = (0, 0);
        for site in scan().sites.iter().step_by(37) {
            for level in 0..=MAX_LEVEL {
                // The brick on the trunk, and the ones round the crown above it.
                for lift in [1.0, 0.4 * site.height, 0.8 * site.height] {
                    let point = plus(site.anchor, site.up, lift);
                    let coord = brick_of(point, level);
                    let with = if level == 0 {
                        planet.brick(coord)
                    } else {
                        planet.coarse_brick(level, coord)
                    };
                    let without = if level == 0 {
                        bare.brick(coord)
                    } else {
                        bare.coarse_brick(level, coord)
                    };
                    let samples = Samples::new(level, coord);
                    let size = samples.size;
                    for z in 0..8u8 {
                        for y in 0..8u8 {
                            for x in 0..8u8 {
                                let local = [x, y, z];
                                if without.get(local).is_some() {
                                    assert_eq!(with.get(local), without.get(local));
                                    continue;
                                }
                                checked += 1;
                                let want = planet.plant_at(samples.at(local), size);
                                assert_eq!(with.get(local), want, "{coord:?} {local:?} {level}");
                                plant += usize::from(want.is_some());
                            }
                        }
                    }
                }
            }
        }
        assert!(plant > 2000 && checked > plant, "{plant} of {checked}");
    }

    #[test]
    fn a_voxel_is_what_its_brick_says_in_the_bricks_with_plants() {
        let planet = planet();
        let mut plant = 0;
        for site in scan().sites.iter().step_by(150) {
            let coord = brick_of(on_trunk(site), 0);
            let brick = planet.brick(coord);
            for z in 0..8u8 {
                for y in 0..8u8 {
                    for x in 0..8u8 {
                        let local = [x, y, z];
                        let voxel = coord.voxel(local);
                        assert_eq!(brick.get(local), planet.voxel(voxel), "{coord:?} {local:?}");
                        plant += usize::from(brick.get(local).is_some_and(|m| {
                            m == BARK || m == CACTUS || LEAF_MATERIALS.contains(&m)
                        }));
                    }
                }
            }
        }
        assert!(plant > 200, "{plant}");
    }

    #[test]
    fn the_plants_are_the_same_from_a_fresh_thread_and_a_warm_cache() {
        let planet = planet();
        let (low, high) = scan().boxes[3];
        let first = planet.plants_hash(low, high);
        assert_ne!(first, planets_hash_of_nothing());
        let again = planet.plants_hash(low, high);
        let fresh =
            std::thread::scope(|s| s.spawn(|| planet.plants_hash(low, high)).join().unwrap());
        assert_eq!(first, again);
        assert_eq!(first, fresh);
        // And the sites asked of a box in two halves are those of the whole.
        let mid = (low[0] + high[0]) / 2.0;
        let (a, b) = (
            planet.plant_sites(low, [mid, high[1], high[2]]),
            planet.plant_sites([mid, low[1], low[2]], high),
        );
        let whole = planet.plant_sites(low, high);
        assert!(whole.len() > 50);
        assert_eq!(a.len() + b.len(), whole.len());
    }

    /// The cubes with Plants of the box, made one by one with nothing kept and no block's bounds:
    /// what the cache and the blocks must give back.
    fn every_cube_of(planet: &Planet, low: [f64; 3], high: [f64; 3]) -> Vec<Vec<PlantSite>> {
        let (first, last) = (low.map(cube_of), high.map(cube_of));
        let mut found = Vec::new();
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    let made = planet.make_trees([x, y, z]);
                    if !made.is_empty() {
                        found.push(made.iter().map(Tree::site).collect());
                    }
                }
            }
        }
        found
    }

    #[test]
    fn the_blocks_leave_out_no_cube_that_has_a_plant() {
        let planet = planet();
        let mut with_trees = 0;
        // Boxes round the ground of every country, and tall ones that are mostly air and rock:
        // the blocks that the ground's bounds rule out are only cubes without Plants.
        for (k, &(low, high)) in scan().boxes.iter().enumerate() {
            let tall = if k % 3 == 0 { 4000.0 } else { 0.0 };
            let (low, high) = (low.map(|c| c - tall), high.map(|c| c + tall));
            let want = every_cube_of(planet, low, high);
            let got: Vec<Vec<PlantSite>> = planet
                .trees_in_box(low, high)
                .iter()
                .map(|cube| cube.iter().map(Tree::site).collect())
                .collect();
            assert_eq!(got, want, "box {k}");
            // And again, from the cache.
            let again: Vec<Vec<PlantSite>> = planet
                .trees_in_box(low, high)
                .iter()
                .map(|cube| cube.iter().map(Tree::site).collect())
                .collect();
            assert_eq!(again, want, "box {k}, kept");
            with_trees += want.len();
        }
        assert!(with_trees > 500, "{with_trees} cubes with Plants");
    }

    #[test]
    fn a_wide_box_has_the_same_cubes_whether_or_not_its_blocks_are_found_a_part_at_a_time() {
        let planet = planet();
        let sites = |cubes: Vec<Arc<Vec<Tree>>>| -> Vec<Vec<PlantSite>> {
            cubes
                .iter()
                .map(|c| c.iter().map(Tree::site).collect())
                .collect()
        };
        let (mut wide, mut cubes) = (0, 0);
        for (k, &(low, high)) in scan().boxes.iter().enumerate() {
            for grown in [100.0, 600.0, 1500.0, 5000.0] {
                let (low, high) = (low.map(|c| c - grown), high.map(|c| c + grown));
                // A cache of each, so that neither reads what the other has made.
                let (a, b) = (
                    Sites::new(SiteBudget::of(&machine::profile())),
                    Sites::new(SiteBudget::of(&machine::profile())),
                );
                let got = sites(planet.trees_in_box_pruned(&a, low, high, true));
                let want = sites(planet.trees_in_box_pruned(&b, low, high, false));
                assert_eq!(got, want, "box {k} grown by {grown}");
                // And again, from the cache the part-at-a-time search left.
                assert_eq!(
                    sites(planet.trees_in_box_pruned(&a, low, high, true)),
                    got,
                    "box {k} grown by {grown}, kept"
                );
                wide += 1;
                cubes += want.len();
            }
        }
        assert!(wide > 20 && cubes > 500, "{wide} boxes, {cubes} cubes");
    }

    #[test]
    fn the_plants_of_a_cube_are_the_same_to_the_last_digit_in_whatever_order_cubes_are_made() {
        let planet = planet();
        let (low, high) = scan().boxes[5];
        let (low, high) = (low.map(|c| c - 600.0), high.map(|c| c + 600.0));
        let (first, last) = (low.map(cube_of), high.map(cube_of));
        let mut cubes = Vec::new();
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    cubes.push([x, y, z]);
                }
            }
        }
        SCRATCH.with(|s| *s.borrow_mut() = detail::Cache::default());
        let fwd: Vec<Vec<[f64; 3]>> = cubes
            .iter()
            .map(|&c| planet.make_trees(c).iter().map(|t| t.anchor).collect())
            .collect();
        SCRATCH.with(|s| *s.borrow_mut() = detail::Cache::default());
        let back: Vec<Vec<[f64; 3]>> = cubes
            .iter()
            .rev()
            .map(|&c| planet.make_trees(c).iter().map(|t| t.anchor).collect())
            .collect();
        let diff = (0..cubes.len())
            .filter(|&i| fwd[i] != back[cubes.len() - 1 - i])
            .count();
        let with_trees = fwd.iter().filter(|f| !f.is_empty()).count();
        assert!(with_trees > 100, "{with_trees} cubes with Plants");
        assert_eq!(diff, 0, "{diff} of {} cubes differ", cubes.len());
    }

    #[test]
    fn a_cache_too_small_to_hold_a_box_gives_the_same_cubes() {
        let planet = planet();
        let tiny = Sites::new(SiteBudget {
            cubes: SHARDS,
            blocks: SHARDS,
        });
        let sites = |cubes: Vec<Arc<Vec<Tree>>>| -> Vec<Vec<PlantSite>> {
            cubes
                .iter()
                .map(|c| c.iter().map(Tree::site).collect())
                .collect()
        };
        let mut all = 0;
        for &(low, high) in scan().boxes.iter().take(6) {
            let (low, high) = (low.map(|c| c - 1500.0), high.map(|c| c + 1500.0));
            let want = sites(planet.trees_in_box(low, high));
            assert_eq!(sites(planet.trees_in_box_from(&tiny, low, high)), want);
            // Twice, since the second time is read from what the first left, and what it evicted.
            assert_eq!(sites(planet.trees_in_box_from(&tiny, low, high)), want);
            all += want.len();
        }
        assert!(
            all > 3 * SHARDS,
            "{all} cubes with Plants, a cache of {SHARDS}"
        );
    }

    #[test]
    fn every_shard_of_the_cache_holds_the_slots_that_it_says_it_does() {
        // The count is read without a lock on every lookup, so it must be every shard's length.
        let sites = Sites::new(SiteBudget {
            cubes: 10 * SHARDS,
            blocks: 3 * SHARDS,
        });
        assert_eq!((sites.cube_slots, sites.block_slots), (10, 4));
        assert!(
            sites
                .cubes
                .iter()
                .all(|s| locked(s).len() == sites.cube_slots)
        );
        assert!(
            sites
                .blocks
                .iter()
                .all(|s| locked(s).len() == sites.block_slots)
        );
    }

    #[test]
    fn the_cache_of_sites_is_sized_from_the_machine_between_a_floor_and_a_ceiling() {
        let of = |memory| {
            SiteBudget::of(&machine::Profile {
                memory,
                ..machine::Profile::LOW_END
            })
        };
        let bytes = |b: SiteBudget| b.cubes as u64 * CUBE_BYTES;
        // The low-end machine: its 5 GiB gives 40 MiB, and never less than the floor.
        let low = of(machine::Profile::LOW_END.memory);
        assert!(bytes(low) >= SITE_MEMORY.0 * 3 / 4, "{low:?}");
        assert!(bytes(low) <= SITE_MEMORY.0 * 2, "{low:?}");
        assert_eq!(
            of(1),
            of(machine::MIB),
            "less memory than the floor is the floor"
        );
        // More memory gives more, to the ceiling, and no more.
        let mid = of(16 * machine::GIB);
        let high = of(64 * machine::GIB);
        let huge = of(1024 * machine::GIB);
        assert!(
            low.cubes < mid.cubes && mid.cubes <= high.cubes,
            "{low:?} {mid:?} {high:?}"
        );
        assert_eq!(high, huge, "the ceiling");
        assert!(bytes(huge) <= SITE_MEMORY.1, "{huge:?}");
        // A cube of Plants holds what [`CUBE_BYTES`] says, with room: the trees of a cube of the
        // forests' densest Biome, with their shapes.
        let planet = planet();
        let most = scan()
            .boxes
            .iter()
            .flat_map(|&(low, high)| every_cube_of_trees(planet, low, high))
            .map(|cube| {
                cube.iter()
                    .map(|t| {
                        t.prims.capacity() * std::mem::size_of::<Prim>()
                            + std::mem::size_of::<Tree>()
                    })
                    .sum::<usize>()
            })
            .max()
            .unwrap();
        eprintln!("the most that a cube with Plants holds: {most} bytes");
        assert!(
            most as u64 <= CUBE_BYTES,
            "{most} bytes of a cube with Plants"
        );
    }

    fn every_cube_of_trees(planet: &Planet, low: [f64; 3], high: [f64; 3]) -> Vec<Vec<Tree>> {
        let (first, last) = (low.map(cube_of), high.map(cube_of));
        let mut found = Vec::new();
        for z in first[2]..=last[2] {
            for y in first[1]..=last[1] {
                for x in first[0]..=last[0] {
                    let made = planet.make_trees([x, y, z]);
                    if !made.is_empty() {
                        found.push(made);
                    }
                }
            }
        }
        found
    }

    fn planets_hash_of_nothing() -> u64 {
        planet().plants_hash([0.0; 3], [1.0; 3])
    }

    #[test]
    fn the_bricks_of_a_forest_are_the_same_at_1_4_and_all_threads() {
        let site = scan()
            .sites
            .iter()
            .find(|s| s.kind == Kind::Broadleaf)
            .unwrap();
        let centre = brick_of(on_trunk(site), 0);
        let (min, max) = (
            BrickCoord(centre.0.map(|c| c - 3)),
            BrickCoord(centre.0.map(|c| c + 3)),
        );
        let hashes = |threads: usize| {
            crate::par_bricks_on(threads, min, max, |coord| {
                Some(planet().brick(coord).content_hash())
            })
        };
        let alone = hashes(1);
        assert_eq!(alone.len(), 7 * 7 * 7);
        for threads in [4, machine::threads(), 3 * machine::threads()] {
            assert_eq!(hashes(threads), alone, "{threads} threads");
        }
    }

    #[test]
    fn the_coarse_bricks_of_a_forest_are_the_same_at_1_4_and_all_threads_up_to_the_last_level() {
        let site = scan()
            .sites
            .iter()
            .find(|s| s.kind == Kind::Broadleaf)
            .unwrap();
        let mut coords = Vec::new();
        for level in 5..=MAX_LEVEL + 1 {
            let centre = brick_of(on_trunk(site), level);
            for (x, y, z) in [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1), (-1, -1, 0)] {
                coords.push((
                    level,
                    BrickCoord([centre.0[0] + x, centre.0[1] + y, centre.0[2] + z]),
                ));
            }
        }
        let hashes = |threads: usize| {
            machine::par_pieces(coords.len(), threads, |i| {
                let (level, coord) = coords[i];
                planet().coarse_brick(level, coord).content_hash()
            })
        };
        let alone = hashes(1);
        for threads in [4, machine::threads(), 3 * machine::threads()] {
            assert_eq!(hashes(threads), alone, "{threads} threads");
        }
    }

    #[test]
    fn the_levels_with_plants_are_sized_from_the_machine_between_a_floor_and_a_ceiling() {
        let with = |threads: usize| {
            Planet::plant_levels_for(&machine::Profile {
                threads,
                ..machine::Profile::LOW_END
            })
        };
        // The floor is the low-end reference (4 threads), and a machine smaller than it.
        assert_eq!(
            Planet::plant_levels_for(&machine::Profile::LOW_END),
            PLANT_LEVELS_FLOOR
        );
        assert_eq!(with(1), PLANT_LEVELS_FLOOR);
        // The ceiling is every level, from 12 threads.
        assert_eq!(with(12), MAX_LEVEL);
        assert_eq!(with(256), MAX_LEVEL);
        // And in between three levels for each four threads more, never fewer for a bigger machine.
        let levels: Vec<usize> = (1..=16).map(with).collect();
        assert!(levels.windows(2).all(|w| w[0] <= w[1]), "{levels:?}");
        assert!(
            levels
                .iter()
                .all(|l| (PLANT_LEVELS_FLOOR..=MAX_LEVEL).contains(l))
        );
        assert_eq!(with(8), PLANT_LEVELS_FLOOR + 3);
    }

    #[test]
    fn a_planet_with_fewer_levels_of_plants_is_the_same_below_them_and_has_the_tint_above() {
        let few = planet().clone().with_plant_levels(PLANT_LEVELS_FLOOR);
        let site = scan()
            .sites
            .iter()
            .find(|s| s.kind == Kind::Broadleaf)
            .unwrap();
        let (mut below, mut above, mut differs) = (0, 0, 0);
        for level in 0..=MAX_LEVEL + 1 {
            let centre = brick_of(on_trunk(site), level);
            for (x, y, z) in [
                (0, 0, 0),
                (1, 0, 0),
                (0, 1, 0),
                (0, 0, 1),
                (-1, -1, 0),
                (0, 0, -1),
            ] {
                let coord = BrickCoord([centre.0[0] + x, centre.0[1] + y, centre.0[2] + z]);
                let (all, some) = if level == 0 {
                    (planet().brick(coord), few.brick(coord))
                } else {
                    (
                        planet().coarse_brick(level, coord),
                        few.coarse_brick(level, coord),
                    )
                };
                if level <= PLANT_LEVELS_FLOOR {
                    assert_eq!(all.content_hash(), some.content_hash(), "level {level}");
                    below += 1;
                } else {
                    above += 1;
                    differs += usize::from(all.content_hash() != some.content_hash());
                }
                // What the Planet proves of the air does not claim a brick with a Plant in it.
                if few.air_below(level, coord) {
                    assert!(
                        level > PLANT_LEVELS_FLOOR || some.is_air(),
                        "level {level} {coord:?}"
                    );
                }
            }
        }
        assert!(below >= 15 && above >= 30, "{below} below, {above} above");
        // The Plants at the levels above are gone (it is only the tint that is left of them).
        assert!(differs >= 6, "{differs} bricks above the last level differ");
        // The most that a Plant can reach is that of the levels that have them.
        let top = brick_of(on_trunk(site), MAX_LEVEL);
        let (low, high) = (
            top.0.map(|c| f64::from(c * (8 << MAX_LEVEL))),
            top.0.map(|c| f64::from((c + 1) * (8 << MAX_LEVEL))),
        );
        assert!(planet().tree_reach(MAX_LEVEL, low, high) > 0.0);
        assert_eq!(few.tree_reach(MAX_LEVEL, low, high), 0.0);
    }

    /// Borders of the map between a texel whose Biome has Plants and one that has none, on land:
    /// the direction of the middle of the two, as many as `n`, spread over the Planet.
    fn borders(n: usize) -> Vec<[f64; 3]> {
        let map = planet().map();
        let table = biomes::table();
        let grows = |t: crate::world_map::Texel| {
            t.elevation > 8 && entries(table.get(t.biome)).next().is_some()
        };
        let bare = |t: crate::world_map::Texel| {
            t.elevation > 8 && entries(table.get(t.biome)).next().is_none()
        };
        let mut found = Vec::new();
        for face in 0..6 {
            for j in 0..map.size() - 1 {
                for i in 0..map.size() - 1 {
                    let here = map.texel(face, i, j);
                    for (di, dj) in [(1, 0), (0, 1)] {
                        let there = map.texel(face, i + di, j + dj);
                        if (grows(here) && bare(there)) || (bare(here) && grows(there)) {
                            let a = map.texel_direction(face, i, j);
                            let b = map.texel_direction(face, i + di, j + dj);
                            found.push(unit(plus(a, b, 1.0)).unwrap());
                        }
                    }
                }
            }
        }
        let step = (found.len() / n.max(1)).max(1);
        found.into_iter().step_by(step).take(n).collect()
    }

    #[test]
    fn a_tree_at_a_border_of_the_map_is_within_reach_where_it_stands() {
        // A tree's Biome is the blend's of four texels, and a texel that weighs over the floor
        // keeps its Biome's trees up to a texel and a half from its centre, so a tree can stand
        // where the nearest texel has none: the brick and the Voxel there must know it.
        let planet = planet();
        let texel = 2.0 * planet.sea_radius() * std::f64::consts::FRAC_PI_2
            / f64::from(planet.map().size())
            / 2.0;
        let (mut trees, mut unreached) = (0, Vec::new());
        for up in borders(40) {
            let (low, high) = box_at(up, 1.5 * texel);
            for site in planet.plant_sites(low, high) {
                trees += 1;
                if !planet.plants_may_reach(site.anchor, site.anchor) {
                    unreached.push((site.kind, site.anchor));
                }
            }
        }
        assert!(trees > 100, "{trees} trees at the borders");
        assert!(
            unreached.is_empty(),
            "{} of {trees}: {unreached:?}",
            unreached.len()
        );
    }

    /// The share of the ground in the box round the ground in the direction `up` that has leaves
    /// above it, seen from straight above: a grid of `n` by `n` places `step` Voxels apart, each
    /// looked at every metre of height from 3 m to the reach, at Voxels a metre wide.
    fn cover(up: [f64; 3], n: usize, step: f64) -> f64 {
        let planet = planet();
        let (ahead, aside) = tangents(up);
        let ground = planet.sea_radius() + planet.ground_height(up);
        let centre = up.map(|u| u * ground);
        let mut covered = 0;
        for j in 0..n {
            for i in 0..n {
                let (a, b) = (
                    (i as f64 - n as f64 / 2.0) * step,
                    (j as f64 - n as f64 / 2.0) * step,
                );
                let base = plus(plus(centre, ahead, a), aside, b);
                let dir = unit(base).unwrap();
                let height = planet.ground_height(dir);
                let foot = dir.map(|d| d * (planet.sea_radius() + height));
                let seen = (3..42).any(|m| {
                    let p = plus(foot, dir, f64::from(m) * M);
                    planet
                        .plant_at(p, 20.0)
                        .is_some_and(|mat| LEAF_MATERIALS.contains(&mat) || mat == SNOW)
                });
                covered += usize::from(seen);
            }
        }
        covered as f64 / (n * n) as f64
    }

    /// The cover of up to `texels` places of the land of the Biome `name` that have any Plants at
    /// all (a texel on a beach or a bare slope has none), those by water (within [`BAND`] of a
    /// river or a lake, over a 36 m square) if `wet`, else those that are not (a 72 m square).
    /// Only ground under the slope where the Biome's bedrock begins to show (#383: the strong
    /// preset's ranges are steep, and the rock's patches take the Plants' places there): the
    /// shares are the Biomes' own, for the ground that they grow on.
    fn covers(name: &str, texels: usize, wet: bool) -> Vec<f64> {
        let rock_from = planet().map().drama().look().rock.0;
        let places: Vec<[f64; 3]> = texels_of(name, 200)
            .into_iter()
            .filter(|&up| planet().by_water(up) == wet)
            .filter(|&up| planet().map().fields_and_blend_at(up).1.slope < rock_from)
            .collect();
        let step = (places.len() / (texels + 2)).max(1);
        places
            .into_iter()
            .step_by(step)
            .map(|up| cover(up, if wet { 12 } else { 24 }, 60.0))
            .filter(|&c| c > 0.0)
            .take(texels)
            .collect()
    }

    /// The mean cover of the land of the Biome `name` away from water.
    fn mean_cover(name: &str, texels: usize) -> f64 {
        let shares = covers(name, texels, false);
        assert!(!shares.is_empty(), "{name} has no Plants");
        shares.iter().sum::<f64>() / shares.len() as f64
    }

    #[test]
    fn the_canopy_covers_the_share_of_the_ground_that_the_biomes_ask_for() {
        // Seen from above, with 1 m Voxels (which fatten a crown a little): the Issue's shares are
        // about 80% in the Temperate forest and the Jungle, about 60% in the Boreal forest and
        // 5 to 10% in the Savanna.
        for (name, low, high) in [
            ("Temperate forest", 0.7, 0.92),
            ("Jungle", 0.7, 0.92),
            ("Boreal valley", 0.5, 0.72),
            ("Savanna", 0.03, 0.14),
            ("Meadow", 0.0, 0.3),
        ] {
            let share = mean_cover(name, 8);
            assert!(
                (low..=high).contains(&share),
                "{name}: {share:.2} is not from {low} to {high}"
            );
        }
    }

    #[test]
    fn the_band_by_water_of_a_dry_biome_has_trees_at_the_density_of_a_forest() {
        // The Issue: "in dry Biomes (Savanna, Arid peaks, Sandstone valley, Desert), a band along
        // rivers and lake shores gets trees at forest density": about 80% of the ground under
        // crowns, as the Temperate forest has, and the ground away from the water is what the row
        // has (the Desert dunes and the peaks are bare).
        for name in [
            "Savanna",
            "Arid peaks",
            "Sandstone valley",
            "Desert dunes",
            "Cold steppe",
        ] {
            let wet = covers(name, 3, true);
            assert!(!wet.is_empty(), "{name} has no band of trees");
            let share = wet.iter().sum::<f64>() / wet.len() as f64;
            assert!(
                (0.55..=0.95).contains(&share),
                "{name}: {share:.2} of the band is under crowns, not from 0.55 to 0.95"
            );
        }
        for name in ["Arid peaks", "Desert dunes"] {
            assert!(
                covers(name, 3, false).iter().all(|&c| c < 0.05),
                "{name} is bare away from water"
            );
        }
    }

    #[test]
    fn snow_stays_off_a_leaf_that_a_neighbours_crown_is_over() {
        let all = trees();
        let snowy: Vec<&Tree> = all
            .iter()
            .filter(|t| t.snowy && t.kind == Kind::Conifer)
            .collect();
        assert!(snowy.len() >= 2, "snowy conifers in the scan");
        let (a, b) = (snowy[0], snowy[1]);
        // A leaf of `a` that is open to the sky for `a` alone has snow, and under a crown of `b`
        // it does not.
        let step = 1.0;
        let reach = (a.bound / 8.0) as i32 + 1;
        let mut tested = 0;
        for z in -reach..=reach {
            for y in -reach..=reach {
                for x in -reach..=reach {
                    let c = [
                        f64::from(x) * 8.0,
                        f64::from(y) * 8.0,
                        f64::from(z) * 8.0 + a.bound / 2.0,
                    ];
                    let p = plus(
                        plus(plus(a.anchor, a.frame[0], c[0]), a.frame[1], c[1]),
                        a.frame[2],
                        c[2],
                    );
                    if a.material_at(p, step) != Some(SNOW) {
                        continue;
                    }
                    let leaf = a.claim(p, step).map(|(m, _)| m).expect("a leaf");
                    assert_eq!(a.material_with(p, step, &|_| true), Some(leaf));
                    assert_eq!(a.material_with(p, step, &|_| false), Some(SNOW));
                    tested += 1;
                }
            }
        }
        assert!(tested > 0, "a snowy leaf in the first tree");
        // `covered_by_other` says what it should: a point in `b` is covered for `a`, not for `b`.
        let inside = b.prims.iter().find_map(|prim| match prim.shape {
            Shape::Blob { c, .. } => Some(c),
            _ => None,
        });
        if let Some(c) = inside.filter(|&c| b.claim(c, step).is_some()) {
            assert!(covered_by_other(&[a, b], a, c, step));
            assert!(!covered_by_other(&[b], b, c, step));
        }
    }

    #[test]
    fn the_canopys_tint_is_of_the_kind_that_covers_the_most_and_goes_by_its_slope() {
        let kind = |name: &str| canopy_of(biomes::table().get(biomes::table().find(name).unwrap()));
        assert_eq!(kind("Temperate forest"), Some(Kind::Broadleaf));
        assert_eq!(kind("Boreal valley"), Some(Kind::Conifer));
        assert_eq!(kind("Jungle"), Some(Kind::Jungle));
    }

    #[test]
    fn a_dry_biomes_broadleaf_trees_stand_by_water_only() {
        let planet = planet();
        let (mut trees, mut by_water) = (0, 0);
        for name in ["Desert dunes", "Sandstone valley", "Cold steppe"] {
            for up in texels_of(name, 40) {
                let (low, high) = box_at(up, 2000.0);
                for tree in trees_in_box_of(low, high) {
                    let up = unit(tree.anchor).unwrap();
                    let in_dry = planet.plant_spot(up).is_some_and(|spot| {
                        ["Desert dunes", "Sandstone valley", "Cold steppe"]
                            .contains(&biomes::table().get(spot.biome).name.as_str())
                    });
                    if tree.kind != Kind::Broadleaf || !in_dry {
                        continue;
                    }
                    trees += 1;
                    assert!(planet.by_water(up), "a riparian tree is by water: {up:?}");
                    by_water += 1;
                }
            }
        }
        assert!(trees > 0 && by_water == trees, "{trees} riparian trees");
    }

    fn trees_in_box_of(low: [f64; 3], high: [f64; 3]) -> Vec<Tree> {
        planet()
            .trees_in_box(low, high)
            .iter()
            .flat_map(|cube| cube.iter().cloned().collect::<Vec<_>>())
            .filter(|t| (0..3).all(|a| t.anchor[a] >= low[a] && t.anchor[a] <= high[a]))
            .collect()
    }

    #[test]
    fn snow_lies_on_the_leaves_of_a_snowy_tree_that_nothing_of_it_covers() {
        let all = trees();
        let snowy = all
            .iter()
            .find(|t| t.snowy && t.kind == Kind::Conifer)
            .expect("a snowy conifer in the scan");
        let (mut snow, mut leaves, mut bare) = (0, 0, 0);
        let reach = (snowy.bound / 8.0) as i32 + 1;
        for k in 0..(2 * reach + 1).pow(3) {
            let c = [
                k % (2 * reach + 1),
                k / (2 * reach + 1) % (2 * reach + 1),
                k / (2 * reach + 1).pow(2),
            ]
            .map(|c| f64::from(c - reach) * 8.0);
            let p = plus(
                plus(
                    plus(snowy.anchor, snowy.frame[0], c[0]),
                    snowy.frame[1],
                    c[1],
                ),
                snowy.frame[2],
                c[2] + snowy.bound / 2.0,
            );
            match snowy.material_at(p, 2.0) {
                Some(m) if m == SNOW => {
                    snow += 1;
                    // Nothing of the tree is over it.
                    assert!(snowy.claim(plus(p, snowy.frame[2], 2.0), 2.0).is_none());
                }
                Some(m) if LEAF_MATERIALS.contains(&m) => leaves += 1,
                _ => bare += 1,
            }
        }
        assert!(
            snow > 5 && leaves > 5,
            "{snow} snow, {leaves} leaves, {bare} other"
        );
        // A tree on bare ground has no snow.
        let clear = all
            .iter()
            .find(|t| !t.snowy && t.kind == Kind::Conifer)
            .expect("a conifer with no snow");
        let top = plus(clear.anchor, clear.frame[2], clear.height * 0.9);
        assert_ne!(clear.material_at(top, 2.0), Some(SNOW));
    }

    #[test]
    fn the_crown_of_every_kind_of_tree_is_there_at_every_level_with_shapes() {
        for tree in trees()
            .iter()
            .filter(|t| t.kind != Kind::Cactus && t.kind != Kind::Log)
            .step_by(5)
        {
            let crown = tree
                .prims
                .iter()
                .filter(|p| p.leaf)
                .max_by(|a, b| a.width.total_cmp(&b.width))
                .unwrap();
            let middle = match crown.shape {
                Shape::Blob { c, .. } => c,
                Shape::Cone { base, height, .. } => plus(base, tree.frame[2], height * 0.3),
                Shape::Limb { .. } => unreachable!(),
            };
            let (c, r) = crown.sphere;
            let radius = r.max(1.0);
            for level in 0..=MAX_LEVEL {
                let size = f64::from(1u32 << level);
                // Some leaf or wood near the middle of the largest leaf shape: the clumps leave
                // air between them, so the middle itself may be a gap.
                let made = tree.material_at(middle, size).is_some()
                    || (0..125).any(|k| {
                        let o = [
                            (f64::from(k % 5) - 2.0) * 0.3 * radius,
                            (f64::from(k / 5 % 5) - 2.0) * 0.3 * radius,
                            (f64::from(k / 25) - 2.0) * 0.3 * radius,
                        ];
                        let p = plus(
                            plus(plus(c, tree.frame[0], o[0]), tree.frame[1], o[1]),
                            tree.frame[2],
                            o[2],
                        );
                        tree.material_at(p, size).is_some()
                    });
                assert!(made, "{:?} level {level}", tree.kind);
            }
        }
    }

    #[test]
    fn a_forests_coarse_ground_takes_the_canopy_above_the_last_level_with_shapes() {
        let planet = planet();
        for (name, canopy) in [
            ("Temperate forest", LEAVES),
            ("Jungle", JUNGLE_LEAVES),
            ("Boreal valley", CONIFER_NEEDLES),
        ] {
            let mut tinted = 0;
            // (The Voxels of level 10 are 51 m wide: a few more places, for the slope and the
            // snow that leave some of them as they were.)
            for up in texels_of(name, 24) {
                let radius = planet.sea_radius() + planet.ground_height(up);
                let point = up.map(|u| u * radius);
                let size = f64::from(1u32 << (MAX_LEVEL + 1));
                let mut cache = detail::Cache::default();
                let top = planet.top_within(point, size, &mut cache, false);
                tinted += usize::from(top == Some(canopy));
                // Not at the levels that have the shapes (a Plant's own leaves are the same
                // Material there): the tint is of the levels above.
                assert!(
                    planet
                        .canopy_tint(point, radius, size / 2.0, GRASSY_SOIL, &mut cache)
                        .is_none(),
                    "{name}: the tint at level {MAX_LEVEL}"
                );
            }
            assert!(tinted > 0, "{name} has no canopy");
        }
        for name in ["Meadow", "Desert dunes", "Savanna"] {
            for up in texels_of(name, 6) {
                let radius = planet.sea_radius() + planet.ground_height(up);
                let point = up.map(|u| u * radius);
                let top = planet.top_within(point, 256.0, &mut detail::Cache::default(), false);
                assert!(
                    top.is_none_or(|m| !LEAF_MATERIALS.contains(&m)),
                    "{name}: {top:?}"
                );
            }
        }
    }

    #[test]
    fn a_brick_with_a_plant_in_it_has_the_reach_and_one_far_above_every_plant_has_none() {
        let planet = planet();
        for site in scan().sites.iter().step_by(97) {
            let top = plus(site.anchor, site.up, site.height * 0.9);
            for level in [0, 2, 5] {
                let coord = brick_of(top, level);
                let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
                let low = coord.0.map(|c| f64::from(c) * width);
                let high = low.map(|l| l + width);
                assert_eq!(planet.tree_reach(level, low, high), UP_REACH, "{site:?}");
                assert!(!planet.air_below(level, coord), "{site:?} level {level}");
            }
            // 200 m above the tree there is no plant to reach it, whatever the country.
            let sky = plus(site.anchor, site.up, 200.0 * M);
            let coord = brick_of(sky, 0);
            let low = coord.0.map(|c| f64::from(c) * f64::from(BRICK_SIZE));
            let high = low.map(|l| l + f64::from(BRICK_SIZE));
            assert_eq!(planet.tree_reach(0, low, high), 0.0, "{site:?}");
        }
    }

    /// The contract of [`Planet::air_below`] (`BrickSource`): every Voxel of level 0 under a brick
    /// that it calls air is air, and the loader skips the whole subtree on that answer, so a brick
    /// that has a Plant's Voxel under it, at any level up the pyramid, is never called air. Above
    /// the last level with shapes a brick has no Plant of its own, but the bricks under it do: on
    /// the smallest machine (`PLANT_LEVELS_FLOOR`, 2) the crowns near the camera were never
    /// generated because a level 3 ancestor was called air (181 of 295 sampled Voxels, 2 to 20 m
    /// up).
    #[test]
    fn no_ancestor_of_a_brick_with_a_trees_voxel_is_called_air_at_any_level_with_any_plant_levels()
    {
        for levels in [PLANT_LEVELS_FLOOR, MAX_LEVEL] {
            let trees = planet()
                .clone()
                .with_plant_levels(levels)
                .with_cover_density(0.0);
            let bare = trees.clone().without_plants();
            let (mut with_plants, mut ancestors) = (0, 0);
            for site in scan().sites.iter().step_by(61) {
                for height in [0.05, 0.3, 0.6, 0.9] {
                    let point = plus(site.anchor, site.up, site.height * height);
                    let centre = brick_of(point, 0);
                    for (x, y, z) in [(0, 0, 0), (1, 0, 0), (0, 1, 0), (0, 0, 1), (-1, -1, 0)] {
                        let coord = BrickCoord([centre.0[0] + x, centre.0[1] + y, centre.0[2] + z]);
                        let (with, without) = (trees.brick(coord), bare.brick(coord));
                        let has_plant = (0..512usize).any(|i| {
                            let local = [(i & 7) as u8, (i >> 3 & 7) as u8, (i >> 6) as u8];
                            without.get(local).is_none() && with.get(local).is_some()
                        });
                        if !has_plant {
                            continue;
                        }
                        with_plants += 1;
                        let mut above = coord;
                        for level in 0..=12 {
                            ancestors += 1;
                            assert!(
                                !trees.air_below(level, above),
                                "plant levels {levels}: level {level} {above:?} over {coord:?} is called air ({site:?})"
                            );
                            above = above.parent();
                        }
                    }
                }
            }
            assert!(
                with_plants >= 20,
                "plant levels {levels}: {with_plants} bricks with a Plant"
            );
            assert_eq!(ancestors, with_plants * 13);
        }
    }

    #[test]
    fn a_region_is_as_tall_as_its_trees_in_and_near_a_forest_and_no_taller_elsewhere() {
        // Without the standing Formations, which stand up round the region too (#302).
        // (A country with ground cover only, a beach of dry grass, is a few metres taller: the
        // cover's reach, `a_region_is_as_tall_as_its_cover_where_there_is_no_tree`.)
        let planet = &Planet::without_standing_kinds(planet().shared_map());
        let across = f64::from(100 + BRICK_SIZE) + UP_REACH;
        let plain = planet.sea_radius() + 30.0 + f64::from(BRICK_SIZE);
        let tree = scan()
            .sites
            .iter()
            .find(|s| s.kind == Kind::Broadleaf)
            .unwrap();
        let spawn = tree.anchor;
        let top = planet.region_top(30.0, spawn, across);
        assert!(top >= plain + UP_REACH - 1.0, "{top} over {plain}");
        // Where no Biome with Plants is within the region and the reach of a tree: the plain top.
        let table = biomes::table();
        let map = planet.map();
        let mut clear = 0;
        for face in 0..6 {
            for j in (0..map.size()).step_by(9) {
                for i in (0..map.size()).step_by(9) {
                    let up = map.texel_direction(face, i, j);
                    let spawn = up.map(|c| c * (planet.sea_radius() + 100.0));
                    let near = (0..125).any(|n| {
                        let p: [f64; 3] = std::array::from_fn(|a| {
                            spawn[a] + ((n / 5usize.pow(a as u32) % 5) as f64 - 2.0) * across
                        });
                        let row = table.get(map.sample(p).biome);
                        entries(row).next().is_some()
                            || layer_entries(Layer::Undergrowth, row).next().is_some()
                    });
                    if !near {
                        clear += 1;
                        assert!(
                            planet.region_top(30.0, spawn, across) < plain + 1.0 + crystals::REACH
                        );
                    }
                }
            }
        }
        assert!(clear > 0, "{clear} places away from every Plant");
    }

    /// One Temperate forest region's leaf share and bricks at each level, for the crown-gaps
    /// measure (#403): a box 32 m square and from 1 to 41 m above the ground round a broadleaf
    /// of the scan.
    #[test]
    #[ignore = "prints the region's leaf share and bricks at each level (#403)"]
    fn print_a_forest_regions_leaves_and_bricks() {
        use brick_store::BrickView;
        let planet = planet();
        let (low, high) = scan().boxes[1];
        let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
        let up = unit(centre).expect("a direction");
        let (ahead, aside) = tangents(up);
        let ground = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
        let half = 320.0; // 16 m each way
        let z_low = 20.0; // 1 m above the ground
        let z_high = 840.0; // 42 m
        // The leaf share of the box, sampled every 2 m at level 0.
        let (mut leaves, mut plant, mut samples) = (0, 0, 0);
        let mut step = 0.0;
        while step <= 2.0 * half {
            let mut other = 0.0;
            while other <= 2.0 * half {
                let mut z = z_low;
                while z <= z_high {
                    let p = plus(
                        plus(plus(ground, ahead, -half + step), aside, -half + other),
                        up,
                        z,
                    );
                    samples += 1;
                    if let Some(m) = planet.plant_at(p, 1.0) {
                        if LEAF_MATERIALS.contains(&m) {
                            leaves += 1;
                        }
                        if m == BARK || m == WOOD || LEAF_MATERIALS.contains(&m) || m == SNOW {
                            plant += 1;
                        }
                    }
                    z += 40.0;
                }
                other += 40.0;
            }
            step += 40.0;
        }
        println!(
            "leaf share {leaves}/{samples} = {:.4}, plant share {plant}/{samples} = {:.4}",
            leaves as f64 / samples as f64,
            plant as f64 / samples as f64
        );
        // The bricks of the region at each level: all that overlap the box's horizontal circle,
        // from the ground up to the reach. Counted with what each holds.
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            let a = if i & 1 == 0 { -half } else { half };
            let b = if i & 2 == 0 { -half } else { half };
            let c = if i & 4 == 0 { z_low } else { z_high };
            plus(plus(plus(ground, ahead, a), aside, b), up, c)
        });
        for level in 0..=MAX_LEVEL {
            let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let mut lo = [i32::MAX; 3];
            let mut hi = [i32::MIN; 3];
            for c in corners {
                for a in 0..3 {
                    let k = (c[a] / width).floor() as i32;
                    lo[a] = lo[a].min(k);
                    hi[a] = hi[a].max(k);
                }
            }
            let mut coords = Vec::new();
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        let c = BrickCoord([x, y, z]);
                        let mid: [f64; 3] =
                            std::array::from_fn(|a| (f64::from(c.0[a]) + 0.5) * width);
                        // Keep the bricks whose centre is within the region's horizontal half
                        // width and height, with the brick's own half width of room.
                        let d = minus(mid, ground);
                        let along = dot(d, up);
                        let across = [dot(d, ahead), dot(d, aside)];
                        if across[0].abs() <= half + 0.5 * width
                            && across[1].abs() <= half + 0.5 * width
                            && along >= z_low - 0.5 * width
                            && along <= z_high + 0.5 * width
                        {
                            coords.push(c);
                        }
                    }
                }
            }
            let counts = machine::par_map(&coords, 128, machine::threads(), |&c| {
                let brick = if level == 0 {
                    planet.brick(c)
                } else {
                    planet.coarse_brick(level, c)
                };
                let leaf = match brick.view() {
                    BrickView::Air => false,
                    BrickView::Solid(m) => LEAF_MATERIALS.contains(&m) || m == SNOW,
                    BrickView::Mixed { palette, .. } => palette
                        .iter()
                        .any(|m| LEAF_MATERIALS.contains(m) || *m == SNOW),
                };
                [
                    usize::from(!brick.is_air()),
                    usize::from(!brick.is_uniform() && !brick.is_air()),
                    usize::from(leaf),
                    usize::from(brick.is_uniform() && leaf),
                ]
            });
            let total: [usize; 4] = counts.into_iter().fold([0; 4], |mut s, c| {
                for a in 0..4 {
                    s[a] += c[a];
                }
                s
            });
            println!(
                "level {level}: {} bricks generated, {} non-air, {} mixed, {} with leaves, {} uniform leaf",
                coords.len(),
                total[0],
                total[1],
                total[2],
                total[3],
            );
        }
    }

    /// Every kind of tree's crown is open at every level with shapes: a sample of the largest
    /// leaf shape has points inside it that are leaf and points the clumps or notches cut away
    /// (#403).
    #[test]
    fn every_tree_kind_has_gaps_in_its_largest_crown_shape_at_every_level() {
        let all = trees();
        for kind in [Kind::Broadleaf, Kind::Conifer, Kind::Jungle, Kind::Savanna] {
            let tree = all
                .iter()
                .filter(|t| t.kind == kind)
                .max_by(|a, b| a.bound.total_cmp(&b.bound))
                .unwrap_or_else(|| panic!("no {kind:?} in the scan"));
            let prim = tree
                .prims
                .iter()
                .filter(|p| p.leaf)
                .max_by(|a, b| a.width.total_cmp(&b.width))
                .unwrap();
            let (c, r) = prim.sphere;
            for level in 0..=MAX_LEVEL {
                let size = f64::from(1u32 << level);
                let reach = r.max(size * 0.5) + size;
                let n = 24;
                let (mut inside, mut has) = (0, 0);
                for i in 0..n {
                    for j in 0..n {
                        for k in 0..n {
                            let p = [
                                c[0] - reach + 2.0 * reach * f64::from(i as u32) / f64::from(n - 1),
                                c[1] - reach + 2.0 * reach * f64::from(j as u32) / f64::from(n - 1),
                                c[2] - reach + 2.0 * reach * f64::from(k as u32) / f64::from(n - 1),
                            ];
                            if tree.depth(prim, p, size).is_some() {
                                inside += 1;
                                has += usize::from(tree.prim_has(prim, p, size));
                            }
                        }
                    }
                }
                assert!(inside > 8, "{kind:?} level {level}: {inside} inside");
                // The bush-scale clumps are carved while a clump is at least a Voxel; coarser
                // levels show the leaf clusters themselves, and the gaps between them.
                if level > 4 {
                    continue;
                }
                assert!(
                    has > 0 && has < inside,
                    "{kind:?} level {level}: {has} of {inside} filled, no gaps or no leaves"
                );
            }
        }
    }

    /// A small Temperate forest region's crown gaps: a 16 m square and from 1 to 25 m above the
    /// ground round a fixed Temperate forest box of the scan. Main's sampled leaf share there is
    /// 23.7%; with the bush-scale clumps, forking limbs and denser trees it is 2.9%, the loader
    /// generates the same bricks (the trees' bounds did not move), and the mixed bricks rise by
    /// at most twice main's at every level (level 0: 7 533 to 13 884, +84%, #403).
    #[test]
    fn a_forest_regions_crown_gaps_fall_its_leaves_and_bound_its_bricks() {
        use brick_store::BrickView;
        let planet = planet();
        let (low, high) = scan().boxes[1];
        let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
        let up = unit(centre).expect("a direction");
        let (ahead, aside) = tangents(up);
        let ground = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
        let half = 160.0;
        let z_low = 20.0;
        let z_high = 500.0;
        let (mut leaves, mut samples) = (0, 0);
        let mut step = 0.0;
        while step <= 2.0 * half {
            let mut other = 0.0;
            while other <= 2.0 * half {
                let mut z = z_low;
                while z <= z_high {
                    let p = plus(
                        plus(plus(ground, ahead, -half + step), aside, -half + other),
                        up,
                        z,
                    );
                    samples += 1;
                    if planet
                        .plant_at(p, 1.0)
                        .is_some_and(|m| LEAF_MATERIALS.contains(&m))
                    {
                        leaves += 1;
                    }
                    z += 40.0;
                }
                other += 40.0;
            }
            step += 40.0;
        }
        let share = leaves as f64 / samples as f64;
        assert!(share < 0.10, "leaf share {share:.3}, main 0.237");
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            let a = if i & 1 == 0 { -half } else { half };
            let b = if i & 2 == 0 { -half } else { half };
            let c = if i & 4 == 0 { z_low } else { z_high };
            plus(plus(plus(ground, ahead, a), aside, b), up, c)
        });
        // Main's bricks generated and mixed at each level, on the same fixed region.
        const MAIN_BRICKS: [usize; MAX_LEVEL + 1] = [102_528, 13_658, 1_955, 312, 54, 12, 3, 2, 1];
        const MAIN_MIXED: [usize; MAX_LEVEL + 1] = [7_533, 1_922, 572, 171, 45, 12, 3, 2, 2];
        for level in 0..=MAX_LEVEL {
            let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let mut lo = [i32::MAX; 3];
            let mut hi = [i32::MIN; 3];
            for c in corners {
                for a in 0..3 {
                    let k = (c[a] / width).floor() as i32;
                    lo[a] = lo[a].min(k);
                    hi[a] = hi[a].max(k);
                }
            }
            let mut coords = Vec::new();
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        let c = BrickCoord([x, y, z]);
                        let mid: [f64; 3] =
                            std::array::from_fn(|a| (f64::from(c.0[a]) + 0.5) * width);
                        let d = minus(mid, ground);
                        let along = dot(d, up);
                        let across = [dot(d, ahead), dot(d, aside)];
                        if across[0].abs() <= half + 0.5 * width
                            && across[1].abs() <= half + 0.5 * width
                            && along >= z_low - 0.5 * width
                            && along <= z_high + 0.5 * width
                        {
                            coords.push(c);
                        }
                    }
                }
            }
            assert_eq!(coords.len(), MAIN_BRICKS[level], "level {level} generated");
            let mixed = machine::par_map(&coords, 128, machine::threads(), |&c| {
                let brick = if level == 0 {
                    planet.brick(c)
                } else {
                    planet.coarse_brick(level, c)
                };
                let leaf = match brick.view() {
                    BrickView::Air => false,
                    BrickView::Solid(m) => LEAF_MATERIALS.contains(&m) || m == SNOW,
                    BrickView::Mixed { palette, .. } => palette
                        .iter()
                        .any(|m| LEAF_MATERIALS.contains(m) || *m == SNOW),
                };
                [
                    usize::from(!brick.is_uniform() && !brick.is_air()),
                    usize::from(leaf),
                ]
            })
            .into_iter()
            .fold([0usize; 2], |mut sum, c| {
                sum[0] += c[0];
                sum[1] += c[1];
                sum
            });
            assert!(
                mixed[0] <= MAIN_MIXED[level] * 2,
                "level {level}: {} mixed bricks, main {} (more than twice)",
                mixed[0],
                MAIN_MIXED[level]
            );
            assert!(mixed[1] > 0, "level {level}: no bricks with leaves");
        }
    }
}
