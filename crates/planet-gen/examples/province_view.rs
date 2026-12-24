//! A map view of one Province kind (#417): finds the 768-texel window of the 100 km map with the
//! most land of the kind and draws it at a texel a pixel, hill-shaded, as a PNG. The images in
//! `docs/pr/417` are made with it.
//!
//! `cargo run --release -p planet-gen --example province_view -- OUT_DIR [KIND ...]`
//!
//! KIND is a Province kind's name (`alpine`, `canyon country`, `karst towers`, ...); with none,
//! the three of the PR.

// The view's colours are a picture, not generator output.
#![allow(clippy::disallowed_methods)]

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use planet_gen::provinces::ProvinceKind;
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, WorldMap, cache, scaling};

const WINDOW: u32 = 768;

fn mix(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|k| a[k] + (b[k] - a[k]) * t)
}

fn find(map: &WorldMap, kind: ProvinceKind) -> (usize, u32, u32) {
    let size = map.size();
    let step = 32;
    let n = (size / step) as usize;
    let mut best = (0.0, 0usize, 0u32, 0u32);
    for face in 0..6 {
        // The share of the kind on land at each sample.
        let hit: Vec<f64> = (0..n * n)
            .map(|k| {
                let (i, j) = ((k % n) as u32 * step, (k / n) as u32 * step);
                let up = map.texel_direction(face, i + step / 2, j + step / 2);
                let land = map.texel(face, i + step / 2, j + step / 2).elevation > 0;
                // The kind's land counts for it, and sea of any kind against: a window that is
                // mostly sea shows nothing of the kind's ground.
                if !land {
                    -1.0
                } else {
                    f64::from(u8::from(map.province_at(up) == kind))
                }
            })
            .collect();
        let w = (WINDOW / step) as usize;
        for y in (0..n - w).step_by(2) {
            for x in (0..n - w).step_by(2) {
                let mut sum = 0.0;
                for yy in y..y + w {
                    for xx in x..x + w {
                        sum += hit[yy * n + xx];
                    }
                }
                if sum > best.0 {
                    best = (sum, face, x as u32 * step, y as u32 * step);
                }
            }
        }
    }
    (best.1, best.2, best.3)
}

fn draw(map: &WorldMap, face: usize, i0: u32, j0: u32, path: &Path) {
    let metre = f64::from(ELEVATION_UNITS_PER_METRE);
    let height = |i: u32, j: u32| f64::from(map.texel(face, i, j).elevation) / metre;
    let texel_m = f64::from(map.radius()) / brick_store::VOXELS_PER_METRE
        * std::f64::consts::FRAC_PI_2
        / f64::from(map.size());
    let sun = [-0.5f64, -0.6, 0.62];
    let mut pixels = Vec::with_capacity((WINDOW * WINDOW * 3) as usize);
    for j in j0..j0 + WINDOW {
        for i in i0..i0 + WINDOW {
            let h = height(i, j);
            let rgb = if h <= 0.0 {
                mix([0.16, 0.36, 0.66], [0.10, 0.22, 0.45], (-h / 400.0).sqrt())
            } else {
                let low = [0.45, 0.70, 0.35];
                let mid = [0.68, 0.70, 0.62];
                let high = [0.85, 0.45, 0.85];
                let c = mix(low, mid, h / 600.0);
                mix(c, high, (h - 600.0) / 1800.0)
            };
            let (dx, dy) = (
                (height(i + 1, j) - height(i - 1, j)) / (2.0 * texel_m),
                (height(i, j + 1) - height(i, j - 1)) / (2.0 * texel_m),
            );
            let n = [-dx * 2.5, -dy * 2.5, 1.0];
            let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            let shade = ((n[0] * sun[0] + n[1] * sun[1] + n[2] * sun[2]) / len).clamp(0.0, 1.0);
            let lit = if h <= 0.0 { 1.0 } else { 0.35 + 0.8 * shade };
            for c in rgb {
                pixels.push((c * lit * 255.0).clamp(0.0, 255.0) as u8);
            }
        }
    }
    let file = BufWriter::new(File::create(path).expect("create"));
    let mut encoder = png::Encoder::new(file, WINDOW, WINDOW);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("header")
        .write_image_data(&pixels)
        .expect("data");
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("OUT_DIR");
    let mut kinds: Vec<ProvinceKind> = args
        .filter_map(|name| {
            let k = ProvinceKind::from_name(&name);
            assert!(k.is_some(), "no Province kind {name}");
            k
        })
        .collect();
    if kinds.is_empty() {
        kinds = vec![
            ProvinceKind::Alpine,
            ProvinceKind::CanyonCountry,
            ProvinceKind::KarstTowers,
        ];
    }
    let radius = scaling::radius_voxels(100);
    let dir = cache::default_dir();
    let loaded = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        4096,
        radius,
        machine::threads(),
    );
    let map = loaded.map;
    // The share of the land (a texel in 16 each way) in each kind, and how far inland it is.
    let mut land = [0u64; 8];
    let mut inland = [0u64; 8];
    for face in 0..6 {
        for j in (8..map.size() - 8).step_by(16) {
            for i in (8..map.size() - 8).step_by(16) {
                if map.texel(face, i, j).elevation <= 0 {
                    continue;
                }
                let k = usize::from(map.province_at(map.texel_direction(face, i, j)).number());
                land[k] += 1;
                // Land 40 texels (1.5 km) from the sea in all four directions.
                if [(40i64, 0i64), (-40, 0), (0, 40), (0, -40)]
                    .iter()
                    .all(|&(di, dj)| {
                        let (a, b) = (i as i64 + di, j as i64 + dj);
                        let size = i64::from(map.size());
                        a < 0
                            || b < 0
                            || a >= size
                            || b >= size
                            || map.texel(face, a as u32, b as u32).elevation > 0
                    })
                {
                    inland[k] += 1;
                }
            }
        }
    }
    let total: u64 = land.iter().sum();
    for kind in ProvinceKind::ALL {
        let k = usize::from(kind.number());
        println!(
            "{:>16}: {:5.1}% of the land, {:5.1}% of it inland",
            kind.name(),
            100.0 * land[k] as f64 / total as f64,
            100.0 * inland[k] as f64 / land[k].max(1) as f64
        );
    }
    for kind in kinds {
        let (face, i, j) = find(&map, kind);
        let name = kind.name().replace(' ', "-");
        println!("{}: face {face} at ({i}, {j})", kind.name());
        draw(
            &map,
            face,
            i.max(1),
            j.max(1),
            &Path::new(&out).join(format!("{name}.png")),
        );
    }
}
