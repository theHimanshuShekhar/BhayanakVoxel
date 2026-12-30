//! Aiming a camera that stands on, or flies near, the ground the Planet really has (the tour's
//! canyon rim and cliff coast): the map says where the feature is, but the camera must be in open
//! air, with a clear line of sight, and look so that the horizon is in the frame. The shots that
//! are far above the ground aim at a point of the map; these two read the Planet's own ground
//! (`Planet::ground_height`, the detail and all) along the way.
//!
//! Everything here is a pure function of the Planet: the candidates are scored in a fixed order,
//! on `machine::par_map` in pieces of a fixed size, and the first of the best wins a tie.

use std::f64::consts::TAU;

use brick_store::VOXELS_PER_METRE;

use super::Spot;
use super::world::{V3, World, add, dot, frame, mul, norm};

/// How far above the ground a camera that stands on it is, in metres.
pub const EYE_M: f64 = 4.0;

/// How high above a crest the camera is tried, in metres, the lowest that sees over the rock at
/// its feet first.
const STANDING_M: [f64; 4] = [EYE_M, 10.0, 25.0, 50.0];

/// The line of sight that a camera needs clear in front of it, in metres: a shot whose first tens
/// of metres are rock is a picture of a wall.
pub const OPEN_M: f64 = 30.0;

/// How far the target of a gaze is from the camera, in metres. Only its direction matters.
const TARGET_M: f64 = 1_000.0;

/// How far the pitch of a gaze may be from the horizon, in degrees: a shot with the horizon in
/// frame has the sky and the ground both.
pub const PITCH_LIMIT: f64 = 25.0;

/// Candidates cut into pieces of this many, whatever the threads.
const PIECE: usize = 8;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// The Planet's ground at direction `d`, in Voxels from the centre, and no lower than the sea: the
/// surface that a camera stands on or a sea that it floats over.
fn surface(w: &World, d: V3) -> f64 {
    w.sea_voxels()
        + w.planet
            .ground_height(mul(norm(d), w.sea_voxels()))
            .max(0.0)
}

/// The Planet's ground at `d`, in metres above sea level and under it where there is sea.
pub fn ground_m(w: &World, d: V3) -> f64 {
    w.planet.ground_height(mul(norm(d), w.sea_voxels())) / VOXELS_PER_METRE
}

/// The surface point at `d`, in Voxels from the centre.
fn on_surface(w: &World, d: V3) -> V3 {
    mul(norm(d), surface(w, d))
}

/// How many degrees above the horizon (level to the Planet's up at `from`) `to` is seen from `from`.
pub fn pitch_deg(from: V3, to: V3) -> f64 {
    let v = sub(to, from);
    (dot(v, norm(from)) / length(v))
        .clamp(-1.0, 1.0)
        .asin()
        .to_degrees()
}

/// The unit direction that looks along `bearing` (radians clockwise from north) `pitch` degrees
/// above the horizon, seen from `from`.
pub fn forward(from: V3, bearing: f64, pitch: f64) -> V3 {
    let up = norm(from);
    let (east, north) = frame(up);
    let level = add(mul(north, bearing.cos()), mul(east, bearing.sin()));
    let p = pitch.to_radians();
    norm(add(mul(level, p.cos()), mul(up, p.sin())))
}

/// How many metres the ray from `from` along the unit `dir` goes in open air before it meets the
/// ground (or `limit_m`, if it does not): in steps of 2 m for the first 60 m, where a camera
/// that stands on a rim is nearest the rock, and of 25 m beyond. Zero if `from` is in the ground.
pub fn clear_metres(w: &World, from: V3, dir: V3, limit_m: f64) -> f64 {
    let mut s = 0.0;
    while s <= limit_m {
        let p = add(from, mul(dir, s * VOXELS_PER_METRE));
        if length(p) < surface(w, p) {
            return if s == 0.0 { 0.0 } else { s - 1.0 };
        }
        s += if s < 60.0 { 2.0 } else { 25.0 };
    }
    limit_m
}

/// The camera and the target (a point `TARGET_M` along the gaze) of a gaze.
pub fn spots(camera: V3, forward: V3) -> (Spot, Spot) {
    (
        Spot::At(camera),
        Spot::At(add(camera, mul(forward, TARGET_M * VOXELS_PER_METRE))),
    )
}

/// A camera and where it looks, in Voxels from the centre, for the tests to hold to what the
/// shot promises.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub camera: V3,
    pub forward: V3,
}

impl View {
    pub fn spots(&self) -> (Spot, Spot) {
        spots(self.camera, self.forward)
    }

    /// The gaze's pitch from the horizon, in degrees.
    pub fn pitch(&self) -> f64 {
        dot(self.forward, norm(self.camera)).asin().to_degrees()
    }
}

/// A canyon's rim as seen from its rim: where the camera stands, where it looks, and what it
/// sees (for the sheet).
pub struct Rim {
    pub view: View,
    /// How far the camera is above the floor, in metres, and how far the far wall rises over it.
    pub drop_m: f64,
    pub rise_m: f64,
    /// The bearing of the gaze, in degrees.
    pub bearing: f64,
}

/// The rim view of a canyon whose floor is at `floor`: the camera stands on the crest of the
/// ground within 4 km of the floor on each of 16 bearings (4 m up); from each it looks along each
/// of 16 bearings, aimed between the floor and the far wall. The view with the most canyon in it
/// wins: the least of how far the ground drops below the camera (to the lowest ground within 4 km
/// along the gaze) and how far it rises again beyond that (within 8 km). A view whose line of sight
/// is not open as far as the floor (at least [`OPEN_M`]) is not a view, and the pitch is held within [`PITCH_LIMIT`].
pub fn canyon_rim(w: &World, floor: V3) -> Option<Rim> {
    const BEARINGS: usize = 16;
    let step = |n: usize| TAU * n as f64 / BEARINGS as f64;
    // The crests: the highest ground along each bearing out of the floor, the first if tied.
    let crests: Vec<V3> = (0..BEARINGS)
        .map(|n| {
            let mut best: Option<(f64, V3)> = None;
            // Every 25 m: a crest is narrower than the 100 m that would miss its top.
            for i in 4..=160 {
                let d = w.walk(floor, step(n), f64::from(i) * 0.025);
                let g = ground_m(w, d);
                if best.is_none_or(|b| g > b.0) {
                    best = Some((g, d));
                }
            }
            best.map_or(floor, |b| b.1)
        })
        .collect();
    let candidates: Vec<(usize, usize)> = (0..BEARINGS)
        .flat_map(|c| (0..BEARINGS).map(move |y| (c, y)))
        .collect();
    let scored: Vec<Option<(f64, Rim)>> =
        machine::par_map(&candidates, PIECE, w.threads, |&(c, y)| {
            let cam_dir = norm(crests[c]);
            let ground_camera = w.eye(cam_dir, 0.0);
            // The ground along the gaze, every 100 m to 8 km, as points.
            let track: Vec<V3> = (1..=80)
                .map(|i| on_surface(w, w.walk(cam_dir, step(y), f64::from(i) * 0.1)))
                .collect();
            let height = |p: &V3| length(*p);
            // The floor: the lowest ground within 4 km; the far wall: the highest beyond it.
            let (mut low, mut low_at) = (f64::INFINITY, 0);
            for (i, p) in track.iter().take(40).enumerate() {
                if height(p) < low {
                    (low, low_at) = (height(p), i);
                }
            }
            let (mut high, mut high_at) = (f64::NEG_INFINITY, low_at);
            for (i, p) in track.iter().enumerate().skip(low_at + 1) {
                if height(p) > high {
                    (high, high_at) = (height(p), i);
                }
            }
            if high_at == low_at {
                return None;
            }
            let rise_m = (high - low) / VOXELS_PER_METRE;
            // The camera stands on the crest, 4 m up, or as little higher as it must be to see over
            // the rock at its feet and in front of it (the sight is open as far as the floor), and looks
            // between the floor and the far wall's top, no more than the limit from the horizon.
            // The sight is open as far as the floor, so that no shoulder of the wall hides it.
            let see = (low_at as f64 + 1.0) * 100.0;
            let (camera, fwd) = STANDING_M.iter().find_map(|&up| {
                let camera = add(
                    ground_camera,
                    mul(norm(ground_camera), up * VOXELS_PER_METRE),
                );
                let aim =
                    (pitch_deg(camera, track[low_at]) + pitch_deg(camera, track[high_at])) / 2.0;
                let fwd = forward(camera, step(y), aim.clamp(-PITCH_LIMIT, -3.0));
                (clear_metres(w, camera, fwd, see) >= see).then_some((camera, fwd))
            })?;
            let drop_m = (length(camera) - low) / VOXELS_PER_METRE;
            Some((
                drop_m.min(rise_m),
                Rim {
                    view: View {
                        camera,
                        forward: fwd,
                    },
                    drop_m,
                    rise_m,
                    bearing: step(y).to_degrees(),
                },
            ))
        });
    let mut best: Option<(f64, Rim)> = None;
    for s in scored.into_iter().flatten() {
        if best.as_ref().is_none_or(|b| s.0 > b.0) {
            best = Some(s);
        }
    }
    best.map(|b| b.1)
}

/// A cliff coast's view from the sea.
pub struct Offshore {
    pub view: View,
    /// How far out the camera is from the cliff's top, in km.
    pub back_km: f64,
}

/// The view of a cliff from the sea: its top at `top`, the sea off it along `way` (radians
/// clockwise from north), `height_m` over the sea. The camera floats 100 m up, as far out as the
/// cliff is 3 times high (at least 1.2 km, at most 3 km), and nearer if there is no open sea or no
/// clear sight of the cliff there; it looks at the middle between the cliff's top and the waterline
/// at its foot, so that the sea is in the lower half of the frame and the cliff above it.
pub fn cliff_from_sea(w: &World, top: V3, way: f64, height_m: f64) -> Option<Offshore> {
    // The waterline: out from the top along `way` in steps of 10 m, the first that is under the sea.
    let foot = (0..=400)
        .map(|i| w.walk(top, way, f64::from(i) * 0.01))
        .find(|&d| ground_m(w, d) < 0.0)?;
    let (top_p, foot_p) = (on_surface(w, top), on_surface(w, foot));
    let far = (height_m * 3.0 / 1000.0).clamp(1.2, 3.0);
    // 1.2 km is the least; from `far` in steps of 300 m down to it.
    let mut backs = vec![far];
    let mut km = far;
    while km - 0.3 > 1.2 {
        km -= 0.3;
        backs.push(km);
    }
    if far > 1.2 {
        backs.push(1.2);
    }
    for back in backs {
        let out = w.walk(top, way, back);
        // Open sea under the camera.
        if ground_m(w, out) >= -2.0 {
            continue;
        }
        let camera = w.above_sea(out, 100.0);
        // Looking back at the cliff.
        let toward = {
            let up = norm(camera);
            let t = sub(norm(top_p), mul(up, dot(up, norm(top_p))));
            norm(t)
        };
        let aim = (pitch_deg(camera, top_p) + pitch_deg(camera, foot_p)) / 2.0;
        let pitch = aim.clamp(-5.0, PITCH_LIMIT - 5.0);
        let up = norm(camera);
        let p = pitch.to_radians();
        let fwd = norm(add(mul(toward, p.cos()), mul(up, p.sin())));
        // Nothing between the camera and the cliff's foot.
        let to_foot = length(sub(foot_p, camera)) / VOXELS_PER_METRE;
        if clear_metres(w, camera, fwd, to_foot * 0.8) < (to_foot * 0.8).max(OPEN_M) {
            continue;
        }
        return Some(Offshore {
            view: View {
                camera,
                forward: fwd,
            },
            back_km: back,
        });
    }
    None
}
