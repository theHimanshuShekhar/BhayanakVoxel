//! Broken wood: the ridges along a weathered trunk and the splinters of a torn end. Both are
//! pure functions of a place on the wood (ADR 0003). The maths is that of the giants' fallen
//! pieces (#528), so that one home serves both.

const SPLINTER_SALT: u64 = 0x7370_6c69;
/// The width of a ring in which the short splinters differ, in Voxels.
const SPLINTER_RING: f64 = 6.0;
/// How long one stretch of a ridge is, in Voxels.
const RIDGE_RUN: f64 = 40.0;

fn pick(seed: u64, a: i32, b: i32, c: i32) -> f64 {
    (crate::hash(seed ^ SPLINTER_SALT, [a, b, c]) % 1024) as f64 / 1023.0
}

/// How far short of its longest splinter the torn end number `end` stops at `turn` (0 to 1
/// round the wood) and `q` Voxels out from the axis, as a share from 0 to 1 of the depth of the
/// tear: `splinters` long ones round the wood, pointed, and short ones over them.
pub(super) fn cut(seed: u64, end: i32, turn: f64, q: f64, splinters: f64) -> f64 {
    let sector = turn * splinters;
    let pointed = (2.0 * sector.fract() - 1.0).abs();
    let long = pick(seed, sector as i32, end, 0);
    let ring = (q / SPLINTER_RING) as i32;
    let short = pick(seed, (turn * 3.0 * splinters) as i32, ring, 1 + end);
    0.6 * long * (0.4 + 0.6 * pointed) + 0.4 * short
}

/// How deep in a furrow the place `turn` round the wood and `along` Voxels down it is, from 0 on
/// a ridge's back to 1 at the bottom: `ridges` of them round the wood, each wandering.
pub(super) fn furrow(seed: u64, turn: f64, along: f64, ridges: f64) -> f64 {
    let wander = pick(seed, (along / RIDGE_RUN) as i32, (turn * ridges) as i32, 3);
    let ridge = (2.0 * (turn * ridges + 0.6 * wander).fract() - 1.0).abs();
    ridge * ridge
}
