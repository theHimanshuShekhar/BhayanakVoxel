//! The character controller: a capsule swept against the Voxel occupancy grid (decision in #16).
//!
//! The same code runs on the client, to predict, and on the server, which is the authority; it
//! must give them the same bits, so it uses only the operations that IEEE-754 pins to one result
//! (`+ - * /`, `sqrt`, `floor`, `ceil`, `min`, `max`, comparisons) and no transcendentals or
//! fused multiply-add. A test reads this file for the ones that are not.
//!
//! # The capsule
//!
//! A segment from one radius above the feet to one radius below the top of the head, along the
//! Planet's radial up at the feet, thickened by the radius. It is tested against the grid
//! exactly: a Voxel is solid or not, and the capsule touches it if the segment comes closer to
//! the Voxel's box than the radius ([`segment_to_box`]).
//!
//! # A step
//!
//! Time is cut into steps of at most 1/240 s ([`SUBSTEPS_PER_SECOND`]), in which the capsule
//! moves at most 0.6 Voxels along the ground and 4 when falling at terminal speed: less than its
//! radius (6), so it cannot pass through anything a Voxel thick between one test and the next.
//! In each step:
//! 1. If the capsule is inside the ground, it is lifted out, slowly, and nothing else happens.
//! 2. Crouching is taken (always), or let go of (only if there is room to stand).
//! 3. The velocity across the ground is the keys' (on the ground), or pulled towards them (in
//!    the air); a jump sets the velocity along up.
//! 4. It moves across the ground. If that is blocked and it is on the ground, it tries the same
//!    move raised by the step height, and if that is clear comes down onto what is there (an
//!    auto-step). Otherwise it slides: pushed out of each contact along the contact's normal,
//!    which keeps the part of the move that is along the wall.
//! 5. On the ground, it comes down to the ground if that is within a step below (walking down
//!    stairs and over the Planet's curve), else it is in the air.
//! 6. Gravity moves it along up, and a ceiling or the ground stops it where it touches. The
//!    place where it touches is found by bisection, so it always ends clear of the Voxels.
//!
//! Standing still, nothing moves it sideways: the fall is straight down along up, so it does
//! not slide down a slope of the Voxel staircase it stands on.

use std::cell::RefCell;

use brick_store::{BRICK_SIZE, BrickCoord, VOXELS_PER_METRE, VoxelCoord};
use net::{BodyState, Leash, MoveInput, MoveMode};

use crate::Movement;

/// How long a tick is: the server's step, and the client's.
pub const TICK_DT: f64 = 1.0 / 60.0;

/// Steps per second at least: see the module documentation.
const SUBSTEPS_PER_SECOND: f64 = 240.0;
/// The longest frame taken in one call; more is dropped.
const MAX_DT: f64 = 1.0;
/// A gap this small, in Voxels (2 mm), between the feet and the ground counts as standing on it.
const SKIN: f64 = 0.002 * VOXELS_PER_METRE;
/// Rounds of bisection that find where the capsule touches something: the distance searched,
/// divided by 2^14.
const BISECTIONS: usize = 14;
/// How far into a Voxel the capsule may be without counting as touching it, in Voxels (1 mm).
const TOLERANCE: f64 = 0.001 * VOXELS_PER_METRE;
/// How far into a Voxel the capsule must be at the start of a step to count as stuck, in Voxels
/// (5 mm). More than [`TOLERANCE`], because the radial up turns as the capsule walks and tips
/// a capsule that rests on the ground into it by a hair.
const STUCK: f64 = 0.005 * VOXELS_PER_METRE;
/// How fast a character that is inside the ground is lifted out of it, in Voxels per step (2.5 cm).
const UNSTICK: f64 = 0.025 * VOXELS_PER_METRE;
/// Rounds of pushing out of contacts before giving up and staying where it was.
const PUSH_ROUNDS: usize = 4;
/// How far from a surface, in Voxels, a character is still clinging to it (10 cm, two Voxels).
const ATTACH: f64 = 0.1 * VOXELS_PER_METRE;
/// The radius of the ball of Voxels that a surface's slope is measured on, in Voxels (40 cm).
const FIT_RADIUS: f64 = 0.4 * VOXELS_PER_METRE;
/// How fast a climber presses into the wall it clings to, in Voxels per second (50 cm/s), which
/// keeps it in touch with a surface that curves away.
const STICK: f64 = 0.5 * VOXELS_PER_METRE;

/// How far, in Voxels (30 cm), the water has to fall below the swim depth for a swimmer to stop
/// swimming.
const SWIM_EXIT: f64 = 0.3 * VOXELS_PER_METRE;
/// What a Voxel is, as far as a character is concerned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Air,
    /// Water, which a character swims in: it does not stop one, and it is not air.
    Water,
    Solid,
    /// Not known (not generated or not streamed in yet). Treated as solid, so that a character
    /// stops at the edge of what exists rather than falling through what does not.
    Unloaded,
}

/// The seam between the controller and wherever the Voxels are held: the ground that a client
/// and the server hold ([`crate::Footing`]) provides it, and the controller reads nothing else of
/// the Planet. It must answer from what is held, and never generate anything.
pub trait Occupancy {
    fn cell(&self, voxel: VoxelCoord) -> Cell;

    /// What the brick `brick` holds, if that is known whole: a query then skips an air brick and
    /// takes a solid one without asking [`Occupancy::cell`] for each of its Voxels. It must agree
    /// with `cell` for every Voxel of the brick. A world that cannot say is [`Content::PerVoxel`].
    fn content(&self, _brick: BrickCoord) -> Content<'_> {
        Content::PerVoxel
    }
}

/// What a brick holds, as far as a character is concerned.
#[derive(Clone, Copy, Debug)]
pub enum Content<'a> {
    /// Every Voxel is [`Cell::Air`].
    Air,
    /// Every Voxel is solid or unloaded (not [`Cell::Air`], not [`Cell::Water`]).
    Solid,
    /// Every Voxel is [`Cell::Water`].
    Water,
    /// Some are solid and the rest air: bit `x | y << 3 | z << 6` of the words (bit `i % 64` of
    /// word `i / 64`) is set where the Voxel is.
    Mixed(&'a [u64; 8]),
    /// Some are water, and the rest solid or air: the words are as in `Mixed`, for the solid
    /// ones and for the water ones.
    Wet { solid: [u64; 8], water: [u64; 8] },
    /// Not known whole: ask [`Occupancy::cell`].
    PerVoxel,
}

/// Whether `voxel` is set in the mask of its brick.
fn bit(words: &[u64; 8], voxel: [i32; 3]) -> bool {
    let [x, y, z] = voxel.map(|c| c.rem_euclid(BRICK_SIZE) as usize);
    let i = x | y << 3 | z << 6;
    words[i / 64] >> (i % 64) & 1 == 1
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], k: f64) -> [f64; 3] {
    [a[0] * k, a[1] * k, a[2] * k]
}

fn finite(v: [f64; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn unit_or_y(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt();
    if length < 1e-6 {
        [0.0, 1.0, 0.0]
    } else {
        scale(v, 1.0 / length)
    }
}

fn nearest_in_box(p: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|k| p[k].max(lo[k]).min(hi[k]))
}

/// The squared distance from the segment `a`..`b` to the box `lo`..`hi`, and the point of the
/// segment that is closest.
///
/// The squared distance from a point to a box is a sum over the axes of a square that is zero
/// inside the box's slab and grows linearly outside it, so along the segment it is convex and
/// piecewise quadratic, with pieces where the segment crosses a slab's faces. The minimum is
/// found piece by piece, in closed form: no iteration, and only `+ - * /` and comparisons.
fn segment_to_box(a: [f64; 3], b: [f64; 3], lo: [f64; 3], hi: [f64; 3]) -> (f64, [f64; 3]) {
    let d = sub(b, a);
    // The ends and where the segment crosses a face of the box: at most eight numbers.
    let mut ts = [0.0f64; 8];
    let mut n = 1;
    for k in 0..3 {
        if d[k] != 0.0 {
            for edge in [lo[k], hi[k]] {
                let t = (edge - a[k]) / d[k];
                if t > 0.0 && t < 1.0 {
                    ts[n] = t;
                    n += 1;
                }
            }
        }
    }
    ts[n] = 1.0;
    n += 1;
    for i in 1..n {
        let mut j = i;
        while j > 0 && ts[j - 1] > ts[j] {
            ts.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut best = (f64::INFINITY, a);
    for w in 0..n - 1 {
        let (t0, t1) = (ts[w], ts[w + 1]);
        let middle = add(a, scale(d, (t0 + t1) * 0.5));
        // On this piece the distance is the length of `c + s t`, per axis.
        let (mut cs, mut ss) = (0.0, 0.0);
        for k in 0..3 {
            let (c, s) = if middle[k] < lo[k] {
                (lo[k] - a[k], -d[k])
            } else if middle[k] > hi[k] {
                (a[k] - hi[k], d[k])
            } else {
                (0.0, 0.0)
            };
            cs += c * s;
            ss += s * s;
        }
        let t = if ss > 0.0 {
            (-cs / ss).max(t0).min(t1)
        } else {
            t0
        };
        let p = add(a, scale(d, t));
        let gap = sub(p, nearest_in_box(p, lo, hi));
        let dist = dot(gap, gap);
        if dist < best.0 {
            best = (dist, p);
        }
    }
    best
}

/// What the capsule is pressing into: how deep, and which way out.
struct Contact {
    depth: f64,
    normal: [f64; 3],
    /// The point of the Voxel that the capsule is nearest to.
    point: [f64; 3],
    /// The Voxel that has it.
    voxel: [i32; 3],
}

/// The capsule and what it can touch: reads the world, with space beyond the leash solid.
struct Capsule<'a, W> {
    world: &'a W,
    leash: Option<Leash>,
    radius: f64,
    /// The bricks that a query reaches into, kept between queries so that none allocates.
    reached: RefCell<Vec<Reached<'a>>>,
}

/// A brick that a query reaches into: what it holds, and whether all of it is inside the leash
/// (if not, a Voxel beyond the leash is solid whatever the brick holds).
#[derive(Clone, Copy)]
struct Reached<'a> {
    content: Content<'a>,
    inside: bool,
}

impl<'a, W: Occupancy> Capsule<'a, W> {
    /// Whether the farthest Voxel of `brick` from the leash's centre is inside it, so that the
    /// leash makes none of its Voxels solid. Measured as [`Capsule::solid`] measures a Voxel, so
    /// that a brick that passes has no Voxel that does not.
    fn inside_leash(&self, brick: BrickCoord) -> bool {
        let Some(leash) = &self.leash else {
            return true;
        };
        let origin = brick.origin().0;
        let mut far2 = 0.0;
        for (k, &first) in origin.iter().enumerate() {
            let low = f64::from(first) + 0.5 - leash.centre[k];
            let high = f64::from(first) + f64::from(BRICK_SIZE - 1) + 0.5 - leash.centre[k];
            let far = low.abs().max(high.abs());
            far2 += far * far;
        }
        far2 <= leash.radius * leash.radius
    }

    /// Whether `voxel`, in a brick that `reached` describes, is solid to the capsule.
    fn solid(&self, reached: Reached<'_>, voxel: [i32; 3]) -> bool {
        if !reached.inside
            && let Some(leash) = &self.leash
        {
            let centre = voxel.map(|c| f64::from(c) + 0.5);
            let from_centre = sub(centre, leash.centre);
            if dot(from_centre, from_centre) > leash.radius * leash.radius {
                return true;
            }
        }
        match reached.content {
            Content::Air | Content::Water => false,
            Content::Solid => true,
            Content::Mixed(words) => bit(words, voxel),
            Content::Wet { solid, .. } => bit(&solid, voxel),
            Content::PerVoxel => {
                matches!(
                    self.world.cell(VoxelCoord(voxel)),
                    Cell::Solid | Cell::Unloaded
                )
            }
        }
    }

    /// Whether `voxel` is water (and inside the leash: beyond it space is solid).
    fn is_water(&self, voxel: [i32; 3]) -> bool {
        let brick = VoxelCoord(voxel).brick();
        match self.world.content(brick) {
            Content::Water => !self.beyond_leash(voxel),
            Content::Wet { water, .. } => bit(&water, voxel) && !self.beyond_leash(voxel),
            Content::PerVoxel => {
                self.world.cell(VoxelCoord(voxel)) == Cell::Water && !self.beyond_leash(voxel)
            }
            Content::Air | Content::Solid | Content::Mixed(_) => false,
        }
    }

    fn beyond_leash(&self, voxel: [i32; 3]) -> bool {
        self.leash.is_some_and(|leash| {
            let from_centre = sub(voxel.map(|c| f64::from(c) + 0.5), leash.centre);
            dot(from_centre, from_centre) > leash.radius * leash.radius
        })
    }

    /// Whether the point `p` is in water.
    fn water_at(&self, p: [f64; 3]) -> bool {
        self.is_water(p.map(|c| c.floor() as i32))
    }

    /// The deepest contact of the capsule standing on `feet` with Voxels, `height` tall along
    /// `up`; or, with `any`, whichever is found first. `None` if it is clear.
    fn contact(
        &self,
        feet: [f64; 3],
        up: [f64; 3],
        height: f64,
        reach: f64,
        any: bool,
    ) -> Option<Contact> {
        let r = self.radius;
        let a = add(feet, scale(up, r));
        let b = add(feet, scale(up, height - r));
        let lo = [0, 1, 2].map(|k| (a[k].min(b[k]) - r).floor() as i32);
        let hi = [0, 1, 2].map(|k| (a[k].max(b[k]) + r).floor() as i32);
        // The bricks that the bounds reach, each looked up once.
        let first = lo.map(|c| c.div_euclid(BRICK_SIZE));
        let last = hi.map(|c| c.div_euclid(BRICK_SIZE));
        let [ny, nz] = [1, 2].map(|k| (i64::from(last[k]) - i64::from(first[k]) + 1) as usize);
        let mut bricks = self.reached.borrow_mut();
        bricks.clear();
        for x in first[0]..=last[0] {
            for y in first[1]..=last[1] {
                for z in first[2]..=last[2] {
                    let brick = BrickCoord([x, y, z]);
                    bricks.push(Reached {
                        content: self.world.content(brick),
                        inside: self.inside_leash(brick),
                    });
                }
            }
        }
        let reached = |voxel: [i32; 3]| {
            let [x, y, z] =
                [0, 1, 2].map(|k| (voxel[k].div_euclid(BRICK_SIZE) - first[k]) as usize);
            bricks[(x * ny + y) * nz + z]
        };
        // A Voxel whose box is farther from the segment's bounding box than this is not touched.
        // The margin is far more than the rounding of the exact test, which still decides.
        let (seg_lo, seg_hi) = (
            [0, 1, 2].map(|k| a[k].min(b[k])),
            [0, 1, 2].map(|k| a[k].max(b[k])),
        );
        let near = (reach + 0.01) * (reach + 0.01);
        let mut deepest: Option<Contact> = None;
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                // In 64 bits, so that the end of a run at the top of the range does not wrap.
                let mut z = i64::from(lo[2]);
                while z <= i64::from(hi[2]) {
                    let here = reached([x, y, z as i32]);
                    let end = i64::from(hi[2])
                        .min(z.div_euclid(i64::from(BRICK_SIZE)) * i64::from(BRICK_SIZE) + 7);
                    if matches!(here.content, Content::Air | Content::Water) && here.inside {
                        // Nothing in this run of the brick is solid.
                        z = end + 1;
                        continue;
                    }
                    for z in z as i32..=end as i32 {
                        let voxel = [x, y, z];
                        if !self.solid(here, voxel) {
                            continue;
                        }
                        let min = voxel.map(f64::from);
                        let max = min.map(|c| c + 1.0);
                        let away2: f64 = (0..3)
                            .map(|k| {
                                let gap = (min[k] - seg_hi[k]).max(seg_lo[k] - max[k]).max(0.0);
                                gap * gap
                            })
                            .sum();
                        if away2 > near {
                            continue;
                        }
                        let (dist, p) = segment_to_box(a, b, min, max);
                        if dist >= reach * reach {
                            continue;
                        }
                        if any {
                            return Some(Contact {
                                depth: 0.0,
                                normal: up,
                                point: p,
                                voxel,
                            });
                        }
                        let contact = if dist > 0.0 {
                            let length = dist.sqrt();
                            let point = nearest_in_box(p, min, max);
                            Contact {
                                depth: reach - length,
                                normal: scale(sub(p, point), 1.0 / length),
                                point,
                                voxel,
                            }
                        } else {
                            // The axis is inside the Voxel: out of it is any way; up is as good.
                            Contact {
                                depth: r + 1.0,
                                normal: up,
                                point: p,
                                voxel,
                            }
                        };
                        if deepest.as_ref().is_none_or(|d| contact.depth > d.depth) {
                            deepest = Some(contact);
                        }
                    }
                    z = end + 1;
                }
            }
        }
        deepest
    }

    /// Whether the capsule is pressing into a Voxel by more than [`TOLERANCE`].
    fn overlaps(&self, feet: [f64; 3], up: [f64; 3], height: f64) -> bool {
        self.contact(feet, up, height, self.radius - TOLERANCE, true)
            .is_some()
    }

    /// The farthest the capsule gets going from `free`, where it is clear, towards `blocked`,
    /// where it is not: found by bisection, so it ends clear and within a 2^14th of the way of
    /// touching. It stops where it is a full radius from every Voxel, which is [`TOLERANCE`]
    /// short of where it would count as overlapping, so that the radial up turning as it moves
    /// along the Planet cannot tip a resting capsule into the ground.
    fn first_contact(
        &self,
        free: [f64; 3],
        blocked: [f64; 3],
        up: [f64; 3],
        height: f64,
    ) -> [f64; 3] {
        let way = sub(blocked, free);
        let (mut near, mut far) = (0.0, 1.0);
        for _ in 0..BISECTIONS {
            let middle = (near + far) * 0.5;
            let at = add(free, scale(way, middle));
            if self.contact(at, up, height, self.radius, true).is_some() {
                far = middle;
            } else {
                near = middle;
            }
        }
        add(free, scale(way, near))
    }

    /// The unit normal of the surface near `point`, pointing out of the matter, fitted to the Voxels
    /// within [`FIT_RADIUS`] of it: the Voxels that are not solid pull the normal towards them, and
    /// the solid ones away. On a plane it is the plane's normal however the plane lies against the
    /// Voxel grid, which is what makes a slope the same slope at every point of the Planet where a
    /// contact with a Voxel's box has the staircase's normals. Water counts as not solid. `None` if
    /// the ball is all one thing.
    fn surface_normal(&self, point: [f64; 3]) -> Option<[f64; 3]> {
        let lo = point.map(|c| (c - FIT_RADIUS).floor() as i32);
        let hi = point.map(|c| (c + FIT_RADIUS).floor() as i32);
        let first = lo.map(|c| c.div_euclid(BRICK_SIZE));
        let last = hi.map(|c| c.div_euclid(BRICK_SIZE));
        let [ny, nz] = [1, 2].map(|k| (i64::from(last[k]) - i64::from(first[k]) + 1) as usize);
        let mut bricks = self.reached.borrow_mut();
        bricks.clear();
        for x in first[0]..=last[0] {
            for y in first[1]..=last[1] {
                for z in first[2]..=last[2] {
                    let brick = BrickCoord([x, y, z]);
                    bricks.push(Reached {
                        content: self.world.content(brick),
                        inside: self.inside_leash(brick),
                    });
                }
            }
        }
        let mut sum = [0.0; 3];
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let voxel = [x, y, z];
                    let away = sub(voxel.map(|c| f64::from(c) + 0.5), point);
                    if dot(away, away) > FIT_RADIUS * FIT_RADIUS {
                        continue;
                    }
                    let [bx, by, bz] =
                        [0, 1, 2].map(|k| (voxel[k].div_euclid(BRICK_SIZE) - first[k]) as usize);
                    let reached = bricks[(bx * ny + by) * nz + bz];
                    sum = if self.solid(reached, voxel) {
                        sub(sum, away)
                    } else {
                        add(sum, away)
                    };
                }
            }
        }
        let length = dot(sum, sum).sqrt();
        (length > 1.0).then(|| scale(sum, 1.0 / length))
    }

    /// Whether the contact is with the Planet and not the edge of what is known: a Voxel of matter
    /// that is held and inside the leash, which is what a character may cling to.
    fn is_ground(&self, voxel: [i32; 3]) -> bool {
        !self.beyond_leash(voxel) && self.world.cell(VoxelCoord(voxel)) == Cell::Solid
    }

    /// The unit normal of the surface under the capsule at `feet` (what it stands on, or is about to),
    /// fitted to the Voxels (see [`Capsule::surface_normal`]): the slope's. `None` if there is none,
    /// or it is the end of what is held (the leash, or ground not yet made) and not a slope.
    fn ground_normal(&self, feet: [f64; 3], up: [f64; 3]) -> Option<[f64; 3]> {
        self.contact(feet, up, 2.0 * self.radius, self.radius + ATTACH, false)
            .filter(|c| self.is_ground(c.voxel))
            .and_then(|c| self.surface_normal(c.point))
    }

    /// The outward normal of the wall that the capsule at `feet` is touching (to within
    /// [`ATTACH`]), if it is one that may be clung to: a surface of the Planet that is steeper than
    /// the limit (`climb_cos` is the cosine of its angle from `up`), and leans less than a ceiling.
    fn steep_wall(
        &self,
        feet: [f64; 3],
        up: [f64; 3],
        height: f64,
        toward: Option<[f64; 3]>,
        climb_cos: f64,
    ) -> Option<[f64; 3]> {
        // Looked for a little way towards where it is pressed, so that the ground it stands on
        // (touching it just as much as the wall) is not what is found.
        let probe = toward.map_or(feet, |t| add(feet, scale(t, ATTACH)));
        let contact = self.contact(probe, up, height, self.radius, false)?;
        let mut n = self.surface_normal(contact.point)?;
        // At the toe of a slope the fit is a blend of the slope and the floor, and reads as a
        // gentler one: so it is fitted again a way into the surface, towards where it is pressed.
        if let Some(toward) = toward {
            let into = add(
                contact.point,
                add(
                    scale(toward, FIT_RADIUS * 0.75),
                    scale(up, FIT_RADIUS * 0.75),
                ),
            );
            // (Not one that overhangs: that is the edge of a ledge above, not the slope's.)
            if let Some(deeper) = self.surface_normal(into)
                && (0.0..dot(n, up)).contains(&dot(deeper, up))
            {
                n = deeper;
            }
        }
        let along = dot(n, up);
        let across = sub(n, scale(up, along));
        (along < climb_cos && dot(across, across) > along * along && self.is_ground(contact.voxel))
            .then_some(n)
    }

    /// Takes hold of the wall that `s` is pressed against, if there is one to take hold of and it
    /// has the strength and is not letting go: the character is then climbing, and still.
    fn take_hold(
        &self,
        m: &Movement,
        input: &MoveInput,
        s: &mut BodyState,
        up: [f64; 3],
        slope: Option<[f64; 3]>,
        cos: f64,
    ) -> bool {
        let wish = wish_direction(input, up);
        let height = if s.crouching {
            m.crouch_height
        } else {
            m.height
        };
        // Jump and crouch are leaving: they never take hold (a jump off a wall with the forward key
        // held is not a grab of the same wall again).
        if input.crouch || input.jump || s.stamina < m.climb_start_stamina || s.stamina <= 0.0 {
            return false;
        }
        // The slope that the walker was just stopped by, if that is what it is held against, or the
        // wall that it is pressed into: steeper than `cos` allows (the slope rule's limit, for a
        // walker: it takes hold of what it cannot walk up, and no less steep).
        let Some(n) = slope.or_else(|| self.steep_wall(s.position, up, height, Some(wish), cos))
        else {
            return false;
        };
        let Some(wall) = horizontal(n, up).map(|h| scale(h, -1.0)) else {
            return false;
        };
        if dot(wish, wall) <= 0.5 {
            return false;
        }
        s.mode = MoveMode::Climb;
        s.velocity = [0.0; 3];
        s.grounded = false;
        true
    }

    /// Moves the capsule from `from`, where it is clear, by the step `step` along the ground, as
    /// far as it goes: onto a step of up to `climb` Voxels if `grounded`, else sliding along
    /// what is in the way, else not at all.
    fn walk(
        &self,
        from: [f64; 3],
        step: [f64; 3],
        up: [f64; 3],
        height: f64,
        climb: f64,
        grounded: bool,
    ) -> [f64; 3] {
        let to = add(from, step);
        if !self.overlaps(to, up, height) {
            return to;
        }
        if grounded {
            // Lifted by the most it may climb, is it clear a radius further on too? Then it is
            // above a step it can stand on, not only above a corner that its rounded base can
            // graze, and it comes down onto it.
            let lifted = add(to, scale(up, climb));
            let length = dot(step, step).sqrt();
            let beyond = add(lifted, scale(step, self.radius / length));
            if !self.overlaps(lifted, up, height) && !self.overlaps(beyond, up, height) {
                return self.first_contact(lifted, to, up, height);
            }
        }
        // Slide: out of each contact along its normal, until clear.
        let mut p = to;
        for _ in 0..PUSH_ROUNDS {
            match self.contact(p, up, height, self.radius, false) {
                None => break,
                Some(c) => p = add(p, scale(c.normal, c.depth)),
            }
        }
        // Pushing out never sends it further than it was going, or through to the other side.
        let went = sub(p, from);
        let most = dot(step, step).sqrt() * 1.1 + 2.0 * TOLERANCE;
        if finite(p) && !self.overlaps(p, up, height) && dot(went, went) <= most * most {
            p
        } else {
            from
        }
    }
}

/// The direction the keys ask for on the ground at `up`: a unit vector, or zero.
fn wish_direction(input: &MoveInput, up: [f64; 3]) -> [f64; 3] {
    let forward = f64::from(input.forward.clamp(-1, 1));
    let right = f64::from(input.right.clamp(-1, 1));
    if (forward == 0.0 && right == 0.0) || !finite(input.heading) {
        return [0.0; 3];
    }
    let flat = sub(input.heading, scale(up, dot(input.heading, up)));
    let length = dot(flat, flat).sqrt();
    if length.is_nan() || length <= 1e-9 {
        return [0.0; 3];
    }
    let ahead = scale(flat, 1.0 / length);
    let across = cross(ahead, up);
    let wish = add(scale(ahead, forward), scale(across, right));
    let wish = scale(wish, 1.0 / (forward * forward + right * right).sqrt());
    if finite(wish) { wish } else { [0.0; 3] }
}

/// The direction the keys ask for in water or the air at `up`: forward along `heading` as it is,
/// with its pitch, to the right across it, and jump and crouch up and down along `up`. A vector of
/// at most unit length (two keys are no faster than one), or zero.
fn wish_direction_3d(input: &MoveInput, up: [f64; 3]) -> [f64; 3] {
    let forward = f64::from(input.forward.clamp(-1, 1));
    let right = f64::from(input.right.clamp(-1, 1));
    let vertical = f64::from(i8::from(input.jump) - i8::from(input.crouch));
    let mut wish = scale(up, vertical);
    if finite(input.heading) {
        let length = dot(input.heading, input.heading).sqrt();
        if length > 1e-9 {
            wish = add(wish, scale(input.heading, forward / length));
        }
        let flat = sub(input.heading, scale(up, dot(input.heading, up)));
        let flat_length = dot(flat, flat).sqrt();
        if flat_length > 1e-9 {
            wish = add(
                wish,
                scale(cross(scale(flat, 1.0 / flat_length), up), right),
            );
        }
    }
    let length = dot(wish, wish).sqrt();
    if length > 1.0 {
        wish = scale(wish, 1.0 / length);
    }
    if finite(wish) { wish } else { [0.0; 3] }
}

/// The unit vector along `v` across `up`, or `None` if `v` is along `up`.
fn horizontal(v: [f64; 3], up: [f64; 3]) -> Option<[f64; 3]> {
    let flat = sub(v, scale(up, dot(v, up)));
    let length = dot(flat, flat).sqrt();
    (length > 1e-9).then(|| scale(flat, 1.0 / length))
}

/// `from` moved towards `target` by at most `most`.
fn approach(from: [f64; 3], target: [f64; 3], most: f64) -> [f64; 3] {
    let gap = sub(target, from);
    let length = dot(gap, gap).sqrt();
    if length <= most {
        target
    } else {
        add(from, scale(gap, most / length))
    }
}

#[derive(Clone, Debug)]
pub struct Character {
    movement: Movement,
    state: BodyState,
    leash: Option<Leash>,
}

impl Character {
    /// A character standing (falling, if there is nothing under it) at `position`.
    pub fn spawn(movement: Movement, position: [f64; 3], leash: Option<Leash>) -> Self {
        Self {
            movement,
            state: BodyState {
                position,
                velocity: [0.0; 3],
                grounded: false,
                crouching: false,
                mode: MoveMode::Walk,
                stamina: 1.0,
            },
            leash,
        }
    }

    pub fn state(&self) -> &BodyState {
        &self.state
    }

    pub fn leash(&self) -> Option<Leash> {
        self.leash
    }

    /// How it is moving about.
    pub fn mode(&self) -> MoveMode {
        self.state.mode
    }

    /// Changes what bounds the character, from its next tick on.
    pub fn set_leash(&mut self, leash: Option<Leash>) {
        self.leash = leash;
    }

    /// Replaces the state, as the server's word replaces a client's prediction.
    pub fn set_state(&mut self, state: BodyState) {
        self.state = state;
    }

    /// The Planet's radial up at the character.
    pub fn up(&self) -> [f64; 3] {
        unit_or_y(self.state.position)
    }

    /// Where the eyes are: the camera of a first-person view.
    pub fn eye(&self) -> [f64; 3] {
        let height = if self.state.crouching {
            self.movement.crouch_eye_height
        } else {
            self.movement.eye_height
        };
        add(self.state.position, scale(self.up(), height))
    }

    /// Advances one tick.
    pub fn tick(&mut self, world: &impl Occupancy, input: &MoveInput) {
        self.step(world, input, TICK_DT);
    }

    /// Advances `dt` seconds with `input` held throughout, in as many small steps as it takes
    /// to keep the capsule from jumping over anything.
    pub fn step(&mut self, world: &impl Occupancy, input: &MoveInput, dt: f64) {
        if dt.is_nan() || dt <= 0.0 || !finite(self.state.position) || !finite(self.state.velocity)
        {
            return;
        }
        let dt = dt.min(MAX_DT);
        let steps = (dt * SUBSTEPS_PER_SECOND - 1e-6).ceil().max(1.0);
        let each = dt / steps;
        let capsule = Capsule {
            world,
            leash: self.leash,
            radius: self.movement.radius,
            reached: RefCell::new(Vec::new()),
        };
        for _ in 0..steps as usize {
            self.substep(&capsule, input, each);
        }
    }

    fn substep(&mut self, capsule: &Capsule<'_, impl Occupancy>, input: &MoveInput, dt: f64) {
        let m = self.movement;
        let up = self.up();
        let mut s = self.state;

        let height = if s.crouching {
            m.crouch_height
        } else {
            m.height
        };
        if capsule
            .contact(s.position, up, height, m.radius - STUCK, true)
            .is_some()
        {
            // Inside the ground (set down there, or it changed): lifted out, slowly.
            s.position = add(s.position, scale(up, UNSTICK));
            s.velocity = [0.0; 3];
            s.grounded = false;
            self.state = s;
            return;
        }
        // Flying, or swimming (water up to the swim depth), or on foot.
        if input.fly {
            self.float(capsule, input, dt, s, up, MoveMode::Fly);
            return;
        }
        // Clinging to a wall goes on, in or out of the water: what is not climbed is swum.
        if s.mode == MoveMode::Climb {
            self.cling(capsule, input, dt, s, up);
            return;
        }
        let swimming = s.mode == MoveMode::Swim;
        // Swimming goes on a little after the water falls below the swim depth, so that a swimmer
        // at the surface does not come out of the water and fall back into it, over and over.
        let depth = if swimming {
            m.swim_depth - SWIM_EXIT
        } else {
            m.swim_depth
        };
        if capsule.water_at(add(s.position, scale(up, depth))) {
            self.float(capsule, input, dt, s, up, MoveMode::Swim);
            return;
        }
        // Out of the water or the air, on foot: it keeps the velocity it had, but not the speed of
        // flying (a boost of 50 m/s is not carried into a fall).
        if s.mode == MoveMode::Fly {
            let speed = dot(s.velocity, s.velocity).sqrt();
            if speed > m.run_speed {
                s.velocity = scale(s.velocity, m.run_speed / speed);
            }
        }
        s.mode = MoveMode::Walk;

        // Crouching is always possible; standing again needs the room.
        if input.crouch {
            s.crouching = true;
        } else if s.crouching && !capsule.overlaps(s.position, up, m.height) {
            s.crouching = false;
        }
        let height = if s.crouching {
            m.crouch_height
        } else {
            m.height
        };

        // Velocity along up and across it. On the ground the keys set the latter outright; in
        // the air they only pull it.
        let along = dot(s.velocity, up);
        let mut across = sub(s.velocity, scale(up, along));
        // On the ground there is none along up, however the up turned since the last step.
        let mut climb = if s.grounded { 0.0 } else { along };
        let speed = if s.crouching {
            m.crouch_speed
        } else if input.run {
            m.run_speed
        } else {
            m.walk_speed
        };
        let wanted = scale(wish_direction(input, up), speed);
        across = if s.grounded {
            wanted
        } else {
            approach(across, wanted, m.air_acceleration * dt)
        };
        if s.grounded && input.jump {
            climb = m.jump_speed;
            s.grounded = false;
        }

        // Across the ground first: onto a step, along a wall, or off an edge.
        let was_grounded = s.grounded;
        let from = s.position;
        let intended = scale(across, dt);
        let wish = wish_direction(input, up);
        let mut position = capsule.walk(from, intended, up, height, m.step_height, was_grounded);
        // The slope rule: ground that is steeper than the climb angle, measured from the radial up,
        // is not walked up. It is the same at every point of the Planet, which the fitted normal of
        // the Voxels (see `Capsule::surface_normal`) and not the capsule's contacts is for.
        let mut slope = None;
        if was_grounded && dot(sub(position, from), up) > SKIN {
            slope = capsule
                .ground_normal(position, up)
                .filter(|&n| dot(n, up) < m.climb_cos);
            if slope.is_some() {
                position = from;
            }
        }
        let blocked = {
            let went = dot(sub(position, from), wish);
            // Moving towards where the keys point and stopped short of it: not carried away from it
            // (the wall that it kicked off from), which is not being held against anything.
            dot(wish, wish) > 0.0 && dot(intended, wish) > 0.0 && went < 0.25 * dot(intended, wish)
        };
        if !was_grounded {
            // What a wall stopped in the air is not carried on into it.
            let went = sub(position, from);
            if dot(went, went) < dot(intended, intended) * 0.99 {
                across = scale(sub(went, scale(up, dot(went, up))), 1.0 / dt);
            }
        }

        // On the ground, down to it if it is within a step below, else off the edge.
        if was_grounded && climb <= 0.0 {
            let touching = capsule.overlaps(sub(position, scale(up, SKIN)), up, height);
            if !touching {
                let low = sub(position, scale(up, m.step_height));
                if capsule.overlaps(low, up, height) {
                    position = capsule.first_contact(position, low, up, height);
                } else {
                    s.grounded = false;
                }
            }
        }

        // Gravity, and the ground or ceiling it meets.
        if s.grounded && climb <= 0.0 {
            climb = 0.0;
        } else {
            let next = (climb - m.gravity * dt).max(-m.terminal_speed);
            let to = add(position, scale(up, (climb + next) * 0.5 * dt));
            if capsule.overlaps(to, up, height) {
                s.grounded = climb + next < 0.0;
                position = capsule.first_contact(position, to, up, height);
                climb = 0.0;
            } else {
                position = to;
                s.grounded = false;
                climb = next;
            }
        }

        s.position = position;
        s.velocity = add(across, scale(up, climb));
        if s.grounded {
            s.stamina = (s.stamina + m.stamina_regen * dt).min(1.0);
        }
        // Held against a wall that it cannot walk up, and that is steeper than the climb angle: it
        // clings to it, if it has the strength, is not letting go and, on the ground, is climbing
        // (in the air it grabs on whichever way it is pressing).
        if blocked && (input.forward > 0 || !s.grounded) {
            capsule.take_hold(&m, input, &mut s, up, slope, m.climb_cos);
        }
        self.state = s;
    }

    /// One step of flying or swimming: no gravity, and the velocity pulled towards the keys' (along
    /// the view and up and down). It collides, and slides along what it meets.
    fn float(
        &mut self,
        capsule: &Capsule<'_, impl Occupancy>,
        input: &MoveInput,
        dt: f64,
        mut s: BodyState,
        up: [f64; 3],
        mode: MoveMode,
    ) {
        let m = self.movement;
        // Stands if it is crouching and has the room: the crouch key is down here.
        if s.crouching && !capsule.overlaps(s.position, up, m.height) {
            s.crouching = false;
        }
        let height = if s.crouching {
            m.crouch_height
        } else {
            m.height
        };
        let (speed, acceleration) = if mode == MoveMode::Fly {
            let boost = if input.run {
                m.fly_boost_speed
            } else {
                m.fly_speed
            };
            (boost, m.fly_acceleration)
        } else {
            (m.swim_speed, m.swim_acceleration)
        };
        let wanted = scale(wish_direction_3d(input, up), speed);
        // Faster than it swims (it fell in): the water slows it much harder than the keys do.
        let acceleration = if mode == MoveMode::Swim && dot(s.velocity, s.velocity) > speed * speed
        {
            m.swim_drag
        } else {
            acceleration
        };
        let mut velocity = approach(s.velocity, wanted, acceleration * dt);
        let from = s.position;
        let intended = scale(velocity, dt);
        let mut position = capsule.walk(from, intended, up, height, 0.0, false);
        // What a wall stopped is not carried on into it.
        let went = sub(position, from);
        if dot(went, went) < dot(intended, intended) * 0.99 {
            velocity = scale(went, 1.0 / dt);
        }
        if mode == MoveMode::Swim {
            let surface =
                |p: [f64; 3], more: f64| capsule.water_at(add(p, scale(up, m.swim_depth + more)));
            // It does not swim up out of the water: it floats at the surface, with the water at
            // its swim depth.
            let rose = dot(sub(position, from), up);
            if rose > 0.0 && !surface(position, 0.0) {
                position = sub(position, scale(up, rose));
                velocity = sub(velocity, scale(up, dot(velocity, up).max(0.0)));
            }
        }
        if mode == MoveMode::Swim {
            // Swimming into a bank or a cliff: it climbs out (of a bank that is no steeper than the
            // walking limit too: a swimmer is not walking).
            let wish = wish_direction(input, up);
            let blocked =
                dot(wish, wish) > 0.0 && dot(sub(position, from), wish) < 0.25 * m.swim_speed * dt;
            if blocked && input.forward > 0 {
                s.position = position;
                s.velocity = velocity;
                if capsule.take_hold(&m, input, &mut s, up, None, m.climb_hold_cos) {
                    self.state = s;
                    return;
                }
            }
        }
        // A flier on the ground (which the player may land on, see `MoveMode::Fly`) is touching it
        // and not going up.
        s.grounded = mode == MoveMode::Fly
            && !input.jump
            && capsule.overlaps(sub(position, scale(up, SKIN)), up, height);
        // On the ground, in whatever mode, the stamina comes back.
        if s.grounded {
            s.stamina = (s.stamina + m.stamina_regen * dt).min(1.0);
        }
        s.position = position;
        s.velocity = velocity;
        s.mode = mode;
        self.state = s;
    }

    /// One step of clinging to a wall: the keys go up, down and across it (forward is up), with
    /// the stamina draining. It lets go, and falls, when the stamina is out, when the player lets
    /// go (crouch) or jumps off, or when the wall is gone: over its top, if the player is going up,
    /// it mantles onto the ledge.
    fn cling(
        &mut self,
        capsule: &Capsule<'_, impl Occupancy>,
        input: &MoveInput,
        dt: f64,
        mut s: BodyState,
        up: [f64; 3],
    ) {
        let m = self.movement;
        let height = if s.crouching {
            m.crouch_height
        } else {
            m.height
        };
        s.stamina = (s.stamina - m.stamina_drain * dt).max(0.0);
        s.velocity = [0.0; 3];
        let fall = |mut s: BodyState| {
            s.mode = MoveMode::Walk;
            s.grounded = false;
            s
        };
        let normal = capsule.steep_wall(
            s.position,
            up,
            height,
            finite(input.heading)
                .then(|| horizontal(input.heading, up))
                .flatten(),
            m.climb_hold_cos,
        );
        // The way into the wall across the ground, for kicking off and for going over its top.
        let wall = normal.and_then(|n| horizontal(n, up).map(|h| scale(h, -1.0)));
        if input.jump {
            // Kicks off the wall, away from it, as well as up.
            let mut s = fall(s);
            let away = wall.map_or([0.0; 3], |w| scale(w, -m.climb_speed));
            s.velocity = add(scale(up, m.jump_speed), away);
            self.state = s;
            return;
        }
        if input.crouch || s.stamina <= 0.0 {
            self.state = fall(s);
            return;
        }
        let forward = f64::from(input.forward.clamp(-1, 1));
        let on_floor = capsule.overlaps(sub(s.position, scale(up, SKIN)), up, height);
        let Some(wall) = wall else {
            // The wall is gone. Going up over its top, onto the ledge: forward over the lip, as it
            // is if there is room to stand there, and crouched if there is room for that.
            let wish = wish_direction(input, up);
            if forward > 0.0 && dot(wish, wish) > 0.0 {
                let reach = scale(wish, m.radius + ATTACH + 1.0);
                for (crouching, room) in [(s.crouching, height), (true, m.crouch_height)] {
                    let to = capsule.walk(s.position, reach, up, room, m.step_height, true);
                    if dot(sub(to, s.position), wish) > 0.5 * m.radius {
                        let mut s = fall(s);
                        s.position = to;
                        s.crouching = crouching;
                        self.state = s;
                        return;
                    }
                }
                // No room on the ledge, not even to crouch in: it hangs where it is, still
                // holding on (and tiring), until the player lets go.
                self.state = s;
                return;
            }
            self.state = fall(s);
            return;
        };
        if on_floor && forward <= 0.0 {
            // Climbed down to the ground: standing.
            s.mode = MoveMode::Walk;
            s.grounded = true;
            self.state = s;
            return;
        }
        // Up and across the surface, not the radial up: a slope that leans back is climbed along
        // itself, and pressed into, or it would be left behind.
        let n = normal.unwrap_or(scale(wall, -1.0));
        let surface_up = sub(up, scale(n, dot(up, n)));
        let surface_up = scale(
            surface_up,
            1.0 / dot(surface_up, surface_up).sqrt().max(1e-9),
        );
        let across = cross(n, surface_up);
        let right = f64::from(input.right.clamp(-1, 1));
        let mut along = add(scale(surface_up, forward), scale(across, -right));
        let length = dot(along, along).sqrt();
        if length > 1.0 {
            along = scale(along, 1.0 / length);
        }
        let step = scale(add(scale(along, m.climb_speed), scale(n, -STICK)), dt);
        let from = s.position;
        s.position = capsule.walk(from, step, up, height, 0.0, false);
        // Held up by a ceiling (a low one over the ledge, say): it crouches to go on, if that gets
        // it under, and the ledge is then gone over crouched.
        if dot(step, up) > 0.0
            && dot(sub(s.position, from), up) < 0.25 * dot(step, up)
            && !s.crouching
        {
            s.crouching = true;
        }
        s.velocity = scale(sub(s.position, from), 1.0 / dt);
        s.grounded = false;
        self.state = s;
    }
}

#[cfg(test)]
mod tests;
