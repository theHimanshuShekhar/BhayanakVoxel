# What GPU ground at coarser levels could save (#562)

Date: 2027-01-01. Machine: the icarus laptop (24 threads, AMD graphics in the processor).

## Result: the GPU takes levels 0 to 5 (same day)

**The GPU makes the ground of levels 0 to 5, also where vines grow. Levels 1 to 8 add 1% to 8% of
the processor's time for brick making, and levels 6 to 8 are about none of that.** So levels 6 to 8
stay on the processor: one region there also holds a GPU maker's thread for 0.3 to 0.8 s. No
ground byte changed, so the generator version did not change. The GPU stayed off by default with this change (it is on by default since the third merge of #562).

The first answer, further down, said that vines blocked almost every region from level 2 up.

### What was done

- **Vines.** The processor lays the vines' skin on the fill's ground. This is the processor's own
  code (`Planet::lay_skin`), and the GPU's maker calls it too. A test compares it with the
  Voxel-by-Voxel path at levels 0 to 7: no brick differs. Level 8 has no skin.
- **Levels.** The maker takes the levels that `Planet::fills` accepts, up to level 5
  (`LEVELS_TAKEN` in `client/src/loader/gpu_maker.rs`). The count below was made with levels 0 to 8
  taken.
- **Plants** are still added by the processor (`Planet::dress`).

### The doubt about vines

The count tool's "no vine Voxel" result was wrong. Vines are seen, on steep ground:

- On the home Planet, 18% of the land has a Biome with vines (Jungle, Jungle mountains, Wetlands).
- 7% of that land has a slope of 0.6 or more, where the rock can take the skin.
- At level 0, slopes under 0.4 hold no skin. Slopes of 0.6 and over hold skin on 45% of the
  Voxels that touch air.
- About 3% of the skin seen is on Cliff Formations. The rest is on plain ground.

So we could not drop the skin from plain ground: the look would change. Drawing it in the fill
needs two exact copies of the rule. Laying it on the processor keeps the same bytes and needs no
new shader code, so we chose that.

### It also helps the processor

The processor uses the same path in regions with skin. Time for one mixed brick there, in
microseconds, on one thread:

| level | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| before | 115 | 438 | 252 | 194 | 226 | 286 | 322 | 347 | 268 |
| after | 40 | 48 | 21 | 13 | 14 | 17 | 20 | 18 | 12 |

Other jobs ran during this measurement. Read the ratios, not the exact times.

### The count, by place

Method: many samples of the families of bricks that the view needs, at the 4090's setting (0.8).
For each level and kind of region, six regions are made twice: by the processor, and with the
ground handed over for free, as the GPU gives it. Laying the skin and adding Plants stay on the
processor. A figure for one level can move by about 10 points between runs. The tool is
`bins/client/examples/gpu_coarse_count.rs` (throwaway). It is not in the branch tip; commit
`4148676c` has its last form. The GPU itself was not measured.

All figures are shares of the processor's brick-making time at that place.

| place | in regions the GPU takes (upper limit) | saved, all levels | of that, level 0 | of that, levels 1 to 8 |
| --- | --- | --- | --- | --- |
| Spawn | 32% | 5% | 2% | 3% |
| Giant grove | 56% | 24% | 17% | 8% |
| forest | 34% | 5% | 2% | 3% |
| meadow | 41% | 6% | 2% | 4% |
| jungle | 45% | 5% | 4% | 1% |
| Coast | 31% | 7% | 3% | 4% |

Share of each level's time that the GPU saves ("none": nothing, or a little slower):

| level | Spawn | grove | forest | meadow | jungle | Coast |
| --- | --- | --- | --- | --- | --- | --- |
| 0 | 31% | 60% | 21% | 38% | 41% | 40% |
| 1 | 7% | 24% | 27% | 27% | 4% | 28% |
| 2 | 4% | 23% | 10% | 10% | 8% | 16% |
| 3 | 34% | 33% | 16% | 33% | 11% | 3% |
| 4 | 9% | 7% | 12% | 6% | 0% | 5% |
| 5 | 11% | 7% | 10% | 7% | 2% | 2% |
| 6 | 1% | 2% | none | 2% | none | none |
| 7 | 1% | none | none | none | 1% | none |
| 8 | none | none | none | none | none | none |

Share of regions that the GPU takes:

| level | Spawn | grove | forest | meadow | jungle | Coast |
| --- | --- | --- | --- | --- | --- | --- |
| 0 to 2 | 100% | 100% | 83% to 100% | 99% to 100% | 80% to 100% | 51% to 68% |
| 3 | 100% | 90% | 79% | 99% | 78% | 17% |
| 4 | 85% | 64% | 73% | 72% | 75% | 24% |
| 5 | 69% | 45% | 47% | 47% | 61% | 21% |
| 6 | 32% | 19% | 20% | 35% | 46% | 23% |
| 7 | 8% | 1% | 12% | 9% | 22% | 2% |
| 8 | 0% | 6% | 1% | 0% | 9% | 0% |

### What still refuses levels 4 to 8

Each figure is "share of regions / share of the level's time". An empty cell means none. Cliff
Formations also refuse about 1% of the grove's regions at level 5.

| place, level | sea | water | Glacier | Cave |
| --- | --- | --- | --- | --- |
| Spawn 4 | 15 / 19 | | | 0 / 1 |
| Spawn 5 | 19 / 9 | 1 / 1 | 6 / 16 | 4 / 3 |
| Spawn 6 | 29 / 11 | 13 / 20 | 15 / 24 | 11 / 14 |
| Spawn 7 | 40 / 20 | 29 / 44 | 14 / 20 | 8 / 6 |
| Spawn 8 | 21 / 10 | 48 / 48 | 30 / 41 | 1 / 1 |
| grove 4 | 27 / 71 | | 8 / 4 | 1 / 0 |
| grove 5 | 31 / 19 | 1 / 1 | 20 / 58 | 2 / 1 |
| grove 6 | 54 / 11 | 4 / 2 | 21 / 70 | 3 / 2 |
| grove 7 | 47 / 16 | 29 / 71 | 21 / 12 | 3 / 1 |
| grove 8 | 21 / 17 | 50 / 55 | 16 / 10 | 7 / 10 |
| forest 4 | 23 / 19 | 2 / 4 | | 3 / 2 |
| forest 5 | 26 / 8 | 15 / 16 | 11 / 22 | 2 / 3 |
| forest 6 | 23 / 3 | 40 / 41 | 12 / 12 | 5 / 9 |
| forest 7 | 10 / 1 | 42 / 34 | 19 / 18 | 18 / 27 |
| forest 8 | 10 / 15 | 51 / 70 | 27 / 5 | 10 / 8 |
| meadow 4 | 10 / 3 | | 17 / 68 | 2 / 3 |
| meadow 5 | 22 / 13 | 7 / 4 | 20 / 45 | 3 / 3 |
| meadow 6 | 26 / 8 | 19 / 7 | 16 / 46 | 4 / 3 |
| meadow 7 | 21 / 11 | 50 / 40 | 13 / 7 | 6 / 9 |
| meadow 8 | 12 / 7 | 74 / 66 | 11 / 3 | 2 / 22 |
| jungle 4 | | 24 / 28 | | 1 / 1 |
| jungle 5 | 7 / 3 | 29 / 31 | | 3 / 3 |
| jungle 6 | 16 / 4 | 26 / 41 | | 12 / 10 |
| jungle 7 | 14 / 6 | 35 / 42 | | 30 / 26 |
| jungle 8 | 6 / 2 | 38 / 47 | | 46 / 40 |
| Coast 4 | 74 / 70 | 2 / 2 | | |
| Coast 5 | 73 / 47 | 5 / 3 | | 1 / 2 |
| Coast 6 | 65 / 38 | 10 / 7 | 1 / 0 | 1 / 1 |
| Coast 7 | 54 / 54 | 36 / 40 | 4 / 1 | 3 / 2 |
| Coast 8 | 22 / 10 | 66 / 89 | 12 / 1 | |

### Tried and undone

Two changes meant to cut the maker's processor work made it slower, so they are reverted. Both
asked the region's highest and lowest ground on the processor: to add no grass far over the
ground, and to lay no skin where it cannot reach. The processor works that out from its ground
tiles, which cost more than the work saved. With them, the six places saved 1%, 12%, 5%, 0%, 4%
and 2%.

### Open points

- **Levels 6 to 8 stay on the processor**, as they gain about nothing. The GPU's own cost for them
  is not measured.
- **Sea, water, Glacier and Cave** still refuse regions. Each needs new fill code.
- **The saving is small outside the Giant grove.** Most brick time is Plants, which stay on the
  processor.
- The low-end profile was not measured.

## First answer, before the change

Code: `origin/fix/gpu-on-562` at `78905f59`. The result above replaces the choice and the
handoff at the end of this part.

**Levels 1 to 8 would add 0.9% to 4.6% of the processor time for brick making.** This is under
10% at all five places. So we stopped before building it.

The reason: `Planet::plain` refuses almost every region from level 2 up. **Levels 4 to 8 had no
plain region at any place.** Those levels take 52% to 80% of the time.

### Method

- The real home Planet: the game's seed and full map size, with full settings.
- Five places: Spawn, Giant grove, temperate forest, meadow, Coast.
- An even sample of the families of bricks round a camera, at the 4090's view setting (0.8),
  weighted to the whole view. About 60 seconds for each place. Two runs.
- Each family is made twice: once by the processor, and once with its ground handed over for
  free, as a GPU would give it. The difference is what the GPU could save.
- "Processor time" here is brick making only. It does not include upload or drawing.
- The tool is `bins/client/examples/gpu_coarse_count.rs` in commit `c2a3ae45`. It is not in the
  branch tip.

### By place

All figures are shares of all brick-making time at that place. Two figures are run 1 / run 2.

| place | level 0 (the GPU does it today) | levels 1 to 8 would add | time in plain regions, levels 1 to 8 | level 8 (never plain) |
| --- | --- | --- | --- | --- |
| Spawn | 3.3% / 3.7% | 2.2% / 2.1% | 5.6% / 7.8% | 49% / 38% |
| Giant grove | 7.8% / 10.3% | 3.7% / 4.6% | 8.1% / 10.5% | 11% / 12% |
| forest | 4.6% / 4.0% | 2.2% / 2.0% | 8.2% / 9.5% | 17% / 23% |
| meadow | 2.5% / 2.6% | 1.4% / 0.9% | 3.5% / 4.6% | 10% / 14% |
| Coast | 5.1% / 5.1% | 3.6% / 3.5% | 5.8% / 5.6% | 10% / 14% |

"Time in plain regions" is the upper limit. Most of it is work that stays on the processor,
mainly Plants.

### Share of regions that are plain, by level (run 2)

| level | Spawn | grove | forest | meadow | Coast |
| --- | --- | --- | --- | --- | --- |
| 0 | 100% | 100% | 100% | 100% | 69% |
| 1 | 91% | 93% | 95% | 93% | 52% |
| 2 | 14% | 11% | 34% | 0% | 24% |
| 3 | 2% | 1% | 3% | 0% | 2% |
| 4 to 8 | 0% | 0% | 0% | 0% | 0% |

### Why regions are refused

`plain` reports the first reason it finds. The order is: sky or deep, water, Glacier, sea,
Formation, Cave, vines.

| level | main reasons |
| --- | --- |
| 1 to 3 | vines; at the Coast, sea |
| 4 to 6 | vines and sea; some Glacier and water |
| 7 and 8 | water, sea and Glacier; some Caves in the forest |

### What would have to change

**Important: each of these changes the ground.** The processor also makes plain ground with the
fill (#777), and the fill's ground is near the ground of the other path but not equal to it. So a
region that becomes plain gets different bytes. That needs a new generator version number.

The table below is rough. It times refused regions with the fill's ground, which lacks the
feature that caused the refusal.

| place | levels 1 to 8, if every region were plain | of that, by removing only the vines refusal |
| --- | --- | --- |
| Spawn | about 31% | about 5% |
| Giant grove | about 50% | about 26% |
| forest | about 21% | about 10% |
| meadow | about 30% | about 16% |
| Coast | about 39% | about 11% |

1. **Vines first.** Vines are the last check, so a region refused for vines has no other reason.
   The fill would have to draw the vines' skin on steep rock (`planet/surface.rs`). The curtains
   are already added afterwards by the processor. The check is also cautious: it refuses any box
   with a Biome that has vines and a slope that a rock step could make steep. A tighter check
   would free some regions with no new fill code. We did not measure how many.
2. **Then sea, water and Glacier.** Levels 7 and 8 need these. This is much more work in the fill.
3. **A limit stays.** Ground is only a part of the time at each level. The rest is mainly
   Plants. The second column of the table already allows for this.

### Limits

- Other jobs ran on the laptop during both runs. Some figures for one level moved by up to
  15 points between runs. The conclusion did not change.
- We did not measure the GPU itself. The count assumes that its ground is free.
- We did not measure the low-end settings. There, the fill only takes levels 0 to 2.

### Part 1: a tighter vine check (same day)

We then got the go-ahead to change the ground for vines (generator version 44). Part 1 asked
what a tighter check alone would free. Measured on the families that vines refuse:

| tighter check | share that becomes plain |
| --- | --- |
| a box of 2 bricks a side | 0% to 31% at level 1; 0% to 20% at level 2; 0% to 6% above |
| each brick alone | 8% or less |
| steps of the rock beds only where this box is rough | 0% at every level at spawn, grove, forest, meadow and jungle; Coast not measured |

Smaller pieces cannot help much, because the world map answers for a cell much larger than a
region.

**Not proven:** the tool also found no vine Voxel in any refused family, even at a jungle
mountain place at level 0. That is not believable enough to use. Check first that the tool can
see a vine, with a place that the vine tests (`planet/tests/vine_tests.rs`) know has one.

**Choice: draw the vines' skin in the fill** (option 2). No tighter check that we measured gives
most of the saving. One form is untried: ask the slope and the vine Biome in the same map cell.

### Handoff: what remains

Base: `origin/fix/gpu-on-562` (version 43, with the client's equality tests). The branch adds
only this note and render tests at levels 5 and 7. No product code has changed.

1. Prove or fix the vine count (above). If refused ground really holds no vines, a tighter
   check is much cheaper than drawing them. Decide again then.
2. Draw the skin in `render/src/fill/fill.wgsl` and its twin `planet-gen/src/fill.rs`. The rule
   is `vined()` in `planet/surface.rs` (steep, near the face, above the sea, in patches). Then
   stop `Planet::plain` refusing for vines. Take version 44, in its own commits. The curtains
   stay a processor step.
3. Make the loader take every level that `Planet::fills` accepts, in
   `client/src/loader/gpu_maker.rs`. Level 0 is fixed in `takes`, `box_of`, `FillSource` and
   `Family::make(&source, 1, ..)`. At levels 7 and 8, `FillSource` must also answer `two_pass`,
   `ground_brick`, `plant_brick` and `has_plants` as `PlanetSource` does, and `air_below` at
   every level.
4. Rules: vines stay within one Voxel of their level; the processor is not slower at any level
   (measure); no hill, river or Cave mouth appears or goes above level 0; GPU and processor
   bytes are equal at 1, 4 and all threads; seams between vined and plain regions.
5. Make pictures of one vined cliff, before and after, near and far. Run the count again.
   Give the saving reached next to the upper limit, and what still refuses levels 4 to 8, with
   the time shares of sea, water and Glacier.

Count tool: commit `59ade1af`, `bins/client/examples/gpu_coarse_count.rs`, with
`region_may_vine_tight` in `plain.rs`. It is not in the branch tip. Six places take about
10 minutes, plus the wait for the timing lock: allow more than 15 minutes.
