//! Rivers and lakes, per brick (#292, `docs/terrain.md` "Rivers and lakes"): the channels that
//! the world map's routing says a brick has near it, carved into its Relief and filled with water,
//! and the water of the lakes. Nothing is stored below the map: a brick reads the texels around
//! it (the 5 by 5 around the one it is over, which holds every river edge that can reach it, see
//! [`REACH`]) and makes the channels from them, the same ones whichever brick, level, thread or
//! face asks.
//!
//! **A river edge** runs from the node of a texel that drains enough ([`THRESHOLD`]) to the node of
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
//! dips below the water beside the channel a lip holds the water.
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
//! **Bounds:** [`Near`] knows, for the edges and lakes that can reach a brick, the lowest the
//! ground can be, the highest, and the highest water ([`Near::low`], [`Near::high`],
//! [`Near::water`]), so the shortcuts of `planet` hold with a river near. A brick with none
//! near has no [`Near`] and costs the scan of the texels.
//!
//! The floats are `+ - * /` and `sqrt` only (ADR 0003), so the same on every machine.

use brick_store::VOXELS_PER_METRE as VPM;

use crate::hash;
use crate::world_map::{NO_LAKE, NO_RECEIVER, WorldMap};

/// The drainage code (16 times the log base 2 of the texels that drain through) from which a
/// texel's river is drawn: 128 texels, about 6.5 km², where a river is about 5 m wide.
pub(crate) const THRESHOLD: u8 = 112;
/// A river is drawn at a level while its width is at least this share of the level's Voxel.
pub(crate) const CUTOFF: f64 = 1.0 / 8.0;
/// Metres of width for each square root of a texel of drainage: about twice the prototype's.
const WIDTH: f64 = 0.45;
/// How far a node is moved from its texel's centre, as a share of a texel.
const JITTER: f64 = 0.2;
/// How much wider a river's mouth is at the sea than the river upstream.
const FLARE: f64 = 1.3;
/// Segments of an edge's spline.
const PARTS: usize = 6;
/// The farthest a river reaches the ground from its centreline, in metres: the damping of the
/// detail, the banks and the lip all end by then. A texel is about 245 m, so with the nodes'
/// jitter and the meander, an edge that starts two texels from a point cannot reach it, and the
/// 5 by 5 texels hold every edge that can (a test widens the box and finds no more).
pub(crate) const REACH: f64 = 190.0;
/// The widest half-width a gorge is thickened to, in metres.
const THICK_MAX: f64 = 128.0;
/// Lakes' water reaches this many texel-chords from the lake texel's centre.
const LAKE_REACH: f64 = 1.25;
/// How deep the bank Material goes, in Voxels: 50 cm.
pub(crate) const BANK_DEPTH: f64 = 0.5 * VPM;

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

/// The width in metres of a river whose texel has drainage code `d`: [`WIDTH`] times the square
/// root of the texels that drain through (`2^(d/32)`).
pub(crate) fn width(d: u8) -> f64 {
    let whole = f64::from(1u32 << (d / 32));
    WIDTH * whole * ROOT[usize::from(d % 32)]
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
    texel_chord: f64,
    /// The sea's radius in Voxels, which turns a distance on the unit sphere into one in Voxels
    /// whatever the radius of the point, so that a direction can be asked as well as a point.
    planet: f64,
    /// The lowest bed of any edge, in Voxels above sea level (infinite with no edge).
    pub low: f64,
    /// The highest the ground can be raised by a lip: the highest water and 15 cm.
    pub high: f64,
    /// The highest the water is: a river's or a lake's surface (negative infinity with none).
    pub water: f64,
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
}

impl Near {
    /// The rivers and lakes that can reach the points in the hull of `corners` (unit-less points
    /// of a brick, any radius), for Voxels `size` apart: `None` where there is none.
    pub fn build(map: &WorldMap, corners: &[[f64; 3]], size: f64) -> Option<Near> {
        let n = map.size() as i32;
        let cutoff = size / VPM * CUTOFF;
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
        // The texels that start an edge and the lake texels, over the boxes and two texels more.
        let mut starts: Vec<(usize, u32, u32)> = Vec::new();
        let mut lake_texels: Vec<(usize, u32, u32)> = Vec::new();
        for &(face, i0, i1, j0, j1) in &boxes {
            for j in j0 - 2..=j1 + 2 {
                for i in i0 - 2..=i1 + 2 {
                    let (f, ti, tj) = map.resolve(face, i, j);
                    let texel = map.texel(f, ti, tj);
                    if texel.lake != NO_LAKE {
                        lake_texels.push((f, ti, tj));
                    } else if texel.drainage >= THRESHOLD && texel.receiver != NO_RECEIVER {
                        starts.push((f, ti, tj));
                    }
                }
            }
        }
        starts.sort_unstable();
        starts.dedup();
        lake_texels.sort_unstable();
        lake_texels.dedup();
        let texel_chord = std::f64::consts::FRAC_PI_2 / f64::from(map.size());
        let mut edges = Vec::new();
        for (f, i, j) in starts {
            if let Some(edge) = Edge::make(map, (f, i, j), cutoff, centre, around + reach) {
                edges.push(edge);
            }
        }
        let mut lakes = Vec::new();
        for (f, i, j) in lake_texels {
            let c = map.texel_direction(f, i, j);
            if chord(c, centre) <= around + reach + LAKE_REACH * texel_chord {
                lakes.push((c, map.lake_level(map.texel(f, i, j).lake)));
            }
        }
        if edges.is_empty() && lakes.is_empty() {
            return None;
        }
        let (mut low, mut top) = (f64::INFINITY, f64::NEG_INFINITY);
        for e in &edges {
            let hw_max = e.hw[0].max(e.hw[1]);
            low = low.min(e.level[0].min(e.level[1]) - depth(hw_max) * VPM);
            top = top.max(e.level[0].max(e.level[1]));
        }
        for &(_, level) in &lakes {
            top = top.max(level);
        }
        Some(Near {
            edges,
            lakes,
            boxes,
            size,
            texel_chord,
            planet,
            low,
            high: top + 0.15 * VPM,
            water: top,
        })
    }

    /// Whether this was made for the texel that `direction` is over, at Voxels `size` apart.
    pub fn covers(&self, map: &WorldMap, direction: [f64; 3], size: f64) -> bool {
        if size != self.size {
            return false;
        }
        let (f, x, y) = map.position_of(direction);
        let (i, j) = (x as i32, y as i32);
        self.boxes.iter().any(|&(face, i0, i1, j0, j1)| {
            face == f && (i0..=i1).contains(&i) && (j0..=j1).contains(&j)
        })
    }

    /// What the rivers and lakes do at `point`, `radius` from the centre, where the map's
    /// elevation is `elevation` Voxels above sea level and the detail `detail` Voxels, for Voxels
    /// `size` apart.
    pub fn shape(&self, point: [f64; 3], elevation: f64, detail: f64, size: f64) -> Shaped {
        let dir = norm(point);
        let reach = REACH * VPM / self.planet;
        let size_m = size / VPM;
        let (elev_m, detail_m) = (elevation / VPM, detail / VPM);
        let mut found: [Found; MAX_FOUND] = [Found::NONE; MAX_FOUND];
        let mut count = 0;
        let mut mask: f64 = 0.0;
        let mut channel = f64::INFINITY;
        let mut water = f64::NEG_INFINITY;
        let mut bank = false;
        for e in &self.edges {
            if chord(dir, e.centre) > e.radius + reach {
                continue;
            }
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            // Narrower than the cutoff of this level: it fills in.
            if 2.0 * hw < size_m * CUTOFF {
                continue;
            }
            let w = (e.level[0] + (e.level[1] - e.level[0]) * t) / VPM;
            let hd = depth(hw);
            // A gorge: the Relief here above the bed, more than the width. It is carved at least a
            // Voxel wide (a half-width of half a Voxel), more as it is deeper.
            let cut = elev_m - (w - hd);
            let gorge = smoothstep(0.5, 1.0, cut / (2.0 * hw));
            let hw_e = (hw + (0.5 * size_m - hw).max(0.0) * gorge).min(THICK_MAX.max(hw));
            let outer = (hw_e * 2.5 + 30.0).min(REACH);
            if s >= outer {
                continue;
            }
            let inner = (hw_e * 1.4 + 3.0).min(outer - 20.0);
            mask = mask.max(1.0 - smoothstep(inner, outer, s));
            // The narrow rivers have steep banks: a gorge's walls.
            let wall = (8.0 / (2.0 * hw)).clamp(0.35, 2.5);
            let floor = if s < hw_e {
                let q = s / hw_e;
                water = water.max(w);
                w - hd * (1.0 - q * q)
            } else {
                w + wall * (s - hw_e)
            };
            channel = channel.min(floor);
            if s < hw_e * 1.6 + 1.5 {
                bank = true;
            }
            if count < MAX_FOUND {
                found[count] = Found { s, hw_e, w };
                count += 1;
            }
        }
        let mut ground = elev_m + detail_m * (1.0 - mask);
        if channel.is_finite() {
            // Where the Relief dips below the water beside the channel, a lip holds it.
            let mut lip = f64::NEG_INFINITY;
            for f in &found[..count] {
                if f.s >= f.hw_e && f.s < 5.0 * f.hw_e + 4.0 && f.w > 0.3 && ground > f.w - 2.0 {
                    lip = lip.max(f.w + 0.15);
                }
            }
            ground = ground.min(channel);
            if lip.is_finite() {
                ground = ground.max(lip.min(channel));
            }
        }
        // A lake: the water of the nearest lake texel within reach, over the Relief.
        let mut nearest: Option<(f64, f64)> = None;
        let lake_reach = LAKE_REACH * self.texel_chord;
        for &(c, level) in &self.lakes {
            let d = chord(dir, c);
            if d < lake_reach && nearest.is_none_or(|(best, _)| d < best) {
                nearest = Some((d, level));
            }
        }
        let mut surface = water * VPM;
        if let Some((_, level)) = nearest {
            surface = surface.max(level);
            if ground * VPM < level + VPM {
                bank = true;
            }
        }
        Shaped {
            offset: ground * VPM - elevation,
            water: surface,
            bank,
        }
    }

    /// Whether a river crosses the Voxel `size` wide whose middle is at `point`, `radius` from
    /// the centre and `height` Voxels above sea level: the tint (#266) that a coarse Voxel takes.
    /// It holds while the river is at least [`CUTOFF`] of the Voxel wide, and its centreline is
    /// within the Voxel (half a Voxel and the river's own half-width), and the Voxel is within
    /// a Voxel or so of the water's surface there, so that a hillside above a gorge is not blue.
    pub fn crosses(&self, point: [f64; 3], height: f64, size: f64) -> bool {
        let dir = norm(point);
        let reach = (0.5 * size / VPM + REACH) * VPM / self.planet;
        let size_m = size / VPM;
        self.edges.iter().any(|e| {
            if chord(dir, e.centre) > e.radius + reach {
                return false;
            }
            let (s, t) = e.nearest(dir, self.planet);
            let hw = e.hw[0] + (e.hw[1] - e.hw[0]) * t;
            let level = e.level[0] + (e.level[1] - e.level[0]) * t;
            2.0 * hw >= size_m * CUTOFF
                && s <= 0.5 * size_m + hw
                && (height - level).abs() <= 1.5 * size + 2.0 * VPM
        })
    }
}

/// What the loop over the edges keeps of one that reaches the point, for the lip.
#[derive(Clone, Copy)]
struct Found {
    s: f64,
    hw_e: f64,
    w: f64,
}

impl Found {
    const NONE: Found = Found {
        s: 0.0,
        hw_e: 0.0,
        w: 0.0,
    };
}

/// The most edges a point keeps for its lip: a junction has a handful.
const MAX_FOUND: usize = 12;

impl Edge {
    /// The edge from the texel `(f, i, j)` to its receiver, if it is wide enough for a level whose
    /// cutoff is `cutoff` metres and can reach within `reach` (a chord) of `centre`.
    fn make(
        map: &WorldMap,
        (f, i, j): (usize, u32, u32),
        cutoff: f64,
        centre: [f64; 3],
        reach: f64,
    ) -> Option<Edge> {
        let a = map.texel(f, i, j);
        let (rf, ri, rj) = map.neighbour8(f, i, j, usize::from(a.receiver))?;
        let b = map.texel(rf, ri, rj);
        // Rivers run through lakes as water, not as channels.
        if b.lake != NO_LAKE && a.lake != NO_LAKE {
            return None;
        }
        let hw_a = width(a.drainage) / 2.0;
        let (hw_b, ocean) = if b.is_ocean() {
            (hw_a * FLARE, true)
        } else if b.lake != NO_LAKE {
            (hw_a, false)
        } else if b.drainage >= THRESHOLD {
            ((width(b.drainage) / 2.0).max(hw_a * 0.9), false)
        } else {
            (hw_a, false)
        };
        if 2.0 * hw_a.max(hw_b) < cutoff {
            return None;
        }
        let seed = map.seed();
        let node = |face: usize, i: u32, j: u32| {
            let (jx, jy) = jitter_of(seed, face, i, j, 0);
            map.node_of(face, f64::from(i) + jx * JITTER, f64::from(j) + jy * JITTER)
        };
        let (pa, pb) = (node(f, i, j), node(rf, ri, rj));
        // Can it reach the brick at all? The meander moves it up to 80 m off the chord.
        let planet = f64::from(map.radius());
        let radius = chord(pa, pb) / 2.0 + 80.0 * VPM / planet;
        let mid = norm(add(pa, pb));
        if chord(mid, centre) > radius + reach {
            return None;
        }
        // The water's surface: the Relief at the node less a drop, at the sea 0, at a lake its
        // level; it never rises downstream.
        let level_a = map.elevation_at(pa) - drop(hw_a) * VPM;
        let level_b = if ocean {
            0.0
        } else if b.lake != NO_LAKE {
            map.lake_level(b.lake)
        } else {
            map.elevation_at(pb) - drop(hw_b) * VPM
        }
        .min(level_a);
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
        let metres = planet / VPM;
        let amp = (0.2 * len * metres).min(6.0 * hw_a + 3.0) / metres;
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
        Some(Edge {
            pts,
            hw: [hw_a, hw_b],
            level: [level_a, level_b],
            centre: c,
            radius: r,
        })
    }

    /// The distance in metres from `dir` (a unit direction, on a Planet `planet` Voxels in radius) to
    /// the polyline, and how far along the edge the nearest point is, from 0 to 1.
    fn nearest(&self, dir: [f64; 3], planet: f64) -> (f64, f64) {
        let mut best = (f64::INFINITY, 0.0);
        for (k, seg) in self.pts.windows(2).enumerate() {
            let d = sub(seg[1], seg[0]);
            let u = (dot(sub(dir, seg[0]), d) / dot(d, d)).clamp(0.0, 1.0);
            let e = sub(dir, add(seg[0], mul(d, u)));
            let dist2 = dot(e, e);
            if dist2 < best.0 {
                best = (dist2, (k as f64 + u) / PARTS as f64);
            }
        }
        (best.0.sqrt() * planet / VPM, best.1)
    }
}
