//! Trial #562 part 3, not for main: Plant shapes into the 512 Voxels of a brick, on the GPU in
//! whole numbers, with a CPU twin that uses the same formulas.
//!
//! `cargo run --release -p render --example ground_gpu_trial_3 -- [--adapter N]
//!   [--backend vulkan|dx12] [--fallback] [--exact]`
//!
//! Only shapes (limbs, snapped logs, ellipsoid blobs and cones) are trialled: bark patterns,
//! hollows, leaf holes, pale leaf undersides, snow and the fins and snags are left out. Placement
//! and growth of the trees still run on the CPU, as today.

#![allow(clippy::disallowed_methods)]

use std::collections::{BTreeSet, HashMap};
use std::time::Instant;

use brick_store::BrickCoord;
use bytemuck::{Pod, Zeroable};
use planet_gen::planet::Planet;
use planet_gen::trial::{self, TrialPrimKind};
use planet_gen::world_map::{self, NO_LAKE, SEA_LEVEL, WorldMap, cache};
use wgpu::util::DeviceExt;

const WGSL: &str = include_str!("ground_gpu_trial_3.wgsl");
const SEED: u64 = 0xB4A7_A9AC;
const VOXELS: usize = 512;

// ---------------------------------------------------------------------------------------------
// GPU data: the same layouts as the shader.

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct TreeGpu {
    anchor: [i32; 4],
    fx: [i32; 4],
    fy: [i32; 4],
    fz: [i32; 4],
    range: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct PrimGpu {
    head: [u32; 4],
    a: [i32; 4],
    b: [i32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct BrickGpu {
    origin: [i32; 4],
    range: [u32; 4],
}

struct GpuData {
    trees: Vec<TreeGpu>,
    prims: Vec<PrimGpu>,
    bricks: Vec<BrickGpu>,
    brick_trees: Vec<u32>,
    /// For each brick: level and the today-only information.
    meta: Vec<BrickMeta>,
}

struct BrickMeta {
    level: usize,
    today: Vec<u32>,
    today_raster_ns: u64,
    kinds: [u32; 6],
    skipped: u32,
    prim_count: u32,
}

/// Whole numbers in Q3: 1/8 Voxel.
fn q3(x: f64) -> i32 {
    let v = (x * 8.0).round();
    assert!(
        v.is_finite() && v.abs() <= 16000.0,
        "Q3 value out of range: {x}"
    );
    v as i32
}

fn q3_world(x: f64) -> i32 {
    let v = (x * 8.0).round();
    assert!(
        v.is_finite() && v.abs() <= 1.0e8,
        "Q3 world value out of range: {x}"
    );
    v as i32
}

fn q16(x: f64) -> i32 {
    let v = (x * 65536.0).round();
    assert!(
        v.is_finite() && v.abs() <= 65536.0,
        "Q16 value out of range: {x}"
    );
    v as i32
}

/// Quantizes one tree of the hook into GPU records (prims separate; packed by the caller).
fn quantize_tree(tree: &trial::TrialTree, level: usize) -> (TreeGpu, Vec<PrimGpu>, u32) {
    let size = f64::from(1u32 << level);
    let reach = ((tree.bound + 1.5 * size) * 8.0).round();
    assert!((0.0..16000.0).contains(&reach), "reach {reach}");
    let anchor = [
        q3_world(tree.anchor[0]),
        q3_world(tree.anchor[1]),
        q3_world(tree.anchor[2]),
        reach as i32,
    ];
    let row = |r: [f64; 3]| [q16(r[0]), q16(r[1]), q16(r[2]), 0];
    let mut prims = Vec::new();
    for prim in &tree.prims {
        let material = u32::from(prim.material) + 1;
        let record = match prim.kind {
            TrialPrimKind::Capsule {
                a,
                ab,
                ra,
                rb,
                min_r,
                ..
            } => PrimGpu {
                head: [1, material, q3(min_r).max(0) as u32, 0],
                a: [q3(a[0]), q3(a[1]), q3(a[2]), q3(ra).max(0)],
                b: [q3(ab[0]), q3(ab[1]), q3(ab[2]), q3(rb).max(0)],
            },
            TrialPrimKind::Blob { c, r, .. } => PrimGpu {
                head: [2, material, 0, 0],
                a: [q3(c[0]), q3(c[1]), q3(c[2]), 0],
                b: [q3(r[0]).max(1), q3(r[1]).max(1), q3(r[2]).max(1), 0],
            },
            TrialPrimKind::Cone {
                base,
                height,
                radius,
                ..
            } => PrimGpu {
                head: [3, material, 0, 0],
                a: [q3(base[0]), q3(base[1]), q3(base[2]), 0],
                b: [q3(height).max(1), q3(radius).max(1), 0, 0],
            },
            TrialPrimKind::Other => continue,
        };
        prims.push(record);
    }
    let tree_gpu = TreeGpu {
        anchor,
        fx: row(tree.frame[0]),
        fy: row(tree.frame[1]),
        fz: row(tree.frame[2]),
        range: [0, prims.len() as u32, 0, 0],
    };
    let count = prims.len() as u32;
    (tree_gpu, prims, count)
}

fn tree_key(tree: &TreeGpu, prims: &[PrimGpu]) -> Vec<u8> {
    let mut key = Vec::with_capacity(80 + prims.len() * 48);
    key.extend_from_slice(bytemuck::bytes_of(tree));
    for prim in prims {
        key.extend_from_slice(bytemuck::bytes_of(prim));
    }
    key
}

fn brick_origin(level: usize, coord: BrickCoord) -> [i32; 4] {
    let size = 1i32 << level;
    let origin = coord.0.map(|c| c * 8 * size * 8 + (size - 1) * 4);
    [origin[0], origin[1], origin[2], size * 8]
}

// ---------------------------------------------------------------------------------------------
// The CPU twin of the shader.

fn abs_u(x: i32) -> u32 {
    x.unsigned_abs()
}

fn sq(x: i32) -> u32 {
    let a = abs_u(x);
    a * a
}

fn capsule_hit(p: [i32; 3], prim: &PrimGpu) -> bool {
    let a = [prim.a[0], prim.a[1], prim.a[2]];
    let ab = [prim.b[0], prim.b[1], prim.b[2]];
    let (ra, rb) = (prim.a[3], prim.b[3]);
    let min_r = prim.head[2] as i32;
    let d = [p[0] - a[0], p[1] - a[1], p[2] - a[2]];
    let dot: i64 = i64::from(d[0]) * i64::from(ab[0])
        + i64::from(d[1]) * i64::from(ab[1])
        + i64::from(d[2]) * i64::from(ab[2]);
    let len2_64 = u64::from(sq(ab[0])) + u64::from(sq(ab[1])) + u64::from(sq(ab[2]));
    assert!(
        len2_64 <= u64::from(u32::MAX) && dot >= i64::from(i32::MIN) && dot <= i64::from(i32::MAX)
    );
    let len2 = len2_64 as u32;
    if len2 == 0 || dot <= 0 {
        let r = ra.max(min_r) as u64;
        let dd = u64::from(sq(d[0])) + u64::from(sq(d[1])) + u64::from(sq(d[2]));
        assert!(dd <= u64::from(u32::MAX));
        return dd <= r * r;
    }
    if dot >= i64::from(len2) {
        let e = [d[0] - ab[0], d[1] - ab[1], d[2] - ab[2]];
        let r = rb.max(min_r) as u64;
        let dd = u64::from(sq(e[0])) + u64::from(sq(e[1])) + u64::from(sq(e[2]));
        assert!(dd <= u64::from(u32::MAX));
        return dd <= r * r;
    }
    let dot_u = dot as u128;
    let len2_u = u128::from(len2);
    let ra_len = u128::from(ra.max(0) as u32) * len2_u;
    let r_interp = if rb >= ra {
        ra_len + u128::from((rb - ra) as u32) * dot_u
    } else {
        ra_len - u128::from((ra - rb) as u32) * dot_u
    };
    let r_min = u128::from(min_r.max(0) as u32) * len2_u;
    let r_v = r_interp.max(r_min);
    let d2_64 = u64::from(sq(d[0])) + u64::from(sq(d[1])) + u64::from(sq(d[2]));
    assert!(d2_64 <= u64::from(u32::MAX));
    let d2 = d2_64 as u128;
    let off = d2 * len2_u - dot_u * dot_u;
    let lhs = off * len2_u;
    let rhs = r_v * r_v;
    lhs <= rhs
}

fn blob_hit(p: [i32; 3], prim: &PrimGpu) -> bool {
    let c = [prim.a[0], prim.a[1], prim.a[2]];
    let r = [
        prim.b[0].max(1) as u32,
        prim.b[1].max(1) as u32,
        prim.b[2].max(1) as u32,
    ];
    let d = [p[0] - c[0], p[1] - c[1], p[2] - c[2]];
    let dx = u128::from(abs_u(d[0]));
    let dy = u128::from(abs_u(d[1]));
    let dz = u128::from(abs_u(d[2]));
    let (rx, ry, rz) = (u128::from(r[0]), u128::from(r[1]), u128::from(r[2]));
    let tx = dx * ry * rz;
    let ty = dy * rz * rx;
    let tz = dz * rx * ry;
    let sum = tx * tx + ty * ty + tz * tz;
    // The shader does each product as 64-bit and then squares to 128 bits. Guard the same steps.
    assert!(tx < (1u128 << 64) && ty < (1u128 << 64) && tz < (1u128 << 64));
    assert!(r[0] * r[1] < u32::MAX && r[1] * r[2] < u32::MAX && r[2] * r[0] < u32::MAX);
    let rxyz = rx * ry * rz;
    assert!(rxyz < (1u128 << 64));
    sum <= rxyz * rxyz
}

fn cone_hit(p: [i32; 3], prim: &PrimGpu) -> bool {
    let base = [prim.a[0], prim.a[1], prim.a[2]];
    let h = prim.b[0];
    let r = prim.b[1];
    let d = [p[0] - base[0], p[1] - base[1], p[2] - base[2]];
    if d[2] < 0 || d[2] > h {
        return false;
    }
    let hz = h - d[2];
    let q2 = u64::from(sq(d[0])) + u64::from(sq(d[1]));
    assert!(q2 <= u64::from(u32::MAX));
    let h2 = u64::from(h as u32) * u64::from(h as u32);
    let lhs = q2 * h2;
    let r2 = u64::from(r as u32) * u64::from(r as u32);
    let rhs = r2 * u64::from(hz as u32) * u64::from(hz as u32);
    lhs <= rhs
}

/// One term of the frame change: d * f / 2^16, truncated toward zero in whole numbers.
fn frame_term(d: i32, f: i32) -> i32 {
    let p = u64::from(abs_u(d)) * u64::from(abs_u(f));
    assert!(p <= u64::from(u32::MAX));
    let mag = ((p as u32) >> 16) as i32;
    if (d < 0) != (f < 0) { -mag } else { mag }
}

fn twin_brick(
    brick: &BrickGpu,
    tree_ids: &[u32],
    trees: &[TreeGpu],
    prims: &[PrimGpu],
) -> Vec<u32> {
    let size = brick.origin[3];
    let mut out = vec![0u32; VOXELS];
    for (voxel, out_slot) in out.iter_mut().enumerate() {
        let x = (voxel & 7) as i32;
        let y = ((voxel >> 3) & 7) as i32;
        let z = (voxel >> 6) as i32;
        let p = [
            brick.origin[0] + x * size,
            brick.origin[1] + y * size,
            brick.origin[2] + z * size,
        ];
        'trees: for &ti in tree_ids {
            let tree = &trees[ti as usize];
            let d = [
                p[0] - tree.anchor[0],
                p[1] - tree.anchor[1],
                p[2] - tree.anchor[2],
            ];
            let reach = tree.anchor[3];
            assert!((0..16000).contains(&reach));
            if d.iter().any(|v| v.abs() > reach) {
                continue;
            }
            let local = [
                frame_term(d[0], tree.fx[0])
                    + frame_term(d[1], tree.fx[1])
                    + frame_term(d[2], tree.fx[2]),
                frame_term(d[0], tree.fy[0])
                    + frame_term(d[1], tree.fy[1])
                    + frame_term(d[2], tree.fy[2]),
                frame_term(d[0], tree.fz[0])
                    + frame_term(d[1], tree.fz[1])
                    + frame_term(d[2], tree.fz[2]),
            ];
            let start = tree.range[0] as usize;
            let end = start + tree.range[1] as usize;
            for prim in &prims[start..end] {
                let hit = match prim.head[0] {
                    1 => capsule_hit(local, prim),
                    2 => blob_hit(local, prim),
                    3 => cone_hit(local, prim),
                    _ => false,
                };
                if hit {
                    *out_slot = prim.head[1];
                    break 'trees;
                }
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Building the brick set and the GPU data.

fn ground_of(planet: &Planet, face: usize, i: u32, j: u32) -> [f64; 3] {
    let direction = planet.map().texel_direction(face, i, j);
    let length = direction.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = direction.map(|d| d / length);
    let radius = planet.sea_radius() + planet.ground_height(up);
    up.map(|u| u * radius)
}

fn middle_of(map: &WorldMap, name: &str) -> Option<(usize, u32, u32)> {
    let id = planet_gen::biomes::table().find(name)?;
    let size = map.size();
    let mut found = Vec::new();
    for face in 0..6 {
        for j in 0..size {
            for i in 0..size {
                let t = map.texel(face, i, j);
                if t.biome == id
                    && t.elevation >= SEA_LEVEL
                    && t.drainage < 100
                    && t.lake == NO_LAKE
                {
                    found.push((face, i, j));
                }
            }
        }
    }
    found.get(found.len() / 2).copied()
}

fn test_bricks(planet: &Planet, exact: bool) -> Vec<(usize, BrickCoord)> {
    let mut places: Vec<(&str, [f64; 3])> = vec![("spawn", planet.spawn())];
    for name in ["Temperate forest", "Jungle", "Meadow"] {
        if let Some((face, i, j)) = middle_of(planet.map(), name) {
            places.push((name, ground_of(planet, face, i, j)));
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let levels: &[usize] = if exact {
        &[0, 2, 5, 8]
    } else {
        &[0, 1, 2, 3, 4, 5, 6, 7, 8]
    };
    for (place, (_, at)) in places.into_iter().enumerate() {
        if exact && place > 2 {
            continue;
        }
        let r = (at[0] * at[0] + at[1] * at[1] + at[2] * at[2]).sqrt();
        let up = at.map(|c| c / r);
        // Two tangents at the ground point, to sample the sides of the crowns.
        let mut e1 = [
            up[1] * 0.0 - up[2] * 1.0,
            up[2] * 0.0 - up[0] * 0.0,
            up[0] * 1.0 - up[1] * 0.0,
        ];
        let l1 = (e1[0] * e1[0] + e1[1] * e1[1] + e1[2] * e1[2]).sqrt();
        if l1 < 0.1 {
            e1 = [1.0, 0.0, 0.0];
        } else {
            e1 = e1.map(|c| c / l1);
        }
        let e2 = [
            up[1] * e1[2] - up[2] * e1[1],
            up[2] * e1[0] - up[0] * e1[2],
            up[0] * e1[1] - up[1] * e1[0],
        ];
        // The Plants whose anchors are within 30 m of the place.
        let half = 600.0;
        let low = at.map(|c| c - half);
        let high = at.map(|c| c + half);
        let sites = planet.plant_sites(low, high);
        if sites.is_empty() {
            continue;
        }
        let take = if exact { 2 } else { 8 }.min(sites.len());
        for k in 0..take {
            let site = &sites[k * sites.len() / take];
            let h = site.height.max(20.0);
            let w = site.width.max(10.0);
            let mut points = Vec::new();
            for frac in [0.0, 0.25, 0.5, 0.8, 0.95] {
                points.push(std::array::from_fn(|a| {
                    site.anchor[a] + site.up[a] * h * frac
                }));
            }
            for s in [-0.45, 0.45] {
                points.push(std::array::from_fn(|a| {
                    site.anchor[a] + site.up[a] * h * 0.5 + e1[a] * w * s
                }));
                points.push(std::array::from_fn(|a| {
                    site.anchor[a] + site.up[a] * h * 0.65 + e2[a] * w * s
                }));
            }
            for &level in levels {
                let width = 8.0 * f64::from(1u32 << level);
                for point in &points {
                    let c = point.map(|v| (v / width).floor() as i32);
                    if seen.insert((level, c)) {
                        out.push((level, BrickCoord(c)));
                    }
                }
            }
        }
    }
    out
}

fn build_data(planet: &Planet, coords: &[(usize, BrickCoord)]) -> GpuData {
    let mut trees: Vec<TreeGpu> = Vec::new();
    let mut prims: Vec<PrimGpu> = Vec::new();
    let mut bricks = Vec::new();
    let mut brick_trees = Vec::new();
    let mut meta = Vec::new();
    let mut seen: HashMap<Vec<u8>, u32> = HashMap::new();
    for &(level, coord) in coords {
        let hook = planet.trial_tree_brick(level, coord);
        if hook.prims.is_empty() && hook.claim.iter().all(|&v| v == 0) {
            continue;
        }
        let start = brick_trees.len() as u32;
        let mut tree_count = 0u32;
        for tree in &hook.trees {
            let (mut tree_gpu, prims_gpu, _) = quantize_tree(tree, level);
            if prims_gpu.is_empty() {
                continue;
            }
            let key = tree_key(&tree_gpu, &prims_gpu);
            let index = if let Some(&index) = seen.get(&key) {
                index
            } else {
                let prim_start = prims.len() as u32;
                prims.extend_from_slice(&prims_gpu);
                tree_gpu.range[0] = prim_start;
                tree_gpu.range[1] = prims_gpu.len() as u32;
                let index = trees.len() as u32;
                trees.push(tree_gpu);
                seen.insert(key, index);
                index
            };
            brick_trees.push(index);
            tree_count += 1;
        }
        // Keep bricks with shapes only: one with no shape has nothing for the shader.
        if tree_count == 0 {
            brick_trees.truncate(start as usize);
            continue;
        }
        bricks.push(BrickGpu {
            origin: brick_origin(level, coord),
            range: [start, tree_count, 0, 0],
        });
        meta.push(BrickMeta {
            level,
            today: hook.claim,
            today_raster_ns: hook.today_raster_ns,
            kinds: hook.kinds,
            skipped: hook.skipped,
            prim_count: 0,
        });
    }
    // Store prims per brick (for the reports).
    for (brick, meta) in bricks.iter().zip(meta.iter_mut()) {
        let mut count = 0u32;
        for &ti in &brick_trees[brick.range[0] as usize..(brick.range[0] + brick.range[1]) as usize]
        {
            count += trees[ti as usize].range[1];
        }
        meta.prim_count = count;
    }
    GpuData {
        trees,
        prims,
        bricks,
        brick_trees,
        meta,
    }
}

// ---------------------------------------------------------------------------------------------
// GPU.

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
    info: wgpu::AdapterInfo,
    period_ns: f32,
}

fn make_gpu(adapter_index: usize, backend: &str, force_fallback: bool, exact: bool) -> Gpu {
    let backends = match backend {
        "vulkan" => wgpu::Backends::VULKAN,
        "dx12" => wgpu::Backends::DX12,
        other => panic!("unknown backend {other}"),
    };
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    let instance = wgpu::Instance::new(desc);
    let adapters = pollster::block_on(instance.enumerate_adapters(backends));
    println!("Adapters found ({backend}): {}", adapters.len());
    for (i, adapter) in adapters.iter().enumerate() {
        let info = adapter.get_info();
        println!(
            "- adapter {i}: {} ({:?}, {:?}, driver {} / {})",
            info.name, info.device_type, info.backend, info.driver, info.driver_info
        );
    }
    let adapter = if force_fallback {
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: true,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .expect("a fallback adapter")
    } else {
        adapters
            .into_iter()
            .nth(adapter_index)
            .expect("an adapter at --adapter")
    };
    let info = adapter.get_info();
    let mut features = wgpu::Features::empty();
    if !exact && adapter.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        features |= wgpu::Features::TIMESTAMP_QUERY;
    }
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ground gpu trial 3"),
        required_features: features,
        required_limits: adapter.limits(),
        experimental_features: wgpu::ExperimentalFeatures::disabled(),
        ..Default::default()
    }))
    .expect("a device");
    let period_ns = queue.get_timestamp_period();
    Gpu {
        device,
        queue,
        info,
        period_ns,
    }
}

struct BatchGpu {
    bricks: wgpu::Buffer,
    brick_trees: wgpu::Buffer,
    dest: wgpu::Buffer,
    staging: wgpu::Buffer,
    bind: wgpu::BindGroup,
    bytes: u64,
    voxels: u32,
}

struct Runner {
    gpu: Gpu,
    counts: wgpu::Buffer,
    trees: wgpu::Buffer,
    prims: wgpu::Buffer,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    query: Option<(wgpu::QuerySet, wgpu::Buffer, wgpu::Buffer)>,
}

fn empty(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: size.max(4),
        usage,
        mapped_at_creation: false,
    })
}

fn read_buffer(device: &wgpu::Device, buffer: &wgpu::Buffer, size: u64) -> Vec<u8> {
    let (tx, rx) = std::sync::mpsc::channel();
    buffer
        .slice(..size)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
    device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("device poll failed");
    rx.recv().expect("map callback ran").expect("buffer maps");
    let bytes = buffer
        .slice(..size)
        .get_mapped_range()
        .expect("mapped range")
        .to_vec();
    buffer.unmap();
    bytes
}

impl Runner {
    fn new(gpu: Gpu, data: &GpuData) -> Runner {
        use wgpu::BufferUsages as Use;
        let device = &gpu.device;
        let counts_words = [
            (data.bricks.len() * VOXELS) as u32,
            data.trees.len() as u32,
            data.prims.len() as u32,
            data.bricks.len() as u32,
        ];
        let counts = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("counts"),
            contents: bytemuck::cast_slice(&counts_words),
            usage: Use::UNIFORM | Use::COPY_DST,
        });
        let storage = |bytes: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents: bytes,
                usage: Use::STORAGE,
            })
        };
        let trees = storage(bytemuck::cast_slice(&data.trees));
        let prims = storage(bytemuck::cast_slice(&data.prims));
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("trial 3"),
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("trial 3"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("trial 3"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("plants"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            cache: None,
        });
        let query = if device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            Some((
                device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("trial 3"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 2,
                }),
                empty(device, 16, Use::QUERY_RESOLVE | Use::COPY_SRC),
                empty(device, 16, Use::MAP_READ | Use::COPY_DST),
            ))
        } else {
            None
        };
        Runner {
            gpu,
            counts,
            trees,
            prims,
            layout,
            pipeline,
            query,
        }
    }

    fn batch(&self, data: &GpuData, subset: &[usize]) -> BatchGpu {
        use wgpu::BufferUsages as Use;
        let device = &self.gpu.device;
        let mut bricks = Vec::with_capacity(subset.len());
        let mut brick_trees = Vec::new();
        for &i in subset {
            let brick = data.bricks[i];
            let start = brick.range[0] as usize;
            let count = brick.range[1] as usize;
            brick_trees.extend_from_slice(&data.brick_trees[start..start + count]);
            bricks.push(BrickGpu {
                origin: brick.origin,
                range: [brick_trees.len() as u32 - count as u32, count as u32, 0, 0],
            });
        }
        let bytes = (subset.len() * VOXELS * 4) as u64;
        let brick_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&bricks),
            usage: Use::STORAGE | Use::COPY_DST,
        });
        let trees_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&brick_trees),
            usage: Use::STORAGE | Use::COPY_DST,
        });
        let dest = empty(device, bytes, Use::STORAGE | Use::COPY_SRC);
        let staging = empty(device, bytes, Use::MAP_READ | Use::COPY_DST);
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("trial 3"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.counts.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.trees.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: self.prims.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: brick_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: trees_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: dest.as_entire_binding(),
                },
            ],
        });
        // The counts buffer must match this batch's brick count for a subset.
        let voxels = (subset.len() * VOXELS) as u32;
        BatchGpu {
            bricks: brick_buf,
            brick_trees: trees_buf,
            dest,
            staging,
            bind,
            bytes,
            voxels,
        }
    }

    fn write_counts(&self, voxels: u32, bricks: u32) {
        let counts = [voxels, 0, 0, bricks];
        self.gpu
            .queue
            .write_buffer(&self.counts, 0, bytemuck::cast_slice(&counts));
    }

    fn run(&self, batch: &BatchGpu) -> Vec<u32> {
        let _ = (&batch.bricks, &batch.brick_trees);
        let device = &self.gpu.device;
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.dispatch_workgroups(batch.voxels.div_ceil(64), 1, 1);
        }
        encoder.copy_buffer_to_buffer(&batch.dest, 0, &batch.staging, 0, batch.bytes);
        self.gpu.queue.submit(Some(encoder.finish()));
        let bytes = read_buffer(device, &batch.staging, batch.bytes);
        bytemuck::pod_collect_to_vec(&bytes)
    }

    /// Runs the pass with timestamps: (GPU ms, submit to read back ms).
    fn timed(&self, batch: &BatchGpu) -> (f64, f64) {
        let device = &self.gpu.device;
        let started = Instant::now();
        let mut encoder = device.create_command_encoder(&Default::default());
        let (query, resolve, readback) = self.query.as_ref().expect("timestamp query");
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: None,
                timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                    query_set: query,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &batch.bind, &[]);
            pass.dispatch_workgroups(batch.voxels.div_ceil(64), 1, 1);
        }
        encoder.resolve_query_set(query, 0..2, resolve, 0);
        encoder.copy_buffer_to_buffer(resolve, 0, readback, 0, 16);
        encoder.copy_buffer_to_buffer(&batch.dest, 0, &batch.staging, 0, batch.bytes);
        self.gpu.queue.submit(Some(encoder.finish()));
        let stamps = read_buffer(device, readback, 16);
        let _ = read_buffer(device, &batch.staging, batch.bytes);
        let a = u64::from_le_bytes(stamps[0..8].try_into().unwrap());
        let b = u64::from_le_bytes(stamps[8..16].try_into().unwrap());
        let gpu_ms = (b.saturating_sub(a)) as f64 * f64::from(self.gpu.period_ns) / 1e6;
        (gpu_ms, started.elapsed().as_secs_f64() * 1e3)
    }
}

fn fnv(words: &[u32]) -> u64 {
    words.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &w| {
        (h ^ u64::from(w)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

fn median(values: &mut [f64]) -> f64 {
    values.sort_by(f64::total_cmp);
    values[values.len() / 2]
}

fn main() {
    let mut adapter = 0usize;
    let mut backend = "vulkan".to_string();
    let mut fallback = false;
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
            "--backend" => backend = args.next().expect("--backend NAME"),
            "--fallback" => fallback = true,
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
    let (size, dir) = if exact {
        (1024, cache::default_dir().map(|d| d.join("trial-1024")))
    } else {
        (world_map::WORLD_MAP_SIZE, cache::default_dir())
    };
    let loaded = cache::load_or_build(dir.as_deref(), SEED, size, world_map::WORLD_RADIUS, threads);
    println!(
        "World map {size}: {:?} in {:.2} s",
        loaded.outcome,
        loaded.took.as_secs_f64()
    );
    let planet = Planet::new(loaded.map);
    let coords = test_bricks(&planet, exact);
    let started = Instant::now();
    let data = build_data(&planet, &coords);
    let built = started.elapsed().as_secs_f32();
    println!(
        "Bricks with shapes: {} (of {} tried), {} trees, {} prims, built on 1 thread in {:.2} s",
        data.bricks.len(),
        coords.len(),
        data.trees.len(),
        data.prims.len(),
        built
    );
    let mut kinds = [0u64; 6];
    let mut skipped = 0u64;
    let mut today_ns = 0u64;
    for meta in &data.meta {
        for (sum, n) in kinds.iter_mut().zip(meta.kinds) {
            *sum += u64::from(n);
        }
        skipped += u64::from(meta.skipped);
        today_ns += meta.today_raster_ns;
    }
    println!(
        "Live shapes: limb {}, snapped {}, blob {}, cone {}, fin {}, snag {} (skipped {skipped})",
        kinds[0], kinds[1], kinds[2], kinds[3], kinds[4], kinds[5]
    );

    let gpu = make_gpu(adapter, &backend, fallback, exact);
    println!(
        "Using adapter: {} ({:?}, {:?}, driver {} / {}), timestamp period {} ns",
        gpu.info.name,
        gpu.info.device_type,
        gpu.info.backend,
        gpu.info.driver,
        gpu.info.driver_info,
        gpu.period_ns
    );
    let runner = Runner::new(gpu, &data);
    let all: Vec<usize> = (0..data.bricks.len()).collect();
    let batch = runner.batch(&data, &all);
    runner.write_counts(batch.voxels, all.len() as u32);
    let gpu_out = runner.run(&batch);

    // ------------------------------------------------------------ GPU against the CPU twin
    let mut twin_out = Vec::with_capacity(gpu_out.len());
    for brick in &data.bricks {
        let start = brick.range[0] as usize;
        let ids = &data.brick_trees[start..start + brick.range[1] as usize];
        twin_out.extend(twin_brick(brick, ids, &data.trees, &data.prims));
    }
    let mut twin_differences = 0usize;
    let mut first_difference = None;
    for (i, (&g, &t)) in gpu_out.iter().zip(&twin_out).enumerate() {
        if g != t {
            twin_differences += 1;
            if first_difference.is_none() {
                first_difference = Some((i, g, t));
            }
        }
    }
    println!(
        "GPU against CPU twin: {twin_differences} of {} Voxels differ",
        gpu_out.len()
    );
    if let Some((i, g, t)) = first_difference {
        println!(
            "  first: Voxel {i} (brick {}, voxel {}): GPU {g}, twin {t}",
            i / VOXELS,
            i % VOXELS
        );
    }
    println!("Output hash of the GPU Voxels: {:016x}", fnv(&gpu_out));
    println!("Output hash of the twin Voxels: {:016x}", fnv(&twin_out));

    // ------------------------------------------------------------ GPU against today
    let mut occ_only_gpu = 0u64;
    let mut occ_only_today = 0u64;
    let mut material_diff = 0u64;
    let mut same = 0u64;
    let mut today_filled = 0u64;
    let mut gpu_filled = 0u64;
    for (i, meta) in data.meta.iter().enumerate() {
        let g = &gpu_out[i * VOXELS..(i + 1) * VOXELS];
        for (v, &t) in g.iter().zip(&meta.today) {
            if *v != 0 {
                gpu_filled += 1;
            }
            if t != 0 {
                today_filled += 1;
            }
            match (*v != 0, t != 0) {
                (true, false) => occ_only_gpu += 1,
                (false, true) => occ_only_today += 1,
                (true, true) if *v == t => same += 1,
                (true, true) => material_diff += 1,
                (false, false) => {}
            }
        }
    }
    let total = (data.meta.len() * VOXELS) as f64;
    println!(
        "Against today's tree pass on air bricks ({} Voxels, {:.1}% filled today, {:.1}% by GPU):",
        gpu_out.len(),
        100.0 * today_filled as f64 / total,
        100.0 * gpu_filled as f64 / total
    );
    println!(
        "  filled by both, same Material: {same}; both, different Material: {material_diff}; only GPU: {occ_only_gpu}; only today: {occ_only_today}"
    );
    for level in 0..=8usize {
        let mut gpu_filled = 0u64;
        let mut today_filled = 0u64;
        let mut only_gpu = 0u64;
        let mut only_today = 0u64;
        let mut material = 0u64;
        let mut bricks = 0u64;
        for (i, meta) in data
            .meta
            .iter()
            .enumerate()
            .filter(|(_, m)| m.level == level)
        {
            bricks += 1;
            let g = &gpu_out[i * VOXELS..(i + 1) * VOXELS];
            for (v, &t) in g.iter().zip(&meta.today) {
                gpu_filled += u64::from(*v != 0);
                today_filled += u64::from(t != 0);
                match (*v != 0, t != 0) {
                    (true, false) => only_gpu += 1,
                    (false, true) => only_today += 1,
                    (true, true) if *v != t => material += 1,
                    _ => {}
                }
            }
        }
        if bricks > 0 {
            println!(
                "  level {level}: {bricks} bricks, {today_filled} filled today, {gpu_filled} by GPU, only GPU {only_gpu}, only today {only_today}, material {material}"
            );
        }
    }
    if exact {
        if twin_differences != 0 {
            std::process::exit(1);
        }
        return;
    }
    println!(
        "Single-thread shape pass today over these bricks: {:.1} ms (median {:.2} us a brick)",
        today_ns as f64 / 1e6,
        today_ns as f64 / 1e3 / data.meta.len() as f64
    );

    // ------------------------------------------------------------ times
    if runner.query.is_none() {
        println!("No timestamp query on this adapter: times not run");
        return;
    }
    let bytes = (data.trees.len() * size_of::<TreeGpu>()
        + data.prims.len() * size_of::<PrimGpu>()
        + data.bricks.len() * size_of::<BrickGpu>()
        + data.brick_trees.len() * 4) as f64;
    println!(
        "Sent once for all bricks: {:.2} MiB ({} trees, {} prims, {} bricks)",
        bytes / (1024.0 * 1024.0),
        data.trees.len(),
        data.prims.len(),
        data.bricks.len()
    );
    println!("\n## Times (measured; GPU pass ms, medians of 5 runs after 2 warm-ups)");
    println!(
        "| set | bricks | prims | GPU pass ms | GPU us/brick | GPU bricks in 4 ms | twin us/brick | today raster us/brick | output MiB |"
    );
    println!("|---|--:|--:|--:|--:|--:|--:|--:|--:|");
    let mut groups: Vec<(String, Vec<usize>)> = vec![("all".to_string(), all.clone())];
    for level in 0..=8usize {
        let subset: Vec<usize> = all
            .iter()
            .copied()
            .filter(|&i| data.meta[i].level == level)
            .collect();
        if !subset.is_empty() {
            groups.push((format!("level {level}"), subset));
        }
    }
    for (name, subset) in &groups {
        let batch = runner.batch(&data, subset);
        runner.write_counts(batch.voxels, subset.len() as u32);
        for _ in 0..2 {
            let _ = runner.run(&batch);
        }
        let mut gpu_ms = Vec::new();
        for _ in 0..5 {
            let (ms, _) = runner.timed(&batch);
            gpu_ms.push(ms);
        }
        let ms = median(&mut gpu_ms);
        let twin_started = Instant::now();
        for &i in subset {
            let brick = &data.bricks[i];
            let start = brick.range[0] as usize;
            let ids = &data.brick_trees[start..start + brick.range[1] as usize];
            std::hint::black_box(twin_brick(brick, ids, &data.trees, &data.prims));
        }
        let twin_ms = twin_started.elapsed().as_secs_f64() * 1e3;
        let n = subset.len() as f64;
        let prim_sum: u64 = subset
            .iter()
            .map(|&i| u64::from(data.meta[i].prim_count))
            .sum();
        let today_ms = subset
            .iter()
            .map(|&i| data.meta[i].today_raster_ns)
            .sum::<u64>() as f64
            / 1e6;
        println!(
            "| {name} | {} | {prim_sum} | {ms:.3} | {:.2} | {:.0} | {:.2} | {:.2} | {:.2} |",
            subset.len(),
            ms * 1e3 / n,
            4.0 / (ms / n),
            twin_ms * 1e3 / n,
            today_ms * 1e3 / n,
            (subset.len() * VOXELS * 4) as f64 / (1024.0 * 1024.0),
        );
    }
}
