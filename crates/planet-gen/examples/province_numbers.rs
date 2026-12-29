//! The numbers of each Province kind's land (#420), of a map built fresh **with** or **without** the
//! thermal pass of #383, with the build's time and the process's peak memory, and, with `OUT_DIR`,
//! a hillshade round each spot of `OUT_DIR/spots.txt` (as `province_places` writes it). The numbers
//! are [`WorldMap::province_numbers`]: see there for what each one is.
//!
//! ```sh
//! cargo run --release -p planet-gen --example province_numbers -- SEED with|without [OUT_DIR]
//! ```
//!
//! [`WorldMap::province_numbers`]: planet_gen::world_map::WorldMap::province_numbers

use std::fs::File;
use std::io::BufWriter;
use std::path::PathBuf;

use planet_gen::provinces::ProvinceKind;
use planet_gen::world_map::{ELEVATION_UNITS_PER_METRE, LandNumbers, NO_LAKE, WorldMap, scaling};

const SIZE: u32 = 4096;

fn hillshade(map: &WorldMap, face: usize, i: i64, j: i64, path: &PathBuf) {
    const W: i64 = 256;
    let last = i64::from(map.size()) - 2;
    let (i0, j0) = (
        (i - W / 2).clamp(1, last - W),
        (j - W / 2).clamp(1, last - W),
    );
    let height = |i: i64, j: i64| {
        f64::from(map.texel(face, i as u32, j as u32).elevation)
            / f64::from(ELEVATION_UNITS_PER_METRE)
    };
    let texel_m = f64::from(map.radius()) / brick_store::VOXELS_PER_METRE
        * std::f64::consts::FRAC_PI_2
        / f64::from(map.size());
    let mut pixels = Vec::with_capacity((W * W * 3) as usize);
    for j in j0..j0 + W {
        for i in i0..i0 + W {
            let h = height(i, j);
            let dx = (height(i + 1, j) - height(i - 1, j)) / (2.0 * texel_m);
            let dy = (height(i, j + 1) - height(i, j - 1)) / (2.0 * texel_m);
            let n = [-dx * 2.0, -dy * 2.0, 1.0];
            let len = (n[0] * n[0] + n[1] * n[1] + 1.0f64).sqrt();
            let lit = 0.3 + 0.85 * ((-0.5 * n[0] - 0.6 * n[1] + 0.62) / len / 0.999).max(0.0);
            let t = map.texel(face, i as u32, j as u32);
            let colour = if h <= 0.0 {
                [0.14, 0.30, 0.55]
            } else if t.lake != NO_LAKE || t.drainage >= map.river_threshold() {
                [0.20, 0.45, 0.85]
            } else {
                let k = (h / 1200.0).clamp(0.0, 1.0);
                [0.45 + 0.4 * k, 0.65 + 0.1 * k, 0.35 + 0.45 * k].map(|v| v * lit)
            };
            pixels.extend(colour.map(|c| (c * 255.0).clamp(0.0, 255.0) as u8));
        }
    }
    let file = BufWriter::new(File::create(path).expect("create"));
    let mut encoder = png::Encoder::new(file, W as u32, W as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("header")
        .write_image_data(&pixels)
        .expect("data");
}

fn main() {
    let usage = "usage: province_numbers SEED with|without [OUT_DIR]";
    let mut args = std::env::args().skip(1);
    let seed: u64 = args.next().and_then(|s| s.parse().ok()).expect(usage);
    let variant = args.next().expect(usage);
    let out = args.next().map(PathBuf::from);

    let radius = scaling::radius_voxels(100);
    let threads = machine::threads();
    let (map, times) = match variant.as_str() {
        "with" => WorldMap::with_threads(seed, SIZE, radius, threads),
        "without" => WorldMap::without_thermal(seed, SIZE, radius, threads),
        _ => panic!("{usage}"),
    };
    let numbers = map.province_numbers(threads);
    let row = |name: &str, n: &LandNumbers| {
        println!(
            "ROW {seed} {variant} | {name} | {:.0} | {:.2} | {:.2} | {} | {} | {:.0}",
            n.land_km2,
            n.over_30 * 100.0,
            n.over_45 * 100.0,
            n.valley_spacing_km
                .map_or("-".to_owned(), |s| format!("{s:.2}")),
            n.lakes,
            n.glacier_km2
        );
    };
    for (kind, n) in ProvinceKind::ALL.iter().zip(&numbers.kinds) {
        row(kind.name(), n);
    }
    row("whole Planet", &numbers.planet);
    let peak = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("VmHWM:"))
                .map(str::to_owned)
        });
    println!(
        "TIME {seed} {variant}: build {:.1} s, thermal pass {:.1} s, {} threads, {}",
        times.total.as_secs_f64(),
        times.erode.as_secs_f64(),
        times.threads,
        peak.unwrap_or_default()
    );
    let Some(out) = out else { return };
    let spots = std::fs::read_to_string(out.join("spots.txt")).expect("spots.txt");
    for line in spots.lines() {
        let mut words = line.split_whitespace();
        let slug = words.next().expect("a name");
        let [face, i, j] = std::array::from_fn(|_| {
            words
                .next()
                .and_then(|w| w.parse::<i64>().ok())
                .expect("a number")
        });
        hillshade(
            &map,
            face as usize,
            i,
            j,
            &out.join(format!("{slug}-{variant}.png")),
        );
    }
}
