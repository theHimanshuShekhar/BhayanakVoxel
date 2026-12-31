//! Trial #562 part 4: the least and greatest height of each block of a tile's points, from the GPU
//! (`range` in the shader), and what they could answer of today's air and solid proofs.
use std::collections::HashMap;
use std::time::Instant;

use brick_store::{Brick, BrickCoord};

use super::*;

/// Points along a block's side: one brick column at the tile's level (`BRICK_SIZE`), but any
/// divisor of 64 works.
pub(super) const BLOCK: u32 = 8;

/// The levels measured, and the tiles on each side of a place's own tile.
const LEVELS: std::ops::RangeInclusive<u32> = 0..=5;
const AROUND: i32 = 3;
/// The margins tried on the range, in points' spacings of the level.
const MARGINS: [u32; 3] = [0, 1, 4];

impl Trial {
    /// The corner pass, the height pass and the range pass over `tiles`, in one submission: the
    /// heights, then the least and greatest of each block of `block` by `block` points, block row
    /// by row, tile by tile. `params` in the buffer must have `block` in `ice[2]`.
    pub(super) fn ranges(
        &self,
        tiles: &[Tile],
        ridges: &Ridges,
        block: u32,
    ) -> (Vec<i32>, Vec<[i32; 2]>) {
        let points = tiles.len() * POINTS;
        let blocks = tiles.len() * (TILE as u32 / block).pow(2) as usize;
        let batch = self.batch_sized(points, ridges, points + 2 * blocks);
        self.upload(&batch, tiles, ridges);
        let device = &self.gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.set_pipeline(&self.corners);
            pass.dispatch_workgroups(batch.corner_groups, 1, 1);
            pass.set_pipeline(&self.height);
            pass.dispatch_workgroups((points as u32).div_ceil(64), 1, 1);
            pass.set_pipeline(&self.range);
            pass.dispatch_workgroups((blocks as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&batch.out, 0, &batch.staging, 0, batch.bytes);
        self.gpu.queue.submit(Some(encoder.finish()));
        let out: Vec<i32> =
            bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &batch.staging, batch.bytes));
        let ranges = out[points..].as_chunks::<2>().0.to_vec();
        let mut heights = out;
        heights.truncate(points);
        (heights, ranges)
    }
}

/// How many blocks of `ranges` differ from the least and greatest of `heights`.
pub(super) fn differences(heights: &[i32], ranges: &[[i32; 2]], block: u32) -> usize {
    let side = (TILE as u32 / block) as usize;
    let (block, tile) = (block as usize, TILE as usize);
    ranges
        .iter()
        .enumerate()
        .filter(|&(at, range)| {
            let first =
                at / (side * side) * POINTS + at / side % side * block * tile + at % side * block;
            let cpu = (0..block)
                .flat_map(|j| (0..block).map(move |i| heights[first + j * tile + i]))
                .fold([i32::MAX, i32::MIN], |r, h| [r[0].min(h), r[1].max(h)]);
            cpu != *range
        })
        .count()
}

/// The GPU's ranges around one place at one level.
struct Around {
    face: u8,
    level: u32,
    sea: f64,
    block: i64,
    blocks: HashMap<(i64, i64), [i32; 2]>,
}

impl Around {
    /// The least and greatest ground height under the box of `corners`, in Voxels over the sea,
    /// widened by `margin` Voxels; `None` outside the tiles that were asked for.
    fn range(&self, corners: &[[f64; 3]], margin: f64) -> Option<(f64, f64)> {
        let major = usize::from(self.face / 2);
        let sign = if self.face.is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let spacing = f64::from(1_u32 << self.level);
        let mut low = [f64::MAX; 2];
        let mut high = [f64::MIN; 2];
        for corner in corners {
            let down = corner[major] * sign;
            if down <= 0.0 {
                return None;
            }
            for a in 0..2 {
                let at = (corner[(major + 1 + a) % 3] / down).atan() * self.sea / spacing;
                low[a] = low[a].min(at);
                high[a] = high[a].max(at);
            }
        }
        // The points on each side of the box's edges count too.
        let from = low.map(|c| (c.floor() as i64 - 1).div_euclid(self.block));
        let to = high.map(|c| (c.ceil() as i64 + 1).div_euclid(self.block));
        // A box this wide is far past the tiles that were asked for.
        if (to[0] - from[0]).max(to[1] - from[1]) > 1024 {
            return None;
        }
        let mut range = [i32::MAX, i32::MIN];
        for j in from[1]..=to[1] {
            for i in from[0]..=to[0] {
                let block = self.blocks.get(&(i, j))?;
                range = [range[0].min(block[0]), range[1].max(block[1])];
            }
        }
        Some((
            f64::from(range[0]) / 256.0 - margin,
            f64::from(range[1]) / 256.0 + margin,
        ))
    }
}

/// Whether every Voxel of the level 0 bricks under `coord` of `level` is air, and whether none is:
/// all of them up to level 3, 4 along each side (the ends among them) above that.
fn truth(planet: &Planet, level: u32, coord: BrickCoord) -> (bool, bool) {
    let across = 1_i32 << level;
    let picks: Vec<i32> = if across <= 8 {
        (0..across).collect()
    } else {
        (0..4).map(|k| k * (across - 1) / 3).collect()
    };
    let (mut air, mut solid) = (true, true);
    for &z in &picks {
        for &y in &picks {
            for &x in &picks {
                let under = BrickCoord([
                    coord.0[0] * across + x,
                    coord.0[1] * across + y,
                    coord.0[2] * across + z,
                ]);
                let brick: Brick = planet.brick(under);
                air &= brick.is_air();
                solid &= if brick.is_uniform() {
                    !brick.is_air()
                } else {
                    (0..8 * 8 * 8_u32).all(|v| {
                        brick
                            .get([(v % 8) as u8, (v / 8 % 8) as u8, (v / 64) as u8])
                            .is_some()
                    })
                };
                if !air && !solid {
                    return (false, false);
                }
            }
        }
    }
    (air, solid)
}

#[derive(Clone, Copy, Default)]
struct Count {
    bricks: usize,
    truth_air: usize,
    truth_solid: usize,
    today_air: usize,
    today_solid: usize,
    today_wrong: usize,
    /// Today's and each margin's solid answers for water: under the sea and over the ground.
    today_water: usize,
    water: [usize; MARGINS.len()],
    /// Per margin: air, solid, wrong air, wrong solid, today answers and the range does not.
    range: [[usize; 5]; MARGINS.len()],
}

impl Count {
    fn add(&mut self, other: &Count) {
        self.bricks += other.bricks;
        self.truth_air += other.truth_air;
        self.truth_solid += other.truth_solid;
        self.today_air += other.today_air;
        self.today_solid += other.today_solid;
        self.today_wrong += other.today_wrong;
        self.today_water += other.today_water;
        for (a, b) in self.water.iter_mut().zip(&other.water) {
            *a += b;
        }
        for (a, b) in self.range.iter_mut().zip(&other.range) {
            for (a, b) in a.iter_mut().zip(b) {
                *a += b;
            }
        }
    }
}

/// The bricks asked about around `dir` at `level`: a 16 by 16 patch of brick columns, each at
/// heights around the ground.
fn bricks(planet: &Planet, sea: f64, dir: [f64; 3], level: u32) -> Vec<BrickCoord> {
    let width = f64::from(8_u32 << level);
    let other = if dir[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let u = normalize(cross(dir, other));
    let v = cross(dir, u);
    let mut found = std::collections::BTreeSet::new();
    for j in -8..8 {
        for i in -8..8 {
            let column: [f64; 3] = std::array::from_fn(|a| {
                dir[a] * sea + (u[a] * f64::from(i) + v[a] * f64::from(j)) * width * 1.7
            });
            let column = normalize(column);
            let ground = trial::height_today(
                planet.map(),
                column.map(|c| c * sea),
                &mut Default::default(),
            );
            for up in [-6, -3, -2, -1, 0, 1, 2, 3, 6] {
                let radius = sea + ground + f64::from(up) * width;
                found.insert(column.map(|c| (c * radius / width).floor() as i32));
            }
        }
    }
    found.into_iter().map(BrickCoord).collect()
}

/// Today's air and solid proofs against the same proofs with the GPU's range for the ground, and
/// both against the Voxels.
pub(super) fn measure(
    trial_gpu: &Trial,
    planet: &Planet,
    strata: &Strata,
    params: &Params,
    places: &[(&str, [f64; 3])],
    threads: usize,
) {
    let sea = planet.sea_radius();
    // The places of the timings, and six more spread over the Planet.
    let mut dirs: Vec<[f64; 3]> = places.iter().map(|p| p.1).collect();
    dirs.extend((0..6).map(|k| {
        let z = 1.0 - (2.0 * f64::from(k) + 1.0) / 6.0;
        let turn = f64::from(k) * 2.399_963;
        let ring = (1.0 - z * z).sqrt();
        [ring * turn.cos(), ring * turn.sin(), z]
    }));
    println!(
        "| level | bricks | truly air / solid | today air / solid (wrong) | margin, points | range air / solid | wrong air / solid | today answers, range does not | water: today / range |"
    );
    println!("|---|---|---|---|---|---|---|---|---|");
    let started = Instant::now();
    let mut differ = 0;
    for level in LEVELS {
        let mut total = Count::default();
        // Today's two proofs alone, one thread.
        let (mut proof_seconds, mut proof_bricks) = (0.0, 0_usize);
        for &dir in &dirs {
            let centre = part1::tile_key_for_direction(dir, level as u8, sea);
            let keys: Vec<part1::TileKey> = (-AROUND..=AROUND)
                .flat_map(|j| (-AROUND..=AROUND).map(move |i| (i, j)))
                .map(|(i, j)| part1::TileKey {
                    at: [centre.at[0] + i, centre.at[1] + j],
                    ..centre
                })
                .collect();
            let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
            let mut ridged = ridges(params, &records, threads);
            ridged.cells = strata.cells(params, &records).words;
            let (heights, ranges) = trial_gpu.ranges(&records, &ridged, BLOCK);
            differ += differences(&heights, &ranges, BLOCK);
            let per = i64::from(TILE as u32 / BLOCK);
            let mut blocks = HashMap::new();
            for (at, range) in ranges.iter().enumerate() {
                let (tile, at) = (at / (per * per) as usize, at as i64 % (per * per));
                let key = keys[tile].at.map(i64::from);
                blocks.insert((key[0] * per + at % per, key[1] * per + at / per), *range);
            }
            let around = Around {
                face: centre.face,
                level,
                sea,
                block: i64::from(BLOCK),
                blocks,
            };
            let asked = bricks(planet, sea, dir, level);
            let timed = Instant::now();
            for &coord in &asked {
                std::hint::black_box((
                    planet.air_below(level as usize, coord),
                    planet.solid_below(level as usize, coord),
                ));
            }
            proof_seconds += timed.elapsed().as_secs_f64();
            proof_bricks += asked.len();
            let counts = machine::par_map(&asked, 1, threads, |&coord| {
                let l = level as usize;
                let today = (planet.air_below(l, coord), planet.solid_below(l, coord));
                let real = truth(planet, level, coord);
                let mut count = Count {
                    bricks: 1,
                    truth_air: usize::from(real.0),
                    truth_solid: usize::from(real.1),
                    today_air: usize::from(today.0),
                    today_solid: usize::from(today.1),
                    today_wrong: usize::from(today.0 && !real.0 || today.1 && !real.1),
                    ..Count::default()
                };
                // Water: the box is wholly under the sea, and over the ground by the range.
                let width = f64::from(8_u32 << level);
                let low = coord.0.map(|c| f64::from(c) * width);
                let corner: [[f64; 3]; 8] = std::array::from_fn(|i| {
                    std::array::from_fn(|a| low[a] + if i >> a & 1 == 0 { 0.0 } else { width })
                });
                let distance = |c: [f64; 3]| c.iter().map(|v| v * v).sum::<f64>().sqrt();
                let middle = low.map(|l| l + width / 2.0);
                let water = corner.iter().all(|&c| distance(c) < sea)
                    && around
                        .range(&corner, 0.0)
                        .is_some_and(|r| distance(middle) - width * 0.87 >= sea + r.1);
                count.today_water = usize::from(today.1 && water);
                for ((margin, out), wet) in
                    MARGINS.iter().zip(&mut count.range).zip(&mut count.water)
                {
                    let margin = f64::from(margin << level);
                    let given = |c: &[[f64; 3]]| around.range(c, margin);
                    let (air, solid) = planet.trial_below(l, coord, &given);
                    *wet = usize::from(solid && water);
                    *out = [
                        usize::from(air),
                        usize::from(solid),
                        usize::from(air && !real.0),
                        usize::from(solid && !real.1),
                        usize::from(today.0 && !air) + usize::from(today.1 && !solid),
                    ];
                }
                count
            });
            for count in &counts {
                total.add(count);
            }
        }
        println!(
            "Level {level}: today's air and solid proofs take {:.1} us a brick on one thread",
            proof_seconds * 1e6 / proof_bricks as f64
        );
        for ((margin, r), wet) in MARGINS.iter().zip(&total.range).zip(&total.water) {
            println!(
                "| {level} | {} | {} / {} | {} / {} ({}) | {margin} | {} / {} | {} / {} | {} | {} / {wet} |",
                total.bricks,
                total.truth_air,
                total.truth_solid,
                total.today_air,
                total.today_solid,
                total.today_wrong,
                r[0],
                r[1],
                r[2],
                r[3],
                r[4],
                total.today_water,
            );
        }
    }
    println!("Range blocks that differ from the CPU's: {differ}");
    println!(
        "Proofs measurement took {:.0} s",
        started.elapsed().as_secs_f64()
    );
}
