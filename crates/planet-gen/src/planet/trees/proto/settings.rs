//! #502 part 2: the special settings, dead wood, vines, moss, kelp and seagrass. A prototype,
//! not to be merged: most settings are a grown [`Specimen`] bent and cut after the fact, which
//! says what they look like, not how #504 should grow them.
//!
//! Lengths here are metres in the Plant's own frame: x ahead (open, downhill, downwind), y
//! across, z up.

// A prototype that is never merged, so the platform's maths is fine here.
#![allow(clippy::disallowed_methods)]

use super::*;

/// Materials of the picture tool only, after the 21 kinds' bark and leaves.
pub const VINE_LEAF: u8 = 160;
pub const VINE_STEM: u8 = 161;
pub const MOSS: u8 = 162;
pub const KELP: u8 = 163;
pub const SEAGRASS: u8 = 164;
pub const DEAD_WOOD: u8 = 165;
pub const CHAR: u8 = 166;
pub const ROCK: u8 = 167;
pub const SOIL: u8 = 168;
pub const SAND: u8 = 169;
/// Fresh broken wood.
pub const SPLINTER: u8 = 170;

const OAK: usize = 0;
const WILLOW: usize = 3;
const PINE: usize = 6;
const SPRUCE: usize = 7;
const BEECH: usize = 17;

type P = [f64; 3];

/// A number in 0..1 that is a function of its place in a Plant.
fn chance(seed: u64, i: u32, j: u32) -> f64 {
    (crate::hash(seed, [i as i32, j as i32, 502]) >> 11) as f64 / (1u64 << 53) as f64
}

fn between(seed: u64, i: u32, j: u32, (a, b): (f64, f64)) -> f64 {
    a + (b - a) * chance(seed, i, j)
}

fn metres(v: [f32; 3]) -> P {
    v.map(|c| f64::from(c) / M)
}

fn voxels(v: P) -> [f32; 3] {
    as_f32(v.map(|c| c * M))
}

/// A capsule from `a` to `b` of radius `ra` to `rb`.
fn stem(a: P, b: P, (ra, rb): (f64, f64), id: u8) -> Prim {
    Prim::new(
        Shape::Limb {
            a: voxels(a),
            ab: voxels([b[0] - a[0], b[1] - a[1], b[2] - a[2]]),
            ra: (ra * M) as f32,
            rb: (rb * M) as f32,
            rooted: false,
        },
        Material(u16::from(id)),
        false,
        2.0 * M * ra.max(rb),
    )
}

/// An ellipsoid that is there at every level: moss, soil and leaves of the small Plants.
fn lump(c: P, r: P, id: u8) -> Prim {
    Prim::new(
        Shape::Blob {
            c: voxels(c),
            r: voxels(r),
        },
        Material(u16::from(id)),
        false,
        2.0 * M * r[0].min(r[1]).min(r[2]),
    )
}

/// The middle of a prim.
fn middle_of(p: &Prim) -> P {
    match p.shape {
        Shape::Limb { a, ab, .. } => {
            let (a, ab) = (metres(a), metres(ab));
            [a[0] + 0.5 * ab[0], a[1] + 0.5 * ab[1], a[2] + 0.5 * ab[2]]
        }
        Shape::Blob { c, .. } => metres(c),
        Shape::Cone { base, .. } => metres(base),
    }
}

/// A Plant of `prims`, in order: a Voxel is the first one's that has it.
fn plant(anchor: P, seed: u64, prims: Vec<Prim>) -> Specimen {
    let (mut bound, mut high, mut side) = (0.0f64, 0.0f64, 0.0f64);
    for p in &prims {
        let (c, r) = p.shape.sphere();
        bound = bound.max(distance(c) + r);
        high = high.max(c[2] + r);
        side = side.max(c[0].hypot(c[1]) + r);
    }
    Specimen {
        sizes: Sizes {
            height: high / M,
            width: 2.0 * side / M,
            trunk: 0.0,
            crown_from: 0.0,
        },
        tree: Tree {
            anchor,
            frame: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            kind: Kind::Broadleaf,
            snowy: false,
            shell: 3.0,
            seed,
            prims,
            bound,
            height: high,
            width: side,
        },
    }
}

/// The capsules longer than `longest` cut into shorter ones, so that a bend follows.
fn split(prims: Vec<Prim>, longest: f64) -> Vec<Prim> {
    let mut out = Vec::with_capacity(prims.len());
    for p in prims {
        let Shape::Limb {
            a,
            ab,
            ra,
            rb,
            rooted,
        } = p.shape
        else {
            out.push(p);
            continue;
        };
        let (a, ab) = (a.map(f64::from), ab.map(f64::from));
        let n = ((distance(ab) / (longest * M)).ceil() as u32).max(1);
        for i in 0..n {
            let (s0, s1) = (f64::from(i) / f64::from(n), f64::from(i + 1) / f64::from(n));
            let at = |s: f64| plus(a, ab, s);
            let radius = |s: f64| (lerp(f64::from(ra), f64::from(rb), s)) as f32;
            out.push(Prim {
                shape: Shape::Limb {
                    a: as_f32(at(s0)),
                    ab: as_f32(minus(at(s1), at(s0))),
                    ra: radius(s0),
                    rb: radius(s1),
                    rooted: rooted && i == 0,
                },
                ..p
            });
        }
    }
    out
}

/// `prims` with every point moved by `f`.
fn warp(prims: Vec<Prim>, f: impl Fn(P) -> P) -> Vec<Prim> {
    prims
        .into_iter()
        .map(|mut p| {
            match &mut p.shape {
                Shape::Limb { a, ab, .. } => {
                    let from = metres(*a);
                    let to = metres([a[0] + ab[0], a[1] + ab[1], a[2] + ab[2]]);
                    let (from, to) = (f(from), f(to));
                    *a = voxels(from);
                    *ab = voxels([to[0] - from[0], to[1] - from[1], to[2] - from[2]]);
                }
                Shape::Blob { c, .. } => *c = voxels(f(metres(*c))),
                Shape::Cone { base, .. } => *base = voxels(f(metres(*base))),
            }
            p
        })
        .collect()
}

fn source(kind: usize, age: Age, crowd: Crowd, seed: u64, size: f64) -> (f64, Vec<Prim>) {
    let s = Specimen::grow_sized(kind, age, crowd, seed, [0.0; 3], size);
    (s.sizes.height, split(s.tree.prims, 0.8))
}

/// A willow on a bank, its trunk out over the water and turning up.
pub fn leaning(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(WILLOW, Age::Grown, Crowd::Edge, seed, 1.0);
    let prims = warp(prims, |[x, y, z]| {
        let t = (z / (0.45 * h)).clamp(0.0, 1.0);
        [
            x + 0.4 * h * (1.0 - (1.0 - t) * (1.0 - t)),
            y,
            z * (1.0 - 0.2 * t),
        ]
    });
    plant(anchor, seed, prims)
}

/// A pine bent by a wind that mostly blows along x: the trunk bows, the windward branches are
/// short or gone and the lee ones long (a flag).
pub fn wind_bent(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(PINE, Age::Grown, Crowd::Open, seed, 0.75);
    let mut i = 0u32;
    let prims: Vec<Prim> = prims
        .into_iter()
        .filter(|p| {
            i += 1;
            let c = middle_of(p);
            !(p.leaf && c[0] < -0.4 && chance(seed, i, 1) < 0.85)
        })
        .collect();
    let prims = warp(prims, |[x, y, z]| {
        let lee = if x < 0.0 { 0.2 * x } else { 1.4 * x };
        let t = (z / h).clamp(0.0, 1.0);
        [
            lee + 0.3 * h * t * t,
            y * 0.75,
            z * 0.92 - 0.06 * lee.max(0.0),
        ]
    });
    plant(anchor, seed, prims)
}

/// A spruce at the tree line: a few metres of twisted trunk, the windward half bare.
pub fn stunted(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(SPRUCE, Age::Grown, Crowd::Open, seed, 0.2);
    let mut i = 0u32;
    let mut prims: Vec<Prim> = prims
        .into_iter()
        .filter(|p| {
            i += 1;
            !(p.leaf && middle_of(p)[0] < 0.0 && chance(seed, i, 2) < 0.6)
        })
        .collect();
    prims = warp(prims, |[x, y, z]| {
        let turn = 2.2 * z / h;
        let (s, c) = turn.sin_cos();
        let wobble = 0.3 * (2.6 * z).sin() + 0.18 * z;
        [c * x - s * y + wobble, s * x + c * y, z * 0.9]
    });
    // The dead leading shoots that the winter killed.
    let top = [0.18 * h + 0.2, 0.0, 0.85 * h];
    for k in 0..3 {
        let to = [
            top[0] + between(seed, k, 3, (-0.3, 0.9)),
            between(seed, k, 4, (-0.5, 0.5)),
            h * between(seed, k, 5, (1.0, 1.25)),
        ];
        prims.push(stem(top, to, (0.07, 0.025), DEAD_WOOD));
    }
    plant(anchor, seed, prims)
}

/// Krummholz: the same spruce as a knee-high mat that creeps downwind, with a dead flag or two
/// where a shoot got above the snow.
pub fn krummholz(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(SPRUCE, Age::Grown, Crowd::Open, seed, 0.2);
    let mut prims = warp(prims, |[x, y, z]| {
        let t = (z / h).clamp(0.0, 1.0);
        [
            1.1 * x + 0.7 * x.max(0.0) + 2.4 * t,
            1.15 * y,
            0.22 * z + 0.1 * (3.0 * x).sin().abs(),
        ]
    });
    for k in 0..3 {
        let x = between(seed, k, 6, (-0.3, 2.0));
        let y = between(seed, k, 7, (-0.8, 0.8));
        let foot = [x, y, 0.3];
        let tip = [x + 0.5, y, between(seed, k, 8, (1.2, 1.9))];
        prims.push(stem(foot, tip, (0.08, 0.025), DEAD_WOOD));
        for j in 0..3 {
            let z = lerp(0.6, tip[2], f64::from(j) / 3.0);
            let a = [x + 0.5 * (z - 0.3) / (tip[2] - 0.3), y, z];
            prims.push(stem(
                a,
                [a[0] + 0.5, a[1], z - 0.05],
                (0.035, 0.015),
                DEAD_WOOD,
            ));
        }
    }
    plant(anchor, seed, prims)
}

/// An oak on a slope that falls along x: the butt sweeps downhill and turns upright, the crown
/// reaches for the open side.
pub fn on_slope(anchor: P, seed: u64) -> Specimen {
    let (_, prims) = source(OAK, Age::Grown, Crowd::Edge, seed, 0.85);
    let prims = warp(prims, |[x, y, z]| {
        let t = (z / 4.0).clamp(0.0, 1.0);
        [x + 1.3 * (1.0 - (1.0 - t) * (1.0 - t)), y, z]
    });
    plant(anchor, seed, prims)
}

/// A beech at the lip of a cliff that drops away towards x, leaning out over it, its roots
/// bare down the face.
pub fn cliff_edge(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(BEECH, Age::Grown, Crowd::Edge, seed, 0.55);
    let mut prims = warp(prims, |[x, y, z]| {
        let t = (z / h).clamp(0.0, 1.0);
        [x + 0.42 * h * t.powf(0.8), y, z * (1.0 - 0.1 * t)]
    });
    let bark = bark_of(BEECH);
    for k in 0..7 {
        let y = between(seed, k, 9, (-1.6, 1.6));
        let lip = [0.75, y, 0.05];
        let down = [
            0.9 + between(seed, k, 10, (0.0, 0.3)),
            y * between(seed, k, 11, (0.9, 1.5)),
            -between(seed, k, 12, (1.2, 4.0)),
        ];
        prims.push(stem([0.0, 0.0, 0.25], lip, (0.2, 0.13), bark));
        prims.push(stem(lip, down, (0.13, 0.04), bark));
    }
    plant(anchor, seed, prims)
}

/// The bark id of a kind.
const fn bark_of(kind: usize) -> u8 {
    BARK_IDS + kind as u8
}

/// A trunk or limb broken across: a crown of pale splinters.
fn splinters(prims: &mut Vec<Prim>, seed: u64, at: P, radius: f64, length: f64) {
    prims.push(lump(at, [radius * 0.85, radius * 0.85, 0.08], SPLINTER));
    for k in 0..9 {
        let angle = f64::from(k) / 9.0 * std::f64::consts::TAU;
        let r = radius * between(seed, k, 13, (0.25, 0.85));
        let foot = [at[0] + r * angle.cos(), at[1] + r * angle.sin(), at[2]];
        let tip = [
            foot[0],
            foot[1],
            at[2] + length * between(seed, k, 14, (0.15, 1.0)),
        ];
        prims.push(stem(foot, tip, (radius * 0.2, 0.02), SPLINTER));
    }
}

/// The upper end and radius of the highest thick capsule: where a stem was broken.
fn top_of(prims: &[Prim]) -> (P, f64) {
    prims
        .iter()
        .filter_map(|p| match p.shape {
            Shape::Limb { a, ab, rb, .. } if p.width > 6.0 => {
                let (a, ab) = (metres(a), metres(ab));
                Some((
                    [a[0] + ab[0], a[1] + ab[1], a[2] + ab[2]],
                    f64::from(rb) / M,
                ))
            }
            _ => None,
        })
        .fold(([0.0; 3], 0.0), |best, next| {
            if next.0[2] > best.0[2] { next } else { best }
        })
}

/// `prims` below `cut`: whole parts above it are gone and a capsule across it ends at it.
fn below_cut(prims: Vec<Prim>, cut: f64) -> Vec<Prim> {
    prims
        .into_iter()
        .filter(|p| match p.shape {
            Shape::Limb { a, ab, .. } => metres(a)[2].max(metres(a)[2] + metres(ab)[2]) <= cut,
            _ => middle_of(p)[2] <= cut,
        })
        .collect()
}

/// The trunk's radius at `z`, from the kind's grown width.
fn girth(kind: usize, z: f64, height: f64) -> f64 {
    trunk_radius(0.5 * FORMS[kind].trunk, height, z)
}

/// A dead standing trunk: no leaves, short bare stubs, the top snapped off.
pub fn snag(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(SPRUCE, Age::Grown, Crowd::Forest, seed, 0.8);
    let cut = 0.68 * h;
    let mut i = 0u32;
    let wood: Vec<Prim> = below_cut(prims, cut)
        .into_iter()
        .filter(|p| !p.leaf)
        .filter(|p| {
            i += 1;
            p.width > 3.5 || chance(seed, i / 4, 15) < 0.45
        })
        .collect();
    let mut wood = warp(wood, |[x, y, z]| {
        let r = x.hypot(y);
        let shorter = if r > 0.7 {
            (0.7 + 0.35 * (r - 0.7)) / r
        } else {
            1.0
        };
        [x * shorter, y * shorter, z]
    });
    for p in &mut wood {
        p.material = Material(u16::from(DEAD_WOOD));
    }
    let (top, radius) = top_of(&wood);
    splinters(&mut wood, seed, top, radius, 2.0);
    plant(anchor, seed, wood)
}

/// A live oak whose top a storm took, with the broken head on the ground beside it.
pub fn broken_top(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(OAK, Age::Grown, Crowd::Open, seed, 0.9);
    let cut = 0.52 * h;
    let head: Vec<Prim> = prims
        .iter()
        .filter(|p| middle_of(p)[2] > cut + 1.0)
        .copied()
        .collect();
    let mut kept = below_cut(prims, cut);
    let (top, radius) = top_of(&kept);
    splinters(&mut kept, seed, top, radius, 1.4);
    let mut i = 0u32;
    let head = head.into_iter().filter(|p| {
        i += 1;
        !p.leaf || chance(seed, i, 16) < 0.15
    });
    kept.extend(warp(head.collect(), |[x, y, z]| {
        [
            x + 5.5,
            y * 0.9 + 0.5,
            ((z - cut) * 0.22 + 0.25 * x).max(0.05),
        ]
    }));
    plant(anchor, seed, kept)
}

/// A beech that the wind threw: the trunk along x, its root plate standing where it grew, moss
/// along its back.
pub fn fallen(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(BEECH, Age::Grown, Crowd::Forest, seed, 0.6);
    let trunk = girth(BEECH, 1.0, h).max(0.35);
    let wood: Vec<Prim> = prims
        .into_iter()
        .filter(|p| !p.leaf && middle_of(p)[2] > 0.3)
        .collect();
    let mut log = warp(wood, |[x, y, z]| {
        // Over about y: up becomes ahead. The limbs under it broke or are driven in.
        [z, y, (trunk * 0.85 - x * 0.6).max(0.08)]
    });
    let mut prims = Vec::new();
    let length = 0.9 * h;
    let mut x = 0.6;
    let mut k = 0;
    while x < length * 0.75 {
        let r = girth(BEECH, x, h);
        if chance(seed, k, 17) < 0.8 {
            prims.push(lump(
                [
                    x,
                    between(seed, k, 18, (-0.15, 0.15)),
                    trunk * 0.85 + r * 0.8,
                ],
                [between(seed, k, 19, (0.3, 0.8)), r * 0.85, 0.12],
                MOSS,
            ));
        }
        x += 0.6;
        k += 1;
    }
    prims.append(&mut log);
    // The root plate: the roots that came up, and the soil held in them.
    let centre = [-0.1, 0.0, 1.1];
    for k in 0..14 {
        let angle = between(seed, k, 41, (0.0, std::f64::consts::TAU));
        let r = between(seed, k, 42, (0.0, 1.2));
        let at = [-0.35, r * angle.cos(), (1.0 + r * angle.sin()).max(0.2)];
        let size = between(seed, k, 43, (0.25, 0.6));
        prims.push(lump(at, [size * 0.6, size, size], SOIL));
    }
    for k in 0..16 {
        let angle = f64::from(k) / 16.0 * std::f64::consts::TAU;
        let reach = between(seed, k, 20, (1.4, 2.5));
        let tip = [
            -0.1 - between(seed, k, 21, (0.0, 0.7)),
            reach * angle.cos(),
            (centre[2] + reach * angle.sin()).max(0.05),
        ];
        prims.push(stem(centre, tip, (0.2, 0.035), bark_of(BEECH)));
    }
    plant(anchor, seed, prims)
}

/// A stump broken at waist height, its roots and a skirt of moss.
pub fn stump(anchor: P, seed: u64) -> Specimen {
    let mut prims = Vec::new();
    let mut ring = |count: u32, radius: f64, thick: f64, high: (f64, f64), material, salt| {
        for k in 0..count {
            let angle = f64::from(k) / f64::from(count) * std::f64::consts::TAU;
            let (x, y) = (radius * angle.cos(), radius * angle.sin());
            prims.push(stem(
                [x, y, -0.1],
                [x, y, between(seed, k, salt, high)],
                (thick, 0.04),
                material,
            ));
        }
    };
    // A jagged shell of bark round lower, paler splinters of heartwood.
    ring(16, 0.52, 0.2, (0.6, 1.7), bark_of(OAK), 22);
    ring(9, 0.3, 0.2, (0.45, 1.15), SPLINTER, 23);
    ring(1, 0.0, 0.36, (0.3, 0.4), SPLINTER, 24);
    for k in 0..6 {
        let angle = f64::from(k) / 6.0 * std::f64::consts::TAU + between(seed, k, 25, (0.0, 0.6));
        prims.push(stem(
            [0.45 * angle.cos(), 0.45 * angle.sin(), 0.35],
            [1.35 * angle.cos(), 1.35 * angle.sin(), -0.1],
            (0.24, 0.07),
            bark_of(OAK),
        ));
        prims.push(lump(
            [0.8 * angle.cos(), 0.8 * angle.sin(), 0.14],
            [0.22, 0.22, 0.1],
            MOSS,
        ));
    }
    plant(anchor, seed, prims)
}

/// An old oak that has lost three great limbs: stubs with splintered ends, one limb lying.
pub fn broken_limbs(anchor: P, seed: u64) -> Specimen {
    let (h, prims) = source(OAK, Age::Old, Crowd::Open, seed, 0.85);
    let lost = |c: P| -c[1] > 0.25 * c[0].abs() && c[0].hypot(c[1]) > 2.6 && c[2] < 0.75 * h;
    let mut kept = Vec::new();
    let mut gone = Vec::new();
    for p in prims {
        if lost(middle_of(&p)) {
            gone.push(p);
        } else {
            kept.push(p);
        }
    }
    let mut stubs = 0;
    for p in gone.iter().filter(|p| !p.leaf) {
        let c = middle_of(p);
        let r = c[0].hypot(c[1]);
        if stubs < 3 && r < 3.3 && p.width > 3.0 {
            splinters(&mut kept, seed + stubs, c, 0.22, 0.6);
            stubs += 1;
        }
    }
    let mut i = 0u32;
    let fallen = gone.into_iter().filter(|p| {
        i += 1;
        !p.leaf && chance(seed, i, 25) < 0.5
    });
    kept.extend(warp(fallen.collect(), |[x, y, z]| {
        [x * 0.9, y - 1.5, ((z - 0.3 * h) * 0.12).max(0.1)]
    }));
    plant(anchor, seed, kept)
}

/// The lowest `top` metres of a kind's grown trunk, for a hollow or a fire scar to be cut in
/// (the picture tool cuts them, Voxel by Voxel).
pub fn butt(kind: usize, anchor: P, seed: u64, top: f64) -> Specimen {
    let (_, prims) = source(kind, Age::Grown, Crowd::Forest, seed, 1.0);
    let prims = prims
        .into_iter()
        .filter(|p| !p.leaf)
        .filter(|p| match p.shape {
            Shape::Limb { a, .. } => metres(a)[2] < top,
            _ => false,
        })
        .collect();
    plant(anchor, seed, prims)
}

/// A vine along `path`: a woody stem and leaves at every step, `flat` across the way out
/// `normal` from whatever it lies on.
fn vine_along(
    prims: &mut Vec<Prim>,
    leaves: &mut Vec<Prim>,
    seed: u64,
    path: &[P],
    normal: P,
    leaf: f64,
    thick: f64,
) {
    for (i, pair) in path.windows(2).enumerate() {
        let (a, b) = (pair[0], pair[1]);
        let taper = 1.0 - 0.6 * i as f64 / path.len() as f64;
        prims.push(stem(a, b, (thick * taper, thick * taper), VINE_STEM));
        let size = leaf * between(seed, i as u32, 26, (0.55, 1.25));
        let c: P = std::array::from_fn(|k| {
            b[k] + normal[k] * 0.06 + between(seed, i as u32, 27 + k as u32, (-0.12, 0.12))
        });
        let r: P = std::array::from_fn(|k| size * (1.0 - 0.65 * normal[k].abs()));
        leaves.push(lump(c, r, VINE_LEAF));
    }
}

/// Curtains of vines that hang free from a lip: `lip(y)` is where the rock ends at `y`, and
/// they reach down towards `floor`.
pub fn vine_curtain(seed: u64, lip: impl Fn(f64) -> P, span: f64) -> Specimen {
    let (mut wood, mut leaves) = (Vec::new(), Vec::new());
    let count = (span * 2.4) as u32;
    for k in 0..count {
        let y = between(seed, k, 30, (-0.5 * span, 0.5 * span));
        let mut at = lip(y);
        at[0] -= between(seed, k, 31, (0.0, 0.9));
        let drop = at[2] * between(seed, k, 32, (0.25, 1.0));
        let mut path = vec![at];
        let steps = (drop / 0.3) as u32;
        for i in 0..steps {
            let s = f64::from(i + 1) * 0.3;
            path.push([
                at[0] + 0.12 * (1.3 * s + f64::from(k)).sin(),
                at[1] + 0.12 * (0.9 * s + 2.0 * f64::from(k)).cos(),
                at[2] - s,
            ]);
        }
        vine_along(
            &mut wood,
            &mut leaves,
            seed + u64::from(k),
            &path,
            [0.0; 3],
            0.17,
            0.04,
        );
    }
    wood.extend(leaves);
    plant([0.0; 3], seed, wood)
}

/// Vines that creep over a surface: from each start they walk by `step` (which keeps them on
/// it), and fork.
pub fn vine_creep(
    seed: u64,
    starts: &[(f64, f64)],
    steps: u32,
    heading: f64,
    on: impl Fn(f64, f64) -> P,
    normal: P,
) -> Specimen {
    let (mut wood, mut leaves) = (Vec::new(), Vec::new());
    let mut walks: Vec<(f64, f64, f64, u32, u32)> = starts
        .iter()
        .enumerate()
        .map(|(i, &(u, v))| (u, v, heading, steps, i as u32))
        .collect();
    let mut next = 0;
    while next < walks.len() {
        let (mut u, mut v, mut way, left, id) = walks[next];
        next += 1;
        let mut path = vec![on(u, v)];
        for i in 0..left {
            way += between(seed, id, i, (-0.6, 0.6));
            way = lerp(way, heading, 0.2);
            u += 0.3 * way.cos();
            v += 0.3 * way.sin();
            path.push(on(u, v));
            if chance(seed, id + 1000, i) < 0.11 && left - i > 5 && walks.len() < 240 {
                let turn = if chance(seed, id + 2000, i) < 0.5 {
                    -1.0
                } else {
                    1.0
                };
                walks.push((u, v, way + turn, (left - i) * 2 / 3, walks.len() as u32));
            }
        }
        vine_along(
            &mut wood,
            &mut leaves,
            seed + u64::from(id),
            &path,
            normal,
            0.22,
            0.05,
        );
    }
    wood.extend(leaves);
    plant([0.0; 3], seed, wood)
}

/// A kelp: a stalk from the bed to `length` with a blade at every step, lying along the surface
/// once it reaches `surface`.
pub fn kelp(anchor: P, seed: u64, length: f64, surface: f64) -> Specimen {
    let (mut wood, mut blades) = (Vec::new(), Vec::new());
    let mut at = [0.0, 0.0, 0.0];
    let drift = between(seed, 0, 33, (-0.5, 0.5));
    let mut grown = 0.0;
    let mut i = 0;
    while grown < length {
        let up = at[2] < surface - 0.3;
        let step = 0.5;
        let way = if up {
            [
                0.14 * drift + 0.1 * (0.8 * grown).sin(),
                0.1 * (0.7 * grown + 2.0).cos(),
                step,
            ]
        } else {
            [step * drift.cos(), step * drift.sin(), 0.0]
        };
        let to = [at[0] + way[0], at[1] + way[1], at[2] + way[2]];
        wood.push(stem(at, to, (0.045, 0.045), KELP));
        let side = between(seed, i, 34, (0.0, std::f64::consts::TAU));
        let reach = between(seed, i, 35, (0.2, 0.5));
        let c = [
            to[0] + reach * side.cos(),
            to[1] + reach * side.sin(),
            to[2] - if up { 0.1 } else { 0.0 },
        ];
        blades.push(stem(to, c, (0.03, 0.12), KELP));
        blades.push(lump(c, [0.22, 0.22, 0.07], KELP));
        at = to;
        grown += step;
        i += 1;
    }
    wood.extend(blades);
    plant(anchor, seed, wood)
}

/// A tuft of seagrass: ribbons that lean one way with the water.
pub fn seagrass(anchor: P, seed: u64) -> Specimen {
    let mut prims = Vec::new();
    for k in 0..11 {
        let foot = [
            between(seed, k, 36, (-0.3, 0.3)),
            between(seed, k, 37, (-0.3, 0.3)),
            0.0,
        ];
        let long = between(seed, k, 38, (0.3, 0.75));
        let mid = [foot[0] + 0.12, foot[1], long * 0.65];
        let tip = [
            foot[0] + 0.4 * long + 0.15,
            foot[1] + between(seed, k, 39, (-0.15, 0.15)),
            long,
        ];
        prims.push(stem(foot, mid, (0.035, 0.03), SEAGRASS));
        prims.push(stem(mid, tip, (0.03, 0.02), SEAGRASS));
    }
    plant(anchor, seed, prims)
}
