# Ground generation on the GPU: trial, part 2a (#562)

This is a throwaway trial. No code here goes into the game.

"Ground generation" means two jobs: working out the surface height of each column, and filling
the bricks (small cubes of Voxels) under that surface. "The floor" means the load time we would
get if those two jobs cost nothing. A move of Ground to the GPU cannot be faster than the floor,
as long as everything else stays as it is now.

## Result against the pass marks

| Pass mark | Result | Why |
| --- | --- | --- |
| 100 m around the player in 5 s | **Fail** | The floor is 38.6 s at spawn and 107 s at the coast (measured). |
| Whole view in 30 s | **Fail** | The floor is at least 38.6 s, because the view contains the 100 m (measured). We estimate at least 26 minutes. |
| At most 4 ms of GPU time a frame | **Pass**, part of the generator only | 3.6 ms a frame at the budget, 3.1 million bricks a second (measured). |
| No wrong Voxel on a second card or driver | **Pass** for the parts ported so far | 0 differences on an AMD card, DX12 and WARP. |

The rule for the decision changed on 2026-12-31: we move to the GPU if it is clearly faster than
today, even if it misses 5 s. So the next table is the important one.

## Load floor against today

All **measured** on the Windows PC (RTX 4090, 16 threads), 2026-12-31, on the trial branch with
`origin/main` f342d595 merged in. The PC was quiet: no other build or test ran during these runs.
Each run was a new process.

"Today" is the game's own load. "Floor" replays the terrain from a recording, so heights and brick
fill are almost free. Trees, Caves, Formations (rock shapes), proofs (checks that let the game skip
empty or solid space), packing and uploads run as they do today.

Times count from the start of the load. Spawn has two runs of "today"; the coast has one run of each.

### Spawn

| Load | Today | Floor | Times faster | Today CPU s | Floor CPU s |
| --- | --- | --- | --- | --- | --- |
| First ring (20 m) | 4.93 s | 1.33 s | 3.7 | 72 | 14 |
| You can move | 8.48 s | 4.65 s | 1.8 | 100 | 39 |
| 100 m complete | 56.8 s | 38.6 s | 1.47 | 758 | 381 |
| Whole view | more than 70 min | at least 26 min (estimate) | not shown | about 30,000 | about 20,000 (estimate) |

- "Today" is the mean of two runs (100 m: 55.4 s and 58.2 s).
- CPU s ("CPU seconds") is the time all threads worked, added up.
- The whole view figure is from a separate run on a partly busy PC. We stopped it after more than
  70 minutes, before the view was complete. In that run, 800 m was complete at 689 s.
- A later run on the quiet PC had 100 m at 51.6 s and 800 m at 424 s. The 800 m time is
  **disturbed** (another agent's log scan ran then). With that run, the mean for
  100 m is 55.1 s and "times faster" is 1.43.
- How we got the whole view floor (**estimate**): the stopped run had used about 30,000 CPU
  seconds and was not finished. The quiet PC gives about 13 CPU seconds each second, so today is at
  least 38 minutes there. Heights and brick fill are 32 % of the work (see below). Take that away
  and at least 26 minutes remain. This assumes the 32 % stays the same for the rest of the load.

### Coast

A harder place: much more water, slopes and rock shapes. The game makes 43.5 million bricks here,
against 6.3 million at spawn.

| Load | Today | Floor | Times faster | Today CPU s | Floor CPU s |
| --- | --- | --- | --- | --- | --- |
| First ring (20 m) | 6.53 s | 3.00 s | 2.2 | 95 | 43 |
| You can move | 11.93 s | 7.70 s | 1.55 | 125 | 69 |
| 100 m complete | 122.1 s | 107.0 s | 1.14 | 1,549 | 971 |

## Can a Ground-only move reach 5 s and 30 s?

**No.** At spawn the floor for 100 m is 38.6 s: 7.7 times the 5 s mark, and already over the 30 s
mark for the whole view. At the coast it is 107 s.

The gain is also small where the load is slow today: 1.47 times at spawn and only 1.14 times at
the coast, for 100 m.

**What is left is mostly one thread.** One thread, the "scene thread", packs every brick into the
form the GPU reads. In the floor run it spent 30.0 s packing and 3.7 s uploading (wall time,
counted from the start of the load). That is most of the 38.6 s. While it packs, the other 15 threads are only partly busy.
At the coast it spent 88.8 s packing and 10.4 s uploading, of 107 s.

So this stage must shrink:

- For 100 m in 5 s, packing must be at least 10 times faster, and other stages must shrink too:
  you cannot move until 4.65 s even in the floor run.
- This can be done by packing on many threads, or by not packing Ground bricks on the CPU at all.

**One thing the floor does not cover.** The floor still packs Ground bricks on the CPU. If the GPU
made those bricks and wrote them straight into the scene, the CPU might not pack them at all. That
could put the real result below this floor. We have **not measured** it, and the trial code does
not do it. So read the floor as: "Ground on the GPU, with the results sent back to the CPU".

**CPU work the GPU cannot take in a Ground-only move:** packing and uploads, trees and Plants,
proofs, Formations and Caves.

## Where the CPU time goes today

All **measured** on the same PC, 2026-12-31, "today" runs (no replay). Use this to choose what to
try next.

How to read it: the figures are "thread-seconds", the time each thread spent inside a stage, added
up over all threads. This is close to CPU seconds, but a little high, because two threads share
each core. Packing, uploading and drawing run on one thread each, so they are wall time.
"Share" is the share of the listed total.

**A small share can still set the load time.** Packing is only 4 % of the work, but it runs on one
thread, so it is most of the floor's wall time.

### First ring (20 m), 5.0 s, 72 CPU seconds

| Stage | Thread-s | Share |
| --- | --- | --- |
| Brick fill, per-Voxel heights and Material | 39.0 | 53 % |
| Heights: ground bounds and rivers | 17.5 | 24 % |
| Trees and crystals | 5.2 | 7 % |
| Other Plants | 4.1 | 6 % |
| Formations (search) | 4.0 | 5 % |
| Terrain: shortcuts and the rest | 3.5 | 5 % |
| Caves | 0.7 | 1 % |

No packing or upload happens inside the ring. One run.

### 100 m, 57 s, 758 CPU seconds (mean of two runs)

| Stage | Thread-s | Share |
| --- | --- | --- |
| Brick fill, per-Voxel heights and Material | 287 | 37 % |
| Trees and crystals | 138 | 18 % |
| Proofs (air 50, solid 51, water 1) | 102 | 13 % |
| Other Plants | 89 | 11 % |
| Heights: ground bounds and rivers | 72 | 9 % |
| Packing (scene thread) | 34 | 4 % |
| Formations (search) | 15 | 2 % |
| Terrain: shortcuts and the rest | 13 | 2 % |
| Guard cells (own work) | 12 | 2 % |
| Drawing (frame thread) | 9 | 1 % |
| Upload (scene thread) | 6 | 1 % |
| Caves, has-plants check, water entries | 3 | 0.4 % |

Heights and brick fill together are 46 %. Water work is inside brick fill; we did not split it.
Trees differ a lot between the two runs (114 and 162 thread-seconds).

### Whole view, first 610 s, about 8,100 CPU seconds (one run)

The view was **not complete** when we stopped the run. 800 m was complete at 424 s. So these
shares are for the first part of the load only. Another agent's log scan ran on the PC
from about 370 s of the load to the end (**disturbed**). The work done each second did not change
visibly (11 to 14 CPU seconds), so we keep the figures. The 100 m and 200 m times are from before it.

| Stage | Thread-s | Share |
| --- | --- | --- |
| Trees and crystals | 2,889 | 34 % |
| Brick fill, per-Voxel heights and Material | 2,542 | 30 % |
| Proofs (air 992, solid 224, water 13) | 1,229 | 14 % |
| Has-plants check | 814 | 10 % |
| Other Plants | 229 | 3 % |
| Packing (scene thread) | 220 | 3 % |
| Heights: ground bounds and rivers | 205 | 2 % |
| Upload (scene thread) | 126 | 1 % |
| Drawing (frame thread) | 110 | 1 % |
| Formations (search) | 65 | 1 % |
| Terrain: shortcuts and the rest | 61 | 1 % |
| Caves, Guard cells, water entries | 28 | 0.3 % |

Heights and brick fill together are 32 %. Trees, proofs and the has-plants check are 58 %. So for
the whole view, a Ground-only move leaves the larger part of the work on the CPU.

### World map (new world only)

Building the World map takes **70 s of wall time and 1,005 CPU seconds** on 16 threads. It is
built once for each new world, then read from a cache. The load times in this document do not
include it. It is more CPU work than the whole 100 m load.

## How the floor was measured

- A record pass runs the real load and stores every terrain result.
- A second pass in the same process replays them. 99.8 % of the calls found a stored result. The
  rest were worked out as usual.
- Looking up a stored result costs a little time, and the recording uses a lot of memory
  (the process held 17 GB). So the floor may be a little too high.
- A third mode also skips Formations and carving. It gave about the same answer (100 m in 37.7 s).
- The load runs the real loader, scene thread and an off-screen GPU renderer (1440p picture from a
  720p render). It has no window.

Commands, from `bins/client`:

```sh
cargo test --release -p client --bin client --no-run
# today
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> --ignored --exact \
  bench::realtime::tests::trial_load_floor --nocapture
# floor (the "ground" pass), add TRIAL_PLACE=coast for the coast
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> --ignored --exact \
  bench::realtime::tests::trial_load_floor --nocapture
```

## Frame time while the game draws

**Measured** on the 4090, 2026-12-31, Vulkan, one run of 900 frames for each row. **Pass** for the
4 ms mark, with a limit: only part of the generator runs on the GPU here.

**What we drew:** the real game world, loaded to 100 m at spawn. Picture at 1440p from a 720p
render, hardware ray tracing, full denoising, camera turning. No window: each frame starts when the
one before it ends.

**What ran beside it:** on the same device and queue, brick fill and packing for 4,096 real spawn
bricks, a "unit". The GPU packs each brick into 340 bytes (masks and a 16-Material palette) and
copies it back. The CPU asks for the next batch without waiting, with up to four batches in flight.
A batch is copied back through a ring of four buffers.

| Units a frame | Frame median | p95 | p99 | Worst | Generation GPU ms a frame | Ask to usable | Bricks a second |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 7.28 | 7.87 | 8.07 | 9.73 | 0 | | 0 |
| 1 | 7.57 | 8.14 | 8.30 | 9.47 | 0.46 | 7.4 ms | 0.54 million |
| 4 | 8.47 | 9.27 | 9.44 | 10.07 | 1.80 | 8.3 ms | 1.92 million |
| **8 (the 4 ms budget)** | **10.59** | **11.07** | **11.24** | **11.85** | **3.58** (p95 3.60) | **10.4 ms** | **3.09 million** |
| 16 | 14.77 | 15.28 | 15.57 | 17.52 | 7.15 | 14.5 ms | 4.45 million |
| 48 | 31.29 | 32.42 | 32.88 | 41.22 | 21.34 | 31.0 ms | 6.27 million |
| 0 (again) | 7.28 | 7.81 | 8.03 | 8.46 | 0 | | 0 |

All frame figures are in ms. "p95" means 95 frames in 100 were at least this fast.

- The renderer's own GPU time stayed at 5.9 ms in every row.
- At the 4 ms budget a frame takes 3.3 ms longer. No frame had to wait for a free buffer.
- "Ask to usable" is about one frame. In a game window, with two or three frames in flight, expect
  two or three frames (**estimate**).
- 8 units give 32,768 bricks for 3.58 ms of GPU time. At 60 frames a second and the same budget
  that is about 2 million bricks a second (**estimate**).
- No brick differed from the CPU twin. The check covers the first unit of each batch.

**Limits.** The shader does only what part 1 ported. Surface heights are not computed in this run,
and warp, roughness, ridged layer, strata and rivers are not ported. The full generator will cost
more GPU time for each brick, so it will give fewer bricks a second in the same 4 ms. Sending
inputs to the GPU each batch is not included.

```sh
# from bins/client
NEAR_ONLY=1 TRIAL_NEARS=3 <test exe> --ignored --exact \
  bench::realtime::tests::trial_frame_time --nocapture
```

## Part 2c's code on the 4090

Part 2c (branch `proto/ground-gpu-trial-562-2c`, commit 16fba6d3) ports more of the height
generator. It had not run on the 4090. **Measured** 2026-12-31, Vulkan, NVIDIA driver 621.47.

**Exactness: pass.** 0 points differ between GPU and CPU twin, and the hashes are the same as on
the AMD card.

| Mode | Heights hash | Words hash |
| --- | --- | --- |
| `--exact` | `5cc71ee98401cf75` | `261814ae10de4df5` |
| full | `622fe6e198e86be4` | `4f92191a1dd9a8b6` |

**Times**, in ms, medians of 5 runs after one warm-up. A "tile" is 64 by 64 surface points.
"Today" is the game's current CPU code for the same points.

| Tiles | CPU tile records | CPU boxes | GPU corner pass | GPU height pass | Ask to usable | Today, 1 thread | Today, 16 threads |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 64 | 0.000 | 0.04 | 0.05 | 0.23 | 0.9 | 123 | 10.8 |
| 256 | 0.001 | 0.10 | 0.06 | 0.88 | 2.2 | 404 | 41.1 |
| 591 | 0.001 | 0.12 | 0.11 | 2.00 | 6.7 | 937 | 90.7 |

For 591 tiles that is about 280,000 tiles a second for the GPU passes and 89,000 from ask to
usable.

```sh
cargo run --release -p render --example ground_gpu_trial_2b -- --exact
cargo run --release -p render --example ground_gpu_trial_2b
```

## A second driver: DX12 and WARP

**Exactness only.** All runs passed on 2026-12-31. They use part 1's example on the trial branch.

| Where it ran | Shader compiler route | Height differences (2,420,736 points) | Voxel differences (2,162,688 Voxels) |
| --- | --- | --- | --- |
| 4090, Vulkan (NVIDIA 621.47) | NVIDIA's Vulkan compiler | 0 | 0 |
| 4090, DX12 (driver 32.0.16.2147) | Microsoft FXC, then NVIDIA | 0 | 0 |
| WARP, DX12 (Microsoft software adapter) | Microsoft FXC, then CPU | 0 | 0 |
| AMD RENOIR, Vulkan (Mesa 25.0.7), from part 1 | Mesa RADV | 0 | 0 |

All four give the same hashes: heights `f423061c4998d93d` (CPU twin), fill `c80b1b111ec986c0`.

- WARP is software that acts as a graphics card. It proves that another compiler gets the same
  answer. It says **nothing about speed**.
- DXC, Microsoft's newer compiler, is not on this PC, so we did not test it.
- The packing shader from the frame-time test ran only on Vulkan on the 4090.

```sh
cargo run --release -p render --example ground_gpu_trial -- --exact
cargo run --release -p render --example ground_gpu_trial -- --backend dx12 --exact
cargo run --release -p render --example ground_gpu_trial -- --backend dx12 --fallback --exact
# another machine (Linux, for example lavapipe): pick the adapter from the printed list
cargo run --release -p render --example ground_gpu_trial -- --adapter N --exact [--small]
```

## Not measured

- The GPU writing Ground bricks straight into the scene, with no CPU packing.
- The rest of the generator on the GPU in the frame-time test (heights with warp, roughness, ridged
  layer, strata, rivers).
- Frame time in a real window with two or three frames in flight.
- A complete whole-view load on a quiet PC. Its floor is an estimate.
- The coast's "today" figures have one run only.
- Speed on any card other than the 4090.
