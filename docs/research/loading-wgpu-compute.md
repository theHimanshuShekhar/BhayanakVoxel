# Heavy compute beside drawing in wgpu (#556)

Research for the loading map (#551), 2026-12-25. No code was built or run; every number is quoted
from a source or calculated from one, and nothing was measured for this note.

Each claim is marked **[S]** (a source states it), **[C]** (calculated here) or **[I]** (inferred,
not proven).

## Answer

wgpu 30.0.1, the version we pin, can do GPU generation today, on **one queue**: compute passes,
indirect dispatch, atomics, 64-bit integers, subgroups, writing into the buffers the tracer reads,
and BLAS builds from GPU-made boxes (we already do the last). It cannot run generation *beside*
drawing. There is no second queue, and its Vulkan backend makes each submission wait for the one
before it, so **every millisecond of generation is a millisecond in front of some frame**. Frames
stay smooth only if generation is cut into small pieces under a per-frame GPU time budget.

For us:

1. **Plan for slicing on the one queue**, on both machines. Size dispatches and the per-frame budget
   from GPU timestamps, as the Reference view already does.
2. **A real async compute queue needs raw Vulkan** and a second set of pipelines. wgpu 31 does not
   add it. Do not build it until slicing has been measured and found short.
3. **Nothing needs DirectX 12.** We ship Vulkan only (ADR 0001).
4. **GPU-made geometry needs its primitive count on the CPU** before the BLAS build. Either read the
   counts back (late by a frame or more) or pad to a fixed count with inactive boxes.
5. **The low-end GTX 1650 has no ray queries**, so it has no acceleration structures to build; its
   share is generation only.

## Where we are today

- `wgpu = "=30.0.1"`, Vulkan only ([Cargo.toml](../../Cargo.toml),
  [`create_instance`](../../crates/render/src/lib.rs)). **[S]**
- We ask for timestamps and, for the hardware tracer, `EXPERIMENTAL_RAY_QUERY`; we take the
  adapter's limits. We ask for no 64-bit, subgroup or atomic features
  ([`DeviceRequest`](../../crates/render/src/lib.rs)). **[S]**
- The CPU scene thread owns the scene. It sends patches, which go through a staging belt as buffer
  copies and one submit ([`tracer.rs`](../../crates/render/src/tracer.rs), `update_scene`). **[S]**
- The hardware tracer's boxes are made by a compute shader into a pool buffer, and the BLASes are
  built from that buffer, with the TLAS, on the same queue ahead of the frame
  ([`hw.rs`](../../crates/render/src/hw.rs),
  [`hw_boxes.wgsl`](../../crates/render/src/shaders/hw_boxes.wgsl)). The CPU supplies each BLAS's
  box count. **[S]**

## 1. A second or async compute queue

**Not in wgpu 30 or 31.**

- wgpu-hal opens exactly one queue, on queue family 0 (`let family_index = 0; //TODO`)
  ([vulkan/adapter.rs, `open_with_callback`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs#L2995)).
  **[S]** DX12 creates one direct queue
  ([dx12/adapter.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/dx12/adapter.rs#L1069)).
  **[S]**
- Multi-queue is open work: [#1066](https://github.com/gfx-rs/wgpu/issues/1066) and the design RFC
  [#8844](https://github.com/gfx-rs/wgpu/issues/8844) (unsafe, native only). **[S]**
- v31.0.0 (2026-12-04) does not add it
  ([changelog](https://github.com/gfx-rs/wgpu/blob/v31.0.1/CHANGELOG.md)). Merged after it, not yet
  released, [#11343](https://github.com/gfx-rs/wgpu/pull/11343) lets wgpu *report* queue families
  and lets wgpu-hal open a device on a chosen one. Its author says wgpu would still record invalid
  Vulkan on a queue without graphics, so it is only a first step. **[S]**

**The one queue is also strictly serial.** wgpu-hal chains every submission to the one before with a
semaphore, waited at `TOP_OF_PIPE`
([vulkan/mod.rs, `submit`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/mod.rs#L1430)),
and its comment promises that the first submission finishes on the GPU before the second begins. **[S]**
Vulkan includes all later stages in a destination stage mask
([synchronization](https://registry.khronos.org/vulkan/specs/latest/html/chapters/synchronization.html#synchronization-pipeline-stages-order)).
**[S]** So a generation submit made before a frame's submit delays that frame by the whole of its
GPU time. Submitting from another thread changes nothing on the GPU. **[I]**

Inside one submission, wgpu puts a barrier between two uses of a read-write storage buffer, because
`STORAGE_READ_WRITE` is not one of the "ordered" usages that may skip one
([track/mod.rs, `skip_barrier`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-core/src/track/mod.rs),
[`get_ordered_buffer_usages`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs#L3239)).
**[S]** Dispatches that write the same buffer therefore run one after another. **[I]** Do the fan-out
inside one dispatch, not across many. **[I]**

**What an async queue would buy.** NVIDIA's
[async compute advice](https://developer.nvidia.com/blog/advanced-api-performance-async-compute-and-overlap/):
overlap fills unused datapaths; do not overlap work that is heavy on VRAM throughput or on the ray
tracing cores; avoid long async work unless it finishes well before the graphics queue depends on
it; acceleration structure builds move to the async queue easily. **[S]** Our tracer and a generator
both lean on memory and compute, so the gain is unknown until measured. **[I]**

## 2. Slicing long work so frames never stall

There is no preemption control or queue priority in wgpu. The only lever is the size of the work in
front of a frame. **[I]**

- Cut generation into dispatches of bounded worst-case cost. Put a few in each frame's work, up to a
  GPU time budget. **[I]**
- Measure with timestamp queries. We already read them back without stalling
  ([`profiler.rs`](../../crates/render/src/profiler.rs)), and
  [`batch.rs`](../../crates/render/src/batch.rs) already sizes Reference dispatches this way: a
  millisecond budget, slow to rise, quick to drop, with a fallback when the timers lie. **[S]**
- The arithmetic of a budget: at 60 frames a second, a budget of *b* ms a frame gives generation
  60 × *b* ms of GPU time each second. With *b* = 4 that is 1.2 s of GPU time in the 5 s target and
  7.2 s in the 30 s target (60 × 30 × 4 ms). **[C]** Whether a load may spend more than that, at a
  lower frame rate, is a choice for you; see the last section.
- Recording and submitting also cost CPU time on whichever thread does it. An open report has
  `CommandBuffer::finish` slowing a render thread while another thread loads
  ([#11158](https://github.com/gfx-rs/wgpu/issues/11158)). **[S]** Measure ours. **[I]**

## 3. Timeouts on Windows

- Windows' GPU scheduler tries to preempt a task that runs too long. If the GPU cannot finish or
  preempt it within `TdrDelay`, **2 seconds by default**, the driver is reset and video memory is
  purged; the application must re-create its device and everything on it
  ([TDR](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/timeout-detection-and-recovery),
  [keys](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/tdr-registry-keys)).
  **[S]**
- The sixth hang within a minute bug-checks the machine by default (same page). **[S]**
- wgpu reports this through the device-lost callback, which we already watch
  ([`fallback.rs`](../../crates/render/src/fallback.rs)). **[S]**
- A frame-sized budget is a hundred times under the limit (16.7 ms against 2000 ms). **[C]** The risk
  is one dispatch whose cost is not bounded (a loop over a deep tree, a whole region at once), on the
  slowest card. Bound each dispatch by its worst case, as `batch.rs` does with a margin. **[I]**

## 4. Reading results back

- Copy into a `MAP_READ` buffer, call `map_async`, and poll. The callback runs on the thread that
  first polls or submits after the GPU work is done
  ([`Queue::on_submitted_work_done`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu/src/api/queue.rs#L300)
  documents the rule). **[S]** `map_buffer_on_submit` and `on_submitted_work_done` are the other
  forms. **[S]**
- Such a buffer goes in host-visible, host-cached memory (`GpuToCpu` in
  [wgpu-hal](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/device.rs), and
  [our gpu-allocator](../../third_party/gpu-allocator/src/vulkan/mod.rs)). **[S]**
- **Delay:** our timestamps arrive "a frame or two" after the frame
  ([`profiler.rs`](../../crates/render/src/profiler.rs)). **[S]** Expect the same for generation
  results: the GPU finishing, plus the wait until someone next polls. **[I]** A blocking
  `PollType::Wait` belongs only on a thread that can afford it, never the frame thread
  ([earlier note](scheduling-and-upload.md)). **[S]**
- I found no source for readback bandwidth on either card. It needs a measurement.

## 5. Indirect dispatch

- `dispatch_workgroups_indirect` works. **[S]**
- By default, release builds included, wgpu-core runs its own small compute dispatch before each
  indirect one to check the counts
  ([`InstanceFlags::VALIDATION_INDIRECT_CALL`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/instance.rs),
  [indirect_validation/dispatch.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-core/src/indirect_validation/dispatch.rs),
  [command/compute.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-core/src/command/compute.rs#L1081)).
  **[S]** We do not clear the flag. **[S]** Its cost is not measured; many tiny indirect dispatches
  are the wrong shape. **[I]**
- There is no multi-dispatch-indirect or GPU-side dispatch count for compute in wgpu's API. **[S]**
- One dispatch is at most 65,535 workgroups per dimension here: wgpu takes the least of the three
  Vulkan counts. **[S]** At a workgroup of 64 that is 65,535 × 64 = 4,194,240 invocations in one
  dimension. **[C]**

## 6. Atomics and compaction

- 32-bit atomics are in WGSL and naga (`atomicAdd`, `atomicCompareExchangeWeak`, …). 64-bit atomics
  are native-only features, `SHADER_INT64_ATOMIC_MIN_MAX` and `_ALL_OPS`
  ([features.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs#L1182)). **[S]**
  Both reference cards report `shaderBufferInt64Atomics`. **[S]**
- **An atomic append counter is not allowed for us**: the order of its output changes from run to
  run, and our rules ban atomics that hand out ids (ADR 0003,
  [AGENTS.md](../../AGENTS.md)). **[S]**
- Compact by count, prefix sum, write. `hw_boxes.wgsl` already does this in workgroup memory, with no
  atomics and no subgroups. **[S]** Across more than one workgroup it needs a second level of scan in
  a second dispatch. **[I]**

## 7. 64-bit integers

- `Features::SHADER_INT64` gives `i64` and `u64` on Vulkan, DX12 (DXC only) and Metal
  ([features.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs#L1125)). **[S]**
- `shaderInt64` is true on the
  [GTX 1650](https://vulkan.gpuinfo.org/displayreport.php?id=27262) (driver 546.65) and the
  [RTX 4090](https://vulkan.gpuinfo.org/displayreport.php?id=26220) (driver 546.29). **[S]**
- We would have to request the feature. **[S]** How fast it is compared with 32-bit I did not find
  from a primary source; measure before relying on it. Whether results match the CPU is #553's
  question.

## 8. Subgroups

- `Features::SUBGROUP` (and `SUBGROUP_BARRIER` on Vulkan and Metal) give the built-ins, including
  exclusive scans
  ([features.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs#L1142),
  [naga](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/front/wgsl/parse/conv.rs#L386)). **[S]**
- Both cards report a subgroup size of exactly 32 (reports above). **[S]**
- wgpu 30 offers no way to require a subgroup size; v31 adds a feature for it on Metal only. **[S]**
  Other cards use other sizes, so a shader must give the same output at any size. **[I]**

## 9. Buffer sizes and binding limits

Limits from the Vulkan reports above and from
[our PC hardware note, §9](pc-hardware-2026-12-16.md), which works out what wgpu 30 makes of them:

| Limit, Windows, Vulkan | GTX 1650 | RTX 4090 |
|---|---|---|
| Largest storage binding in wgpu | 2 GiB − 1 **[C]** | 2 GiB − 1 **[C]** |
| Largest buffer in wgpu | 4 GiB − 2 MiB **[C]** | 4 GiB − 2 MiB **[C]** |
| Storage buffers per shader stage | 1,048,576 **[S]** | 1,048,576 **[S]** |
| Workgroup memory | 49,152 bytes **[S]** | 49,152 bytes **[S]** |
| Invocations per workgroup | 1,024 **[S]** | 1,024 **[S]** |
| Subgroup size | 32 **[S]** | 32 **[S]** |
| `shaderInt64` | yes **[S]** | yes **[S]** |
| Primitives per BLAS / instances per TLAS | no ray queries **[S]** | 536,870,911 / 16,777,215 **[S]** |

These are API limits. Video memory is the real bound, 4 GB on the low-end card: see
`machine::Profile::scene_budget`. Our bricks are already paged into buffers of at most 1 GiB
([`paging.rs`](../../crates/render/src/paging.rs)), so a generator that writes bricks must address
pages the same way the tracer does. **[I]**

## 10. Writing straight into the tracer's buffers

**Possible as is.**

- The scene buffers are already `STORAGE` buffers ([`tracer.rs`](../../crates/render/src/tracer.rs),
  `STORAGE_USAGE`). A generator binds them read-write in its own bind group; wgpu places the barriers
  between that pass and the tracer's reads. **[S]**
- wgpu tracks a buffer as a whole. Within one dispatch a buffer cannot be both read-only and
  read-write ([track/mod.rs, `invalid_resource_state`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-core/src/track/mod.rs)).
  **[S]**
- Because submissions are serial, a frame never sees half a submission's writes. It can see a half
  of a job split over several submissions, so publish (the table entry that makes a brick visible)
  last. **[I]**
- The hard part is ownership, not wgpu: the CPU scene is the source of truth and owns every offset
  (ADR 0006). GPU-made bricks need either offsets the CPU hands out beforehand or a deterministic
  allocator on the GPU, and collision and Edits need them on the CPU or made again there. **[I]**

## 11. Acceleration structures for GPU-made geometry

**Possible as is, with a CPU-known count.**

- A BLAS may take its boxes from any buffer with `BLAS_INPUT`, written by compute. Stride at least 24
  and a multiple of 8. **[S]** We do this now. **[S]**
- The count in each build is a number on the CPU, at most the BLAS's declared count
  ([command/ray_tracing.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-core/src/command/ray_tracing.rs#L979)).
  wgpu has no indirect build: wgpu-hal calls only `vkCmdBuildAccelerationStructuresKHR`. **[S]**
- Raw Vulkan would not help on NVIDIA: `accelerationStructureIndirectBuild` is **false** on the
  [RTX 4090](https://vulkan.gpuinfo.org/displayreport.php?id=26220). **[S]**
- **Way round it:** build with a fixed upper count and make the unused slots *inactive*. An AABB
  whose minimum X is NaN is inactive: no ray sees it, and implementations should not let it slow
  traversal much
  ([inactive primitives](https://registry.khronos.org/vulkan/specs/latest/html/chapters/accelstructures.html#acceleration-structure-inactive-prims)).
  A change between active and inactive needs a full build, which is the only kind we do. **[S]** Its
  cost in build time and BLAS memory is not stated, so measure it against reading the count back.
  **[I]**
- Compaction exists (`Blas::prepare_compaction_async`, `Queue::compact_blas`); we do not use it. **[S]**
- TLAS instances are written from the CPU (`TlasInstance`). **[S]**
- The GTX 1650 [report](https://vulkan.gpuinfo.org/displayreport.php?id=27262) lists neither
  `VK_KHR_acceleration_structure` nor `VK_KHR_ray_query`. **[S]**

## Verdict

**Possible as is (wgpu 30.0.1):**

- GPU generation in compute passes on the one queue, sliced under a per-frame time budget.
- Indirect dispatch; 32-bit atomics; prefix-sum compaction in a fixed order.
- 64-bit integers and atomics, and subgroups, by requesting the features.
- Writing into the tracer's buffers with no copy.
- Reading counts or bricks back without stalling, a frame or more late.
- BLAS builds from GPU-made boxes, with the count known on the CPU or padded with inactive boxes.

**Needs raw Vulkan (no DirectX 12, which we do not ship):**

- A second queue. The route: `Adapter::as_hal`, `open_with_callback` to add a queue at device
  creation, then `create_device_from_hal`
  ([hal](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs#L2995)). Both
  cards have a compute family without graphics (8 queues on each), and family 0 has 16 queues (the
  same reports). **[S]** wgpu records only on the queue it was given, so the second queue needs its
  own pipelines, descriptor sets, command buffers and fences, written with `ash`. Its
  `add_signal_semaphore` and `add_wait_semaphore` can order it against wgpu's submits. **[S]**
- wgpu creates buffers with `VK_SHARING_MODE_EXCLUSIVE`
  ([device.rs, `create_buffer`](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/device.rs#L996)).
  **[S]** Sharing one with another family means an ownership transfer wgpu will not record, or making
  the buffer ourselves as concurrent and importing it with `create_buffer_from_hal`. **[I]** wgpu's
  state tracking would not see the second queue's writes; that safety would be ours. **[I]**
- Queues of one family generally share one hardware queue, a wgpu maintainer notes in
  [#8844](https://github.com/gfx-rs/wgpu/issues/8844), so the separate compute family is the one to
  try. **[S]** Vulkan does not promise that two queues run at the same time. **[I]**

**Not possible:**

- A second or async queue through wgpu's safe API, in 30.0.1 or 31.0.1.
- A frame running ahead of generation work already submitted on wgpu's queue.
- A GPU-driven primitive count for a BLAS build on the NVIDIA cards.
- A required subgroup size through wgpu on Vulkan.
- A single dispatch longer than the Windows timeout, safely.
- Ray queries or BLAS builds on the GTX 1650.

## Should we upgrade?

Not for this. v31.0.0 has nothing on queues for us. It does sub-allocate transient buffers and
acceleration structure scratch from a separate pool
([#10232](https://github.com/gfx-rs/wgpu/pull/10232)), which touches the allocation stall we work
round in `hw.rs` (#236), and it changes APIs we use (`Queue::submit` returns an `Option`,
`TlasInstance::new` takes new arguments)
([changelog](https://github.com/gfx-rs/wgpu/blob/v31.0.1/CHANGELOG.md)). **[S]** egui-wgpu must move
with wgpu, and each upgrade is its own task (ADR 0001). **[S]**

## Not found, or not measured

- What a generation dispatch costs on either card, and how much a frame-time budget moves the 5 s and
  30 s targets.
- Readback bandwidth and delay under load.
- The cost of wgpu's indirect-dispatch check.
- The speed of 64-bit integer work on these cards.
- Build time and memory of BLASes padded with inactive boxes.
- How much a second queue would overlap with our tracer.

## For you to decide

How much of each frame a load may take. A fixed small budget keeps 60 frames a second and gives
generation little GPU time (1.2 s of it in 5 s at 4 ms a frame). A larger budget, or a lower frame
rate while the near ground is still loading, reaches the 5 s target sooner. It is worth choosing
after the dispatch costs are measured.
