//! PROTOTYPE (#502), not to be merged: the shape of each Plant kind of #498, for pictures.
//!
//! One table row per kind, and a few body plans on top of the open-crown grower of #403: leafy
//! (broadleaves, column poplar, willow, baobab, mangrove), whorled (the needle kinds), umbrella
//! and palm. Age is one of three, and one crowding value from 0 (open field) to 1 (forest) drives
//! the shape (#496, #499), taken by the side of the trunk for a tree at a forest edge.
//!
//! Plants are placed by hand on flat ground (up is +z); the Planet is not touched.

use super::*;

pub mod settings;
mod stand;

/// The age of a specimen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Age {
    Young,
    Grown,
    Old,
}

/// Where a specimen grew.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Crowd {
    /// The open field: no neighbour.
    Open,
    /// A forest edge: open towards +x, crowded towards -x.
    Edge,
    /// Inside a forest.
    Forest,
}

#[derive(Clone, Copy, PartialEq)]
enum Plan {
    Leafy,
    Whorled,
    Umbrella,
    Palm,
}

#[derive(Clone, Copy, PartialEq)]
enum Roots {
    Flare,
    Buttress,
    Stilts,
    Knees,
}

/// One kind's row. Sizes are metres of a grown tree; the pairs are (open field, forest).
pub struct Form {
    pub name: &'static str,
    plan: Plan,
    pub height: (f64, f64),
    pub trunk: f64,
    pub width: (f64, f64),
    /// The share of the height that the crown takes.
    pub share: (f64, f64),
    /// The crown's radius as a share of its widest, at 0, 1/4, 1/2, 3/4 and all of its depth.
    outline: [f64; 5],
    /// Leafy: the height, as a share of the crown's depth, to which the one trunk goes on.
    leader: f64,
    /// Primary limbs (leafy) or branches in a whorl (whorled).
    limbs: u64,
    /// Direction of the lowest and of the highest limbs: (out, up).
    angle: [(f64, f64); 2],
    /// Leaf clump radius, least and greatest.
    clump: (f64, f64),
    /// How squashed a clump is.
    flat: f64,
    /// Leafy: the chance that a gap seen from above is filled.
    fill: f64,
    /// Leafy: whether side shoots droop (true) rather than lift.
    droop: bool,
    /// Whorled: metres between whorls.
    gap: f64,
    /// Whorled: how far a branch sags and how far its tip turns up, as shares of its length.
    sag: (f64, f64),
    /// Whorled: the share of a branch from the trunk that has no leaves.
    bare: f64,
    /// Hanging curtains (willow): their greatest length in metres.
    whips: f64,
    roots: Roots,
}

const BASE: Form = Form {
    name: "",
    plan: Plan::Leafy,
    height: (18.0, 26.0),
    trunk: 0.7,
    width: (12.0, 7.0),
    share: (0.8, 0.42),
    outline: [0.75, 1.0, 0.95, 0.75, 0.3],
    leader: 0.3,
    limbs: 8,
    angle: [(0.97, 0.25), (0.6, 0.8)],
    clump: (0.6, 1.0),
    flat: 0.85,
    fill: 0.3,
    droop: false,
    gap: 1.0,
    sag: (0.0, 0.0),
    bare: 0.25,
    whips: 0.0,
    roots: Roots::Flare,
};

const NEEDLE: Form = Form {
    plan: Plan::Whorled,
    outline: [1.0, 0.82, 0.6, 0.36, 0.08],
    limbs: 5,
    angle: [(0.98, -0.2), (0.75, 0.65)],
    clump: (0.4, 0.55),
    flat: 0.5,
    ..BASE
};

pub const KINDS: usize = 21;

/// The kinds of #498: the 16 core ones first, then fir, beech, column cypress, the small jungle
/// tree and mangrove. Keep [`COLOURS_LEAF`] and [`COLOURS_BARK`] in the same order.
pub static FORMS: [Form; KINDS] = [
    Form {
        name: "oak",
        height: (18.0, 27.0),
        trunk: 0.95,
        width: (17.0, 8.5),
        share: (0.82, 0.42),
        outline: [0.82, 1.0, 0.98, 0.8, 0.38],
        leader: 0.18,
        limbs: 9,
        angle: [(0.99, 0.12), (0.62, 0.78)],
        clump: (0.85, 1.3),
        flat: 0.8,
        fill: 0.32,
        ..BASE
    },
    Form {
        name: "maple",
        height: (18.0, 28.0),
        trunk: 0.8,
        width: (15.0, 8.0),
        share: (0.82, 0.45),
        outline: [0.7, 0.98, 1.0, 0.82, 0.42],
        leader: 0.3,
        limbs: 11,
        angle: [(0.94, 0.34), (0.64, 0.77)],
        clump: (0.7, 0.95),
        flat: 0.9,
        fill: 0.55,
        ..BASE
    },
    Form {
        name: "birch",
        height: (14.0, 21.0),
        trunk: 0.32,
        width: (6.5, 4.0),
        share: (0.75, 0.4),
        outline: [0.55, 0.95, 0.92, 0.65, 0.2],
        leader: 0.92,
        limbs: 11,
        angle: [(0.82, 0.57), (0.5, 0.87)],
        clump: (0.35, 0.55),
        flat: 0.9,
        fill: 0.05,
        droop: true,
        ..BASE
    },
    Form {
        name: "willow",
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
        fill: 0.3,
        droop: true,
        whips: 6.0,
        ..BASE
    },
    Form {
        name: "poplar",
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
        ..BASE
    },
    Form {
        name: "cherry",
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
        ..BASE
    },
    Form {
        name: "pine",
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
        name: "spruce",
        height: (24.0, 31.0),
        trunk: 0.7,
        width: (8.0, 5.0),
        share: (0.96, 0.58),
        limbs: 6,
        angle: [(0.93, -0.36), (0.8, 0.6)],
        clump: (0.42, 0.6),
        flat: 0.5,
        gap: 0.85,
        sag: (0.1, 0.12),
        bare: 0.15,
        ..NEEDLE
    },
    Form {
        name: "larch",
        height: (19.0, 28.0),
        trunk: 0.52,
        width: (8.5, 5.0),
        share: (0.85, 0.42),
        outline: [1.0, 0.85, 0.66, 0.42, 0.1],
        limbs: 4,
        angle: [(1.0, -0.08), (0.8, 0.6)],
        clump: (0.28, 0.42),
        flat: 0.65,
        gap: 0.95,
        sag: (0.1, 0.1),
        bare: 0.2,
        ..NEEDLE
    },
    Form {
        name: "swamp cypress",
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
        roots: Roots::Knees,
        ..NEEDLE
    },
    Form {
        name: "redwood",
        height: (62.0, 80.0),
        trunk: 5.5,
        width: (24.0, 17.0),
        share: (0.65, 0.42),
        outline: [0.8, 1.0, 0.85, 0.62, 0.25],
        limbs: 5,
        angle: [(0.99, -0.15), (0.78, 0.62)],
        clump: (1.2, 1.7),
        flat: 0.55,
        gap: 2.1,
        sag: (0.13, 0.13),
        bare: 0.3,
        ..NEEDLE
    },
    Form {
        name: "umbrella acacia",
        plan: Plan::Umbrella,
        height: (9.0, 11.0),
        trunk: 0.45,
        width: (13.0, 9.0),
        share: (0.3, 0.25),
        clump: (0.65, 1.0),
        flat: 0.55,
        fill: 0.55,
        ..BASE
    },
    Form {
        name: "baobab",
        height: (16.0, 19.0),
        trunk: 5.5,
        width: (17.0, 13.0),
        share: (0.32, 0.3),
        outline: [0.75, 1.0, 0.95, 0.8, 0.45],
        leader: 0.0,
        limbs: 8,
        angle: [(0.92, 0.4), (0.45, 0.89)],
        clump: (0.45, 0.8),
        flat: 0.7,
        fill: 0.1,
        ..BASE
    },
    Form {
        name: "jungle tree",
        height: (24.0, 31.0),
        trunk: 0.9,
        width: (17.0, 13.0),
        share: (0.5, 0.33),
        outline: [0.6, 0.95, 1.0, 0.85, 0.45],
        leader: 0.2,
        limbs: 8,
        angle: [(0.87, 0.5), (0.5, 0.87)],
        clump: (0.9, 1.4),
        flat: 0.65,
        fill: 0.45,
        roots: Roots::Buttress,
        ..BASE
    },
    Form {
        name: "jungle giant",
        height: (50.0, 58.0),
        trunk: 2.4,
        width: (32.0, 24.0),
        share: (0.4, 0.3),
        outline: [0.62, 0.95, 1.0, 0.8, 0.36],
        leader: 0.3,
        limbs: 9,
        angle: [(0.93, 0.36), (0.55, 0.84)],
        clump: (1.6, 2.4),
        flat: 0.55,
        fill: 0.4,
        roots: Roots::Buttress,
        ..BASE
    },
    Form {
        name: "palm",
        plan: Plan::Palm,
        height: (16.0, 19.0),
        trunk: 0.42,
        width: (9.0, 7.0),
        share: (0.2, 0.18),
        ..BASE
    },
    Form {
        name: "fir",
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
        ..NEEDLE
    },
    Form {
        name: "beech",
        height: (20.0, 29.0),
        trunk: 0.72,
        width: (14.0, 7.5),
        share: (0.85, 0.5),
        outline: [0.78, 1.0, 0.97, 0.78, 0.4],
        leader: 0.45,
        limbs: 13,
        angle: [(0.92, 0.39), (0.6, 0.8)],
        clump: (0.65, 1.0),
        flat: 0.5,
        fill: 0.4,
        droop: true,
        ..BASE
    },
    Form {
        name: "column cypress",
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
        ..BASE
    },
    Form {
        name: "small jungle tree",
        height: (9.0, 11.0),
        trunk: 0.2,
        width: (6.0, 4.0),
        share: (0.55, 0.42),
        outline: [0.65, 1.0, 0.95, 0.7, 0.3],
        leader: 0.6,
        limbs: 6,
        angle: [(0.9, 0.44), (0.55, 0.84)],
        clump: (0.5, 0.8),
        flat: 0.6,
        fill: 0.35,
        ..BASE
    },
    Form {
        name: "mangrove",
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
        roots: Roots::Stilts,
        ..BASE
    },
];

/// The first id of the prototype's bark Materials and of its leaf Materials.
pub const BARK_IDS: u8 = 100;
pub const LEAF_IDS: u8 = 130;

/// Linear albedos by eye, keeping #496's ratios between kinds on the game's leaf brightness.
pub static COLOURS_LEAF: [[f32; 3]; KINDS] = [
    [0.075, 0.175, 0.045], // oak
    [0.082, 0.190, 0.035], // maple
    [0.150, 0.290, 0.070], // birch
    [0.165, 0.270, 0.085], // willow
    [0.095, 0.205, 0.060], // poplar
    [0.720, 0.430, 0.480], // cherry, in blossom
    [0.070, 0.140, 0.065], // pine
    [0.028, 0.085, 0.042], // spruce
    [0.170, 0.265, 0.060], // larch
    [0.120, 0.230, 0.090], // swamp cypress
    [0.035, 0.095, 0.055], // redwood
    [0.190, 0.226, 0.063], // umbrella acacia
    [0.160, 0.200, 0.055], // baobab
    [0.035, 0.150, 0.028], // jungle tree
    [0.050, 0.170, 0.040], // jungle giant
    [0.100, 0.230, 0.050], // palm
    [0.075, 0.150, 0.135], // fir
    [0.110, 0.230, 0.045], // beech
    [0.030, 0.090, 0.055], // column cypress
    [0.060, 0.205, 0.038], // small jungle tree
    [0.038, 0.130, 0.045], // mangrove
];

pub static COLOURS_BARK: [[f32; 3]; KINDS] = [
    [0.160, 0.115, 0.075], // oak
    [0.135, 0.100, 0.070], // maple
    [0.620, 0.600, 0.540], // birch (the picture tool adds the black dashes)
    [0.150, 0.115, 0.075], // willow
    [0.115, 0.105, 0.080], // poplar
    [0.140, 0.060, 0.045], // cherry
    [0.300, 0.140, 0.060], // pine (upper bark; the foot is darker)
    [0.130, 0.095, 0.065], // spruce
    [0.160, 0.090, 0.055], // larch
    [0.170, 0.110, 0.070], // swamp cypress
    [0.230, 0.090, 0.045], // redwood
    [0.110, 0.085, 0.065], // umbrella acacia
    [0.270, 0.200, 0.160], // baobab
    [0.210, 0.170, 0.120], // jungle tree
    [0.230, 0.180, 0.130], // jungle giant
    [0.230, 0.180, 0.120], // palm
    [0.220, 0.200, 0.165], // fir
    [0.300, 0.275, 0.230], // beech
    [0.125, 0.085, 0.060], // column cypress
    [0.170, 0.135, 0.095], // small jungle tree
    [0.170, 0.110, 0.085], // mangrove
];

/// What one specimen was grown as, in metres.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub height: f64,
    pub width: f64,
    pub trunk: f64,
    /// The height of the crown's foot (on the open side).
    pub crown_from: f64,
}

/// A grown Plant of the prototype, or of the game's own four tree kinds.
pub struct Specimen {
    tree: Tree,
    pub sizes: Sizes,
}

/// What the age and the crowding make of a kind.
struct Grown {
    height: f64,
    /// Crown radius and crown foot for the open and the crowded side; a direction takes a mix.
    open: (f64, f64),
    crowded: (f64, f64),
    edge: bool,
    trunk_r: f64,
    age: Age,
    clump: (f64, f64),
    limbs: u64,
    outline: [f64; 5],
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

impl Grown {
    fn of(f: &Form, age: Age, crowd: Crowd) -> Grown {
        let c = match crowd {
            Crowd::Open => 0.0,
            Crowd::Edge => 0.5,
            Crowd::Forest => 1.0,
        };
        let (mut h, mut trunk) = (
            lerp(f.height.0, f.height.1, c),
            f.trunk * lerp(1.05, 0.85, c),
        );
        let (mut wo, mut wc) = (f.width.0, f.width.1);
        let (mut so, mut sc) = (f.share.0, f.share.1);
        if crowd == Crowd::Edge {
            let w = lerp(f.width.0, f.width.1, 0.5);
            (wo, wc) = (w * 1.25, w * 0.8);
            sc = lerp(so, sc, 0.7);
        } else if crowd == Crowd::Open {
            (wc, sc) = (wo, so);
        } else {
            (wo, so) = (wc, sc);
        }
        let mut clump = f.clump;
        let mut limbs = f.limbs;
        let mut outline = f.outline;
        match age {
            Age::Young => {
                let small = h < 13.0;
                h *= if small { 0.45 } else { 0.3 };
                trunk = (trunk * if small { 0.25 } else { 0.18 }).max(0.09);
                wo *= 0.34;
                wc *= 0.34;
                (so, sc) = (0.88, if crowd == Crowd::Forest { 0.62 } else { 0.8 });
                clump = (clump.0 * 0.65, clump.1 * 0.65);
                limbs = (limbs * 3 / 2).clamp(4, 30);
                outline = [1.0, 0.86, 0.66, 0.42, 0.1];
            }
            Age::Grown => {}
            Age::Old => {
                h *= 1.03;
                trunk *= 1.6;
                wo *= 1.12;
                wc *= 1.1;
                so *= 0.94;
                sc *= 0.92;
                // A broad, flat, uneven top.
                outline[3] = (outline[3] * 1.15).min(1.0);
                outline[4] = (outline[4] + 0.28).min(0.75);
            }
        }
        // Young is a narrow cone (#500), except where the body plan is a bush or a fan of fronds.
        if age == Age::Young && f.plan != Plan::Palm && f.plan != Plan::Umbrella && f.trunk <= 3.0 {
            (wo, wc) = (wo.min(0.58 * h), wc.min(0.44 * h));
        }
        Grown {
            height: h,
            open: (0.5 * wo, h * (1.0 - so)),
            crowded: (0.5 * wc, h * (1.0 - sc)),
            edge: crowd == Crowd::Edge,
            trunk_r: 0.5 * trunk,
            age,
            clump,
            limbs,
            outline,
        }
    }

    /// The crown radius and the crown foot towards the unit direction `dir`.
    fn towards(&self, dir: [f64; 2]) -> (f64, f64) {
        if !self.edge {
            return self.open;
        }
        let c = 0.5 - 0.5 * dir[0];
        (
            lerp(self.open.0, self.crowded.0, c),
            lerp(self.open.1, self.crowded.1, c),
        )
    }

    fn outline_at(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0) * 4.0;
        let i = (t as usize).min(3);
        lerp(self.outline[i], self.outline[i + 1], t - i as f64)
    }
}

impl Specimen {
    /// Grow kind `kind` of [`FORMS`] at `anchor` (Voxels, on flat ground).
    pub fn grow(kind: usize, age: Age, crowd: Crowd, seed: u64, anchor: [f64; 3]) -> Specimen {
        Specimen::grow_sized(kind, age, crowd, seed, anchor, 1.0)
    }

    /// [`Specimen::grow`] with the height scaled by `size`, so that a stand is not all one height.
    pub fn grow_sized(
        kind: usize,
        age: Age,
        crowd: Crowd,
        seed: u64,
        anchor: [f64; 3],
        size: f64,
    ) -> Specimen {
        let f = &Form {
            height: (FORMS[kind].height.0 * size, FORMS[kind].height.1 * size),
            ..FORMS[kind]
        };
        let g = Grown::of(f, age, crowd);
        let frame = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
        let mut dice = Dice {
            seed: crate::hash(seed, [kind as i32, 0, 0]),
            cube: [kind as i32, age as i32, crowd as i32],
            drawn: 0,
        };
        let tree_seed = crate::hash(dice.seed, dice.cube);
        let mut b = Builder::new(frame, &mut dice);
        b.seed_crown();
        // A palm's "young" is a short palm, and an umbrella acacia's a small leafy bush.
        match f.plan {
            Plan::Leafy => b.proto_leafy(f, &g),
            Plan::Whorled => b.proto_whorled(f, &g),
            Plan::Umbrella if g.age == Age::Young => b.proto_leafy(f, &g),
            Plan::Umbrella => b.proto_umbrella(f, &g),
            Plan::Palm => b.proto_palm(f, &g),
        }
        b.proto_roots(f, &g);
        let Builder {
            wood,
            leaf,
            extents,
            ..
        } = b;
        let mut prims = wood;
        prims.extend(leaf);
        for p in &mut prims {
            if p.material == BARK {
                p.material = Material(u16::from(BARK_IDS) + kind as u16);
            } else {
                p.material = Material(u16::from(LEAF_IDS) + kind as u16);
            }
        }
        let tree = Tree {
            anchor,
            frame,
            kind: if f.plan == Plan::Whorled {
                Kind::Conifer
            } else {
                Kind::Broadleaf
            },
            snowy: false,
            shell: 3.0,
            seed: tree_seed,
            prims,
            bound: extents.bound,
            height: extents.high,
            width: extents.side,
        };
        Specimen {
            sizes: Sizes {
                height: extents.high / M,
                width: 2.0 * extents.side / M,
                trunk: 2.0 * g.trunk_r,
                crown_from: g.open.1,
            },
            tree,
        }
    }

    /// One of the game's own four tree kinds (0 broadleaf, 1 conifer, 2 jungle, 3 savanna), for
    /// the cost record.
    pub fn today(kind: usize, seed: u64, anchor: [f64; 3]) -> Specimen {
        let k = [Kind::Broadleaf, Kind::Conifer, Kind::Jungle, Kind::Savanna][kind];
        let mut dice = Dice {
            seed,
            cube: [kind as i32, 7, 11],
            drawn: 0,
        };
        let tree = Tree::new(
            anchor,
            [0.0, 0.0, 1.0],
            k,
            false,
            None,
            &mut dice,
            Extra::Nothing,
        );
        Specimen {
            sizes: Sizes {
                height: tree.height / M,
                width: 2.0 * tree.width / M,
                trunk: 0.0,
                crown_from: 0.0,
            },
            tree,
        }
    }

    /// The box, in Voxels of level 0, that holds the Plant.
    pub fn reach(&self) -> ([f64; 3], [f64; 3]) {
        let t = &self.tree;
        let (a, w) = (t.anchor, t.width + 4.0);
        (
            [a[0] - w, a[1] - w, a[2] - DOWN_REACH],
            [a[0] + w, a[1] + w, a[2] + t.height + 4.0],
        )
    }
}

/// Bricks along a chunk, which is culled against the shapes once for all its bricks.
const CHUNK: i32 = 6;

/// The non-empty bricks of `trees` in the box of bricks from `low` to `high` (brick coordinates
/// of `level`), as (brick, its 512 Materials, x fastest then y then z). Wood wins over leaves.
pub fn bake(
    trees: &[Specimen],
    level: u8,
    low: [i32; 3],
    high: [i32; 3],
    threads: usize,
) -> Vec<([i32; 3], Box<[u8; 512]>)> {
    let size = f64::from(1u32 << level);
    let mut chunks = Vec::new();
    for z in (low[2]..=high[2]).step_by(CHUNK as usize) {
        for y in (low[1]..=high[1]).step_by(CHUNK as usize) {
            for x in (low[0]..=high[0]).step_by(CHUNK as usize) {
                chunks.push([x, y, z]);
            }
        }
    }
    let of_chunk = |first: [i32; 3]| {
        let brick = 8.0 * size;
        let lo: [f64; 3] = std::array::from_fn(|a| f64::from(first[a]) * brick);
        let hi: [f64; 3] = std::array::from_fn(|a| lo[a] + f64::from(CHUNK) * brick);
        let near: Vec<(&Tree, Vec<usize>)> = trees
            .iter()
            .filter(|s| {
                let (a, b) = s.reach();
                (0..3).all(|k| a[k] < hi[k] + size && b[k] > lo[k] - size)
            })
            .filter_map(|s| {
                let mut live = Vec::new();
                s.tree.shapes_in(lo, hi, size, &mut live);
                (!live.is_empty()).then_some((&s.tree, live))
            })
            .collect();
        let mut out = Vec::new();
        if near.is_empty() {
            return out;
        }
        let mut here: Vec<(&Tree, Vec<usize>)> = Vec::new();
        for k in 0..CHUNK * CHUNK * CHUNK {
            let b = [
                first[0] + k % CHUNK,
                first[1] + k / CHUNK % CHUNK,
                first[2] + k / (CHUNK * CHUNK),
            ];
            if (0..3).any(|a| b[a] > high[a]) {
                continue;
            }
            let lo: [f64; 3] = std::array::from_fn(|a| f64::from(b[a]) * brick);
            let hi: [f64; 3] = std::array::from_fn(|a| lo[a] + brick);
            here.clear();
            for (tree, live) in &near {
                let kept: Vec<usize> = live
                    .iter()
                    .copied()
                    .filter(|&i| {
                        let (c, r) = tree.prims[i].sphere();
                        let c = tree.world_of_local(c);
                        let d = distance(std::array::from_fn(|a| c[a].clamp(lo[a], hi[a]) - c[a]));
                        d <= r + 3.0 * size
                    })
                    .collect();
                if !kept.is_empty() {
                    here.push((tree, kept));
                }
            }
            if here.is_empty() {
                continue;
            }
            let mut cells = Box::new([0u8; 512]);
            let mut any = false;
            for (i, cell) in cells.iter_mut().enumerate() {
                let p = [
                    lo[0] + ((i % 8) as f64 + 0.5) * size,
                    lo[1] + ((i / 8 % 8) as f64 + 0.5) * size,
                    lo[2] + ((i / 64) as f64 + 0.5) * size,
                ];
                for (tree, live) in &here {
                    if let Some((material, leaf)) = tree.parts_of(live.iter().copied(), p, size) {
                        *cell = material.0 as u8;
                        any = true;
                        if !leaf {
                            break;
                        }
                    }
                }
            }
            if any {
                out.push((b, cells));
            }
        }
        out
    };
    machine::par_map(&chunks, 1, threads, |&c| of_chunk(c))
        .into_iter()
        .flatten()
        .collect()
}

impl Builder<'_> {
    fn proto_shape(f: &Form, g: &Grown) -> CrownShape {
        CrownShape {
            limbs: (g.limbs, g.limbs),
            laterals: (0, 0),
            children: (2, 3),
            fork_from: (0.3, 0.4),
            fork_to: (0.8, 0.9),
            limb_len: (0.2, 0.3),
            order_len: (0.45, 0.62),
            clump: g.clump,
            flat: f.flat,
            fill: (f.fill, f.fill),
        }
    }

    /// The trunk from the ground to `top`, leaning by `lean` there.
    fn proto_trunk(&mut self, g: &Grown, top: f64, lean: [f64; 2]) -> [[f64; 3]; 5] {
        let path = self.trunk_path(g.height, (top, lean), 4);
        self.trunk_capsules(&path, g.trunk_r, g.height);
        path
    }

    /// A lean towards the light for a tree at an edge, and a little at random.
    fn proto_lean(&mut self, g: &Grown) -> [f64; 2] {
        let light = if g.edge { 0.06 * g.height } else { 0.0 };
        [
            light + self.rnd_between((-0.02, 0.02)) * g.height,
            self.rnd_between((-0.02, 0.02)) * g.height,
        ]
    }

    fn proto_leafy(&mut self, f: &Form, g: &Grown) {
        let shape = Self::proto_shape(f, g);
        let h = g.height;
        let zb = 0.5 * (g.open.1 + g.crowded.1);
        let young = g.age == Age::Young;
        let leader = if young && f.plan != Plan::Palm {
            0.85
        } else {
            f.leader
        };
        let axis_top = (zb + (h - zb) * leader).clamp(0.12 * h, 0.93 * h);
        let lean = self.proto_lean(g);
        let baobab = f.trunk > 3.0 && f.plan == Plan::Leafy && f.roots == Roots::Flare;
        // A baobab is a bottle: it keeps its girth to the top of the trunk.
        let (path, pr) = if baobab && !young {
            let top = 0.66 * h;
            let r = g.trunk_r;
            let rings = [
                (-0.3, r * 1.0),
                (0.18 * top, r * 1.08),
                (0.55 * top, r * 0.98),
                (0.82 * top, r * 0.72),
                (top, r * 0.45),
            ];
            let mut points = [[0.0; 3]; 5];
            for (i, &(z, _)) in rings.iter().enumerate() {
                points[i] = [0.0, 0.0, z];
            }
            for w in rings.windows(2) {
                self.limb(
                    [0.0, 0.0, w[0].0],
                    [0.0, 0.0, w[1].0],
                    (w[0].1, w[1].1),
                    BARK,
                );
            }
            (points, r * 0.4)
        } else {
            let top = if leader >= 0.8 { 0.93 * h } else { axis_top };
            let path = self.proto_trunk(g, top, lean);
            (path, trunk_radius(g.trunk_r, h, top))
        };
        let axis_top = path[4][2];
        let straight = self.rnd_between((0.8, 1.2));
        let tropism = || if f.droop { Tropism::Down } else { Tropism::Up };
        let n = g.limbs.max(3);
        let mut heading = self.crown_heading();
        let r_clump = 0.5 * (g.clump.0 + g.clump.1);
        for k in 0..n {
            self.golden_step(&mut heading);
            let t = ((k as f64 + self.rnd_between((0.15, 0.85))) / n as f64).clamp(0.0, 1.0);
            let (radius, foot) = g.towards(heading);
            // Old crowns are ragged: some limbs run long, some are gone short.
            let jag = if g.age == Age::Old {
                self.rnd_between((0.68, 1.22))
            } else {
                self.rnd_between((0.85, 1.1))
            };
            let tz = foot + (h - foot - r_clump) * t + r_clump * 0.4;
            let tr =
                (radius * g.outline_at((tz - foot) / (h - foot)) * jag - r_clump * 0.6).max(0.2);
            let out = lerp(f.angle[0].0, f.angle[1].0, t);
            let up = lerp(f.angle[0].1, f.angle[1].1, t);
            // Where on the trunk the limb leaves it: back down its own slope from its tip.
            let low = if baobab && !young {
                0.55 * h
            } else {
                (0.75 * foot).max(0.08 * h)
            };
            let z0 = (tz - tr * up / out.max(0.2)).clamp(low.min(axis_top), axis_top);
            let axis = point_at_height(&path, z0);
            let start = if baobab && !young {
                [
                    heading[0] * g.trunk_r * 0.4,
                    heading[1] * g.trunk_r * 0.4,
                    z0,
                ]
            } else {
                axis
            };
            let target = [heading[0] * tr, heading[1] * tr, tz];
            let to = minus(target, start);
            let len = length(to);
            let dir = unit3(
                add3(
                    scaled(unit3(to, [0.0, 0.0, 1.0]), 0.65),
                    [heading[0] * out * 0.35, heading[1] * out * 0.35, up * 0.35],
                    [0.0; 3],
                ),
                [0.0, 0.0, 1.0],
            );
            let r0 = (pr * if f.limbs > 20 { 0.3 } else { 0.55 }).max(TIP_RADIUS);
            let order = if young || f.limbs > 20 { 1 } else { 2 };
            self.grow_branch(
                start,
                dir,
                len * 0.9,
                r0,
                order,
                tropism(),
                straight,
                k as usize,
                radius * jag,
                h - r_clump * 0.5,
                &shape,
            );
        }
        // Old trees keep a few huge low limbs.
        if g.age == Age::Old && !baobab && f.limbs < 20 {
            for k in 0..3 {
                self.golden_step(&mut heading);
                let (radius, foot) = g.towards(heading);
                let z0 = (foot * 0.9).clamp(0.12 * h, axis_top);
                let start = point_at_height(&path, z0);
                let dir = unit3([heading[0], heading[1], 0.18], [1.0, 0.0, 0.0]);
                self.grow_branch(
                    start,
                    dir,
                    radius * 0.75,
                    pr * 0.7,
                    1,
                    Tropism::Up,
                    1.4,
                    (n + k) as usize,
                    radius,
                    h,
                    &shape,
                );
            }
        }
        // The leading shoot.
        if !(baobab && !young) {
            let start = path[4];
            let len = (h - start[2] - r_clump * 0.7).max(0.3);
            let dir = unit3([lean[0] * 0.02, lean[1] * 0.02, 1.0], [0.0, 0.0, 1.0]);
            let side = g.towards([1.0, 0.0]).0.max(1.0);
            self.grow_branch(
                start,
                dir,
                len,
                (pr * 0.7).max(TIP_RADIUS),
                if len > 2.0 { 1 } else { 0 },
                Tropism::Up,
                0.4,
                0,
                side,
                h - r_clump * 0.5,
                &shape,
            );
        }
        let mut kept = std::mem::take(&mut self.clusters);
        if f.fill > 0.0 && !young {
            self.proto_fill(&mut kept, &shape, &path, g);
        }
        join_clusters(&mut kept);
        let leaf = LEAVES;
        for s in &kept {
            self.blob_band(s.c, s.r, leaf, Some(CLUSTER_LEVELS));
        }
        if f.whips > 0.0 && !young {
            self.proto_whips(f, g, &kept);
        }
    }

    /// Fill gaps seen from above with clumps on thin twigs: [`Builder::fill_crown`] without the
    /// game's height limit.
    fn proto_fill(
        &mut self,
        clusters: &mut Vec<ClusterSite>,
        shape: &CrownShape,
        axis: &[[f64; 3]],
        g: &Grown,
    ) {
        if clusters.is_empty() {
            return;
        }
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in clusters.iter() {
            low = low.min(s.c[2]);
            high = high.max(s.c[2]);
        }
        let radius = 0.5 * (shape.clump.0 + shape.clump.1) * CLUSTER_SIZE;
        let cell = 1.5 * radius;
        let reach = 0.82 * g.open.0.max(g.crowded.0);
        let n = (reach / cell) as i32 + 1;
        let top = axis[axis.len() - 1];
        let mid = [top[0] * 0.5, top[1] * 0.5];
        let middle = low + (high - low) * 0.5;
        let depth = (high - low) * 0.5;
        for iy in -n..=n {
            for ix in -n..=n {
                let x = mid[0]
                    + (f64::from(ix)
                        + 0.5 * f64::from(iy & 1)
                        + 0.6 * self.rnd_between((-0.5, 0.5)))
                        * cell;
                let y = mid[1] + (f64::from(iy) + 0.6 * self.rnd_between((-0.5, 0.5))) * cell;
                let (dx, dy) = (x - mid[0], y - mid[1]);
                let d = (dx * dx + dy * dy).sqrt().max(1e-6);
                let within = g.towards([dx / d, dy / d]).0 * 0.82;
                if d > within || self.rnd() > shape.fill.0 {
                    continue;
                }
                let covered = clusters.iter().any(|s| {
                    let (ex, ey) = (s.c[0] - x, s.c[1] - y);
                    let r = s.r[0].min(s.r[1]) * 0.8;
                    ex * ex + ey * ey < r * r
                });
                if covered {
                    continue;
                }
                let rho2 = (d * d / (within * within)).min(0.9);
                let z = (middle + self.rnd_between((-1.0, 1.0)) * depth * (1.0 - rho2).sqrt())
                    .min(high);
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

    /// A willow's curtains: thin strings of leaves hanging from the clumps towards the ground.
    fn proto_whips(&mut self, f: &Form, g: &Grown, clusters: &[ClusterSite]) {
        for s in clusters {
            let n = self.rnd_count((0, 3));
            for _ in 0..n {
                let dir = self.crown_heading();
                let out = self.rnd_between((0.5, 1.05));
                let mut p = [
                    s.c[0] + dir[0] * s.r[0] * out,
                    s.c[1] + dir[1] * s.r[1] * out,
                    s.c[2],
                ];
                let floor = self.rnd_between((0.6, 2.6)) + if g.edge { 0.5 } else { 0.0 };
                let len = (f.whips * self.rnd_between((0.45, 1.0))).min(p[2] - floor);
                if len < 0.5 {
                    continue;
                }
                let steps = (len / 0.9) as usize + 1;
                for _ in 0..steps {
                    let dz = len / steps as f64;
                    let q = [
                        p[0] + self.rnd_between((-0.1, 0.1)),
                        p[1] + self.rnd_between((-0.1, 0.1)),
                        p[2] - dz,
                    ];
                    // Broken into leaves, so that the sky shows through a curtain.
                    for i in 0..4 {
                        let along =
                            |s: f64| -> [f64; 3] { std::array::from_fn(|a| lerp(p[a], q[a], s)) };
                        let s = f64::from(i) / 4.0;
                        if self.rnd() < 0.82 {
                            self.leaf_string(along(s), along(s + 0.2), 0.06);
                        }
                    }
                    p = q;
                }
            }
        }
    }

    /// A thin capsule of leaves.
    fn leaf_string(&mut self, a: [f64; 3], b: [f64; 3], r: f64) {
        self.track(a, r, r);
        self.track(b, r, r);
        let (a, b) = (a.map(|c| c * M), b.map(|c| c * M));
        let ab: [f64; 3] = std::array::from_fn(|k| b[k] - a[k]);
        self.leaf.push(Prim::new(
            Shape::Limb {
                a: as_f32(a),
                ab: as_f32(ab),
                ra: (r * M) as f32,
                rb: (r * M) as f32,
                rooted: false,
            },
            LEAVES,
            true,
            2.0 * r * M,
        ));
    }

    fn proto_umbrella(&mut self, f: &Form, g: &Grown) {
        let shape = Self::proto_shape(f, g);
        let h = g.height;
        let lean = self.proto_lean(g);
        let foot = 0.5 * (g.open.1 + g.crowded.1);
        let fork_z = h * if g.age == Age::Old { 0.26 } else { 0.36 };
        let path = self.proto_trunk(g, fork_z, lean);
        let pr = trunk_radius(g.trunk_r, h, fork_z);
        let n = if g.age == Age::Old { 6 } else { 4 };
        let mut heading = self.crown_heading();
        for k in 0..n {
            self.golden_step(&mut heading);
            let radius = g.towards(heading).0;
            let out = radius * self.rnd_between((0.35, 0.72));
            // Up at a slant to the foot of the flat canopy, then level.
            let knee = [
                path[4][0] + heading[0] * out * 0.6,
                path[4][1] + heading[1] * out * 0.6,
                foot + (h - foot) * 0.2,
            ];
            let end = [
                path[4][0] + heading[0] * out,
                path[4][1] + heading[1] * out,
                foot + (h - foot) * self.rnd_between((0.4, 0.65)),
            ];
            let r0 = (pr * 0.62).max(TIP_RADIUS);
            self.bough(path[4], knee, (r0, r0 * 0.7));
            self.bough(knee, end, (r0 * 0.7, r0 * 0.45));
            for _ in 0..5 {
                let turn = self.crown_heading();
                let reach = radius * self.rnd_between((0.18, 0.5));
                let mut tip = [
                    end[0] + turn[0] * reach,
                    end[1] + turn[1] * reach,
                    foot + (h - foot) * self.rnd_between((0.5, 0.72)),
                ];
                let d = (tip[0] * tip[0] + tip[1] * tip[1]).sqrt();
                if d > radius - 0.8 {
                    let s = (radius - 0.8) / d;
                    tip = [tip[0] * s, tip[1] * s, tip[2]];
                }
                self.bough(end, tip, (r0 * 0.3, TIP_RADIUS));
                self.add_cluster(k, tip, &shape);
                self.add_cluster(k, end, &shape);
            }
        }
        let mut kept = std::mem::take(&mut self.clusters);
        let axis = [[0.0, 0.0, 0.0], [0.0, 0.0, h]];
        self.proto_fill(&mut kept, &shape, &axis, g);
        join_clusters(&mut kept);
        for s in &kept {
            self.blob_band(s.c, s.r, LEAVES, Some(CLUSTER_LEVELS));
        }
    }

    fn proto_whorled(&mut self, f: &Form, g: &Grown) {
        let h = g.height;
        let young = g.age == Age::Young;
        let old = g.age == Age::Old;
        let lean = self.proto_lean(g);
        // An old pine, cypress or redwood has lost its leading shoot.
        let lost_top = old && f.gap >= 1.2 || old && f.name == "pine";
        let top = if lost_top { 0.95 * h } else { h - 0.3 };
        let path = self.proto_trunk(g, top, lean);
        let gap = f.gap * if young { 0.55 } else { 1.0 };
        let bare = if young { f.bare.min(0.15) } else { f.bare };
        let mut z = g.open.1.min(g.crowded.1) + 0.4;
        let mut heading = self.crown_heading();
        while z < top - 0.3 {
            let n = self.rnd_count((g.limbs.saturating_sub(1).max(3), g.limbs + 1));
            for _ in 0..n {
                self.golden_step(&mut heading);
                let (radius, foot) = g.towards(heading);
                let zj = z + self.rnd_between((-0.4, 0.4)) * gap;
                if zj < foot || zj > top {
                    continue;
                }
                let t = (zj - foot) / (h - foot);
                let jag = if f.name == "pine" || old {
                    self.rnd_between((0.6, 1.2))
                } else {
                    self.rnd_between((0.85, 1.08))
                };
                let reach = (radius * g.outline_at(t) * jag).max(0.25);
                let out = lerp(f.angle[0].0, f.angle[1].0, t);
                let up = lerp(f.angle[0].1, f.angle[1].1, t);
                let slope = up / out.max(0.2);
                let start = point_at_height(&path, zj);
                let at = |s: f64| {
                    let rise =
                        reach * (slope * s - f.sag.0 * 4.0 * s * (1.0 - s) + f.sag.1 * s * s * s);
                    [
                        start[0] + heading[0] * reach * s,
                        start[1] + heading[1] * reach * s,
                        (zj + rise).clamp(0.4, h),
                    ]
                };
                let r0 = (trunk_radius(g.trunk_r, h, zj) * 0.3).clamp(TIP_RADIUS, 0.45);
                for i in 0..4 {
                    let (s0, s1) = (f64::from(i) / 4.0, f64::from(i + 1) / 4.0);
                    self.bough(
                        at(s0),
                        at(s1),
                        (lerp(r0, TIP_RADIUS, s0), lerp(r0, TIP_RADIUS, s1)),
                    );
                }
                // Clumps along the outer branch, wide near its middle, with side sprays.
                let clump = self.rnd_between(g.clump).min(reach * 0.5 + 0.2);
                let along = reach * (1.0 - bare);
                let count = ((along / (clump * 0.95)) as u32).max(1);
                let side = [-heading[1], heading[0]];
                for i in 0..=count {
                    let s = bare + (1.0 - bare) * f64::from(i) / f64::from(count);
                    let c = at(s);
                    let size = clump * (1.2 - 0.55 * s) * self.rnd_between((0.85, 1.15));
                    let r = [size, size, (size * f.flat).max(0.12)];
                    self.blob_band(c, r, LEAVES, Some(CLUSTER_LEVELS));
                    // Sprays to both sides make a flat fan of the branch.
                    if s < 0.85 && count > 1 {
                        for way in [-1.0, 1.0] {
                            let off = size * self.rnd_between((0.8, 1.25)) * way;
                            let hang = if f.name == "spruce" { size * 0.55 } else { 0.0 };
                            let q = [c[0] + side[0] * off, c[1] + side[1] * off, c[2] - hang];
                            let r = [size * 0.75, size * 0.75, (size * f.flat * 0.8).max(0.12)];
                            self.blob_band(q, r, LEAVES, Some(CLUSTER_LEVELS));
                        }
                    }
                }
            }
            z += gap * self.rnd_between((0.85, 1.15));
        }
        // The tip, or the broad head of a tree that lost it.
        let tip = point_at_height(&path, top);
        let c = g.clump.1;
        if lost_top {
            let radius = g.open.0 * 0.4;
            for _ in 0..7 {
                let d = self.crown_heading();
                let r = radius * self.rnd_between((0.2, 1.0));
                let q = [
                    tip[0] + d[0] * r,
                    tip[1] + d[1] * r,
                    top + self.rnd_between((-0.8, 0.8)),
                ];
                self.bough(point_at_height(&path, top - 1.5), q, (0.12, TIP_RADIUS));
                self.blob_band(q, [c, c, c * f.flat], LEAVES, Some(CLUSTER_LEVELS));
            }
        } else {
            for i in 0..3 {
                let s = 1.0 - 0.28 * f64::from(i);
                let size = c * (1.0 - 0.22 * f64::from(2 - i));
                let q = [tip[0], tip[1], top - f64::from(i) * c * 0.6 * s];
                self.blob_band(
                    q,
                    [size * 0.8, size * 0.8, size],
                    LEAVES,
                    Some(CLUSTER_LEVELS),
                );
            }
        }
    }

    fn proto_palm(&mut self, f: &Form, g: &Grown) {
        let young = g.age == Age::Young;
        let old = g.age == Age::Old;
        let h = if young { g.height * 0.6 } else { g.height };
        let frond = if young { 2.8 } else { 4.6 };
        let crown = (h - frond * 0.45).max(0.8);
        // The trunk curves: out at the foot, then straight up to the light.
        let way = self.crown_heading();
        let bend = self.rnd_between((0.06, 0.16)) * crown + if g.edge { 0.1 * crown } else { 0.0 };
        let way = if g.edge { [1.0, 0.0] } else { way };
        let at = |s: f64| {
            let out = bend * s * (2.0 - s);
            [way[0] * out, way[1] * out, -EMBED + (crown + EMBED) * s]
        };
        let r = 0.5
            * f.trunk
            * if young {
                0.9
            } else if old {
                0.85
            } else {
                1.0
            };
        for i in 0..8 {
            let (s0, s1) = (f64::from(i) / 8.0, f64::from(i + 1) / 8.0);
            let swell = |s: f64| r * if s < 0.1 { 1.5 } else { 1.0 - 0.25 * s };
            // Leaf-scar rings: the trunk steps in and out.
            self.limb(at(s0), at(s1), (swell(s0) * 1.12, swell(s1) * 0.9), BARK);
        }
        let head = at(1.0);
        let n = if old { 14 } else { 19 };
        let mut heading = self.crown_heading();
        for k in 0..n {
            self.golden_step(&mut heading);
            // From the newest frond, nearly upright, to the oldest, hanging.
            let age = f64::from(k) / f64::from(n - 1);
            let out = 0.35
                + 0.65
                    * (1.0 - (2.0 * age - 1.3) * (2.0 * age - 1.3))
                        .max(0.0)
                        .sqrt();
            let up = 0.95 - 1.35 * age;
            let mut dir = unit3([heading[0] * out, heading[1] * out, up], [0.0, 0.0, 1.0]);
            let len = frond * self.rnd_between((0.8, 1.05));
            let side = [-heading[1], heading[0]];
            let mut p = head;
            let steps = 12;
            for i in 0..steps {
                let step = len / f64::from(steps);
                let q = plus(p, dir, step);
                self.leaf_string(p, q, 0.06);
                let s = f64::from(i + 1) / f64::from(steps);
                let leaflet = 1.0 * (1.0 - (2.0 * s - 0.9) * (2.0 * s - 0.9) * 0.6).max(0.2);
                for way in [-1.0, 1.0] {
                    let tip = [
                        q[0] + side[0] * leaflet * way + dir[0] * leaflet * 0.5,
                        q[1] + side[1] * leaflet * way + dir[1] * leaflet * 0.5,
                        q[2] - leaflet * 0.45 + dir[2] * leaflet * 0.5,
                    ];
                    self.leaf_string(q, tip, 0.055);
                }
                p = q;
                dir = unit3(add3(dir, [0.0, 0.0, -0.15], [0.0; 3]), dir);
            }
        }
        // The heart of the crown.
        self.blob_band(head, [0.45, 0.45, 0.7], LEAVES, Some(CLUSTER_LEVELS));
    }

    /// The foot of the trunk.
    fn proto_roots(&mut self, f: &Form, g: &Grown) {
        if f.plan == Plan::Palm {
            return;
        }
        let r = g.trunk_r;
        let young = g.age == Age::Young;
        let old = g.age == Age::Old;
        let mut heading = self.crown_heading();
        match f.roots {
            // A baobab's bottle is its own foot.
            Roots::Flare if f.trunk > 3.0 && f.plan == Plan::Leafy => {}
            Roots::Flare => {
                if !young {
                    let big = r > 1.0;
                    let spread = match (big, old) {
                        (true, true) => 1.3,
                        (true, false) => 1.15,
                        (false, true) => 2.0,
                        (false, false) => 1.45,
                    };
                    let n = if old { 7 } else { 5 };
                    for _ in 0..n {
                        self.golden_step(&mut heading);
                        let foot = r * spread * self.rnd_between((0.8, 1.2));
                        self.limb(
                            [0.0, 0.0, (r * if old { 2.6 } else { 1.6 }).min(2.2)],
                            [heading[0] * foot, heading[1] * foot, -0.15],
                            (r * 0.5, r * 0.28),
                            BARK,
                        );
                    }
                }
            }
            Roots::Buttress => {
                if !young {
                    let n = if f.trunk > 1.5 { 7 } else { 5 };
                    for _ in 0..n {
                        self.golden_step(&mut heading);
                        let out = r * self.rnd_between((2.6, 3.8)) * if old { 1.25 } else { 1.0 };
                        let tall = r * self.rnd_between((3.5, 5.0));
                        // A plank: thin struts side by side from the trunk down to the ground.
                        for i in 0..14 {
                            let s = f64::from(i) / 14.0;
                            self.limb(
                                [0.0, 0.0, tall * (1.0 - s)],
                                [
                                    heading[0] * out * (1.0 - s),
                                    heading[1] * out * (1.0 - s),
                                    -0.1,
                                ],
                                (0.14, 0.16),
                                BARK,
                            );
                        }
                    }
                }
            }
            Roots::Stilts => {
                let n = if young { 5 } else { 11 };
                let high = if young { 0.9 } else { 2.6 };
                for _ in 0..n {
                    self.golden_step(&mut heading);
                    let out = high * self.rnd_between((0.7, 1.35));
                    let from = [0.0, 0.0, high * self.rnd_between((0.6, 1.4))];
                    let knee = [
                        heading[0] * out * 0.7,
                        heading[1] * out * 0.7,
                        from[2] * 0.72,
                    ];
                    let foot = [heading[0] * out, heading[1] * out, -0.25];
                    self.limb(from, knee, (r * 0.36, r * 0.3), BARK);
                    self.limb(knee, foot, (r * 0.3, r * 0.24), BARK);
                }
            }
            Roots::Knees => {
                if !young {
                    // A swollen, fluted foot and knees round it.
                    for _ in 0..8 {
                        self.golden_step(&mut heading);
                        self.limb(
                            [0.0, 0.0, r * 4.5],
                            [heading[0] * r * 1.5, heading[1] * r * 1.5, -0.2],
                            (r * 0.45, r * 0.4),
                            BARK,
                        );
                    }
                    for _ in 0..if old { 26 } else { 16 } {
                        self.golden_step(&mut heading);
                        let out = r * self.rnd_between((2.4, 6.0));
                        let tall = self.rnd_between((0.25, 1.1));
                        let p = [heading[0] * out, heading[1] * out, -0.1];
                        self.limb(p, [p[0], p[1], tall], (0.2, 0.07), BARK);
                    }
                }
            }
        }
    }
}
