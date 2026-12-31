//! Trial #562 part 6, not for main: the CPU twin of tile heights timed against today's code.
//!
//! `--twin [--twin-seconds S]`: 64, 256 and 591 tiles, on one thread and on all, the two sides in
//! turn. Both make the same thing: the ground (or ice) surface at every point of a tile, with the
//! strata step, without rivers and lakes.

use std::time::Instant;

use planet_gen::trial;
use planet_gen::trial::whole;

use super::*;

/// What the CPU twin needs to make heights: the same inputs as the shader's.
pub struct Maker<'a> {
    pub texels: &'a Texels,
    pub params: &'a Params,
    pub salts: [u64; 7],
    pub ice: &'a Ice,
    pub strata: &'a Strata<'a>,
}

impl Maker<'_> {
    /// The surface of tile `n` of a batch, in 1/256 Voxel: what the height pass writes. `cells` is
    /// the batch's strata cell table.
    fn tile(&self, tile: &Tile, n: usize, cells: &[i32]) -> Vec<i32> {
        let ridges = ridge_tile(self.params, tile);
        let corners = twin_corners(self.texels, self.params, &ridges, 1);
        let mut out = Vec::with_capacity(POINTS);
        let mut warp = WarpCells::default();
        let mut noise = part1::NoiseCells::default();
        let mut block = IceBlock::default();
        let angles: [[(bool, u32, u32); TILE as usize]; 2] = std::array::from_fn(|a| {
            std::array::from_fn(|step| angle_of(self.params, tile, a, step as i32))
        });
        for index in 0..POINTS {
            let (i, j) = (index % TILE as usize, index / TILE as usize);
            let p = point_at(self.params, tile, angles[0][i], angles[1][j]);
            let (level, fine) = (p.level, p.fine);
            let moved = warp_offset_in(self.params, p.at, level, &mut warp);
            let warped = std::array::from_fn(|a| fine[a] + moved[a]);
            let place = self.texels.place(warped);
            let [elevation, rough] = self.texels.lookup_at(place);
            let [detail_share, ridge_share, rs] = shares(elevation, rough);
            let ridged = if ridge_share > 0 {
                ridge(self.params, &ridges, &corners, p.at, level, 0)
            } else {
                0
            };
            let detail = part1::fixed_height_in(&self.salts, p.at, level, &mut noise);
            let height = elevation
                + scale_q16(detail, detail_share)
                + scale_q16(scale_q16(ridged, ridge_share), rs);
            let step = whole::step(
                &self.strata.beds,
                cells,
                self.strata.tables.cell_shift(),
                n,
                fine,
                height,
                rough,
                level,
            );
            let stepped = height + step.shift;
            let (face, x, y) = place;
            let ice = self.ice.sample_in(face, x, y, &mut block);
            out.push(if covers(ice, stepped) { ice } else { stepped });
        }
        out
    }

    /// The surfaces of `keys` on `threads` threads, a tile at a time, in tile order.
    pub fn tiles(&self, keys: &[part1::TileKey], threads: usize) -> Vec<Vec<i32>> {
        let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
        let cells = self.strata.cells_on(self.params, &records, threads).words;
        let numbered: Vec<usize> = (0..records.len()).collect();
        machine::par_map(&numbered, 1, threads, |&n| {
            self.tile(&records[n], n, &cells)
        })
    }
}

/// Today's surfaces of `keys` on `threads` threads, a tile at a time.
fn today(
    map: &WorldMap,
    strata: &Strata,
    sea: f64,
    keys: &[part1::TileKey],
    threads: usize,
) -> Vec<Vec<f64>> {
    machine::par_map(keys, 1, threads, |&key| {
        let mut cache = trial::Caches::default();
        let size = f64::from(1_u32 << key.level);
        tile_directions(key, sea)
            .into_iter()
            .map(|up| {
                trial::column_today(map, &strata.tables, up.map(|c| c * sea), size, &mut cache)
            })
            .collect()
    })
}

pub fn measure(
    maker: &Maker,
    map: &WorldMap,
    sea: f64,
    keys: &[part1::TileKey],
    threads: usize,
    seconds: f64,
) {
    println!("\n## CPU twin of tile heights against today's (measured; ms)");
    println!(
        "Both sides alternate; one warm-up round; medians. About {seconds} s a row. \
         Strata step and ice on both sides.\n"
    );
    println!("| tiles | threads | runs | today | twin | twin / today | today min | twin min |");
    println!("|--:|--:|--:|--:|--:|--:|--:|--:|");
    let time = |f: &dyn Fn()| {
        let started = Instant::now();
        f();
        ms(started)
    };
    for count in [64, 256, 591] {
        for workers in [1, threads] {
            let keys = &keys[..count];
            let old = || {
                std::hint::black_box(today(map, maker.strata, sea, keys, workers));
            };
            let new = || {
                std::hint::black_box(maker.tiles(keys, workers));
            };
            old();
            new();
            let (mut a, mut b) = (Vec::new(), Vec::new());
            let started = Instant::now();
            while a.len() < 5 || (started.elapsed().as_secs_f64() < seconds && a.len() < 200) {
                // The order flips each round, so neither side always follows the other.
                if a.len() % 2 == 0 {
                    a.push(time(&old));
                    b.push(time(&new));
                } else {
                    b.push(time(&new));
                    a.push(time(&old));
                }
            }
            let runs = a.len();
            let (low_a, low_b) = (min(&a), min(&b));
            let (a, b) = (part1::median(&mut a), part1::median(&mut b));
            println!(
                "| {count} | {workers} | {runs} | {a:.1} | {b:.1} | {:.2} | {low_a:.1} | {low_b:.1} |",
                b / a
            );
        }
    }
}

fn min(values: &[f64]) -> f64 {
    values.iter().copied().fold(f64::INFINITY, f64::min)
}

/// Where the twin's time goes: each stage alone over the points of `keys`, one thread.
pub fn split(maker: &Maker, keys: &[part1::TileKey]) {
    let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
    let cells = maker.strata.cells(maker.params, &records).words;
    let mut totals = [0.0_f64; 8];
    let mut counts = [0_usize; 2];
    for (n, tile) in records.iter().enumerate() {
        let params = maker.params;
        let mut t = Instant::now();
        let mut lap = |slot: usize| {
            totals[slot] += ms(t);
            t = Instant::now();
        };
        let ridges = ridge_tile(params, tile);
        let corners = twin_corners(maker.texels, params, &ridges, 1);
        counts[0] += corners.len();
        lap(0);
        let angles: [[(bool, u32, u32); TILE as usize]; 2] = std::array::from_fn(|a| {
            std::array::from_fn(|step| angle_of(params, tile, a, step as i32))
        });
        let points: Vec<Point> = (0..POINTS)
            .map(|index| {
                let (i, j) = (index % TILE as usize, index / TILE as usize);
                point_at(params, tile, angles[0][i], angles[1][j])
            })
            .collect();
        lap(1);
        let mut warp = WarpCells::default();
        let moved: Vec<[i32; 3]> = points
            .iter()
            .map(|p| warp_offset_in(params, p.at, p.level, &mut warp))
            .collect();
        lap(2);
        let warped: Vec<[i32; 3]> = points
            .iter()
            .zip(&moved)
            .map(|(p, m)| std::array::from_fn(|a| p.fine[a] + m[a]))
            .collect();
        let places: Vec<(usize, i32, i32)> =
            warped.iter().map(|&w| maker.texels.place(w)).collect();
        let fields: Vec<[i32; 2]> = places.iter().map(|&p| maker.texels.lookup_at(p)).collect();
        lap(3);
        let mut noise = part1::NoiseCells::default();
        let detail: Vec<i32> = points
            .iter()
            .map(|p| part1::fixed_height_in(&maker.salts, p.at, p.level, &mut noise))
            .collect();
        lap(4);
        let ridged: Vec<i32> = points
            .iter()
            .zip(&fields)
            .map(|(p, &[elevation, rough])| {
                if shares(elevation, rough)[1] > 0 {
                    counts[1] += 1;
                    ridge(params, &ridges, &corners, p.at, p.level, 0)
                } else {
                    0
                }
            })
            .collect();
        lap(5);
        let stepped: Vec<i32> = (0..POINTS)
            .map(|i| {
                let [elevation, rough] = fields[i];
                let [detail_share, ridge_share, rs] = shares(elevation, rough);
                let height = elevation
                    + scale_q16(detail[i], detail_share)
                    + scale_q16(scale_q16(ridged[i], ridge_share), rs);
                height
                    + whole::step(
                        &maker.strata.beds,
                        &cells,
                        maker.strata.tables.cell_shift(),
                        n,
                        points[i].fine,
                        height,
                        rough,
                        points[i].level,
                    )
                    .shift
            })
            .collect();
        lap(6);
        let mut block = IceBlock::default();
        let surface: Vec<i32> = places
            .iter()
            .zip(&stepped)
            .map(|(&(face, x, y), &s)| {
                let ice = maker.ice.sample_in(face, x, y, &mut block);
                if covers(ice, s) { ice } else { s }
            })
            .collect();
        lap(7);
        std::hint::black_box(surface);
    }
    let names = [
        "ridge boxes and corner vectors",
        "point positions",
        "warp",
        "map lookup",
        "detail noise",
        "ridged layer",
        "shares and strata step",
        "Glacier ice",
    ];
    let all: f64 = totals.iter().sum();
    println!(
        "\n## Where the CPU twin's time goes ({} tiles, one thread, one run)",
        keys.len()
    );
    println!("| stage | ms | share |");
    println!("|---|--:|--:|");
    for (name, total) in names.into_iter().zip(totals) {
        println!("| {name} | {total:.1} | {:.0} % |", total / all * 100.0);
    }
    println!("| all | {all:.1} | |");
    println!(
        "Corner vectors made: {}; points with the ridged layer: {}",
        counts[0], counts[1]
    );
}
