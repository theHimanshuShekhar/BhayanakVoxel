//! The water side table's entries (#366, `docs/water.md` "The water data", ADR 0014): what the
//! generator knows of the water in a brick that its Voxels do not say, made with the brick by the
//! thread that made it ([`BrickSource::water`]).
//!
//! **Which bricks have one.** A brick that holds river or lake water: a Voxel of Material water at
//! or above the sea's radius (the sea's own water is below it, and has no entry: its flow is zero
//! and its calm is the open sea's), with a river's channel or a lake's water reaching the brick
//! ([`Near::water_at`]). A brick with no water, a brick of the sea, and a brick an Edit made have
//! none. A drop that has no water in its brick has none either: there is no water face there to
//! shade, and ticket 4's curtain brings the water to the fall's bricks. Nothing about a Voxel
//! changes: [`crate::GENERATOR_VERSION`] and the goldens are as they were.
//!
//! **What is in it.** The entry's fields are quantised to integers from the brick's middle, so the
//! same entry is made at any thread count (ADR 0003: `+ - * /` and `sqrt` only).
//!
//! - **Flow** (river): the unit tangent of the nearest channel's polyline, downstream, times the
//!   speed. The speed is from the river's width (the root of its drainage, so bigger rivers run
//!   faster) and the slope of its surface along the edge, clamped ([`rivers::WaterAt`]). A lake has
//!   none.
//! - **Calm:** a lake's is the share of the 5 by 5 texels about the brick's that are under the
//!   same lake (its fetch: a pond of a texel is nearly still, and a lake of a few kilometres is as
//!   rough as the sea); a river's is its width, to half the sea's at 113 m.
//! - **Flags:** a river, and a fall where the stretch is steeper than [`rivers::STEEP`] or the
//!   brick is by a ledge ([`Near::ledge_near`], `by_a_fall`'s rule).
//!
//! **At coarse levels** the brick's middle is the point (the channel nearest the centre, as the
//! spec has it), and a river below the level's cutoff has no channel and so no entry
//! ([`rivers::CUTOFF`]).

use crate::parts::{self, Part};
use brick_store::{Brick, BrickCoord, BrickView, FLOW_STEP, WaterEntry, is_wet};

use super::{ICE_THICKNESS, Planet, SLACK, Samples, distance, radii_of_box};
use crate::biomes;
use crate::rivers::{Near, WaterAt};
use crate::world_map::NO_LAKE;
use brick_store::BRICK_SIZE;

/// A river's calm, in 255ths of the open sea's, is its width in metres times this, to
/// [`RIVER_CALM_MOST`]: the widest river is about half as rough as the sea.
const RIVER_CALM_PER_METRE: f64 = 1.1;
const RIVER_CALM_MOST: f64 = 128.0;

/// How many widths of a brick under a lake's surface a brick of water alone has an entry down to
/// (the surface brick and the two under it, and one more for the margin). Water on water stays
/// buried under 3a, and 3b's ray reads only the surface brick's entry, so the rest of the depths
/// have no face to shade (`docs/water.md`, "Which bricks have an entry").
const LAKE_DEPTH_BRICKS: f64 = 3.0;

/// The most a flow byte holds, either way.
const FLOW_BYTE: f64 = 127.0;

impl Planet {
    /// The water entry of `brick`, the brick that [`Planet::generate`] gave for `coord` of
    /// mip `level`: none unless it holds river or lake water (see the module docs). Costs nothing
    /// for a brick with no water, and a few hundred nanoseconds for one that has some: the
    /// rivers `Near` it are found by the same scan that made it (a thread keeps the last few).
    pub fn water_entry(
        &self,
        level: usize,
        coord: BrickCoord,
        brick: &Brick,
    ) -> Option<WaterEntry> {
        let _part = parts::scope(Part::Water);
        if !holds_water(brick) {
            return None;
        }
        let samples = Samples::new(level, coord);
        let sea = self.shape.sea;
        let (near, far) = samples.radii();
        // The sea's water is under its radius; the rest is a river's or a lake's.
        if far < sea || (near < sea && !has_water_above(brick, &samples, sea)) {
            return None;
        }
        let river = Near::build(&self.map, &samples.corners_with_neighbours(), samples.size)?;
        let middle = samples.first.map(|f| f + 3.5 * samples.size);
        let (calm, flow, flags) = match river.water_at(middle, samples.size)? {
            WaterAt::River {
                flow,
                speed,
                width,
                fall,
            } => {
                let up = middle;
                let (a, _) = WaterEntry::new(up, [0, 0], 0, 0).frame();
                let (b, c) = ((a + 1) % 3, (a + 2) % 3);
                let step = f64::from(FLOW_STEP);
                let byte = |component: f64| -> i8 {
                    let steps = component * speed / step;
                    // Rounded half away from zero, and kept inside a byte.
                    let rounded = if steps < 0.0 {
                        steps - 0.5
                    } else {
                        steps + 0.5
                    };
                    rounded.clamp(-FLOW_BYTE, FLOW_BYTE) as i8
                };
                let calm = (width * RIVER_CALM_PER_METRE).min(RIVER_CALM_MOST) as u8;
                let flags = WaterEntry::RIVER | if fall { WaterEntry::FALL } else { 0 };
                (calm, [byte(flow[b]), byte(flow[c])], flags)
            }
            WaterAt::Lake { level, centre } => {
                // The depths of a lake are bricks of water, one Material, and the bricks of a
                // lake that is 20 m deep are most of the bricks over it: a third of a ring that is
                // over a lake (#366, measured). A brick of one Material that is more than
                // `LAKE_DEPTH_BRICKS` of its own widths under the surface has no entry, and the
                // table is the surface's bricks and the shore's. It holds because ticket 3a
                // (ADR 0007 as amended) un-buries the bed, to the tier's reach, and leaves water
                // on water buried as it was: no face of a brick down there is drawn, and ticket
                // 3b's ray needs only the entry of the surface brick it hits. Widths of the
                // brick, not metres, so the table is the same at every tier.
                if let BrickView::Solid(_) = brick.view()
                    && far + LAKE_DEPTH_BRICKS * 8.0 * samples.size <= sea + level
                {
                    return None;
                }
                (self.lake_calm(centre, level), [0, 0], 0)
            }
        };
        Some(WaterEntry::new(middle, flow, calm, flags))
    }

    /// Whether a sea Plant (#531) can stand in the water of the brick at `coord` of mip `level`:
    /// the one place that says where the sea's water is not only water, and every proof that a
    /// brick is plain water asks it. It is of the Voxels of level 0 under the brick, so
    /// geometry, and never `false` where a strand of seagrass or of kelp is.
    pub fn sea_plants_may_stand(&self, level: usize, coord: BrickCoord) -> bool {
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] })
        });
        let radii = radii_of_box(low, high);
        self.seagrass_in_box(&corners, radii, 0.0)
            || self.kelp_in_box(level, &corners, radii)
            || self.mangroves_in_box(&corners, radii)
    }

    /// Whether every Voxel of level 0 under the brick at `coord` of mip `level` is water and
    /// nothing else, for certain and without generating it: [`Planet::see_through`], where no sea
    /// Plant can stand.
    pub fn clear_water(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = parts::scope(Part::Water);
        !self.sea_plants_may_stand(level, coord) && self.see_through(level, coord)
    }

    /// Whether every Voxel of level 0 under the brick at `coord` of mip `level` is water or stands
    /// in water (a sea Plant), for certain and without generating it, at any depth: it is wholly
    /// above the ground and wholly below sea level, and no ice on a polar sea is in it. It is the
    /// sea proof that [`Planet::solid_below`] has with the ice left out (the generator makes the
    /// same bricks `Brick::solid(WATER)` by the same bounds, where no sea Plant stands). `false`
    /// means that it is not known: the water of a lake or a river is not proved here, only the
    /// brick says it (ADR 0014, ticket 3a).
    pub fn see_through(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = parts::scope(Part::Water);
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, far) = radii_of_box(low, high);
        let sea = self.shape.sea;
        if far >= sea {
            return false;
        }
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| if i >> a & 1 == 0 { low[a] } else { high[a] })
        });
        let (_, highest) = self.ground_range(&corners, width);
        if sea + highest - near + SLACK > 0.0 {
            return false;
        }
        far < sea - ICE_THICKNESS
            || self
                .map
                .ground_over_sized(&corners, width)
                .is_some_and(|set| {
                    set.biomes()
                        .iter()
                        .all(|&id| !biomes::table().get(id).sea_ice)
                })
    }

    /// Whether some part of the brick at `coord` of mip `level` is within the reach (the tier's D,
    /// [`Planet::with_water_reach`]) under the surface of the water over it: the sea's (sea
    /// level), a lake's (its level) or a river's (the lowest and the highest its water is over the brick, as
    /// the bounds on the ground have them: a fall has two pools). Geometry alone, with nothing said of what is in the brick:
    /// the readers combine it with [`Planet::clear_water`] or with the brick. A pure function of
    /// the seed, the map, the brick and the reach, in the operations ADR 0003 lists, so the same
    /// at any thread count. Always `false` for a Planet with no reach.
    pub fn water_surface_in_reach(&self, level: usize, coord: BrickCoord) -> bool {
        let _part = parts::scope(Part::Water);
        let reach = self.water_reach;
        if reach <= 0.0 {
            return false;
        }
        let width = f64::from(BRICK_SIZE) * f64::from(1u32 << level);
        let low = coord.0.map(|c| f64::from(c) * width);
        let high = low.map(|l| l + width);
        let (near, far) = radii_of_box(low, high);
        let sea = self.shape.sea;
        // Every surface is at sea level or above it, so a brick more than the reach below the sea
        // has none within reach.
        if far + reach < sea {
            return false;
        }
        if near <= sea {
            return true;
        }
        // Above sea level: a lake's or a river's surface, if one is over the brick.
        let samples = Samples::new(level, coord);
        let Some(river) = Near::build(&self.map, &samples.corners_with_neighbours(), samples.size)
        else {
            return false;
        };
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        let found = river.bounds(&corners, (0.0, 0.0), (0.0, 0.0));
        // The water over the brick is between its lowest surface and its highest (a brick over a
        // fall has an upper pool and a lower one). Some part of the brick is within the reach of
        // one of them when its bottom is no higher than the highest surface and its top is no more
        // than the reach under the lowest: measured from the highest alone, the bed under the lower
        // pool would read as out of reach.
        let (highest, lowest) = (sea + found.water, sea + found.water_low);
        highest.is_finite() && lowest.is_finite() && near <= highest && far + reach >= lowest
    }

    /// How rough a lake of `level` (Voxels above sea level) is at the texel under `centre`, from
    /// 0 to 255: the share of the 5 by 5 texels about it that are under a lake of that level.
    fn lake_calm(&self, centre: [f64; 3], level: f64) -> u8 {
        let map = &self.map;
        let (face, x, y) = map.position_of(centre);
        let (i, j) = (x as i32, y as i32);
        let mut under = 0u32;
        for dj in -2..=2 {
            for di in -2..=2 {
                let (f, ti, tj) = map.resolve(face, i + di, j + dj);
                let texel = map.texel(f, ti, tj);
                under += u32::from(texel.lake != NO_LAKE && map.lake_level(texel.lake) == level);
            }
        }
        (under * 255 / 25) as u8
    }
}

/// Whether `brick` has any Voxel of water, or one that stands in water.
fn holds_water(brick: &Brick) -> bool {
    match brick.view() {
        BrickView::Air => false,
        BrickView::Solid(material) => is_wet(material),
        BrickView::Mixed { palette, .. } => palette.iter().any(|&m| is_wet(m)),
    }
}

/// Whether a Voxel of water of `brick` (sampled at `samples`) is at or above the sea's radius.
fn has_water_above(brick: &Brick, samples: &Samples, sea: f64) -> bool {
    (0..512usize).any(|k| {
        let local = [k & 7, k >> 3 & 7, k >> 6].map(|v| v as u8);
        brick.get(local).is_some_and(is_wet) && distance(samples.at(local)) >= sea
    })
}

#[cfg(test)]
mod tests {
    use super::super::WATER;
    use super::*;
    use crate::planet::tests::planet;
    use crate::world_map::NO_RECEIVER;
    use brick_store::{BRICK_SIZE, water_hash};

    const SEED: u64 = 0xB4A7_A9AC;

    /// Bricks of level `level` near the river and lake texels of the test Planet's map, chosen by
    /// a hash (the same ones every run), at the ground, above it and under it.
    fn bricks_near_water(level: usize, count: usize, salt: i32) -> Vec<BrickCoord> {
        let map = planet().map();
        let mut texels = Vec::new();
        for f in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(f, i, j);
                    if t.lake != NO_LAKE
                        || (t.drainage >= map.river_threshold() && t.receiver != NO_RECEIVER)
                    {
                        texels.push((f, i, j));
                    }
                }
            }
        }
        let size = f64::from(BRICK_SIZE << level);
        let voxel = f64::from(1u32 << level);
        (0..count as i32)
            .map(|k| {
                let h = |n: i32| crate::hash(SEED ^ 0x366, [k, n, salt]);
                let (f, i, j) = texels[h(0) as usize % texels.len()];
                let spread = std::f64::consts::FRAC_PI_2 / f64::from(map.size()) * 0.5;
                // The map is read at the shared warp's place (#417): the physical ground of a
                // river or lake texel is where the warp moves a point to that texel, so invert it.
                let middle = map
                    .warp()
                    .inverse_direction(map.texel_direction(f, i, j), voxel);
                let shifted: [f64; 3] = std::array::from_fn(|a| {
                    middle[a] + ((h(1 + a as i32) % 2001) as f64 / 1000.0 - 1.0) * spread
                });
                let d = shifted.map(|c| c / distance(shifted));
                let height = planet().ground_height(d) + ((h(5) % 4) as f64 - 1.0) * size;
                let radius = planet().sea_radius() + height;
                let voxel = d.map(|c| (c * radius).round() as i32);
                (0..level).fold(brick_store::VoxelCoord(voxel).brick(), |c, _| c.parent())
            })
            .collect()
    }

    /// The bricks of levels 0 to 8 near water, made, with their entries.
    fn made(level: usize, count: usize) -> Vec<(BrickCoord, Brick, Option<WaterEntry>)> {
        bricks_near_water(level, count, level as i32)
            .into_iter()
            .map(|coord| {
                let brick = planet().generate(level, coord);
                let entry = planet().water_entry(level, coord, &brick);
                (coord, brick, entry)
            })
            .collect()
    }

    /// Whether a Voxel of the brick is water at or over the sea's radius, worked out Voxel by
    /// Voxel as `water_entry` says it must be.
    fn has_river_or_lake_water(level: usize, coord: BrickCoord, brick: &Brick) -> bool {
        let samples = Samples::new(level, coord);
        has_water_above(brick, &samples, planet().sea_radius())
    }

    /// Whether a face of the brick at `coord` of `level` is open to air: a Voxel of the layer
    /// that touches it, in the brick next to it, is air. That is where a water face of the brick
    /// would show, so a brick with none of them can draw no water of its own.
    fn has_a_face_open_to_air(level: usize, coord: BrickCoord) -> bool {
        let last = BRICK_SIZE as usize - 1;
        (0..3).any(|axis| {
            [-1i32, 1].into_iter().any(|step| {
                let mut next = coord.0;
                next[axis] += step;
                let next = planet().generate(level, BrickCoord(next));
                // The layer of `next` that touches `coord`: the first one going up, the last
                // one going down.
                let layer = if step > 0 { 0 } else { last };
                (0..BRICK_SIZE as usize * BRICK_SIZE as usize).any(|k| {
                    let mut local = [0usize; 3];
                    local[axis] = layer;
                    local[(axis + 1) % 3] = k % BRICK_SIZE as usize;
                    local[(axis + 2) % 3] = k / BRICK_SIZE as usize;
                    next.get(local.map(|v| v as u8)).is_none()
                })
            })
        })
    }

    #[test]
    fn a_brick_has_an_entry_exactly_when_it_holds_river_or_lake_water_that_the_channels_reach() {
        let (mut with, mut without_water, mut sea_only, mut deep) = (0, 0, 0, 0);
        for level in 0..=8 {
            for (coord, brick, entry) in made(level, 150) {
                let wet = has_river_or_lake_water(level, coord, &brick);
                if entry.is_some() {
                    assert!(wet, "level {level} {coord:?}: an entry and no river water");
                    with += 1;
                } else if wet {
                    // Water above the sea that no channel or lake claims is a brick the near
                    // scan did not reach: it must not happen. The one that has none is a brick
                    // of water alone, deep under a lake's surface (`LAKE_DEPTH_BRICKS`).
                    assert!(
                        matches!(brick.view(), BrickView::Solid(WATER)),
                        "level {level} {coord:?} has river water and no entry"
                    );
                    // The rule rests on this: a brick without an entry has no face open to air,
                    // so it can show no water face that wants one.
                    assert!(
                        !has_a_face_open_to_air(level, coord),
                        "level {level} {coord:?} has no entry and a face open to air"
                    );
                    deep += 1;
                } else if holds_water(&brick) {
                    sea_only += 1;
                } else {
                    without_water += 1;
                }
            }
        }
        assert!(
            with > 40 && without_water > 40 && sea_only > 0,
            "{with} with, {without_water} dry, {sea_only} of the sea, {deep} deep in a lake"
        );
    }

    #[test]
    fn a_brick_of_water_alone_deep_under_a_lakes_surface_has_no_entry_and_the_surfaces_bricks_have_one()
     {
        let map = planet().map();
        let (mut deep, mut surface) = (0, 0);
        'texels: for f in 0..6 {
            for j in 0..map.size() {
                for i in 0..map.size() {
                    let t = map.texel(f, i, j);
                    if t.lake == NO_LAKE {
                        continue;
                    }
                    // Deep in the lake, away from the inflow and outflow where a river edge can
                    // still reach the brick with its fall (the lake's shore and streams).
                    if (0..8).any(|slot| {
                        map.neighbour8(f, i, j, slot)
                            .is_none_or(|(nf, ni, nj)| map.texel(nf, ni, nj).lake != t.lake)
                    }) {
                        continue;
                    }
                    let level = map.lake_level(t.lake);
                    // The map is read at the shared warp's place (#417): the physical ground of
                    // a lake texel is where the warp moves a point to that texel, so invert it.
                    let d = map
                        .warp()
                        .inverse_direction(map.texel_direction(f, i, j), 1.0);
                    let at = |radius: f64| {
                        let voxel = d.map(|c| (c * radius).round() as i32);
                        let coord = brick_store::VoxelCoord(voxel).brick();
                        let brick = planet().generate(0, coord);
                        let entry = planet().water_entry(0, coord, &brick);
                        (coord, brick, entry)
                    };
                    let sea = planet().sea_radius();
                    // Five bricks under the surface, and a Voxel under it.
                    let (deep_coord, under, entry) = at(sea + level - 44.0);
                    if matches!(under.view(), BrickView::Solid(WATER)) {
                        assert_eq!(entry, None, "texel {f} {i} {j}: deep water has an entry");
                        assert!(
                            !has_a_face_open_to_air(0, deep_coord),
                            "texel {f} {i} {j}: deep water with a face open to air"
                        );
                        deep += 1;
                        let (_, top, entry) = at(sea + level - 1.0);
                        assert!(holds_water(&top) && entry.is_some(), "texel {f} {i} {j}");
                        surface += 1;
                    }
                    if deep >= 8 {
                        break 'texels;
                    }
                }
            }
        }
        assert!(
            deep >= 4 && surface == deep,
            "{deep} deep, {surface} at the surface"
        );
    }

    #[test]
    fn an_entry_is_a_rivers_or_a_lakes_and_its_flow_is_tangent_and_no_faster_than_the_clamp() {
        let (mut rivers, mut lakes) = (0, 0);
        for level in 0..=8 {
            for (coord, _, entry) in made(level, 150) {
                let Some(entry) = entry else { continue };
                let up = Samples::new(level, coord)
                    .first
                    .map(|f| f + 3.5 * f64::from(1u32 << level));
                let v = entry.velocity(up);
                let along: f64 = (0..3).map(|a| v[a] * up[a]).sum::<f64>() / distance(up);
                let speed = distance(v);
                assert!(speed <= brick_store::FLOW_MAX + 0.2, "{speed} m/s");
                // Tangent up to the rounding of two bytes of 1/16 m/s.
                assert!(along.abs() < 1e-9, "{along} along up");
                if entry.is_river() {
                    rivers += 1;
                    assert!(speed >= 0.2, "a river at {speed} m/s");
                } else {
                    lakes += 1;
                    assert_eq!(entry.flow, [0, 0], "a lake does not flow");
                }
            }
        }
        assert!(
            rivers > 20 && lakes > 5,
            "{rivers} river bricks, {lakes} lake bricks"
        );
    }

    /// A lake of one texel is nearly still and one of many is as rough as the sea; a river's calm
    /// is its width.
    #[test]
    fn a_lakes_calm_is_its_fetch_and_a_rivers_its_width() {
        let mut calms: Vec<(u8, bool)> = Vec::new();
        for level in 0..=5 {
            for (_, _, entry) in made(level, 150) {
                if let Some(e) = entry {
                    calms.push((e.calm, e.is_river()));
                }
            }
        }
        let lake: Vec<u8> = calms.iter().filter(|c| !c.1).map(|c| c.0).collect();
        let river: Vec<u8> = calms.iter().filter(|c| c.1).map(|c| c.0).collect();
        assert!(!lake.is_empty() && !river.is_empty());
        assert!(
            lake.iter().min() < lake.iter().max(),
            "lakes differ in fetch: {lake:?}"
        );
        assert!(
            river.iter().all(|&c| c <= RIVER_CALM_MOST as u8),
            "{river:?}"
        );
        assert!(
            river.iter().min() < river.iter().max(),
            "rivers differ in width"
        );
    }

    #[test]
    fn a_brick_of_the_open_sea_has_no_entry() {
        // Far from every river: under the sea at the south of the world.
        let sea = planet().sea_radius();
        let coord = brick_store::VoxelCoord([0, 0, -(sea as i32) + 100]).brick();
        let brick = planet().generate(0, coord);
        assert!(planet().water_entry(0, coord, &brick).is_none());
        let wet = Brick::solid(WATER);
        let sea_brick = brick_store::VoxelCoord([0, 0, -(sea as i32) + 80]).brick();
        assert!(planet().water_entry(0, sea_brick, &wet).is_none());
    }

    /// Some bricks are falls, from a ledge or a steep stretch, and most river bricks are not.
    #[test]
    fn some_river_bricks_are_falls_and_most_are_not() {
        let (mut falls, mut rivers) = (0, 0);
        for level in 0..=6 {
            for (_, _, entry) in made(level, 250) {
                if let Some(e) = entry.filter(WaterEntry::is_river) {
                    rivers += 1;
                    falls += usize::from(e.is_fall());
                }
            }
        }
        assert!(
            falls > 0 && falls * 4 < rivers,
            "{falls} falls of {rivers} river bricks"
        );
    }

    /// The entries of bricks round a river, a lake, a fall and a coast are the same at 1, 4 and all
    /// threads, level by level, and their hash is pinned: a change to the side table changes this
    /// number and no golden.
    #[test]
    fn the_entries_are_the_same_at_1_4_and_all_threads_and_their_hash_is_pinned() {
        let hash = |threads: usize| -> u64 {
            let mut all = Vec::new();
            for level in [0usize, 1, 2, 4, 6, 8] {
                let coords = bricks_near_water(level, 300, 900 + level as i32);
                let entries = machine::par_map(&coords, 4, threads, |&coord| {
                    let brick = planet().generate(level, coord);
                    planet().water_entry(level, coord, &brick)
                });
                all.extend(
                    coords
                        .iter()
                        .zip(entries)
                        .filter_map(|(&c, e)| Some((level, c, e?))),
                );
            }
            assert!(all.len() > 100, "{} entries", all.len());
            water_hash(all)
        };
        let alone = hash(1);
        for threads in machine::thread_counts([4, machine::threads()]) {
            assert_eq!(hash(threads), alone, "{threads} threads");
        }
        assert_eq!(
            alone, PINNED_ENTRY_HASH,
            "the side table changed: {alone:#018x}"
        );
    }

    /// The curtain's Voxels and the entries of fall bricks are the same at 1, 4 and all
    /// threads, level by level: each fall-flagged brick's content hash (its Voxels, the curtain
    /// among them) and its entry.
    #[test]
    fn fall_bricks_and_their_entries_are_the_same_at_1_4_and_all_threads() {
        let hash = |threads: usize| -> u64 {
            let mut found: Vec<(usize, BrickCoord, u64)> = Vec::new();
            for level in [0usize, 1, 2, 4] {
                let coords = bricks_near_water(level, 900, 5000 + level as i32);
                let made = machine::par_map(&coords, 4, threads, |&coord| {
                    let brick = planet().generate(level, coord);
                    let entry = planet().water_entry(level, coord, &brick);
                    (brick.content_hash(), entry)
                });
                for (&coord, (brick_hash, entry)) in coords.iter().zip(made) {
                    if entry.is_some_and(|e| e.is_fall()) {
                        found.push((level, coord, brick_hash));
                    }
                }
            }
            assert!(found.len() > 5, "{} fall bricks", found.len());
            found.sort_by_key(|&(level, coord, _)| (level, coord.0));
            let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
            for (level, coord, brick_hash) in found {
                let bytes = (level as u32)
                    .to_le_bytes()
                    .into_iter()
                    .chain(coord.0.into_iter().flat_map(i32::to_le_bytes))
                    .chain(brick_hash.to_le_bytes());
                for byte in bytes {
                    hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
            hash
        };
        let alone = hash(1);
        for threads in machine::thread_counts([4, machine::threads()]) {
            assert_eq!(hash(threads), alone, "{threads} threads");
        }
    }

    /// The hash of the entries of the bricks that the test above makes. It changes when the side
    /// table does, which is on purpose and says so; the terrain's goldens do not. Generator 23
    /// (#389, #334) moved the river's ground and junction water, so the entries of the bricks
    /// near them changed; the reused junction cap and fall edges of the round-3 review moved
    /// them again. The Glaciers (#418,
    /// generator 37) moved the ground, and with it the bricks near water: more are sampled, as 250
    /// a level gave under 100 entries. Generator 43 reads the ground from height tiles (#562),
    /// so the Voxels of bricks near water moved, and with them their entries.
    const PINNED_ENTRY_HASH: u64 = 0x14a8_323d_6c47_06f9;
}
