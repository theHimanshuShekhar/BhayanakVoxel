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

mod cover;
mod holes;
#[cfg(test)]
mod porosity;
/// PROTOTYPE (#502), not to be merged: the shapes of the Plant kinds, for pictures.
pub mod proto;

/// Metres to Voxels.
const M: f64 = VOXELS_PER_METRE;

/// The Materials of the Plants: ids 18, 19, 20, 24, 67 to 70 and 80 to 82 of `materials.toml` (a
/// test checks them against it), and snow, which is [`SNOW`].
pub const BARK: Material = Material(18);
pub const WOOD: Material = Material(19);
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
pub const LEAF_MATERIALS: [Material; 8] = [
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
/// The hash salt of a conifer tier's notch yaw and count (5 to 9), seeded from the tier's base so
/// the notches do not line up into vertical slots.
const CONE_SALT: u64 = 0x3d92_6e5b_a1c7_40f3;
/// The constant rotation pairs `(cos, sin)` of `2 pi / n` for `n` = 5 to 9 notches a tier.
const NOTCH_TURNS: [[f64; 2]; 5] = [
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
const TIP_RADIUS: f64 = 0.05;
/// What a branch counts for in the width rule of the levels, as a share of its width: the rule's
/// 1/8 of a Voxel is then half a Voxel.
const BOUGH_WIDTH: f32 = 0.25;
/// The radius of a conifer's mass cone (levels 5 to 7), as a share of its tier's: what keeps its
/// leaf volume at levels 5 and 6 within the level test's band.
const CONE_MASS: f64 = 1.18;
/// A conifer's whorls: this many and one more for every so many metres of height, the widest
/// share of its radius, and each this many steps between whorls deep, so that they overlap into
/// one ragged cone (#403).
const CONE_TIERS: u64 = 8;
const CONE_TIER_EVERY: f64 = 4.5;
const CONE_WIDTH: f64 = 0.9;
const CONE_DEPTH: (f64, f64) = (1.2, 1.65);
/// The radius of the needles round the trunk under each whorl above the lowest third, as a share
/// of the tier's below.
const CONE_BETWEEN: f64 = 0.55;
/// The radius of the needles round the leader, in metres, on top of a hundredth of the height.
const LEADER_RADIUS: f64 = 0.7;
/// A cluster's radius as a share of its kind's largest, least and greatest: the unlike sizes make
/// a crown read as masses and not as equal pads.
const CLUSTER_VARY: (f64, f64) = (0.62, 1.30);
/// Two clusters of a limb whose centres are further apart than this share of the sum of their
/// radii get leaf between them, so that no limb ends in one ball on a bare stick: the clusters
/// between are this share of the radius of the pair, and at most [`JOIN_MOST`] to a gap.
const JOIN: f64 = 0.95;
const JOIN_SIZE: f64 = 0.78;
const JOIN_MOST: usize = 3;
const JOIN_LOOSE: usize = 3;
/// Two clusters closer than this share of the sum of their radii touch: at a share of one their
/// ragged edges still have sky between them.
const TOUCH: f64 = 0.8;
const HOLE_SALT: u64 = 0x2f6a_91d4_c08b_5e37;
/// Leaves are carved (see [`holes`]) at the levels whose Voxels are no wider than 20 cm (up to
/// level 2). Wider Voxels cannot show holes of 10 to 30 cm, only speckle: there a cluster is
/// solid and drawn smaller ([`holes::SHRINK`]), and so is a conifer's fine tier but for less
/// ([`CONE_FAR`]); at levels 6 to 8 the level-aware crown's limb masses and envelope take over.
const CLUMP_UP_TO: f64 = 4.0;
/// A savanna's canopy radius as a share of its height, least and greatest.
const UMBRELLA_REACH: (f64, f64) = (0.72, 0.92);
/// The level a conifer's mass cones start at, and their radius there as a share of the one at
/// levels 6 and 7.
const CONE_MASS_FROM: u8 = 5;
const FIFTH_CONE: f64 = 0.92;
/// What the radius of a conifer's fine tier is at levels 3 and 4, where it is solid. Shrunk as
/// far as a cluster is there, a snowy forest was thinner from above far off than near, and
/// thickened again at level 5.
const CONE_FAR: (f64, f64) = (0.95, 1.03);
/// What a cluster's radius is at level 5, where it is not drawn as small as at levels 3 and 4
/// ([`holes::SHRINK`]).
const FIFTH_SHRINK: f64 = 0.86;
/// A trunk above this share of the tree's height keeps a branch's width rule ([`BOUGH_WIDTH`]):
/// a level too coarse for the leaves round it would draw it brown through the far crown.
const TRUNK_HIDDEN_FROM: f64 = 0.25;
/// The levels of the leaf prims of a crown: clusters at levels 0 to 5, one mass per limb at 6
/// and 7, one envelope at 8. Wood keeps the 1/8-width rule at every level.
const CLUSTER_LEVELS: (u8, u8) = (0, 5);
const MASS_LEVELS: (u8, u8) = (6, 7);
const ENVELOPE_LEVEL: u8 = 8;
/// Set in a leaf prim's `lo` when that prim also claims the coarse Voxel that holds its centre at
/// levels 6 to 8, so every tree keeps at least one Voxel at the far levels even when its masses
/// and envelope are smaller than a Voxel.
const CENTER_CLAIM: u8 = 0x80;
/// The cosine and sine of the golden angle (137.5 degrees), the roll between children.
const GOLDEN: [f64; 2] = [-0.737_277_336_810_124, 0.675_590_207_615_660_4];
/// `tan(25/2)` degrees: the bound of the rational pair for a roll jitter of plus or minus 25
/// degrees, and the top of the leading-child down-angle band (10 to 25 degrees).
const TAN_12_5: f64 = 0.221_694_662_642_939_88;
/// The rational tangent bands `tan(angle / 2)` of the down-angles: lateral 30 to 55 degrees,
/// leading child 10 to 25, trunk leader 25 to 45, conifer whorl branch 75 to 95 from vertical.
const TURN_LATERAL: (f64, f64) = (0.267_949_192_431_122_7, 0.520_567_050_551_746_2);
const TURN_DOMINANT: (f64, f64) = (0.087_488_663_525_924_01, TAN_12_5);
const TURN_LEADER: (f64, f64) = (TAN_12_5, 0.414_213_562_373_095_03);
const TURN_WHORL: (f64, f64) = (0.767_326_987_978_960_4, 1.091_308_501_069_271_4);
/// The bend at every joint of a branch: up for a leader or leading child, and down for a lateral,
/// growing with the length already grown; the jitter is per component; the per-tree straightness
/// multiplies it (R5).
const TROPISM_UP: (f64, f64) = (0.10, 0.18);
const TROPISM_DOWN: (f64, f64) = (0.06, 0.20);
const JOINT_JITTER: f64 = 0.12;
/// The pipe rule's area shares: the dominant child takes 0.65 of the parent's area, the others
/// split 0.35; a trunk's lateral takes 0.35 of the trunk's area. A tip is never thinner than a
/// Voxel.
const DOMINANT_SHARE: f64 = 0.65;
const OTHER_SHARE: f64 = 0.35;
/// How a leafy kind's crown is built. `limbs` is the number of primary limbs the trunk forks
/// into (decurrent), laterals along an excurrent trunk, or limbs of each stem (multi-stem).
/// `children` is the branches a limb forks into and the twigs a branch forks into. The other
/// fields are shares or metres.
#[derive(Clone, Copy)]
struct CrownShape {
    limbs: (u64, u64),
    laterals: (u64, u64),
    children: (u64, u64),
    /// The share of the height between which the trunk forks (decurrent) or the laterals start
    /// and end (excurrent).
    fork_from: (f64, f64),
    fork_to: (f64, f64),
    /// Length of a primary limb as a share of the height, and of a branch or twig as a share of
    /// its parent.
    limb_len: (f64, f64),
    order_len: (f64, f64),
    /// The radius of a leaf cluster, in metres, and its flatter shape (vertical/horizontal).
    clump: (f64, f64),
    flat: f64,
    /// The share of the open places of the crown's plan that get a cluster, at and below the
    /// first height of [`FILL_HEIGHTS`] and at and above the second: a taller tree's limbs are
    /// longer and its clusters no bigger, so it needs more.
    fill: (f64, f64),
}

/// Broadleaf: a rounded, open crown on a bending trunk; decurrent (most), excurrent or
/// multi-stem.
const BROADLEAF_CROWN: CrownShape = CrownShape {
    limbs: (2, 4),
    laterals: (5, 9),
    children: (2, 3),
    fork_from: (0.35, 0.55),
    fork_to: (0.30, 0.90),
    limb_len: (0.20, 0.32),
    order_len: (0.60, 0.75),
    clump: (0.60, 1.00),
    flat: 0.92,
    fill: (0.12, 0.33),
};

/// Jungle: a tall buttressed clear bole with limbs only in its upper part and large clumps.
const JUNGLE_CROWN: CrownShape = CrownShape {
    limbs: (2, 4),
    laterals: (4, 7),
    children: (2, 3),
    fork_from: (0.62, 0.62),
    fork_to: (0.90, 0.95),
    limb_len: (0.23, 0.36),
    order_len: (0.60, 0.75),
    clump: (0.90, 1.45),
    flat: 0.92,
    fill: (0.38, 0.38),
};

/// Savanna: a short trunk forking low into a flat, wide crown of sinuous limbs.
/// [`Habit::Umbrella`] draws its own limbs, so the fields of the branching habits are not read
/// (they are the broadleaf's).
const SAVANNA_CROWN: CrownShape = CrownShape {
    fork_from: (0.30, 0.50),
    clump: (0.60, 1.00),
    flat: 0.58,
    fill: (0.55, 0.55),
    ..BROADLEAF_CROWN
};

/// How a leafy tree's trunk is built (R1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Habit {
    /// The trunk ends at the fork in 2 to 4 leaders (oak, maple; savanna).
    Decurrent,
    /// A leader to near the top with 5 to 9 staggered laterals (ash, birch; broadleaf).
    Excurrent,
    /// Two or three trunks from the foot (rare broadleaf).
    MultiStem,
    /// The trunk forks low into limbs that climb and spread to one flat canopy (savanna).
    Umbrella,
}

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

    /// The two or three leaf Materials of a tree of the kind, for the per-tree shade (R5).
    fn leaf_shades(self) -> &'static [Material] {
        match self {
            Kind::Broadleaf | Kind::Bush => &[LEAVES, BRIGHT_LEAVES, DEEP_LEAVES],
            Kind::Conifer | Kind::Shrub => &[CONIFER_NEEDLES, BLUE_NEEDLES],
            Kind::Jungle => &[JUNGLE_LEAVES, DEEP_LEAVES, BRIGHT_LEAVES],
            Kind::Savanna => &[SAVANNA_LEAVES, DRY_LEAVES],
            _ => &[],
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

/// One solid of a Plant, in the tree's local frame: Voxels along the frame's ahead, across and
/// up from the anchor. The coordinates are `f32` so that a tree's shapes stay small in the sites
/// cache (a tree reaches at most about 840 Voxels from its anchor, which an `f32` holds to a
/// ten-thousandth of a Voxel); the arithmetic that tests them is `f64` after the conversion.
#[derive(Clone, Copy, Debug)]
enum Shape {
    /// A capsule whose radius goes from `ra` at `a` to `rb` at `a + ab`.
    Limb {
        a: [f32; 3],
        ab: [f32; 3],
        ra: f32,
        rb: f32,
        /// A trunk's base goes down by a Voxel of a coarse level, to the ground that the level
        /// has under it.
        rooted: bool,
    },
    /// An ellipsoid of leaves, along the tree's frame.
    Blob { c: [f32; 3], r: [f32; 3] },
    /// A cone of leaves, apex up: its base's middle, its height and its base's radius.
    Cone {
        base: [f32; 3],
        height: f32,
        radius: f32,
    },
}

fn as_f32(l: [f64; 3]) -> [f32; 3] {
    l.map(|c| c as f32)
}

impl Shape {
    /// A sphere (centre, radius) in the tree's local frame that holds the shape at level 0.
    fn sphere(&self) -> ([f64; 3], f64) {
        match *self {
            Shape::Limb { a, ab, ra, rb, .. } => {
                let (a, ab) = (a.map(f64::from), ab.map(f64::from));
                (
                    plus(a, ab, 0.5),
                    0.5 * distance(ab) + f64::from(ra).max(f64::from(rb)),
                )
            }
            Shape::Blob { c, r } => {
                let (c, r) = (c.map(f64::from), r.map(f64::from));
                (c, r[0].max(r[1]).max(r[2]))
            }
            // The least sphere on the axis that holds the apex and the base's rim: through both
            // where the cone is taller than wide, and the base's own where it is not.
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                let (base, height, radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                if height > radius {
                    let z = (height * height - radius * radius) / (2.0 * height);
                    (plus(base, [0.0, 0.0, 1.0], z), height - z)
                } else {
                    (base, radius)
                }
            }
        }
    }
}

/// The level of a Voxel `size` Voxels wide, which is a power of two: the exponent of the `f64`.
fn level_of(size: f64) -> u8 {
    let bits = size.max(1.0).to_bits();
    (((bits >> 52) & 0x7ff) as i64 - 1023).clamp(0, 31) as u8
}

/// The highest level at which a part `width` Voxels wide is at least 1/8 of a Voxel across (or
/// level 0, which always shows): the old width rule, kept for wood and for ground cover's leaves.
fn band_for_width(width: f32) -> u8 {
    let limit = f64::from(width) * 8.0;
    let mut hi = 0;
    for level in 1..=MAX_LEVEL as u8 {
        if f64::from(1u32 << level) <= limit {
            hi = level;
        } else {
            break;
        }
    }
    hi
}

impl Prim {
    fn new(shape: Shape, material: Material, leaf: bool, width: f64) -> Prim {
        let width = width as f32;
        let hi = if leaf {
            band_for_width(width)
        } else {
            MAX_LEVEL as u8
        };
        Prim {
            shape,
            material,
            leaf,
            lo: 0,
            hi,
            width,
        }
    }

    /// The same prim with an explicit band of levels at which a leaf is drawn.
    fn banded(mut self, (lo, hi): (u8, u8)) -> Prim {
        self.lo = lo;
        self.hi = hi;
        self
    }

    /// Whether the prim is there at `level`: a leaf by its band, wood by its width (1/8 of a
    /// Voxel, and always at level 0).
    fn shows(&self, level: u8) -> bool {
        if self.leaf {
            self.lo & !CENTER_CLAIM <= level && level <= self.hi
        } else {
            let size = f64::from(1u32 << level);
            level == 0 || f64::from(self.width) * 8.0 >= size
        }
    }

    /// Whether the prim claims the coarse Voxel holding its centre at levels 6 to 8.
    fn claims_center(&self) -> bool {
        self.leaf && self.lo & CENTER_CLAIM != 0
    }

    /// The centre of a leaf prim in the tree's local frame, if it has one.
    fn center_local(&self) -> Option<[f64; 3]> {
        match self.shape {
            Shape::Blob { c, .. } => Some(c.map(f64::from)),
            Shape::Cone { base, height, .. } => {
                let mut c = base.map(f64::from);
                c[2] += f64::from(height) * 0.5;
                Some(c)
            }
            Shape::Limb { .. } => None,
        }
    }

    /// The sphere that holds the prim in the tree's local frame.
    fn sphere(&self) -> ([f64; 3], f64) {
        self.shape.sphere()
    }
}

#[derive(Clone, Copy, Debug)]
struct Prim {
    shape: Shape,
    material: Material,
    leaf: bool,
    /// The levels at which a leaf prim is drawn: inclusive `lo` and `hi`.
    lo: u8,
    hi: u8,
    /// How wide the part is, in Voxels (the wood width rule, and the hash).
    width: f32,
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

/// A leaf cluster waiting to be emitted: its tree-local centre and radii in metres, and the
/// primary limb it belongs to (for the limb mass at coarse levels).
#[derive(Clone, Copy)]
struct ClusterSite {
    limb: usize,
    c: [f64; 3],
    r: [f64; 3],
}

/// Builds a tree's shapes in the frame at its anchor, with local coordinates in metres (x ahead,
/// y across, z up).
struct Builder<'a> {
    frame: [[f64; 3]; 3],
    wood: Vec<Prim>,
    leaf: Vec<Prim>,
    clusters: Vec<ClusterSite>,
    dice: &'a mut Dice,
    /// A fast per-tree stream for the crown's geometry, seeded from the tree's [`Dice`] so the
    /// shape is deterministic and independent of the thread; the placement and the other kinds
    /// keep drawing from `Dice`.
    rng: u64,
    extents: Extents,
    /// How much the ground rises along the frame's ahead and across, a metre a metre (the clump
    /// of ground cover follows it; zero for a tree).
    tilt: [f64; 2],
}

fn length(l: [f64; 3]) -> f64 {
    distance(l)
}

impl<'a> Builder<'a> {
    fn new(frame: [[f64; 3]; 3], dice: &'a mut Dice) -> Builder<'a> {
        Builder {
            frame,
            wood: Vec::new(),
            leaf: Vec::new(),
            clusters: Vec::new(),
            dice,
            rng: 0,
            extents: Extents::default(),
            tilt: [0.0; 2],
        }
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

    /// A branch of a crown. A coarser level draws it only while it is at least half a Voxel
    /// wide, not the 1/8 of other wood: wood wins over leaves, so a twig drawn a whole coarse
    /// Voxel wide would turn a far crown brown.
    fn bough(&mut self, a: [f64; 3], b: [f64; 3], radii: (f64, f64)) {
        self.limb(a, b, radii, BARK);
        let prim = self.wood.last_mut().expect("the limb");
        prim.width *= BOUGH_WIDTH;
    }

    fn limb_rooted(
        &mut self,
        a: [f64; 3],
        b: [f64; 3],
        (ra, rb): (f64, f64),
        material: Material,
        rooted: bool,
    ) {
        self.track(a, ra, ra);
        self.track(b, rb, rb);
        let (a, b) = (a.map(|c| c * M), b.map(|c| c * M));
        let ab: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        self.wood.push(Prim::new(
            Shape::Limb {
                a: as_f32(a),
                ab: as_f32(ab),
                ra: (ra * M) as f32,
                rb: (rb * M) as f32,
                rooted,
            },
            material,
            false,
            (ra + rb) * M,
        ));
    }

    /// A clump of leaves: an ellipsoid with the radii `r` (x, y, z) at `c`.
    fn blob(&mut self, c: [f64; 3], r: [f64; 3], material: Material) {
        self.blob_band(c, r, material, None);
    }

    /// A leaf ellipsoid with an explicit band of levels.
    fn blob_band(
        &mut self,
        c: [f64; 3],
        r: [f64; 3],
        material: Material,
        levels: Option<(u8, u8)>,
    ) {
        self.track(c, r[0].max(r[1]), r[2]);
        let mut prim = Prim::new(
            Shape::Blob {
                c: as_f32(c.map(|v| v * M)),
                r: as_f32(r.map(|v| v * M)),
            },
            material,
            true,
            2.0 * M * middle(r),
        );
        if let Some(levels) = levels {
            prim = prim.banded(levels);
        }
        self.leaf.push(prim);
    }

    fn cone_band(
        &mut self,
        base: [f64; 3],
        height: f64,
        radius: f64,
        material: Material,
        levels: Option<(u8, u8)>,
    ) {
        self.track(base, radius, 0.0);
        self.track([base[0], base[1], base[2] + height], 0.0, 0.0);
        let mut prim = Prim::new(
            Shape::Cone {
                base: as_f32(base.map(|v| v * M)),
                height: (height * M) as f32,
                radius: (radius * M) as f32,
            },
            material,
            true,
            2.0 * M * radius,
        );
        if let Some(levels) = levels {
            prim = prim.banded(levels);
        }
        self.leaf.push(prim);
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

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn scaled(a: [f64; 3], s: f64) -> [f64; 3] {
    a.map(|c| c * s)
}

fn add3(a: [f64; 3], b: [f64; 3], c: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0] + c[0], a[1] + b[1] + c[1], a[2] + b[2] + c[2]]
}

fn unit3(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    unit(v).unwrap_or(fallback)
}

fn turn_pair(roll: [f64; 2], pair: [f64; 2]) -> [f64; 2] {
    [
        roll[0] * pair[0] - roll[1] * pair[1],
        roll[0] * pair[1] + roll[1] * pair[0],
    ]
}

/// Which way a branch turns at its joints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tropism {
    Up,
    Down,
}

/// A branch's grown polyline (at most four segments): its points, each segment's direction and
/// its radius at each point, all in tree-local metres. Fixed-size, so growing a tree allocates
/// nothing for its branches.
#[derive(Clone, Copy)]
struct Path {
    points: [[f64; 3]; 5],
    dirs: [[f64; 3]; 4],
    radii: [f64; 5],
    len: usize,
    grown: f64,
}

impl Path {
    fn new(start: [f64; 3], r0: f64) -> Path {
        Path {
            points: [start; 5],
            dirs: [[0.0, 0.0, 1.0]; 4],
            radii: [r0; 5],
            len: 1,
            grown: 0.0,
        }
    }

    fn push(&mut self, point: [f64; 3], dir: [f64; 3], r: f64, len: f64) {
        let i = self.len;
        if i < self.points.len() {
            self.points[i] = point;
            self.radii[i] = r;
            if i > 0 && i - 1 < self.dirs.len() {
                self.dirs[i - 1] = dir;
            }
            self.len += 1;
            self.grown += len;
        }
    }

    /// The point, direction and radius at `t` of its length (0 to 1).
    fn at(&self, t: f64) -> ([f64; 3], [f64; 3], f64) {
        let n = self.len.saturating_sub(1);
        if n == 0 {
            return (self.points[0], [0.0, 0.0, 1.0], self.radii[0]);
        }
        let f = t.clamp(0.0, 1.0) * n as f64;
        let i = (f.floor() as usize).min(n - 1);
        let u = f - i as f64;
        let (a, b) = (self.points[i], self.points[i + 1]);
        let p = plus(a, minus(b, a), u);
        let r = self.radii[i] + (self.radii[i + 1] - self.radii[i]) * u;
        (p, self.dirs[i], r)
    }
}

const MASS_FLAT: f64 = 0.85;
const MASS_TARGET: f64 = 1.85;
const ENVELOPE_FLAT: f64 = 0.9;
const ENVELOPE_TARGET: f64 = 1.6;

/// `x` to the one third by bisection, with only `+ - * /` and comparisons (ADR 0003).
fn cube_root(x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    let (mut lo, mut hi) = (0.0_f64, if x < 1.0 { 1.0 } else { x });
    for _ in 0..24 {
        let mid = (lo + hi) * 0.5;
        if mid * mid * mid < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    (lo + hi) * 0.5
}

/// A cluster's radius as a share of the crown's clump radius, and its height as a share of that
/// radius times the clump's flatness.
const CLUSTER_SIZE: f64 = 0.95;
const CLUSTER_SQUASH: f64 = 0.75;
/// The crown is filled where it is open seen from above (#403): the plan of the crown, out to
/// `FILL_REACH` of its radius, is laid with a jittered grid `FILL_CELL` cluster radii apart, and a
/// place no cluster covers (within `FILL_COVER` of its radius) may get one, if a cluster is within
/// `FILL_NEAR` cells to hang it from.
const FILL_REACH: f64 = 0.8;
/// The heights in metres between which a crown's [`CrownShape::fill`] goes from its first share
/// to its second.
const FILL_HEIGHTS: (f64, f64) = (10.0, 20.0);
const FILL_CELL: f64 = 1.2;
const FILL_COVER: f64 = 0.75;
const FILL_NEAR: f64 = 3.0;
/// A tall crown's fill lies in a dome: its middle this far up from the lowest cluster to the
/// highest, its half depth at least this share of the crown radius.
const FILL_MIDDLE: f64 = 0.45;
const FILL_DEPTH: f64 = 0.8;
/// A flat crown's fill lies this many cluster radii at most off the height of its neighbour.
const FILL_FLAT_DEPTH: f64 = 0.6;
/// A crown squashed less than this is tall enough for a domed fill.
const TALL_CROWN: f64 = 0.6;

impl Builder<'_> {
    /// Seed the crown's stream from the tree's dice (two draws, in a fixed order).
    fn seed_crown(&mut self) {
        let a = self.dice.next().to_bits();
        let b = self.dice.next().to_bits();
        self.rng = (a ^ b.rotate_left(17)) | 1;
    }

    /// The next 64 bits of the crown's stream: xorshift64* (deterministic, seeded from the
    /// tree's dice, and much cheaper than hashing a coordinate for every draw).
    fn rnd_u64(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// The next value of the crown's stream, in [0, 1): exact 53 bits.
    fn rnd(&mut self) -> f64 {
        (self.rnd_u64() >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    }

    fn rnd_between(&mut self, (lo, hi): (f64, f64)) -> f64 {
        lo + (hi - lo) * self.rnd()
    }

    fn rnd_count(&mut self, (lo, hi): (u64, u64)) -> u64 {
        (lo + (self.rnd() * (hi - lo + 1) as f64) as u64).min(hi)
    }

    fn crown_heading(&mut self) -> [f64; 2] {
        let (x, y) = (self.rnd_between((-1.0, 1.0)), self.rnd_between((-1.0, 1.0)));
        let n = (x * x + y * y).sqrt();
        if n < 1e-6 { [1.0, 0.0] } else { [x / n, y / n] }
    }

    /// Turn a roll by the golden angle and a jitter of up to plus or minus 25 degrees, both steps
    /// by a constant or rational pair (no trig).
    fn golden_step(&mut self, roll: &mut [f64; 2]) {
        *roll = turn_pair(*roll, GOLDEN);
        let t = self.rnd_between((-TAN_12_5, TAN_12_5));
        let d = 1.0 + t * t;
        *roll = turn_pair(*roll, [(1.0 - t * t) / d, 2.0 * t / d]);
    }

    /// Turn `dir` away by an angle whose half-tangent is drawn from `band`, in the direction of
    /// `roll` around `dir`.
    fn turn_dir(&mut self, dir: [f64; 3], roll: [f64; 2], band: (f64, f64)) -> [f64; 3] {
        let t = self.rnd_between(band);
        let d = 1.0 + t * t;
        let (cos, sin) = ((1.0 - t * t) / d, 2.0 * t / d);
        let [ahead, aside, _] = self.frame;
        let reference = if dot(dir, ahead).abs() < 0.85 {
            ahead
        } else {
            aside
        };
        let u = unit3(minus(reference, scaled(dir, dot(reference, dir))), aside);
        let v = cross(dir, u);
        let w = add3(scaled(u, roll[0]), scaled(v, roll[1]), [0.0; 3]);
        // dir, u and v are orthonormal and roll and (cos, sin) are unit, so the result is unit.
        add3(scaled(dir, cos), scaled(w, sin), [0.0; 3])
    }

    /// Make a branch from `start` in `dir` of `length` metres and radius `r0` metres, with
    /// `segments` capsules, a tropism at each joint and jitter, shortening only at the side or
    /// height limit. `order`: 2 limb, 1 branch, 0 twig; each ends in a leaf cluster.
    #[allow(clippy::too_many_arguments)]
    fn grow_branch(
        &mut self,
        start: [f64; 3],
        dir: [f64; 3],
        length: f64,
        r0: f64,
        order: u8,
        tropism: Tropism,
        straightness: f64,
        limb: usize,
        side_limit: f64,
        up_limit: f64,
        shape: &CrownShape,
    ) {
        let segments: usize = match order {
            2 => 4,
            1 => 3,
            _ => 2,
        };
        let step = length / f64::from(segments as u32);
        let mut path = Path::new(start, r0);
        let mut p = start;
        let mut r = r0;
        let mut d = unit3(dir, [0.0, 0.0, 1.0]);
        let mut side_from = (p[0] * p[0] + p[1] * p[1]).sqrt();
        for i in 0..segments {
            let mut f: f64 = 1.0;
            let p2 = plus(p, d, step);
            let side_to = (p2[0] * p2[0] + p2[1] * p2[1]).sqrt();
            if side_to > side_limit && side_to > side_from {
                f = f.min(((side_limit - side_from) / (side_to - side_from)).clamp(0.0, 1.0));
            }
            if p2[2] > up_limit && d[2] > 0.0 {
                f = f.min(((up_limit - p[2]) / (d[2] * step)).clamp(0.0, 1.0));
            }
            if f <= 1e-4 {
                break;
            }
            let len = step * f;
            let p2 = plus(p, d, len);
            let taper = self.rnd_between((0.10, 0.15));
            let r2 = (r * (1.0 - taper)).max(TIP_RADIUS);
            self.bough(p, p2, (r, r2));
            path.push(p2, d, r2, len);
            p = p2;
            r = r2;
            side_from = side_to;
            if f < 1.0 {
                break;
            }
            if i + 1 < segments {
                let frac = (i + 1) as f64 / segments as f64;
                let a = self.rnd_u64();
                let f = |shift: u32| ((a >> shift) & 0xfff) as f64 * (1.0 / 4095.0);
                let k = match tropism {
                    Tropism::Up => TROPISM_UP.0 + (TROPISM_UP.1 - TROPISM_UP.0) * f(0),
                    Tropism::Down => {
                        -(TROPISM_DOWN.0 + (TROPISM_DOWN.1 - TROPISM_DOWN.0) * f(0)) * frac
                    }
                } * straightness;
                let jitter = [
                    (-JOINT_JITTER + 2.0 * JOINT_JITTER * f(12)),
                    (-JOINT_JITTER + 2.0 * JOINT_JITTER * f(24)),
                    (-JOINT_JITTER + 2.0 * JOINT_JITTER * f(36)),
                ];
                d = unit3(add3(d, jitter, [0.0, 0.0, k]), d);
            }
        }
        // Leaf clusters at the tip of every limb, branch and twig, so that no end is bare.
        let (end, _, _) = path.at(1.0);
        self.add_cluster(limb, end, shape);
        if order > 0 && path.grown > 0.05 {
            let n = if self.rnd() < 0.45 {
                shape.children.1
            } else {
                shape.children.0
            };
            let mut roll = self.crown_heading();
            for k in 0..n {
                if k > 0 {
                    self.golden_step(&mut roll);
                }
                let t = 0.35
                    + 0.60
                        * ((k as f64 + self.rnd_between((0.0, 0.65))) / n as f64).clamp(0.0, 1.0);
                let (at, pdir, pr) = path.at(t);
                let band = if k == 0 { TURN_DOMINANT } else { TURN_LATERAL };
                let child_dir = self.turn_dir(pdir, roll, band);
                let child_len = path.grown * {
                    let u = self.rnd();
                    let u2 = u * u;
                    shape.order_len.1 - (shape.order_len.1 - shape.order_len.0) * u2 * u2
                };
                let share = if k == 0 {
                    DOMINANT_SHARE
                } else {
                    OTHER_SHARE / (n - 1) as f64
                };
                let child_r = (pr * share.sqrt()).max(TIP_RADIUS);
                let child_tropism = if k == 0 { Tropism::Up } else { Tropism::Down };
                self.grow_branch(
                    at,
                    child_dir,
                    child_len,
                    child_r,
                    order - 1,
                    child_tropism,
                    straightness,
                    limb,
                    side_limit,
                    up_limit,
                    shape,
                );
            }
        }
    }

    /// A leaf cluster's radii and centre: smaller and flattened, jittered, lifted a little.
    fn add_cluster(&mut self, limb: usize, c: [f64; 3], shape: &CrownShape) {
        let (r, offset) = {
            let a = self.rnd_u64();
            let b = self.rnd_u64();
            let f = |bits: u64, shift: u32| ((bits >> shift) & 0xfff) as f64 * (1.0 / 4095.0);
            let base = shape.clump.1;
            let s = CLUSTER_VARY.0 + (CLUSTER_VARY.1 - CLUSTER_VARY.0) * f(a, 0);
            let size = base * s * CLUSTER_SIZE;
            let radii = [
                size * (0.99 + 0.15 * f(a, 24)),
                size * (0.99 + 0.15 * f(a, 36)),
                size * shape.flat * CLUSTER_SQUASH * (0.85 + 0.25 * f(a, 48)),
            ];
            let off = [
                (-0.18 + 0.36 * f(b, 0)) * base,
                (-0.18 + 0.36 * f(b, 12)) * base,
                (-0.12 + 0.24 * f(b, 24)) * base * shape.flat,
            ];
            (radii, off)
        };
        let c = [
            c[0] + offset[0],
            c[1] + offset[1],
            c[2] + offset[2] + 0.2 * r[2],
        ];
        self.clusters.push(ClusterSite { limb, c, r });
    }

    /// The trunk's S-curved path from the ground (embedded) to `top_z`, ending at `end_xy`.
    fn trunk_path(
        &mut self,
        height: f64,
        (top_z, end_xy): (f64, [f64; 2]),
        segments: usize,
    ) -> [[f64; 3]; 5] {
        let (d1, d2, a, b) = {
            let d = &mut *self;
            let d1 = [d.rnd_between((-1.0, 1.0)), d.rnd_between((-1.0, 1.0))];
            let n = (d1[0] * d1[0] + d1[1] * d1[1]).sqrt().max(1e-6);
            let d1 = [d1[0] / n, d1[1] / n];
            let d2 = [d.rnd_between((-1.0, 1.0)), d.rnd_between((-1.0, 1.0))];
            let n = (d2[0] * d2[0] + d2[1] * d2[1]).sqrt().max(1e-6);
            let d2 = [d2[0] / n, d2[1] / n];
            (
                d1,
                d2,
                d.rnd_between((0.02, 0.06)) * height,
                d.rnd_between((0.02, 0.06)) * height,
            )
        };
        let c1 = [d1[0] * a, d1[1] * a];
        let c2 = [end_xy[0] - d2[0] * b, end_xy[1] - d2[1] * b];
        let mut points = [[0.0; 3]; 5];
        for (i, point) in points.iter_mut().enumerate().take(segments.min(4) + 1) {
            let t = i as f64 / segments as f64;
            let mt = 1.0 - t;
            let w1 = 3.0 * mt * mt * t;
            let w2 = 3.0 * mt * t * t;
            let w3 = t * t * t;
            *point = [
                w1 * c1[0] + w2 * c2[0] + w3 * end_xy[0],
                w1 * c1[1] + w2 * c2[1] + w3 * end_xy[1],
                -EMBED + (top_z + EMBED) * t,
            ];
        }
        points
    }

    /// Add the trunk's capsules along `path`, tapering from `trunk` at the foot.
    fn trunk_capsules(&mut self, path: &[[f64; 3]], trunk: f64, height: f64) {
        for (i, pair) in path.windows(2).enumerate() {
            let (a, b) = (pair[0], pair[1]);
            let (ra, rb) = (
                trunk_radius(trunk, height, a[2]),
                trunk_radius(trunk, height, b[2]),
            );
            if i == 0 {
                self.limb_rooted(a, b, (ra, rb), BARK, true);
            } else {
                self.limb(a, b, (ra, rb), BARK);
            }
            if a[2] > TRUNK_HIDDEN_FROM * height {
                self.wood.last_mut().expect("the trunk").width *= BOUGH_WIDTH;
            }
        }
    }

    /// A leafy tree's crown: a leaning S-curved trunk in one of the habits, three orders of
    /// curving, drooping or turning-up limbs and twigs (R1), leaf clusters at their ends (R2,
    /// #403), and the level-aware leaf masses and envelope (R3). The [`Habit::Umbrella`] has
    /// limbs of its own ([`Builder::umbrella`]).
    #[allow(clippy::too_many_arguments)]
    fn leafy_crown(
        &mut self,
        height: f64,
        trunk: f64,
        lean: [f64; 2],
        leaf: Material,
        shape: &CrownShape,
        side_limit: f64,
        habit: Habit,
    ) {
        self.wood.reserve(160);
        self.leaf.reserve(96);
        self.clusters.reserve(96);
        let straightness = self.rnd_between((0.65, 1.35));
        let up_limit = (UP_REACH / M) - shape.clump.1 * 1.8;
        match habit {
            Habit::MultiStem => {
                let mut lim = 0usize;
                let stems = self.rnd_count((2, 3));
                for _ in 0..stems {
                    let stem_top = height * self.rnd_between((0.72, 0.88));
                    let turn = self.crown_heading();
                    let spread = self.rnd_between((0.10, 0.24));
                    let end_xy = [
                        lean[0] * stem_top / height + turn[0] * stem_top * spread,
                        lean[1] * stem_top / height + turn[1] * stem_top * spread,
                    ];
                    let path = self.trunk_path(height, (stem_top, end_xy), 4);
                    let stem_trunk = trunk * self.rnd_between((0.70, 0.85));
                    self.trunk_capsules(&path[..], stem_trunk, height);
                    let from = stem_top * 0.35;
                    let n = self.rnd_count(shape.limbs);
                    let mut roll = self.crown_heading();
                    for k in 0..n {
                        if k > 0 {
                            self.golden_step(&mut roll);
                        }
                        let z = from
                            + (stem_top - from)
                                * ((k as f64 + self.rnd_between((0.0, 0.65))) / n as f64)
                                    .clamp(0.0, 1.0);
                        let at = point_at_height(&path, z);
                        let pdir = unit3(
                            minus(
                                point_at_height(&path, (z + 0.25).min(stem_top)),
                                point_at_height(&path, (z - 0.25).max(-EMBED)),
                            ),
                            [0.0, 0.0, 1.0],
                        );
                        let dir = self.turn_dir(pdir, roll, TURN_LATERAL);
                        let len = height
                            * {
                                let u = self.rnd();
                                shape.limb_len.1 - (shape.limb_len.1 - shape.limb_len.0) * u * u
                            }
                            * 0.85;
                        let pr = trunk_radius(stem_trunk, height, z);
                        let r0 = (pr * (OTHER_SHARE / n as f64).sqrt()).max(TIP_RADIUS);
                        self.grow_branch(
                            at,
                            dir,
                            len,
                            r0,
                            2,
                            Tropism::Down,
                            straightness,
                            lim,
                            side_limit,
                            up_limit,
                            shape,
                        );
                        lim += 1;
                    }
                }
            }
            Habit::Umbrella => self.umbrella(height, trunk, lean, shape, side_limit),
            Habit::Decurrent => {
                let fork_z = height * self.rnd_between(shape.fork_from);
                let end_xy = [lean[0] * fork_z / height, lean[1] * fork_z / height];
                let path = self.trunk_path(height, (fork_z, end_xy), 4);
                self.trunk_capsules(&path[..], trunk, height);
                let (start, pdir, pr) = (
                    path[4],
                    unit3(minus(path[4], path[3]), [0.0, 0.0, 1.0]),
                    trunk_radius(trunk, height, fork_z),
                );
                let n = self.rnd_count(shape.limbs);
                let mut roll = self.crown_heading();
                for k in 0..n {
                    if k > 0 {
                        self.golden_step(&mut roll);
                    }
                    let dir = self.turn_dir(pdir, roll, TURN_LEADER);
                    let len = height * {
                        let u = self.rnd();
                        shape.limb_len.1 - (shape.limb_len.1 - shape.limb_len.0) * u * u
                    };
                    let share = if k == 0 {
                        DOMINANT_SHARE
                    } else {
                        OTHER_SHARE / (n - 1) as f64
                    };
                    let r0 = (pr * share.sqrt()).max(TIP_RADIUS);
                    self.grow_branch(
                        start,
                        dir,
                        len,
                        r0,
                        2,
                        Tropism::Up,
                        straightness,
                        k as usize,
                        side_limit,
                        up_limit,
                        shape,
                    );
                }
            }
            Habit::Excurrent => {
                let top = height * self.rnd_between((0.88, 0.95));
                let end_xy = [lean[0] * top / height, lean[1] * top / height];
                let path = self.trunk_path(height, (top, end_xy), 4);
                self.trunk_capsules(&path[..], trunk, height);
                let (from, to) = if shape.clump.0 >= 0.80 {
                    (height * shape.fork_from.0, top * shape.fork_to.1)
                } else {
                    (top * 0.30, top * 0.95)
                };
                let n = self.rnd_count(shape.laterals);
                let mut roll = self.crown_heading();
                for k in 0..n {
                    if k > 0 {
                        self.golden_step(&mut roll);
                    }
                    let z = from
                        + (to - from)
                            * ((k as f64 + self.rnd_between((0.0, 0.65))) / n as f64)
                                .clamp(0.0, 1.0);
                    let z = z.min(top * 0.98);
                    let at = point_at_height(&path, z);
                    let pdir = unit3(
                        minus(
                            point_at_height(&path, (z + 0.3).min(top)),
                            point_at_height(&path, (z - 0.3).max(-EMBED)),
                        ),
                        [0.0, 0.0, 1.0],
                    );
                    let dir = self.turn_dir(pdir, roll, TURN_LATERAL);
                    let len = height * {
                        let u = self.rnd();
                        shape.limb_len.1 - (shape.limb_len.1 - shape.limb_len.0) * u * u
                    };
                    let pr = trunk_radius(trunk, height, z);
                    let r0 = (pr * (OTHER_SHARE / n as f64).sqrt()).max(TIP_RADIUS);
                    self.grow_branch(
                        at,
                        dir,
                        len,
                        r0,
                        2,
                        Tropism::Down,
                        straightness,
                        k as usize,
                        side_limit,
                        up_limit,
                        shape,
                    );
                }
                // The leader ends in leaf, not in a bare end in the open middle of the crown.
                for c in [path[4], point_at_height(&path, top - shape.clump.1 * 1.1)] {
                    // It is of the limb that is nearest, which [`join_clusters`] joins it to.
                    let near = |s: &ClusterSite| length(std::array::from_fn(|x| s.c[x] - c[x]));
                    let limb = self
                        .clusters
                        .iter()
                        .min_by(|a, b| near(a).total_cmp(&near(b)))
                        .map_or(0, |s| s.limb);
                    self.add_cluster(limb, c, shape);
                }
            }
        }
        // A vertical axis through the foot, close to the leaning trunk, that the fill is laid
        // round.
        let axis = [[0.0, 0.0, -EMBED], [lean[0] * 0.5, lean[1] * 0.5, height]];
        self.finish_leafy_crown(leaf, shape, &axis);
    }

    /// A savanna's umbrella: a low fork into limbs that climb and spread to one flat canopy, as
    /// wide as the tree is high or wider, each limb and its two side branches ending in leaf.
    /// Returns how many limbs it has.
    fn umbrella(
        &mut self,
        height: f64,
        trunk: f64,
        lean: [f64; 2],
        shape: &CrownShape,
        side_limit: f64,
    ) {
        let fork_z = height * self.rnd_between(shape.fork_from);
        let end_xy = [lean[0] * fork_z / height, lean[1] * fork_z / height];
        let path = self.trunk_path(height, (fork_z, end_xy), 4);
        self.trunk_capsules(&path[..], trunk, height);
        let start = path[4];
        let pr = trunk_radius(trunk, height, fork_z);
        let canopy = height * self.rnd_between((0.82, 0.90));
        let reach = (height * self.rnd_between(UMBRELLA_REACH)).min(side_limit);
        let n = self.rnd_count((3, 4));
        let r0 = (pr * 0.6).max(TIP_RADIUS);
        let mut roll = self.crown_heading();
        for k in 0..n {
            if k > 0 {
                self.golden_step(&mut roll);
            }
            let limb = k as usize;
            let rho = reach * self.rnd_between((0.75, 1.0));
            let z = canopy + height * self.rnd_between((-0.03, 0.04));
            // A point `out` along the limb's heading and `turn` to its side, at `z`.
            let at = |out: f64, turn: f64, z: f64| {
                [
                    start[0] + roll[0] * out - roll[1] * turn,
                    start[1] + roll[1] * out + roll[0] * turn,
                    z,
                ]
            };
            let rise = z - fork_z;
            // A sinuous limb: two bends that do not lie on one line.
            let low = at(
                rho * 0.20,
                rho * self.rnd_between((-0.14, 0.14)),
                fork_z + rise * self.rnd_between((0.35, 0.55)),
            );
            let knee = at(
                rho * 0.48,
                rho * self.rnd_between((-0.14, 0.14)),
                fork_z + rise * self.rnd_between((0.68, 0.82)),
            );
            self.bough(start, low, (r0, r0 * 0.8));
            self.bough(low, knee, (r0 * 0.8, r0 * 0.65));
            let end = at(rho, 0.0, z);
            self.bough(knee, end, (r0 * 0.6, TIP_RADIUS));
            self.add_cluster(limb, end, shape);
            for side in [-1.0, 1.0] {
                let out = rho * self.rnd_between((0.55, 0.90));
                let turn = side * rho * self.rnd_between((0.35, 0.60));
                let tip = at(
                    out,
                    turn,
                    canopy + height * self.rnd_between((-0.035, 0.04)),
                );
                self.bough(knee, tip, (r0 * 0.45, TIP_RADIUS));
                self.add_cluster(limb, tip, shape);
            }
        }
        // The middle of the umbrella, over the fork.
        let z = canopy + height * self.rnd_between((0.0, 0.06));
        let top = [start[0], start[1], z];
        self.bough(start, top, (r0, TIP_RADIUS));
        self.add_cluster(0, top, shape);
    }

    /// Add clusters where the crown is open seen from above (#403), each at the end of a thin
    /// twig from the nearest one (see [`FILL_REACH`]).
    fn fill_crown(
        &mut self,
        clusters: &mut Vec<ClusterSite>,
        shape: &CrownShape,
        axis: &[[f64; 3]],
    ) {
        let axis_at = |z: f64| point_at_height(axis, z);
        let mut crown_r = 0.1_f64;
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in clusters.iter() {
            let ax = axis_at(s.c[2]);
            let d =
                ((s.c[0] - ax[0]) * (s.c[0] - ax[0]) + (s.c[1] - ax[1]) * (s.c[1] - ax[1])).sqrt();
            crown_r = crown_r.max(d);
            low = low.min(s.c[2]);
            high = high.max(s.c[2]);
        }
        let radius = 0.5 * (shape.clump.0 + shape.clump.1) * CLUSTER_SIZE;
        let cell = FILL_CELL * radius;
        let reach = FILL_REACH * crown_r;
        let n = (reach / cell) as i32 + 1;
        let tall = ((axis[axis.len() - 1][2] - FILL_HEIGHTS.0) / (FILL_HEIGHTS.1 - FILL_HEIGHTS.0))
            .clamp(0.0, 1.0);
        let fill = shape.fill.0 + (shape.fill.1 - shape.fill.0) * tall;
        // The plan's middle is halfway from the foot to the top of the axis.
        let top = axis[axis.len() - 1];
        let mid = [top[0] * 0.5, top[1] * 0.5];
        let middle = low + (high - low) * FILL_MIDDLE;
        let depth = ((high - low) * 0.5).max(FILL_DEPTH * reach);
        // A cluster's centre, under the trees' reach and, in a tall crown, not above the crown.
        let ceiling = (UP_REACH / M) - shape.clump.1 * 2.2;
        for iy in -n..=n {
            for ix in -n..=n {
                let a = self.rnd_u64();
                let f = |shift: u32| ((a >> shift) & 0xfff) as f64 * (1.0 / 4095.0);
                let x =
                    mid[0] + (f64::from(ix) + 0.5 * f64::from(iy & 1) + 0.6 * (f(0) - 0.5)) * cell;
                let y = mid[1] + (f64::from(iy) + 0.6 * (f(12) - 0.5)) * cell;
                let (dx, dy) = (x - mid[0], y - mid[1]);
                if dx * dx + dy * dy > reach * reach || f(24) > fill {
                    continue;
                }
                let mut near = (f64::INFINITY, 0);
                let mut covered = false;
                for (i, s) in clusters.iter().enumerate() {
                    let (ex, ey) = (s.c[0] - x, s.c[1] - y);
                    let d2 = ex * ex + ey * ey;
                    let r = s.r[0].min(s.r[1]) * FILL_COVER;
                    covered |= d2 < r * r;
                    if d2 < near.0 {
                        near = (d2, i);
                    }
                }
                if covered || near.0 > (FILL_NEAR * cell) * (FILL_NEAR * cell) {
                    continue;
                }
                let z = if shape.flat >= TALL_CROWN {
                    let rho2 = ((dx * dx + dy * dy) / (reach * reach)).min(0.9);
                    (middle + (2.0 * f(36) - 1.0) * depth * (1.0 - rho2).sqrt()).min(high)
                } else {
                    clusters[near.1].c[2] + (f(36) - 0.5) * 2.0 * FILL_FLAT_DEPTH * radius
                };
                let z = z.min(ceiling);
                let mut best = (f64::INFINITY, 0);
                for (i, s) in clusters.iter().enumerate() {
                    let (ex, ey, ez) = (s.c[0] - x, s.c[1] - y, s.c[2] - z);
                    let d2 = ex * ex + ey * ey + ez * ez;
                    if d2 < best.0 {
                        best = (d2, i);
                    }
                }
                let ClusterSite { limb, c: from, .. } = clusters[best.1];
                self.add_cluster(limb, [x, y, z], shape);
                let new = self.clusters.pop().expect("a cluster");
                self.bough(from, new.c, (TIP_RADIUS, TIP_RADIUS));
                clusters.push(new);
            }
        }
    }

    /// Fill the crown where it is open seen from above, join each limb's clusters, and emit them
    /// at levels 0 to 5, one shrunk mass per primary limb at levels 6 and 7, and one envelope at
    /// level 8 (R3).
    fn finish_leafy_crown(&mut self, leaf: Material, shape: &CrownShape, axis: &[[f64; 3]]) {
        let mut kept = std::mem::take(&mut self.clusters);
        // A tree whose branches carried no cluster (all cut short at the reach) still has one at
        // the top of its axis: a leafy tree is never bare.
        if kept.is_empty() {
            let r = shape.clump.0;
            kept.push(ClusterSite {
                limb: 0,
                c: axis[axis.len() - 1],
                r: [r, r, r * shape.flat],
            });
        }
        self.fill_crown(&mut kept, shape, axis);
        join_clusters(&mut kept);
        for s in &kept {
            self.blob_band(s.c, s.r, leaf, Some(CLUSTER_LEVELS));
        }
        let limbs = kept.iter().map(|s| s.limb).max().unwrap_or(0) + 1;
        let mut mass_claimed = false;
        for limb in 0..limbs {
            let (mut low, mut high, mut vol, mut count) =
                ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0, 0);
            for s in kept.iter().filter(|s| s.limb == limb) {
                count += 1;
                vol += s.r[0] * s.r[1] * s.r[2];
                for a in 0..3 {
                    low[a] = low[a].min(s.c[a] - s.r[a]);
                    high[a] = high[a].max(s.c[a] + s.r[a]);
                }
            }
            if count == 0 {
                continue;
            }
            let c = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
            let rb: [f64; 3] = std::array::from_fn(|a| (high[a] - low[a]) * 0.5);
            let boxv = rb[0] * rb[1] * rb[2];
            if boxv <= 1e-9 {
                continue;
            }
            let mass_flat = shape.flat.min(MASS_FLAT);
            // A flat crown's masses fill more 3.2 m Voxels than its clusters did 1.6 m ones.
            let mass_target = if shape.flat < 0.6 {
                MASS_TARGET * 0.65
            } else {
                MASS_TARGET
            };
            let mass_target = mass_target * holes::COARSE_SHARE;
            let ratio = (vol * mass_target / (boxv * mass_flat)).clamp(0.0, 1.0);
            let s = cube_root(ratio);
            let mut r = [rb[0] * s, rb[1] * s, rb[2] * s * mass_flat];
            let cap = (SIDE_REACH / M) - 0.5;
            let side = (c[0] * c[0] + c[1] * c[1]).sqrt();
            let maxr = r[0].max(r[1]);
            if side + maxr > cap && maxr > 1e-6 {
                let f = ((cap - side) / maxr).clamp(0.05, 1.0);
                r = r.map(|v| v * f);
            }
            let levels = if mass_claimed {
                MASS_LEVELS
            } else {
                mass_claimed = true;
                (MASS_LEVELS.0 | CENTER_CLAIM, MASS_LEVELS.1)
            };
            self.blob_band(c, r, leaf, Some(levels));
        }
        let (mut low, mut high, mut vol) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3], 0.0);
        for s in &kept {
            vol += s.r[0] * s.r[1] * s.r[2];
            for a in 0..3 {
                low[a] = low[a].min(s.c[a] - s.r[a]);
                high[a] = high[a].max(s.c[a] + s.r[a]);
            }
        }
        let c = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
        let rb: [f64; 3] = std::array::from_fn(|a| (high[a] - low[a]) * 0.5);
        let boxv = rb[0] * rb[1] * rb[2];
        if boxv > 1e-9 {
            let ratio = (vol * ENVELOPE_TARGET * holes::COARSE_SHARE / (boxv * ENVELOPE_FLAT))
                .clamp(0.0, 1.0);
            let s = cube_root(ratio);
            let mut r = [rb[0] * s, rb[1] * s, rb[2] * s * ENVELOPE_FLAT];
            let cap = (SIDE_REACH / M) - 0.5;
            let side = (c[0] * c[0] + c[1] * c[1]).sqrt();
            let maxr = r[0].max(r[1]);
            if side + maxr > cap && maxr > 1e-6 {
                let f = ((cap - side) / maxr).clamp(0.05, 1.0);
                r = r.map(|v| v * f);
            }
            self.blob_band(
                c,
                r,
                leaf,
                Some((ENVELOPE_LEVEL | CENTER_CLAIM, ENVELOPE_LEVEL)),
            );
        }
    }

    fn broadleaf(&mut self, leaf: Material) {
        self.seed_crown();
        let (height, trunk, lean) = {
            let d = &mut *self;
            let u = d.rnd();
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((8.0 + 22.0 * u * u) * scale).min(38.0);
            let trunk = 0.16 + 0.009 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
            ];
            (height, trunk, lean)
        };
        let habit_roll = self.rnd();
        let habit = if habit_roll < 0.65 {
            Habit::Decurrent
        } else if habit_roll < 0.95 {
            Habit::Excurrent
        } else {
            Habit::MultiStem
        };
        let side_limit = (SIDE_REACH / M) - BROADLEAF_CROWN.clump.1 * 1.8 - 0.8;
        self.leafy_crown(
            height,
            trunk,
            lean,
            leaf,
            &BROADLEAF_CROWN,
            side_limit,
            habit,
        );
    }

    fn conifer(&mut self, leaf: Material) {
        self.seed_crown();
        self.wood.reserve(96);
        self.leaf.reserve(80);
        let (height, trunk, lean) = {
            let d = &mut *self;
            let u = d.rnd();
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((15.0 + 25.0 * u * u) * scale).min(39.5);
            let trunk = 0.15 + 0.009 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.02 * height,
                d.rnd_between((-1.0, 1.0)) * 0.02 * height,
            ];
            (height, trunk, lean)
        };
        let straightness = self.rnd_between((0.65, 1.35));
        let start = 0.16 * height + 1.5;
        let widest = (0.12 * height + 1.2).min(6.5);
        let tiers = CONE_TIERS + (height / CONE_TIER_EVERY) as u64;
        let top = height * 0.97;
        let end_xy = [lean[0], lean[1]];
        let path = self.trunk_path(height, (top, end_xy), 4);
        self.trunk_capsules(&path[..], trunk, height);
        let step = (height - start) * 0.90 / tiers as f64;
        let side_limit = (SIDE_REACH / M) - 1.2;
        let up_limit = (UP_REACH / M) - 1.0;
        for i in 0..tiers {
            let t = i as f64 / tiers as f64;
            let z = start + step * (i as f64 + self.rnd_between((-0.25, 0.25))).max(0.0);
            let wobble = 0.75 + 0.5 * self.rnd();
            let radius = (widest * (1.0 - t) * wobble * CONE_WIDTH + 0.3).max(0.6);
            let h = (step * self.rnd_between(CONE_DEPTH)).min(height + 0.4 - z);
            let turn = self.crown_heading();
            let off = radius * self.rnd_between((0.0, 0.18));
            let sway = [
                lean[0] * z / height + turn[0] * off,
                lean[1] * z / height + turn[1] * off,
                z,
            ];
            // The tier's fine core (notched per tier, see `carved`) and its coarse mass.
            self.cone_band(sway, h.max(0.8), radius * 0.98, leaf, Some((0, 4)));
            let mass_levels = if i == 0 {
                (5 | CENTER_CLAIM, 7)
            } else {
                (5, 7)
            };
            let mass_radius = radius * 0.97 * CONE_MASS;
            self.cone_band(sway, h.max(0.8), mass_radius, leaf, Some(mass_levels));
            // Needles round the trunk up to the next whorl, so that the upper half is not plates
            // on a bare pole.
            if 3 * i >= tiers && i + 1 < tiers {
                let above = [sway[0], sway[1], z + step * 0.75];
                let r = (radius * CONE_BETWEEN).max(trunk_radius(trunk, height, z) + 0.35);
                let half = (step * 0.5).min(height - above[2]).max(0.3);
                self.blob_band(above, [r, r, half], leaf, Some((0, 4)));
            }
            // A drooping whorl of 3 or 4 branches carrying flat needle pads at their outer halves.
            let branches = self.rnd_count((3, 4));
            let mut roll = self.crown_heading();
            let trunk_r = trunk_radius(trunk, height, z);
            for b in 0..branches {
                if b > 0 {
                    self.golden_step(&mut roll);
                }
                let at = [sway[0], sway[1], z + h * 0.25];
                let dir = self.turn_dir([0.0, 0.0, 1.0], roll, TURN_WHORL);
                let len = (radius * self.rnd_between((0.72, 0.98))).max(0.5);
                let r0 = (trunk_r * 0.25).max(TIP_RADIUS);
                let wpath =
                    self.conifer_whorl(at, dir, len, r0, straightness, side_limit, up_limit);
                let pad_t = self.rnd_between((0.55, 0.82));
                let (pc, _, _) = wpath.at(pad_t);
                let pr = {
                    let d = &mut *self;
                    let scale = 0.65 + 0.35 * (1.0 - t);
                    [
                        d.rnd_between((0.42, 0.72)) * scale,
                        d.rnd_between((0.42, 0.72)) * scale,
                        d.rnd_between((0.16, 0.28)),
                    ]
                };
                let pc = [
                    pc[0] + self.rnd_between((-0.2, 0.2)) * pr[0],
                    pc[1] + self.rnd_between((-0.2, 0.2)) * pr[1],
                    pc[2] + 0.15 * pr[2],
                ];
                self.blob_band(pc, pr, leaf, Some((0, 4)));
            }
        }
        // The leader: a narrow cone of needles from the top tier to past the trunk's tip.
        let z = start + step * (tiers as f64 - 1.8);
        let c = [lean[0] * z / height, lean[1] * z / height, z];
        let r = LEADER_RADIUS + 0.01 * height;
        self.cone_band(c, height + 0.5 - z, r, leaf, Some((0, 4)));
        self.cone_band(c, height + 0.5 - z, r * CONE_MASS, leaf, Some((5, 7)));
        // The crown envelope at level 8: one flattened mass over the whole tiered crown.
        let mid_z = (start + top) * 0.5;
        let c = [lean[0] * mid_z / height, lean[1] * mid_z / height, mid_z];
        let k = holes::CONE_SHRINK;
        let r = [widest * 0.72 * k, widest * 0.72 * k, (top - start) * 0.23];
        self.blob_band(
            c,
            r,
            leaf,
            Some((ENVELOPE_LEVEL | CENTER_CLAIM, ENVELOPE_LEVEL)),
        );
    }

    /// One drooping conifer whorl branch: two tapering capsules with a downward bend, shortened
    /// only at the reach.
    #[allow(clippy::too_many_arguments)]
    fn conifer_whorl(
        &mut self,
        start: [f64; 3],
        dir: [f64; 3],
        length: f64,
        r0: f64,
        straightness: f64,
        side_limit: f64,
        up_limit: f64,
    ) -> Path {
        let segments = 2;
        let step = length / segments as f64;
        let mut path = Path::new(start, r0);
        let mut p = start;
        let mut r = r0;
        let mut d = unit3(dir, [1.0, 0.0, 0.0]);
        let mut side_from = (p[0] * p[0] + p[1] * p[1]).sqrt();
        for i in 0..segments {
            let mut f: f64 = 1.0;
            let p2 = plus(p, d, step);
            let side_to = (p2[0] * p2[0] + p2[1] * p2[1]).sqrt();
            if side_to > side_limit && side_to > side_from {
                f = f.min(((side_limit - side_from) / (side_to - side_from)).clamp(0.0, 1.0));
            }
            if p2[2] > up_limit && d[2] > 0.0 {
                f = f.min(((up_limit - p[2]) / (d[2] * step)).clamp(0.0, 1.0));
            }
            if f <= 1e-4 {
                break;
            }
            let len = step * f;
            let p2 = plus(p, d, len);
            let taper = self.rnd_between((0.10, 0.15));
            let r2 = (r * (1.0 - taper)).max(TIP_RADIUS);
            self.bough(p, p2, (r, r2));
            path.push(p2, d, r2, len);
            p = p2;
            r = r2;
            side_from = side_to;
            if f < 1.0 {
                break;
            }
            if i + 1 < segments {
                let k = -self.rnd_between(TROPISM_DOWN) * straightness;
                let jitter = [
                    self.rnd_between((-JOINT_JITTER, JOINT_JITTER)),
                    self.rnd_between((-JOINT_JITTER, JOINT_JITTER)),
                    self.rnd_between((-JOINT_JITTER, JOINT_JITTER)),
                ];
                d = unit3(add3(d, jitter, [0.0, 0.0, k]), d);
            }
        }
        path
    }

    fn jungle(&mut self, leaf: Material) {
        self.seed_crown();
        let (height, trunk, lean, fins) = {
            let d = &mut *self;
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((20.0 + 18.0 * d.rnd()) * scale).min(38.0);
            let trunk = 0.35 + 0.008 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
                d.rnd_between((-1.0, 1.0)) * 0.03 * height,
            ];
            let fins = d.rnd_count((4, 6));
            (height, trunk, lean, fins)
        };
        for _ in 0..fins {
            let dir = self.crown_heading();
            let (out, up) = {
                let d = &mut *self;
                (d.rnd_between((1.4, 2.4)), d.rnd_between((2.5, 5.0)))
            };
            self.limb(
                [dir[0] * out, dir[1] * out, -EMBED],
                [dir[0] * trunk * 0.6, dir[1] * trunk * 0.6, up],
                (0.3, 0.12),
                BARK,
            );
        }
        let side_limit = (SIDE_REACH / M) - JUNGLE_CROWN.clump.1 * 1.8 - 0.8;
        self.leafy_crown(
            height,
            trunk,
            lean,
            leaf,
            &JUNGLE_CROWN,
            side_limit,
            Habit::Excurrent,
        );
    }

    fn savanna(&mut self, leaf: Material) {
        self.seed_crown();
        let (height, trunk, lean) = {
            let d = &mut *self;
            let scale = 0.8 + 0.5 * d.rnd() * d.rnd();
            let height = ((6.0 + 8.0 * d.rnd()) * scale).min(18.0);
            let trunk = 0.2 + 0.012 * height;
            let lean = [
                d.rnd_between((-1.0, 1.0)) * 0.06 * height,
                d.rnd_between((-1.0, 1.0)) * 0.06 * height,
            ];
            (height, trunk, lean)
        };
        let side_limit = (SIDE_REACH / M) - SAVANNA_CROWN.clump.1 * 1.8 - 0.8;
        self.leafy_crown(
            height,
            trunk,
            lean,
            leaf,
            &SAVANNA_CROWN,
            side_limit,
            Habit::Umbrella,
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
        let mut b = Builder::new(frame, dice);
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
            wood,
            leaf: leaves,
            extents,
            ..
        } = b;
        let reach = kind.layer().reach();
        debug_assert!(extents.side <= reach.side, "{kind:?} {}", extents.side);
        debug_assert!(extents.high <= reach.up, "{kind:?} {}", extents.high);
        debug_assert!(extents.low >= -reach.down, "{kind:?} {}", extents.low);
        let mut prims = Vec::with_capacity(wood.len() + leaves.len());
        prims.extend(wood);
        prims.extend(leaves);
        Tree {
            anchor,
            frame,
            kind,
            snowy,
            shell,
            seed,
            prims,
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

    /// A point of the Planet in the tree's local frame: Voxels along the frame's ahead, across
    /// and up from the anchor.
    fn local_of(&self, p: [f64; 3]) -> [f64; 3] {
        let d = minus(p, self.anchor);
        [
            dot(d, self.frame[0]),
            dot(d, self.frame[1]),
            dot(d, self.frame[2]),
        ]
    }

    /// A point of the tree's local frame in Voxels, in the Planet's coordinates.
    fn world_of_local(&self, l: [f64; 3]) -> [f64; 3] {
        let [a, s, u] = self.frame;
        plus(plus(plus(self.anchor, a, l[0]), s, l[1]), u, l[2])
    }

    /// How deep inside `prim` the local point `p` is, if it is, for Voxels `size` wide at `level`.
    /// Wood keeps the old rule (a part at least 1/8 of a Voxel wide, and then at least half a
    /// Voxel in radius); leaves are at their true size within their band of levels, with a fine
    /// cluster drawn smaller where it is not carved (R3).
    fn depth_local(&self, prim: &Prim, p: [f64; 3], size: f64) -> Option<f64> {
        let half = size * 0.5;
        match prim.shape {
            Shape::Limb {
                a,
                ab,
                ra,
                rb,
                rooted,
            } => {
                let (mut a, mut ab) = (a.map(f64::from), ab.map(f64::from));
                let (ra, rb) = (f64::from(ra), f64::from(rb));
                if rooted && size > 1.0 {
                    a[2] -= size;
                    ab[2] += size * 2.0;
                }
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
                let (c, mut r) = (c.map(f64::from), r.map(f64::from));
                if prim.leaf
                    && prim.lo == CLUSTER_LEVELS.0
                    && prim.hi == CLUSTER_LEVELS.1
                    && size > CLUMP_UP_TO
                {
                    // At level 5 a Voxel is as wide as a cluster, and one drawn as small as
                    // at levels 3 and 4 misses most of them.
                    let shrink = if size < 32.0 {
                        holes::SHRINK
                    } else {
                        FIFTH_SHRINK
                    };
                    r = r.map(|v| v * shrink);
                }
                if !prim.leaf {
                    r = r.map(|v| v.max(half));
                }
                let d = minus(p, c);
                let (x, y, z) = (d[0] / r[0], d[1] / r[1], d[2] / r[2]);
                let rho2 = x * x + y * y + z * z;
                (rho2 <= 1.0).then(|| (1.0 - rho2.sqrt()) * r[0].min(r[1]).min(r[2]))
            }
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                let (base, height, mut radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                let d = minus(p, base);
                let z = d[2];
                if z < 0.0 || z > height {
                    return None;
                }
                // A conifer's fine tier where it is too coarse for holes.
                if self.kind == Kind::Conifer && prim.leaf && prim.lo == 0 && size > CLUMP_UP_TO {
                    radius *= if size < 16.0 { CONE_FAR.0 } else { CONE_FAR.1 };
                }
                // A conifer's mass cone at level 5, the first it is drawn at.
                if self.kind == Kind::Conifer
                    && prim.leaf
                    && prim.lo & !CENTER_CLAIM == CONE_MASS_FROM
                    && size < 64.0
                {
                    radius *= FIFTH_CONE;
                }
                let radius = if prim.leaf { radius } else { radius.max(half) };
                let q = (d[0] * d[0] + d[1] * d[1]).sqrt();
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

    /// Whether the leaf shape `prim` has no leaf at the local point `p` (#403), at the levels
    /// whose Voxels are up to 20 cm wide: past that the holes are too small to show. A leafy
    /// tree's clusters and a conifer's tiers have the holes of [`holes`], a cluster its ragged
    /// outline too, and a conifer's fine tier 5 to 9 V-notches round its rim, at the tier's own
    /// yaw.
    fn carved(&self, prim: &Prim, p: [f64; 3], size: f64) -> bool {
        match prim.shape {
            Shape::Blob { c, r } => {
                if !prim.leaf || !self.holed() || size > CLUMP_UP_TO {
                    return false;
                }
                let (c, r) = (c.map(f64::from), r.map(f64::from));
                let key = self.hole_key(c);
                let d: [f64; 3] = std::array::from_fn(|a| (p[a] - c[a]) / r[a]);
                let rho2 = d[0] * d[0] + d[1] * d[1] + d[2] * d[2];
                holes::hole(p, key, self.tunnel_key(), rho2) || holes::past_outline(p, key, rho2)
            }
            Shape::Cone {
                base,
                height,
                radius,
            } => {
                if self.kind != Kind::Conifer || !prim.leaf || prim.lo != 0 {
                    return false;
                }
                let (base, height, radius) =
                    (base.map(f64::from), f64::from(height), f64::from(radius));
                let d = minus(p, base);
                let z = d[2];
                let across = (radius * (1.0 - z / height)).max(1.0);
                let rho2 = (d[0] * d[0] + d[1] * d[1]) / (across * across);
                if size <= CLUMP_UP_TO
                    && holes::hole(p, self.hole_key(base), self.tunnel_key(), rho2)
                {
                    return true;
                }
                if z < 0.0 || z > height {
                    return false;
                }
                let at = radius * (1.0 - z / height);
                if at <= 1e-9 {
                    return false;
                }
                let x = d[0] / at;
                let y = d[1] / at;
                let rho = (x * x + y * y).sqrt();
                if rho <= 1e-9 {
                    return false;
                }
                let key = [
                    (base[0] * 8.0) as i32,
                    (base[1] * 8.0) as i32,
                    (base[2] * 8.0) as i32,
                ];
                let h = crate::hash(self.seed ^ CONE_SALT, key);
                let mut ux = ((h & 0xffff) as f64) * (1.0 / 32767.5) - 1.0;
                let mut uy = (((h >> 16) & 0xffff) as f64) * (1.0 / 32767.5) - 1.0;
                let n = (ux * ux + uy * uy).sqrt();
                if n < 1e-6 {
                    ux = 1.0;
                    uy = 0.0;
                } else {
                    ux /= n;
                    uy /= n;
                }
                let frac = (((h >> 32) & 0xfff) as f64) * (1.0 / 4095.0);
                let depth = RAGGED_DEPTH.0 + (RAGGED_DEPTH.1 - RAGGED_DEPTH.0) * frac;
                if rho <= depth {
                    return false;
                }
                let width = RAGGED_WIDTH.0 + (RAGGED_WIDTH.1 - RAGGED_WIDTH.0) * frac;
                let (px, py) = (x / rho, y / rho);
                let count = 5 + ((h >> 44) % 5) as usize;
                let step = NOTCH_TURNS[count - 5];
                for _ in 0..count {
                    let along = ux * px + uy * py;
                    let across = (ux * py - uy * px).abs();
                    if along > 0.0 && across < width {
                        return true;
                    }
                    let (nx, ny) = (ux * step[0] - uy * step[1], ux * step[1] + uy * step[0]);
                    ux = nx;
                    uy = ny;
                }
                false
            }
            Shape::Limb { .. } => false,
        }
    }

    /// Whether the kind's leaf clusters have holes (the ground cover's leaves have none).
    fn holed(&self) -> bool {
        matches!(
            self.kind,
            Kind::Broadleaf | Kind::Jungle | Kind::Savanna | Kind::Conifer
        )
    }

    /// Where in the mask the crown's tunnels are: one set for the whole tree.
    fn tunnel_key(&self) -> u64 {
        self.hole_key([0.0; 3])
    }

    /// Where in the masks the cluster with its middle (or foot) at `at` reads its holes.
    fn hole_key(&self, at: [f64; 3]) -> u64 {
        crate::hash(
            self.seed ^ HOLE_SALT,
            [at[0], at[1], at[2]].map(|v| (v * 0.125) as i32),
        )
    }

    /// Whether `prim` has the local point `p`, a Voxel `size` wide at `level`, and the Planet
    /// point `world` (for the shell's hash).
    fn prim_has_at(&self, prim: &Prim, p: [f64; 3], world: [f64; 3], level: u8, size: f64) -> bool {
        if !prim.shows(level) {
            return false;
        }
        if prim.claims_center()
            && level >= 6
            && let Some(center) = prim.center_local()
        {
            let center = self.world_of_local(center);
            if (0..3).all(|a| (world[a] / size).floor() == (center[a] / size).floor()) {
                return true;
            }
        }
        let Some(depth) = self.depth_local(prim, p, size) else {
            return false;
        };
        if prim.leaf && self.carved(prim, p, size) {
            return false;
        }
        let shell = self.shell;
        if prim.leaf && size <= BREAKS_UP_TO && depth < shell && !self.holed() {
            // A Voxel in the shell is there with the chance `depth` over the shell's depth.
            let cell = world.map(|c| (c / size).floor() as i32);
            let h = crate::hash(self.seed, cell) >> 11;
            if (h as f64 * (1.0 / 9_007_199_254_740_992.0)) * shell >= depth {
                return false;
            }
        }
        true
    }

    /// Whether `prim` has the point `p`, a Voxel `size` wide.
    fn prim_has(&self, prim: &Prim, p: [f64; 3], size: f64) -> bool {
        let local = self.local_of(p);
        self.prim_has_at(prim, local, p, level_of(size), size)
    }

    /// What the shapes numbered `which` (in order) say of the point `p`, a Voxel `size` wide.
    fn parts_of(
        &self,
        which: impl Iterator<Item = usize>,
        p: [f64; 3],
        size: f64,
    ) -> Option<(Material, bool)> {
        let level = level_of(size);
        let local = self.local_of(p);
        which
            .map(|k| &self.prims[k])
            .find(|prim| self.prim_has_at(prim, local, p, level, size))
            .map(|prim| (prim.material, prim.leaf))
    }

    /// The numbers of the shapes that can be at a point of the box from `low` to `high`, or a
    /// Voxel `size` wide above one (snow looks a Voxel up), in order: the others are left out
    /// without changing what any point says, because a shape is within a sphere that this tests
    /// with 2 Voxels to spare (a part is at least half a Voxel wide, and a trunk's base goes down
    /// a Voxel).
    fn shapes_in(&self, low: [f64; 3], high: [f64; 3], size: f64, live: &mut Vec<usize>) {
        live.clear();
        let level = level_of(size);
        let slack = 3.0 * size;
        for (k, prim) in self.prims.iter().enumerate() {
            if !prim.shows(level) {
                continue;
            }
            let (local_c, r) = prim.sphere();
            let c = self.world_of_local(local_c);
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

/// Join each limb's clusters into one leafy mass: along every edge of the shortest tree over
/// them that is longer than [`JOIN`] allows, more clusters (#403).
fn join_clusters(clusters: &mut Vec<ClusterSite>) {
    // The distance of two centres as a share of their radii, height counting for more since a
    // cluster is flatter than it is wide.
    let apart = |a: &ClusterSite, b: &ClusterSite| {
        let d = [a.c[0] - b.c[0], a.c[1] - b.c[1], (a.c[2] - b.c[2]) * 1.4];
        length(d) / (a.r[0] + b.r[0])
    };
    // Whether `apart` is over `share`, for certain: the squares of its two sides, with a margin
    // far above their rounding. It turns most pairs away without the square root and the
    // division; what it lets through takes the exact test, so the result is the same.
    let over = |a: &ClusterSite, b: &ClusterSite, share: f64| {
        let d = [a.c[0] - b.c[0], a.c[1] - b.c[1], (a.c[2] - b.c[2]) * 1.4];
        let r = share * (a.r[0] + b.r[0]);
        d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > r * r * 1.000_001
    };
    let limbs = clusters.iter().map(|s| s.limb + 1).max().unwrap_or(0);
    let mut more = Vec::new();
    for limb in 0..limbs {
        let ids: Vec<&ClusterSite> = clusters.iter().filter(|s| s.limb == limb).collect();
        let Some(first) = ids.first() else { continue };
        let mut best: Vec<(f64, usize)> = ids.iter().map(|s| (apart(s, first), 0)).collect();
        let mut done = vec![false; ids.len()];
        done[0] = true;
        for _ in 1..ids.len() {
            let mut next = (f64::INFINITY, 0);
            for (i, &(d, _)) in best.iter().enumerate() {
                if !done[i] && d < next.0 {
                    next = (d, i);
                }
            }
            let (share, i) = next;
            done[i] = true;
            let (a, b) = (ids[best[i].1], ids[i]);
            bridge(&mut more, a, b, share);
            for (j, s) in ids.iter().enumerate() {
                if done[j] || over(s, b, best[j].0) {
                    continue;
                }
                let d = apart(s, b);
                if d < best[j].0 {
                    best[j] = (d, i);
                }
            }
        }
    }
    clusters.append(&mut more);
    // A few clusters that still touch no other, such as a lone one of a limb or a pair hanging
    // far out, are joined to the nearest of the rest.
    let mut group: Vec<usize> = (0..clusters.len()).collect();
    for i in 0..clusters.len() {
        for j in 0..i {
            if group[i] != group[j]
                && !over(&clusters[i], &clusters[j], TOUCH)
                && apart(&clusters[i], &clusters[j]) < TOUCH
            {
                let (from, to) = (group[i], group[j]);
                group
                    .iter_mut()
                    .filter(|g| **g == from)
                    .for_each(|g| *g = to);
            }
        }
    }
    // The groups' sizes, counted once: no group changes below.
    let mut sizes = vec![0usize; group.len()];
    for &g in &group {
        sizes[g] += 1;
    }
    for (id, &members) in sizes.iter().enumerate() {
        if members == 0 || members > JOIN_LOOSE || members * 2 >= group.len() {
            continue;
        }
        let mut near = (f64::INFINITY, 0, 0);
        for i in (0..group.len()).filter(|&i| group[i] == id) {
            for j in (0..group.len()).filter(|&j| group[j] != id) {
                if over(&clusters[i], &clusters[j], near.0) {
                    continue;
                }
                let d = apart(&clusters[i], &clusters[j]);
                if d < near.0 {
                    near = (d, i, j);
                }
            }
        }
        if near.0.is_finite() {
            bridge(&mut more, &clusters[near.2], &clusters[near.1], near.0);
        }
    }
    clusters.append(&mut more);
}

/// The clusters between `a` and `b`, which are `share` of their radii apart, of `b`'s limb.
fn bridge(more: &mut Vec<ClusterSite>, a: &ClusterSite, b: &ClusterSite, share: f64) {
    let n = ((share / JOIN) as usize).min(JOIN_MOST);
    for k in 1..=n {
        let t = k as f64 / (n + 1) as f64;
        more.push(ClusterSite {
            limb: b.limb,
            c: std::array::from_fn(|x| a.c[x] + (b.c[x] - a.c[x]) * t),
            r: std::array::from_fn(|x| (a.r[x] + (b.r[x] - a.r[x]) * t) * JOIN_SIZE),
        });
    }
}

/// Whether a Plant other than `me` has `point`, a Voxel `size` wide: what keeps snow off a leaf
/// that a neighbour's crown is over.
fn covered_by_other(trees: &[&Tree], me: &Tree, point: [f64; 3], size: f64) -> bool {
    trees
        .iter()
        .any(|t| !std::ptr::eq(*t, me) && t.claim(point, size).is_some())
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

/// The nominal bytes a cube of sites with Plants is counted as in the byte budget of the trees'
/// cache ([`SiteBudget`]): 12 KiB. A cube's trees are packed `f32` shapes, about 48 bytes a prim;
/// the densest cube of the test Planet holds 31.8 KiB and the mean is 11.2 KiB. The cache keeps
/// `cubes * CUBE_BYTES` of **real** bytes (35 MiB on the low end) and drops whole shards when it
/// is over that.
pub const CUBE_BYTES: u64 = 12 * 1024;

/// How many slots a cache has for each cube of nominal size that its byte budget holds. The cache
/// is direct-mapped, and most cubes are much smaller than the nominal size (a far level reads tens
/// of thousands of cubes of a tree or two), so as many slots as nominal cubes would push cubes out
/// with most of the budget unused, and the far levels would grow whole trees over and over. The
/// slots take under 3% of the trees' byte budget and under 4% of the cover's, beside it, and
/// [`site_cache_bytes`] counts them.
const SLOTS_PER_CUBE: usize = 8;

/// What the cache of the ground cover's sites may hold in all: a 128th of the machine's memory from
/// 48 MiB to 512 MiB, its own cache beside the trees' (the cover is read by the bricks near the
/// ground only, and a cube of it has 8 candidates).
pub const COVER_SITE_MEMORY: (u64, u64) = (48 * machine::MIB, 512 * machine::MIB);

/// The nominal bytes a cube of the cover's sites is counted as: 8 KiB, over the largest of the
/// test Planet's cubes, which is 6 336 bytes (a test holds them to it).
pub const COVER_CUBE_BYTES: u64 = 8 * 1024;

/// What the coarse-level cache of a layer's blocks of sites may hold in all, in bytes: a 128th of
/// the machine's memory from the floor (16 MiB) to the ceiling (256 MiB), its own budget beside
/// the cubes ([`SITE_MEMORY`] and [`COVER_SITE_MEMORY`]). The cache holds, for each block of
/// [`BLOCK`] cubed cubes, the non-empty cubes' Plants in order (#431), shared by every coarse
/// brick that reads the block, so that a brick of level 7 or 8 and the bricks beside and under it
/// do not each make the same cubes again.
pub const COARSE_CACHE_MEMORY: (u64, u64) = (16 * machine::MIB, 256 * machine::MIB);

/// What one block of the coarse cache is charged when its table is sized from the budget: a cube
/// with Plants holds at most [`CUBE_BYTES`], and a block that is mostly empty (one or two cubes
/// with a tree each) holds far less; a block charged more than the shard's room is not kept.
pub const COARSE_BLOCK_BYTES: u64 = 8 * 1024;

/// How many bytes the coarse cache of a layer may hold on a machine with `profile`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoarseBudget {
    pub bytes: u64,
}

impl CoarseBudget {
    /// The budget of a machine with `profile`: a 128th of its memory, held between
    /// [`COARSE_CACHE_MEMORY`]'s floor and ceiling.
    pub fn of(profile: &machine::Profile) -> CoarseBudget {
        CoarseBudget {
            bytes: (profile.memory / 128).clamp(COARSE_CACHE_MEMORY.0, COARSE_CACHE_MEMORY.1),
        }
    }

    /// No coarse cache: every box of cubes reads the cube cache and generates as it did before
    /// the coarse cache existed (for a test of what it saves).
    pub fn off() -> CoarseBudget {
        CoarseBudget { bytes: 0 }
    }
}

/// One block of the coarse cache: the non-empty cubes of the block of [`BLOCK`] cubed cubes,
/// with their Plants, in ascending [`bit_of`] order (which is the order of the cubes of a box
/// within a block: x fastest, then y, then z).
struct CoarseEntry {
    planet: u64,
    at: [i32; 3],
    /// Bit `bit_of(cube)` is set for each cube in `lists`.
    mask: u64,
    lists: Vec<Arc<Vec<Tree>>>,
}

impl CoarseEntry {
    /// The bytes the entry holds: the entry and its list of cubes, and the cubes' Trees with
    /// their shapes.
    fn bytes(&self) -> u64 {
        let trees: usize = self
            .lists
            .iter()
            .map(|cube| {
                (cube.capacity() * std::mem::size_of::<Tree>())
                    + cube
                        .iter()
                        .map(|t| t.prims.capacity() * std::mem::size_of::<Prim>())
                        .sum::<usize>()
            })
            .sum();
        (std::mem::size_of::<CoarseEntry>()
            + self.lists.capacity() * std::mem::size_of::<Arc<Vec<Tree>>>()
            + trees) as u64
    }
}

/// One shard of the coarse cache: its direct-mapped slots and the bytes its entries hold now.
struct CoarseShard {
    slots: Vec<Option<Arc<CoarseEntry>>>,
    bytes: u64,
}

/// How much the cache of a layer's sites keeps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SiteBudget {
    /// The byte budget of the cubes' Plants, as cubes of `cube_bytes` each. The cache has
    /// [`SLOTS_PER_CUBE`] slots for each, and holds what fits in `cubes * cube_bytes`.
    pub cubes: usize,
    /// The layer's nominal bytes a cube ([`CUBE_BYTES`], [`COVER_CUBE_BYTES`]).
    pub cube_bytes: u64,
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
            Layer::Undergrowth => SiteBudget::split(profile, COVER_SITE_MEMORY, COVER_CUBE_BYTES),
        }
    }

    /// The budget of the trees' cache on a machine with `profile`: a 128th of its memory, held
    /// between [`SITE_MEMORY`]'s floor and ceiling, seven eighths of it for the cubes' Plants and
    /// an eighth for the blocks.
    pub fn of(profile: &machine::Profile) -> SiteBudget {
        SiteBudget::split(profile, SITE_MEMORY, CUBE_BYTES)
    }

    fn split(profile: &machine::Profile, memory: (u64, u64), cube_bytes: u64) -> SiteBudget {
        let total = (profile.memory / 128).clamp(memory.0, memory.1);
        SiteBudget {
            cubes: (total * 7 / 8 / cube_bytes) as usize,
            cube_bytes,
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

type Slot = Option<(u64, [i32; 3], usize, Arc<Vec<Tree>>)>;

/// How many parts the cache is cut into, each behind its own lock.
const SHARDS: usize = 64;

/// The memory the two site caches take now, in bytes: the trees' (Plants) and the ground cover's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SiteCacheMemory {
    pub trees: u64,
    pub cover: u64,
}

static TREE_SITES: OnceLock<Sites> = OnceLock::new();
static COVER_SITES: OnceLock<Sites> = OnceLock::new();

/// The memory the coarse caches of the layers hold now, in bytes (zero for a cache not made yet).
pub fn coarse_cache_bytes() -> SiteCacheMemory {
    SiteCacheMemory {
        trees: TREE_SITES.get().map_or(0, Sites::coarse_bytes),
        cover: COVER_SITES.get().map_or(0, Sites::coarse_bytes),
    }
}

/// The memory the process's site caches hold now, in bytes (zero for a cache not made yet),
/// including their coarse caches.
pub fn site_cache_bytes() -> SiteCacheMemory {
    let total =
        |sites: Option<&Sites>| sites.map_or((0, 0), |sites| (sites.bytes(), sites.coarse_bytes()));
    let (trees, coarse_trees) = total(TREE_SITES.get());
    let (cover, coarse_cover) = total(COVER_SITES.get());
    SiteCacheMemory {
        trees: trees + coarse_trees,
        cover: cover + coarse_cover,
    }
}

/// The cubes of sites with Plants, and what is known of the blocks, that every thread reads and
/// makes: only a saving of work, since a cube is the same however it is got. Direct-mapped by
/// the hash of the Planet and the cube, and the key is compared whole.
struct Sites {
    cubes: Vec<Mutex<Vec<Slot>>>,
    blocks: Vec<Mutex<Vec<Option<Block>>>>,
    /// The coarse-level cache of blocks of cubes (#431), by block coordinate, and the budget of
    /// each shard in bytes.
    coarse: Vec<Mutex<CoarseShard>>,
    /// The slots in each shard of `cubes` and of `blocks`, the same for every shard, kept here so
    /// that a lookup does not take a lock to read it (shard 0's, on every thread, was a serial
    /// path).
    cube_slots: usize,
    block_slots: usize,
    /// The slots in each shard of `coarse` (zero when the coarse cache is off), and the most
    /// bytes of entries each shard may hold.
    coarse_slots: usize,
    coarse_shard_bytes: u64,
    /// The real bytes of the cubes held (a tree's prim capacity times `Prim` plus `Tree`), and the
    /// most that the cache may hold before it drops a shard's entries.
    bytes: AtomicUsize,
    budget_bytes: usize,
    evict_shard: AtomicUsize,
}

/// The real bytes of a cube's Plants, as the budget counts them.
fn cube_bytes(trees: &[Tree]) -> usize {
    trees
        .iter()
        .map(|t| t.prims.capacity() * std::mem::size_of::<Prim>() + std::mem::size_of::<Tree>())
        .sum()
}

impl Sites {
    fn new(budget: SiteBudget) -> Sites {
        Sites::with_coarse(budget, CoarseBudget::of(&machine::profile()))
    }

    fn with_coarse(budget: SiteBudget, coarse: CoarseBudget) -> Sites {
        let part = |n: usize| (n / SHARDS).max(4);
        let (held, block_slots) = (part(budget.cubes), part(budget.blocks));
        let cube_slots = held.saturating_mul(SLOTS_PER_CUBE);
        let coarse_slots = if coarse.bytes == 0 {
            0
        } else {
            ((coarse.bytes / COARSE_BLOCK_BYTES) as usize / SHARDS).max(1)
        };
        let coarse_shard_bytes = coarse.bytes / SHARDS as u64;
        Sites {
            cubes: (0..SHARDS)
                .map(|_| Mutex::new(vec![None; cube_slots]))
                .collect(),
            blocks: (0..SHARDS)
                .map(|_| Mutex::new(vec![None; block_slots]))
                .collect(),
            coarse: (0..SHARDS)
                .map(|_| {
                    Mutex::new(CoarseShard {
                        slots: vec![None; coarse_slots],
                        bytes: 0,
                    })
                })
                .collect(),
            cube_slots,
            block_slots,
            coarse_slots,
            coarse_shard_bytes,
            bytes: AtomicUsize::new(0),
            budget_bytes: held
                .saturating_mul(SHARDS)
                .saturating_mul(budget.cube_bytes as usize),
            evict_shard: AtomicUsize::new(0),
        }
    }

    /// The cache of a layer in this process, sized from the machine's profile when it is first
    /// used.
    fn of(layer: Layer) -> &'static Sites {
        let cell = match layer {
            Layer::Trees => &TREE_SITES,
            Layer::Undergrowth => &COVER_SITES,
        };
        cell.get_or_init(|| Sites::new(SiteBudget::of_layer(layer, &machine::profile())))
    }

    /// Bytes this cache holds now: its slots and blocks, and the cubes of sites kept in them.
    fn bytes(&self) -> u64 {
        let mut bytes = 0u64;
        for shard in &self.cubes {
            let slots = locked(shard);
            bytes += (slots.len() * std::mem::size_of::<Slot>()) as u64;
            for slot in slots.iter().flatten() {
                bytes += slot.2 as u64;
            }
        }
        for shard in &self.blocks {
            bytes += (locked(shard).len() * std::mem::size_of::<Option<Block>>()) as u64;
        }
        bytes
    }

    /// Bytes the coarse cache holds now: its slots, and the entries' lists and Plants.
    fn coarse_bytes(&self) -> u64 {
        let mut bytes = 0u64;
        for shard in &self.coarse {
            let shard = locked(shard);
            bytes += (shard.slots.len() * std::mem::size_of::<Option<Arc<CoarseEntry>>>()) as u64;
            bytes += shard.bytes;
        }
        bytes
    }

    fn coarse_enabled(&self) -> bool {
        self.coarse_slots > 0
    }

    /// The block's entry in the coarse cache, if it is there.
    fn coarse(&self, id: u64, at: [i32; 3]) -> Option<Arc<CoarseEntry>> {
        if self.coarse_slots == 0 {
            return None;
        }
        let hash = crate::hash(id ^ COARSE_SALT, at);
        let (shard, slot) = slot_of(hash, self.coarse.len(), self.coarse_slots);
        locked(&self.coarse[shard]).slots[slot]
            .as_ref()
            .filter(|e| e.planet == id && e.at == at)
            .cloned()
    }

    /// Keeps the block's entry if its shard has room for it, replacing the entry of the slot it
    /// hashes to; a block over the room is not kept (the caller still uses what it made).
    fn keep_coarse(&self, entry: Arc<CoarseEntry>) {
        if self.coarse_slots == 0 {
            return;
        }
        let bytes = entry.bytes();
        if bytes > self.coarse_shard_bytes {
            return;
        }
        let (id, at) = (entry.planet, entry.at);
        let hash = crate::hash(id ^ COARSE_SALT, at);
        let (shard, slot) = slot_of(hash, self.coarse.len(), self.coarse_slots);
        let mut shard = locked(&self.coarse[shard]);
        let held = shard.slots[slot].as_ref().map_or(0, |e| e.bytes());
        if shard.bytes - held + bytes > self.coarse_shard_bytes {
            return;
        }
        shard.bytes = shard.bytes - held + bytes;
        shard.slots[slot] = Some(entry);
    }

    /// The cube's Plants, if the cache has them.
    fn cube(&self, id: u64, cube: [i32; 3]) -> Option<Arc<Vec<Tree>>> {
        let (shard, at) = slot_of(crate::hash(id, cube), self.cubes.len(), self.cube_slots);
        locked(&self.cubes[shard])[at]
            .as_ref()
            .filter(|(planet, held, _, _)| *planet == id && *held == cube)
            .map(|(.., made)| made.clone())
    }

    fn keep_cube(&self, id: u64, cube: [i32; 3], made: Arc<Vec<Tree>>) {
        let bytes = cube_bytes(&made);
        if bytes > self.budget_bytes {
            return;
        }
        let (shard, at) = slot_of(crate::hash(id, cube), self.cubes.len(), self.cube_slots);
        let old = {
            let mut slots = locked(&self.cubes[shard]);
            let old = slots[at].as_ref().map_or(0, |s| s.2);
            slots[at] = Some((id, cube, bytes, made));
            old
        };
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        if old > 0 {
            self.bytes.fetch_sub(old, Ordering::Relaxed);
        }
        if self.bytes.load(Ordering::Relaxed) > self.budget_bytes {
            self.evict();
        }
    }

    /// Drops whole shards until the real bytes held fit the budget: a cache only saves work, so
    /// dropping entries never changes what is generated.
    fn evict(&self) {
        let budget = self.budget_bytes;
        let mut empty = 0;
        while empty < SHARDS && self.bytes.load(Ordering::Relaxed) > budget {
            let shard = self.evict_shard.fetch_add(1, Ordering::Relaxed) % SHARDS;
            let mut slots = locked(&self.cubes[shard]);
            let mut freed = 0usize;
            for slot in slots.iter_mut() {
                if let Some((.., bytes, _)) = slot.take() {
                    freed += bytes;
                }
            }
            drop(slots);
            self.bytes.fetch_sub(
                freed.min(self.bytes.load(Ordering::Relaxed)),
                Ordering::Relaxed,
            );
            // A whole round of shards with no bytes: stop rather than spin if the count is off.
            empty = if freed == 0 { empty + 1 } else { 0 };
        }
    }

    /// The real bytes of the cubes the cache holds, for the tests.
    #[cfg(test)]
    fn bytes_held(&self) -> usize {
        self.bytes.load(Ordering::Relaxed)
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
const COARSE_SALT: u64 = 0x4f2b_8c17_d6a9_035e;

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

/// The bits of the cubes in the block at `at` that lie in the box from `first` to `last` (in
/// cubes), for clipping a coarse-cache entry of the block to the box (#431).
fn coarse_mask(at: [i32; 3], first: [i32; 3], last: [i32; 3]) -> u64 {
    let mut mask = 0u64;
    for bit in 0..64u32 {
        let cube = [
            at[0] * BLOCK + (bit % 4) as i32,
            at[1] * BLOCK + (bit / 4 % 4) as i32,
            at[2] * BLOCK + (bit / 16) as i32,
        ];
        if (0..3).all(|a| cube[a] >= first[a] && cube[a] <= last[a]) {
            mask |= 1u64 << bit;
        }
    }
    mask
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
/// How wide the cells of [`Planet::layer_may_reach_point`] are, in Voxels (51 m).
const POINT_CELL: f64 = 512.0;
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
    fn country(&self, layer: Layer, points: &[[f64; 3]], size: f64) -> bool {
        let table = biomes::table();
        self.map.ground_over_sized(points, size).is_none_or(|set| {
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
        let mut cache = detail::Cache::default();
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        self.plant_spot_with(up, fields, &blend, None, &mut cache)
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
        let moisture = biomes::moisture_share(self.map.warped_texel(up).moisture);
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
        // A box over many blocks reads whole blocks of the coarse cache (#431): each block's
        // non-empty cubes in the order of the cubes, clipped to the cubes of this box, which is
        // the order that the loop below gives.
        if sites.coarse_enabled() && total[0] * total[1] * total[2] > PRUNE_FROM {
            let mut cubes = Vec::new();
            let entries: Vec<([i32; 3], Arc<CoarseEntry>)> = at
                .iter()
                .map(|&b| (b, self.coarse_entry(layer, sites, id, b)))
                .collect();
            // The order of the cubes of the box: z, then y, then x, as the loop below gives.
            for z in first[2]..=last[2] {
                for y in first[1]..=last[1] {
                    let row = (block_of(z), block_of(y));
                    let from = entries.partition_point(|(b, _)| (b[2], b[1]) < row);
                    for (b, entry) in entries[from..].iter() {
                        if (b[2], b[1]) != row {
                            break;
                        }
                        let xs = first[0].max(b[0] * BLOCK);
                        let xe = last[0].min(b[0] * BLOCK + BLOCK - 1);
                        let base = 16 * (z - b[2] * BLOCK) + 4 * (y - b[1] * BLOCK);
                        for x in xs..=xe {
                            let bit = (base + (x - b[0] * BLOCK)) as u32;
                            if entry.mask & (1u64 << bit) == 0 {
                                continue;
                            }
                            let rank = (entry.mask & ((1u64 << bit) - 1)).count_ones() as usize;
                            cubes.push(entry.lists[rank].clone());
                        }
                    }
                }
            }
            return cubes;
        }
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
        let total = [0, 1, 2].map(|a| (b1[a] - b0[a] + 1) as usize);
        let mut at = Vec::new();
        self.mark_blocks(b0, b1, &mut at);
        if sites.coarse_enabled() && total[0] * total[1] * total[2] > PRUNE_FROM {
            for b in at {
                let entry = self.coarse_entry(layer, sites, id, b);
                let mut sel = entry.mask & coarse_mask(b, first, last);
                while sel != 0 {
                    let bit = sel.trailing_zeros();
                    let rank = (entry.mask & ((1u64 << bit) - 1)).count_ones() as usize;
                    if entry.lists[rank].iter().any(&reaches) {
                        return true;
                    }
                    sel &= sel - 1;
                }
            }
            return false;
        }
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

    /// The coarse-cache entry of the block at `at` (#431): the block's non-empty cubes in
    /// ascending [`bit_of`] order, from the cache or made through the cube cache and kept.
    fn coarse_entry(&self, layer: Layer, sites: &Sites, id: u64, at: [i32; 3]) -> Arc<CoarseEntry> {
        if let Some(entry) = sites.coarse(id, at) {
            return entry;
        }
        let mut state = self.block_state(sites, id, at);
        let mut mask = 0u64;
        let mut lists = Vec::new();
        for bit in 0..64u32 {
            let cube = [
                at[0] * BLOCK + (bit % 4) as i32,
                at[1] * BLOCK + (bit / 4 % 4) as i32,
                at[2] * BLOCK + (bit / 16) as i32,
            ];
            if let Some(trees) = self.cube_in(layer, sites, id, &mut state, cube) {
                mask |= 1u64 << bit;
                lists.push(trees);
            }
        }
        if state.dirty {
            sites.keep_block(state.block);
        }
        let entry = Arc::new(CoarseEntry {
            planet: id,
            at,
            mask,
            lists,
        });
        sites.keep_coarse(Arc::clone(&entry));
        entry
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
    /// ([`Planet::empty_cubes`], which these bounds only spare asking).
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
            let (under, over) = self.ground_range_loose(&Self::box_points(low, high), 1.0);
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

    /// What is known of the block at `at`, from the cache or made: the cubes that the ground
    /// cannot be in, by the bounds that a brick is decided by, are known to be empty.
    fn block_state(&self, sites: &Sites, id: u64, at: [i32; 3]) -> State {
        if let Some(block) = sites.block(id, at) {
            return State {
                block,
                dirty: false,
            };
        }
        let none = self.empty_cubes(at);
        let block = Block {
            planet: id,
            at,
            known: none,
            empty: none,
        };
        State { block, dirty: true }
    }

    /// The cubes of the block at `at` (in blocks) that no Plant can be anchored in, a bit each
    /// ([`bit_of`]): the ground over the block, by the bounds on the Planet's ground (the
    /// detail's, the map's and the channels'), is not within reach (the slack of a candidate's own
    /// test) of the cube's radii.
    fn empty_cubes(&self, at: [i32; 3]) -> u64 {
        let cell = f64::from(SITE_CELL);
        let low = at.map(|b| f64::from(b * BLOCK) * cell);
        let high = low.map(|c| c + f64::from(BLOCK) * cell);
        let (near, far) = radii_of_box(low, high);
        // Nothing grows at the origin (see `make_trees`), and the bounds are of directions.
        if far < cell * 2.0 {
            return !0;
        }
        if near < self.sea_radius() / 2.0 {
            return 0;
        }
        let corners = Self::box_points(low, high);
        let (under, over) = self.ground_range_loose(&corners, 1.0);
        let slack = 2.0;
        let outside = |near: f64, far: f64| {
            far < self.shape.sea + under - slack || near > self.shape.sea + over + slack
        };
        if outside(near, far) || self.shape.sea + over + slack < self.shape.sea + LAND_MIN {
            return !0;
        }
        // A Plant's anchor is in its own cube, on the ground: a cube off the ground's range has none.
        let mut empty = 0;
        for i in 0..64i32 {
            let cube = [i % BLOCK, i / BLOCK % BLOCK, i / (BLOCK * BLOCK)];
            let l: [f64; 3] = std::array::from_fn(|a| low[a] + f64::from(cube[a]) * cell);
            let (near, far) = radii_of_box(l, l.map(|c| c + cell));
            if outside(near, far) {
                empty |= 1u64 << i;
            }
        }
        empty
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
        let moved = self.map.warped_direction(up, 1.0, &mut cache.warp);
        let fields = self.map.fields_at_map(moved);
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
            let (under, over) = match cache.near(&self.map, up, 1.0).map(|near| {
                near.bounds_moved(
                    &[moved],
                    (fields.elevation, fields.elevation),
                    (down, above),
                )
            }) {
                Some(b) if b.reached => (b.low, b.high),
                _ => (fields.elevation + down, fields.elevation + above),
            };
            (self.shape.sea + under - 2.0, self.shape.sea + over + 2.0)
        };
        let (under, over) = window(Detail::height_bounds_at(fields), cache);
        if far < under || near > over || over < self.shape.sea + LAND_MIN {
            return None;
        }
        let (fields, blend) = self.map.fields_and_blend_on_map(moved);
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
            self.detail
                .height_bounds_near(up, 1.0, fields, &self.map, cache),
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
        let total: f64 = layer_entries(layer, row)
            .map(|(kind, mode, density)| chance(kind, mode, density))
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
        for (kind, mode, density) in layer_entries(layer, row) {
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
            let shades = kind.leaf_shades();
            let shade = if kind.layer() == Layer::Trees && !shades.is_empty() {
                let i = ((dice.next() * shades.len() as f64) as usize).min(shades.len() - 1);
                shades[i]
            } else {
                m
            };
            if matches!(kind, Kind::Broadleaf | Kind::Bush) && yellow {
                DRY_LEAVES
            } else if kind == Kind::Shrub && yellow {
                SAVANNA_LEAVES
            } else {
                shade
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
        self.layer_may_reach(Layer::Trees, low, high, 1.0)
    }

    /// [`Planet::plants_may_reach`] for the Plants of a `layer`: the box widened by the layer's
    /// own reach, over a country that has any.
    fn layer_may_reach(&self, layer: Layer, low: [f64; 3], high: [f64; 3], size: f64) -> bool {
        let up = layer.reach().up;
        let (wide_low, wide_high) = (low.map(|c| c - up), high.map(|c| c + up));
        self.country(layer, &Self::box_points(wide_low, wide_high), size)
    }

    /// [`Planet::layer_may_reach`] for one point, answered for the cell of [`POINT_CELL`] Voxels
    /// that the point is in: a superset of what the point alone reaches, so a `false` is as sure
    /// and a `true` only sends the caller to look for a Plant that is not there (the answer of
    /// [`Planet::plant_in`] is the same). A Voxel's own ask is dear (the shared warp's range over
    /// a box of tens of metres) and its neighbours' are the same, so this thread keeps the last
    /// few cells' answers.
    fn layer_may_reach_point(&self, layer: Layer, point: [f64; 3], size: f64) -> bool {
        const KEPT: usize = 32;
        type Key = (u64, bool, u64, [i64; 3]);
        thread_local! {
            static MEMO: std::cell::RefCell<(Vec<(Key, bool)>, usize)> =
                const { std::cell::RefCell::new((Vec::new(), 0)) };
        }
        let cell = point.map(|c| (c / POINT_CELL).floor() as i64);
        let key = (self.map.uid(), layer == Layer::Trees, size.to_bits(), cell);
        if let Some(hit) = MEMO.with(|m| m.borrow().0.iter().find(|(k, _)| *k == key).map(|e| e.1))
        {
            return hit;
        }
        let low = cell.map(|c| c as f64 * POINT_CELL);
        let high = low.map(|c| c + POINT_CELL);
        let reaches = self.layer_may_reach(layer, low, high, size);
        MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if m.0.len() < KEPT {
                m.0.push((key, reaches));
            } else {
                let at = m.1 % KEPT;
                m.0[at] = (key, reaches);
                m.1 += 1;
            }
        });
        reaches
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
        // #502 prototype only.
        if layer == Layer::Trees && !self.proto_stand.is_empty() {
            let (near_low, near_high) = (low.map(|c| c - size), high.map(|c| c + size));
            let reached = self
                .proto_stand
                .iter()
                .any(|t| t.reaches(near_low, near_high, size));
            return if reached { layer.reach().up } else { 0.0 };
        }
        if !self.layer_may_reach(layer, low, high, size) {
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
        let size = samples.size;
        // Plants only fill air. A brick of two strata is mixed, so it is asked, and has none.
        if brick.solid_mask() == [u64::MAX; 8] {
            return;
        }
        let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
        // #502 prototype only.
        if layer == Layer::Trees && !self.proto_stand.is_empty() {
            let near: Vec<&Tree> = self
                .proto_stand
                .iter()
                .filter(|t| t.reaches(reach_low, reach_high, size))
                .collect();
            Self::put_plants(&near, &samples, brick);
            return;
        }
        let cubes = self.plants_reaching(layer, level, low, high);
        let near: Vec<&Tree> = cubes
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| t.reaches(reach_low, reach_high, size))
            .collect();
        // The country after the Plants: it is a range of the warped map over a box tens of metres
        // high, dearer than the look-up of kept cubes, and only a brick that a Plant reaches has a
        // use for it.
        if near.is_empty() || !self.layer_may_reach(layer, low, high, size) {
            return;
        }
        Self::put_plants(&near, &samples, brick);
    }

    /// Makes plant of the air Voxels of `brick`, sampled by `samples`, that one of `near` has.
    fn put_plants(near: &[&Tree], samples: &Samples, brick: &mut Brick) {
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let size = samples.size;
        let mut live = Vec::new();
        let mut claimed = [None; 512];
        let mut occupied = brick.solid_mask();
        let mut masks: Vec<(Material, VoxelMask)> = Vec::new();
        for &tree in near {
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
                let (local_c, r) = prim.sphere();
                let c = tree.world_of_local(local_c);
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
                let covered = |above| covered_by_other(near, tree, above, size);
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
        if !self.layer_may_reach_point(layer, point, size) {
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
        let (_, blend) = self
            .map
            .fields_and_blend_sized(point, size, &mut cache.warp);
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
            for prim in &tree.prims {
                numbers.push(f64::from(prim.width));
                numbers.push(f64::from(prim.lo));
                numbers.push(f64::from(prim.hi));
                match prim.shape {
                    Shape::Limb { a, ab, ra, rb, .. } => {
                        numbers.extend(
                            a.map(f64::from)
                                .into_iter()
                                .chain(ab.map(f64::from))
                                .chain([f64::from(ra), f64::from(rb)]),
                        );
                    }
                    Shape::Blob { c, r } => {
                        numbers.extend(c.map(f64::from).into_iter().chain(r.map(f64::from)));
                    }
                    Shape::Cone {
                        base,
                        height,
                        radius,
                    } => {
                        numbers.extend(
                            base.map(f64::from)
                                .into_iter()
                                .chain([f64::from(height), f64::from(radius)]),
                        );
                    }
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
        let land: Vec<(usize, u32, u32)> = (0..6)
            .flat_map(|f| {
                (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j)))
            })
            .filter(|&(f, i, j)| {
                let t = map.texel(f, i, j);
                t.biome == id && t.elevation > 8
            })
            .collect();
        // Texels whose Biome holds for some texels round them: the Biomes of a column are weighed
        // at a place that the shared warp moves (#417, #362), so a texel at a border is not its
        // Biome's. As far in as the map has enough of them, and a Biome too narrow for that has
        // its own.
        let found: Vec<[f64; 3]> = [3, 2, 1, 0]
            .into_iter()
            .map(|reach| {
                (land.iter())
                    .filter(|&&(f, i, j)| {
                        reach == 0 || crate::planet::tests::biome_holds_round(f, i, j, reach)
                    })
                    .map(|&(f, i, j)| map.texel_direction(f, i, j))
                    // And a place whose own column is the Biome's, which in a strip of one texel the
                    // warp makes of the neighbour's about as often.
                    .filter(|&d| {
                        let at = d.map(|c| c * planet().sea_radius());
                        planet().biome_at(at, 1.0) == id
                    })
                    .collect::<Vec<_>>()
            })
            .find(|found| found.len() >= 6)
            .unwrap_or_else(|| {
                land.iter()
                    .map(|&(f, i, j)| map.texel_direction(f, i, j))
                    .collect()
            });
        let step = (found.len() / n.max(1)).max(1);
        found.into_iter().step_by(step).take(n).collect()
    }

    /// A box of `half` Voxels round the ground in the direction `up`.
    pub(in crate::planet) fn box_at(up: [f64; 3], half: f64) -> ([f64; 3], [f64; 3]) {
        let planet = planet();
        let at = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
        (at.map(|c| c - half), at.map(|c| c + half))
    }

    /// Whether the whole box of `half` Voxels round the ground at `up` is in the Biome `id` as
    /// the warped Biomes see it (#417, #362): the corners and the middle. Tests that measure a
    /// Biome's own Plants sample sites whose box is away from a border, rather than at a border
    /// where a neighbour's Biome can win part of the box.
    pub(in crate::planet) fn box_is_biome(up: [f64; 3], half: f64, id: BiomeId) -> bool {
        let (low, high) = box_at(up, half);
        let sample = |x: usize, y: usize, z: usize| {
            let idx = [x, y, z];
            [0, 1, 2].map(|a| low[a] + (high[a] - low[a]) * idx[a] as f64 / 2.0)
        };
        (0..3)
            .all(|z| (0..3).all(|y| (0..3).all(|x| planet().biome_at(sample(x, y, z), 1.0) == id)))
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

    /// Every Plant of the scan, made once, with its sites, for the tests that look inside.
    fn trees() -> &'static [Tree] {
        static TREES: OnceLock<Vec<Tree>> = OnceLock::new();
        TREES.get_or_init(|| {
            scan()
                .boxes
                .iter()
                .flat_map(|&(low, high)| planet().trees_in_box(low, high))
                .flat_map(|cube| cube.iter().cloned().collect::<Vec<_>>())
                .collect()
        })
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
        assert_eq!(BRIGHT_LEAVES, by_name("bright leaves"));
        assert_eq!(DEEP_LEAVES, by_name("deep leaves"));
        assert_eq!(BLUE_NEEDLES, by_name("blue needles"));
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

    /// [`Planet::plant_layer`] in the plain order: the country first, and every brick asked.
    fn plant_layer_plain(layer: Layer, level: usize, coord: BrickCoord, brick: &mut Brick) {
        let planet = planet();
        if level > planet.layer_levels(layer) {
            return;
        }
        let samples = Samples::new(level, coord);
        let (low, high) = (samples.corner([0; 3]), samples.corner([1; 3]));
        let (near, far) = samples.radii();
        if near >= f64::from(planet.shape.max) || far < f64::from(planet.shape.interior) {
            return;
        }
        let size = samples.size;
        if !planet.layer_may_reach(layer, low, high, size) {
            return;
        }
        let (reach_low, reach_high) = (low.map(|c| c - size), high.map(|c| c + size));
        let cubes = planet.plants_reaching(layer, level, low, high);
        let near: Vec<&Tree> = cubes
            .iter()
            .flat_map(|cube| cube.iter())
            .filter(|t| t.reaches(reach_low, reach_high, size))
            .collect();
        Planet::put_plants(&near, &samples, brick);
    }

    #[test]
    fn a_brick_has_the_plants_it_has_when_its_country_is_asked_first() {
        let planet = planet();
        let map = planet.map();
        // Places spread over the Planet, land, water and coasts, and places with Plants.
        let step = (map.size() / 5).max(1);
        let spread = (0..6).flat_map(|f| {
            (0..map.size()).step_by(step as usize).flat_map(move |j| {
                (0..map.size())
                    .step_by(step as usize)
                    .map(move |i| map.texel_direction(f, i, j))
            })
        });
        let places: Vec<[f64; 3]> = spread
            .map(|up| {
                let at = planet.sea_radius() + planet.ground_height(up).max(0.0);
                up.map(|u| u * at)
            })
            .chain(scan().sites.iter().step_by(150).map(|s| s.anchor))
            .collect();
        let (mut plants, mut full) = (0, 0);
        for (n, &place) in places.iter().enumerate() {
            let up = unit(place).unwrap();
            let level = n % 5;
            for height in [-2.0 * M, 0.5 * M, 3.0 * M, 20.0 * M] {
                let coord = brick_of(plus(place, up, height), level);
                let terrain = planet.terrain(level, coord);
                full += usize::from(terrain.solid_mask() == [u64::MAX; 8]);
                let (mut made, mut plain) = (terrain.clone(), terrain.clone());
                for layer in [Layer::Trees, Layer::Undergrowth] {
                    planet.plant_layer(layer, level, coord, &mut made);
                    plant_layer_plain(layer, level, coord, &mut plain);
                }
                assert_eq!(made, plain, "level {level} {coord:?}");
                let (new, old) = (made.solid_mask(), terrain.solid_mask());
                plants += (0..8)
                    .map(|w| (new[w] & !old[w]).count_ones() as usize)
                    .sum::<usize>();
            }
        }
        assert!(
            plants > 500 && full > 100,
            "{plants} Voxels, {full} full bricks"
        );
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
                    let (c, r) = prim.sphere();
                    // A box of points round the sphere, at the step of the level and a part of it.
                    let reach = r + 4.0 * size;
                    let step = (size * 0.7).max(reach / 24.0);
                    let n = (2.0 * reach / step) as i32;
                    for k in 0..=n * n * n {
                        let at = [k % (n + 1), k / (n + 1) % (n + 1), k / ((n + 1) * (n + 1))];
                        let p: [f64; 3] =
                            std::array::from_fn(|a| c[a] - reach + f64::from(at[a]) * step);
                        if tree.depth_local(prim, p, size).is_some() {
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
        // 64 KiB of Plants, over the largest cube: whole shards are dropped all the way through.
        let tiny = Sites::new(SiteBudget {
            cubes: SHARDS,
            cube_bytes: 256,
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
        assert!(
            tiny.evict_shard.load(Ordering::Relaxed) > 0,
            "nothing was evicted"
        );
        assert!(tiny.bytes_held() <= tiny.budget_bytes);
    }

    #[test]
    fn every_shard_of_the_cache_holds_the_slots_that_it_says_it_does() {
        // The count is read without a lock on every lookup, so it must be every shard's length.
        let sites = Sites::new(SiteBudget {
            cubes: 10 * SHARDS,
            cube_bytes: CUBE_BYTES,
            blocks: 3 * SHARDS,
        });
        assert_eq!(
            (sites.cube_slots, sites.block_slots),
            (10 * SLOTS_PER_CUBE, 4)
        );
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
        // What the cache really holds to: the Plants' byte budget of the cache that is made.
        let bytes = |b: SiteBudget| Sites::new(b).budget_bytes as u64;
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
        // The slots are not in that budget: their table is small beside it, at both ends.
        for memory in [1, machine::Profile::LOW_END.memory, 1024 * machine::GIB] {
            for layer in [Layer::Trees, Layer::Undergrowth] {
                let profile = machine::Profile {
                    memory,
                    ..machine::Profile::LOW_END
                };
                let sites = Sites::new(SiteBudget::of_layer(layer, &profile));
                let table = sites.cube_slots * SHARDS * std::mem::size_of::<Slot>();
                assert!(
                    table <= sites.budget_bytes / 16,
                    "{table} bytes of slots beside {} of Plants",
                    sites.budget_bytes
                );
            }
        }
        // A cube of Plants has its real bytes counted by the cache, not a worst case per slot,
        // and the low-end cache stays in its byte budget as cubes of the forests are put in it.
        let planet = planet();
        let mut forest = Vec::new();
        for &(low, high) in scan().boxes.iter().take(6) {
            forest.extend(every_cube_of_trees(planet, low, high));
        }
        assert!(!forest.is_empty());
        let total: usize = forest.iter().map(|c| cube_bytes(c)).sum();
        let most = forest.iter().map(|c| cube_bytes(c)).max().unwrap();
        eprintln!(
            "the most that a cube with Plants holds: {most} bytes; the mean {} of {}",
            total / forest.len(),
            forest.len()
        );
        assert!(
            most as u64 <= 64 * 1024,
            "{most} bytes of a cube with Plants"
        );
        // The same cubes again under new keys, until four budgets have gone in: the slots are
        // many enough that the bytes run out first, and shards are dropped.
        let forest: Vec<Arc<Vec<Tree>>> = forest.into_iter().map(Arc::new).collect();
        let sites = Sites::new(of(machine::Profile::LOW_END.memory));
        let (mut put, mut key) = (0, 0);
        for made in forest.iter().cycle() {
            if put > 4 * sites.budget_bytes {
                break;
            }
            put += cube_bytes(made);
            key += 1;
            sites.keep_cube(1, [key, 0, 0], made.clone());
            assert!(
                sites.bytes_held() <= sites.budget_bytes,
                "{} bytes held over a budget of {}",
                sites.bytes_held(),
                sites.budget_bytes
            );
        }
        assert!(
            sites.evict_shard.load(Ordering::Relaxed) > 0,
            "nothing was evicted"
        );
    }

    #[test]
    fn the_coarse_cache_is_sized_at_both_ends_and_changes_no_cube_at_any_thread_count() {
        let of = |memory| {
            CoarseBudget::of(&machine::Profile {
                memory,
                ..machine::Profile::LOW_END
            })
        };
        let low = of(machine::Profile::LOW_END.memory);
        let high = of(64 * machine::GIB);
        assert_eq!(
            of(1).bytes,
            COARSE_CACHE_MEMORY.0,
            "less memory than the floor is the floor"
        );
        assert_eq!(
            low.bytes,
            (machine::Profile::LOW_END.memory / 128)
                .clamp(COARSE_CACHE_MEMORY.0, COARSE_CACHE_MEMORY.1)
        );
        assert_eq!(high.bytes, COARSE_CACHE_MEMORY.1);
        assert_eq!(of(1024 * machine::GIB), high, "the ceiling");
        assert!(low.bytes < high.bytes);
        assert!(of(16 * machine::GIB).bytes > low.bytes);
        assert!(of(16 * machine::GIB).bytes < high.bytes);
        assert_eq!(CoarseBudget::off().bytes, 0);

        let budget = SiteBudget::of(&machine::profile());
        let slots = |bytes: u64| ((bytes / COARSE_BLOCK_BYTES) as usize / SHARDS).max(1);
        let off = Sites::with_coarse(budget, CoarseBudget::off());
        assert_eq!(off.coarse_slots, 0);
        assert!(!off.coarse_enabled());
        assert_eq!(off.coarse_bytes(), 0);
        let floor = Sites::with_coarse(budget, low);
        let ceiling = Sites::with_coarse(budget, high);
        assert_eq!(floor.coarse_slots, slots(low.bytes));
        assert_eq!(ceiling.coarse_slots, slots(high.bytes));
        assert!(floor.coarse_slots < ceiling.coarse_slots);

        // Boxes spanning more than PRUNE_FROM blocks take the coarse path.
        let boxes: Vec<([f64; 3], [f64; 3])> = scan().boxes.iter().take(4).copied().collect();
        let planet = planet();
        let fingerprint = |cubes: &[Arc<Vec<Tree>>]| -> u64 {
            let mix = |mut h: u64, bytes: &[u8]| {
                for &b in bytes {
                    h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
                }
                h
            };
            let mut h = 0xcbf2_9ce4_8422_2325u64;
            for cube in cubes {
                h = mix(h, &(cube.len() as u64).to_le_bytes());
                for tree in cube.iter() {
                    h = mix(h, format!("{tree:?}").as_bytes());
                }
            }
            h
        };
        // Without the coarse cache, pruning and no pruning, on the one thread.
        let reference: Vec<u64> = {
            let sites = Sites::with_coarse(budget, CoarseBudget::off());
            boxes
                .iter()
                .map(|&(low, high)| {
                    let pruned = planet.trees_in_box_pruned(&sites, low, high, true);
                    let whole = planet.trees_in_box_pruned(&sites, low, high, false);
                    assert_eq!(
                        fingerprint(&pruned),
                        fingerprint(&whole),
                        "prune changes nothing"
                    );
                    fingerprint(&pruned)
                })
                .collect()
        };
        let mut measured = Vec::new();
        for (name, coarse, sites) in [("floor", low, floor), ("ceiling", high, ceiling)] {
            for threads in [1, 4, machine::threads().max(4)] {
                let got = machine::par_map(&boxes, 1, threads, |&(low, high)| {
                    fingerprint(&planet.trees_in_box_pruned(&sites, low, high, true))
                });
                assert_eq!(got, reference, "{name}, {threads} threads");
            }
            let bytes = sites.coarse_bytes();
            let entry_bytes = bytes.saturating_sub(
                (sites.coarse_slots * SHARDS * std::mem::size_of::<Option<Arc<CoarseEntry>>>())
                    as u64,
            );
            assert!(entry_bytes > 0, "{name}: the coarse cache kept nothing");
            assert!(
                entry_bytes <= coarse.bytes,
                "{name}: {entry_bytes} bytes over {}",
                coarse.bytes
            );
            eprintln!("coarse cache at {name}: {bytes} bytes ({entry_bytes} in entries)");
            measured.push(bytes);
        }
        assert!(
            measured[0] < measured[1],
            "the ceiling holds more than the floor: {measured:?}"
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
    /// looked up from 3 m to the reach in Voxels `size` wide, every Voxel or every other one of
    /// level 0.
    fn cover(up: [f64; 3], n: usize, step: f64, size: f64) -> f64 {
        let planet = planet();
        let (ahead, aside) = tangents(up);
        let ground = planet.sea_radius() + planet.ground_height(up);
        let centre = up.map(|u| u * ground);
        let places: Vec<usize> = (0..n * n).collect();
        let covered = machine::par_map(&places, 8, machine::threads(), |&k| {
            let (a, b) = (
                ((k % n) as f64 - n as f64 / 2.0) * step,
                ((k / n) as f64 - n as f64 / 2.0) * step,
            );
            let base = plus(plus(centre, ahead, a), aside, b);
            let dir = unit(base).unwrap();
            let height = planet.ground_height(dir);
            let foot = dir.map(|d| d * (planet.sea_radius() + height));
            let apart = size.max(2.0);
            (0..)
                .map(|i| 3.0 * M + f64::from(i) * apart)
                .take_while(|&z| z < 42.0 * M)
                .any(|z| {
                    planet
                        .plant_at(plus(foot, dir, z), size)
                        .is_some_and(|mat| LEAF_MATERIALS.contains(&mat) || mat == SNOW)
                })
        });
        let covered = covered.into_iter().filter(|&c| c).count();
        covered as f64 / (n * n) as f64
    }

    /// The cover of up to `texels` places of the land of the Biome `name` that have any Plants at
    /// all (a texel on a beach or a bare slope has none), those by water (within [`BAND`] of a
    /// river or a lake, over a 36 m square) if `wet`, else those that are not (a 72 m square).
    /// Only ground under the slope where the Biome's bedrock begins to show (#383: the strong
    /// preset's ranges are steep, and the rock's patches take the Plants' places there): the
    /// shares are the Biomes' own, for the ground that they grow on.
    fn covers(name: &str, texels: usize, wet: bool, size: f64) -> Vec<f64> {
        let rock_from = planet().map().drama().look().rock.0;
        let id = biomes::table().find(name).expect(name);
        let half = if wet { 6.0 * 60.0 } else { 12.0 * 60.0 };
        // The band by water is a small share of a Biome's ground, so more sites are looked at
        // for it than for the ground away from water.
        let places: Vec<[f64; 3]> = texels_of(name, if wet { 3000 } else { 200 })
            .into_iter()
            .filter(|&up| planet().by_water(up) == wet)
            // Away from water, only ground under the slope where the Biome's bedrock begins to
            // show, where its own Plants grow; in the band by water the band is the subject even
            // on the steep ground of the dry peaks (its patches of bare rock still give zero
            // cover, which is filtered below).
            .filter(|&up| wet || planet().map().fields_and_blend_at(up).1.slope < rock_from)
            .filter(|&up| box_is_biome(up, half, id))
            .collect();
        let step = (places.len() / (texels + 2)).max(1);
        places
            .into_iter()
            .step_by(step)
            .map(|up| cover(up, if wet { 12 } else { 24 }, 60.0, size))
            .filter(|&c| c > 0.0)
            .take(texels)
            .collect()
    }

    /// The mean cover of the land of the Biome `name` away from water.
    fn mean_cover(name: &str, texels: usize, size: f64) -> f64 {
        let shares = covers(name, texels, false, size);
        assert!(!shares.is_empty(), "{name} has no Plants");
        shares.iter().sum::<f64>() / shares.len() as f64
    }

    #[test]
    fn the_canopy_covers_the_share_of_the_ground_that_the_biomes_ask_for() {
        // Seen from above, in the Voxels of level 0, which the near scene draws: the Issue's shares
        // are about 80% in the Temperate forest and the Jungle, about 60% in the Boreal forest and
        // 5 to 10% in the Savanna.
        for (name, low, high) in [
            ("Temperate forest", 0.7, 0.95),
            ("Jungle", 0.7, 0.95),
            ("Boreal valley", 0.5, 0.72),
            ("Savanna", 0.03, 0.14),
            ("Meadow", 0.0, 0.3),
        ] {
            let share = mean_cover(name, 8, 1.0);
            assert!(
                (low..=high).contains(&share),
                "{name}: {share:.2} is not from {low} to {high}"
            );
            // The forests keep their cover where the holes are too small to show (#403): at
            // levels 3 and 4 (40 and 80 cm Voxels) neither thins nor closes up.
            if low >= 0.5 {
                for level in [3, 4] {
                    let coarse = mean_cover(name, 8, f64::from(1u32 << level));
                    assert!(
                        (0.7..=1.2).contains(&(coarse / share)),
                        "{name} level {level}: {coarse:.2} under crowns, {share:.2} at level 0"
                    );
                }
            }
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
            let wet = covers(name, 3, true, 1.0);
            assert!(!wet.is_empty(), "{name} has no band of trees");
            let share = wet.iter().sum::<f64>() / wet.len() as f64;
            assert!(
                (0.55..=0.98).contains(&share),
                "{name}: {share:.2} of the band is under crowns, not from 0.55 to 0.98"
            );
        }
        for name in ["Arid peaks", "Desert dunes"] {
            assert!(
                covers(name, 3, false, 1.0).iter().all(|&c| c < 0.05),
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
            Shape::Blob { c, .. } => Some(b.world_of_local(c.map(f64::from))),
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
            for level in 0..=MAX_LEVEL {
                let size = f64::from(1u32 << level);
                let made = tree
                    .prims
                    .iter()
                    .filter(|p| p.leaf && p.shows(level as u8))
                    .any(|prim| {
                        let (c, r) = prim.sphere();
                        (0..27).any(|k| {
                            let o = [
                                (f64::from(k % 3) - 1.0) * 0.25 * r,
                                (f64::from(k / 3 % 3) - 1.0) * 0.25 * r,
                                (f64::from(k / 9) - 1.0) * 0.25 * r,
                            ];
                            let l = [c[0] + o[0], c[1] + o[1], c[2] + o[2]];
                            tree.prim_has_at(prim, l, tree.world_of_local(l), level as u8, size)
                        })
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
                        let row = table.get(planet.biome_at(p, 1.0));
                        entries(row).next().is_some()
                            || layer_entries(Layer::Undergrowth, row).next().is_some()
                    });
                    // The Biomes of a column are weighed at a place the shared warp moves (#417):
                    // a Biome with Plants within a few texels may be the region's.
                    let near = near
                        || (-3..=3).any(|dj: i32| {
                            (-3..=3).any(|di: i32| {
                                let (f, a, b) = map.resolve(face, i as i32 + di, j as i32 + dj);
                                let row = table.get(map.texel(f, a, b).biome);
                                entries(row).next().is_some()
                                    || layer_entries(Layer::Undergrowth, row).next().is_some()
                            })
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

    /// A square of land round the fixed Temperate forest box of the scan (`scan().boxes[1]`):
    /// `half` Voxels each way from its centre, from `z_low` to `z_high` above the ground.
    struct ForestRegion {
        ground: [f64; 3],
        ahead: [f64; 3],
        aside: [f64; 3],
        up: [f64; 3],
        half: f64,
        z_low: f64,
        z_high: f64,
    }

    impl ForestRegion {
        fn new(half: f64, z_high: f64) -> ForestRegion {
            let planet = planet();
            let (low, high) = scan().boxes[1];
            let centre: [f64; 3] = std::array::from_fn(|a| (low[a] + high[a]) * 0.5);
            let up = unit(centre).expect("a direction");
            let (ahead, aside) = tangents(up);
            let ground = up.map(|u| u * (planet.sea_radius() + planet.ground_height(up)));
            ForestRegion {
                ground,
                ahead,
                aside,
                up,
                half,
                z_low: 20.0,
                z_high,
            }
        }

        fn point(&self, x: f64, y: f64, z: f64) -> [f64; 3] {
            plus(
                plus(plus(self.ground, self.ahead, x), self.aside, y),
                self.up,
                z,
            )
        }

        fn corners(&self) -> [[f64; 3]; 8] {
            std::array::from_fn(|i| {
                let a = if i & 1 == 0 { -self.half } else { self.half };
                let b = if i & 2 == 0 { -self.half } else { self.half };
                let c = if i & 4 == 0 { self.z_low } else { self.z_high };
                self.point(a, b, c)
            })
        }

        fn bricks(&self, level: usize) -> Vec<BrickCoord> {
            let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
            let mut lo = [i32::MAX; 3];
            let mut hi = [i32::MIN; 3];
            for c in self.corners() {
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
                        let d = minus(mid, self.ground);
                        let along = dot(d, self.up);
                        let across = [dot(d, self.ahead), dot(d, self.aside)];
                        if across[0].abs() <= self.half + 0.5 * width
                            && across[1].abs() <= self.half + 0.5 * width
                            && along >= self.z_low - 0.5 * width
                            && along <= self.z_high + 0.5 * width
                        {
                            coords.push(c);
                        }
                    }
                }
            }
            coords
        }
    }

    /// The region's sampled leaf share, every 2 m at level 0.
    fn region_leaf_share(planet: &Planet, r: &ForestRegion) -> f64 {
        let (mut leaves, mut samples) = (0, 0);
        let mut step = 0.0;
        while step <= 2.0 * r.half {
            let mut other = 0.0;
            while other <= 2.0 * r.half {
                let mut z = r.z_low;
                while z <= r.z_high {
                    let p = r.point(-r.half + step, -r.half + other, z);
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
        leaves as f64 / samples as f64
    }

    /// What the bricks of `level` in the region hold: generated, non-air, mixed, with leaves, and
    /// uniform with leaves.
    fn region_counts(planet: &Planet, r: &ForestRegion, level: usize) -> [usize; 5] {
        use brick_store::BrickView;
        let coords = r.bricks(level);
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
                usize::from(!brick.is_air()),
            ]
        });
        let normal = counts.into_iter().fold([0usize; 4], |mut s, c| {
            for a in 0..4 {
                s[a] += c[a];
            }
            s
        });
        [coords.len(), normal[0], normal[1], normal[2], normal[3]]
    }

    /// One Temperate forest region's leaf share and bricks at each level, for the crown-gaps
    /// measure (#403): a box 32 m square and from 1 to 41 m above the ground round a broadleaf
    /// of the scan.
    #[test]
    #[ignore = "prints the region's leaf share and bricks at each level (#403)"]
    fn print_a_forest_regions_leaves_and_bricks() {
        let planet = planet();
        let r = ForestRegion::new(320.0, 840.0);
        let share = region_leaf_share(planet, &r);
        println!("leaf share {share:.4}");
        for level in 0..=MAX_LEVEL {
            let c = region_counts(planet, &r, level);
            println!(
                "level {level}: {} bricks generated, {} non-air, {} mixed, {} with leaves, {} uniform leaf",
                c[0], c[1], c[2], c[3], c[4],
            );
        }
    }

    /// Every kind of tree has both leaf and air in the box of its crown at each level 0 to 8, and
    /// the widest cluster of its largest tree is carved with gaps at levels 0 to 2 (#403). The box
    /// part counts 300 random Voxel centres of each of the twelve largest trees' boxes of leaf
    /// prims, all twelve together; the air may be at the box's corners, so it does not show that
    /// the gaps are inside the crown. The cluster part does, for the points inside the cluster.
    #[test]
    fn every_tree_kind_has_gaps_in_its_crown_at_every_level() {
        let all = trees();
        for kind in [Kind::Broadleaf, Kind::Conifer, Kind::Jungle, Kind::Savanna] {
            let tree = all
                .iter()
                .filter(|t| t.kind == kind)
                .max_by(|a, b| a.bound.total_cmp(&b.bound))
                .unwrap_or_else(|| panic!("no {kind:?} in the scan"));
            // The leaf prims' boxes of the twelve largest trees of the kind, in world
            // coordinates, sampled at world-aligned voxel centres: both leaf and air at every
            // level.
            let mut crown = Vec::new();
            for tree in all.iter().filter(|t| t.kind == kind) {
                crown.push(tree);
            }
            crown.sort_by(|a, b| b.bound.total_cmp(&a.bound));
            let mut has = [0u64; MAX_LEVEL + 1];
            let mut sampled = [0u64; MAX_LEVEL + 1];
            for tree in crown.iter().take(12) {
                let leaf_prims: Vec<&Prim> = tree.prims.iter().filter(|p| p.leaf).collect();
                let (mut wlo, mut whi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for prim in &leaf_prims {
                    let (c, r) = prim.sphere();
                    let wc = tree.world_of_local(c);
                    for a in 0..3 {
                        wlo[a] = wlo[a].min(wc[a] - r);
                        whi[a] = whi[a].max(wc[a] + r);
                    }
                }
                for level in 0..=MAX_LEVEL {
                    let size = f64::from(1u32 << level);
                    let lo: [i32; 3] = std::array::from_fn(|a| (wlo[a] / size).floor() as i32);
                    let hi: [i32; 3] = std::array::from_fn(|a| (whi[a] / size).floor() as i32);
                    let dims: [u64; 3] = std::array::from_fn(|a| (hi[a] - lo[a] + 1) as u64);
                    let n_vox: u64 = dims[0] * dims[1] * dims[2];
                    let mut state = 0x1234_5678_9abc_def1_u64
                        ^ (level as u64 + 1)
                        ^ ((tree.seed & 0xffff) << 8);
                    let mut next = || {
                        state ^= state >> 12;
                        state ^= state << 25;
                        state ^= state >> 27;
                        state.wrapping_mul(0x2545_f491_4f6c_dd1d)
                    };
                    let samples = 300u64;
                    for _ in 0..samples {
                        let idx = next() % n_vox;
                        let ix = idx % dims[0];
                        let iy = idx / dims[0] % dims[1];
                        let iz = idx / (dims[0] * dims[1]);
                        let centre: [f64; 3] = std::array::from_fn(|a| {
                            let i = [ix, iy, iz][a] as i32 + lo[a];
                            (f64::from(i) + 0.5) * size
                        });
                        let local = tree.local_of(centre);
                        sampled[level] += 1;
                        if leaf_prims
                            .iter()
                            .any(|p| tree.prim_has_at(p, local, centre, level as u8, size))
                        {
                            has[level] += 1;
                        }
                    }
                }
            }
            for level in 0..=MAX_LEVEL {
                assert!(
                    has[level] > 0 && has[level] < sampled[level],
                    "{kind:?} level {level}: {} of {} voxels are leaf, no gaps or no leaves",
                    has[level],
                    sampled[level]
                );
            }
            // The fine clusters are carved with gaps inside at levels 0 to 2.
            if let Some(prim) = tree
                .prims
                .iter()
                .filter(|p| p.leaf && p.lo == CLUSTER_LEVELS.0 && p.hi == CLUSTER_LEVELS.1)
                .max_by(|a, b| a.width.total_cmp(&b.width))
            {
                let (c, r) = prim.sphere();
                for level in 0..=2 {
                    let size = f64::from(1u32 << level);
                    let n = 18;
                    let (mut inside, mut has) = (0, 0);
                    for k in 0..n * n * n {
                        let l = std::array::from_fn(|a| {
                            let i = (k / [1, n, n * n][a]) % n;
                            c[a] - r + 2.0 * r * f64::from(i as u32) / f64::from(n - 1)
                        });
                        if tree.depth_local(prim, l, size).is_some() {
                            inside += 1;
                            has += usize::from(tree.prim_has_at(
                                prim,
                                l,
                                tree.world_of_local(l),
                                level as u8,
                                size,
                            ));
                        }
                    }
                    assert!(
                        inside > 8 && has > 0 && has < inside,
                        "{kind:?} level {level}: {has} of {inside} inside"
                    );
                }
            }
        }
    }

    /// The widest leafy trees stay inside [`SIDE_REACH`], which the cubes of sites and the
    /// boxes that are asked for count on: 30 000 trees of each kind and 200 000 of the savanna's,
    /// the widest of them.
    #[test]
    fn the_widest_leafy_trees_stay_under_the_side_limit() {
        for (kind, n) in [
            (Kind::Broadleaf, 30_000u64),
            (Kind::Conifer, 30_000),
            (Kind::Jungle, 30_000),
            (Kind::Savanna, 200_000),
        ] {
            let ids: Vec<u64> = (0..n).collect();
            let widths = machine::par_map(&ids, 64, machine::threads(), |&i| {
                let mut dice = Dice {
                    seed: 0x9137_55aa_1234_0001 ^ i.wrapping_mul(0x9e37_79b9_7f4a_7c15),
                    cube: [i as i32, 7, 0],
                    drawn: 5,
                };
                Tree::new(
                    [0.0, 2.0e6, 0.0],
                    [0.0, 1.0, 0.0],
                    kind,
                    false,
                    None,
                    &mut dice,
                    Extra::Nothing,
                )
                .width
            });
            let widest = widths.into_iter().fold(0.0, f64::max);
            eprintln!("{kind:?}: the widest of {n} reaches {:.2} m", widest / M);
            assert!(widest <= SIDE_REACH, "{kind:?}: {:.2} m", widest / M);
        }
    }

    /// The ends of a wood limb in Voxels of the tree's frame.
    fn ends(prim: &Prim) -> Option<([f64; 3], [f64; 3])> {
        match prim.shape {
            Shape::Limb { a, ab, .. } => {
                let (a, ab) = (a.map(f64::from), ab.map(f64::from));
                Some((a, plus(a, ab, 1.0)))
            }
            _ => None,
        }
    }

    /// Whether a leaf prim of the tree has the Voxel of level 0 at the local point `l`.
    fn leaf_at(tree: &Tree, l: [f64; 3]) -> bool {
        let world = tree.world_of_local(l);
        tree.prims
            .iter()
            .any(|p| p.leaf && tree.prim_has_at(p, l, world, 0, 1.0))
    }

    /// Whether there is a leaf within 80 cm of `from` along one of eight level directions.
    fn sides_with_leaf(tree: &Tree, from: [f64; 3]) -> usize {
        [
            [1.0, 0.0],
            [0.7, 0.7],
            [0.0, 1.0],
            [-0.7, 0.7],
            [-1.0, 0.0],
            [-0.7, -0.7],
            [0.0, -1.0],
            [0.7, -0.7],
        ]
        .iter()
        .filter(|side| {
            (0..=16).any(|r| leaf_at(tree, plus(from, [side[0], side[1], 0.0], f64::from(r))))
        })
        .count()
    }

    /// A conifer's trunk ends in needles (#403): from nine tenths of its height to the tip there
    /// are needles within 80 cm of the trunk every 10 cm, on at least four of eight sides on the
    /// average (the holes leave some open), and there are needles above the tip.
    #[test]
    fn a_conifers_leader_is_covered_to_its_tip() {
        let conifers = trees().iter().filter(|t| t.kind == Kind::Conifer);
        let mut checked = 0;
        for tree in conifers.step_by(7).take(60) {
            // The trunk's capsules are the first of the tree's list.
            let trunk: Vec<_> = tree.prims.iter().take(4).filter_map(ends).collect();
            let end = trunk[3].1;
            let mut z = 0.9 * end[2];
            let (mut sides, mut heights) = (0, 0);
            while z <= end[2] {
                let &(a, b) = trunk
                    .iter()
                    .find(|(_, b)| z <= b[2])
                    .expect("a capsule of the trunk");
                let axis = plus(a, minus(b, a), (z - a[2]) / (b[2] - a[2]));
                let covered = sides_with_leaf(tree, axis);
                sides += covered;
                heights += 1;
                assert!(
                    covered >= 1,
                    "conifer at {:?}: needles on {covered} of 8 sides at {:.1} m of {:.1} m",
                    tree.anchor,
                    z / M,
                    end[2] / M
                );
                z += 0.1 * M;
            }
            assert!(
                sides >= 4 * heights,
                "conifer at {:?}: needles on {sides} of the {} sides",
                tree.anchor,
                8 * heights
            );
            assert!(
                (2..=12)
                    .any(|up| sides_with_leaf(tree, plus(end, [0.0, 0.0, 1.0], f64::from(up))) > 0),
                "conifer at {:?}: a bare trunk tip",
                tree.anchor
            );
            checked += 1;
        }
        assert!(checked >= 20, "only {checked} conifers in the scan");
    }

    /// No bare branch ends (#403): within 60 cm of the far end of every chain of a broadleaf's
    /// or a jungle tree's wood there is a leaf. The tops of a multi-stem tree's stems are left
    /// out: they are trunk ends, not branch tips, and a few are bare stubs.
    #[test]
    fn no_broadleaf_or_jungle_branch_ends_bare() {
        for kind in [Kind::Broadleaf, Kind::Jungle] {
            let mut tips = 0;
            for tree in trees()
                .iter()
                .filter(|t| t.kind == kind)
                .step_by(11)
                .take(40)
            {
                // A trunk is four capsules from a rooted one.
                let rooted: Vec<usize> = (0..tree.prims.len())
                    .filter(|&i| matches!(tree.prims[i].shape, Shape::Limb { rooted: true, .. }))
                    .collect();
                let stem_tops: Vec<usize> = match rooted.len() {
                    0 | 1 => Vec::new(),
                    _ => rooted.iter().map(|i| i + 3).collect(),
                };
                let limbs: Vec<_> = tree
                    .prims
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| ends(p).map(|e| (i, e)))
                    .collect();
                for &(i, (a, b)) in &limbs {
                    // A buttress starts in the ground and ends on the trunk, and a limb that
                    // another goes on from is not the end of its chain.
                    let goes_on = limbs
                        .iter()
                        .any(|&(_, (c, _))| distance(minus(c, b)) < 0.01);
                    if a[2] < 0.0 || goes_on || stem_tops.contains(&i) {
                        continue;
                    }
                    tips += 1;
                    let near = (-6..=6).any(|i| {
                        (-6..=6).any(|j| {
                            (-6..=6).any(|k| {
                                let at = [i, j, k].map(|v| f64::from(v) * 2.0);
                                distance(at) <= 0.6 * M && leaf_at(tree, plus(b, at, 1.0))
                            })
                        })
                    });
                    assert!(
                        near,
                        "{kind:?} at {:?}: a bare end {:?} m from the foot",
                        tree.anchor,
                        b.map(|v| (v / M * 10.0).round() / 10.0)
                    );
                }
            }
            assert!(tips > 200, "{kind:?}: only {tips} ends");
        }
    }

    /// The leaf volume of each kind at each level, summed over twelve trees: levels 1 to 4 stay
    /// within 0.5 to 2 times level 0 and levels 5 and 6 within 0.5 to 3.5 times. From one level to
    /// the next, up to level 6, it changes by 0.67 to 1.5 times below level 5 and 0.67 to 1.8 times
    /// at levels 5 and 6 (and for the conifers at level 3); the reasons are at the asserts. Every
    /// sampled tree has at least one leaf Voxel at every level 0 to 8 (no tree vanishes at
    /// levels 6 to 8). Levels 7 and 8 are presence floors, since one 6.4 m Voxel is 262 m³ and one
    /// 12.8 m Voxel 2 097 m³, so their aggregate volume is at least one Voxel a tree. Sampled on
    /// the world-aligned voxel centres of the crown's box; all centres are counted when the box is
    /// at most 20 000 Voxels, and a deterministic xorshift samples 4 000 with replacement otherwise.
    #[test]
    fn every_tree_kinds_leaf_volume_stays_within_a_band_at_every_level() {
        let planet = planet();
        for (kind, index) in [
            (Kind::Broadleaf, 1),
            (Kind::Conifer, 7),
            (Kind::Jungle, 4),
            (Kind::Savanna, 10),
        ] {
            let (low, high) = scan().boxes[index];
            let mut ts: Vec<Tree> = planet
                .trees_in_box(low, high)
                .iter()
                .flat_map(|cube| cube.iter().cloned().collect::<Vec<_>>())
                .filter(|t| {
                    t.kind == kind
                        && (0..3).all(|a| t.anchor[a] >= low[a] && t.anchor[a] <= high[a])
                })
                .collect();
            assert!(!ts.is_empty(), "no {kind:?} in box {index}");
            ts.sort_by(|a, b| a.bound.total_cmp(&b.bound));
            let picks: Vec<usize> = (0..12).map(|i| ts.len() * (i + 1) / 13).collect();
            let mut vols = [0.0_f64; MAX_LEVEL + 1];
            for (pick_idx, &pick) in picks.iter().enumerate() {
                let tree = &ts[pick.min(ts.len() - 1)];
                let leaf_prims: Vec<&Prim> = tree.prims.iter().filter(|p| p.leaf).collect();
                // The crown's box in world coordinates.
                let (mut wlo, mut whi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for prim in &leaf_prims {
                    let (c, r) = prim.sphere();
                    let wc = tree.world_of_local(c);
                    for a in 0..3 {
                        wlo[a] = wlo[a].min(wc[a] - r);
                        whi[a] = whi[a].max(wc[a] + r);
                    }
                }
                let mut state = 0x9e37_79b9_7f4a_7c15_u64
                    ^ ((pick_idx as u64 + 1).wrapping_mul(0x94d0_49bb_1331_11eb));
                let mut next = || {
                    state ^= state >> 12;
                    state ^= state << 25;
                    state ^= state >> 27;
                    state.wrapping_mul(0x2545_f491_4f6c_dd1d)
                };
                for (level, vol) in vols.iter_mut().enumerate() {
                    let size = f64::from(1u32 << level);
                    let width = size;
                    let lo: [i32; 3] = std::array::from_fn(|a| (wlo[a] / width).floor() as i32);
                    let hi: [i32; 3] = std::array::from_fn(|a| (whi[a] / width).floor() as i32);
                    let dims: [u64; 3] = std::array::from_fn(|a| (hi[a] - lo[a] + 1) as u64);
                    let n_vox: u64 = dims[0] * dims[1] * dims[2];
                    let check = |ix: u64, iy: u64, iz: u64| -> bool {
                        let centre: [f64; 3] = std::array::from_fn(|a| {
                            let i = [ix, iy, iz][a] as i32 + lo[a];
                            (f64::from(i) + 0.5) * width
                        });
                        let local = tree.local_of(centre);
                        leaf_prims
                            .iter()
                            .any(|p| tree.prim_has_at(p, local, centre, level as u8, size))
                    };
                    let (hits, total) = if n_vox <= 20_000 {
                        let mut hits = 0u64;
                        for iz in 0..dims[2] {
                            for iy in 0..dims[1] {
                                for ix in 0..dims[0] {
                                    if check(ix, iy, iz) {
                                        hits += 1;
                                    }
                                }
                            }
                        }
                        (hits, n_vox)
                    } else {
                        let samples = 4000u64;
                        let mut hits = 0u64;
                        for _ in 0..samples {
                            let idx = next() % n_vox;
                            let ix = idx % dims[0];
                            let iy = idx / dims[0] % dims[1];
                            let iz = idx / (dims[0] * dims[1]);
                            if check(ix, iy, iz) {
                                hits += 1;
                            }
                        }
                        (hits, samples)
                    };
                    assert!(
                        hits > 0,
                        "{kind:?} tree {pick_idx} level {level}: no leaf Voxel (gone)"
                    );
                    *vol += hits as f64 / total as f64 * n_vox as f64 * width * width * width
                        / (M * M * M);
                }
            }
            let base = vols[0];
            eprintln!(
                "{kind:?}: L0 {:.1} m3/tree; ratios L1..L8 {}",
                base / picks.len() as f64,
                vols[1..]
                    .iter()
                    .map(|v| format!("{:.2}", v / base))
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            assert!(base > 0.0, "{kind:?} has no leaves at level 0");
            const COARSE_MOST: f64 = 3.5;
            for (level, &vol) in vols.iter().enumerate().take(7).skip(1) {
                let ratio = vol / base;
                // Levels 5 and 6 cover the ground as the near crown does; solid Voxels
                // as wide as a cluster need more volume for that than the open leaves hold.
                let most = if level < 5 { 2.0 } else { COARSE_MOST };
                assert!(
                    (0.5..=most).contains(&ratio),
                    "{kind:?} level {level}: {ratio:.2} times level 0"
                );
            }
            for level in 1..=6 {
                let step = vols[level] / vols[level - 1];
                // A conifer's tiers turn solid at level 3 and are drawn nearly whole: notched
                // solid tiers need more volume than the holed ones below to cover the same
                // ground from above.
                let turns_solid = kind == Kind::Conifer && level == 3;
                let most = if level < 5 && !turns_solid { 1.5 } else { 1.8 };
                assert!(
                    (0.67..=most).contains(&step),
                    "{kind:?} level {level} / {}: {step:.2} times the level below",
                    level - 1
                );
            }
            let voxel = |level: usize| {
                let width = f64::from(1u32 << level);
                width * width * width / (M * M * M)
            };
            assert!(
                vols[7] >= picks.len() as f64 * voxel(7),
                "{kind:?} level 7: {:.0} m3, under one Voxel a tree",
                vols[7]
            );
            assert!(
                vols[MAX_LEVEL] >= picks.len() as f64 * voxel(MAX_LEVEL),
                "{kind:?} level 8: {:.0} m3, under one Voxel a tree",
                vols[MAX_LEVEL]
            );
            let far = vols[MAX_LEVEL];
            assert!(far > 0.0, "{kind:?} level 8: no leaves");
        }
    }

    /// A small Temperate forest region's crown gaps: a 16 m square and from 1 to 25 m above the
    /// ground round a fixed Temperate forest box of the scan. The sampled leaf share is 8.3%
    /// and each level's mixed bricks are held to a tenth over what they are now: a stand of
    /// twelve trees, where generator 26's climate map put the box. Before that the box lay over
    /// a stand of six, at 6.2% with these crowns against 23.6% with main's solid ones, and 2.6
    /// times main's mixed bricks at level 0 (#403). The generated bricks are counted by the
    /// region's own geometry; the reach tests hold the bounds.
    #[test]
    fn a_forest_regions_crown_gaps_fall_its_leaves_and_bound_its_bricks() {
        let planet = planet();
        let r = ForestRegion::new(160.0, 500.0);
        let share = region_leaf_share(planet, &r);
        eprintln!("16 m forest region: leaf share {share:.4}");
        assert!(
            (0.074..=0.092).contains(&share),
            "leaf share {share:.3}, want 0.074 to 0.092"
        );
        // The most mixed bricks at each level.
        const MOST_MIXED: [usize; MAX_LEVEL + 1] = [34_800, 6_870, 1_450, 325, 66, 16, 6, 2, 2];
        for (level, &most) in MOST_MIXED.iter().enumerate() {
            let c = region_counts(planet, &r, level);
            if level == 0 {
                eprintln!(
                    "16 m region: {} bricks, {} mixed, {} leaf-bearing, {} uniform leaf",
                    c[0], c[2], c[3], c[4]
                );
            }
            assert!(c[1] > 0, "level {level}: no bricks with plants");
            assert!(
                c[2] <= most,
                "level {level}: {} mixed bricks, at most {most}",
                c[2],
            );
            assert!(c[3] > 0, "level {level}: no bricks with leaves");
        }
    }
}
