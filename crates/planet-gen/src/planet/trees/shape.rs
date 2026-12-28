//! The solids that a Plant is made of, and the levels at which each is drawn.

use super::dead::Snag;
use super::*;

// ---- The shapes ---------------------------------------------------------------------------

/// One solid of a Plant, in the tree's local frame: Voxels along the frame's ahead, across and
/// up from the anchor. The coordinates are `f32` so that a tree's shapes stay small in the sites
/// cache (a tree reaches at most about 840 Voxels from its anchor, which an `f32` holds to a
/// ten-thousandth of a Voxel); the arithmetic that tests them is `f64` after the conversion.
#[derive(Clone, Copy, Debug)]
pub(super) enum Shape {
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
    /// A buttress (#525): a thin wall from the trunk's axis at [`FIN_FOOT`] out along `dir` for
    /// `length`, `height` above the foot and falling in a hollow curve to nothing, `half` its
    /// half thickness and `wave` how far it snakes to the side. The curve falls from `start` out
    /// along it, a giant's trunk, and the wall goes `dip` below the foot, into a slope.
    Fin {
        dir: [f32; 2],
        length: f32,
        height: f32,
        half: f32,
        wave: f32,
        start: f32,
        dip: f32,
    },
    /// A broken piece of a fallen giant (#528): a tapered log from `a` to `a + ab`, its radius
    /// `ra` there and `rb` at the far end, both ends snapped into splinters and its bark in
    /// ridges. Nothing of it is outside the capsule of the same numbers.
    Snapped {
        a: [f32; 3],
        ab: [f32; 3],
        ra: f32,
        rb: f32,
    },
    /// A piece of wood with a torn end (#527, `dead`).
    Snag(Snag),
}

/// The height of every buttress's foot, in Voxels on the trunk's axis: just under the anchor. It
/// is a constant and not a field, which keeps a [`Shape`] as small as a limb in the sites cache.
pub(super) const FIN_FOOT: f32 = (-EMBED * M) as f32;

pub(super) fn as_f32(l: [f64; 3]) -> [f32; 3] {
    l.map(|c| c as f32)
}

impl Shape {
    /// A sphere (centre, radius) in the tree's local frame that holds the shape at level 0.
    pub(super) fn sphere(&self) -> ([f64; 3], f64) {
        match *self {
            Shape::Snag(s) => s.sphere(),
            Shape::Limb { a, ab, ra, rb, .. } | Shape::Snapped { a, ab, ra, rb } => {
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
            Shape::Fin {
                dir,
                length,
                height,
                half,
                wave,
                dip,
                ..
            } => {
                let dir = dir.map(f64::from);
                let dip = f64::from(dip);
                let half_long = 0.5 * f64::from(length);
                let half_high = 0.5 * (f64::from(height) + dip);
                (
                    [
                        dir[0] * half_long,
                        dir[1] * half_long,
                        f64::from(FIN_FOOT) - dip + half_high,
                    ],
                    (half_long * half_long + half_high * half_high).sqrt()
                        + f64::from(half)
                        + f64::from(wave),
                )
            }
        }
    }
}

/// The level of a Voxel `size` Voxels wide, which is a power of two: the exponent of the `f64`.
pub(super) fn level_of(size: f64) -> u8 {
    let bits = size.max(1.0).to_bits();
    (((bits >> 52) & 0x7ff) as i64 - 1023).clamp(0, 31) as u8
}

/// The highest level at which a part `width` Voxels wide is at least 1/8 of a Voxel across (or
/// level 0, which always shows): the old width rule, kept for wood and for ground cover's leaves.
pub(super) fn band_for_width(width: f32) -> u8 {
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
    pub(super) fn new(shape: Shape, material: Material, leaf: bool, width: f64) -> Prim {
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
            trunk: false,
            rooted: false,
        }
    }

    /// The same prim with an explicit band of levels at which a leaf is drawn.
    pub(super) fn banded(mut self, (lo, hi): (u8, u8)) -> Prim {
        self.lo = lo;
        self.hi = hi;
        self
    }

    /// Whether the prim is there at `level`: a leaf by its band, wood by its width (1/8 of a
    /// Voxel, and always at level 0).
    pub(super) fn shows(&self, level: u8) -> bool {
        if self.leaf {
            self.lo & !CENTER_CLAIM <= level && level <= self.hi
        } else {
            let size = f64::from(1u32 << level);
            level == 0 || f64::from(self.width) * 8.0 >= size
        }
    }

    /// Whether the prim claims the coarse Voxel holding its centre at levels 6 to 8.
    pub(super) fn claims_center(&self) -> bool {
        self.leaf && self.lo & CENTER_CLAIM != 0
    }

    /// The centre of a leaf prim in the tree's local frame, if it has one.
    pub(super) fn center_local(&self) -> Option<[f64; 3]> {
        match self.shape {
            Shape::Blob { c, .. } => Some(c.map(f64::from)),
            Shape::Cone { base, height, .. } => {
                let mut c = base.map(f64::from);
                c[2] += f64::from(height) * 0.5;
                Some(c)
            }
            Shape::Limb { .. } | Shape::Fin { .. } | Shape::Snag(_) | Shape::Snapped { .. } => None,
        }
    }

    /// Cuts away what of a capsule or an ellipsoid is lower than `floor` (Voxels, in the tree's
    /// local frame): a capsule's end is lifted, and an ellipsoid loses its underside and keeps its
    /// top. If it was lower, the farthest it now is from the anchor. (A cone and a fin start at
    /// the foot and go up.)
    pub(super) fn hold_above(&mut self, floor: f32) -> Option<f64> {
        let far = |p: [f32; 3], r: f32| distance(p.map(f64::from)) + f64::from(r);
        match &mut self.shape {
            Shape::Limb { a, ab, ra, rb, .. } | Shape::Snapped { a, ab, ra, rb } => {
                let end = a[2] + ab[2];
                if a[2] - *ra >= floor && end - *rb >= floor {
                    return None;
                }
                a[2] = a[2].max(floor + *ra);
                ab[2] = end.max(floor + *rb) - a[2];
                let b = std::array::from_fn(|k| a[k] + ab[k]);
                Some(far(*a, *ra).max(far(b, *rb)))
            }
            Shape::Blob { c, r } => {
                if c[2] - r[2] >= floor {
                    return None;
                }
                let top = (c[2] + r[2]).max(floor + 1.0);
                r[2] = 0.5 * (top - floor);
                c[2] = floor + r[2];
                Some(far(*c, r[0].max(r[1]).max(r[2])))
            }
            Shape::Cone { .. } | Shape::Fin { .. } | Shape::Snag(_) => None,
        }
    }

    /// The sphere that holds the prim in the tree's local frame.
    pub(super) fn sphere(&self) -> ([f64; 3], f64) {
        self.shape.sphere()
    }

    /// How far outside its sphere the prim can still have a sample, for Voxels `size` wide: a
    /// leaf blob is never drawn past its own radii, unless it claims the Voxel of its centre;
    /// wood and cones are kept at least half a Voxel wide and a trunk's base goes down a Voxel.
    pub(super) fn margin(&self, size: f64) -> f64 {
        match self.shape {
            Shape::Blob { .. } if self.leaf && !(self.claims_center() && level_of(size) >= 5) => {
                ROUNDING
            }
            _ => 2.0 * size,
        }
    }
}

/// What the cull allows for the rounding of the frame arithmetic, in Voxels.
const ROUNDING: f64 = 0.01;

#[derive(Clone, Copy, Debug)]
pub(super) struct Prim {
    pub(super) shape: Shape,
    pub(super) material: Material,
    pub(super) leaf: bool,
    /// The levels at which a leaf prim is drawn: inclusive `lo` and `hi`.
    pub(super) lo: u8,
    pub(super) hi: u8,
    /// How wide the part is, in Voxels (the wood width rule, and the hash).
    pub(super) width: f32,
    /// A trunk's wood, which a coarse level keeps thick enough to be one piece.
    pub(super) trunk: bool,
    /// As [`Shape::Limb`]'s `rooted`, for a torn piece: here, so that a [`Shape`] is no larger.
    pub(super) rooted: bool,
}
