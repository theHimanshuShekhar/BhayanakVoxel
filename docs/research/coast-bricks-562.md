# Why the coast makes so many more bricks than arrive (#562)

**Date:** 2027-01-01. **Branch:** `study/coast-bricks-562`. No fix is built.

## The answer

- At the coast, 97% of the bricks made are air. Most of them are empty sky.
- The cause is the air check, `Planet::air_below`. It cannot prove that the sky is empty.
- Three kinds of Formation are allowed at this coast: sea stacks, arches and leaning cliffs. The check assumes that their rock may stand up to **150 m** above the ground and 150 m to the side. It assumes this even where no shape stands.
- In a sample of 81,862 unproven air parents, **no Formation shape reached any of them**. The highest thing that is really there is 25.8 m over the ground.
- So the game splits the empty sky into 40 cm bricks, one level at a time, and builds each one to find that it is air.
- **The fix to try first:** count a Formation only where one of its shapes reaches the brick. The ground stays the same. It removes 83% of the parents at the coast.
- At Spawn the cause is different. It is the trees. The same idea for trees removes 46% of the parents there.

## The two numbers

- **Generated** is every brick that the loader asks the generator to make.
- **Arrived** is every brick that the scene thread takes in. These are the bricks that are not air, and the Guard's bricks.
- Both count from the start of the load until the ground within 100 m is complete. "Within 100 m" is a time, not a place. At the coast, 96% of the air bricks made are still within 100 m of the camera.
- The ratio does not mislead much. Bricks made minus air bricks is almost the same as bricks arrived:

| | Spawn | Coast |
|---|---|---|
| Made | 6,285,786 | 43,622,643 |
| Air | 5,109,516 (81%) | 42,370,522 (97%) |
| Not air | 1,176,270 | 1,252,121 |
| Arrived (ground and plants) | 1,176,277 | 1,252,112 |
| Worker seconds making bricks | 480 | 1,137 |
| Time to 100 m | 53.6 s | 120.1 s |

That is 34.8 bricks made for each one that arrives at the coast, and 5.3 at Spawn. About the same number of bricks arrives at both places. The coast makes 7 times as many to get them.

## What was made (4090 PC, 16 threads)

Every brick made is in one row. The rows add up to the totals above.

**Coast**

| Level | Result | Bricks | Worker s | µs a brick |
|---|---|---|---|---|
| 0 | air | 36,997,294 | 695 | 19 |
| 0 | water | 271,407 | 16 | 60 |
| 0 | solid | 71,039 | 15 | 214 |
| 0 | mixed, with water | 185,182 | 31 | 169 |
| 0 | mixed | 393,213 | 87 | 221 |
| 1 | air | 4,681,703 | 93 | 20 |
| 1 | water | 65,996 | 6 | 87 |
| 1 | solid | 42,199 | 21 | 496 |
| 1 | mixed, with water | 46,795 | 17 | 353 |
| 1 | mixed | 93,088 | 90 | 967 |
| 2 | air | 599,520 | 14 | 23 |
| 2 | water, solid and mixed | 61,398 | 34 | |
| 3–12 | air | 92,005 | 3 | 31 |
| 3–12 | water, solid and mixed | 21,804 | 15 | |

**Spawn**

| Level | Result | Bricks | Worker s | µs a brick |
|---|---|---|---|---|
| 0 | air | 4,493,542 | 130 | 29 |
| 0 | solid | 88,977 | 18 | 206 |
| 0 | mixed | 798,314 | 154 | 193 |
| 1 | air | 531,235 | 18 | 34 |
| 1 | solid | 55,004 | 28 | 500 |
| 1 | mixed | 160,672 | 82 | 508 |
| 2 | air | 70,883 | 4 | 56 |
| 2 | solid and mixed | 51,649 | 32 | |
| 3–12 | air | 13,856 | 1 | 103 |
| 3–12 | solid, mixed and water | 21,654 | 12 | |

**The other splits**

- **Why built:** every level 0 brick is built without the air check (#544). Every coarser brick is built because the check could not prove air. Two levels at Spawn (7 and 8) are built in a ground pass and a plant pass; they are a few hundred bricks.
- **Made before:** none at the coast. 16 bricks at Spawn. So repeated work is not the cause.
- **Kept, sent, arrived:** every brick that is not air is sent to the scene thread and arrives. Air is not kept.
- **Full bricks that are never drawn** (sea bed, under the ground): at the coast about 180,000 level 0 and 44,000 level 1 water bricks, and a few thousand solid ones. They arrive, so they do not raise the ratio. They are a small, separate waste.

## The other suspects

| Suspect | Verdict (coast) |
|---|---|
| Bricks built only to find that they are air | **The cause.** |
| The same brick made twice | No. None at the coast. |
| Sea water and sea bed | Small. All-water bricks are 0.8% of bricks made. |
| Hidden full bricks built and dropped | None are dropped. They arrive. |
| A loose bound on the ground or water | Small. 0.5% of split parents. |
| Cliffs | No steep ground in the sample. |
| Plants | Second place. After fix 1, fix 2 still removes about half of the split parents that are left. |

## How a brick of sky gets made

1. The loader makes the 8 children of a parent. At level 1 and up it first asks `air_below` for each: "is everything under this brick air, down to level 0?"
2. If the answer is "proven", it does not build the brick.
3. If the answer is "not proven", it builds the brick. If the brick is air, the selection still splits it near the camera, because something may be under it.
4. At level 0 it builds all 8 without asking.

For a Formation, `air_below` takes the largest reach of every kind that the map allows near the brick (`Formations::reach_over`). A kind is allowed where one map texel near the brick could hold it. The brick must then be higher than the highest ground within 150 m, plus 150 m.

## Which test says "not proven" (dev box)

`examples/air_study.rs` walks the bricks within 100 m as the selection does. It uses a copy of `air_below` that names the test that decides. It found the same number of split parents as the 4090 run (coast 5,546,730 against 5,554,096; Spawn 882,198 against 886,513).

**Coast: split parents by the test that decided**

| Test | Parents | Share |
|---|---|---|
| Formation reach | 5,245,170 | 94.6% |
| Under the sea (correct) | 160,573 | 2.9% |
| In or on the ground (correct or close) | 112,510 | 2.0% |
| Bound on the ground or water, under a reach too | 28,477 | 0.5% |

Of the level 0 air bricks, 99.8% say "Formation reach" (sample of 144,261).

**Spawn: split parents by the test that decided**

| Test | Parents | Share |
|---|---|---|
| A tree near | 599,833 | 68% |
| In or on the ground | 201,313 | 23% |
| Bound on the ground or water | 53,160 | 6% |
| Grass blades' reach | 27,806 | 3% |
| Other | 86 | 0% |

Of the level 0 air bricks, 88% say "a tree near". `air_below` proves only 7.5% of them.

**Where the unproven air stands (coast, level 1 air parents, sample of 71,513)**

| Stands over | Share | | Height over the ground or sea | Share |
|---|---|---|---|---|
| Land | 61% | | under 2 m | 2% |
| Sea | 32% | | 2–8 m | 8% |
| Beach (ground under 2 m) | 7% | | 8–26 m | 24% |
| Ground steeper than 45° | 0% | | 26–64 m | 44% |
| | | | 64–135 m | 23% |

In every sample, all three kinds were allowed: sea stacks (130 m), arches (150 m) and leaning cliffs (135 m). No shape of any of them reached a sampled brick.

The log from the 4090 gives heights "over 26 m" for almost all air. Those are heights over **sea level**, not over the ground.

## Possible fixes

Each one must keep the rule: no hole and no cut tree.

### 1. Formations: count the reach only where a shape reaches the brick (try this first)

- **How:** ask `adds_near` and `hanging_near` for the brick. Generation itself asks the same two questions. If neither finds a shape, use no Formation reach.
- **Ground and picture:** the same bytes. `air_below` only decides which bricks are asked for.
- **Risk:** a hole, if something stands in the sky without a shape that says so, or if a shape that is made thicker at a coarse level is missed. The fix needs a test: for many random boxes, "proven air" must mean that every level 0 brick under the box is air.
- **Note:** another worker is changing `solid_below` and `air_below` to be cheaper with the same answers. This fix changes the answers, so do it after that work.

### 2. Plants too: count a Plant only where one of its shapes reaches the brick

- **How:** after the current test finds a Plant near, ask `shapes_in` at each level from 0 to the brick's level. Generation uses the same function.
- **Ground and picture:** the same bytes.
- **Risk:** higher than fix 1. Trees have different shapes at different levels, and this is a hot path. A missed shape cuts a tree.

### 3. An option that changes the ground: a lower limit for Formations

- You decided that the ground may change before 1.0. So we could limit the height and width of Formations, for example to 64 m, and lower the reach to match.
- **What changes in the picture:** no arches, stacks or leaning cliffs bigger than the limit.
- **Saving:** at most the 23% of unproven air parents that are 64 m or higher.
- **Verdict:** not worth it. Fix 1 saves much more and changes nothing.

A simpler check does not need a change of the ground here. Fix 1 is already a short question about the shapes that are there.

## The saving

**Parents and bricks** are counts from the dev box walk. **Seconds** are estimates.

| Place and fix | Parents not split | Bricks not made | Worker s saved | Time to 100 m |
|---|---|---|---|---|
| Coast, fix 1 | 4.60 million (83%) | 36.8 million (84%) | about 700 of 1,137 | 120 s → **60–70 s** |
| Coast, fixes 1 and 2 | 5.13 million (93%) | 41.1 million (94%) | about 780 of 1,137 | 120 s → **55–65 s** |
| Spawn, fix 1 | 0 | 0 | 0 | no change |
| Spawn, fixes 1 and 2 | 0.41 million (46%) | 3.3 million (52%) | about 97 of 480 | 54 s → **45–50 s** |

How the estimates were made:

- Worker seconds: the air bricks saved at each level, times the 4090 time for one air brick of that level. This does not count the check itself (next section).
- Scene thread: at the coast it spends 58 s of its 83 s in the tree (the selection). Two 4090 runs give a rough cost of 9 µs a parent. So fix 1 may cut the tree time from 58 s to about 18 s. This is a fit of two numbers to two runs. Treat it with care.
- The wall time cannot drop as far as the worker seconds do. The single scene thread also has 13 s of upload, and it is often the limit (#577).

## What the tighter test costs

The check was timed on one thread of the dev box, over a fixed sample of the bricks that are split today (coast 86,838, Spawn 13,832). Both runs had the exclusive timing lock. The table shows the second round.

| Place | Today | Fix 1 | Fixes 1 and 2 |
|---|---|---|---|
| Coast, one ask | 15 µs | 31 µs | 33 µs |
| Coast, sample proven air | 0% | 83% | 93% |
| Spawn, one ask | 24 µs | 24 µs | 37 µs |
| Spawn, sample proven air | 0% | 0% | 46% |

One ask gets dearer, but there are far fewer asks. The loader asks once for each of the 8 children of a parent at level 2 and up. **Estimate** of the total time in the check, summed over all loader threads:

| Place | Today | Fix 1 | Fixes 1 and 2 |
|---|---|---|---|
| Coast | 90 s (5.9 million asks) | 40 s (1.3 million) | 25 s (0.8 million) |
| Spawn | 30 s (1.2 million) | 30 s | 30 s (0.8 million) |

The 4090 PC has a faster processor and remembers some answers, so its times will differ.

## When the GPU fills plain ground

- `Planet::plain` (branch `feat/gpu-brick-fill-562`) refuses a region near the sea. About a third of the unproven sky at this coast stands over the sea, so the CPU would still make it.
- Sky over dry land, with no shape near, would pass `plain`. This is from reading the code. I did not check that the loader sends such sky to the GPU.
- The GPU fill does not stop the split. Every family still goes through the scene thread. So fix 1 is still needed.

## What was checked for safety, and what was not

- At Spawn and the coast, every level 0 brick under every split level 1 parent was built (about 6 million and 38 million). Neither fix 1 nor fixes 1 and 2 left out **any brick that could be seen**.
- One in 8 of the coarse bricks that only the tighter tests prove air was built. All were air.
- No Formation shape reached a sampled brick at those two places. So they do not test fix 1 near a Formation. A second check does:

Each row takes 6,000 random bricks at levels 1 to 3 (0.8 m to 3.2 m wide) round one Formation. It takes the bricks that only fix 1 proves to be air. It builds each one, and every level 0 brick under it. "Wrong" means that one of them held something.

| Formation and place | Proven air only by fix 1 | Of them, a shape within one brick's width | Wrong |
|---|---|---|---|
| Arches, 1 | 3,868 | 199 | 0 |
| Arches, 2 | 2,756 | 292 | 0 |
| Leaning cliffs, 1 | 3,678 | 114 | 0 |
| Leaning cliffs, 2 | 2,434 | 269 | 0 |
| Leaning cliffs, 3 | 4,096 | 73 | 0 |
| Sea stacks, 1 | 4,409 | 43 | 0 |
| All | 21,241 | 990 | 0 |

The same run for fixes 1 and 2 together took 22,019 bricks, 1,041 of them near a shape. None was wrong.

Not checked:

- The fix itself. There is no build of it and no 4090 run with it.
- The time to 100 m with a fix. All such times are estimates.
- **Spires.** The search found no place with them. Spires reach 250 m, so places with spires may be worse than this coast, and fix 1 is not tested there.
- Other coasts.
- Bricks of level 4 and up near a Formation.
- Flying and moving cameras.
- This check is a sample. It is not a proof.

## How to run

```
cargo build --release -p planet-gen --example air_study
target/release/examples/air_study spawn        # counts, about 5 minutes on 5 threads
target/release/examples/air_study coast        # counts, about 10 minutes
target/release/examples/air_study coast time   # cost of one ask
target/release/examples/air_study safety       # the tighter tests round real Formations
```

The load counters for the 4090 run are in [load_study.rs](../../bins/client/src/load_study.rs):

```
cargo build --release -p client
target\release\client.exe bench --load-near coast > load-coast.log 2>&1
findstr /B /C:"load measure" /C:"LOAD " /C:"STUDY " load-coast.log
```

The counters slow the load a little. Do not compare these load times with runs of `main`.

This is a study branch. Do not merge it.
