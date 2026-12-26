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

**A [second trial](#second-trial-a-regions-tree-worked-out-off-the-scene-thread) takes the scene
thread within 100 m to about 3.5 µs a brick, under the 4.2 µs mark**, if the tree's part is worked
out ahead on other threads. That part is measured in the replay only; running it ahead of the scene
thread is not built. The whole view stays over its mark, at 4.2 µs against 2.7.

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

## Second trial: a region's tree worked out off the scene thread

`Selection::prepare` (in `crates/render/src/scene/select/prepared.rs`) reads the tree and the store
and works out, for a region's parents, which are split, which children are drawn, buried, waiting or
queued, and which nodes beside them change. `Selection::link` puts that block into the tree on the
scene thread. Anything but a plain split is left to the old path (2,219 of 1,154,195 parents).

### Summary

| µs a brick on the scene thread, within 100 m | Others on ~4 of 16 threads | Others on ~12 of 16 threads | 15 generators added, normal priority | 15 generators added, lowest priority |
| --- | --: | --: | --: | --: |
| Today | 46.8 | 47.9 | 62.5 | 51.2 |
| By region 32³ | 22.7 | | 29.3 | 24.8 |
| Tree ahead, region 16³ | **3.44** | **3.62** | **5.68** | **3.58** |
| Tree ahead, region 32³ | 3.61 | | 5.59 | 3.70 |
| **Pass mark** | 4.2 | 4.2 | 4.2 | 4.2 |

- **The 100 m mark is met**, except with the generators at normal priority. The game's loader
  workers run at the lowest priority, so the last column is the one that matches a fill.
- **The PC was never idle.** Other builds, tests and renders ran throughout, and every figure here
  is about 1.6 to 1.7 times the first trial's idle one for the same way (today 29 then, 47 now; the
  first trial also saw a busy PC double them). Compare within a column only. In the last column the other work was so heavy that the generators got only a
  small share: it is a full PC, but not one filled by generation alone.
- **It only counts if the preparation runs ahead of the scene thread.** In the replay the scene
  thread waits for it, and the two together are 6.5 to 8 µs (11 µs with the generators).
- **The same tree and buffers as today's code** (see [Equality](#equality-with-todays-path)).

Medians of three runs, the ways alternated in each round. Every way here has the "solid below"
answers that the loader's workers already send for a brick's 8 children (#544).

### The whole view

**The 2.7 µs mark is missed.** Same three alternated runs, others on ~12 of 16 threads, the first
3.5 M bricks of the view (a quarter of it):

| µs a brick on the scene thread, whole view | Median | Range |
| --- | --: | --: |
| Today | 49.3 | 42.6 to 51.9 |
| Tree ahead, region 16³ | **4.21** | 4.07 to 4.75 |
| **Pass mark** | 2.7 | |

- Of the 4.21 µs, the store insert is 1.11 and the tree part 2.68.
- Waiting for the preparation adds 7.1 µs, 12.3 µs in all.
- The frame thread's worst publish of a run was 3.6 to 6.9 ms (today 5.1 to 11.7 ms); two of the
  three runs had publishes over 4 ms (4 and 1 of about 440).

A fourth alternated run (others on ~10 threads) gave 48.1 for today, 3.94 for tree ahead, and
**23.2 for today's own tree code fed by region** (`tree-serial`): the region order alone halves the
time, and preparing off the thread does the rest.

### Equality with today's path

`tree-serial` takes the arrivals in the same steps as the tree-ahead ways and gives them to today's
`arrived`, so only the preparation differs.

| Run | Ways | Nodes | Result |
| --- | --- | --: | --- |
| Within 100 m | tree-serial; tree ahead on 1, 4 and all threads | 1,984,744 | Same tree, byte-identical buffers |
| Whole view, 3.5 M bricks | tree-serial; tree ahead on all threads | 7,774,628 | Same tree, byte-identical buffers |

Against today's recorded order:

- The drawn bricks are the same (the hash of what each region holds) and 0 pixels differ.
- The buffers' layout differs, because regions are taken in a different order.
- Within 100 m the tree is the same too. For the whole view, 27,648 whole bricks are marked as in
  the margin, and wait, in today's order but not in region order. This comes from the replay: the
  loader dropped 466,317 jobs, which region order applies after everything. A drop clears a brick's
  margin mark and the next update sets it again, and the replay makes no updates. (The first run of
  the whole view skipped the drops in region order and so differed in the same way.)

### What stays serial

Region 16³, others on ~12 of 16 threads, 3.62 µs a brick in all:

| On the scene thread | µs |
| --- | --: |
| Linking the parents and their children: a hash-map insert a node, the watch queue, the drawn counts, the diff | 1.8 to 2.1 |
| Store insert | 1.1 |
| The rest of the tree part (hole marks, showing the diff) | about 0.3 |
| Upload preparation and structure work | 0.2 |
| Looking again at nodes that were there before (33,294 of them) | 0.06 |
| Looking across region faces (419,215 looks) | 0.08 |

- **Packing is left out** of these figures: it is taken to move to the preparing thread with the rest.
  It is 0.2 µs on all threads, and 0.9 µs on one.
- **The preparation is about 17 µs of one thread a brick**, about 8 of them asking the generator
  whether a neighbour is solid all the way down. It is small beside generating: the recording took
  66 µs of wall time a brick on 16 threads.
- **The frame thread** is at 0.2 µs a brick. Its worst publish of a run was 3.2 to 4.2 ms (today 5
  to 15 ms); two runs of the 16³ ways had one publish in about 160 over 4 ms.

### Sharded store insert: not tried

The store insert does not limit the 100 m mark. It would not settle the whole view's either: with
the insert free, 4.21 µs would still be about 3.1 against a mark of 2.7. It is also not
trial-sized: the residency marks are sharded, but the bricks of a level are one hash map (the line
under "Next step" above that says the store is already sharded is wrong).

### Borders, part-filled regions, eviction and edits

- **Borders.** In the replay a step's bricks are all in the store before any of its regions is
  prepared, so a region reads its neighbour's bricks. Regions prepared as they arrive cannot. The
  preparation lists the neighbours across a region face of each new solid brick (0.35 a brick), and
  the link looks at them. The 0.08 µs is the look alone: the re-check it would lead to is not built
  or measured.
- **A part-filled region** is no special case: the block holds the parents that are there. The test
  `a_prepared_step_links_to_the_tree_that_arrived_makes` cuts steps to 40 parents.
- **An evicted parent**, gone between preparation and link, takes the old path and waits again
  (tested). An evicted **neighbour** is not handled: the burial verdicts that read it would be stale.
- **A parent no longer waiting** at link time is dropped.
- **An Edit, or the camera moving**, between preparation and link is not handled. The verdicts read
  the bricks, their 6 neighbours, the camera and the bands.

### What a real design needs

1. **A way to read the tree while the scene thread writes it.** This is the main thing not built. The
   preparation reads which parents wait, which nodes exist beside them, and the camera. In the
   replay nothing writes while it reads. A loader thread would need a read lock held against the
   link, or verdicts from the region's own bricks alone that the link completes.
2. **A stamp on everything a verdict read** (bricks, camera, bands), checked at link, falling back to
   the old path. The fallback exists (`Verdict::Serial`).
3. **A re-check across region faces**, both ways.
4. **Preparation above the generators' priority.** The pool's workers are below normal outside
   loading; fanned out beside normal-priority threads they were starved (486 µs a brick of wall time).
5. **Packing on the preparing thread.**

### What it changes for the plain region path (#577)

Nothing in it has to change. It already does what this needs first: a region's bricks are in the
store before the tree takes the region, and the region goes in as one step. The preparation and the
link would slot in at that step. The answers it sends for the bricks beside each job should also
take most of the preparation's 8 µs of asks (not measured).

### Recommendation

1. Land the plain region path (#577) and measure it in the game.
2. If the scene thread still limits, fan the preparation out **while the scene thread waits**, as the
   replay does: 6.5 to 8 µs a brick against 23 to 25 by region, with no stale verdicts, no locking and
   no border problem. It misses the mark.
3. Run the preparation ahead of the scene thread only if the game still needs it: it meets 4.2 µs,
   and needs items 1 to 3 above.

2.7 µs for the whole view should not be counted on. What is left is a hash-map insert a node on one
thread and the store's insert, about 3.2 µs a brick together under this load, and more threads do not
shorten it. An idle PC would be faster (not measured for these ways), but a fill does not leave it
idle.

### How to run it again

```
cargo build --release -p client
target\release\client.exe scene-trial --radius-m 100 --runs 3 ^
  --modes today,region32,tree-t1,tree-t4,tree-all,tree32-all,today-busy,region32-busy,tree-busy,tree32-busy
target\release\client.exe scene-trial --whole --max-bricks 3500000 --runs 3 --modes today,tree-all
target\release\client.exe scene-trial --radius-m 100 --runs 1 ^
  --modes today,tree-serial,tree-t1,tree-t4,tree-all
```

`-busy` adds a generating thread for every thread but one, at the lowest priority (the "normal
priority" column was measured before that was set). With `TRIAL_DUMP=1` a tree that differs from the
first mode's is printed line by line.
