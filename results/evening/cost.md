# What the evening sun fix costs on the GPU (issue #806)

A is `98ea9e88`, before the fix. B is `c72e6a0f`, with the fix. RTX 4090, 2560x1440 output, traced at 1280x720 (scale 0.5, the game's default).

## Short answer

| View | Sun height | A, whole frame (ms) | B, whole frame (ms) | The fix adds (ms) |
|---|---|---|---|---|
| Forest hills, 80 m up | 66° (noon) | 7.43 | 10.40 | **+3.0** |
| Forest hills | 36° | 6.71 | 10.28 | **+3.6** |
| Forest hills | 28° | 7.01 | 10.69 | **+3.7** |
| Forest hills | 11° | 8.11 | 12.27 | **+4.2** |
| Sand and lake (see note) | 57° (noon) | 5.71 | 6.35 | **+0.6** |
| Sand and lake | 35° | 5.73 | 6.43 to 9.58 (see note) | **+0.7** |
| Sand and lake | 28° | 5.80 | 6.47 | **+0.7** |
| Sand and lake | 15° | 5.88 | 6.67 | **+0.8** |

- From the air, the fix adds 3 to 4 ms a frame (40 to 52 % more). Most of it is the `gi` pass (about +1.9 ms). `shadows` adds 0.5 to 1.7 ms and `normals` about 0.5 ms.
- In the sand view it adds 0.6 to 0.8 ms. `normals` gets 0.07 ms cheaper there.
- **Correction.** An earlier version called the second view "forest edge, near the ground". That was wrong. The view was asked for as the tour's "forest edge", but the picture shows sand and a lake from high up, with no trees or grass close by. So only the first view measures grass and forest.
- The `primary` pass does not change. In the sand view it was sometimes slow in single runs, in both A and B (up to 3.89 ms instead of 0.71). That is why the "adds" figure for that view is taken from the frame without `primary`. All passes are in [timing-tables.md](timing-tables.md) and [timing.csv](timing.csv).

## First start after an update is much slower with the fix

The first run of each program had to build its GPU programs (shaders). The time from the end of the place search to the GPU being ready:

| Program | First run | Later runs |
|---|---|---|
| A, before | 67 s | under 1.5 s |
| B, with fix | **486 s (8 minutes)** | under 1.5 s |

A second measurement, with another copy of each program (the picture runs, without the timing addition), gave about the same: A about 70 s, **B 517 s**. The GPU was idle during the wait. I measured this only in the offline picture tool, not in the game window. I did not find out which shader is slow.

## How it was measured

- Tool: `client flythrough --offline` with a measurement-only addition that prints the pass times ([timing-only.patch](timing-only.patch), never committed to product code). `client lookdev` was tried first and was too slow to use: no view was built within 15 minutes.
- Order A, B, A, B, A, B. One load a run, both views, four sun heights. Views are in [timing-views.toml](timing-views.toml).
- Each figure is the average of the last 120 still frames, then the median of 3 runs. The spread is in the full tables.
- The loading never caught up. Each view was measured after 45 s of loading. Between runs, the counts of what was still missing were within 4 % in the first view and within 13 % in the second.
- GPU clocks were not locked and the live wallpaper was not stopped. The GPU ran at 2535 to 2685 MHz. No video was playing (video decode 0 % in all samples).
