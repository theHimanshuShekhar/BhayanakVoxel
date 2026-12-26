# Trial: whole regions into the scene at once (#564)

A throwaway trial. The code on `proto/scene-regions-564` is not for merging.

## Summary

**The pass mark is missed.** Taking bricks in by whole region and packing them on all threads brings
the scene thread from about 76 to 28 µs a brick within 100 m, against 4.2 µs allowed.

- **Packing, linking, uploading and structure builds are solved by this.** Together they fall from
  about 20 µs a brick to about 1 µs, and the upload from 1.9 GB to 115 MB.
- **What is left is the tree and level-of-detail update**, one brick at a time on the scene thread:
  26 of the 28 µs. The trial did not move it, and grouping by region only halves it.
- About 10 of those 26 µs are the scene thread asking the generator whether a brick it does not hold
  is solid all the way down. The loader's workers could answer that and send it with the arrival.
- The rest (about 16 µs) is splitting a brick into its children. To reach 4.2 µs that has to be done
  for a whole region on the worker threads, with the scene thread only linking the result in.
- The scene is the same: the same drawn bricks and the same picture as today's path, and the same
  buffers at 1, 4 and all threads.

## Numbers

**These are from a busy PC** (one or two other renders ran beside every replay), one run each.

Within 100 m of the Spawn: 1.15 M arrivals, 1.19 M bricks, 814,297 drawn. The fill was recorded once
and replayed with no generation. Recording took 519 s, mostly generation, and is not timed.

Scene thread, µs a brick (pass mark 4.2):

| Way in | Total | Store insert | Tree and LOD | of which solid asks | Pack | Link |
| --- | --: | --: | --: | --: | --: | --: |
| Today (128 arrivals, recorded order) | **76.4** | 2.0 | 62.6 | 33.3 | 2.1 | 9.5 |
| By region, 8³ bricks, 1 thread | 40.0 | 1.8 | 37.0 | 16.7 | 0.7 | 0.5 |
| By region, 16³, 1 thread | 34.2 | 1.7 | 31.3 | 12.7 | 0.8 | 0.4 |
| By region, 32³, 1 thread | 32.5 | 1.6 | 29.4 | 10.7 | 1.1 | 0.3 |
| 4096 arrivals a step (16³), 1 thread | 31.9 | 1.6 | 28.9 | 11.0 | 1.1 | 0.4 |
| The same, packed on 4 threads | 30.6 | 1.5 | 26.6 | 10.3 | 2.2 | 0.2 |
| The same, packed on all threads | **28.4** | 1.4 | 26.4 | 10.3 | 0.3 | 0.2 |

Frame thread and GPU side:

| Way in | Frame thread µs a brick | Worst publish, ms | Publishes over 4 ms | Upload, MB | BLAS builds | Boxes built a brick |
| --- | --: | --: | --: | --: | --: | --: |
| Today | 8.6 | 20.7 | 510 of 4032 | 1858 | 60,118 | 768 |
| Region 8³ | 2.8 | 12.5 | 91 of 2485 | 128 | 8,522 | 169 |
| Region 16³ | 1.8 | 9.6 | 60 of 1487 | 109 | 2,506 | 49 |
| Region 32³ | 0.7 | 5.4 | 26 of 537 | 110 | 675 | 12.5 |
| All threads, 4096 a step | **0.4** | 5.7 (p99 4.0) | 3 of 269 | 115 | 1,559 | 30 |

A "publish" is what one frame takes: a patch of at most 2 MiB, or 16.7 ms of scene-thread work.

## Where the tree time goes

Within 40 m (145,574 bricks, busy PC), packed on all threads, µs a brick inside the selection's
`arrived`:

| Part | µs |
| --- | --: |
| Splitting a brick that was waiting for its children | 19.8 |
| Listing the bricks beside the new children | 2.5 |
| Looking at those again (some are buried now) | 2.1 |
| Hole marks | 0.4 |

Splitting reads the 8 children, asks of each whether its 6 neighbours are full, inserts a node each
and notes what is drawn. No brick was generated inside any replay.

## Next step, estimated

1. **The loader's workers send the "solid below" answers the tree will ask** with the arrival. Cheap
   to build, keeps the design, and removes up to about 10 µs. Not enough alone.
2. **A region's tree made off the scene thread**: the worker that has a region's bricks also works out
   which are split, drawn and buried, and the scene thread links one block of nodes. What stays serial
   is then the store insert (1.4 µs), link and copy (0.25 µs) and linking the nodes (not measured).
   So 4.2 µs looks reachable and 2.7 µs does not look safe. The store is already sharded, so its
   insert could be split too.

## Format limits

- The scene's packed words are not the limit: packing is 0.3 µs a brick on all threads.
- **The tree is the format that limits**: one hash-map node per brick, built by reading neighbours one
  at a time. A block of node states per region (split, drawn, buried, as bit masks) would be linked in
  one operation. Not measured.

## What a real design needs

- **Region size for loading**: 32³ bricks (12.8 m at level 0) builds the fewest structures and the
  least scene time on one thread; 16³ is close and shows ground sooner.
- **The scene's own region stays 8³.** The loading region is only what is taken in together, so an Edit
  repacks what it repacks today.
- **The loader must deliver whole regions.** The trial regroups a recording; in the game a region's
  bricks come in over time, and waiting for them would delay first sight unless generation itself goes
  region by region.
- **A disk store** should keep a region's bricks with the generator's answers (and, later, its node
  states). Keeping packed scene words would save only the packing.
- **Memory while a region is prepared** is small: about 97 bytes a brick of packed words, so well
  under 1 MB a step.
- **Edits to a region being prepared** must be applied after it is linked, or the region prepared
  again.

## Open risks

- The store's write lock is held for the insert: a 4096-arrival step at 1.4 µs a brick holds it for
  about 6 ms, which the frame thread's Edit writes would wait for.
- Burial across region borders when regions are made on separate threads.
- Coarse levels must be linked before the finer ones under them.
- The replay draws no frames between publishes, so the structure builds' GPU time competes with
  nothing here.

## How to run it again

```
cargo build --release -p client
target\release\client.exe scene-trial --radius-m 100 --runs 4 --quiet-wait-min 240 ^
  --modes today,region8,region16,region32,chunk4k-serial,par-t1,par-t4,par-all,today-gpu,par-all-gpu
target\release\client.exe scene-trial --whole --max-bricks 3500000 --runs 1 --modes today,region32,par-all
```

Round 0 runs at once; each replay of a later round waits for no `cargo`, `rustc`, other `client*`
process or game, and the medians leave round 0 out. `beside before/after` on each row says who else
ran. The harness is `bins/client/src/scene_trial.rs`; the switches and timers are in
`crates/render/src/scene/trial.rs`.
