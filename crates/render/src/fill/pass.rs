//! The GPU side of the brick fill (#562): the height pass and the fill pass in one encoder, then
//! a second submission that copies back only the mixed bricks' contents.

use std::sync::mpsc;
use std::time::Instant;

use planet_gen::fill;
use planet_gen::heights::{HeightMaker, TileKey};

use crate::heights::pass::{Pass as Heights, Timing};

const SHADER: &str = include_str!("fill.wgsl");
/// Words of a mixed brick: 512 Materials of 16 bits.
pub(super) const BRICK_WORDS: usize = 256;
const MIXED_BYTES: u64 = BRICK_WORDS as u64 * 4;
/// Bytes of one brick's input.
const PLACE_BYTES: u64 = size_of::<Brick>() as u64;
/// GPU bytes a brick of a batch's capacity takes in one slot: its mixed contents and their copy.
pub(super) const SLOT_BYTES_A_BRICK: u64 = 2 * MIXED_BYTES;
/// What a batch holds besides, about, a brick: its input and class, and the share of its tiles'
/// columns and heights.
pub(super) const SHARED_BYTES_A_BRICK: u64 = PLACE_BYTES + 4 + 256;

pub(super) const AIR: u32 = 0;
pub(super) const MIXED: u32 = 0x8000_0000;
pub(super) const NOT_MADE: u32 = 0x4000_0000;

/// One brick as the shader reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Brick {
    pub corners: [[i32; 4]; 8],
    pub origin: [i32; 2],
    pub face: u32,
    pub level: u32,
    pub tile0: [i32; 2],
    pub pad: [i32; 2],
    /// The places in [`Batch::tiles`] of the four tiles from `tile0`, `x` first.
    pub slots: [u32; 4],
}

/// What one batch is given.
pub(super) struct Batch<'a> {
    pub bricks: &'a [Brick],
    /// The tiles whose heights the bricks read, and every map page those read, no page twice.
    pub tiles: &'a [TileKey],
    pub pages: &'a [u32],
    /// Four words a column, [`fill::SIDE`] squared a tile, in the order of `tiles`.
    pub columns: &'a [i32],
}

enum Stage {
    Idle,
    /// The classes are on their way back.
    Classes,
    /// The mixed bricks are on their way back; the classes and the GPU time are known.
    Mixed {
        classes: Vec<u32>,
        gpu_ms: f64,
        asked: Instant,
    },
}

/// One batch in flight.
struct Slot {
    stage: Stage,
    bricks: usize,
    mixed: wgpu::Buffer,
    staging: wgpu::Buffer,
    set: Option<wgpu::QuerySet>,
    resolve: wgpu::Buffer,
    mapped: Option<mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>>,
    since: Instant,
}

/// What a finished batch gave.
pub(super) struct Done {
    pub slot: usize,
    /// A class word a brick.
    pub classes: Vec<u32>,
    /// [`BRICK_WORDS`] words a mixed brick, at the places the classes say.
    pub mixed: Vec<u32>,
    /// What the passes took on the GPU, in ms; from submit to read back without timers.
    pub gpu_ms: f64,
    /// From the copy of the mixed bricks to having them, in ms.
    pub readback_ms: f64,
}

/// A buffer that grows to what is asked of it.
struct Grow {
    buffer: wgpu::Buffer,
    usage: wgpu::BufferUsages,
}

impl Grow {
    fn new(device: &wgpu::Device, usage: wgpu::BufferUsages) -> Grow {
        Grow {
            buffer: buffer(device, 4096, usage),
            usage,
        }
    }

    fn at_least(&mut self, device: &wgpu::Device, bytes: u64) -> &wgpu::Buffer {
        if self.buffer.size() < bytes {
            let size = bytes.next_multiple_of(1 << 20);
            self.buffer = buffer(device, size, self.usage);
        }
        &self.buffer
    }
}

fn buffer(device: &wgpu::Device, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("brick fill"),
        size: size.next_multiple_of(8),
        usage,
        mapped_at_creation: false,
    })
}

pub(super) struct Pass {
    device: wgpu::Device,
    queue: wgpu::Queue,
    heights: Heights,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
    params: wgpu::Buffer,
    tables: wgpu::Buffer,
    beds_at: u32,
    bricks: Grow,
    columns: Grow,
    classes: Grow,
    slots: Vec<Slot>,
    /// Bricks of one batch, at most.
    capacity: usize,
    /// GPU bytes of the buffers whose size is settled at the start.
    fixed_bytes: u64,
}

/// `fill.wgsl` with the CPU's constants before it.
fn source() -> String {
    format!(
        "const STRATA_DEPTH_Q: i32 = {};\nconst SNOW_DEPTH_Q: i32 = {};\n\
         const SNOWLINE_Q: i32 = {};\nconst FRAYED_DEPTH: i32 = {};\n\
         const ICE_THICKNESS: i32 = {};\nconst ICE: u32 = {}u;\nconst WATER: u32 = {}u;\n\
         const REEF: u32 = {}u;\nconst PATCH_SHIFT: u32 = {}u;\nconst REEF_PATCHES: u32 = {}u;\n{SHADER}",
        fill::STRATA_DEPTH * 256,
        fill::SNOW_DEPTH * 256,
        fill::SNOWLINE,
        fill::FRAYED_DEPTH,
        fill::ICE_THICKNESS,
        fill::ICE,
        fill::WATER,
        fill::REEF,
        fill::PATCH_SHIFT,
        fill::REEF_PATCHES,
    )
}

impl Pass {
    /// The passes on `device`, with `page_slots` pages of the map and `slots` batches of
    /// `capacity` bricks at a time. `rows` is `fill::rows()` and `beds` the Planet's.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        maker: &HeightMaker<'_>,
        rows: &[i32],
        beds: &[i32],
        page_slots: usize,
        slots: usize,
        capacity: usize,
    ) -> Result<Pass, String> {
        let heights = Heights::new(device, queue, maker, page_slots)?;
        let scopes = [
            device.push_error_scope(wgpu::ErrorFilter::Validation),
            device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
            device.push_error_scope(wgpu::ErrorFilter::Internal),
        ];
        let pass = Self::build(device, queue, heights, rows, beds, slots, capacity);
        let mut problem = None;
        // Popped in the reverse order of the pushes.
        for scope in scopes.into_iter().rev() {
            if let Some(error) = pollster::block_on(scope.pop()) {
                problem = Some(error.to_string());
            }
        }
        problem.map_or(Ok(pass), Err)
    }

    fn build(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        heights: Heights,
        rows: &[i32],
        beds: &[i32],
        slots: usize,
        capacity: usize,
    ) -> Pass {
        use wgpu::BufferUsages as Usage;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("brick fill"),
            source: wgpu::ShaderSource::Wgsl(source().into()),
        });
        let entries: Vec<wgpu::BindGroupLayoutEntry> = (0..8)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: match binding {
                        0 => wgpu::BufferBindingType::Uniform,
                        _ => wgpu::BufferBindingType::Storage {
                            read_only: binding < 6,
                        },
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("brick fill"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("brick fill"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("brick fill"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("fill"),
            compilation_options: Default::default(),
            cache: None,
        });
        let upload = Usage::STORAGE | Usage::COPY_DST;
        let words: Vec<i32> = rows.iter().chain(beds).copied().collect();
        let tables = buffer(device, 4 * words.len() as u64, upload);
        queue.write_buffer(&tables, 0, bytemuck::cast_slice(&words));
        let timers = device.features().contains(wgpu::Features::TIMESTAMP_QUERY);
        let mixed_bytes = capacity as u64 * MIXED_BYTES;
        // The classes and the timestamps come back through the same buffer as the mixed bricks.
        let staging_bytes = mixed_bytes.max(4 * (capacity as u64 + 2) + 24);
        let slots: Vec<Slot> = (0..slots)
            .map(|_| Slot {
                stage: Stage::Idle,
                bricks: 0,
                mixed: buffer(device, mixed_bytes, Usage::STORAGE | Usage::COPY_SRC),
                staging: buffer(device, staging_bytes, Usage::MAP_READ | Usage::COPY_DST),
                set: timers.then(|| {
                    device.create_query_set(&wgpu::QuerySetDescriptor {
                        label: Some("brick fill"),
                        ty: wgpu::QueryType::Timestamp,
                        count: 2,
                    })
                }),
                resolve: buffer(device, 16, Usage::QUERY_RESOLVE | Usage::COPY_SRC),
                mapped: None,
                since: Instant::now(),
            })
            .collect();
        let fixed_bytes = tables.size() + slots.len() as u64 * (mixed_bytes + staging_bytes);
        Pass {
            device: device.clone(),
            queue: queue.clone(),
            heights,
            layout,
            pipeline,
            params: buffer(device, 16, Usage::UNIFORM | Usage::COPY_DST),
            tables,
            beds_at: rows.len() as u32,
            bricks: Grow::new(device, upload),
            columns: Grow::new(device, upload),
            classes: Grow::new(device, upload | Usage::COPY_SRC),
            slots,
            capacity,
            fixed_bytes,
        }
    }

    pub fn bytes(&self) -> u64 {
        self.fixed_bytes
            + self.bricks.buffer.size()
            + self.columns.buffer.size()
            + self.classes.buffer.size()
    }

    /// The height pass, for its bytes and its pages.
    pub fn heights(&self) -> &Heights {
        &self.heights
    }

    /// A slot with no batch in it.
    pub fn free(&self) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| matches!(s.stage, Stage::Idle))
    }

    pub fn in_flight(&self) -> usize {
        (self.slots.iter())
            .filter(|s| !matches!(s.stage, Stage::Idle))
            .count()
    }

    /// Submits `batch` into the free slot `at`: the heights of its tiles, then its bricks.
    pub fn submit(
        &mut self,
        at: usize,
        maker: &HeightMaker<'_>,
        batch: &Batch<'_>,
        threads: usize,
    ) -> Result<(), String> {
        let count = batch.bricks.len();
        assert!(count > 0 && count <= self.capacity);
        let device = self.device.clone();
        let scopes = [
            device.push_error_scope(wgpu::ErrorFilter::Validation),
            device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
        ];
        let out = self.encode(at, maker, batch, threads);
        let mut problem = None;
        for scope in scopes.into_iter().rev() {
            if let Some(error) = pollster::block_on(scope.pop()) {
                problem = Some(error.to_string());
            }
        }
        out?;
        problem.map_or(Ok(()), Err)
    }

    fn encode(
        &mut self,
        at: usize,
        maker: &HeightMaker<'_>,
        batch: &Batch<'_>,
        threads: usize,
    ) -> Result<(), String> {
        let device = &self.device;
        let count = batch.bricks.len();
        let class_bytes = 4 * (count as u64 + 1);
        let bricks = self.bricks.at_least(device, count as u64 * PLACE_BYTES);
        self.queue
            .write_buffer(bricks, 0, bytemuck::cast_slice(batch.bricks));
        let columns = self
            .columns
            .at_least(device, 4 * batch.columns.len() as u64);
        self.queue
            .write_buffer(columns, 0, bytemuck::cast_slice(batch.columns));
        self.classes.at_least(device, class_bytes);
        let params = [count as u32, self.beds_at, 0, 0];
        self.queue
            .write_buffer(&self.params, 0, bytemuck::cast_slice(&params));

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("brick fill"),
        });
        encoder.clear_buffer(&self.classes.buffer, 0, Some(class_bytes));
        let slot = &self.slots[at];
        let timing = slot.set.as_ref().map(|set| Timing { set, end: false });
        self.heights.record(
            &mut encoder,
            maker,
            batch.tiles,
            batch.pages,
            threads,
            timing,
        )?;
        let buffers = [
            &self.params,
            &self.bricks.buffer,
            self.heights.heights(),
            self.heights.status(),
            &self.columns.buffer,
            &self.tables,
            &self.classes.buffer,
            &slot.mixed,
        ];
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("brick fill"),
            layout: &self.layout,
            entries: &entries,
        });
        {
            let timestamp_writes = slot
                .set
                .as_ref()
                .map(|set| wgpu::ComputePassTimestampWrites {
                    query_set: set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: Some(1),
                });
            // Not a pass of the frame, so "untimed" to the frame's `Profiler` only: the service
            // submits on its own thread, where that cannot be, and measures the GPU time of
            // this pass with timestamps of its own.
            let descriptor = wgpu::ComputePassDescriptor {
                label: Some("brick fill"),
                timestamp_writes,
            };
            let mut pass = encoder.begin_compute_pass(&descriptor); // untimed
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(count as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.classes.buffer, 0, &slot.staging, 0, class_bytes);
        if let Some(set) = &slot.set {
            encoder.resolve_query_set(set, 0..2, &slot.resolve, 0);
            let times_at = class_bytes.next_multiple_of(8);
            encoder.copy_buffer_to_buffer(&slot.resolve, 0, &slot.staging, times_at, 16);
        }
        self.queue.submit([encoder.finish()]);
        let slot = &mut self.slots[at];
        slot.stage = Stage::Classes;
        slot.bricks = count;
        slot.since = Instant::now();
        slot.map();
        Ok(())
    }

    /// The batches that have come back, without waiting. An error is a lost device, or one that
    /// has not answered for `give_up`.
    pub fn poll(&mut self, give_up: std::time::Duration) -> Result<Vec<Done>, String> {
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(|e| format!("the device did not answer: {e}"))?;
        let mut done = Vec::new();
        for at in 0..self.slots.len() {
            let slot = &mut self.slots[at];
            let Some(mapped) = &slot.mapped else { continue };
            match mapped.try_recv() {
                Ok(Ok(())) => {}
                Ok(Err(e)) => return Err(format!("the bricks could not be read back: {e}")),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("the read back was dropped".to_string());
                }
                Err(mpsc::TryRecvError::Empty) if slot.since.elapsed() > give_up => {
                    return Err("the GPU did not finish in time".to_string());
                }
                Err(mpsc::TryRecvError::Empty) => continue,
            }
            slot.mapped = None;
            match std::mem::replace(&mut slot.stage, Stage::Idle) {
                Stage::Idle => unreachable!("an idle slot is not mapped"),
                Stage::Classes => {
                    let (classes, mixed, gpu_ms) = slot.classes(&self.queue)?;
                    if mixed == 0 {
                        done.push(Done {
                            slot: at,
                            classes,
                            mixed: Vec::new(),
                            gpu_ms,
                            readback_ms: 0.0,
                        });
                        continue;
                    }
                    let mut encoder =
                        self.device
                            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                                label: Some("mixed bricks"),
                            });
                    let bytes = mixed as u64 * MIXED_BYTES;
                    encoder.copy_buffer_to_buffer(&slot.mixed, 0, &slot.staging, 0, bytes);
                    self.queue.submit([encoder.finish()]);
                    slot.stage = Stage::Mixed {
                        classes,
                        gpu_ms,
                        asked: Instant::now(),
                    };
                    slot.since = Instant::now();
                    slot.map();
                }
                Stage::Mixed {
                    classes,
                    gpu_ms,
                    asked,
                } => {
                    let used = classes.iter().filter(|&&c| c & MIXED != 0).count();
                    let range = slot
                        .staging
                        .get_mapped_range(..used as u64 * MIXED_BYTES)
                        .map_err(|e| format!("the bricks could not be read back: {e}"))?;
                    let mixed = bytemuck::cast_slice(&range).to_vec();
                    drop(range);
                    slot.staging.unmap();
                    done.push(Done {
                        slot: at,
                        classes,
                        mixed,
                        gpu_ms,
                        readback_ms: asked.elapsed().as_secs_f64() * 1e3,
                    });
                }
            }
        }
        Ok(done)
    }
}

impl Slot {
    fn map(&mut self) {
        let (sender, receiver) = mpsc::channel();
        self.staging
            .map_async(wgpu::MapMode::Read, .., move |result| {
                // Nobody listens once the pass has given up.
                let _ = sender.send(result);
            });
        self.mapped = Some(receiver);
    }

    /// The mapped staging buffer's classes, the count of mixed bricks and the GPU time.
    fn classes(&self, queue: &wgpu::Queue) -> Result<(Vec<u32>, usize, f64), String> {
        let range = self
            .staging
            .get_mapped_range(..)
            .map_err(|e| format!("the classes could not be read back: {e}"))?;
        let bytes: &[u8] = &range;
        let word = |k: usize| u32::from_le_bytes(std::array::from_fn(|b| bytes[4 * k + b]));
        let mixed = word(0) as usize;
        let classes: Vec<u32> = (0..self.bricks).map(|i| word(i + 1)).collect();
        let times_at = (4 * (self.bricks + 1)).next_multiple_of(8);
        let gpu_ms = self.set.as_ref().and_then(|_| {
            let stamp = |k: usize| {
                let at = times_at + 8 * k;
                u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
            };
            crate::timing::ticks_to_ms(stamp(0), stamp(1), queue.get_timestamp_period())
        });
        drop(range);
        self.staging.unmap();
        let gpu_ms = gpu_ms.unwrap_or_else(|| self.since.elapsed().as_secs_f64() * 1000.0);
        if mixed > self.bricks {
            return Err(format!("{mixed} mixed bricks of {}", self.bricks));
        }
        Ok((classes, mixed, gpu_ms))
    }
}
