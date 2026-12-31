# GPU ground generation trial, part 6 (#562)

## Short answer

- **A PC with no usable GPU would generate heights at about today's speed:** 6–7 % faster on 1
  thread, 6–7 % slower on 16 threads. The first CPU copy was 1.7–1.8 times slower. Safe caching
  fixed that, and every output stayed the same.
- **The ice differences show no step, hole or floating edge** in the sample. The "2.6 m" in part 5
  was a mistake in the comparison.
- **We found and fixed a real bug.** The GPU and the CPU copy both skipped the strata step (the
  stepped rock layers) on coarse tiles (level 5 and up).
- **Bed Materials in the fill pass are still not built** (part C). The session ran out of context.

"Twin" below means the CPU copy of the GPU height code. It uses whole numbers only, so it gives the
same result on every machine.

## A. Time of the twin against today's code

Measured on the 4090 PC (16 threads), medians in ms, about 40 s a row, both sides alternating. Both
sides include the strata step and the ice. Neither includes rivers or lakes. All tiles are level 0.

| tiles | threads | today | twin before | twin now | now / today |
|--:|--:|--:|--:|--:|--:|
| 64 | 1 | 110.6 | 185.2 | 102.7 | 0.93 |
| 64 | 16 | 12.3 | 22.3 | 13.0 | 1.06 |
| 256 | 1 | 444.2 | 750.4 | 419.5 | 0.94 |
| 256 | 16 | 45.4 | 84.8 | 48.4 | 1.07 |
| 591 | 1 | 1035.1 | 1749.0 | 976.2 | 0.94 |
| 591 | 16 | 103.8 | 193.5 | 110.0 | 1.06 |

What changed in the twin (no output changes):

- Keep each warp, detail noise and Glacier ice cell for the next point.
- Make a tile's 64 angles once.
- Find each point's place on the World map once.

Where the time goes now (591 tiles, 1 thread, one run): detail noise 31 %, warp 22 %, ridged layer
16 %, map lookup 10 %, strata 10 %, point positions 5 %, ridge boxes 4 %, ice 3 %.

Part 5's times for "today with strata and ice" were too high. That path started with an empty strata
cache for every point and looked up the warp twice.

**Still open before production:**

- The twin reads a packed copy of the World map (384 MiB at size 4096). That is a lot for the 8 GB
  low-end PC. Production code should read the map's own data, or keep only one copy.
- We did not time 4 threads or the low-end profile.
- The twin does not apply the Relief stretch to ice (it is 1 by default).

## B. Differences on ice

### The 2.6 m

The old table compared the twin's ground **with** the strata step against today's ground **without**
it. The new report (`--ice`) includes the step on both sides and uses the same Voxel size on both.

### The bug it led to

`Tables::stepped_at` (in `strata/whole.rs`) gave `size_fade` a layer thickness in 1/256 Voxel. It
expects 1/4096. So it said "no layers show at this level" 16 times too early. Tiles from level 5 up, where layers should still show,
got no strata step. The GPU and the twin share that table, so they agreed, and the 0-difference check
could not see it. A new test compares `stepped_at` with today's rule at every level.

It also caused part 4's one wrong "solid" answer (level 5, margin 0). After the fix, every margin has
0 wrong answers. At margin 1, the only other change is at level 5: 1 more air and 3 more solid answers.

### After the fix

Glacier tiles at levels 4 and 6, 4096 map, 524,288 points:

| difference from today (mm) | mean | p99 | worst |
|---|--:|--:|--:|
| ice top, both have ice | 0.88 | 6.92 | 57.5 |
| surface where ice covers it | 0.59 | 4.87 | 57.5 |
| ground, both have ice | 3.42 | 16.8 | 156 |
| strata step, level 6 (before the fix: 321 / 2134 / 3210) | 0.35 | 4.4 | 104 |

One Voxel is 50 mm.

### The points where only one side has ice

All 9 (of 524,288) sit on the line where the ice ends. That line is where the weight of the nearby
texels that hold ice passes one half. All 9 are within 0.0002 of one half. The twin's place on the
map differs from today's by 2 to 13 mm, so the line moves by a few mm.

In all 9, the ice is 26 to 75 m **under** the ground. A player cannot see it.

**One case can show.** On the 1024 test map, 19 of 262,144 points disagree. One of them sits on the
end of a 16 m ice wall (level 6). The twin ends the wall a few mm earlier. The wall is there today
too. Ice is solid from the ground up, so this leaves no hole and no floating ice.

**Fix:** none. Any whole-number copy rounds somewhere. The GPU and the twin still agree on every
point, so two machines never disagree.

## Exactness

`--exact` on the RTX 4090 (driver 621.47): exit 0, 0 differences in every stage.

| output | hash | change |
|---|---|---|
| heights | `4e31ade9d15efdd4` | none |
| words | `aa60e266024f9169` | none |
| Glacier words | `afdb6c1662dc67f2` | was `0b659efb21128552`: these level 4 and 6 tiles now get their strata step |

`--exact` also has a new row: the timed path of the twin against the GPU's heights (0 differences).

## Handoff: what is left (part C)

Branch `proto/ground-gpu-trial-562-6`. Not started:

1. Bed Materials in the brick fill pass. Follow the six steps in
   [part 5](loading-ground-gpu-trial-5.md), "Bed Materials in the brick fill pass".
2. Then let the fill pass take its heights from the height pass output instead of fixed inputs, and
   time the two together with `--frame`.

Where to look:

| what | where |
|---|---|
| fill shader (about 270 lines; 4 storage buffers used) | `crates/render/examples/ground_gpu_trial_fill.wgsl` |
| timing with the renderer | `crates/render/examples/ground_gpu_trial_2b/frame.rs` |
| `pair()` | `crates/planet-gen/src/strata/whole.rs`, line 121 |
| `Bed::layer`, `band_pick`, `layered_over` | `crates/planet-gen/src/strata.rs`, lines 280, 311, 873 |
| layered rock bands | `crates/planet-gen/src/planet/surface.rs`, line 716 |
| bed tables (`BED_WORDS` = 14) | `strata/whole.rs`; uploaded in `ground_gpu_trial_2b.rs` (`Strata`) |

Traps:

- The strata step is word 23 of the height pass output. Word 11 is the height **before** the step.
  Surface with ice is word 19.
- A 0-difference check does not find a mistake that the GPU and the twin share. Compare each new
  rule with today's code too.
- Files are CRLF on this PC. Multi-line `perl` edits must handle that.
- `--exact` uses a 1024 map. The other modes use the 4096 map.

## Commands

```
cargo build --release -p render --example ground_gpu_trial_2b
./target/release/examples/ground_gpu_trial_2b --exact     # GPU against twin
./target/release/examples/ground_gpu_trial_2b --twin      # part A
./target/release/examples/ground_gpu_trial_2b --ice       # part B (add --exact for the 1024 map)
./target/release/examples/ground_gpu_trial_2b --proofs    # part 4 again
```

AMD exactness check:

```
git fetch origin && git checkout proto/ground-gpu-trial-562-6 && git pull
CARGO_BUILD_JOBS=8 cargo build --release -p render --example ground_gpu_trial_2b
sg render -c './target/release/examples/ground_gpu_trial_2b --adapter 0 --exact'
```
