//! PROTOTYPE (#502), not to be merged: CPU pictures of the prototype's Plant kinds
//! (`planet_gen::planet::tree_proto`), grown by hand on flat ground.
//!
//! `cargo run --release -p planet-gen --example tree_shapes -- OUT_DIR [KINDS] [VIEWS]`
//!
//! KINDS is `all` or a comma list of numbers, VIEWS a comma list of `grid`, `near`, `far`,
//! `below`, `overview`, `cost` (default all of them). Writes one PNG per picture and `.txt`
//! files of numbers; `tools/tree_sheets.py` puts them on sheets.

// The renderer is not generation code, so it may use the platform's trigonometry (ADR 0003).
#![allow(clippy::disallowed_methods)]

use std::io::Write;
use std::path::{Path, PathBuf};

use brick_store::Material;
use materials::MaterialTable;
use planet_gen::planet::tree_proto::{
    Age, BARK_IDS, COLOURS_BARK, COLOURS_LEAF, Crowd, FORMS, KINDS, LEAF_IDS, Specimen, bake,
    settings,
};

#[path = "tree_scenes/scenes.rs"]
mod scenes;

type V = [f64; 3];

const M: f64 = 20.0;
const PERSON: u8 = 250;

fn add(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] + b[i])
}
fn sub(a: V, b: V) -> V {
    std::array::from_fn(|i| a[i] - b[i])
}
fn mul(a: V, s: f64) -> V {
    a.map(|c| c * s)
}
fn dot(a: V, b: V) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(a: V) -> V {
    mul(a, 1.0 / dot(a, a).sqrt())
}

fn hash(x: i64, y: i64, z: i64) -> f64 {
    let mut h = (x as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (y as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9)
        ^ (z as u64).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    h = h.wrapping_mul(0x2545_f491_4f6c_dd1d);
    (h >> 40) as f64 / (1u64 << 24) as f64
}

/// Baked bricks of one level over a box, with a figure of a person added.
struct Grid {
    /// The width of a Voxel, in Voxels of level 0.
    size: f64,
    low: [i32; 3],
    dims: [i32; 3],
    index: Vec<u32>,
    bricks: Vec<[u8; 512]>,
    /// Voxels of level 0 from the eye inside which nothing is drawn.
    clip: f64,
    /// Water: its surface's height (Voxels of level 0) and how deep the bed can be seen, in
    /// metres.
    water: Option<(f64, f64)>,
}

impl Grid {
    fn new(trees: &[Specimen], level: u8, person: Option<V>) -> Grid {
        Grid::within(trees, level, person, None)
    }

    /// [`Grid::new`] that also holds the box `also` (Voxels of level 0), for ground to be put in.
    fn within(trees: &[Specimen], level: u8, person: Option<V>, also: Option<(V, V)>) -> Grid {
        let size = f64::from(1u32 << level);
        let (mut lo, mut hi) = ([f64::MAX; 3], [f64::MIN; 3]);
        for t in trees {
            let (a, b) = t.reach();
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
        if let Some(p) = person {
            for k in 0..3 {
                lo[k] = lo[k].min(p[k] - 20.0);
                hi[k] = hi[k].max(p[k] + 40.0);
            }
        }
        if let Some((a, b)) = also {
            for k in 0..3 {
                lo[k] = lo[k].min(a[k]);
                hi[k] = hi[k].max(b[k]);
            }
        }
        let low: [i32; 3] = std::array::from_fn(|k| (lo[k] / (8.0 * size)).floor() as i32);
        let high: [i32; 3] = std::array::from_fn(|k| (hi[k] / (8.0 * size)).floor() as i32);
        let dims: [i32; 3] = std::array::from_fn(|k| high[k] - low[k] + 1);
        let mut grid = Grid {
            size,
            low,
            dims,
            index: vec![u32::MAX; dims.iter().map(|&d| d as usize).product()],
            bricks: Vec::new(),
            clip: 0.0,
            water: None,
        };
        for (b, cells) in bake(trees, level, low, high, machine::threads()) {
            let i = grid.slot(b).expect("in the box");
            grid.index[i] = grid.bricks.len() as u32;
            grid.bricks.push(*cells);
        }
        if let Some(at) = person {
            grid.person(at);
        }
        grid
    }

    fn slot(&self, b: [i32; 3]) -> Option<usize> {
        let r: [i32; 3] = std::array::from_fn(|k| b[k] - self.low[k]);
        if (0..3).any(|k| r[k] < 0 || r[k] >= self.dims[k]) {
            return None;
        }
        Some((r[0] + self.dims[0] * (r[1] + self.dims[1] * r[2])) as usize)
    }

    /// Makes each Voxel `f(its middle, its Material)` (0 is air): ground, cuts and scars.
    fn edit(&mut self, f: impl Fn(V, u8) -> u8 + Sync) {
        let [dx, dy, dz] = self.dims.map(|d| d as usize);
        let made = machine::par_pieces(dx * dy * dz, machine::threads(), |i| {
            let b = [i % dx, i / dx % dy, i / (dx * dy)];
            let old = self.index[i];
            let mut cells = if old == u32::MAX {
                [0; 512]
            } else {
                self.bricks[old as usize]
            };
            for (n, cell) in cells.iter_mut().enumerate() {
                let c = [n % 8, n / 8 % 8, n / 64];
                let p: V = std::array::from_fn(|k| {
                    ((i64::from(self.low[k]) + b[k] as i64) * 8 + c[k] as i64) as f64 + 0.5
                });
                *cell = f(mul(p, self.size), *cell);
            }
            (cells != [0; 512]).then_some(cells)
        });
        self.bricks.clear();
        for (i, cells) in made.into_iter().enumerate() {
            self.index[i] = match cells {
                Some(cells) => {
                    self.bricks.push(cells);
                    self.bricks.len() as u32 - 1
                }
                None => u32::MAX,
            };
        }
    }

    /// A 1.8 m figure with its feet at `at` (Voxels of level 0).
    fn person(&mut self, at: V) {
        // Boxes in metres: two legs, the body, two arms and the head.
        let boxes: [([f64; 3], [f64; 3]); 6] = [
            ([-0.2, -0.1, 0.0], [-0.05, 0.1, 0.85]),
            ([0.05, -0.1, 0.0], [0.2, 0.1, 0.85]),
            ([-0.25, -0.13, 0.85], [0.25, 0.13, 1.5]),
            ([-0.38, -0.07, 0.8], [-0.28, 0.07, 1.45]),
            ([0.28, -0.07, 0.8], [0.38, 0.07, 1.45]),
            ([-0.12, -0.12, 1.55], [0.12, 0.12, 1.8]),
        ];
        let s = self.size;
        for (a, b) in boxes {
            let from: [i64; 3] = std::array::from_fn(|k| ((at[k] + a[k] * M) / s).floor() as i64);
            let to: [i64; 3] = std::array::from_fn(|k| ((at[k] + b[k] * M) / s).floor() as i64);
            for z in from[2]..=to[2] {
                for y in from[1]..=to[1] {
                    for x in from[0]..=to[0] {
                        let v = [x as i32, y as i32, z as i32];
                        let b = v.map(|c| c.div_euclid(8));
                        let Some(i) = self.slot(b) else { continue };
                        if self.index[i] == u32::MAX {
                            self.index[i] = self.bricks.len() as u32;
                            self.bricks.push([0; 512]);
                        }
                        let c = v.map(|c| c.rem_euclid(8) as usize);
                        self.bricks[self.index[i] as usize][c[0] + 8 * c[1] + 64 * c[2]] = PERSON;
                    }
                }
            }
        }
    }

    /// The first Voxel along a ray (all in Voxels of level 0): distance, Material, normal and
    /// the Voxel.
    fn cast(&self, from: V, dir: V, far: f64) -> Option<(f64, u8, V, [i64; 3])> {
        let s = self.size;
        let inv = dir.map(|d| 1.0 / if d.abs() < 1e-9 { 1e-9 } else { d });
        let slab = |lo: V, hi: V| {
            let (mut near, mut out, mut axis) = (f64::MIN, f64::MAX, 0);
            for k in 0..3 {
                let (a, b) = ((lo[k] - from[k]) * inv[k], (hi[k] - from[k]) * inv[k]);
                let (a, b) = if a < b { (a, b) } else { (b, a) };
                if a > near {
                    (near, axis) = (a, k);
                }
                out = out.min(b);
            }
            (near, out, axis)
        };
        let box_lo: V = std::array::from_fn(|k| f64::from(self.low[k]) * 8.0 * s);
        let box_hi: V = std::array::from_fn(|k| f64::from(self.low[k] + self.dims[k]) * 8.0 * s);
        let (near, out, _) = slab(box_lo, box_hi);
        if out < near.max(0.0) {
            return None;
        }
        let eps = 1e-3;
        let mut t = near.max(0.0) + eps;
        let end = out.min(far);
        while t < end {
            let v: [i64; 3] = std::array::from_fn(|k| ((from[k] + dir[k] * t) / s).floor() as i64);
            let b = v.map(|c| c.div_euclid(8) as i32);
            let i = self.slot(b)?;
            let brick = self.index[i];
            let (lo, hi): (V, V) = if brick == u32::MAX {
                let lo: V = std::array::from_fn(|k| f64::from(b[k]) * 8.0 * s);
                (lo, std::array::from_fn(|k| lo[k] + 8.0 * s))
            } else {
                let lo: V = std::array::from_fn(|k| v[k] as f64 * s);
                (lo, std::array::from_fn(|k| lo[k] + s))
            };
            let (enter, leave, axis) = slab(lo, hi);
            if brick != u32::MAX {
                let c = v.map(|c| c.rem_euclid(8) as usize);
                let m = self.bricks[brick as usize][c[0] + 8 * c[1] + 64 * c[2]];
                if m != 0 {
                    let mut n = [0.0; 3];
                    n[axis] = -dir[axis].signum();
                    return Some((enter.max(0.0), m, n, v));
                }
            }
            t = leave.max(t) + eps;
        }
        None
    }
}

#[derive(Clone, Copy)]
enum Camera {
    /// A pinhole: eye, forward, right, up and half the height at one unit ahead.
    Pin(V, V, V, V, f64),
    /// Parallel rays: the middle, forward, right, up and half the height in Voxels.
    Flat(V, V, V, V, f64),
}

impl Camera {
    fn pin(eye: V, forward: V, up: V, half: f64) -> Camera {
        let f = unit(forward);
        let r = unit(cross(f, up));
        Camera::Pin(eye, f, r, cross(r, f), half)
    }

    fn ray(&self, x: f64, y: f64, aspect: f64) -> (V, V) {
        match *self {
            Camera::Pin(eye, f, r, u, half) => (
                eye,
                unit(add(
                    f,
                    add(
                        mul(r, (2.0 * x - 1.0) * half * aspect),
                        mul(u, (1.0 - 2.0 * y) * half),
                    ),
                )),
            ),
            Camera::Flat(mid, f, r, u, half) => (
                add(
                    mid,
                    add(
                        mul(r, (2.0 * x - 1.0) * half * aspect),
                        mul(u, (1.0 - 2.0 * y) * half),
                    ),
                ),
                f,
            ),
        }
    }
}

/// The colour of a Voxel of the Material `m` at `v` (Voxels of width `size`), and whether it is
/// a leaf.
fn colour(table: &MaterialTable, m: u8, v: [i64; 3], size: f64) -> (V, bool) {
    let at = v.map(|c| (c as f64 * size) as i64);
    // Clumps of a shade, and a little per Voxel.
    let shade =
        0.86 + 0.2 * hash(at[0] / 9, at[1] / 9, at[2] / 7) + 0.1 * hash(at[0], at[1], at[2]);
    let wide = |c: [f32; 3]| c.map(f64::from);
    if m == PERSON {
        return ([0.75, 0.09, 0.05], false);
    }
    let extra = match m {
        settings::VINE_LEAF => Some(([0.07, 0.2, 0.035], true)),
        settings::VINE_STEM => Some(([0.09, 0.065, 0.035], false)),
        settings::MOSS => Some(([0.1, 0.2, 0.025], false)),
        settings::KELP => Some(([0.16, 0.13, 0.015], true)),
        settings::SEAGRASS => Some(([0.09, 0.22, 0.05], true)),
        settings::DEAD_WOOD => Some(([0.25, 0.23, 0.2], false)),
        settings::CHAR => Some(([0.016, 0.013, 0.012], false)),
        settings::ROCK => Some(([0.17, 0.16, 0.15], false)),
        settings::SOIL => Some(([0.075, 0.045, 0.025], false)),
        settings::SAND => Some(([0.5, 0.41, 0.24], false)),
        settings::SPLINTER => Some(([0.42, 0.25, 0.11], false)),
        scenes::GRASS => Some(([0.13, 0.17, 0.065], false)),
        _ => None,
    };
    let (base, leaf) = if let Some((c, leaf)) = extra {
        (wide(c), leaf)
    } else if m >= LEAF_IDS && usize::from(m - LEAF_IDS) < KINDS {
        (wide(COLOURS_LEAF[usize::from(m - LEAF_IDS)]), true)
    } else if m >= BARK_IDS && usize::from(m - BARK_IDS) < KINDS {
        let k = usize::from(m - BARK_IDS);
        let mut base = wide(COLOURS_BARK[k]);
        let name = FORMS[k].name;
        // Birch: black dashes on white, and a dark foot.
        if name == "birch" && (hash(at[0] / 5, at[1] / 5, at[2] / 2) < 0.16 || at[2] < 18) {
            base = [0.05, 0.045, 0.04];
        }
        // Pine: grey-brown below, orange above.
        if name == "pine" && at[2] < 180 {
            base = [0.14, 0.11, 0.085];
        }
        // Palm: ring scars.
        if name == "palm" && at[2].rem_euclid(5) == 0 {
            base = mul(base, 0.55);
        }
        (base, false)
    } else {
        let d = table.get(Material(u16::from(m)));
        (
            d.map_or([1.0, 0.0, 1.0], |d| d.colour.map(f64::from)),
            d.is_some_and(|d| d.walk_through),
        )
    };
    (mul(base, shade), leaf)
}

struct Shot<'a> {
    grid: &'a Grid,
    camera: Camera,
    w: usize,
    h: usize,
}

impl Shot<'_> {
    /// A sun with shadows, a flat sky light, a little light through leaves and flat ground.
    fn draw(&self, path: &Path) {
        let table = MaterialTable::built_in();
        let sun = unit([0.42, -0.62, 0.66]);
        let (w, h, grid) = (self.w, self.h, self.grid);
        let shadow = |p: V| grid.cast(p, sun, 400.0 * M).is_some();
        let rows = machine::par_pieces(h, machine::threads(), |row| {
            let mut out = Vec::with_capacity(3 * w);
            for column in 0..w {
                let (from, dir) = self.camera.ray(
                    (column as f64 + 0.5) / w as f64,
                    (row as f64 + 0.5) / h as f64,
                    w as f64 / h as f64,
                );
                let lift = dir[2].max(0.0);
                let sky = [0.62 - 0.3 * lift, 0.73 - 0.27 * lift, 0.86 - 0.14 * lift];
                let ground = (dir[2] < -1e-6).then(|| -from[2] / dir[2]);
                // Measured from `from`, though the ray starts past the clipped leaves.
                let hit = grid
                    .cast(add(from, mul(dir, grid.clip)), dir, 1e7)
                    .map(|(t, m, n, v)| (t + grid.clip, m, n, v))
                    .filter(|h| ground.is_none_or(|g| h.0 < g));
                let c = if let Some((t, m, n, v)) = hit {
                    let (base, leaf) = colour(table, m, v, grid.size);
                    let p = add(from, mul(dir, t - 0.02 * grid.size));
                    let facing = dot(n, sun).max(0.0);
                    let clear = !shadow(p);
                    let mut lit = if clear { facing } else { 0.0 };
                    if leaf && clear && facing == 0.0 {
                        lit = 0.3;
                    }
                    let ambient = 0.42 + 0.22 * n[2] + if leaf { 0.1 } else { 0.0 };
                    let c: V = std::array::from_fn(|a| {
                        base[a]
                            * (ambient * [0.8, 0.9, 1.05][a] + 1.45 * lit * [1.0, 0.95, 0.85][a])
                    });
                    let haze = 1.0 - (-t / (8000.0 * M)).exp();
                    add(mul(c, 1.0 - haze), mul(sky, haze))
                } else if let Some(t) = ground {
                    let p = add(from, mul(dir, t));
                    let q = p.map(|c| (c / 14.0).floor() as i64);
                    let base = mul([0.13, 0.17, 0.065], 0.9 + 0.2 * hash(q[0], q[1], 7));
                    let lit = if shadow([p[0], p[1], 0.5]) {
                        0.0
                    } else {
                        sun[2]
                    };
                    let c: V = std::array::from_fn(|a| {
                        base[a] * (0.55 * [0.8, 0.9, 1.05][a] + 1.4 * lit * [1.0, 0.95, 0.85][a])
                    });
                    let haze = 1.0 - (-t / (8000.0 * M)).exp();
                    add(mul(c, 1.0 - haze), mul(sky, haze))
                } else {
                    sky
                };
                let c = match grid.water {
                    Some((level, seen)) if dir[2] < -1e-6 && from[2] > level => {
                        let t = (level - from[2]) / dir[2];
                        let far = hit.map(|h| h.0).or(ground);
                        match far {
                            Some(far) if far > t => {
                                let deep = (level - (from[2] + dir[2] * far)) / M;
                                let through = (-deep / (0.45 * seen)).exp();
                                let water = [0.008, 0.075, 0.095];
                                let tint = [through * 0.75, through, through];
                                std::array::from_fn(|a| {
                                    let under = water[a] * (1.0 - tint[a]) + c[a] * tint[a];
                                    under * 0.94 + sky[a] * 0.06
                                })
                            }
                            _ => c,
                        }
                    }
                    _ => c,
                };
                for c in c {
                    out.push((c.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0 + 0.5) as u8);
                }
            }
            out
        });
        let file = std::fs::File::create(path).expect("create png");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .and_then(|mut wr| wr.write_image_data(&rows.concat()))
            .expect("write png");
    }
}

const AGES: [(Age, &str); 3] = [
    (Age::Young, "young"),
    (Age::Grown, "grown"),
    (Age::Old, "old"),
];
const CROWDS: [(Crowd, &str); 3] = [
    (Crowd::Open, "open"),
    (Crowd::Edge, "edge"),
    (Crowd::Forest, "forest"),
];

/// The grown height and width to frame a kind by: the greatest of its specimens.
fn framing(specimens: &[Specimen]) -> (f64, f64) {
    specimens.iter().fold((0.0f64, 0.0f64), |(h, w), s| {
        (h.max(s.sizes.height), w.max(s.sizes.width))
    })
}

/// A camera `away` metres from the point `(x, 0)`, `eye` metres up, that fits `height` metres
/// of tree and `width` metres of scene in a picture of the shape `aspect`.
fn facing(x: f64, away: f64, eye: f64, height: f64, width: f64, aspect: f64) -> Camera {
    // The angles to the foot (a little below the ground) and to the top.
    let low = (-(eye + 0.8) / away).atan();
    let high = ((height * 1.04 - eye) / away).atan();
    let pitch = 0.5 * (low + high);
    let half = (0.5 * (high - low)).tan().max(0.5 * width / away / aspect) * 1.04;
    Camera::pin(
        [x * M, -away * M, eye * M],
        [0.0, pitch.cos(), pitch.sin()],
        [0.0, 0.0, 1.0],
        half,
    )
}

/// How fine a level a picture whose pixel spans `pixel` metres needs.
fn level_for(pixel: f64) -> u8 {
    if pixel < 0.09 {
        0
    } else if pixel < 0.19 {
        1
    } else {
        2
    }
}

fn grid_cells(kind: usize, out: &Path) {
    let all: Vec<Vec<Specimen>> = AGES
        .iter()
        .map(|&(age, _)| {
            CROWDS
                .iter()
                .map(|&(crowd, _)| Specimen::grow(kind, age, crowd, 11, [0.0; 3]))
                .collect()
        })
        .collect();
    let flat: Vec<&Specimen> = all.iter().flatten().collect();
    let height = flat.iter().map(|s| s.sizes.height).fold(0.0, f64::max);
    let width = flat.iter().map(|s| s.sizes.width).fold(0.0, f64::max);
    // Wide kinds get wide cells.
    let h = 760;
    let w = (h as f64 * (1.25 * width / height).clamp(0.72, 1.45)) as usize;
    let aspect = w as f64 / h as f64;
    let away = 1.7 * height.max(width / aspect * 0.8);
    let camera = facing(0.0, away, 5.0, height, width, aspect);
    let Camera::Pin(.., half) = camera else {
        return;
    };
    let level = level_for(2.0 * half * away / h as f64);
    let mut numbers = String::new();
    for (specimens, &(_, age)) in all.into_iter().zip(&AGES) {
        for (specimen, &(_, crowd)) in specimens.into_iter().zip(&CROWDS) {
            let s = specimen.sizes;
            numbers += &format!(
                "{age} {crowd} {:.1} {:.1} {:.2} {:.1}\n",
                s.height, s.width, s.trunk, s.crown_from
            );
            // Clear of the trunk first: a narrow kind is narrower than that.
            let stand = (0.3 * s.width).min(0.5 * width).max(s.trunk * 0.7 + 1.0);
            let person = [
                stand * M,
                -(s.trunk * 0.5 + 1.2).max(0.3 * s.width) * M,
                0.0,
            ];
            let grid = Grid::new(std::slice::from_ref(&specimen), level, Some(person));
            Shot {
                grid: &grid,
                camera,
                w,
                h,
            }
            .draw(&out.join(format!("k{kind:02}-{age}-{crowd}.png")));
        }
    }
    std::fs::write(out.join(format!("k{kind:02}-sizes.txt")), numbers).expect("write");
}

/// A stand of the kind: a block of forest on the left, its edge at x = 0 open to the right, and
/// lone trees out in the field. Returns the trees and the forest's spacing in metres.
fn stand(kind: usize, columns: i32, rows: i32, lone: &[(f64, f64, Age)]) -> (Vec<Specimen>, f64) {
    let f = &FORMS[kind];
    let space = f.width.1 * 0.92;
    let mut trees = Vec::new();
    let mut n = 0u64;
    for j in 0..rows {
        for i in 0..columns {
            n += 1;
            let jitter = |k| (hash(i64::from(i), i64::from(j), k) - 0.5) * 0.5 * space;
            let x = -f64::from(i) * space - f64::from(j % 2) * 0.5 * space + jitter(1);
            let y = (f64::from(j) - 0.3) * space * 0.87 + jitter(2);
            let crowd = if i == 0 { Crowd::Edge } else { Crowd::Forest };
            // Mostly grown, a few young and very old.
            let roll = hash(i64::from(i), i64::from(j), 3);
            let age = if roll < 0.1 {
                Age::Old
            } else if roll > 0.92 {
                Age::Young
            } else {
                Age::Grown
            };
            trees.push(Specimen::grow_sized(
                kind,
                age,
                crowd,
                100 + n,
                [(x * M).round(), (y * M).round(), 0.0],
                0.82 + 0.32 * hash(i64::from(i), i64::from(j), 4),
            ));
        }
    }
    for (k, &(x, y, age)) in lone.iter().enumerate() {
        trees.push(Specimen::grow(
            kind,
            age,
            Crowd::Open,
            500 + k as u64,
            [(x * M).round(), (y * M).round(), 0.0],
        ));
    }
    (trees, space)
}

fn near(kind: usize, out: &Path) {
    let f = &FORMS[kind];
    let open = f.width.0;
    let lone = [
        (open * 0.95 + 3.0, 0.0, Age::Grown),
        (open * 0.45 + 1.0, -open * 0.7 - 2.0, Age::Young),
    ];
    let giant = f.height.1 > 40.0;
    let (columns, rows) = if giant { (3, 3) } else { (6, 4) };
    let (trees, _) = stand(kind, columns, rows, &lone);
    let (height, _) = framing(&trees);
    let (w, h) = (1800, 1000);
    let aspect = w as f64 / h as f64;
    let away = 50.0;
    // At least a 52-degree view across, more for a tall kind.
    let camera = facing(0.0, away, 8.0, height, 50.0, aspect);
    let Camera::Pin(.., half) = camera else {
        return;
    };
    let grid = Grid::new(
        &trees,
        level_for(2.0 * half * away / h as f64).max(1),
        Some([(open * 0.72 + 1.0) * M, -4.0 * M, 0.0]),
    );
    Shot {
        grid: &grid,
        camera,
        w,
        h,
    }
    .draw(&out.join(format!("k{kind:02}-near.png")));
}

fn far(kind: usize, out: &Path) {
    let f = &FORMS[kind];
    let open = f.width.0;
    let lone = [
        (open * 1.6 + 6.0, 0.0, Age::Grown),
        (open * 3.2 + 14.0, 12.0, Age::Old),
        (open * 2.4 + 9.0, -16.0, Age::Young),
        (open * 4.6 + 24.0, -8.0, Age::Grown),
    ];
    let columns = (100.0 / (f.width.1 * 0.92)).ceil() as i32;
    let rows = (50.0 / (f.width.1 * 0.92 * 0.87)).ceil() as i32;
    let (trees, _) = stand(kind, columns.clamp(4, 24), rows.clamp(3, 12), &lone);
    // The pixels of a 1080p screen: about 0.65 milliradians, drawn twice as fine and scaled down.
    let pixel = 0.000_325;
    let (tall, _) = framing(&trees);
    // Taller for a giant, so that its top is in the picture.
    let (aim, h) = if tall > 45.0 {
        (tall * 0.42, ((tall + 30.0) / 500.0 / pixel) as usize)
    } else {
        (10.0, 560)
    };
    let w = 2000;
    let half = pixel * h as f64 * 0.5;
    let away = 500.0;
    let eye = 45.0;
    let look = [0.0, 1.0, (aim - eye) / away];
    let camera = Camera::pin([-5.0 * M, -away * M, eye * M], look, [0.0, 0.0, 1.0], half);
    let grid = Grid::new(&trees, 2, None);
    Shot {
        grid: &grid,
        camera,
        w,
        h,
    }
    .draw(&out.join(format!("k{kind:02}-far.png")));
}

fn below(kind: usize, out: &Path) {
    let tree = Specimen::grow(kind, Age::Grown, Crowd::Open, 11, [0.0; 3]);
    let s = tree.sizes;
    let off = (s.trunk * 1.5 + 0.8).max(s.width * 0.2);
    let eye = [off * M, -off * 0.4 * M, 1.7 * M];
    let up_to = [
        0.1 * off,
        0.0,
        s.crown_from + 0.6 * (s.height - s.crown_from),
    ];
    let dir = sub(mul(up_to, M), eye);
    let camera = Camera::pin(eye, dir, [0.0, 1.0, 0.0], 0.95);
    let mut grid = Grid::new(std::slice::from_ref(&tree), 0, None);
    // Where the leaves come down to a person's head, look through the nearest ones.
    if s.crown_from < 3.5 {
        grid.clip = 3.5 * M;
    }
    Shot {
        grid: &grid,
        camera,
        w: 900,
        h: 900,
    }
    .draw(&out.join(format!("k{kind:02}-below.png")));
}

/// Every kind grown in the open, side by side at one scale, seen with parallel rays.
fn overview(out: &Path) {
    // By height, shortest first.
    let mut order: Vec<usize> = (0..KINDS).collect();
    order.sort_by(|&a, &b| FORMS[a].height.0.total_cmp(&FORMS[b].height.0));
    let mut rows = Vec::new();
    for kinds in order.chunks(11) {
        let mut x = 0.0;
        let mut trees = Vec::new();
        let mut middles = Vec::new();
        for &kind in kinds {
            let probe = Specimen::grow(kind, Age::Grown, Crowd::Open, 11, [0.0; 3]);
            let w = probe.sizes.width.max(4.0);
            x += w * 0.5 + 1.0;
            trees.push(Specimen::grow(
                kind,
                Age::Grown,
                Crowd::Open,
                11,
                [(x * M).round(), 0.0, 0.0],
            ));
            middles.push((kind, x));
            x += w * 0.5 + 1.5;
        }
        rows.push((trees, middles, x));
    }
    // One scale for both rows: the wider row fills the picture.
    let widest = rows.iter().map(|r| r.2).fold(0.0, f64::max);
    for (row, (trees, middles, _)) in rows.into_iter().enumerate() {
        let x = widest;
        let (tall, _) = framing(&trees);
        let (low, high) = (-0.15, tall + 2.0);
        let px = (x / 2600.0).max(0.04);
        let (w, h) = ((x / px) as usize, ((high - low) / px) as usize);
        let camera = Camera::Flat(
            [0.5 * x * M, -200.0 * M, 0.5 * (low + high) * M],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            0.5 * (high - low) * M,
        );
        let person = [(middles[0].1 - 4.0).max(0.6) * M, -2.0 * M, 0.0];
        let grid = Grid::new(&trees, 1, Some(person));
        Shot {
            grid: &grid,
            camera,
            w,
            h,
        }
        .draw(&out.join(format!("overview{row}.png")));
        let mut numbers = String::new();
        for (kind, at) in middles {
            numbers += &format!("{:.4} {}\n", at / x, FORMS[kind].name);
        }
        std::fs::write(out.join(format!("overview{row}.txt")), numbers).expect("write");
    }
}

/// Voxels and non-empty bricks of one Plant at level 0.
fn count(tree: &Specimen) -> (usize, usize) {
    count_down(tree, 0.0)
}

/// [`count`], also taking `down` Voxels under its box: for roots and curtains that go deeper.
fn count_down(tree: &Specimen, down: f64) -> (usize, usize) {
    let (mut a, b) = tree.reach();
    a[2] -= down;
    let low: [i32; 3] = std::array::from_fn(|k| (a[k] / 8.0).floor() as i32);
    let high: [i32; 3] = std::array::from_fn(|k| (b[k] / 8.0).floor() as i32);
    let bricks = bake(std::slice::from_ref(tree), 0, low, high, machine::threads());
    let voxels = bricks
        .iter()
        .map(|(_, c)| c.iter().filter(|&&m| m != 0).count())
        .sum();
    (voxels, bricks.len())
}

fn cost(kinds: &[usize], out: &Path) {
    let mut file = std::fs::File::create(out.join("cost.txt")).expect("cost");
    let seeds = 3;
    for (k, name) in ["broadleaf", "conifer", "jungle", "savanna"]
        .iter()
        .enumerate()
    {
        let (mut v, mut b, mut h) = (0, 0, 0.0);
        let n = 12;
        for seed in 0..n {
            let tree = Specimen::today(k, 1000 + seed, [0.0; 3]);
            let c = count(&tree);
            (v, b, h) = (v + c.0, b + c.1, h + tree.sizes.height);
        }
        let n = n as usize;
        writeln!(
            file,
            "today {name} - {} {} {:.1}",
            v / n,
            b / n,
            h / n as f64
        )
        .expect("write");
    }
    for &kind in kinds {
        for (crowd, label) in [(Crowd::Open, "open"), (Crowd::Forest, "forest")] {
            let (mut v, mut b, mut h) = (0, 0, 0.0);
            for seed in 0..seeds {
                let tree = Specimen::grow(kind, Age::Grown, crowd, 11 + seed, [0.0; 3]);
                let c = count(&tree);
                (v, b, h) = (v + c.0, b + c.1, h + tree.sizes.height);
            }
            let n = seeds as usize;
            writeln!(
                file,
                "new {} {label} {} {} {:.1}",
                FORMS[kind].name.replace(' ', "_"),
                v / n,
                b / n,
                h / n as f64
            )
            .expect("write");
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let out = PathBuf::from(args.first().map_or("out", String::as_str));
    std::fs::create_dir_all(&out).expect("out dir");
    let kinds: Vec<usize> = match args.get(1).map(String::as_str) {
        None | Some("all") => (0..KINDS).collect(),
        Some(list) => list.split(',').map(|k| k.parse().expect("kind")).collect(),
    };
    let views = args
        .get(2)
        .map_or("grid,near,far,below,overview,cost", String::as_str);
    let has = |v: &str| views.split(',').any(|w| w == v);
    for &kind in &kinds {
        let start = std::time::Instant::now();
        if has("grid") {
            grid_cells(kind, &out);
        }
        if has("near") {
            near(kind, &out);
        }
        if has("far") {
            far(kind, &out);
        }
        if has("below") {
            below(kind, &out);
        }
        eprintln!("{} {:.0?}", FORMS[kind].name, start.elapsed());
    }
    if has("scenes") {
        scenes::all(&out, args.get(3).map(String::as_str));
    }
    if has("overview") {
        overview(&out);
    }
    if has("cost") {
        cost(&kinds, &out);
    }
}
