//! Trial #562 part 2b, not for main: the World map lookup of the Ground in whole numbers, on the
//! GPU with a CPU twin that uses the same formulas.
//!
//! `cargo run --release -p render --example ground_gpu_trial_2b [-- --adapter N] [--exact]`
//!
//! `--exact` only counts GPU against CPU twin differences: a small set, World map size 1024,
//! buffers under 1 GB, no timing, exit code 1 on any difference.
//!
//! Trial code only: it changes nothing in the game or the generator.

#![allow(clippy::disallowed_methods)]

#[allow(dead_code)]
#[path = "ground_gpu_trial.rs"]
mod part1;

use bytemuck::{Pod, Zeroable};
use planet_gen::planet::Planet;
use planet_gen::trial;
use planet_gen::world_map::{self, WorldMap, cache};
use wgpu::util::DeviceExt;

const WGSL: &str = include_str!("ground_gpu_trial_2b.wgsl");
const PART1_WGSL: &str = include_str!("ground_gpu_trial_tile.wgsl");

const SEED: u64 = 0xB4A7_A9AC;
const TILE: i64 = 64;
const POINTS: usize = (TILE * TILE) as usize;
/// Words the `stages` entry point writes for each point.
const WORDS: usize = 12;
const STAGE_NAMES: [(&str, usize, usize); 1] = [("lookup, no warp", 0, 2)];

// ---------------------------------------------------------------------------------------------
// Tile points.

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Point {
    at: [i32; 3],
    /// 9 bits each of the x, y, z offset from `at` in 1/256 lattice point plus 256, then the
    /// tile level in 4 bits.
    packed: u32,
}

impl Point {
    /// The direction in 1/256 lattice point.
    fn fine(&self) -> [i32; 3] {
        std::array::from_fn(|a| (self.at[a] << 8) + ((self.packed >> (9 * a)) & 511) as i32 - 256)
    }
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    v.map(|c| c / len)
}

/// The unit directions of a tile's points: #561's cube-sphere tile, as in part 1.
fn tile_directions(key: part1::TileKey, sea: f64) -> Vec<[f64; 3]> {
    let size = f64::from(1_u32 << key.level);
    let major = usize::from(key.face / 2);
    let sign = if key.face.is_multiple_of(2) {
        1.0
    } else {
        -1.0
    };
    let mut out = Vec::with_capacity(POINTS);
    for j in 0..TILE {
        for i in 0..TILE {
            let place = [
                i64::from(key.at[0]) * TILE + i,
                i64::from(key.at[1]) * TILE + j,
            ];
            let mut through = [0.0; 3];
            through[major] = sign;
            through[(major + 1) % 3] = (place[0] as f64 * size / sea).tan();
            through[(major + 2) % 3] = (place[1] as f64 * size / sea).tan();
            out.push(normalize(through));
        }
    }
    out
}

fn tile_points(key: part1::TileKey, sea: f64) -> Vec<Point> {
    let sea_lattice = sea / 2.0;
    tile_directions(key, sea)
        .into_iter()
        .map(|up| {
            let at = up.map(|c| (c * sea_lattice).round() as i32);
            let mut packed = u32::from(key.level) << 27;
            for a in 0..3 {
                let fine = (up[a] * sea_lattice * 256.0).round() as i32;
                packed |= ((fine - (at[a] << 8) + 256) as u32) << (9 * a);
            }
            Point { at, packed }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Places.

/// Spawn, a coast, the highest ground, a Glacier and a river, as unit directions.
fn places(planet: &Planet, threads: usize) -> Vec<(&'static str, [f64; 3])> {
    let map = planet.map();
    let n = map.size();
    let spawn = normalize(planet.spawn());
    let rows: Vec<(usize, u32)> = (0..6).flat_map(|f| (0..n).map(move |j| (f, j))).collect();
    // Per row: the highest texel, the coast texel nearest Spawn, the widest river on land.
    let found = machine::par_map(&rows, 8, threads, |&(face, j)| {
        let mut high = (f64::MIN, [0.0; 3]);
        let mut coast = (f64::MAX, [0.0; 3]);
        let mut river = (0_u8, [0.0; 3]);
        for i in 0..n {
            let e = trial::texel_fields(map, face, i as i32, j as i32)[0];
            if e > high.0 {
                high = (e, map.texel_direction(face, i, j));
            }
            if (0.0..100.0).contains(&e)
                && i + 1 < n
                && trial::texel_fields(map, face, i as i32 + 1, j as i32)[0] < 0.0
            {
                let d = map.texel_direction(face, i, j);
                let away: f64 = (0..3).map(|a| (d[a] - spawn[a]).powi(2)).sum();
                if away < coast.0 {
                    coast = (away, d);
                }
            }
            let drainage = map.texel(face, i, j).drainage;
            if e > 2_000.0 && drainage > river.0 {
                river = (drainage, map.texel_direction(face, i, j));
            }
        }
        (high, coast, river)
    });
    let high = found
        .iter()
        .map(|f| f.0)
        .fold((f64::MIN, spawn), |a, b| if b.0 > a.0 { b } else { a });
    let coast = found
        .iter()
        .map(|f| f.1)
        .fold((f64::MAX, spawn), |a, b| if b.0 < a.0 { b } else { a });
    let river = found
        .iter()
        .map(|f| f.2)
        .fold((0, spawn), |a, b| if b.0 > a.0 { b } else { a });
    let ice: Vec<(usize, u32, u32, i16)> = map.glaciers().texels().collect();
    let glacier = ice
        .get(ice.len() / 2)
        .map_or(spawn, |&(f, i, j, _)| map.texel_direction(f, i, j));
    if ice.is_empty() {
        println!("No Glacier on this map: that place is Spawn again.");
    }
    vec![
        ("Spawn", spawn),
        ("coast", coast.1),
        ("highest ground", high.1),
        ("Glacier", glacier),
        ("river", river.1),
    ]
}

/// `count` tiles of level 0 (full detail) around the places, nearest first, in turn.
fn tiles_around(places: &[(&str, [f64; 3])], sea: f64, count: usize) -> Vec<part1::TileKey> {
    let mut offsets: Vec<(i32, i32)> = (-8..=8)
        .flat_map(|j| (-8..=8).map(move |i| (i, j)))
        .collect();
    offsets.sort_by_key(|&(i, j)| (i.abs().max(j.abs()), j, i));
    offsets
        .into_iter()
        .flat_map(|(di, dj)| {
            places.iter().map(move |&(_, dir)| {
                let mut key = part1::tile_key_for_direction(dir, 0, sea);
                key.at = [key.at[0] + di, key.at[1] + dj];
                key
            })
        })
        .take(count)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The CPU twin: the same whole-number formulas as the shader.

/// floor((d * t + 0x8000) / 65536).
fn scale_q16(d: i32, t: u32) -> i32 {
    ((i64::from(d) * i64::from(t) + 0x8000) >> 16) as i32
}

fn blend(a: i32, b: i32, t: u32) -> i32 {
    a + scale_q16(b - a, t)
}

fn unwarp_q30(q: u32) -> u32 {
    let n = (1_u64 << 30) + 3 * u64::from(q);
    ((n << 30).isqrt() - (1 << 30)) as u32
}

/// The World map as the GPU gets it: 6 faces of `(size + 2)^2` packed texels.
struct Texels {
    log2: u32,
    words: Vec<i32>,
}

/// A texel's elevation in 1/16 Voxel (24 bits) and its roughness (8 bits).
fn pack_texel([elevation, rough, _]: [f64; 3]) -> i32 {
    let elevation = (elevation * 16.0).round() as i32;
    assert!(
        (-(1 << 23)..1 << 23).contains(&elevation),
        "elevation does not fit"
    );
    (elevation << 8) | (rough * 255.0).round() as i32
}

impl Texels {
    fn new(map: &WorldMap, threads: usize) -> Texels {
        let n = map.size();
        let side = n as usize + 2;
        let mut words = vec![0; 6 * side * side];
        machine::par_fill(&mut words, side, threads, |index| {
            let (face, rest) = (index / (side * side), index % (side * side));
            let (i, j) = ((rest % side) as i32 - 1, (rest / side) as i32 - 1);
            pack_texel(trial::texel_fields(map, face, i, j))
        });
        Texels {
            log2: n.trailing_zeros(),
            words,
        }
    }

    fn along(&self, num: i32, depth: u32) -> i32 {
        let ratio = ((u64::from(num.unsigned_abs()) << 30) / u64::from(depth)) as u32;
        let u = unwarp_q30(ratio) as i32;
        let signed = if num < 0 { -u } else { u };
        ((signed as u32).wrapping_add(1 << 30) >> (15 - self.log2)) as i32
    }

    /// (elevation in 1/256 Voxel, roughness in 1/(255 * 256)) at the direction `w`.
    fn lookup(&self, w: [i32; 3]) -> [i32; 2] {
        let a = w.map(i32::abs);
        let axis = if a[0] >= a[1] && a[0] >= a[2] {
            0
        } else if a[1] >= a[2] {
            1
        } else {
            2
        };
        let face = 2 * axis + usize::from(w[axis] < 0);
        let [_, u, v] = trial::FACE_AXES[face];
        let dot = |axis: [i8; 3]| (0..3).map(|k| w[k] * i32::from(axis[k])).sum::<i32>();
        let depth = a[axis] as u32;
        let x = self.along(dot(u), depth) - 0x8000;
        let y = self.along(dot(v), depth) - 0x8000;
        let (tx, ty) = ((x & 0xffff) as u32, (y & 0xffff) as u32);
        let side = (1_usize << self.log2) + 2;
        let index = face * side * side + ((y >> 16) + 1) as usize * side + ((x >> 16) + 1) as usize;
        let w00 = self.words[index];
        let w10 = self.words[index + 1];
        let w01 = self.words[index + side];
        let w11 = self.words[index + side + 1];
        let pair = |f: fn(i32) -> i32| {
            blend(blend(f(w00), f(w10), tx), blend(f(w01), f(w11), tx), ty)
        };
        [pair(|w| (w >> 8) << 4), pair(|w| (w & 255) << 8)]
    }
}

/// Every stage's words of one point, as the `stages` entry point writes them.
fn twin_stages(texels: &Texels, p: &Point) -> [i32; WORDS] {
    let mut out = [0; WORDS];
    let fine = p.fine();
    [out[0], out[1]] = texels.lookup(fine);
    out
}

// ---------------------------------------------------------------------------------------------
// Against today's generator.

fn mean_p99_worst(mut values: Vec<f64>) -> (f64, f64, f64) {
    values.sort_by(f64::total_cmp);
    let mean = values.iter().sum::<f64>() / values.len() as f64;
    let p99 = values[(values.len() - 1) * 99 / 100];
    (mean, p99, values[values.len() - 1])
}

/// Millimetres of a height in Voxels (5 cm).
const MM: f64 = 50.0;

// ---------------------------------------------------------------------------------------------
// GPU.

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    head: [u32; 4],
}

struct Trial {
    gpu: part1::Gpu,
    salts: wgpu::Buffer,
    params: wgpu::Buffer,
    map: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    stages: wgpu::ComputePipeline,
}

fn shader() -> String {
    // The detail functions of part 1, word for word.
    let from = PART1_WGSL
        .find("const CELLS")
        .expect("part 1's constants");
    let to = PART1_WGSL.find("@compute").expect("part 1's entry point");
    WGSL.replace("// STAGES", &PART1_WGSL[from..to])
}

fn storage(device: &wgpu::Device, label: &str, contents: &[u8]) -> wgpu::Buffer {
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some(label),
        contents,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
    })
}

fn empty(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size,
        usage,
        mapped_at_creation: false,
    })
}

impl Trial {
    fn new(adapter: usize, texels: &Texels) -> Trial {
        let gpu = part1::make_gpu(adapter, false);
        println!(
            "Using adapter: {} ({:?}, {:?}, driver {} / {})",
            gpu.info.name,
            gpu.info.device_type,
            gpu.info.backend,
            gpu.info.driver,
            gpu.info.driver_info
        );
        let detail = part1::detail_salts(SEED);
        let salts = part1::Salts {
            rows: std::array::from_fn(|k| [detail[k] as u32, (detail[k] >> 32) as u32, 0, 0]),
        };
        let params = Params {
            head: [texels.log2, 0, 0, 0],
        };
        let device = &gpu.device;
        let uniform = |contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: wgpu::BufferUsages::UNIFORM,
            })
        };
        let salts = uniform(bytemuck::bytes_of(&salts));
        let params = uniform(bytemuck::bytes_of(&params));
        let map = storage(device, "map", bytemuck::cast_slice(&texels.words));
        let entries = [
            part1::uniform_entry(0),
            part1::uniform_entry(1),
            part1::storage_entry(2, true),
            part1::storage_entry(3, true),
            part1::storage_entry(4, false),
        ];
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("2b"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("2b"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("2b"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };
        let stages = pipeline("stages");
        Trial {
            salts,
            params,
            map,
            layout,
            stages,
            gpu,
        }
    }

    /// Runs `pipeline` over `points` and returns `words` words for each.
    fn run(&self, pipeline: &wgpu::ComputePipeline, points: &[Point], words: usize) -> Vec<i32> {
        let device = &self.gpu.device;
        let bytes = (points.len() * words * 4) as u64;
        let input = storage(device, "points", bytemuck::cast_slice(points));
        let output = empty(
            device,
            bytes,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        );
        let staging = empty(
            device,
            bytes,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let bind = self.bind(&input, &output);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups((points.len() as u32).div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, bytes);
        self.gpu.queue.submit(Some(encoder.finish()));
        bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &staging, bytes))
    }

    fn bind(&self, points: &wgpu::Buffer, out: &wgpu::Buffer) -> wgpu::BindGroup {
        let buffers = [&self.salts, &self.params, points, &self.map, out];
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        self.gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("2b"),
                layout: &self.layout,
                entries: &entries,
            })
    }
}

fn fnv(words: &[i32]) -> u64 {
    words.iter().fold(0xcbf2_9ce4_8422_2325, |h, &w| {
        (h ^ u64::from(w as u32)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

// ---------------------------------------------------------------------------------------------
// Main.

fn main() {
    let mut adapter = 0_usize;
    let mut exact = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--adapter" => {
                adapter = args
                    .next()
                    .expect("--adapter N")
                    .parse()
                    .expect("a whole adapter index");
            }
            "--exact" => exact = true,
            other => panic!("`{other}` is not an option"),
        }
    }
    if std::path::Path::new(r"C:\Users\hshekhar\bvx-agent\QUIET").exists() {
        eprintln!("QUIET is present: the PC is not ours for heavy work");
        return;
    }
    let threads = machine::threads();
    println!("CPU threads: {threads}");
    // A map of another size has its own folder: the cache file name does not carry the size.
    let (size, dir) = if exact {
        (1024, cache::default_dir().map(|d| d.join("trial-1024")))
    } else {
        (world_map::WORLD_MAP_SIZE, cache::default_dir())
    };
    let loaded = cache::load_or_build(
        dir.as_deref(),
        SEED,
        size,
        world_map::WORLD_RADIUS,
        threads,
    );
    println!(
        "World map {size}: {:?} in {:.2} s",
        loaded.outcome,
        loaded.took.as_secs_f64()
    );
    let planet = Planet::from_shared_map(std::sync::Arc::new(loaded.map));
    let map = planet.map();
    let sea = planet.sea_radius();
    let texels = Texels::new(map, threads);
    println!("Map buffer: {} MiB", texels.words.len() * 4 >> 20);
    let trial_gpu = Trial::new(adapter, &texels);

    let places = places(&planet, threads);
    let keys = tiles_around(&places, sea, if exact { 40 } else { 591 });
    let points: Vec<Point> = machine::par_map(&keys, 1, threads, |&key| tile_points(key, sea))
        .into_iter()
        .flatten()
        .collect();

    // ------------------------------------------------------------ GPU against the CPU twin
    let gpu_words = trial_gpu.run(&trial_gpu.stages, &points, WORDS);
    let twin: Vec<i32> = machine::par_map(&points, POINTS, threads, |p| twin_stages(&texels, p))
        .into_iter()
        .flatten()
        .collect();
    println!(
        "\n## GPU against CPU twin ({} tiles, {} points)",
        keys.len(),
        points.len()
    );
    println!("| stage | points that differ |");
    println!("|---|--:|");
    let mut differences = 0;
    for (name, from, to) in STAGE_NAMES {
        let differ = gpu_words
            .chunks_exact(WORDS)
            .zip(twin.chunks_exact(WORDS))
            .filter(|(g, t)| g[from..to] != t[from..to])
            .count();
        differences += differ;
        println!("| {name} | {differ} |");
    }
    println!("Output hash of the GPU words: {:016x}", fnv(&gpu_words));
    println!("Adapter: {}", trial_gpu.gpu.info.name);
    if exact {
        if differences != 0 {
            std::process::exit(1);
        }
        return;
    }

    // ------------------------------------------------------------ twin against today
    let directions: Vec<[f64; 3]> =
        machine::par_map(&keys, 1, threads, |&key| tile_directions(key, sea))
            .into_iter()
            .flatten()
            .collect();
    let lookup_mm = machine::par_map(&(0..points.len()).collect::<Vec<_>>(), POINTS, threads, |&i| {
        let today = trial::fields_unwarped_today(map, directions[i]);
        (f64::from(twin[i * WORDS]) / 256.0 - today[0]).abs() * MM
    });
    let (mean, p99, worst) = mean_p99_worst(lookup_mm);
    println!("\n## Twin against today (elevation, mm)");
    println!("| stage | mean | p99 | worst |");
    println!("|---|--:|--:|--:|");
    println!("| lookup, no warp | {mean:.2} | {p99:.2} | {worst:.2} |");
}
