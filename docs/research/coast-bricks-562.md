# Why the coast makes so many more bricks than arrive (#562)

**Status, 2026-12-31: no result yet.** The counters are written and they build. They have never been run. The causes below come from reading the code.

## The two numbers

- **Generated** is every brick that the loader asks the generator to make. A brick that the loader skips (already held, proven air or proven hidden) is not counted. A plant pass counts as one more brick.
- **Arrived** is every brick that the scene thread takes in. It holds only bricks that are **not air**. It also holds the Guard's bricks, which "generated" does not count.
- **"Within 100 m" is a time, not a place.** Both numbers count the whole world, from the start of the load until the ground within 100 m is complete.

## What the code already tells us

Every brick that is made and is not air is sent to the scene thread. A cancelled job makes nothing. At most 512 jobs can be on the way at the end.

So almost all of the difference is bricks that **came out as air**. A ratio of 34 means about 97% air. A ratio of 5 means about 80% air. The counts must confirm this.

## Possible causes

| Cause | What the code does | What the counts would show |
|---|---|---|
| A. The same parent is done again | A repeat skips the children that are held. Air children are never held, so only they are made again. | `parents by times done` above x1. Many `made before` bricks, mostly air. If eviction causes it, `evicted units` is above 0. |
| B. Level 0 bricks are built to find they are air | At level 0 the air check is not asked (#544). | Many `level 0 child, air not asked` + `air`. The line `air_below proves` shows how many a check would skip. |
| C. The air check is too careful at coarse levels | Bounds near the sea, cliffs, Formations, Caves or plants cannot prove air. | Many `coarse child, air not proven` + `air`. The heights show where. |
| D. Two-pass levels never skip air | Trees can stand in a brick whose ground is air. | `ground pass of a two-pass level` + `air`. Expected to be small. |
| E. Sea surface | Children above the water are air. | Air just above the sea, with a parent that holds water. A flat sea gives about one air brick for each water brick, so it cannot explain 34 alone. |
| F. A longer load | The coast takes longer to 100 m, so more far work falls inside the count. | Most bricks are farther than 100 m. This changes the size of the numbers more than the ratio. |
| G. The counters differ | Guard bricks and jobs on the way are on one side only. | `arrived guard` is small and `sent ground` is close to `arrived ground`. It cannot explain 34. |

Hidden full bricks (sea bed, under the surface) are a second kind of waste. They arrive, so they do not raise the ratio. The `full bricks ... hidden true` lines count them.

## How to run

Run one place at a time on a quiet PC:

```
cargo build --release -p client
target\release\client.exe bench --load-near spawn > load-spawn.log 2>&1
target\release\client.exe bench --load-near coast > load-coast.log 2>&1
findstr /B /C:"load measure" /C:"LOAD " /C:"STUDY " load-spawn.log
findstr /B /C:"load measure" /C:"LOAD " /C:"STUDY " load-coast.log
```

## Reading the times

- Each `group` line ends with the number of bricks and the worker seconds spent making them. The time covers the generator call only.
- The checks cost about `ground jobs ... worker-s in all` minus the time of all ground groups.
- The counters slow the load a little. Do not compare the load times of these runs with runs of `main`.
- After the load, the program asks some questions again about the bricks it made. This takes extra time and memory before it exits.

The counters are in [load_study.rs](../../bins/client/src/load_study.rs). This is a study branch. Do not merge it.
