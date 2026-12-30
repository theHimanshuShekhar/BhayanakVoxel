# GPU trial part 2c: point positions, ridged corners and Glacier ice on the GPU (#562)

Throwaway trial. It builds on part 2b ([loading-ground-gpu-trial-2b.md](loading-ground-gpu-trial-2b.md)).
Every number here is marked **measured** or **estimated**.

## Short answer

- Three more parts of the height tile now run on the GPU: point positions, ridged corner
  vectors and Glacier ice height.
- The GPU differs from its CPU twin at **0 points** in every stage (measured: both modes on AMD, `--exact` also on llvmpipe).
- The CPU work per tile is now almost gone: **0.15 ms for 591 tiles** (measured). In part 2b it
  was 30 ms for points and 9.2 ms for corners, on the 4090 machine.
- On the AMD chip, ask-to-usable is now mostly GPU time: 62.9 ms, of which 60.7 ms is the two
  GPU passes (measured, busy machine). **The 4090 has not been run yet.**
- Rivers and lakes are not ported. A design is below.

## What was built

All of it is in `crates/render/examples/ground_gpu_trial_2b.rs` and `.wgsl`, with a few
read-only hooks in `crates/planet-gen/src/trial.rs`. No game code changed.

1. **Point positions.** The CPU sends 16 bytes a tile (origin, face, level). The GPU makes each
   point in whole numbers: a Taylor sine and cosine, and a Newton inverse square root.
2. **Ridged corner vectors.** A first compute pass fills them. It warps the corner, reads the
   World map, works out the slope from four texels (and across cube edges), and normalises with
   a whole-number square root. The CPU only sends a box of cells per tile and octave.
3. **Glacier ice height.** A sparse table: one place per 32×32 texel tile, then the tiles that
   have ice. The GPU runs the B-spline at the ice's edge and the monotone cubic in whole
   numbers. The height pass now writes the surface that is seen: ice or ground. Crevasses and
   rubble stripes are left out.

After steps 1 and 2, every input except the World map, the ice table, the tile records, the
boxes and the fixed settings comes from whole-number maths.

The CPU still uses `f64` once per map to build those fixed settings, as before.

## Exactness (measured)

GPU against CPU twin. Each row is 0 points different.

| set | size in the full run | what it covers |
|---|--:|---|
| main tiles, all stages | 591 tiles, 2,420,736 points | Spawn, coast, highest ground, Glacier, river |
| ridged corner vectors | 62,336 | the main tiles' corners |
| corners on cube edges and corners | 43,008 | 1,544 read past one face edge, 14 past two; full strength |
| Glacier tiles | 128 tiles, 524,288 points | 375,537 points with ice; 219,685 covered by it |
| made-up ice on face edges | 40 tiles, 163,840 points | 33,318 points with ice read across a face edge |

Two test sets were needed, because the main set does not reach these branches:

- No Glacier on the 1024 or 4096 map comes within 2 texels of a face edge. So the trial puts
  made-up ice there.
- In the full run the main set's Glacier tiles have **0 points with ice**. Their direction is
  taken before the warp moves them. The Glacier tiles set is the real test of the ice.

Each new counter was shown to fail (measured in `--exact`), then the constant was put back:

| broken on the GPU only | result |
|---|---|
| sine and cosine constant (step 1) | 163,840 point positions differ |
| ridge turn 0.84 (step 2) | 872 corner vectors, 42,790 edge corners, 34,805 full heights differ |
| face-edge normal in the slope (step 2) | only the edge corners differ: 4,259 |
| cubic coefficient (step 3) | 196,496 ice tops differ in the Glacier tiles |
| across-face step for ice (step 3) | only the made-up ice differs: 96,396 |
| B-spline cover threshold (step 3) | 716 ice tops differ in the Glacier tiles |

Output hashes (measured on AMD). The final `--exact` hashes are the same on llvmpipe.

| mode | after step | heights | main words |
|---|---|---|---|
| `--exact` | 2b (before) | `00c29862cb686ff9` | `319730b7673ec9d3` |
| `--exact` | 1 | `32f3f891962ef129` | `02d73162e7a734a9` |
| `--exact` | 2 | `84634fe270c1e32c` | `22b02f35d4307468` |
| `--exact` | 3 | `5cc71ee98401cf75` | `261814ae10de4df5` |
| full | 1 | `0a0c6590649563e6` | `75f561fc087c6396` |
| full | 2 | `622fe6e198e86be4` | `647a5eb7535faf15` |
| full | 3 | `622fe6e198e86be4` | `4f92191a1dd9a8b6` |

Step 1 changed the hashes because the points are now made in whole numbers. Step 2 changed them
because the corner vectors are. Step 3 changed them because there are two more words per point
and the height pass writes ice where ice covers. The Glacier tiles' words hash is
`7d0014ee620a9a9c` (`--exact`) and `e6328b3ba39219b4` (full).

## Twin against today's generator (measured, full run, mm)

"Today" is today's `f64` generator without rivers, lakes and strata steps.

| stage | mean | 99 in 100 | worst |
|---|--:|--:|--:|
| point position (before rounding to the lattice) | 0.19 | 0.33 | 0.44 |
| lookup, no warp: elevation | 0.12 | 0.69 | 1.36 |
| warp: place on the ground | 2.32 | 6.33 | 56.54 |
| lookup after warp: elevation | 0.87 | 6.79 | 84.03 |
| full height (without ice) | 2.35 | 16.07 | 174.54 |
| full height, same lattice point as today | 2.29 | 15.74 | 31.48 |
| full height, another lattice point | 13.16 | 115.93 | 174.54 |
| Glacier ice top, where both have ice (375,535 points) | 0.88 | 6.92 | 57.52 |
| surface, where today shows ice (219,522 points) | 0.59 | 4.87 | 64.07 |

- **13,958 of 2,420,736 points (0.58%) round to a neighbouring lattice point.** The lattice is
  10 cm. All of the growth of the worst case, from 31 mm to 175 mm, comes from these points. The
  warp's short octave is steep there.
- Ridged corner vectors differ by at most 0.0004 of their longest length of 1.
- At the ice's edge, a point can flip between ice and no ice: 9 of 524,288 points (full), 19 of
  262,144 (`--exact`). One such point in `--exact` moves the surface by 16.2 m, the ice's
  thickness there.

## What the CPU still does

| work | how often | cost |
|---|---|--:|
| tile record, 16 bytes | each tile | 0.002 ms for 591 tiles (measured) |
| ridge boxes, 160 bytes: four corner points, then cells per octave | each tile | 0.15 ms for 591 tiles (measured) |
| upload, encode, submit, wait, read back | each batch | not measured apart |
| World map buffer, 384 MiB, and ice table, 6.4 MiB | once per map | not measured |

The read back is 4 bytes a point: 9.7 MB for 591 tiles (computed). The game would not need it
if the mesh were also made on the GPU.

## Times on the AMD chip (measured; NOT 4090 numbers)

AMD Radeon integrated graphics (RADV RENOIR) on the Linux dev box. **The machine was busy**
(load average about 9, shared with other workers). Medians of 5 runs after one warm-up, ms.
The "today" column used 5 CPU threads in this run.

| tiles | CPU records | CPU boxes | GPU corner pass | GPU height pass | ask to usable | today, 1 thread | today, 5 threads |
|--:|--:|--:|--:|--:|--:|--:|--:|
| 64 | 0.000 | 0.04 | 0.26 | 6.41 | 7.3 | 134 | 54 |
| 256 | 0.002 | 0.11 | 0.82 | 25.53 | 27.8 | 535 | 149 |
| 591 | 0.002 | 0.15 | 1.78 | 58.88 | 62.9 | 1116 | 340 |

The height pass was 55 ms before the ice was added (step 2, also busy). The two runs are not a
clean comparison.

On the 4090, part 2b's GPU pass was 1.81 ms and ask-to-usable 46 ms. I **estimate** that
ask-to-usable now falls to under 10 ms there, because the 39 ms of CPU point and corner work is
gone. Only a run can show it.

## Rivers and lakes: a design (nothing built)

Today (`crates/planet-gen/src/rivers.rs`): `Near::scan` (`:726`) collects the river edges and
lake texels near a brick. `shape_cached` (`:1149`) then loops over them for each point.

**Records.**

- Build the edges once per map (or once per new area) on the CPU, round them to whole numbers,
  and upload one table. Each tile sends only a list of edge numbers and lake numbers.
- Edge, about 128 bytes (estimated): 7 polyline points (3 × `i32`, on the sea sphere in
  1/256 lattice point, as `fine` is), 2 half-widths, 2 water levels (1/256 Voxel), a bounding
  cap (centre and radius), the fall fields (`straight`, `past`, `past_along`), and two node
  numbers.
- Lake: a centre and a level, 16 bytes.
- The node numbers replace the test `flows`, which compares two `f64` points within 1e-9.

**Whole-number distance.**

- Put the warped point back on the sea sphere (`w * R / |w|`).
- Differences to the points are under about 10 km, so under 2^25 in these units. Squares fit in
  64 bits.
- Project on each of 6 segments. The share along a segment needs a 64-bit ratio: shift both
  sides down until the divisor fits 32 bits. Then `isqrt64`, which the trial already has.
- Ties take the first segment, as today.

**Branches that become tables or fixed data.**

- `depth(hw)` and the wall slope: compute per edge end on the CPU, or a small table by
  half-width.
- `smoothstep`: whole-number Q16, as `smooth_q16` already does.
- The channel fold (cut, then lift, then ground) ports as it is: greatest and least only.
- The junction rule compares every reached edge with every other. The GPU needs a fixed array of
  reached edges (today: 12, plus a spill list).
- Falls, curtains and plunge pools (`rivers/falls.rs`): keep on the CPU at first.

**Expected risk: high.**

- We have not measured how many edges reach one point. That sets the array size and the cost.
  Measure it first.
- The junction rule and the falls have many special cases. Each is a place for the GPU form to
  differ from today's.
- A small error moves a water line or a channel floor, which a player can see.

**A cheaper way (to compare):** the GPU makes the ground, and the CPU fixes only the points of
tiles that a river or lake reaches. This keeps the river code, but those tiles pay a CPU cost
and a read back.

## Choices for the user (not decided here)

1. Is a move of up to one lattice step (10 cm) for 0.58% of points acceptable? It gives height
   differences up to 175 mm.
2. The whole-number formulas change the ground slightly. Adopting them needs a new
   `GENERATOR_VERSION`.
3. Is it acceptable that single points at a Glacier's edge flip between ice and ground?
4. Rivers: port them fully, or keep them on the CPU for the tiles that have them?

## What is left

- Rivers, lakes, falls and the sea's water.
- Strata steps, Materials, trees and the other rows of part 2b's stage table.
- Glacier crevasses and rubble stripes.
- The 4090 run of this part.

## Traps for the next worker

- `--exact` must keep exit code 1 on any difference.
- The main tile set does not reach the face-edge branches. Keep the three extra sets.
- `ridge_corners` finds a corner's box by binary search, so box offsets must never decrease.
  A skipped octave still needs its two entries.
- `from` is a reserved word in WGSL. The shader is only checked when the program runs.
- The ice table is built from `Glaciers::texels()`. The height stretch of a changed Relief
  (`stretch`) is not applied; game maps have 1.

## Commands

```sh
git checkout proto/ground-gpu-trial-562-2c
cargo fmt --check
cargo clippy --release -p render --example ground_gpu_trial_2b --example ground_gpu_trial -- -D warnings
cargo build --release -p render --example ground_gpu_trial_2b
# Linux dev box: the render group gives access to the AMD chip. Adapter 1 is llvmpipe.
sg render -c './target/release/examples/ground_gpu_trial_2b --adapter 0 --exact'
sg render -c './target/release/examples/ground_gpu_trial_2b --adapter 0'
# The 4090 PC (the program stops if the QUIET file is there):
cargo run --release -p render --example ground_gpu_trial_2b -- --exact
cargo run --release -p render --example ground_gpu_trial_2b
```

On the 4090, check the printed adapter list. Add `--adapter N` if adapter 0 is not the 4090.
