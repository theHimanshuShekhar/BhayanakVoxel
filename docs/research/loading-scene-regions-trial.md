# Trial: whole regions into the scene at once (#564)

A throwaway trial. The code on `proto/scene-regions-564` is not for merging.

## Summary

**The pass mark is missed, by about 3 times within 100 m and 5 times for the whole view**, on an
otherwise idle PC.

| µs a brick on the scene thread | Within 100 m | Whole view (a quarter of it) |
| --- | --: | --: |
| Today | 28.6 | 29.8 |
| By whole region, 1 thread | 13.3 | 13.1 |
| By whole region, packed on all 16 threads | 14.2 | 13.9 |
| **Pass mark** | **4.2** | **2.7** |

- **Taking a whole region in at once halves the cost.** Uploads fall from 1.6 GB to 0.11 GB and
  structure builds from 32,000 to 650 (100 m).
- **Packing on many threads gains nothing.** Packing was already small: 0.3 µs a brick on one thread.
- **What is left is the tree and level-of-detail update**, one brick at a time on the scene thread:
  13 of the 14 µs. About 5 of those are the scene thread asking the generator whether a brick it does
  not hold is solid all the way down.
- **The frame thread's CPU part stays within 4 ms** in every way of taking bricks in (worst 3.5 ms a
  publish), and the GPU's structure builds average about 0.5 ms a publish. In a run where the CPU
  waited for the GPU after each publish, the two together passed 4 ms in 5 of 269 publishes (worst
  5.3 ms) by region, and in 151 of 2,822 (worst 17.8 ms) on today's path.
- The scene is the same: the same drawn bricks and the same picture as today's path, and identical
  buffers at 1, 4 and all threads.
- **A busy PC doubles these numbers** (today 44 to 76 µs, all threads 28 µs). A real fill generates on
  every other thread, so the idle figures are the best case.

## Numbers

One fill was recorded and replayed with no generation. The times are the scene thread's, in µs a
brick.

### Within 100 m of the Spawn

1.15 M arrivals, 1.19 M bricks, 814,297 drawn. Medians of three runs, each started with no build,
render or game running; the runs agree within about 1 µs (2 µs for two of the 4096-a-step rows).

| Way in | Total | Store insert | Tree and LOD | of which solid asks | Pack | Link |
| --- | --: | --: | --: | --: | --: | --: |
| Today (128 arrivals, recorded order) | **28.6** | 0.80 | 23.3 | 12.1 | 0.65 | 3.83 |
| By region, 8³ bricks, 1 thread | 16.2 | 0.78 | 14.9 | 6.3 | 0.24 | 0.19 |
| By region, 16³, 1 thread | 14.0 | 0.72 | 12.9 | 4.9 | 0.26 | 0.14 |
| By region, 32³, 1 thread | **13.3** | 0.70 | 12.2 | 4.2 | 0.29 | 0.13 |
| 4096 arrivals a step (16³), 1 thread | 15.0 | 0.74 | 13.7 | 4.9 | 0.39 | 0.14 |
| The same, packed on 1 bulk thread | 14.3 | 0.70 | 13.1 | 4.7 | 0.34 | 0.12 |
| The same, packed on 4 threads | 14.7 | 0.73 | 13.7 | 4.9 | 0.14 | 0.13 |
| The same, packed on all threads | **14.2** | 0.71 | 13.3 | 4.7 | 0.07 | 0.14 |

The frame thread, and what is built:

| Way in | Frame thread µs a brick | Worst publish, ms | Upload, MB | BLAS builds | Boxes built a brick |
| --- | --: | --: | --: | --: | --: |
| Today | 1.46 | 3.0 | 1605 | 32,399 | 384 |
| Region 8³ | 0.49 | 2.8 | 131 | 6,351 | 119 |
| Region 16³ | 0.33 | 2.3 | 111 | 2,229 | 44 |
| Region 32³ | 0.23 | 1.3 | 110 | 646 | 12 |
| All threads, 4096 a step | 0.20 | 1.6 | 114 | 1,556 | 30 |

A "publish" is what one frame takes: a patch of at most 2 MiB, or 16.7 ms of scene-thread work. The
scene thread's own upload preparation and structure work (under 1.5 µs today, under 0.5 µs by region)
are in the totals.

GPU time of the structure builds, from a separate run that waited for each: today 1.42 s bottom level
and 0.29 s top level over the fill; all threads by region 0.10 s and 0.03 s.

On a busy PC (one or two other renders beside it) the same replay took, per brick: today 76 µs, region
32³ 32 µs, all threads 28 µs, and today's path had 510 publishes of 4,032 over 4 ms.

### The whole view

The recording stopped at 3.5 M bricks: 2.89 M arrivals of the whole view's 11.2 M (a quarter), 1.98 M
drawn of 4.5 M. The limit is memory: the recording and the replay's own copy of the world are held in
RAM, on a 32 GB PC with about 15 GB free. Medians of three runs on an idle PC.

| Way in | Scene thread µs | Upload, MB | BLAS builds | Boxes built a brick | Worst publish, ms |
| --- | --: | --: | --: | --: | --: |
| Today | 29.8 | 3961 | 70,569 | 287 | 3.5 |
| Region 32³, 1 thread | 13.1 | 282 | 1,611 | 16 | 3.0 |
| All threads, 4096 a step | 13.9 | 299 | 3,172 | 26 | 3.0 |

The cost a brick did not grow from 1.2 M to 3.5 M bricks. This says nothing certain about 11.2 M.

## Where the tree time goes

Within 100 m, packed on all threads, µs a brick inside the selection's `arrived` (13.0 in all):

| Part | µs |
| --- | --: |
| Splitting a brick that was waiting for its children (the solid asks are in here) | 9.7 |
| Listing the bricks beside the new children | 1.8 |
| Looking at those again (some are buried now) | 1.2 |
| Hole marks | 0.3 |

Splitting reads the 8 children, asks of each whether its 6 neighbours are full, inserts a node each
and notes what is drawn. No brick was generated inside any replay.

## Next step, estimated (not measured)

1. **The loader's workers send the "solid below" answers the tree will ask** with the arrival. Cheap
   to build and keeps the design. It takes about 14 µs down to about 9. Not enough alone.
2. **A region's tree made off the scene thread**: the worker that has a region's bricks also works out
   which are split, drawn and buried, and the scene thread links one block of nodes. What stays serial
   is then the store insert (0.7 µs), link, upload and structures (0.35 µs) and linking the nodes (not
   known). On an idle PC that is near 2 µs; with the doubling seen on a busy PC, **4.2 µs looks
   reachable and 2.7 µs does not look safe**. The store is already sharded, so its insert could be
   split too.

## Format limits

- **The tree is the format that limits**: one hash-map node per brick, built by reading neighbours one
  at a time. A block of node states per region (split, drawn, buried, as bit masks) would be linked in
  one operation. Not measured.
- The scene's packed words are not the limit. A disk store keeping them would save at most the
  packing, 0.3 µs.

## What a real design needs

- **Region size for loading**: 32³ bricks (12.8 m at level 0) gives the least scene time and the
  fewest structures; 16³ is within 1 µs and shows ground sooner.
- **The scene's own region stays 8³.** The loading region is only what is taken in together, so an Edit
  repacks what it repacks today.
- **The loader must deliver whole regions.** The trial regroups a recording; in the game a region's
  bricks come in over time, and waiting for them would delay first sight unless generation itself goes
  region by region.
- **A disk store** should keep a region's bricks with the generator's answers (and, later, its node
  states).
- **Memory while a region is prepared** is small: the packed words are about 96 bytes a brick, under
  0.5 MB a 4096-arrival step. The bricks themselves are the store's.
- **Edits to a region being prepared** must be applied after it is linked, or the region prepared
  again.

## Open risks

- The store's write lock is held for the insert: a 4096-arrival step holds it about 3 ms (6 ms on a
  busy PC), which the frame thread's Edit writes would wait for.
- Burial across region borders when regions are made on separate threads.
- Coarse levels must be linked before the finer ones under them.
- The replay draws no frames between publishes, so the structure builds' GPU time competes with
  nothing here.
- Today's path was measured at 37 to 212 µs a brick in the game and 29 µs in an idle replay. The
  replay leaves out what runs beside the scene thread in a real fill, so a design that passes in the
  replay has to be checked in the game.
- The frame-thread figures are the CPU's copy and upload calls, not a whole frame.

## How to run it again

```
cargo build --release -p client
target\release\client.exe scene-trial --radius-m 100 --runs 4 --quiet-wait-min 60 ^
  --modes today,region8,region16,region32,chunk4k-serial,par-t1,par-t4,par-all
target\release\client.exe scene-trial --radius-m 100 --runs 2 --modes today-gpu,par-all-gpu
target\release\client.exe scene-trial --whole --max-bricks 3500000 --runs 3 --modes today,region32,par-all
```

With `--quiet-wait-min`, round 0 runs at once; each replay of a later round waits for no `cargo`,
`rustc`, other `client*` process or game, and the medians leave round 0 out. `beside before/after` on
each row says who else ran. The GPU modes run in round 1 only. The harness is
`bins/client/src/scene_trial.rs`; the switches and timers are in `crates/render/src/scene/trial.rs`.
