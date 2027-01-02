//! Throwaway probe for #806, round 4: are the far ridges of the tour's "forest edge" view real
//! relief? It emulates on the CPU the two normals of the shaders (`smooth_normal`, common.wgsl,
//! and the 13 column plane, `ground_about`, sun.wgsl) on the bricks the generator makes, and sets
//! them against the generator's own height. Not for merging.

use std::collections::HashMap;
use std::sync::{Arc, RwLock};

use brick_store::{Brick, BrickCoord, VOXELS_PER_METRE};
use materials::MaterialTable;
use planet_gen::planet::{COVER_MATERIALS, PictureGround, Planet};

use super::Tour;
use super::forests;
use super::world::{V3, World, add, dot, mul, norm};

/// Where level 0 ends, over two: Voxels (1440 rows, 70 degrees, the 4090's detail reach of 1.25).
const D0: f64 = 1285.0;
const LOOSE: [&str; 11] = [
    "soil",
    "grassy soil",
    "clay",
    "gravel",
    "sand",
    "red sand",
    "snow",
    "mud",
    "peat",
    "podzol",
    "dry grass",
];

type Bricks = RwLock<HashMap<(usize, [i32; 3]), Arc<Brick>>>;

struct Scene<'a> {
    planet: &'a Planet,
    bricks: Bricks,
    /// The camera's up, the shader's `look_up`.
    look_up: V3,
    axis: usize,
}

fn sub(a: V3, b: V3) -> V3 {
    add(a, mul(b, -1.0))
}

fn length(a: V3) -> f64 {
    dot(a, a).sqrt()
}

fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn level_at(distance: f64) -> usize {
    (distance / D0).log2().floor().max(0.0) as usize
}

/// 3: ground cover, 4: loose ground, 5: dune sand, 1: anything else.
fn class(m: brick_store::Material) -> u32 {
    let name = MaterialTable::built_in()
        .get(m)
        .map_or("", |d| d.name.as_str());
    if COVER_MATERIALS.contains(&m) {
        3
    } else if name == "sand" || name == "red sand" {
        5
    } else if LOOSE.contains(&name) {
        4
    } else {
        1
    }
}

impl Scene<'_> {
    /// The Voxel `v` of `level`.
    fn voxel(&self, level: usize, v: [i32; 3]) -> Option<brick_store::Material> {
        let coord = v.map(|c| c.div_euclid(8));
        let local = v.map(|c| c.rem_euclid(8) as u8);
        if let Some(b) = self.bricks.read().unwrap().get(&(level, coord)) {
            return b.get(local);
        }
        let brick = if level == 0 {
            self.planet.brick(BrickCoord(coord))
        } else {
            self.planet.coarse_brick(level, BrickCoord(coord))
        };
        let got = brick.get(local);
        self.bricks
            .write()
            .unwrap()
            .insert((level, coord), Arc::new(brick));
        got
    }

    /// `smooth_normal` of the Voxel `v` hit through `face`.
    fn smooth(&self, level: usize, v: [i32; 3], face: [i32; 3]) -> V3 {
        let mut sum = [0.0f64; 3];
        for dz in -2..=2i32 {
            for dy in -2..=2i32 {
                for dx in -2..=2i32 {
                    let d = [dx, dy, dz];
                    let at = std::array::from_fn(|a| v[a] + face[a] + d[a]);
                    if self.voxel(level, at).is_some() {
                        let d2 = f64::from(dx * dx + dy * dy + dz * dz);
                        // exp(-d2 / (2 * 1.4^2))
                        let w = (-d2 / 3.92).exp();
                        sum = add(sum, mul(d.map(f64::from), w));
                    }
                }
            }
        }
        let face = face.map(f64::from);
        if dot(sum, sum) < 1e-6 {
            return face;
        }
        norm(add(norm(mul(sum, -1.0)), mul(face, 0.25)))
    }

    /// The plane of `ground_about`, or `None` where it fits none.
    fn plane(&self, level: usize, voxel: [i32; 3]) -> Option<V3> {
        let toward = self.look_up;
        let axis = self.axis;
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut up = [0i32; 3];
        up[axis] = if toward[axis] > 0.0 { 1 } else { -1 };
        let ground = |at: [i32; 3]| self.voxel(level, at).is_some_and(|m| class(m) >= 3);
        let column_top = |at: [i32; 3], reach: i32| -> Option<i32> {
            let (mut k, mut step) = (0, 0);
            for i in 0..=reach {
                let g = ground(std::array::from_fn(|a| at[a] + up[a] * k));
                if i == 0 {
                    step = if g { 1 } else { -1 };
                } else if g != (step > 0) {
                    return Some(k - step.max(0));
                }
                k += step;
            }
            None
        };
        let mut under = voxel;
        let (mut count, mut sum) = (1.0, [0.0f64; 3]);
        let (mut aa, mut ab, mut bb, mut ah, mut bh) = (0.0, 0.0, 0.0, 0.0, 0.0);
        let columns = [(3, 1), (7, -2), (12, 1), (-1, 3), (2, 7), (-1, 12)];
        for n in 0..13usize {
            let offset: (i32, i32) = if n == 0 {
                (0, 0)
            } else {
                let c = columns[(n - 1) / 2];
                let s = if n & 1 == 1 { 1 } else { -1 };
                (c.0 * s, c.1 * s)
            };
            let level_rise = (-(toward[u] * f64::from(offset.0) + toward[v] * f64::from(offset.1))
                / toward[axis].abs().max(0.5))
            .round() as i32;
            let mut at: [i32; 3] = std::array::from_fn(|a| under[a] + up[a] * level_rise);
            at[u] += offset.0;
            at[v] += offset.1;
            let reach = if n == 0 {
                8
            } else {
                offset.0.abs().max(offset.1.abs()) + 3
            };
            let top = column_top(at, reach);
            if n == 0 {
                let top = top.filter(|&t| t <= 2)?;
                under = std::array::from_fn(|a| voxel[a] + up[a] * top);
            } else if let Some(top) = top {
                let p = [
                    f64::from(offset.0),
                    f64::from(offset.1),
                    f64::from(level_rise + top),
                ];
                count += 1.0;
                sum = add(sum, p);
                aa += p[0] * p[0];
                ab += p[0] * p[1];
                bb += p[1] * p[1];
                ah += p[0] * p[2];
                bh += p[1] * p[2];
            }
        }
        let mean = mul(sum, 1.0 / count);
        aa -= sum[0] * mean[0];
        ab -= sum[0] * mean[1];
        bb -= sum[1] * mean[1];
        ah -= sum[0] * mean[2];
        bh -= sum[1] * mean[2];
        let det = aa * bb - ab * ab;
        if aa < 8.0 || bb < 8.0 || det < 0.1 * aa * bb {
            return None;
        }
        let mut normal = up.map(f64::from);
        normal[u] = -(ah * bb - bh * ab) / det;
        normal[v] = -(bh * aa - ah * ab) / det;
        Some(norm(normal))
    }

    /// The generator's height above the sea at the direction of `p`, Voxels, with the detail of
    /// Voxels `size` apart.
    fn ground(&self, p: V3, size: f64, cache: &mut PictureGround) -> f64 {
        let r = length(p);
        let g = self.planet.probe806_ground(p, size, cache);
        // Asked again at the ground itself, where the bricks sample it.
        let at = mul(p, (self.planet.sea_radius() + g) / r);
        self.planet.probe806_ground(at, size, cache)
    }

    /// Where the ray from `o` along `d` first goes under the ground: the distance.
    fn march(&self, o: V3, d: V3, caches: &mut HashMap<usize, PictureGround>) -> Option<f64> {
        let sea = self.planet.sea_radius();
        let gap = |t: f64, caches: &mut HashMap<usize, PictureGround>| {
            let p = add(o, mul(d, t));
            let level = level_at(t);
            let g = self.planet.probe806_ground(
                p,
                f64::from(1u32 << level),
                caches.entry(level).or_default(),
            );
            length(p) - sea - g.max(0.0)
        };
        let (mut before, mut t) = (0.0, 0.0);
        while t < 900_000.0 {
            let h = gap(t, caches);
            if h < 0.0 {
                let (mut lo, mut hi) = (before, t);
                for _ in 0..12 {
                    let mid = (lo + hi) / 2.0;
                    if gap(mid, caches) < 0.0 {
                        hi = mid
                    } else {
                        lo = mid
                    }
                }
                return Some(hi);
            }
            before = t;
            t += (0.35 * h)
                .max(0.5 * f64::from(1u32 << level_at(t)))
                .max(4.0);
            // Out and away above every mountain.
            if h > 250_000.0 && dot(add(o, mul(d, t)), d) > 0.0 {
                break;
            }
        }
        None
    }

    /// The first drawn Voxel of `level` on the ray from `o` along `d` at or after `from`, and the
    /// face it is entered by.
    fn walk(&self, o: V3, d: V3, from: f64, level: usize) -> Option<([i32; 3], [i32; 3])> {
        let size = f64::from(1u32 << level);
        let p = mul(add(o, mul(d, from)), 1.0 / size);
        let mut v = p.map(|c| c.floor() as i32);
        let step: [i32; 3] = d.map(|c| if c >= 0.0 { 1 } else { -1 });
        let delta = d.map(|c| 1.0 / c.abs().max(1e-12));
        let mut side: V3 = std::array::from_fn(|a| {
            let f = p[a] - p[a].floor();
            delta[a] * if d[a] >= 0.0 { 1.0 - f } else { f }
        });
        let mut face = [0; 3];
        face[self.axis] = if self.look_up[self.axis] > 0.0 { 1 } else { -1 };
        for _ in 0..64 {
            if self.voxel(level, v).is_some() {
                return Some((v, face));
            }
            let a = (0..3).min_by(|&a, &b| side[a].total_cmp(&side[b])).unwrap();
            v[a] += step[a];
            side[a] += delta[a];
            face = [0; 3];
            face[a] = -step[a];
        }
        None
    }
}

/// The slope of a surface of normal `n` along the level direction `t`, under the radial `up`.
fn slope(n: V3, up: V3, t: V3) -> f64 {
    -dot(n, t) / dot(n, up).max(0.05)
}

/// `values` less the best quadratic through them.
fn detrend(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    let x: Vec<f64> = (0..n)
        .map(|i| 2.0 * i as f64 / (n - 1) as f64 - 1.0)
        .collect();
    // Legendre polynomials are near enough orthogonal on even samples.
    let mut left = values.to_vec();
    for basis in [
        x.iter().map(|_| 1.0).collect::<Vec<_>>(),
        x.clone(),
        x.iter().map(|x| 1.5 * x * x - 0.5).collect(),
    ] {
        let k = left.iter().zip(&basis).map(|(a, b)| a * b).sum::<f64>()
            / basis.iter().map(|b| b * b).sum::<f64>();
        for (l, b) in left.iter_mut().zip(&basis) {
            *l -= k * b;
        }
    }
    left
}

/// The wavelengths (in samples) that the bands end at.
const BANDS: [f64; 7] = [4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0];

/// The RMS of `values` in each band of wavelength, longest last, and the wavelength and
/// amplitude of the greatest component (Hann window).
fn spectrum(values: &[f64]) -> ([f64; 7], f64, f64) {
    let values = detrend(values);
    let n = values.len();
    let mut bands = [0.0f64; 7];
    let mut best = (0.0, 0.0);
    for k in 1..n / 2 {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, v) in values.iter().enumerate() {
            let turn = std::f64::consts::TAU * i as f64 / n as f64;
            let window = 1.0 - turn.cos();
            let phase = turn * k as f64;
            re += v * window * phase.cos();
            im += v * window * phase.sin();
        }
        let amplitude = 2.0 * (re * re + im * im).sqrt() / n as f64;
        let wavelength = n as f64 / k as f64;
        let band = BANDS.iter().position(|&b| wavelength <= b).unwrap_or(6);
        // The Hann window spreads the power of a tone by 1.5.
        bands[band] += amplitude * amplitude / 2.0 / 1.5;
        if k >= 3 && amplitude > best.1 {
            best = (wavelength, amplitude);
        }
    }
    (bands.map(f64::sqrt), best.0, best.1)
}

fn rms(values: impl Iterator<Item = f64>) -> f64 {
    let (mut sum, mut n) = (0.0, 0.0);
    for v in values {
        sum += v * v;
        n += 1.0;
    }
    (sum / f64::max(n, 1.0)).sqrt()
}

fn srgb(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

fn save(path: &str, width: u32, height: u32, rgb: &[u8]) {
    let file = std::fs::File::create(path).expect("a file");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(rgb))
        .expect("a picture");
}

#[test]
#[ignore = "throwaway probe of #806"]
fn probe806_heights() {
    let started = std::time::Instant::now();
    let (map, _) = crate::world_map();
    let planet = Planet::from_shared_map(Arc::new(map));
    let world = World::new(&planet, machine::threads());
    let tour = Tour::new(&world);
    let found = forests::forest_edge(&tour).expect("a forest edge");
    let camera = found.camera.resolve(&world);
    let target = found.target.resolve(&world);
    let up = norm(camera);
    let forward = norm(sub(target, camera));
    let right = norm(cross(forward, up));
    let over = cross(right, forward);
    let axis = (0..3)
        .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
        .unwrap();
    let scene = Scene {
        planet: &planet,
        bricks: Bricks::default(),
        look_up: up,
        axis,
    };
    let sea = planet.sea_radius();
    println!("{} ({:.0} s)", found.note, started.elapsed().as_secs_f64());
    println!(
        "camera up {up:?}, column axis {axis}, {:.1} degrees off it",
        up[axis].abs().acos().to_degrees()
    );

    // A ray through the pixel (x, y) of the 2560x1440 picture.
    let half = (35.0f64).to_radians().tan();
    let ray = |x: f64, y: f64| {
        let a = (x / 2560.0 * 2.0 - 1.0) * half * 16.0 / 9.0;
        let b = (1.0 - y / 1440.0 * 2.0) * half;
        norm(add(forward, add(mul(right, a), mul(over, b))))
    };

    let table = MaterialTable::built_in();
    let name = |m: Option<brick_store::Material>| {
        m.and_then(|m| table.get(m))
            .map_or("air", |d| d.name.as_str())
    };

    let points = [
        ("green hill left", 120.0, 910.0),
        ("green hill right", 400.0, 840.0),
        ("tan ridge middle", 967.0, 1127.0),
        ("tan ridge right", 1354.0, 895.0),
        ("tan ridge near", 464.0, 1204.0),
        ("tan right side", 2322.0, 1127.0),
    ];
    let mut caches = HashMap::new();
    for (label, x, y) in points {
        let d = ray(x, y);
        let Some(t) = scene.march(camera, d, &mut caches) else {
            println!("\n## {label}: sky");
            continue;
        };
        let hit = add(camera, mul(d, t));
        let local_up = norm(hit);
        let ahead = norm(sub(forward, mul(local_up, dot(forward, local_up))));
        let aside = cross(ahead, local_up);
        for level in [level_at(t), level_at(t) + 1] {
            let size = f64::from(1u32 << level);
            let metres = size / VOXELS_PER_METRE;
            println!(
                "\n## {label}: pixel ({x}, {y}), {:.2} km, level {level} (Voxel {metres} m), \
                 {:.1} degrees from the column axis",
                t / VOXELS_PER_METRE / 1000.0,
                local_up[axis].abs().acos().to_degrees()
            );
            let diagonal = norm(add(ahead, aside));
            let other = norm(sub(aside, ahead));
            for (way, dir) in [
                ("away", ahead),
                ("across", aside),
                ("diagonal 1", diagonal),
                ("diagonal 2", other),
            ] {
                const N: usize = 512;
                let mut cache = PictureGround::default();
                let mut fine = PictureGround::default();
                let mut heights = Vec::new();
                let mut exact = Vec::new();
                let (mut tops, mut true_slope, mut smooth_slope, mut plane_slope) =
                    (Vec::new(), Vec::new(), Vec::new(), Vec::new());
                let mut materials: HashMap<&str, usize> = HashMap::new();
                let mut unfitted = 0;
                let mut rows = Vec::new();
                for i in 0..N {
                    // Half a drawn Voxel apart.
                    let s = (i as f64 - N as f64 / 2.0) * size / 2.0;
                    let q = add(hit, mul(dir, s));
                    let h = scene.ground(q, size, &mut cache);
                    let h1 = scene.ground(q, 1.0, &mut fine);
                    let before = scene.ground(sub(q, mul(dir, size / 2.0)), size, &mut cache);
                    let after = scene.ground(add(q, mul(dir, size / 2.0)), size, &mut cache);
                    // The top Voxel of the column along the axis at this place.
                    let at = mul(norm(q), sea + h);
                    let mut v = mul(at, 1.0 / size).map(|c| c.floor() as i32);
                    let sign = if up[axis] > 0.0 { 1 } else { -1 };
                    let mut steps = 0;
                    while scene.voxel(level, v).is_some() && steps < 64 {
                        v[axis] += sign;
                        steps += 1;
                    }
                    while scene.voxel(level, v).is_none() && steps < 128 {
                        v[axis] -= sign;
                        steps += 1;
                    }
                    let material = scene.voxel(level, v);
                    *materials.entry(name(material)).or_default() += 1;
                    let centre = v.map(|c| (f64::from(c) + 0.5) * size);
                    let mut face = [0; 3];
                    face[axis] = sign;
                    let smooth = scene.smooth(level, v, face);
                    let plane = scene.plane(level, v).unwrap_or_else(|| {
                        unfitted += 1;
                        smooth
                    });
                    let t_dir = norm(sub(dir, mul(norm(q), dot(dir, norm(q)))));
                    heights.push(h);
                    exact.push(h1);
                    tops.push(length(centre) - sea);
                    true_slope.push((after - before) / size);
                    smooth_slope.push(slope(smooth, norm(q), t_dir));
                    plane_slope.push(slope(plane, norm(q), t_dir));
                    if i % 8 == 0 {
                        rows.push(format!(
                            "{:8.1} {:9.1} {:9.1} {:9.1} {:>12} {:6.3} {:6.3} {:6.3}",
                            s / VOXELS_PER_METRE,
                            h1 / VOXELS_PER_METRE,
                            h / VOXELS_PER_METRE,
                            (length(centre) - sea) / VOXELS_PER_METRE,
                            name(material),
                            true_slope[i],
                            smooth_slope[i],
                            plane_slope[i]
                        ));
                    }
                }
                let mut materials: Vec<_> = materials.into_iter().collect();
                materials.sort_by_key(|&(n, c)| (std::cmp::Reverse(c), n));
                let error = |a: &[f64]| {
                    rms(detrend(a)
                        .iter()
                        .zip(detrend(&true_slope))
                        .map(|(a, b)| a - b))
                };
                let (hb, hw, ha) = spectrum(&heights);
                println!(
                    "\n### {way}: {:.0} m long, materials {materials:?}, {unfitted} unfitted",
                    N as f64 / 2.0 * metres
                );
                println!(
                    "height (less a quadratic): RMS {:.2} m = {:.2} Voxels; biggest wave {:.0} m \
                     = {:.0} Voxels long, {:.2} m = {:.2} Voxels high (crest to trough)",
                    rms(detrend(&heights).into_iter()) / VOXELS_PER_METRE,
                    rms(detrend(&heights).into_iter()) / size,
                    hw * metres / 2.0,
                    hw / 2.0,
                    2.0 * ha / VOXELS_PER_METRE,
                    2.0 * ha / size
                );
                let line = |what: &str, values: &[f64]| {
                    let (bands, wavelength, amplitude) = spectrum(values);
                    println!(
                        "{what:>16}: {}  | biggest {:3.0} Voxels, {:.3} | error RMS {:.3}",
                        bands.map(|b| format!("{b:.3}")).join(" "),
                        wavelength / 2.0,
                        amplitude,
                        error(values)
                    );
                };
                println!(
                    "{:>16}: <2    2-4   4-8   8-16  16-32 32-64 >64   (wavelength, Voxels)",
                    "slope RMS by"
                );
                let _ = hb;
                line("continuous", &true_slope);
                line("smooth_normal", &smooth_slope);
                line("13 columns", &plane_slope);
                let (_, ew, ea) = spectrum(&exact);
                println!(
                    "unfaded ground (size 1): biggest wave {:.0} m, {:.2} m high",
                    ew * metres / 2.0,
                    2.0 * ea / VOXELS_PER_METRE
                );
                let file = format!(
                    "/tmp/bvx806/r4/{}-L{level}-{way}.txt",
                    label.replace(' ', "-")
                );
                std::fs::write(
                    file,
                    format!(
                        "along_m  ground1_m  ground_m     top_m     material  slope smooth  plane\n{}\n",
                        rows.join("\n")
                    ),
                )
                .expect("written");
            }
        }
    }
    println!("\nlines done at {:.0} s", started.elapsed().as_secs_f64());
    pictures(&scene, camera, &ray, up, forward);
    println!("done at {:.0} s", started.elapsed().as_secs_f64());
}

/// The lower left of the view (pixels 0..1800 by 720..1300 of 2560x1440) at half size, lit by
/// each normal without shadows.
fn pictures(scene: &Scene, camera: V3, ray: &(dyn Fn(f64, f64) -> V3 + Sync), up: V3, forward: V3) {
    const W: usize = 900;
    const H: usize = 290;
    let table = MaterialTable::built_in();
    // As `run::sun_at`: 70 degrees from forward.
    let flat = norm(sub(forward, mul(up, dot(forward, up))));
    let side = cross(up, flat);
    let rows: Vec<usize> = (0..H).collect();
    let pixels = machine::par_map(&rows, 1, machine::threads(), |&row| {
        let mut caches = HashMap::new();
        let mut row_cache: HashMap<usize, PictureGround> = HashMap::new();
        (0..W)
            .map(|column| {
                let d = ray(2.0 * column as f64 + 1.0, 720.0 + 2.0 * row as f64 + 1.0);
                let t = scene.march(camera, d, &mut caches)?;
                let level = level_at(t);
                let size = f64::from(1u32 << level);
                let (v, face) = scene.walk(camera, d, t - 6.0 * size, level)?;
                let hit = add(camera, mul(d, t));
                let n_up = norm(hit);
                let material = scene.voxel(level, v)?;
                let colour = table.get(material)?.colour.map(f64::from);
                let smooth = scene.smooth(level, v, face);
                let plane = if class(material) >= 3 {
                    scene.plane(level, v).unwrap_or(smooth)
                } else {
                    smooth
                };
                let dune = if class(material) == 5 { smooth } else { plane };
                let (a, b) = planet_gen::planet::tangents(n_up);
                let cache = row_cache.entry(level).or_default();
                let mut g = |w: V3| scene.ground(add(hit, mul(w, size)), size, cache);
                let da = (g(a) - g(mul(a, -1.0))) / (2.0 * size);
                let db = (g(b) - g(mul(b, -1.0))) / (2.0 * size);
                let truth = norm(sub(n_up, add(mul(a, da), mul(b, db))));
                let _ = dune;
                Some((
                    [truth, smooth, plane, face.map(f64::from)],
                    colour,
                    material,
                ))
            })
            .collect::<Vec<_>>()
    });
    for (sun_name, elevation) in [("sun28", 28.0f64), ("sun14", 14.0)] {
        let (az, el) = (70.0f64.to_radians(), elevation.to_radians());
        let sun = add(
            mul(up, el.sin()),
            mul(add(mul(flat, az.cos()), mul(side, az.sin())), el.cos()),
        );
        for (k, normal) in ["ground", "smooth", "columns", "faces"].iter().enumerate() {
            let mut rgb = Vec::with_capacity(W * H * 3);
            for row in &pixels {
                for pixel in row {
                    let c = match pixel {
                        Some((normals, colour, _)) => {
                            let light = 0.25 + 1.6 * dot(normals[k], sun).max(0.0);
                            colour.map(|c| srgb(c * light))
                        }
                        None => [150, 180, 210],
                    };
                    rgb.extend(c);
                }
            }
            save(
                &format!("/tmp/bvx806/r4/{sun_name}-{normal}.png"),
                W as u32,
                H as u32,
                &rgb,
            );
        }
    }
    let mut rgb = Vec::with_capacity(W * H * 3);
    for row in &pixels {
        for pixel in row {
            rgb.extend(match pixel {
                Some((_, _, m)) => match class(*m) {
                    5 => [230, 200, 90],
                    4 => [150, 100, 60],
                    3 => [60, 160, 60],
                    _ => [128, 128, 128],
                },
                None => [150, 180, 210],
            });
        }
    }
    save("/tmp/bvx806/r4/classes.png", W as u32, H as u32, &rgb);
}

// Fault 2: what does the sun ray of far ground meet in the meadow view at a low sun?

/// A ray's first hit on the drawn Voxels, each place at the level its distance from the camera
/// has: how far, the level, the Voxel, the face and the Material.
type DrawnHit = (f64, usize, [i32; 3], [i32; 3], brick_store::Material);

impl Scene<'_> {
    fn trace_drawn(&self, camera: V3, o: V3, d: V3, from: f64, to: f64) -> Option<DrawnHit> {
        let mut t = from;
        while t < to {
            let start = add(o, mul(d, t));
            let level = level_at(length(sub(start, camera)));
            let size = f64::from(1u32 << level);
            let p = mul(start, 1.0 / size);
            let mut v = p.map(|c| c.floor() as i32);
            let step: [i32; 3] = d.map(|c| if c >= 0.0 { 1 } else { -1 });
            let delta = d.map(|c| 1.0 / c.abs().max(1e-12));
            let mut side: V3 = std::array::from_fn(|a| {
                let f = p[a] - p[a].floor();
                delta[a] * if d[a] >= 0.0 { 1.0 - f } else { f }
            });
            let mut face = [0; 3];
            face[self.axis] = if self.look_up[self.axis] > 0.0 { 1 } else { -1 };
            let mut inside = 0.0;
            loop {
                let here = t + inside * size;
                if here >= to {
                    return None;
                }
                if let Some(m) = self.voxel(level, v) {
                    return Some((here, level, v, face, m));
                }
                let a = (0..3).min_by(|&a, &b| side[a].total_cmp(&side[b])).unwrap();
                inside = side[a];
                v[a] += step[a];
                side[a] += delta[a];
                face = [0; 3];
                face[a] = -step[a];
                let now = add(o, mul(d, t + inside * size));
                if level_at(length(sub(now, camera))) != level {
                    break;
                }
            }
            t += inside * size + 1e-3;
        }
        None
    }

    /// The sun ray from `o`: what blocks it, if anything, as a hit, and what gets through the
    /// foliage before it. Blades nearer than `grass` are passed, as `trace_through` does.
    fn sunward(&self, camera: V3, o: V3, sun: V3, grass: f64) -> (Option<DrawnHit>, f64) {
        let table = MaterialTable::built_in();
        let (mut from, mut seen) = (0.02, 1.0);
        let (mut skipping, mut blades, mut passed) = (true, 0, 0u32);
        while let Some(hit) = self.trace_drawn(camera, o, sun, from, 60_000.0) {
            let (t, level, v, _, m) = hit;
            if skipping {
                skipping = blades < 32 && t < grass && level < 2 && COVER_MATERIALS.contains(&m);
            }
            if skipping {
                blades += 1;
            } else {
                let share = f64::from(table.get(m).map_or(0.0, |d| d.transmission));
                passed += 1 << level;
                if share <= 0.0 || passed > 64 {
                    return (Some(hit), seen);
                }
                seen *= share.powi(1 << level);
                if seen < 0.02 {
                    return (Some(hit), seen);
                }
            }
            // Past the Voxel.
            let size = f64::from(1u32 << level);
            let mut exit = f64::INFINITY;
            for a in 0..3 {
                if sun[a].abs() > 1e-12 {
                    let face = f64::from(v[a] + i32::from(sun[a] > 0.0)) * size;
                    exit = exit.min((face - o[a]) / sun[a]);
                }
            }
            from = exit.max(t) + 0.01;
        }
        (None, seen)
    }
}

/// 0: blades, 1: a tree, 2: the ground, 3: anything else.
fn blocker(level: usize, m: brick_store::Material) -> usize {
    let name = MaterialTable::built_in()
        .get(m)
        .map_or("", |d| d.name.as_str());
    if level < 2 && COVER_MATERIALS.contains(&m) {
        0
    } else if ["leaves", "wood", "log", "needle", "bark", "frond"]
        .iter()
        .any(|part| name.contains(part))
    {
        1
    } else if class(m) >= 3 {
        2
    } else {
        3
    }
}

#[test]
#[ignore = "throwaway probe of #806"]
fn probe806_streaks() {
    let started = std::time::Instant::now();
    let (map, _) = crate::world_map();
    let planet = Planet::from_shared_map(Arc::new(map));
    let world = World::new(&planet, machine::threads());
    for view in ["meadow", "hills"] {
        println!("\n# {view}");
        streaks_of(view, &planet, &world, started);
    }
}

fn streaks_of(view: &str, planet: &Planet, world: &World, started: std::time::Instant) {
    use render::daylight::{PINNED_DATE, SkyFit, latitude_degrees};
    use render::{DaySky, LocalFrame};

    let place = |lat: f64, lon: f64| {
        let (lat, lon) = (lat.to_radians(), lon.to_radians());
        [lat.cos() * lon.cos(), lat.sin(), lat.cos() * lon.sin()]
    };
    let (position, forward, up) = if view == "meadow" {
        // views.toml key 3: 1.8 m over the ground, bearing 90, pitch -6.
        let position = world.eye(place(46.66750684349906, -174.34368160413266), 1.8);
        let up = norm(position);
        let east = norm(cross([0.0, 1.0, 0.0], up));
        let north = cross(up, east);
        let (bearing, pitch) = (90.0f64.to_radians(), (-6.0f64).to_radians());
        let heading = add(mul(north, bearing.cos()), mul(east, bearing.sin()));
        let forward = norm(add(mul(heading, pitch.cos()), mul(up, pitch.sin())));
        (position, forward, up)
    } else {
        // views.toml key 0: the forest hills from 80 m.
        let position = world.eye(place(46.66750684349906, -174.34368160413266), 80.0);
        let target = world.eye(place(45.35265512365107, -173.54844622963827), 10.0);
        (position, norm(sub(target, position)), norm(position))
    };
    let camera = crate::bench::path::level_camera(position, add(position, mul(forward, 1000.0)));
    let fit = SkyFit::at_spawn(latitude_degrees(planet.spawn()));
    let sky = DaySky::on(&fit, 0.772, PINNED_DATE, latitude_degrees(position));
    let sun = LocalFrame::of(&camera).to_world(sky.sun).map(f64::from);
    let right = norm(cross(forward, up));
    let over = cross(right, forward);
    let flat_sun = norm(sub(sun, mul(up, dot(sun, up))));
    println!(
        "sun {:.1} degrees up, {:.0} degrees right of the view",
        dot(sun, up).asin().to_degrees(),
        dot(flat_sun, right)
            .atan2(dot(flat_sun, forward))
            .to_degrees()
    );
    let axis = (0..3)
        .max_by(|&a, &b| up[a].abs().total_cmp(&up[b].abs()))
        .unwrap();
    println!(
        "camera up {up:?}, column axis {axis}, {:.1} degrees off it",
        up[axis].abs().acos().to_degrees()
    );
    let scene = Scene {
        planet,
        bricks: Bricks::default(),
        look_up: up,
        axis,
    };

    const W: usize = 640;
    const H: usize = 360;
    // Pixels of the 1280x720 traced picture per Voxel at 1 Voxel: output rows over the view.
    let per_voxel = 1440.0 / (2.0 * 35.0f64.to_radians().tan());
    let half = 35.0f64.to_radians().tan();
    let table = MaterialTable::built_in();
    let rows: Vec<usize> = (0..H).collect();
    let pixels = machine::par_map(&rows, 1, machine::threads(), |&row| {
        (0..W)
            .map(|column| {
                let a = ((column as f64 + 0.5) / W as f64 * 2.0 - 1.0) * half * 16.0 / 9.0;
                let b = (1.0 - (row as f64 + 0.5) / H as f64 * 2.0) * half;
                let ray = norm(add(forward, add(mul(right, a), mul(over, b))));
                let (t, level, v, face, material) =
                    scene.trace_drawn(position, position, ray, 0.0, 30_000.0)?;
                let size = f64::from(1u32 << level);
                let hit = add(position, mul(ray, t));
                let face_v = face.map(f64::from);
                let part = ((2.0 - per_voxel / t.max(1.0)) / (2.0 - 1.0)).clamp(0.0, 1.0);
                let smooth = scene.smooth(level, v, face);
                let normal = if class(material) >= 3 && part > 0.0 {
                    scene.plane(level, v).unwrap_or(smooth)
                } else {
                    smooth
                };
                // A2: from the face toward the sun.
                let lifted = add(hit, mul(face_v, 0.05 * size));
                let a2_seen = if dot(face_v, sun) > 0.0 {
                    let (h, s) = scene.sunward(position, lifted, sun, 0.0);
                    if h.is_some() { 0.0 } else { s }
                } else {
                    0.0
                };
                // B3: rise along the normal, then to the sun.
                let centre = v.map(|c| (f64::from(c) + 0.5) * size);
                let over_voxel = dot(sub(hit, centre), normal);
                let rise = part * (2.0 * size - over_voxel).max(0.0);
                let grass = part * 9.0 / dot(normal, sun).max(0.1);
                let (b3, b3_seen) = if part > 0.0 {
                    let (rising, s1) = scene.sunward(position, lifted, normal, rise);
                    match rising.filter(|h| h.0 < rise) {
                        Some(h) => (Some(h), 0.0),
                        None => {
                            let from = add(lifted, mul(normal, rise));
                            let (h, s2) = scene.sunward(position, from, sun, grass);
                            let s = if h.is_some() {
                                0.0
                            } else {
                                s1.max(0.0).min(1.0) * s2
                            };
                            (h, s)
                        }
                    }
                } else {
                    let (h, s) = scene.sunward(position, lifted, sun, 0.0);
                    (h, if h.is_some() { 0.0 } else { s })
                };
                let metres = t / VOXELS_PER_METRE;
                let blocked =
                    b3.map(|(bt, bl, _, _, bm)| (blocker(bl, bm), bt / VOXELS_PER_METRE, bm));
                Some((
                    metres, level, material, normal, face_v, a2_seen, b3_seen, blocked,
                ))
            })
            .collect::<Vec<_>>()
    });
    println!("traced at {:.0} s", started.elapsed().as_secs_f64());

    let bands = [20.0, 50.0, 128.0, 256.0, 512.0, 1500.0];
    println!("\nfar ground, by distance: lit by A2, lit by B3, and what B3's ray meets");
    let ground: Vec<_> = pixels
        .iter()
        .flatten()
        .flatten()
        .filter(|p| class(p.2) >= 3)
        .collect();
    let mut from = 0.0;
    for to in bands {
        let here: Vec<_> = ground.iter().filter(|p| p.0 >= from && p.0 < to).collect();
        let n = here.len().max(1) as f64;
        let mut kinds = [0usize; 4];
        let mut lengths: [Vec<f64>; 4] = Default::default();
        let mut a2_only = [0usize; 4];
        let mut a2_lit = 0;
        let mut b3_lit = 0;
        let mut levels = [0usize; 16];
        for p in &here {
            let a2 = p.5 * dot(p.3, sun).max(0.0) > 0.05;
            a2_lit += usize::from(a2);
            b3_lit += usize::from(p.6 * dot(p.3, sun).max(0.0) > 0.05);
            levels[p.1] += 1;
            if let Some((k, length, _)) = p.7 {
                kinds[k] += 1;
                lengths[k].push(length);
                a2_only[k] += usize::from(a2);
            }
        }
        let median = |v: &mut Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        };
        let medians: Vec<String> = lengths
            .iter_mut()
            .map(|v| format!("{:.1}", median(v)))
            .collect();
        println!(
            "{from:5.0}-{to:5.0} m: {:6} pixels, levels {:?}\n    lit A2 {:.1}%, B3 {:.1}% \
             | B3 ray blocked by blades {:.1}%, tree {:.1}%, ground {:.1}%, other {:.1}%\
             \n    median way to the blocker (m): {medians:?}; of those, lit in A2: {:?}",
            here.len(),
            levels
                .iter()
                .enumerate()
                .filter(|(_, c)| **c > 0)
                .collect::<Vec<_>>(),
            100.0 * a2_lit as f64 / n,
            100.0 * b3_lit as f64 / n,
            100.0 * kinds[0] as f64 / n,
            100.0 * kinds[1] as f64 / n,
            100.0 * kinds[2] as f64 / n,
            100.0 * kinds[3] as f64 / n,
            a2_only,
        );
        from = to;
    }

    for (name, mode) in [
        ("lit-a2", 0),
        ("lit-b3", 1),
        ("blockers-b3", 2),
        ("levels", 3),
    ] {
        let mut rgb = Vec::with_capacity(W * H * 3);
        for pixel in pixels.iter().flatten() {
            let c = match pixel {
                None => [150, 180, 210],
                Some((_, level, m, normal, _, a2, b3, blocked)) => {
                    let colour = table.get(*m).map_or([0.5; 3], |d| d.colour.map(f64::from));
                    match mode {
                        0 | 1 => {
                            let seen = if mode == 0 { *a2 } else { *b3 };
                            let light = 0.25 + 1.6 * dot(*normal, sun).max(0.0) * seen;
                            colour.map(|c| srgb(c * light))
                        }
                        2 => match blocked {
                            Some((0, ..)) => [255, 60, 60],
                            Some((1, ..)) => [40, 90, 255],
                            Some((2, ..)) => [255, 220, 0],
                            Some(_) => [255, 0, 255],
                            None => colour.map(|c| srgb(c)),
                        },
                        _ => [
                            [230, 230, 230],
                            [150, 200, 255],
                            [120, 220, 120],
                            [240, 200, 100],
                            [240, 120, 120],
                            [180, 120, 220],
                        ][(*level).min(5)],
                    }
                }
            };
            rgb.extend(c);
        }
        save(
            &format!("/tmp/bvx806/r4/{view}-{name}.png"),
            W as u32,
            H as u32,
            &rgb,
        );
    }
    println!("done at {:.0} s", started.elapsed().as_secs_f64());
}
