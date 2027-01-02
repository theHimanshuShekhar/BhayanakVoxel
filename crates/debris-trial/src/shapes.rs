//! Coarse collision shapes for a felled tree, its mass from the 5 cm Voxels, and the ground.
//!
//! All of the physics is in the tree's own frame, in metres: x along the frame's first side, y
//! up, z against the second side, with the anchor at the origin.

use crate::grid::*;
use crate::scene::{CUT_AT, CUT_THICK, M};
use planet_gen::planet::{Planet, ProtoTree};
use rapier3d::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

/// The mass of a leaf Voxel, which is the unit of weight: 25 kg/m³, mostly air.
const LEAF_KG: f64 = 25.0 / (M * M * M);
/// A wood Voxel weighs 20 of them: 500 kg/m³.
const WOOD: i64 = 20;

pub fn origin(frame: &Frame) -> [i32; 3] {
    frame.anchor.map(|c| c.floor() as i32)
}

/// A point in world Voxels (a Voxel `v` fills `v ..= v + 1`) in the physics frame.
pub fn to_local(frame: &Frame, p: [f64; 3]) -> Vector {
    let d: [f64; 3] = std::array::from_fn(|a| p[a] - frame.anchor[a]);
    Vector::new(
        (dot(d, frame.side[0]) / M) as f32,
        (dot(d, frame.up) / M) as f32,
        (-dot(d, frame.side[1]) / M) as f32,
    )
}

pub fn to_world(frame: &Frame, p: Vector) -> [f64; 3] {
    frame.point([f64::from(p.x) * M, -f64::from(p.z) * M, f64::from(p.y) * M])
}

/// The turn from the world's axes to the physics frame's.
fn turn(frame: &Frame) -> Rotation {
    let column = |a: usize| {
        Vector::new(
            frame.side[0][a] as f32,
            frame.up[a] as f32,
            -frame.side[1][a] as f32,
        )
    };
    Rotation::from_mat3(&Matrix::from_cols(column(0), column(1), column(2))).normalize()
}

/// Sums over a body's Voxels, in whole numbers, so the order of adding cannot change them.
/// Places are whole Voxels from [`origin`].
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Sums {
    pub wood: i64,
    pub leaf: i64,
    weight: i64,
    first: [i64; 3],
    /// xx, yy, zz, xy, xz, yz.
    second: [i64; 6],
}

impl Sums {
    /// Adds the Voxel `v`, or takes it away with `sign` -1.
    pub fn add(&mut self, v: [i32; 3], origin: [i32; 3], leaf: bool, sign: i64) {
        let d: [i64; 3] = std::array::from_fn(|a| i64::from(v[a] - origin[a]));
        let w = if leaf { sign } else { sign * WOOD };
        if leaf {
            self.leaf += sign;
        } else {
            self.wood += sign;
        }
        self.weight += w;
        for a in 0..3 {
            self.first[a] += w * d[a];
            self.second[a] += w * d[a] * d[a];
        }
        self.second[3] += w * d[0] * d[1];
        self.second[4] += w * d[0] * d[2];
        self.second[5] += w * d[1] * d[2];
    }

    pub fn join(&mut self, o: &Sums) {
        self.wood += o.wood;
        self.leaf += o.leaf;
        self.weight += o.weight;
        for a in 0..3 {
            self.first[a] += o.first[a];
        }
        for a in 0..6 {
            self.second[a] += o.second[a];
        }
    }

    pub fn kg(&self) -> f64 {
        self.weight as f64 * LEAF_KG
    }

    /// The mass, centre of mass and inertia in the physics frame.
    pub fn mass(&self, frame: &Frame) -> MassProperties {
        let w = self.weight as f64;
        let mean = self.first.map(|s| s as f64 / w);
        let o = origin(frame);
        // A Voxel's middle is half a Voxel in.
        let com = to_local(
            frame,
            std::array::from_fn(|a| f64::from(o[a]) + mean[a] + 0.5),
        );
        let c = |k: usize, a: usize, b: usize| self.second[k] as f64 / w - mean[a] * mean[b];
        let spread = [
            [c(0, 0, 0), c(3, 0, 1), c(4, 0, 2)],
            [c(3, 0, 1), c(1, 1, 1), c(5, 1, 2)],
            [c(4, 0, 2), c(5, 1, 2), c(2, 2, 2)],
        ];
        let rows = [frame.side[0], frame.up, frame.side[1].map(|v| -v)];
        let turned: [[f64; 3]; 3] = std::array::from_fn(|i| {
            std::array::from_fn(|j| {
                let mut sum = 0.0;
                for a in 0..3 {
                    for b in 0..3 {
                        sum += rows[i][a] * spread[a][b] * rows[j][b];
                    }
                }
                sum / (M * M)
            })
        });
        let kg = self.kg();
        let trace = turned[0][0] + turned[1][1] + turned[2][2];
        // Each Voxel is a small cube with an inertia of its own.
        let cube = 1.0 / (M * M) / 6.0;
        let column = |j: usize| {
            let v: [f64; 3] = std::array::from_fn(|i| {
                let own = if i == j { trace + cube } else { 0.0 };
                kg * (own - turned[i][j])
            });
            Vector::new(v[0] as f32, v[1] as f32, v[2] as f32)
        };
        MassProperties::with_inertia_matrix(
            com,
            kg as f32,
            Matrix::from_cols(column(0), column(1), column(2)),
        )
    }
}

#[derive(Clone, Debug)]
pub enum Part {
    Capsule {
        a: Vector,
        b: Vector,
        r: f32,
    },
    Box {
        centre: Vector,
        turn: Rotation,
        half: Vector,
    },
    Hull {
        points: Vec<Vector>,
    },
}

impl Part {
    fn shape(&self) -> Option<(Pose, SharedShape)> {
        Some(match self {
            Part::Capsule { a, b, r } => (Pose::IDENTITY, SharedShape::capsule(*a, *b, *r)),
            Part::Box { centre, turn, half } => (
                Pose::from_parts(*centre, *turn),
                SharedShape::cuboid(half.x, half.y, half.z),
            ),
            Part::Hull { points } => (Pose::IDENTITY, SharedShape::convex_hull(points)?),
        })
    }
}

/// One collider of all the parts. It has no mass of its own: the body's is from its Voxels.
pub fn collider(parts: &[Part]) -> Collider {
    ColliderBuilder::compound(parts.iter().filter_map(Part::shape).collect())
        .density(0.0)
        .build()
}

/// (a) A capsule, or a box of the same cross-section, for each limb of wood whose thicker end is
/// at least `least` Voxels in radius, cut off at the cut.
pub fn limbs(tree: &ProtoTree, frame: &Frame, least: f64, boxes: bool) -> Vec<Part> {
    let mut out = Vec::new();
    // The generator samples a Voxel at its low corner, half a Voxel from its middle.
    let half = |p: [f64; 3]| to_local(frame, p.map(|c| c + 0.5));
    for l in tree.limbs() {
        if l.ra.max(l.rb) < least {
            continue;
        }
        let r = (((l.ra + l.rb) / 2.0) / M).max(0.02) as f32;
        let (mut a, mut b) = (half(l.a), half(l.b));
        // So that no part of the shape's end reaches down into the stump: a capsule's end is
        // round, and a tilted box's end has corners below its middle.
        let lean = (1.0 - (b - a).normalize_or_zero().y.powi(2))
            .max(0.0)
            .sqrt();
        let under = if boxes {
            r * 0.886 * std::f32::consts::SQRT_2 * lean
        } else {
            r
        };
        let floor = ((CUT_AT + CUT_THICK) / M) as f32 + under;
        if a.y.max(b.y) <= floor {
            continue;
        }
        if a.y < floor {
            a += (b - a) * ((floor - a.y) / (b.y - a.y));
        }
        if b.y < floor {
            b += (a - b) * ((floor - b.y) / (a.y - b.y));
        }
        let along = b - a;
        let length = along.length();
        if boxes {
            if length < 1e-3 {
                continue;
            }
            // The same area across as the circle.
            let side = r * 0.886;
            out.push(Part::Box {
                centre: (a + b) * 0.5,
                turn: Rotation::from_rotation_arc(Vector::Y, along / length),
                half: Vector::new(side, length * 0.5, side),
            });
        } else {
            out.push(Part::Capsule { a, b, r });
        }
    }
    out
}

/// (d) Convex pieces round the butt: what the round ends of the capsules leave bare, where the
/// root flare stands wider than the trunk. The wood from the cut up to as high as the butt is
/// wide (`wide` metres round the axis), and only what stands over the ground, so that no piece
/// starts inside a slope.
pub fn butt(wood: &[[i32; 3]], frame: &Frame, wide: f32, ground: Option<&Field>) -> Vec<Part> {
    let low = ((CUT_AT + CUT_THICK) / M) as f32;
    let kept: Vec<[i32; 3]> = wood
        .iter()
        .copied()
        .filter(|v| {
            let p = to_local(frame, v.map(|c| f64::from(c) + 0.5));
            p.y >= low
                && p.y < low + wide.max(0.5)
                && p.x.hypot(p.z) <= wide + 0.1
                && ground.is_none_or(|g| p.y - 0.5 / M as f32 >= g.height(p.x, p.z))
        })
        .collect();
    if kept.is_empty() {
        return Vec::new();
    }
    // One slab: higher than any height asked for above.
    hulls(&kept, frame, 1e4)
}

/// (b) Cells of `cell` Voxels that hold at least `least` wood Voxels, merged into boxes along x,
/// then y, then z. A cell that reaches down into the stump (`stump` metres round the axis) is left
/// out: it would jam the fall.
pub fn cell_boxes(
    wood: &[[i32; 3]],
    frame: &Frame,
    cell: i32,
    least: u32,
    stump: f32,
) -> Vec<Part> {
    let o = origin(frame);
    let mut count: BTreeMap<[i32; 3], u32> = BTreeMap::new();
    for v in wood {
        let c: [i32; 3] = std::array::from_fn(|a| (v[a] - o[a]).div_euclid(cell));
        *count.entry([c[2], c[1], c[0]]).or_default() += 1;
    }
    // Held as (z, y, x), so the least is the next in z, y, x order.
    let mut left: BTreeSet<[i32; 3]> = count
        .into_iter()
        .filter(|&(_, n)| n >= least)
        .map(|(c, _)| c)
        .filter(|&[z, y, x]| {
            let centre = std::array::from_fn(|a| {
                f64::from(o[a]) + (f64::from([x, y, z][a]) + 0.5) * f64::from(cell)
            });
            let at = to_local(frame, centre);
            // How far the tilted cell reaches below its middle.
            let reach = (frame.up.iter().map(|u| u.abs()).sum::<f64>() * f64::from(cell)
                / (2.0 * M)) as f32;
            at.y - reach >= (CUT_AT / M) as f32 || at.x.hypot(at.z) > stump + reach
        })
        .collect();
    let turned = turn(frame);
    let mut out = Vec::new();
    while let Some([z, y, x]) = left.first().copied() {
        let mut end = [z + 1, y + 1, x + 1];
        while left.contains(&[z, y, end[2]]) {
            end[2] += 1;
        }
        while (x..end[2]).all(|i| left.contains(&[z, end[1], i])) {
            end[1] += 1;
        }
        while (y..end[1]).all(|j| (x..end[2]).all(|i| left.contains(&[end[0], j, i]))) {
            end[0] += 1;
        }
        for k in z..end[0] {
            for j in y..end[1] {
                for i in x..end[2] {
                    left.remove(&[k, j, i]);
                }
            }
        }
        let low = [x, y, z];
        let high = [end[2], end[1], end[0]];
        let centre =
            std::array::from_fn(|a| f64::from(o[a]) + f64::from((low[a] + high[a]) * cell) / 2.0);
        let size: [f32; 3] =
            std::array::from_fn(|a| ((high[a] - low[a]) * cell) as f32 / (2.0 * M as f32));
        out.push(Part::Box {
            centre: to_local(frame, centre),
            turn: turned,
            half: Vector::new(size[0], size[1], size[2]),
        });
    }
    out
}

/// (c) A convex hull round the wood in each quarter of each slab `slab` metres high, from its
/// farthest Voxels in 64 directions.
pub fn hulls(wood: &[[i32; 3]], frame: &Frame, slab: f32) -> Vec<Part> {
    // Directions spread evenly over the sphere.
    let ways: Vec<Vector> = (0..64)
        .map(|i| {
            let y = 1.0 - (i as f32 + 0.5) / 32.0;
            let r = (1.0 - y * y).sqrt();
            let a = i as f32 * 2.399_963;
            Vector::new(r * a.cos(), y, r * a.sin())
        })
        .collect();
    let mut groups: BTreeMap<(i32, bool, bool), Vec<(f32, Vector)>> = BTreeMap::new();
    for v in wood {
        let p = to_local(frame, v.map(|c| f64::from(c) + 0.5));
        let key = ((p.y / slab).floor() as i32, p.x >= 0.0, p.z >= 0.0);
        let far = groups
            .entry(key)
            .or_insert_with(|| vec![(f32::MIN, Vector::ZERO); ways.len()]);
        for (best, way) in far.iter_mut().zip(&ways) {
            let d = p.dot(*way);
            if d > best.0 {
                *best = (d, p);
            }
        }
    }
    groups
        .into_values()
        .map(|far| {
            let mut points: Vec<Vector> = Vec::new();
            for (k, (_, p)) in far.iter().enumerate() {
                // The corners of the Voxel, outward.
                let w = ways[k];
                let out =
                    *p + Vector::new(w.x.signum(), w.y.signum(), w.z.signum()) * (0.5 / M as f32);
                points.push(out);
            }
            Part::Hull { points }
        })
        .collect()
}

/// The ground near a tree as a height-map, from the generator's terrain height.
pub struct Field {
    /// Metres, by row (z) within column (x), as parry wants them.
    heights: Vec<f32>,
    side: usize,
    half: f32,
}

impl Field {
    pub fn new(planet: &Planet, frame: &Frame, half: f32, cell: f32, threads: usize) -> Field {
        let side = (2.0 * half / cell).ceil() as usize + 1;
        let heights = machine::par_pieces(side, threads, |j| {
            (0..side)
                .map(|i| {
                    let at = |k: usize| -half + 2.0 * half * k as f32 / (side - 1) as f32;
                    let q = to_world(frame, Vector::new(at(j), 0.0, at(i)));
                    let up = norm(q);
                    let radius = planet.sea_radius() + planet.ground_height(up);
                    to_local(frame, up.map(|c| c * radius)).y
                })
                .collect::<Vec<_>>()
        })
        .into_iter()
        .flatten()
        .collect();
        Field {
            heights,
            side,
            half,
        }
    }

    pub fn cells(&self) -> usize {
        (self.side - 1) * (self.side - 1)
    }

    /// The height under (x, z), between the four nearest points.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let place = |v: f32| {
            let f = ((v + self.half) / (2.0 * self.half)).clamp(0.0, 1.0) * (self.side - 1) as f32;
            let i = (f as usize).min(self.side - 2);
            (i, f - i as f32)
        };
        let ((j, fx), (i, fz)) = (place(x), place(z));
        let h = |j: usize, i: usize| self.heights[i + j * self.side];
        (h(j, i) * (1.0 - fz) + h(j, i + 1) * fz) * (1.0 - fx)
            + (h(j + 1, i) * (1.0 - fz) + h(j + 1, i + 1) * fz) * fx
    }

    pub fn collider(&self) -> Collider {
        // Rows along z, columns along x.
        let heights = rapier3d::geometry::Array2::new(self.side, self.side, self.heights.clone());
        let across = 2.0 * self.half;
        ColliderBuilder::heightfield(heights, Vector::new(across, 1.0, across)).build()
    }
}
