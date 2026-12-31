# GPU ground generation trial, part 5: go or no-go (#562)

## Short answer

**Go, in steps. Do not expect it alone to fix load times.**

- **Why go:** tile heights are about 30 times faster on the GPU (4.9 ms against 160.7 ms for 591
  tiles on 16 threads, measured). Generation also runs beside drawing without stalls: with a 4 ms
  budget a frame, the worst frame we saw was under 19 ms, and usually under 12 ms (measured, 4090).
- **What moves first:** tile heights (with strata and ice), the least and greatest heights for the
  air and solid proofs, then the Material part of the brick fill.
- **What stays on the CPU:** choosing and growing trees and Plants, rivers, Formation search, Cave
  networks, and packing and upload (#577). Plant shapes can move later.
- **The limit:** at Spawn 100 m, even free ground leaves a 38.6 s load of today's 56.8 s until #577
  lands (measured before this trial).

**Main risks**

1. **The world changes.** The GPU height is a whole-number copy of today's maths. On land it differs
   from today's by up to about 30 mm (measured). On ice it is mostly under 7 mm (p99), but the worst
   point differs by 2.6 m, and 9 of 375,537 points disagree on whether there is ice. Using it needs
   a new `GENERATOR_VERSION`, new goldens, and the same whole-number code as the CPU fallback.
2. **The CPU fallback may be slower than today.** The whole-number twin for Plant shapes is 2.6
   times slower than today's code (measured). The height twin has not been timed.
3. **Frame time goes up while generation runs.** One queue draws and generates, so the times add.
4. **Not measured:** the low-end profile, other GPUs, and the cost of putting results into the
   renderer's scene.
5. **Not proven:** the margin for the least and greatest heights (see below).

## Frame time while the game draws (measured)

RTX 4090, Vulkan, hardware rays, 1280×720 drawn and upscaled to 2560×1440, test Planet, Spawn
camera. GPU clocks not locked. Runs with and without generation alternate (3 rounds of 3 s a side).
"Worker" means a worker thread records and submits the GPU work. Code: commit `89165571`.

**Budget: 4 ms of GPU time a frame.** Frame and slice times are mean / p99 / worst, in ms.
"Delay" is from asking to usable under full load (median / p99, ms).

| batch (tiles, bricks) | side | frame | GPU slice | record+submit (mean / worst) | tiles/s | bricks/s | MiB read back a frame | delay |
|---|---|---|---|---|--:|--:|--:|---|
| region 4 (1, 32) | off | 2.99 / 3.70 / 8.33 | | | | | | |
| | frame thread | 10.22 / 15.95 / 18.71 | 3.02 / 4.28 / 5.77 | 3.75 / 9.20 | 24,904 | 796,920 | 20.0 | 20.2 / 32.3 |
| | worker | 6.90 / 11.23 / 11.80 | 2.88 / 3.85 / 4.27 | 3.90 / 9.00 | 36,003 | 1,152,082 | 19.6 | 17.6 / 23.8 |
| region 8 (1, 128) | off | 2.92 / 3.45 / 4.21 | | | | | | |
| | frame thread | 9.59 / 11.24 / 12.03 | 3.99 / 5.20 / 5.60 | 2.72 / 4.57 | 17,102 | 2,189,015 | 43.6 | 29.7 / 40.4 |
| | worker | 7.90 / 11.12 / 13.49 | 3.99 / 5.10 / 5.45 | 2.98 / 6.17 | 20,587 | 2,635,142 | 43.3 | 24.7 / 35.5 |
| region 16 (4, 512) | off | 2.91 / 3.37 / 3.68 | | | | | | |
| | frame thread | 7.66 / 8.91 / 11.48 | 3.96 / 4.80 / 6.40 | 1.24 / 4.04 | 25,602 | 3,277,013 | 52.2 | 38.6 / 42.8 |
| | worker | 7.27 / 8.55 / 9.21 | 3.96 / 4.87 / 5.48 | 1.11 / 3.32 | 26,892 | 3,442,164 | 52.0 | 36.8 / 39.3 |
| region 32 (16, 2048) | off | 2.93 / 3.58 / 4.15 | | | | | | |
| | frame thread | 6.43 / 7.21 / 8.09 | 3.75 / 4.21 / 4.52 | 0.43 / 4.62 | 22,413 | 2,868,912 | 38.3 | 42.3 / 48.0 |
| | worker | 6.42 / 7.24 / 11.48 | 3.71 / 4.19 / 4.43 | 0.46 / 1.03 | 22,472 | 2,876,360 | 38.4 | 41.9 / 48.0 |
| bulk (64, 2048) | off | 2.89 / 3.33 / 3.60 | | | | | | |
| | frame thread | 6.46 / 7.26 / 7.51 | 3.80 / 4.48 / 4.69 | 0.43 / 3.50 | 69,385 | 2,220,328 | 35.2 | 45.2 / 47.3 |
| | worker | 6.62 / 7.75 / 8.68 | 3.81 / 4.44 / 4.69 | 0.54 / 3.95 | 67,141 | 2,148,519 | 34.9 | 45.7 / 55.9 |
| bulk, bricks stay on GPU | off | 2.95 / 3.68 / 5.00 | | | | | | |
| | frame thread | 6.74 / 7.63 / 8.92 | 3.79 / 4.33 / 4.69 | 0.66 / 2.89 | 113,817 | 3,642,144 | 12.4 | 40.6 / 46.1 |
| | worker | 6.96 / 8.04 / 10.41 | 3.78 / 4.37 / 4.60 | 0.86 / 3.26 | 110,250 | 3,528,015 | 12.4 | 41.9 / 46.6 |

A single ask with nothing else waiting is usable in about 4 ms (p99 4.5 to 6.8 ms).

**Smaller budgets** (2 rounds of 2 s, worker side):

| budget | batch | frame | tiles/s | delay |
|--:|---|---|--:|---|
| 1 ms | region 8 | 4.36 / 5.12 / 5.70 | 8,372 | 60.2 / 98.8 |
| 1 ms | bulk | 3.38 / 4.80 / 5.34 | 19,819 (frame thread) | 147.4 / 151.6 (frame thread) |
| 2 ms | region 8 | 5.36 / 6.12 / 6.40 | 14,948 | 33.2 / 39.4 |
| 2 ms | bulk | 4.40 / 5.81 / 9.10 | 44,954 (frame thread) | 65.2 / 71.8 (frame thread) |

What this tells us:

- A frame takes longer by about the slice, plus the recording time if the frame thread does it.
- Record on a worker thread, and merge regions into bulk dispatches. Small batches cost much CPU.
- Slices overshoot the budget a little (p99 up to 5.2 ms, worst 6.4 ms). Aim below the budget.
- Reading bricks back is a large cost. Keeping them on the GPU raised throughput about 1.6 times.
  Materials take 4 bytes each here; 1 byte would cut brick readback about 4 times (estimate).

**Gaps in this test:** the brick fill uses fixed, real level 0 bricks built once on the CPU. It does
not take heights from the height pass, and does no strata. Results are not put into the scene. The
CPU time to read results back was not measured on its own.

## Time table: CPU today against GPU

Same PC (RTX 4090, 16 threads). "M" is measured, "E" is estimated.

| stage | today, CPU | GPU | verdict |
|---|---|---|---|
| Tile heights with strata and ice, 64 / 256 / 591 tiles, 16 threads | 19.2 / 70.9 / 160.7 ms (M, median of 5) | ask to usable 0.8 / 2.4 / 4.9 ms; GPU pass 0.25 / 0.94 / 2.12 ms (M) | **Move.** Large gain. |
| The same without strata and ice | 11.9 / 41.5 / 91.6 ms (M) | | |
| Tile heights, 1 thread, 591 tiles, without strata and ice | 939 ms (M) | | |
| Air and solid proofs, levels 0 to 5, one thread | 12.9 / 13.2 / 7.7 / 10.9 / 16.2 / 30.7 µs a brick (M, one run) | range pass about 0.25 ms for 591 tiles (M, part 4); the test of a brick against the range is not timed | **Move**, once the margin is proven. |
| Brick fill (the movable "voxels" part), levels 0 to 4 | 8 to 128 µs a brick, one thread (M, median of 3) | 2.2 to 3.6 million bricks/s within 4 ms a frame (M), without strata | **Move.** Large gain. |
| Exposed faces | 0 to 75 µs a brick, levels 0 to 4 (M) | not built | Candidate to move. |
| Plant shapes, 987 bricks | 89.3 µs a brick, one thread (M) | 1.55 µs a brick (M) | **Later.** The GPU shapes are not today's shapes. |
| Readback | none | inside the slice; 12 to 52 MiB a frame at full load (M) | Keep data on the GPU where we can. |

The proof times come from a new timer in `proofs.rs`. The height column with strata and ice is new
in `ground_gpu_trial_2b.rs`; it looks up the roughness a second time, so it may be slightly high.

### CPU work left for a brick

One thread, µs, median of 3 runs of `trial_tree_split` (planet-gen). "Left, fill moved" is the total
minus the "voxels" part. "Left, faces too" also takes off exposed faces.

| place, level | total today | left, fill moved | left, faces too |
|---|--:|--:|--:|
| Spawn, 0 / 2 / 4 | 26 / 78 / 126 | 14 / 39 / 54 | 14 / 18 / 15 |
| Temperate forest, 0 / 2 / 4 | 27 / 91 / 194 | 13 / 46 / 88 | 13 / 15 / 14 |
| Jungle, 0 / 2 / 4 | 63 / 91 / 111 | 55 / 66 / 59 | 55 / 56 / 38 |
| Meadow, 0 / 2 / 4 | 40 / 139 / 226 | 24 / 64 / 99 | 24 / 33 / 52 |

So 43 to 87 % of the CPU work stays if only the fill moves, and 7 to 87 % if exposed faces move too
(E, derived from M). The real share left is higher: the "voxels" part also holds rivers, Formations,
Caves and Glacier work that the GPU pass does not do. Rivers are about 10 % of brick making (part 3).
At levels 7 and 8, choosing trees dominates (270 to 1,360 µs a brick, M) and stays on the CPU.

### Load times (estimates)

Known (measured before this trial): the Spawn 100 m load is 56.8 s. The scene thread packs for
30.0 s of it. With free ground the load is still 38.6 s until #577. So ground can save at most
18.2 s today.

| view | today | with GPU ground (E) |
|---|--:|--:|
| 100 m, with today's packing | 56.8 s (M) | 46 to 50 s |
| 100 m, packing no longer in the way | about 27 s (E) | 15 to 20 s |
| Whole view, first 610 s of work, with packing | 610 s (M) | 495 to 540 s |
| Whole view, packing no longer in the way | 610 s (M) | 320 to 460 s |

How we estimated: at 100 m, we assume 35 to 60 % of the 18.2 s of ground work goes away (from part
3's thread times). Without packing, today is 56.8 - 30.0 s and free ground is 38.6 - 30.0 s. This
assumes all 30 s of packing sits on the slowest path, so it may be too kind. The whole view uses part 3's thread times (fill, proofs and
part of heights are 25 to 48 % of 8,100 thread-s). The whole-view row with packing borrows the 100 m
share, so it is the weakest estimate.

## Bed Materials in the brick fill pass: not built

It did not fit in this worker's context. It looks possible. What is needed:

1. **Pass the Province bed site to the fill pass.** The height pass `stages` output already holds it.
   The fill pass needs it per column (site and strata step), from that buffer or a new one. The
   height pass already uses all 8 storage buffers a stage may have by default, so do not add one
   there.
2. **Give the fill pass the bed tables.** Each bed is 14 words (`BED_WORDS`). Words 11 to 13 hold
   the colour band key and flag.
3. **Port the rules, in whole numbers:** `pair()` (layer index and place in the layer, in
   `strata/whole.rs`), `Bed::layer` and `band_pick` (`strata.rs`), and the layered bands in
   `planet/surface.rs`.
4. **Write the CPU twin** and count differing Voxels in `--exact` (exit 1 on any difference).
5. **Change one constant on purpose** to show the count can fail, then restore it.
6. Time the pass again with `--frame`.

Today the fill pass handles only `NO_SITE` points: Patch blend, water, sea ice and Biome Material by
depth.

## A proven margin for the least and greatest heights

The range pass keeps the least and greatest height of the sample points in a block. The ground
between points can be higher or lower, so a proof needs an allowance. We can build it from constants:

- If the game takes the GPU's whole-number heights and draws straight lines between sample points,
  the ground between them stays inside their least and greatest. Rounding adds 1 unit.
- Anything added per Voxel needs its own largest value per level: detail noise (from its amplitude
  and slope), the strata step (its largest step), Formations (largest rise) and rivers or Caves
  (largest cut; they can only break a solid proof).
- The margin is the sum of those, per level, separately for air and solid. A test should then try
  to break it, as the brick proof tests do today.

In this run, margin 0 gave 1 wrong solid answer (level 5), and margins 1 and 4 gave none. A sample
with no wrong answers is not a proof.

## Checks

| check | result |
|---|---|
| `cargo fmt --check` | pass |
| `cargo clippy -p planet-gen -p render --all-targets -- -D warnings` | pass |
| `cargo test --release -p planet-gen --lib -- strata proof air_below solid_below` | 33 passed |
| `ground_gpu_trial_2b --exact` | exit 0; heights `4e31ade9d15efdd4`, words `aa60e266024f9169`, Glacier words `0b659efb21128552` |
| `ground_gpu_trial_3` | 0 of 505,344 Voxels differ from the twin |

No new GPU stage was added, so there is no new difference check.

## How to repeat

```bash
# this PC (Windows)
cargo run --release -p render --example ground_gpu_trial_2b -- --frame
cargo run --release -p render --example ground_gpu_trial_2b -- --frame --budget 2 --regions 8 --rounds 2 --seconds 2
cargo run --release -p render --example ground_gpu_trial_2b            # tile times
cargo run --release -p render --example ground_gpu_trial_2b -- --proofs
cargo run --release -p render --example ground_gpu_trial_3             # Plant shapes
cargo run --release -p planet-gen --example trial_tree_split           # CPU split a brick

# AMD exactness (not run yet)
git fetch origin && git checkout proto/ground-gpu-trial-562-5 && git pull
CARGO_BUILD_JOBS=8 cargo build --release -p render --example ground_gpu_trial_2b
sg render -c './target/release/examples/ground_gpu_trial_2b --adapter 0 --exact'
```

`--frame` uses the renderer's default adapter, not `--adapter`.

## Handoff note

**Done:** frame-time test (`89165571`), time table, this note.

**Remaining:** Bed Materials in the fill pass (above); AMD and software Vulkan exactness; a low-end
frame-time run; a brick fill that reads the height pass's output; the margin proof; timing the CPU
height twin.

**Gotchas:** batches in one slice must share compute passes, or small batches run one after another.
The end timestamp must come after the readback copies. Finish all queued asks before the next run,
or delays carry over. The game's default ray backend is Hardware, but `Offscreen::with_resolution`
picks Compute.
