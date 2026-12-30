//! Draws where the Biomes meet, seen from straight above, for the look at a border from far
//! (#362): the Biome that the column at each pixel takes, as a Voxel of one level samples it, a
//! colour for each Biome.
//!
//! `cargo run --release -p planet-gen --example border_view -- LAT LON KM LEVEL OUT.png [PX]`
//!
//! The picture is KM kilometres across and PX pixels (default 1000), centred on the place at LAT
//! and LON (degrees; the Planet is the client's own, from the cache or built). LEVEL is the
//! mip level whose Voxels sample it: a pixel is the Biome of the Voxel it is in, so level 11 shows
//! the border that 100 m Voxels draw (about what the far ground of a 20 km view is made of) and 0
//! the finest. A texel of the world map is 38 m.
//!
//! Two more modes draw the Voxels themselves, ground and Plants, on the CPU (no GPU is needed;
//! flat light and one hard shadow, so they compare two builds and are not the client's look):
//!
//! `... -- top LAT LON KM OUT.png [PX]`: from straight above, KM kilometres across.
//!
//! `... -- view LAT LON METRES HEADING PITCH OUT.png [WIDTH]`: a camera METRES above the ground
//! at LAT and LON, HEADING degrees clockwise from north, PITCH degrees above the horizon.
//!
//! `BORDER_BAND=LO,HI` draws with another width of the mixing band, in metres.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use brick_store::{Brick, BrickCoord, Material};
use materials::MaterialTable;

use planet_gen::planet::Planet;
use planet_gen::world_map::cache::{self, Loaded};
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, WorldMap};

#[allow(clippy::disallowed_methods)] // A diagnostic image, not generation.
fn direction((lat, lon): (f64, f64)) -> [f64; 3] {
    let (lat, lon) = (lat.to_radians(), lon.to_radians());
    [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[allow(clippy::disallowed_methods)] // A diagnostic image, not generation.
fn unit(v: [f64; 3]) -> [f64; 3] {
    let n = dot(v, v).sqrt();
    v.map(|c| c / n)
}

fn along(a: [f64; 3], b: [f64; 3], t: f64) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i] * t)
}

/// The map, with the mixing band `BORDER_BAND` asks for.
fn banded(map: WorldMap) -> WorldMap {
    let Ok(band) = std::env::var("BORDER_BAND") else {
        return map;
    };
    let (narrowest, widest) = band.split_once(',').expect("BORDER_BAND=LO,HI");
    let metres = |s: &str| s.parse().expect("BORDER_BAND=LO,HI");
    map.with_biome_band(metres(narrowest), metres(widest))
}

/// The bricks that the rays have looked into, of every level, made once between the threads.
type Shard = Mutex<BTreeMap<(usize, BrickCoord), Arc<Brick>>>;

struct Scene {
    planet: Planet,
    shards: Vec<Shard>,
    up: [f64; 3],
    sun: [f64; 3],
}

/// The brick a ray is in, so that its next step need not look it up again.
type Last = Option<((usize, BrickCoord), Arc<Brick>)>;

struct Hit {
    t: f64,
    material: Material,
    normal: [f64; 3],
}

impl Scene {
    fn brick(&self, level: usize, at: BrickCoord, last: &mut Last) -> Arc<Brick> {
        let key = (level, at);
        if let Some((held, brick)) = last
            && *held == key
        {
            return brick.clone();
        }
        let h = at.0.iter().fold(level as u32, |h, &c| {
            (h ^ c as u32).wrapping_mul(2_654_435_761)
        });
        let shard = &self.shards[(h >> 24) as usize % self.shards.len()];
        let held = shard.lock().expect("shard").get(&key).cloned();
        let brick = held.unwrap_or_else(|| {
            let made = Arc::new(if level == 0 {
                self.planet.brick(at)
            } else {
                self.planet.coarse_brick(level, at)
            });
            shard.lock().expect("shard").insert(key, made.clone());
            made
        });
        *last = Some((key, brick.clone()));
        brick
    }

    /// The first Voxel on the ray from `from` towards the unit `towards`, both in Voxels, no
    /// further than `reach`; `level_at` says which level to look at a distance `t` in.
    fn march(
        &self,
        from: [f64; 3],
        towards: [f64; 3],
        reach: f64,
        level_at: impl Fn(f64) -> usize,
        last: &mut Last,
    ) -> Option<Hit> {
        // Nothing stands higher above the sea than this.
        let ceiling = self.planet.sea_radius() + 12_000.0 * 20.0;
        let mut t = 0.0;
        let mut face = 1;
        while t < reach {
            let level = level_at(t);
            let size = f64::from(1u32 << level);
            let p = along(from, towards, t + size * 1e-4);
            if dot(p, p) > ceiling * ceiling && dot(p, towards) > 0.0 {
                return None;
            }
            let voxel: [i32; 3] = std::array::from_fn(|a| (p[a] / size).floor() as i32);
            let at = BrickCoord(voxel.map(|v| v.div_euclid(8)));
            let brick = self.brick(level, at, last);
            let cell = if brick.is_air() {
                8.0 * size
            } else {
                let local = voxel.map(|v| v.rem_euclid(8) as u8);
                if let Some(material) = brick.get(local) {
                    let mut normal = [0.0; 3];
                    normal[face] = -towards[face].signum();
                    return Some(Hit {
                        t,
                        material,
                        normal,
                    });
                }
                size
            };
            // To where the ray leaves the brick or the Voxel.
            let mut exit = f64::INFINITY;
            for a in 0..3 {
                if towards[a] == 0.0 {
                    continue;
                }
                let low = (p[a] / cell).floor() * cell;
                let wall = if towards[a] > 0.0 { low + cell } else { low };
                let to = (wall - from[a]) / towards[a];
                if to < exit {
                    (exit, face) = (to, a);
                }
            }
            t = exit.max(t + size * 1e-3);
        }
        None
    }

    /// The colour, sRGB, that the ray sees.
    #[allow(clippy::disallowed_methods)] // A diagnostic image, not generation.
    fn colour(
        &self,
        from: [f64; 3],
        towards: [f64; 3],
        level_at: impl Fn(f64) -> usize + Copy,
        last: &mut Last,
    ) -> [u8; 3] {
        let sky = [0.45, 0.60, 0.80];
        let linear = match self.march(from, towards, 40_000.0 * 20.0, level_at, last) {
            None => sky,
            Some(hit) => {
                let albedo = MaterialTable::built_in()
                    .get(hit.material)
                    .map_or([1.0, 0.0, 1.0], |def| def.colour);
                let facing = dot(hit.normal, self.sun).max(0.0);
                let level = level_at(hit.t);
                let size = f64::from(1u32 << level);
                let surface = along(along(from, towards, hit.t), hit.normal, size * 0.01);
                let shadowed = facing > 0.0
                    && self
                        .march(surface, self.sun, 200.0 * size.max(4.0), |_| level, last)
                        .is_some();
                let open = 0.5 + 0.5 * dot(hit.normal, self.up);
                let light = 0.25 + 0.35 * open + if shadowed { 0.0 } else { 1.1 * facing };
                let haze = 1.0 - (-hit.t / (45_000.0 * 20.0)).exp();
                std::array::from_fn(|c| f64::from(albedo[c]) * light * (1.0 - haze) + sky[c] * haze)
            }
        };
        linear.map(|c: f64| {
            let c = c.clamp(0.0, 1.0);
            let srgb = if c <= 0.003_130_8 {
                12.92 * c
            } else {
                1.055 * c.powf(1.0 / 2.4) - 0.055
            };
            (srgb * 255.0).round() as u8
        })
    }
}

/// The level whose Voxels are about `voxels` wide, never wider.
fn level_for(voxels: f64) -> usize {
    (voxels.max(1.0) as u32).ilog2().min(11) as usize
}

#[allow(clippy::disallowed_methods)] // A diagnostic image, not generation.
fn voxels_picture(planet: Planet, mode: &str, args: &mut impl Iterator<Item = String>) {
    let mut next = |what: &str| args.next().unwrap_or_else(|| panic!("missing {what}"));
    let number = |s: String| -> f64 { s.parse().expect("a number") };
    let lat = number(next("LAT"));
    let lon = number(next("LON"));
    let up = direction((lat, lon));
    let east = unit(cross([0.0, 1.0, 0.0], up));
    let north = cross(up, east);
    let sea = planet.sea_radius();
    let ground = planet.ground_height(up.map(|c| c * sea)).max(0.0);
    // The sun 40 degrees up, in the south-west.
    let sun = unit(std::array::from_fn(|a| {
        up[a] * 0.64 - east[a] * 0.55 - north[a] * 0.54
    }));
    let scene = Scene {
        planet,
        shards: (0..64).map(|_| Shard::default()).collect(),
        up,
        sun,
    };
    let (out, width, height, image) = if mode == "top" {
        let km = number(next("KM"));
        let out = next("OUT.png");
        let px: usize = args.next().map_or(1000, |s| s.parse().expect("PX"));
        let voxels_per_px = km * 1000.0 * 20.0 / px as f64;
        let level = level_for(voxels_per_px);
        let image = tiles(px, px, |col, row, last| {
            let x = (col as f64 - px as f64 / 2.0 + 0.5) * voxels_per_px;
            let y = (px as f64 / 2.0 - row as f64 - 0.5) * voxels_per_px;
            let flat = unit(std::array::from_fn(|a| {
                up[a] * sea + east[a] * x + north[a] * y
            }));
            // From above the highest tree over the ground under the pixel.
            let h = scene.planet.ground_height(flat.map(|c| c * sea)).max(0.0);
            let from = flat.map(|c| c * (sea + h + 80.0 * 20.0));
            scene.colour(from, flat.map(|c| -c), |_| level, last)
        });
        (out, px, px, image)
    } else {
        let metres = number(next("METRES"));
        let heading = number(next("HEADING")).to_radians();
        let pitch = number(next("PITCH")).to_radians();
        let out = next("OUT.png");
        let width: usize = args.next().map_or(960, |s| s.parse().expect("WIDTH"));
        let height = width * 5 / 8;
        let from: [f64; 3] = up.map(|c| c * (sea + ground + metres * 20.0));
        let level_ahead: [f64; 3] =
            std::array::from_fn(|a| north[a] * heading.cos() + east[a] * heading.sin());
        let ahead: [f64; 3] =
            std::array::from_fn(|a| level_ahead[a] * pitch.cos() + up[a] * pitch.sin());
        let right = unit(cross(up, level_ahead));
        let top = unit(cross(ahead, right));
        // 75 degrees across.
        let step = 2.0 * (75f64.to_radians() / 2.0).tan() / width as f64;
        let image = tiles(width, height, |col, row, last| {
            let x = (col as f64 - width as f64 / 2.0 + 0.5) * step;
            let y = (height as f64 / 2.0 - row as f64 - 0.5) * step;
            let towards = unit(std::array::from_fn(|a| {
                ahead[a] + right[a] * x + top[a] * y
            }));
            scene.colour(from, towards, |t| level_for(t * step), last)
        });
        (out, width, height, image)
    };
    write_png(&out, width, height, &image);
}

/// A picture of `width` by `height` pixels from `pixel(column, row)`, tile by tile across the
/// threads.
fn tiles(
    width: usize,
    height: usize,
    pixel: impl Fn(usize, usize, &mut Last) -> [u8; 3] + Sync,
) -> Vec<u8> {
    const TILE: usize = 32;
    let across = width.div_ceil(TILE);
    let made = machine::par_pieces(across * height.div_ceil(TILE), machine::threads(), |n| {
        let (left, top) = ((n % across) * TILE, (n / across) * TILE);
        let mut last = None;
        let mut tile = Vec::new();
        for row in top..(top + TILE).min(height) {
            for col in left..(left + TILE).min(width) {
                tile.push((row * width + col, pixel(col, row, &mut last)));
            }
        }
        tile
    });
    let mut image = vec![0u8; width * height * 3];
    for (at, rgb) in made.into_iter().flatten() {
        image[at * 3..at * 3 + 3].copy_from_slice(&rgb);
    }
    image
}

fn write_png(out: &str, width: usize, height: usize, image: &[u8]) {
    let file = std::fs::File::create(Path::new(out)).expect("create the picture");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .expect("png header")
        .write_image_data(image)
        .expect("png data");
    println!("wrote {out}");
}

fn main() {
    let mut args = std::env::args().skip(1).peekable();
    let mode = args.next_if(|a| a == "top" || a == "view");
    let dir = cache::default_dir();
    let Loaded { map, .. } = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    );
    let planet = Planet::new(banded(map));
    if let Some(mode) = mode {
        voxels_picture(planet, &mode, &mut args);
        return;
    }
    let mut next = |what: &str| args.next().unwrap_or_else(|| panic!("missing {what}"));
    let lat: f64 = next("LAT").parse().expect("LAT");
    let lon: f64 = next("LON").parse().expect("LON");
    let km: f64 = next("KM").parse().expect("KM");
    let level: u32 = next("LEVEL").parse().expect("LEVEL");
    let out = next("OUT.png");
    let px: usize = args.next().map_or(1000, |s| s.parse().expect("PX"));

    let up = direction((lat, lon));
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
    write_png(&out, px, px, &image);
}
