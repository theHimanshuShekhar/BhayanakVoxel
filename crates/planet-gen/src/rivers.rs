//! Rivers and lakes, per brick (#292, `docs/terrain.md` "Rivers and lakes"): the channels that
//! the world map's routing says a brick has near it, carved into its Relief and filled with water,
//! and the water of the lakes. Nothing is stored below the map: a brick reads the texels around
//! it (the 5 by 5 around the one it is over, which holds every river edge that can reach it, see
//! [`REACH`]) and makes the channels from them, the same ones whichever brick, level, thread or
//! face asks.
//!
//! **A river edge** runs from the node of a texel that drains enough ([`threshold_code`]) to the node of
//! its dominant receiver (`Texel::receiver`). A node is its texel's centre moved by a hash
//! ([`JITTER`] of a texel), so the rivers do not run along the grid. The edge is a Hermite
//! spline between the two nodes, whose tangents are the mean flow directions (`Texel::flow`) at the
//! two ends, with a meander that is zero at the ends: smooth through every texel, and a tributary
//! joins along the main stem's direction. The edge is made from its two texels alone, so it is the
//! same from either side of a texel edge, or of the cube's seams.
//!
//! **Size:** the width is [`WIDTH`] times the square root of the texels that drain through (the
//! drainage field, 16 steps to the doubling): about twice the prototype's (#206), 5 m where a river
//! starts and about 113 m at the biggest mouths. The depth follows the width ([`depth`]). The
//! water's surface at a node is the Relief there less a drop that follows the depth, and along an
//! edge it falls from the one end's to the other's, never rising: a stepped surface that falls
//! downhill. A river's mouth is at sea level, flared; a river that runs into a lake ends at the
//! lake's level. A lake is water up to its stored level (`Texel::lake`), over the Relief.
//!
//! **The Relief near a river:** the detail is damped towards the channel (the valley the river
//! made is smooth), the channel is cut through it ([`Near::shape`]): a parabola of water, banks
//! that rise to meet the Relief, steeper for the narrow rivers (a gorge), and where the Relief
//! dips below the water beside the channel a levee holds the water.
//!
//! **At coarse levels** (ADR 0002, ADR 0012, #266) a Voxel is a sample `size` Voxels wide, and:
//!
//! * a river is drawn at a level exactly while it is at least 1/8 of that level's Voxel wide
//!   ([`CUTOFF`]); below that it fills in (no channel, no water, no tint);
//! * where a channel cuts a gorge deeper than it is wide, the gorge is carved at least about
//!   one Voxel wide ([`Near::shape`]), narrowing smoothly to its true width as the levels get finer;
//! * a coarse Voxel that a river crosses takes the water Material, and its shape does not change
//!   ([`Near::crosses`]).
//!
//! **Bounds:** [`Near::bounds`] knows, for the edges and lakes that can reach a brick's box, the
//! lowest the ground can be, the highest, and the highest water, from the box's own distance
//! from each edge and place along it, so the shortcuts of `planet` hold with a river near and
//! a brick a few widths from a channel is decided as if there were none. A brick with none
//! near has no [`Near`] and costs one lookup (the map's bit for its texel, `WorldMap::wet_near`)
//! where no river or lake is within three texels, and the scan of the texels where one is.
//!
//! The floats are `+ - * /` and `sqrt` only (ADR 0003), so the same on every machine.

mod falls;
pub(crate) use falls::{FallRoutes, mist_falls};

use brick_store::VOXELS_PER_METRE as VPM;
use std::rc::Rc;

use crate::hash;
use crate::world_map::{NO_LAKE, NO_RECEIVER, WarpCache, WorldMap, wet_reach};

/// The catchment area, in square kilometres, from which a texel's river is drawn: 128 texels of
/// the old 320 km map's mean texel area, about 6.5 km², where a river is about 5 m wide (#397).
/// In area rather than texels it is the same river at every radius and map size.
pub(crate) const THRESHOLD_KM2: f64 = 6.544_984_694_978_736;
/// Metres of width for each square root of a square kilometre of catchment: twice the old
/// prototype's 0.45 m per square root of a 320 km map texel, so the same catchment gives the same
/// width at every radius and map size (#397).
pub(crate) const WIDTH_PER_SQRT_KM2: f64 = 1.990_046_300_954_892_5;
/// A river is drawn at a level while its width is at least this share of the level's Voxel.
pub(crate) const CUTOFF: f64 = 1.0 / 8.0;
/// How far a node is moved from its texel's centre, as a share of a texel.
const JITTER: f64 = 0.2;
/// How much wider a river's mouth is at the sea than the river upstream.
const FLARE: f64 = 1.3;
/// Segments of an edge's spline.
const PARTS: usize = 6;
/// The farthest a river reaches the ground from its centreline, in metres: the damping of the
/// detail, the banks and the lip all end by then. A texel is about 245 m, so with the nodes'
/// jitter and the meander, an edge that starts two texels from a point cannot reach it, and the
/// 5 by 5 texels hold every edge that can (a test widens the box and finds no more). The fade's
/// outer end is capped here (`fade_outer`): a channel farther than this is not in the brick's
/// `Near` at all and cannot touch it, so its cut must have ended by `REACH` whatever its `rise`.
pub(crate) const REACH: f64 = 190.0;
/// The widest half-width a gorge is thickened to, in metres.
const THICK_MAX: f64 = 128.0;
/// Lakes' water reaches this many texel-chords from the lake texel's centre.
const LAKE_REACH: f64 = 1.25;
/// How deep the bank Material goes, in Voxels: 50 cm. The Material is the Biome's own `bank` (#294).
pub(crate) const BANK_DEPTH: f64 = 0.5 * VPM;

/// How steeply a river's own ledge falls from the lip of its fall, in metres a metre: under the
/// cliff tests' 5.
const LEDGE_SLOPE: f64 = 4.0;

/// The slope of a river's surface along its edge (metres of fall a metre along) from which a
/// stretch is a fall (#366, `docs/water.md` "Falls"): the water at 0.3 falls a metre in three, a
/// gorge's cascade. Where a river reaches a cliff coast the channel cuts down to the sea along
/// [`Edge::level_at`], and is steeper than this over its last stretch.
pub(crate) const STEEP: f64 = 0.3;
/// The two metres of fall at a node, or more, that make a ledge a fall (`by_a_fall`'s rule).
const LEDGE: f64 = 2.0;

/// How far a bed that is under its water is under it at least, in Voxels. With less, Voxels of the
/// bed whose centres are under the surface have air over them on the tilted grid, and the dry
/// steps show through the water as a zigzag (#621).
const BED_UNDER: f64 = 1.0;
/// The most a junction's water surface may stand above the ground beside it, in metres (#334).
const JUNCTION_WALL: f64 = 0.5;
/// How thick a fall's curtain is above its face, in Voxels: one or two (`docs/water.md`,
/// "Falls"). The sheet is Material water filled from the face ground up to this many Voxels
/// (capped at the upper water's surface), as wide as the river at the lip and as long as the
/// face from the upper water to the lower water or the ground.
pub(crate) const CURTAIN: f64 = 6.0;

/// The least slope of the walls of a straight stretch: a fall runs in a narrow rock channel.
const CHUTE_WALL: f64 = 1.5;

/// How much deeper than a river of its width a tall fall's chute is cut, in metres.
const CHUTE_DEEPER: f64 = 0.4;

/// Past the node where a tall fall's reach starts, how far along its chord, in metres, the reach
/// above has given up what is left of its own fall and stands at the lower one's level.
const CHUTE_JOIN: f64 = 6.0;
/// `2^(k/32)` for `k` in 0 to 31, by repeated multiplication (no `powf`).
const ROOT: [f64; 32] = {
    let step = 1.021_897_148_654_116_7; // 2^(1/32)
    let mut t = [1.0; 32];
    let mut k = 1;
    while k < 32 {
        t[k] = t[k - 1] * step;
        k += 1;
    }
    t
};

/// The mean area of a map's texels in square kilometres: a sphere's area over its six square
/// faces of `size` texels a side. The drainage counts texels, so physical areas use this mean.
pub(crate) fn mean_texel_area_km2(radius_voxels: i32, size: u32) -> f64 {
    let km = f64::from(radius_voxels) / VPM / 1000.0;
    let n = f64::from(size);
    4.0 * std::f64::consts::PI * km * km / (6.0 * n * n)
}

/// The drainage code at which a texel's catchment reaches [`THRESHOLD_KM2`] on a map whose mean
/// texel area is `area_km2`. The code is 16 steps of log base 2; only `+ - * /` are used, so it
/// is the same on every machine.
pub(crate) fn threshold_code(area_km2: f64) -> u8 {
    code_for(THRESHOLD_KM2, area_km2)
}

/// The drainage code at which a texel's catchment reaches `catchment_km2`, as
/// [`threshold_code`].
pub(crate) fn code_for(catchment_km2: f64, area_km2: f64) -> u8 {
    const STEP: f64 = 1.044_273_782_427_413_8; // 2^(1/16)
    const HALF: f64 = 1.021_897_148_654_116_7; // 2^(1/32)
    let mut texels = catchment_km2 / area_km2;
    let mut exp = 0i32;
    while texels >= 2.0 {
        texels *= 0.5;
        exp += 1;
    }
    while texels < 1.0 {
        texels *= 2.0;
        exp -= 1;
    }
    let (mut frac, mut scale) = (0u32, 1.0f64);
    while frac < 16 && scale * STEP <= texels {
        scale *= STEP;
        frac += 1;
    }
    let mut code = exp * 16 + frac as i32;
    if frac < 16 && texels >= scale * HALF {
        code += 1;
    }
    code.clamp(0, 255) as u8
}

/// The width in metres of a river whose texel has drainage code `d` on a map whose mean texel
/// area is `area_km2`: [`WIDTH_PER_SQRT_KM2`] times the square root of its catchment in km².
pub(crate) fn width(d: u8, area_km2: f64) -> f64 {
    let whole = f64::from(1u32 << (d / 32));
    WIDTH_PER_SQRT_KM2 * area_km2.sqrt() * whole * ROOT[usize::from(d % 32)]
}

/// [`threshold_code`] for a map of `radius_voxels` and `size`.
pub(crate) fn threshold_for(radius_voxels: i32, size: u32) -> u8 {
    threshold_code(mean_texel_area_km2(radius_voxels, size))
}

/// [`width`] for a map of `radius_voxels` and `size`.
pub(crate) fn width_for(radius_voxels: i32, size: u32, d: u8) -> f64 {
    width(d, mean_texel_area_km2(radius_voxels, size))
}

/// How deep the water is in the middle of a river of half-width `hw` metres: about twice the
/// prototype's.
pub(crate) fn depth(hw: f64) -> f64 {
    (0.6 + 0.14 * hw).min(12.0)
}

/// How far the water's surface is below the Relief at a river's node, in metres.
fn drop(hw: f64) -> f64 {
    0.6 * depth(hw) + 0.3
}

/// How far from the centreline the channel's own floor (the bed, and the bank that rises from the
/// water at the wall's slope) takes the ground over the Relief: the ground falls from the Relief
/// to the floor between the half-width and this. It is 0.5 half-widths and 2 m beyond the
/// half-width, and 0.6 m wider for each metre of `rise` (how far the Relief, detail and all, is
/// from the water or the bed): the steeper valleys of #383 have walls of 50 m and more, and a
/// skirt of a few metres made them cliffs of a slope of 16. The wide skirt keeps the wall at a
/// slope of about 5 at the steepest (the river cliff test holds it), and [`Near::bounds`] reads it
/// with the greatest `rise` over the hull.
fn core_end(hw_e: f64, rise: f64) -> f64 {
    hw_e * 1.5 + 2.0 + rise * 0.6
}

/// Whether the box of `corners`, on a planet of radius `planet` Voxels, is so wide that no river
/// or lake can bring down the upper bound of its ground: then [`Near::bounds`]'s `high` is not
/// below the `high` without any, but for the rounding of metres and back, and a box that the
/// ground without rivers already reaches into can be answered without looking for them.
///
/// The proof is in [`Near::bounds_moved`], with `rho` the hull's radius: the far end of the
/// distance to a channel is `s_hi >= rho` metres. Every channel's fade is out by [`REACH`], so for
/// `rho > REACH` the least fade `fade_lo` is 0 for all of them: the damped detail's top is at
/// least the detail's, nothing is carved from it, no channel holds the whole hull in its core
/// (`s_hi <= 60`) to cap it, and the lips and lakes only raise it. A warped [`Near`] takes the
/// `rho` of the warped box instead, whose cone holds the direction of every point of this one, so
/// it is at least half of this one's: hence the margin, [`WIDE`] being over ten times [`REACH`]'s
/// half.
pub(crate) fn too_wide_to_cut(corners: &[[f64; 3]], planet: f64) -> bool {
    let centre = norm(corners.iter().fold([0.0; 3], |sum, &c| add(sum, norm(c))));
    let rho = corners
        .iter()
        .map(|&c| chord(norm(c), centre))
        .fold(0.0, f64::max);
    rho * planet / VPM > WIDE
}

/// The radius over which a box is [too wide to cut](too_wide_to_cut), in metres.
const WIDE: f64 = 1000.0;

/// The outer reach of a channel's fade: 2.5 half-widths and 30 m, and 0.4 m wider for each metre
/// of `rise` so that the fade too stays under a slope of about 5.
fn fade_outer(hw_e: f64, rise: f64) -> f64 {
    (hw_e * 2.5 + 30.0 + rise * 0.4).min(REACH)
}

/// How much of a channel's cut a point `s` metres from the centreline has, for a channel whose
/// half-width with a gorge is `hw_e` and whose `rise` is bounded above by the one given.
fn fade_at(hw_e: f64, rise: f64, s: f64) -> f64 {
    let outer = fade_outer(hw_e, rise);
    if s >= outer {
        return 0.0;
    }
    let inner = (hw_e * 1.4 + 3.0).min(outer - 20.0);
    1.0 - smoothstep(inner, outer, s)
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn mul(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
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
fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { mul(a, 1.0 / l) } else { a }
}
/// The distance between two points of the unit sphere along the chord.
fn chord(a: [f64; 3], b: [f64; 3]) -> f64 {
    let d = sub(a, b);
    dot(d, d).sqrt()
}

/// Two numbers in `[-1, 1)` from the hash of a texel and a salt.
fn jitter_of(seed: u64, face: usize, i: u32, j: u32, salt: i32) -> (f64, f64) {
    let h = hash(
        seed ^ 0x2b99_2ddf_a232_49d6,
        [face as i32 * 4 + salt, i as i32, j as i32],
    );
    let f = |bits: u64| (bits >> 11) as f64 / 9_007_199_254_740_992.0 * 2.0 - 1.0;
    (f(h), f(h.rotate_left(29) ^ 0x9e37_79b9_7f4a_7c15))
}

/// The direction the water leaves a texel in, `(di, dj)`, from `Texel::flow` (a pseudo-angle in
/// 256 steps from `+i` through `+j`, `-i` and `-j`; see `routing::quantise_direction`).
fn flow_direction(code: u8) -> (f64, f64) {
    let p = f64::from(code) / 64.0;
    let (q, f) = ((p as u32).min(3), p - f64::from((p as u32).min(3)));
    match q {
        0 => (1.0 - f, f),
        1 => (-f, 1.0 - f),
        2 => (-(1.0 - f), -f),
        _ => (f, -(1.0 - f)),
    }
}

/// One river edge: a polyline of unit directions with what is known along it.
#[derive(Clone, Debug)]
struct Edge {
    pts: [[f64; 3]; PARTS + 1],
    /// Half-width in metres at the two ends.
    hw: [f64; 2],
    /// The water's surface in Voxels above sea level at the two ends.
    level: [f64; 2],
    /// Whether the reach is a tall fall's: the surface then falls evenly, not eased (see
    /// [`Edge::level_at`]).
    straight: bool,
    /// Where a straight stretch starts at this one's end, how fast it falls there (a level a
    /// distance, both in Voxels), else 0: the round end of this one goes on falling so, and does
    /// not hang at the end's level over what falls away from there.
    past: f64,
    /// The direction [`Edge::past`] is measured along: the next reach's chord, so that the two
    /// reaches have one level past the node however the river bends there.
    past_along: [f64; 3],
    /// A cap of the unit sphere that holds the polyline: centre and radius (a chord).
    centre: [f64; 3],
    radius: f64,
}

/// The rivers and lakes that can reach a brick, and the bounds they put on it.
#[derive(Clone, Debug)]
pub(crate) struct Near {
    edges: Vec<Edge>,
    /// Lake texels: the centre of the texel and the lake's level in Voxels above sea level.
    lakes: Vec<([f64; 3], f64)>,
    /// What this was made for: the texels (face, i0, i1, j0, j1) its points are over, and the
    /// Voxel size, so that a point can be asked whether it is one of them.
    boxes: Vec<(usize, i32, i32, i32, i32)>,
    size: f64,
    /// The middle of the points this was made for (a unit vector) and the farthest of them from it
    /// (a chord): the edges and lakes held are those within [`REACH`] of any point within `around`
    /// of `centre`, and no other point is known to have all of its own.
    centre: [f64; 3],
    around: f64,
    texel_chord: f64,
    /// The sea's radius in Voxels, which turns a distance on the unit sphere into one in Voxels
    /// whatever the radius of the point, so that a direction can be asked as well as a point.
    planet: f64,
    /// The shared map warp (#417) when this was built from a brick's physical corners: the
    /// channels are the map's, and a query's point is moved by the same warp the Relief reads
    /// the map at, so the channels stay in their valleys. `None` for a test build on the map's
    /// own coordinates.
    warp: Option<crate::world_map::warp::Warp>,
}

/// What one channel does to the ground at a point it reaches: how much of it (1 in the channel
/// and by its banks, fading to 0 at its outer reach), the height of its floor there, and of its
/// levee, in metres above sea level. `fade` is for the cut (driven by the Relief above the water,
/// `rise`); `lift_fade` is for the levee (driven by how far the water is above the Relief,
/// `levee_rise`), so a levee is not raised by its own valley's walls and a channel's cut is not
/// widened by a levee it does not have.
#[derive(Clone, Copy, Debug)]
struct Reach {
    fade: f64,
    lift_fade: f64,
    floor: f64,
    levee: f64,
    /// How far the Relief is above the water here, used for the channel's skirt.
    rise: f64,
    /// The greatest rate at which the channel's water surface changes along its course, metres
    /// a metre.
    grad: f64,
    /// The distance to the centreline, the channel's true and thickened half-widths, and its
    /// surface.
    s: f64,
    half: f64,
    raw_half: f64,
    water: f64,
    /// Its edge's place in [`Near::edges`].
    edge: usize,
}

impl Reach {
    const NONE: Reach = Reach {
        fade: 0.0,
        lift_fade: 0.0,
        floor: 0.0,
        levee: 0.0,
        rise: 0.0,
        grad: 0.0,
        s: 0.0,
        half: 0.0,
        raw_half: 0.0,
        water: 0.0,
        edge: 0,
    };
}

/// The range of the ground and the water over the points of one brick, with the edges and lakes
/// of a [`Near`] (see [`Near::bounds`]), in Voxels above sea level.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bounds {
    /// Whether any edge or lake can reach the brick at all.
    pub reached: bool,
    /// The lowest the ground can be there (the base's if none can be reached).
    pub low: f64,
    /// The highest the ground can be there (the base's if none can be reached).
    pub high: f64,
    /// The highest the water can be there (negative infinity if there is none), the channels' and
    /// lakes' surfaces and the wet film of a junction step under [`LEDGE`] (0.12 m over the lip's
    /// ground, [`CURTAIN`] Voxels on a tall fall's chute).
    pub water: f64,
    /// The lowest the water can be there (positive infinity if there is none): a brick over a fall
    /// has the upper pool's surface and the lower one's, and the bed under the lower one is within
    /// the reach of that one (`Planet::water_surface_in_reach`).
    pub water_low: f64,
    /// The highest the top of a Glacier's ice can be there (#418), negative infinity if there is
    /// none: what the map says, filled in by `Planet`, not by the channels.
    pub ice: f64,
}

/// What the rivers and lakes do at a point.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shaped {
    /// The ground's height less the map's elevation there, in Voxels: the detail damped near a
    /// river, with the channel cut through it.
    pub offset: f64,
    /// The water's surface in Voxels above sea level, or negative infinity.
    pub water: f64,
    /// Whether the ground's top [`BANK_DEPTH`] is the bank Material.
    pub bank: bool,
    /// The share of the detail (and of the beds' step in it) that the rivers and lakes leave: 1
    /// away from them, 0 in a channel.
    pub kept: f64,
    /// Where a fall's curtain raised the water (#370), what stood there without it.
    pub beneath_curtain: Option<f64>,
}

impl Shaped {
    /// With no curtain where a Glacier's ice, its top `ice` Voxels above the sea, lies on the
    /// ground of the map's `elevation` (#418): a fall is not drawn under a Glacier or through its
    /// thin edge.
    pub(crate) fn under_ice(mut self, ice: f64, elevation: f64) -> Self {
        let ground = elevation + self.offset;
        if let Some(beneath) = self.beneath_curtain
            && ice > ground
        {
            self.water = if beneath > ground {
                beneath
            } else {
                f64::NEG_INFINITY
            };
        }
        self
    }
}

/// Texels as (face, i, j).
type Texels = Vec<(usize, u32, u32)>;

/// Whether the lakes are water to a level whose cutoff is `cutoff` metres: a lake is, as the
/// rivers are, while its texel is at least [`CUTOFF`] of the Voxel wide: beyond that it is no more
/// than the flat floor its basin has in the Relief.
fn lakes_seen(map: &WorldMap, cutoff: f64) -> bool {
    let texel_chord = std::f64::consts::FRAC_PI_2 / f64::from(map.size());
    texel_chord * f64::from(map.radius()) / VPM >= cutoff
}

/// The edges and lakes that the texels of some boxes make (see [`Near::scan`]), for any brick
/// over them: found once, and kept by the thread for the next brick over the same boxes.
struct Scanned {
    map: u64,
    size: f64,
    boxes: Vec<(usize, i32, i32, i32, i32)>,
    /// Every edge from a texel of the boxes and two more about them that can reach the boxes'
    /// own points, and the lakes there, as (the centre of the texel, the level).
    edges: Vec<Edge>,
    lakes: Vec<([f64; 3], f64)>,
}

/// How many boxes a thread keeps the scan of.
const SCANNED_KEPT: usize = 4;

thread_local! {
    static SCANNED: std::cell::RefCell<Vec<std::rc::Rc<Scanned>>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

impl Scanned {
    fn of(
        map: &WorldMap,
        boxes: &[(usize, i32, i32, i32, i32)],
        size: f64,
        cutoff: f64,
    ) -> std::rc::Rc<Scanned> {
        let kept = SCANNED.with(|kept| {
            let mut kept = kept.borrow_mut();
            let at = kept
                .iter()
                .position(|k| k.map == map.uid() && k.size == size && k.boxes == boxes)?;
            // The most recent first.
            let found = kept.remove(at);
            kept.insert(0, found.clone());
            Some(found)
        });
        if let Some(found) = kept {
            return found;
        }
        let made = std::rc::Rc::new(Scanned::scan(map, boxes, size, cutoff));
        SCANNED.with(|kept| {
            let mut kept = kept.borrow_mut();
            kept.insert(0, made.clone());
            kept.truncate(SCANNED_KEPT);
        });
        made
    }

    fn scan(
        map: &WorldMap,
        boxes: &[(usize, i32, i32, i32, i32)],
        size: f64,
        cutoff: f64,
    ) -> Scanned {
        let texel_chord = std::f64::consts::FRAC_PI_2 / f64::from(map.size());
        // The boxes' own extent: a cap about the corners of their texels, that holds every point
        // over them.
        let mut corners = Vec::new();
        for &(face, i0, i1, j0, j1) in boxes {
            for (i, j) in [(i0, j0), (i1, j0), (i0, j1), (i1, j1)] {
                let (fi, fj) = (f64::from(i), f64::from(j));
                for (di, dj) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                    corners.push(map.node_of(face, fi + di, fj + dj));
                }
            }
        }
        let mut centre = [0.0; 3];
        for &c in &corners {
            centre = add(centre, c);
        }
        let centre = norm(centre);
        let around = corners
            .iter()
            .map(|&c| chord(c, centre))
            .fold(0.0, f64::max)
            + 0.1 * texel_chord;
        let (starts, lake_texels) = Scanned::gather(map, boxes, cutoff);
        Scanned::make(
            map,
            boxes,
            size,
            cutoff,
            (centre, around),
            starts,
            lake_texels,
        )
    }

    /// The texels that start an edge and the lake texels, over the boxes and two texels more:
    /// those that can make an edge or a lake at `cutoff`, in any order and perhaps twice. On a
    /// face, only the squares of texels that hold one are walked (see [`WorldMap::water_texels`]);
    /// beyond its edges every texel is.
    fn gather(
        map: &WorldMap,
        boxes: &[(usize, i32, i32, i32, i32)],
        cutoff: f64,
    ) -> (Texels, Texels) {
        let (radius, size) = (map.radius(), map.size());
        let n = size as i32;
        let lakes = lakes_seen(map, cutoff);
        // An edge is made of its two texels' drainage: it is no wider than [`FLARE`] of the width
        // of the greater (at least the smallest river's), so below this code none is as wide as
        // the cutoff, and [`Edge::make`] would drop it.
        let least = threshold_for(radius, size);
        let wide = (0..=u8::MAX).find(|&d| FLARE * width_for(radius, size, d.max(least)) >= cutoff);
        let mut starts: Texels = Vec::new();
        let mut lake_texels: Texels = Vec::new();
        let mut look = |f: usize, ti: u32, tj: u32| {
            let texel = map.texel(f, ti, tj);
            if lakes && texel.lake != NO_LAKE {
                lake_texels.push((f, ti, tj));
            }
            // A river's texel starts an edge to its receiver: where the river leaves a lake
            // too, and where its dominant receiver drains less than the texel itself.
            if map.is_river(f, ti, tj) && texel.receiver != NO_RECEIVER {
                starts.push((f, ti, tj));
            }
            // A river that goes sideways on a fall passes here, and may start beyond the pad.
            for &start in map.falls().through(map, (f, ti, tj)) {
                starts.push(map.texel_of(start));
            }
        };
        let pad = (wet_reach(radius, size) - 1).max(0);
        for &(face, i0, i1, j0, j1) in boxes {
            let (a0, a1, b0, b1) = (i0 - pad, i1 + pad, j0 - pad, j1 + pad);
            for j in b0..=b1 {
                // A row on the face has only its ends beyond the edges.
                let runs = if (0..n).contains(&j) {
                    [(a0, a1.min(-1)), (a0.max(n), a1)]
                } else {
                    [(a0, a1), (1, 0)]
                };
                for (from, to) in runs {
                    for i in from..=to {
                        let (f, ti, tj) = map.resolve(face, i, j);
                        look(f, ti, tj);
                    }
                }
            }
            let on_face = |a: i32, b: i32| {
                let (a, b) = (a.max(0), b.min(n - 1));
                (a <= b).then_some((a as u32, b as u32))
            };
            if let (Some(i), Some(j)) = (on_face(a0, a1), on_face(b0, b1)) {
                map.water_texels(face, i, j, lakes, wide, &mut |i, j| look(face, i, j));
            }
        }
        (starts, lake_texels)
    }

    /// [`Scanned::gather`] texel by texel, every one: what it is held to.
    #[cfg(test)]
    fn gather_walked(map: &WorldMap, boxes: &[(usize, i32, i32, i32, i32)]) -> (Texels, Texels) {
        let mut starts: Texels = Vec::new();
        let mut lake_texels: Texels = Vec::new();
        let pad = (wet_reach(map.radius(), map.size()) - 1).max(0);
        for &(face, i0, i1, j0, j1) in boxes {
            for j in j0 - pad..=j1 + pad {
                for i in i0 - pad..=i1 + pad {
                    let (f, ti, tj) = map.resolve(face, i, j);
                    let texel = map.texel(f, ti, tj);
                    if texel.lake != NO_LAKE {
                        lake_texels.push((f, ti, tj));
                    }
                    if map.is_river(f, ti, tj) && texel.receiver != NO_RECEIVER {
                        starts.push((f, ti, tj));
                    }
                    for &start in map.falls().through(map, (f, ti, tj)) {
                        starts.push(map.texel_of(start));
                    }
                }
            }
        }
        (starts, lake_texels)
    }

    /// The edges and lakes of the gathered texels, for a cap of `around` about `centre` that
    /// holds every point over the boxes.
    fn make(
        map: &WorldMap,
        boxes: &[(usize, i32, i32, i32, i32)],
        size: f64,
        cutoff: f64,
        (centre, around): ([f64; 3], f64),
        mut starts: Texels,
        mut lake_texels: Texels,
    ) -> Scanned {
        let reach = REACH * VPM / f64::from(map.radius());
        let texel_chord = std::f64::consts::FRAC_PI_2 / f64::from(map.size());
        starts.sort_unstable();
        starts.dedup();
        lake_texels.sort_unstable();
        lake_texels.dedup();
        let edges = starts
            .into_iter()
            .filter_map(|start| Edge::make(map, start, cutoff, centre, around + reach))
            .collect();
        let lake_texels = if lakes_seen(map, cutoff) {
            lake_texels
        } else {
            Vec::new()
        };
        let lakes = lake_texels
            .into_iter()
            .filter(|&(f, i, j)| {
                chord(map.texel_direction(f, i, j), centre)
                    <= around + reach + LAKE_REACH * texel_chord
            })
            .map(|(f, i, j)| {
                (
                    map.texel_direction(f, i, j),
                    map.lake_level(map.texel(f, i, j).lake),
                )
            })
            .collect();
        Scanned {
            map: map.uid(),
            size,
            boxes: boxes.to_vec(),
            edges,
            lakes,
        }
    }
}

impl Near {
    /// The rivers and lakes that can reach the points in the hull of physical `corners`
    /// (unit-less points of a brick, any radius), for Voxels `size` apart: `None` where there is
    /// none. The hull is read where the shared map warp (#417) moves it to, so the channels are
    /// the map's channels around the warped places the Relief reads, and the queries' points are
    /// warped the same way.
    pub fn build(map: &WorldMap, corners: &[[f64; 3]], size: f64) -> Option<Near> {
        let warp = map.warp();
        let (unit_low, unit_high) = crate::world_map::warp::direction_box(corners)?;
        let (warped_low, warped_high) = warp.warped_box_quick(unit_low, unit_high, size);
        let warped = crate::world_map::warp::box_corners((warped_low, warped_high));
        let mut near = Near::scan(map, &warped, size, true)?;
        near.warp = Some(warp);
        Some(near)
    }

    /// [`Near::build`] on the map's own coordinates, with no warp: for tests of the channels'
    /// geometry in the coordinates the map built them in.
    #[cfg(test)]
    pub(crate) fn build_map(map: &WorldMap, corners: &[[f64; 3]], size: f64) -> Option<Near> {
        Near::scan(map, corners, size, true)
    }

    /// [`Near::build`], which skips the scan for the bricks that the map's bits say have no water
    /// near them if `quick`: a test holds it to the scan it skips.
    fn scan(map: &WorldMap, corners: &[[f64; 3]], size: f64, quick: bool) -> Option<Near> {
        let n = map.size() as i32;
        let cutoff = size / VPM * CUTOFF;
        let reach_texels = wet_reach(map.radius(), map.size());
        // A brick far smaller than a texel, over a texel with no river or lake within the scan
        // below (from the map's bit for it): there is nothing to find, from one lookup, which is
        // nearly every brick. The brick's corners are within a texel of the first's, which is
        // not near a face's edge, where the scan would leave the face.
        if let Some(&first) = corners.first().filter(|_| quick) {
            let texel_chord = std::f64::consts::FRAC_PI_2 / f64::from(map.size());
            let (f, x, y) = map.position_of(first);
            let (i, j) = (x as i32, y as i32);
            let inside = |k: i32| (reach_texels..n - reach_texels).contains(&k);
            if inside(i)
                && inside(j)
                && !map.wet_near(f, i as u32, j as u32)
                && corners
                    .iter()
                    .all(|&c| chord(norm(c), norm(first)) <= 0.25 * texel_chord)
            {
                return None;
            }
        }
        // The texel box of each face the corners are on.
        let mut boxes: Vec<(usize, i32, i32, i32, i32)> = Vec::with_capacity(2);
        let mut centre = [0.0; 3];
        let planet = f64::from(map.radius());
        for &c in corners {
            let r = dot(c, c).sqrt();
            centre = add(centre, mul(c, 1.0 / r));
            let (f, x, y) = map.position_of(c);
            let (i, j) = ((x as i32).clamp(0, n - 1), (y as i32).clamp(0, n - 1));
            match boxes.iter_mut().find(|b| b.0 == f) {
                Some(b) => {
                    b.1 = b.1.min(i);
                    b.2 = b.2.max(i);
                    b.3 = b.3.min(j);
                    b.4 = b.4.max(j);
                }
                None => boxes.push((f, i, i, j, j)),
            }
        }
        let centre = norm(centre);
        let around = corners
            .iter()
            .map(|&c| chord(norm(c), centre))
            .fold(0.0, f64::max);
        let reach = REACH * VPM / planet;
        let texel_chord = std::f64::consts::FRAC_PI_2 / f64::from(map.size());
        // What the texels of the boxes make is the same for every brick over them, so a thread
        // keeps the last few: the bricks of a ring are over a few boxes, and each is found once.
        let scanned = Scanned::of(map, &boxes, size, cutoff);
        let edges: Vec<Edge> = scanned
            .edges
            .iter()
            .filter(|e| chord(e.centre, centre) <= e.radius + around + reach)
            .cloned()
            .collect();
        // A lake is water as the rivers are, while its texel is at least [`CUTOFF`] of the Voxel
        // wide: beyond that it is no more than the flat floor its basin has in the Relief.
        let lakes: Vec<([f64; 3], f64)> = scanned
            .lakes
            .iter()
            .filter(|&&(c, _)| chord(c, centre) <= around + reach + LAKE_REACH * texel_chord)
            .copied()
            .collect();
        if edges.is_empty() && lakes.is_empty() {
            return None;
        }
        Some(Near {
            edges,
            lakes,
            boxes,
            size,
            centre,
            around,
            texel_chord,
            planet,
            warp: None,
        })
    }

    /// The range the ground can be in over the points in the hull of `corners` (a brick's
    /// corners, any radius), given the ranges of the map's elevation and of the detail there (in
    /// Voxels), and the highest the water can be. The detail is damped by the most fade of any
    /// channel, which is an interval too, so the ground before the cuts is the elevation and the
    /// detail's range times the range of what is left of it. For each edge the hull's distance from it and its place along it are intervals
    /// (the distance is 1-Lipschitz, the place is a projection on the chord), and the edge adds
    /// only what it can do there: the water's surface over the part of the chord the hull is
    /// over, the floor at the lowest and the highest it can be at that distance (the bed in the
    /// channel, rising from the water at the wall's slope beside it), the pull of the cut by the
    /// least fade it has there and its push by the most, the levee's lip as it falls from the
    /// channel at half a metre a metre, and the water only over the channel. A brick far from a
    /// river by a few channels' widths is decided by the ground's own bounds, and one wholly in a
    /// channel by its floor (#292).
    pub fn bounds(
        &self,
        corners: &[[f64; 3]],
        elevation: (f64, f64),
        detail: (f64, f64),
    ) -> Bounds {
        // A warped Near is built on the places the shared warp moves the brick's corners to: the
        // hull of the brick is the box those places are in (with the warp's range over the box),
        // and the channels' distances are bounded over that box.
        let warped = self
            .warp
            .as_ref()
            .and_then(|warp| warp.warped_unit_box(corners, self.size))
            .map(crate::world_map::warp::box_corners);
        let corners: &[[f64; 3]] = warped.as_ref().map_or(corners, |boxed| &boxed[..]);
        self.bounds_moved(corners, elevation, detail)
    }

    /// [`Near::bounds`] for points that the warp has moved already.
    pub fn bounds_moved(
        &self,
        corners: &[[f64; 3]],
        elevation: (f64, f64),
        detail: (f64, f64),
    ) -> Bounds {
        let mut centre = [0.0; 3];
        for &c in corners {
            centre = add(centre, norm(c));
        }
        let centre = norm(centre);
        let metres = self.planet / VPM;
        let rho = corners
            .iter()
            .map(|&c| chord(norm(c), centre))
            .fold(0.0, f64::max);
        let size_m = self.size / VPM;
        let mut water = f64::NEG_INFINITY;
        let mut any_low = f64::INFINITY;
        let mut whole_low = f64::NEG_INFINITY;
        let (mut reached, mut lip) = (false, f64::NEG_INFINITY);
        // What each channel that can reach the hull does: the least and the most fade it has, and
        // the lowest and the highest its floor is. The lowest floor of a channel's core, and the
        // highest the floor of one channel that holds the whole hull in its core.
        let (elev_lo, elev_hi) = (elevation.0 / VPM, elevation.1 / VPM);
        let (detail_lo, detail_hi) = (detail.0 / VPM, detail.1 / VPM);
        let mut reaching: Vec<(f64, f64, f64, f64)> = Vec::new();
        let (mut mask_lo, mut mask_hi) = (0.0_f64, 0.0_f64);
        let (mut core_floor, mut cap) = (f64::INFINITY, f64::INFINITY);
        let mut cap_water = f64::NEG_INFINITY;
        let mut wholly_in_channel = false;
        // The level ranges of the channels that can be in the fall range over some point of the
        // hull: where two are within `LEDGE` of each other, a dry lip can get the wet film.
        let mut fall_levels: Vec<(f64, f64)> = Vec::new();
        // The channels that reach the hull, for the curtain of a junction drop (#370):
        // (least distance from the hull, lowest level, highest level, widest half-width), in
        // metres.
        let mut falling: Vec<(f64, f64, f64, f64)> = Vec::new();
        for e in &self.edges {
            if chord(centre, e.centre) > e.radius + rho + REACH / metres {
                continue;
            }
            let (s_c, t_c) = e.nearest(centre, self.planet);
            let (s_lo, s_hi) = ((s_c - rho * metres).max(0.0), s_c + rho * metres);
            let len = chord(e.pts[0], e.pts[PARTS]).max(1e-12);
            let (t_lo, t_hi) = ((t_c - rho / len).max(0.0), (t_c + rho / len).min(1.0));
            let (hw_a, hw_b) = (
                e.hw[0] + (e.hw[1] - e.hw[0]) * t_lo,
                e.hw[0] + (e.hw[1] - e.hw[0]) * t_hi,
            );
            let (hw_min, hw_max) = (hw_a.min(hw_b), hw_a.max(hw_b));
            let (w_hi, w_lo) = (e.level_at(t_lo) / VPM, e.lowest(t_hi) / VPM);
            if s_lo < 3.0 * hw_max + 10.0 {
                fall_levels.push((w_lo, w_hi));
            }
            // Narrower than this level's cutoff all along the stretch: it fills in.
            if 2.0 * hw_max < size_m * CUTOFF {
                continue;
            }
            let hw_e = hw_max.max(0.5 * size_m).min(THICK_MAX.max(hw_max));
            // The greatest `rise` the shape can see for this edge over the hull: the Relief
            // (elevation and the positive part of the detail, in their ranges) above the water.
            let rise_hi = (elev_hi + detail_hi.max(0.0) - w_lo).max(0.0);
            let levee_rise_hi = (w_hi - (elev_lo + detail_lo.min(0.0))).max(0.0);
            if s_lo >= fade_outer(hw_e, rise_hi).max(fade_outer(hw_e, levee_rise_hi)) {
                continue;
            }
            reached = true;
            falling.push((s_lo, w_lo, w_hi, hw_max));
            cap_water = cap_water.max(w_hi);
            let in_channel = s_lo < hw_e;
            // The floor beside the channel rises from the water at the wall's slope, which is
            // least where the channel is widest, and most where it is narrowest.
            let wall_lo = e.wall((4.0 / hw_max).clamp(0.35, 2.5));
            let wall_hi = e.wall((4.0 / hw_min.max(1e-9)).clamp(0.35, 2.5));
            // In the channel the floor is the bed's parabola below the water: `hd` deep at the
            // centreline and none at the bank, `w - hd * (1 - q * q)` at `q` of the way to it.
            let q_lo = s_lo / hw_e;
            let q_hi = (s_hi / hw_min.max(1e-9)).min(1.0);
            let floor_lo = if in_channel {
                w_lo - depth(hw_max) * (1.0 - q_lo * q_lo)
            } else {
                w_lo + wall_lo * (s_lo - hw_e)
            };
            let floor_hi = if s_hi < hw_min {
                w_hi - depth(hw_min) * (1.0 - q_hi * q_hi)
            } else {
                w_hi + wall_hi * (s_hi - hw_min).max(0.0)
            };
            // The cut takes the ground down by the fade of the channel times how far the floor
            // is below it, so the ground is no lower than the base by the most fade and the
            // lowest floor, and no higher than the base's top by the least fade and the highest
            // floor against the base's bottom (a channel narrower than the cutoff cuts nothing).
            let fade_hi = fade_at(hw_e, rise_hi, s_lo);
            let fade_lo = if 2.0 * hw_min >= size_m * CUTOFF {
                fade_at(hw_min, 0.0, s_hi)
            } else {
                0.0
            };
            mask_lo = mask_lo.max(fade_lo);
            mask_hi = mask_hi.max(fade_hi);
            reaching.push((fade_lo, fade_hi, floor_lo, floor_hi));
            if s_lo < core_end(hw_e, rise_hi) {
                core_floor = core_floor.min(floor_lo);
            }
            // Wholly in the core of a channel, at full strength: whatever the banks and levees
            // do, the ground there is the channel's floor or lower. A higher channel's cap can
            // raise that floor to its own water surface, so the floor is no higher than the
            // highest drawn channel water here.
            if s_hi <= hw_min && hw_min <= 60.0 && 2.0 * hw_min >= size_m * CUTOFF {
                wholly_in_channel = true;
            }
            // A levee is at most its channel's own floor there.
            lip = lip.max(floor_hi.min(w_hi + 0.15 - 0.5 * (s_lo - hw_e).max(0.0)));
            if in_channel {
                water = water.max(w_hi * VPM);
                let low = w_lo.min(w_hi) * VPM;
                any_low = any_low.min(low);
                // A channel that holds the whole hull is over every point of it: in a junction
                // of overlapping channels the water is the higher of them, so the lowest surface
                // over the hull is bounded below by the highest of the channels covering it all.
                if s_hi < hw_e {
                    whole_low = whole_low.max(low);
                }
            }
        }
        if wholly_in_channel {
            cap = cap.min(cap_water);
        }
        for &(c, level) in &self.lakes {
            let d_lo = (chord(centre, c) - rho).max(0.0) * metres;
            let edge_m = LAKE_REACH * self.texel_chord * metres;
            if d_lo < edge_m + REACH {
                reached = true;
                lip = lip.max(level / VPM + 0.15);
            }
            if d_lo < edge_m {
                water = water.max(level);
                any_low = any_low.min(level);
                if (chord(centre, c) + rho) * metres < edge_m {
                    whole_low = whole_low.max(level);
                }
            }
        }
        let mut water_low = if whole_low.is_finite() {
            whole_low
        } else {
            any_low
        };
        if !reached {
            return Bounds {
                reached,
                ice: f64::NEG_INFINITY,
                low: ((elev_lo + detail_lo) * VPM).min(water_low - BED_UNDER),
                high: (elev_hi + detail_hi) * VPM,
                water,
                water_low,
            };
        }
        // The detail left after the damping is the detail times between 1 less the most fade and
        // 1 less the least.
        let (left_lo, left_hi) = (1.0 - mask_hi, 1.0 - mask_lo);
        let damped = [
            detail_lo * left_lo,
            detail_lo * left_hi,
            detail_hi * left_lo,
            detail_hi * left_hi,
        ];
        let base_lo = elev_lo + damped.iter().copied().fold(f64::INFINITY, f64::min);
        let base_hi = elev_hi + damped.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let (mut carved, mut pull) = (base_hi, 0.0_f64);
        for &(fade_lo, fade_hi, floor_lo, floor_hi) in &reaching {
            pull = pull.min(fade_hi * (floor_lo - base_hi).min(0.0));
            carved = carved.min(base_hi + fade_lo * (floor_hi - base_lo).min(0.0));
        }
        let high = carved.max(lip).min(cap);
        // At a junction step of two channels within `LEDGE` of each other, `shape` wets a dry lip
        // with a film 0.12 m over the ground (on a tall fall's chute `CURTAIN` Voxels), which is
        // above every channel's own level: the water bound covers it wherever such a pair of
        // channels can be in fall range over the hull.
        let film = fall_levels.iter().enumerate().any(|(i, &(lo, hi))| {
            fall_levels[i + 1..].iter().any(|&(other_lo, other_hi)| {
                (hi > other_lo || other_hi > lo) && lo <= other_hi + LEDGE && other_lo <= hi + LEDGE
            })
        });
        if water.is_finite() && film {
            water = water.max(lip * VPM + CURTAIN);
        }
        // The curtain of a junction drop: where a higher channel's cap holds up a lower
        // channel's ground over the hull, and the point is within the higher river's width at
        // the lip, the water rises to the lower of the higher water and the ground plus
        // `CURTAIN` Voxels. The bound takes the higher channel's surface as the most it can be
        // and the lower channel's bed as the least, so it holds every Voxel of the curtain
        // whatever the elevation there.
        let mut curtain_high = f64::NEG_INFINITY;
        let mut curtain_low = f64::INFINITY;
        for (i, &(s_q, _, w_hi, hw_q)) in falling.iter().enumerate() {
            for (j, &(s_r, w_lo_r, _, hw_r)) in falling.iter().enumerate() {
                if i == j || w_hi <= w_lo_r + LEDGE {
                    continue;
                }
                // The face lies within the lower channel's core and the higher channel's cap
                // ease: at most its thickened half-width and `0.4` of its height over the lower
                // channel's bed (or 2 m), and as wide as the higher river's true half-width
                // around the lower channel.
                let bed_r = w_lo_r - depth(hw_r);
                let reach_q = hw_q.max(0.5 * size_m) + (0.4 * (w_hi - bed_r)).max(2.0);
                if s_q <= reach_q && s_r <= hw_q {
                    curtain_high = curtain_high.max(w_hi);
                    // The face's water is above the lower river's level wherever the curtain
                    // runs (`shape`), so the lowest it can be is the least lower level here.
                    curtain_low = curtain_low.min(w_lo_r);
                }
            }
        }
        if curtain_high.is_finite() {
            let top = (curtain_high * VPM).min(high * VPM + CURTAIN);
            water = water.max(top);
            water_low = water_low.min(curtain_low * VPM);
        }
        Bounds {
            reached,
            ice: f64::NEG_INFINITY,
            low: ((base_lo + pull).min(core_floor) * VPM).min(water_low - BED_UNDER),
            high: high * VPM,
            water,
            water_low,
        }
    }

    /// The rivers and lakes that can reach any point over the texel that `point` is over, for
    /// Voxels `size` apart: [`Near::build`] for the texel's four corners (and the shared warp's
    /// range over them), so that what it holds does not depend on which of the texel's points was
    /// asked first, and every point of the texel is [covered](Near::covers).
    pub fn for_texel(map: &WorldMap, point: [f64; 3], size: f64) -> Option<Near> {
        let n = map.size() as i32;
        let (f, x, y) = map.position_of(point);
        let (i, j) = ((x as i32).clamp(0, n - 1), (y as i32).clamp(0, n - 1));
        // The corners of texel `(i, j)`: texel centres are at the whole numbers of `node_of`.
        let (lo_i, hi_i, lo_j, hi_j) = (
            f64::from(i) - 0.5,
            f64::from(i) + 0.5,
            f64::from(j) - 0.5,
            f64::from(j) + 0.5,
        );
        let corners = [
            map.node_of(f, lo_i, lo_j),
            map.node_of(f, hi_i, lo_j),
            map.node_of(f, lo_i, hi_j),
            map.node_of(f, hi_i, hi_j),
        ];
        Near::build(map, &corners, size)
    }

    /// [`Near::for_texel`], shared: this thread keeps the last few texels' sets, so that points
    /// of one texel asked for from different caches (a Voxel's own, one after the other) make it
    /// once. A texel's set depends only on the map, the texel and `size`, so this is the same as
    /// making it each time (#417: the shared warp's range over a texel is dear).
    pub fn for_texel_shared(map: &WorldMap, point: [f64; 3], size: f64) -> Option<Rc<Near>> {
        const KEPT: usize = 24;
        type Entry = ((u64, usize, i32, i32, u64), Option<Rc<Near>>);
        thread_local! {
            static MEMO: std::cell::RefCell<(Vec<Entry>, usize)> =
                const { std::cell::RefCell::new((Vec::new(), 0)) };
        }
        let n = map.size() as i32;
        let (f, x, y) = map.position_of(point);
        let (i, j) = ((x as i32).clamp(0, n - 1), (y as i32).clamp(0, n - 1));
        let key = (map.uid(), f, i, j, size.to_bits());
        if let Some(hit) = MEMO.with(|m| {
            m.borrow()
                .0
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, near)| near.clone())
        }) {
            return hit;
        }
        let made = Near::for_texel(map, point, size).map(Rc::new);
        MEMO.with(|m| {
            let mut m = m.borrow_mut();
            if m.0.len() < KEPT {
                m.0.push((key, made.clone()));
            } else {
                let at = m.1 % KEPT;
                m.0[at] = (key, made.clone());
                m.1 += 1;
            }
        });
        made
    }

    /// Whether this holds every channel and lake that can reach the point that `direction` is
    /// over, at Voxels `size` apart: the point is within the hull's `around` of its middle, so the
    /// channels within [`REACH`] of it are within `REACH` plus `around` of the middle, which are
    /// the ones the build kept. The distance gets a part in a million for the rounding of the
    /// build's own, and a channel at that edge of its reach has no weight.
    pub fn covers(
        &self,
        map: &WorldMap,
        direction: [f64; 3],
        size: f64,
        cache: &mut WarpCache,
    ) -> bool {
        if size != self.size {
            return false;
        }
        let dir = self.dir(direction, size, cache);
        let (f, x, y) = map.position_of(dir);
        let (i, j) = (x as i32, y as i32);
        self.boxes.iter().any(|&(face, i0, i1, j0, j1)| {
            face == f && (i0..=i1).contains(&i) && (j0..=j1).contains(&j)
        }) && chord(dir, self.centre) <= self.around * (1.0 + 1e-6)
    }

    /// The direction a query at `point` reads the map at: the shared warp's place for this Near's
    /// build, or the point's own direction for a test build on the map's coordinates.
    fn dir(&self, point: [f64; 3], size: f64, cache: &mut WarpCache) -> [f64; 3] {
        match self.warp {
            Some(ref warp) => cache.warped_direction(warp, point, size),
            None => norm(point),
        }
    }

    /// What the rivers and lakes do at `point`, `radius` from the centre, where the map's
    /// elevation is `elevation` Voxels above sea level and the detail `detail` Voxels, for Voxels
    /// `size` apart.
    #[cfg(test)]
    pub fn shape(&self, point: [f64; 3], elevation: f64, detail: f64, size: f64) -> Shaped {
        let mut cache = WarpCache::default();
        self.shape_cached(point, elevation, detail, size, &mut cache)
    }

    /// [`Near::shape`] with the per-brick warp cache the Planet's detail also uses.
    pub(crate) fn shape_cached(
        &self,
        point: [f64; 3],
        elevation: f64,
        detail: f64,
        size: f64,
        cache: &mut WarpCache,
    ) -> Shaped {
        let dir = self.dir(point, size, cache);
        let reach = REACH * VPM / self.planet;
        let size_m = size / VPM;
        let (elev_m, detail_m) = (elevation / VPM, detail / VPM);
        let mut mask: f64 = 0.0;
        // The lowest and highest surfaces of channels near the point (within 3 hw + 10 m, the
        // fall rule): by a fall the cap may leave a dry ledge; away from a fall it must not raise
        // a channel's own bed above its water (#389).
        let (mut fall_low, mut fall_high) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut fall_slope = 0.0_f64;
        let mut fall_range = f64::INFINITY;
        // Where channels overlap (a junction) the water is at the highest of their surfaces: the
        // upper channel floods the short stretch a lower one shares with it, and the surface then
        // steps down to the lower channel's own level at the upper channel's bank, a fall (#334).
        let mut water = f64::NEG_INFINITY;
        let mut bank = false;
        // What each channel does, found first and applied together, in this order: the detail is
        // damped by the most, the levees lift the ground, and then every channel's floor is cut
        // through whatever stands there, so that one's levee never fills another's channel.
        let mut stack = [Reach::NONE; 12];
        let mut spill: Vec<Reach> = Vec::new();
        let mut count = 0;
        for (index, e) in self.edges.iter().enumerate() {
            if chord(dir, e.centre) > e.radius + reach {
                continue;
            }
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            let grad = e.slope_at(t, self.planet);
            if s < 3.0 * hw + 10.0 {
                let w = e.level_near(dir, t, self.planet) / VPM;
                fall_range = fall_range.min(3.0 * hw + 10.0 - s);
                fall_low = fall_low.min(w);
                fall_high = fall_high.max(w);
                fall_slope = fall_slope.max(e.slope_at(t, self.planet));
            }
            // Narrower than the cutoff of this level: it fills in.
            if 2.0 * hw < size_m * CUTOFF {
                continue;
            }
            let w = e.level_near(dir, t, self.planet) / VPM;
            // A tall fall is cut deeper, a narrow rock channel: on its steepest steps the water
            // of the next Voxel column then still reaches this one's ground (#370).
            let hd = depth(hw) + if e.straight { CHUTE_DEEPER } else { 0.0 };
            // A gorge: the Relief here above the bed, more than the width. It is carved at least a
            // Voxel wide (a half-width of half a Voxel), more as it is deeper.
            let cut = elev_m - (w - hd);
            let rise = (elev_m.max(elev_m + detail_m) - w).max(0.0);
            let levee_rise = (w - elev_m.min(elev_m + detail_m)).max(0.0);
            let gorge = smoothstep(0.5, 1.0, cut / (2.0 * hw));
            let hw_e = (hw + (0.5 * size_m - hw).max(0.0) * gorge).min(THICK_MAX.max(hw));
            let outer = fade_outer(hw_e, rise).max(fade_outer(hw_e, levee_rise));
            if s >= outer {
                continue;
            }
            let fade = fade_at(hw_e, rise, s);
            let lift_fade = fade_at(hw_e, levee_rise, s);
            mask = mask.max(fade);
            // The narrow rivers have steep banks: a gorge's walls.
            let wall = e.wall((8.0 / (2.0 * hw)).clamp(0.35, 2.5));
            let floor = if s < hw_e {
                let q = s / hw_e;
                water = water.max(w);
                w - hd * (1.0 - q * q)
            } else {
                w + wall * (s - hw_e)
            };
            if s < hw_e * 1.6 + 1.5 {
                bank = true;
            }
            // A levee holds the water where the Relief dips below it beside the channel: the bank
            // rises to 15 cm above the water and falls away from there at a slope of a half. It
            // is a ramp, so that the ground has no wall where it starts or ends, and it fades out
            // for a river at sea level. The fade ends at 0.5 m and not 1.5 m: at 1.5 m mouth
            // junctions left 0.53-0.54 m water walls (3 227 131 probe 12, #389).
            let high = w + 0.15 - 3.0 * (1.0 - smoothstep(0.3, 0.5, w));
            let reach = Reach {
                fade,
                lift_fade,
                floor,
                levee: floor.min(high - 0.5 * (s - hw_e).max(0.0)),
                rise,
                grad,
                s,
                half: hw_e,
                raw_half: hw,
                water: w,
                edge: index,
            };
            if count < stack.len() {
                stack[count] = reach;
                count += 1;
            } else {
                spill.push(reach);
            }
        }
        // A lake: the water of the nearest lake texel within reach, over the Relief.
        let mut nearest: Option<(f64, f64)> = None;
        let lake_reach = LAKE_REACH * self.texel_chord;
        for &(c, level) in &self.lakes {
            let d = chord(dir, c);
            if nearest.is_none_or(|(best, _)| d < best) {
                nearest = Some((d, level));
            }
        }
        let metres = self.planet / VPM;
        let lake = nearest.and_then(|(d, level)| {
            let (d_m, edge_m) = (d * metres, lake_reach * metres);
            let fade = 1.0 - smoothstep(edge_m, edge_m + REACH, d_m);
            // A rim at the water's reach, 15 cm over its level, that the ground rises to where it
            // is lower: the water ends against a bank, never a wall. It falls away from there, a
            // slope of a half outside and of one inside, over the Relief's own.
            let slope = if d_m < edge_m { 1.0 } else { 0.5 };
            (fade > 0.0).then_some((
                d < lake_reach,
                level / VPM,
                fade,
                level / VPM + 0.15 - slope * (d_m - edge_m).abs(),
            ))
        });
        let fall_span = fall_high - fall_low;
        let fall_strength = if fall_span > LEDGE {
            let span = smoothstep(LEDGE, LEDGE + 0.05, fall_span);
            let slope = smoothstep(STEEP, STEEP + 0.005, fall_slope);
            let meet = self.meet_fall_strength(dir, 0.0);
            // Ease to zero at the edge of the fall range over half the fall's height, so the
            // cap never steps at the range; the ground's steepest slope stays under 5 (#389).
            let range = smoothstep(0.0, 0.5 * fall_span, fall_range);
            span * slope.max(meet) * range
        } else {
            0.0
        };
        // The banks are cut through the damped Relief, the levees lift it where it dips below
        // the water, and then every channel's own floor is cut through whatever stands over it:
        // a levee holds its water against the cuts of the banks of others, and never fills the
        // channel of another, whose floor falls away over a skirt of its bank, so the ground has
        // no step where one starts.
        let base = elev_m + detail_m * (1.0 - mask);
        let all = || stack[..count].iter().chain(spill.iter());
        // Whether `a`'s edge ends where `b`'s starts: one river, `b` downstream of `a`.
        let flows = |a: &Reach, b: &Reach| {
            chord(self.edges[a.edge].pts[PARTS], self.edges[b.edge].pts[0]) < 1e-9
        };
        let mut cut = 0.0_f64;
        for r in all() {
            cut = cut.min(r.fade * (r.floor - base).min(0.0));
        }
        let cut_ground = base + cut;
        let mut lift = 0.0_f64;
        for r in all() {
            lift = lift.max(r.lift_fade * (r.levee - cut_ground).max(0.0));
        }
        if let Some((_, _, fade, rim)) = lake {
            lift = lift.max(fade * (rim - cut_ground).max(0.0));
        }
        let lifted = cut_ground + lift;
        let mut ground = lifted;
        // The highest upper surface of a junction drop whose cap keeps this point's ground from
        // being cut down: the face of a fall, where the curtain runs (#370).
        let (mut curtain_high, mut curtain_r) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for r in all() {
            // A channel's floor or skirt must not lower the ground below another channel's water
            // surface within that channel's half-width (#389), nor under a lake's rim. Outside the
            // half the cap eases out over the bank at a slope of at most 5, so the upper channel's
            // water sits on its own bank and steps down to the lower channel's level. Away from a
            // fall, channels within the junction-wall limit (`q.water - r.water <= 0.5 m`) are not
            // capped. Inside a channel's own half-width the cap is eased in across only the inner
            // 36% of the half-width so its bed keeps its depth (no sill); where another channel is
            // more than the limit higher, the cap is held across that channel's true half-width
            // and eased out over 30% of the drop beyond it, so the dry ledge never steps down as
            // a cliff, but no farther than that channel's fall range (`ledge_near`'s
            // `3 hw + 10 m`): past it there is no fall to leave a ledge, and after a big drop
            // the longer ramp dammed the bed of the channel below. The cap is full wherever the gap between the channels exceeds the
            // junction-wall limit, so the water step at the upper channel's bank is always
            // backed by the cap; below the limit it eases in over a spatial band of at least
            // `0.35 * diff` (1 m), so that the ground has no cliff as the gap crosses the limit
            // (#417). The gap changes at most at `r.grad + q.grad` along any direction, so a
            // smoothstep over a gap band of that rate times the spatial width gives the same
            // width in space, and the ground's steepest slope stays at most 1.5 / 0.35 = 4.3
            // (under the cliff tests' 5) and a quarter-metre step at most 0.35 m. At a fall the
            // cap may stand above the lower water (a dry ledge, #370).
            let mut floor = r.floor;
            let mut cap_high = f64::NEG_INFINITY;
            for q in all() {
                if std::ptr::eq(r, q) || q.water <= r.floor {
                    continue;
                }
                // A tall fall's chute and the reaches before and after it hold each other's beds
                // up to the other's bed, not to its water: up to the water left a film too thin
                // to cover the face, and not held at all the lower reach's round end dug a pit
                // under the chute, with walls of water at its sides (#370).
                let chute = (self.edges[q.edge].straight || self.edges[r.edge].straight)
                    && (flows(q, r) || flows(r, q));
                let top = if chute { q.floor.min(q.water) } else { q.water };
                if top <= r.floor {
                    continue;
                }
                let gap = q.water - r.water;
                let diff = top - r.floor;
                let width = (0.35 * diff).max(1.0);
                let band = (r.grad + q.grad) * width;
                let gate = if gap >= JUNCTION_WALL {
                    1.0
                } else if band > 0.0 {
                    smoothstep(JUNCTION_WALL - band, JUNCTION_WALL, gap).max(fall_strength)
                } else {
                    fall_strength
                };
                // Only where the upper channel itself reaches the point: a channel farther
                // away than its own fade (another valley across a cliff) does not cap this one.
                let gate = gate * q.fade;
                if gate <= 0.0 {
                    continue;
                }
                let ease = (0.4 * diff).max(2.0);
                let near = if q.s < q.half {
                    1.0
                } else {
                    1.0 - smoothstep(q.half, q.half + ease, q.s)
                };
                if near <= 0.0 {
                    continue;
                }
                // A river's own fall: its ledge drops from the lip at a fixed slope. The eased
                // ledge alone grows as the bed below falls away, and dammed it for tens of
                // metres.
                let rise = if flows(q, r) {
                    (diff - LEDGE_SLOPE * (q.s - q.half).max(0.0)).clamp(0.0, diff * near)
                } else {
                    diff * near
                };
                let eased = smoothstep(0.0, 0.36 * r.half, r.s);
                let end = (q.raw_half + 0.3 * diff).min(3.0 * q.raw_half + 10.0);
                let cover = 1.0 - smoothstep(q.raw_half, end, q.s);
                let lift = |share: f64| r.floor + rise * share.max(fall_strength).max(cover) * gate;
                let mut raised = lift(eased);
                // A tall fall's reach falls evenly, so it does not come down to the height of
                // another channel as they meet, and can stand tens of metres over it: eased in
                // across the half-width alone, its cap made a narrow slot of that channel. So
                // where its own water does not reach (`cover`), the raised floor climbs from
                // the bed no steeper than a ledge falls (#370).
                if self.edges[q.edge].straight && !chute {
                    let hd = depth(r.raw_half)
                        + if self.edges[r.edge].straight {
                            CHUTE_DEEPER
                        } else {
                            0.0
                        };
                    let climb = r.water - hd + LEDGE_SLOPE * r.s;
                    raised = raised.min(climb.max(lift(0.0)));
                }
                if raised > floor {
                    floor = raised;
                    // A junction ledge at or over the fall threshold, as wide as the higher
                    // river at its lip: the curtain's face is the lower channel's ground here,
                    // held up by this higher channel's cap (#370).
                    if gap > LEDGE && r.s <= q.raw_half {
                        cap_high = cap_high.max(q.water);
                    }
                }
            }
            if let Some((_, _, _, rim)) = lake
                && rim > floor
            {
                let ease = (0.4 * (rim - floor)).max(0.5);
                let near = smoothstep(r.half, r.half + ease, r.s);
                floor = floor.max(r.floor + (rim - r.floor) * near);
            }
            // The cut's skirt widens with the material it takes, including another channel's
            // levee lifted here, so cutting through a high levee at a junction stays under the
            // cliff test's slope of 5 (#389).
            let cut_rise = r.rise + lift.max(0.0);
            let core = r.fade * (1.0 - smoothstep(r.half, core_end(r.half, cut_rise), r.s));
            // Where this lower channel would cut the ground and the higher channel's cap has
            // raised its floor, the ground is the fall's face: the curtain runs down it (#370).
            if cap_high.is_finite() && core > 0.0 && r.floor < lifted && cap_high > curtain_high {
                curtain_high = cap_high;
                curtain_r = r.water;
            }
            ground = ground.min(lifted + core * (floor - lifted).min(0.0));
        }
        let mut surface = if water.is_finite() {
            water * VPM
        } else {
            f64::NEG_INFINITY
        };
        if let Some((inside, level, _, _)) = lake
            && inside
        {
            surface = surface.max(level * VPM);
            if ground * VPM < level * VPM + VPM {
                bank = true;
            }
        }
        // The curtain of a fall: a sheet `CURTAIN` Voxels thick over its face, from the ground
        // up to the upper water's surface at most, and as wide as the river at the lip (the cap
        // above only sets `curtain_high` there). It is Material water, filled from its surface
        // to the ground as the channels' water is.
        // The face runs from the upper water down to the lower water. Just under the lower
        // river's level the sheet stands out of it by what is left of its thickness, so the foot
        // has no step and shows no rock beside it.
        let mut beneath_curtain = None;
        if curtain_high.is_finite() && ground + CURTAIN / VPM > curtain_r {
            let top = curtain_high.min(ground + CURTAIN / VPM) * VPM;
            if top > surface {
                beneath_curtain = Some(surface);
                surface = top;
            }
        }
        // At a junction step of 2 m or less a dry lip keeps a thin film of water on its
        // ground, so the river continues instead of breaking into dry strips; a real fall
        // (over 2 m) may still leave its dry ledge (#370, #389).
        // On a tall fall's chute the film is as thick as a curtain, and water thinner than a
        // film is one: the next Voxel column down is several Voxels lower, and a thinner sheet
        // shows the rock between them.
        let chute = fall_span > 0.0 && all().any(|r| self.edges[r.edge].straight && r.s < r.half);
        let thin = if chute { 0.12 * VPM } else { 0.0 };
        if fall_span > 0.0
            && fall_span <= LEDGE
            && water.is_finite()
            && surface <= ground * VPM + thin
        {
            let natural = surface / VPM;
            let drop = if ground - natural > 0.6 { 0.25 } else { 0.03 };
            if surface <= ground * VPM {
                ground -= drop;
            }
            surface = (ground + if chute { CURTAIN / VPM } else { 0.12 }) * VPM;
        }
        // Water only where the ground is under its surface: a dry ledge or fall has none.
        if surface <= ground * VPM {
            surface = f64::NEG_INFINITY;
        } else {
            ground = ground.min((surface - BED_UNDER) / VPM);
        }
        Shaped {
            offset: ground * VPM - elevation,
            water: surface,
            bank,
            kept: 1.0 - mask,
            beneath_curtain,
        }
    }

    /// Whether the water of a river or a lake is within `band` metres of the point in the
    /// direction of `point`: the riparian Plants' band (#205). It holds for the rivers and lakes
    /// this has, which reach `REACH` metres from where they were built for, so `band` is at most
    /// that.
    pub fn within(&self, point: [f64; 3], band: f64) -> bool {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, self.size, &mut cache);
        let metres = self.planet / VPM;
        let reach = band / metres;
        let river = self.edges.iter().any(|e| {
            if chord(dir, e.centre) > e.radius + reach {
                return false;
            }
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            s - hw <= band
        });
        river
            || self
                .lakes
                .iter()
                .any(|&(c, _)| (chord(dir, c) - LAKE_REACH * self.texel_chord) * metres <= band)
    }

    /// Whether a river crosses the Voxel `size` wide whose middle is at `point`, `radius` from
    /// the centre and `height` Voxels above sea level: the tint (#266) that a coarse Voxel takes.
    /// It holds while the river is at least [`CUTOFF`] of the Voxel wide, and its centreline is
    /// within the Voxel (half a Voxel and the river's own half-width), and the Voxel is within
    /// a Voxel or so of the water's surface there, so that a hillside above a gorge is not blue.
    pub fn crosses(&self, point: [f64; 3], height: f64, size: f64) -> bool {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, size, &mut cache);
        let reach = (0.5 * size / VPM + REACH) * VPM / self.planet;
        let size_m = size / VPM;
        self.edges.iter().any(|e| {
            if chord(dir, e.centre) > e.radius + reach {
                return false;
            }
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            let level = e.level_near(dir, t, self.planet);
            2.0 * hw >= size_m * CUTOFF
                && s <= 0.5 * size_m + hw
                && (height - level).abs() <= 1.5 * size + 2.0 * VPM
        })
    }
}

/// What the water near a point is, for the water side table (#366, `docs/water.md`): the data of
/// one brick's entry before it is quantised.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum WaterAt {
    /// A river: the unit vector downstream along the tangent plane (the polyline's tangent at the
    /// nearest point of the nearest channel, whose ends come from `Texel::flow`), the speed in
    /// metres a second, the width in metres, and whether the stretch is a fall.
    River {
        flow: [f64; 3],
        speed: f64,
        width: f64,
        fall: bool,
    },
    /// A lake: its level in Voxels above sea level, and the unit direction of the middle of its
    /// nearest texel.
    Lake { level: f64, centre: [f64; 3] },
}

/// The slowest and the fastest a river runs, in metres a second, and the speed of the smallest
/// river (5 m wide) and of the widest (113 m): about walking pace to a brisk run, never a flood.
/// A steep stretch adds [`SLOPE_SPEED`] metres a second for each metre it falls a metre along.
const SPEED: (f64, f64) = (0.25, brick_store::FLOW_MAX);
const SPEED_SMALL: f64 = 0.5;
const SPEED_WIDE: f64 = 2.0;
const SLOPE_SPEED: f64 = 12.0;
/// The half-width at which a river has the speed of the widest.
const HALF_WIDE: f64 = 56.0;

impl Near {
    /// The water that the Voxels of a brick centred on `point` (any radius) have, whose Voxels are
    /// `size` Voxels wide, if they have river or lake water: the river whose channel the brick
    /// overlaps (the nearest by the gap between its edge and the brick), else the lake whose water
    /// reaches it, else none. The brick is within `7 * size` Voxels of its middle.
    pub(crate) fn water_at(&self, point: [f64; 3], size: f64) -> Option<WaterAt> {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, size, &mut cache);
        let reach = REACH * VPM / self.planet;
        let size_m = size / VPM;
        // Half a brick's diagonal, and the half Voxel that a coarse gorge is thickened by.
        let around_m = 7.0 * size_m + 0.5 * size_m;
        let mut best: Option<(f64, &Edge, f64, f64, f64)> = None;
        for e in &self.edges {
            if chord(dir, e.centre) > e.radius + reach {
                continue;
            }
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if 2.0 * hw < size_m * CUTOFF {
                continue;
            }
            let gap = s - hw;
            if best.is_none_or(|(g, ..)| gap < g) {
                best = Some((gap, e, s, t, hw));
            }
        }
        if let Some((gap, e, _, t, hw)) = best
            && gap <= around_m
        {
            let flow = e.tangent_at(dir);
            // How fast the surface falls along the edge.
            let slope = e.slope_at(t, self.planet);
            let base = SPEED_SMALL + (SPEED_WIDE - SPEED_SMALL) * (hw / HALF_WIDE).min(1.0);
            let speed = (base + SLOPE_SPEED * slope).clamp(SPEED.0, SPEED.1);
            let fall = slope > STEEP || self.ledge_near(dir, around_m);
            return Some(WaterAt::River {
                flow,
                speed,
                width: 2.0 * hw,
                fall,
            });
        }
        // The lake whose texel's water reaches the brick.
        let lake_reach = LAKE_REACH * self.texel_chord + around_m * VPM / self.planet;
        let mut nearest: Option<(f64, f64, [f64; 3])> = None;
        for &(c, level) in &self.lakes {
            let d = chord(dir, c);
            if nearest.is_none_or(|(best, ..)| d < best) {
                nearest = Some((d, level, c));
            }
        }
        nearest
            .filter(|&(d, ..)| d < lake_reach)
            .map(|(_, level, centre)| WaterAt::Lake { level, centre })
    }
}

impl Edge {
    /// The water's surface in Voxels above sea level a share `t` of the way along the chord: it
    /// falls fast from the upstream node and flattens as it nears the downstream one, so that the
    /// edges that meet at a node, which run side by side for the last of their length, are at
    /// nearly one height there, however far each fell (a tributary joins at grade).
    /// On a tall fall (see [`FallRoutes`]) it falls evenly instead, one chute from node to node.
    fn level_at(&self, t: f64) -> f64 {
        let u = 1.0 - t;
        let share = if self.straight { u } else { u * u };
        self.level[1] + (self.level[0] - self.level[1]) * share
    }

    /// The surface in Voxels at the point `dir`, a share `t` of the way along: [`Edge::level_at`],
    /// falling on past the end where a straight stretch starts there ([`Edge::past`]), for as far
    /// as the river is wide there. Past the node is measured along the next reach's chord
    /// ([`Edge::past_along`]), as that reach measures its own level: the two agree however the
    /// river bends at the node, so neither stands over the other as a shelf or a wall of water.
    fn level_near(&self, dir: [f64; 3], t: f64, planet: f64) -> f64 {
        let level = self.level_at(t);
        if self.past == 0.0 || t <= 0.5 {
            return level;
        }
        let beyond = (dot(sub(dir, self.pts[PARTS]), self.past_along) * planet)
            .clamp(0.0, 2.0 * self.hw[1] * VPM);
        // Past the node along that chord the level is the next reach's: what is left of this
        // one's own fall, where the point is short of the node on its own chord, is given up.
        let own = (level - self.level[1]) * smoothstep(0.0, CHUTE_JOIN * VPM, beyond);
        level - (self.past * beyond + own) * smoothstep(0.5, 0.75, t)
    }

    /// The least the surface is from `t` down the edge to the end and past it.
    fn lowest(&self, t: f64) -> f64 {
        let level = self.level_at(t);
        if self.past == 0.0 || t <= 0.5 {
            level
        } else {
            self.level[1] - self.past * 2.0 * self.hw[1] * VPM
        }
    }

    /// How fast the surface falls a share `t` of the way along the chord, in metres a metre, on a
    /// Planet `planet` Voxels in radius: the derivative of [`Edge::level_at`].
    fn slope_at(&self, t: f64, planet: f64) -> f64 {
        let length = chord(self.pts[0], self.pts[PARTS]) * planet;
        let u = 1.0 - t;
        let share = if self.straight { 1.0 } else { 2.0 * u };
        (self.level[0] - self.level[1]).max(0.0) * share / length.max(1.0)
    }

    /// The slope of the channel's walls where it is `base`: at least [`CHUTE_WALL`] on a
    /// straight stretch.
    fn wall(&self, base: f64) -> f64 {
        if self.straight {
            base.max(CHUTE_WALL)
        } else {
            base
        }
    }

    /// The half-widths in metres and the water's levels in Voxels above sea level at the two ends
    /// of the river from the texel `(f, i, j)` to the texel `(rf, ri, rj)`, and whether it ends in
    /// the sea; `None` from a lake to a lake, as rivers run through lakes as water, not channels.
    fn ends(
        map: &WorldMap,
        (f, i, j): (usize, u32, u32),
        (rf, ri, rj): (usize, u32, u32),
    ) -> Option<([f64; 2], [f64; 2], bool)> {
        let a = map.texel(f, i, j);
        let b = map.texel(rf, ri, rj);
        if b.lake != NO_LAKE && a.lake != NO_LAKE {
            return None;
        }
        // A river's texel that drains less than the threshold (its upstream's dominant receiver
        // is not its own: the flow split) has the width of the smallest river.
        let least = threshold_for(map.radius(), map.size());
        let width_of = |d: u8| width_for(map.radius(), map.size(), d);
        let hw_a = width_of(a.drainage.max(least)) / 2.0;
        let (hw_b, ocean) = if b.is_ocean() {
            (hw_a * FLARE, true)
        } else if b.lake != NO_LAKE {
            (hw_a, false)
        } else {
            (
                (width_of(b.drainage.max(least)) / 2.0).max(hw_a * 0.9),
                false,
            )
        };
        // The water's surface: its texel's elevation less a drop (not the Relief at the node, which
        // rides up the valley's side where the node is moved across it: the channel is cut
        // deeper there, a gorge, and the water stays level with the texel's own floor); at the sea
        // 0, at a lake its level. It never rises downstream, so the texels' elevations, which
        // fall along the receivers, give a surface that falls downhill.
        let level_a = if a.lake != NO_LAKE {
            // A river that leaves a lake starts at the lake's own level.
            map.lake_level(a.lake)
        } else {
            map.elevation_of(&a) - drop(hw_a) * VPM
        };
        let level_b = if ocean {
            0.0
        } else if b.lake != NO_LAKE {
            map.lake_level(b.lake)
        } else {
            map.elevation_of(&b) - drop(hw_b) * VPM
        }
        .min(level_a);
        Some(([hw_a, hw_b], [level_a, level_b], ocean))
    }

    /// The edge from the texel `(f, i, j)` to its receiver, or to the lower river it joins on a
    /// fall ([`FallRoutes`]), if it is wide enough for a level whose cutoff is `cutoff` metres and
    /// can reach within `reach` (a chord) of `centre`.
    fn make(
        map: &WorldMap,
        (f, i, j): (usize, u32, u32),
        cutoff: f64,
        centre: [f64; 3],
        reach: f64,
    ) -> Option<Edge> {
        let a = map.texel(f, i, j);
        let (rf, ri, rj) = map.falls().receiver(map, (f, i, j))?;
        let b = map.texel(rf, ri, rj);
        let ([hw_a, hw_b], [level_a, level_b], ocean) = Edge::ends(map, (f, i, j), (rf, ri, rj))?;
        if 2.0 * hw_a.max(hw_b) < cutoff {
            return None;
        }
        let seed = map.seed();
        let node = |face: usize, i: u32, j: u32| {
            let (jx, jy) = jitter_of(seed, face, i, j, 0);
            map.node_of(face, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER)
        };
        let (pa, pb) = (node(f, i, j), node(rf, ri, rj));
        // Can it reach the brick at all? The spline bulges off the chord by up to a third of its
        // length and the meander moves it up to 80 m more: a generous cap, to skip most edges
        // before they are made; the edge's own cap is made from its points.
        let planet = f64::from(map.radius());
        let radius = chord(pa, pb) * 0.85 + 80.0 * VPM / planet;
        let mid = norm(add(pa, pb));
        if chord(mid, centre) > radius + reach {
            return None;
        }
        let metres = planet / VPM;
        let straight = map.falls().tall(map, (f, i, j));
        // How fast a tall fall after this one falls where it starts.
        let (past, past_along) = map
            .falls()
            .receiver(map, (rf, ri, rj))
            .filter(|_| !ocean && map.falls().tall(map, (rf, ri, rj)))
            .and_then(|(nf, ni, nj)| {
                let (_, level, _) = Edge::ends(map, (rf, ri, rj), (nf, ni, nj))?;
                let next = node(nf, ni, nj);
                let far = chord(pb, next) * planet;
                let slope = (level[0] - level[1]).max(0.0) / far.max(1.0);
                Some((slope, norm(sub(next, pb))))
            })
            .unwrap_or((0.0, [0.0; 3]));
        let tangent = |face: usize, i: u32, j: u32, code: u8, toward: [f64; 3]| {
            let (di, dj) = flow_direction(code);
            if di == 0.0 && dj == 0.0 {
                return toward;
            }
            let (fi, fj) = (f64::from(i), f64::from(j));
            let u = norm(sub(
                map.node_of(face, fi + 0.5, fj),
                map.node_of(face, fi - 0.5, fj),
            ));
            let v = norm(sub(
                map.node_of(face, fi, fj + 0.5),
                map.node_of(face, fi, fj - 0.5),
            ));
            let m = norm(add(mul(u, di), mul(v, dj)));
            let m = norm(add(mul(toward, 0.4), mul(m, 0.6)));
            if dot(m, toward) < 0.2 { toward } else { m }
        };
        let chord_dir = norm(sub(pb, pa));
        let len = chord(pa, pb);
        let (ma, mb) = (
            tangent(f, i, j, a.flow, chord_dir),
            tangent(rf, ri, rj, b.flow, chord_dir),
        );
        // The meander's size and shape, from the edge's own hash.
        let (h1, h2) = jitter_of(seed, f, i, j, 1);
        // A fall comes down straighter.
        let straighter = if straight { 0.3 } else { 1.0 };
        let amp = (0.2 * len * metres).min(6.0 * hw_a + 3.0) * straighter / metres;
        let side = norm(cross(mid, chord_dir));
        let mut pts = [[0.0; 3]; PARTS + 1];
        for (k, p) in pts.iter_mut().enumerate() {
            let t = k as f64 / PARTS as f64;
            let (t2, t3) = (t * t, t * t * t);
            let (h00, h10, h01, h11) = (
                2.0 * t3 - 3.0 * t2 + 1.0,
                t3 - 2.0 * t2 + t,
                -2.0 * t3 + 3.0 * t2,
                t3 - t2,
            );
            let spline = add(
                add(mul(pa, h00), mul(ma, h10 * len)),
                add(mul(pb, h01), mul(mb, h11 * len)),
            );
            let bump = 16.0 * t2 * (1.0 - t) * (1.0 - t);
            let skew = bump * (2.0 * t - 1.0) * 2.0;
            let offset = amp * (h1 * bump + 0.6 * h2 * skew);
            *p = norm(add(spline, mul(side, offset)));
        }
        let mut sum = [0.0; 3];
        for p in &pts {
            sum = add(sum, *p);
        }
        let c = norm(sum);
        let r = pts.iter().map(|&p| chord(p, c)).fold(0.0, f64::max);
        if chord(c, centre) > r + reach {
            return None;
        }
        Some(Edge {
            pts,
            hw: [hw_a, hw_b],
            level: [level_a, level_b],
            straight,
            past,
            past_along,
            centre: c,
            radius: r,
        })
    }

    /// The distance in metres from `dir` (a unit direction, on a Planet `planet` Voxels in radius) to
    /// the polyline, and how far along the edge the point is, from 0 to 1. That is the point's
    /// place along the straight chord between the edge's ends, not that of the nearest point of the
    /// polyline: the nearest point jumps from one stretch of the polyline to another across the
    /// inside of a bend, and the water's level, which falls along the edge, would step there.
    fn nearest(&self, dir: [f64; 3], planet: f64) -> (f64, f64) {
        let mut best = f64::INFINITY;
        for seg in self.pts.windows(2) {
            let d = sub(seg[1], seg[0]);
            let u = (dot(sub(dir, seg[0]), d) / dot(d, d)).clamp(0.0, 1.0);
            let e = sub(dir, add(seg[0], mul(d, u)));
            best = best.min(dot(e, e));
        }
        let chord = sub(self.pts[PARTS], self.pts[0]);
        let t = (dot(sub(dir, self.pts[0]), chord) / dot(chord, chord)).clamp(0.0, 1.0);
        (best.sqrt() * planet / VPM, t)
    }

    /// The unit direction of the water's flow at the point of the polyline nearest `dir`, along
    /// the sphere's tangent plane at `dir`: the segment's direction from the upstream end, taken
    /// off its component along `dir`. The first segment of equally near ones wins.
    fn tangent_at(&self, dir: [f64; 3]) -> [f64; 3] {
        let (mut best, mut along) = (f64::INFINITY, sub(self.pts[1], self.pts[0]));
        for seg in self.pts.windows(2) {
            let d = sub(seg[1], seg[0]);
            let u = (dot(sub(dir, seg[0]), d) / dot(d, d)).clamp(0.0, 1.0);
            let e = sub(dir, add(seg[0], mul(d, u)));
            let miss = dot(e, e);
            if miss < best {
                best = miss;
                along = d;
            }
        }
        norm(sub(along, mul(dir, dot(along, dir))))
    }
}

impl Near {
    /// For the tests: whether the point `dir` is where a river becomes wide enough for the level
    /// (2 half-widths within half a percent of the cutoff): there it appears, with its channel,
    /// in one step, as the ticket has it.
    #[cfg(test)]
    pub(crate) fn at_a_cutoff(&self, point: [f64; 3]) -> bool {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, self.size, &mut cache);
        self.edges.iter().any(|e| {
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            let cutoff = self.size / VPM * CUTOFF;
            s < REACH && (2.0 * hw - cutoff).abs() < 0.005 * cutoff
        })
    }

    /// For the tests: whether the point `dir` is by a fall ([`Near::ledge_near`], with no margin).
    #[cfg(test)]
    pub(crate) fn by_a_fall(&self, point: [f64; 3]) -> bool {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, self.size, &mut cache);
        self.ledge_near(dir, 0.0)
    }

    /// Whether the point `dir` (a unit direction) is by a fall, where channels of different
    /// heights meet at a node (the water of one ends [`LEDGE`] metres or more over the other's,
    /// the texels' own elevations being what they are), or where two channels within the fall
    /// range differ by more than the junction-wall limit while the point is in a channel's
    /// half-width: the cap there lets the higher water go dry. `margin` metres widen what is by
    /// one, for a box of that half-width about the point.
    pub(crate) fn ledge_near(&self, dir: [f64; 3], margin: f64) -> bool {
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        let mut steep = false;
        for e in &self.edges {
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if s < 3.0 * hw + 10.0 + margin {
                let w = e.level_near(dir, t, self.planet) / VPM;
                low = low.min(w);
                high = high.max(w);
                steep |= e.slope_at(t, self.planet) > STEEP;
            }
        }
        (high - low > LEDGE && (steep || self.edges_meet_in_fall(dir, margin)))
            || self.edges_overlap_in_fall(dir, margin)
    }

    /// Where two channels within the fall range differ by more than the junction-wall limit
    /// while the point is inside one of their half-widths, the cap may have let the junction go
    /// dry; it is treated as a fall (#389).
    fn edges_overlap_in_fall(&self, dir: [f64; 3], margin: f64) -> bool {
        let mut near = Vec::new();
        for e in &self.edges {
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if s < 3.0 * hw + 10.0 + margin {
                near.push((e.level_near(dir, t, self.planet) / VPM, s, hw));
            }
        }
        for i in 0..near.len() {
            for j in i + 1..near.len() {
                if (near[i].0 - near[j].0).abs() > JUNCTION_WALL
                    && (near[i].1 < near[i].2 || near[j].1 < near[j].2)
                {
                    return true;
                }
            }
        }
        false
    }

    fn edges_meet_in_fall(&self, dir: [f64; 3], margin: f64) -> bool {
        self.meet_fall_strength(dir, margin) > 0.0
    }

    /// Continuous strength (0 to 1) of a junction fall where two channels share a node whose
    /// levels differ by more than `LEDGE`, decaying to 0 at the edge of their fall range.
    fn meet_fall_strength(&self, dir: [f64; 3], margin: f64) -> f64 {
        let near = |e: &Edge| -> Option<(f64, f64)> {
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            let range = 3.0 * hw + 10.0 + margin - s;
            (range > 0.0).then_some((range, e.level_near(dir, t, self.planet) / VPM))
        };
        let mut best = 0.0_f64;
        for (i, a) in self.edges.iter().enumerate() {
            let Some((ra, wa)) = near(a) else { continue };
            for b in self.edges.iter().skip(i + 1) {
                let Some((rb, wb)) = near(b) else { continue };
                let shared = [(a.pts[0]), (a.pts[PARTS])].into_iter().any(|pa| {
                    [b.pts[0], b.pts[PARTS]]
                        .into_iter()
                        .any(|pb| chord(pa, pb) < 1e-9)
                });
                if shared && (wa - wb).abs() > LEDGE {
                    best = best.max(smoothstep(0.0, 0.5, ra.min(rb)));
                }
            }
        }
        best
    }

    /// For the tests: whether a lake is near.
    #[cfg(test)]
    pub(crate) fn has_lakes(&self) -> bool {
        !self.lakes.is_empty()
    }
    /// For the tests: whether the point `dir` is within a lake's reach, where the lake's water
    /// and its bank may reach the ground.
    #[cfg(test)]
    pub(crate) fn at_a_lake(&self, point: [f64; 3]) -> bool {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, self.size, &mut cache);
        let reach = LAKE_REACH * self.texel_chord;
        self.lakes.iter().any(|&(c, _)| chord(dir, c) < reach)
    }
    /// For the tests: whether the point `dir` is near two channels, where their banks about it
    /// meet (`3 * hw + 10 m` of each), over the half a metre a junction is held to (#334).
    #[cfg(test)]
    pub(crate) fn near_two_channels(&self, point: [f64; 3]) -> bool {
        let mut cache = WarpCache::default();
        let dir = self.dir(point, self.size, &mut cache);
        let near = self
            .edges
            .iter()
            .filter(|e| {
                let (s, t) = e.nearest(dir, self.planet);
                let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
                s < 3.0 * hw + 10.0
            })
            .count();
        near > 1
    }

    /// For the tests: points on each edge including its two ends (the junctions), as unit
    /// directions with the unit direction across it, to walk profiles from bank to bank.
    #[cfg(test)]
    pub(crate) fn probes(&self) -> Vec<([f64; 3], [f64; 3])> {
        let mut out = Vec::new();
        for e in &self.edges {
            for k in [0, 1, PARTS / 2, PARTS - 1, PARTS] {
                let p = e.pts[k];
                let tangent = norm(sub(e.pts[(k + 1).min(PARTS)], e.pts[k.saturating_sub(1)]));
                if let Some(ref warp) = self.warp {
                    let place = warp.inverse_direction(p, self.size);
                    let along = norm(add(p, mul(tangent, 1e-4)));
                    let at = warp.inverse_direction(along, self.size);
                    let pushed = sub(at, place);
                    let tangent = norm(sub(pushed, mul(place, dot(pushed, place))));
                    out.push((place, norm(cross(place, tangent))));
                } else {
                    out.push((p, norm(cross(p, tangent))));
                }
            }
        }
        out
    }

    /// For the tests: the middle of each edge (a unit direction), its width in metres there and
    /// the water's level in Voxels above sea level.
    #[cfg(test)]
    fn middles(&self) -> Vec<([f64; 3], f64, f64)> {
        self.edges
            .iter()
            .map(|e| {
                let p = e.pts[PARTS / 2];
                let t = e.nearest(p, self.planet).1;
                (p, e.hw[0] + (e.hw[1] - e.hw[0]) * t, e.level_at(t))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::OnceLock;

    use super::*;
    use crate::world_map::{TEST_MAP_SIZE, TEST_RADIUS};

    fn map() -> &'static WorldMap {
        static MAP: OnceLock<WorldMap> = OnceLock::new();
        MAP.get_or_init(|| WorldMap::with_radius(0xB4A7_A9AC, TEST_MAP_SIZE, TEST_RADIUS))
    }

    /// Texels that start a river edge, in the map's order.
    fn area() -> f64 {
        mean_texel_area_km2(map().radius(), map().size())
    }

    fn width_at(d: u8) -> f64 {
        width(d, area())
    }

    fn river_texels(least: u8) -> Vec<(usize, u32, u32)> {
        let map = map();
        let mut out = Vec::new();
        for f in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(f, i, j);
                    if t.drainage >= least && t.lake == NO_LAKE && t.receiver != NO_RECEIVER {
                        out.push((f, i, j));
                    }
                }
            }
        }
        out
    }

    /// The elevation, and the shape of the ground with no detail, at the unit direction `dir`.
    fn shaped(near: &Near, dir: [f64; 3], size: f64) -> (f64, Shaped) {
        let elevation = map().fields_at_map(dir).elevation;
        (elevation, near.shape(dir, elevation, 0.0, size))
    }

    fn near_at(dir: [f64; 3], size: f64) -> Option<Near> {
        Near::build_map(map(), &[dir], size)
    }

    #[test]
    fn each_catchment_has_the_same_width_in_metres_at_every_radius_and_map_size() {
        // At the test map's old 245 m texels the widths are main's: about 5 m where a river starts,
        // 100 to 120 m at the top of the drainage code.
        let least = threshold_code(area());
        assert_eq!(least, 112);
        assert!((4.5..6.0).contains(&width_at(least)), "{}", width_at(least));
        assert!((100.0..120.0).contains(&width_at(255)), "{}", width_at(255));
        // 16 steps of the code is a doubling of the area: a factor of the root of 2.
        assert!((width_at(176) / width_at(160) - 2f64.sqrt()).abs() < 1e-9);
        assert!(depth(width_at(255) / 2.0) <= 12.0 && depth(1.0) < 1.0);
        // A catchment of 6.5449847 km² has the same width (about 5.09 m) at 50, 100 and 200 km,
        // and on the finer 4096-texel map of #417.
        let km2 = THRESHOLD_KM2;
        let physical = WIDTH_PER_SQRT_KM2 * km2.sqrt();
        for (radius, size) in [(50, 2048), (100, 2048), (200, 2048), (100, 4096)] {
            let rv = crate::world_map::scaling::radius_voxels(radius);
            let a = mean_texel_area_km2(rv, size);
            let code = threshold_code(a);
            assert!(
                (width(code, a) - physical).abs() < 0.25,
                "{radius} km, {size}: {} against {physical}",
                width(code, a)
            );
        }
    }

    /// The scan that passes over the squares of texels with no water, and the rivers too narrow
    /// for the level, makes the edges and lakes of reading every texel, in the same order: from
    /// fine levels to coarse, over boxes at wide rivers, at lakes, across the faces' edges and as
    /// wide as a whole face.
    #[test]
    fn the_scan_of_the_blocks_makes_the_edges_and_lakes_of_every_texel() {
        let map = map();
        let n = map.size() as i32;
        let box_at = |f: usize, i: u32, j: u32, r: i32| {
            let (i, j) = (i as i32, j as i32);
            let on = |k: i32| k.clamp(0, n - 1);
            (f, on(i - r), on(i + r), on(j - r), on(j + r))
        };
        // The widest rivers, lakes, the faces' edges and corners, and whole faces.
        let mut boxes = Vec::new();
        let least = threshold_code(area());
        let mut wide = river_texels(least);
        wide.sort_by_key(|&(f, i, j)| std::cmp::Reverse(map.texel(f, i, j).drainage));
        for &(f, i, j) in wide.iter().step_by(1).take(6) {
            boxes.push(vec![box_at(f, i, j, 3)]);
        }
        let lakes = (0..6)
            .flat_map(|f| {
                (0..map.size()).flat_map(move |j| (0..map.size()).map(move |i| (f, i, j)))
            })
            .filter(|&(f, i, j)| map.texel(f, i, j).lake != NO_LAKE);
        for (f, i, j) in lakes.step_by(53).take(8) {
            boxes.push(vec![box_at(f, i, j, 2)]);
        }
        for f in 0..6 {
            let m = n - 1;
            boxes.push(vec![(f, 0, 2, n / 2 - 9, n / 2 + 9)]);
            boxes.push(vec![(f, m - 1, m, m - 1, m)]);
            boxes.push(vec![(f, n / 3, m, 0, 1), ((f + 1) % 6, 0, n / 4, 5, 40)]);
            boxes.push(vec![(f, 0, m, 0, m)]);
            boxes.push(vec![(f, 17, 94, 33, 140)]);
        }
        let (mut edges, mut lake_count, mut dropped) = (0, 0, 0);
        for level in [0, 4, 8, 10, 11, 12, 13, 14, 15, 17] {
            let size = f64::from(1u32 << level);
            let cutoff = size / VPM * CUTOFF;
            for boxes in &boxes {
                let around = ([1.0, 0.0, 0.0], 4.0);
                let made = |(starts, lakes): (Texels, Texels)| {
                    Scanned::make(map, boxes, size, cutoff, around, starts, lakes)
                };
                let walked = Scanned::gather_walked(map, boxes);
                let found = Scanned::gather(map, boxes, cutoff);
                dropped += usize::from(found.0.len() < walked.0.len());
                let (walked, found) = (made(walked), made(found));
                assert_eq!(
                    format!("{:?}", found.edges),
                    format!("{:?}", walked.edges),
                    "level {level}, {boxes:?}"
                );
                assert_eq!(
                    format!("{:?}", found.lakes),
                    format!("{:?}", walked.lakes),
                    "level {level}, {boxes:?}"
                );
                edges += found.edges.len();
                lake_count += found.lakes.len();
            }
        }
        assert!(
            edges > 1000 && lake_count > 100 && dropped > 100,
            "{edges} edges, {lake_count} lakes, {dropped} scans that passed over texels"
        );
    }

    /// The bricks that the map's bits skip have nothing near them: over hashed bricks of every
    /// level up to 8, the quick answer is the scan's.
    #[test]
    fn the_bits_of_the_map_skip_only_the_bricks_with_no_water_near_them() {
        let (mut skipped, mut found) = (0, 0);
        let n = map().size();
        let wet = river_texels(threshold_code(area()));
        let (mut h, next) = (0x292u64, move |h: &mut u64| {
            *h = hash(*h, [1, 2, 3]);
            *h
        });
        for _ in 0..6000 {
            let (f, i, j) = (
                next(&mut h) as usize % 6,
                (next(&mut h) % u64::from(n)) as u32,
                (next(&mut h) % u64::from(n)) as u32,
            );
            // Near water a good part of the time, and near a face's edge now and then.
            let (f, i, j) = if next(&mut h) % 2 == 0 {
                wet[next(&mut h) as usize % wet.len()]
            } else {
                (f, i, j)
            };
            let level = (next(&mut h) % 9) as usize;
            let size = f64::from(1u32 << level);
            let middle = map().texel_direction(f, i, j);
            let at: [f64; 3] = std::array::from_fn(|a| {
                middle[a] * f64::from(map().radius()) + (next(&mut h) % 4001) as f64 / 40.0 - 50.0
            });
            let corners: Vec<[f64; 3]> = (0..8)
                .map(|k| {
                    std::array::from_fn(|a| at[a] + if k >> a & 1 == 0 { -4.0 } else { 3.0 } * size)
                })
                .collect();
            let quick = Near::scan(map(), &corners, size, true);
            let slow = Near::scan(map(), &corners, size, false);
            assert_eq!(quick.is_some(), slow.is_some(), "{f} {i} {j} level {level}");
            skipped += usize::from(quick.is_none());
            found += usize::from(quick.is_some());
        }
        assert!(
            skipped > 1000 && found > 500,
            "{skipped} skipped, {found} found"
        );
    }

    /// A river that leaves a lake starts at the lake's level, from the lake's outlet texel, and
    /// a river whose dominant receiver drains less goes on, to the sea. The falls' routes send
    /// some rivers on a steep face into the one beside them (#370), and leave nothing to draw
    /// below: such a stretch is skipped, but never a lake's outlet, which is always drawn.
    #[test]
    fn a_river_leaves_a_lake_at_its_level_and_goes_on_past_a_receiver_that_drains_less() {
        let m = map();
        let (mut outlets, mut resumed) = (0, 0);
        let (mut checked, mut skipped) = (0, 0);
        for f in 0..6 {
            for j in 0..m.size() {
                for i in 0..m.size() {
                    let a = m.texel(f, i, j);
                    if !m.is_river(f, i, j) || a.receiver == NO_RECEIVER {
                        continue;
                    }
                    let Some((rf, ri, rj)) = m.neighbour8(f, i, j, usize::from(a.receiver)) else {
                        continue;
                    };
                    let b = m.texel(rf, ri, rj);
                    let lake_outlet = a.lake != NO_LAKE && b.lake == NO_LAKE && !b.is_ocean();
                    let resumed_here = a.lake == NO_LAKE && a.drainage < threshold_code(area());
                    let drawn = m.falls().receiver(m, (f, i, j)).is_some();
                    assert!(drawn || !lake_outlet, "the outlet {f} {i} {j} is not drawn");
                    if !(lake_outlet || resumed_here) || (outlets + resumed) % 7 != 0 {
                        outlets += usize::from(lake_outlet);
                        resumed += usize::from(resumed_here);
                        continue;
                    }
                    if !drawn && !lake_outlet {
                        skipped += 1;
                        resumed += usize::from(resumed_here);
                        continue;
                    }
                    let Some(near) = near_at(m.texel_direction(f, i, j), 1.0) else {
                        continue;
                    };
                    checked += 1;
                    let start = m.node_of(f, f64::from(i), f64::from(j));
                    // The edge that begins at this texel's node (within its jitter of a texel).
                    let edge = near
                        .edges
                        .iter()
                        .find(|e| chord(e.pts[0], start) < 0.3 * near.texel_chord);
                    assert!(edge.is_some(), "no edge leaves {f} {i} {j}");
                    if lake_outlet {
                        let level = m.lake_level(a.lake);
                        assert!(
                            (edge.unwrap().level[0] - level).abs() < 1e-9,
                            "{f} {i} {j}: {} against the lake's {level}",
                            edge.unwrap().level[0]
                        );
                    }
                    outlets += usize::from(lake_outlet);
                    resumed += usize::from(resumed_here);
                }
            }
        }
        eprintln!(
            "lake outlets and resumed rivers: {outlets} outlets, {resumed} resumed; of every seventh, {checked} checked, {skipped} skipped as not drawn"
        );
        assert!(
            outlets > 3 && resumed > 3,
            "{outlets} outlets, {resumed} resumed"
        );
        assert!(
            skipped <= 4 && checked > 40,
            "{checked} checked, {skipped} skipped as not drawn"
        );
    }

    #[test]
    fn the_flow_code_is_decoded_to_the_direction_it_was_made_from() {
        use crate::world_map::routing::quantise_direction;
        for (x, y) in [
            (1.0, 0.0),
            (0.0, 1.0),
            (-1.0, 0.0),
            (0.0, -1.0),
            (0.7, -0.3),
            (-0.4, 0.9),
        ] {
            let (dx, dy) = flow_direction(quantise_direction(x, y));
            let (a, b) = ((dx * dx + dy * dy).sqrt(), (x * x + y * y).sqrt());
            let cos = (dx * x + dy * y) / (a * b);
            assert!(cos > 0.98, "{x} {y}: {dx} {dy}");
        }
    }

    #[test]
    fn a_river_is_cut_below_the_ground_and_filled_with_water_between_its_banks() {
        let mut checked = 0;
        for (f, i, j) in river_texels(160).into_iter().step_by(37).take(12) {
            let near = near_at(map().texel_direction(f, i, j), 1.0).expect("a river is near");
            for (mid, hw, level) in near.middles() {
                let (elevation, on) = shaped(&near, mid, 1.0);
                // On the centreline: water, and the bed under it.
                assert!(on.water >= level - 1.0, "{} {}", on.water, level);
                let bed = elevation + on.offset;
                assert!(bed < level - 1.0 || hw < 0.5, "bed {bed} water {level}");
                // Well off it (beyond everything the river does) is the ground as it is.
                let across = norm(cross(
                    mid,
                    sub(near.edges[0].pts[PARTS], near.edges[0].pts[0]),
                ));
                let metres = f64::from(map().radius()) / VPM;
                let far = norm(add(mid, mul(across, 300.0 / metres)));
                let Some(around) = near_at(far, 1.0) else {
                    continue;
                };
                let (_, off) = shaped(&around, far, 1.0);
                if around.lakes.is_empty()
                    && around
                        .edges
                        .iter()
                        .all(|edge| edge.nearest(far, f64::from(map().radius())).0 > REACH)
                {
                    assert!(off.offset.abs() < 1e-6 && off.water == f64::NEG_INFINITY);
                }
                checked += 1;
            }
        }
        assert!(checked > 12, "{checked}");
    }

    /// Every river centreline is under water, except a dry ledge that is by a fall (#389):
    /// the channel's cap never dams its own bed away from the channels' level difference.
    #[test]
    fn the_centreline_of_a_river_is_wet_except_at_a_fall() {
        let m = map();
        let planet = f64::from(m.radius());
        let (mut edges, mut samples, mut dry_by_fall, mut dry_away) = (0, 0, 0, 0);
        let mut shallow_away = 0;
        let mut first_away = String::new();
        let mut first_shallow = String::new();
        for (f, i, j) in river_texels(threshold_code(area())).into_iter().step_by(11) {
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let start = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let Some(near_start) = near_at(start, 1.0) else {
                continue;
            };
            let Some(edge) = near_start
                .edges
                .iter()
                .find(|e| chord(e.pts[0], start) < 1e-9)
            else {
                continue;
            };
            edges += 1;
            let Some(near) = Near::build_map(m, &edge.pts, 1.0) else {
                continue;
            };
            for seg in edge.pts.windows(2) {
                let seg_m = chord(seg[0], seg[1]) * planet / VPM;
                let n = (seg_m / 0.5).ceil().max(1.0) as usize;
                for k in 0..n {
                    let t = k as f64 / n as f64;
                    let dir = norm(add(seg[0], mul(sub(seg[1], seg[0]), t)));
                    let (_, at) = edge.nearest(dir, planet);
                    let hw = edge.hw[0] + (edge.hw[1] - edge.hw[0]) * at;
                    let level = edge.level_at(at) / VPM;
                    if hw < 1.0 || level < 1.0 {
                        continue;
                    }
                    let (elev, shape) = shaped(&near, dir, 1.0);
                    samples += 1;
                    let ground = elev + shape.offset;
                    let depth_m = (shape.water - ground) / VPM;
                    if shape.water <= ground {
                        if near.by_a_fall(dir) {
                            dry_by_fall += 1;
                        } else {
                            dry_away += 1;
                            if first_away.is_empty() {
                                first_away = format!(
                                    "{f} {i} {j} at t={at:.2}, ground {:.2} m, water {:.2} m",
                                    ground / VPM,
                                    shape.water / VPM
                                );
                            }
                        }
                    } else if !near.by_a_fall(dir) {
                        // Away from a fall the channel keeps its depth: at least 10 cm, or a
                        // quarter of the channel's own depth where it is under 40 cm deep (#389).
                        // In the first and last 4% of an edge, where it joins the next one, the
                        // shared warp (#417) moves the junction's film by up to a few cm: 1 cm
                        // there (the worst of 355 000 samples is 1.5 cm; the rest are 10 cm).
                        let end = at < 0.04 || at > 0.96;
                        let least = if end { 0.01 } else { 0.10_f64 }.min(0.25 * depth(hw));
                        if depth_m < least {
                            shallow_away += 1;
                            if first_shallow.is_empty() {
                                first_shallow = format!(
                                    "{f} {i} {j} at t={at:.2}: depth {depth_m:.3} m < {least:.3} m (hw {hw:.2} m)"
                                );
                            }
                        }
                    }
                }
            }
        }
        eprintln!(
            "{edges} edges, {samples} samples, {dry_by_fall} dry by a fall, {dry_away} dry away from a fall, {shallow_away} shallow away from a fall"
        );
        assert!(
            edges > 400 && samples > 250_000,
            "{edges} edges, {samples} samples"
        );
        assert_eq!(
            dry_away, 0,
            "{dry_away} dry centreline samples away from a fall ({dry_by_fall} by a fall): first {first_away}"
        );
        assert_eq!(
            shallow_away, 0,
            "{shallow_away} shallow centreline samples away from a fall: first {first_shallow}"
        );
    }

    #[test]
    fn the_ground_and_the_water_are_continuous_along_across_and_between_texels_and_faces() {
        let metres = f64::from(map().radius()) / VPM;
        let step = 0.25 / metres;
        let (mut pairs, mut seams, mut ledges) = (0, 0, 0);
        // At the finest level and at coarse ones, where a gorge is thickened.
        for size in [1.0, 32.0, 1024.0] {
            // Every river edge's points, across it, along it: the points a quarter metre apart, each
            // with the rivers made for its own texel, differ by no more than the steepest bank and
            // the ground's own slope allow.
            for (f, i, j) in river_texels(112).into_iter().step_by(11) {
                let Some(near) = near_at(map().texel_direction(f, i, j), size) else {
                    continue;
                };
                for edge in &near.edges {
                    for k in 0..=PARTS {
                        for (offset, along) in [
                            (0.0, 0.0),
                            (6.0, 0.0),
                            (-25.0, 0.0),
                            (80.0, 0.0),
                            (0.0, 1.0),
                        ] {
                            let p = edge.pts[k];
                            let tangent = norm(sub(
                                edge.pts[(k + 1).min(PARTS)],
                                edge.pts[k.saturating_sub(1)],
                            ));
                            let side = norm(cross(p, tangent));
                            let a = norm(add(
                                add(p, mul(side, offset / metres)),
                                mul(tangent, along * 40.0 / metres),
                            ));
                            let b = norm(add(a, mul(side, step)));
                            let c = norm(add(a, mul(tangent, step)));
                            let na = near_at(a, size);
                            let ga = na.as_ref().map(|n| shaped(n, a, size));
                            for q in [b, c] {
                                let nq = near_at(q, size);
                                let gq = nq.as_ref().map(|n| shaped(n, q, size));
                                if let (Some((ea, sa)), Some((eq, sq))) = (&ga, &gq) {
                                    let (ha, hq) = (ea + sa.offset, eq + sq.offset);
                                    // Voxels over a quarter metre: a slope of 12 here (the dense profiles hold 8), over the banks'
                                    // 2.5 and the 4.5 of a gorge's wall, whose cut fades out over
                                    // its reach (the dense profiles of `river_tests` hold the same).
                                    assert!(
                                        na.as_ref().is_some_and(|n| n.at_a_cutoff(a))
                                            || nq.as_ref().is_some_and(|n| n.at_a_cutoff(q))
                                            || (ha - hq).abs() <= 12.0 * 0.25 * VPM,
                                        "{ha} {hq} at {offset} {along} size {size} texel {f} {i} {j} k {k}"
                                    );
                                    // Where a lake is near, a river may fall into it over a step at the
                                    // texel border: the stepped, downhill-falling surface the ticket
                                    // asks for, so only rivers are held to the small step.
                                    if near.lakes.is_empty()
                                        && sa.water > f64::NEG_INFINITY
                                        && sq.water > f64::NEG_INFINITY
                                    {
                                        // The surface is stepped where two edges meet: a ledge of a
                                        // few metres on a steep river's fall (4 m, and a third of a
                                        // Voxel where the channels are thickened to one), never a wall.
                                        // At a junction the surface is capped at half a metre (#334).
                                        // At a fall of channels at different heights the higher water
                                        // stands on higher ground: the water steps down with the
                                        // ground, it does not stand up over the lower one (#389).
                                        let diff = sa.water - sq.water;
                                        let by_fall = na.as_ref().is_some_and(|n| n.by_a_fall(a))
                                            || nq.as_ref().is_some_and(|n| n.by_a_fall(q));
                                        if by_fall && diff.abs() >= 0.5 * VPM + 0.3 * size {
                                            let dh = ha - hq;
                                            assert!(
                                                diff * dh >= 0.0,
                                                "a fall's water steps up (water {diff}, ground {dh}; wa={} ga={} wb={} gb={}) at {offset} {along} k {k} of {f} {i} {j}",
                                                sa.water / VPM,
                                                ha / VPM,
                                                sq.water / VPM,
                                                hq / VPM
                                            );
                                        } else {
                                            let junction =
                                                na.as_ref().is_some_and(|n| n.near_two_channels(a))
                                                    || nq
                                                        .as_ref()
                                                        .is_some_and(|n| n.near_two_channels(q));
                                            let ledge = if junction { 0.5 } else { 4.0 };
                                            let flat = diff.abs() < ledge * VPM + 0.3 * size;
                                            // At a junction where the higher channel's water
                                            // ends, a small ledge (at most LEDGE, 2 m) steps
                                            // down with the ground; it never steps up.
                                            let small_down = diff * (ha - hq) >= 0.0
                                                && diff.abs() <= LEDGE * VPM;
                                            if !flat && small_down {
                                                ledges += 1;
                                            } else {
                                                assert!(
                                                    flat,
                                                    "{} {} (m {:.3} {:.3}, ground {:.3} {:.3}) lakes {} edges {} fall {} junc {} size {size} at {offset} {along} k {k} of {f} {i} {j}",
                                                    sa.water,
                                                    sq.water,
                                                    sa.water / VPM,
                                                    sq.water / VPM,
                                                    ha / VPM,
                                                    hq / VPM,
                                                    near.lakes.len(),
                                                    near.edges.len(),
                                                    by_fall,
                                                    junction
                                                );
                                            }
                                        }
                                    }
                                    pairs += 1;
                                    if map().locate(a) != map().locate(q) {
                                        seams += 1;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(
            pairs > 1000 && seams > 10,
            "{pairs} pairs, {seams} across a texel"
        );
        eprintln!("{pairs} pairs, {seams} seams, {ledges} small downward ledges (at most 2 m)");
        assert!(ledges < 20, "{ledges} small downward ledges");
    }

    /// A gorge deeper than it is wide is carved wider at a coarse level, about a Voxel across, and
    /// never narrower than it is close in; a channel with no walls to speak of is not thickened.
    #[test]
    fn a_gorge_is_carved_a_voxel_wide_at_a_coarse_level_and_never_narrower_than_it_is() {
        let metres = f64::from(map().radius()) / VPM;
        // The metres across a river at its middle where the bed is under the water's surface, for
        // a Relief `rise` metres over the water, at Voxels `size` apart, a metre apart across it.
        let width = |edge: &Edge, rise: f64, size: f64| -> Option<(f64, f64)> {
            let mid = edge.pts[PARTS / 2];
            let near = near_at(mid, size)?;
            let across = norm(cross(mid, sub(edge.pts[PARTS], edge.pts[0])));
            let (_, hw, level) = *near
                .middles()
                .iter()
                .find(|(m, _, _)| chord(*m, mid) < 1e-12)?;
            let elevation = level + rise * VPM;
            let mut wet = 0.0;
            for k in -150..=150 {
                let at = norm(add(mid, mul(across, f64::from(k) / metres)));
                let s = near.shape(at, elevation, 0.0, size);
                wet += f64::from(u8::from(elevation + s.offset < level - 0.1 * VPM));
            }
            Some((wet, 2.0 * hw))
        };
        let (mut tried, mut thick, mut narrower) = (0, 0, 0);
        for (f, i, j) in river_texels(112).into_iter().step_by(23) {
            let Some(near) = near_at(map().texel_direction(f, i, j), 1.0) else {
                continue;
            };
            for edge in near.edges.iter().take(1) {
                for rise in [0.5, 40.0] {
                    let (Some((close, _)), Some((far, _))) =
                        (width(edge, rise, 1.0), width(edge, rise, 256.0))
                    else {
                        continue;
                    };
                    tried += 1;
                    narrower += usize::from(far + 1.0 < close);
                    // A Voxel of 256 is 12.8 m wide: a gorge's floor is cut to about that.
                    if rise > 1.0 && close < 8.0 {
                        thick += 1;
                        assert!(far >= 10.0, "{far} m at 256 Voxels, {close} m at 1");
                    }
                }
            }
        }
        assert!(tried > 20 && thick > 10, "{tried} tried, {thick} gorges");
        assert_eq!(narrower, 0, "a channel is never narrower at a coarse level");
    }

    #[test]
    fn rivers_are_continuous_across_the_seams_of_the_cube() {
        // River edges that start on an outermost ring of a face: sampled on both sides of the
        // seam, the same point has the same ground whichever face's texels the box is made of.
        let n = map().size();
        let metres = f64::from(map().radius()) / VPM;
        let mut checked = 0;
        for (f, i, j) in river_texels(threshold_code(area())) {
            if !(i < 3 || j < 3 || i + 3 >= n || j + 3 >= n) {
                continue;
            }
            let Some(near) = near_at(map().texel_direction(f, i, j), 1.0) else {
                continue;
            };
            for edge in &near.edges {
                let p = edge.pts[PARTS / 2];
                for shift in [-30.0, 0.0, 30.0, 90.0] {
                    let tangent = norm(sub(edge.pts[PARTS], edge.pts[0]));
                    let a = norm(add(p, mul(norm(cross(p, tangent)), shift / metres)));
                    // A box that holds the point and a wide span around it finds the same ground.
                    let wide: Vec<[f64; 3]> = (0..8)
                        .map(|k| {
                            let s = [(k & 1) as f64 - 0.5, ((k >> 1) & 1) as f64 - 0.5];
                            let t = norm(cross(a, tangent));
                            norm(add(
                                a,
                                add(
                                    mul(tangent, s[0] * 900.0 / metres),
                                    mul(t, s[1] * 900.0 / metres),
                                ),
                            ))
                        })
                        .chain([a])
                        .collect();
                    let (Some(one), Some(many)) =
                        (near_at(a, 1.0), Near::build_map(map(), &wide, 1.0))
                    else {
                        continue;
                    };
                    let elevation = map().fields_at_map(a).elevation;
                    let (x, y) = (
                        one.shape(a, elevation, 0.0, 1.0),
                        many.shape(a, elevation, 0.0, 1.0),
                    );
                    assert_eq!(x.offset, y.offset, "{f} {i} {j}");
                    assert_eq!(x.water, y.water);
                    checked += 1;
                }
            }
        }
        assert!(checked > 40, "{checked}");
    }

    #[test]
    fn a_river_is_drawn_at_a_level_exactly_while_it_is_an_eighth_of_a_voxel_wide() {
        let sea = f64::from(map().radius());
        let mut tried = 0;
        for (f, i, j) in river_texels(threshold_code(area()))
            .into_iter()
            .step_by(53)
            .take(40)
        {
            let Some(base) = near_at(map().texel_direction(f, i, j), 1.0) else {
                continue;
            };
            for (n, (mid, hw, level)) in base.middles().into_iter().enumerate() {
                for l in 0..=17 {
                    let size = f64::from(1u32 << l);
                    // Another river within the Voxel would show it.
                    let crowded =
                        base.edges.iter().enumerate().any(|(m, e)| {
                            m != n && e.nearest(mid, sea).0 <= size / VPM / 2.0 + 140.0
                        });
                    if crowded {
                        continue;
                    }
                    let point = mul(mid, sea + level);
                    // The Voxel is at the river's water, so it is a Voxel of the river's height.
                    let near = Near::build_map(map(), &[point], size);
                    let shown = near.as_ref().is_some_and(|n| n.crosses(point, level, size));
                    // The nearest point of the polyline is not exactly this middle, so the
                    // width there is a little off: only a river whose width is clearly on one side
                    // of the cutoff is held to it.
                    let (w, cutoff) = (2.0 * hw, size / VPM / 8.0);
                    if w > cutoff * 1.15 {
                        assert!(shown, "level {l}: {w} m wide, cutoff {cutoff} m");
                        tried += 1;
                    } else if w < cutoff / 1.15 {
                        assert!(!shown, "level {l}: {w} m wide, cutoff {cutoff} m");
                        tried += 1;
                    }
                }
            }
        }
        // 390 on the map of #383's talus (it was over 400): the rivers moved with the land.
        assert!(tried > 300, "{tried}");
    }

    /// The scan a thread keeps for its boxes gives every brick over them what the scan made for
    /// that brick alone gives: the edges and lakes are the same, in the same order.
    #[test]
    fn the_scan_a_thread_keeps_is_the_scan_made_for_the_brick_alone() {
        let metres = f64::from(map().radius()) / VPM;
        let rivers: Vec<_> = river_texels(threshold_code(area()))
            .into_iter()
            .step_by(97)
            .take(25)
            .collect();
        let (mut compared, mut with_edges) = (0, 0);
        for (f, i, j) in rivers {
            let centre = map().texel_direction(f, i, j);
            let (t1, t2) = crate::planet::tangents(centre);
            for size in [1.0, 4.0, 64.0] {
                // Bricks about the texel, in an order that keeps the same boxes for a while.
                for (k, l) in [(0, 0), (1, 0), (0, 1), (-1, -1), (3, 2), (0, 0)] {
                    let at = norm(add(
                        centre,
                        add(
                            mul(t1, f64::from(k) * 40.0 / metres),
                            mul(t2, f64::from(l) * 40.0 / metres),
                        ),
                    ));
                    let corners: Vec<[f64; 3]> = (0..8)
                        .map(|c| {
                            let (a, b) = ((c & 1) as f64 - 0.5, ((c >> 1) & 1) as f64 - 0.5);
                            let p = add(
                                at,
                                add(
                                    mul(t1, a * 8.0 * size / VPM / metres),
                                    mul(t2, b * 8.0 * size / VPM / metres),
                                ),
                            );
                            mul(p, f64::from(map().radius()) / dot(p, p).sqrt())
                        })
                        .collect();
                    let kept = Near::build_map(map(), &corners, size);
                    SCANNED.with(|kept| kept.borrow_mut().clear());
                    let fresh = Near::build_map(map(), &corners, size);
                    assert_eq!(
                        format!("{kept:?}"),
                        format!("{fresh:?}"),
                        "{f} {i} {j} size {size} at {k} {l}"
                    );
                    compared += 1;
                    with_edges += usize::from(kept.is_some_and(|n| !n.edges.is_empty()));
                }
            }
        }
        assert!(
            compared > 400 && with_edges > 100,
            "{compared} {with_edges}"
        );
    }

    #[test]
    fn the_bounds_hold_over_the_boxes_near_rivers_and_lakes() {
        let metres = f64::from(map().radius()) / VPM;
        let lakes: Vec<_> = {
            let m = map();
            let mut v = Vec::new();
            for f in 0..6 {
                for j in 0..m.size() {
                    for i in 0..m.size() {
                        if m.texel(f, i, j).lake != NO_LAKE {
                            v.push(m.texel_direction(f, i, j));
                        }
                    }
                }
            }
            v
        };
        let mut checked = 0;
        let rivers: Vec<_> = river_texels(threshold_code(area()))
            .into_iter()
            .step_by(29)
            .take(30)
            .map(|(f, i, j)| map().texel_direction(f, i, j))
            .collect();
        for centre in rivers
            .into_iter()
            .chain(lakes.into_iter().step_by(41).take(20))
        {
            for (width, size) in [(3.0, 1.0), (20.0, 4.0), (200.0, 16.0), (900.0, 64.0)] {
                let (t1, t2) = crate::planet::tangents(centre);
                let corners: Vec<[f64; 3]> = (0..8)
                    .map(|k| {
                        let (a, b) = ((k & 1) as f64 - 0.5, ((k >> 1) & 1) as f64 - 0.5);
                        norm(add(
                            centre,
                            add(mul(t1, a * width / metres), mul(t2, b * width / metres)),
                        ))
                    })
                    .collect();
                let Some(near) = Near::build_map(map(), &corners, size) else {
                    continue;
                };
                // The bounds of this box in particular, in Voxels above sea level.
                let fields = map().field_range_map(&corners);
                let bounds = near.bounds(&corners, fields.elevation, (0.0, 0.0));
                for k in 0..=12 {
                    for l in 0..=12 {
                        let (a, b) = (f64::from(k) / 12.0 - 0.5, f64::from(l) / 12.0 - 0.5);
                        let p = norm(add(
                            centre,
                            add(mul(t1, a * width / metres), mul(t2, b * width / metres)),
                        ));
                        let elevation = map().fields_at_map(p).elevation;
                        let s = near.shape(p, elevation, 0.0, size);
                        let ground = elevation + s.offset;
                        // The bed and the lip bound what the channel does to the Relief.
                        assert!(
                            ground >= elevation.min(bounds.low) - 1e-6
                                && ground <= elevation.max(bounds.high) + 1e-6,
                            "{ground} not in {} {} of {elevation}",
                            bounds.low,
                            bounds.high
                        );
                        assert!(
                            s.water <= bounds.water + 1e-6,
                            "{} {}",
                            s.water,
                            bounds.water
                        );
                        checked += 1;
                    }
                }
            }
        }
        assert!(checked > 2000, "{checked}");
    }
    /// A 0.5 m grid around the downstream node of every fourth river texel: away from a fall,
    /// a junction's water (where two channels are near) may stand at most half a metre above
    /// both the ground and the water at the next grid point (#334, #389). The main generator
    /// had 1 983 such walls (1 483 of 0.5-1 m, 377 of 1-2 m, 123 of 2-4 m), and 42cb2d0f had
    /// 5 806 (337 of 2-4 m) before the cap and fall fixes; this holds the junction walls to
    /// the main's bounds, bin by bin. On the wave 1 map (#417) there are 3 ([3, 0, 0, 0]): a
    /// river surface at or under sea level (a drowned valley's mouth) is covered by the sea.
    #[test]
    fn the_junction_walls_are_no_more_than_the_main_generator() {
        let m = map();
        let planet = f64::from(m.radius());
        let edge_of = |f: usize, i: u32, j: u32| -> Option<Edge> {
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let node = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let near = Near::build_map(m, &[node], 1.0)?;
            near.edges
                .iter()
                .find(|e| chord(e.pts[0], node) < 1e-9)
                .cloned()
        };
        let mut nodes = Vec::new();
        for f in 0..6 {
            for j in 0..m.size() {
                for i in 0..m.size() {
                    let t = m.texel(f, i, j);
                    if t.drainage >= threshold_code(area())
                        && t.lake == NO_LAKE
                        && t.receiver != NO_RECEIVER
                    {
                        nodes.push((f, i, j));
                    }
                }
            }
        }
        // The re-check's stride: every fourth river texel in map order, at the downstream node.
        let nodes: Vec<[f64; 3]> = nodes
            .into_iter()
            .step_by(4)
            .filter_map(|(f, i, j)| Some(edge_of(f, i, j)?.pts[PARTS]))
            .collect();
        let h = 0.5;
        let rr = 45.0;
        let parts: Vec<_> = machine::par_map(&nodes, 1, machine::threads(), |&node| {
            let up = norm(node);
            let mut e1 = cross(up, [0.0, 0.0, 1.0]);
            if dot(e1, e1) < 1e-6 {
                e1 = cross(up, [1.0, 0.0, 0.0]);
            }
            let e1 = norm(e1);
            let e2 = norm(cross(up, e1));
            let corner = |a: f64, b: f64| {
                norm(add(
                    up,
                    add(mul(e1, a * VPM / planet), mul(e2, b * VPM / planet)),
                ))
            };
            let Some(near) = Near::build_map(
                m,
                &[
                    corner(-rr, -rr),
                    corner(rr, -rr),
                    corner(-rr, rr),
                    corner(rr, rr),
                ],
                1.0,
            ) else {
                return ([0usize; 4], 0usize, 0usize, false);
            };
            if near.has_lakes() {
                return ([0usize; 4], 0usize, 0usize, false);
            }
            let mut hwmax: f64 = 0.0;
            for e in &near.edges {
                for (p, hw) in [(e.pts[0], e.hw[0]), (e.pts[PARTS], e.hw[1])] {
                    if chord(p, node) < 1e-9 {
                        hwmax = hwmax.max(hw);
                    }
                }
            }
            let r = (3.0 * hwmax + 12.0).min(rr - 1.0);
            let n = (2.0 * r / h) as usize + 1;
            let mut grid = vec![(f64::NAN, f64::NAN); n * n];
            let dirs: Vec<[f64; 3]> = (0..n * n)
                .map(|idx| corner(-r + (idx % n) as f64 * h, -r + (idx / n) as f64 * h))
                .collect();
            for idx in 0..n * n {
                let d = dirs[idx];
                if !near.covers(m, d, 1.0, &mut Default::default()) {
                    continue;
                }
                let elev = m.fields_at_map(d).elevation;
                let sh = near.shape(d, elev, 0.0, 1.0);
                let g = (elev + sh.offset) / VPM;
                let w = if sh.water.is_finite() {
                    sh.water / VPM
                } else {
                    f64::NAN
                };
                grid[idx] = (g, w);
            }
            let mut bins = [0usize; 4];
            let mut wet = 0usize;
            for y in 0..n {
                for x in 0..n {
                    let a = y * n + x;
                    for b in [
                        if x + 1 < n { Some(a + 1) } else { None },
                        if y + 1 < n { Some(a + n) } else { None },
                    ]
                    .into_iter()
                    .flatten()
                    {
                        for (p, q) in [(a, b), (b, a)] {
                            let (gp, wp) = grid[p];
                            let (gq, wq) = grid[q];
                            if gp.is_nan() || gq.is_nan() || wp.is_nan() {
                                continue;
                            }
                            // A river surface at or under sea level (a drowned valley's mouth: the
                            // 4096 map's fjords and rias) is covered by the sea, which this grid does
                            // not hold: no face there is ever drawn.
                            if wp <= 0.0 {
                                continue;
                            }
                            let top = if wq.is_nan() { gq } else { wq.max(gq) };
                            let wall = wp - top;
                            if wall <= 0.5 {
                                continue;
                            }
                            let fall = near.by_a_fall(dirs[p]) || near.by_a_fall(dirs[q]);
                            let junc =
                                near.near_two_channels(dirs[p]) || near.near_two_channels(dirs[q]);
                            if fall || !junc {
                                continue;
                            }
                            let bin = if wall < 1.0 {
                                0
                            } else if wall < 2.0 {
                                1
                            } else if wall < 4.0 {
                                2
                            } else {
                                3
                            };
                            bins[bin] += 1;
                        }
                    }
                    if !grid[a].1.is_nan() {
                        wet += 1;
                    }
                }
            }
            (bins, wet, n * n, true)
        });
        let (mut bins, mut wet, mut points, mut evaluated) = ([0usize; 4], 0usize, 0usize, 0usize);
        for (b, w, p, ok) in parts {
            for k in 0..4 {
                bins[k] += b[k];
            }
            wet += w;
            points += p;
            evaluated += usize::from(ok);
        }
        let main = [1483usize, 377, 123, 0];
        let total: usize = bins.iter().sum();
        let main_total: usize = [1483usize, 377, 123, 0].iter().sum();
        eprintln!(
            "junction walls: {evaluated} nodes, {points} grid points, {wet} wet; away from falls [0.5-1,1-2,2-4,4+] {bins:?} ({total}), main {main:?} ({main_total})"
        );
        assert!(evaluated > 1200, "{evaluated}");
        assert!(wet > 1_000_000, "{wet}");
        assert_eq!(bins[3], 0, "walls over 4 m: {bins:?}");
        for k in 0..4 {
            assert!(
                bins[k] <= main[k],
                "junction wall bin {k}: {} > main {} ({bins:?})",
                bins[k],
                main[k]
            );
        }
        assert!(total <= main_total, "{total} > {main_total}");
    }
    /// The main generator's fall rule: the channels within `3 hw + 10 m` have surfaces more
    /// than `LEDGE` (2 m) apart (`Near::ledge_near`'s span before the overlap extension).
    fn real_fall(near: &Near, dir: [f64; 3]) -> bool {
        let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
        for e in &near.edges {
            let (s, t) = e.nearest(dir, near.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if s < 3.0 * hw + 10.0 {
                let w = e.level_at(t) / VPM;
                low = low.min(w);
                high = high.max(w);
            }
        }
        high - low > LEDGE
    }

    /// Whether `dir` is in a tall fall's channel: within the half-width, there, of a reach that
    /// falls evenly, the same bound inside which that reach puts its water.
    fn in_tall_channel(near: &Near, dir: [f64; 3]) -> bool {
        near.edges.iter().any(|e| {
            let (s, t) = e.nearest(dir, near.planet);
            e.straight && s < e.hw[0] + (e.hw[1] - e.hw[0]) * t
        })
    }

    /// A 0.5 m grid around the downstream node of every fourth river texel: away from a real
    /// (>2 m) fall, an exposed water face at a junction (`wp - max(gp, gq, wq)` over 0.5 m;
    /// water standing above its own ground and the neighbour's top) may not exceed the head
    /// before the wet lip film (#389, #334). This catches the points `edges_overlap_in_fall`
    /// calls falls, which the old wall gate skipped. The main generator had 1 688 such faces
    /// (1 221 of 0.5-1 m, 353 of 1-2 m, 114 of 2-4 m); the previous head had 395
    /// ([211, 70, 114, 0]) and this one 391 ([207, 70, 114, 0]). On the wave 1 map (#417) it
    /// holds 18 ([18, 0, 0, 0]): the drowned valleys' mouths, whose river surface is under the
    /// sea (the grid has no sea), had 1 263 faces that were never drawn, and are not counted.
    /// Nor is a face with water on both sides inside a tall fall's channel (#370): the water
    /// there comes down the face, a real fall that the 2 m rule over the channels' levels does
    /// not see. A face beside a dry column is counted wherever it is.
    #[test]
    fn the_junction_exposed_faces_are_no_more_than_the_main_generator() {
        let m = map();
        let planet = f64::from(m.radius());
        let edge_of = |f: usize, i: u32, j: u32| -> Option<Edge> {
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let node = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let near = Near::build_map(m, &[node], 1.0)?;
            near.edges
                .iter()
                .find(|e| chord(e.pts[0], node) < 1e-9)
                .cloned()
        };
        let mut nodes = Vec::new();
        for f in 0..6 {
            for j in 0..m.size() {
                for i in 0..m.size() {
                    let t = m.texel(f, i, j);
                    if t.drainage >= threshold_code(area())
                        && t.lake == NO_LAKE
                        && t.receiver != NO_RECEIVER
                    {
                        nodes.push((f, i, j));
                    }
                }
            }
        }
        let nodes: Vec<[f64; 3]> = nodes
            .into_iter()
            .step_by(4)
            .filter_map(|(f, i, j)| Some(edge_of(f, i, j)?.pts[PARTS]))
            .collect();
        let h = 0.5;
        let rr = 45.0;
        let parts: Vec<_> = machine::par_map(&nodes, 1, machine::threads(), |&node| {
            let up = norm(node);
            let mut e1 = cross(up, [0.0, 0.0, 1.0]);
            if dot(e1, e1) < 1e-6 {
                e1 = cross(up, [1.0, 0.0, 0.0]);
            }
            let e1 = norm(e1);
            let e2 = norm(cross(up, e1));
            let corner = |a: f64, b: f64| {
                norm(add(
                    up,
                    add(mul(e1, a * VPM / planet), mul(e2, b * VPM / planet)),
                ))
            };
            let Some(near) = Near::build_map(
                m,
                &[
                    corner(-rr, -rr),
                    corner(rr, -rr),
                    corner(-rr, rr),
                    corner(rr, rr),
                ],
                1.0,
            ) else {
                return ([0usize; 4], 0usize, 0usize, 0usize, false);
            };
            if near.has_lakes() {
                return ([0usize; 4], 0usize, 0usize, 0usize, false);
            }
            let mut hwmax: f64 = 0.0;
            for e in &near.edges {
                for (p, hw) in [(e.pts[0], e.hw[0]), (e.pts[PARTS], e.hw[1])] {
                    if chord(p, node) < 1e-9 {
                        hwmax = hwmax.max(hw);
                    }
                }
            }
            let r = (3.0 * hwmax + 12.0).min(rr - 1.0);
            let n = (2.0 * r / h) as usize + 1;
            let mut grid = vec![(f64::NAN, f64::NAN); n * n];
            let dirs: Vec<[f64; 3]> = (0..n * n)
                .map(|idx| corner(-r + (idx % n) as f64 * h, -r + (idx / n) as f64 * h))
                .collect();
            for idx in 0..n * n {
                let d = dirs[idx];
                if !near.covers(m, d, 1.0, &mut Default::default()) {
                    continue;
                }
                let elev = m.fields_at_map(d).elevation;
                let sh = near.shape(d, elev, 0.0, 1.0);
                let g = (elev + sh.offset) / VPM;
                let w = if sh.water.is_finite() {
                    sh.water / VPM
                } else {
                    f64::NAN
                };
                grid[idx] = (g, w);
            }
            let mut bins = [0usize; 4];
            let (mut wet, mut in_tall) = (0usize, 0usize);
            for y in 0..n {
                for x in 0..n {
                    let a = y * n + x;
                    for b in [
                        if x + 1 < n { Some(a + 1) } else { None },
                        if y + 1 < n { Some(a + n) } else { None },
                    ]
                    .into_iter()
                    .flatten()
                    {
                        for (p, q) in [(a, b), (b, a)] {
                            let (gp, wp) = grid[p];
                            let (gq, wq) = grid[q];
                            if gp.is_nan() || gq.is_nan() || wp.is_nan() {
                                continue;
                            }
                            // A river surface at or under sea level (a drowned valley's mouth: the
                            // 4096 map's fjords and rias) is covered by the sea, which this grid does
                            // not hold: no face there is ever drawn.
                            if wp <= 0.0 {
                                continue;
                            }
                            let top = if wq.is_nan() { gq } else { wq.max(gq) };
                            let face = wp - gp.max(top);
                            if face <= 0.5 {
                                continue;
                            }
                            let fall = real_fall(&near, dirs[p]) || real_fall(&near, dirs[q]);
                            let junc =
                                near.near_two_channels(dirs[p]) || near.near_two_channels(dirs[q]);
                            if fall || !junc {
                                continue;
                            }
                            if !wq.is_nan()
                                && in_tall_channel(&near, dirs[p])
                                && in_tall_channel(&near, dirs[q])
                            {
                                in_tall += 1;
                                continue;
                            }
                            let bin = if face < 1.0 {
                                0
                            } else if face < 2.0 {
                                1
                            } else if face < 4.0 {
                                2
                            } else {
                                3
                            };
                            bins[bin] += 1;
                        }
                    }
                    if !grid[a].1.is_nan() {
                        wet += 1;
                    }
                }
            }
            (bins, wet, in_tall, n * n, true)
        });
        let (mut bins, mut wet, mut points, mut evaluated) = ([0usize; 4], 0usize, 0usize, 0usize);
        let mut in_tall = 0usize;
        for (b, w, t, p, ok) in parts {
            for k in 0..4 {
                bins[k] += b[k];
            }
            in_tall += t;
            wet += w;
            points += p;
            evaluated += usize::from(ok);
        }
        let main = [1221usize, 353, 114, 0];
        let previous = [211usize, 70, 114, 0];
        let total: usize = bins.iter().sum();
        eprintln!(
            "junction exposed faces: {evaluated} nodes, {points} grid points, {wet} wet; away from real (>2 m) falls [0.5-1,1-2,2-4,4+] {bins:?} ({total}), {in_tall} more inside tall falls' channels, previous head {previous:?} (395), main {main:?} (1688)"
        );
        assert!(evaluated > 1200, "{evaluated}");
        assert!(wet > 1_000_000, "{wet}");
        assert_eq!(bins[3], 0, "exposed faces over 4 m: {bins:?}");
        for k in 0..4 {
            assert!(
                bins[k] <= previous[k],
                "exposed face bin {k}: {} > previous head {} ({bins:?})",
                bins[k],
                previous[k]
            );
            assert!(
                bins[k] <= main[k],
                "bin {k}: {} > main {}",
                bins[k],
                main[k]
            );
        }
        assert!(total <= 395, "{total} > 395");
    }

    /// No river is dry across its full width at a junction step: with the curtain of #370 a real
    /// fall over 2 m is wet too, down its face, and a step under 2 m keeps its lip film (#389). On
    /// the test Planet the walk's dry runs are all 0. Before the wet lip film there were 155
    /// under-2 m dry runs, 39 across the full width; before the curtain there were dry runs on
    /// real falls.
    #[test]
    fn no_channel_is_dry_across_its_full_width_at_a_step_under_two_metres() {
        let m = map();
        let planet = f64::from(m.radius());
        let edge_of = |f: usize, i: u32, j: u32| -> Option<Edge> {
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let node = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let near = Near::build_map(m, &[node], 1.0)?;
            near.edges
                .iter()
                .find(|e| chord(e.pts[0], node) < 1e-9)
                .cloned()
        };
        let (mut samples, mut dry, mut on_real_fall) = (0, 0, 0);
        let (mut under_two_runs, mut full_dry_under_two) = (0, 0);
        for (f, i, j) in river_texels(threshold_code(area())).into_iter().step_by(11) {
            let Some(edge) = edge_of(f, i, j) else {
                continue;
            };
            let Some(near) = Near::build_map(m, &edge.pts, 1.0) else {
                continue;
            };
            let mut seq: Vec<([f64; 3], bool, bool, f64)> = Vec::new();
            for seg in edge.pts.windows(2) {
                let seg_m = chord(seg[0], seg[1]) * planet / VPM;
                let n = (seg_m / 0.5).ceil().max(1.0) as usize;
                for k in 0..n {
                    let t = k as f64 / n as f64;
                    let dir = norm(add(seg[0], mul(sub(seg[1], seg[0]), t)));
                    let (_, at) = edge.nearest(dir, planet);
                    let hw = edge.hw[0] + (edge.hw[1] - edge.hw[0]) * at;
                    let level = edge.level_at(at) / VPM;
                    if hw < 1.0 || level < 1.0 {
                        continue;
                    }
                    let elev = m.fields_at_map(dir).elevation;
                    let sh = near.shape(dir, elev, 0.0, 1.0);
                    let ground = (elev + sh.offset) / VPM;
                    let wet = sh.water > elev + sh.offset;
                    let fall = real_fall(&near, dir);
                    samples += 1;
                    on_real_fall += usize::from(fall);
                    if !wet {
                        dry += 1;
                    }
                    seq.push((dir, wet, fall, ground));
                }
            }
            let mut a = 0;
            while a < seq.len() {
                if seq[a].1 {
                    a += 1;
                    continue;
                }
                let mut b = a;
                while b < seq.len() && !seq[b].1 {
                    b += 1;
                }
                let falls = seq[a..b].iter().any(|x| x.2);
                if a > 0 && b < seq.len() && !falls {
                    under_two_runs += 1;
                    let (dir, _, _, _) = seq[(a + b) / 2];
                    let (_, at) = edge.nearest(dir, planet);
                    let hw = edge.hw[0] + (edge.hw[1] - edge.hw[0]) * at;
                    let tan = edge.tangent_at(dir);
                    let side = norm(cross(dir, tan));
                    let (mut wetx, mut total) = (0usize, 0usize);
                    let steps = ((2.0 * hw) / 0.25).ceil() as i32;
                    for z in 0..=steps {
                        let x = -hw + f64::from(z) * 0.25;
                        let d = norm(add(dir, mul(side, x * VPM / planet)));
                        let el = m.fields_at_map(d).elevation;
                        let sh = near.shape(d, el, 0.0, 1.0);
                        total += 1;
                        if sh.water > el + sh.offset {
                            wetx += 1;
                        }
                    }
                    if wetx == 0 {
                        full_dry_under_two += 1;
                    }
                    assert!(
                        wetx > 0,
                        "face {f} texel ({i},{j}): channel dry across its full width ({total}) at a step under 2 m"
                    );
                }
                a = b;
            }
        }
        eprintln!(
            "dry lip walk: {samples} samples ({on_real_fall} at real >2 m falls), {dry} dry; {under_two_runs} under-2 m gaps with water both sides, {full_dry_under_two} dry across the full width"
        );
        assert!(samples > 250_000, "{samples}");
        assert_eq!((dry, under_two_runs, full_dry_under_two), (0, 0, 0));
        // The walk covers real falls, so the curtain is what keeps them wet.
        assert!(on_real_fall > 100, "{on_real_fall}");
    }

    /// At a junction step under [`LEDGE`] a dry lip gets a wet film 0.12 m over the lowered ground
    /// (0.09 m over the lip's original ground, above every channel's level), so `Near::bounds`'
    /// water must cover it and `air_below` must never prove a brick over it air (#382 review).
    /// Walk the river centrelines as `no_channel_is_dry_across_its_full_width_at_a_step_under_two_metres`
    /// does and sample the wet points at junction steps under `LEDGE`.
    #[test]
    fn the_film_at_a_junction_step_under_two_metres_is_in_the_water_bound_and_never_proven_air() {
        use crate::planet::Planet;
        use brick_store::VoxelCoord;
        let m = map();
        let planet = Planet::new(WorldMap::with_radius(
            0xB4A7_A9AC,
            TEST_MAP_SIZE,
            TEST_RADIUS,
        ));
        let radius = f64::from(m.radius());
        let sea = planet.sea_radius();
        let reach = REACH * VPM / radius;
        let edge_of = |f: usize, i: u32, j: u32| -> Option<Edge> {
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let node = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let near = Near::build_map(m, &[node], 1.0)?;
            near.edges
                .iter()
                .find(|e| chord(e.pts[0], node) < 1e-9)
                .cloned()
        };
        let (mut steps, mut film, mut proven_air) = (0usize, 0usize, 0usize);
        for (f, i, j) in river_texels(threshold_code(area())).into_iter().step_by(11) {
            let Some(edge) = edge_of(f, i, j) else {
                continue;
            };
            let Some(near) = Near::build_map(m, &edge.pts, 1.0) else {
                continue;
            };
            for seg in edge.pts.windows(2) {
                let seg_m = chord(seg[0], seg[1]) * radius / VPM;
                let n = (seg_m / 0.5).ceil().max(1.0) as usize;
                for k in 0..n {
                    let t = k as f64 / n as f64;
                    let dir = norm(add(seg[0], mul(sub(seg[1], seg[0]), t)));
                    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
                    for e in &near.edges {
                        if chord(dir, e.centre) > e.radius + reach {
                            continue;
                        }
                        let (s, at) = e.nearest(dir, radius);
                        let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * at;
                        if s < 3.0 * hw + 10.0 {
                            let w = e.level_at(at) / VPM;
                            low = low.min(w);
                            high = high.max(w);
                        }
                    }
                    let span = high - low;
                    if !(span > 0.0 && span <= LEDGE) {
                        continue;
                    }
                    let elev = m.fields_at_map(dir).elevation;
                    let relief = near.shape(dir, elev, 0.0, 1.0);
                    if !relief.water.is_finite() {
                        continue;
                    }
                    steps += 1;
                    let bounds = near.bounds(std::slice::from_ref(&dir), (elev, elev), (0.0, 0.0));
                    assert!(
                        relief.water <= bounds.water + 1e-6,
                        "{f} {i} {j}: relief water {} over the bound {} (ground {}, elev {elev}, offset {}, bounds high {} low {}; levels {low}..{high})",
                        relief.water,
                        bounds.water,
                        elev + relief.offset,
                        relief.offset,
                        bounds.high,
                        bounds.low,
                    );
                    if (relief.water - (elev + relief.offset) - 0.12 * VPM).abs() < 1e-6 {
                        film += 1;
                    }
                    // Every Voxel from the ground to the surface at the lip, at every level's
                    // brick over it: a brick `air_below` proves air must be air all the way down.
                    let ground = elev + relief.offset;
                    let lo = (sea + ground).floor() as i32 - 1;
                    let hi = (sea + relief.water).ceil() as i32 + 1;
                    for r in lo..=hi {
                        let rad = f64::from(r);
                        let v = VoxelCoord(std::array::from_fn(|a| (dir[a] * rad).round() as i32));
                        let mut coord = v.brick();
                        for level in 0..=3 {
                            if planet.air_below(level, coord) {
                                proven_air += 1;
                                assert!(
                                    planet.voxel(v).is_none(),
                                    "{f} {i} {j}: level {level} {coord:?} is proven air over \
                                     Voxel {v:?} ({:?}) at a junction lip (relief water {})",
                                    planet.voxel(v),
                                    relief.water
                                );
                            }
                            coord = coord.parent();
                        }
                    }
                }
            }
        }
        eprintln!(
            "junction steps under LEDGE: {steps} wet points, {film} films, {proven_air} air-below checks"
        );
        assert!(steps > 0, "no wet junction step under LEDGE");
        assert!(
            film > 0,
            "no junction lip film in the walk ({steps} wet points)"
        );
    }

    /// A junction ledge at or over [`LEDGE`] among the rivers, with the `Near` built at its
    /// shared node, the higher and lower edge indices in it, their levels there in metres and
    /// the two half-widths there.
    struct Drop {
        near: Near,
        hi: usize,
        lo: usize,
        hi_m: f64,
        lo_m: f64,
        node: [f64; 3],
        hi_hw: f64,
        lo_hw: f64,
    }

    fn junction_drops(limit: usize) -> Vec<Drop> {
        let m = map();
        let mut seen: Vec<(usize, i32, i32)> = Vec::new();
        let mut out = Vec::new();
        for (f, i, j) in river_texels(threshold_code(area())).into_iter().step_by(5) {
            if out.len() >= limit {
                break;
            }
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let start = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let Some(n0) = Near::build_map(m, &[start], 1.0) else {
                continue;
            };
            let Some(e) = n0.edges.iter().find(|e| chord(e.pts[0], start) < 1e-9) else {
                continue;
            };
            let end = e.pts[PARTS];
            let Some(near) = Near::build_map(m, &[end], 1.0) else {
                continue;
            };
            'pairs: for a in 0..near.edges.len() {
                for b in a + 1..near.edges.len() {
                    let ea = &near.edges[a];
                    let eb = &near.edges[b];
                    let mut shared: Option<(usize, usize, [f64; 3])> = None;
                    for (ia, pa) in [(0usize, ea.pts[0]), (PARTS, ea.pts[PARTS])] {
                        for (ib, pb) in [(0usize, eb.pts[0]), (PARTS, eb.pts[PARTS])] {
                            if chord(pa, pb) < 1e-9 {
                                shared = Some((ia, ib, pa));
                            }
                        }
                    }
                    let Some((ia, ib, node)) = shared else {
                        continue;
                    };
                    let ta = if ia == 0 { 0.0 } else { 1.0 };
                    let tb = if ib == 0 { 0.0 } else { 1.0 };
                    let la = ea.level_at(ta) / VPM;
                    let lb = eb.level_at(tb) / VPM;
                    if (la - lb).abs() <= LEDGE || la.min(lb) < 2.0 {
                        continue;
                    }
                    let (hf, hx, hy) = m.position_of(node);
                    let key = (hf, hx.round() as i32, hy.round() as i32);
                    if seen.contains(&key) {
                        continue 'pairs;
                    }
                    seen.push(key);
                    let ha = if ia == 0 { ea.hw[0] } else { ea.hw[1] };
                    let hb = if ib == 0 { eb.hw[0] } else { eb.hw[1] };
                    let (hi, lo, hi_m, lo_m, hi_hw, lo_hw) = if la > lb {
                        (a, b, la, lb, ha, hb)
                    } else {
                        (b, a, lb, la, hb, ha)
                    };
                    out.push(Drop {
                        near: near.clone(),
                        hi,
                        lo,
                        hi_m,
                        lo_m,
                        node,
                        hi_hw,
                        lo_hw,
                    });
                    break 'pairs;
                }
            }
        }
        out
    }

    /// Walk the lower channel of a drop from the shared node along its spline to `limit`
    /// metres, calling `f` with each direction and the distance walked.
    fn walk_lower(drop: &Drop, limit: f64, f: impl FnMut([f64; 3], f64)) {
        walk_lower_by(drop, limit, 0.25, f);
    }

    /// [`walk_lower`] in steps of `step` metres at most.
    fn walk_lower_by(drop: &Drop, limit: f64, step: f64, mut f: impl FnMut([f64; 3], f64)) {
        let m = map();
        let metres = f64::from(m.radius()) / VPM;
        let l = &drop.near.edges[drop.lo];
        let mut pts = l.pts.to_vec();
        if chord(pts[0], drop.node) > 1e-9 {
            pts.reverse();
        }
        let mut walked = 0.0;
        let mut dir = pts[0];
        f(dir, 0.0);
        'segs: for seg in pts.windows(2) {
            let seg_m = chord(seg[0], seg[1]) * metres;
            let n = (seg_m / step).ceil().max(1.0) as usize;
            for k in 1..=n {
                walked += seg_m / n as f64;
                if walked > limit {
                    break 'segs;
                }
                let t = k as f64 / n as f64;
                dir = norm(add(seg[0], mul(sub(seg[1], seg[0]), t)));
                f(dir, walked);
            }
        }
    }

    /// The distance from `dir` to the higher river of a drop and its half-width there, in metres:
    /// to whichever of its segments near the lip has its bank closest, not only the one the drop
    /// was found on.
    fn from_the_higher(drop: &Drop, dir: [f64; 3]) -> (f64, f64) {
        let h = &drop.near.edges[drop.hi];
        let (_, t_q) = h.nearest(dir, drop.near.planet);
        let level = h.level_at(t_q);
        let mut best = (f64::INFINITY, 0.0);
        for e in &drop.near.edges {
            let (s, t) = e.nearest(dir, drop.near.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if (e.level_at(t) - level).abs() < 1.0 && s - hw < best.0 - best.1 {
                best = (s, hw);
            }
        }
        best
    }

    /// The highest normal channel water at `dir`, in Voxels above sea level: only channels
    /// whose true half-width holds the point, as the channels' own surfaces are filled.
    fn normal_water(near: &Near, dir: [f64; 3]) -> f64 {
        let mut w = f64::NEG_INFINITY;
        for e in &near.edges {
            let (s, t) = e.nearest(dir, near.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if s < hw {
                w = w.max(e.level_at(t));
            }
        }
        for &(c, level) in &near.lakes {
            if chord(dir, c) < LAKE_REACH * near.texel_chord {
                w = w.max(level);
            }
        }
        w
    }

    /// The curtain has no holes seen from in front (#370): of two Voxel columns next to each other
    /// down a fall's face, the one with the lower ground has water up to the other's ground, so no
    /// rock shows between them.
    #[test]
    fn the_curtain_of_a_junction_drop_shows_no_rock_between_neighbouring_columns() {
        let m = map();
        let planet = f64::from(m.radius());
        let (mut pairs, mut open, mut worst) = (0, 0, 0.0f64);
        for drop in junction_drops(6).iter().filter(|d| d.near.lakes.is_empty()) {
            let h = &drop.near.edges[drop.hi];
            let l = &drop.near.edges[drop.lo];
            // The column before: its ground, its water and whether it is on the face.
            let mut last: Option<(f64, f64, bool)> = None;
            walk_lower_by(drop, REACH.min(60.0), 1.0 / VPM, |dir, _| {
                let (_, t_q) = h.nearest(dir, planet);
                let (s_q, hw_q) = from_the_higher(drop, dir);
                let (s_r, t_r) = l.nearest(dir, planet);
                let hw_r = l.hw[0] + (l.hw[1] - l.hw[0]) * t_r;
                let q_w = h.level_at(t_q);
                let r_w = l.level_at(t_r);
                let ease = (0.4 * (q_w / VPM - (r_w / VPM - depth(hw_r)))).max(2.0);
                if q_w - r_w <= LEDGE * VPM || s_q > hw_q + ease || s_r > hw_q {
                    last = None;
                    return;
                }
                let near = Near::build_map(m, &[dir], 1.0).expect("a near at a drop walk point");
                let elev = m.fields_at_map(dir).elevation;
                let sh = near.shape(dir, elev, 0.0, 1.0);
                let ground = elev + sh.offset;
                let face = ground > r_w + 1.0 && ground < q_w - 0.02 * VPM;
                if let Some((g, w, was)) = last {
                    let (top, low_water, on_face) = if g > ground {
                        (g, sh.water, was)
                    } else {
                        (ground, w, face)
                    };
                    if on_face {
                        pairs += 1;
                        let gap = top - low_water;
                        if gap > 1e-3 {
                            open += 1;
                            worst = worst.max(gap);
                        }
                    }
                }
                last = Some((ground, sh.water, face));
            });
        }
        assert!(pairs > 100, "{pairs} column pairs on a face");
        assert_eq!(
            open, 0,
            "{open} of {pairs} column pairs show rock, up to {worst:.2} Voxels"
        );
    }

    /// A drop where two rivers meet throws spray as a steep reach does (#371): each junction
    /// drop of [`MIST_FALL_DROP_M`] or more on the test Planet has a foot by it, but where the
    /// walk finds no face, ice covers it or a lake holds it. A junction's foot is at the surface
    /// of open water (not in rock, not under water), and no two feet are one fall's.
    #[test]
    fn a_drop_where_two_rivers_meet_has_a_mist_foot() {
        let m = map();
        let planet = f64::from(m.radius());
        let feet = crate::rivers::mist_falls(m, machine::threads());
        let apart = |a: [f64; 3], b: [f64; 3]| {
            (0..3)
                .map(|k| (a[k] - b[k]) * (a[k] - b[k]))
                .sum::<f64>()
                .sqrt()
                / VPM
        };
        let (mut drops, mut listed) = (0, 0);
        for drop in junction_drops(usize::MAX) {
            if drop.hi_m - drop.lo_m < brick_store::MIST_FALL_DROP_M + 1.0
                || !drop.near.lakes.is_empty()
            {
                continue;
            }
            let up = m.warp().inverse_direction(drop.node, 1.0);
            if m.fields_at(up).ice > drop.lo_m * VPM {
                continue;
            }
            drops += 1;
            let at = up.map(|c| c * (planet + drop.lo_m * VPM));
            if feet.iter().any(|foot| apart(foot.at, at) < 60.0) {
                listed += 1;
            }
        }
        assert!(drops > 0, "no junction drop on the test Planet");
        assert!(
            listed * 10 >= drops * 9,
            "{listed} of {drops} junction drops have a foot"
        );
        // The junctions' own feet, those that the runs do not have.
        let runs = crate::rivers::falls::run_feet(m, machine::threads());
        let others = &feet[runs.len()..];
        assert!(!others.is_empty(), "no foot from a junction drop");
        for foot in others {
            let out = foot.at.iter().map(|x| x * x).sum::<f64>().sqrt();
            let up = foot.at.map(|x| x / out);
            let mut cache = WarpCache::default();
            let dir = m.warped_direction(up, 1.0, &mut cache);
            let near = Near::build_map(m, &[dir], 1.0).expect("a river at a foot");
            let elevation = m.fields_at_map(dir).elevation;
            let shaped = near.shape_cached(dir, elevation, 0.0, 1.0, &mut cache);
            let level = out - planet;
            assert!(
                (shaped.water - level).abs() < 0.5 * VPM && elevation + shaped.offset < level,
                "water {} and ground {} at a foot at {level}",
                shaped.water,
                elevation + shaped.offset
            );
            assert!(
                feet.iter()
                    .filter(|other| apart(other.at, foot.at) < 20.0)
                    .count()
                    == 1,
                "two feet for one fall"
            );
        }
    }

    /// The fall close by at 20.813 N 51.153 E on the home Planet drops 25 m where two rivers meet,
    /// with no steep reach: its foot is listed, in the pool (#371).
    #[test]
    #[ignore = "slow without a cached map: builds the full-size world map, minutes"]
    // The platform's trig is fine to name a place to look at: nothing is made from it.
    #[allow(clippy::disallowed_methods)]
    fn the_junction_drop_by_the_home_planets_near_fall_has_a_mist_foot() {
        use crate::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, cache};
        let dir = cache::default_dir();
        let m = cache::load_or_build(
            dir.as_deref(),
            0xB4A7_A9AC,
            WORLD_MAP_SIZE,
            WORLD_RADIUS,
            machine::threads(),
        )
        .map;
        let started = std::time::Instant::now();
        let runs = crate::rivers::falls::run_feet(&m, machine::threads());
        let runs_took = started.elapsed();
        let feet = crate::rivers::mist_falls(&m, machine::threads());
        eprintln!(
            "{} feet of runs in {runs_took:.2?}, {} of junctions, {:.2?} for the list on {} threads",
            runs.len(),
            feet.len() - runs.len(),
            started.elapsed() - runs_took,
            machine::threads()
        );
        let (lat, lon) = (20.813_337_f64.to_radians(), 51.153_423_f64.to_radians());
        let place = [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()]
            .map(|c| c * (f64::from(m.radius()) + 1394.0 * VPM));
        let near: Vec<_> = feet[runs.len()..]
            .iter()
            .filter(|foot| {
                (0..3)
                    .map(|k| (foot.at[k] - place[k]) * (foot.at[k] - place[k]))
                    .sum::<f64>()
                    .sqrt()
                    < 60.0 * VPM
            })
            .collect();
        eprintln!("by the near fall: {near:?}");
        assert_eq!(near.len(), 1, "one junction foot by the near fall");
        assert!(near[0].drop_m > 20.0, "{}", near[0].drop_m);
    }

    /// The reaches of tall falls are routed the same at 1, 4 and all threads, and every river
    /// there comes to an end going down: no river is routed round in a ring (#370).
    #[test]
    fn tall_falls_are_routed_the_same_at_any_thread_count() {
        let m = map();
        let routes = crate::rivers::FallRoutes::build(m, 1);
        for threads in [4, machine::threads()] {
            assert!(
                routes == crate::rivers::FallRoutes::build(m, threads),
                "{threads}"
            );
        }
        // The falls listed for their spray: some, the same at any thread count, each with a
        // mist at least as big as a small fall's, no two in one place and none under a
        // Glacier's ice.
        let great = crate::rivers::mist_falls(m, 1);
        for threads in [4, machine::threads()] {
            assert!(great == crate::rivers::mist_falls(m, threads), "{threads}");
        }
        assert!(!great.is_empty(), "no great fall");
        assert!(
            great.iter().all(|g| g.size[0] >= brick_store::MIST_SIZE[0]
                && g.size[1] >= brick_store::MIST_SIZE[1])
        );
        let mut places = std::collections::BTreeSet::new();
        let planet = f64::from(m.radius());
        for fall in &great {
            let at = fall.at.map(f64::from);
            let out = at.iter().map(|x| x * x).sum::<f64>().sqrt();
            let height = out - planet;
            assert!(
                places.insert(at.map(|x| x.round() as i64)),
                "two feet at {at:?}"
            );
            let ice = m.fields_at(at.map(|x| x / out)).ice;
            assert!(ice <= height + 1.0, "a foot under {ice} of ice at {height}");
        }
        let (rerouted, undrawn) = routes.counts();
        assert!(rerouted > 0 && undrawn > 0, "{rerouted} {undrawn}");
        // No strip of water from nothing on a hillside: a river that nothing runs into and that
        // is one reach long is on nearly flat ground.
        let bits = m.river_bits();
        let is_river = |(f, i, j): (usize, u32, u32)| {
            let at = m.index_of(f, i, j);
            bits[at as usize / 64] >> (at % 64) & 1 != 0
        };
        let drawn: Vec<_> = (0..(bits.len() * 64) as u32)
            .filter(|&at| bits[at as usize / 64] >> (at % 64) & 1 != 0)
            .filter_map(|at| {
                let from = m.texel_of(at);
                routes.receiver(m, from).map(|to| (from, to))
            })
            .collect();
        let fed: std::collections::BTreeSet<_> = drawn.iter().map(|&(_, to)| to).collect();
        for &(at, to) in &drawn {
            if fed.contains(&at) || is_river(to) {
                continue;
            }
            let steep = crate::rivers::falls::slope(m, m.index_of(at.0, at.1, at.2));
            assert!(
                steep.is_none_or(|s| s <= crate::rivers::falls::LONE_SLOPE),
                "a lone reach from {at:?} on a slope of {steep:?}"
            );
        }
        for mut at in river_texels(threshold_code(area())) {
            let mut steps = 0;
            while let Some(next) = routes.receiver(m, at) {
                at = next;
                steps += 1;
                assert!(steps < 10_000, "a ring at {at:?}");
            }
        }
    }

    /// Every column of a tall fall from its lip to its foot is covered (#370): walking each
    /// reach's centreline, and lines beside it, a Voxel at a time, the column has water over its
    /// ground and of two neighbours the one with the lower ground has water up to the other's, so
    /// no rock shows between them; the columns are the same at 1, 4 and all threads.
    #[test]
    fn each_column_of_a_tall_fall_is_covered_from_lip_to_foot() {
        let m = map();
        let planet = f64::from(m.radius());
        let tall: Vec<(usize, u32, u32)> = river_texels(threshold_code(area()))
            .into_iter()
            .filter(|&at| m.falls().tall(m, at) && m.falls().receiver(m, at).is_some())
            .collect();
        assert!(tall.len() >= 20, "{} tall reaches", tall.len());
        // The columns of each reach: along lines a third of the channel apart.
        let columns = |&(f, i, j): &(usize, u32, u32)| -> Vec<Vec<(f64, f64)>> {
            let (jx, jy) = jitter_of(m.seed(), f, i, j, 0);
            let start = m.node_of(f, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER);
            let near = near_at(start, 1.0).expect("a river at its own node");
            let Some(edge) = near.edges.iter().find(|e| chord(e.pts[0], start) < 1e-9) else {
                return Vec::new();
            };
            let near = Near::build_map(m, &edge.pts, 1.0).expect("a river along its own reach");
            let hw = edge.hw[0].min(edge.hw[1]);
            [-0.6, -0.3, 0.0, 0.3, 0.6]
                .iter()
                .map(|across| {
                    let off = across * hw * VPM / planet;
                    let mut dirs: Vec<[f64; 3]> = Vec::new();
                    for seg in edge.pts.windows(2) {
                        let side = norm(cross(seg[0], sub(seg[1], seg[0])));
                        let n = (chord(seg[0], seg[1]) * planet).ceil().max(1.0) as usize;
                        for k in 0..n {
                            let t = k as f64 / n as f64;
                            let on = norm(add(seg[0], mul(sub(seg[1], seg[0]), t)));
                            let dir = norm(add(on, mul(side, off)));
                            // Beside a bend the line jumps at the joint between two stretches:
                            // the columns it jumps over are walked too.
                            if let Some(&last) = dirs.last() {
                                let gap = (chord(last, dir) * planet).ceil() as usize;
                                for g in 1..gap {
                                    let share = g as f64 / gap as f64;
                                    dirs.push(norm(add(last, mul(sub(dir, last), share))));
                                }
                            }
                            dirs.push(dir);
                        }
                    }
                    dirs.into_iter()
                        .map(|dir| {
                            let (elev, shape) = shaped(&near, dir, 1.0);
                            (elev + shape.offset, shape.water)
                        })
                        .collect()
                })
                .collect()
        };
        let lines = machine::par_map(&tall, 1, 1, columns);
        for threads in [4, machine::threads()] {
            let again = machine::par_map(&tall, 1, threads, columns);
            let bits = |l: &[Vec<Vec<(f64, f64)>>]| {
                l.iter()
                    .flatten()
                    .flatten()
                    .map(|&(g, w)| (g.to_bits(), w.to_bits()))
                    .collect::<Vec<_>>()
            };
            assert!(bits(&lines) == bits(&again), "{threads} threads differ");
        }
        let (mut pairs, mut dry, mut open, mut worst) = (0, 0, 0, 0.0f64);
        let mut first = String::new();
        for (reach, at) in lines.iter().zip(&tall) {
            for line in reach {
                for two in line.windows(2) {
                    let ((g0, w0), (g1, w1)) = (two[0], two[1]);
                    // Under the sea the sea covers it.
                    if g0 <= 0.0 || g1 <= 0.0 {
                        continue;
                    }
                    pairs += 1;
                    if w0 <= g0 {
                        dry += 1;
                        if first.is_empty() {
                            first = format!("dry {at:?}: ground {g0:.1}, water {w0:.1}");
                        }
                        continue;
                    }
                    let (top, low) = if g0 > g1 { (g0, w1) } else { (g1, w0) };
                    if top - low > 1e-3 {
                        open += 1;
                        worst = worst.max(top - low);
                    }
                }
            }
        }
        eprintln!("{} reaches, {pairs} pairs", tall.len());
        assert!(pairs > 100_000, "{pairs} column pairs");
        assert_eq!(
            (dry, open),
            (0, 0),
            "of {pairs} column pairs {dry} are dry and {open} show rock, up to {worst:.1} Voxels; {first}"
        );
    }

    /// Every junction ledge at or over [`LEDGE`] has a continuous curtain of water down its
    /// face, from the upper water to the lower water: walking the lower channel from the shared
    /// node over the higher channel's cap reach, every point is wet (its channel or the
    /// curtain), the face above the lower water where no channel covers carries a sheet of
    /// `min(upper water, ground + CURTAIN)` no thicker than [`CURTAIN`] Voxels, and the sheet
    /// is as wide as the higher river's half-width across the face.
    #[test]
    fn each_junction_drop_has_a_continuous_curtain_from_the_lip_to_the_foot() {
        let m = map();
        let planet = f64::from(m.radius());
        let drops = junction_drops(6);
        assert!(drops.len() >= 4, "{} drops found", drops.len());
        let (mut drops_checked, mut face_points, mut full) = (0, 0, 0);
        let (mut width_checked, mut outside_checked) = (0, 0);
        for (di, drop) in drops.iter().enumerate() {
            let h = &drop.near.edges[drop.hi];
            let l = &drop.near.edges[drop.lo];
            let mut here_face = 0;
            let mut here_full = 0;
            let mut width_pts: Vec<[f64; 3]> = Vec::new();
            let mut in_reach = 0;
            walk_lower(drop, REACH.min(60.0), |dir, walked| {
                // Distances from the two channels of the drop, and the cap's reach at the point.
                let (_, t_q) = h.nearest(dir, planet);
                let (s_q, hw_q) = from_the_higher(drop, dir);
                let (s_r, t_r) = l.nearest(dir, planet);
                let hw_r = l.hw[0] + (l.hw[1] - l.hw[0]) * t_r;
                let q_w = h.level_at(t_q) / VPM;
                let r_w = l.level_at(t_r) / VPM;
                let bed_r = r_w - depth(hw_r);
                let ease = (0.4 * (q_w - bed_r)).max(2.0);
                let reach = hw_q + ease;
                if q_w - r_w <= LEDGE || s_q > reach || s_r > hw_q {
                    return;
                }
                in_reach += 1;
                let Some(near) = Near::build_map(m, &[dir], 1.0) else {
                    panic!("no near at a drop walk point");
                };
                let elev = m.fields_at_map(dir).elevation;
                let sh = near.shape(dir, elev, 0.0, 1.0);
                let ground = elev + sh.offset;
                let normal = normal_water(&near, dir);
                // Every point over the drop's face reach is wet: the upper channel, the
                // curtain, another channel, or the lower water at its foot.
                assert!(
                    sh.water >= ground - 1e-6,
                    "dry centreline at drop {di} at {walked:.2} m (ground {ground:.2}, water {:.2}, normal {normal:.2}, low {:.2}, high {:.2}, s_q {s_q:.2} reach {reach:.2})",
                    sh.water,
                    r_w * VPM,
                    q_w * VPM
                );
                let on_face = sh.water > ground + 1e-6
                    && normal <= ground + 1e-6
                    && ground > r_w * VPM + 0.05 * VPM
                    && ground < q_w * VPM - 0.02 * VPM;
                if on_face {
                    let thick = sh.water - ground;
                    // The higher river's own segments near the lip may stand a fraction of a Voxel
                    // over the one followed here, and the sheet is capped at the highest.
                    let upper = near
                        .edges
                        .iter()
                        .map(|e| e.level_at(e.nearest(dir, planet).1))
                        .filter(|w| (w - q_w * VPM).abs() < 1.0)
                        .fold(q_w * VPM, f64::max);
                    let expected = upper.min(ground + CURTAIN);
                    // A Glacier's ice lying on the face, however thin, leaves no curtain over it.
                    let iced = sh.under_ice(ground + 1.0, elev);
                    assert!(
                        iced.water <= ground + 1.0,
                        "curtain through a Glacier at drop {di} at {walked:.2} m: water {:.2} over ice {:.2}",
                        iced.water,
                        ground + 1.0
                    );
                    assert!(
                        (sh.water - expected).abs() <= 1e-4 * VPM,
                        "curtain at drop {di} at {walked:.2} m: water {:.3} not min(high {:.1}, ground {ground:.2} + {CURTAIN}) = {expected:.3}",
                        sh.water,
                        q_w * VPM
                    );
                    assert!(
                        thick > 0.0 && thick <= CURTAIN + 1e-3,
                        "curtain {thick:.3} Voxels thick over the face (ground {ground:.2}, water {:.2})",
                        sh.water
                    );
                    here_face += 1;
                    face_points += 1;
                    if thick > 0.8 * CURTAIN {
                        here_full += 1;
                        full += 1;
                        if width_pts.len() < 2 && ground > r_w * VPM + 0.5 * VPM {
                            width_pts.push(dir);
                        }
                    }
                }
            });
            assert!(
                in_reach > 4,
                "drop {di}: only {in_reach} points over its face reach"
            );
            // A drop from a lake's outlet lies under the lake's own water over its face, so
            // there is no dry face to curtain; every other drop has one.
            if drop.near.lakes.is_empty() {
                assert!(
                    here_face > 0,
                    "drop {di} with no face above its lower water (high {:.2} m, low {:.2} m, widths {:.2}/{:.2} m)",
                    drop.hi_m,
                    drop.lo_m,
                    drop.hi_hw,
                    drop.lo_hw
                );
                assert!(
                    here_full > 0,
                    "drop {di}: no full-thickness curtain point ({here_face} face points)"
                );
            }
            drop_checked_assert(drop);
            drops_checked += 1;
            let metres = planet / VPM;
            for dir in width_pts {
                let tan = l.tangent_at(dir);
                let side = norm(cross(dir, tan));
                let (sq0, tq0) = h.nearest(dir, planet);
                let hw_q = h.hw[0] + (h.hw[1] - h.hw[0]) * tq0;
                let _ = sq0;
                // Across the face within the higher river's width: the curtain is there.
                for k in -4..=4 {
                    let off = f64::from(k) / 4.0 * 0.8 * hw_q;
                    let q = norm(add(dir, mul(side, off / metres)));
                    let Some(near) = Near::build_map(m, &[q], 1.0) else {
                        continue;
                    };
                    let elev = m.fields_at_map(q).elevation;
                    let sh = near.shape(q, elev, 0.0, 1.0);
                    let ground = elev + sh.offset;
                    let normal = normal_water(&near, q);
                    let (_, t_l) = l.nearest(q, planet);
                    let r_w = l.level_at(t_l);
                    let (_, t_h) = h.nearest(q, planet);
                    let q_w = h.level_at(t_h);
                    let (s_h, hw_h) = from_the_higher(drop, q);
                    // Across a face that runs at a slant to the lower channel a point may leave
                    // the higher river's width and its ledge's ramp, where no curtain is due.
                    let under_the_lip = s_h <= hw_h + (q_w - r_w) / VPM / LEDGE_SLOPE;
                    if under_the_lip
                        && normal <= ground + 1e-6
                        && ground > r_w + 0.05 * VPM
                        && ground < q_w - 0.02 * VPM
                    {
                        let thick = sh.water - ground;
                        assert!(
                            thick > 0.0 && thick <= CURTAIN + 1e-3,
                            "width curtain at drop {di}, {off:.1} m across (half-width {:.1} m): thick {thick:.3}, ground {ground:.2}, water {:.2}",
                            drop.hi_hw,
                            sh.water
                        );
                        width_checked += 1;
                    }
                }
                // Just beyond the river's width at the lip there is no curtain.
                for sign in [-1.0, 1.0] {
                    let off = sign * (hw_q + 1.5);
                    let q = norm(add(dir, mul(side, off / metres)));
                    let Some(near) = Near::build_map(m, &[q], 1.0) else {
                        continue;
                    };
                    let elev = m.fields_at_map(q).elevation;
                    let sh = near.shape(q, elev, 0.0, 1.0);
                    let ground = elev + sh.offset;
                    let normal = normal_water(&near, q);
                    let (_, t_l) = l.nearest(q, planet);
                    let r_w = l.level_at(t_l);
                    let (_, t_h) = h.nearest(q, planet);
                    let q_w = h.level_at(t_h);
                    if normal <= ground + 1e-6
                        && ground > r_w + 0.1 * VPM
                        && ground < q_w - 0.1 * VPM
                    {
                        assert!(
                            sh.water <= ground + 1e-6,
                            "curtain beyond the river's width at drop {di} ({off:.1} m, half-width {:.1} m): water {:.2} over ground {ground:.2}",
                            drop.hi_hw,
                            sh.water
                        );
                        outside_checked += 1;
                    }
                }
            }
        }
        eprintln!(
            "{drops_checked} drops, {face_points} face points ({full} full curtain), {width_checked} width samples, {outside_checked} outside"
        );
        assert!(drops_checked >= 4, "{drops_checked}");
        assert!(full > 10, "{full} full-thickness face points");
        assert!(width_checked > 0, "no width checked");
        assert!(outside_checked > 0, "no outside checked");
    }

    /// The bounds hold over boxes near falls at levels 0 to 8: for every point of a box on a
    /// drop's face, the ground is within the bounds' lowest and highest, the water no higher
    /// than the bound's, and a wet point's water no lower than `water_low` (the reach's safe
    /// end). The face is sampled at Voxel sizes from level 0 to 8.
    #[test]
    fn the_bounds_hold_over_the_boxes_near_falls_at_levels_0_to_8() {
        let m = map();
        let planet = f64::from(m.radius());
        let metres = planet / VPM;
        let drops = junction_drops(6);
        assert!(drops.len() >= 4, "{} drops", drops.len());
        // One full-curtain face point of each drop (the drop's node if none is found).
        let mut centres: Vec<[f64; 3]> = Vec::new();
        for drop in &drops {
            let h = &drop.near.edges[drop.hi];
            let l = &drop.near.edges[drop.lo];
            let mut found = None;
            walk_lower(drop, REACH.min(60.0), |dir, _| {
                if found.is_some() {
                    return;
                }
                let (s_q, t_q) = h.nearest(dir, planet);
                let (_, t_r) = l.nearest(dir, planet);
                let hw_q = h.hw[0] + (h.hw[1] - h.hw[0]) * t_q;
                let hw_r = l.hw[0] + (l.hw[1] - l.hw[0]) * t_r;
                let q_w = h.level_at(t_q) / VPM;
                let r_w = l.level_at(t_r) / VPM;
                let ease = (0.4 * (q_w - (r_w - depth(hw_r)))).max(2.0);
                if q_w - r_w <= LEDGE || s_q > hw_q + ease {
                    return;
                }
                let Some(near) = Near::build_map(m, &[dir], 1.0) else {
                    return;
                };
                let elev = m.fields_at_map(dir).elevation;
                let sh = near.shape(dir, elev, 0.0, 1.0);
                let ground = elev + sh.offset;
                if sh.water - ground > 0.9 * CURTAIN
                    && normal_water(&near, dir) <= ground + 1e-6
                    && ground > r_w * VPM + 0.2 * VPM
                    && ground < q_w * VPM - 0.2 * VPM
                {
                    found = Some(dir);
                }
            });
            centres.push(found.unwrap_or(drop.node));
        }
        let (mut checked, mut wet, mut curtain) = (0, 0, 0);
        for dir in centres {
            let (t1, t2) = crate::planet::tangents(dir);
            for level in 0..=8usize {
                let size = f64::from(1u32 << level);
                // A box two bricks wide at this level about the face point.
                let width = 2.0 * 8.0 * size / VPM;
                let corners: Vec<[f64; 3]> = (0..8)
                    .map(|k| {
                        let (a, b) = ((k & 1) as f64 - 0.5, ((k >> 1) & 1) as f64 - 0.5);
                        norm(add(
                            dir,
                            add(mul(t1, a * width / metres), mul(t2, b * width / metres)),
                        ))
                    })
                    .collect();
                let Some(near) = Near::build_map(m, &corners, size) else {
                    continue;
                };
                let fields = m.field_range_map(&corners);
                let bounds = near.bounds(&corners, fields.elevation, (0.0, 0.0));
                if !bounds.reached {
                    continue;
                }
                for k in 0..=10 {
                    for l in 0..=10 {
                        let (a, b) = (f64::from(k) / 10.0 - 0.5, f64::from(l) / 10.0 - 0.5);
                        let p = norm(add(
                            dir,
                            add(mul(t1, a * width / metres), mul(t2, b * width / metres)),
                        ));
                        let elevation = m.fields_at_map(p).elevation;
                        let sh = near.shape(p, elevation, 0.0, size);
                        let ground = elevation + sh.offset;
                        assert!(
                            ground >= elevation.min(bounds.low) - 1e-5
                                && ground <= elevation.max(bounds.high) + 1e-5,
                            "level {level}: ground {ground} not in {} {} of {elevation}",
                            bounds.low,
                            bounds.high
                        );
                        if sh.water.is_finite() {
                            wet += 1;
                            assert!(
                                sh.water <= bounds.water + 1e-5,
                                "level {level}: water {} over bound {}",
                                sh.water,
                                bounds.water
                            );
                            assert!(
                                sh.water >= bounds.water_low - 1e-5,
                                "level {level}: water {} under water_low {}",
                                sh.water,
                                bounds.water_low
                            );
                            if sh.water - ground > 0.5 && sh.water - ground <= CURTAIN + 1e-3 {
                                let normal = normal_water(&near, p);
                                if normal <= ground + 1e-5 {
                                    curtain += 1;
                                }
                            }
                        }
                        checked += 1;
                    }
                }
            }
        }
        eprintln!("fall bounds: {checked} points, {wet} wet, {curtain} curtain");
        assert!(checked > 2000, "{checked}");
        assert!(wet > 100, "{wet} wet");
        assert!(curtain > 0, "no curtain point in the fall bounds boxes");
    }

    /// A brick that holds the curtain's water is a river with the fall flag: the face's middle
    /// (where `water_entry` asks `WaterAt`) is a fall's river at each drop.
    #[test]
    fn curtain_bricks_have_a_fall_entry() {
        let m = map();
        let radius = f64::from(m.radius());
        let planet = radius;
        let drops = junction_drops(6);
        let mut found = 0;
        for drop in &drops {
            let h = &drop.near.edges[drop.hi];
            let l = &drop.near.edges[drop.lo];
            let mut face = None;
            walk_lower(drop, 60.0, |dir, _| {
                if face.is_some() {
                    return;
                }
                let (s_q, t_q) = h.nearest(dir, planet);
                let hw_q = h.hw[0] + (h.hw[1] - h.hw[0]) * t_q;
                let (_, t_r) = l.nearest(dir, planet);
                let hw_r = l.hw[0] + (l.hw[1] - l.hw[0]) * t_r;
                let q_w = h.level_at(t_q) / VPM;
                let r_w = l.level_at(t_r) / VPM;
                let ease = (0.4 * (q_w - (r_w - depth(hw_r)))).max(2.0);
                if q_w - r_w <= LEDGE || s_q > hw_q + ease {
                    return;
                }
                let Some(near) = Near::build_map(m, &[dir], 1.0) else {
                    return;
                };
                let elev = m.fields_at_map(dir).elevation;
                let sh = near.shape(dir, elev, 0.0, 1.0);
                let ground = elev + sh.offset;
                if sh.water - ground > 0.9 * CURTAIN
                    && normal_water(&near, dir) <= ground + 1e-6
                    && ground > r_w * VPM + 0.2 * VPM
                    && ground < q_w * VPM - 0.2 * VPM
                {
                    face = Some(dir);
                }
            });
            let Some(dir) = face else { continue };
            let near = Near::build_map(m, &[dir], 1.0).unwrap();
            let Some(WaterAt::River { fall, .. }) = near.water_at(dir, 1.0) else {
                panic!("no river at a curtain face point");
            };
            assert!(fall, "curtain brick entry has no fall flag");
            found += 1;
        }
        assert!(found >= 2, "{found} curtain face bricks with a fall flag");
    }

    fn drop_checked_assert(drop: &Drop) {
        let l = &drop.near.edges[drop.lo];
        let h = &drop.near.edges[drop.hi];
        assert!(l.hw[0] > 0.0 && l.hw[1] > 0.0 && h.hw[0] > 0.0 && h.hw[1] > 0.0);
        assert!(drop.hi_m > drop.lo_m + LEDGE);
    }

    /// A curtain follows the river's cutoff at coarse levels: it is drawn at a size exactly
    /// while both channels of the drop are drawn (each at least [`CUTOFF`] of a Voxel wide).
    #[test]
    fn a_coarse_curtain_is_drawn_exactly_while_the_river_is() {
        let m = map();
        let planet = f64::from(m.radius());
        let drops = junction_drops(4);
        assert!(drops.len() >= 3, "{} drops", drops.len());
        let (mut checked, mut drawn, mut clear) = (0, 0, 0);
        for (di, drop) in drops.iter().enumerate() {
            let h = &drop.near.edges[drop.hi];
            let l = &drop.near.edges[drop.lo];
            // Find a face point with the full curtain thickness and no normal water.
            let mut face = None;
            walk_lower(drop, 60.0, |dir, _| {
                if face.is_some() {
                    return;
                }
                let (s_q, t_q) = h.nearest(dir, planet);
                let (_, t_r) = l.nearest(dir, planet);
                let hw_q = h.hw[0] + (h.hw[1] - h.hw[0]) * t_q;
                let hw_r = l.hw[0] + (l.hw[1] - l.hw[0]) * t_r;
                let q_w = h.level_at(t_q) / VPM;
                let r_w = l.level_at(t_r) / VPM;
                let ease = (0.4 * (q_w - (r_w - depth(hw_r)))).max(2.0);
                if q_w - r_w <= LEDGE || s_q > hw_q + ease {
                    return;
                }
                let Some(near) = Near::build_map(m, &[dir], 1.0) else {
                    return;
                };
                let elev = m.fields_at_map(dir).elevation;
                let sh = near.shape(dir, elev, 0.0, 1.0);
                let ground = elev + sh.offset;
                if sh.water - ground > 0.9 * CURTAIN
                    && normal_water(&near, dir) <= ground + 1e-6
                    && ground > r_w * VPM + 0.5 * VPM
                    && ground < q_w * VPM - 0.5 * VPM
                {
                    face = Some(dir);
                }
            });
            let Some(dir) = face else {
                panic!("drop {di}: no full-curtain face point");
            };
            let elev = m.fields_at_map(dir).elevation;
            let (_, t_h) = h.nearest(dir, planet);
            let (_, t_l) = l.nearest(dir, planet);
            let hwh = h.hw[0] + (h.hw[1] - h.hw[0]) * t_h;
            let hwl = l.hw[0] + (l.hw[1] - l.hw[0]) * t_l;
            for level in [0usize, 1, 3, 5, 7, 8, 9, 10, 11, 13] {
                let size = f64::from(1u32 << level);
                let size_m = size / VPM;
                let drawn_h = 2.0 * hwh >= size_m * CUTOFF - 1e-9;
                let drawn_l = 2.0 * hwl >= size_m * CUTOFF - 1e-9;
                let want = drawn_h && drawn_l;
                let Some(near) = Near::build_map(m, &[dir], size) else {
                    assert!(
                        !want,
                        "drop {di} level {level} (size {size_m:.2} m): no near, but drawn {drawn_h}/{drawn_l}"
                    );
                    checked += 1;
                    clear += 1;
                    continue;
                };
                let sh = near.shape(dir, elev, 0.0, size);
                let ground = elev + sh.offset;
                let normal = normal_water_coarse(&near, dir, size_m);
                let thick = sh.water - ground;
                // The curtain is the water above any channel's own surface.
                let curtain = sh.water > normal + 1e-6 && thick > 0.05 && thick <= CURTAIN + 1e-3;
                assert_eq!(
                    curtain, want,
                    "drop {di} level {level} (size {size_m:.2} m), hw {hwh:.2}/{hwl:.2} m: curtain {curtain}, drawn {drawn_h}/{drawn_l}, thick {thick:.3} Voxels, ground {ground:.2}, water {:.2}, normal {normal:.2}",
                    sh.water
                );
                checked += 1;
                if curtain {
                    drawn += 1;
                } else {
                    clear += 1;
                }
            }
        }
        eprintln!("coarse curtain: {checked} checks, {drawn} drawn, {clear} clear");
        assert!(checked > 20, "{checked}");
        assert!(drawn > 0 && clear > 0, "{drawn} drawn, {clear} clear");
    }

    /// Normal channel water at `dir` for a coarse level of Voxels `size_m` wide: channels at
    /// least [`CUTOFF`] wide, inside their half-width (thickened as the shape carves them).
    fn normal_water_coarse(near: &Near, dir: [f64; 3], size_m: f64) -> f64 {
        let mut w = f64::NEG_INFINITY;
        for e in &near.edges {
            let (s, t) = e.nearest(dir, near.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            if 2.0 * hw < size_m * CUTOFF {
                continue;
            }
            if s < hw {
                w = w.max(e.level_at(t));
            }
        }
        w
    }
}
