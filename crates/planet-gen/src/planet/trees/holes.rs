//! Ragged leaf clusters with small holes right through them (#403).
//!
//! A cluster is leaf nearly all through its core and lacy at its rim, where it is thin enough for a
//! hole to go right through, and its outline is cut back unevenly. A few leaning tunnels run up
//! through the whole crown, so that a ray up finds the same place open in every cluster it passes.
//!
//! The holes come from masks made once from the hash alone, so they are the same on every machine
//! and thread. A cluster reads them at its own offset, at the middle of each Voxel, so the share
//! of a cluster that is air is the same at every level that carves and a coarser level does not
//! fill the holes in or empty the cluster.

use std::sync::OnceLock;

/// The side of a mask's repeating tile, in Voxels (2.4 m).
const TILE: usize = 48;
/// The side of a lattice cell of the noise, in Voxels: the holes are two to six Voxels across.
const COARSE: usize = 6;
const FINE: usize = 3;
/// How much the finer noise counts beside the coarser.
const FINE_WEIGHT: f64 = 0.45;
/// The holes are drawn out upward by this: a ray up passes a cluster more often than one across.
const STRETCH: f64 = 2.0;
/// The share that is holes in the core of a cluster and at its rim, and where (as the square of
/// the distance from the middle) it starts and ends to grow from one to the other.
const CORE: f64 = 0.1;
const RIM: f64 = 0.66;
const GROWS: (f64, f64) = (0.15, 0.7);
/// The share of the area a ray up sees through by the crown's tunnels.
const TUNNEL: f64 = 0.08;
/// How far the tunnels lean along x and y, per Voxel up.
const LEAN: [f64; 2] = [0.23, -0.14];
/// How far the outline is cut back, as a share of the radius at most.
const RAGGED: f64 = 0.34;
/// The side of a lattice cell of the outline's noise, in Voxels.
const LUMP: usize = 12;
const MASK_SALT: u64 = 0x1b73_c5d9_2e4a_8f61;
const TUNNEL_SALT: u64 = 0x47e2_9a0d_c158_6b3f;
const LUMP_SALT: u64 = 0x8d21_f0a7_63bc_5e19;

struct Masks {
    /// Where each Voxel of the tile stands among all of them by the noise, 0 to 255, x fastest,
    /// then y, then z: it is a hole where the share of holes is above that.
    rank: Vec<u8>,
    /// How far back the outline is cut at a Voxel, as a share of the radius (0 to [`RAGGED`]).
    cut: Vec<f32>,
    /// One bit a place across the tunnels, `TILE` by `TILE`.
    tunnels: Vec<u64>,
}

/// What a level too coarse for holes draws a leaf cluster at, of its radius. A solid cluster of
/// the radius that keeps the carved one's volume would hide much less sky than the carved one does,
/// and one that hides the same would hold several times its volume: this is between the two, the
/// most that keeps each level's leaf volume within the level test's band of the level below.
pub(super) const SHRINK: f64 = 0.78;

/// The same for the radius of a conifer's envelope, whose tiers lose less to their holes.
pub(super) const CONE_SHRINK: f64 = 0.8;

/// The share of the leaf volume of the whole shapes that the levels too coarse for holes keep:
/// that of a shrunk cluster.
pub(super) const COARSE_SHARE: f64 = SHRINK * SHRINK * SHRINK;

/// Value noise at the Voxel `at` of the tile on a lattice of cells `cell` wide that wraps round
/// the tile, in [0, 1).
fn noise(salt: u64, at: [usize; 3], cell: usize) -> f64 {
    let wrap = TILE / cell;
    let low: [usize; 3] = std::array::from_fn(|a| at[a] / cell);
    let t: [f64; 3] = std::array::from_fn(|a| {
        let f = ((at[a] % cell) as f64 + 0.5) / cell as f64;
        f * f * (3.0 - 2.0 * f)
    });
    let corner = |i: usize| {
        let k = std::array::from_fn(|a| ((low[a] + (i >> a & 1)) % wrap) as i32);
        (crate::hash(salt, k) >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
    };
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let x = |j: usize| mix(corner(j), corner(j + 1), t[0]);
    mix(mix(x(0), x(2), t[1]), mix(x(4), x(6), t[1]), t[2])
}

/// The share that is holes `rho2` from the middle of a cluster.
fn share(rho2: f64) -> f64 {
    CORE + (RIM - CORE) * ((rho2 - GROWS.0) / (GROWS.1 - GROWS.0)).clamp(0.0, 1.0)
}

/// The noise of the holes: a coarse and a finer one.
fn field(salt: u64, at: [usize; 3]) -> f64 {
    noise(salt, at, COARSE) + FINE_WEIGHT * noise(salt ^ 1, at, FINE)
}

/// The places of `values` from the least to the greatest, ties by place.
fn order(values: &[f64]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..values.len()).collect();
    order.sort_by(|&a, &b| values[a].total_cmp(&values[b]).then(a.cmp(&b)));
    order
}

fn masks() -> &'static Masks {
    static MASKS: OnceLock<Masks> = OnceLock::new();
    MASKS.get_or_init(|| {
        let n = TILE * TILE * TILE;
        let at = |i: usize| [i % TILE, i / TILE % TILE, i / (TILE * TILE)];
        let values: Vec<f64> = (0..n).map(|i| field(MASK_SALT, at(i))).collect();
        let mut rank = vec![0u8; n];
        for (k, i) in order(&values).into_iter().enumerate() {
            rank[i] = (k * 256 / n) as u8;
        }
        let across: Vec<f64> = (0..TILE * TILE)
            .map(|i| field(TUNNEL_SALT, at(i)))
            .collect();
        let mut tunnels = vec![0u64; (TILE * TILE).div_ceil(64)];
        for &i in &order(&across)[..(TUNNEL * (TILE * TILE) as f64) as usize] {
            tunnels[i / 64] |= 1 << (i % 64);
        }
        // The noise is drawn apart, so that lumps and bays show.
        let cut: Vec<f32> = (0..n)
            .map(|i| {
                let v = ((noise(LUMP_SALT, at(i), LUMP) - 0.25) * 2.0).clamp(0.0, 1.0);
                (RAGGED * v) as f32
            })
            .collect();
        Masks { rank, cut, tunnels }
    })
}

/// The place in a tile of `p` shifted by one 16-bit part of `key`.
fn shifted(p: f64, key: u64, part: u32) -> usize {
    let shift = (key >> (16 * part)) as i64 & 0xffff;
    (p.floor() as i64 + shift).rem_euclid(TILE as i64) as usize
}

/// The index of the mask's Voxel that holds `p` (in the tree's frame, in Voxels) for the cluster
/// whose offset comes from `key`, with `z` scaled by `scale`.
fn index(p: [f64; 3], key: u64, scale: f64) -> usize {
    let x = shifted(p[0], key, 0);
    let y = shifted(p[1], key, 1);
    let z = shifted(p[2] * scale, key, 2);
    x + TILE * (y + TILE * z)
}

/// Whether there is a hole at `p`: in the cluster of `key`, `rho2` the square of its distance
/// from the middle as a share of the cluster's radius there, or in a tunnel of the tree of `tree`.
pub(super) fn hole(p: [f64; 3], key: u64, tree: u64, rho2: f64) -> bool {
    let masks = masks();
    if f64::from(masks.rank[index(p, key, 1.0 / STRETCH)]) < 256.0 * share(rho2) {
        return true;
    }
    let x = shifted(p[0] - LEAN[0] * p[2], tree, 0);
    let y = shifted(p[1] - LEAN[1] * p[2], tree, 1);
    let i = x + TILE * y;
    masks.tunnels[i / 64] >> (i % 64) & 1 != 0
}

/// Whether `p` is past the ragged outline of the cluster of `key`, where `rho2` is the square of
/// its distance from the middle as a share of the cluster's radius there.
pub(super) fn past_outline(p: [f64; 3], key: u64, rho2: f64) -> bool {
    // Inside the deepest cut nothing is read.
    let least = 1.0 - RAGGED;
    if rho2 <= least * least {
        return false;
    }
    let edge = 1.0 - f64::from(masks().cut[index(p, key.rotate_left(29), 1.0)]);
    rho2 > edge * edge
}
