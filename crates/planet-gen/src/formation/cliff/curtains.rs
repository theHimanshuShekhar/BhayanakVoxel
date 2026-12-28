//! The curtains of a leaning cliff (#530): where its cords hang, and the skin on its face.
//!
//! - **Cords** hang in bunches with gaps: from the outer edge of the lip, free in the air over the
//!   face that is drawn back under it, and from the top edge down the face. Each is up to 15 m,
//!   and stops at the first rock under it. They are laid out in the slab's own frame when a brick
//!   first asks, and kept with the slab: nothing is kept in the Plants' cube cache.
//! - **The skin** is on the face's rock below the top soil, thickest under the lip, in the shade.

use super::{LIP_FROM, ROUGH, ROUGH_CELL, ROUGH_SALT, Slab, unit, v};
use crate::formation::Shape;
use crate::vines::{self, STRAND_MAX_LEVEL, STRAND_REACH, Strand};
use crate::{hash, value_noise};

/// The farthest a cord can be out of the rock of its slab: the lip that it hangs from, and the
/// face's lean over its drop. What a box is grown by to find the slabs whose cords are in it.
pub(crate) const CURTAIN_MARGIN: f64 = v(16.0);

/// The distance between two cords, along the cliff.
const SPACE: f64 = v(0.45);
/// The length of cliff that has one bunch of cords, or a gap.
const BUNCH: f64 = v(3.2);
/// The share of the lengths of cliff that have a bunch, at a Biome's full `vines`.
const BUNCHES: f64 = 0.7;
/// The share of a bunch's places that have a cord.
const CORDS: f64 = 0.8;
/// The shortest cord that is hung, and the longest.
const LENGTHS: (f64, f64) = (v(1.0), v(15.0));
/// The share of the face's rock under the skin, at a Biome's full `vines`, and how much more
/// under the lip.
const FACE_SHARE: f64 = 0.55;
const SHADE: f64 = 0.2;
/// How deep the skin is from the face.
const SKIN: f64 = v(0.2);

/// One cord, in the slab's frame: `x` along, its top at `top` over the fitted ground, `z`
/// downhill, straight down for `length`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Cord {
    x: f32,
    top: f32,
    z: f32,
    length: f32,
    at: i32,
    lead: bool,
}

impl Slab {
    fn place(&self, t: f64, x: f64, z: f64) -> [f64; 3] {
        let up = t + self.ground(x);
        std::array::from_fn(|a| {
            self.anchor[a] + self.up[a] * up + self.along[a] * x + self.downhill[a] * z
        })
    }

    /// How far the rough face juts out of the slope at the height `t`, `x` along: a point is rock
    /// where its `u` is under this (see [`Shape::covers`]).
    fn face_u(&self, seed: u64, t: f64, x: f64) -> f64 {
        let end = self.end_bound(t, x);
        if end <= 0.0 {
            return f64::NEG_INFINITY;
        }
        let face = self
            .broken(seed, t, x)
            .min(Slab::sunk(self.envelope(t), end));
        let under = self.place(t, x, -t / self.steepness);
        let rough = value_noise(
            seed ^ ROUGH_SALT,
            under.map(|c| c.floor() as i32),
            ROUGH_CELL,
            &mut None,
        );
        face + ROUGH * rough
    }

    /// Whether the skin covers the face's rock at `point`, `None` where `point` is not near a
    /// face that takes it.
    pub(super) fn skin(&self, seed: u64, point: [f64; 3], sea: f64, size: f64) -> bool {
        let local = self.fitted(point);
        let [t, x, _] = local;
        let behind = self.face_u(seed, t, x) - self.out(local);
        if behind > SKIN.max(size) {
            return false;
        }
        let shade = if self.lip > v(1.0) && t < LIP_FROM * self.column(x).0 {
            SHADE
        } else {
            0.0
        };
        vines::covered(seed, point, sea, size, self.vines * (FACE_SHARE + shade))
    }

    pub(crate) fn cords(&self, seed: u64) -> &[Cord] {
        self.cords.get_or_init(|| self.hang(seed))
    }

    /// Where the cords hang, in the order of `x`.
    fn hang(&self, seed: u64) -> Box<[Cord]> {
        let mut cords: Vec<Cord> = Vec::new();
        if self.vines <= 0.0 {
            return cords.into_boxed_slice();
        }
        let span = self.half_length + self.widen;
        let places = (span / SPACE) as i32;
        let mut led = i32::MIN;
        for i in -places..places {
            let draw = |k: i32| unit(self.salt, [i, k, 70]);
            let x = (f64::from(i) + 0.8 * draw(0)) * SPACE;
            let bunch = (x / BUNCH).floor() as i32;
            if unit(self.salt, [bunch, 0, 71]) >= BUNCHES * self.vines || draw(1) >= CORDS {
                continue;
            }
            let (crest, _) = self.column(x);
            // From the lip's outer edge, where the face under it is drawn back.
            let lip = (self.lip > v(1.0)).then(|| {
                let t = LIP_FROM * crest;
                let out = self.face_u(seed, t + v(0.2), x);
                let under = self.face_u(seed, t - v(0.5), x);
                (out - under > v(0.8)).then_some((t, out - v(0.15)))
            });
            let (t, u) = match lip.flatten() {
                Some(lip) if draw(2) < 0.65 => lip,
                // From the top edge, down the face.
                _ => {
                    let t = crest - v(0.3);
                    (t, self.face_u(seed, t, x) + v(0.15))
                }
            };
            // In the hill: the slab's end, sunk into the slope.
            if u < v(0.6) {
                continue;
            }
            let z = u - t / self.steepness;
            let top = t + v(0.15);
            // Each bunch has its own longest, and most of its cords are well under it.
            let longest = 0.3 + 0.7 * unit(self.salt, [bunch, 1, 71]);
            let mut length = LENGTHS.0 + (LENGTHS.1 - LENGTHS.0) * longest * draw(3);
            // Down to the first rock or the slope.
            let mut s = v(0.8);
            while s < length {
                let t = top - s;
                if z + t / self.steepness <= 0.0 || self.face_u(seed, t, x) > z + t / self.steepness
                {
                    length = s - v(0.2);
                    break;
                }
                s += v(0.4);
            }
            if length < LENGTHS.0 {
                continue;
            }
            cords.push(Cord {
                x: x as f32,
                top: top as f32,
                z: z as f32,
                length: length as f32,
                at: i,
                lead: std::mem::replace(&mut led, bunch) != bunch,
            });
        }
        cords.into_boxed_slice()
    }

    /// Calls `visit` for each cord that may have a Voxel `size` wide in the box from `low` to
    /// `high`.
    pub(super) fn strands_in(
        &self,
        seed: u64,
        low: [f64; 3],
        high: [f64; 3],
        size: f64,
        visit: &mut dyn FnMut(&Strand),
    ) {
        if self.vines <= 0.0
            || size > f64::from(1u32 << STRAND_MAX_LEVEL)
            || !self.reaches(low, high, CURTAIN_MARGIN)
        {
            return;
        }
        let (middle, half) = crate::formation::middle_and_half_diagonal(low, high);
        let r = half + STRAND_REACH + size;
        let [t, x, z] = self.local(middle);
        let cords = self.cords(seed);
        let from = cords.partition_point(|c| f64::from(c.x) < x - r);
        for cord in cords[from..].iter().take_while(|c| f64::from(c.x) <= x + r) {
            let (cx, cz) = (f64::from(cord.x), f64::from(cord.z));
            let top = f64::from(cord.top) + self.ground(cx);
            if (z - cz).abs() > r || t - r > top || t + r < top - f64::from(cord.length) {
                continue;
            }
            let strand = Strand {
                top: self.place(f64::from(cord.top), cx, cz),
                down: self.up.map(|c| -c),
                side: [self.along, self.downhill],
                length: f64::from(cord.length),
                seed: hash(self.salt, [cord.at, 0, 72]),
                lead: cord.lead,
            };
            if strand.may_be_in(low, high) {
                visit(&strand);
            }
        }
    }
}
