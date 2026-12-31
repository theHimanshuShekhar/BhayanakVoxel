//! The World map in whole numbers: elevation, roughness and slope at a direction.

use super::Params;
use crate::fixed::{blend, mul_shift, ratio_q30, signed_mul};
use crate::world_map::{FACES, WorldMap};

fn unwarp_q30(q: u32) -> u32 {
    let n = (1_u64 << 30) + 3 * u64::from(q);
    ((n << 30).isqrt() - (1 << 30)) as u32
}

/// The map as the maths reads it: the World map's own texels, each rounded to one word as it is
/// read. A GPU pass is sent the same words.
pub(super) struct Texels<'a> {
    map: &'a WorldMap,
    log2: u32,
}

/// The four words about the cell last read, for [`Texels::lookup_at`]: a cache, so it changes no
/// result.
#[derive(Default)]
pub(super) struct Quad(Option<((usize, i32, i32), [i32; 4])>);

/// Elevation in 1/16 Voxel in the high 24 bits, roughness in 1/255 in the low 8.
pub(super) fn pack_texel([elevation, rough, _]: [f64; 3]) -> i32 {
    let elevation = (elevation * 16.0).round() as i32;
    assert!(
        (-(1 << 23)..1 << 23).contains(&elevation),
        "elevation does not fit"
    );
    (elevation << 8) | (rough * 255.0).round() as i32
}

impl<'a> Texels<'a> {
    pub fn new(map: &'a WorldMap) -> Texels<'a> {
        Texels {
            map,
            log2: map.size().trailing_zeros(),
        }
    }

    fn along(&self, num: i32, depth: u32) -> i32 {
        let ratio = ((u64::from(num.unsigned_abs()) << 30) / u64::from(depth)) as u32;
        let u = unwarp_q30(ratio) as i32;
        let signed = if num < 0 { -u } else { u };
        ((signed as u32).wrapping_add(1 << 30) >> (15 - self.log2)) as i32
    }

    /// The face of the direction `w` and the position on it in texels, Q16.
    pub fn place(&self, w: [i32; 3]) -> (usize, i32, i32) {
        let a = w.map(i32::abs);
        let axis = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let face = 2 * axis + usize::from(w[axis] < 0);
        let [_, u, v] = FACES[face];
        let dot = |axis: [i8; 3]| (0..3).map(|k| w[k] * i32::from(axis[k])).sum::<i32>();
        let depth = a[axis] as u32;
        (face, self.along(dot(u), depth), self.along(dot(v), depth))
    }

    /// The word of texel `(i, j)` of `face`, `i` and `j` from -1 to the size.
    fn word(&self, face: usize, i: i32, j: i32) -> i32 {
        pack_texel(self.map.fields_beyond(face, i, j))
    }

    /// (elevation in 1/256 Voxel, roughness in 1/(255 * 256)) at the direction `w`.
    pub fn lookup(&self, w: [i32; 3]) -> [i32; 2] {
        self.lookup_at(self.place(w), &mut Quad::default())
    }

    /// [`Texels::lookup`] at a [`Texels::place`], with the last cell's words kept in `kept`.
    pub fn lookup_at(&self, (face, x, y): (usize, i32, i32), kept: &mut Quad) -> [i32; 2] {
        let (x, y) = (x - 0x8000, y - 0x8000);
        let (tx, ty) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
        let (i, j) = (x >> 16, y >> 16);
        let [w00, w10, w01, w11] = match kept.0 {
            Some((at, words)) if at == (face, i, j) => words,
            _ => {
                let words = [(0, 0), (1, 0), (0, 1), (1, 1)]
                    .map(|(di, dj)| self.word(face, i + di, j + dj));
                kept.0 = Some(((face, i, j), words));
                words
            }
        };
        let pair =
            |f: fn(i32) -> i32| blend(blend(f(w00), f(w10), tx), blend(f(w01), f(w11), tx), ty);
        [pair(|w| (w >> 8) << 4), pair(|w| (w & 255) << 8)]
    }

    // ---- The slope of the ground, for the ridged layer's corner vectors ----------------------
    //
    // In a face's own frame (normal n, axes u and v) a texel centre is on the cube at
    // n + a u + b v, with (a, b) the map's quadratic warp of its coordinates. The slope as a
    // vector along the ground is then exactly (-(a p + b q), p, q), where p is the elevation's
    // change per unit of `a` along the ground: p = de/di * 3 |cube| size / (4 R (1 + |c_i|)).

    /// The cube coordinate of the centre of texel `i` in Q30 (beyond the face: past 1).
    fn coordinate_q30(&self, i: i32) -> i32 {
        (2 * i + 1 - (1 << self.log2)) << (30 - self.log2)
    }

    /// The slope at the centre of texel `(i, j)` inside `face`: a world vector in Q22.
    fn slope(&self, params: &Params, face: usize, i: i32, j: i32) -> [i32; 3] {
        let c = [self.coordinate_q30(i), self.coordinate_q30(j)];
        let [a, b] = c.map(warp_q30);
        let square = |x: i32| mul_shift(x.unsigned_abs(), x.unsigned_abs(), 30);
        let length = (u64::from((1 << 30) + square(a) + square(b)) << 30).isqrt() as u32;
        let elevation = |di, dj| self.word(face, i + di, j + dj) >> 8;
        let along = |d: i32, c: i32| {
            let ratio = ratio_q30(length, (1 << 30) + c.unsigned_abs());
            let m = mul_shift(params.slope_factor, ratio, 30);
            let size = mul_shift(d.unsigned_abs(), m, 14).min(1 << 28) as i32;
            if d < 0 { -size } else { size }
        };
        let p = along(elevation(1, 0) - elevation(-1, 0), c[0]);
        let q = along(elevation(0, 1) - elevation(0, -1), c[1]);
        let normal = -(signed_mul(a, p, 30) + signed_mul(b, q, 30));
        let [n, u, v] = FACES[face];
        std::array::from_fn(|k| {
            normal * i32::from(n[k]) + p * i32::from(u[k]) + q * i32::from(v[k])
        })
    }

    /// The slope at texel `(i, j)`, which may be one beyond the face's edge: the texel across
    /// it, and at a cube corner the mean of the three around it.
    fn slope_beyond(&self, params: &Params, face: usize, i: i32, j: i32) -> [i32; 3] {
        let last = (1_i32 << self.log2) - 1;
        let (ci, cj) = (i.clamp(0, last), j.clamp(0, last));
        // The texel across the edge: where the centre of the texel beyond it falls on the cube.
        let across = |i: i32, j: i32| {
            let [n, u, v] = FACES[face];
            let (a, b) = (
                warp_q30(self.coordinate_q30(i)),
                warp_q30(self.coordinate_q30(j)),
            );
            let w = std::array::from_fn(|k| {
                i32::from(n[k]) * (1 << 30) + i32::from(u[k]) * a + i32::from(v[k]) * b
            });
            let (face, x, y) = self.place(w);
            let (i, j) = ((x >> 16).clamp(0, last), (y >> 16).clamp(0, last));
            self.slope(params, face, i, j)
        };
        match (i != ci, j != cj) {
            (false, false) => self.slope(params, face, i, j),
            (true, false) => across(i, cj),
            (false, true) => across(ci, j),
            (true, true) => {
                let (a, b) = (across(i, cj), across(ci, j));
                let inner = self.slope(params, face, ci, cj);
                std::array::from_fn(|k| (inner[k] + a[k] + b[k]) / 3)
            }
        }
    }

    /// The elevation (1/256 Voxel) and the slope (Q22) at the direction `w`, bilinear.
    pub fn grain(&self, params: &Params, w: [i32; 3]) -> (i32, [i32; 3]) {
        let (face, x, y) = self.place(w);
        let (x, y) = (x - 0x8000, y - 0x8000);
        let (tx, ty) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
        let (i, j) = (x >> 16, y >> 16);
        let s: [[i32; 3]; 4] = std::array::from_fn(|n| {
            self.slope_beyond(params, face, i + (n & 1) as i32, j + (n >> 1) as i32)
        });
        let slope = std::array::from_fn(|k| {
            blend(blend(s[0][k], s[1][k], tx), blend(s[2][k], s[3][k], tx), ty)
        });
        (self.lookup(w)[0], slope)
    }
}

/// The map's quadratic warp t (2 + |t|) / 3 in Q30.
fn warp_q30(c: i32) -> i32 {
    let t = c.unsigned_abs();
    let size = (mul_shift(t, (1 << 31) + t, 30) / 3) as i32;
    if c < 0 { -size } else { size }
}
