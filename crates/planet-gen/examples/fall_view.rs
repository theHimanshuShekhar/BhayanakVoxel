//! Draws a fall on the CPU, from the generator's ground and water columns (#370): a perspective
//! view of a camera in the terms of `client lookdev`, or a map seen from straight above, without a
//! GPU. The columns are sampled on a grid round the place looked at, and each pixel's ray is
//! marched over it.
//!
//! `cargo run --release -p planet-gen --example fall_view -- --at LAT,LON,H --look LAT,LON,H \
//!  --out FILE.png [--size 640x360] [--half 250] [--res 0.25] [--top]`
//!
//! `H` is metres above the sea. `--half` is half the side of the sampled square in metres and
//! `--res` its cell. White is water on a face, blue is flat water.

// Development coordinates, not generator output.
#![allow(clippy::disallowed_methods)]

use brick_store::VOXELS_PER_METRE as VPM;
use planet_gen::planet::{PictureGround, Planet, tangents};
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, cache};

fn norm(v: [f64; 3]) -> [f64; 3] {
    let l = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    v.map(|c| c / l)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn add(a: [f64; 3], b: [f64; 3], s: f64) -> [f64; 3] {
    std::array::from_fn(|k| a[k] + b[k] * s)
}

/// The columns round `centre`, on its tangent plane (the direction of a cell is the centre plus
/// the plane's offsets, normalised): the ground and the water in metres above the sea.
struct Grid {
    centre: [f64; 3],
    axes: ([f64; 3], [f64; 3]),
    metres: f64,
    half: f64,
    res: f64,
    side: usize,
    cells: Vec<(f32, f32)>,
}

impl Grid {
    fn new(planet: &Planet, centre: [f64; 3], half: f64, res: f64) -> Grid {
        let metres = f64::from(planet.radius()) / VPM;
        let axes = tangents(centre);
        let side = (2.0 * half / res) as usize + 1;
        let mut cells = vec![(0.0f32, 0.0f32); side * side];
        machine::par_chunks(&mut cells, side, machine::threads(), |from, chunk| {
            let mut cache = PictureGround::default();
            for (k, cell) in chunk.iter_mut().enumerate() {
                let (i, j) = ((from + k) % side, (from + k) / side);
                let (x, y) = (i as f64 * res - half, j as f64 * res - half);
                let dir = norm(add(add(centre, axes.0, x / metres), axes.1, y / metres));
                let point = dir.map(|c| c * f64::from(planet.radius()));
                let (ground, water) = planet.ground_and_water_cached(point, &mut cache);
                *cell = ((ground / VPM) as f32, (water / VPM) as f32);
            }
        });
        Grid {
            centre,
            axes,
            metres,
            half,
            res,
            side,
            cells,
        }
    }

    fn place(&self, dir: [f64; 3]) -> Option<(usize, usize)> {
        let along = dot(dir, self.centre);
        let x = dot(dir, self.axes.0) / along * self.metres;
        let y = dot(dir, self.axes.1) / along * self.metres;
        let i = ((x + self.half) / self.res).round();
        let j = ((y + self.half) / self.res).round();
        let inside = |k: f64| k >= 0.0 && k < self.side as f64;
        (along > 0.0 && inside(i) && inside(j)).then_some((i as usize, j as usize))
    }

    fn cell(&self, i: usize, j: usize) -> (f32, f32) {
        self.cells[j * self.side + i]
    }

    /// The colour of the cell's top as lit from the north-west: water white on a face.
    fn colour(&self, i: usize, j: usize, water: bool) -> [f64; 3] {
        let last = self.side - 1;
        // Over a quarter of a metre at least, so the Voxel steps do not show.
        let reach = ((0.5 / self.res).round() as usize).max(1);
        let top = |i: usize, j: usize| {
            let (g, w) = self.cell(i, j);
            f64::from(g.max(w))
        };
        let (a, b) = (i.saturating_sub(reach), (i + reach).min(last));
        let (c, d) = (j.saturating_sub(reach), (j + reach).min(last));
        let dx = (top(b, j) - top(a, j)) / ((b - a) as f64 * self.res);
        let dy = (top(i, d) - top(i, c)) / ((d - c) as f64 * self.res);
        let n = norm([-dx, -dy, 1.0]);
        let sun = norm([-0.5, 0.6, 0.62]);
        let light = 0.35 + 0.65 * dot(n, sun).max(0.0);
        let (g, _) = self.cell(i, j);
        let base = if water {
            let steep = 1.0 - n[2];
            let white = ((steep - 0.15) / 0.25).clamp(0.0, 1.0);
            let flat = [0.05, 0.28, 0.45];
            std::array::from_fn(|k| flat[k] + (0.95 - flat[k]) * white)
        } else if (f64::from(g) / 4.0).rem_euclid(2.0) < 1.0 {
            [0.55, 0.45, 0.31]
        } else {
            [0.47, 0.37, 0.26]
        };
        base.map(|c| c * light)
    }

    /// What a ray from `from` (metres from the Planet's centre) along `d` meets first.
    fn trace(&self, from: [f64; 3], d: [f64; 3], far: f64) -> [f64; 3] {
        let sky = [0.45, 0.62, 0.85];
        let at = |t: f64| {
            let p = add(from, d, t);
            let r = dot(p, p).sqrt();
            (p.map(|c| c / r), r - self.metres)
        };
        let under = |t: f64| -> Option<(usize, usize, bool)> {
            let (dir, height) = at(t);
            let (i, j) = self.place(dir)?;
            let (g, w) = self.cell(i, j);
            (height <= f64::from(g.max(w))).then_some((i, j, w > g))
        };
        let mut t = 0.0;
        let mut last = 0.0;
        while t < far {
            t += (0.4 * self.res).max(t * 0.0006);
            if under(t).is_some() {
                let (mut lo, mut hi) = (last, t);
                for _ in 0..8 {
                    let mid = 0.5 * (lo + hi);
                    if under(mid).is_some() {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                let (i, j, water) = under(hi).expect("still under");
                let haze = 1.0 - (-hi / 6000.0).exp();
                let c = self.colour(i, j, water);
                return std::array::from_fn(|k| c[k] + (sky[k] - c[k]) * haze);
            }
            last = t;
        }
        sky
    }
}

fn parse_place(text: &str) -> [f64; 3] {
    let v: Vec<f64> = text
        .split(',')
        .map(|s| s.parse().expect("number"))
        .collect();
    [v[0], v[1], v[2]]
}

fn unit(lat: f64, lon: f64) -> [f64; 3] {
    let (a, o) = (lat.to_radians(), lon.to_radians());
    [a.cos() * o.cos(), a.sin(), a.cos() * o.sin()]
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let get = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .map(|i| args[i + 1].clone())
    };
    let at = parse_place(&get("--at").expect("--at lat,lon,h"));
    let look = parse_place(&get("--look").expect("--look lat,lon,h"));
    let out = get("--out").expect("--out file.png");
    let size = get("--size").unwrap_or_else(|| "640x360".into());
    let (w, h) = size.split_once('x').expect("WxH");
    let (w, h): (usize, usize) = (w.parse().expect("width"), h.parse().expect("height"));
    let half: f64 = get("--half").map_or(250.0, |v| v.parse().expect("--half"));
    let res: f64 = get("--res").map_or(0.25, |v| v.parse().expect("--res"));
    let top = args.iter().any(|a| a == "--top");

    let dir = cache::default_dir();
    let map = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    )
    .map;
    let planet = Planet::new(map);
    let metres = f64::from(planet.radius()) / VPM;
    let started = std::time::Instant::now();
    let grid = Grid::new(&planet, unit(look[0], look[1]), half, res);
    eprintln!("columns in {:.1?}", started.elapsed());

    // `--line x0,y0,x1,y1,step`: the columns along a line of the plane, in metres.
    if let Some(line) = get("--line") {
        let v: Vec<f64> = line
            .split(',')
            .map(|s| s.parse().expect("number"))
            .collect();
        let (dx, dy) = (v[2] - v[0], v[3] - v[1]);
        let n = ((dx * dx + dy * dy).sqrt() / v[4]) as usize;
        for k in 0..=n {
            let f = k as f64 / n as f64;
            let (x, y) = (v[0] + dx * f, v[1] + dy * f);
            let i = ((x + half) / res).round() as usize;
            let j = ((y + half) / res).round() as usize;
            let (g, water) = grid.cell(i.min(grid.side - 1), j.min(grid.side - 1));
            let water = if water > g { water } else { f32::NAN };
            println!("{x:8.2} {y:8.2} ground {g:8.2} water {water:8.2}");
        }
    }
    let mut pixels = vec![[0u8; 3]; w * h];
    let byte = |c: [f64; 3]| c.map(|v| (v.clamp(0.0, 1.0).powf(1.0 / 1.6) * 255.0) as u8);
    if top {
        machine::par_fill(&mut pixels, w, machine::threads(), |n| {
            let (px, py) = (n % w, n / w);
            let span = (grid.side - 1) as f64;
            let i = (px as f64 / (w - 1) as f64 * span) as usize;
            let j = ((h - 1 - py) as f64 / (h - 1) as f64 * span) as usize;
            let (g, water) = grid.cell(i, j);
            byte(grid.colour(i, j, water > g))
        });
    } else {
        let eye = unit(at[0], at[1]).map(|c| c * (metres + at[2]));
        let target = unit(look[0], look[1]).map(|c| c * (metres + look[2]));
        let forward = norm(add(target, eye, -1.0));
        let up = norm(eye);
        let right = norm(cross(forward, up));
        let over = cross(right, forward);
        let tan = (70f64.to_radians() / 2.0).tan();
        let aspect = w as f64 / h as f64;
        let far = dot(add(target, eye, -1.0), add(target, eye, -1.0)).sqrt() + 2.0 * half;
        machine::par_fill(&mut pixels, 64, machine::threads(), |n| {
            let (px, py) = (n % w, n / w);
            let x = (2.0 * (px as f64 + 0.5) / w as f64 - 1.0) * tan * aspect;
            let y = (1.0 - 2.0 * (py as f64 + 0.5) / h as f64) * tan;
            let d = norm(add(add(forward, right, x), over, y));
            byte(grid.trace(eye, d, far))
        });
    }
    let file = std::fs::File::create(&out).expect("create the image");
    let mut png = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    png.set_color(png::ColorType::Rgb);
    png.set_depth(png::BitDepth::Eight);
    png.write_header()
        .and_then(|mut writer| writer.write_image_data(pixels.as_flattened()))
        .expect("write the image");
    eprintln!("{out} in {:.1?}", started.elapsed());
}
