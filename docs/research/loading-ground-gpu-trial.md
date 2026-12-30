# Loading: ground on the GPU in whole numbers, a trial (#562)

A trial on `proto/ground-gpu-trial-562`, not for main. It asks how fast and how exact a small part
of the ground is when a compute shader builds it, against the compute-shader pass marks set in
#560. The trial code is on the `proto/ground-gpu-trial-562` branch:
[ground_gpu_trial.rs](https://github.com/theHimanshuShekhar/BhayanakVoxel/blob/proto/ground-gpu-trial-562/crates/render/examples/ground_gpu_trial.rs),
[ground_gpu_trial_tile.wgsl](https://github.com/theHimanshuShekhar/BhayanakVoxel/blob/proto/ground-gpu-trial-562/crates/render/examples/ground_gpu_trial_tile.wgsl) and
[ground_gpu_trial_fill.wgsl](https://github.com/theHimanshuShekhar/BhayanakVoxel/blob/proto/ground-gpu-trial-562/crates/render/examples/ground_gpu_trial_fill.wgsl).
It changes nothing in the game or the generator.

The CPU tiles trial (#561) has not been compiled or measured; this trial takes its tile and patch
definitions from that branch (`3be792bd`). Everything labelled **measured** below comes from one
run of the example on this PC; everything labelled **estimate** is arithmetic on those numbers and
on #561/#558's figures, not an end-to-end run.

## The answer

Three pass marks from #560, three sentences each.

**Closes any gap left to 5 s and 30 s — yes on throughput, not shown end to end.** On the RTX 4090
(driver 621.47) the detail height of 591 tiles (2,420,736 points) takes **0.324 ms** of GPU compute,
7,295 tiles per 4 ms, and filling 4,224 level-0 bricks (2,162,688 Voxels) takes **0.056 ms**,
301,887 bricks per 4 ms, against 61 tiles and 1,398 bricks in 4 ms on 16 CPU threads. At those
rates the 23 million surface points of levels 0–2 (#558, about 206 m) are about **3.1 ms** of
compute, the 123 million points of levels 0–12 about **16.5 ms**, the spawn jobs' 629,246 bricks
(#561) **8.3 ms** and the spawn ring's 2,193,940 bricks **29.1 ms**. Only the seven detail octaves
and the level-0 no-Province fill core were ported, though; map, warp, roughness, ridged layer,
strata, rivers, Glaciers, Formations, Caves, trees, proofs and readback are outside, so the 100 m
in 5 s and whole view in 30 s marks are not shown end to end.

**No wrong Voxel — yes between GPU and CPU twin, one driver only, and fixed point is a new world.**
GPU and CPU fixed-point agree on all 2,420,736 tile heights and all 2,162,688 filled Voxels (0
differences; 4,096 real spawn bricks plus 128 synthetic bricks covering every flag). Fixed point is
not bit-identical to today's `f64` detail: at full roughness the mean absolute change is **0.0712
Voxel** (3.56 mm), the worst **0.5621 Voxel** (28.11 mm), 98.13% of 1/256-Voxel values differ, and
7.11% of points move by a whole 5 cm Voxel (an upper bound: today's map scales detail down in
lowlands). Only one Vulkan adapter exists on this PC (RTX 4090, NVIDIA 621.47), so no second card
or driver was tested, and #560's start-up self-test and spot checks are still needed for a real
version.

**At most 4 ms of GPU time a frame — yes for compute, no for one synchronous batch.** Compute
timestamps are **0.324 ms** for 591 tiles and **0.056 ms** for 4,224 bricks, so 4 ms holds 7,295
tiles or 301,887 bricks; the spawn jobs' whole terrain is 8.3 ms of compute (about two frames) and
the ring's is 29.1 ms (about seven). Ask-to-usable wall time (submit, copies, map and readback) is
**4.1–5.4 ms** for the 591-tile batch and **3.3–4.8 ms** for the 4,224-brick batch even though
compute is under 0.4 ms, and a single tile or brick still costs 0.13–0.17 ms round trip. A real
loader must pipeline the readback or keep batches small; the effect on a frame that is also
drawing was not measured.

## What was built

- **Tile heights**: `ground_gpu_trial_tile.wgsl` and its CPU twin `fixed_height` in the example.
  The CPU builds each point's lattice point `at` and `level` in `f64` from #561's tile definition
  (64 × 64 surface points per face tile on the sphere of radius `sea`, rounded to lattice points
  `sea / 2` Voxels apart) and uploads `PointIn { at: array<i32, 3>, level: u32 }`, 16 bytes. The
  shader evaluates the seven detail octaves in Q14 fixed point, with the 64-bit hash and products
  emulated as `u32` pairs (no `SHADER_INT64`), and writes one `i32` height in 1/256 Voxel per point.
- **Brick fill**: `ground_gpu_trial_fill.wgsl` and its CPU twin `fill_voxel_cpu`: the core of
  #561's `brick_from_tiles` for a level-0 brick with no Province (`site == NO_SITE`). It does the
  `Corners8`/`Patch::sample` blend in emulated 64-bit integers, water and sea ice, and the per-Biome
  Material by depth from an uploaded 27-row Biome table; `NodeGpu { height, water, info }` is 12
  bytes. Patches are 20 × 20 = 400 nodes per brick (`PATCH_NODES = 400u`): the corner span of a
  level-0 brick is at most 7·√3 = 12.13 cells plus 4, so at most 17, and spawn bricks reached 15.
- **Tests**: 591 tiles at levels 0–8 (every face's centre, edge middles and corners), spawn, map
  texels, cube corners and edges at levels 0–5; 4,096 real level-0 bricks in a 16 × 16 × 16 cube
  around spawn, built with the public `ground_and_water_cached` and `biome_at`; 128 synthetic bricks
  for every flag, Biome, water edge and sea-ice case. On main, `own_biome` and the flags have no
  public API, so real nodes set `own = biome` and `flags = 0`; the synthetic bricks exercise them.
- **Timings**: wgpu 30.0.1 on Vulkan. GPU time is `TIMESTAMP_QUERY` around the compute pass
  (period 1 ns), median of 15 runs after 3 warm-ups. Ask-to-usable wall time wraps the whole
  encoder, submit, copies and blocking map/readback. CPU time is median of 5 runs, with wall time
  and process CPU seconds from `GetProcessTimes`. The batch-size sweep uses 7 runs per size.
- **Not timed**: building the tile points' `f64` directions/lattice points (done once before the
  timings), and any render work on the same GPU.

```sh
cargo run --release -p render --example ground_gpu_trial
cargo run --release -p render --example ground_gpu_trial -- --adapter N
```

The world is seed `0xB4A7_A9AC`, the 4096 world map, radius 2,000,000 Voxels; the map cache hit in
0.61 s in the timing run.

## The machine

Windows, Ryzen 7 5800X (8 cores, 16 threads), 32 GB RAM, RTX 4090, NVIDIA driver 621.47, Vulkan,
timestamp period 1 ns. The PC is shared: another `cargo test -p render --lib scene` was running
during the timing run (run 5, cited below). A later run (run 6) overlapped a client process and
its CPU wall times roughly doubled (fixed-point tiles 38.5 → 82.8 ms, fill 12.1 → 28.1 ms) while
process CPU seconds per run stayed near 0.5–0.6 s and GPU timestamps did not move (0.324 / 0.056
ms). GPU timestamps and CPU seconds are the steadier figures; wall times are load-sensitive.

## 1. Tile heights

### Fixed point

Ported: the seven detail octaves (cells 2048, 1024, 512, 256, 128, 64, 32; first three ridged
`2|n| − 1`; octaves with cell < 2^(level+1) skipped), **unscaled** by the map's
`scale(elevation, rough)`. `t`, fade, corner `g·d` and trilerp are Q14; octave contributions are
summed in 1/2560 Voxel and rounded to 1/256 with a sign-symmetric `/10`.

Left out, and what each would need:

| Part | What it would take |
|---|---|
| Map elevation and fields | `f64` bilinear/bicubic lookup on map texels; CPU sends the few map values per tile, or a fixed-point resample with the same rounding (map coords need ~32 bits) |
| Warp | `f64` two-level noise; fixed point with more bits, or CPU sends warped lattice points on a fixed grid (#558's nodes) |
| `scale(elevation, rough)` | `f64` ramp from map fields; fixed-point table or curve; today it shrinks detail error in lowlands |
| Ridged layer | corner vectors sent or hashed; more fixed-point octaves |
| Strata steps (#418), gullies (#419) | small straight-piece tables / whole-number offsets per point; natural fits for tiles |
| Rivers and lakes | curved edge list on the CPU; per-point bank/water mask sent with the tile, or the edge shape in fixed point |

### Differential check (**measured**)

| 591 tiles, 2,420,736 points | Value |
|---|--:|
| GPU vs CPU fixed-point differences | **0** |
| Fixed vs today's `f64`: mean absolute | 0.0712 Voxel (3.56 mm) |
| Fixed vs today's `f64`: worst absolute | 0.5621 Voxel (28.11 mm) |
| 1/256-Voxel values differing from rounded `f64` | 2,375,359 (98.13%) |
| Whole Voxels differing from rounded `f64` | 172,233 (7.11%) |

The audit's estimate for 14/14 fraction bits was 0.054 Voxel mean and 0.20 worst; here every fade
and trilerp stage is rounded to Q14, which gives 0.071 / 0.562. The worst is still under one 5 cm
Voxel. A wider fade (Q16 or Q20) or fewer roundings would shrink it at some GPU cost; not tested.
The 7.11% whole-Voxel share is at full roughness; with the map's roughness scale it would be
smaller, but the unscaled comparison is the upper bound.

### Timings (**measured**, run 5)

| Tile heights (591 tiles, 2,420,736 points) | Value |
|---|--:|
| GPU compute, median (min) | 0.324 ms (0.323 ms) |
| GPU tiles/s | 1,823,714 |
| GPU points/s | 7,469,931,865 |
| GPU tiles in 4 ms (compute only) | 7,295 |
| CPU all-threads tiles in 4 ms | 61 |
| Ask-to-usable wall, median (range across runs) | 4.670 ms (4.10–5.41 ms) |
| Upload `write_buffer` of 36.9 MiB | 2.195 ms |
| CPU all threads (16), fixed point, median | 38.466 ms (CPU 2.9 s over 5 runs) |
| CPU all threads (16), today's `f64` detail, median | 25.964 ms (CPU 1.8 s over 5 runs) |
| GPU / CPU all-threads fixed-point speed-up | 118.7× |
| CPU fixed-point / `f64` | 0.67× (fixed point 1.5× slower in CPU time) |

36.9 MiB is the input (2,420,736 × 16 bytes); output is 9.2 MiB. Ask-to-usable includes the
timestamp resolve, both copies and both readbacks.

| Batch | Points | GPU compute ms | Ask-to-usable wall ms | Compute tiles/s |
|--:|--:|--:|--:|--:|
| 1 | 4,096 | 0.008 | 0.143 | 130,753 |
| 8 | 32,768 | 0.009 | 0.156 | 850,340 |
| 32 | 131,072 | 0.024 | 0.203 | 1,319,261 |
| 64 | 262,144 | 0.045 | 0.485 | 1,420,455 |
| 128 | 524,288 | 0.085 | 0.695 | 1,507,727 |
| 256 | 1,048,576 | 0.164 | 1,255 | 1,558,543 |
| 512 | 2,097,152 | 0.300 | 3.865 | 1,708,672 |
| 591 | 2,420,736 | 0.324 | 4.640 | 1,822,994 |

Compute grows almost linearly from 8 µs for one tile to 324 µs for 591. Wall time has a fixed
~0.14 ms round trip and then grows with the output readback (3.9 ms at 512 tiles in this run).
The 4 ms compute budget is not close to the limit; the readback is.

## 2. Brick fill

Ported: level-0, no-Province core of #561's `brick_from_tiles`: corner interpolation, Patch blend,
water/sea ice, per-Biome Material by depth. Left out: Province beds' layers (strata), Glaciers and
crevasses, Formations, Caves, canopy and river tint, cliff vines; only level 0. Real bricks have
`own = biome` and `flags = 0` (no public API), so the real set exercises base strata; the 128
synthetic bricks cover every flag and edge case.

### Differential check (**measured**)

| Brick fill | Value |
|---|--:|
| Real bricks (spawn, level 0) | 4,096 |
| Synthetic bricks (all flags, edge cases) | 128 |
| Voxels per brick | 512 |
| Unique tile points built | 35,677 |
| GPU vs CPU Voxel differences, real bricks | **0** |
| GPU vs CPU Voxel differences, synthetic bricks | **0** |
| Voxels: air / water / solid | 853,437 / 34,710 / 1,274,541 |
| Buffers: bricks / nodes / biomes | 0.58 MiB / 19.34 MiB / 2.11 KiB |
| Output hash | `c80b1b111ec986c0` |

The 19.34 MiB of nodes is 400 slots × 12 bytes per brick, with most slots unused; a real version
would share tiles across bricks as #561 does instead of a 400-node patch per brick.

### Timings (**measured**, run 5)

| Brick fill (4,224 bricks, 2,162,688 Voxels) | Value |
|---|--:|
| GPU compute, median (min) | 0.056 ms (0.055 ms) |
| GPU bricks/s | 75,471,698 |
| GPU Voxels/s | 38,641,509,434 |
| GPU bricks in 4 ms (compute only) | 301,887 |
| CPU all-threads bricks in 4 ms | 1,398 |
| Ask-to-usable wall, median (range across runs) | 3.846 ms (3.27–4.80 ms) |
| CPU all threads (16) fill, median | 12.084 ms (CPU 0.7 s over 5 runs) |
| GPU / CPU all-threads speed-up | 215.9× |

Output is 8.25 MiB (4 bytes per Voxel); readback again dominates wall time. A real version would
write packed brick masks and palettes (ADR 0002), not one `i32` per Voxel.

| Batch | Voxels | GPU compute ms | Ask-to-usable wall ms | Compute bricks/s |
|--:|--:|--:|--:|--:|
| 1 | 512 | 0.004 | 0.134 | 284,091 |
| 16 | 8,192 | 0.003 | 0.136 | 4,901,961 |
| 64 | 32,768 | 0.003 | 0.140 | 18,691,589 |
| 256 | 131,072 | 0.006 | 0.179 | 44,198,895 |
| 1,024 | 524,288 | 0.016 | 0.676 | 64,646,465 |
| 4,096 | 2,097,152 | 0.053 | 3.655 | 76,692,630 |
| 4,224 | 2,162,688 | 0.056 | 3.672 | 75,299,487 |

## 3. Another card or driver

**Not measured.** `enumerate_adapters` found one Vulkan adapter on this PC: RTX 4090, NVIDIA
621.47, bus 0000:06:00.0. `--fallback` panicked `NotFound` (no fallback adapter), and the WSL
distro has no Vulkan, lavapipe or Rust toolchain. No second card or driver was available.

## 4. Coverage of 100 m and the whole view (**estimates**)

Rates are the measured GPU rates above; brick counts and CPU splits are #561's spawn figures
(which had a loaded PC); point counts are #558's.

| Work | Bricks or points | GPU compute at measured rate | CPU left if terrain moved |
|---|--:|--:|--:|
| 100 m spawn jobs (#561) | 629,246 bricks | 8.3 ms fill | 66.1 CPU s (25% of 264.2): 4.1 s ideal on 16 threads, **~8.0 s** at #561's wall/CPU ratio (32.11 s / 264.2 s) |
| Startup spawn ring (#561) | 2,193,940 bricks | 29.1 ms fill | 14.6 CPU s (14% of 104.0): 0.9 s ideal, **~1.3 s** at #561's ratio |
| Levels 0–2, about 206 m (#558) | 23 million points | 3.1 ms tile heights | — |
| Levels 0–12 whole view (#558) | 123 million points | 16.5 ms tile heights | whole-view brick count not measured; #558's audit sample made 11.85 M bricks, which at the measured fill rate is 157 ms |

What the numbers cover and what they do not:

- **Tile heights** cover only the seven detail octaves, unscaled. Map, warp, roughness, ridged
  layer, strata and rivers are missing; they are part of the 75–86% terrain share and stay on the
  CPU unless ported.
- **Fill** covers the Patch blend, water/ice and Material lookup of a level-0 no-Province brick.
  The 75–86% terrain share also includes strata beds, rivers, Glaciers and Formations; the share
  of our fill core inside that 75–86% was not measured.
- **The remaining 14–25%** (trees, proofs, rest) becomes the bottleneck for 5 s. At #561's
  measured wall/CPU ratio, the spawn jobs' remaining 25% alone is about 8 s, so 100 m in 5 s is
  not shown even with free terrain.
- **4 ms a frame**: 7,295 tiles or 301,887 bricks of compute; spawn jobs' terrain fill is about
  two frames and the ring's about seven, while the 100 m tile heights (3.1 ms) fit one frame.
  Readback, not compute, would set the pace unless pipelined.

## 5. CPU SIMD alternative (analysis, not measured)

- Fixed point on the CPU is slower than `f64`: 38.5 ms against 26.0 ms (0.67× wall, 1.5–1.6× CPU
  time), matching the audit's 27.7 ns against 25.1 ns for one Q16.16 Perlin sample.
- SIMD helps element-wise (baseline x86-64 has 2 `f64` lanes, AVX2 4 with runtime dispatch, and
  is deterministic without reassociation), but the 64-bit hash is scalar or emulated and the
  fill's Biome table lookups are branchy. A realistic gain on the noise is 2–4×, not on fill.
- At the measured CPU rate, 23 million points of today's `f64` detail are about 0.25 s wall on 16
  threads (25.964 ms for 2.42 M points) and fixed point about 0.37 s. Once tiled, the detail
  octaves are not the CPU bottleneck; the GPU is 118× faster on tile heights and 216× on fill.
- So SIMD is not a substitute for the GPU in these two stages. The simpler non-GPU route is #561's
  CPU tiles (today's `f64` rounded, or the same fixed-point formula if machines must match).

## 6. Decisions and recommendation

- **GPU vs CPU exactness: pass** — 0 differences on both stages.
- **Speed: pass on compute, with a latency caveat** — compute fits the 4 ms budget with room for
  thousands of tiles or hundreds of thousands of bricks; the 3.3–5.4 ms synchronous round trip
  per batch is the real constraint.
- **World change: this spends it** — Q14 fixed point moves the ground by 3.6 mm mean and 28 mm
  worst at full roughness, with about 7% of surface points shifting one Voxel. #562's comment says
  land may change more than once before 1.0 after your approval of pictures, so this trial does
  not carry other land changes; the World map trial #658 runs beside it.
- **Recommendation**: compute shaders are worth a real design only if you accept that world
  change. Before that design, measure (1) a second GPU/driver, (2) frame time while the GPU is
  also drawing, (3) an async/pipelined readback with packed outputs, and (4) the missing height
  stages. Keep the CPU path for cards that fail a self-test.

## What a real version needs

- The complete height function: map, warp, roughness, ridged layer, strata steps, gullies and
  rivers either in fixed point or sent as CPU-computed inputs per tile; tiles shared across bricks
  with a cache budget from `machine::profile()`; a tighter point than 20 bytes.
- Fill for all levels, with Province strata beds, Glaciers, river/canopy tint; Caves, Formations
  and Plants stay on the CPU or a later pass; output packed brick masks and palettes, and share
  tile points instead of a 400-node patch per brick.
- #560's exactness plan: whole-number maths only, a CI test comparing CPU and GPU, a start-up
  self-test on each player's card, spot checks while playing, fall back to the CPU on failure, and
  the ADR 0003 amendment.
- Scheduling: async readback or GPU-side consumers; at most 4 ms of GPU a frame while loading,
  less when frames are slow, none once loaded; measured with drawing running.
- Two versions of each stage, the world-change pictures, goldens and `GENERATOR_VERSION` bump (not
  done in this trial).

## Not measured

- Another card or driver.
- Effect on frame time while the frame thread draws, and GPU bandwidth/copy cost under load.
- End-to-end 100 m or whole-view load with all stages; only the two ported kernels were timed.
- Whole-view brick count, and the actual spawn ring's bricks (we filled a 16³ cube around spawn).
- Real bricks with Province, Glacier, Formation, Cave or tree content.
- The `f64` tile-point construction cost (directions, lattice points) and the missing height
  stages.

## Open questions

- Is the Q14 fixed-point world change acceptable, and how do the pictures look? #562 allows land
  to change more than once before 1.0; #658 runs beside this trial.
- Do you want a second GPU or driver measured, and on which card and driver?
- Can map, warp, ridged layer, strata and rivers be fixed-point on the GPU, or should the CPU send
  nodes (as #558 suggests)?
- Is pipelined readback with packed brick output enough for 4 ms a frame, or does the scene need
  to be GPU-owned to avoid the 3–5 ms round trip?
- If the GPU path is used, the CPU fallback must run the same fixed-point formula so no ground
  differs between machines; that doubles the world-change work and needs its own goldens.
