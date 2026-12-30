//! Arches and windows (#302, docs/terrain.md, "Formations and Landmarks"): the kind that adds an
//! arch of rock, and the kind that carves a hole through a fin of it.
//!
//! - **An arch** is a free-standing band bent over a span of 30 to 150 m: a half ellipse (a span of
//!   `2a`, a height of `0.5a` to `a`) made of 16 boxes along its curve, each with the band's own
//!   half-thickness (in the plane of the arch: 3 m at least, a fifth of its half-span at most) and
//!   half-width (across: 1.5 to 3.5 times the thickness, so it is flattened), with a pier under
//!   each end that goes down to the Relief or the sea floor, so that the **feet are on the Relief or in
//!   the sea** whatever the ground does under them. The value is the greatest of the boxes' (each is
//!   1-Lipschitz, so the greatest is); the walls are roughened a little by a noise, so the value is
//!   taken at the roughest and is an upper bound, as the spires'.
//! - **A window** is a fin (a slab 40 to 150 m long, 8 to 20 m thick and 30 to 100 m high, a shape of
//!   the adding kind [`Arches`]) with an elliptic hole carved through it by the carving kind
//!   [`Windows`]. Both come from the same site, so the hole is where the fin is. **Carving wins**
//!   (ADR 0012): the hole cuts through the fin. It carves from the Relief up to the fin's top
//!   ([`Kind::band`]) and is an ellipse with a greatest ball of 30 m (`inradius`), so it is not
//!   carved in a brick of a coarse level wider than it (a Voxel of the level 11 and up).
//! - **Where.** A site is a cube of 3.2 km (about one an arch or window per 10 km²) where the Biome
//!   row's density for "arches" allows it, on land or in the shallows; the arch may span a river.
//!   Half of the sites are bands and half windows.
//! - **Far away.** The band keeps at least [`stand::THICK`] of a Voxel of each level as its half
//!   thickness and half width until it is under 4 Voxels high ([`Shape::covers_sized`]).
//!
//! The reach above the ground is 150 m, to the side 110 m (the band's span and width).

use std::sync::Arc;

use super::stand::{self, cross, dot, minus, plus};
use super::{ARCHES, AllowedBy, Context, Effect, Ground, Kind, Lattice, Shape, cached};
use crate::caves::Dice;
use crate::planet::tangents;
use crate::world_map::{Family, Texel, WorldMap};
use crate::{Corners, distance, value_noise};

const fn v(metres: f64) -> f64 {
    stand::v(metres)
}

/// The cube of a site: 3.2 km, a site about every 10 km².
pub const CELL: i32 = v(3_200.0) as i32;
/// How far above the ground an arch or a fin reaches: 150 m.
pub const REACH_ABOVE: f64 = v(150.0);
/// How far to the side of its site: the arch's half span, its thickness and its half width, and
/// the walls' [`ROUGH`]. The worst case is a half span of 75 m, a half thickness of 0.2 of it
/// (15 m) and a half width of 3.5 times that (52.5 m), roughened by 1.12: along the plane
/// `75 + 15 * 1.12 = 91.8 m`, across it `52.5 * 1.12 = 58.8 m`, and
/// `sqrt(91.8^2 + 58.8^2) = 109.0 m`, under 110.
pub const REACH_ASIDE: f64 = v(110.0);

/// How far a shape is from its cube's middle, in any direction: the band's piers go down to the
/// ground under the feet, which is up to the slope's rise over the half span (75 m, at a slope of 2)
/// under the springing and the sunk 60 m, so under 250 m, and the crown is under 150 m.
pub const OVERHANG: f64 = v(250.0);

/// The most that a foot's ground may be under the springing: 60 m.
const MAX_STILT: f64 = v(60.0);

/// The half span of a band: 15 to 75 m (a span of 30 to 150 m).
const HALF_SPAN: (f64, f64) = (v(15.0), v(75.0));
/// How high the band's top is, as a share of its half span.
const HEIGHT: (f64, f64) = (0.5, 1.0);
/// The band's half thickness: a share of the half span, from 3 m.
const THICKNESS: (f64, f64) = (0.08, 0.2);
const THINNEST: f64 = v(3.0);
/// The band's half width, as a share of its half thickness.
const WIDTH: (f64, f64) = (1.5, 3.5);
/// How far the walls' noise moves them, as a share.
const ROUGH: f64 = 0.12;
/// The noise's cell: 3.2 m.
const ROUGH_CELL: i32 = 64;
/// How far the piers go under the band's springing: at least this, and to the ground under it.
const SINK: f64 = v(60.0);
/// The segments along the band's curve: 8 to a quarter.
const QUARTER: usize = 8;
/// The share of sites that are windows.
const WINDOWS: f64 = 0.5;
/// A fin's half length: 20 to 75 m; its half thickness 4 to 10 m; its height 30 to 100 m.
const FIN_HALF_LENGTH: (f64, f64) = (v(20.0), v(75.0));
const FIN_HALF_THICK: (f64, f64) = (v(4.0), v(10.0));
const FIN_HEIGHT: (f64, f64) = (v(30.0), v(100.0));
/// The volume of the biggest fin's bounding box, in Voxels cubed: its two lengths, thickness and
/// height.
const LARGEST_FIN: f64 = 2.0 * FIN_HALF_LENGTH.1 * 2.0 * FIN_HALF_THICK.1 * FIN_HEIGHT.1;
/// The window's ellipse: its half length as a share of the fin's, and its half height as a share of
/// the fin's height. Its middle is at `MIDDLE` of the fin's height.
const HOLE_LENGTH: (f64, f64) = (0.25, 0.4);
const HOLE_HEIGHT: (f64, f64) = (0.2, 0.3);
const MIDDLE: f64 = 0.45;
/// The greatest ball of any hole, in Voxels: 30 m.
pub const INRADIUS: f64 = v(30.0);

const SALT: u64 = 0xa4c4_1e55_0000_0003;
const ROUGH_SALT: u64 = 0xa4c4_0f0f_5eed_0004;

/// One box of the band: in the plane of the arch, centre `(x, y)`, the direction along it
/// `(tx, ty)` and half length `hl`.
#[derive(Clone, Copy, Debug)]
struct Bar {
    x: f64,
    y: f64,
    tx: f64,
    ty: f64,
    hl: f64,
}

/// A frame at a point of the ground: `e` along the plane of the arch, `n` across it, `u` up.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub origin: [f64; 3],
    pub e: [f64; 3],
    pub n: [f64; 3],
    pub u: [f64; 3],
}

impl Frame {
    /// The coordinates of `point` in the frame: along, up, across.
    fn of(&self, point: [f64; 3]) -> [f64; 3] {
        let from = minus(point, self.origin);
        [dot(from, self.e), dot(from, self.u), dot(from, self.n)]
    }
}

/// A free-standing arch. See the module documentation.
#[derive(Clone, Debug)]
pub struct Arch {
    pub frame: Frame,
    pub half_span: f64,
    pub height: f64,
    /// The half thickness in the plane and the half width across.
    pub thick: f64,
    pub wide: f64,
    bars: Vec<Bar>,
    /// The lowest a pier goes, below the springing.
    bottom: f64,
}

/// The unit direction `(x, y)` of a rational quarter circle: `t` from 0 to 1 goes from `(1, 0)` to
/// `(0, 1)`, with no sine or cosine (ADR 0003).
fn quarter(t: f64) -> (f64, f64) {
    let d = 1.0 + t * t;
    ((1.0 - t * t) / d, 2.0 * t / d)
}

impl Arch {
    fn new(frame: Frame, shape: (f64, f64, f64, f64), piers: (f64, f64)) -> Arch {
        let (half_span, height, thick, wide) = shape;
        // The curve, from the right foot over the top to the left foot.
        let point = |k: usize| -> (f64, f64) {
            // k from 0 to 2 * QUARTER.
            let (right, step) = if k <= QUARTER {
                (1.0, k)
            } else {
                (-1.0, 2 * QUARTER - k)
            };
            let (x, y) = quarter(step as f64 / QUARTER as f64);
            (right * x * half_span, y * height)
        };
        let mut bars = Vec::new();
        for k in 0..2 * QUARTER {
            let (a, b) = (point(k), point(k + 1));
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let length = (dx * dx + dy * dy).sqrt();
            bars.push(Bar {
                x: (a.0 + b.0) / 2.0,
                y: (a.1 + b.1) / 2.0,
                tx: dx / length,
                ty: dy / length,
                // Along the curve with the overlap that holds the bars together at the bends.
                hl: length / 2.0 + thick,
            });
        }
        // The piers: from each foot straight down.
        for (side, length) in [(1.0, piers.0), (-1.0, piers.1)] {
            bars.push(Bar {
                x: side * half_span,
                y: -length / 2.0 + thick / 2.0,
                tx: 0.0,
                ty: 1.0,
                hl: length / 2.0 + thick / 2.0,
            });
        }
        Arch {
            frame,
            half_span,
            height,
            thick,
            wide,
            bars,
            bottom: -piers.0.max(piers.1),
        }
    }

    /// The value of the bar `bar` at the point with plane coordinates `(x, y)` and `z` across, for
    /// the half thickness `thick` and half width `wide`.
    fn bar_value(bar: &Bar, x: f64, y: f64, z: f64, thick: f64, wide: f64) -> f64 {
        let (dx, dy) = (x - bar.x, y - bar.y);
        let along = dx * bar.tx + dy * bar.ty;
        let across = -dx * bar.ty + dy * bar.tx;
        (bar.hl - along.abs())
            .min(thick - across.abs())
            .min(wide - z.abs())
    }

    /// The greatest value of the bars, for the half thickness `thick` and half width `wide`.
    fn bars_value(&self, local: [f64; 3], thick: f64, wide: f64) -> f64 {
        let [x, y, z] = local;
        self.bars
            .iter()
            .map(|bar| Arch::bar_value(bar, x, y, z, thick, wide))
            .fold(f64::NEG_INFINITY, f64::max)
    }

    /// Whether the plane coordinates are in the arch's box: the cheap test that comes before the bars.
    fn near_box(&self, local: [f64; 3], thick: f64, wide: f64) -> bool {
        let [x, y, z] = local;
        x.abs() <= self.half_span + thick
            && z.abs() <= wide
            && y <= self.height + thick
            && y >= self.bottom - thick
    }
}

impl Shape for Arch {
    fn value(&self, point: [f64; 3]) -> f64 {
        self.bars_value(
            self.frame.of(point),
            self.thick * (1.0 + ROUGH),
            self.wide * (1.0 + ROUGH),
        )
    }

    fn slope(&self) -> f64 {
        1.0
    }

    fn covers(
        &self,
        seed: u64,
        point: [f64; 3],
        _shrink: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        self.covers_sized(seed, point, 0.0, cache)
    }

    fn covers_sized(
        &self,
        seed: u64,
        point: [f64; 3],
        size: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        let local = self.frame.of(point);
        // The half thickness and width at the wall's roughest, and thickened if a coarse Voxel.
        let (thick, wide) = (
            stand::thickened(self.thick, size, self.height),
            stand::thickened(self.wide, size, self.height),
        );
        if !self.near_box(local, thick * (1.0 + ROUGH), wide * (1.0 + ROUGH)) {
            return false;
        }
        if self.bars_value(local, thick * (1.0 + ROUGH), wide * (1.0 + ROUGH)) <= 0.0 {
            return false;
        }
        let rough = value_noise(
            seed ^ ROUGH_SALT,
            point.map(|c| c.floor() as i32),
            ROUGH_CELL,
            cache,
        );
        let (thick, wide) = (
            stand::thickened(self.thick * (1.0 + ROUGH * rough), size, self.height),
            stand::thickened(self.wide * (1.0 + ROUGH * rough), size, self.height),
        );
        self.bars_value(local, thick, wide) > 0.0
    }

    /// Below its top, along the line from the centre: the band's top is its crown's.
    fn depth(&self, point: [f64; 3]) -> f64 {
        let local = self.frame.of(point);
        // The crown's height at this distance along the span: the ellipse's `y` above `x`.
        let across = (local[0] / self.half_span).abs().min(1.0);
        let crown = self.height * (1.0 - across * across).sqrt();
        (crown + self.thick - local[1]).max(0.0)
    }
}

/// A fin: a slab in the plane `(e, u)`, the part of a window that is added.
#[derive(Clone, Copy, Debug)]
pub struct Fin {
    pub frame: Frame,
    pub half_length: f64,
    pub half_thick: f64,
    pub height: f64,
}

impl Shape for Fin {
    fn value(&self, point: [f64; 3]) -> f64 {
        let [x, y, z] = self.frame.of(point);
        (self.half_length - x.abs())
            .min(self.half_thick * (1.0 + ROUGH) - z.abs())
            .min(self.height - y)
            .min(y + SINK)
    }

    fn slope(&self) -> f64 {
        1.0
    }

    fn covers(
        &self,
        seed: u64,
        point: [f64; 3],
        _shrink: f64,
        cache: &mut Option<Corners>,
    ) -> bool {
        let [x, y, z] = self.frame.of(point);
        if x.abs() >= self.half_length || y > self.height || y < -SINK {
            return false;
        }
        let rough = value_noise(
            seed ^ ROUGH_SALT,
            point.map(|c| c.floor() as i32),
            ROUGH_CELL,
            cache,
        );
        z.abs() < self.half_thick * (1.0 + ROUGH * rough)
    }

    fn depth(&self, point: [f64; 3]) -> f64 {
        (self.height - self.frame.of(point)[1]).max(0.0)
    }
}

/// The hole of a window: an elliptic cylinder through its fin.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub frame: Frame,
    /// The ellipse's middle, along and up in the fin's plane.
    pub middle: (f64, f64),
    pub half_length: f64,
    pub half_height: f64,
    /// How far each way across the plane the hole goes: past the fin's walls.
    pub through: f64,
}

impl Shape for Window {
    /// Inside the ellipse, scaled by its least semi-axis so the slope is at most 1, and within the
    /// hole's reach across.
    fn value(&self, point: [f64; 3]) -> f64 {
        let [x, y, z] = self.frame.of(point);
        let (dx, dy) = (
            (x - self.middle.0) / self.half_length,
            (y - self.middle.1) / self.half_height,
        );
        let least = self.half_length.min(self.half_height);
        ((1.0 - (dx * dx + dy * dy).sqrt()) * least).min(self.through - z.abs())
    }

    fn slope(&self) -> f64 {
        1.0
    }
}

/// What a site holds: a band, or a fin with its hole.
pub enum Site {
    Band(Arch),
    Fin(Fin, Window),
}

/// How the allowance is worked out at a place.
type Rule = fn(&Ground<'_>, &'static str) -> f64;

/// The allowance of arches: the Biome row's density, on land or in the shallows.
fn arch_rule(ground: &Ground<'_>, _: &'static str) -> f64 {
    if ground.texel.elevation < -120 || ground.texel.family == Family::Ocean {
        return 0.0;
    }
    ground.density.unwrap_or(0.0)
}

/// What the two kinds of a site share: the rule, and the numbers of its cube.
#[derive(Clone, Copy)]
struct Sites {
    rule: Rule,
}

impl Sites {
    fn site(&self, map: &WorldMap, cell: [i32; 3]) -> Option<Site> {
        let mut dice = Dice {
            seed: map.seed() ^ SALT,
            cube: cell,
            drawn: 0,
        };
        let anchor = stand::anchor_in_cube(map, &mut dice, cell, CELL)?;
        let density = (self.rule)(&Ground::new(map, ARCHES, anchor.up), ARCHES);
        let draw = dice.next();
        if density <= 0.0 || draw >= density.min(1.0) {
            return None;
        }
        // The ground at the site is land or shallows.
        if anchor.elevation < -v(30.0) {
            return None;
        }
        let (ahead, aside) = tangents(anchor.up);
        let (x, y) = (dice.between((-1.0, 1.0)), dice.between((-1.0, 1.0)));
        let length = (x * x + y * y).sqrt().max(1e-6);
        let e = plus(plus([0.0; 3], ahead, x / length), aside, y / length);
        let n = cross(anchor.up, e);
        let window = dice.next() < WINDOWS;
        let frame = Frame {
            origin: anchor.point,
            e,
            n,
            u: anchor.up,
        };
        if window {
            return Some(Sites::fin(&mut dice, frame));
        }
        let half_span = dice.between(HALF_SPAN);
        let height = half_span * dice.between(HEIGHT);
        let thick = (half_span * dice.between(THICKNESS)).max(THINNEST);
        let wide = thick * dice.between(WIDTH);
        // The springing is the higher of the two feet's ground, and the sea level.
        let feet = [1.0, -1.0].map(|side| {
            let at = plus(anchor.point, e, side * half_span);
            stand::ground_at(map, at.map(|c| c / distance(at))).elevation
        });
        let spring = feet[0].max(feet[1]).max(0.0);
        // An arch does not stand on a stilt: a foot more than 60 m under the springing is not
        // a place for it (which also keeps the pier within the lattice's overhang).
        if spring - feet[0].min(feet[1]).min(spring) > MAX_STILT {
            return None;
        }
        let lift = spring - anchor.elevation;
        let frame = Frame {
            origin: plus(anchor.point, anchor.up, lift),
            ..frame
        };
        let piers = feet.map(|ground| (spring - ground).max(0.0) + SINK);
        Some(Site::Band(Arch::new(
            frame,
            (half_span, height, thick, wide),
            (piers[0], piers[1]),
        )))
    }

    fn fin(dice: &mut Dice, frame: Frame) -> Site {
        let half_length = dice.between(FIN_HALF_LENGTH);
        let half_thick = dice.between(FIN_HALF_THICK);
        let height = dice.between(FIN_HEIGHT);
        let hole = (
            half_length * dice.between(HOLE_LENGTH),
            height * dice.between(HOLE_HEIGHT),
        );
        let fin = Fin {
            frame,
            half_length,
            half_thick,
            height,
        };
        let window = Window {
            frame,
            middle: (0.0, height * MIDDLE),
            half_length: hole.0,
            half_height: hole.1,
            through: half_thick * (1.0 + ROUGH) + v(1.0),
        };
        Site::Fin(fin, window)
    }
}

/// The kind that adds the arches' bands and the windows' fins.
pub struct Arches {
    sites: Sites,
    /// What the rule reads of the Biome rows ([`Kind::allowed_by`]).
    allowed_by: AllowedBy,
}

impl Arches {
    pub fn new() -> Arches {
        Arches {
            sites: Sites { rule: arch_rule },
            allowed_by: AllowedBy::OwnRow,
        }
    }

    /// This kind with its own allowance, which the tests put it where they want it with.
    pub fn with_rule(mut self, rule: Rule) -> Arches {
        self.sites.rule = rule;
        self.allowed_by = AllowedBy::Anywhere;
        self
    }

    pub fn lattice(&self) -> Lattice {
        Lattice {
            edge: CELL,
            overhang: OVERHANG,
        }
    }

    pub fn cell_of(&self, point: [f64; 3]) -> [i32; 3] {
        point.map(|c| self.lattice().index(c))
    }

    fn cell(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<dyn Shape>>> {
        cached(at.planet, at.kind, cell, || {
            match self.sites.site(at.map, cell) {
                Some(Site::Band(arch)) => vec![Arc::new(arch) as Arc<dyn Shape>],
                Some(Site::Fin(fin, _)) => vec![Arc::new(fin) as Arc<dyn Shape>],
                None => Vec::new(),
            }
        })
    }

    /// The shapes of the cube `cell`: for the tests.
    pub fn shapes_of(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<dyn Shape>>> {
        self.cell(at, cell)
    }

    /// The site of the cube `cell`, with its numbers, made again: for the tests.
    pub fn site(&self, map: &WorldMap, cell: [i32; 3]) -> Option<Site> {
        self.sites.site(map, cell)
    }
}

impl Default for Arches {
    fn default() -> Arches {
        Arches::new()
    }
}

impl Kind for Arches {
    fn name(&self) -> &'static str {
        ARCHES
    }

    fn cache_key(&self) -> Option<u64> {
        let default = std::ptr::fn_addr_eq(self.sites.rule, arch_rule as Rule)
            && self.allowed_by == AllowedBy::OwnRow;
        default.then_some(0x6172_6368_6573_0001)
    }

    /// A band is lost at a level where it stands up 4 Voxels or fewer (see [`stand::thickened`]); a
    /// fin is not thickened, it keeps the normal rule, and is asked for while a Voxel's volume is
    /// not more than the biggest fin's ([`LARGEST_FIN`]).
    fn seen_at(&self, size: f64) -> bool {
        4.0 * size <= self.reach_above() || size * size * size <= LARGEST_FIN
    }

    fn effect(&self) -> Effect {
        Effect::Add
    }

    fn reach_above(&self) -> f64 {
        REACH_ABOVE
    }

    fn reach_aside(&self) -> f64 {
        REACH_ASIDE
    }

    fn allowance(&self, ground: &Ground<'_>) -> f64 {
        (self.sites.rule)(ground, ARCHES)
    }

    fn may_allow(&self, texel: &Texel) -> bool {
        texel.elevation >= -120
    }

    fn allowed_by(&self) -> AllowedBy {
        self.allowed_by
    }

    fn near(
        &self,
        at: Context<'_>,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
        visit: &mut dyn FnMut(&Arc<dyn Shape>) -> bool,
    ) -> bool {
        for cell in self.lattice().cells(low, high, margin) {
            for shape in self.cell(at, cell).iter() {
                if shape.reaches(low, high, margin) && visit(shape) {
                    return true;
                }
            }
        }
        false
    }
}

/// The kind that carves the holes of the windows: the same sites as [`Arches`]', and the same
/// allowance.
pub struct Windows {
    sites: Sites,
}

impl Windows {
    pub fn new() -> Windows {
        Windows {
            sites: Sites { rule: arch_rule },
        }
    }

    pub fn with_rule(mut self, rule: Rule) -> Windows {
        self.sites.rule = rule;
        self
    }

    pub fn lattice(&self) -> Lattice {
        Lattice {
            edge: CELL,
            overhang: OVERHANG,
        }
    }

    fn cell(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<dyn Shape>>> {
        cached(at.planet, at.kind, cell, || {
            match self.sites.site(at.map, cell) {
                Some(Site::Fin(_, window)) => vec![Arc::new(window) as Arc<dyn Shape>],
                _ => Vec::new(),
            }
        })
    }

    pub fn shapes_of(&self, at: Context<'_>, cell: [i32; 3]) -> Arc<Vec<Arc<dyn Shape>>> {
        self.cell(at, cell)
    }

    /// The site of the cube `cell`, with its numbers, made again: for the tests.
    pub fn site(&self, map: &WorldMap, cell: [i32; 3]) -> Option<Site> {
        self.sites.site(map, cell)
    }
}

impl Default for Windows {
    fn default() -> Windows {
        Windows::new()
    }
}

impl Kind for Windows {
    fn name(&self) -> &'static str {
        "arch windows"
    }

    fn cache_key(&self) -> Option<u64> {
        std::ptr::fn_addr_eq(self.sites.rule, arch_rule as Rule).then_some(0x6172_6368_7769_6e64)
    }

    /// The windows are cut in the fins, which are asked for while a Voxel's volume is not more than
    /// the biggest fin's ([`LARGEST_FIN`]).
    fn seen_at(&self, size: f64) -> bool {
        size * size * size <= LARGEST_FIN
    }

    fn effect(&self) -> Effect {
        Effect::Carve
    }

    /// The windows are cut in the arches' fins: asked where the arches are allowed.
    fn allowed_as(&self) -> Option<&'static str> {
        Some(ARCHES)
    }

    /// As the arches': a fin is at most this far to the side of its site.
    fn reach_aside(&self) -> f64 {
        REACH_ASIDE
    }

    /// From the fin's top, down to the Relief: nothing under the ground is carved.
    fn band(&self) -> (f64, f64) {
        (REACH_ABOVE, 0.0)
    }

    fn inradius(&self) -> f64 {
        INRADIUS
    }

    fn allowance(&self, ground: &Ground<'_>) -> f64 {
        (self.sites.rule)(ground, ARCHES)
    }

    fn near(
        &self,
        at: Context<'_>,
        low: [f64; 3],
        high: [f64; 3],
        margin: f64,
        visit: &mut dyn FnMut(&Arc<dyn Shape>) -> bool,
    ) -> bool {
        for cell in self.lattice().cells(low, high, margin) {
            for shape in self.cell(at, cell).iter() {
                if shape.reaches(low, high, margin) && visit(shape) {
                    return true;
                }
            }
        }
        false
    }
}
