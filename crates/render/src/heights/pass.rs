//! The GPU passes of tile heights (#562): the world data the shader reads, and one batch of
//! tiles a submission. What it makes is what [`HeightMaker::tiles`] makes, byte for byte.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::share::Patience;

use planet_gen::heights::gpu::{Numbers, PAGE_TEXELS};
use planet_gen::heights::{HeightMaker, NO_ICE, POINTS, TileHeights, TileKey};

const SHADER: &str = include_str!("heights.wgsl");
/// Bytes of one page of the World map.
pub(crate) const PAGE_BYTES: u64 = PAGE_TEXELS as u64 * 4;
/// Bytes of one tile's heights.
pub(crate) const TILE_BYTES: u64 = POINTS as u64 * 8;
/// The most tiles of one batch: 64 workgroups each, of the 65535 a dispatch can have.
pub(crate) const MOST_TILES: usize = 1023;
/// The most ridged corner vectors of one batch.
pub(crate) const MOST_CORNERS: u32 = 65535 * 64;
/// What a growing buffer is rounded up to.
pub(crate) const GROW_STEP: u64 = 64 << 10;
/// A batch that has been waited for this long is taken for a lost device ([`Patience`]).
const GIVE_UP: Duration = Duration::from_secs(5);
const NO_PAGE: u32 = u32::MAX;

/// Which pages of the map are on the GPU, and where. No GPU in it.
pub(crate) struct Residency {
    /// The slot of each page, or [`NO_PAGE`].
    slot_of: Vec<u32>,
    /// The page in each slot, or [`NO_PAGE`].
    page_in: Vec<u32>,
    /// The batch that last needed each slot.
    needed: Vec<u64>,
    batch: u64,
}

impl Residency {
    pub fn new(pages: usize, slots: usize) -> Residency {
        Residency {
            slot_of: vec![NO_PAGE; pages],
            page_in: vec![NO_PAGE; slots],
            needed: vec![0; slots],
            batch: 0,
        }
    }

    pub fn slots(&self) -> usize {
        self.page_in.len()
    }

    /// Makes `pages` (no page twice, and no more than the slots) resident, and returns those to
    /// upload as `(page, slot)`. The pages longest not needed make room.
    pub fn take(&mut self, pages: &[u32]) -> Vec<(u32, u32)> {
        assert!(pages.len() <= self.slots(), "more pages than slots");
        self.batch += 1;
        let mut missing = Vec::new();
        for &page in pages {
            match self.slot_of[page as usize] {
                NO_PAGE => missing.push(page),
                slot => self.needed[slot as usize] = self.batch,
            }
        }
        let mut free: Vec<u32> = (0..self.slots() as u32)
            .filter(|&slot| self.needed[slot as usize] != self.batch)
            .collect();
        free.sort_by_key(|&slot| self.needed[slot as usize]);
        (missing.into_iter().zip(free))
            .map(|(page, slot)| {
                let old = std::mem::replace(&mut self.page_in[slot as usize], page);
                if old != NO_PAGE {
                    self.slot_of[old as usize] = NO_PAGE;
                }
                self.slot_of[page as usize] = slot;
                self.needed[slot as usize] = self.batch;
                (page, slot)
            })
            .collect()
    }

    /// The page table: the slot of each page.
    pub fn table(&self) -> &[u32] {
        &self.slot_of
    }
}

/// A buffer that grows to what is asked of it.
struct Grow {
    buffer: wgpu::Buffer,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl Grow {
    fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages) -> Grow {
        Grow {
            buffer: buffer(device, label, 256, usage),
            usage,
            label,
        }
    }

    fn at_least(&mut self, device: &wgpu::Device, bytes: u64) -> &wgpu::Buffer {
        if self.buffer.size() < bytes {
            // Little more than asked: the service's budget counts these.
            let size = bytes.next_multiple_of(GROW_STEP);
            self.buffer = buffer(device, self.label, size, self.usage);
        }
        &self.buffer
    }
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.next_multiple_of(4),
        usage,
        mapped_at_creation: false,
    })
}

struct Timer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
}

/// What one batch gave.
pub(crate) struct Ran {
    /// Each tile's heights; `None` where the pass lacked something, so the CPU must make it.
    pub tiles: Vec<Option<TileHeights>>,
    /// What the passes took on the GPU, in ms; from submit to read back without timers.
    pub gpu_ms: f64,
}

/// The timestamps of a recorded batch: the first pass writes query 0 of `set`, and with `end`
/// the last writes query 1.
pub(crate) struct Timing<'a> {
    pub set: &'a wgpu::QuerySet,
    pub end: bool,
}

/// One batch handed to the GPU and not yet read back.
pub(crate) struct Flight {
    staging: Grow,
    done: mpsc::Receiver<Result<(), wgpu::BufferAsyncError>>,
    submitted: Instant,
    tiles: usize,
}

/// The shader, its pipelines and the world data of one Planet on the GPU.
pub(crate) struct Pass {
    device: wgpu::Device,
    queue: wgpu::Queue,
    layout: wgpu::BindGroupLayout,
    corners_pipeline: wgpu::ComputePipeline,
    heights_pipeline: wgpu::ComputePipeline,
    world: wgpu::Buffer,
    batch: wgpu::Buffer,
    pool: wgpu::Buffer,
    page_table: wgpu::Buffer,
    glacier: wgpu::Buffer,
    pages: Residency,
    work: Grow,
    strata: Grow,
    out: Grow,
    corners: Grow,
    status: Grow,
    /// Read back buffers no batch is using: one is taken before one is made, so there are never
    /// more than batches were in flight at once.
    spare: Vec<Grow>,
    timer: Option<Timer>,
    /// When the last batch was seen to be done.
    done_at: Instant,
    /// How long the oldest batch in flight has been waited for.
    patience: Patience,
    /// [`GIVE_UP`], which a test shortens.
    pub(crate) give_up: Duration,
    /// A test's switch: no batch is ever seen to come back, as from a GPU that hangs.
    #[cfg(test)]
    pub(crate) hung: bool,
}

/// Runs `build` under the device's error scopes, which are this thread's, so that what it does
/// wrong is returned and not logged.
fn scoped<T>(device: &wgpu::Device, build: impl FnOnce() -> T) -> Result<T, String> {
    let scopes = [
        device.push_error_scope(wgpu::ErrorFilter::Validation),
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory),
        device.push_error_scope(wgpu::ErrorFilter::Internal),
    ];
    let out = build();
    let mut problem = None;
    // Popped in the reverse order of the pushes.
    for scope in scopes.into_iter().rev() {
        if let Some(error) = pollster::block_on(scope.pop()) {
            problem = Some(error.to_string());
        }
    }
    problem.map_or(Ok(out), Err)
}

/// The uniform block `Params` of the shader, as words.
fn world_words(n: &Numbers, pages_along: u32, ice_tiles: u32) -> Vec<u32> {
    let mut words = vec![n.log2_size, n.arc, n.sea_128, n.cell_shift];
    let salt = |salt: u64| [salt as u32, (salt >> 32) as u32, 0, 0];
    words.extend(n.detail_salts.into_iter().flat_map(salt));
    words.extend(n.warp_salts.into_iter().flatten().flat_map(salt));
    for k in 0..5 {
        words.extend([n.warp_amplitudes[k], n.ridge_amplitudes[k], 0, 0].map(|v| v as u32));
    }
    words.extend([
        n.slope_factor,
        n.radius_256 as u32,
        n.radius_half as u32,
        pages_along,
    ]);
    words.extend(n.limits.map(|v| v as u32));
    words.extend(n.ridge_salts.into_iter().flatten().flat_map(salt));
    words.extend([n.stretch[0] as u32, n.stretch[1] as u32, ice_tiles, 0]);
    words
}

impl Pass {
    /// Storage buffers the shader binds: what every device has at least.
    pub const STORAGE_BUFFERS: u32 = 8;

    /// The passes on `device` for the Planet of `maker`, with `slots` pages of its map at a time.
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        maker: &HeightMaker<'_>,
        slots: usize,
    ) -> Result<Pass, String> {
        let limits = device.limits();
        if limits.max_storage_buffers_per_shader_stage < Self::STORAGE_BUFFERS {
            return Err("the device binds too few storage buffers".to_string());
        }
        scoped(device, || Self::build(device, queue, maker, slots))
    }

    fn build(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        maker: &HeightMaker<'_>,
        slots: usize,
    ) -> Pass {
        use wgpu::BufferUsages as Usage;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("tile heights"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let entries: Vec<wgpu::BindGroupLayoutEntry> = (0..10)
            .map(|binding| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::COMPUTE,
                ty: wgpu::BindingType::Buffer {
                    ty: match binding {
                        0 | 1 => wgpu::BufferBindingType::Uniform,
                        _ => wgpu::BufferBindingType::Storage {
                            read_only: !matches!(binding, 5 | 6 | 9),
                        },
                    },
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("tile heights"),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("tile heights"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };

        let glaciers = maker.glaciers();
        let pages_along = maker.pages_along();
        let words = world_words(&maker.numbers(), pages_along, glaciers.tiles_along);
        let world = buffer(
            device,
            "heights world",
            4 * words.len() as u64,
            Usage::UNIFORM | Usage::COPY_DST,
        );
        queue.write_buffer(&world, 0, bytemuck::cast_slice(&words));
        let glacier = buffer(
            device,
            "heights glaciers",
            4 * glaciers.words.len() as u64,
            Usage::STORAGE | Usage::COPY_DST,
        );
        queue.write_buffer(&glacier, 0, bytemuck::cast_slice(&glaciers.words));

        let pages = 6 * (pages_along * pages_along) as usize;
        let slots = slots.min(pages);
        let timer = device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
            .then(|| Timer {
                set: device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: Some("tile heights"),
                    ty: wgpu::QueryType::Timestamp,
                    count: 2,
                }),
                resolve: buffer(
                    device,
                    "heights times",
                    16,
                    Usage::QUERY_RESOLVE | Usage::COPY_SRC,
                ),
            });
        let fill = Usage::STORAGE | Usage::COPY_DST;
        Pass {
            device: device.clone(),
            queue: queue.clone(),
            corners_pipeline: pipeline("ridge_corners"),
            heights_pipeline: pipeline("heights"),
            layout,
            world,
            batch: buffer(
                device,
                "heights batch",
                16,
                Usage::UNIFORM | Usage::COPY_DST,
            ),
            pool: buffer(device, "heights pages", slots as u64 * PAGE_BYTES, fill),
            page_table: buffer(device, "heights page table", 4 * pages as u64, fill),
            glacier,
            pages: Residency::new(pages, slots),
            work: Grow::new(device, "heights tiles", fill),
            strata: Grow::new(device, "heights strata", fill),
            out: Grow::new(device, "heights", Usage::STORAGE | Usage::COPY_SRC),
            corners: Grow::new(device, "heights corners", Usage::STORAGE),
            status: Grow::new(
                device,
                "heights status",
                Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST,
            ),
            spare: Vec::new(),
            give_up: GIVE_UP,
            #[cfg(test)]
            hung: false,
            patience: Patience::default(),
            done_at: Instant::now(),
            timer,
        }
    }

    /// Pages of the map the GPU holds at a time.
    pub fn slots(&self) -> usize {
        self.pages.slots()
    }

    /// Makes `keys` in one submission and waits for it: [`Pass::submit`] and [`Pass::collect`].
    pub fn run(
        &mut self,
        maker: &HeightMaker<'_>,
        keys: &[TileKey],
        pages: &[u32],
        threads: usize,
    ) -> Result<Ran, String> {
        if keys.is_empty() {
            return Ok(Ran {
                tiles: Vec::new(),
                gpu_ms: 0.0,
            });
        }
        let mut flight = self.submit(maker, keys, pages, threads)?;
        loop {
            if let Some(ran) = self.collect(&mut flight, threads)? {
                return Ok(ran);
            }
            std::thread::sleep(Duration::from_micros(100));
        }
    }

    /// Hands `keys` to the GPU as one submission, without waiting for it. `pages` is every page
    /// they read, no page twice.
    ///
    /// The batch must fit: at least one tile, at most [`MOST_TILES`] tiles and [`Pass::slots`]
    /// pages. Batches are made in the order they are handed in.
    pub fn submit(
        &mut self,
        maker: &HeightMaker<'_>,
        keys: &[TileKey],
        pages: &[u32],
        threads: usize,
    ) -> Result<Flight, String> {
        assert!(!keys.is_empty() && keys.len() <= MOST_TILES);
        let device = self.device.clone();
        let mut staging = self.spare.pop().unwrap_or_else(|| {
            let usage = wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST;
            Grow::new(&device, "heights read back", usage)
        });
        let submitted = scoped(&device, || {
            self.encode(&mut staging, maker, keys, pages, threads)
        })??;
        let (sender, done) = mpsc::channel();
        let mapped = staging.buffer.clone();
        mapped.map_async(wgpu::MapMode::Read, .., move |result| {
            // Nobody listens once the pass has given up.
            let _ = sender.send(result);
        });
        Ok(Flight {
            staging,
            done,
            submitted,
            tiles: keys.len(),
        })
    }

    /// What `flight` gave, or `None` while the GPU is still at it. It never blocks: the frame
    /// thread submits to the same device. Once it has given something, the flight is over.
    pub fn collect(&mut self, flight: &mut Flight, threads: usize) -> Result<Option<Ran>, String> {
        self.device
            .poll(wgpu::PollType::Poll)
            .map_err(|e| format!("the device did not answer: {e}"))?;
        let read_back = flight.done.try_recv();
        #[cfg(test)]
        let read_back = if self.hung {
            Err(mpsc::TryRecvError::Empty)
        } else {
            read_back
        };
        match read_back {
            Ok(result) => {
                result.map_err(|e| format!("the heights could not be read back: {e}"))?;
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err("the read back was dropped".to_string());
            }
            Err(mpsc::TryRecvError::Empty) if self.patience.over(self.give_up) => {
                return Err("the GPU did not finish in time".to_string());
            }
            Err(mpsc::TryRecvError::Empty) => return Ok(None),
        }
        let count = flight.tiles;
        let out_bytes = count as u64 * TILE_BYTES;
        let status_bytes = count as u64 * 4;
        let range = flight
            .staging
            .buffer
            .get_mapped_range(..)
            .map_err(|e| format!("the heights could not be read back: {e}"))?;
        let bytes: &[u8] = &range;
        let times_at = (out_bytes + status_bytes).next_multiple_of(8) as usize;
        let gpu_ms = match &self.timer {
            Some(_) => {
                let stamp = |k: usize| {
                    let at = times_at + 8 * k;
                    u64::from_le_bytes(bytes[at..at + 8].try_into().expect("8 bytes"))
                };
                crate::timing::ticks_to_ms(stamp(0), stamp(1), self.queue.get_timestamp_period())
            }
            None => None,
        }
        // Without timestamps: since the batch before was done, if that is later.
        .unwrap_or_else(|| flight.submitted.max(self.done_at).elapsed().as_secs_f64() * 1000.0);
        self.done_at = Instant::now();
        self.patience.start_again();
        let lacking: &[u8] = &bytes[out_bytes as usize..][..status_bytes as usize];
        let numbered: Vec<usize> = (0..count).collect();
        let tiles = machine::par_map(&numbered, 4, threads, |&n| {
            if lacking[4 * n..4 * n + 4] != [0; 4] {
                return None;
            }
            let words = &bytes[n * TILE_BYTES as usize..][..TILE_BYTES as usize];
            let mut tile = TileHeights {
                ground: vec![0; POINTS],
                ice: vec![NO_ICE; POINTS],
            };
            for (point, pair) in words.as_chunks::<8>().0.iter().enumerate() {
                let word = |k: usize| i32::from_le_bytes(std::array::from_fn(|b| pair[4 * k + b]));
                tile.ground[point] = word(0);
                tile.ice[point] = word(1);
            }
            Some(tile)
        });
        drop(range);
        flight.staging.buffer.unmap();
        let usage = flight.staging.usage;
        let empty = Grow::new(&self.device, "heights read back", usage);
        self.spare
            .push(std::mem::replace(&mut flight.staging, empty));
        Ok(Some(Ran { tiles, gpu_ms }))
    }

    /// Uploads what the batch reads, and submits its passes, which copy the result to
    /// `staging`. Returns when.
    fn encode(
        &mut self,
        staging: &mut Grow,
        maker: &HeightMaker<'_>,
        keys: &[TileKey],
        pages: &[u32],
        threads: usize,
    ) -> Result<Instant, String> {
        let out_bytes = keys.len() as u64 * TILE_BYTES;
        let status_bytes = keys.len() as u64 * 4;
        let times_at = (out_bytes + status_bytes).next_multiple_of(8);
        staging.at_least(&self.device, times_at + 16);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("tile heights"),
            });
        let set = self.timer.as_ref().map(|timer| timer.set.clone());
        let timing = set.as_ref().map(|set| Timing { set, end: true });
        self.record(&mut encoder, maker, keys, pages, threads, timing)?;
        let staging = &staging.buffer;
        encoder.copy_buffer_to_buffer(&self.out.buffer, 0, staging, 0, out_bytes);
        encoder.copy_buffer_to_buffer(&self.status.buffer, 0, staging, out_bytes, status_bytes);
        if let Some(timer) = &self.timer {
            encoder.resolve_query_set(&timer.set, 0..2, &timer.resolve, 0);
            encoder.copy_buffer_to_buffer(&timer.resolve, 0, staging, times_at, 16);
        }
        self.queue.submit([encoder.finish()]);
        Ok(Instant::now())
    }

    /// The heights of the last recorded batch: (ground, ice) a point, tile by tile.
    pub fn heights(&self) -> &wgpu::Buffer {
        &self.out.buffer
    }

    /// A word a tile of the last recorded batch: not 0 where the CPU must make the tile.
    pub fn status(&self) -> &wgpu::Buffer {
        &self.status.buffer
    }

    /// GPU bytes of the pass's buffers, but for the read backs of batches in flight.
    pub fn bytes(&self) -> u64 {
        let fixed = [
            &self.world,
            &self.batch,
            &self.pool,
            &self.page_table,
            &self.glacier,
        ];
        let grown = [
            &self.work,
            &self.strata,
            &self.out,
            &self.corners,
            &self.status,
        ];
        (fixed.into_iter())
            .chain(
                grown
                    .into_iter()
                    .chain(&self.spare)
                    .map(|grow| &grow.buffer),
            )
            .map(wgpu::Buffer::size)
            .sum()
    }

    /// Records into `encoder` the passes that make `keys`, for work later in the same encoder
    /// (the brick fill, #562) to read [`Pass::heights`] and [`Pass::status`]. The limits are
    /// [`Pass::submit`]'s, and `encoder` must be submitted before the next call.
    pub fn record(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        maker: &HeightMaker<'_>,
        keys: &[TileKey],
        pages: &[u32],
        threads: usize,
        timing: Option<Timing<'_>>,
    ) -> Result<(), String> {
        assert!(!keys.is_empty() && keys.len() <= MOST_TILES);
        let batch = maker.batch(keys, threads);
        if batch.corners > MOST_CORNERS {
            return Err(format!("{} ridged corners in one batch", batch.corners));
        }
        let uploads = self.pages.take(pages);
        let packed = machine::par_map(&uploads, 1, threads, |&(page, _)| {
            let mut words = vec![0; PAGE_TEXELS];
            maker.page(page, &mut words);
            words
        });
        for (&(_, slot), words) in uploads.iter().zip(&packed) {
            let at = u64::from(slot) * PAGE_BYTES;
            self.queue
                .write_buffer(&self.pool, at, bytemuck::cast_slice(words));
        }
        if !uploads.is_empty() {
            let table = bytemuck::cast_slice(self.pages.table());
            self.queue.write_buffer(&self.page_table, 0, table);
        }

        let device = &self.device;
        let work: Vec<i32> = (batch.tiles.iter().copied())
            .chain(batch.boxes.iter().flatten().copied())
            .flatten()
            .collect();
        let work_buffer = self.work.at_least(device, 4 * work.len() as u64);
        self.queue
            .write_buffer(work_buffer, 0, bytemuck::cast_slice(&work));
        let beds = maker.beds();
        let strata = self
            .strata
            .at_least(device, 4 * (beds.len() + batch.cells.len()) as u64);
        self.queue
            .write_buffer(strata, 0, bytemuck::cast_slice(beds));
        self.queue.write_buffer(
            strata,
            4 * beds.len() as u64,
            bytemuck::cast_slice(&batch.cells),
        );
        let numbers = [keys.len() as u32, beds.len() as u32, batch.corners, 0];
        self.queue
            .write_buffer(&self.batch, 0, bytemuck::cast_slice(&numbers));

        self.out.at_least(device, keys.len() as u64 * TILE_BYTES);
        self.status.at_least(device, keys.len() as u64 * 4);
        self.corners.at_least(device, 8 * u64::from(batch.corners));

        let buffers = [
            &self.world,
            &self.batch,
            &self.work.buffer,
            &self.pool,
            &self.page_table,
            &self.out.buffer,
            &self.corners.buffer,
            &self.glacier,
            &self.strata.buffer,
            &self.status.buffer,
        ];
        let entries: Vec<wgpu::BindGroupEntry<'_>> = (0..)
            .zip(buffers)
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("tile heights"),
            layout: &self.layout,
            entries: &entries,
        });
        encoder.clear_buffer(&self.status.buffer, 0, None);
        let writes = |first: bool, last: bool| {
            timing.as_ref().and_then(|timing| {
                let last = last && timing.end;
                (first || last).then(|| wgpu::ComputePassTimestampWrites {
                    query_set: timing.set,
                    beginning_of_pass_write_index: first.then_some(0),
                    end_of_pass_write_index: last.then_some(1),
                })
            })
        };
        let corner_groups = batch.corners.div_ceil(64);
        if corner_groups > 0 {
            // Neither pass is a pass of the frame, so both are "untimed" to the frame's `Profiler`
            // only: the services that record them submit on their own threads, where that cannot
            // be, and measure the GPU time of these passes with timestamps of their own.
            let descriptor = wgpu::ComputePassDescriptor {
                label: Some("ridged corners"),
                timestamp_writes: writes(true, false),
            };
            let mut pass = encoder.begin_compute_pass(&descriptor); // untimed
            pass.set_pipeline(&self.corners_pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(corner_groups, 1, 1);
        }
        {
            let descriptor = wgpu::ComputePassDescriptor {
                label: Some("tile heights"),
                timestamp_writes: writes(corner_groups == 0, true),
            };
            let mut pass = encoder.begin_compute_pass(&descriptor); // untimed
            pass.set_pipeline(&self.heights_pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(keys.len() as u32 * (POINTS as u32 / 64), 1, 1);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pages_longest_not_needed_make_room() {
        let mut pages = Residency::new(10, 3);
        assert_eq!(pages.take(&[5, 6]), [(5, 0), (6, 1)]);
        assert_eq!(pages.take(&[6, 7]), [(7, 2)]);
        // 5 was needed longest ago; 6 and 7 are needed now.
        assert_eq!(pages.take(&[6, 7, 8]), [(8, 0)]);
        assert_eq!(pages.table()[5], NO_PAGE);
        assert_eq!(pages.table()[8], 0);
        assert_eq!(pages.take(&[8]), []);
    }
}
