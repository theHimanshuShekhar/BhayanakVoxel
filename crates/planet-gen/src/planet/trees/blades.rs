//! **Grass fur and flowers** (#434): blades of grass on the grassy ground, one Voxel wide, as a
//! function of the column's ground and a hash. They are generated with the ground of a brick, not
//! as Plants: nothing is cached and there are no sites.
//!
//! **The columns** are a lattice on each face of a cube, in the face's Lambert azimuthal
//! equal-area projection, so that a column is one level-0 Voxel squared of the sea's sphere
//! wherever it is and the blades a square metre do not depend on the place. A column is owned by
//! the face of its direction's greatest axis. Its blade stands on the ground under its middle
//! (jittered by the hash) and goes up along the way from the Planet's centre.
//!
//! **A column has a blade** where its ground is the surface of its Biome (not water, a bank,
//! bedrock on a steep slope or snow), the Biome's `blades` chance is met, and it is not carved.
//! The chance is thinned by the Planet's share of the ground cover ([`Planet::cover_density`]) and
//! halved under a tree's crown. A thin Planet's blades are a subset of a full one's.
//!
//! **The levels.** 0: the blade, [`SHORTEST`] to [`BLADE_REACH`] Voxels high by a clumping field
//! and the hash, the top Voxel the tip's Material or a flower's, leaning by a Voxel in half of
//! them. 1: the same blade in Voxels twice as wide, so half as many. 2: no geometry; the ground's
//! surface Voxel under the column takes the top Voxel's Material. Above 2 the ground keeps its own.
//!
//! The floats are `+ - * /`, `sqrt` and comparisons only (ADR 0003).

use brick_store::Material;

use super::super::crystals::{dot, unit};
use super::super::*;
use super::{Layer, Tree};
use crate::biomes;

/// How far above its column's ground a blade can be, in Voxels: the most that any shortcut for the
/// sky has to know of them.
pub const BLADE_REACH: f64 = 8.0;
/// The lowest blade, in Voxels.
pub(crate) const SHORTEST: u64 = 2;
/// The greatest chance of a column that a Biome may give.
pub(crate) const BLADE_CHANCE_MOST: f64 = 0.9;
/// Columns of level 0 along a cell of the clumping field: 1.6 m.
const CLUMP_CELL: i32 = 32;
/// How far from the middle of its column a blade stands at most, in columns.
const JITTER: f64 = 0.35;
/// The share of the blade's chance left under a tree's crown, and the share of a crown's width that
/// counts as under it.
const UNDER_CROWN: (f64, f64) = (0.5, 0.8);
const BLADE_SALT: u64 = 0x626c_6164_6573_0434;

/// The blade greens of grass that is alive, and their tip.
const GREEN: ([Material; 3], Material) = ([GRASS_TUFT, BRIGHT_GRASS, DEEP_GRASS], GRASS_TIP);
/// The blades of dry ground.
const DRY: ([Material; 3], Material) = ([DRY_GRASS_TUFT, STRAW_GRASS, DRY_GRASS_TUFT], STRAW_TIP);
const FLOWERS: [Material; 4] = [PINK_FLOWERS, YELLOW_FLOWERS, WHITE_FLOWERS, BLUE_FLOWERS];

/// What a blade does to a Voxel.
#[derive(Clone, Copy)]
pub(in crate::planet) struct Mark {
    /// The Voxel of the box of `n` cubed, x fastest.
    at: usize,
    material: Material,
    /// `None` for a blade, which fills air; `Some` to take the place of that Material only, the
    /// ground's surface (level 2).
    on: Option<Material>,
}

/// One column's blade.
struct Blade {
    up: [f64; 3],
    /// The ground's distance from the centre.
    ground: f64,
    /// Voxels of level 0.
    height: u64,
    /// The way the tip leans, if it does.
    lean: Option<[f64; 3]>,
    body: Material,
    tip: Material,
    surface: Material,
}

/// The number in `[0, 1)` of 16 of the bits of `h`, from `shift`.
fn part(h: u64, shift: u32) -> f64 {
    ((h >> shift) & 0xffff) as f64 / 65536.0
}

/// A smooth value in `[0, 1]` over the columns of a face, the same at every level: the clumps.
fn clump(seed: u64, face: i32, i: i32, j: i32) -> f64 {
    let cell = [i.div_euclid(CLUMP_CELL), j.div_euclid(CLUMP_CELL)];
    let t = [i, j].map(|c| (f64::from(c.rem_euclid(CLUMP_CELL)) + 0.5) / f64::from(CLUMP_CELL));
    let at = |a: i32, b: i32| part(crate::hash(seed, [cell[0] + a, cell[1] + b, face]), 0);
    let near = at(0, 0) + (at(1, 0) - at(0, 0)) * t[0];
    let far = at(0, 1) + (at(1, 1) - at(0, 1)) * t[0];
    near + (far - near) * t[1]
}

impl Planet {
    /// Whether this Planet grows blades at all.
    pub(in crate::planet) fn blades_on(&self) -> bool {
        self.plants && self.blades && self.cover_density > 0.0
    }

    /// Makes the blades of `brick`, the brick at `coord` of mip `level`: air only at levels 0 and
    /// 1, and at level 2 the Material of the ground's surface Voxels. Does nothing above
    /// [`COVER_MAX_LEVEL`].
    pub(in crate::planet) fn grow_blades(
        &self,
        level: usize,
        coord: BrickCoord,
        brick: &mut Brick,
    ) {
        if !self.blades_on() || level > COVER_MAX_LEVEL {
            return;
        }
        // Blades fill air, and only paint exposed ground at level 2, which a brick of one Material
        // has where air is beside it: a brick with no air takes nothing below level 2.
        if level < COVER_MAX_LEVEL && brick.solid_mask() == [u64::MAX; 8] {
            return;
        }
        let samples = Samples::new(level, coord);
        let (near, far) = samples.radii();
        let sea = self.shape.sea;
        if near >= f64::from(self.shape.max) || far < sea {
            return;
        }
        let corners: [[f64; 3]; 8] =
            std::array::from_fn(|i| samples.corner([i & 1, i >> 1 & 1, i >> 2]));
        let (low, high) = self.ground_range(&corners, samples.size);
        // Wholly over the blades' tips, or wholly under the ground they stand on.
        let slack = BLADE_REACH + 2.0 * samples.size + SLACK;
        if near > sea + high + slack || far < sea + low - slack {
            return;
        }
        let marks = self.blade_marks(level, samples.corner([0; 3]), 8, (low, high));
        for mark in marks {
            let local = [mark.at % 8, mark.at / 8 % 8, mark.at / 64].map(|c| c as u8);
            let now = brick.get(local);
            if mark.on.map_or(now.is_none(), |on| now == Some(on)) {
                brick.set(local, Some(mark.material));
            }
        }
    }

    /// The Material that the blades give the Voxel of `level` at `point`, where the terrain and the
    /// Plants leave `now`: `now` where no blade is.
    pub(in crate::planet) fn blade_at(
        &self,
        level: usize,
        point: [f64; 3],
        now: Option<Material>,
    ) -> Option<Material> {
        if !self.blades_on() || level > COVER_MAX_LEVEL {
            return now;
        }
        let size = f64::from(1u32 << level);
        let corners: [[f64; 3]; 8] = std::array::from_fn(|i| {
            std::array::from_fn(|a| point[a] + if i >> a & 1 == 0 { -0.5 } else { 0.5 } * size)
        });
        let (low, high) = self.ground_range(&corners, size);
        let radius = distance(point);
        let slack = BLADE_REACH + 2.0 * size + SLACK;
        if radius > self.shape.sea + high + slack || radius < self.shape.sea + low - slack {
            return now;
        }
        self.blade_marks(level, point, 1, (low, high))
            .into_iter()
            .find(|mark| mark.on.map_or(now.is_none(), |on| now == Some(on)))
            .map_or(now, |mark| Some(mark.material))
    }

    /// What the columns that can reach the box do to it: `n` cubed Voxels of `level`, the middle of
    /// the first at `first`, over ground `bounds` above the sea. In the order of the columns, so
    /// that where two meet in a Voxel the first wins, in any box that holds it.
    fn blade_marks(
        &self,
        level: usize,
        first: [f64; 3],
        n: usize,
        bounds: (f64, f64),
    ) -> Vec<Mark> {
        let w = f64::from(1u32 << level);
        let sea = self.shape.sea;
        let span = (n - 1) as f64 * w / 2.0;
        let centre = first.map(|c| c + span);
        let radius = distance(centre);
        let Some(dir) = unit(centre) else {
            return Vec::new();
        };
        // From the box's middle to the farthest point of its Voxels.
        let half = (span + w / 2.0) * 3f64.sqrt();
        let reach = half + 1.5 * w + 1.0;
        let margin = (half + 2.0 * BLADE_REACH + 4.0 * w) / radius;
        let trees = self.plants_reaching(
            Layer::Trees,
            0,
            centre.map(|c| c - half - BLADE_REACH),
            centre.map(|c| c + half + BLADE_REACH),
        );
        let trees: Vec<&Tree> = trees.iter().flat_map(|cube| cube.iter()).collect();
        let shallowest = sea + bounds.0 - (radius + half) - SLACK;
        let carvers = self.carvers_near(&Samples { size: w, first }, shallowest, bounds.1);
        let mut cache = detail::Cache::default();
        let mut marks = Vec::new();
        for axis in 0..3 {
            let others = [(axis + 1) % 3, (axis + 2) % 3];
            let most = dir[others[0]].abs().max(dir[others[1]].abs());
            if dir[axis].abs() + margin < most {
                continue;
            }
            let sign = if centre[axis] >= 0.0 { 1.0 } else { -1.0 };
            let face = (axis * 2) as i32 + i32::from(sign < 0.0);
            // The box's middle in the face's projection, in columns of this level.
            let scale = (2.0 / (1.0 + dir[axis].abs())).sqrt() * sea / w;
            let middle = others.map(|a| dir[a] * scale);
            // The projection stretches lengths by 1.3 at most where a face owns.
            let around = reach * 1.3 / w * (sea / radius) + 1.0;
            let low = middle.map(|c| (c - around).floor() as i32);
            let high = middle.map(|c| (c + around).floor() as i32);
            for j in low[1]..=high[1] {
                for i in low[0]..=high[0] {
                    let off = [
                        f64::from(i) + 0.5 - middle[0],
                        f64::from(j) + 0.5 - middle[1],
                    ];
                    if off[0] * off[0] + off[1] * off[1] > around * around {
                        continue;
                    }
                    let column = [i << level, j << level];
                    let h = crate::hash(self.map.seed() ^ BLADE_SALT, [column[0], column[1], face]);
                    // No Biome's chance is met: nothing else need be asked.
                    if part(h, 0) >= BLADE_CHANCE_MOST * self.cover_density {
                        continue;
                    }
                    let Some(up) = column_up(axis, sign, [i, j], w / sea, h) else {
                        continue;
                    };
                    // How far the column's line passes from the box's middle.
                    let along = dot(centre, up);
                    let apart = [0, 1, 2].map(|a| centre[a] - along * up[a]);
                    if dot(apart, apart) > reach * reach {
                        continue;
                    }
                    let Some(blade) = self.blade(face, column, h, up, &trees, &mut cache) else {
                        continue;
                    };
                    if !carvers.is_empty()
                        && self.carved(
                            blade.up.map(|u| u * (blade.ground - 1.0)),
                            (w - 1.0) / 2.0,
                            &carvers,
                            &mut None,
                        )
                    {
                        continue;
                    }
                    draw(&blade, level, first, n, &mut marks);
                }
            }
        }
        marks
    }

    /// The blade of the column whose way up is `up`, if it has one.
    fn blade(
        &self,
        face: i32,
        column: [i32; 2],
        h: u64,
        up: [f64; 3],
        trees: &[&Tree],
        cache: &mut detail::Cache,
    ) -> Option<Blade> {
        let (fields, blend) = self.map.fields_and_blend_sized(up, 1.0, &mut cache.warp);
        let spot = self.plant_spot_with(up, fields, &blend, None, cache)?;
        if !spot.own || spot.snowy {
            return None;
        }
        let row = biomes::table().get(spot.biome);
        let mut chance = row.blades.chance * self.cover_density;
        let chance_hit = part(h, 0);
        if chance_hit >= chance {
            return None;
        }
        let ground = distance(spot.anchor);
        let under = trees.iter().any(|tree| {
            let to = [0, 1, 2].map(|a| spot.anchor[a] - tree.anchor[a]);
            let rise = dot(to, up);
            let aside = [0, 1, 2].map(|a| to[a] - rise * up[a]);
            let width = UNDER_CROWN.1 * tree.width;
            dot(aside, aside) < width * width
        });
        if under {
            chance *= UNDER_CROWN.0;
            if chance_hit >= chance {
                return None;
            }
        }
        let seed = self.map.seed() ^ BLADE_SALT;
        let tall = 0.6 * clump(seed, face, column[0], column[1]) + 0.4 * part(h, 16);
        let height = SHORTEST + (tall * (BLADE_REACH as u64 - SHORTEST + 1) as f64) as u64;
        let more = crate::hash(seed ^ 1, [column[0], column[1], face]);
        let (shades, tip) = if row.blades.dry { DRY } else { GREEN };
        let body = shades[(more >> 16) as usize % shades.len()];
        let tip = if part(more, 0) < row.blades.flowers {
            FLOWERS[(more >> 24) as usize % FLOWERS.len()]
        } else {
            tip
        };
        // Half of them lean, one of four ways along the ground.
        let lean = (more >> 32 & 1 == 0).then_some(()).and_then(|()| {
            let axis = if up[0].abs() < 0.5 { 0 } else { 1 };
            let mut side = up.map(|u| -u * up[axis]);
            side[axis] += 1.0;
            let side = unit(side)?;
            let other = crate::planet::crystals::cross(up, side);
            let way = if more >> 33 & 1 == 0 { side } else { other };
            let turn = if more >> 34 & 1 == 0 { 1.0 } else { -1.0 };
            Some(way.map(|c| c * turn))
        });
        Some(Blade {
            up,
            ground,
            height: height.min(BLADE_REACH as u64),
            lean,
            body,
            tip,
            surface: row.surface,
        })
    }
}

/// The way up of the column `cell` of the face of `axis` and `sign`, whose cells are `wide` radians
/// wide, jittered by `h`: `None` if its direction's greatest axis is another one.
fn column_up(axis: usize, sign: f64, cell: [i32; 2], wide: f64, h: u64) -> Option<[f64; 3]> {
    let others = [(axis + 1) % 3, (axis + 2) % 3];
    let [x, y] = [(cell[0], 32), (cell[1], 48)]
        .map(|(c, bits)| (f64::from(c) + 0.5 + JITTER * (2.0 * part(h, bits) - 1.0)) * wide);
    let flat = x * x + y * y;
    if flat >= 2.0 {
        return None;
    }
    let stretch = (1.0 - flat / 4.0).sqrt();
    let mut up = [0.0; 3];
    up[axis] = sign * (1.0 - flat / 2.0);
    up[others[0]] = x * stretch;
    up[others[1]] = y * stretch;
    let owned = others
        .iter()
        .all(|&a| up[a].abs() < up[axis].abs() || (up[a].abs() == up[axis].abs() && axis < a));
    owned.then_some(up)
}

/// The marks of `blade` in the box of `n` cubed Voxels of `level` from `first`.
fn draw(blade: &Blade, level: usize, first: [f64; 3], n: usize, marks: &mut Vec<Mark>) {
    let w = f64::from(1u32 << level);
    // The middle of the Voxel of the level that `p` is in.
    let offset = (w - 1.0) / 2.0;
    let middle =
        |p: [f64; 3]| p.map(|c| f64::from(crate::round_i32((c - offset) / w)) * w + offset);
    let index = |v: [f64; 3]| {
        let mut at = 0;
        for a in (0..3).rev() {
            let c = (v[a] - first[a]) / w;
            if !(0.0..n as f64).contains(&c) {
                return None;
            }
            at = at * n + c as usize;
        }
        Some(at)
    };
    let line = |r: f64| blade.up.map(|u| u * r);
    if level == COVER_MAX_LEVEL {
        // The surface Voxel is the one whose middle is just under the ground.
        let mut depth = 0.5;
        while depth <= 2.0 * w {
            if let Some(at) = index(middle(line(blade.ground - depth))) {
                marks.push(Mark {
                    at,
                    material: blade.tip,
                    on: Some(blade.surface),
                });
            }
            depth += w / 2.0;
        }
        return;
    }
    // The Voxels of the line, from the one that holds the ground up to the tip's.
    let steps = blade.height.div_ceil(1 << level);
    let top = blade.ground + blade.height as f64;
    let mut voxels = [[0.0; 3]; BLADE_REACH as usize + 1];
    let mut count = 0;
    for k in 0..=steps {
        let mut voxel = middle(line(blade.ground + (k as f64 - 0.5) * w));
        if k == steps
            && level == 0
            && let Some(lean) = blade.lean
        {
            voxel = middle([0, 1, 2].map(|a| voxel[a] + lean[a]));
        }
        if distance(voxel) <= top && (count == 0 || voxels[count - 1] != voxel) {
            voxels[count] = voxel;
            count += 1;
        }
    }
    for (k, &voxel) in voxels[..count].iter().enumerate() {
        if let Some(at) = index(voxel) {
            marks.push(Mark {
                at,
                material: if k + 1 == count {
                    blade.tip
                } else {
                    blade.body
                },
                on: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{box_is_biome, texels_of};
    use super::*;
    use crate::planet::tests::planet;
    use brick_store::VoxelCoord;
    use std::sync::OnceLock;

    /// The share of the ground cover that the low-end profile keeps.
    const FLOOR: f64 = 0.35;

    /// A place of each Biome with blades that the test Planet has: its name and the way up.
    fn places() -> &'static [(&'static str, [f64; 3])] {
        static PLACES: OnceLock<Vec<(&str, [f64; 3])>> = OnceLock::new();
        PLACES.get_or_init(|| {
            let rock_from = planet().map().drama().look().rock.0;
            let table = biomes::table();
            let mut places = Vec::new();
            for row in table
                .ids()
                .map(|id| table.get(id))
                .filter(|r| r.blades.chance > 0.0)
            {
                let name: &'static str = &row.name;
                let id = table.find(name).expect(name);
                let found = texels_of(name, 200).into_iter().find(|&up| {
                    let (fields, blend) = planet().map().fields_and_blend_at(up);
                    blend.slope < rock_from
                        && fields.elevation > 20.0 * VOXELS_PER_METRE as f64
                        && box_is_biome(up, 320.0, id)
                });
                if let Some(up) = found {
                    places.push((name, up));
                }
            }
            places
        })
    }

    /// The blades of a patch of 10 by 10 m round `up`: the columns on the surface of `name`, the
    /// blades on them and those with a flower on top.
    fn patch(planet: &Planet, name: &str, up: [f64; 3]) -> (u32, u32, u32) {
        let mut axis = 0;
        for a in 1..3 {
            if up[a].abs() > up[axis].abs() {
                axis = a;
            }
        }
        let sign = up[axis].signum();
        let face = (axis * 2) as i32 + i32::from(sign < 0.0);
        let sea = planet.shape.sea;
        let scale = (2.0 / (1.0 + up[axis].abs())).sqrt() * sea;
        let middle = [(axis + 1) % 3, (axis + 2) % 3].map(|a| crate::round_i32(up[a] * scale));
        let mut cache = detail::Cache::default();
        let (mut ground, mut blades, mut flowers) = (0, 0, 0);
        for j in middle[1] - 100..middle[1] + 100 {
            for i in middle[0] - 100..middle[0] + 100 {
                let h = crate::hash(planet.map.seed() ^ BLADE_SALT, [i, j, face]);
                let Some(way) = column_up(axis, sign, [i, j], 1.0 / sea, h) else {
                    continue;
                };
                let Some(spot) = planet.plant_spot(way) else {
                    continue;
                };
                if !spot.own || spot.snowy || biomes::table().get(spot.biome).name != name {
                    continue;
                }
                ground += 1;
                let trees = planet.plants_reaching(
                    Layer::Trees,
                    0,
                    spot.anchor.map(|c| c - 16.0),
                    spot.anchor.map(|c| c + 16.0),
                );
                let trees: Vec<&Tree> = trees.iter().flat_map(|cube| cube.iter()).collect();
                let blade = planet.blade(face, [i, j], h, way, &trees, &mut cache);
                if let Some(blade) = blade {
                    blades += 1;
                    flowers += u32::from(FLOWERS.contains(&blade.tip));
                }
            }
        }
        (ground, blades, flowers)
    }

    #[test]
    fn the_blades_a_square_metre_are_the_biomes() {
        let full = planet().clone().with_cover_density(1.0);
        let thin = planet().clone().with_cover_density(FLOOR);
        let mut table = Vec::new();
        for &(name, up) in places() {
            let row = biomes::table().get(biomes::table().find(name).expect(name));
            let (ground, blades, flowers) = patch(&full, name, up);
            let (_, few, _) = patch(&thin, name, up);
            assert!(ground > 2000, "{name}: {ground} columns of ground");
            // A column is 5 cm square: 400 a square metre.
            let per_metre = |n: u32| 400.0 * f64::from(n) / f64::from(ground);
            let (most, least) = (per_metre(blades), per_metre(few));
            let share = f64::from(flowers) / f64::from(blades);
            table.push(format!(
                "{name}: {least:.0} at the floor, {most:.0} at the ceiling, {:.1}% flowers",
                100.0 * share
            ));
            // Under crowns the chance is halved.
            let chance = 400.0 * row.blades.chance;
            assert!(
                (0.45 * chance..=1.05 * chance).contains(&most),
                "{name} {most}"
            );
            assert!(
                (0.8 * FLOOR * most..=1.2 * FLOOR * most).contains(&least),
                "{name} {least} of {most}"
            );
            assert!(
                (row.blades.flowers - 0.008..=row.blades.flowers + 0.008).contains(&share),
                "{name} {share}"
            );
            assert!((0.005..=0.035).contains(&share), "{name} {share}");
            if name == "Meadow" {
                assert!((50.0..=250.0).contains(&most), "Meadow {most}");
            }
        }
        println!("blades a square metre:\n{}", table.join("\n"));
        assert!(
            table.iter().any(|line| line.starts_with("Meadow")),
            "{table:?}"
        );
    }

    fn plus(a: [f64; 3], b: [f64; 3], by: f64) -> [f64; 3] {
        [a[0] + b[0] * by, a[1] + b[1] * by, a[2] + b[2] * by]
    }

    /// The bricks of `level` over and round the ground at each place.
    fn bricks(level: usize) -> Vec<BrickCoord> {
        let mut found = Vec::new();
        for &(_, up) in places() {
            let spot = planet().plant_spot(up).expect("a place on land");
            let (ahead, aside) = tangents(up);
            for lift in [-4.0, 4.0, 10.0] {
                for (s, t) in [(0.0, 0.0), (24.0, 0.0), (0.0, 24.0), (-24.0, -24.0)] {
                    let point = plus(plus(plus(spot.anchor, up, lift), ahead, s), aside, t);
                    let mut coord = VoxelCoord(point.map(|c| c.round() as i32)).brick();
                    for _ in 0..level {
                        coord = coord.parent();
                    }
                    if !found.contains(&coord) {
                        found.push(coord);
                    }
                }
            }
        }
        found
    }

    /// A brick without and with its blades.
    fn grown(planet: &Planet, level: usize, coord: BrickCoord) -> (Brick, Brick) {
        let mut bare = planet.terrain(level, coord);
        if bare.is_air() || !bare.is_uniform() {
            planet.plant_crystals(level, coord, &mut bare);
            planet.plant_trees(level, coord, &mut bare);
        }
        let mut with = bare.clone();
        planet.grow_blades(level, coord, &mut with);
        (bare, with)
    }

    fn changed(planet: &Planet, level: usize) -> Vec<([f64; 3], Option<Material>, Material)> {
        let mut found = Vec::new();
        for coord in bricks(level) {
            let samples = Samples::new(level, coord);
            let (bare, with) = grown(planet, level, coord);
            for at in 0..512 {
                let local = [at % 8, at / 8 % 8, at / 64].map(|c| c as u8);
                let (was, is) = (bare.get(local), with.get(local));
                if was != is {
                    found.push((samples.at(local), was, is.expect("blades take no Voxel")));
                }
            }
        }
        found
    }

    fn blade_material(m: Material) -> bool {
        GREEN.0.contains(&m)
            || DRY.0.contains(&m)
            || FLOWERS.contains(&m)
            || m == GREEN.1
            || m == DRY.1
    }

    #[test]
    fn a_blade_fills_air_over_grassy_ground_and_stands_no_higher_than_its_reach() {
        let table = biomes::table();
        let grassy: Vec<Material> = table
            .ids()
            .map(|id| table.get(id))
            .filter(|row| row.blades.chance > 0.0)
            .map(|row| row.surface)
            .collect();
        let full = planet().clone().with_cover_density(1.0);
        let added = changed(&full, 0);
        assert!(added.len() > 500, "{} Voxels of blades", added.len());
        let mut flowers = 0;
        for &(point, was, is) in &added {
            assert_eq!(was, None, "{point:?}");
            assert!(blade_material(is), "{is:?} at {point:?}");
            flowers += u32::from(FLOWERS.contains(&is));
            let radius = distance(point);
            assert!(radius > full.shape.sea, "{point:?} is under the sea");
            // Under it, within the reach and the Voxel that a slope and a lean can add, is solid
            // ground that is some Biome's grass.
            let ground = (1..=BLADE_REACH as i32 + 2).find_map(|k| {
                full.terrain_sized(point.map(|c| c * (radius - f64::from(k)) / radius), 1.0)
            });
            assert!(
                ground.is_some_and(|m| grassy.contains(&m)),
                "{ground:?} under {is:?} at {point:?}"
            );
        }
        assert!(flowers > 0);
    }

    #[test]
    fn the_coarse_levels_have_half_the_voxels_and_then_the_tips_colour() {
        let full = planet().clone().with_cover_density(1.0);
        let one = changed(&full, 1);
        assert!(!one.is_empty());
        for &(point, was, is) in &one {
            assert_eq!(was, None, "{point:?}");
            assert!(blade_material(is), "{is:?}");
        }
        let two = changed(&full, 2);
        assert!(!two.is_empty());
        for &(point, was, is) in &two {
            // The top Voxel's Material: a tip or a flower, in place of the ground's surface.
            assert!(was.is_some(), "no geometry at level 2: {point:?}");
            assert!(
                is == GREEN.1 || is == DRY.1 || FLOWERS.contains(&is),
                "{is:?}"
            );
        }
        assert!(changed(&full, COVER_MAX_LEVEL + 1).is_empty());
        // And a blade stands at about half as many Voxels at level 1: in all, far fewer.
        let zero = changed(&full, 0).len() as f64 / bricks(0).len() as f64;
        let coarse = one.len() as f64 / bricks(1).len() as f64;
        assert!(coarse < 3.0 * zero, "{coarse} a brick against {zero}");
    }

    #[test]
    fn the_point_and_the_brick_agree_and_a_thin_planet_keeps_a_share_of_the_blades() {
        let full = planet().clone().with_cover_density(1.0);
        let thin = planet().clone().with_cover_density(FLOOR);
        for level in 0..=COVER_MAX_LEVEL {
            for &coord in bricks(level).iter().step_by(5) {
                let samples = Samples::new(level, coord);
                let (bare, with) = grown(&full, level, coord);
                let (_, few) = grown(&thin, level, coord);
                for at in 0..512 {
                    let local = [at % 8, at / 8 % 8, at / 64].map(|c| c as u8);
                    let point = samples.at(local);
                    assert_eq!(
                        full.blade_at(level, point, bare.get(local)),
                        with.get(local),
                        "level {level} at {point:?}"
                    );
                    if level == 0 && few.get(local) != bare.get(local) {
                        assert_ne!(with.get(local), bare.get(local), "{point:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_brick_with_blades_is_never_called_air_nor_is_a_brick_over_it() {
        let full = planet().clone().with_cover_density(1.0);
        let mut with_blades = 0;
        for level in 0..=COVER_MAX_LEVEL {
            for coord in bricks(level) {
                let (bare, with) = grown(&full, level, coord);
                if with == bare {
                    continue;
                }
                with_blades += 1;
                // The loader skips a whole subtree on this answer.
                let mut above = coord;
                for up in level..=12 {
                    assert!(
                        !full.air_below(up, above),
                        "a hole: level {up} {above:?} over {coord:?} of level {level}"
                    );
                    above = above.parent();
                }
            }
        }
        assert!(with_blades > 30, "{with_blades} bricks with blades");
    }

    #[test]
    fn the_blades_are_the_same_at_1_4_and_all_threads() {
        let full = planet().clone().with_cover_density(1.0);
        let coords: Vec<(usize, BrickCoord)> = (0..=COVER_MAX_LEVEL)
            .flat_map(|level| bricks(level).into_iter().map(move |c| (level, c)))
            .collect();
        let made = |threads: usize| {
            machine::par_map(&coords, 4, threads, |&(level, coord)| {
                grown(&full, level, coord).1
            })
        };
        let one = made(1);
        for threads in [4, machine::threads()] {
            assert!(made(threads) == one, "{threads} threads");
        }
    }
}
