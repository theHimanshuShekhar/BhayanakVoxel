//! Plants that stand on the ground: trees, cacti, and fallen logs and stumps (#205, M1b-1). Each
//! Biome's row of `biomes.toml` lists the Plant kinds it grows and how densely (`plants`); the
//! Planet grows each Plant from the seed alone, so every brick, at any level, and the server agree
//! on it (ADR 0002, ADR 0003). A Plant's Voxels are ordinary Voxels: the Planet does not remember
//! which belong to which Plant, and a cut crown floats until Debris exists.
//!
//! **Growers.** A Plant kind has a parametric grower, seeded per Plant by a [`Dice`] of the cube
//! of sites it is in, so every tree differs and nothing is authored. A tree's trunk is a leaning
//! S-curved path of tapering bark capsules, flared at the foot and one bark Material throughout.
//! **Crowns (#403):** the leafy kinds draw their habit per tree. A broadleaf is about 65%
//! decurrent (the trunk forks at 35 to 55% of the height into 2 to 4 leaders, 25 to 45° from
//! vertical), about 30% excurrent (a leader to 0.9 of the height with 5 to 9 staggered laterals)
//! and about 5% multi-stem; a jungle tree is excurrent, a clear bole with limbs only in its upper
//! part. Each limb, branch and twig has four, three or two capsules, turns at its joints by an up
//! tropism for leaders and leading children or by a droop growing with length for laterals, with
//! a per-tree straightness, and forks its children by the golden angle and a jitter of up to
//! ±25°; down-angles are drawn by `tan(θ/2)` with no trig, and radii follow the pipe rule down to
//! one Voxel. A savanna tree is an umbrella: a low fork into 3 or 4 sinuous limbs, each with two
//! side branches, that climb and spread to one flat canopy. A branch, and the trunk above a
//! quarter of the height, is there at a level only while it is at least half that level's Voxel
//! wide, four times what other wood needs ([`BOUGH_WIDTH`]), so that a far crown is not brown.
//!
//! **Leaf clusters** sit at the ends of limbs, branches and twigs, never along them. Each is a
//! flattened ellipsoid, 0.62 to 1.3 times its kind's radius ([`CLUSTER_VARY`]), about 0.6 to
//! 1.3 m for broadleaf and savanna (flatter for savanna) and 0.85 to 1.8 m for jungle, with a
//! per-tree leaf shade and scale (R5). More clusters fill the places where the crown is open seen
//! from above, on thin twigs ([`FILL_REACH`]), and bridge clusters that would hang alone
//! ([`JOIN`]), so a crown is joined masses with sky between them. At levels 0 to 2 (Voxels up to
//! 20 cm) the clusters have ragged outlines and small holes right through their rims, and a few
//! leaning tunnels run up through the whole crown (see [`holes`]). At levels 3 to 5 a cluster is
//! solid and drawn smaller, between the size that keeps its leaf volume and the one that keeps
//! the sky it hides. Above that the crown is level-aware (R3): one flattened leaf mass per
//! primary limb at levels 6 and 7, and one crown envelope at level 8, sized from the clusters'
//! bounding boxes and volumes; one coarse mass at levels 6 to 7 and the envelope at level 8 also
//! claim the coarse Voxel holding their centre, so every tree keeps at least one Voxel at every
//! level 0 to 8.
//!
//! **A conifer** keeps its stacked tiers: a drooping whorl of branches carrying flat needle pads,
//! with a notch yaw and count (5 to 9) per tier and tree, holes in the pads and tiers as in the
//! clusters, needles round the trunk between the upper whorls, and a narrow leader of needles
//! past the trunk's tip. It has a fine core at levels 0 to 4, a mass per tier at 5 to 7 and one
//! envelope at 8.
//!
//! **Species (#522,** `species`, `docs/plants/kinds.md`**).** Oak, maple, birch, beech, pine,
//! spruce, fir and larch are what the Biomes' rows name; the broadleaf and conifer above are no
//! row's now. A species is a row of numbers and one of two body plans (a leafy crown, or whorls
//! round a straight trunk), and a tree of it is young (a fifth), grown or very old (a tenth) and
//! as open or as crowded as its Biome's cover. Each row has a shape budget that a test holds.
//!
//! The trees are denser than before (`Kind::pack`). Wood (trunks, branches, logs, cactus) is
//! first in a tree's list, so it wins over leaves. A [`Kind`] is each grower: a conifer (whorled
//! tiers), a broadleaf (a trunk, branches to leaf clusters), a jungle tree (buttress roots, limbs
//! near the top), a flat-topped savanna tree, a cactus, and a fallen log or a stump.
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
//! of level 0 across. Wood (a trunk, a branch, a log) is there while it is at least 1/8 of the
//! Voxel wide, and is then at least half a Voxel in radius (so a line never shows thinner than a
//! Voxel and is never more than 8 times its width), as a river's line is (#266). Leaves follow
//! their bands of levels (clusters 0 to 5, limb masses 6 to 7, envelopes 8, with the cone tiers
//! and pads 0 to 4 and their masses 5 to 7 for conifers) at their true size, without the 1/8 and
//! half-Voxel inflation, so far crowns keep their mass without swelling (R3). The trees' leaf
//! clusters have holes (#403, `holes.rs`); the broken shell, for the Voxels no wider than 2, is
//! the ground cover's leaves'. Beyond [`MAX_LEVEL`] the Plants' shapes are gone and a coarse ground Voxel takes the canopy Material
//! wherever the Biome's canopy covers more than half the ground ([`Planet::canopy_tint`]), so a
//! forest reads as forest from orbit.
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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use brick_store::{Material, VOXELS_PER_METRE, VoxelMask};

use super::crystals::{dot, minus, plus, unit};
use super::*;
use crate::caves::Dice;
use crate::detail::Detail;
use crate::rivers::Near;

mod bark;
mod blade_columns;
mod blades;
mod build;
#[cfg(test)]
mod connected;
mod cover;
mod crown;
mod grow;
mod holes;
mod kinds;
mod place;
#[cfg(test)]
mod porosity;
mod shape;
mod sites;
mod species;
#[cfg(test)]
pub(in crate::planet) mod tests;
mod tree;

pub use blades::BLADE_REACH;
use build::*;
use crown::*;
pub(in crate::planet) use kinds::Layer;
pub(crate) use kinds::is_plant_kind;
use kinds::*;
pub use kinds::{COVER_KINDS, KIND_NAMES, Kind};
#[cfg(test)]
use place::*;
use shape::Shape;
use shape::*;
use sites::*;
pub use sites::{
    COARSE_CACHE_MEMORY, CoarseBudget, SiteCacheMemory, coarse_cache_bytes, site_cache_bytes,
};
pub use tree::PlantSite;
pub(crate) use tree::Tree;
use tree::*;

/// Metres to Voxels.
pub(super) const M: f64 = VOXELS_PER_METRE;

/// The Materials of the Plants: ids 18, 19, 20, 24, 67 to 70 and 80 to 82 of `materials.toml` (a
/// test checks them against it), and snow, which is [`SNOW`].
pub const BARK: Material = Material(18);
pub const WOOD: Material = Material(19);
/// What the wood of a tree is painted with: the barks (the shared one first) and their tones,
/// the moss on them and the cut wood inside (#525).
pub const BARK_MATERIALS: [Material; 59] = [
    BARK,
    species::BIRCH_BARK,
    species::PINE_BARK,
    species::LARCH_BARK,
    species::FIR_BARK,
    species::BEECH_BARK,
    bark::BIRCH_WHITE,
    bark::BIRCH_BLACK,
    bark::BEECH_DARK,
    bark::LICHEN,
    bark::OAK_RIDGE,
    bark::OAK_FURROW,
    bark::PINE_FOOT_BARK,
    bark::PINE_PLATE,
    bark::PINE_GROOVE,
    bark::SPRUCE_BARK,
    bark::SPRUCE_SCALE,
    bark::REDWOOD_BARK,
    bark::REDWOOD_LIGHT,
    bark::REDWOOD_DARK,
    bark::CHERRY_BARK,
    bark::CHERRY_BAND,
    bark::CHERRY_CURL,
    bark::PALM_BARK,
    bark::PALM_SCAR,
    bark::PALM_FIBRE,
    bark::JUNGLE_BARK,
    bark::JUNGLE_DARK,
    bark::VINED_BARK,
    bark::VINE,
    bark::DARK_MOSS,
    bark::LIGHT_MOSS,
    bark::MOSS,
    bark::PINE_ORANGE,
    bark::PINE_GREY,
    bark::REDWOOD_RED,
    bark::CHERRY_RED,
    bark::BIRCH_CREAM,
    bark::BIRCH_FOOT,
    bark::OAK_PLAIN,
    bark::POPLAR_PLAIN,
    bark::ACACIA_PLAIN,
    bark::BEECH_PLAIN,
    bark::FIR_PLAIN,
    bark::BAOBAB_PLAIN,
    bark::LARCH_PLAIN,
    bark::SPRUCE_PLAIN,
    bark::PALM_PLAIN,
    bark::DATE_PALM_PLAIN,
    bark::JUNGLE_PLAIN,
    bark::POPLAR_BARK,
    bark::BAOBAB_BARK,
    bark::ACACIA_BARK,
    bark::DATE_PALM_BARK,
    WOOD,
    bark::PALE_WOOD,
    bark::RED_WOOD,
    bark::DARK_WOOD,
    bark::GREY_WOOD,
];
pub const LEAVES: Material = Material(20);
pub const CACTUS: Material = Material(24);
pub const CONIFER_NEEDLES: Material = Material(67);
pub const JUNGLE_LEAVES: Material = Material(68);
pub const SAVANNA_LEAVES: Material = Material(69);
pub const DRY_LEAVES: Material = Material(70);
/// R5's per-tree leaf shades: a brighter and a deeper leaf, and a bluer conifer needle.
pub const BRIGHT_LEAVES: Material = Material(80);
pub const DEEP_LEAVES: Material = Material(81);
pub const BLUE_NEEDLES: Material = Material(82);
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
// The blades of grass fur (#434).
pub const BRIGHT_GRASS: Material = Material(84);
pub const DEEP_GRASS: Material = Material(85);
pub const GRASS_TIP: Material = Material(86);
pub const STRAW_GRASS: Material = Material(87);
pub const STRAW_TIP: Material = Material(88);

/// Every Material that only ground cover is made of: what a Voxel of the cover can be besides the
/// leaves and twigs of the bushes (the tests read the cover through it).
pub const COVER_MATERIALS: [Material; 15] = [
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
    BRIGHT_GRASS,
    DEEP_GRASS,
    GRASS_TIP,
    STRAW_GRASS,
    STRAW_TIP,
];

/// Every Material that is a leaf of a Plant: the walk-through ones that a tree is made of.
pub const LEAF_MATERIALS: [Material; 30] = [
    bark::OAK_LEAVES,
    bark::LIGHT_OAK,
    bark::MAPLE_LEAVES,
    bark::LIGHT_MAPLE,
    bark::DEEP_MAPLE,
    bark::BEECH_LEAVES,
    bark::LIGHT_BEECH,
    bark::DEEP_BEECH,
    bark::LIGHT_LEAVES,
    bark::LIGHT_DEEP,
    bark::LIGHT_PALE,
    bark::LIGHT_BRIGHT,
    bark::LIGHT_JUNGLE,
    bark::LIGHT_SAVANNA,
    bark::LIGHT_BLUE_NEEDLES,
    bark::LIGHT_FIR_NEEDLES,
    bark::OLIVE_LEAVES,
    bark::GOLD_LEAVES,
    bark::LIGHT_NEEDLES,
    bark::DEEP_NEEDLES,
    species::PALE_LEAVES,
    species::FIR_NEEDLES,
    LEAVES,
    CONIFER_NEEDLES,
    JUNGLE_LEAVES,
    SAVANNA_LEAVES,
    DRY_LEAVES,
    BRIGHT_LEAVES,
    DEEP_LEAVES,
    BLUE_NEEDLES,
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
pub(super) fn middle(r: [f64; 3]) -> f64 {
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
pub(super) const LAND_MIN: f64 = 2.0 * M;
/// How far from a river's or a lake's water the band of riparian trees reaches: 40 m.
pub const BAND: f64 = 40.0;
/// How far into the shell a leaf clump's breaks go, in Voxels: from 2 to 4.
pub(super) const SHELL: (f64, f64) = (2.0, 4.0);
/// The Voxel size, in Voxels, up to which the shell is broken.
pub(super) const BREAKS_UP_TO: f64 = 2.0;
/// The depth (share of a cone tier's radius) and width (of the ratio of its cross-section's
/// axes) of the notches that make a conifer's tier ragged.
pub(super) const RAGGED_DEPTH: (f64, f64) = (0.72, 0.88);
pub(super) const RAGGED_WIDTH: (f64, f64) = (0.05, 0.10);
/// The hash salt of a conifer tier's notch yaw and count (5 to 9), seeded from the tier's base so
/// the notches do not line up into vertical slots.
pub(super) const CONE_SALT: u64 = 0x3d92_6e5b_a1c7_40f3;
/// The constant rotation pairs `(cos, sin)` of `2 pi / n` for `n` = 5 to 9 notches a tier.
pub(super) const NOTCH_TURNS: [[f64; 2]; 5] = [
    [0.309_016_994_374_947_45, 0.951_056_516_295_153_5],
    [0.5, 0.866_025_403_784_438_6],
    [0.623_489_801_858_733_6, 0.781_831_482_468_029_8],
    [
        std::f64::consts::FRAC_1_SQRT_2,
        std::f64::consts::FRAC_1_SQRT_2,
    ],
    [0.766_044_443_118_978, 0.642_787_609_686_539_3],
];

// The crowns of the leafy kinds (#403): a tree's trunk leans and forks, its limbs curve out and
// droop or turn up by a tropism, and each branch forks by the golden angle. The numbers are named
// so the structure is easy to tune.
pub(super) const TIP_RADIUS: f64 = 0.05;
/// What a branch counts for in the width rule of the levels, as a share of its width: the rule's
/// 1/8 of a Voxel is then half a Voxel.
pub(super) const BOUGH_WIDTH: f32 = 0.25;
/// The radius of a conifer's mass cone (levels 5 to 7), as a share of its tier's: what keeps its
/// leaf volume at levels 5 and 6 within the level test's band.
pub(super) const CONE_MASS: f64 = 1.18;
/// A conifer's whorls: this many and one more for every so many metres of height, the widest
/// share of its radius, and each this many steps between whorls deep, so that they overlap into
/// one ragged cone (#403).
pub(super) const CONE_TIERS: u64 = 8;
pub(super) const CONE_TIER_EVERY: f64 = 4.5;
pub(super) const CONE_WIDTH: f64 = 0.9;
pub(super) const CONE_DEPTH: (f64, f64) = (1.2, 1.65);
/// The radius of the needles round the trunk under each whorl above the lowest third, as a share
/// of the tier's below.
pub(super) const CONE_BETWEEN: f64 = 0.55;
/// The radius of the needles round the leader, in metres, on top of a hundredth of the height.
pub(super) const LEADER_RADIUS: f64 = 0.7;
/// A cluster's radius as a share of its kind's largest, least and greatest: the unlike sizes make
/// a crown read as masses and not as equal pads.
pub(super) const CLUSTER_VARY: (f64, f64) = (0.62, 1.30);
/// Two clusters of a limb whose centres are further apart than this share of the sum of their
/// radii get leaf between them, so that no limb ends in one ball on a bare stick: the clusters
/// between are this share of the radius of the pair, and at most [`JOIN_MOST`] to a gap.
pub(super) const JOIN: f64 = 0.95;
pub(super) const JOIN_SIZE: f64 = 0.78;
pub(super) const JOIN_MOST: usize = 3;
pub(super) const JOIN_LOOSE: usize = 3;
/// Two clusters closer than this share of the sum of their radii touch: at a share of one their
/// ragged edges still have sky between them.
pub(super) const TOUCH: f64 = 0.8;
pub(super) const HOLE_SALT: u64 = 0x2f6a_91d4_c08b_5e37;
/// Leaves are carved (see [`holes`]) at the levels whose Voxels are no wider than 20 cm (up to
/// level 2). Wider Voxels cannot show holes of 10 to 30 cm, only speckle: there a cluster is
/// solid and drawn smaller ([`holes::SHRINK`]), and so is a conifer's fine tier but for less
/// ([`CONE_FAR`]); at levels 6 to 8 the level-aware crown's limb masses and envelope take over.
pub(super) const CLUMP_UP_TO: f64 = 4.0;
/// A savanna's canopy radius as a share of its height, least and greatest.
pub(super) const UMBRELLA_REACH: (f64, f64) = (0.72, 0.92);
/// The level a conifer's mass cones start at, and their radius there as a share of the one at
/// levels 6 and 7.
pub(super) const CONE_MASS_FROM: u8 = 5;
pub(super) const FIFTH_CONE: f64 = 0.92;
/// What the radius of a conifer's fine tier is at levels 3 and 4, where it is solid. Shrunk as
/// far as a cluster is there, a snowy forest was thinner from above far off than near, and
/// thickened again at level 5.
pub(super) const CONE_FAR: (f64, f64) = (0.95, 1.03);
/// What a cluster's radius is at level 5, where it is not drawn as small as at levels 3 and 4
/// ([`holes::SHRINK`]).
pub(super) const FIFTH_SHRINK: f64 = 0.86;
/// A trunk above this share of the tree's height keeps a branch's width rule ([`BOUGH_WIDTH`]):
/// a level too coarse for the leaves round it would draw it brown through the far crown.
pub(super) const TRUNK_HIDDEN_FROM: f64 = 0.25;
/// The least radius of a trunk at a coarse level, as a share of a Voxel: half the diagonal of a
/// Voxel, so that every Voxel the trunk's axis crosses is of it and the trunk is one piece.
pub(super) const SOLID: f64 = 0.87;
/// A species' leaf cluster has no holes within this square of its distance from its middle (as
/// a share of its radius there).
pub(super) const HEART: f64 = 0.12;
/// The levels of the leaf prims of a crown: clusters at levels 0 to 5, one mass per limb at 6
/// and 7, one envelope at 8. Wood keeps the 1/8-width rule at every level.
pub(super) const CLUSTER_LEVELS: (u8, u8) = (0, 5);
pub(super) const MASS_LEVELS: (u8, u8) = (6, 7);
pub(super) const ENVELOPE_LEVEL: u8 = 8;
/// Set in a leaf prim's `lo` when that prim also claims the coarse Voxel that holds its centre at
/// levels 6 to 8, so every tree keeps at least one Voxel at the far levels even when its masses
/// and envelope are smaller than a Voxel.
pub(super) const CENTER_CLAIM: u8 = 0x80;
/// The cosine and sine of the golden angle (137.5 degrees), the roll between children.
pub(super) const GOLDEN: [f64; 2] = [-0.737_277_336_810_124, 0.675_590_207_615_660_4];
/// `tan(25/2)` degrees: the bound of the rational pair for a roll jitter of plus or minus 25
/// degrees, and the top of the leading-child down-angle band (10 to 25 degrees).
pub(super) const TAN_12_5: f64 = 0.221_694_662_642_939_88;
/// The rational tangent bands `tan(angle / 2)` of the down-angles: lateral 30 to 55 degrees,
/// leading child 10 to 25, trunk leader 25 to 45, conifer whorl branch 75 to 95 from vertical.
pub(super) const TURN_LATERAL: (f64, f64) = (0.267_949_192_431_122_7, 0.520_567_050_551_746_2);
pub(super) const TURN_DOMINANT: (f64, f64) = (0.087_488_663_525_924_01, TAN_12_5);
pub(super) const TURN_LEADER: (f64, f64) = (TAN_12_5, 0.414_213_562_373_095_03);
pub(super) const TURN_WHORL: (f64, f64) = (0.767_326_987_978_960_4, 1.091_308_501_069_271_4);
/// The bend at every joint of a branch: up for a leader or leading child, and down for a lateral,
/// growing with the length already grown; the jitter is per component; the per-tree straightness
/// multiplies it (R5).
pub(super) const TROPISM_UP: (f64, f64) = (0.10, 0.18);
pub(super) const TROPISM_DOWN: (f64, f64) = (0.06, 0.20);
pub(super) const JOINT_JITTER: f64 = 0.12;
/// The pipe rule's area shares: the dominant child takes 0.65 of the parent's area, the others
/// split 0.35; a trunk's lateral takes 0.35 of the trunk's area. A tip is never thinner than a
/// Voxel.
pub(super) const DOMINANT_SHARE: f64 = 0.65;
pub(super) const OTHER_SHARE: f64 = 0.35;
