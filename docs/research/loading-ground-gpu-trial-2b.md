# Loading: the other Ground stages on the GPU, a trial (#562, part 2b)

A throwaway trial on `proto/ground-gpu-trial-562-2b2`. It is not for main. It follows
[part 1](loading-ground-gpu-trial.md). The generator read here is `origin/main` at `c75148a7`.

**Words used here.** A *tile* is a 64 × 64 grid of surface points. A *twin* is a CPU copy of a GPU
program that uses the same whole-number maths. A *stage* is one step of the Ground generator.

## Short answer

**A full-detail height tile runs exactly on the GPU, up to and including the ridged layer.** The
numbers below are **measured** on the RTX 4090 PC (Windows, 16 threads), unless marked
**estimated**.

- **Exact:** the GPU and its twin differ at 0 of 2,420,736 points, at every stage.
- **The GPU pass alone is very fast:** 1.81 ms for 591 tiles (about 326,000 tiles a second). Today
  the CPU needs 92 to 127 ms for the same tiles on 16 threads, and about 1 s on one thread.
- **From ask to usable heights, the gain is only 2 to 3 times:** 46 ms for 591 tiles. The CPU still
  makes the point positions (30 ms) and the ridged layer's corner vectors (9 ms). Both can
  probably move to the GPU (not tried).
- **It is not the same ground as today.** Heights differ by 2.3 mm on average and 31.5 mm at worst.
  A Voxel is 50 mm, so some Voxels would change. Using it means a new `GENERATOR_VERSION` and new
  goldens.

**Not known yet:** any other graphics card; a low-end machine; rivers, Glaciers, strata, brick
fill, Formations, caves, trees and proofs; and the cost inside the real loader.

## What was built and tested

Example `crates/render/examples/ground_gpu_trial_2b.rs` with `ground_gpu_trial_2b.wgsl`. One pass
does the World map lookup, warp, second lookup, roughness, ridged layer and part 1's detail. The
GPU uses whole numbers only.

The test uses 591 full-detail tiles around five places: Spawn, a coast, the highest ground
(4,474 m), a Glacier and a river. The Glacier place tests the ground there, **not** the ice. The
river place does not test river shaping. The ridged layer is on at 60% of the points.

### GPU against the twin

| Stage | Points that differ (of 2,420,736) | Count after one constant was broken on purpose |
|---|--:|---|
| World map lookup, no warp | 0 | 1,179,683 (of 2,420,736) |
| Warp | 0 | 38,883 (of 163,840) |
| Lookup after warp | 0 | rose with the warp: 1,533 |
| Roughness | 0 | 99,623 (of 163,840) |
| Ridged layer | 0 | 65,536 (of 163,840) |
| Part 1 detail | 0 | 12,112 (of 163,840) |
| Full height (also the timed pass) | 0 | rose in each case except the lookup one, which did not check it |

The right column shows that each counter can fail. The constants were restored after each try.

### Twin against today's generator

Difference in millimetres. We did not look for the cause of the largest differences.

| What is compared | Mean | 99 in 100 are below | Worst |
|---|--:|--:|--:|
| Elevation from the lookup, no warp | 0.12 | 0.70 | 1.32 |
| Place after the warp (distance on the ground) | 2.23 | 5.82 | 10.20 |
| Elevation from the lookup after the warp | 0.81 | 6.59 | 16.16 |
| Full height | 2.30 | 15.72 | 31.48 |

"Today" is `trial::height_today`: map, warp, roughness, ridged layer and detail. It has no rivers
and no Glaciers, so both sides do the same work.

### Times

Milliseconds. Medians of 5 runs after one warm-up. The runs waited until no other build or test
was running; the graphics card was at 0% and 1,400 MiB at the start. Two rounds agreed; the table
shows both where they differ by more than 5%.

| Tiles | CPU: point positions | CPU: corner vectors | GPU pass | Ask to usable | Tiles/s, GPU pass | Tiles/s, ask to usable | Today, 1 thread | Today, 16 threads |
|--:|--:|--:|--:|--:|--:|--:|--:|--:|
| 64 | 2.6 | 1.2 | 0.21 | 4.7 | 304,000 | 13,500 | 102 | 10.5 |
| 256 | 11 to 12 | 4.1 to 4.4 | 0.80 | 18 to 21 | 321,000 | 12,400 to 14,400 | 422 | 39 |
| 591 | 30 | 9.2 | 1.81 | 46 | 326,000 | 13,000 | 959 to 1,131 | 92 to 127 |

- *Ask to usable* is: make the points and corner vectors, send them, run the pass, read the
  heights back. Buffers are made before the clock starts.
- Today's time also includes making the point positions, from the same code.
- Both sides compute every tile point. At full detail about 4 points share one 10 cm lattice point.
  Sharing them could cut both sides (not tried).
- Sent for 591 tiles: 37 MiB of points and 519 KiB of corner vectors (46,065 vectors).
- The GPU time of each single stage was not measured.

## Stage table

Verdicts for stages that are not ported are **estimates** from reading the code. Paths are under
`crates/planet-gen/src`. No stage needs `sin`, `cos` or `exp`. All stages use `f64` today. A "hard"
or "not practical as written" verdict is not a final no: the last column says what must change.

| Stage | Code | Ported? | Verdict | What a GPU version needs |
|---|---|---|---|---|
| World map lookup | `world_map.rs:2240`, `:3177`, `:3203` | **Yes, exact** | Done | The trial sends the whole map: 384 MiB. The low-end scene limit is 512 MiB, so the game must send only a window around the player |
| Warp | `world_map/warp.rs:173`, `:310` | **Yes, exact** | Done | Nothing more |
| Roughness | `detail.rs:135`, `:159` | **Yes, exact** | Done | Nothing more |
| Ridged layer: blend | `detail/ridged.rs:106` | **Yes, exact** | Done | Nothing more |
| Ridged layer: corner vectors | `detail/ridged.rs:261` | No, made on the CPU in `f64` | Medium | A small first GPU pass: warp, lookup and slope at each corner, with whole-number square root. About 5,000 corners for each 262,000 points |
| Point positions (tile projection) | the example's `tile_points` | No, made on the CPU in `f64` | Medium | A whole-number form of the cube-face projection, or another projection |
| Rivers and lakes | `rivers.rs:524`, `:726`, `:1149` | No | Hard | The CPU finds the lines and sends flat, fixed-size records. Rewrite the shaping pass (about 400 lines) with whole-number distances. Replace branches with cross-section tables where possible |
| Glaciers (ice height) | `world_map/glacier.rs:362`, `rivers.rs:449` | No | Easy | Send the sparse ice heights as a table; a whole-number cubic spline. Crevasses are a second, medium job |
| Strata steps (height) | `strata.rs:449`, `:716` | No | Medium | The CPU sends the bed table of each cell; the GPU does the step |
| Strata and Material (brick fill) | `planet.rs:1732`, `:1848`, `planet/surface.rs` | No (part 1 did the core without Provinces) | Medium to hard | Turn biome tables, Province beds and surface rules into flat tables |
| Formations | `formation.rs:907`, `:1129` | No | Not practical as written | One flat shape list and one whole-number distance test for each shape kind, in place of trait objects. Sort shapes into bricks first |
| Caves | `caves.rs:261`, `:635` | No | Easy for the Voxel test | The CPU keeps building the tube list; the GPU tests distance to each tube |
| Trees and Plants | `planet/trees.rs`, `planet/trees/` | No | Not practical as written | Turn each tree into a flat list of simple shapes, or into baked Voxel stamps, that the GPU writes into bricks. This can change how trees look. Trees are 5% of load |
| Proofs and bounds (skip empty bricks) | `planet.rs:1038`, `detail.rs:419` | No | Do not copy them | New integer bounds that include the rounding, or let the GPU build each brick and report "all one Material" |

### What each stage costs on the CPU

#561 measured the spawn load (`docs/research/loading-ground-tiles-trial.md` on
`proto/ground-tiles-561`, **measured** there on a loaded PC): terrain 75% of CPU for the streaming
jobs and 86% for the spawn ring; proofs 9% and 0%; trees 5%; the rest 11% and 10%. #561 did not
split "terrain" by stage, and we did not either.

## Check on a second graphics card

```sh
cargo run --release -p render --example ground_gpu_trial_2b -- --adapter N --exact
```

`N` is the adapter's place in the Vulkan adapter list; the program prints the list. `--exact` uses
40 tiles and a 1024 World map (built in about 10 s, in its own cache folder), keeps buffers under
1 GB, runs no timing loops, and ends with exit code 1 if anything differs. It needs a Vulkan card
with timestamp queries.

Result on the RTX 4090 (driver 621.47): 0 differences; GPU heights hash `00c29862cb686ff9`, GPU
words hash `319730b7673ec9d3`. The count of differences must be 0. The hashes should match too,
but the World map and point positions are made in `f64`, so another operating system's maths
library could change them.

## Handoff for later workers

Left to do: the Glacier ice spline (not started: this worker reached its context limit), rivers and
lakes, strata, brick fill, Formations, caves, trees, proofs, ridged corner vectors and point
positions on the GPU, the second-card check, a low-end run, and GPU time for each stage.

**To add a stage**, reuse the harness in `ground_gpu_trial_2b.rs`:

1. Write the stage in the `.wgsl` file, and add its words to the output of `chain`. Raise `WORDS`.
2. Write the same formulas in `Twin::stages`.
3. Add a line to `STAGE_NAMES`. The difference count then appears by itself.
4. Break one constant for a moment and check that the count rises.

`part1::make_gpu` picks the adapter; `Trial::run` runs one entry point and reads it back.

**Traps found:**

- Warp totals are always even numbers. A test change of `+ 512` to `+ 513` does nothing there.
- The 2b shader has its own copy of the detail loop (`detail_height`). Changing the loop in part
  1's shader does not test it.
- The Rust code replaces the text `// STAGES` with part 1's functions. Write that text only once.
- A blend with a Q16 fraction fits in 32 bits if the difference is split into its high and low
  16 bits. No 64-bit type is needed.

## Commands run

All on the 4090 PC, with `CARGO_BUILD_JOBS=5`:

```sh
cargo fmt --check
cargo clippy --release -p render --example ground_gpu_trial_2b --example ground_gpu_trial -- -D warnings
cargo run --release -p render --example ground_gpu_trial_2b
cargo run --release -p render --example ground_gpu_trial_2b -- --exact
```

The client tests and the 4090 bench were not run. The goldens were not run; no generator output
changed.
