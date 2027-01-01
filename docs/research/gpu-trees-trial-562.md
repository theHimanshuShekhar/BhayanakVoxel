# GPU trees trial (#562, 2027-01-01)

## The answer

**No. Making Plants into Voxels on the GPU would not make Plants clearly faster.**

- The part the GPU could take is "testing Voxels against Plant parts". It is at most **14% of all brick-making time** (Giant grove, level 0). Over levels 0 to 5 it is **1.6% to 4.9%**. Over all levels it is **0.5% to 2.7%**.
- With "choosing the parts that reach a brick" added, the limit is 15% at most, and 0.7% to 3.0% over all levels.
- These are upper limits. They assume the GPU costs the processor nothing: no time to send parts, and none to read the answer back.
- The limit set for stage 2 was 25% at some place. No place or level reaches it. **Stage 2 (the GPU trial) was not done.**
- One narrower case is different. In a Giant grove at level 0, testing Voxels is 41% of the Plant pass itself (see "The Plant pass at level 0"). That is still 14% of all brick-making there.

**A separate fault found on the way:** two tree cubes can share one slot of the kept-Plants cache and push each other out. In the meadow this nearly doubled the time for level 0 (140 s against 77 s). See "Two cubes in one cache slot".

What takes the time instead:

| Where | What dominates |
|---|---|
| Levels 0 to 2 | Two questions about bricks, `solid_below` and `air_below` (21% to 60%). Then the search "does a Plant reach this brick" (5% to 21%) and finding grass blades (2% to 26%). |
| Levels 3 to 6 | The ground itself (31% to 77%). Then `solid_below` and `air_below`, and growing Plants (up to 53%). |
| Levels 7 and 8 | Finding Plants and growing them (together 68% to 93%). |

## Tables

### Upper limit of a GPU, by level and place

Share of all brick-making time that goes if the step costs the processor nothing. Each cell is "testing Voxels / testing Voxels and choosing parts".

| level | Spawn | Giant grove | Temperate forest | Meadow |
| --- | --- | --- | --- | --- |
| 0 | 2.7% / 3.1% | 14.1% / 15.3% | 4.6% / 5.3% | 6.5% / 7.5% |
| 1 | 2.5% / 2.8% | 6.4% / 7.0% | 4.8% / 5.6% | 8.1% / 9.3% |
| 2 | 2.3% / 2.7% | 5.0% / 5.4% | 8.5% / 9.9% | 4.9% / 5.6% |
| 3 | 0.4% / 0.7% | 5.4% / 5.9% | 5.1% / 6.8% | 0.6% / 0.9% |
| 4 | 1.0% / 1.8% | 0.2% / 0.3% | 2.5% / 3.9% | 0.4% / 0.7% |
| 5 | 1.1% / 1.9% | 0.1% / 0.1% | 4.2% / 7.3% | 0.4% / 0.7% |
| 6 | 1.0% / 2.3% | 0.1% / 0.1% | 0.5% / 1.0% | 0.7% / 1.6% |
| 7 | 0.0% / 0.0% | 0.0% / 0.1% | 0.4% / 0.5% | 0.4% / 0.7% |
| 8 | 0.1% / 0.2% | 0.0% / 0.0% | 0.0% / 0.0% | 0.2% / 0.3% |
| 0 to 5 | 1.6% / 2.1% | 4.4% / 4.8% | 4.9% / 6.6% | 3.4% / 4.0% |
| all | 0.5% / 0.7% | 2.7% / 3.0% | 2.1% / 2.8% | 0.9% / 1.3% |

### Where the time goes

Each row adds to 100%. "Share of all time" says how much this level weighs in the whole load.

- **Brick questions:** `solid_below`, `air_below` and the water questions that the loader asks about a brick and its children. This is not Plant work. The Plant search inside `air_below` is counted under "search for Plants".
- **Plant candidates:** the possible places of Plants in a cube, and the ground height under each.
- **Search for Plants:** looking up the kept Plants and finding which of them reach the brick.
- **Growing:** building a Plant's parts, including what its neighbours and the ground do to its shape.
- **All else:** cover by other Plants, snow, "fills only air", crystals, water entries and packing.

### Spawn

| level | share of all time | terrain | brick questions | Plant candidates | search for Plants | grass blades | growing | choosing parts | testing Voxels | all else |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 2.7% | 6.9% | 52.1% | 0.2% | 13.3% | 21.5% | 0.2% | 0.4% | 2.7% | 2.6% |
| 1 | 3.1% | 12.3% | 46.3% | 0.4% | 11.2% | 24.9% | 0.3% | 0.4% | 2.5% | 1.8% |
| 2 | 5.0% | 35.3% | 27.5% | 1.3% | 5.5% | 25.5% | 1.1% | 0.4% | 2.3% | 1.1% |
| 3 | 4.1% | 52.9% | 30.6% | 3.7% | 5.0% | 0.0% | 6.0% | 0.3% | 0.4% | 1.0% |
| 4 | 4.2% | 49.7% | 24.0% | 5.2% | 4.9% | 0.0% | 13.6% | 0.8% | 1.0% | 0.8% |
| 5 | 3.8% | 56.2% | 10.4% | 7.5% | 6.2% | 0.0% | 17.0% | 0.8% | 1.1% | 0.7% |
| 6 | 3.3% | 35.8% | 6.0% | 9.8% | 11.2% | 0.0% | 33.0% | 1.3% | 1.0% | 1.9% |
| 7 | 2.5% | 26.7% | 5.1% | 9.3% | 55.2% | 0.0% | 3.4% | 0.0% | 0.0% | 0.4% |
| 8 | 71.3% | 7.8% | 1.4% | 17.8% | 32.2% | 0.0% | 40.5% | 0.1% | 0.1% | 0.1% |
| 0 to 5 | 22.9% | 38.0% | 30.1% | 3.2% | 7.1% | 11.6% | 6.6% | 0.5% | 1.6% | 1.2% |
| all | 100.0% | 16.1% | 8.2% | 14.0% | 26.3% | 2.7% | 31.6% | 0.2% | 0.5% | 0.4% |

### Giant grove

| level | share of all time | terrain | brick questions | Plant candidates | search for Plants | grass blades | growing | choosing parts | testing Voxels | all else |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 7.0% | 5.6% | 56.3% | 0.1% | 13.1% | 4.3% | 0.0% | 1.2% | 14.1% | 5.3% |
| 1 | 8.6% | 16.5% | 59.5% | 0.1% | 12.2% | 2.2% | 0.0% | 0.5% | 6.4% | 2.4% |
| 2 | 12.6% | 54.0% | 31.2% | 0.5% | 4.9% | 2.6% | 0.3% | 0.4% | 5.0% | 1.1% |
| 3 | 9.5% | 61.6% | 26.3% | 0.9% | 3.4% | 0.0% | 0.5% | 0.5% | 5.4% | 1.4% |
| 4 | 10.1% | 73.2% | 20.2% | 2.9% | 2.1% | 0.0% | 0.7% | 0.1% | 0.2% | 0.4% |
| 5 | 13.5% | 77.3% | 13.8% | 5.1% | 2.2% | 0.0% | 1.1% | 0.0% | 0.1% | 0.3% |
| 6 | 11.9% | 65.1% | 12.3% | 12.1% | 5.4% | 0.0% | 4.7% | 0.1% | 0.1% | 0.4% |
| 7 | 17.7% | 19.4% | 6.0% | 21.6% | 46.2% | 0.0% | 6.6% | 0.0% | 0.0% | 0.1% |
| 8 | 9.2% | 14.4% | 2.2% | 18.3% | 64.1% | 0.0% | 0.9% | 0.0% | 0.0% | 0.1% |
| 0 to 5 | 61.2% | 52.7% | 31.6% | 1.9% | 5.6% | 1.3% | 0.5% | 0.4% | 4.4% | 1.6% |
| all | 100.0% | 44.8% | 22.1% | 8.1% | 18.1% | 0.8% | 2.1% | 0.3% | 2.7% | 1.0% |

### Temperate forest

| level | share of all time | terrain | brick questions | Plant candidates | search for Plants | grass blades | growing | choosing parts | testing Voxels | all else |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 2.4% | 5.0% | 59.8% | 0.2% | 11.6% | 15.6% | 0.1% | 0.7% | 4.6% | 2.5% |
| 1 | 2.9% | 7.2% | 57.5% | 0.1% | 10.5% | 16.8% | 0.1% | 0.8% | 4.8% | 2.1% |
| 2 | 7.9% | 47.6% | 21.4% | 0.4% | 7.0% | 11.4% | 0.7% | 1.3% | 8.5% | 1.7% |
| 3 | 7.3% | 51.5% | 22.1% | 1.3% | 6.2% | 0.0% | 9.7% | 1.7% | 5.1% | 2.3% |
| 4 | 10.5% | 46.4% | 8.0% | 2.5% | 3.7% | 0.0% | 34.5% | 1.4% | 2.5% | 0.9% |
| 5 | 8.0% | 38.3% | 7.2% | 3.5% | 5.6% | 0.0% | 36.1% | 3.2% | 4.2% | 1.8% |
| 6 | 11.9% | 39.4% | 10.2% | 22.2% | 7.2% | 0.0% | 19.3% | 0.6% | 0.5% | 0.5% |
| 7 | 30.6% | 9.9% | 3.0% | 11.5% | 25.7% | 0.0% | 49.1% | 0.1% | 0.4% | 0.3% |
| 8 | 18.4% | 12.3% | 1.9% | 16.3% | 68.5% | 0.0% | 0.8% | 0.0% | 0.0% | 0.1% |
| 0 to 5 | 39.1% | 40.5% | 20.0% | 1.7% | 6.2% | 4.5% | 18.8% | 1.7% | 4.9% | 1.7% |
| all | 100.0% | 25.8% | 10.3% | 9.8% | 23.7% | 1.7% | 24.8% | 0.8% | 2.1% | 0.9% |

### Meadow

| level | share of all time | terrain | brick questions | Plant candidates | search for Plants | grass blades | growing | choosing parts | testing Voxels | all else |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | 2.1% | 4.5% | 53.2% | 0.1% | 20.7% | 10.2% | 0.1% | 1.1% | 6.5% | 3.5% |
| 1 | 2.9% | 13.3% | 45.6% | 0.2% | 18.4% | 10.2% | 0.4% | 1.2% | 8.1% | 2.4% |
| 2 | 3.6% | 45.6% | 25.1% | 0.9% | 7.8% | 12.7% | 1.0% | 0.8% | 4.9% | 1.3% |
| 3 | 2.6% | 61.1% | 25.5% | 2.0% | 5.8% | 0.0% | 3.6% | 0.3% | 0.6% | 1.1% |
| 4 | 2.2% | 57.6% | 23.0% | 6.4% | 5.0% | 0.0% | 6.7% | 0.3% | 0.4% | 0.7% |
| 5 | 4.1% | 61.4% | 14.3% | 8.8% | 4.8% | 0.0% | 9.2% | 0.3% | 0.4% | 0.8% |
| 6 | 19.2% | 31.2% | 5.5% | 5.2% | 3.3% | 0.0% | 52.9% | 0.9% | 0.7% | 0.4% |
| 7 | 26.0% | 14.3% | 2.5% | 7.4% | 19.4% | 0.0% | 55.5% | 0.2% | 0.4% | 0.2% |
| 8 | 37.5% | 3.9% | 2.1% | 9.5% | 57.8% | 0.0% | 26.1% | 0.1% | 0.2% | 0.1% |
| 0 to 5 | 17.3% | 42.8% | 29.1% | 3.4% | 9.7% | 5.5% | 3.8% | 0.6% | 3.4% | 1.4% |
| all | 100.0% | 18.6% | 7.5% | 7.1% | 29.0% | 0.9% | 35.0% | 0.4% | 0.9% | 0.4% |

### The two brick questions, levels 0 to 2

A second run, one patch, with `air_below` and `solid_below` timed apart.

| Place | Level | `air_below` | `solid_below` |
|---|---|---|---|
| Spawn | 0 | 29.7% | 26.2% |
| Spawn | 1 | 42.5% | 8.1% |
| Spawn | 2 | 23.1% | 6.5% |
| Giant grove | 0 | 9.1% | 53.9% |
| Giant grove | 1 | 57.6% | 7.4% |
| Giant grove | 2 | 30.2% | 4.0% |

### What is in "testing Voxels"

Each Plant's tests were run again, adding one piece of work at a time. Levels 0 to 5, trees.

| Piece | Share of the test time |
|---|---|
| Making the list of tests | 5% to 6% |
| The shape test itself | 73% to 78% |
| Holes and the broken outer shell of leaves | 1% to 13% |
| Material and bark pattern | 6% to 15% |
| Bark relief | too small to measure (-3% to 0%) |

Ground cover is similar: the shape test is nearly all of it, and the other pieces are inside the noise.

So a GPU version of the shape alone would cover about three quarters of an already small step.

### Plants, parts and tests for each brick

Trees only. Counted per brick and layer that has a part near. Spawn and Giant grove.

| Place | Level | Plants | Parts | Voxel-part tests | Voxels hit | Kept-Plant hit rate |
|---|---|---|---|---|---|---|
| Spawn | 0 | 1.0 | 4 | 579 | 35 | 99.9% |
| Spawn | 2 | 1.4 | 26 | 644 | 19 | 99.5% |
| Spawn | 5 | 4.2 | 221 | 102 | 8 | 51.5% |
| Spawn | 8 | 162 | 162 | 827 | 15 | 0.0% |
| Giant grove | 0 | 1.0 | 3 | 1030 | 46 | 99.7% |
| Giant grove | 2 | 1.2 | 8 | 1173 | 38 | 97.1% |
| Giant grove | 5 | 1.9 | 56 | 84 | 4 | 9.7% |
| Giant grove | 7 | 25 | 165 | 257 | 13 | 0.0% |

A brick holds 512 Voxels. At the near levels it has about one Plant and 600 to 1,200 tests. That is little work to move: the data to send and read back for one brick is of the same order as the work.

The low hit rates at far levels partly come from the sampling (see Limits).

### The Plant pass at level 0

This is only the work of `Planet::dress` for level 0 bricks. The 4090 trial timed the same function (6.6 ms a region). The rows add to 100%.

| Stage | Spawn | Giant grove | Temperate forest | Meadow |
| --- | --- | --- | --- | --- |
| Finding grass blades and drawing them | 63% | 13% | 55% | 9% |
| Search for Plants and candidates | 22% | 31% | 21% | 15% |
| Testing Voxels | 8% | 41% | 16% | 6% |
| Growing and choosing parts | 1% | 4% | 2% | 68% |
| All else | 6% | 11% | 6% | 2% |

The meadow column comes from a run with the slot fault below. Without the fault, testing is about 15% of the meadow's Plant pass.

### Two cubes in one cache slot

The cache of kept Plants has one possible slot for each cube. The slot depends on the cube and on an internal number that each loaded map gets. My tool loads a new map for each run, so this number changes with the list of modes.

Meadow, level 0, sampled time:

| Run | Time | Plants grown (weighted) |
| --- | --- | --- |
| Unlucky map number | 140 to 143 s | 585,561 |
| Next map numbers (three runs) | 75 to 77 s | 111 |

A counting run on the unlucky number showed the cause:

- No cache shard was dropped for lack of memory.
- About 300,000 slot replacements happened. I printed every 100th one. 2,997 of the 2,998 printed were the same pair of tree cubes, `[7692, -9772, 9520]` and `[7696, -9771, 9520]`.
- The cache had 32,256 slots. Free memory was about 14 GB.

So a brick that needs both cubes grows them again, and so does the next brick. The game uses the same cache, so a Planet can have places that are slow for the whole session. How often this happens in play is not measured.

A smaller memory budget also makes this worse. With a 5 GB budget (the low-end profile's), meadow growing was 18% at level 1 and 34% at level 2, against under 1% with 10 GB free. A small budget means both fewer slots and fewer bytes. I did not separate the two. My first meadow run also showed growing at 41% to 63% at levels 0 to 2. It was probably the same fault, but I did not check it again. The main tables are from the second set of runs, where meadow level 0 grew almost nothing.

## Method

- Dev box, one thread, release build. Measurements held `/tmp/bvx-timing.lock` alone.
- Four places: Spawn, the first Giant grove, a Temperate forest and a Meadow.
- Levels 0 to 8, with the same disc for each level as `gpu_coarse_count` (commit 59ade1af).
- Sampled as 2 square patches of brick columns for each level, so that neighbouring bricks share kept Plants. Each patch is weighted up to the whole disc.
- The timed work is what the loader does for a family: `air_below`, `Family::make`, then the Plant pass.
- Timers give each second to exactly one stage. Counters ran in the same runs.
- **The timers change the result little:** Spawn took 116.3 s without them and 117.9 s with them (1.4%; an earlier run with fewer timers, 3.7%).
- **Check without Plants:** with Plants turned off, Spawn's whole load falls by 81% and the Giant grove's by 46%. This is more than the Plant stages alone, because Plants also make more bricks worth building (2.3 times as many families at Spawn), and each of those needs ground and questions too. A GPU step for Voxel tests does not change that.

The tool is `bins/client/examples/gpu_trees_count.rs`, with timers in `crates/planet-gen/src/planet/trees/count.rs` and hooks in the Plant code. All of it is throwaway and stays on `proto/gpu-trees-562`.

```
cargo run --release -p client --example gpu_trees_count -- --place spawn --patches 2 --modes off,timed,replay
```

## Limits

- **Small sample.** Two patches for each level and place. A run with one patch gave 7% instead of 14% for testing at the grove's level 0. Read the numbers as "within a factor of two". The answer would not change: even twice 14% is only just over the 25% line, at one level that is 7% of that place's load.
- **Patches have edges.** A patch also grows Plants just outside it, which a full load would use for the next bricks. So finding and growing are probably too high, and testing too low. Check: if finding and growing were free, testing would still be at most about 16% (grove, level 0).
- **The weight of each level** depends on how far each level is drawn. Level 8, to the horizon, dominates the "all" rows. Use the single levels and the "0 to 5" row for near loading.
- **One thread.** With 12 threads the kept Plants are shared and the locks cost more.
- **Slot fault.** Some of the growing at levels 4 to 7 in the main tables may also be cubes sharing a slot. Not checked. It would not change the answer: less growing raises the share of testing only a little.
- **Dev box only.** The 4090 PC has a faster processor with a larger cache, so the shares there can differ by some points.
- Seagrass, kelp and blades test Voxels in their own code. The first two are counted under "search for Plants" (together at most 2% of the time). Blade drawing is at most 1.3% and is not in the GPU limit.
- The walk starts 150 m above the ground and may ask `air_below` of more bricks than the loader does.

## Recommendation

**Do not build GPU Voxel tests for trees.** The most it can save over levels 0 to 5 is about 5% of brick-making time, and it needs a whole-number twin of every shape, hole pattern and bark pattern.

The 4090 trial found that trees, plants and ground cover are 6.6 of the 7 ms that a level 0 GPU region costs the processor at Spawn (`gpu-regions-trial-562.md`). That time is `Planet::dress`. On the dev box, testing Voxels is 8% of that work at Spawn. If the 4090 PC splits the same way, a GPU could take about 0.5 ms of the 6.6 ms.

**Next steps, in order. Each is processor work and can keep the same bytes.**

1. **Give each cube a second possible cache slot.** This removes the meadow fault (140 s to 77 s at level 0). It is a small change in `trees/sites.rs`. The far-level cache is also one slot for each key, so check it too. Risk: low. The cache only saves work, so the bytes cannot change. Keep the memory budget the same.
2. **Make `solid_below` and `air_below` cheaper.** They are about half of level 0. The GPU fill already knows what each of its bricks holds, so first try answering from the fill. Risk: the answers are part of what the loader holds, so they must be the same on both paths. Count the two questions inside the real loader (`--region-jobs`) first, which this trial did not do.
3. **Find grass blades from the ground heights the GPU already has.** This is 63% of the Plant pass at Spawn and 55% in the forest, at level 0. Risk: needs the same whole-number heights on both paths.
4. **Make the search for reaching Plants cheaper.** 5% to 21% at levels 0 to 2, with nearly every cube already kept. Try one bounding box for each kept cube, or keep the answer for a column of bricks. Risk: low. Measure inside the search first; this trial did not split it further.
5. **Grow less at far levels** (7 and 8), where finding and growing are most of the time. A far Plant only needs the parts that show at its level. Risk: the far look must not change, and the random draws must stay in the same order.

These shares are of processor time in this sample.
