# Loading: ground tiles in whole numbers, a CPU trial (#561)

A trial on `proto/ground-tiles-561`, not for main. It asks how much faster ground loads when its
height is worked out once per surface point, in tiles that every brick above and below shares,
instead of proving each brick to be air or rock. The design is in
[loading-generator-audit.md](loading-generator-audit.md).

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

## The machine

Windows, 16 threads, 32 GB, RTX 4090, shared with up to three other workers that were compiling and
measuring at the same time (CPU load about 100%). Wall times are therefore too high; CPU seconds
are steadier, but are also higher than on a quiet PC, as two threads share a core.

All comparisons are with main at `392610e3`. The worker on `perf/land-cost-482` makes today's path
cheaper without changing a byte; none of that is in these figures.

## 1. Today's split of time

**Only the spawn is measured.** The run over the other five places was stopped for another use of
the PC before it wrote a row: the first of them (the highest ground) had not finished its three
all-thread runs of the streaming jobs after 14 minutes.

Spawn, one run each, PC load about 100%. "jobs" is the streaming jobs' load of the ground within
100 m, with their proofs; "ring" is the startup spawn ring (20 m, no proofs). The stage shares are
of the time the threads spent in the four stages.

| load | threads | wall s | CPU s | bricks made | kept | proofs | terrain | trees | rest | CPU µs/brick | hash |
|---|--:|--:|--:|--:|--:|--:|--:|--:|--:|--:|---|
| jobs | 16 | 32.11 | 264.2 | 629,246 | 490,873 | 9% | 75% | 5% | 11% | 419.8 | `df9eaa9abb03ca3a` |
| ring | 16 | 9.17 | 104.0 | 2,193,940 | 1,218,393 | 0% | 86% | 5% | 10% | 47.4 | `259b9cabc2cfe7e9` |
| jobs | 1 | 222.17 | 200.6 | 629,246 | 490,873 | 10% | 73% | 5% | 12% | 318.8 | `df9eaa9abb03ca3a` |
| ring | 1 | 97.07 | 79.1 | 2,193,940 | 1,218,393 | 0% | 89% | 3% | 7% | 36.1 | `259b9cabc2cfe7e9` |

- The hashes are the same at 1 and 16 threads. The ring keeps 1,218,393 bricks, the count of the
  game's spawn ring, and the tool's staged brick equals `PlanetSource::brick` on 21,723 bricks at
  levels 0, 1 and 3.
- At the spawn, terrain is 73 to 89% of the CPU and the proofs are 9 to 10% of the jobs' load, far
  from the 52% of #544.
- Trees and the rest (water entries and the like), which tiles do not touch, are 16 to 17% of the
  jobs' load: about 32 to 45 CPU s at the spawn. That alone is 2 to 3 s of the 5 s on 16 threads.

## 2. The tiles

**Not measured.** The tile code and the `tiles` subcommand are written and have **never been
compiled**. A tile is 80 KiB by its layout (64 × 64 points of 20 bytes).

## 3. Filling bricks from tiles

**Not measured.** `tiles` fills the ring's and the jobs' bricks from tiles and with today's terrain
code, alternated, counts the differing Voxels, and asserts the same tile and brick hashes at all
threads, 4 and 1.

## 4. What tiles cannot cover

From the code as written, not yet from measurements:

- A tile holds one height for each surface point, so anything that puts air under rock or rock over
  air is outside it.
- **Today's path, whole bricks:** bricks near a Formation that adds rock (arches, leaning cliffs,
  spires), bricks over a Glacier (and so its crevasses), and the planet's interior.
- **Carved on top of the tile brick, as today:** Caves and carving Formations.
- **After terrain, unchanged:** Plants and the water entries.
- **Still `f64` per Voxel:** the Material by depth, the beds' layers (from the point's whole-number
  layer plane), and on coarse levels the river and canopy tint of exposed Voxels.
- **Known differences:** cliff vines (a noise in space) are left as rock; heights and water are
  blended between points one Voxel apart and the Material comes from the nearest point, so steep
  faces, river banks and Biome edges can differ.

## 5. Pictures

**Not made.** `pictures --out DIR` draws each place's terrain with a CPU ray caster (no Plants),
today's beside the tiles', and prints the largest and mean height change. It needs no GPU.

## Estimates for 100 m and the whole view

None yet: they need the tile and fill figures of sections 2 and 3. Today's 100 m at the spawn is
200 to 264 CPU s.

## What a real version needs

To be written from the measurements. Already plain from the design: the noise in fixed point if a
GPU is to make the tiles, the added Formations and Glaciers on their own path, one cache of tiles
shared by the loader's jobs with a budget from the machine (`machine::profile()`), and a tighter
packing of a point than 20 bytes.
