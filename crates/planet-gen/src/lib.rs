//! Deterministic Planet generation, shared by client and server. The root of this crate is the
//! small test Planet (a sphere of 1500 Voxels), which tests and goldens use; [`planet`] is the
//! real one.
//!
//! The real Planet is written in metres and turned into Voxels with
//! [`brick_store::VOXELS_PER_METRE`] (ADR 0007), so the same seed makes the same landscape
//! whatever the size of a Voxel. The test Planet is a fixture of a fixed number of Voxels, which
//! a smaller Voxel makes smaller in metres (75 m in radius at 5 cm), so that its tests and
//! goldens stay the size they were.
//!
//! A brick depends only on `(seed, GENERATOR_VERSION, brick coordinate)`; never on generation
//! order, thread count or hash-map iteration order. Randomness is a stateless integer hash of
//! the lattice coordinates, and the only float operations are `+ - * /` and conversions, which
//! IEEE 754 makes exact on every platform (Rust never fuses `a * b + c`). No std transcendentals
//! or `powi`/`powf` are used; `clippy.toml` bans them. Any change to the level-0 bricks this
//! crate makes must bump [`GENERATOR_VERSION`], since those are what saves and the cache rest on;
//! a change that only reaches coarser levels (never persisted) just updates the golden hashes in
//! `tests/golden.rs`.

use brick_store::{BRICK_SIZE, Brick, BrickCoord, BrickStore, Interior, Material, VoxelCoord};

pub mod biomes;
mod caves;
pub mod cost;
mod detail;
pub mod fill;
mod fixed;
pub mod formation;
pub mod heights;
pub mod noise;
pub mod planet;
pub mod provinces;
mod rivers;
mod strata;
pub mod vines;
pub mod weather;
pub mod world_map;

/// A per-machine file for the test Planet's Guard; for tests only, see the module documentation.
#[doc(hidden)]
pub mod test_cache;

pub use caves::Tube;
#[doc(hidden)]
pub use strata::{MOST_STRENGTH, STEP_REACH_M, most_shift_m};

/// Identifies the generation algorithm. Bump it whenever generated bricks change. 5 was the 320 km
/// Planet of ADR 0008: a different world map, detail made per brick, caves made on demand, and
/// the Planet's radius a value passed to the generator. 6 has continents of 30 to 60 km (a ball
/// to a 52 km cell) and the detail shaped by the map's slope, biome and drainage as well as its
/// height. 10 has the stream-power erosion, the lakes at their spill height and the MFD routing
/// (#291): the map's heights, family and drainage changed. 11 has the river channels and lakes
/// carved and filled per brick (#292), and no valley cut along the drainage. 12 has the
/// canyon's walls at 120 m, so the canyon family is 0.78% of the land and the valleys 0.84%
/// (#292, the owner's decision): the map's family changed, and the roughness and strata with it.
/// 13 has the Climate and the Biome table (#293): every texel's Biome is a row of `biomes.toml`,
/// and the ground under it is the row's. 14 blends the Biomes where they meet and gives each
/// its surface, strata, bedrock and bank, with bare rock on steep ground, snow above the snowline
/// and the warm shelf's reef (#294). 15 has the detail's octaves as gradient noise, as rough as
/// the value noise they replaced, and the ridged layer along the ranges (#295): the ground's detail
/// changed everywhere, and the ranges' with the layer.
/// 16 grows the Plants (#205): trees, cacti, fallen logs and stumps in the air of the bricks of the
/// levels up to 7, a forest's tint on the coarse ground above, and the Biomes' `plants` in
/// `biomes.toml`.
/// 17 has the relief drama (#383): the thermal talus follows the land, the ridged layer is stronger,
/// steep ground is bare rock and rivers beside steep walls get a wide skirt; the map, the ground and
/// the water changed with it.
/// 18 makes the Formations one interface (#297): the caves are a carving kind, the texel keeps the
/// allowances that the Biome table does not give in place of the four `Regions` (the crystal
/// country is the same noise, so no brick changes; the world map's hash and its cache do), and
/// the Biome rows' `formations` are checked against the known kinds.
/// 19 grows the ground cover and undergrowth (#273): clumps of grass tufts, flowers, ferns, bushes,
/// shrubs and mushrooms in the air of the bricks of levels 0 to 2, from the Biomes' `cover` in
/// `biomes.toml`, and nine Materials for them.
/// 20 stands spires, sea stacks, arches and leaning cliffs on the ground where the Biome rows list
/// them (#302): added Formations of the #297 interface, and the Spawn is clear of them.
/// 21 gives a coarse exposed sea-surface Voxel the sea's surface Material, ice on a polar sea and
/// water elsewhere (#392), instead of sparse ice specks where its middle landed within 60 cm of
/// sea level; level 0 is unchanged. 22 was held for #413, which is 30.
/// 23 has the river channels' junctions and cliff test of #389 and #334: another channel's floor
/// is capped against a higher channel's water across its half-width and eased out beyond it at a
/// slope under 5 (and held across that half-width while the difference exceeds the junction-wall
/// limit), without raising a channel's own bed above its water away from a fall; the water at a
/// junction is the higher channel's surface, a junction the cap lets go dry is a fall, and the
/// fall strength ramps continuously to zero at its range edge; shared-node falls compare
/// `level_at` at their nearest points; the cut's skirt widens with any levee it cuts through; the
/// near-sea levee fades at half a metre; a dry lip at a junction step of 2 m or less keeps a
/// thin wet film so only a real >2 m fall leaves a dry ledge; the river ground and water changed.
/// 24 is the Spawn search (#262): the Spawn is a temperate valley with a range in sight, with
/// safety rules and a fallback report, kept in the world map and its cache file.
/// 25 shrinks the home Planet to 100 km in radius and draws a radius of 50 to 200 km with the seed
/// (#397): continents, peak height and the Climate's latitude bands scale gently with the radius,
/// and the relief height takes the #397 review's chosen look C (`sqrt(r / 320 km)` on the height
/// curve), while trees, Caves, strata, river widths and Formations stay metric.
/// 26 is the terrain wave's first ticket (#417): the world map is 4096 texels a face and
/// memory-mapped, Provinces shape the land and its hardness, hillslope diffusion joins the
/// stream-power pass, and one shared warp moves every map lookup.
/// 27 is the crown round of #403: 3D directions turned by drawn down-angles and the golden angle, curving limbs
/// with tropism and droop, decurrent, excurrent and multi-stem habits, holed leaf clusters at the
/// end of every limb, branch and twig (the savanna's in its umbrella) with fill clusters where a
/// crown is open from above and joins between a limb's clusters, the level-aware crown (clusters
/// at levels 0 to 5, one mass per limb at 6 and 7, one envelope at 8), per-tree leaf shades and
/// scale, conifer whorls of needle pads with a notch yaw and count per tier, a presence Voxel for
/// every tree at the far levels, and a packed `Prim` with real-bytes cache accounting. The reach
/// a Plant may have is unchanged, but placement is not: the trees stand denser, `Kind::pack`
/// raising their chances 1.35 to 2.7 times.
/// 36 is where a species tree answers its place (#526, 34 on its own branch): crowding per side from
/// its neighbours, water, wind, slope, the dry or cold end of its range, the tree line and rock
/// beside it; the ten kinds of #524 answer it too, each by its own `Reacts` line.
/// 35 is the train of 2026-12-27, one note a change:
/// - #362 moves the Biomes by a warp of their own: a border is a ragged band about 60 to 480 m
///   wide in which the two grounds and their Plants interleave in patches, in the top 2 m of the
///   ground (the rock below stays on the border it had), and the mixing noise picks a border's
///   Biomes in the order of their ids, which takes out the 40 m sawtooth that the texel grid left.
/// - #523 grows each kind where docs/plants.md says: patches of one lead kind, the mix following
///   the Climate, old-forest patches, riverside kinds, and groves and rows of the Biome table's
///   own.
/// - #525 gives each kind its bark, moss, roots and buttresses, its own leaf greens with a lighter
///   top, and painted cut wood.
/// - #524 adds ten kinds (willow, poplar, cherry, swamp cypress, column cypress, umbrella acacia,
///   baobab, jungle tree, small jungle tree and palm), with fronds and hanging strands; they take
///   the place of the jungle and savanna growers.
///
///
/// 34 is the kelp of #532 on the rock and gravel of cool seas 3 to 8 m deep: strands at levels 0
/// to 2 and a tinted sea surface to level 6.
/// 33 is the seagrass of #531 on warm sand 1 to 5 m under the sea: strands at levels 0 to 2 and a
/// tinted bed to level 6.
/// 32 is the species of #522: oak, maple, birch, beech, pine, spruce, fir and larch, each young,
/// grown or very old and as crowded as its Biome's cover, take the place of the one broadleaf and
/// conifer in every Biome row, with leaf and bark Materials of their own. 31 is the grass blades and
/// flowers of #434 on grassy ground at levels 0 to 2, and a leaf shade a bush or shrub. 28 (#418),
/// 29 (an earlier number of #522) and 30 (an earlier number of #362) are not used.
///
/// 37 is the terrain wave's second ticket (#418): the valley noise is sampled at each
/// Province's own width and blended, not at one blended width, which drew straight ridges along
/// the borders (#511), each Province's beds step the Relief into cliffs and benches (`strata`),
/// the rock colour bands of canyon country and badlands follow those beds' layers instead of
/// depth, the past ice age carves the valleys, cirques and fjords, and Glaciers lie in them
/// today, with stripes of rubble and crevasses. No Plant, Formation, crystal cluster or Spawn
/// stands under their ice.
///
/// 38 is the tree train: young trees and bushes of the middle storey (#435), leaning cliffs of
/// broken rock beds (#593), the Mangrove coast (#533), vines, beards and woody ropes (#529),
/// dead wood, broken tops, hollows, fire scars and storm gaps (#527), and the giants: redwood
/// groves and lone jungle giants (#528).
///
/// 39 is the vines of cliffs (#530): a skin of vines on steep rock and curtains from leaning
/// cliffs' lips in the jungles and Wetlands, and leaning cliffs in the Jungle mountains.
///
/// 40 puts a river's or a lake's bed at least a Voxel under its water (#621), so that no dry
/// steps of a shallow bed show through it.
///
/// 41 is the falls (#370, #371): a curtain of water over the face of a junction drop of 2 m or
/// more and of a steep stretch of a river, water to both tracers, its bricks in the side table
/// with the fall flag; and tall falls, where steep rivers side by side join into one stream in a
/// narrow rock channel. 41 also covers the tree levers (#534), which changed the high end's bytes
/// a little without a number of their own.
///
/// 42 reads the Glaciers' ice another way (#562), so that the GPU can make ground height tiles with
/// the same numbers: the ice is the mean of both ways round its curve, which moves it a little
/// wherever it is, and a read past a cube face's edge takes one step over it and goes straight on,
/// so that both faces of an edge read the same ice.
///
/// 43 reads the ground from those height tiles (#562), blended in whole numbers between tile
/// points, so it differs from 42 by a few Voxels. Plain ground is made by the whole-number fill,
/// as the GPU makes it, and the rest takes the fill's height, Materials and rule for coarse Voxels.
///
/// 44 belongs to another change.
///
/// 45 lets the fill make the sea (#562): a region that reaches the sea is plain ground, so its
/// floor is read as the fill reads it, from columns every fourth tile point and heights blended
/// between tile points, which moves the shore by a few Voxels. The sea's ice is at least one Voxel
/// of its level thick, and a warm sea's reefs take the fill's noise, blended between columns, so
/// a patch's edge can move.
///
/// 46 takes bushes, shrubs and the grass's tint on the ground on to levels 3 and 4 (half of the
/// bushes at level 4), and gives the far Voxels that a thin trunk does not fill at its true width
/// its tree's leaves (#790). Level 0 and level 1 do not change.
///
/// 47 draws the trees of levels 7 and 8 as one canopy (#793): a dome of leaves for each living
/// tree, with its height, width, outline and leaf colour, and a line of wood for each trunk of
/// what has no leaves. Levels 0 to 6 do not change.
pub const GENERATOR_VERSION: u32 = 47;

/// Mean radius of the test Planet in Voxels: 75 m at 5 cm Voxels, so 150 m across.
pub const PLANET_RADIUS: i32 = 1500;

/// Every Voxel of the test Planet is within this many Voxels of its centre: its mean radius plus
/// the highest its relief goes.
pub const MAX_RADIUS: i32 = PLANET_RADIUS + MAX_RELIEF as i32;

pub const ROCK: Material = Material(1);
pub const SOIL: Material = Material(2);

/// Thickness of the soil layer on top of the rock, in Voxels.
const SOIL_DEPTH: f64 = 4.0;

/// Value-noise octaves as (lattice cell size in Voxels, amplitude in Voxels). Cell sizes are
/// powers of two so that the in-cell fraction is exact.
const OCTAVES: [(i32, f64); 3] = [(256, 24.0), (64, 8.0), (16, 2.0)];

/// Upper bound on the surface's distance from [`PLANET_RADIUS`]: the amplitudes' sum.
const MAX_RELIEF: f64 = 34.0;

/// Every Voxel within this many Voxels of the centre is rock: the surface is never more than
/// [`MAX_RELIEF`] below [`PLANET_RADIUS`], and the soil is [`SOIL_DEPTH`] thick. A brick wholly
/// inside is therefore uniform rock, which [`generate_planet`] leaves out.
pub const CORE_RADIUS: i32 = PLANET_RADIUS - MAX_RELIEF as i32 - SOIL_DEPTH as i32;

/// The core as the brick store reads it: where [`generate_planet`] holds no brick, a brick wholly
/// inside [`CORE_RADIUS`] is [`ROCK`]. `sim::apply` digs it, and the store's coarse levels are
/// made from it.
pub const CORE: Interior = Interior {
    radius: CORE_RADIUS,
    material: ROCK,
};

/// Hashes a seed and lattice point to 64 well-mixed bits (splitmix64 finalizer per coordinate).
fn hash(seed: u64, point: [i32; 3]) -> u64 {
    use fixed::mix;
    point
        .into_iter()
        .fold(mix(seed), |h, c| mix(h ^ u64::from(c as u32)))
}

/// `x.round() as i32`, for every `x`, without the call to the maths library that `round` is on
/// baseline x86-64: the points of the noises' lattices are rounded for every Voxel. The largest
/// number under a half, added towards `x`'s side, carries a half or more to the next whole number
/// and nothing less, and the cast cuts the fraction off.
#[inline]
pub(crate) fn round_i32(x: f64) -> i32 {
    (x + 0.499_999_999_999_999_94_f64.copysign(x)) as i32
}

/// `x.floor() as i32` for `x` within an `i32`'s reach, without the call that `floor` is there.
#[inline]
pub(crate) fn floor_i32(x: f64) -> i32 {
    let cut = x as i32;
    cut.saturating_sub(i32::from(x < f64::from(cut)))
}

/// The eight lattice-corner values around one lattice cell, x fastest. Opaque: a noise lattice that a
/// Formation shape ([`formation::Shape::covers`]) keeps between the Voxels of a brick.
#[derive(Clone, Copy)]
pub struct Corners {
    lattice: [i32; 3],
    values: [f64; 8],
}

/// The last lattice cell of each octave, so that neighbouring Voxels, which nearly always share
/// a cell, hash its corners once instead of once each. It only saves work: results are identical
/// with or without it.
#[derive(Default)]
struct ReliefCache([Option<Corners>; OCTAVES.len()]);

/// The value at a lattice point of the noise of `seed`: in `[0, 1)`.
fn corner_value(seed: u64, lattice: [i32; 3]) -> f64 {
    // The top 53 bits scaled by 2^-53 is exact.
    (hash(seed, lattice) >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// Smooth value noise in `[-1, 1)` at an integer point.
fn value_noise(seed: u64, point: [i32; 3], cell: i32, cache: &mut Option<Corners>) -> f64 {
    // `div_euclid` and `rem_euclid` floor, so negative points work. `cell` is a power of two,
    // so `frac` is exact.
    // As `div_euclid` and `rem_euclid` by `cell`, which is a power of two: a shift floors and a
    // mask is the remainder that is not negative, in two's complement. And dividing by a power of
    // two is multiplying by its inverse, exactly.
    debug_assert!(cell > 0 && cell & (cell - 1) == 0);
    let shift = cell.trailing_zeros();
    let lattice = point.map(|p| p >> shift);
    let inverse = 1.0 / f64::from(cell);
    let frac = point.map(|p| f64::from(p & (cell - 1)) * inverse);
    let fade = frac.map(|t| t * t * (3.0 - 2.0 * t));
    lattice_noise(seed, lattice, fade, cache)
}

/// [`value_noise`] from the lattice cell and the faded fractions in it, which the noises of one
/// point at the same cell size (the warp's three parts) share.
#[inline]
fn lattice_noise(seed: u64, lattice: [i32; 3], fade: [f64; 3], cache: &mut Option<Corners>) -> f64 {
    if !matches!(cache, Some(corners) if corners.lattice == lattice) {
        let values = std::array::from_fn(|i| {
            let [dx, dy, dz] = [i & 1, i >> 1 & 1, i >> 2].map(|d| d as i32);
            corner_value(seed, [lattice[0] + dx, lattice[1] + dy, lattice[2] + dz])
        });
        *cache = Some(Corners { lattice, values });
    }
    let Some(corners) = cache.as_ref() else {
        unreachable!("filled above")
    };
    let v = &corners.values;
    let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let x = |i: usize| lerp(v[i], v[i + 1], fade[0]);
    let y = |i: usize| lerp(x(i), x(i + 2), fade[1]);
    lerp(y(0), y(4), fade[2]) * 2.0 - 1.0
}

/// How far the surface at `point` is from the mean radius, in Voxels.
fn relief(seed: u64, point: [i32; 3], cache: &mut ReliefCache) -> f64 {
    let mut total = 0.0;
    for (octave, ((cell, amplitude), cached)) in (0u64..).zip(OCTAVES.into_iter().zip(&mut cache.0))
    {
        total += amplitude
            * value_noise(
                seed ^ octave.wrapping_mul(0x9e37_79b9_7f4a_7c15),
                point,
                cell,
                cached,
            );
    }
    total
}

/// Distance of `point` from the Planet's centre. `sqrt` is correctly rounded, so exact everywhere.
fn distance(point: [f64; 3]) -> f64 {
    (point[0] * point[0] + point[1] * point[1] + point[2] * point[2]).sqrt()
}

/// The Voxel at `coord`: `None` for air.
fn voxel(seed: u64, coord: VoxelCoord, cache: &mut ReliefCache) -> Option<Material> {
    let dist = distance(coord.0.map(f64::from));
    // How far below the (noise-perturbed) surface this Voxel is.
    let depth = f64::from(PLANET_RADIUS) + relief(seed, coord.0, cache) - dist;
    if depth <= 0.0 {
        None
    } else if depth < SOIL_DEPTH {
        Some(SOIL)
    } else {
        Some(ROCK)
    }
}

/// Generates the brick at `coord`.
pub fn generate_brick(seed: u64, coord: BrickCoord) -> Brick {
    // Bricks far from the surface are uniform, which spares evaluating 512 noise samples. A
    // Voxel sits at origin + 0..=7 and `centre` is at origin + 4, so a Voxel is at most
    // 4 * sqrt(3) = 6.93 from `centre`. REACH = 7.0 leaves a margin of only 0.07: do not tighten
    // it. The surface lies within MAX_RELIEF of PLANET_RADIUS, so these bounds agree with
    // `voxel` (a test checks this).
    const REACH: f64 = 7.0;
    let origin = coord.origin().0.map(f64::from);
    let centre = distance(origin.map(|o| o + f64::from(BRICK_SIZE) / 2.0));
    let radius = f64::from(PLANET_RADIUS);
    if centre - REACH > radius + MAX_RELIEF {
        return Brick::AIR;
    }
    if centre + REACH < radius - MAX_RELIEF - SOIL_DEPTH {
        return Brick::solid(ROCK);
    }
    let mut brick = Brick::AIR;
    let mut cache = ReliefCache::default();
    for z in 0..8 {
        for y in 0..8 {
            for x in 0..8 {
                let local = [x, y, z];
                brick.set(local, voxel(seed, coord.voxel(local), &mut cache));
            }
        }
    }
    brick
}

/// Generates every non-air brick in the box from `min` to `max` inclusive.
pub fn generate_region(seed: u64, min: BrickCoord, max: BrickCoord) -> BrickStore {
    generate_box(seed, min, max, false)
}

/// Generates the whole test Planet except its core: every non-air brick that is not wholly inside
/// [`CORE_RADIUS`]. The core is a ball of uniform [`ROCK`] about 24 million bricks big, which
/// the store represents as its source [`CORE`], without a brick per cell. About 2.6 million
/// bricks remain; generating them takes about 20 seconds on eight cores in a release build.
///
/// Every brick that is not wholly inside the core and not air is held, which is what makes the
/// coarse levels that [`CORE`] helps to make true to the Planet (see [`brick_store::BrickSource`]).
pub fn generate_planet(seed: u64) -> BrickStore {
    // The surface reaches PLANET_RADIUS + MAX_RELIEF, which is inside this many bricks.
    let extent = (PLANET_RADIUS + MAX_RELIEF as i32) / BRICK_SIZE + 1;
    generate_box(
        seed,
        BrickCoord([-extent; 3]),
        BrickCoord([extent; 3]),
        true,
    )
}

/// Slabs of constant x are generated on all available cores. A brick depends only on its
/// coordinate, so the result does not depend on the thread count or on scheduling.
fn generate_box(seed: u64, min: BrickCoord, max: BrickCoord, skip_core: bool) -> BrickStore {
    let found = par_bricks(min, max, |coord| {
        if skip_core && coord.within_ball(CORE_RADIUS) {
            return None;
        }
        Some(generate_brick(seed, coord)).filter(|brick| !brick.is_air())
    });
    let mut store = BrickStore::new();
    for (coord, brick) in found {
        store.insert(coord, brick);
    }
    if skip_core {
        store.set_source(CORE);
    }
    store
}

/// The bricks that `keep` returns for each coordinate in the box from `min` to `max` inclusive,
/// in the order of `x`, then `y`, then `z` whatever the threads. Columns of constant x and y are
/// the pieces, taken by the next free thread among the machine's (this is the load, and the ring
/// the player waits for: all of them, [`machine::threads`]); they were slabs of constant x (about
/// a hundred of them for the spawn ring, so that a slab that held the surface left the others
/// idle at the end).
fn par_bricks<T: Send>(
    min: BrickCoord,
    max: BrickCoord,
    keep: impl Fn(BrickCoord) -> Option<T> + Sync,
) -> Vec<(BrickCoord, T)> {
    par_bricks_on(machine::threads(), min, max, keep)
}

/// [`par_bricks`] on `threads` threads (the tests make the same bricks on one, four and all).
fn par_bricks_on<T: Send>(
    threads: usize,
    min: BrickCoord,
    max: BrickCoord,
    keep: impl Fn(BrickCoord) -> Option<T> + Sync,
) -> Vec<(BrickCoord, T)> {
    let rows = (max.0[1] - min.0[1] + 1).max(0) as usize;
    let columns = (max.0[0] - min.0[0] + 1).max(0) as usize * rows;
    machine::par_pieces(columns, threads, |n| {
        let (x, y) = (min.0[0] + (n / rows) as i32, min.0[1] + (n % rows) as i32);
        (min.0[2]..=max.0[2])
            .filter_map(|z| {
                let coord = BrickCoord([x, y, z]);
                keep(coord).map(|brick| (coord, brick))
            })
            .collect::<Vec<_>>()
    })
    .into_iter()
    .flatten()
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: u64 = 0xB4A7_A9AC;

    /// The inline rounding and flooring are the library's, at every half and its neighbours, over
    /// numbers of every size, and past what an `i32` holds.
    #[test]
    fn rounding_and_flooring_inline_are_the_librarys() {
        let check = |x: f64| {
            assert_eq!(round_i32(x), x.round() as i32, "round {x:e}");
            assert_eq!(floor_i32(x), x.floor() as i32, "floor {x:e}");
        };
        let beside = |x: f64| {
            for v in [x.next_down().next_down(), x.next_down(), x, x.next_up()] {
                check(v);
                check(-v);
            }
        };
        for n in 0..100_000 {
            beside(f64::from(n));
            beside(f64::from(n) + 0.5);
        }
        let mut two = 1.0;
        for _ in 0..70 {
            beside(two);
            beside(two + 0.5);
            beside(two - 0.5);
            two *= 2.0;
        }
        for x in [0.0, f64::MIN_POSITIVE, f64::MAX, f64::INFINITY, f64::NAN] {
            check(x);
            check(-x);
        }
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..1_000_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            check(f64::from_bits(state));
            check((state >> 24) as f64 / 1024.0 - (1u64 << 29) as f64);
        }
    }

    /// Brick coordinate range along +x that crosses the surface (voxel x = 1440 to 1559).
    const SURFACE_SPAN: std::ops::RangeInclusive<i32> = 180..=194;

    fn along_x(seed: u64) -> Vec<Brick> {
        SURFACE_SPAN
            .map(|x| generate_brick(seed, BrickCoord([x, 0, 0])))
            .collect()
    }

    #[test]
    fn the_distance_shortcuts_agree_with_evaluating_every_voxel() {
        let near_surface = [[186, 0, 0], [-188, 2, 1], [0, 0, -189], [110, 110, 110]];
        let others = [
            [0, 0, 0],
            [-1, -1, -1],
            [150, 0, 0],
            [195, 0, 0],
            [300, 300, 300],
        ];
        for c in near_surface.into_iter().chain(others) {
            let coord = BrickCoord(c);
            let brick = generate_brick(SEED, coord);
            for i in 0..512usize {
                let local = [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8];
                assert_eq!(
                    brick.get(local),
                    voxel(SEED, coord.voxel(local), &mut ReliefCache::default()),
                    "{c:?} {local:?}"
                );
            }
        }
    }

    /// Worlds already generated hold these ids; changing what they mean needs a
    /// `GENERATOR_VERSION` bump and new golden hashes.
    #[test]
    fn rock_and_soil_are_materials_of_the_shared_table() {
        let table = materials::MaterialTable::built_in();
        assert_eq!(table.get(ROCK).map(|d| d.name.as_str()), Some("rock"));
        assert_eq!(table.get(SOIL).map(|d| d.name.as_str()), Some("soil"));
    }

    #[test]
    fn the_centre_is_uniform_rock_and_far_space_is_air() {
        let core = generate_brick(SEED, BrickCoord([0, 0, 0]));
        assert!(core.is_uniform() && core.get([0, 0, 0]) == Some(ROCK));
        assert!(generate_brick(SEED, BrickCoord([-1, -1, -1])).is_uniform());
        assert!(generate_brick(SEED, BrickCoord([400, 0, 0])).is_air());
        assert!(generate_brick(SEED, BrickCoord([i32::MIN / 8, i32::MAX / 8, 5])).is_air());
    }

    #[test]
    fn crossing_the_surface_goes_rock_then_mixed_then_air() {
        let bricks = along_x(SEED);
        assert!(bricks.first().unwrap().get([0, 0, 0]) == Some(ROCK));
        assert!(bricks.first().unwrap().is_uniform());
        assert!(bricks.last().unwrap().is_air());
        assert!(bricks.iter().any(|b| !b.is_uniform()));
    }

    #[test]
    fn a_planet_without_its_core_reads_the_core_as_rock() {
        let store = generate_box(SEED, BrickCoord([-3; 3]), BrickCoord([3; 3]), true);
        assert!(store.is_empty());
        assert_eq!(
            *store.brick_at(0, BrickCoord([0, 0, 0])),
            Brick::solid(ROCK)
        );
        // Well outside the core, nothing is implied.
        assert!(store.brick_at(0, BrickCoord([300, 0, 0])).is_air());
        // A region holds the bricks it is asked for, core or not, and implies nothing.
        let region = generate_region(SEED, BrickCoord([0; 3]), BrickCoord([1; 3]));
        assert!(region.brick_at(0, BrickCoord([3, 3, 3])).is_air());
    }

    #[test]
    fn soil_covers_rock_along_a_surface_column() {
        let column: Vec<_> = (1440..1560)
            .map(|x| brick_store_get(SEED, VoxelCoord([x, 3, 3])))
            .collect();
        let first_soil = column.iter().position(|v| *v == Some(SOIL)).unwrap();
        let first_air = column.iter().position(|v| v.is_none()).unwrap();
        assert!(column[..first_soil].iter().all(|v| *v == Some(ROCK)));
        assert!(
            column[first_soil..first_air]
                .iter()
                .all(|v| *v == Some(SOIL))
        );
        assert!(column[first_air..].iter().all(|v| v.is_none()));
    }

    fn brick_store_get(seed: u64, v: VoxelCoord) -> Option<Material> {
        generate_brick(seed, v.brick()).get(v.local())
    }

    #[test]
    fn the_same_seed_gives_identical_bricks_and_another_seed_does_not() {
        let hashes = |seed| {
            along_x(seed)
                .iter()
                .map(Brick::content_hash)
                .collect::<Vec<_>>()
        };
        assert_eq!(hashes(SEED), hashes(SEED));
        assert_ne!(hashes(SEED), hashes(SEED + 1));
    }

    #[test]
    fn relief_stays_within_the_bound_the_classifier_relies_on() {
        for i in -300..300 {
            let r = relief(
                SEED,
                [i * 7, i * 13 - 5, i * -11],
                &mut ReliefCache::default(),
            );
            assert!(r.abs() <= MAX_RELIEF, "{r}");
        }
    }

    #[test]
    fn a_region_is_the_same_every_run_and_matches_per_brick_generation() {
        let (min, max) = (BrickCoord([-2, 183, -2]), BrickCoord([2, 190, 2]));
        let a = generate_region(SEED, min, max);
        let b = generate_region(SEED, min, max);
        assert_eq!(a.sorted_coords(), b.sorted_coords());
        assert!(!a.is_empty());
        for coord in a.sorted_coords() {
            let expected = generate_brick(SEED, coord).content_hash();
            assert_eq!(a.brick(coord).unwrap().content_hash(), expected);
            assert_eq!(b.brick(coord).unwrap().content_hash(), expected);
        }
        // Air is left out of the store, solid and mixed bricks are kept.
        assert!(
            a.sorted_coords()
                .iter()
                .all(|&c| !a.brick(c).unwrap().is_air())
        );
        assert!(a.brick(BrickCoord([0, 183, 0])).is_some());
        assert!(a.brick(BrickCoord([0, 190, 0])).is_none());
    }

    #[test]
    fn everything_inside_the_core_radius_is_rock() {
        // Bricks straddling the core boundary, on the axes and on diagonals.
        for c in [
            [181, 0, 0],
            [-182, 1, 0],
            [0, 0, 182],
            [105, 105, 105],
            [-104, 104, 106],
        ] {
            let coord = BrickCoord(c);
            let brick = generate_brick(SEED, coord);
            for i in 0..512usize {
                let local = [(i % 8) as u8, (i / 8 % 8) as u8, (i / 64) as u8];
                let v = coord.voxel(local).0;
                let d2: i64 = v.iter().map(|&c| i64::from(c).pow(2)).sum();
                if d2 <= i64::from(CORE_RADIUS).pow(2) {
                    assert_eq!(brick.get(local), Some(ROCK), "{c:?} {local:?}");
                }
            }
        }
    }

    #[test]
    fn skipping_the_core_leaves_out_only_core_bricks() {
        // A box straddling the core boundary along +x.
        let (min, max) = (BrickCoord([178, -3, -3]), BrickCoord([186, 3, 3]));
        let full = generate_box(SEED, min, max, false);
        let skipped = generate_box(SEED, min, max, true);
        assert!(skipped.len() < full.len());
        for coord in full.sorted_coords() {
            assert_eq!(
                skipped.brick(coord).is_none(),
                coord.within_ball(CORE_RADIUS),
                "{coord:?}"
            );
        }
    }

    /// The bricks of a box that holds the surface and caves, as (coordinate, content hash) in the
    /// order they come out in, on `threads` threads.
    fn box_hashes(threads: usize) -> Vec<(BrickCoord, u64)> {
        let (min, max) = (BrickCoord([176, -5, -5]), BrickCoord([184, 5, 5]));
        par_bricks_on(threads, min, max, |coord| {
            Some(generate_brick(SEED, coord)).filter(|brick| !brick.is_air())
        })
        .into_iter()
        .map(|(coord, brick)| (coord, brick.content_hash()))
        .collect()
    }

    #[test]
    fn the_bricks_of_a_box_are_the_same_at_1_4_and_all_threads_in_the_same_order() {
        let alone = box_hashes(1);
        assert!(alone.len() > 100, "the box holds ground ({})", alone.len());
        assert!(
            alone.windows(2).all(|w| w[0].0 < w[1].0),
            "in the order of x, then y, then z"
        );
        for threads in machine::thread_counts([4, machine::threads(), 3 * machine::threads()]) {
            assert_eq!(box_hashes(threads), alone, "{threads} threads");
        }
    }
}
