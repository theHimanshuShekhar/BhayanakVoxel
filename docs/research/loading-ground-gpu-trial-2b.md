# Loading: the other Ground stages on the GPU, a trial (#562, part 2b)

A throwaway trial on `proto/ground-gpu-trial-562-2b`. It is not for main. It follows
[part 1](loading-ground-gpu-trial.md). The generator read here is `origin/main` at `c75148a7`
(merged into this branch).

**Words used here.** A *tile* is a 64 × 64 grid of surface points. A *twin* is a CPU copy of a GPU
program that uses the same whole-number maths. A *stage* is one step of the Ground generator.

## Short answer

**No new numbers yet.** Only the stage table (a paper study) is done. No stage in this part was
ported, run on the GPU or timed. So we cannot yet say which stages are exact or how fast they
are. Do not use this file for the go or no-go decision until the port is done.

## Stage table (paper study)

"Easy", "hard" and "not practical" are our **estimates** from reading the code. Paths are under
`crates/planet-gen/src`. No stage needs `sin`, `cos` or `exp`. All stages use `f64` today.

| Stage | Code | Reads | Special maths and state today | Verdict |
|---|---|---|---|---|
| World map lookup | `world_map.rs:2240`, `:3177`, `:3203` | Baked map: 6 × 4096² = 100.7 million texels. Height needs elevation, roughness and drainage (4 bytes a texel = 384 MiB for the whole map) | `sqrt` and divide (cube-face projection); per-thread cell cache | **Easy.** Integer divide and integer square root. A real version uploads only a window of the map |
| Warp | `world_map/warp.rs:173`, `:310` | No map. 5 octaves × 3 axes of value noise with a 64-bit hash | per-thread corner and point caches | **Easy** but costly: up to 120 corner hashes a point. It is evaluated on whole lattice points, which suits integers |
| Roughness | `detail.rs:135`, `:159` | Two map values | none | **Easy.** Straight ramps and one cubic |
| Ridged layer | `detail/ridged.rs:106`, `:261` | Corner vectors made from the map's slope at lattice corners | `sqrt`; two per-thread caches (8192 vectors, 5 × 512 cells) | **Blend: easy. Corner vectors: hard.** They need the warp and the slope at each corner. Better made on the CPU and sent |
| Rivers and lakes | `rivers.rs:524`, `:726`, `:1149` | River routes and lakes near the brick, as short curved lines | `sqrt`; `Vec` lists; about 400 lines of branches in the shaping pass | **Hard.** The CPU would still find the lines. The GPU part is a long rewrite, with exactness risk in every distance |
| Glaciers (ice height) | `world_map/glacier.rs:362`, `rivers.rs:449` | Sparse ice heights, 4 × 4 around a point | a cubic spline | **Easy.** Crevasses are a second, medium job |
| Strata steps (height) | `strata.rs:449`, `:716` | Province map, bed tables | per-brick cell cache (`Rc`) | **Medium.** CPU sends the bed table of the cell; the GPU does the step |
| Strata and Material (fill) | `planet.rs:1732`, `:1848`, `planet/surface.rs` | Biome table, Province beds, weights of up to 4 map corners | `OnceCell`, per-thread caches | **Medium to hard.** Part 1 did the no-Province core. Province beds and surface rules are many branches |
| Formations | `formation.rs:907`, `:1129` | Shapes placed per region (arch, cliff, spire, stand) | trait objects (virtual calls), `sqrt`, `Vec` | **Not practical as written.** It needs one flat shape list and one shader test per shape kind |
| Caves | `caves.rs:261`, `:635` | A list of tubes per region, built by the CPU | `sqrt`; lists built by walking | **Easy for the Voxel test** (distance to a tube). Building the tubes stays on the CPU |
| Trees and Plants | `planet/trees.rs`, `planet/trees/` | Tree species and places | recursion-like crown building, many `Vec`s | **Not practical.** Keep on the CPU (5% of load) |
| Proofs and bounds (skip empty bricks) | `planet.rs:1038`, `detail.rs:419` | Bounds on every stage | interval maths in `f64` | **Do not port.** They must be redesigned: integer maths needs new bounds with the rounding added, on the CPU. A GPU could also just build each brick and report "all one Material" |

### What each stage costs on the CPU

#561 measured the spawn load (`docs/research/loading-ground-tiles-trial.md` on
`proto/ground-tiles-561`, **measured** there on a loaded PC): terrain 75% of CPU for the streaming
jobs and 86% for the spawn ring; proofs 9% and 0%; trees 5%; the rest 11% and 10%. #561 did not
split "terrain" by stage. We did not measure it either: the share of each stage is **unknown**.

In the table, "Ported?" is **no** for every row. Differences and speed are **not measured**.

## Check on a second graphics card

This part has no exactness mode yet. Part 1's example runs on this branch and takes an adapter
choice. It covers only part 1's two stages (detail heights and level-0 brick fill):

```sh
cargo run --release -p render --example ground_gpu_trial -- --adapter N
```

`N` is the adapter's place in the Vulkan adapter list. Look for the difference counts: they must be
0. Its main buffers are about 70 MiB. It needs the 4096 World map, so a machine with no cached map
builds one first. It also runs its timing loops. On the 4090 PC it **builds and lints** after the
merge of `main` (commit `75ef1a6d`). We did **not run it again** after the merge: the graphics card
was 40% busy and another trial was timing on it. It was not run on lavapipe or RADV.

## Handoff

The work stopped at the context limit for one worker.

### Done

- Branch made from part 1's branch, with `origin/main` (`c75148a7`) merged in (`75ef1a6d`). The
  one conflict was part 1's write-up; we kept `main`'s copy.
- The stage table above.
- `crates/planet-gen/src/trial.rs`: a hidden, read-only door to the generator for the trial. It
  gives the map's texel fields, today's warp, today's lookup, today's height (map plus detail and
  ridged layer), and today's ridged corner vectors. Three items got wider visibility. No output
  changes. `cargo fmt --check` and `cargo clippy -p planet-gen -D warnings` pass. Nothing calls
  the module yet. Goldens and tests were not run.

### Remaining

1. New example `crates/render/examples/ground_gpu_trial_2b.rs` and one `.wgsl`: lookup, warp,
   roughness and ridged layer, chained with part 1's detail into one height tile. Add
   `--adapter N` and `--exact` (small set, map size 1024, buffers under 1 GB).
2. Glacier ice spline, then rivers (step 2 of the brief).
3. Strata and Material choice for brick fill (step 3).
4. Estimates for Formations, Caves, trees and proofs (step 4).
5. Test places: spawn, a coast, the highest ground, a Glacier, a river.

### Notes for the port (from reading the code; not tested)

- **Points.** Part 1's lattice point `at` times 2 is the place in Voxels. The warp uses the same
  lattice point.
- **Lookup** (`world_map.rs:3203`). The face is the largest axis. The result does not depend on the
  length of the direction, so there is no need to make it a unit vector. `unwarp(a)` is
  `sign(a) × (sqrt(1 + 3|a|) − 1)`. With ratios in Q30 (30 fraction bits) this needs a 64-by-32-bit
  divide and a 64-bit integer square root, both as bit loops.
- **Map upload.** Send each face with a 1-texel border filled from `trial::texel_fields`. That
  handles face edges and cube corners on the CPU. It already includes the elevation stretch.
  Elevation in 1/16 Voxel (24 bits) plus roughness (8 bits) is 4 bytes a texel.
- **Warp** (`world_map/warp.rs`). The octave sizes (192, 92, 61, 46, 12) are **metres**: in Voxels
  the move is 20 times that. Value noise, cubic fade `t²(3 − 2t)`, hash at `lib.rs:188`.
- **Roughness** (`detail.rs:135` to `:163`). The calm-to-rough ramp ends at 12,000 Voxels. The
  ridged share fades in from 150 m to 400 m.
- **Ridged** (`detail/ridged.rs`). Cells 4096, 1024, 256, 64, 16. Height of an octave is share ×
  cell × 2 Voxels. Its shape is `1 − 1.5 × | 1.5|n| − 2/3 |`. Its fade is the same as part 1's
  `fade_fixed`. Corner vectors come from `trial::ridged_corner` (made in `f64` on the CPU); round
  them to Q14 and upload them. A real version must make them in whole numbers.
- **32-bit products.** A blend with a Q16 fraction fits in 32 bits if the difference is split into
  its high and low 16 bits. No 64-bit type is needed for the blends.
- **Reuse part 1** with `#[path = "ground_gpu_trial.rs"] mod part1;` and make its tile and detail
  functions `pub(crate)`. Part 1 compared its detail with its own `f64` copy, without the roughness
  scale. Compare with `trial::height_today` instead.
- **CPU threads.** Use `machine::par_map` and `machine::threads()`.

## Commands run

All on the 4090 PC (Windows), branch `proto/ground-gpu-trial-562-2b`, `CARGO_BUILD_JOBS=5`:

```sh
cargo fmt --check
cargo clippy --release -p planet-gen -- -D warnings
cargo clippy --release -p render --example ground_gpu_trial -- -D warnings
cargo build --release -p render --example ground_gpu_trial
```
