# Research: the time budget from job to pixels

Issue: [#557](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/557), part of map [#551](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/551). Written 2026-12-25 against `origin/main` 09ffc832.
Vocabulary follows [`CONTEXT.md`](../../CONTEXT.md). Nothing was run for this: it reads our code and measurements that already existed.

Labels used below:
- **[code]** is what the source says, with the place.
- **[measured]** is a figure in one of our logs or bench reports, named next to it (the logs are in the bench folder, not in this repo).
- **[calc]** is my arithmetic, with the sum shown.
- **[inference]** is my reading. No log shows it directly.

"The PC" is the 16-thread PC with the 4090. A *job* makes the 8 children of one brick. *Arrived* bricks are the ones that are not air and that the scene thread takes in. *Worker-seconds* are seconds summed over the loader's workers: 14 on the PC, 2 on the low end ([code] `crates/machine/src/lib.rs`, threads less two).

## Summary

**The answer.** Generation is the limit today only when standing still, and only by a small factor. Behind it is the single scene thread, and it is as far from the targets as generation is.

| PC, times too slow for the target | 5 s, ground within 100 m | 30 s, whole view |
|---|---|---|
| Generation (14 workers) | about 12 to 19 times | about 35 to 47 times |
| Scene thread (1 thread), even if generation cost nothing | about 9 to 50 times | about 14 to 19 times |
| Upload and acceleration structures | not known, never measured for this | probably over, by a small factor |

1. **If generation cost nothing, the scene thread would be the limit.** Over a whole fill it takes over once generation is only about **2.5 times** faster. Near the player that point is about 1 to 2 times. In the loading order we had until yesterday, both were already full at the same time.
2. **While walking, generation is already not the limit.** The workers do about half the work they do standing still. The likeliest cause is that the whole queue, 2.3 million jobs, is sorted again by one worker while the other 13 wait.
3. **Part of the 5 s is spent before the first frame.** On the PC 9.5 s pass between starting and the first picture, 6.7 s of it on the 20 m of ground around the spawn. The low end takes 13.3 s of its 15 s for this in the bench.
4. **Most generation is waste, but removing the waste is not enough.** 83% of the bricks built near the player are air or solid and are thrown away. Building only what is kept would still take roughly 6 to 9 s for the 100 m.

**What it means for us.**

- The arithmetic favours **two changes together**: a much cheaper source of bricks (the GPU for new ground, a disk store for ground seen before), and **a way into the scene that does not pass one brick at a time through one thread**. Either half alone misses both targets by 9 times or more.
- A GPU generator that hands its bricks back to today's scene thread would fill the view in about 7 to 9 minutes instead of 18 to 24. That is a real gain, but it is not 30 s.
- A disk store has the same problem. It needs only about 32 MB/s, so the disk is no obstacle, but its bricks would queue at the same thread.
- The re-sort looks like a small fix worth doing before the showcase. A fix for it exists and was dropped on a measurement that no longer applies ([below](#walking-the-workers-stand-idle)).
- The cheaper generation of #544 (about 24% less CPU near the player) is worth having, but it does not change this picture.

## Which logs can be used

I checked each log's header and the build it came from. **One was not what it was described as.**

| Log | What it is | Use |
|---|---|---|
| `load/f-still.log`, `load/f-walk.log` | The PC, 16 threads, 4090, hardware rays, bias 1. Commit 47bc5f25 plus counters. Its `loader.rs` is the one on `main` now | Good for the merged loading order |
| `load/v-now.log` | The same build and PC with the **old** order | The real "before" for `f-still` |
| `load/v-A` to `v-D.log` | The same, with other sizes of near bubble | Good for comparing orders |
| `load/base-still.log` | **Not the PC.** The dev box, 14 threads, no GPU, memory held to 3,000 MiB, another Planet, and other work running | Not a "before". Not used |
| `gen/probe-still-1.log`, `gen/jobs.txt` | The dev box, 12 workers, old order, heavily loaded by other builds | Counts are good. Use its CPU seconds, not its wall seconds |
| Bench reports `fix-soft-miss-recount-64e78b8-p508-rt` and `t3-terrain-wave-417-f7b65f4-p480h-rt` (and `-low`) | Whole fills on the PC. The low end is the PC held to 4 logical processors with the compute tracer | The only whole fills there are. They are older than the merged order and than generator 27 |

Three limits follow:

- The low-end figures come from the PC's fast processor. A real 4-thread PC with a GTX 1650 is slower by an amount we have never measured.
- The counts near the player come from the dev box's Planet, not the PC's. Late in `f-still` only about 5% of generated bricks arrive, against 17% in the dev box's probe, so the share differs by place and by loading stage.
- No whole fill exists for today's `main`.

## How much work there is

### Near the player

Level 0 (5 cm Voxels) reaches to about 103 m at bias 1, level 1 to about 206 m. So "sharp within 100 m" means level 0 nearly everywhere in it. On the low-end profile level 0 stops at about 53 m and level 1 at about 105 m [calc: d0 is 1,028 and 527 Voxels, each level reaches 2 × d0].

Jobs needed by distance, standing still, with the 20 m spawn ring already there [calc, from the 1,733,889 jobs in `gen/jobs.txt`]:

| Jobs that make | 25 m | 50 m | 100 m | 200 m |
|---|---|---|---|---|
| Level 0 bricks | 28,958 | 205,303 | 974,483 | 1,119,778 |
| Level 1 | 5,531 | 32,868 | 148,562 | 498,663 |
| Level 2 | 1,191 | 5,952 | 25,229 | 87,719 |
| **All levels** | **36,093** | **245,735** | **1,154,530** | **1,728,640** |

What those jobs produced [measured, `gen/probe-still-1.log`]:

| | To about 100 m | To about 200 m |
|---|---|---|
| Bricks generated | 8,155,974 | 11,850,543 |
| Kept | 1,193,570 (15%) | 2,024,760 (17%) |
| Jobs that kept nothing | 909,658 (79%) | 1,321,495 (76%) |
| CPU seconds inside jobs | 1,199.5 | 1,898.2 |

From 50 m to 100 m the work grows 4.7 times. The 100 m in the target is therefore most of its cost: 50 m would need 245,735 jobs.

### The whole view

[measured, the whole-fill reports]

| | PC, newest (p508) | PC, before it (p480h) | Low-end profile (p480h) |
|---|---|---|---|
| Time to fill | 1,093 s | 1,441 s | 867 s |
| Jobs | 4.92 M | 6.51 M | 1.49 M |
| Bricks generated | 30.06 M | 39.15 M | 8.33 M |
| Bricks arrived | 11.20 M | 11.97 M | 3.19 M |
| Bricks drawn at the end | 4.51 M | 3.68 M | 0.96 M |
| Scene size | 509 MiB | 423 MiB | 116 MiB |

In the newest one, 15% of what is generated ends up drawn [calc: 4.51 / 30.06]. Another 23% of the jobs are for the margins around what is drawn [calc: 1.12 / 4.92].

## What each stage takes today, and what it must reach

### 5 s for the ground within 100 m, on the PC

| Stage | Work | Today | Needed | Times over |
|---|---|---|---|---|
| Queue and sort | 1.15 M jobs | not timed | small part of 5 s | unknown |
| Generation, with proofs and Plants | 8.16 M bricks | about 135,000 a second [measured, `f-still` late] | 1.63 M a second | 12 |
| Scene thread | 1.19 M arrivals | 37 to 212 µs each, 7,000 to 15,000 a second | 239,000 a second (4.2 µs each) | 9 to 50 |
| Upload | about 130 MB | about 0.2 ms a MB [code, `scene_worker.rs`] | 26 ms in all | fits, if written once |
| Acceleration structures | not known | not timed | | unknown |

The sums [calc]:

- Generation has 14 × 5 = **70 worker-seconds**. At the PC's 0.099 ms for each generated brick it needs 8.16 M × 0.099 ms = 808, which is **11.5 times** too much, or about 58 s. By the dev box's CPU seconds it is 1,200 to 1,300, or 17 to 19 times. #544's branch brings the latter from 1,269 to 966 s, still 13.8 times.
- The scene thread has 5 s. 1.19 M × 37 µs = 44 s, and 1.19 M × 212 µs = 253 s.
- Upload: 1.19 M × about 110 bytes = 131 MB.

### Where generation's time goes

[measured, `gen/probe-still-1.log`, thread time to 100 m on a crowded machine, so read the shares and not the seconds]

| Part | Thread-seconds | Share |
|---|---|---|
| The whole ground job | 2,375 | 100% |
| Proving children are air (`air_below`) | 874 | 37% |
| Making bricks (terrain 407, trees 493, ground cover 24) | 906 | 38% |
| Proving children are solid (`solid_below`) | 368 | 15% |
| Of the brick making: working out the Voxels themselves | 250 | 11% |

So over half of the time is spent proving that there is nothing to build.

**Would perfect pruning reach 5 s?** No. If only Voxels that are evaluated today were worked out, with free proofs and free tree and terrain bounds, that is 250 thread-seconds, or about 126 CPU seconds [calc: 250 × 1,199.5 / 2,375]. Over 14 workers that is 9 s on the dev box's processor, and about 6 s if the PC is 1.5 times faster [inference]. It has to be cheaper per Voxel too: wider CPU instructions, the GPU, or a store.

For the GPU trials, the rate to beat is **1.63 M bricks a second, about 835 M Voxels**, if it builds what we build today. Without the air it is 239,000 bricks, about 122 M Voxels a second [calc: 512 Voxels a brick, 5 s].

### 30 s for the whole view, on the PC

| Stage | Today, whole fill | In 30 s there is | Times over |
|---|---|---|---|
| Generation | 14,800 to 19,922 worker-seconds | 420 | 35 to 47 |
| Scene thread | 419 to 557 s | 30 | 14 to 19 |
| Upload and structure calls on the frame thread | 43 to 52 s | 1,800 frames at 60 fps | 24 to 29 ms a frame, over budget |
| Building structures on the GPU | 4.59 billion boxes, about 26 s [inference] | shared with drawing | probably over |

The rates to reach are 1.0 M bricks generated, 373,000 arrived and 150,000 drawn a second [calc: the p508 counts / 30].

A generated brick costs 0.49 ms over the whole fill [calc: 14,800 s / 30.06 M] against 0.099 ms near the player. The two come from different builds. Inside `f-still.log` alone the cost is 0.60 ms at 35 s and 0.22 ms at 40 s, when I take it to be filling the far view, against 0.10 ms from 50 s on near the player. So **far bricks are roughly 2 to 6 times dearer** [inference], and a trial of cheaper generation on near ground alone says little about the 30 s target.

### The low end

| | Needs | There is | Times over |
|---|---|---|---|
| 90 s, generation | 1,704 worker-seconds [measured] | 2 × 90 = 180 | 9.5 |
| 90 s, scene thread | 193 s [measured] | 90 | 2.1 |
| 15 s, before the first frame | 13.3 s [measured] | 15 | nearly all of it |
| 15 s, the 100 m with its own bands | about 400 CPU seconds [inference] | 2 × 15 = 30 | about 13 |

The last row uses 205,000 jobs for level 0 to 50 m, 149,000 for level 1 to 100 m and about 31,000 coarser ones, at the dev box's 1.04 ms a job. All four rows are too kind to a real low-end PC, because the measured ones ran on the PC's processor.

## If generation cost nothing

The scene thread is next. Its work is the sum of `pack` (almost all of it taking in arrived bricks) and `publish`.

| Fill | Generation, wall time | Scene thread | It takes over when generation is |
|---|---|---|---|
| PC, p508 | 14,800 / 14 = 1,057 s | 360 + 59 = 419 s | 2.5 times faster |
| PC, p480h | 19,922 / 14 = 1,423 s | 475 + 82 = 557 s | 2.6 times faster |
| Low end, p480h | 1,704 / 2 = 852 s | 151 + 42 = 193 s | 4.4 times faster |

Near the player it is closer [measured, `load/`]:

- **Old order** (`v-now.log`): from 10 to 60 s the scene thread was busy 4.99 of every 5 s, and the workers 66 to 68 of 70. Both were full. "Generation was the limit" was only half of it.
- **Merged order** (`f-still.log`): the scene thread is busy 4.1 to 4.4 of every 5 s from 10 to 30 s (3.1 at 15 s), and about 2.2 from 50 s on. That leaves room for generation to be about 1.2 times faster early and 2.3 times later.

**Its cost for each brick is not steady**: 37 µs over a whole fill, 44 to 104 µs in the merged order, and 112 to 212 µs in the old one while the thread was full [calc: pack and publish / arrived, for each 5 s]. The reason has not been measured. I suspect that a region is packed again for each small batch that lands in it, so an order that spreads arrivals over many regions costs more [inference]. If so, taking in whole regions at once is the first thing to try.

Then, in order:

1. **The frame thread's upload calls.** 43 s for the whole fill, of which 12 s are for hardware ray structures [measured, p508]. The finished scene is only 509 MiB, about 0.1 s of copying [calc: 0.2 ms a MB], so nearly all of it is rewriting the same places.
2. **Acceleration structures.** A structure is rebuilt whole when any cell in it changes [code, `crates/render/src/hw.rs`]. A fill builds 4.59 billion boxes for 4.51 million bricks drawn, about **1,000 builds for each brick** [calc]. The 26 s is from the code's own estimate of 262,144 boxes in about 1.5 ms. Nothing has measured it during a fill.
3. **The upload budget is not a limit.** 8 MiB a frame × 1,800 frames = 14 GiB.

All of these shrink if a region is taken in once, complete, rather than a few bricks at a time.

## Walking: the workers stand idle

`f-walk.log` walks a small circle, so there is hardly any new ground. After 45 s the workers do only 31 to 44 of their 70 worker-seconds in each 5 s. The scene thread is busy at most 2.4 of 5 s, and hardly anything finished is waiting for it. At 100 s there are 198,000 level 0 bricks drawn, against about 384,000 to 400,000 standing still. **Neither generation nor the scene thread is the limit here** [measured].

What the code does [code, `bins/client/src/loader.rs`, `sync` and `poll`]:

- The queue is marked for sorting when the camera has moved 3.2 m (d0 / 16), **or** when the places it looks ahead to have changed.
- Those places are 1 s and 2 s ahead along the camera's velocity, and they are renewed when either has moved 3.2 m (`scene_worker.rs`, `LEAD`). Turning moves them faster than walking does, so turning causes extra sorts.
- One worker takes the whole queue and sorts it on one thread. The others find it gone and wait.

The queue is 2.2 to 2.33 million jobs long. The sum fits: 35 lost worker-seconds of 70 is a stop of about 2.5 s in every 5 s. At 6 sorts in 5 s that is 0.4 s each, or 0.2 µs a job, which is an ordinary speed for it [calc, then inference]. **No log times the sort, so the cause is likely but not proven.**

This matters because the fix was dropped. The load handoff note puts `fix/loader-resort-starvation-544` aside because the sort cost 0.7 s in 300 s on the PC. That was measured before the merged order, which made the queue 30 to 100 times longer. The reason for dropping it no longer holds.

It is also a serial hot path, which `AGENTS.md` counts as a defect.

## Before the first frame

[measured, `f-still.log`, PC]

| Step | Time |
|---|---|
| Spawn ring, 20 m, 1,084,788 bricks | 6.71 s |
| Guard | 1.65 s |
| World map, from its cache | 0.74 s |
| Choosing and packing | 0.61 s |
| Planet, reserving, copying | 0.51 s |
| **In all, with small gaps** | **9.5 s** |

Everything else in this document counts from the first frame. If the 5 s count from starting the game, this alone is twice the target. The same spawn ring takes 3.2 s in the bench, and I could not find out why the game needs twice that.

## Corrections to the map's notes

- "The far view is close to full detail at about 40 s": at 40 s it is within **two levels** of full detail. In `f-still.log` levels 3 to 8 have exactly the same counts of too-coarse bricks at 105 s as at 40 s (30,936 at level 3, 4,218 at level 8), and level 2 has gone from 47,517 to 31,549. In the bench, with the older order, the far view is within one level at 180 s and full at 1,093 to 1,441 s.
- "Generation is the limit on the 16-thread PC": true standing still, with the scene thread close behind. Not true walking.
- "What becomes the limit once generation is fast": the scene thread, from about 2.5 times.

## Which route the arithmetic favours

| Route | Generation | Scene thread | Reaches 5 s and 30 s alone? |
|---|---|---|---|
| Cheaper CPU generation (#544) | 1.3 times better | unchanged | No |
| Skipping air perfectly | near ground in about 6 to 9 s | unchanged | No |
| Disk store, today's scene thread | none, for ground seen before | 419 s | No, about 7 minutes |
| GPU generation, bricks read back | set by the trial | 419 s | No, about 7 minutes |
| Faster scene path only | unchanged, 1,057 s | set by the trial | No |
| **GPU or store, straight into whole regions of the scene** | set by the trial | mostly gone | **The only kind that can** |

For the store: 11.2 M bricks × about 86 bytes = 0.96 GB, or 32 MB/s over 30 s [calc: 1,492 MiB for 18.19 M bricks in our store]. Storing finished regions, already packed for the scene, would skip the scene thread's work as well as generation. That is worth settling before its format is.

An order that follows from this:

1. Time the re-sort and fix it. Small, before the showcase.
2. Try the scene path on its own: take recorded arrivals and put them in by whole regions. It needs no GPU generator, it decides whether any route can work, and both the GPU and the store need it.
3. Try the GPU generator and the store against the rates above, on **far** ground as well as near.

## What is missing, and the smallest measurement for each

| # | Missing | Smallest measurement |
|---|---|---|
| 1 | What the re-sort costs when walking | Time, queue length and cause of each sort, in one 60 s walk on the PC |
| 2 | When 25, 50 and 100 m are complete on the PC in the merged order | Three timestamps in one standing load, run until 100 m is done (over 105 s) |
| 3 | The scene thread's own speed, and why 37 to 212 µs | Record one fill's arrivals, replay them with no generation, once in arrival order and once by region. No GPU needed |
| 4 | GPU time for structures during a fill | One fill with the bench's option that times the builds, with boxes for each frame |
| 5 | Bytes really uploaded over a fill | One counter in the same run as 4 |
| 6 | A whole fill of today's `main` | One default and one low-end run |
| 7 | Jobs and kept share on the PC's Planet | A count for each level in run 2 |
| 8 | A real low-end PC | One standing load on a real 4-thread PC with a GTX 1650. Without one, state that 15 s and 90 s are for the profile only |
| 9 | Why the spawn ring takes 6.7 s in the game and 3.2 s in the bench | The settings and thread count of both, printed once |

1, 2 and 7 are one session of a few minutes on the PC. 4, 5 and 6 are another. 3 can run on the dev box.

## To decide

1. **When does the clock start**: when the game is started, or at the first picture? It moves the 5 s target by 9.5 s today.
2. **What does "sharp within 100 m" mean on the low end**: its own bands (level 1 beyond about 53 m), or level 0 all the way? This document assumes its own bands.
3. **Should the re-sort fix be opened again** before the showcase? I recommend it, with measurement 1 first.
