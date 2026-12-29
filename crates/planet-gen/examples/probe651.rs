//! Temporary, not committed: pictures of what the generator says is under each pixel of a
//! look-dev shot: the Material, and whether the noon sun reaches it.
use brick_store::VoxelCoord;
use planet_gen::planet::Planet;
use planet_gen::world_map::{WORLD_MAP_SIZE, WORLD_RADIUS, cache};

const VPM: f64 = 20.0;

fn norm(a: [f64; 3]) -> [f64; 3] {
    let l = len(a);
    a.map(|c| c / l)
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn len(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = &args[0];
    let dir = cache::default_dir();
    let m = cache::load_or_build(
        dir.as_deref(),
        0xB4A7_A9AC,
        WORLD_MAP_SIZE,
        WORLD_RADIUS,
        machine::threads(),
    )
    .map;
    let planet = Planet::new(m);
    let sea = planet.sea_radius();
    let pos = |lat: f64, lon: f64, h: f64| {
        let (a, o) = (lat.to_radians(), lon.to_radians());
        let r = sea + h * VPM;
        [r * a.cos() * o.cos(), r * a.sin(), r * a.cos() * o.sin()]
    };
    let nums: Vec<f64> = args[1..7].iter().map(|s| s.parse().unwrap()).collect();
    let eye = pos(nums[0], nums[1], nums[2]);
    let target = pos(nums[3], nums[4], nums[5]);
    let f = norm(std::array::from_fn(|i| target[i] - eye[i]));
    let right = norm(cross(f, norm(eye)));
    let up = cross(right, f);
    let tan = (35f64).to_radians().tan();
    let zen = norm(eye);
    let tilt = dot(f, zen);
    let flat = norm(std::array::from_fn(|i| f[i] - zen[i] * tilt));
    let side = cross(zen, flat);
    let elevation: f64 = args.get(7).map_or(60.0, |s| s.parse().unwrap());
    let (az, el) = (70f64.to_radians(), elevation.to_radians());
    let sun: [f64; 3] = std::array::from_fn(|i| {
        zen[i] * el.sin() + (flat[i] * az.cos() + side[i] * az.sin()) * el.cos()
    });
    // How high over the sea a point is above the ground's height field (negative: in it).
    let over = |p: [f64; 3]| len(p) - sea - planet.ground_height(norm(p));
    let (w, h) = (320usize, 180usize);
    let pixels: Vec<usize> = (0..w * h).collect();
    let found = machine::par_map(&pixels, 64, machine::threads(), |&i| {
        let (x, y) = ((i % w) as f64 * 4.0, (i / w) as f64 * 4.0);
        let nx = (x + 2.0 - 640.0) / 360.0 * tan;
        let ny = (360.0 - y - 2.0) / 360.0 * tan;
        let d = norm(std::array::from_fn(|i| f[i] + right[i] * nx + up[i] * ny));
        let at = |t: f64| -> [f64; 3] { std::array::from_fn(|i| eye[i] + d[i] * t) };
        let mut t = 20.0;
        let mut prev = t;
        loop {
            let gap = over(at(t));
            if gap <= 0.0 {
                break;
            }
            if t > 100_000.0 || len(at(t)) - sea > 40_000.0 {
                return (0u16, 0u8, 0.0, [0.0f64; 3], [[0.0f64; 3]; 2]);
            }
            prev = t;
            t += (gap * 0.4).max(4.0).max(t * 0.001);
        }
        let (mut lo, mut hi) = (prev, t);
        for _ in 0..8 {
            let mid = 0.5 * (lo + hi);
            if over(at(mid)) <= 0.0 {
                hi = mid
            } else {
                lo = mid
            }
        }
        let surf = at(hi);
        let voxel = |p: [f64; 3]| {
            planet
                .voxel(VoxelCoord(p.map(|c| c.floor() as i32)))
                .map(|m| m.0)
        };
        let mat = voxel(at(hi + 6.0))
            .or_else(|| voxel(at(hi + 40.0)))
            .unwrap_or(999);
        let n = norm(surf);
        let a = norm(cross(n, f));
        let b = cross(n, a);
        let ground = |u: [f64; 3], k: f64| -> [f64; 3] {
            let q = norm(std::array::from_fn(|i| surf[i] + u[i] * k));
            let h = planet.ground_height(q);
            q.map(|c| c * (h + sea))
        };
        let (pa, ma) = (ground(a, 40.0), ground(a, -40.0));
        let (pb, mb) = (ground(b, 40.0), ground(b, -40.0));
        let mut nn = norm(cross(
            std::array::from_fn(|i| pa[i] - ma[i]),
            std::array::from_fn(|i| pb[i] - mb[i]),
        ));
        if dot(nn, n) < 0.0 {
            nn = nn.map(|c| -c);
        }
        let facing = dot(nn, sun);
        let mut s = 40.0;
        let mut lit = facing > 0.0;
        while lit && s < 30_000.0 {
            let p: [f64; 3] = std::array::from_fn(|i| surf[i] + sun[i] * s);
            if over(p) < 0.0 {
                lit = false;
            }
            s += (s * 0.04).max(10.0);
        }
        // Slope in degrees, the surface's height over the sea in metres, and the distance.
        let slope = dot(nn, n).clamp(-1.0, 1.0).acos().to_degrees();
        let about = [slope, (len(surf) - sea) / VPM, hi / VPM];
        (mat, u8::from(lit) + 1, facing, about, [surf, nn])
    });
    let colour = |m: u16| -> [u8; 3] {
        match m {
            0 => [100, 150, 220],
            27 => [0, 60, 160],
            7 => [210, 140, 60],
            8 => [235, 230, 190],
            9 => [90, 90, 110],
            10 => [200, 110, 120],
            4 => [160, 80, 50],
            5 => [150, 150, 140],
            214 => [0, 200, 255],
            _ => [
                60 + (m * 37 % 180) as u8,
                60 + (m * 91 % 180) as u8,
                60 + (m * 53 % 180) as u8,
            ],
        }
    };
    let mut seen = std::collections::BTreeMap::new();
    for &(m, l, _, _, _) in &found {
        let e = seen.entry(m).or_insert((0u32, 0u32));
        e.0 += 1;
        e.1 += u32::from(l == 2);
    }
    println!("Material: (pixels, sunlit): {seen:?}");
    // The pixels asked for, as `x,y` of the 1280x720 picture.
    for pixel in args.iter().skip(8) {
        let (x, y) = pixel.split_once(',').unwrap();
        let (x, y): (usize, usize) = (x.parse().unwrap(), y.parse().unwrap());
        let (m, l, n, [slope, height, far], [surf, normal]) = found[(y / 4) * w + x / 4];
        println!(
            "px {x},{y}: material {m}, lit {}, n.sun {n:.2}, slope {slope:.0}, height {height:.1} m, {far:.0} m away",
            l == 2
        );
        if m != 0 {
            // The highest Voxel under the point, going down, in each level's own brick.
            let up = norm(surf);
            let levels: Vec<u16> = (0..=5usize)
                .map(|level| {
                    let mut made = std::collections::BTreeMap::new();
                    (-96..=64)
                        .rev()
                        .find_map(|k| {
                            let c = VoxelCoord(std::array::from_fn(|i| {
                                ((surf[i] + up[i] * f64::from(k)).floor() as i32) >> level
                            }));
                            let at = c.brick();
                            made.entry(at.0)
                                .or_insert_with(|| match level {
                                    0 => planet.brick(at),
                                    n => planet.coarse_brick(n, at),
                                })
                                .get(c.local())
                                .map(|m| m.0)
                        })
                        .unwrap_or(999)
                })
                .collect();
            println!("  levels 0..5: {levels:?}");
            rays(
                &planet,
                surf,
                normal,
                sun,
                flat,
                zen,
                &format!("{out}-rays-{x},{y}.txt"),
            );
        }
    }
    for (name, lit) in [("material", false), ("sun", true)] {
        let data: Vec<u8> = found
            .iter()
            .flat_map(|&(m, l, _, _, _)| {
                if !lit || m == 0 {
                    colour(m)
                } else if l == 2 {
                    [240, 220, 160]
                } else {
                    [50, 70, 130]
                }
            })
            .collect();
        let file = std::fs::File::create(format!("{out}-{name}.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&data).unwrap();
    }
}

/// 400 cosine-weighted rays off a surface over the height field (3.3 km): what each meets.
/// `s MU DPHI`: sky, by the sine of the elevation and the azimuth from the sun.
/// `h MATERIAL N.SUN LIT HEIGHT METRES`: ground, lit by the sun or not.
fn rays(
    planet: &Planet,
    surf: [f64; 3],
    normal: [f64; 3],
    sun: [f64; 3],
    flat: [f64; 3],
    zen: [f64; 3],
    file: &str,
) {
    let sea = planet.sea_radius();
    let over = |p: [f64; 3]| len(p) - sea - planet.ground_height(norm(p));
    let up = norm(surf);
    let t = norm(cross(
        if up[1].abs() < 0.99 {
            [0.0, 1.0, 0.0]
        } else {
            [1.0, 0.0, 0.0]
        },
        normal,
    ));
    let bt = cross(normal, t);
    let rays: Vec<usize> = (0..400).collect();
    let lines = machine::par_map(&rays, 4, machine::threads(), |&i| {
        let r = (((i / 20) as f64 + 0.5) / 20.0).sqrt();
        let ph = std::f64::consts::TAU * ((i % 20) as f64 + 0.5) / 20.0;
        let (x, y, z) = (r * ph.cos(), r * ph.sin(), (1.0 - r * r).max(0.0).sqrt());
        let d: [f64; 3] = std::array::from_fn(|a| t[a] * x + bt[a] * y + normal[a] * z);
        let start: [f64; 3] = std::array::from_fn(|a| surf[a] + normal[a] * 20.0);
        let at = |k: f64| -> [f64; 3] { std::array::from_fn(|a| start[a] + d[a] * k) };
        let mut k = 10.0;
        loop {
            let gap = over(at(k));
            if gap <= 0.0 {
                break;
            }
            if k > 66_000.0 || len(at(k)) - sea > 40_000.0 {
                let mu = dot(d, zen);
                let h = norm(std::array::from_fn(|a| d[a] - zen[a] * mu));
                let side = cross(zen, flat);
                let sun_az = 70f64.to_radians();
                let dphi = dot(h, flat).clamp(-1.0, 1.0).acos();
                let az = dot(h, side).atan2(dot(h, flat));
                let _ = (dphi, side);
                let rel = (az - sun_az).rem_euclid(std::f64::consts::TAU);
                let rel = rel.min(std::f64::consts::TAU - rel);
                return format!("s {mu:.4} {rel:.4}");
            }
            k += (gap * 0.4).max(4.0).max(k * 0.002);
        }
        let hit = at(k);
        let mat = [6.0, 40.0]
            .iter()
            .find_map(|&deeper| planet.voxel(VoxelCoord(at(k + deeper).map(|c| c.floor() as i32))))
            .map_or(999, |m| m.0);
        let n = norm(hit);
        let a = norm(cross(n, d));
        let b = cross(n, a);
        let ground = |u: [f64; 3], s: f64| -> [f64; 3] {
            let q = norm(std::array::from_fn(|i| hit[i] + u[i] * s));
            let h = planet.ground_height(q);
            q.map(|c| c * (h + sea))
        };
        let (pa, ma) = (ground(a, 40.0), ground(a, -40.0));
        let (pb, mb) = (ground(b, 40.0), ground(b, -40.0));
        let mut nn = norm(cross(
            std::array::from_fn(|i| pa[i] - ma[i]),
            std::array::from_fn(|i| pb[i] - mb[i]),
        ));
        if dot(nn, n) < 0.0 {
            nn = nn.map(|c| -c);
        }
        let facing = dot(nn, sun);
        let mut s = 40.0;
        let mut lit = facing > 0.0;
        while lit && s < 30_000.0 {
            let p: [f64; 3] = std::array::from_fn(|i| hit[i] + sun[i] * s);
            if over(p) < 0.0 {
                lit = false;
            }
            s += (s * 0.04).max(10.0);
        }
        format!(
            "h {mat} {facing:.3} {} {:.1} {:.0} {:.3}",
            u8::from(lit),
            (len(hit) - sea) / VPM,
            k / VPM,
            dot(nn, n)
        )
    });
    std::fs::write(file, lines.join("\n") + "\n").unwrap();
}
