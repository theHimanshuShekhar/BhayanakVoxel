# Ground on the GPU, trial part 4 (#562)

2026-12-31. Branch `proto/ground-gpu-trial-562-4`. This part is **not finished**: steps 1 and 2 are
done, steps 3 to 5 are not (see the handoff note at the end).

## Short answer

- **Strata height step (step 1): works.** It runs on the GPU in whole numbers. On the RTX 4090 it
  has 0 differences from the CPU twin (measured). It adds about 0.1 ms of GPU time for 591 tiles.
- **Least and greatest height per tile block (step 2): the pass works, but it is not a proof.** It
  answers more bricks than today's proofs. With no margin it gave **1 wrong answer** (measured). With
  a margin of 1 or 4 points it gave 0 wrong answers in this sample. A sample cannot promise 0.
- **Is the height pass ready for production code? Not yet.** It has not run on AMD or software Vulkan
  with the strata step, and nobody has measured what it does to a running frame.

## Step 1: the strata height step

The CPU makes two tables: the beds of each Province once (2,240 bytes), and the Province cells near
each batch of tiles. The GPU and the CPU twin read the same tables and use the same whole-number
formula. The code is in `crates/planet-gen/src/strata/whole.rs` (with tests beside it) and
`ground_gpu_trial_2b.wgsl`.

Measured on the RTX 4090 (driver 621.47), 16-thread PC:

| check | result |
|---|---|
| points where the GPU and the CPU twin differ, every stage | 0 |
| cell table at 1, 4 and all threads | the same |
| step against today's `f64` step, 591 tiles | mean 0.11 mm, p99 1.98 mm, worst 3.28 mm |
| step against today's `f64` step, 4,000 random points | worst 0.13 Voxels |
| the difference counter, with one constant changed on purpose | 67 to 238 points differ, exit code 1 |

One thing changed during testing. Layer thickness kept in 1/256 Voxel moved the layers by up to
2 Voxels against today. It is now kept in 1/4096 Voxel.

## Step 2: least and greatest height per tile block

A third pass (`range`) reduces each block of points to its least and greatest height. The block size
is a parameter (8 points here). The GPU blocks matched a CPU reduction in every case (0 differences).

For the measurement, the game's air and solid proofs ran twice: as today, and with the ground's
height bounds taken from the GPU blocks. Rivers, lakes, Plants, crystals, Formations and Caves were
asked as today. Where a river or lake can reach a brick, the GPU range gives no answer.

Sample: 11 places, levels 0 to 5, about 24,000 bricks a level. Each answer was checked against the
Voxels. At levels 0 to 3, every level 0 brick under the asked brick was built. At levels 4 and 5,
only 64 of them were built, so the check is weaker there. All numbers below are measured, at a margin
of 1 point.

| level | truly air / solid | today answers air / solid | range answers air / solid | wrong (today / range) |
|--:|--:|--:|--:|--:|
| 0 | 4,196 / 18,154 | 599 / 11,975 | 799 / 12,520 | 0 / 0 |
| 1 | 4,338 / 17,714 | 815 / 10,338 | 1,018 / 12,055 | 0 / 0 |
| 2 | 4,427 / 17,184 | 1,120 / 9,243 | 1,243 / 11,495 | 0 / 0 |
| 3 | 4,638 / 16,746 | 1,517 / 8,841 | 1,637 / 11,158 | 0 / 0 |
| 4 | 4,817 / 16,587 | 1,677 / 8,859 | 1,641 / 11,000 | 0 / 0 |
| 5 | 4,955 / 16,591 | 1,826 / 9,182 | 1,667 / 11,045 | 0 / 0 |

"Unanswered" is the truly air or solid count less the answered count. For example, at level 0 the
range leaves 3,397 air and 5,634 solid bricks unanswered; today leaves 3,597 and 6,179.

- **Margin 0:** 1 wrong solid answer, at level 5. All other rows had 0 wrong.
- **Margin 4:** 0 wrong, but the range then answers fewer bricks than at margin 1.
- **Water** (under the sea and over the ground, answered solid), margin 1: today 4,245 / 3,859 /
  3,368 / 3,059 / 2,888 / 2,844 for levels 0 to 5; range 4,338 / 4,321 / 4,008 / 3,692 / 3,577 /
  3,562.
- At levels 4 and 5 the range answers a little less air than today. The likely reason is the river
  rule above (not checked).

**Why it is not a proof.** The range holds the heights at the sample points. The ground between two
points can be higher or lower. Today's proofs use a bound that cannot be wrong. To use the GPU range
in the game, we need a proven allowance for the ground between points (for example from the slope
bounds of the detail noise). The range pass is cheap: about 0.25 ms for 591 tiles (measured).

## Times

Same commit, same PC, RTX 4090 and 16 CPU threads. Measured, medians of 5 runs, in ms.

| tiles | CPU boxes | CPU strata cells | GPU corner pass | GPU height pass | GPU ask to usable | today, 1 thread | today, 16 threads |
|--:|--:|--:|--:|--:|--:|--:|--:|
| 64 | 0.03 | 0.04 | 0.05 | 0.25 | 0.8 | 101 | 10.6 |
| 256 | 0.07 | 0.09 | 0.06 | 0.93 | 3.0 | 399 | 41.8 |
| 591 | 0.10 | 0.20 | 0.11 | 2.11 | 6.8 | 926 | 90.7 |

The "today" columns leave out the strata step and Glacier ice. So today's real cost is higher than
shown, and the GPU does more work than the number it is compared with. Part 2c measured 5.1 ms ask to
usable for 591 tiles without strata; this run was 6.8 ms.

## Exact hashes

`--exact` mode (World map 1024), RTX 4090:

- Heights: `4e31ade9d15efdd4`
- Words: `aa60e266024f9169`
- Glacier tiles, words: `0b659efb21128552`

Full mode (World map 4096): heights `5d145a462d5d2109`, words `dcc9437959601035`, Glacier tiles
`6a32d3b644989cd3`. The stage tables showed 0 differences.

To repeat on the AMD dev box (**not run yet**):

```sh
git fetch origin && git checkout proto/ground-gpu-trial-562-4 && git pull
CARGO_BUILD_JOBS=8 cargo build --release -p render --example ground_gpu_trial_2b
sg render -c './target/release/examples/ground_gpu_trial_2b --adapter 0 --exact'
```

The `--exact` hashes must match the ones above, and the exit code must be 0. The proofs measurement
is `--proofs` in place of `--exact`.

## Handoff note

**Done:** step 1 (commit `b6ebaf65`), step 2 (commit `6f6c3ec6`), this note. `cargo fmt --check` and
clippy with `-D warnings` pass for `planet-gen` and the example. The 36 proof tests pass. The worker
stopped here to stay inside its context limit.

**Remaining:**

1. **Step 3, Bed Materials in the brick fill pass** (`ground_gpu_trial_fill.wgsl`). Not assessed.
   The fill pass handles only points with no Province bed (`NO_SITE`). Step 1 shows the parts it
   needs: `pair()` gives the layer index and place in the layer; words 11 to 13 of each bed hold the
   colour band key and flag. The height pass would need to pass the site on to the fill pass (the
   `stages` output already holds it). Today's rules are `Bed::layer` and `band_pick` in `strata.rs`,
   and the layered bands in `planet/surface.rs`. Add the twin and 0-difference check.
2. **Step 4, frame time while drawing.** Not started. The passes run in an example with their own
   device. They must run on the renderer's device at 1440p, in slices of at most 4 ms of GPU time a
   frame, with `map_async` readback. Report extra frame time (mean, p99, worst), tiles and bricks a
   second.
3. **Step 5, the full table.** Brick fill times, the share of CPU work left per brick (rivers,
   Formations, Caves, trees, edges), and an estimate of load times for 100 m and the whole view.
4. **AMD and software Vulkan exactness** for steps 1 and 2.

**Gotchas:**

- The height pass now uses all 8 storage buffers a shader stage may have by default. The range pass
  writes after the heights in the same output buffer for that reason.
- `Planet::trial_below` in `planet.rs` is trial code. The game's own proofs behave as before.
- Python is not installed on the 4090 PC.
