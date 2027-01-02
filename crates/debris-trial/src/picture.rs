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
            let at = (y as usize * 3 * WIDE + self.left + x as usize) * 3;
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

/// Writes three panels to `path`: standing, half-way and at rest, seen from the side of the way
/// that the tree is pushed. Brown is wood, green is leaves, red is the collision shape and black
/// the ground.
pub fn draw(
    path: &std::path::Path,
    field: &Field,
    body: &Falling,
    points: &[Point],
    half: Pose,
    end: Pose,
) {
    let along = direction(body.way);
    let height = points.iter().map(|p| p.at.y).fold(2.0f32, f32::max);
    let spread = points
        .iter()
        .map(|p| p.at.dot(along).abs())
        .fold(2.0f32, f32::max);
    // From behind the stump to past the top of the tree when it lies.
    let (low, high) = (-spread - 1.0, height + 2.0);
    let scale = (WIDE as f32 / (high - low)).min(HIGH as f32 / (height * 1.35));
    let mut pixels = vec![255u8; 3 * WIDE * HIGH * 3];
    let standing = Pose::IDENTITY;
    for (k, pose) in [standing, half, end].into_iter().enumerate() {
        // A body starts at its offset.
        let pose = if k == 0 {
            Pose::from_parts(body.offset, Rotation::IDENTITY)
        } else {
            pose
        };
        let mut panel = Panel {
            pixels: &mut pixels,
            left: k * WIDE,
            from: (body.offset.dot(along) + low, body.offset.y - height * 0.25),
            scale,
            along,
        };
        let stride = (points.len() / 300_000).max(1);
        for leaf in [true, false] {
            for p in points.iter().step_by(stride).filter(|p| p.leaf == leaf) {
                let (x, y) = panel.place(pose.rotation * p.at + pose.translation);
                panel.dot(x, y, if leaf { [110, 175, 90] } else { [120, 80, 45] });
            }
        }
        // The ground under the middle line.
        for x in 0..WIDE {
            let u = panel.from.0 + x as f32 / scale;
            let p = along * u;
            let flat = (
                p.x + body.offset.x - along.x * body.offset.dot(along),
                p.z + body.offset.z - along.z * body.offset.dot(along),
            );
            let y = HIGH as f32 - (field.height(flat.0, flat.1) - panel.from.1) * scale;
            panel.dot(x as f32, y, [0, 0, 0]);
            panel.dot(x as f32, y + 1.0, [0, 0, 0]);
        }
        let stump = (crate::scene::CUT_AT / crate::scene::M) as f32;
        let side: Vec<Vector> = [(-1.0, 0.0), (1.0, 0.0), (1.0, stump), (-1.0, stump)]
            .map(|(s, y)| body.offset + along * (s * body.trunk) + Vector::Y * y)
            .to_vec();
        panel.outline(&side, [0, 0, 0]);
        for part in &body.parts {
            panel.part(part, pose, [220, 30, 30]);
        }
        for y in 0..HIGH {
            panel.dot(0.0, y as f32, [160, 160, 160]);
        }
    }
    let file = std::io::BufWriter::new(std::fs::File::create(path).expect("the picture's file"));
    let mut png = png::Encoder::new(file, (3 * WIDE) as u32, HIGH as u32);
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .expect("a header")
        .write_image_data(&pixels)
        .expect("the picture");
}
