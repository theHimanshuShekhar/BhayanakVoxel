# Cheaper rays on the 4090 and on built-in GPUs (2027-01-01)

Resolves [issue #817](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/817), part of [map #812](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/812). It builds on [voxel-path-tracing.md](voxel-path-tracing.md) and [grain-free-close-shots.md](grain-free-close-shots.md).

Words used here:

- **Ray query:** hardware ray tracing called from inside an ordinary compute shader. We use it.
- **Ray pipeline:** the other way to call the same hardware, with separate shaders that the driver schedules.
- **Box (AABB):** what our hardware structure holds, one around the filled part of each 8×8×8 brick of Voxels. A ray that touches a box stops the hardware and runs our code.
- **Compute tracer:** our own ray walk in a shader, with no ray hardware.
- **DDA:** stepping a ray through a grid, one cell at a time.

## Short answer

1. **Our own software stack probably costs more than any missing hardware feature.** Two things are cheap to test. First, wgpu adds safety checks to every shader, including a counter on every loop and extra state around every ray query. Other projects measured real gains by turning them off. Second, our version of naga (wgpu's shader translator) has a bug in the ray query call that keeps a hit. wgpu 31 fixes it.
2. **The newer hardware features mostly do not fit us.** Opacity micromaps and cluster structures work on triangles, not boxes. Shader execution reordering needs ray pipelines, which wgpu 30 does not expose. Sorting rays costs more than it saves with ray hardware, in the best study we found.
3. **The built-in GPU we measure against has no ray hardware.** The dev box GPU is an AMD Renoir (Vega). Mesa's driver offers ray queries only [from RDNA2 on](https://gitlab.freedesktop.org/mesa/mesa/-/raw/main/docs/features.txt), and `vulkaninfo` on the dev box lists no ray query for it. For that class, only compute tracer work counts. The laptop's 880M/890M (RDNA3.5) does have ray queries.
4. **Caves are slow mainly because one cave sample is many rays, not because a ray is long.** This is our reading of the code, not a measurement. [#822](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/822) should count it before we pick a fix.

## Ranked shortlist

"Gain" is what others measured, or our estimate. None of it is measured on our code. Each trial must keep the goldens and the FLIP score (our picture-error measure, at most 0.05 against the Reference).

### 4090 (hardware ray queries)

| # | Method | Gain we can point to | Smallest trial |
|---|--------|----------------------|----------------|
| 1 | Fix naga's committed-hit bug (wgpu 31, or patch naga) | Unmeasured. Correct in any case. | Patch the one line in a scratch copy of naga. Count box candidates per ray and time the bounce pass in a cave, before and after. |
| 2 | Turn off ray query tracking and loop bounding for the trace modules | RTX 2060: [4.54 to 2.71 ms](https://github.com/MatthewLacerda2/rusty/issues/3278) (tracking only). Apple M4 Pro: [0.84 and 0.46 ms of 12.0 ms](https://github.com/gariasf/praxis/issues/873) | Build the primary, sun and bounce modules with `create_shader_module_trusted`, one check at a time. Time the bench flight. |
| 3 | Keep the brick's address in its box, so a candidate needs no hash lookup | Our idea, unmeasured | Put the brick entry in the box words (or in a side buffer), and time the cave views. |
| 4 | Smaller boxes near the camera (4×4×4 instead of 8×8×8) | RTX 3060 Ti: one box per voxel traced (with ray pipelines) [1.75 to 1.9 times faster](https://link.springer.com/content/pdf/10.1007/978-1-4842-7185-8_37.pdf) than one box per 8×8×8 grid, at about 15 to 20 times the memory | Split level 0 boxes into octants. Record trace time, build time and memory. |
| 5 | Coarser Voxels for bounce rays ([#680](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/680)) | No published measurement found | Bounce rays start one level coarser. Check FLIP and leaks through one-Piece slabs. |
| 6 | Shorten or split the cave walk ([#822](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/822)) | Laine 2013: splitting one large kernel gave [36% to 221%](https://research.nvidia.com/sites/default/files/pubs/2013-07_Megakernels-Considered-Harmful/laine2013hpg_paper.pdf) on an old card with costly materials. Ours are cheap, so expect much less. | First cap the walk at 2, 4 and 8 surfaces and compare picture and time. Split into a ray list only if the counts show idle lanes. |

### Built-in AMD GPU (compute tracer on Renoir)

| # | Method | Gain we can point to | Smallest trial |
|---|--------|----------------------|----------------|
| 1 | Turn off loop bounding for the trace modules | See above. Our DDA is all nested loops. A [severe case went from 10 ms back to 0.1 ms](https://github.com/gfx-rs/wgpu/issues/7698) | Same switch as 4090 trial 2, on the dev box. First check by reading that every loop has a hard bound. |
| 2 | Coarser Voxels for bounce and soft shadow rays (#680) | Our estimate: one level coarser roughly halves the cells a ray crosses | Same trial as 4090 trial 5. |
| 3 | Skip empty 2×2×2 or 4×4×4 blocks inside a brick | Our idea. Related study: [mixed voxel formats](https://arxiv.org/pdf/2410.14128) beat single formats | Count DDA steps per ray first. If Voxel steps dominate, add one 64-bit block mask per brick. |
| 4 | Do not try every detail level for every ray | Our idea, unmeasured | Count the time and steps in levels where the ray finds no region. |
| 5 | Split the bounce pass, with subgroup operations to pack live rays | No isolated measurement found for AMD | Only after the step counts show large differences between neighbouring pixels. |

On a built-in GPU **with** ray queries (780M, 890M), first time our hardware and compute paths against each other. We found no published figure that says which wins. Also try 8×4 thread groups, which [AMD advises](https://gpuopen.com/learn/rdna-performance-guide/) for ray tracing on RDNA (we use 8×8).

## Comparison table

| Method | Measured gain | Card | Scene | Works with our boxes | In wgpu 30 |
|--------|---------------|------|-------|----------------------|------------|
| Reordering (SER), one lighting pass | [4.08 to 3.63 ms; 15.10 to 4.08 ms](https://www.khronos.org/blog/boosting-ray-tracing-performance-with-shader-execution-reordering-introducing-vk-ext-ray-tracing-invocation-reorder) | first not stated; 4070 Ti | Indiana Jones; Black Myth: Wukong | only with ray pipelines | no |
| SER plus opacity micromaps | [16.8 to 10.2 ms](https://www.khronos.org/blog/boosting-ray-tracing-performance-with-shader-execution-reordering-introducing-vk-ext-ray-tracing-invocation-reorder) | 4090 | Alan Wake 2, forest | micromaps: no | no |
| Sorting rays, trace time only | [1.3 to 2.0 times](https://arxiv.org/abs/2506.11273), net loss after sorting cost | 2080 Ti | triangle scenes | yes | yes (our own code) |
| Split kernels with ray query | [15.47 to 13.58 ms](https://arxiv.org/html/2605.27323) | 3060 Ti | one glTF model | yes | yes |
| Split kernels, software tracing | [+36% to +221%](https://research.nvidia.com/sites/default/files/pubs/2013-07_Megakernels-Considered-Harmful/laine2013hpg_paper.pdf) | Tesla K20 | costly materials | yes | yes |
| One box per voxel vs per 8×8×8 | [1.54 vs 2.90 ms; 2.45 vs 4.29 ms](https://link.springer.com/content/pdf/10.1007/978-1-4842-7185-8_37.pdf), 1200×800 | 3060 Ti | 63 thousand and 4.9 million voxels | yes | yes |
| No ray query tracking | [4.54 to 2.71 ms](https://github.com/MatthewLacerda2/rusty/issues/3278), 1920×1080 | 2060 | indoor level | yes | yes (unsafe call) |
| All wgpu checks off | [19.76 to 18.31 ms frame](https://github.com/gariasf/praxis/issues/873), 1440p | M4 Pro (Metal) | town | yes | yes (unsafe call) |
| RADV uses 32-thread waves for ray tracing on RDNA3 | [+1.9%, +14%, +7.6%](https://www.phoronix.com/news/RADV-RT-RDNA3-RDNA4-Wave32) | RX 7900 class (navi31) | three games | driver, Mesa 26.0 | not ours to set |

## Details

### What wgpu 30 offers

- **Ray queries:** yes, as an experimental feature, Vulkan only. We turn it on.
- **Ray pipelines:** naga 30 can already translate them, but the public calls to create and run them [arrive in wgpu 31](https://github.com/gfx-rs/wgpu/blob/v31.0.1/CHANGELOG.md) (released 2026-12-04; we pin 30.0.1).
- **Reordering:** wgpu 31 adds it as experimental, in the ray generation shader of a pipeline only. The [same limit is in Vulkan](https://www.khronos.org/blog/boosting-ray-tracing-performance-with-shader-execution-reordering-introducing-vk-ext-ray-tracing-invocation-reorder). So ray queries cannot use it. The call may do nothing on a given card.
- **Micromaps, clusters:** not in wgpu 30. wgpu 31 gives [raw access to an acceleration structure](https://github.com/gfx-rs/wgpu/blob/v31.0.1/CHANGELOG.md) for extensions it lacks.
- **Subgroup operations** (threads in one hardware group sharing values): [available](https://github.com/gfx-rs/wgpu/blob/v30.0.1/CHANGELOG.md). We use none.
- **Raw SPIR-V:** possible through a passthrough feature, which is the escape route if we ever need our own Vulkan extension.

### The naga bug

naga turns `rayQueryGenerateIntersection` into SPIR-V that checks "is my new hit nearer than the one already kept?". In 30.0.1 it [reads the candidate where it should read the kept hit](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/back/spv/ray/query.rs). For boxes, that value is undefined. [PR #10698](https://github.com/gfx-rs/wgpu/pull/10698) fixed it on 2026-11-14. The [wgpu 31 changelog](https://github.com/gfx-rs/wgpu/blob/v31.0.1/CHANGELOG.md) says the bug dropped nearer hits and kept the first one. 30.0.2 does not include the fix.

Our estimate of what it does to us: the picture stays right, because `trace_hw.wgsl` keeps its own nearest hit and limit. But the hardware's kept distance may stay at the first hit found, so it visits more boxes than it needs to. Enclosed places have the most boxes around a ray.

### The safety checks

wgpu turns [loop bounding and ray query tracking on](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs) for ordinary shader modules. We create all modules that way. Loop bounding adds a 64-bit counter to every loop. Buffer bounds checks are already left to the card where it can do them (`robustBufferAccess2`), which the dev box GPU can. Turning a check off is an [unsafe promise](https://wgpu.rs/doc/wgpu_types/struct.ShaderRuntimeChecks.html):

- without loop bounding, no loop may run for ever;
- without tracking, the ray query calls must come in the right order, and ray values must not be invalid numbers.

A broken promise can hang the GPU. Keep the checks on in tests and debug builds. The published gains come from other engines, one on Metal and one with the backend not stated, so treat their size as a hint only.

### Sorting, compaction and split kernels

- **Reordering in hardware** helps when threads next to each other run very different shaders. Our hit shading is one small function. Our estimate: little to gain, even if we moved to pipelines.
- **Sorting rays yourself:** [Meister and others](https://arxiv.org/abs/2506.11273) measured 1.3 to 2.0 times faster tracing on a 2080 Ti, but the sorting cost more than it saved with ray hardware. It paid off with their slower software tracer. That is a small hint for our compute tracer, not a result.
- **Compaction** (moving live rays together so no lane idles) fits loops of very different length. Our one such loop is the cave walk.

### Newer acceleration structures

- **Opacity micromaps** mark parts of [triangles](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_KHR_opacity_micromap.adoc) as solid or clear. No use for boxes.
- **Cluster structures** build from [clusters of triangles](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_NV_cluster_acceleration_structure.adoc), and mainly speed up building.
- **Dense geometry format** is a [triangle format](https://gpuopen.com/dgf/). **Swept spheres** add [round primitives](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_NV_ray_tracing_linear_swept_spheres.adoc), not boxes.
- **Partitioned top level** structures [avoid rebuilding the whole top level](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_NV_partitioned_acceleration_structure.adoc). That is build time, not ray time.
- Turning Voxels into **triangles** would let the hardware do the hit test. A project note says [triangles traced 8 times faster than its best box layout](https://github.com/meshy-dev/ThreeRT/blob/main/docs/VOXEL.md) on an Apple M5 Pro, with no timings. In the 3060 Ti table's source, one box per voxel was about as fast as triangles (1.54 vs 1.48 ms, 2.45 vs 2.75 ms), with far less memory. This is a large change, so it is not on the shortlist.

### Faster compute tracing

What our code does now: `trace_within` tries each detail level in turn. Each level steps through regions (with a hash lookup per step), then bricks, then single Voxels in a 512-bit mask, inside the brick's tight box. It has no step between "brick" and "Voxel".

- **Wider trees and bit masks:** we already use masks at region and brick level. A [study of mixed voxel formats](https://arxiv.org/pdf/2410.14128) (2060 Super) found that a few fixed-size index levels over plain grids work well, and that grids which are too fine waste steps in empty space.
- **Distance fields** (each empty cell stores how far the nearest solid is) skip empty space well, but must be redone on every edit. The same study tests them inside mixed formats. We found no gain figure that carries over to a streamed, editable world.
- **Coarser Voxels for bounce rays:** no published measurement found. It is also the only idea here that cuts both memory reads and steps.

### Why cave rays are slow

Short distance does not make a ray cheap. The cost is in what the ray passes and how many rays follow. From `gi.wgsl` and the trace shaders:

- One bounce sample can trace a chain: the gather ray, emitter rays, a cache fill, and then a walk of up to 8 surfaces, each with sun, emitter and bounce rays. By our count that is nearly 30 rays at worst.
- The walk runs when the light cache does not know a cell. Dark, closed places reach it often, and rays never end early in the sky.
- Chain lengths differ between neighbouring pixels, so lanes wait for each other.
- Near the camera, all 4 pixels of a 2×2 block may trace instead of 1.
- In hardware mode, boxes overlap the ray's start on all sides, and each candidate does a hash lookup and a Voxel walk in our shader. The naga bug may add to this.
- In compute mode, each ray still goes through the level loop, however short it is.

Our rough estimate from the numbers in the ticket: 3 more rays on up to 230,400 blocks is 691,200 samples. 7.5 to 10 ms over that is 11 to 14 ns per sample. A primary ray costs about 0.2 ns (0.20 ms for 921,600, from a different view). The gap fits "many rays per sample" better than "slow traversal", but only counting will settle it.

### Ray queries on RDNA 2 and RDNA 3

- RDNA2 and RDNA3 [walk the tree in shader code](https://gpuopen.com/download/RDNA3_Beyond-the-current-gen-v4.pdf), with hardware only for the box and triangle tests.
- Mesa 25.2 added [hardware stack instructions on RDNA3](https://www.phoronix.com/news/RADV-More-RT-Mesa-25.2). Mesa 26.0 [moved RDNA3 ray tracing to 32-thread waves](https://www.phoronix.com/news/RADV-RT-RDNA3-RDNA4-Wave32).
- Mesa 26.2 [fixed an RDNA2 ray tracing regression and updates of box structures](https://docs.mesa3d.org/relnotes/26.2.0.html). The dev box runs Mesa 25.0.7. It does not matter there (no ray queries), but record the Mesa version on any RDNA machine.
- AMD advises [one live ray query at a time, little group shared memory, and ending shadow rays at the first hit](https://gpuopen.com/learn/rdna-performance-guide/). We already do the last.
- We found **no measured ray query speed** for any RDNA built-in GPU, on Linux or Windows.

## What we could not find

- Ray query speed on 680M, 780M or 890M, under RADV or Windows.
- A measured gain from coarser Voxels for bounce rays only.
- An isolated gain from subgroup compaction on AMD.
- Any measurement of what wgpu's checks cost a ray pass on Vulkan with boxes, or on AMD.
- A paper about why rays in caves are slow. That section is our own analysis.
- The often cited 64-tree guide and VoxelRT benchmarks by dubiousconst282: both returned "not found", and the web archive refused our requests.

## Sources

- wgpu [30.0.1 changelog](https://github.com/gfx-rs/wgpu/blob/v30.0.1/CHANGELOG.md), [31.0.1 changelog](https://github.com/gfx-rs/wgpu/blob/v31.0.1/CHANGELOG.md), [naga ray query code](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/back/spv/ray/query.rs), [Vulkan backend](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs), [PR #10698](https://github.com/gfx-rs/wgpu/pull/10698), [issue #7698](https://github.com/gfx-rs/wgpu/issues/7698), [issue #6572](https://github.com/gfx-rs/wgpu/issues/6572), [ShaderRuntimeChecks](https://wgpu.rs/doc/wgpu_types/struct.ShaderRuntimeChecks.html)
- Check costs in other projects: [rusty #3278](https://github.com/MatthewLacerda2/rusty/issues/3278), [praxis #873](https://github.com/gariasf/praxis/issues/873)
- [Khronos: shader execution reordering](https://www.khronos.org/blog/boosting-ray-tracing-performance-with-shader-execution-reordering-introducing-vk-ext-ray-tracing-invocation-reorder)
- [Meister et al., ray reordering (I3D 2020)](https://arxiv.org/abs/2506.11273)
- [Laine et al., Megakernels considered harmful (HPG 2013)](https://research.nvidia.com/sites/default/files/pubs/2013-07_Megakernels-Considered-Harmful/laine2013hpg_paper.pdf)
- [Megakernel vs wavefront GPU path tracing (2026)](https://arxiv.org/html/2605.27323)
- [Lacewell, Ray-tracing small voxel scenes (Ray Tracing Gems II)](https://link.springer.com/content/pdf/10.1007/978-1-4842-7185-8_37.pdf)
- [Arbore et al., Hybrid voxel formats (2024)](https://arxiv.org/pdf/2410.14128)
- [ThreeRT voxel notes](https://github.com/meshy-dev/ThreeRT/blob/main/docs/VOXEL.md)
- [AMD RDNA performance guide](https://gpuopen.com/learn/rdna-performance-guide/), [AMD RDNA3 talk](https://gpuopen.com/download/RDNA3_Beyond-the-current-gen-v4.pdf), [AMD dense geometry format](https://gpuopen.com/dgf/)
- [Mesa feature list](https://gitlab.freedesktop.org/mesa/mesa/-/raw/main/docs/features.txt), [Mesa 26.2.0 notes](https://docs.mesa3d.org/relnotes/26.2.0.html), Phoronix on [Mesa 25.2](https://www.phoronix.com/news/RADV-More-RT-Mesa-25.2) and [26.0](https://www.phoronix.com/news/RADV-RT-RDNA3-RDNA4-Wave32)
- Vulkan specs: [opacity micromap](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_KHR_opacity_micromap.adoc), [cluster structures](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_NV_cluster_acceleration_structure.adoc), [partitioned top level](https://github.com/KhronosGroup/Vulkan-Docs/blob/main/appendices/VK_NV_partitioned_acceleration_structure.adoc)
