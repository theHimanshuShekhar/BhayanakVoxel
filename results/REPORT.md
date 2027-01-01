# Far view: the evening sun fix and the step lines (issue #806)

Measured on 2027-01-02 on the Windows PC (deimos, RTX 4090).

## Programs

| Name | Commit | What it is |
|---|---|---|
| A | `98ea9e88` | Before the evening sun fix |
| B | `c72e6a0f` | With the fix |
| D | `b52f0c8b` | Throwaway build that draws each picture with the far sun rule off, then on. Never merge it. |

## Decide from these

1. **Cost of the fix:** [evening/cost.md](evening/cost.md). From the air it adds 3 to 4 ms a frame. In the sand view it adds 0.6 to 0.8 ms.
2. **Before and after the fix:** [evening/pictures.md](evening/pictures.md) and the sheet below (A left, B right).
3. **The far sun rule and the step lines:** the section "Step lines" below.

![Before and after the fix](evening/sheet-before-after.jpg)

## GPU time, whole frame (median of 3 runs, ms)

| View | Sun height | A | B | Fix adds |
|---|---|---|---|---|
| Forest hills, 80 m up | 66° | 7.43 | 10.40 | +3.0 |
| Forest hills | 36° | 6.71 | 10.28 | +3.6 |
| Forest hills | 28° | 7.01 | 10.69 | +3.7 |
| Forest hills | 11° | 8.11 | 12.27 | +4.2 |
| Sand and lake | 57° | 5.71 | 6.35 | +0.6 |
| Sand and lake | 35° | 5.73 | 6.43 to 9.58 | +0.7 |
| Sand and lake | 28° | 5.80 | 6.47 | +0.7 |
| Sand and lake | 15° | 5.88 | 6.67 | +0.8 |

The spread between runs and all passes are in [evening/timing-tables.md](evening/timing-tables.md).
"Fix adds" for the sand view leaves out the `primary` pass, which was slow in some single runs of both programs.

## Step lines: far sun rule off and on (program D)

Each pair comes from one load, so the same ground is loaded in both.

### Forest, morning low sun (24°). Left off, right on.

| Off | On |
|---|---|
| ![off](steps/crops/forest-cover-low-off.png) | ![on](steps/crops/forest-cover-low-on.png) |

### Forest, evening sun (23.6°)

| Off | On |
|---|---|
| ![off](steps/crops/forest-cover-eve-off.png) | ![on](steps/crops/forest-cover-eve-on.png) |

### High view, morning low sun (24°)

| Off | On |
|---|---|
| ![off](steps/crops/high-low-off.png) | ![on](steps/crops/high-low-on.png) |

### High view, evening sun (10.4°)

| Off | On |
|---|---|
| ![off](steps/crops/high-eve-off.png) | ![on](steps/crops/high-eve-on.png) |

### Numbers

From `lines.py`, crop 0 1120 320 1330. "Line pixels" are pixels over 5 % darker than the ground round them.
The count takes in every small dark mark (plants, shadows, stripes), not only step lines.

| View | Sun | Line pixels off → on | Mean dip off → on | Mean brightness off → on |
|---|---|---|---|---|
| Forest | low | 16.43 % → 12.55 % | 15.6 % → 16.5 % | 128.0 → 128.4 |
| Forest | evening | 11.72 % → 17.54 % | 10.1 % → 14.6 % | 63.3 → 110.5 |
| Forest | noon | 12.93 % → 12.51 % | 18.7 % → 18.4 % | 143.8 → 143.2 |
| High | low | 10.27 % → 6.75 % | 8.6 % → 11.6 % | 177.4 → 185.9 |
| High | evening | 6.36 % → 5.06 % | 9.1 % → 13.5 % | 157.1 → 171.9 |
| High | noon | 4.35 % → 4.22 % | 14.5 % → 14.8 % | 197.4 → 197.2 |

### What I saw

- **Forest, low sun:** the thin dark step lines on the ground are there with the rule off. They are gone with it on. Faint, broad ripples remain.
- **Forest, evening:** with the rule off, the ground gets no direct sun. It is flat and dark, so no lines show. With it on, the ground is lit and has long shadows. **Some thin wavy dark lines are still there**, right of the large tree, and broad ripples show low left. The rise in "line pixels" is not a fair comparison, because off has no sun.
- **High view, low and evening sun:** the dense stripes on the sand are much weaker with the rule on. Fine stripes remain in the foreground.
- **Noon:** off and on look nearly the same.
- **Dark dome, ring or edge:** I saw none that comes with the rule. The nearest ground in these views is probably further than 26 m (I did not measure it), so **these pictures cannot settle the 8 to 26 m question**. The high view has a flat-topped land mass on the horizon and a change of sand colour in the foreground. Both show with the rule off and on.

Full size pictures (960x1440): [steps/forest-cover](steps/forest-cover) and [steps/high](steps/high).

## Loading times

| Run | Time |
|---|---|
| A and B: planet ready | 6 to 7 s |
| A and B: search for the places | 14 to 16 s |
| A: first start, GPU programs (shaders) | 67 to 70 s |
| B: first start, shaders | **486 to 517 s** |
| A and B: later starts, shaders | under 1.5 s |
| A: picture run, whole | 1038 s |
| B: picture run, whole (with first start) | 1484 s |
| D: first start (warm-up run, stopped after loading) | 597 s: 71 s new world map, about 500 s shaders |
| D, forest: world made | 22 s |
| D, forest: loading the view | **541 s, then stopped at its time limit. View not full.** |
| D, high: world made | 25 s |
| D, high: loading the view | 17 s, view full |

## What failed or was left out

- **Item 3 was not done**, as asked.
- **The forest view of D was not fully loaded.** 557 blocks in view were still coarse. Off and on share that load, so the comparison holds.
- **A and B never finished loading** in the picture or timing runs. About 1 million blocks were still queued.
- `client lookdev` was too slow to use. The timings come from `client flythrough --offline` with a measurement-only addition ([evening/timing-only.patch](evening/timing-only.patch)).
- The second timed view is not "forest edge, near the ground". It shows sand and a lake from high up. Only the first view measures grass and forest.
- **New fault seen with the fix:** hard stepped brightness edges on sand at a 15° sun, in all three B runs and no A run. I did not look for the cause.
- D made a new world map, because its generator version differs. It replaced the shared map cache on this PC, so the next start of another build makes the map again (about 70 s).

## Conditions

- GPU clocks were not locked and the live wallpaper was not stopped.
- No video was playing: video decode was 0 % in every sample of the timing runs and the D runs.
- GPU jobs ran one at a time, each with its own `TIMING` file.
