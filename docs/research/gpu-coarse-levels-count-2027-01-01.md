# What GPU ground at coarser levels could save (#562)

Date: 2027-01-01. Machine: the icarus laptop (24 threads, AMD graphics in the processor).
Code: `origin/fix/gpu-on-562` at `78905f59`.

## Answer

**Levels 1 to 8 would add 0.9% to 4.6% of the processor time for brick making.** This is under
10% at all five places. So we stopped before building it.

The reason: `Planet::plain` refuses almost every region from level 2 up. **Levels 4 to 8 had no
plain region at any place.** Those levels take 52% to 80% of the time.

## Method

- The real home Planet: the game's seed and full map size, with full settings.
- Five places: Spawn, Giant grove, temperate forest, meadow, Coast.
- An even sample of the families of bricks round a camera, at the 4090's view setting (0.8),
  weighted to the whole view. About 60 seconds for each place. Two runs.
- Each family is made twice: once by the processor, and once with its ground handed over for
  free, as a GPU would give it. The difference is what the GPU could save.
- "Processor time" here is brick making only. It does not include upload or drawing.
- The tool is `bins/client/examples/gpu_coarse_count.rs` in commit `c2a3ae45`. It is not in the
  branch tip.

## By place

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

## Share of regions that are plain, by level (run 2)

| level | Spawn | grove | forest | meadow | Coast |
| --- | --- | --- | --- | --- | --- |
| 0 | 100% | 100% | 100% | 100% | 69% |
| 1 | 91% | 93% | 95% | 93% | 52% |
| 2 | 14% | 11% | 34% | 0% | 24% |
| 3 | 2% | 1% | 3% | 0% | 2% |
| 4 to 8 | 0% | 0% | 0% | 0% | 0% |

## Why regions are refused

`plain` reports the first reason it finds. The order is: sky or deep, water, Glacier, sea,
Formation, Cave, vines.

| level | main reasons |
| --- | --- |
| 1 to 3 | vines; at the Coast, sea |
| 4 to 6 | vines and sea; some Glacier and water |
| 7 and 8 | water, sea and Glacier; some Caves in the forest |

## What would have to change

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

## Limits

- Other jobs ran on the laptop during both runs. Some figures for one level moved by up to
  15 points between runs. The conclusion did not change.
- We did not measure the GPU itself. The count assumes that its ground is free.
- We did not measure the low-end settings. There, the fill only takes levels 0 to 2.
