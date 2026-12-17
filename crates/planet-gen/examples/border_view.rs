//! Draws where the Biomes meet, seen from straight above, for the look at a border from far
//! (#362): the Biome that the column at each pixel takes, as a Voxel of one level samples it, a
//! colour for each Biome.
//!
//! `cargo run --release -p planet-gen --example border_view -- LAT LON KM LEVEL OUT.png [PX]`
//!
//! The picture is KM kilometres across and PX pixels (default 1000), centred on the place at LAT
//! and LON (degrees; the Planet is the client's, 320 km, from the cache or built). LEVEL is the
//! mip level whose Voxels sample it: a pixel is the Biome of the Voxel it is in, so level 11 shows
//! the border that 100 m Voxels draw (about what the far ground of a 20 km view is made of) and 0
//! the finest. A texel of the world map is 245 m.

use std::path::Path;

use planet_gen::planet::Planet;
use planet_gen::world_map::cache::{self, Loaded};
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS};

#[allow(clippy::disallowed_methods)] // A diagnostic image, not generation.
fn direction((lat, lon): (f64, f64)) -> [f64; 3] {
    let (lat, lon) = (lat.to_radians(), lon.to_radians());
    [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()]
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut next = |what: &str| args.next().unwrap_or_else(|| panic!("missing {what}"));
    let lat: f64 = next("LAT").parse().expect("LAT");
    let lon: f64 = next("LON").parse().expect("LON");
    let km: f64 = next("KM").parse().expect("KM");
    let level: u32 = next("LEVEL").parse().expect("LEVEL");
    let out = next("OUT.png");
    let px: usize = args.next().map_or(1000, |s| s.parse().expect("PX"));

    let dir = cache::default_dir();
    let Loaded { map, .. } = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    );
    let planet = Planet::new(map);
    let up = direction((lat, lon));
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let unit = |v: [f64; 3]| {
        let n = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|c| c / n)
    };
    let east = unit(cross([0.0, 1.0, 0.0], up));
    let north = cross(up, east);
    let sea = planet.sea_radius();
    // Voxels a pixel steps, and the width of the Voxels that sample it.
    let voxels_per_px = km * 1000.0 * 20.0 / px as f64;
    let size = f64::from(1u32 << level);
    let mut image = vec![0u8; px * px * 3];
    let threads = machine::threads();
    let rows = machine::par_pieces(px, threads, |row| {
        let mut line = vec![0u8; px * 3];
        for col in 0..px {
            let x = (col as f64 - px as f64 / 2.0 + 0.5) * voxels_per_px;
            let y = (px as f64 / 2.0 - row as f64 - 0.5) * voxels_per_px;
            // The middle of the Voxel of this level that the pixel is in.
            let snap = |v: f64| ((v / size).floor() + 0.5) * size;
            let (x, y) = (snap(x), snap(y));
            let point: [f64; 3] = std::array::from_fn(|a| up[a] * sea + east[a] * x + north[a] * y);
            let id = planet.biome_at(point, size).0;
            let h = u32::from(id).wrapping_mul(2_654_435_761);
            let rgb = [
                (h >> 8) as u8 | 0x40,
                (h >> 16) as u8 | 0x40,
                (h >> 24) as u8 | 0x40,
            ];
            line[col * 3..col * 3 + 3].copy_from_slice(&rgb);
        }
        line
    });
    for (row, line) in rows.into_iter().enumerate() {
        image[row * px * 3..(row + 1) * px * 3].copy_from_slice(&line);
    }
    let file = std::fs::File::create(Path::new(&out)).expect("create the picture");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), px as u32, px as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(&image)
        .expect("png data");
    println!("wrote {out}");
}
