//! GPU ground trial part 5 (#562): frame time while the game draws. Trial code, not the game.
//!
//! The height, range and brick fill passes run on the renderer's own device while it draws the
//! bench's test Planet at 1440p (1280x720 inside). The frame thread only uploads, encodes,
//! submits and maps; a producer thread prepares each batch and a consumer thread reads it back.
//! Each frame it submits as many batches as fit the slice budget of GPU time.
//!
//! The draw waits for the GPU, so a frame's time holds the draw and the slice submitted with it.
//!
//! `cargo run --release -p render --example ground_gpu_trial_2b -- --frame [--budget 4]
//! [--tiles 591] [--layers 2] [--regions 4,8,16,32] [--bulk 64] [--seconds 3] [--rounds 3]`

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use brick_store::{BrickCoord, VOXELS_PER_METRE, VoxelCoord};
use planet_gen::planet::{PictureGround, Planet};
use planet_gen::world_map::{TEST_MAP_SIZE, TEST_RADIUS, WorldMap};
use render::lod::{Bands, LEVELS, Margins};
use wgpu::util::DeviceExt;

use super::*;

pub(super) struct Options {
    pub(super) budget_ms: f64,
    pub(super) tiles: usize,
    pub(super) layers: usize,
    pub(super) regions: Vec<usize>,
    pub(super) bulk: usize,
    pub(super) seconds: f64,
    pub(super) rounds: usize,
    pub(super) slot_mib: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            budget_ms: 4.0,
            tiles: 591,
            layers: 2,
            regions: vec![4, 8, 16, 32],
            bulk: 64,
            seconds: 3.0,
            rounds: 3,
            slot_mib: 512,
        }
    }
}

/// One batch shape.
#[derive(Clone)]
struct Config {
    name: String,
    tiles: usize,
    bricks: usize,
    /// The brick Voxels stay on the GPU: only the tiles are copied back.
    keep_bricks: bool,
}

/// What the CPU prepares for a batch.
struct Prep {
    records: Vec<Tile>,
    ridges: Ridges,
}

fn prepare(keys: &[part1::TileKey], params: &Params, strata: &Strata, threads: usize) -> Prep {
    let records: Vec<Tile> = keys.iter().map(|&k| Tile::new(k)).collect();
    let mut made = ridges(params, &records, threads);
    made.cells = strata.cells(params, &records).words;
    Prep {
        records,
        ridges: made,
    }
}

/// The buffers of one batch in flight.
struct Slot {
    batch: Batch,
    fill_out: wgpu::Buffer,
    fill_bind: wgpu::BindGroup,
    query: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    staging: wgpu::Buffer,
}

/// A mapped slot on its way to the consumer: slot, slice, when it was asked for, its buffers and
/// whether they hold the slice's timestamps.
type Finished = (usize, usize, Instant, Arc<Slot>, bool);

/// A batch the GPU has finished.
struct Done {
    slot: usize,
    slice: usize,
    asked: Instant,
    /// Read back and copied: the data is usable.
    ready: Instant,
    stamps: [u64; 2],
}

/// A slice in flight: the batches submitted in one frame.
struct Slice {
    left: usize,
    batches: usize,
    begin: u64,
    end: u64,
}

struct Fill {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    bricks: wgpu::Buffer,
    nodes: wgpu::Buffer,
    biomes: wgpu::Buffer,
}

impl Fill {
    /// Real bricks about the Spawn, uploaded once: in the game their tile inputs would come from
    /// the height pass, on the GPU.
    fn new(device: &wgpu::Device, planet: &Planet, count: usize) -> Fill {
        let base = VoxelCoord(planet.spawn().map(|c| c.floor() as i32))
            .brick()
            .0;
        let mut side = 1_i32;
        while (side * side * side) < count as i32 {
            side += 1;
        }
        let mut cache = HashMap::new();
        let mut picture = PictureGround::default();
        let mut bricks = Vec::with_capacity(count);
        let mut nodes = Vec::with_capacity(count * part1::PATCH_NODES);
        for n in 0..count as i32 {
            let at = [n % side, n / side % side, n / side / side];
            let coord = BrickCoord(std::array::from_fn(|a| base[a] + at[a] - side / 2));
            let (brick, own) = part1::make_fill_brick(planet, coord, &mut cache, &mut picture);
            bricks.push(brick);
            nodes.extend_from_slice(&own);
        }
        let upload = |contents: &[u8]| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: None,
                contents,
                usage: wgpu::BufferUsages::STORAGE,
            })
        };
        let (pipeline, layout) = part1::create_compute(
            device,
            "brick fill",
            part1::FILL_WGSL,
            &[
                part1::storage_entry(0, true),
                part1::storage_entry(1, true),
                part1::storage_entry(2, true),
                part1::storage_entry(3, false),
            ],
        );
        Fill {
            pipeline,
            layout,
            bricks: upload(bytemuck::cast_slice(&bricks)),
            nodes: upload(bytemuck::cast_slice(&nodes)),
            biomes: upload(bytemuck::cast_slice(&part1::biome_rows())),
        }
    }
}

/// Words the height and range passes write for `tiles` tiles.
pub(super) fn out_words(tiles: usize) -> usize {
    tiles * (POINTS + 2 * (TILE as usize / proofs::BLOCK as usize).pow(2))
}

fn slot_bytes(config: &Config) -> usize {
    3 * out_words(config.tiles) * 4
        + (2 - usize::from(config.keep_bricks)) * config.bricks * part1::BRICK_VOXELS * 4
}

fn make_slot(trial: &Trial, fill: &Fill, config: &Config, largest: &Ridges) -> Slot {
    use wgpu::BufferUsages as Use;
    let device = &trial.gpu.device;
    let out = out_words(config.tiles);
    let batch = trial.batch_sized(config.tiles * POINTS, largest, out);
    let fill_bytes = (config.bricks * part1::BRICK_VOXELS * 4) as u64;
    let fill_out = empty(device, fill_bytes, Use::STORAGE | Use::COPY_SRC);
    let buffers = [&fill.bricks, &fill.nodes, &fill.biomes, &fill_out];
    let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
        .zip(buffers)
        .map(|(binding, buffer)| wgpu::BindGroupEntry {
            binding,
            resource: buffer.as_entire_binding(),
        })
        .collect();
    let fill_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &fill.layout,
        entries: &entries,
    });
    Slot {
        query: device.create_query_set(&wgpu::QuerySetDescriptor {
            label: None,
            ty: wgpu::QueryType::Timestamp,
            count: 2,
        }),
        resolve: empty(device, 16, Use::QUERY_RESOLVE | Use::COPY_SRC),
        staging: empty(
            device,
            16 + batch.bytes + if config.keep_bricks { 0 } else { fill_bytes },
            Use::MAP_READ | Use::COPY_DST,
        ),
        batch,
        fill_out,
        fill_bind,
    }
}

/// The passes of a slice's batches and the copies to read them back. Each pass holds every
/// batch's dispatch, so the batches run beside each other on the GPU; the copies come after all
/// of them. The first batch's staging buffer gets the slice's two timestamps: before the first
/// pass and after the last copy.
fn encode(
    trial: &Trial,
    fill: &Fill,
    config: &Config,
    batches: &[(&Slot, &Prep)],
    encoder: &mut wgpu::CommandEncoder,
) {
    let tiles = config.tiles;
    let side = TILE as usize / proofs::BLOCK as usize;
    let first = batches[0].0;
    for phase in 0..4 {
        let stamp = |begin: bool| wgpu::ComputePassTimestampWrites {
            query_set: &first.query,
            beginning_of_pass_write_index: begin.then_some(0),
            end_of_pass_write_index: (!begin).then_some(1),
        };
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: None,
            timestamp_writes: (phase == 0).then(|| stamp(true)),
        });
        pass.set_pipeline(match phase {
            0 => &trial.corners,
            1 => &trial.height,
            2 => &trial.range,
            _ => &fill.pipeline,
        });
        for &(slot, prep) in batches {
            let (bind, groups) = match phase {
                0 => (
                    &slot.batch.bind,
                    (prep.ridges.corners.max(1) as u32).div_ceil(64),
                ),
                1 => (&slot.batch.bind, ((tiles * POINTS) as u32).div_ceil(64)),
                2 => (
                    &slot.batch.bind,
                    ((tiles * side * side) as u32).div_ceil(64),
                ),
                _ => (
                    &slot.fill_bind,
                    (config.bricks * part1::BRICK_VOXELS / 64) as u32,
                ),
            };
            pass.set_bind_group(0, bind, &[]);
            pass.dispatch_workgroups(groups, 1, 1);
        }
    }
    for &(slot, _) in batches {
        encoder.copy_buffer_to_buffer(&slot.batch.out, 0, &slot.staging, 16, slot.batch.bytes);
        if !config.keep_bricks {
            encoder.copy_buffer_to_buffer(
                &slot.fill_out,
                0,
                &slot.staging,
                16 + slot.batch.bytes,
                slot.fill_out.size(),
            );
        }
    }
    // An empty pass after the copies: its end stamp is written when they have finished.
    encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: None,
        timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
            query_set: &first.query,
            beginning_of_pass_write_index: None,
            end_of_pass_write_index: Some(1),
        }),
    });
    encoder.resolve_query_set(&first.query, 0..2, &first.resolve, 0);
    encoder.copy_buffer_to_buffer(&first.resolve, 0, &first.staging, 0, 16);
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// No generation.
    Off,
    /// As much as the slice budget holds.
    Fill,
    /// One batch in flight: the delay a lone request sees.
    Probe,
}

#[derive(Default)]
struct Tally {
    frames: Vec<f64>,
    /// GPU span of each finished slice.
    slice_ms: Vec<f64>,
    /// The frame thread's own time in generation, each frame.
    cpu_ms: Vec<f64>,
    delays: Vec<f64>,
    batches: usize,
    seconds: f64,
}

/// The pipeline of one config: its slots and the two worker threads' channels.
struct Stream<'a> {
    trial: &'a Trial,
    fill: &'a Fill,
    config: Config,
    slots: Vec<Arc<Slot>>,
    free: Vec<usize>,
    ask: mpsc::Sender<Instant>,
    ready: mpsc::Receiver<(Instant, Arc<Prep>)>,
    waiting: VecDeque<(Instant, Arc<Prep>)>,
    asked: usize,
    read: mpsc::Sender<Finished>,
    done: mpsc::Receiver<Done>,
    slices: HashMap<usize, Slice>,
    next_slice: usize,
    /// GPU ms a batch, running average.
    estimate: Option<f64>,
}

impl Stream<'_> {
    fn in_flight(&self) -> usize {
        self.slots.len() - self.free.len()
    }

    fn collect(&mut self, tally: &mut Tally) {
        while let Ok(done) = self.done.try_recv() {
            self.free.push(done.slot);
            tally
                .delays
                .push(done.ready.duration_since(done.asked).as_secs_f64() * 1e3);
            tally.batches += 1;
            let slice = self.slices.get_mut(&done.slice).expect("its slice");
            slice.begin = slice.begin.min(done.stamps[0]);
            slice.end = slice.end.max(done.stamps[1]);
            slice.left -= 1;
            if slice.left == 0 {
                let slice = self.slices.remove(&done.slice).expect("its slice");
                let ms =
                    (slice.end - slice.begin) as f64 * f64::from(self.trial.gpu.period_ns) / 1e6;
                tally.slice_ms.push(ms);
                let each = ms / slice.batches as f64;
                self.estimate = Some(self.estimate.map_or(each, |e| e * 0.8 + each * 0.2));
            }
        }
    }

    /// The frame thread's part of one frame: asks for more, submits a slice, never waits.
    fn frame(&mut self, mode: Mode, budget_ms: f64, tally: &mut Tally) {
        let began = Instant::now();
        let device = &self.trial.gpu.device;
        let _ = device.poll(wgpu::PollType::Poll);
        self.collect(tally);
        let wanted = match mode {
            Mode::Off => 0,
            Mode::Fill => self.slots.len(),
            Mode::Probe => usize::from(self.in_flight() == 0),
        };
        while self.asked < wanted {
            self.ask.send(Instant::now()).expect("the producer runs");
            self.asked += 1;
        }
        self.waiting.extend(self.ready.try_iter());
        let most = match self.estimate {
            // The first slice is one batch, to measure it.
            None => 1,
            Some(each) => ((budget_ms / each) as usize).max(1),
        };
        let count = most.min(self.free.len()).min(self.waiting.len());
        if mode != Mode::Off && count > 0 {
            let mut encoder = device.create_command_encoder(&Default::default());
            let mut sent = Vec::with_capacity(count);
            let mut preps = Vec::with_capacity(count);
            for _ in 0..count {
                let (asked, prep) = self.waiting.pop_front().expect("counted");
                let id = self.free.pop().expect("counted");
                self.trial
                    .upload(&self.slots[id].batch, &prep.records, &prep.ridges);
                sent.push((id, asked));
                preps.push(prep);
            }
            let batches: Vec<(&Slot, &Prep)> = sent
                .iter()
                .zip(&preps)
                .map(|(&(id, _), prep)| (&*self.slots[id], &**prep))
                .collect();
            encode(self.trial, self.fill, &self.config, &batches, &mut encoder);
            drop(batches);
            self.asked -= count;
            self.trial.gpu.queue.submit(Some(encoder.finish()));
            let slice = self.next_slice;
            self.next_slice += 1;
            self.slices.insert(
                slice,
                Slice {
                    left: count,
                    batches: count,
                    begin: u64::MAX,
                    end: 0,
                },
            );
            for (n, (id, asked)) in sent.into_iter().enumerate() {
                let slot = self.slots[id].clone();
                let read = self.read.clone();
                self.slots[id]
                    .staging
                    .map_async(wgpu::MapMode::Read, .., move |result| {
                        result.expect("buffer maps");
                        let _ = read.send((id, slice, asked, slot, n == 0));
                    });
            }
        }
        tally.cpu_ms.push(ms(began));
    }

    /// Finishes what is in flight and drops what is still queued, so the next run starts clean.
    fn drain(&mut self) {
        while self.waiting.len() < self.asked {
            self.waiting
                .push_back(self.ready.recv().expect("the producer runs"));
        }
        self.waiting.clear();
        self.asked = 0;
        let mut throw = Tally::default();
        while self.in_flight() > 0 {
            self.trial
                .gpu
                .device
                .poll(wgpu::PollType::wait_indefinitely())
                .expect("device poll failed");
            self.collect(&mut throw);
            std::thread::yield_now();
        }
    }
}

fn camera(ground: [f64; 3], facing: [f64; 3]) -> render::Camera {
    // The client's Spawn camera: 4 m up, looking along `facing`, pitched down 25 degrees.
    let length = ground.iter().map(|c| c * c).sum::<f64>().sqrt();
    let up = ground.map(|c| c / length);
    let position: [f64; 3] = std::array::from_fn(|a| ground[a] + up[a] * 4.0 * VOXELS_PER_METRE);
    let ahead: [f64; 3] = std::array::from_fn(|a| position[a] + facing[a]);
    let mut camera = render::Camera::looking_at(position, ahead);
    camera.carry_up(position);
    let cross = |a: [f64; 3], b: [f64; 3]| {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f64>();
    let side = cross(camera.horizon_up, camera.back);
    camera.yaw = (-dot(facing, side))
        .atan2(-dot(facing, camera.back))
        .rem_euclid(std::f64::consts::TAU);
    camera.turn(0.0, (-25.0_f64).to_radians() - camera.pitch);
    camera
}

/// The renderer drawing the bench's test Planet from its Spawn, as `client bench` builds it.
fn view() -> (render::Offscreen, render::Camera) {
    const RING: i32 = 160;
    const D0: f64 = 64.0;
    const GUARD_FROM: usize = render::lod::GUARD_FIRST - 3;
    let map = WorldMap::with_radius(SEED, TEST_MAP_SIZE, TEST_RADIUS);
    let planet =
        Planet::without_standing_kinds(map).with_water_reach(render::WaterTier::FLOOR.depth());
    let ground = planet.spawn();
    let mut store = planet.crust_around(ground, RING, LEVELS - 1);
    for (level, coord, brick, solid) in planet.guard(GUARD_FROM..=store.level_count() - 1) {
        store.hold(level, coord, brick, solid);
    }
    store.stream_from(GUARD_FROM);
    let camera = camera(ground, planet.spawn_facing());
    let mut scene = render::Scene::rings(
        &store,
        camera.position,
        Bands::with_d0(D0),
        render::scene::Bound {
            centre: [0; 3],
            radius: planet.max_radius(),
        },
    )
    .expect("the rings of the spawn fit");
    scene
        .set_horizon(&store, Some(render::lod::Horizon::new(planet.sea_radius())))
        .expect("the horizon's rings fit");
    scene.set_margins(&store, Margins::standard());
    let mut gpu = render::Offscreen::with_backend(
        render::Resolution {
            internal: (1280, 720),
            output: (2560, 1440),
        },
        &scene,
        render::RtBackend::Hardware,
    )
    .expect("a renderer");
    gpu.set_flat_ambient(false);
    gpu.set_denoise(render::Denoise::Full);
    gpu.set_sharpening(render::SHARPENING);
    gpu.pin_gi_rays_to_machine();
    gpu.set_planet_radius(planet.sea_radius());
    (gpu, camera)
}

/// Draws and generates for `seconds`, then finishes what is in flight.
#[allow(clippy::too_many_arguments)]
fn run(
    gpu: &mut render::Offscreen,
    camera: &render::Camera,
    stream: &mut Stream<'_>,
    mode: Mode,
    budget_ms: f64,
    seconds: f64,
    on_worker: bool,
    tally: &mut Tally,
) {
    // Frames that only settle the queue and the caches are not counted.
    let mut settle = Tally::default();
    for _ in 0..30 {
        stream.frame(mode, budget_ms, &mut settle);
        gpu.draw_upscaled(camera);
    }
    let began = Instant::now();
    if on_worker {
        // The frame thread only says that a frame has begun; a worker encodes and submits.
        std::thread::scope(|scope| {
            let (tick, ticks) = mpsc::sync_channel::<()>(1);
            let (stream, tally) = (&mut *stream, &mut *tally);
            let frames = scope.spawn(move || {
                for () in ticks {
                    stream.frame(mode, budget_ms, tally);
                }
            });
            let mut frames_ms = Vec::new();
            while began.elapsed().as_secs_f64() < seconds {
                let frame = Instant::now();
                // A worker still busy with the last slice skips this frame's.
                let _ = tick.try_send(());
                gpu.draw_upscaled(camera);
                frames_ms.push(ms(frame));
            }
            drop(tick);
            frames.join().expect("the worker runs");
            frames_ms
        })
        .into_iter()
        .for_each(|frame| tally.frames.push(frame));
    } else {
        while began.elapsed().as_secs_f64() < seconds {
            let frame = Instant::now();
            stream.frame(mode, budget_ms, tally);
            gpu.draw_upscaled(camera);
            tally.frames.push(ms(frame));
        }
    }
    tally.seconds += began.elapsed().as_secs_f64();
    stream.drain();
}

pub(super) fn measure(adapter_free: AdapterFree<'_>, options: &Options) {
    let AdapterFree {
        texels,
        ice,
        strata,
        params,
        planet,
        threads,
    } = adapter_free;
    let (mut gpu, camera) = view();
    let (device, queue) = gpu.trial_device();
    println!(
        "Renderer: {} (generation on its device), rays: {:?}",
        device.adapter_info().name,
        gpu.rt()
    );
    let shared = part1::Gpu {
        info: device.adapter_info(),
        period_ns: queue.get_timestamp_period(),
        device,
        queue,
    };
    let trial = Trial::on(shared, texels, ice, &strata.beds, params);
    let places = places(planet, threads);
    let keys = tiles_around(&places, planet.sea_radius(), options.tiles);

    let mut configs: Vec<Config> = options
        .regions
        .iter()
        .map(|&n| Config {
            name: format!("region {n}"),
            tiles: (n / 8).pow(2).max(1),
            bricks: n * n * options.layers,
            keep_bricks: false,
        })
        .collect();
    for keep_bricks in [false, true] {
        let kept = if keep_bricks { ", bricks stay" } else { "" };
        configs.push(Config {
            name: format!("bulk {}{kept}", options.bulk),
            tiles: options.bulk,
            bricks: 2048,
            keep_bricks,
        });
    }
    let most_bricks = configs.iter().map(|c| c.bricks).max().expect("a config");
    let fill = Fill::new(&trial.gpu.device, planet, most_bricks);
    // Ridge boxes on the loader's share of threads.
    let workers = machine::loader_workers();

    println!(
        "\n## Frame time while generating (measured; slice budget {} ms, {} tiles of keys, {} \
         surface layers a region, {} rounds of {} s a side, alternating)",
        options.budget_ms,
        keys.len(),
        options.layers,
        options.rounds,
        options.seconds
    );
    println!(
        "| batch (tiles, bricks) | generation | frame ms: mean / p99 / worst | GPU ms a slice, \
         copies included: mean / p99 / worst | ms in encode and submit: mean / worst | tiles/s | \
         bricks/s | MiB read back a frame | ask to usable ms: median / p99 |"
    );
    println!("|--|--|--:|--:|--:|--:|--:|--:|--:|");

    for config in configs {
        let sets: Vec<&[part1::TileKey]> = keys.chunks_exact(config.tiles).collect();
        assert!(!sets.is_empty(), "--tiles is less than a batch");
        let made: Vec<Arc<Prep>> = sets
            .iter()
            .map(|keys| Arc::new(prepare(keys, params, strata, workers)))
            .collect();
        let largest = Ridges {
            boxes: vec![[0; 4]; made[0].ridges.boxes.len()],
            cells: vec![0; made.iter().map(|p| p.ridges.cells.len()).max().unwrap_or(0)],
            corners: made.iter().map(|p| p.ridges.corners).max().unwrap_or(0),
        };
        let slots = ((options.slot_mib << 20) / slot_bytes(&config)).clamp(4, 512);
        let slots: Vec<Arc<Slot>> = (0..slots)
            .map(|_| Arc::new(make_slot(&trial, &fill, &config, &largest)))
            .collect();

        std::thread::scope(|scope| {
            let (ask, asks) = mpsc::channel::<Instant>();
            let (prepared, ready) = mpsc::channel();
            let (read, reads) = mpsc::channel::<Finished>();
            let (finished, done) = mpsc::channel();
            let sets = &sets;
            scope.spawn(move || {
                for (n, asked) in asks.into_iter().enumerate() {
                    let n = n % sets.len();
                    let prep = Arc::new(prepare(sets[n], params, strata, workers));
                    if prepared.send((asked, prep)).is_err() {
                        return;
                    }
                }
            });
            scope.spawn(move || {
                let mut kept = Vec::new();
                for (slot, slice, asked, buffers, stamped) in reads {
                    let view = buffers
                        .staging
                        .slice(..)
                        .get_mapped_range()
                        .expect("mapped range");
                    // The copy the game would keep.
                    kept.clear();
                    kept.extend_from_slice(&view);
                    drop(view);
                    buffers.staging.unmap();
                    let stamp = |k: usize| {
                        u64::from_le_bytes(kept[8 * k..8 * k + 8].try_into().expect("8 bytes"))
                    };
                    let stamps = if stamped {
                        [stamp(0), stamp(1)]
                    } else {
                        [u64::MAX, 0]
                    };
                    let done = Done {
                        slot,
                        slice,
                        asked,
                        ready: Instant::now(),
                        stamps,
                    };
                    if finished.send(done).is_err() {
                        return;
                    }
                }
            });
            let count = slots.len();
            let mut stream = Stream {
                trial: &trial,
                fill: &fill,
                config: config.clone(),
                free: (0..count).collect(),
                slots,
                ask,
                ready,
                waiting: VecDeque::new(),
                asked: 0,
                read,
                done,
                slices: HashMap::new(),
                next_slice: 0,
                estimate: None,
            };
            let mut tallies: [Tally; 3] = Default::default();
            let mut probe = Tally::default();
            for _ in 0..options.rounds {
                let sides = [(Mode::Off, false), (Mode::Fill, false), (Mode::Fill, true)];
                for ((mode, on_worker), tally) in sides.into_iter().zip(&mut tallies) {
                    run(
                        &mut gpu,
                        &camera,
                        &mut stream,
                        mode,
                        options.budget_ms,
                        options.seconds,
                        on_worker,
                        tally,
                    );
                }
            }
            run(
                &mut gpu,
                &camera,
                &mut stream,
                Mode::Probe,
                options.budget_ms,
                options.seconds,
                false,
                &mut probe,
            );
            let three = |values: &[f64]| {
                let (mean, p99, worst) = mean_p99_worst(values.to_vec());
                format!("{mean:.2} / {p99:.2} / {worst:.2}")
            };
            let two = |values: &[f64]| {
                let mut values = values.to_vec();
                let median = part1::median(&mut values);
                let (_, p99, _) = mean_p99_worst(values);
                format!("{median:.1} / {p99:.1}")
            };
            let [off, on, worker] = &tallies;
            println!(
                "| {} | off | {} | - | - | - | - | - | - |",
                config.name,
                three(&off.frames)
            );
            for (side, tally) in [("on, frame thread", on), ("on, worker", worker)] {
                let (cpu_mean, _, cpu_worst) = mean_p99_worst(tally.cpu_ms.clone());
                let per_second = |each: usize| (tally.batches * each) as f64 / tally.seconds;
                let back = if config.keep_bricks {
                    0
                } else {
                    config.bricks * part1::BRICK_VOXELS * 4
                } + out_words(config.tiles) * 4;
                println!(
                    "| {} ({}, {}; {count} slots) | {side} | {} | {} | {cpu_mean:.2} / \
                     {cpu_worst:.2} | {:.0} | {:.0} | {:.1} | {} |",
                    config.name,
                    config.tiles,
                    config.bricks,
                    three(&tally.frames),
                    three(&tally.slice_ms),
                    per_second(config.tiles),
                    per_second(config.bricks),
                    (tally.batches * back) as f64 / 1048576.0 / tally.frames.len() as f64,
                    two(&tally.delays),
                );
            }
            println!(
                "| {} | one at a time | - | {} | - | - | - | - | {} |",
                config.name,
                three(&probe.slice_ms),
                two(&probe.delays)
            );
        });
    }
}

/// What `main` has made before any device.
pub(super) struct AdapterFree<'a> {
    pub(super) texels: &'a Texels,
    pub(super) ice: &'a Ice,
    pub(super) strata: &'a Strata<'a>,
    pub(super) params: &'a Params,
    pub(super) planet: &'a Planet,
    pub(super) threads: usize,
}
