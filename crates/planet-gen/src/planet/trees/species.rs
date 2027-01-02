//! The species (#522, `docs/plants/kinds.md`): a row of numbers a kind, and four body plans on the
//! branches and clusters of #403. Broadleaves are [`Plan::Leafy`] (a trunk, limbs aimed at the
//! crown's outline, the crown's fill), needle trees [`Plan::Whorled`] (a straight trunk with rings
//! of branches). A tree has one of three [`Age`]s and a crowding, 0 in the open to 1 in a forest.

use super::habit::{Bend, REACTS, Reacts, Shaping, UPRIGHT, thinned, towards};
use super::place::Stand;
use super::*;

/// The Materials that #522 added: two leaves and five barks. Oak, maple and spruce have [`BARK`].
pub(crate) const PALE_LEAVES: Material = Material(89);
pub(crate) const FIR_NEEDLES: Material = Material(90);
pub(super) const BIRCH_BARK: Material = Material(91);
pub(super) const PINE_BARK: Material = Material(92);
pub(super) const LARCH_BARK: Material = Material(93);
pub(super) const FIR_BARK: Material = Material(94);
pub(super) const BEECH_BARK: Material = Material(95);
/// The leaves and barks of #524's kinds: a kind shares another's where `kinds.md` says (the swamp
/// cypress the oak's bark, the small jungle tree the jungle tree's, the acacia the savanna leaf).
pub(super) const WILLOW_LEAVES: Material = Material(96);
pub(super) const POPLAR_LEAVES: Material = Material(97);
pub(super) const CHERRY_BLOSSOM: Material = Material(98);
pub(super) const SWAMP_CYPRESS_NEEDLES: Material = Material(99);
pub(super) const PALM_FRONDS: Material = Material(100);
pub(super) const CYPRESS_NEEDLES: Material = Material(101);
pub(super) const BAOBAB_LEAVES: Material = Material(102);
pub(super) const WILLOW_BARK: Material = Material(103);
pub(super) const POPLAR_BARK: Material = Material(104);
pub(super) const CHERRY_BARK: Material = Material(105);
pub(super) const ACACIA_BARK: Material = Material(106);
pub(super) const BAOBAB_BARK: Material = Material(107);
pub(super) const JUNGLE_BARK: Material = Material(108);
pub(super) const PALM_BARK: Material = Material(109);
pub(super) const CYPRESS_BARK: Material = Material(110);

/// The share of trees that are very old, and that are young.
const OLD_SHARE: f64 = 0.1;
const YOUNG_SHARE: f64 = 0.2;
/// The same in an old-forest patch (#523).
const OLD_FOREST_OLD: f64 = 0.5;
const OLD_FOREST_YOUNG: f64 = 0.12;
/// The crowding under which a tree grows in the open, and the share of those whose roots snake
/// out over the ground (#525).
const OPEN_GROUND: f64 = 0.35;
const SNAKING_SHARE: f64 = 0.25;
/// The thinnest a root is drawn, in Voxels: thinner and its tip breaks into loose Voxels.
const ROOT_THINNEST: f64 = 1.2;
/// How far a flare on the axis may be left behind by a leaning trunk and still wrap it as before:
/// its thinner end is 0.8 of the trunk's radius.
pub(super) const FLARE_HOLDS: f64 = 0.2;
/// The least and greatest of a tree's own size, as a share of its row's height.
const SIZE_VARY: (f64, f64) = (0.86, 1.1);
/// A spire's height against its species' own, and the most it may be in metres: its crown's top
/// stays under the trees' reach.
const SPIRE_TALL: f64 = 1.2;
const SPIRE_MOST: f64 = 39.5;
/// A leafy kind with more limbs than this is a column of thin shoots (the poplar, the cypress).
const MANY_LIMBS: u64 = 20;

/// How tall a young tree of the middle storey is, the lowest and the tallest, in metres (#435).
pub(super) const UNDER_HEIGHT: (f64, f64) = (2.0, 5.0);
/// Its trunk's least diameter in metres (one Voxel), and a broad-leaved one's limbs.
const UNDER_TRUNK: f64 = 0.1;
const UNDER_LIMBS: u64 = 11;
/// Below this share of its height a pine's trunk keeps the dark bark.
const PINE_FOOT: f64 = 0.45;
/// How much larger a mat's leaf clusters are.
const MAT_CLUMP: f64 = 2.0;
/// What a mat keeps of the height of its crown's foot, and how much wider it spreads.
const MAT_FOOT: f64 = 0.2;
const MAT_SPREAD: f64 = 1.4;
/// A side of a leafy tree with at most [`OPEN_SIDE`] of crowding, whose opposite side has at
/// least [`CROWDED_SIDE`], is a forest's edge (#526): boughs hang down it, [`SKIRT_TURN`] to
/// either hand of straight out (the other leg of 1).
const OPEN_SIDE: f64 = 0.15;
const CROWDED_SIDE: f64 = 0.6;
const SKIRT_TURN: f64 = 0.45;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Plan {
    Leafy,
    Whorled,
    /// A low fork and a thin flat leaf layer (the acacia).
    Umbrella,
    /// One bent trunk and a single tuft of fronds (`palm`).
    Palm,
}

/// What a grown or old trunk stands on (`feet`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Foot {
    Flare,
    /// Thin planks out from the trunk (the jungle tree).
    Buttress,
    /// A fluted foot and knees standing round it (the swamp cypress).
    Knees,
    /// A trunk that is its own foot (the baobab's bottle).
    Bottle,
    /// Arching roots that stand the trunk on stilts (the mangrove).
    Stilts,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Age {
    Young,
    Grown,
    Old,
}

/// One species' row. Sizes are metres of a grown tree, and a pair is (open field, forest) unless
/// it says else. The drawn tree is wider than `width` by its outer clusters.
pub(super) struct Form {
    pub(super) kind: Kind,
    pub(super) plan: Plan,
    /// The share of the Biome's density that is a candidate's chance, the ground a crown covers
    /// (m²) and the steepest slope, as [`Kind::pack`] and its neighbours say.
    pub(super) pack: f64,
    pub(super) crown_area: f64,
    pub(super) max_slope: f64,
    /// The shades of the leaves (the first is the kind's own), the bark, and whether a dry
    /// Climate turns the leaves yellow.
    pub(super) shades: &'static [Material],
    pub(super) bark: Material,
    pub(super) yellows: bool,
    /// How much the trunk and crown resist the wind, 0 to 1, and the leaves' autumn colour
    /// (linear albedo): data for later tickets (#522).
    pub(super) stiffness: f32,
    pub(super) autumn: Option<[f32; 3]>,
    /// The most shapes a tree of the kind may be made of: a test holds it.
    pub(super) budget: usize,
    /// How strongly the tree answers its place (#526).
    pub(super) reacts: Reacts,
    height: (f64, f64),
    /// Trunk diameter.
    pub(super) trunk: f64,
    width: (f64, f64),
    /// The share of the height that the crown takes.
    share: (f64, f64),
    /// The crown's radius as a share of its widest, at 0, 1/4, 1/2, 3/4 and all of its depth.
    pub(super) outline: [f64; 5],
    /// Leafy: the height, as a share of the crown's depth, to which the one trunk goes on.
    leader: f64,
    /// Primary limbs (leafy) or branches in a whorl (whorled).
    limbs: u64,
    /// The direction (out, up) of the lowest and of the highest limbs.
    angle: [(f64, f64); 2],
    /// Leaf cluster radius, least and greatest, and how squashed a cluster is.
    clump: (f64, f64),
    flat: f64,
    /// Leafy: the share of the gaps seen from above that are filled.
    fill: f64,
    /// The size of the coarse masses against the usual rule: under 1 for a crown so open that
    /// its solid masses would hold too much beside its clusters.
    mass: f64,
    /// Leafy: whether side shoots droop rather than lift.
    droop: bool,
    /// Whorled: metres between whorls.
    gap: f64,
    /// Whorled: how far a branch sags and its tip turns up, as shares of its length.
    sag: (f64, f64),
    /// Whorled: the share of a branch from the trunk that has no leaves.
    bare: f64,
    pub(super) foot: Foot,
    /// Leafy: the longest hanging strand of leaves from a cluster, in metres (0 for none).
    strands: f64,
}

const LEAFY: Form = Form {
    kind: Kind::Oak,
    plan: Plan::Leafy,
    pack: 1.0,
    crown_area: 100.0,
    max_slope: 0.4,
    shades: &[LEAVES],
    bark: BARK,
    yellows: true,
    stiffness: 0.6,
    autumn: None,
    budget: 0,
    reacts: REACTS,
    height: (18.0, 27.0),
    trunk: 0.8,
    width: (15.0, 8.0),
    share: (0.82, 0.45),
    outline: [0.75, 1.0, 0.95, 0.75, 0.3],
    leader: 0.3,
    limbs: 9,
    angle: [(0.97, 0.25), (0.6, 0.8)],
    clump: (0.6, 1.0),
    flat: 0.85,
    fill: 0.3,
    mass: 1.0,
    droop: false,
    gap: 0.0,
    sag: (0.0, 0.0),
    bare: 0.0,
    foot: Foot::Flare,
    strands: 0.0,
};

const NEEDLE: Form = Form {
    plan: Plan::Whorled,
    max_slope: 0.5,
    yellows: false,
    budget: 0,
    outline: [1.0, 0.82, 0.6, 0.36, 0.08],
    limbs: 5,
    angle: [(0.98, -0.2), (0.75, 0.65)],
    clump: (0.4, 0.55),
    flat: 0.5,
    ..LEAFY
};

/// In [`Kind`]'s order, from [`Kind::Oak`].
static FORMS: [Form; 21] = [
    Form {
        kind: Kind::Oak,
        budget: 780,
        reacts: Reacts {
            dry: 0.32,
            cold: 2.0,
            parched: 0.2,
            ..REACTS
        },
        pack: 1.5,
        crown_area: 115.0,
        shades: &[bark::OAK_LEAVES],
        stiffness: 0.8,
        autumn: Some([0.19, 0.07, 0.02]),
        height: (18.0, 27.0),
        trunk: 0.95,
        width: (17.0, 8.5),
        share: (0.82, 0.42),
        outline: [0.82, 1.0, 0.98, 0.8, 0.38],
        leader: 0.18,
        limbs: 10,
        angle: [(0.99, 0.12), (0.62, 0.78)],
        clump: (0.75, 1.13),
        flat: 0.8,
        fill: 0.1,
        mass: 0.82,
        ..LEAFY
    },
    Form {
        kind: Kind::Maple,
        budget: 1100,
        reacts: Reacts {
            water: 0.1,
            dry: 0.32,
            cold: 2.0,
            parched: 0.3,
            slope: 0.7,
            ..REACTS
        },
        pack: 1.2,
        crown_area: 100.0,
        shades: &[bark::MAPLE_LEAVES],
        stiffness: 0.65,
        autumn: Some([0.45, 0.09, 0.015]),
        height: (18.0, 28.0),
        outline: [0.7, 0.98, 1.0, 0.82, 0.42],
        limbs: 10,
        angle: [(0.94, 0.34), (0.64, 0.77)],
        clump: (0.7, 0.96),
        flat: 0.9,
        fill: 0.45,
        mass: 0.96,
        ..LEAFY
    },
    Form {
        kind: Kind::Birch,
        budget: 920,
        reacts: Reacts {
            water: 0.12,
            wind: 1.1,
            dry: 0.32,
            cold: -4.0,
            parched: 0.2,
            slope: 0.8,
            ..REACTS
        },
        pack: 2.4,
        crown_area: 30.0,
        shades: &[PALE_LEAVES, BRIGHT_LEAVES],
        bark: BIRCH_BARK,
        stiffness: 0.25,
        autumn: Some([0.5, 0.34, 0.02]),
        height: (14.0, 21.0),
        trunk: 0.32,
        width: (7.8, 4.8),
        share: (0.75, 0.4),
        outline: [0.55, 0.95, 0.92, 0.65, 0.2],
        leader: 0.92,
        limbs: 14,
        angle: [(0.82, 0.57), (0.5, 0.87)],
        clump: (0.4, 0.61),
        flat: 0.9,
        fill: 0.03,
        droop: true,
        mass: 0.25,
        ..LEAFY
    },
    Form {
        kind: Kind::Beech,
        budget: 1000,
        reacts: Reacts {
            water: 0.06,
            wind: 0.85,
            dry: 0.4,
            cold: 2.0,
            parched: 0.3,
            slope: 0.7,
            rock: 1.0,
            ..REACTS
        },
        pack: 1.3,
        crown_area: 100.0,
        shades: &[bark::BEECH_LEAVES],
        bark: BEECH_BARK,
        autumn: Some([0.3, 0.11, 0.025]),
        height: (20.0, 29.0),
        trunk: 0.72,
        width: (13.0, 7.0),
        share: (0.85, 0.5),
        outline: [0.78, 1.0, 0.97, 0.78, 0.4],
        leader: 0.45,
        limbs: 16,
        angle: [(0.92, 0.39), (0.6, 0.8)],
        clump: (0.76, 1.13),
        flat: 0.76,
        fill: 0.45,
        droop: true,
        ..LEAFY
    },
    Form {
        kind: Kind::Pine,
        budget: 220,
        reacts: Reacts {
            water: 0.02,
            wind: 1.2,
            dry: 0.24,
            cold: -2.0,
            parched: 0.15,
            slope: 0.9,
            rock: 0.8,
            ..REACTS
        },
        pack: 0.9,
        crown_area: 64.0,
        shades: &[BLUE_NEEDLES],
        bark: PINE_BARK,
        stiffness: 0.7,
        height: (20.0, 30.0),
        trunk: 0.75,
        width: (10.0, 6.0),
        share: (0.62, 0.32),
        outline: [0.75, 1.0, 0.85, 0.62, 0.28],
        limbs: 4,
        angle: [(1.0, -0.05), (0.72, 0.7)],
        clump: (0.65, 0.95),
        flat: 0.55,
        gap: 1.7,
        sag: (0.02, 0.14),
        bare: 0.5,
        ..NEEDLE
    },
    Form {
        kind: Kind::Spruce,
        budget: 1100,
        reacts: Reacts {
            water: 0.04,
            // A spire is stiff in the wind.
            wind: 0.7,
            dry: 0.28,
            cold: -15.0,
            parched: 0.0,
            slope: 0.5,
            rock: 0.6,
            ..REACTS
        },
        bark: bark::SPRUCE_BARK,
        pack: 1.8,
        crown_area: 50.0,
        shades: &[CONIFER_NEEDLES],
        stiffness: 0.65,
        height: (24.0, 31.0),
        trunk: 0.7,
        width: (8.0, 6.0),
        share: (0.96, 0.58),
        limbs: 6,
        angle: [(0.93, -0.36), (0.8, 0.6)],
        clump: (0.46, 0.66),
        flat: 0.5,
        gap: 0.95,
        sag: (0.1, 0.12),
        bare: 0.15,
        mass: 0.95,
        ..NEEDLE
    },
    Form {
        kind: Kind::Fir,
        budget: 680,
        reacts: Reacts {
            water: 0.04,
            wind: 0.75,
            dry: 0.28,
            cold: 0.0,
            parched: 0.25,
            slope: 0.5,
            rock: 0.6,
            ..REACTS
        },
        pack: 1.4,
        crown_area: 40.0,
        shades: &[FIR_NEEDLES],
        bark: FIR_BARK,
        stiffness: 0.7,
        height: (20.0, 30.0),
        trunk: 0.65,
        width: (7.5, 5.0),
        share: (0.92, 0.6),
        outline: [1.0, 0.9, 0.72, 0.52, 0.28],
        limbs: 5,
        angle: [(1.0, 0.0), (0.9, 0.44)],
        clump: (0.42, 0.55),
        flat: 0.32,
        gap: 1.15,
        sag: (0.0, 0.02),
        bare: 0.12,
        mass: 0.62,
        ..NEEDLE
    },
    Form {
        kind: Kind::Larch,
        budget: 600,
        reacts: Reacts {
            water: 0.06,
            dry: 0.24,
            cold: -10.0,
            parched: 0.1,
            ..REACTS
        },
        pack: 1.8,
        crown_area: 30.0,
        shades: &[PALE_LEAVES],
        bark: LARCH_BARK,
        stiffness: 0.4,
        autumn: Some([0.46, 0.27, 0.02]),
        height: (19.0, 28.0),
        trunk: 0.52,
        width: (8.5, 5.0),
        share: (0.85, 0.42),
        outline: [1.0, 0.85, 0.66, 0.42, 0.1],
        limbs: 4,
        angle: [(1.0, -0.08), (0.8, 0.6)],
        clump: (0.31, 0.47),
        flat: 0.65,
        gap: 1.1,
        sag: (0.1, 0.1),
        bare: 0.2,
        mass: 0.47,
        ..NEEDLE
    },
    Form {
        kind: Kind::Willow,
        budget: 5200,
        reacts: Reacts {
            water: 0.2,
            out: 3.0,
            wind: 0.6,
            dry: 0.2,
            ..REACTS
        },
        pack: 1.0,
        crown_area: 130.0,
        shades: &[WILLOW_LEAVES],
        bark: WILLOW_BARK,
        yellows: false,
        stiffness: 0.1,
        autumn: Some([0.5, 0.38, 0.07]),
        height: (11.0, 15.0),
        trunk: 0.85,
        width: (13.0, 8.0),
        share: (0.82, 0.55),
        outline: [0.85, 1.0, 0.95, 0.72, 0.35],
        leader: 0.12,
        limbs: 9,
        angle: [(0.72, 0.7), (0.4, 0.92)],
        clump: (0.45, 0.7),
        flat: 0.75,
        fill: 0.5,
        droop: true,
        strands: 6.0,
        ..LEAFY
    },
    Form {
        kind: Kind::Poplar,
        budget: 750,
        reacts: Reacts {
            crowd: 0.5,
            water: 0.06,
            wind: 1.1,
            slope: 0.5,
            ..REACTS
        },
        pack: 1.5,
        crown_area: 4.0,
        shades: &[POPLAR_LEAVES],
        bark: POPLAR_BARK,
        yellows: false,
        stiffness: 0.35,
        autumn: Some([0.6, 0.42, 0.02]),
        height: (20.0, 24.0),
        trunk: 0.6,
        width: (2.2, 1.8),
        share: (0.95, 0.82),
        outline: [0.6, 0.95, 1.0, 0.72, 0.15],
        leader: 0.95,
        limbs: 36,
        angle: [(0.45, 0.89), (0.25, 0.97)],
        clump: (0.3, 0.42),
        flat: 1.8,
        fill: 0.0,
        ..LEAFY
    },
    Form {
        kind: Kind::Cherry,
        budget: 750,
        reacts: REACTS,
        pack: 1.0,
        crown_area: 75.0,
        shades: &[CHERRY_BLOSSOM],
        bark: CHERRY_BARK,
        yellows: false,
        stiffness: 0.55,
        height: (8.0, 11.0),
        trunk: 0.42,
        width: (10.0, 6.0),
        share: (0.78, 0.5),
        outline: [0.6, 0.9, 1.0, 0.92, 0.55],
        leader: 0.06,
        limbs: 7,
        angle: [(0.9, 0.44), (0.62, 0.78)],
        clump: (0.45, 0.75),
        flat: 0.65,
        fill: 0.45,
        mass: 0.44,
        ..LEAFY
    },
    Form {
        kind: Kind::SwampCypress,
        budget: 800,
        reacts: Reacts {
            water: 0.0,
            wind: 0.5,
            slope: 0.0,
            line: 0.0,
            rock: 0.3,
            ..REACTS
        },
        pack: 1.2,
        crown_area: 80.0,
        shades: &[SWAMP_CYPRESS_NEEDLES],
        stiffness: 0.6,
        autumn: Some([0.4, 0.11, 0.02]),
        height: (25.0, 34.0),
        trunk: 1.4,
        width: (12.0, 7.5),
        share: (0.7, 0.38),
        outline: [0.85, 1.0, 0.82, 0.55, 0.2],
        limbs: 5,
        angle: [(1.0, 0.0), (0.82, 0.57)],
        clump: (0.45, 0.7),
        flat: 0.38,
        gap: 1.2,
        sag: (0.03, 0.04),
        bare: 0.2,
        foot: Foot::Knees,
        ..NEEDLE
    },
    Form {
        kind: Kind::ColumnCypress,
        budget: 1700,
        reacts: Reacts {
            crowd: 0.2,
            water: 0.0,
            wind: 0.4,
            dry: 0.2,
            slope: 0.3,
            rock: 0.3,
            ..REACTS
        },
        pack: 1.0,
        crown_area: 2.0,
        max_slope: 0.5,
        shades: &[CYPRESS_NEEDLES],
        bark: CYPRESS_BARK,
        yellows: false,
        stiffness: 0.4,
        height: (16.0, 18.0),
        trunk: 0.5,
        width: (0.12, 0.11),
        share: (0.97, 0.85),
        outline: [0.7, 1.0, 0.95, 0.65, 0.1],
        leader: 0.96,
        limbs: 110,
        angle: [(0.28, 0.96), (0.15, 0.99)],
        clump: (0.24, 0.32),
        flat: 2.4,
        fill: 0.0,
        ..LEAFY
    },
    Form {
        kind: Kind::Acacia,
        plan: Plan::Umbrella,
        budget: 300,
        reacts: Reacts {
            crowd: 0.3,
            water: 0.02,
            wind: 0.25,
            cold: -20.0,
            parched: 0.1,
            slope: 0.3,
            line: 0.0,
            rock: 0.3,
            ..REACTS
        },
        pack: 2.0,
        crown_area: 110.0,
        max_slope: 0.3,
        shades: &[SAVANNA_LEAVES],
        bark: ACACIA_BARK,
        yellows: false,
        stiffness: 0.7,
        height: (9.0, 11.0),
        trunk: 0.45,
        width: (13.0, 9.0),
        share: (0.3, 0.25),
        outline: [0.9, 1.0, 1.0, 0.9, 0.6],
        clump: (0.65, 1.0),
        flat: 0.55,
        fill: 0.45,
        mass: 0.35,
        ..LEAFY
    },
    Form {
        kind: Kind::Baobab,
        budget: 800,
        reacts: Reacts {
            crowd: 0.0,
            water: 0.0,
            wind: 0.0,
            dry: 0.1,
            parched: 0.05,
            slope: 0.0,
            line: 0.0,
            rock: 0.0,
            ..REACTS
        },
        pack: 1.5,
        crown_area: 230.0,
        max_slope: 0.3,
        shades: &[BAOBAB_LEAVES],
        bark: BAOBAB_BARK,
        yellows: false,
        stiffness: 0.98,
        height: (21.5, 24.5),
        trunk: 3.05,
        width: (18.0, 14.0),
        share: (0.32, 0.3),
        outline: [0.55, 0.85, 1.0, 1.0, 0.8],
        leader: 0.0,
        limbs: 8,
        angle: [(0.96, 0.28), (0.6, 0.8)],
        clump: (0.45, 0.8),
        flat: 0.7,
        fill: 0.1,
        // Its limbs' coarse masses fill more 3.2 m Voxels than the clusters did 1.6 m ones.
        mass: 0.9,
        foot: Foot::Bottle,
        ..LEAFY
    },
    Form {
        kind: Kind::JungleTree,
        budget: 750,
        reacts: Reacts {
            water: 0.06,
            wind: 0.6,
            cold: -20.0,
            slope: 0.2,
            line: 0.0,
            ..REACTS
        },
        pack: 2.0,
        crown_area: 200.0,
        max_slope: 0.55,
        shades: &[JUNGLE_LEAVES, DEEP_LEAVES, BRIGHT_LEAVES],
        bark: JUNGLE_BARK,
        yellows: false,
        stiffness: 0.65,
        height: (24.0, 31.0),
        trunk: 0.9,
        width: (17.0, 13.0),
        share: (0.5, 0.33),
        outline: [0.6, 0.95, 1.0, 0.85, 0.45],
        leader: 0.2,
        limbs: 8,
        angle: [(0.87, 0.5), (0.5, 0.87)],
        clump: (0.85, 1.32),
        flat: 0.65,
        fill: 0.38,
        foot: Foot::Buttress,
        ..LEAFY
    },
    Form {
        kind: Kind::SmallJungleTree,
        budget: 400,
        reacts: Reacts {
            water: 0.1,
            wind: 0.4,
            cold: -20.0,
            line: 0.0,
            ..REACTS
        },
        pack: 1.5,
        crown_area: 30.0,
        max_slope: 0.55,
        shades: &[JUNGLE_LEAVES, BRIGHT_LEAVES],
        bark: JUNGLE_BARK,
        yellows: false,
        stiffness: 0.35,
        height: (9.0, 11.0),
        trunk: 0.2,
        width: (6.0, 4.0),
        share: (0.55, 0.42),
        outline: [0.65, 1.0, 0.95, 0.7, 0.3],
        leader: 0.6,
        limbs: 6,
        angle: [(0.9, 0.44), (0.55, 0.84)],
        clump: (0.52, 0.832),
        flat: 0.6,
        fill: 0.35,
        mass: 0.072,
        ..LEAFY
    },
    Form {
        kind: Kind::Palm,
        plan: Plan::Palm,
        budget: 700,
        reacts: Reacts {
            crowd: 0.2,
            water: 0.2,
            wind: 1.2,
            cold: -20.0,
            slope: 0.2,
            line: 0.0,
            rock: 0.3,
            ..REACTS
        },
        pack: 1.2,
        crown_area: 60.0,
        max_slope: 0.4,
        shades: &[PALM_FRONDS],
        bark: PALM_BARK,
        yellows: false,
        stiffness: 0.2,
        height: (16.0, 19.0),
        trunk: 0.42,
        width: (9.0, 7.0),
        share: (0.2, 0.18),
        ..LEAFY
    },
    Form {
        kind: Kind::Mangrove,
        budget: 3000,
        // A salt shore has no slope or tree line to answer; crowding and the sea wind shape it.
        reacts: Reacts {
            crowd: 0.4,
            water: 0.0,
            wind: 0.6,
            slope: 0.0,
            line: 0.0,
            rock: 0.0,
            ..REACTS
        },
        pack: 1.2,
        crown_area: 55.0,
        max_slope: 0.3,
        shades: &[DEEP_LEAVES, bark::OAK_LEAVES],
        bark: CYPRESS_BARK,
        yellows: false,
        stiffness: 0.75,
        height: (9.0, 14.0),
        trunk: 0.42,
        width: (9.0, 5.5),
        share: (0.62, 0.4),
        outline: [0.7, 1.0, 0.97, 0.8, 0.4],
        leader: 0.2,
        limbs: 7,
        angle: [(0.87, 0.5), (0.55, 0.84)],
        clump: (0.55, 0.85),
        flat: 0.75,
        fill: 0.55,
        // Its small, open crown's coarse masses, at the usual size, hold too much for its leaf.
        mass: 0.5,
        foot: Foot::Stilts,
        ..LEAFY
    },
    // The giants of #528, in their own layer. A grove's redwood: a ragged blunt column over a
    // bare bole, with branches that leave level or sag and lift at the top.
    Form {
        kind: Kind::Redwood,
        budget: 1100,
        reacts: Reacts {
            water: 0.02,
            wind: 0.3,
            dry: 0.2,
            cold: -20.0,
            parched: 0.0,
            slope: 0.3,
            line: 0.0,
            rock: 0.3,
            ..REACTS
        },
        pack: 1.0,
        crown_area: 165.0,
        max_slope: 0.5,
        shades: &[bark::DEEP_NEEDLES, CONIFER_NEEDLES],
        bark: bark::REDWOOD_BARK,
        stiffness: 0.95,
        height: (62.0, 76.0),
        trunk: 6.0,
        width: (24.0, 17.0),
        share: (0.72, 0.43),
        outline: [0.7, 0.95, 1.0, 0.85, 0.5],
        limbs: 6,
        angle: [(0.98, -0.17), (0.77, 0.64)],
        clump: (1.2, 1.7),
        flat: 0.5,
        gap: 2.2,
        sag: (0.06, 0.1),
        bare: 0.3,
        mass: 0.9,
        foot: Foot::Buttress,
        ..NEEDLE
    },
    // A jungle giant: a wide layered cap far over the canopy, on a tall bare bole with planks
    // for buttresses.
    Form {
        kind: Kind::JungleGiant,
        budget: 800,
        reacts: Reacts {
            water: 0.04,
            wind: 0.35,
            cold: -20.0,
            slope: 0.2,
            line: 0.0,
            rock: 0.3,
            ..REACTS
        },
        pack: 1.0,
        crown_area: 1900.0,
        max_slope: 0.45,
        shades: &[JUNGLE_LEAVES, DEEP_LEAVES, BRIGHT_LEAVES],
        bark: JUNGLE_BARK,
        yellows: false,
        stiffness: 0.85,
        height: (50.0, 58.0),
        trunk: 2.5,
        width: (54.0, 48.0),
        share: (0.34, 0.31),
        outline: [0.6, 0.95, 1.0, 0.8, 0.35],
        leader: 0.25,
        limbs: 10,
        angle: [(0.94, 0.34), (0.57, 0.82)],
        clump: (1.9, 2.8),
        flat: 0.55,
        fill: 0.3,
        mass: 0.6,
        foot: Foot::Buttress,
        ..LEAFY
    },
];

impl Kind {
    /// The species' row, for the kinds of #522.
    pub(super) fn form(self) -> Option<&'static Form> {
        let form = (self as usize)
            .checked_sub(Kind::Oak as usize)
            .and_then(|i| FORMS.get(i));
        debug_assert!(form.is_none_or(|f| f.kind == self));
        form
    }

    /// How much the Plant resists the wind, 0 to 1, for the species of #522.
    pub fn wind_stiffness(self) -> Option<f32> {
        self.form().map(|f| f.stiffness)
    }

    /// The leaves' colour in autumn (linear albedo), if the species turns.
    pub fn autumn_colour(self) -> Option<[f32; 3]> {
        self.form().and_then(|f| f.autumn)
    }
}

impl Form {
    /// About how high a tree of `age` and `size` stands, in metres, as its neighbours read it:
    /// the forest's height, without what its place does to it.
    pub(super) fn about_height(&self, age: Age, size: f64, spire: bool) -> f64 {
        let age = match age {
            Age::Young => 0.35,
            Age::Grown => 1.0,
            Age::Old => 1.03,
        };
        let height = self.height.1 * size * age;
        if spire {
            (height * SPIRE_TALL).min(SPIRE_MOST)
        } else {
            height
        }
    }

    /// About how wide the crown of a tree of `age` and `size` is, as a radius in metres: in a
    /// forest.
    pub(super) fn about_radius(&self, age: Age, size: f64) -> f64 {
        let age = match age {
            Age::Young => 0.34,
            Age::Grown => 1.0,
            Age::Old => 1.11,
        };
        0.5 * self.width.1 * size * age
    }

    /// The share of the height that the crown of a tree of `age` takes, `crowd` 0 in the open to 1
    /// in a forest; `elder` as [`Grown::elder`].
    fn share_at(&self, age: Age, crowd: f64, elder: f64) -> f64 {
        let grown = lerp(self.share.0, self.share.1, crowd);
        match age {
            Age::Young => lerp(0.8, 0.62, crowd),
            Age::Grown => grown,
            // A baobab ages on a scale.
            Age::Old if self.foot == Foot::Bottle => grown * lerp(1.0, 0.93, elder),
            Age::Old => grown * 0.93,
        }
    }
}

/// The age and the size that a tree of a species draws from `dice`, and where an old one falls in
/// the old ones' share, evenly from just old (0) to very old (1): a spire is a grown or an old tree,
/// and in an `old` forest more trees are old.
pub(super) fn age_and_size(dice: &mut Dice, spire: bool, old: bool) -> (Age, f64, f64) {
    let pick = dice.next();
    let (very_old, young) = if old {
        (OLD_FOREST_OLD, OLD_FOREST_YOUNG)
    } else {
        (OLD_SHARE, YOUNG_SHARE)
    };
    let age = if pick < very_old {
        Age::Old
    } else if pick < very_old + young && !spire {
        Age::Young
    } else {
        Age::Grown
    };
    let elder = (1.0 - pick / very_old).max(0.0);
    (age, dice.between(SIZE_VARY), elder)
}

/// What the age and the crowding make of a species, in metres.
pub(super) struct Grown {
    pub(super) age: Age,
    /// How crowded it is all round, the mean of its sides.
    crowd: f64,
    pub(super) height: f64,
    /// The crown's radius and the height of its foot.
    pub(super) radius: f64,
    pub(super) foot: f64,
    pub(super) trunk_r: f64,
    pub(super) clump: (f64, f64),
    limbs: u64,
    outline: [f64; 5],
    /// How far an old baobab is on from a grown one (0) to a very old giant (1); 0 for every
    /// other tree.
    pub(super) elder: f64,
    /// Whether it is a young tree of the middle storey (#435).
    pub(super) under: bool,
}

/// A very old baobab against a grown one: a little shorter, twice the trunk, a little wider,
/// and the outline of its crown.
const ANCIENT_HEIGHT: f64 = 0.915;
const ANCIENT_TRUNK: f64 = 2.0;
const ANCIENT_WIDTH: f64 = 1.075;
const ANCIENT_OUTLINE: [f64; 5] = [0.65, 0.92, 1.0, 1.0, 0.75];

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

/// The size and shape that a tree of `f` grows to, shaped by `shaping`, by the draws that `dice`
/// gives: what [`Builder::species`] builds, and what the far canopy (#793) reads without building
/// it.
pub(super) fn grown_of(f: &Form, dice: &mut Dice, shaping: &Shaping, stand: Stand) -> Grown {
    let spire = stand == Stand::Spire;
    let (age, size, elder) = age_and_size(dice, spire, stand == Stand::Old);
    let crowd = shaping.mean_crowd();
    let mut g = if stand == Stand::Under {
        // The draw of its size places it between the lowest and the tallest.
        let t = (size - SIZE_VARY.0) / (SIZE_VARY.1 - SIZE_VARY.0);
        Grown::under(f, t.clamp(0.0, 1.0))
    } else {
        Grown::of(f, age, crowd, size, spire, shaping.stunt, elder)
    };
    // A mat at the tree line is a dense cushion: its clusters are larger, as they overlap
    // once it is pressed flat.
    if shaping.bend.squash < 1.0 {
        g.clump = (g.clump.0 * MAT_CLUMP, g.clump.1 * MAT_CLUMP);
        // It crawls: its crown starts at the ground and spreads over it.
        g.foot *= MAT_FOOT;
        g.radius *= MAT_SPREAD;
    }
    g
}

/// The thickest a giant's trunk is (#528), in metres: its roots' flare, up to a quarter wider, stays
/// within [`GIANT_DOWN_REACH`].
const GIANT_TRUNK_RADIUS: f64 = 4.5;

impl Grown {
    /// `stunt` is the share of its height that its place leaves it; `elder` is [`Grown::elder`] of
    /// an old baobab, and no other tree goes by it.
    fn of(f: &Form, age: Age, crowd: f64, size: f64, spire: bool, stunt: f64, elder: f64) -> Grown {
        let c = crowd.clamp(0.0, 1.0);
        let mut h = lerp(f.height.0, f.height.1, c) * size;
        let mut trunk = f.trunk * lerp(1.05, 0.85, c) * size;
        let mut width = lerp(f.width.0, f.width.1, c) * size;
        let (mut clump, mut limbs, mut outline) = (f.clump, f.limbs, f.outline);
        match age {
            Age::Young => {
                // A young tree is a narrow cone (#500).
                let small = h < 13.0;
                h *= if small { 0.45 } else { 0.3 };
                trunk = (trunk * if small { 0.25 } else { 0.18 }).max(0.09);
                width *= 0.34;
                // Narrow, but for a bush, a fan of fronds and a bottle trunk (#502).
                if !matches!(f.plan, Plan::Palm | Plan::Umbrella) && f.foot != Foot::Bottle {
                    width = width.min(lerp(0.58, 0.44, c) * h);
                }
                clump = (clump.0 * 0.65, clump.1 * 0.65);
                let most = if limbs > MANY_LIMBS { 30 } else { 14 };
                limbs = (limbs * 3 / 2).clamp(4, most);
                outline = [1.0, 0.86, 0.66, 0.42, 0.1];
            }
            Age::Grown => {}
            // A baobab ages on a scale: it keeps its height and thickens, a little at a time,
            // so most old ones are between the grown one and the rare giant.
            Age::Old if f.foot == Foot::Bottle => {
                h *= lerp(1.0, ANCIENT_HEIGHT, elder);
                trunk *= lerp(1.0, ANCIENT_TRUNK, elder);
                width *= lerp(1.0, ANCIENT_WIDTH, elder);
                outline = std::array::from_fn(|i| lerp(outline[i], ANCIENT_OUTLINE[i], elder));
            }
            Age::Old => {
                h *= 1.03;
                trunk *= 1.6;
                width *= 1.11;
                // A broad, flat, uneven top.
                outline[3] = (outline[3] * 1.15).min(1.0);
                outline[4] = (outline[4] + 0.28).min(0.75);
            }
        }
        if spire {
            h = (h * SPIRE_TALL).min(SPIRE_MOST);
        }
        // Stunted, it loses half as much of its width as of its height.
        let girth = 0.5 * (1.0 + stunt);
        h *= stunt;
        Grown {
            age,
            crowd: c,
            height: h,
            radius: 0.5 * width * girth,
            foot: h * (1.0 - f.share_at(age, c, elder)),
            // A trunk's round foot reaches its radius below [`EMBED`]; past [`DOWN_REACH`] it is
            // held there, but for the baobab, which makes its own foot (`feet`).
            trunk_r: girth
                * match f.foot {
                    Foot::Bottle => 0.5 * trunk,
                    _ if f.kind.layer() == Layer::Giants => (0.5 * trunk).min(GIANT_TRUNK_RADIUS),
                    _ => (0.5 * trunk).min(f.kind.layer().reach().down / M - EMBED - 0.01),
                },
            clump,
            limbs,
            outline,
            under: false,
            elder: if age == Age::Old && f.foot == Foot::Bottle {
                elder
            } else {
                0.0
            },
        }
    }

    /// A young tree of the middle storey (#435), `t` from the lowest of them (0) to the tallest
    /// (1): a young tree with a sapling's trunk, a full, rounded crown of many small clumps and,
    /// for a conifer, needles nearly to the ground. It is not the narrow cone of a young tree of
    /// the forest (#500), which is a few large clumps at this height.
    fn under(f: &Form, t: f64) -> Grown {
        let h = lerp(UNDER_HEIGHT.0, UNDER_HEIGHT.1, t);
        let needles = f.plan == Plan::Whorled;
        let (width, share, outline) = if needles {
            (0.55 * h, 0.82, [1.0, 0.86, 0.66, 0.42, 0.1])
        } else if f.limbs > MANY_LIMBS {
            // A column (the poplar, the cypress) is narrow young too, and leafy to near its foot.
            let grown = f.width.1 / f.height.1;
            (
                h * (3.0 * grown).max(0.12),
                0.85,
                [0.6, 0.92, 1.0, 0.82, 0.4],
            )
        } else {
            (0.68 * h, 0.68, [0.6, 0.92, 1.0, 0.82, 0.4])
        };
        // Clumps that grow with the tree, smaller than a grown one's. An umbrella's few pads are
        // wider: with smaller ones it is a bare fork.
        let large = if f.plan == Plan::Umbrella {
            (0.14 * h).clamp(0.35, 0.7)
        } else {
            (0.075 * h).clamp(0.22, 0.34)
        };
        let size = large / f.clump.1;
        let clump = (f.clump.0 * size, f.clump.1 * size);
        Grown {
            age: Age::Young,
            crowd: 1.0,
            height: h,
            radius: 0.5 * width,
            foot: h * (1.0 - share),
            trunk_r: 0.5 * (0.03 * h).max(UNDER_TRUNK),
            clump,
            limbs: if needles { f.limbs } else { UNDER_LIMBS },
            outline,
            elder: 0.0,
            under: true,
        }
    }

    fn outline_at(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0) * 4.0;
        let i = (t as usize).min(3);
        lerp(self.outline[i], self.outline[i + 1], t - i as f64)
    }

    /// The crown's radius and the height of its foot towards the unit `heading`: by how crowded
    /// that side is, and by what the wind and the rock leave of it.
    fn side(&self, f: &Form, shaping: &Shaping, heading: [f64; 2]) -> (f64, f64) {
        let c = towards(&shaping.crowd, heading);
        let wide = lerp(f.width.0, f.width.1, c) / lerp(f.width.0, f.width.1, self.crowd);
        let deeper =
            f.share_at(self.age, c, self.elder) - f.share_at(self.age, self.crowd, self.elder);
        (
            self.radius * wide * towards(&shaping.reach, heading),
            (self.foot - deeper * self.height).clamp(0.0, 0.95 * self.height),
        )
    }
}

impl Builder<'_> {
    /// Grows a tree of the species `f` with the `shaping` its place gives it, standing as `stand`
    /// says, with leaves of `leaf`.
    pub(super) fn species(&mut self, f: &Form, shaping: &Shaping, stand: Stand, leaf: Material) {
        let reach = f.kind.layer().reach();
        (self.side_cap, self.up_cap) = (reach.side / M, reach.up / M);
        let g = grown_of(f, self.dice, shaping, stand);
        let crowd = shaping.mean_crowd();
        let mut widest = shaping.reach.iter().fold(0.0, |a: f64, &b| a.max(b));
        // A swept tree's long lee side is held in branch by branch ([`Bend::room`]).
        if shaping.blown != [0.0; 2] {
            widest = widest.min(1.0);
        }
        self.blown = shaping.blown;
        self.bend = Bend {
            side: self.side_cap,
            out_rise: (0.35 * g.height).max(0.5),
            turn: (0.4 * g.height).max(0.5),
            ..shaping.bend
        }
        .within(g.height, g.radius * widest)
        .swept(g.height);
        self.old = g.age == Age::Old;
        self.gilt = f.kind == Kind::Larch;
        self.seed_crown();
        self.wood.reserve(f.budget / 3);
        self.leaf.reserve(f.budget * 2 / 3);
        self.clusters.reserve(f.budget / 3);
        match f.plan {
            Plan::Leafy => self.leafy_species(f, &g, shaping, leaf),
            Plan::Whorled => self.whorled_species(f, &g, shaping, leaf),
            Plan::Umbrella => self.umbrella_species(&Self::crown_shape(f, &g), &g, leaf),
            Plan::Palm => self.palm_species(f, &g, shaping, leaf),
        }
        // A young tree, a mat at the tree line and a column as narrow as a grown cypress can be
        // smaller than a Voxel of level 5, which its clusters then miss. A young palm has the
        // pads of its own tuft.
        let narrow = 2.0 * g.radius < f64::from(1u32 << 5) / M;
        if (g.age == Age::Young || shaping.bend.squash < 1.0 || narrow) && f.plan != Plan::Palm {
            // It claims the one at its crown's middle, as a mass does from level 6.
            let mid = 0.5 * (g.foot + g.height);
            // A mat is low and dense: a smaller one, so that it grows by little there.
            let wide = if shaping.bend.squash < 1.0 {
                0.5 * g.radius
            } else {
                g.radius
            };
            let r = [wide, wide, 0.5 * (g.height - g.foot)];
            self.blob_band([0.0, 0.0, mid], r, leaf, Some((CENTER_CLAIM | 5, 5)));
        }
        // What it stands on: a young tree has an even flare whatever its kind's foot.
        match f.foot {
            _ if f.plan == Plan::Palm => {}
            // A mangrove stands on its roots from a sapling on.
            Foot::Stilts => self.stilts(&g),
            _ if g.age == Age::Young => self.roots(&g, crowd),
            Foot::Flare => self.roots(&g, crowd),
            Foot::Buttress => {
                let size = if f.kind == Kind::JungleGiant {
                    Buttress::Emergent
                } else if f.kind == Kind::Redwood {
                    Buttress::Redwood
                } else if g.height < 24.0 {
                    Buttress::Small
                } else if g.height < 32.0 {
                    Buttress::Tree
                } else {
                    Buttress::Giant
                };
                self.buttresses(size, g.trunk_r);
            }
            Foot::Knees => self.knees(&g),
            Foot::Bottle => {}
        }
        self.shade_crown();
        if f.bark != BARK {
            let foot = (PINE_FOOT * g.height * M) as f32;
            for p in self.wood.iter_mut().filter(|p| p.material == BARK) {
                let low = f.bark == PINE_BARK
                    && matches!(p.shape, Shape::Limb { a, ab, .. } if a[2] + ab[2] <= foot);
                p.material = if low { bark::PINE_FOOT_BARK } else { f.bark };
            }
        }
    }

    /// A leaning trunk to `top` metres up, and its path.
    pub(super) fn species_trunk(&mut self, g: &Grown, top: f64) -> ([[f64; 3]; 5], [f64; 2]) {
        let lean = [
            self.rnd_between((-0.02, 0.02)) * g.height,
            self.rnd_between((-0.02, 0.02)) * g.height,
        ];
        let path = self.trunk_path(g.height, (top, lean), 4);
        let first = self.wood.len();
        self.trunk_capsules(&path, g.trunk_r, g.height);
        self.wood[first..].iter_mut().for_each(|p| p.trunk = true);
        self.trunk_line = path;
        (path, lean)
    }

    /// The crown's shape of a species whose limbs end in leaf clusters.
    fn crown_shape(f: &Form, g: &Grown) -> CrownShape {
        let fill = if g.age == Age::Young { 0.0 } else { f.fill };
        CrownShape {
            children: (2, 3),
            order_len: (0.45, 0.62),
            clump: g.clump,
            flat: f.flat,
            fill: (fill, fill),
            mass: f.mass,
            twigs: true,
        }
    }

    fn leafy_species(&mut self, f: &Form, g: &Grown, shaping: &Shaping, leaf: Material) {
        let young = g.age == Age::Young;
        let h = g.height;
        let shape = Self::crown_shape(f, g);
        let leader = if young { 0.85 } else { f.leader };
        let axis_top = (g.foot + (h - g.foot) * leader).clamp(0.12 * h, 0.93 * h);
        // A baobab has a trunk of its own, whose limbs leave from inside its neck (`feet`).
        let bottle = f.foot == Foot::Bottle && !young;
        let many = g.limbs > MANY_LIMBS;
        let (path, lean) = if bottle {
            (self.bottle_trunk(g), [0.0; 2])
        } else {
            self.species_trunk(g, if leader >= 0.8 { 0.93 * h } else { axis_top })
        };
        let top = path[4][2];
        let pr = trunk_radius(g.trunk_r, h, top);
        // A branch's end, so that its outer cluster stays inside the reach.
        let side_cap = self.side_cap - g.clump.1 * 1.8 - 0.8;
        let up_limit = h.min(self.up_cap - g.clump.1 * 1.8);
        let straight = self.rnd_between((0.8, 1.2));
        let tropism = || if f.droop { Tropism::Down } else { Tropism::Up };
        let r_clump = 0.5 * (g.clump.0 + g.clump.1);
        let n = g.limbs.max(3);
        let mut heading = self.crown_heading();
        for k in 0..n {
            self.golden_step(&mut heading);
            let t = ((k as f64 + self.rnd_between((0.15, 0.85))) / n as f64).clamp(0.0, 1.0);
            // An old crown is ragged: some limbs run long, some are gone short.
            // An under tree's limbs are uneven too, so that its crown is not a smooth egg.
            let jag = if g.age == Age::Old || g.under {
                self.rnd_between((0.68, 1.22))
            } else {
                self.rnd_between((0.85, 1.1))
            };
            let (radius, foot) = g.side(f, shaping, [heading[0], heading[1]]);
            let tz = foot + (h - foot - r_clump) * t + r_clump * 0.4;
            // A branch climbs as it grows, to where the wind has moved it further.
            let side_cap = side_cap.min(self.bend.room([heading[0], heading[1]], 0.5 * (tz + h)));
            let tr = (radius * g.outline_at((tz - foot) / (h - foot)) * jag - r_clump * 0.6)
                .clamp(0.2, side_cap);
            let out = lerp(f.angle[0].0, f.angle[1].0, t);
            let up = lerp(f.angle[0].1, f.angle[1].1, t);
            // Where the limb leaves the trunk: back down its own slope from its tip.
            let low = if bottle {
                0.55 * h
            } else {
                (0.75 * foot).max(0.08 * h)
            };
            let z0 = (tz - tr * up / out.max(0.2)).clamp(low.min(top), top);
            let mut start = point_at_height(&path, z0);
            if bottle {
                start[0] += heading[0] * g.trunk_r * 0.4;
                start[1] += heading[1] * g.trunk_r * 0.4;
            }
            let to = minus([heading[0] * tr, heading[1] * tr, tz], start);
            let along = unit3(to, [0.0, 0.0, 1.0]);
            let dir = unit3(
                add3(
                    scaled(along, 0.65),
                    [heading[0] * out * 0.35, heading[1] * out * 0.35, up * 0.35],
                    [0.0; 3],
                ),
                [0.0, 0.0, 1.0],
            );
            self.grow_branch(
                start,
                dir,
                length(to) * 0.9,
                // A baobab's limbs are thick for its trunk.
                (pr * if bottle {
                    // Thinner against the trunk as the trunk thickens.
                    lerp(0.7, 0.62, g.elder)
                } else if f.kind == Kind::JungleGiant {
                    // An emergent's limbs are thick (#528).
                    0.7
                } else if many {
                    0.3
                } else {
                    0.55
                })
                .max(TIP_RADIUS),
                if young || many { 1 } else { 2 },
                tropism(),
                straight,
                k as usize,
                (radius * jag).max(0.45).min(side_cap),
                up_limit - r_clump * 0.5,
                &shape,
            );
        }
        // At a forest's edge the open side has leaves to the ground.
        for (side, way) in [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]]
            .iter()
            .enumerate()
        {
            let behind = shaping.crowd[(side + 2) % 4];
            if young || shaping.crowd[side] > OPEN_SIDE || behind < CROWDED_SIDE {
                continue;
            }
            for (k, turn) in [-SKIRT_TURN, SKIRT_TURN].into_iter().enumerate() {
                let d = unit3(
                    [way[0] - way[1] * turn, way[1] + way[0] * turn, 0.0],
                    [1.0, 0.0, 0.0],
                );
                let (radius, foot) = g.side(f, shaping, [d[0], d[1]]);
                let room = self.bend.room([d[0], d[1]], 0.5 * (foot + h));
                let reach = (radius * self.rnd_between((0.65, 0.85))).min(side_cap.min(room));
                let start = point_at_height(&path, (foot + 1.5).min(top));
                let low = (0.3 * foot).clamp(0.9, 3.0);
                let end = [d[0] * reach, d[1] * reach, low];
                let mid = [
                    d[0] * reach * 0.65,
                    d[1] * reach * 0.65,
                    0.5 * (start[2] + low),
                ];
                // Thick enough that its wood still shows where a bough is thin ([`BOUGH_WIDTH`]).
                let r0 = (pr * 0.3).max(2.5 * TIP_RADIUS);
                self.bough(start, mid, (r0, 0.5 * r0));
                self.bough(mid, end, (0.5 * r0, TIP_RADIUS));
                let limb = n as usize + 3 + 2 * side + k;
                self.add_cluster(limb, mid, &shape);
                self.add_cluster(limb, end, &shape);
            }
        }
        // Old trees keep a few huge low limbs.
        if g.age == Age::Old && !many && !bottle {
            for k in 0..3 {
                self.golden_step(&mut heading);
                let z0 = (g.foot * 0.9).clamp((0.12 * h).min(top), top);
                let start = point_at_height(&path, z0);
                let dir = unit3([heading[0], heading[1], 0.18], [1.0, 0.0, 0.0]);
                self.grow_branch(
                    start,
                    dir,
                    g.radius * 0.75,
                    pr * 0.7,
                    1,
                    Tropism::Up,
                    1.4,
                    (n + k) as usize,
                    g.radius
                        .min(side_cap)
                        .min(self.bend.room([heading[0], heading[1]], 0.5 * (z0 + h))),
                    up_limit,
                    &shape,
                );
            }
        }
        if bottle {
            let axis = [[0.0, 0.0, -EMBED], [0.0, 0.0, top]];
            self.finish_leafy_crown(leaf, &shape, &axis);
            return;
        }
        // The leading shoot.
        let len = (h - top - r_clump * 0.7).max(0.3);
        let dir = unit3([lean[0] * 0.02, lean[1] * 0.02, 1.0], [0.0, 0.0, 1.0]);
        self.grow_branch(
            path[4],
            dir,
            len,
            (pr * 0.7).max(TIP_RADIUS),
            u8::from(len > 2.0),
            Tropism::Up,
            0.4,
            0,
            g.radius.clamp(1.0, side_cap),
            up_limit - r_clump * 0.5,
            &shape,
        );
        let axis = [[0.0, 0.0, -EMBED], [lean[0] * 0.5, lean[1] * 0.5, h]];
        self.finish_leafy_crown(leaf, &shape, &axis);
        if f.strands > 0.0 && !young {
            self.weeping(f.strands, leaf);
        }
    }

    fn whorled_species(&mut self, f: &Form, g: &Grown, shaping: &Shaping, leaf: Material) {
        let h = g.height;
        let young = g.age == Age::Young;
        let old = g.age == Age::Old;
        // An old pine has lost its leading shoot.
        let lost_top = old && matches!(f.kind, Kind::Pine | Kind::SwampCypress);
        let top = if lost_top { 0.95 * h } else { h - 0.3 };
        let (path, _) = self.species_trunk(g, top);
        let gap = f.gap * if young { 0.6 } else { 1.0 };
        let bare = if young { f.bare.min(0.15) } else { f.bare };
        let side_cap = self.side_cap - g.clump.1 * 2.0 - 0.8;
        // The height's share of the crown, in four tiers: a coarse level's masses.
        let tier = |z: f64| ((((z - g.foot) / (h - g.foot)) * 4.0) as usize).min(3);
        // The lowest branches are on the most open side.
        let lowest = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]]
            .map(|way| g.side(f, shaping, way).1)
            .into_iter()
            .fold(f64::INFINITY, f64::min);
        let mut z = lowest + 0.4;
        let mut heading = self.crown_heading();
        while z < top - 0.3 {
            let n = self.rnd_count((g.limbs.saturating_sub(1).max(3), g.limbs + 1));
            for _ in 0..n {
                self.golden_step(&mut heading);
                let zj = z + self.rnd_between((-0.4, 0.4)) * gap;
                let (radius, foot) = g.side(f, shaping, [heading[0], heading[1]]);
                if zj < foot || zj > top {
                    continue;
                }
                let t = (zj - foot) / (h - foot);
                let jag = if f.kind == Kind::Pine || old {
                    self.rnd_between((0.6, 1.2))
                } else {
                    self.rnd_between((0.85, 1.08))
                };
                let room = self.bend.room([heading[0], heading[1]], 0.5 * (zj + h));
                let reach = (radius * g.outline_at(t) * jag).clamp(0.25, side_cap.min(room));
                let out = lerp(f.angle[0].0, f.angle[1].0, t);
                let up = lerp(f.angle[0].1, f.angle[1].1, t);
                let slope = up / out.max(0.2);
                let start = point_at_height(&path, zj);
                let dir = heading;
                let at = |s: f64| {
                    let rise =
                        reach * (slope * s - f.sag.0 * 4.0 * s * (1.0 - s) + f.sag.1 * s * s * s);
                    [
                        start[0] + dir[0] * reach * s,
                        start[1] + dir[1] * reach * s,
                        (zj + rise).clamp(0.4, h),
                    ]
                };
                let r0 = (trunk_radius(g.trunk_r, h, zj) * 0.3).clamp(TIP_RADIUS, 0.45);
                let mid = at(0.55);
                let rm = lerp(r0, TIP_RADIUS, 0.55);
                self.bough(start, mid, (r0, rm));
                self.bough(mid, at(1.0), (rm, TIP_RADIUS));
                // Flat clusters along the outer branch, wide near its middle.
                let clump = self.rnd_between(g.clump).min(reach * 0.5 + 0.2);
                let keeps = thinned(self.blown, [dir[0], dir[1], 0.0]);
                let bare = bare + (1.0 - bare) * (1.0 - keeps);
                let along = reach * (1.0 - bare);
                let count = ((along / (clump * 1.5)) as u32).max(1);
                for i in 0..=count {
                    let s = bare + (1.0 - bare) * f64::from(i) / f64::from(count);
                    let c = at(s);
                    let size = clump * (1.2 - 0.55 * s) * self.rnd_between((0.85, 1.15));
                    let wide = size * 1.45;
                    // A spruce's sprays hang below its branches.
                    let hang = if f.kind == Kind::Spruce {
                        size * 0.3
                    } else {
                        0.0
                    };
                    self.clusters.push(ClusterSite {
                        limb: tier(c[2]),
                        c: [c[0], c[1], c[2] - hang],
                        r: [wide, wide, (size * f.flat).max(0.12)],
                        at: c,
                    });
                }
            }
            z += gap * self.rnd_between((0.85, 1.15));
        }
        // The tip, or the broad head of a tree that lost it.
        let tip = point_at_height(&path, top);
        let c = g.clump.1;
        if lost_top {
            let radius = g.radius * 0.4;
            for _ in 0..7 {
                let d = self.crown_heading();
                let r = radius * self.rnd_between((0.2, 1.0));
                let q = [
                    tip[0] + d[0] * r,
                    tip[1] + d[1] * r,
                    top + self.rnd_between((-0.8, 0.8)),
                ];
                self.bough(point_at_height(&path, top - 1.5), q, (0.12, TIP_RADIUS));
                self.clusters.push(ClusterSite {
                    limb: 3,
                    c: q,
                    r: [c, c, c * f.flat],
                    at: q,
                });
            }
        } else {
            for i in 0..3 {
                let s = 1.0 - 0.28 * f64::from(i);
                let size = c * (1.0 - 0.22 * f64::from(2 - i));
                self.clusters.push(ClusterSite {
                    limb: 3,
                    c: [tip[0], tip[1], top - f64::from(i) * c * 0.6 * s],
                    r: [size * 0.8, size * 0.8, size],
                    at: [tip[0], tip[1], top - f64::from(i) * c * 0.6 * s],
                });
            }
        }
        // The leader (an old pine's stump of one too) is leafy to its end, whatever the whorls
        // leave of it (#403).
        // No smaller than what the holes' cut-back leaves joined to the next one. A young tree of
        // the middle storey (#435) has a slim spike: a grown one's shoot would be a ball on it.
        let (shoot, slim) = if g.under {
            (c.max(0.3), 0.7)
        } else {
            (c.max(0.6), 1.0)
        };
        let mut lz = 0.86 * h;
        while lz < top {
            let p = point_at_height(&path, lz);
            self.clusters.push(ClusterSite {
                limb: 3,
                c: p,
                r: [slim * shoot, slim * shoot, shoot],
                at: p,
            });
            lz += shoot;
        }
        let clusters = std::mem::take(&mut self.clusters);
        for s in &clusters {
            self.blob_band(s.c, s.r, leaf, Some(CLUSTER_LEVELS));
        }
        self.coarse_crown(&clusters, leaf, f.flat, f.mass);
    }

    /// The foot of a trunk (#525): an even flare on a young tree; on the others toes of roots
    /// (wider and higher on an old one), or on some of those that grow in the open a small flare
    /// with long roots that snake out over the ground.
    fn roots(&mut self, g: &Grown, crowd: f64) {
        let r = g.trunk_r;
        if g.age == Age::Young {
            self.flare(
                [0.0, 0.0, -0.15],
                [0.0, 0.0, (r * 2.0).min(1.0)],
                (1.5, 0.8),
                r,
            );
        } else if crowd < OPEN_GROUND && self.rnd() < SNAKING_SHARE {
            self.flare(
                [0.0, 0.0, -0.15],
                [0.0, 0.0, (r * 1.4).min(1.2)],
                (1.25, 0.9),
                r,
            );
            let mut heading = self.crown_heading();
            for _ in 0..7 {
                self.golden_step(&mut heading);
                let long = (r * self.rnd_between((4.0, 6.0))).min(2.5);
                let bend = self.rnd_between((-0.18, 0.18)) * long;
                let at = |out: f64, side: f64, z: f64| {
                    [
                        heading[0] * out - heading[1] * side,
                        heading[1] * out + heading[0] * side,
                        z,
                    ]
                };
                let knee = at(long * 0.55, bend, 0.02);
                self.flare(at(r * 0.5, 0.0, r.min(0.4)), knee, (0.22, 0.13), r);
                self.flare(knee, at(long, 0.0, -0.35), (0.13, 0.05), r);
            }
        } else {
            let old = g.age == Age::Old;
            let (spread, tall) = if old { (1.9, 2.6) } else { (1.45, 1.6) };
            let mut heading = self.crown_heading();
            for _ in 0..5 {
                self.golden_step(&mut heading);
                let foot = r * spread * self.rnd_between((0.8, 1.2));
                self.flare(
                    [heading[0] * foot, heading[1] * foot, -0.15],
                    [0.0, 0.0, (r * tall).min(2.2)],
                    (0.28, 0.5),
                    r,
                );
            }
        }
    }

    /// A limb of the foot, `radii` shares of the trunk's radius `r`.
    fn flare(&mut self, a: [f64; 3], b: [f64; 3], radii: (f64, f64), r: f64) {
        let thinnest = ROOT_THINNEST / M;
        let (ra, rb) = ((r * radii.0).max(thinnest), (r * radii.1).max(thinnest));
        let first = self.wood.len();
        // A flare on the axis stays upright where the bend of its place (#526) moves its top by
        // less than it is wider than the trunk there: it wraps the trunk as before.
        let moved = distance(minus(self.bend.point(b), b));
        let upright = a[..2] == [0.0; 2] && b[..2] == [0.0; 2] && moved < FLARE_HOLDS * r;
        let bend = upright.then(|| std::mem::replace(&mut self.bend, UPRIGHT));
        self.limb(a, b, (ra, rb), BARK);
        if let Some(bend) = bend {
            self.bend = bend;
        }
        self.wood[first..].iter_mut().for_each(|p| p.trunk = true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_baobab_thickens_smoothly_from_the_grown_one_to_a_giant() {
        let f = FORMS
            .iter()
            .find(|f| f.kind == Kind::Baobab)
            .expect("the baobab");
        let of = |age, crowd, elder| Grown::of(f, age, crowd, 1.0, false, 1.0, elder);
        for crowd in [0.0, 1.0] {
            let grown = of(Age::Grown, crowd, 0.0);
            assert!((of(Age::Old, crowd, 0.0).trunk_r - grown.trunk_r).abs() < 1e-9);
            let mut last = grown.trunk_r;
            for step in 1..=10 {
                let g = of(Age::Old, crowd, f64::from(step) / 10.0);
                // Never a jump: each tenth of the way adds a tenth of the grown trunk.
                assert!((g.trunk_r - last - 0.1 * grown.trunk_r).abs() < 1e-9);
                assert!((0.9 * grown.height..=grown.height).contains(&g.height));
                last = g.trunk_r;
            }
            assert!((last - 2.0 * grown.trunk_r).abs() < 1e-9);
        }
    }
}
