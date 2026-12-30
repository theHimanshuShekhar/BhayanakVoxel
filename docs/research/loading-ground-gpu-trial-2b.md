# Loading: the other Ground stages on the GPU, a trial (#562, part 2b)

A throwaway trial on `proto/ground-gpu-trial-562-2b`. It is not for main. It follows
[part 1](loading-ground-gpu-trial.md). The generator read here is `origin/main` at `c75148a7`
(merged into this branch).

**Words used here.** A *tile* is a 64 × 64 grid of surface points. A *twin* is a CPU copy of a GPU
program that uses the same whole-number maths. A *stage* is one step of the Ground generator.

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
split "terrain" by stage. The height-tile costs per stage are measured below.
