//! Trial #562 part 7: the brick fill with the rock layers' Materials ("bed Materials"), on the
//! GPU against its CPU copy, and both against today's bricks.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use brick_store::BrickCoord;
use planet_gen::planet::{PictureGround, Planet};
use planet_gen::trial::{TT_CARVE, TT_EXPOSE, TT_FILL, take_times, whole};
use wgpu::util::DeviceExt;

use super::part1::{self, BiomeRowGpu, BrickGpu, Ground, NodeGpu, PATCH_NODES};
use super::{Params, Strata, TILE, Texels, Tile, Trial, Twin, fnv, point_of, ridges, twin_corners};

/// How many bricks under the ground's own each sampled brick is: 0, 0.8, 4 and 16 m.
const DOWN: [i32; 4] = [0, 2, 10, 40];
/// Columns of bricks along one side of each place's patch of ground.
const COLUMNS: i32 = 8;
/// Words for each brick.
const VOXELS: usize = 512;

/// The fill shader's four entry points, each with the bindings it uses.
pub(super) struct Entry {
    pub(super) name: &'static str,
    pub(super) bindings: &'static [u32],
}

pub(super) const ENTRIES: [Entry; 4] = [
    Entry {
        name: "main",
        bindings: &[0, 1, 2, 3],
    },
    Entry {
        name: "main_beds",
        bindings: &[0, 1, 2, 3, 4, 5],
    },
    Entry {
        name: "tiles",
        bindings: &[0, 1, 2, 3, 6, 7],
    },
    Entry {
        name: "tiles_beds",
        bindings: &[0, 1, 2, 3, 5, 6, 7],
    },
];

pub(super) fn pipeline(
    device: &wgpu::Device,
    entry: &Entry,
) -> (wgpu::BindGroupLayout, wgpu::ComputePipeline) {
    let entries: Vec<_> = entry
        .bindings
        .iter()
        .map(|&b| part1::storage_entry(b, b != 3))
        .collect();
    let (pipeline, layout) =
        part1::create_compute_entry(device, entry.name, part1::FILL_WGSL, &entries, entry.name);
    (layout, pipeline)
}

/// A sampled brick of the world.
pub(super) struct Sample {
    coord: BrickCoord,
    brick: BrickGpu,
    face: u8,
    low: [i64; 2],
    down: usize,
}

fn samples(planet: &Planet, places: &[(&str, [f64; 3])]) -> Vec<Sample> {
    let sea = planet.sea_radius();
    let mut picture = PictureGround::default();
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for &(_, dir) in places {
        let other = if dir[0].abs() < 0.9 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let u = super::normalize(cross(dir, other));
        let v = cross(dir, u);
        for j in -COLUMNS / 2..COLUMNS / 2 {
            for i in -COLUMNS / 2..COLUMNS / 2 {
                let column = super::normalize(std::array::from_fn(|a| {
                    dir[a] * sea + (u[a] * f64::from(i) + v[a] * f64::from(j)) * 13.6
                }));
                let (ground, _) =
                    planet.ground_and_water_cached(column.map(|c| c * sea), &mut picture);
                for (down, &bricks) in DOWN.iter().enumerate() {
                    let radius = sea + ground - f64::from(bricks) * 8.0;
                    let coord = column.map(|c| (c * radius / 8.0).floor() as i32);
                    if seen.insert(coord) {
                        found.push(sample_at(planet, column, radius, down));
                    }
                }
            }
        }
    }
    found
}

/// Places where today's rock layers can show: land whose ground column has a bed and whose own
/// Biome has colour bands. Looked for at points spread over the whole planet; bare rock first.
fn banded_places(
    planet: &Planet,
    strata: &Strata,
    params: &Params,
    threads: usize,
) -> Vec<(&'static str, [f64; 3])> {
    const LOOKED: usize = 20_000;
    const KEPT: usize = 8;
    let sea = planet.sea_radius();
    let rows = part1::biome_rows();
    let turn = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
    let looked: Vec<usize> = (0..LOOKED).collect();
    let found = machine::par_map(&looked, 64, threads, |&k| {
        let z = 1.0 - (2 * k + 1) as f64 / LOOKED as f64;
        let r = (1.0 - z * z).sqrt();
        let dir = [r * (turn * k as f64).cos(), r * (turn * k as f64).sin(), z];
        let mut picture = PictureGround::default();
        let point = dir.map(|c| c * sea);
        let (height, water) = planet.ground_and_water_cached(point, &mut picture);
        if height <= water.max(0.0) {
            return None;
        }
        let major = (0..3)
            .max_by(|&a, &b| dir[a].abs().total_cmp(&dir[b].abs()))
            .unwrap_or(0);
        let face = (2 * major + usize::from(dir[major] < 0.0)) as u8;
        let along = |a: usize| ((dir[a] / dir[major].abs()).atan() * sea).floor() as i64;
        let (i, j) = (along((major + 1) % 3), along((major + 2) % 3));
        let info = planet.trial_info(part1::node_point(planet, face, i, j));
        if rows[(info >> 8 & 255) as usize].band_count == 0 {
            return Some((0, dir));
        }
        let tile = [Tile::new(part1::tile_key_of_place(face, 0, i, j))];
        let cells = strata.cells_on(params, &tile, 1).words;
        let step = |c: i64| c.rem_euclid(TILE) as i32;
        let at = point_of(params, &tile[0], step(i), step(j));
        let bed = whole::node_bed(
            &strata.beds,
            &cells,
            strata.tables.cell_shift(),
            0,
            at.fine,
            at.at,
            0,
        );
        let rocky = info >> 16 & 2 != 0;
        Some((if bed[0] < 0 { 0 } else { 1 + u8::from(rocky) }, dir))
    });
    let land: Vec<(u8, [f64; 3])> = found.into_iter().flatten().collect();
    let with = land.iter().filter(|(kind, _)| *kind > 0).count();
    let bare = land.iter().filter(|(kind, _)| *kind > 1).count();
    println!(
        "Land points looked at: {}; with rock layers that can show: {with}; of those bare rock: \
         {bare}",
        land.len()
    );
    // Half bare rock and half covered ground, spread over what was found.
    [(2, "bare bands"), (1, "bands under cover")]
        .into_iter()
        .flat_map(|(kind, name)| {
            let these: Vec<[f64; 3]> = land.iter().filter(|p| p.0 == kind).map(|p| p.1).collect();
            let step = (these.len() / (KEPT / 2)).max(1);
            these
                .into_iter()
                .step_by(step)
                .take(KEPT / 2)
                .map(move |dir| (name, dir))
        })
        .collect()
}

/// What the fill reads for the bricks, as the CPU makes it.
pub(super) struct Made {
    pub(super) samples: Vec<Sample>,
    pub(super) bricks: Vec<BrickGpu>,
    /// Today's heights and water, with the column's Biomes and flags.
    pub(super) nodes: Vec<NodeGpu>,
    /// Each node's bed words.
    pub(super) node_beds: Vec<[i32; 2]>,
}

/// The brick of the world at `radius` along `column`.
pub(super) fn sample_at(planet: &Planet, column: [f64; 3], radius: f64, down: usize) -> Sample {
    let coord = BrickCoord(column.map(|c| (c * radius / 8.0).floor() as i32));
    let raw = part1::raw_corners(planet, coord);
    Sample {
        coord,
        brick: part1::brick_of(&raw),
        face: raw.face,
        low: raw.low,
        down,
    }
}

impl Sample {
    /// What `tiles` entry points need for this brick: its first patch node from the block's
    /// first point, the block's first tile and width in tiles, and where the bed words start.
    pub(super) fn spot(
        &self,
        origin: [i64; 2],
        first: usize,
        across: usize,
        beds: usize,
    ) -> [i32; 4] {
        [
            (self.low[0] - origin[0]) as i32,
            (self.low[1] - origin[1]) as i32,
            first as i32 | (across as i32) << 24,
            beds as i32,
        ]
    }
}

pub(super) fn make(
    planet: &Planet,
    strata: &Strata,
    params: &Params,
    samples: Vec<Sample>,
    threads: usize,
) -> Made {
    let patch = |s: &Sample| {
        let (face, low, size) = (s.face, s.low, s.brick.size);
        (0..size[1]).flat_map(move |j| {
            (0..size[0]).map(move |i| (face, low[0] + i64::from(i), low[1] + i64::from(j)))
        })
    };
    let keys: Vec<(u8, i64, i64)> = samples
        .iter()
        .flat_map(patch)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let tile_keys: Vec<part1::TileKey> = keys
        .iter()
        .map(|&(face, i, j)| part1::tile_key_of_place(face, 0, i, j))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let at: BTreeMap<part1::TileKey, usize> = tile_keys.iter().copied().zip(0..).collect();
    let tiles: Vec<Tile> = tile_keys.iter().map(|&k| Tile::new(k)).collect();
    let cells = strata.cells(params, &tiles).words;
    let made = machine::par_map(&keys, 64, threads, |&(face, i, j)| {
        let mut picture = PictureGround::default();
        let mut node = part1::tile_node(planet, face, i, j, &mut picture);
        node.info = planet.trial_info(part1::node_point(planet, face, i, j));
        let tile = at[&part1::tile_key_of_place(face, 0, i, j)];
        let step = |c: i64| c.rem_euclid(TILE) as i32;
        let point = point_of(params, &tiles[tile], step(i), step(j));
        let bed = whole::node_bed(
            &strata.beds,
            &cells,
            strata.tables.cell_shift(),
            tile,
            point.fine,
            point.at,
            0,
        );
        (node, bed)
    });
    let of: HashMap<(u8, i64, i64), (NodeGpu, [i32; 2])> = keys.into_iter().zip(made).collect();
    let mut nodes = vec![bytemuck::Zeroable::zeroed(); samples.len() * PATCH_NODES];
    let mut node_beds = vec![[0; 2]; samples.len() * PATCH_NODES];
    for (b, s) in samples.iter().enumerate() {
        for (n, key) in patch(s).enumerate() {
            (nodes[b * PATCH_NODES + n], node_beds[b * PATCH_NODES + n]) = of[&key];
        }
    }
    Made {
        bricks: samples.iter().map(|s| s.brick).collect(),
        samples,
        nodes,
        node_beds,
    }
}

/// The height pass's input and the CPU copy of its output, for blocks of 2 by 2 tiles under the
/// bricks.
struct Block {
    tiles: Vec<Tile>,
    spots: Vec<[i32; 4]>,
}

fn blocks(samples: &[Sample]) -> Block {
    let key = |s: &Sample| part1::tile_key_of_place(s.face, 0, s.low[0], s.low[1]);
    let found: Vec<part1::TileKey> = samples
        .iter()
        .map(key)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let tiles: Vec<Tile> = found
        .iter()
        .flat_map(|k| {
            [[0, 0], [1, 0], [0, 1], [1, 1]].map(|d: [i32; 2]| {
                Tile::new(part1::TileKey {
                    at: [k.at[0] + d[0], k.at[1] + d[1]],
                    ..*k
                })
            })
        })
        .collect();
    let words = super::frame::out_words(tiles.len());
    let spots = samples
        .iter()
        .map(|s| {
            let k = key(s);
            let first = found.binary_search(&k).expect("its block") * 4;
            s.spot(k.at.map(|a| i64::from(a) * TILE), first, 2, words)
        })
        .collect();
    Block { tiles, spots }
}

/// Runs one entry point over the bricks and reads its Voxels back.
fn run(trial: &Trial, entry: &Entry, buffers: &[wgpu::Buffer; 8], bricks: usize) -> Vec<i32> {
    let device = &trial.gpu.device;
    let (layout, pipeline) = pipeline(device, entry);
    let entries: Vec<wgpu::BindGroupEntry<'_>> = entry
        .bindings
        .iter()
        .map(|&binding| wgpu::BindGroupEntry {
            binding,
            resource: buffers[binding as usize].as_entire_binding(),
        })
        .collect();
    let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(entry.name),
        layout: &layout,
        entries: &entries,
    });
    let out = &buffers[3];
    let staging = super::empty(
        device,
        out.size(),
        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
    );
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.dispatch_workgroups((bricks * VOXELS / 64) as u32, 1, 1);
    }
    encoder.copy_buffer_to_buffer(out, 0, &staging, 0, out.size());
    trial.gpu.queue.submit(Some(encoder.finish()));
    bytemuck::pod_collect_to_vec(&part1::read_buffer(device, &staging, out.size()))
}

fn cpu<'a>(
    made: &'a Made,
    beds: &'a [i32],
    biomes: &'a [BiomeRowGpu],
    ground: &(impl Fn(usize) -> Ground<'a> + Sync),
    threads: usize,
) -> Vec<i32> {
    let bricks: Vec<usize> = (0..made.bricks.len()).collect();
    let out = machine::par_map(&bricks, 4, threads, |&b| {
        let nodes = &made.nodes[b * PATCH_NODES..][..PATCH_NODES];
        let ground = ground(b);
        std::array::from_fn::<i32, VOXELS, _>(|v| {
            part1::fill_voxel_from(&made.bricks[b], nodes, &ground, beds, biomes, v)
        })
    });
    out.into_flattened()
}

fn count<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

/// Today's bricks against `ours`, printed: by depth, and on the rock layers.
fn against_today(made: &Made, today: &[i32], ours: &[(&str, &[i32])], iced: &[bool]) {
    let banded: BTreeSet<i32> = part1::biome_rows()
        .iter()
        .flat_map(|row| row.bands[..row.band_count as usize].as_flattened().to_vec())
        .collect();
    let share = |differ: usize, of: usize| 100.0 * differ as f64 / of.max(1) as f64;
    println!(
        "\n| Share of Voxels that differ from today's brick | all | at the ground | 0.8 m down \
         | 4 m down | 16 m down | where today has a layer colour ({} Voxels) | all, away from Glaciers |",
        today.iter().filter(|m| banded.contains(m)).count()
    );
    println!("|---|---|---|---|---|---|---|---|");
    for &(name, words) in ours {
        let mut by = [[0_usize; 2]; 4];
        let mut layer = [0_usize; 2];
        let mut bare = [0_usize; 2];
        for (k, (&a, &b)) in words.iter().zip(today).enumerate() {
            let down = made.samples[k / VOXELS].down;
            by[down][0] += usize::from(a != b);
            by[down][1] += 1;
            if !iced[k / VOXELS] {
                bare[0] += usize::from(a != b);
                bare[1] += 1;
            }
            if banded.contains(&b) {
                layer[0] += usize::from(a != b);
                layer[1] += 1;
            }
        }
        let all = by.iter().map(|c| c[0]).sum();
        print!("| {name} | {:.2}% |", share(all, words.len()));
        for c in by {
            print!(" {:.2}% |", share(c[0], c[1]));
        }
        println!(
            " {:.2}% | {:.2}% |",
            share(layer[0], layer[1]),
            share(bare[0], bare[1])
        );
    }
    for &(name, words) in ours {
        let mut pairs: BTreeMap<(i32, i32), usize> = BTreeMap::new();
        for (&a, &b) in words.iter().zip(today) {
            if a != b {
                *pairs.entry((b, a)).or_default() += 1;
            }
        }
        let mut pairs: Vec<_> = pairs.into_iter().collect();
        pairs.sort_by_key(|&(pair, n)| (usize::MAX - n, pair));
        println!(
            "Most common (today, ours) Materials, {name}: {}",
            pairs
                .iter()
                .take(8)
                .map(|((b, a), n)| format!("({b}, {a}) {n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
}

/// The CPU copy of the fill against today's brick on the same bricks, on 1 and 16 threads: one
/// warm-up, then the runs in alternating order; the median of 7 runs of each. Times are thread
/// time for one brick. The copy's time is the fill alone, with heights, bed words and nodes made
/// before. Today's "voxels part" is its terrain fill less exposed faces and carving.
fn speed(planet: &Planet, made: &Made, block: &Block, words: &[i32], beds: &[i32]) {
    const RUNS: usize = 7;
    let biomes = part1::biome_rows();
    let bricks: Vec<usize> = (0..made.bricks.len()).collect();
    // Summed over the bricks: the whole brick, its terrain fill and the fill's voxels part.
    let today = |threads: usize| {
        let each = machine::par_map(&bricks, 4, threads, |&b| {
            let _ = take_times();
            let began = std::time::Instant::now();
            std::hint::black_box(planet.brick(made.samples[b].coord));
            let whole = began.elapsed().as_nanos() as u64;
            let t = take_times();
            let voxels = t[TT_FILL].saturating_sub(t[TT_EXPOSE] + t[TT_CARVE]);
            [whole, t[TT_FILL], voxels]
        });
        each.iter()
            .fold([0; 3], |sum, t| std::array::from_fn(|a| sum[a] + t[a]))
    };
    let copy = |threads: usize, banded: bool| -> u64 {
        let each = machine::par_map(&bricks, 4, threads, |&b| {
            let began = std::time::Instant::now();
            let nodes = &made.nodes[b * PATCH_NODES..][..PATCH_NODES];
            let ground = Ground::Tiles {
                spot: block.spots[b],
                words,
                banded,
            };
            let out = std::array::from_fn::<i32, VOXELS, _>(|v| {
                part1::fill_voxel_from(&made.bricks[b], nodes, &ground, beds, &biomes, v)
            });
            std::hint::black_box(&out);
            began.elapsed().as_nanos() as u64
        });
        each.iter().sum()
    };
    println!(
        "\n## CPU copy of the fill against today's brick ({} bricks, median of {RUNS} runs)",
        bricks.len()
    );
    println!(
        "| threads | today: whole brick, us | today: terrain fill, us | today: voxels part, us \
         | copy, no beds, us | copy, beds, us |"
    );
    println!("|--:|--:|--:|--:|--:|--:|");
    for threads in [1, 16.min(machine::threads())] {
        let mut times: [Vec<f64>; 5] = Default::default();
        today(threads);
        copy(threads, true);
        for run in 0..RUNS {
            let order = if run % 2 == 0 { [0, 1, 2] } else { [2, 1, 0] };
            for side in order {
                match side {
                    0 => {
                        let t = today(threads);
                        for a in 0..3 {
                            times[a].push(t[a] as f64);
                        }
                    }
                    side => times[2 + side].push(copy(threads, side == 2) as f64),
                }
            }
        }
        print!("| {threads} |");
        for side in &mut times {
            print!(" {:.2} |", part1::median(side) / 1e3 / bricks.len() as f64);
        }
        println!();
    }
}

/// The GPU fill against its CPU copy with and without bed Materials, fed by the CPU's nodes and
/// by the height pass, then both against today's bricks. Returns the differences of GPU and CPU.
#[allow(clippy::too_many_arguments)]
pub(super) fn exact(
    trial: &Trial,
    planet: &Planet,
    strata: &Strata,
    params: &Params,
    texels: &Texels,
    ice: &super::Ice,
    places: &[(&str, [f64; 3])],
    threads: usize,
    speed_only: bool,
) -> usize {
    let mut places = places.to_vec();
    places.extend(banded_places(planet, strata, params, threads));
    let made = make(planet, strata, params, samples(planet, &places), threads);
    let bricks = made.bricks.len();
    let block = blocks(&made.samples);
    let mut ridged = ridges(params, &block.tiles, threads);
    ridged.cells = strata.cells(params, &block.tiles).words;
    let twin = Twin {
        texels,
        params,
        salts: part1::detail_salts(super::SEED),
        corners: twin_corners(texels, params, &ridged, threads),
        ice,
        strata,
    };
    // The height pass's output, CPU copy: heights, room for the ranges, then the bed words.
    let points = block.tiles.len() * super::POINTS;
    let indices: Vec<usize> = (0..points).collect();
    let made_points = machine::par_map(&indices, 64, threads, |&i| {
        let height = twin.stages(&ridged, i, &block.tiles)[19];
        let p = super::twin_point(params, &block.tiles, i);
        let bed = whole::node_bed(
            &strata.beds,
            &ridged.cells,
            strata.tables.cell_shift(),
            i / super::POINTS,
            p.fine,
            p.at,
            p.level,
        );
        (height, bed)
    });
    let first = super::frame::out_words(block.tiles.len());
    let mut words = vec![0_i32; first + 2 * points];
    for (i, &(height, bed)) in made_points.iter().enumerate() {
        words[i] = height;
        words[first + 2 * i..][..2].copy_from_slice(&bed);
    }
    if speed_only {
        speed(planet, &made, &block, &words, &strata.beds);
        return 0;
    }
    let (gpu_words, _) = trial.run(&trial.height_beds, 4, &block.tiles, &ridged);
    let height_differences = count(&gpu_words[..points], &words[..points])
        + count(&gpu_words[first..words.len()], &words[first..]);
    println!(
        "\n## Bed Materials: {bricks} real bricks, {} tiles under them",
        block.tiles.len()
    );
    println!(
        "| Height pass with bed words, GPU against CPU twin: words that differ | {height_differences} |"
    );

    let device = &trial.gpu.device;
    let biomes = part1::biome_rows();
    let storage = |contents: &[u8]| {
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents,
            usage: wgpu::BufferUsages::STORAGE,
        })
    };
    let out = super::empty(
        device,
        (bricks * VOXELS * 4) as u64,
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
    );
    let buffers = [
        storage(bytemuck::cast_slice(&made.bricks)),
        storage(bytemuck::cast_slice(&made.nodes)),
        storage(bytemuck::cast_slice(&biomes)),
        out,
        storage(bytemuck::cast_slice(&made.node_beds)),
        storage(bytemuck::cast_slice(&strata.beds)),
        storage(bytemuck::cast_slice(&gpu_words)),
        storage(bytemuck::cast_slice(&block.spots)),
    ];
    let beds = strata.beds.as_slice();
    let node_beds: &[[i32; 2]] = &made.node_beds;
    let tile_ground = |banded: bool| {
        let (spots, words) = (&block.spots, &words);
        move |b: usize| Ground::Tiles {
            spot: spots[b],
            words,
            banded,
        }
    };
    let cpus = [
        cpu(&made, beds, &biomes, &|_| Ground::Nodes(None), threads),
        cpu(
            &made,
            beds,
            &biomes,
            &|b| Ground::Nodes(Some(&node_beds[b * PATCH_NODES..][..PATCH_NODES])),
            threads,
        ),
        cpu(&made, beds, &biomes, &tile_ground(false), threads),
        cpu(&made, beds, &biomes, &tile_ground(true), threads),
    ];
    let mut differences = height_differences;
    for (entry, cpu) in ENTRIES.iter().zip(&cpus) {
        let gpu = run(trial, entry, &buffers, bricks);
        let differ = count(&gpu, cpu);
        println!(
            "| Fill `{}`, GPU against CPU copy: Voxels of {} that differ | {differ} (hash {:016x}) |",
            entry.name,
            gpu.len(),
            fnv(&gpu)
        );
        differences += differ;
    }

    let coords: Vec<BrickCoord> = made.samples.iter().map(|s| s.coord).collect();
    let today = machine::par_map(&coords, 1, threads, |&coord| {
        let brick = planet.brick(coord);
        std::array::from_fn::<i32, VOXELS, _>(|v| {
            brick
                .get([(v % 8) as u8, (v / 8 % 8) as u8, (v / 64) as u8])
                .map_or(-1, |m| i32::from(m.0))
        })
    })
    .into_flattened();
    println!(
        "\nVoxels that bed Materials change: {} of {} with today's ground, {} with the height \
         pass's",
        count(&cpus[0], &cpus[1]),
        today.len(),
        count(&cpus[2], &cpus[3])
    );
    // Where a Glacier covers the ground, the height pass gives the ice's top, which the trial's
    // fill takes for the ground.
    let iced: Vec<bool> = block
        .spots
        .iter()
        .map(|s| {
            let (x, y) = (s[0] as usize, s[1] as usize);
            let tile = (s[2] & 0xff_ffff) as usize + (y >> 6) * 2 + (x >> 6);
            let words = twin.stages(
                &ridged,
                tile * super::POINTS + (y & 63) * 64 + (x & 63),
                &block.tiles,
            );
            words[18] == words[19]
        })
        .collect();
    println!(
        "Bricks under a Glacier's ice: {} of {bricks}",
        iced.iter().filter(|&&i| i).count()
    );
    against_today(
        &made,
        &today,
        &[
            ("today's ground, no beds", &cpus[0]),
            ("today's ground, beds", &cpus[1]),
            ("height pass, no beds", &cpus[2]),
            ("height pass, beds", &cpus[3]),
        ],
        &iced,
    );
    differences
}
