//! Side views drawn on the CPU: a felled tree standing, half-way down and at rest, with the
//! collision shape over its Voxels.

use crate::fall::{Falling, Point, direction};
use crate::shapes::{Field, Part};
use rapier3d::prelude::*;

const WIDE: usize = 720;
const HIGH: usize = 640;

struct Panel<'a> {
    pixels: &'a mut [u8],
    left: usize,
    top: usize,
    /// Metres at the left and bottom edges, and pixels a metre.
    from: (f32, f32),
    scale: f32,
    /// The picture's right.
    along: Vector,
}

impl Panel<'_> {
    fn place(&self, p: Vector) -> (f32, f32) {
        (
            (p.dot(self.along) - self.from.0) * self.scale,
            HIGH as f32 - (p.y - self.from.1) * self.scale,
        )
    }

    fn dot(&mut self, x: f32, y: f32, colour: [u8; 3]) {
        if x >= 0.0 && y >= 0.0 && (x as usize) < WIDE && (y as usize) < HIGH {
            let at = ((self.top + y as usize) * 3 * WIDE + self.left + x as usize) * 3;
            self.pixels[at..at + 3].copy_from_slice(&colour);
        }
    }

    fn line(&mut self, a: (f32, f32), b: (f32, f32), colour: [u8; 3]) {
        let steps = (b.0 - a.0).abs().max((b.1 - a.1).abs()).ceil().max(1.0) as usize;
        for i in 0..=steps.min(4 * WIDE) {
            let t = i as f32 / steps as f32;
            self.dot(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, colour);
        }
    }

    /// The outline of the smallest convex shape round the points.
    fn outline(&mut self, points: &[Vector], colour: [u8; 3]) {
        let mut p: Vec<(f32, f32)> = points.iter().map(|&p| self.place(p)).collect();
        p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let turns = |o: (f32, f32), a: (f32, f32), b: (f32, f32)| {
            (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
        };
        let mut round: Vec<(f32, f32)> = Vec::new();
        for pass in 0..2 {
            let start = round.len();
            for k in 0..p.len() {
                let q = if pass == 0 { p[k] } else { p[p.len() - 1 - k] };
                while round.len() >= start + 2
                    && turns(round[round.len() - 2], round[round.len() - 1], q) <= 0.0
                {
                    round.pop();
                }
                round.push(q);
            }
            round.pop();
        }
        for k in 0..round.len() {
            self.line(round[k], round[(k + 1) % round.len()], colour);
        }
    }

    fn part(&mut self, part: &Part, pose: Pose, colour: [u8; 3]) {
        let moved = |p: Vector| pose.rotation * p + pose.translation;
        match part {
            Part::Capsule { a, b, r } => {
                let (a, b) = (self.place(moved(*a)), self.place(moved(*b)));
                let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                let long = (dx * dx + dy * dy).sqrt().max(1e-3);
                let r = r * self.scale;
                let (ox, oy) = (-dy / long * r, dx / long * r);
                self.line((a.0 + ox, a.1 + oy), (b.0 + ox, b.1 + oy), colour);
                self.line((a.0 - ox, a.1 - oy), (b.0 - ox, b.1 - oy), colour);
                for end in [a, b] {
                    for i in 0..24 {
                        let t = i as f32 * std::f32::consts::TAU / 24.0;
                        self.dot(end.0 + r * t.cos(), end.1 + r * t.sin(), colour);
                    }
                }
            }
            Part::Box { centre, turn, half } => {
                let corners: Vec<Vector> = (0..8)
                    .map(|i| {
                        let way = |bit: u32| if i >> bit & 1 == 0 { -1.0 } else { 1.0 };
                        moved(*centre + *turn * (*half * Vector::new(way(0), way(1), way(2))))
                    })
                    .collect();
                self.outline(&corners, colour);
            }
            Part::Hull { points } => {
                let moved: Vec<Vector> = points.iter().map(|&p| moved(p)).collect();
                self.outline(&moved, colour);
            }
        }
    }
}

/// One pose's Voxels, moved.
fn posed(points: &[Point], pose: Pose) -> Vec<(Vector, bool)> {
    let stride = (points.len() / 300_000).max(1);
    points
        .iter()
        .step_by(stride)
        .map(|p| (pose.rotation * p.at + pose.translation, p.leaf))
        .collect()
}

/// Writes six panels to `path`: standing, half-way and at rest; the upper row from the side of
/// the way that the tree is pushed, the lower row from the end of it. A view flattens the third
/// direction, so the ground is a band from its lowest to its highest under the tree's whole depth,
/// with the ground under the view's middle line in black. Brown is wood and green is leaves; a
/// Voxel below the ground straight under it is blue. Red is the collision shape.
pub fn draw(
    path: &std::path::Path,
    field: &Field,
    body: &Falling,
    points: &[Point],
    half: Pose,
    end: Pose,
) {
    let push = direction(body.way);
    let side = Vector::Y.cross(push);
    // A body starts at its offset.
    let poses = [Pose::from_parts(body.offset, Rotation::IDENTITY), half, end];
    let clouds: Vec<Vec<(Vector, bool)>> = poses.iter().map(|&p| posed(points, p)).collect();
    // The ranges of the three directions over all poses, from the stump.
    let range = |way: Vector| {
        clouds
            .iter()
            .flatten()
            .map(|(p, _)| (*p - body.offset).dot(way))
            .fold((-2.0f32, 2.0f32), |(a, b), v| (a.min(v), b.max(v)))
    };
    let (low, high) = range(Vector::Y);
    let mut pixels = vec![255u8; 3 * WIDE * 2 * HIGH * 3];
    for (row, (along, deep)) in [(push, side), (side, push)].into_iter().enumerate() {
        let (left, right) = range(along);
        let (near, far) = range(deep);
        let scale = (WIDE as f32 / (right - left + 2.0)).min(HIGH as f32 / (high - low + 3.0));
        for (k, pose) in poses.into_iter().enumerate() {
            let mut panel = Panel {
                pixels: &mut pixels,
                left: k * WIDE,
                top: row * HIGH,
                from: (
                    body.offset.dot(along) + left - 1.0,
                    body.offset.y + low - 2.0,
                ),
                scale,
                along,
            };
            // The ground at `u` along the view and `w` into it, both from the stump.
            let ground = |u: f32, w: f32| {
                let at = body.offset + along * u + deep * w;
                field.height(at.x, at.z)
            };
            for x in 0..WIDE {
                let u = left - 1.0 + x as f32 / scale;
                let (mut lowest, mut highest) = (f32::MAX, f32::MIN);
                for i in 0..=64 {
                    let h = ground(u, near + (far - near) * i as f32 / 64.0);
                    (lowest, highest) = (lowest.min(h), highest.max(h));
                }
                let floor = panel.from.1;
                let row_of = move |h: f32| HIGH as f32 - (h - floor) * scale;
                let (top, bottom) = (row_of(highest), row_of(lowest));
                let mut y = top.max(0.0);
                while y <= bottom.min(HIGH as f32 - 1.0) {
                    panel.dot(x as f32, y, [226, 210, 180]);
                    y += 1.0;
                }
                panel.dot(x as f32, top, [150, 125, 85]);
                panel.dot(x as f32, bottom, [150, 125, 85]);
                let middle = row_of(ground(u, 0.0));
                panel.dot(x as f32, middle, [0, 0, 0]);
                panel.dot(x as f32, middle + 1.0, [0, 0, 0]);
            }
            for leaf in [true, false] {
                for &(p, _) in clouds[k].iter().filter(|c| c.1 == leaf) {
                    let (x, y) = panel.place(p);
                    let colour = if p.y < field.height(p.x, p.z) - 0.05 {
                        [40, 90, 230]
                    } else if leaf {
                        [110, 175, 90]
                    } else {
                        [120, 80, 45]
                    };
                    panel.dot(x, y, colour);
                }
            }
            let stump = (crate::scene::CUT_AT / crate::scene::M) as f32;
            let outline: Vec<Vector> = [(-1.0, 0.0), (1.0, 0.0), (1.0, stump), (-1.0, stump)]
                .map(|(s, y)| body.offset + along * (s * body.trunk) + Vector::Y * y)
                .to_vec();
            panel.outline(&outline, [0, 0, 0]);
            for part in &body.parts {
                panel.part(part, pose, [220, 30, 30]);
            }
            for y in 0..HIGH {
                panel.dot(0.0, y as f32, [160, 160, 160]);
            }
            for x in 0..WIDE {
                panel.dot(x as f32, 0.0, [160, 160, 160]);
            }
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).expect("the picture's file"));
    let mut png = png::Encoder::new(file, (3 * WIDE) as u32, (2 * HIGH) as u32);
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .expect("a header")
        .write_image_data(&pixels)
        .expect("the picture");
}
