# GPU ground generation trial, part 7 (#562)

## Short answer

- **Bed Materials work in the GPU brick fill.** GPU and CPU copy agree on every Voxel. With
  today's heights, only 2.9 % of Voxels differ from today, mostly Plants.
- **Reading heights straight from the height pass does not lower bricks a second.**
- **At 4 ms of GPU time a frame we made 3.4–3.6 million bricks a second with bed Materials**, and
  3.4–3.8 million without, at the two best batch shapes. Bed Materials cost about 4 % or less there.
- **The CPU copy of the fill is not slower than today.** It takes about half the time of today's
  fill, but does less work.
- **One fault to fix before production:** under Glaciers, the fill takes the ice's top for the
  ground.
- **Not done:** the argument for a safe air/solid margin (question 4).

"Bed Materials" are the Materials of the coloured rock layers. "CPU copy" means the same
whole-number code on the CPU. It is the fallback for a PC with no usable GPU.

All numbers are **measured** on the RTX 4090 PC (16 threads, driver 621.47), except where marked
**estimated**.

## 1. Bed Materials in the fill pass

**The GPU and the CPU copy agree on every Voxel: 0 differences.** We tested 3,328 real bricks
(1,703,936 Voxels) on the 1024 test map. The height pass also writes the two new bed words per
point with 0 differences.

| fill entry point | fed by | bed Materials | differences | hash |
|---|---|---|--:|---|
| `main` | nodes from the CPU | no | 0 | `936e019a9dd80e7d` |
| `main_beds` | nodes from the CPU | yes | 0 | `ef80fc1c2717397b` |
| `tiles` | height pass | no | 0 | `f0980449b92fe673` |
| `tiles_beds` | height pass | yes | 0 | `44cb6e04f6d34154` |

To show the check can fail, we swapped two values in the shader on purpose. It then reported more
than 600,000 differences. We restored the shader.

### Against today's bricks

Share of Voxels with another Material than today. The test places are chosen so that rock layers
show often, so these shares are higher than for the whole planet.

| fill | all | at the ground | 0.8 m down | 4 m down | 16 m down | where today has a layer colour | all, away from Glaciers |
|---|--:|--:|--:|--:|--:|--:|--:|
| today's heights, no beds | 29.62 % | 17.14 % | 14.33 % | 35.57 % | 51.42 % | 48.99 % | 30.99 % |
| today's heights, **beds** | **2.88 %** | 10.93 % | 0.26 % | 0.34 % | 0.00 % | 0.26 % | 2.02 % |
| height pass, no beds | 38.89 % | 27.07 % | 22.05 % | 47.32 % | 59.12 % | 59.64 % | 33.80 % |
| height pass, **beds** | **11.17 %** | 20.91 % | 7.98 % | 8.10 % | 7.70 % | 9.12 % | 3.77 % |

What is left, and why:

- **With today's heights:** almost all of it is at the ground. Today places Plants there and the
  trial fill places air. A few Voxels differ at cave edges.
- **With the height pass, under Glaciers:** the fill shows deep rock where today has gravel, shale
  or soil. The height pass gives the **ice's top** as the surface, and the trial fill takes it for
  the ground. It can be about 140 m too high. 256 of the 3,328 bricks are under ice.
- **With the height pass, elsewhere:** the GPU heights do not have rivers and other features.

## 2. Heights and fill together

The fill now reads the height pass's output on the GPU. Nothing goes through the CPU. Budget:
4 ms of GPU time a frame.

Each run made the tiles' heights and filled the bricks under them in the same frames as the
renderer. There are three cases:

- **fixed nodes:** the fill gets its heights from the CPU. The height pass runs beside it.
- **heights:** the fill reads the height pass's output. No bed Materials.
- **heights + beds:** the same, with bed Materials.

Million bricks a second. "Frame / worker" is the thread that sends the work to the GPU.

| batch: region side in bricks (tiles, bricks) | fixed nodes, frame / worker | heights, frame / worker | heights + beds, frame / worker |
|---|--:|--:|--:|
| region 4 (1, 32) | 0.81 / 1.14 | 0.81 / 1.10 | 0.79 / 1.06 |
| region 8 (1, 128) | 2.22 / 2.79 | 2.29 / 2.84 | 2.25 / 2.71 |
| region 16 (4, 512) | 3.42 / 3.42 | 3.46 / 3.61 | 3.40 / 3.49 |
| bulk (64, 2048), read back | 2.27 / 2.20 | 2.27 / 2.25 | 2.20 / 2.19 |
| bulk (64, 2048), bricks stay on the GPU | 3.74 / 3.65 | 3.75 / 3.68 | 3.61 / 3.53 |

GPU time for one batch alone, in ms. This is less sensitive to noise.

| batch | fixed nodes | heights | heights + beds |
|---|--:|--:|--:|
| region 4 | 0.13 | 0.12 | 0.14 |
| region 8 | 0.14 | 0.13 | 0.15 |
| region 16 | 0.18 | 0.18 | 0.19 |
| bulk, read back | 0.57 | 0.66 | 0.65 |
| bulk, bricks stay | 0.41 | 0.41 | 0.42 |

For a bulk batch that is read back, one batch alone took 0.66 ms instead of 0.57 ms when the fill
read the heights. Bricks a second did not change.

With heights + beds, frame thread:

| batch | frame ms, mean / p99 | ask to usable ms, median | GPU ms a slice, mean |
|---|--:|--:|--:|
| region 4 | 10.4 / 15.7 | 20.7 | 3.06 |
| region 8 | 9.4 / 10.7 | 28.9 | 3.99 |
| region 16 | 7.4 / 7.8 | 30.6 | 3.96 |
| bulk, read back | 6.5 / 6.9 | 27.4 | 3.85 |
| bulk, bricks stay | 6.8 / 7.5 | 20.9 | 3.88 |

- Without generation, a frame takes about 3 ms.
- Small regions cost the frame thread the most (about 4 ms a frame to send the work).
- Bed Materials need more GPU memory for each batch in flight. In the same 512 MiB, the bulk batch
  got 29 slots instead of 46.
- Each case ran once, 2 rounds of 2 s for each batch shape. We checked every 5 s for other builds.
  One check saw one during the heights + beds run. A second run of that case was spoiled by a long
  build, so we dropped it.

## 3. Speed of the CPU copy

**The CPU copy is not slower than today.** Its fill takes about half the time of today's fill.

Thread time for one brick, in µs. Median of 7 runs, 3,328 bricks, the two sides alternating.

| threads | today: whole brick | today: terrain fill | CPU copy, no beds | CPU copy, beds |
|--:|--:|--:|--:|--:|
| 1 | 105.8 | 87.3 | 35.7 | 44.7 |
| 16 | 160.4 | 127.9 | 64.3 | 78.6 |

Read this with care:

- Today's fill also does rivers, Caves, Formations and Glacier work. The copy does not. So the copy
  has less to do, and it will grow when those are added.
- The copy's time is the fill alone. It gets heights, bed words and nodes ready-made. Part 6
  measured the copy's heights at about today's speed. We did not time making the bed words or
  nodes.
- Bed Materials add about a quarter to the copy's fill (9 µs a brick on 1 thread).

## 4. Safe margin for the air/solid checks

**Not done.** `--proofs` still gives 0 wrong answers at the margins from part 6. That is not a
proof. The argument about the worst rounding error for each level is still needed.

## 5. Region sizes

The tables in section 2 compare regions of 4, 8 and 16 bricks a side.

- **Region 4 is poor.** A tile is 8 bricks wide, so a region of 4 computes a whole tile and uses a
  quarter of it.
- **Region 8 fits one tile exactly.** The choice of 8 holds.
- **Region 16 made 1.2–1.5 times more bricks a second** than 8, with about the same GPU slice. It
  makes you wait a little longer for the first brick.

## A bug fixed: ridge corners at level 10 and up

The other worker found that the trial's ridge corners used the warp of level 0 at every level. The
"warp" shifts where the World map is read. From level 10 up, the finest warp step must be left out.
The report said heights were up to 1.7 m wrong (their measurement, not repeated here).

The shader and the CPU copy now pass the tile's level, as `planet_gen::heights` does on
`feat/gpu-ground-heights-562`. Levels 0 to 9 do not change. `--exact` has a new check at levels 10
and 12:

- 9 tiles, 36,864 points: GPU and CPU copy differ on 0 points in every stage.
- 1,784 of 3,754 corner vectors differ from the old level 0 warp, so the fix takes effect.

We did not compare these levels with today's code.

## Checks

| check | result |
|---|---|
| `--exact` | exit 0, 0 differences in every stage |
| heights hash | `4e31ade9d15efdd4` (unchanged) |
| words hash | `aa60e266024f9169` (unchanged) |
| Glacier words hash | `afdb6c1662dc67f2` (unchanged) |
| `--proofs` | exit 0, 0 wrong air/solid answers, 0 range blocks differ |
| `cargo test --release -p planet-gen --lib -- strata proof air_below solid_below` | 34 passed, 0 failed |
| `cargo fmt --check` | clean |
| `cargo clippy -p planet-gen -p render --all-targets -- -D warnings` | clean |

The planet-gen tests ran at commit `f0358ae8`. planet-gen has not changed since.

## Open issues

- The height pass must give the ground and the ice's surface as two words. The fill needs both.
- Plants, Caves, Formations and rivers are not in the GPU fill.
- Node water, Biome and flags still come from the CPU.
- Vines are left out of the trial fill.
- The margin for the air/solid checks has no written proof (section 4).
- AMD and software Vulkan exactness: not run.
- No low-end run of the fill.

## Handoff

- **Done:** questions 1, 2, 3 and 5; the level 10+ warp fix.
- **Remaining:** question 4, and the open issues above.
- **Traps:**
  - Files are CRLF on this PC.
  - `--exact` uses the 1024 map. The other modes use the 4096 map.
  - A check of GPU against CPU copy cannot find a mistake both share. Compare with today's code too.
  - Test places must include rock layers, or the bed check passes without testing anything.

## Commands

```
cargo build --release -p render --example ground_gpu_trial_2b
./target/release/examples/ground_gpu_trial_2b --exact      # GPU against CPU copy, and against today
./target/release/examples/ground_gpu_trial_2b --fill-cpu   # section 3
./target/release/examples/ground_gpu_trial_2b --frame --feed beds --regions 4,8,16 --rounds 2 --seconds 2   # also: nodes, tiles
./target/release/examples/ground_gpu_trial_2b --proofs
```

AMD exactness check (Linux):

```
git fetch origin && git checkout proto/ground-gpu-trial-562-7 && git pull
CARGO_BUILD_JOBS=8 cargo build --release -p render --example ground_gpu_trial_2b
sg render -c './target/release/examples/ground_gpu_trial_2b --adapter 0 --exact'
```
