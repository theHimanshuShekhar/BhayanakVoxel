# GPU trial part 3: the stages left, ranked, and Plant shapes on the GPU (#562)

Throwaway trial on `proto/ground-gpu-trial-562-3`. It builds on part 1
([loading-ground-gpu-trial.md](loading-ground-gpu-trial.md)), part 2b
([loading-ground-gpu-trial-2b.md](loading-ground-gpu-trial-2b.md)) and part 2c
([loading-ground-gpu-trial-2c.md](loading-ground-gpu-trial-2c.md)). Every number is marked
**measured** or **estimated**. "Today" means the CPU generator on `main`.

## Short answer

- **The 2c heights run on the 4090 (measured):** 0 differences against the CPU twin, the same
  hashes as the AMD box and llvmpipe, and **5.1 ms from ask to usable for 591 tiles** (2.11 ms
  of GPU time). That is 18 times faster than 16 CPU threads today (91.2 ms).
- **Ranked table:** the biggest remaining stage is the **World map build** on a new world
  (70 s wall, 1,005 CPU s, once per world). On every load the biggest are **trees and Plants**
  (18 % at 100 m, 34 % over the first 10 minutes of the whole view), **brick fill** (37 % and
  30 %; strata and rivers are inside it), **proofs** (13 % and 14 %) and the **has-plants
  check** (10 % of the whole view).
- **Measured split of the Plants stage:** choosing and growing the trees (`plants_reaching`)
  takes **90–95 %** of the Plants time at coarse levels 6–8. Turning shapes into Voxels
  (`put_plants`) takes **1–10 %** there, and up to about half of a dense fine-level brick
  (Jungle level 0: 30 of 55 µs a brick, measured).
- **Trial: Plant shapes into the 512 Voxels of a brick on the GPU, in whole numbers.**
  0 of 505,344 Voxels differ from its CPU twin; on the exact set the hash is the same on Vulkan,
  DX12, WARP and the twin. **1.38 ms for 987 real bricks** (1.40 µs a brick, 2,864 bricks in a
  4 ms frame),
  against **80.9 µs a brick** for today's shape pass on one CPU thread.
- **But the shapes are not the big part of the Plants cost.** On coarse bricks, where the whole
  view spends its time, choosing and growing trees is 90–95 % and is branchy and cache-heavy:
  a poor GPU fit. A GPU shape pass alone saves only a small share of the 18–34 %.
- **Not trialled:** World map build, strata, rivers, Formations, Caves, proofs and the
  has-plants check. Their measured costs, redesign estimates and costs are below.

## 1. Part 2c on the 4090 (measured, 2026-12-31)

Branch `proto/ground-gpu-trial-562-2c`, head `16fba6d3`. Vulkan, NVIDIA RTX 4090, driver 621.47.
The PC was quiet (`QUIET` absent, no game or trial process). 0 differences in every stage and
every extra set (main tiles, Glacier tiles, made-up ice on face edges, cube-edge corners).

| Mode | Heights hash | Words hash |
|---|---|---|
| `--exact` | `5cc71ee98401cf75` | `261814ae10de4df5` |
| full | `622fe6e198e86be4` | `4f92191a1dd9a8b6` |

The `--exact` hashes match the AMD box and llvmpipe from part 2c. Times are medians of 5 runs
after one warm-up, ms:

| Tiles | CPU records | CPU boxes | GPU corner pass | GPU height pass | Ask to usable | Tiles/s, GPU passes | Tiles/s, ask to usable | Today, 1 thread | Today, 16 threads |
|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| 64 | 0.000 | 0.03 | 0.05 | 0.23 | 0.7 | 223,264 | 89,323 | 103 | 10.8 |
| 256 | 0.001 | 0.12 | 0.06 | 0.88 | 2.2 | 272,201 | 115,321 | 423 | 40.1 |
| 591 | 0.003 | 0.18 | 0.11 | 2.00 | 5.1 | 281,039 | 115,721 | 935 | 91.2 |

So 591 tiles cost 2.11 ms of GPU time (inside the 4 ms frame limit) and 5.1 ms from ask to
usable. Part 2c's estimated "under 10 ms" holds.

## 2. What the CPU profiles say (measured)

From part 2a's stage timers (thread-seconds, 758 at 100 m and 8,100 over the first 610 s of the
whole view) and this part's split probe
(`crates/planet-gen/examples/trial_tree_split.rs`, one thread, real bricks near Spawn and three
Biomes). One wall second is about 13.3 thread-seconds on 16 threads, so "wall saved" is
thread-seconds divided by 13.3.

### Ranked table: remaining stages

"Wall saved" is the wall time if the stage became free, with perfect parallelism; real gains
are lower because these stages share threads and some sit on a critical path. The 100 m load is
57 s and the whole view's first 610 s used 8,100 CPU s.

| Rank | Stage | Today, 100 m | 100 m share | Wall saved, 100 m | Today, whole view (610 s) | Whole-view share | Wall saved, whole view | Practical on GPU? |
|--:|---|---:|---:|---:|---:|---:|---:|---|
| 1 | Trees and crystals (placement, growth, shapes) | 138 thread-s | 18 % | ~10 s | 2,889 thread-s | 34 % | ~217 s | **Partly.** Shapes are easy and fast (trialled). Choosing/growing trees is 90–95 % at coarse levels and is a poor fit. |
| 2 | Brick fill: per-Voxel heights, strata, Material, Formations, Caves, Glacier, tint | 287 | 37 % | ~22 s | 2,542 | 30 % | ~191 s | **Partly.** The 512-Voxel loop and exposed-Voxel pass dominate. Strata and rivers are inside it. |
| 3 | Proofs (air 50, solid 51, water 1 at 100 m; air 992, solid 224, water 13 whole view) | 102 | 13 % | ~7.7 s | 1,229 | 14 % | ~92 s | **Redesign, not a port.** Replace with ground tiles' least/greatest height and real Plant tops. |
| 4 | Has-plants check (with Caves and water entries at 100 m) | ~1–3 | ~0.4 % | small | 814 | 10 % | ~61 s | **Redesign with tiles.** Same Plant-ceiling table as proofs; today it asks tree reach cube by cube. |
| 5 | Other Plants (undergrowth, blades, curtains, mangroves, seagrass, kelp) | 89 | 11 % | ~6.7 s | 229 | 3 % | ~17 s | **Partly.** At levels 0–2 almost all of it is grass blades, 4–40 µs a brick. Branchy column lookups; needs tiles. |
| 6 | Heights: ground bounds and rivers | 72 | 9 % | ~5.4 s | 205 | 2 % | ~15 s | **Partly.** Bounds (map/detail/strata ranges) follow from GPU height tiles; rivers are the hard part. |
| 7 | Formations (search) | 15 | 2 % | ~1.1 s | 65 | 1 % | ~4.9 s | Per-Voxel tests inside fill are unmeasured. Search is 0.7–1.7 µs a brick (measured); low priority. |
| 8 | Caves | (with above) | 0.4 % | ~0.2 s | 28 | 0.3 % | ~2.1 s | Easy Voxel test but tiny gain; not worth a port. |
| — | Packing, upload and Guard | ~52 | 7 % | — | ~380 | 5 % | — | Not this ticket: #577 covers packing and upload. |
| — | World map build (new world only) | — | — | — | — | — | 70 s wall, 1,005 CPU s once | **Large redesign.** See below. |

Stages that sit inside "brick fill" and "heights" need their own split to rank finer. This part
measured what it could:

- **Fill versus its parts** (measured, one thread, 240 real bricks a level at Spawn and 4
  Biomes): of a brick's terrain time, fill (`evaluate_with`) is 80–95 %. Inside fill, the
  512-Voxel loop is 55–70 %, exposing Voxels is 30–45 %, and carving Caves is about 0
  (mostly 0.0–0.1 µs a brick). `Near::build` is 0.5–4.5 µs, `open_ground` 3.5–7.3 µs,
  Formations search 0.7–1.7 µs a brick.
- **Strata step** (measured, noisy single pass): the picture-only lever
  `Planet::with_strata_scale(0.0)` removes the beds' step and steepening. Terrain time fell by
  8–15 µs a brick at Spawn levels 0–2, 15–56 µs at forest levels 4–7, and 178 µs of 513 at
  forest level 8 (about 35 %). The lever also changes which Material path is taken, so read
  this as "strata is a large piece of fill", about 10–35 % of terrain in most levels.
- **Rivers** (older measured split in `docs/research/loading-generator-audit.md`): rivers were
  57 of 558 worker-s of brick making, about 10 %. Part 2c calls a full port high risk.
- **Formations per-Voxel tests and Caves carving** are inside the fill timing and were not
  split; the search and carve timers above are small.

### The World map build

Measured in part 2a: 70 s wall and 1,005 CPU s on 16 threads for a new 100 km world, not in
the load times of a cached world. #658's stage timer (`client map-build`) measured, on a busier
PC, 123.9 s wall and 1,310 CPU s: plates 33.6 s, shape 17.7 s, stream 15.4 s, erode 17.7 s,
spawn 25.2 s (#573's worker owns Spawn), texels 4.6 s, ice 4.0 s, drainage 2.8 s, lakes 1.1 s,
glaciers 0.7 s, the rest under 0.5 s. Shares on the quiet PC are about the same.

A GPU port is a redesign, not a translation:

- The stages use `f64`, splines, histograms, province sampling, iterative erosion and a basin
  graph. Exact whole-number forms and CPU twins would be needed for all of them.
- Plates + shape + texels are about 45 % of the build (about 30 s of 70 s). A GPU could make
  those passes sub-second (**estimated** < 1 s), saving ~30 s on a new world only.
- Cost: weeks of work, a new world hash (every seed's land changes), and 1.6 GB of map texels
  (4096² × 6 × 16 B) to keep on the GPU — far over the 512 MiB low-end scene limit unless the
  map is paged to the GPU.
- Spawn (20 %) is CPU search work (#573); erosion, lakes and drainage are iterative graphs.
- Cached worlds pay 0 s, so this saves 0 s on the loads that repeat.

## 3. Trial: Plant shapes into Voxels on the GPU

### What was built

`crates/render/examples/ground_gpu_trial_3.rs` and `.wgsl`, plus a read-only hook
`Planet::trial_tree_brick` in `crates/planet-gen/src/planet/trees/place.rs` and a few structs in
`crates/planet-gen/src/trial.rs`. No game code changed.

- For a brick, the hook returns the Plants of the Giants and Trees layers that reach it, with
  their shapes in the tree's local frame (limbs, snapped logs, blobs, cones, and the counts of
  fins and snags), and today's `put_plants` result on an air brick for comparison.
- The example turns each shape and tree frame into whole numbers: positions, local coordinates
  and radii in **Q3 (1/8 Voxel)**, frames in Q16. It deduplicates trees across the batch and
  sends one flat list of bricks, trees and shapes. The shader gives each of the 512 Voxels the
  first shape that holds it, in tree and shape order: a capsule with a tapered radius and
  minimum, an ellipsoid blob, or a cone. A tree box (`bound + 1.5 × Voxel size`) skips Voxels
  that today's pass never tests.
- The CPU twin implements the same integer formulas in Rust. `--exact` checks GPU against the
  twin, prints the output hash and exits 1 on any difference.
- **Not in the trial:** leaf shell porosity and holes, the coarse "claims centre" rule, bark
  pattern, hollows, snow, pale leaf undersides, fins (177 live shapes) and snags (224). Other
  Plant layers (undergrowth, blades, seagrass, kelp, curtains, mangroves) are not in it either.

### Test set

Real bricks from the 4096 world map, chosen around 8 real Plant sites at each of Spawn,
Temperate forest, Jungle and Meadow, levels 0–8, with points at 5 heights along each tree and
4 side points. 987 bricks had shapes: 6,428 distinct trees, 93,645 distinct shapes, 106,812
shape uses over the bricks (4.84 MiB sent once). Live shapes: 15,058 limbs, 0 snapped,
91,754 blobs, 0 cones, 177 fins, 224 snags. `--exact` uses the 1024 map, 3 places, 2 trees a
place, levels 0, 2, 5, 8: 123 bricks, 62,976 Voxels.

### GPU against the CPU twin (measured)

| Set | Voxels | Differences | GPU hash | Twin hash |
|---|--:|--:|---|---|
| full (4096 map, 987 bricks) | 505,344 | **0** | `1fbbaacc33a48d33` | `1fbbaacc33a48d33` |
| `--exact` (1024 map, 123 bricks) | 62,976 | **0** | `5e4ee21f1f244a09` | `5e4ee21f1f244a09` |

The `--exact` run passed with **0 differences and the same hash** on:

| Where | Backend | Voxels differ | Hash |
|---|---|--:|---|
| RTX 4090 (driver 621.47) | Vulkan | 0 of 62,976 | `5e4ee21f1f244a09` |
| RTX 4090 (driver 32.0.16.2147) | DX12 | 0 of 62,976 | `5e4ee21f1f244a09` |
| WARP (Microsoft Basic Render Driver) | DX12 fallback | 0 of 62,976 | `5e4ee21f1f244a09` |

All three exit with code 0.

### Against today's Plant pass (measured, full set)

The GPU shapes are not a drop-in match for today: Q3 rounding moves shape edges, and the rules
left out change Voxels. On the same air bricks today fills 14.4 % of Voxels and the GPU trial
fills 22.1 %:

| | Voxels |
|---|--:|
| filled by both, same Material | 54,785 |
| filled by both, different Material | 15,522 |
| only the GPU | 41,602 |
| only today | 2,414 |

By level: levels 0–2 have most of the "only GPU" Voxels (16,127 + 15,380 + 9,902) — the leaf
shell hash and holes today remove almost half of fine-level leaf Voxels, and the trial leaves
them out. Levels 5–8 have most of the "only today" Voxels (up to 456 at level 8 of 493 filled
today) — that is the coarse "claims centre" rule, which puts a leaf mass's centre Voxel in even
when its sample point is outside the ellipsoid. Material differences are bark patterns, snow
and pale undersides. Finishing the port means adding these rules; the leaf hash is a small
integer hash like part 1's, the claims-centre rule is one comparison, and the Material paint
is a table plus hash.

### Times (measured, 4090 Vulkan)

Medians of 5 runs after 2 warm-ups; GPU pass time from timestamp queries around the compute
pass. "Today raster" is today's shape pass (`put_plants`) on one CPU thread for the same bricks,
summed from the hook; "twin" is the single-thread Rust twin.

| Set | Bricks | Shapes used | GPU pass ms | GPU µs/brick | GPU bricks in 4 ms | Twin µs/brick | Today raster µs/brick |
|---|--:|--:|--:|--:|--:|--:|--:|
| all | 987 | 106,812 | **1.378** | **1.40** | **2,864** | 226.6 | **80.9** |
| level 0 | 205 | 2,283 | 0.027 | 0.13 | 30,041 | 26.6 | 174.6 |
| level 1 | 213 | 4,946 | 0.053 | 0.25 | 16,136 | 52.5 | 56.2 |
| level 2 | 194 | 10,093 | 0.078 | 0.40 | 9,890 | 114.1 | 63.5 |
| level 3 | 163 | 7,891 | 0.119 | 0.73 | 5,493 | 127.6 | 28.7 |
| level 4 | 103 | 14,584 | 0.323 | 3.14 | 1,274 | 359.0 | 31.5 |
| level 5 | 56 | 36,644 | 0.937 | 16.74 | 239 | 1,440.5 | 74.5 |
| level 6 | 30 | 10,281 | 0.344 | 11.46 | 349 | 589.1 | 101.1 |
| level 7 | 14 | 16,734 | 0.850 | 60.72 | 66 | 1,101.2 | 160.6 |
| level 8 | 9 | 3,356 | 0.287 | 31.87 | 126 | 596.4 | 266.0 |

- **Speed:** 58 times faster than today's shape pass on one CPU thread (1.40 against 80.9 µs
  a brick). On 16 threads today's shape pass would be about 6 µs a brick if it scaled perfectly
  (80.9 / 13.3), so the GPU is still about 4 times faster.
- **Time per frame:** the whole 987-brick batch takes 1.38 ms of GPU compute, under the 4 ms
  limit, with 4.84 MiB sent once for all bricks. 2,864 bricks fit in 4 ms. This is compute
  only: the output (1.93 MiB) stays on the GPU and was read back only for the check; upload and
  readback times were not measured in this pass, and the pass was not run beside the renderer
  (part 2a's frame test measured a different kernel: packing and copy back).
- The GPU time grows with the number of shapes sent for a brick, not with the brick's size.
  Coarse bricks carry most shapes (level 5: 36,644 shape uses across 56 bricks).

### Is the Plant stage practical? (measured split + estimate)

`trial_tree_split` measured where a brick's time goes on one thread, for bricks with Plants,
after warming the site caches on the same block. Selected rows, µs a brick:

| Place, level | Terrain | Select (`plants_reaching`) | Raster (`put_plants`) | Other (blades) | Total | Raster share of brick |
|---|--:|--:|--:|--:|--:|--:|
| Spawn 0 | 17.0 | 3.5 | 0.2 | 4.2 | 25.8 | 1 % |
| Spawn 6 | 189.8 | 44.4 | 9.9 | 0.2 | 247.4 | 4 % |
| Spawn 7 | 218.8 | 289.9 | 27.0 | 0.2 | 540.5 | 5 % |
| Spawn 8 | 177.6 | 940.4 | 31.0 | 0.2 | 1,155.2 | 3 % |
| Forest 7 | 354.4 | 348.9 | 22.1 | 0.2 | 729.7 | 3 % |
| Forest 8 | 513.2 | 1,879.3 | 130.2 | 0.3 | 2,538.0 | 5 % |
| Jungle 0 | 13.7 | 3.2 | 29.9 | 3.3 | 55.8 | 54 % |
| Jungle 5 | 122.3 | 5.0 | 26.3 | 0.2 | 158.4 | 17 % |
| Jungle 7 | 312.5 | 414.0 | 153.3 | 0.2 | 896.8 | 17 % |
| Jungle 8 | 144.0 | 454.2 | 184.8 | 0.2 | 797.7 | 23 % |

- At coarse levels 6–8, `plants_reaching` (collecting the cubes of sites and growing/reading
  their trees) is **90–95 %** of the Plants work; turning shapes into Voxels is **3–23 %**
  depending on Biome. The whole-view load is dominated by coarse levels, so a GPU shape pass
  alone saves only a small share of the 34 %: **estimated** ~5–10 % of the Plants time, about
  10–20 s of the 610 s whole view and ~1–2 s at 100 m. (The fine-level forest rows of the
  probe show 0 raster because the probe's thin column missed crowns; the jungle rows and
  site-based trial set show the fine-level case.)
- At dense fine-level bricks the shape pass is a large share (Jungle level 0: 30 of 55 µs)
  and the GPU wins 58 times there. A real load includes both kinds of bricks.
- **What is left for a full Plant port:** placement and growth of trees (`plants_reaching`,
  the 90–95 %), which uses recursive growth, caches and variable-length lists; leaf shell and
  hole hashes; the claims-centre rule; bark, snow and pale leaf Materials; fins and snags; the
  other Plant layers (blades etc.); and the has-plants check and proofs that ask tree reach
  today. A redesign that batches candidate ground heights on the GPU could take part of the
  placement cost, but tree growth and the cache/list walk stay serial and branchy. **Estimated
  cost: several weeks to months, changes every tree, and needs a new `GENERATOR_VERSION`.**

## 4. Strata, rivers, Formations, Caves, proofs: status and redesign estimates

| Stage | Measured CPU cost | Estimated GPU gain | Redesign cost and what is left |
|---|---|---|---|
| Strata (height step + bed Material) | Inside brick fill; lever test says 10–35 % of terrain in most levels (noisy) | Large share of the 30–37 % fill; the height step also sits in proofs and Plant ground heights | Medium: port `Strata::step` (Province cell table, corner hash, fixed-point remap) into the 2c height pass, then bed layers into fill. Needs a new world change (fixed point), CPU fallback and tests. Untried. |
| Rivers and lakes | ~10 % of brick making (older split); `Near::build` 0.5–4.5 µs a brick | Up to ~10 % of load if fully moved | High risk: 2c's design needs edge lists, 64-bit distances, junction rules, falls; many special cases. A cheaper route: CPU keeps channels; GPU only builds ground for tiles without them. Untried. |
| Formations | Search 2 % (100 m) / 1 % (whole view), 0.7–1.7 µs a brick; per-Voxel tests inside fill not split | Small | Flat shape list and distance tests per kind; sorting shapes to bricks first; world change from rounding. Low priority. Untried. |
| Caves | 0.4 % / 0.3 %, carve about 0 µs a brick | Negligible | Easy Voxel test from the tube list, but the measured gain is too small. Not worth it. |
| Proofs (air/solid/water) | 13 % at 100 m, 14 % whole view | Up to 7.7 s at 100 m, ~92 s whole view if replaced | Redesign, not a port: ground tiles holding least/greatest height from the GPU height pass, plus a Plant ceiling per tile (from CPU-grown Plants). Must stay safe (never skip solid or Plant content); needs tests over every Biome and level and CPU fallback. Untried. |
| Has-plants check | 10 % whole view; ~0.4 % at 100 m | Up to ~61 s whole view | Same Plant-ceiling table as proofs; small once that exists. Needs exact or safe answers (a wrong "no" drops a Plant pass). Untried. |
| World map build | 70 s wall / 1,005 CPU s on a new world | ~30 s of 70 s if plates + shape + texels move (estimated) | Weeks of work, new land for every seed, 1.6 GB of GPU map buffers, paged on low end. Cached worlds gain nothing. |

## What to try next (ranked by estimated load time saved)

1. **Strata height step on the GPU**, added to the 2c height pass: the biggest practical piece
   inside fill and in every height query (proofs, Plant ground, tiles); medium cost, exact
   twin, fits the 4 ms budget.
2. **Ground-tile proofs and has-plants ceiling**: replaces 13–14 % + 10 % of the whole view
   with range checks from height tiles and a CPU-built Plant ceiling.
3. **Tree placement/growth redesign** (the 90–95 % of Trees) only if the user accepts new
   Plant placement and growth; the shape pass is ready and cheap.
4. **Rivers**: high risk; estimate first how many points see an edge and prototype the
   whole-number edge list on a small set.
5. **World map build**: only if a new world's 70 s matters after the cached-load work; the
   redesign is the largest.

## Second card and exactness command

The branch is `proto/ground-gpu-trial-562-3`. The trial code is commit `6885fe8c`; this write-up
is the last commit on the branch (its hash is the branch head). On the AMD dev box (Linux, RADV
RENOIR):

```sh
git fetch origin
git checkout proto/ground-gpu-trial-562-3
cargo build --release -p render --example ground_gpu_trial_3
./target/release/examples/ground_gpu_trial_3 --adapter 0 --exact
```

Expected: `GPU against CPU twin: 0 of 62976 Voxels differ`, `Output hash of the GPU Voxels:
5e4ee21f1f244a09`, exit code 0. The 1024 map is built into the cache folder if absent; the
`--exact` set is deterministic across threads and machines.

On the 4090 PC:

```sh
cargo run --release -p render --example ground_gpu_trial_3 -- --exact
cargo run --release -p render --example ground_gpu_trial_3 -- --backend dx12 --exact
cargo run --release -p render --example ground_gpu_trial_3 -- --backend dx12 --fallback --exact
cargo run --release -p render --example ground_gpu_trial_3
```

## Commands run (4090 PC, `CARGO_BUILD_JOBS=5`, `QUIET` and other clients checked)

```sh
cargo run --release -p render --example ground_gpu_trial_2b -- --exact
cargo run --release -p render --example ground_gpu_trial_2b
cargo run --release -p planet-gen --example trial_tree_split
cargo run --release -p render --example ground_gpu_trial_3 -- --exact
cargo run --release -p render --example ground_gpu_trial_3 -- --backend dx12 --exact
cargo run --release -p render --example ground_gpu_trial_3 -- --backend dx12 --fallback --exact
cargo run --release -p render --example ground_gpu_trial_3
cargo fmt --all --check
cargo clippy --release -p render --example ground_gpu_trial_3 -- -D warnings
cargo clippy --release -p planet-gen --example trial_tree_split -- -D warnings
```

## Not measured

- A frame-time run beside the renderer with this shape pass; only its compute time was timed.
- Upload, readback and ask-to-usable times for the shape pass.
- The omitted Plant rules (leaf shell/holes, claims centre, bark, snow, pale leaves, fins,
  snags) in whole numbers; their cost and differences.
- Other Plant layers (blades, undergrowth, curtains, mangroves, seagrass, kelp).
- Strata, rivers, Formations, Caves, proofs, has-plants and World map build on the GPU.
- The low-end profile.
