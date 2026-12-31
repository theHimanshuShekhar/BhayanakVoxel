//! `--ice`: where the whole-number ice differs from today's, and why. CPU only: the twin is
//! the GPU's words. Today's code is read at the same Voxel size as each tile.

use super::*;

/// One point of a Glacier tile: the twin against today's, heights in Voxels.
struct Row {
    level: u32,
    /// (ground, ice) of the twin and of today's; no ice is negative infinity.
    ours: [f64; 2],
    theirs: [f64; 2],
    /// The height before the strata step, both sides.
    before: [f64; 2],
    /// The share of the B-spline's weight on texels with ice, at the twin's place.
    weight: f64,
    /// How far the two warped places are apart, in mm on the ground.
    apart: f64,
}

/// The ice if it covers the ground, else the ground.
fn surface([ground, ice]: [f64; 2]) -> f64 {
    if ice > ground && (ground >= 0.0 || ice > 0.0) {
        ice
    } else {
        ground
    }
}

pub fn explain(
    twin: &Twin,
    map: &WorldMap,
    sea: f64,
    keys: &[part1::TileKey],
    words: &[[i32; WORDS]],
    threads: usize,
) {
    let points: Vec<([f64; 3], u32)> = keys
        .iter()
        .flat_map(|&key| {
            let level = Tile::new(key).level;
            tile_directions(key, sea)
                .into_iter()
                .map(move |d| (d, level))
        })
        .collect();
    let indices: Vec<usize> = (0..points.len()).collect();
    let rows = machine::par_map(&indices, POINTS, threads, |&i| {
        let (direction, level) = points[i];
        let point = direction.map(|c| c * sea);
        let w = &words[i];
        let voxels = |v: i32| f64::from(v) / 256.0;
        let ice = if w[18] == NO_ICE {
            f64::NEG_INFINITY
        } else {
            voxels(w[18])
        };
        let mut cache = trial::Caches::default();
        let [ground, today_ice, before] = trial::column_parts_today(
            map,
            &twin.strata.tables,
            point,
            f64::from(1_u32 << level),
            &mut cache,
        );
        let theirs = [ground, today_ice];
        let fine: [i32; 3] = std::array::from_fn(|a| w[15 + a] + w[2 + a]);
        let (face, x, y) = twin.texels.place(fine);
        let (block, fx, fy) = twin.ice.block(face, x, y);
        let (across_x, across_y) = (spline_q15(fx), spline_q15(fy));
        let weight: u32 = (0..16)
            .filter(|&n| block[n] != BARE)
            .map(|n| across_x[n % 4] * across_y[n / 4])
            .sum();
        let length = fine
            .iter()
            .map(|&c| f64::from(c).powi(2))
            .sum::<f64>()
            .sqrt();
        let today = trial::warped_today(map, point);
        let apart = (0..3)
            .map(|a| (f64::from(fine[a]) / length - today[a]).powi(2))
            .sum::<f64>()
            .sqrt()
            * sea
            * MM;
        Row {
            level,
            ours: [voxels(w[11] + w[23]), ice],
            theirs,
            before: [voxels(w[11]), before],
            weight: f64::from(weight) / f64::from(1_u32 << 30),
            apart,
        }
    });
    let has = |p: [f64; 2]| p[1].is_finite();
    println!(
        "\n## Ice against today's at the same Voxel size ({} points)",
        rows.len()
    );
    println!("| difference (mm) | points | mean | p99 | worst |");
    println!("|---|--:|--:|--:|--:|");
    let line = |name: &str, values: Vec<f64>| {
        if !values.is_empty() {
            let points = values.len();
            let (mean, p99, worst) = mean_p99_worst(values);
            println!("| {name} | {points} | {mean:.2} | {p99:.2} | {worst:.2} |");
        }
    };
    let both = || rows.iter().filter(|r| has(r.ours) && has(r.theirs));
    let apart = |a: f64, b: f64| (a - b).abs() * MM;
    let surfaces = |r: &Row| apart(surface(r.ours), surface(r.theirs));
    line(
        "ice top, both have ice",
        both().map(|r| apart(r.ours[1], r.theirs[1])).collect(),
    );
    line(
        "ground, both have ice",
        both().map(|r| apart(r.ours[0], r.theirs[0])).collect(),
    );
    line("surface, both have ice", both().map(surfaces).collect());
    line(
        "surface, ice covers it on either side",
        rows.iter()
            .filter(|r| [r.ours, r.theirs].into_iter().any(|p| surface(p) != p[0]))
            .map(surfaces)
            .collect(),
    );
    line("warped place apart", rows.iter().map(|r| r.apart).collect());
    let mut levels: Vec<u32> = rows.iter().map(|r| r.level).collect();
    levels.sort_unstable();
    levels.dedup();
    for level in levels {
        let at = || rows.iter().filter(|r| r.level == level);
        line(
            &format!("level {level}: height before the strata step"),
            at().map(|r| apart(r.before[0], r.before[1])).collect(),
        );
        line(
            &format!("level {level}: the strata step"),
            at().map(|r| apart(r.ours[0] - r.before[0], r.theirs[0] - r.before[1]))
                .collect(),
        );
    }

    println!(
        "\n| only one has ice: level | which | weight - 0.5 | places apart (mm) | ice over ground (m) | surface step (m) |"
    );
    println!("|--:|---|--:|--:|--:|--:|");
    let mut flips = 0;
    for r in rows.iter().filter(|r| has(r.ours) != has(r.theirs)) {
        flips += 1;
        let (which, side) = if has(r.ours) {
            ("twin", r.ours)
        } else {
            ("today", r.theirs)
        };
        println!(
            "| {} | {which} | {:+.6} | {:.1} | {:.2} | {:.2} |",
            r.level,
            r.weight - 0.5,
            r.apart,
            (side[1] - side[0]) * MM / 1000.0,
            surfaces(r) / 1000.0,
        );
    }
    println!("Points where only one has ice: {flips}");

    let mut worst: Vec<&Row> = both().collect();
    let difference = |r: &Row| (surface(r.ours) - surface(r.theirs)).abs();
    worst.sort_by(|a, b| difference(b).total_cmp(&difference(a)));
    println!(
        "\n| worst, both have ice: level | surface apart (mm) | ground ours / today (m) | ice ours / today (m) | weight - 0.5 |"
    );
    println!("|--:|--:|--:|--:|--:|");
    for r in worst.iter().take(5) {
        let m = |v: f64| v * MM / 1000.0;
        println!(
            "| {} | {:.1} | {:.3} / {:.3} | {:.3} / {:.3} | {:+.4} |",
            r.level,
            difference(r) * MM,
            m(r.ours[0]),
            m(r.theirs[0]),
            m(r.ours[1]),
            m(r.theirs[1]),
            r.weight - 0.5,
        );
    }
}
