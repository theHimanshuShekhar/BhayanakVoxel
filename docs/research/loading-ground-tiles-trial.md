# Loading: ground tiles in whole numbers, a CPU trial (#561)

A trial on `proto/ground-tiles-561`, not for main. It asks how much faster ground loads when its
height is worked out once per surface point, in tiles that every brick above and below shares,
instead of proving each brick to be air or rock. The design is in
[loading-generator-audit.md](loading-generator-audit.md).

## The answer

**CPU tiles as built are not today's exact world.** They reproduce across runs and threads (same
tile and fill hashes at 1, 4 and all threads), but every measured fill hash differs from today's
terrain hash, and the change is both shape and Material (section 3). At the border level 0 jobs,
for example, 80,687 of 246,721 bricks differ: 88,062 Voxels change shape (air, water or rock) and
131,274 change only Material — 219,336 Voxels, 0.17% of the brick volume. Tiles could be made
exact in principle, but only by aligning them with today's per-Voxel sample columns and carrying
or working out the exact Material rules (including cliff vines and coarse exposure), which adds
data and per-Voxel work and gives up much of the cheap fill speed-up; or by using tiles only for
proofs and keeping today's terrain, which gives up the fill speed-up. Neither exact version was
built or measured (section 4).

On the Linux box (12 shared threads) the completed `tiles` runs are the spawn and border. For the
main streaming `jobs` load over 100 m, levels 0–4, building and filling tiles cut the terrain
stage against today's `terrain_only`:

- **spawn:** 188.7 to 46.9 CPU s, **4.02× faster** (fill alone 30.0 CPU s, 6.3×);
- **border:** 217.8 to 42.7 CPU s, **5.10× faster** (fill alone 27.9 CPU s, 7.8×).

Both loads together (ring plus jobs): spawn 275.3 to 145.8 CPU s (1.89×), border 293.5 to 114.0
CPU s (2.57×). The startup ring does not gain at the spawn: 86.6 to 98.9 CPU s (0.88×, 14%
slower); at the border it is 75.7 to 71.3 CPU s (1.06× faster). These are terrain-only comparisons;
proofs, Plants and water entries are excluded. All times are **Linux**; the 4090 PC's 5 s / 30 s
pass marks and quiet absolute times are not measured.

**Fill speed-up at 1 and 4 threads is not measured.** Timings were recorded only at all threads.
Spawn's `--check 4,1` and border's `--check 4` re-ran tile building and fill at 4 and 1 threads
only to check that the hashes matched; they recorded no times.

| place | load | today CPU s (Linux) | tiles CPU s (Linux) | today / tiles | decided by tile ranges | bricks differ | shape Voxels | Material Voxels | Voxels differ | tiles MiB | height change |
|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|
| spawn | ring | 86.6 | 98.9 | 0.88 | 53.3% | 71,891 | 15,172 | 143,885 | 159,057 | 16.8 | not measured |
| spawn | jobs | 188.7 | 46.9 | 4.02 | ≈42% | 169,351 | 210,323 | 264,046 | 474,369 | 217.5 | not measured |
| spawn | both | 275.3 | 145.8 | 1.89 | — | 241,242 | 225,495 | 407,931 | 633,426 | 234.3 | not measured |
| border | ring | 75.7 | 71.3 | 1.06 | 97.7% | 42,773 | 14,787 | 79,186 | 93,973 | 16.5 | not measured |
| border | jobs | 217.8 | 42.7 | 5.10 | ≈43% | 166,830 | 161,349 | 316,293 | 477,642 | 209.5 | not measured |
| border | both | 293.5 | 114.0 | 2.57 | — | 209,603 | 176,136 | 395,479 | 571,615 | 226.0 | not measured |

"today" is today's `terrain_only` CPU; "tiles" is tile building plus fill; "decided by tile ranges"
is the share of bricks the tile height/water ranges alone decide (no Voxel loop; every other brick
was filled from tiles, `left to today` 0.0% in every measured row). Jobs shares are weighted from
the rounded per-level shares in section 3; "both" is ring plus jobs in one table row only, with
their tiles kept separately (no shared cache in this tool). Voxels differ is shape plus Material.
`bricks differ` counts bricks with any differing Voxel; the tool does not split those bricks into
shape-changing and Material-only bricks, and it does not count which Material or rule changed —
those splits need an instrumented run (owed).

**Not measured:** coast `tiles` (stopped partway; the file `561-linux/tiles-coast.txt` has only its
header), cliffs, gorge and range `tiles`, pictures and height changes, the 1- and 4-thread fill
times, and the 4090 pass marks. Details are at the end.

## What was built

- `crates/planet-gen/src/planet/tiles.rs`: a tile is 64 × 64 surface points of one face of the
  cube-sphere, one level-`L` Voxel apart at sea level. A point holds the ground's height and water
  (in 1/256 Voxel), the beds' layer plane and Province, the Biomes and the yes-or-no answers that
  pick a Material by depth (bank, rocky, snowy, reef, turf, sea ice, Glacier): 20 bytes, 80 KiB a
  tile. Filling a brick blends the points in whole numbers: a comparison and a table lookup per
  Voxel.
- `crates/planet-gen/src/planet/trial.rs` and `examples/ground_tiles.rs`: the measurements.

What "whole numbers" means here: the points are today's `f64` functions, rounded. IEEE `f64` gives
the same bits on every CPU (ADR 0003), so the tiles are the same on every machine. A GPU would need
the noise itself in fixed point, which this trial does not write.

```sh
cargo run --release -p planet-gen --example ground_tiles -- split
cargo run --release -p planet-gen --example ground_tiles -- tiles
cargo run --release -p planet-gen --example ground_tiles -- pictures --out DIR
```

The world is seed `0xB4A7_A9AC`, the 100 km Planet, at five places (the highest ground, a gorge,
a coast, a Biome border, canyon cliffs) and the spawn.

## The machines

Two machines took part. The spawn's first split was measured on **Windows**, 16 threads, 32 GB,
RTX 4090, shared with up to three other workers that were compiling and measuring at the same time
(CPU load about 100%). The rest is measured on a **Linux** box, 12 shared threads, no GPU, also
shared while measuring (load average about 35 to 70 from other workers). Wall times on both are
therefore too high; Linux CPU seconds are steadier but also inflated when threads share cores. Every
time below is labelled Windows or Linux; the two are not comparable as absolute wall times.

All comparisons are with main at `392610e3`. The worker on `perf/land-cost-482` makes today's path
cheaper without changing a byte; none of that is in these figures.

## 1. Today's split of time

"jobs" is the streaming jobs' load of the ground within 100 m, with their proofs; "ring" is the
startup spawn ring (20 m, no proofs). The stage shares are of the time the threads spent in the four
stages: proof questions, terrain, trees, and everything else (water entries, smaller Plants and
crystals).

Spawn on Windows, one run each, PC load about 100%:

| load | threads | wall s (Windows) | CPU s (Windows) | bricks made | kept | proofs | terrain | trees | rest | CPU µs/brick | hash |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|
| jobs | 16 | 32.11 | 264.2 | 629,246 | 490,873 | 9% | 75% | 5% | 11% | 419.8 | `df9eaa9abb03ca3a` |
| ring | 16 | 9.17 | 104.0 | 2,193,940 | 1,218,393 | 0% | 86% | 5% | 10% | 47.4 | `259b9cabc2cfe7e9` |
| jobs | 1 | 222.17 | 200.6 | 629,246 | 490,873 | 10% | 73% | 5% | 12% | 318.8 | `df9eaa9abb03ca3a` |
| ring | 1 | 97.07 | 79.1 | 2,193,940 | 1,218,393 | 0% | 89% | 3% | 7% | 36.1 | `259b9cabc2cfe7e9` |

- The Windows hashes are the same at 1 and 16 threads. The ring keeps 1,218,393 bricks, the count
  of the game's spawn ring, and the tool's staged brick equals `PlanetSource::brick` on 21,723
  bricks at levels 0, 1 and 3.
- At the spawn, terrain is 73 to 89% of the CPU and the proofs are 9 to 10% of the jobs' load, far
  from the 52% of #544.
- Trees and the rest (water entries and the like), which tiles do not touch, are 16 to 17% of the
  jobs' load: about 34 to 42 CPU s at the spawn. That alone is 2 to 3 s of the 5 s on 16 threads.

The other places on Linux, 12 shared threads, one run each (the spawn's one-thread rows are kept
because they are the Linux determinism check). Every time in this table is Linux:

| place | load | threads | wall s (Linux) | CPU s (Linux) | bricks made | kept | proofs | terrain | trees | rest | CPU µs/brick | hash |
|---|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|
| spawn | jobs | 12 | 155.91 | 259.3 | 629,246 | 490,873 | 9% | 71% | 7% | 13% | 412.0 | `df9eaa9abb03ca3a` |
| spawn | ring | 12 | 52.86 | 101.4 | 2,193,940 | 1,218,393 | 0% | 76% | 10% | 14% | 46.2 | `259b9cabc2cfe7e9` |
| spawn | jobs | 1 | 846.52 | 259.0 | 629,246 | 490,873 | 8% | 75% | 5% | 12% | 411.6 | `df9eaa9abb03ca3a` |
| spawn | ring | 1 | 337.39 | 102.6 | 2,193,940 | 1,218,393 | 0% | 83% | 6% | 11% | 46.8 | `259b9cabc2cfe7e9` |
| border | jobs | 12 | 39.59 | 267.8 | 607,622 | 461,594 | 3% | 79% | 8% | 10% | 440.8 | `d3115661f69e7e31` |
| border | ring | 12 | 21.22 | 114.1 | 4,443,116 | 1,154,377 | 0% | 57% | 21% | 21% | 25.7 | `caf48cede0e685a3` |
| coast | jobs | 12 | 290.28 | 1,791.5 | 603,181 | 477,293 | 1% | 98% | 1% | 1% | 2,970.0 | `a718f85e20e9fe36` |
| coast | ring | 12 | 82.65 | 499.0 | 4,498,682 | 1,227,137 | 0% | 90% | 5% | 5% | 110.9 | `c56dff0f8040ba80` |
| cliffs | jobs | 12 | 1,247.67 | 8,591.2 | 814,309 | 708,652 | 0% | 99% | 0% | 0% | 10,550.4 | `cdb8036a8b84056b` |
| cliffs | ring | 12 | 179.55 | 664.5 | 5,619,215 | 1,857,978 | 0% | 94% | 2% | 4% | 118.2 | `ab0066cb17b958a9` |

- The Linux spawn hashes are identical to the Windows hashes and to each other at 1 and 12
  threads; every split run printed `brick_split = PlanetSource::brick on 21723 bricks at levels 0,
  1 and 3`. The shipping generator is unchanged.
- Terrain is 71% of the spawn jobs load, 79% at the border, 98% at the coast and 99% at the cliffs;
  at the ring it is 57% (border), 76% (spawn), 90% (coast) and 94% (cliffs). Proofs are 0 to 9% of
  the measured loads, far from the 52% of #544 (which timed a different load and included other
  questions).
- Trees and rest, which this trial does not touch, are 20% of spawn jobs, 18% of border jobs, 2%
  of coast jobs and under 1% of cliffs jobs; on the ring they are 24% (spawn), 42% (border), 10%
  (coast) and 6% (cliffs).
- **Not measured:** the Windows five-place run was stopped before a row; on Linux `range` with
  `--reach-m 50` was stopped after 50 minutes having written only its header, and `gorge` was not
  run. `range` and `gorge` split figures are therefore absent, not zero.

## 2. The tiles

The completed `tiles` runs are on the Linux box, 12 shared threads, default 100 m reach. Each tile
is 64 × 64 `Node`s of 20 bytes (height, water and layer plane as `i32`; Province `u16`; two Biome
bytes and flags), 80 KiB a tile raw. The tool keeps every tile a load reads, with no eviction.

| place | load | tiles | tiles MiB | tile CPU ms | µs/point | tile make CPU s (Linux) |
|---|---|--:|--:|--:|--:|--:|
| spawn | ring | 215 | 16.8 | 11.35 | 2.77 | 2.4 |
| spawn | jobs levels 0-4 | 2,785 | 217.5 | 6.07 | 1.48 | 16.9 |
| border | ring | 211 | 16.5 | 13.89 | 3.39 | 2.9 |
| border | jobs levels 0-4 | 2,681 | 209.5 | 5.52 | 1.35 | 14.8 |

The point samples are today's `f64` functions rounded to 1/256 Voxel; every tile has its own
`detail::Cache`, so its content does not depend on what was built before or on the thread count.
The tile hash is taken over sorted keys and the fill hash over the same bricks; the `tiles` run
asserts they agree at all checked thread counts and runs. Spawn (`--runs 3 --check 4,1`) and
border (`--runs 1 --check 4`) both passed those assertions and exited 0. Coast was killed by the
server restart at 02:03 before writing a row; `561-linux/tiles-coast.txt` is kept as a partial
file with headers only. Cliffs, gorge and range have no tile run at all.

## 3. Filling bricks from tiles

`tiles` replays the ring's and the jobs' bricks, builds the tiles they read, fills those bricks
with `brick_from_tiles`, and makes today's `terrain_only` brick for the same coordinates. It
counts the differing Voxels and hashes the terrain-only bricks. Columns:

- `tile CPU s` / `fill CPU s` / `today CPU s` are all Linux process CPU seconds summed over
  threads; wall seconds are in the raw files under `561-linux/` (also Linux). `tile CPU ms` is
  the tile-building CPU per tile; `tiles MiB` is raw point storage.
- `decided by tile`: share of bricks that the tile height/water ranges alone decide (the early
  return filling `Filled.decided`). `decided today`: share that today's own shortcuts skip
  Voxel-by-Voxel (`bricks_worked_out` difference). `left to today`: share where
  `brick_from_tiles` returns `None` (added Formation, Glacier, interior) and the tool calls
  today's `terrain_only`.
- `bricks differ`: bricks with at least one differing Voxel among those filled from tiles;
  `mixed today`: today's bricks that are not one uniform Material; `shape Voxels`: Voxels whose
  air/water/rock class changes; `Material Voxels`: Voxels of the same class with another
  Material. `fill hash` / `today hash`: hashes of all replayed terrain-only bricks (these are not
  the `split` hashes, which include Plants and water entries).

All times in the next table are **Linux**, 12 shared threads:

| place | load | level | bricks | tiles | tile CPU ms | tiles MiB | tiles hash | tile CPU s | fill CPU s | today CPU s | decided by tile | decided today | left to today | bricks differ | mixed today | shape Voxels | Material Voxels | fill hash | today hash |
|---|---|--:|--:|--:|--:|--:|---|---:|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|---|
| spawn | ring | 0 | 2,193,940 | 215 | 11.35 | 16.8 | `b41284e343996a8f` | 2.4 | 96.5 | 86.6 | 53.3% | 90.6% | 0.0% | 71,891 | 105,444 | 15,172 | 143,885 | `e4f894a5d17c5efe` | `4a2626cf95102a5f` |
| spawn | jobs | 0 | 268,456 | 1,203 | 6.18 | 94.0 | `1127345147f9495a` | 7.4 | 11.8 | 39.1 | 42.0% | 34.1% | 0.0% | 82,876 | 125,367 | 104,829 | 116,448 | `956adcbbc1096a69` | `d029da6bdc136c19` |
| spawn | jobs | 1 | 271,141 | 1,138 | 5.90 | 88.9 | `98f00dc917ea2ecb` | 6.7 | 13.6 | 108.5 | 42.9% | 36.2% | 0.0% | 65,571 | 95,376 | 90,921 | 111,096 | `ba82fd1e0ca0e6a8` | `8ca39e8d0283a141` |
| spawn | jobs | 2 | 67,922 | 315 | 6.35 | 24.6 | `de7ede568ed31e9e` | 2.0 | 3.3 | 30.7 | 39.5% | 31.6% | 0.0% | 14,851 | 28,288 | 12,377 | 24,884 | `9b196d9bb25d3fbd` | `bccb521092e4959f` |
| spawn | jobs | 3 | 16,869 | 94 | 6.17 | 7.3 | `ca1a84ed313355ad` | 0.6 | 1.0 | 8.2 | 35.5% | 25.6% | 0.0% | 4,531 | 9,732 | 1,865 | 8,038 | `d71d0facbc19e544` | `48f84637a212aae3` |
| spawn | jobs | 4 | 4,858 | 35 | 5.43 | 2.7 | `dc235fdcfbd2b759` | 0.2 | 0.3 | 2.2 | 39.1% | 25.8% | 0.0% | 1,522 | 2,773 | 331 | 3,580 | `ab65e8b0bb419536` | `b8487e9038d60cd6` |
| border | ring | 0 | 4,443,116 | 211 | 13.89 | 16.5 | `2448bc299325d0f9` | 2.9 | 68.4 | 75.7 | 97.7% | 97.3% | 0.0% | 42,773 | 65,849 | 14,787 | 79,186 | `9edac8f6a9faa0ed` | `11585ca3521eaeb2` |
| border | jobs | 0 | 246,721 | 1,153 | 6.09 | 90.1 | `f70442ab4d06020b` | 7.0 | 10.7 | 40.2 | 40.5% | 33.5% | 0.0% | 80,687 | 115,946 | 88,062 | 131,274 | `e68b7053b290a8fe` | `74b98a44f4d79db5` |
| border | jobs | 1 | 265,687 | 1,096 | 5.20 | 85.6 | `fd1062c2eae28438` | 5.7 | 12.7 | 133.1 | 43.1% | 37.1% | 0.0% | 65,544 | 109,814 | 62,922 | 139,927 | `23c71d3c93fa4862` | `6c3396b2497cdbcb` |
| border | jobs | 2 | 66,051 | 305 | 4.72 | 23.8 | `5c5f9c4de7adfb05` | 1.4 | 3.4 | 34.1 | 43.3% | 33.3% | 0.0% | 16,681 | 32,489 | 8,912 | 34,558 | `166a7c8bcb36df92` | `caee54dfcf471652` |
| border | jobs | 3 | 16,608 | 93 | 5.05 | 7.3 | `1505b3c57ae76640` | 0.5 | 0.8 | 8.2 | 42.3% | 28.7% | 0.0% | 3,167 | 8,029 | 1,254 | 7,888 | `d134fa3c667cf33c` | `f8ad450e8be99e99` |
| border | jobs | 4 | 12,555 | 34 | 5.00 | 2.7 | `eef645fa3dc615d5` | 0.2 | 0.3 | 2.2 | 79.4% | 73.1% | 0.0% | 751 | 2,289 | 199 | 2,646 | `7d0d97d355a13a17` | `1a8fb1c7d15235a7` |

`fill hash` never equals `today hash` in any row. In the border level 0 jobs example, 80,687 of
246,721 bricks differ (32.7%; 69.6% of the 115,946 mixed bricks): 88,062 Voxels change shape and
131,274 change only Material, 219,336 Voxels or 0.17% of the 126,321,152 Voxels in those bricks.
Across all border jobs levels, 166,830 of 607,622 bricks differ, with 161,349 shape and 316,293
Material Voxels (0.15% of the volume).

## 4. What tiles cannot cover, and what differs

From the code as written, confirmed by the measurements in section 3:

- A tile holds one height for each surface point, so anything that puts air under rock or rock over
  air is outside it.
- **Today's path, whole bricks:** bricks near a Formation that adds rock, bricks over a Glacier
  (and so its crevasses), and the planet's interior. These are the `left to today` column of
  section 3; `0.0%` in the measured rows means no brick fell back in those runs, but a Formation
  or Glacier can make a brick take today's path.
- **Carved on top of the tile brick, as today:** caves and carving Formations. The carvers still
  come from today's `carvers_near`, with the tile's height range standing in for the proof's
  bounds, so a rarely different carver choice is possible.
- **After terrain, unchanged:** Plants and the water entries. The split in section 1 says how much
  time and the section 3 comparison excludes them.
- **Still `f64` per Voxel:** the Material by depth, the beds' layers (from the point's whole-number
  layer plane), and on coarse levels the river and canopy tint of exposed Voxels.
- **Why the brick hashes differ from today's** (they do in every measured row of section 3):
  - Heights and water are blended between tile points: a height/water Voxel can cross the zero
    boundary and change `air`/`water`/`rock` (`shape Voxels`), while depths crossing a layer
    boundary change the Material (`Material Voxels`). Today evaluates each Voxel's ground exactly.
  - The yes-or-no answers that pick a Material (bank, rocky, snowline, reef, turf, sea ice, and
    beds' layer visibility) are taken from the nearest tile point rather than worked out at the
    Voxel, so their edges move by up to a tile point. The layer plane and province come from that
    point too.
  - Cliff vines (a noise in space) are left as rock; the trial has no counter to split their share
    from the other Material changes.
  - On coarse levels, exposed Voxels, the canopy tint and the river test use the tile's nearest
    point / approximation as described under `brick_from_tiles`, so they can pick another
    Material.
  - **Counts we have:** the tables count the Voxels of each kind (`shape Voxels` for class changes
    and `Material Voxels` for Material-only changes) and the bricks with any change. They do not
    say how many were cliff vines, snow/reef/turf/snowline flags, bed-layer edges or coarse
    exposure; those would need counters in `differ` and another run (owed).
- **Consequence:** CPU tiles as built are **not today's exact world**. They are deterministic at
  1, 4 and all threads, but every measured fill hash differs from today's hash. Goldens, the
  generator version and saved Edits would need the world-change decision the audit describes;
  none of those are changed on this branch.

### Could tiles be exact?

In principle yes, because today's ground height, water, Biome and Material rules are functions of
direction, level and depth, with only caves, Formations, Plants and water entries outside; that is
the premise of the audit. It is not what this trial does, and making it bit-exact would change the
design and its cost:

- Align the tile grid with today's Voxel sample positions instead of the angular cube-sphere grid,
  and read one node per column instead of interpolating heights/water and taking Material flags
  from the nearest point. At level 0 that is still one point per Voxel column (64 × 64 points are
  already 80 KiB), so a differently aligned tile need not be larger; but every point has to carry
  the exact per-column answers (or enough precision to make today's comparisons, including cliff
  vines, rounded height and layer plane boundaries, and the coarse exposed/canopy/river
  questions).
- Keep today's Material rules per Voxel where a precomputed flag is not enough. The trial already
  calls `f64` strata/layer code in `node_material`; exact vines and coarse exposure add per-Voxel
  work. The cheap "comparison and table lookup" fill is what the current speed advantage rests
  on, so an exact fill would be slower and its tile bytes could grow by the extra fields. We have
  not built or measured that version.
- A cheaper exact alternative is to use tiles only as safe bounds for `air_below`/`solid_below`
  proofs and keep today's per-Voxel terrain fill. That can stay bit-identical because the world
  still comes from today's code, but it gives up the terrain-fill saving measured here and needs
  its own proof-path measurement.

So bit-exactness and the measured speedup are in tension: either accept the world change (bump
the generator version, re-save goldens, handle world version and Edits) or pay for more exact
per-column tiles and a heavier fill, or leave the fill to today's code. None of those alternatives
was measured in this trial.

## 5. Pictures

**Not made; owed.** No `pictures` run was started after the server restart. `pictures --out DIR`
draws each place's terrain with a CPU ray caster (no Plants), today's beside the tiles', and
prints the largest and mean height change; it needs no GPU. Pictures (and height changes) are owed
for spawn, border, coast, range, gorge and cliffs; the answer table's height-change cells are
therefore "not measured".

## Estimates for the first 100 m and the whole view

Every number here is an extrapolation from Linux runs on the shared 12-thread box; none is a
pass mark.

**First 100 m at the spawn.** The spawn's jobs terrain-only today is 188.7 CPU s over levels 0 to
4; building and filling its tiles is 46.9 CPU s, 4.0 times less, or 141.8 CPU s saved in the
terrain stage. The full jobs load's split is 259.3 CPU s, of which terrain is 71%. Replacing the
terrain with the tile cost and leaving proofs, trees and rest alone gives about
`259.3 - 188.7 + 46.9 = 117.5` CPU s, about 2.2 times less CPU overall. At the border the same
arithmetic is `267.8 - 217.8 + 42.7 = 92.7` CPU s, 2.9 times less; both keep the caveat that tile
building is paid separately for ring and jobs in this tool and could be shared in a real cache.
The spawn's startup ring does **not** gain: its tiles cost 98.9 CPU s against 86.6 CPU s for
today's terrain (0.88 times, 14% more), almost all in filling; the border ring is 71.3 against
75.7 CPU s (1.06 times less). The 5 s pass mark and the comparison with 10.0 s on the 4090 PC
therefore remain open; CPU seconds on this shared box cannot be turned into its wall time.

**The whole view.** The audit counts 23 million surface points at levels 0 to 2. The measured
Linux tile generation is 1.2 to 1.6 µs per point on the jobs rows (4.7 to 6.4 CPU ms per
4096-point tile; the smaller ring sets were 2.8 to 3.4 µs), so 23 million points would take about
28 to 37 CPU s to sample. Filling those points' bricks at the spawn jobs rates (9.8, 12.0 and
10.5 CPU ms per level-0, 1 and 2 tile) is about `806*9.8 + 2441*12.0 + 2441*10.5` ms, or 63 CPU s.
Rough total for levels 0 to 2 is therefore **about 90 to 100 CPU s** on this loaded box, before
proofs, trees and water entries, and before the higher levels. Scaling the same per-point rates
to the audit's 123 million points of levels 0 to 12 gives roughly 0.5 thousand CPU s and
`123e6 * 20` bytes, about 2.3 GiB of raw tile nodes; neither is a measurement, and it shows why a
real cache needs a budget and tighter nodes. The 30 s whole-view pass mark stays open.

## What a real version needs

- **One shared tile cache**, not the per-load tile sets of this tool: one cache for the startup
  ring, the jobs and later loads, sized with a floor and a ceiling from `machine::profile()` and
  with eviction that never changes a tile's content. The raw footprint here is already 16.5 to
  16.8 MiB for one ring's level 0 and 209.5 to 217.5 MiB for one place's jobs levels 0 to 4; a
  whole view at 20 bytes a point does not fit in a budget without packing or eviction.
- **The proof path, not only the fill.** This trial replaces the terrain stage
  (`terrain_only` / `brick_from_tiles`), not `air_below` and `solid_below`; the brief's larger
  aim is to let tile height ranges decide those proofs too. The `decided by tile` column is only
  the early return inside `brick_from_tiles`, and it is lower than today's shortcut share at the
  spawn's ring. Wiring tiles into the proofs and using whole-tile bounds has to be built and
  measured separately.
- **Cheaper tiles.** 4.7 to 13.9 CPU milliseconds per 4096-point tile is 1.2 to 3.4 µs a point
  (1.2 to 1.6 µs on the jobs rows), far from the audit's 0.14 µs low estimate. The point cost needs
  its own split (map, warp, relief, Biome, strata), and each point's work shared across neighbours
  and tiles. Fixed point for a GPU is still not written: the tile points here are today's `f64`
  functions rounded, which is deterministic on CPU (ADR 0003) but not a GPU formula.
- **A home for what tiles cannot do:** added Formations and Glaciers should have their own path
  or a counted fallback to today's code, and the interior must stay on today's shortcut. On the
  measured rows the fallback (`left to today`) was 0.0%, but that is not true of every place.
- **A decision on the changed world.** The tiles reproduce exactly across threads and runs, but
  every measured fill hash differs from today's hash and thousands to hundreds of thousands of
  Voxels change. Cliff vines, nearest-point Material flags, blended heights/water and coarse
  canopy/river choices are the known causes. Either we accept this as the one world change —
  with goldens, generator version and saved-Edits handling — or the tile rules need to be
  tightened before it can replace today's generator.
- **The low-end and quiet-box checks.** A floor that degrades quality/reach without stalling or
  running out of memory on the low-end profile, and a quiet 4090 measurement for the 5 s and 30 s
  pass marks, are still to do.

## What was not measured

- **The 4090 PC's marks:** 5 s for 100 m and 30 s for the whole view, its 10.0 s / 6.48 s
  comparisons, and quiet absolute CPU seconds per tile or brick. Every time in this note is
  Linux on a box shared with other workers; none decides those marks.
- **1- and 4-thread fill times:** only hash determinism was checked at 4 and 1 threads; no times
  were printed at those thread counts, so no 1- or 4-thread speed-up is available. The speed-ups
  in this note are all-thread (12 shared) Linux CPU comparisons.
- **Coast `tiles`, cliffs, gorge and range `tiles`:** coast `tiles` was killed by the 02:03 server
  restart with only its header in `561-linux/tiles-coast.txt` (partial, no rows). Cliffs, gorge
  and range `tiles` were skipped by the changed scope; `cliffs` and `coast` have split figures in
  section 1, while `range` (stopped at 50 m after 50 minutes, header only) and `gorge` (not run)
  have no split. None of the four has fill timings, differing-Voxel counts or hashes.
- **Pictures and height changes:** none were made (owed for spawn, border, coast, range, gorge
  and cliffs).
- **The proof path:** tiles were not wired into `air_below`/`solid_below`; proofs and the
  `decided by tile` column are not comparable measures.
- **Whole-view and streaming behaviour:** no shared tile cache across loads, eviction, levels
  above 4, client integration, GPU or fixed-point tiles, Edits, goldens, or full-session memory
  run. The raw per-load tile memory is measured, not a cache's high-water mark.
- **The low-end profile:** no `--profile low-end` (4 threads pinned, 8 GB) run; only the shared
  12-thread box was measured. Range, gorge and cliffs would likely be the worst cases for
  fallback and tile cost and their tile runs are missing.
