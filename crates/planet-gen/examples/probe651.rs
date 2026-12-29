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
    let (az, el) = (70f64.to_radians(), 60f64.to_radians());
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
                return (0u16, 0u8, 0.0);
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
        let mut lit = facing > 0.12;
        while lit && s < 30_000.0 {
            let p: [f64; 3] = std::array::from_fn(|i| surf[i] + sun[i] * s);
            if over(p) < 0.0 {
                lit = false;
            }
            s += (s * 0.04).max(10.0);
        }
        (mat, u8::from(lit) + 1, facing)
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
    for &(m, l, _) in &found {
        let e = seen.entry(m).or_insert((0u32, 0u32));
        e.0 += 1;
        e.1 += u32::from(l == 2);
    }
    println!("Material: (pixels, sunlit): {seen:?}");
    for (x, y) in [(200, 300), (150, 250), (580, 380), (850, 350), (200, 100), (200, 600), (900, 600), (850, 150)] {
        let (m, l, n) = found[(y / 4) * w + x / 4];
        println!("px {x},{y}: material {m}, lit {}, n.sun {n:.2}", l == 2);
    }
    for (name, lit) in [("material", false), ("sun", true)] {
        let data: Vec<u8> = found
            .iter()
            .flat_map(|&(m, l, _)| {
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
