# What the far view costs to make (#787)

Part of map #785. Throwaway work: the code exists to answer one question.

**Status: measured on 2027-01-01.** Result: the skin does not get a trial, and coarser far
voxels save about two thirds of the making time. See [Results](#results).

## The question

The far view is what you see past 100 m. A "surface skin" is a proposed cheaper way to draw
it: a thin outer layer of ground instead of bricks worked out in full.

The [methods research](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/research/far-view-methods/docs/research/far-view-methods-2027-01-01.md)
sets the gate. Let **g** be the share of all brick-making time that a skin would remove.
Give the skin a trial only if g is at least one half in places players are often in.
Otherwise drop it.

The skin removes plain ground past 100 m: its heights, its Material, its brick fill, and the
proofs that a region is empty air or solid rock. It does not remove Plants, Formations,
water or Edits.

The measurement also answers: how many bricks each level makes and keeps, and what a
coarser setting past 100 m saves while the view inside 100 m stays as it is today.

## How to run it

Build first. Then run everything in one timing slot, through the far-view wrapper. The first
two runs give the results (`--patch 4`, 600 s each). The last two are a short check with
`--patch 1`, to show how much warm caches matter (see "How far to trust the numbers").

```sh
~/.cache/farview/farview-run cargo build --release -p client --example far_cost
~/.cache/farview/farview-run --timing bash -c '
  cargo run --release -q -p client --example far_cost -- --plants normal --patch 4 &&
  cargo run --release -q -p client --example far_cost -- --plants low --patch 4 &&
  cargo run --release -q -p client --example far_cost -- --plants normal --max-seconds 120 --out far-cost-normal-p1.csv &&
  cargo run --release -q -p client --example far_cost -- --plants low --max-seconds 120 --out far-cost-low-p1.csv'
```

| | Expected | Basis |
| --- | --- | --- |
| Time | about 25 minutes for all four runs | 600 + 600 + 120 + 120 s of sampling, plus a few seconds each to load the map |
| Peak memory | under 4 GB | 2.9 GB in a 150 s run with `--patch 4` and 24 threads (normal plants); memory may grow a little in a longer run |

Add `--quick` for a run of about a minute that shows that it works. The other options are
listed at the top of [`far_cost.rs`](../../bins/client/examples/far_cost.rs).

Each run prints one table at the end and writes a CSV file with every level of every setting
(`far-cost-normal.csv`, `far-cost-low.csv` unless `--out` names another). The CSV is rewritten after each round, so a run
that is stopped keeps its last whole round.

The two plant depths are two runs. The generator keeps the places of Plants in caches that
the whole process shares, so a second depth in one run would look cheaper than it is.

## Method

### What is counted

A camera stands still 2 m over a place. The loader makes bricks in families of eight: the
children of one brick a level up. The renderer splits a brick where it is near enough,
not hidden by the horizon and not proven to be empty air. The example finds these families
and makes them with the loader's own code (`Family::make` over a memoised source, and the
second pass for Plants on the levels that have one).

- **Made** is how many bricks were worked out.
- **Kept** is how many of them the loader holds on to.
- **CPU time** is the sum of the time of all threads.
- **Past 100 m** means that the whole parent brick is more than 100 m from the camera.

### Settings

The LOD bias sets how far each level is used. A higher bias makes the view coarser sooner.
The first number is the bias within 100 m, the second the bias past it.

| Name | Within 100 m | Past 100 m | Use |
| --- | --- | --- | --- |
| 0.8 | 0.8 | 0.8 | today on the 4090; all savings are against it |
| 1 | 1 | 1 | |
| 2 | 2 | 2 | |
| 3 | 3 | 3 | near what a low-end machine uses |
| 0.8/2 | 0.8 | 2 | today's detail inside, bias 2 past 100 m |
| 1/2 | 1 | 2 | |
| 0.8/3 | 0.8 | 3 | |

**Bias 0.8 and bias 1 draw the same inside 100 m.** At the game's 1440p reference, 5 cm
Voxels reach 128 m at bias 0.8 and 103 m at bias 1. So 100 m of the view is all level 0 at
both. The rows `0.8/2` and `1/2` are therefore equal.

Plant depth is **normal** (the 4090: all quality levers full, deepest water) or **low-end**
(Plant shapes end at level 2, shallowest water).

### Places

All are on the game's own Planet (seed `0xB4A7_A9AC`, map size 4096).

| Name | Place |
| --- | --- |
| grove | the first giant grove |
| forest | a Temperate forest |
| open | a Meadow: open land with few trees |
| coast | land next to the sea |

The last three are the middle land texel of that kind in map order, with little river
drainage and no lake. The example prints the latitude and longitude of each.

### The sample

Making the whole far view takes too long for four places, six settings and two depths. The
example makes a sample instead.

For each level it spreads points evenly over the disc that the level reaches. Each point
picks the column of bricks over it. The column runs from 150 m over the ground down to the
first buried brick. Each column is weighted by the number of columns it stands for, so the
result estimates the whole disc. With `--patch N`, each point takes a block of N × N
neighbouring columns instead.

A round is four points for each place and level. Rounds are added until the time budget
(600 s by default) is used up. The first round always runs whole. All settings use the same
columns, so their differences are more exact than each total.

### How time is split

Each thread has a timer for the kind of work it is doing. When the timer is off, it does
nothing and changes no brick.

| Kind | What it is |
| --- | --- |
| ground | plain ground: heights, Material, brick fill |
| proof | proving that a brick is empty air or solid rock |
| search | looking for water, Formations or Caves near a brick and finding none |
| wet_ground | filling a brick with a river in reach |
| carved_ground | filling a brick that Caves or Formations change |
| plants | Plants |
| formations | Formations and Caves |
| water | water |
| beside | questions about bricks of other families; a full load makes these once, for their own family |
| rest | the loader's own work |
| replant | ground worked out again in the second pass for Plants |

The result gives two shares:

- **g** = (ground + proof) past 100 m ÷ all making time. A skin surely removes this.
- **g_max** also counts search, wet_ground, carved_ground, rest, replant and beside past
  100 m. A skin cannot remove more than this.

Read them against the gate like this:

| Result | Decision |
| --- | --- |
| g is one half or more | give the skin a trial |
| g_max is less than one half | drop the skin |
| anything between | not decided; look at the kinds in the CSV |

## How far to trust the numbers

- **Counts** (made, kept) do not depend on the machine or on the number of threads, when the
  run uses `--rounds N`. With a time budget, a faster machine takes more rounds.
- **Times** are wall-clock times of each thread. With more threads than cores, each thread
  runs slower, so the sum is higher. Compare shares, not seconds, between machines.
- **Other work on the machine** raises the times. Use a quiet machine.
- **The timer** adds about 40 ns each time it starts. This is an estimate, not a measurement.
  It matters most for kinds that start very often and do very little.
- **The error** (`+-`) is two standard errors of g, from the spread between rounds. With one
  round there is none. It covers the choice of columns only, not the other points on this
  list. A few very costly bricks can make it wide, for example at level 8 in the grove (about
  33 ms a brick, #644).
- **Cold caches change the answer.** The game makes neighbouring bricks one after another, so
  later ones find work already done. A lone column (`--patch 1`) does not. In short test runs,
  `--patch 4` gave a higher g than `--patch 1`, in some places by more than the error and
  across the one half line. So read the gate from the `--patch 4` runs. If g still rises
  between the two patch sizes, try a larger one before you decide a close case.
- **Level 0 counts look right.** In an early test run, the Meadow made 231 level 0 bricks per
  square metre. The [benchmark history](../perf/bench-history.md) records about 180 for the
  20 m ring round the Spawn, also a Meadow.
- **Whole totals have one rough check,** against a real whole fill at Spawn (see Results). Shares
  and savings depend on this less than counts do.

## What it cannot tell

- **How much you see.** It counts bricks made, not bricks drawn or pixels covered.
- **Levels past 12**, which the Guard covers, and **Edits**.
- **GPU work.** Uploads and drawing are not timed. If the GPU fills some levels, leave those
  levels out of g by using the CSV.
- **Sky islands** and anything else more than 150 m over the ground.
- **Movement.** The camera stands still. Nothing is said about streaming while you fly.
- **The whole Planet.** It is four places with one column of weight at each point.
- **A warm game.** Each round starts new threads, so some caches start empty.

## Results

Measured on the dev box on 2027-01-01, 06:59 to 07:22 IST, on commit `a6ef8d57` (main with the
coast air fix, #800), 24 threads. Normal plants took 20 rounds, low-end plants 25 rounds, both
with `--patch 4`. The raw data and the script that makes the first two tables are in
[far-view-costs-data](far-view-costs-data/).

### The answer

**The skin does not get a trial.** The user set the test on 2027-01-01: the skin must save at
least half of the making time in at least 3 of 4 places, with full plants, compared with the
improved voxels, and with the GPU making plain ground. "Improved voxels" means bias 2 or 3 past
100 m (`0.8/2`, `0.8/3`).

| Place, normal plants, 0.8/2 | Processor makes all ground | GPU makes level 0 | GPU makes plain ground at all levels |
| --- | --- | --- | --- |
| grove | 50% (at most 57%) | 54% (at most 61%) | 0% (at most 19%) |
| forest | 33% (at most 37%) | 34% (at most 39%) | 0% (at most 8%) |
| open | 47% (at most 51%) | 48% (at most 52%) | 0% (at most 8%) |
| coast | 33% (at most 37%) | 36% (at most 40%) | 0% (at most 7%) |

- **"At most"** here also counts the questions about other families' bricks (`beside`) as saved,
  so it is up to 2 points higher than g_max in the next table.
- **The last column is the test.** ADR 0010 makes the GPU the default maker of ground. On
  2027-01-01 it makes level 0 only, so the coarser levels are a plan, not a measurement.
- **That plan is further away than it looked.** A later count on the same day
  (`docs/research/gpu-coarse-levels-count-2027-01-01.md` on branch `feat/gpu-coarse-562`) found
  that the GPU could take almost no ground past level 3 today: vines, sea, water and Glaciers
  keep those regions on the processor. Levels 1 to 8 would save only 1% to 5% of the making
  time. So read the last column as a far goal, and the first two columns as the near future.
- **The result does not hang on that plan.** In the first two columns, forest and coast stay under
  one half even with their error added, so at most 2 of 4 places can pass.
- **It does hang on the coarser far view.** At today's setting (0.8) and with the GPU at level 0
  only, all four places are at about one half or more. So if the user does not approve coarser far
  Voxels from the pictures, ask the skin question again.
- **Low-end plants on the processor alone would probably pass** (table below; the coast is
  close, 53 +- 7%). The
  test uses full plants, and the default ground maker of low-end PCs is still open (ADR 0010).

### The share a skin would remove when the processor makes all ground: g +- error (g_max)

| Place | Plants | 0.8 | 1 | 2 | 3 | 0.8/2 | 0.8/3 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| grove | normal | 71 +- 5% (76%) | 65 +- 5% (70%) | 58 +- 11% (65%) | 57 +- 16% (66%) | 50 +- 11% (56%) | 38 +- 18% (44%) |
| grove | low-end | 83 +- 3% (87%) | 79 +- 3% (83%) | 71 +- 9% (75%) | 72 +- 15% (77%) | 58 +- 12% (61%) | 42 +- 21% (44%) |
| forest | normal | 51 +- 9% (55%) | 45 +- 11% (49%) | 35 +- 9% (40%) | 30 +- 4% (35%) | 32 +- 8% (36%) | 24 +- 5% (27%) |
| forest | low-end | 72 +- 6% (78%) | 70 +- 7% (76%) | 66 +- 9% (71%) | 60 +- 12% (68%) | 57 +- 12% (61%) | 39 +- 18% (44%) |
| open | normal | 64 +- 6% (68%) | 59 +- 8% (63%) | 48 +- 16% (52%) | 50 +- 10% (57%) | 47 +- 16% (51%) | 46 +- 11% (52%) |
| open | low-end | 86 +- 3% (89%) | 86 +- 3% (88%) | 83 +- 8% (86%) | 84 +- 8% (88%) | 79 +- 10% (81%) | 72 +- 14% (75%) |
| coast | normal | 57 +- 10% (60%) | 51 +- 13% (53%) | 36 +- 14% (39%) | 26 +- 10% (30%) | 33 +- 12% (36%) | 21 +- 8% (23%) |
| coast | low-end | 73 +- 3% (74%) | 69 +- 4% (71%) | 61 +- 7% (63%) | 60 +- 10% (62%) | 53 +- 7% (53%) | 37 +- 17% (38%) |

### Bricks and time at setting 0.8

| Place | Plants | Made, million | Kept, million | CPU s | Past 100 m |
| --- | --- | --- | --- | --- | --- |
| grove | normal | 124.4 | 26.0 | 41,144 | 94% |
| grove | low-end | 119.5 | 24.3 | 34,046 | 93% |
| forest | normal | 53.8 | 20.0 | 23,764 | 96% |
| forest | low-end | 50.7 | 17.6 | 15,054 | 95% |
| open | normal | 34.8 | 13.5 | 40,288 | 98% |
| open | low-end | 32.1 | 11.7 | 28,662 | 98% |
| coast | normal | 21.7 | 11.0 | 5,786 | 91% |
| coast | low-end | 19.5 | 8.8 | 4,340 | 90% |

**Check against a real fill.** A whole fill at Spawn, also a Meadow, made about 39.4 million
bricks (4.92 million jobs of 8) and 11.2 million arrived (#564). The place `open` gives 34.8 and 13.5
million. The code and the exact place differ, so this is a rough check. It supports the totals.

### CPU time saved against setting 0.8

| Place | Plants | 1 | 2 | 3 | 0.8/2 | 0.8/3 |
| --- | --- | --- | --- | --- | --- | --- |
| grove | normal | 35% | 80% | 90% | 77% | 85% |
| grove | low-end | 39% | 85% | 93% | 81% | 87% |
| forest | normal | 31% | 76% | 89% | 74% | 86% |
| forest | low-end | 37% | 83% | 93% | 81% | 89% |
| open | normal | 27% | 71% | 86% | 70% | 84% |
| open | low-end | 31% | 81% | 90% | 80% | 89% |
| coast | normal | 27% | 64% | 76% | 61% | 70% |
| coast | low-end | 31% | 77% | 88% | 73% | 81% |

### Bricks saved with today's detail inside 100 m

| Place | Plants | Made saved, 0.8/2 | Kept saved, 0.8/2 | Made saved, 0.8/3 | Kept saved, 0.8/3 |
| --- | --- | --- | --- | --- | --- |
| grove | normal | 55% | 64% | 58% | 71% |
| grove | low-end | 56% | 67% | 59% | 73% |
| forest | normal | 65% | 73% | 70% | 83% |
| forest | low-end | 66% | 77% | 71% | 84% |
| open | normal | 62% | 72% | 67% | 80% |
| open | low-end | 65% | 74% | 69% | 81% |
| coast | normal | 67% | 71% | 73% | 79% |
| coast | low-end | 69% | 73% | 74% | 80% |

### Per level, open land, setting 0.8, normal plants

| Level | Voxel | Made, million | Kept, million | CPU s | Share past 100 m |
| --- | --- | --- | --- | --- | --- |
| 0 | 5 cm | 12.50 | 1.78 | 779 | 37% |
| 1 | 10 cm | 6.18 | 1.81 | 1,263 | 81% |
| 2 | 20 cm | 3.34 | 1.56 | 1,339 | 97% |
| 3 | 40 cm | 2.64 | 1.63 | 3,186 | 100% |
| 4 | 80 cm | 2.86 | 2.06 | 9,401 | 100% |
| 5 | 1.6 m | 2.36 | 1.83 | 7,987 | 100% |
| 6 | 3.2 m | 2.40 | 1.75 | 6,728 | 100% |
| 7 | 6.4 m | 1.78 | 0.79 | 5,595 | 100% |
| 8 | 12.8 m | 0.61 | 0.21 | 3,879 | 100% |
| 9 | 25.6 m | 0.11 | 0.05 | 106 | 100% |
| 10 | 51.2 m | 0.04 | 0.02 | 15 | 100% |
| 11 | 102.4 m | 0.02 | 0.01 | 7 | 100% |
| 12 | 204.8 m | 0.01 | 0.00 | 4 | 100% |

### CPU time past 100 m by kind, setting 0.8, normal plants

| Kind | grove | forest | open | coast |
| --- | --- | --- | --- | --- |
| ground | 72% | 49% | 63% | 56% |
| proof | 4% | 4% | 2% | 6% |
| search | 1% | 1% | 1% | 1% |
| wet_ground | 2% | 2% | 2% | 0% |
| carved_ground | 0% | 0% | 0% | 0% |
| plants | 18% | 42% | 31% | 33% |
| formations | 1% | 1% | 1% | 1% |
| water | 0% | 0% | 0% | 1% |
| beside | 1% | 1% | 0% | 2% |
| rest | 0% | 0% | 0% | 0% |
| replant | 2% | 1% | 1% | 1% |

### CPU time past 100 m by kind, setting 0.8/2, normal plants

| Kind | grove | forest | open | coast |
| --- | --- | --- | --- | --- |
| ground | 65% | 36% | 49% | 39% |
| proof | 4% | 3% | 1% | 4% |
| search | 2% | 1% | 1% | 1% |
| wet_ground | 2% | 2% | 1% | 0% |
| carved_ground | 1% | 0% | 0% | 0% |
| plants | 21% | 56% | 45% | 53% |
| formations | 1% | 0% | 0% | 0% |
| water | 0% | 0% | 0% | 0% |
| beside | 1% | 1% | 0% | 1% |
| rest | 0% | 0% | 0% | 0% |
| replant | 4% | 2% | 2% | 2% |

### What else the numbers say

- **Coarser far voxels save most of the time by themselves.** Bias 2 past 100 m saves 61% to 77%
  with normal plants and keeps the view inside 100 m as it is.
- **Plants are the next cost.** At 0.8/2 they are the largest kind past 100 m in the forest and at
  the coast. Once the GPU makes ground they are almost all that is left.
- **Patch size matters a little.** With `--patch 1` every g at 0.8/2 and normal plants is 4 to 8
  points lower. A larger patch was not tried. It could raise g again, but not in the GPU column,
  where nothing certain is left to save.


## Special rules of the far view

These are the rules that make a coarse Voxel look like the fine world under it. A new far
look would have to keep, replace or drop each one.

- **Lines** are non-blank, non-comment lines of the named function or span, on branch
  `proto/far-view-costs`. Shared helpers are not counted, so read them as sizes, not sums.
- **Levels** are Voxel levels: level n has Voxels of 5 cm × 2^n.
- **Off for a picture** is how to turn the rule off today to see what it does. "No switch"
  means that only a code change can.
- Paths are under `crates/planet-gen/src/`, unless the path starts with `crates/`.

### Colour and surface

| Rule | Where | Lines | Levels | Off for a picture |
| --- | --- | --- | --- | --- |
| Surface Material on a coarse Voxel: the top of the ground shows, not its middle | `planet.rs`: `expose` 2080, `top_within` 2152, `sealed` 1737, `air_floor` 1746 | 106 | 1 and up | no switch |
| River tint (#266): a thin river colours the Voxel it crosses | `rivers.rs` `crosses` 1530, used in `top_within` near 2185 | 17 + use | coarse levels, while the river is at least 1/8 of a Voxel wide | no switch |
| Canopy tint: ground takes the colour of the trees that are not drawn | `planet/trees/place.rs` `canopy_tint` 1845, called at `planet.rs` 2195 | 38 | 9 and up; low-end 3 and up | `without_plants`, which also removes all Plants |
| Kelp tint | `planet/trees/kelp.rs` 333, 391, 413 (`kelp_marks`, shapes and tint) | 165 | tint 3 to 6; shapes 0 to 2 | `without_blades` or cover density 0, which also removes ground cover blades |
| Seagrass tint | `planet/trees/seagrass.rs` 69, 133, 157 (shapes and tint) | 145 | tint 3 to 6; shapes 0 to 2 | the same switch as kelp |
| Polar sea ice on coarse Voxels (#392) | `planet.rs` near 1650 and 1882, and in `top_within` | not counted | 1 and up | no switch |

### Plant shapes

| Rule | Where | Lines | Levels | Off for a picture |
| --- | --- | --- | --- | --- |
| Wood is drawn only while its width × 8 is at least a Voxel | `planet/trees/shape.rs` 134, 168, 176 | 25 | 0 to 8 | no switch |
| Smallest trunk and limb radius: 0.87 of a Voxel, so wood has no gaps | `planet/trees.rs` 483 `SOLID`; used in `planet/trees/tree.rs` | 4 | all wood levels | no switch |
| Boughs are thinner than the trunk, and the hidden top of a trunk too | `planet/trees.rs` 456, 480; used in `planet/trees/build.rs` 114, 645 | 3 | all wood levels | no switch |
| Leaves change form by level: clusters, then masses, then one envelope | `planet/trees.rs` 489; `planet/trees/crown.rs` `coarse_crown` 201 | 87 | clusters 0 to 5, masses 6 to 7, envelope 8 | no off switch; a lever starts masses at 5 or 6 |
| Leaf clumps shrink and keep no holes | `planet/trees/holes.rs` 54, `planet/trees.rs` 474, 477, `planet/trees/tree.rs` near 530 | about 9 | clumps up to 4 Voxels | no off switch; a lever sets 2 or 4 |
| Level bands of single species (palm, umbrella, curtains, strands, vines) | `palm.rs` 15, `umbrella.rs` 7, `curtains.rs` 38, `strands.rs` 21 (in `planet/trees/`), and `vines.rs` 27 | about 23 | own bands, 0 to 8 | no switch |
| Mangrove roots end early | `planet/trees/mangrove.rs` 102, 153 | not counted | 0 to 2, no far tint | `without_plants` |

### What is left out

| Rule | Where | Lines | Levels | Off for a picture |
| --- | --- | --- | --- | --- |
| Each kind of Plant ends at a level | `planet/trees.rs` 374, 425, 432; `planet/trees/blades.rs` 166; `planet/crystals.rs` 94 | not counted | trees 8, middle storey 4, ground cover 2, crystals 3 | `without_plants`, `without_giants`, `without_blades`, `with_plant_levels` |
| Far forest thinning: fewer trees are drawn far away | `planet/levers.rs` `draws_far` 147 | 9 | 3 and up | `far_forest` = 1.0 (full levers) |
| Plants are made in a second pass | `planet.rs` 1477 to 1514, and the loader | 26 + loader | 7 and 8; never low-end | changes no Voxel, so nothing to see |
| Small detail noise is dropped | `detail.rs` `has` 170 | 3 | every coarse level | no switch |
| Caves end | `caves.rs` `carves_voxels_of` 101 | 3 | caves up to 7 | no switch |
| Leaning cliffs end | `formation/cliff.rs` 68 | not counted | up to 9 | `with_formations` or `without_standing_kinds`, which remove all |
| Rock bands only while a Voxel is small enough to show them | `strata.rs` `bands_visible` 601 | 3 | fine levels | no switch |

### Main findings

- **Few rules can be turned off.** None of the colour rules has its own switch. A picture
  "without the canopy tint" also loses all Plants.
- **The kelp and seagrass tints share a switch** with ground cover blades.
- **`far_look.rs` changes nothing yet.** `crates/render/src/far_look.rs` names two trial
  switches, `noise_fade` and `haze`. On the commit this branch starts from, nothing reads
  them. Other far-view branches may change this.
- **Not looks:** the horizon cap (#81) and the LOD bias choose which bricks are drawn. They
  are not in the table.
