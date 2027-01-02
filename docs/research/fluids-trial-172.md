# Fluids at 5 cm: trial results (#172)

> **Decided 2027-01-02:** water in 10 cm cells written back as 5 cm Voxels, after a trial of a method with pressure. See M3 and M4 in [`spec.md`](../spec.md).
> The throwaway code (crates/sim/examples/fluids_172) is only on the branch `proto/fluids-172`.

2027-01-02. A throwaway CPU prototype on the real brick store and generated ground.

## Answer

**We should not keep the M4 numbers as written.** Two things fail.

1. **Cost.** 2 million active Voxels take 22 to 190 ms per step on 5 to 8 CPUs. The budget is 4 ms. That is 6 to 50 times too slow.
2. **Speed.** Water moves far too slowly. A 2 m breach lets out about 100 times less water than a real one would. More money in the budget does not fix this.

**Recommendation:**

- **Water:** use a **10 cm grid** and write it back to 5 cm Voxels. Re-size the budget to about **50,000 active cells in 4 ms**. We measured 41,000 for a moving surface and 170,000 for falling water. Raise the number if a tuned step earns it.
- **Large bodies:** do not rely on this method alone. **Trial a flow method with pressure or momentum** before we build M4. We have not tried one.
- **Sand:** keep **5 cm**. It behaves well and is cheap in the sizes we tried.
- **Spec design:** compare **8-colour bricks** against "parallel step plus serial merge". Colouring was much faster in heavy churn.

### What a player would see

| Choice | What the player sees |
|---|---|
| Keep the spec (5 cm, 2M, 4 ms) | We cannot build it this way. A 2M step takes 22 to 190 ms, so the water runs late or slows the game. |
| Re-size only (5 cm, about 40,000 to 360,000 active) | Small water is exact: 5 cm slits and walls work. Only 45 to 390 m² of water moves at once. A breached pond trickles for about an hour. |
| 10 cm water, re-sized (recommended) | 2 to 5 times less work for the same water, and about 2 to 3 times faster flow. Still water looks almost the same. About 160 to 650 m² of water can move at once. **5 cm walls leak.** A breach is still far too slow. |
| 20 cm water | Cheapest and fastest. 10 cm walls leak, 5 cm slits block, and some water and sand volume is lost. We do not suggest it. |

## Main table

5 cm, one step per 20 Hz tick. "Active" is a cell with water or sand that the step looks at.

| Measure | Heavy churn (falling water) | Breached pond (moving surface) | Still body, just woken |
|---|---|---|---|
| Active Voxels per ms, 1 core | 13,000 | 2,700 | 3,700 |
| Active Voxels per ms, 8 threads | 59,000 | 10,400 * | 17,400 * |
| Step at 2M active, 1 core | 154 ms | 750 ms | 534 ms |
| Step at 2M active, 8 threads | 34 ms | 192 ms * | 115 ms * |
| Active Voxels in 4 ms, 8 threads | 235,000 | 42,000 * | 70,000 * |
| Serial share of the step, 8 threads | 38% (merge 36%) | 9% (merge 4%) * | 1% * |

\* These ran 8 threads on only **5 logical CPUs**. The shared machine gave no more at that time. Expect somewhat better on 8.

The churn case with 8-colour bricks instead of the merge: 90,000 per ms, 22 ms at 2M, serial share 6%. In the breach it was a little slower than the merge (9,300 against 10,400 per ms). Colouring gives a different result from the merge, but the same result at every thread count.

Writing the changed cells back to the brick store is **extra** and not in the numbers above. It runs on one thread: about 95 ns per changed Voxel (351 ms for 3.9 million; 1.1 ms for 19,000). We should keep fluid state in the simulation and write the store in parallel, or less often.

## Size: how big is 2 million active Voxels?

| Shape | Size |
|---|---|
| Solid water, all active | 250 m³, a cube 6.3 m a side |
| A sheet one Voxel thick | 5,000 m², about 71 × 71 m |
| Moving surface as measured (about 930 active per m² of water) | about 2,100 m², about 45 × 45 m |

Water that has settled sleeps and costs nothing.

## The three scenes (5 cm)

World seed `0xB4A7_A9AC`, at fixed places near the Spawn.

- **Breach:** a pond we dug into a 0.15 slope, 10 × 16 m, 1.5 m deep (240 m³). Then a 2 m wide cut. A generated lake is in effect endless, so we made a finite one.
- **Sand:** a loose column 3 m across and 3 m tall on nearly flat ground.
- **River:** 30 m of a generated river, with a spring upstream and a drain downstream.

| | Breach | Sand pile | River section |
|---|---|---|---|
| Water or sand | 1.92M Voxels | 169,000 Voxels | 4.43M Voxels |
| Peak active | 166,000 at 120 s, still rising | 169,000 at the start | 4.4M in the first step (all woken), then 320,000 to 435,000 |
| Time to sleep | not in 120 s | 28 s | not in 120 s, with or without spring and drain |
| Step time, mean / worst | 19 / 80 ms | 1 to 4 / 10 to 19 ms | 81 / 606 ms |
| Changed bytes per second, as changes | 40 KB | 340 KB (while sliding) | 260 KB |
| Changed bytes per second, as whole bricks | 350 KB | 450 KB | 1,040 KB |
| Changed store bricks in the Save | 0.17 MB | 0.09 MB | 0.28 MB |

Scene step times are **rough**. Other work was running, the load varied a lot, and the river time is from before a speed fix. The counts do not depend on load.

"As changes" assumes 2 bytes per changed Voxel and 8 per brick. We did not build or compress a real format. The Save figure holds Voxels only, not fill levels.

The generated river is **flat** (no fall over 15 m). It has no flow of its own. The drain took 62 m³ in 120 s, but the spring put back only 1.8 m³. A spring that refills cells cannot feed a river. Rivers need a set flow, or should stay still.

We also woke the same river with **no** spring or drain. It had not slept after 120 s. About 200,000 Voxels stayed active, and no water was lost. So a wide body keeps costing long after it is woken. Slow levelling is the likely cause, but we did not check.

Waking a still body also costs one long step, because each Voxel is looked at once: 115 to 530 ms for 2 million. A quick skip for full water should cut this. We did not try it.

## How fast water moves

These are in game time, so machine load does not change them. "Real" values are textbook estimates. We did not measure them.

**Dam break:** a 1.5 m deep block in a flat channel. Real water covers 2 m in about 0.3 to 0.5 s.

| Setting | 2 m reached in | Farthest in 30 s | Cost |
|---|---|---|---|
| 5 cm, 1 step per tick | 8.4 s | 3.8 m | 1× |
| 5 cm, 2 sub-steps | 4.2 s | 5.3 m | about 2× |
| 5 cm, 4 sub-steps | 2.1 s | 7.6 m | about 4 to 5× |
| 5 cm, 8 sub-steps | 1.05 s | 10.7 m | about 8 to 12× |
| 5 cm, moves of up to 4 cells | 5.9 s | 4.2 m | about 1× |
| 5 cm, 4 sub-steps and 4 cells | 1.5 s | 7.8 m | about 5× |
| 10 cm, 1 step | 2.6 s | 7.0 m | less |
| 20 cm, 1 step | 0.85 s | 12.1 m | much less |

**Falling water,** 5 m. Real water takes 1.01 s.

| Setting | Time (grid aligned with down / tilted) |
|---|---|
| 5 cm, 1 step | 4.8 / 3.4 s |
| 5 cm, 2 sub-steps, or moves of 2 cells | 2.4 / 1.7 s |
| 5 cm, 4 sub-steps, or moves of 4 cells | 1.2 / 0.85 s |
| 10 cm, 1 step | 2.4 / 1.7 s |
| 20 cm, 1 step | 1.25 / 0.85 s |

Longer moves are a cheap fix for falls. They do little for a front.

**The real breach:**

| Setting | Water out of the pond in 60 s |
|---|---|
| 5 cm | 3.3 m³ |
| 5 cm, 4 sub-steps and 4 cells (6× the step time) | 7.7 m³ |
| 10 cm | 7.4 m³ |
| 20 cm | 16.6 m³ |
| Real water (weir formula, about 5 m³/s) | the whole pond, about 210 m³ |

The front moved 2.3 m in 4 s and 9 m in 30 s.

**Why:** a cell gives water only to a neighbour with room. Nothing pushes from above. So a deep pond flows out no faster than a thin layer. The same cause means water will not rise in a U-shaped pipe.

Levelling is slow too. A 3.2 m closed box took 130 to 220 s to come to rest at 5 cm, 30 to 50 s at 10 cm, and 8 to 12 s at 20 cm.

## Correctness

| Test | Result |
|---|---|
| Water conserved | Error **0** in every run (whole units, 1,000 per Voxel) |
| Same result at 1, 4 and 8 threads | **Yes**: breach, river and sand at 5 cm, with merge and with colour; breach at 10 cm |
| Water in a closed box settles level | Yes. Flat to the Voxel when aligned. 34 mm spread when tilted, which is the 5 cm steps |
| Sand stops at a slope | Yes, about 33° to 46° |
| Slits and walls | See below |

"Down" used 26 directions. Near the Spawn, the nearest grid direction is 10.5° from true down. Each scene used one fixed "down".

## Coarser grids

The grid is coarser, but water is still written as 5 cm Voxels.

| | 5 cm | 10 cm | 20 cm |
|---|---|---|---|
| Step, churn box (same water, 8 threads, 5 CPUs) | 60 ms | 11 ms | 1.9 ms |
| Step, breach, first 10 s (5 CPUs) | 3.6 ms | 1.5 to 1.7 ms | 1.0 ms |
| Active cells there | 38,000 | 15,000 | 8,000 |
| Write-back, churn box | 365 ms | 111 ms | 49 ms |
| Water held back as frozen Voxels (walls across cells) | 0 | 0 to 1.9% | 0 to 6.7% |
| Sand volume change | 0 | +1.3 to +2.6% | −19 to −2% |
| Narrowest slit that passes water every time | 5 cm | 5 cm | 15 cm (10 cm: 3 in 4; 5 cm: never) |
| Walls that leak | none | 5 cm always, 10 cm half the time | 5 and 10 cm always, 15 cm half, 20 cm 1 in 4 |
| Surface spread in a settled tilted box | 34 mm | 47 mm | 52 mm |
| Breach bytes per second, as changes | 36 KB | 79 KB | 230 KB |

Walls leak because a cell lets water through if at least half its Voxels are open. A rule for each cell face might stop this. We did not try it.

## Memory

| | Per cell held | Per brick of 512 cells |
|---|---|---|
| As built | 23 bytes | 11,880 bytes |
| Packed (estimate, not built) | about 3 bytes | 1,450 bytes |

Per **active** Voxel, it depends on how much still water is loaded around it. In heavy churn it was 60 bytes as built. In the breach it was 4,600 bytes as built (about 850 packed), because we held the whole pond: 22,000 bricks for 38,000 active Voxels. A real build should drop fill data for bricks that are all full or all dry.

## What we did not measure

- The 4090 PC, and the low-end profile.
- Breach and still-body timings on 8 real CPUs.
- A tuned step. Ours looks at up to 26 neighbours for each cell, one at a time. A quick skip for "all neighbours full", or SIMD, could make it much faster. We do not know how much.
- A GPU step.
- Any flow method with pressure or momentum, including the momentum spike in the spec.
- Lava, the endless ocean source, and loading the area within 500 m of players.
- A real network or Save format for fill levels.
- A "down" that changes across a large area.
- A parallel write-back.
- Timings on a quiet machine. Each timed run held the shared timing lock and ran 3 times, but other work still ran at times (load 4 to 15).

## How to run it

The code is in `crates/sim/examples/fluids_172/`. It is throwaway code.

```
cargo run --release -p sim --example fluids_172 -- check          # boxes, sand, slits, walls
cargo run --release -p sim --example fluids_172 -- scene breach   # or sand, river
cargo run --release -p sim --example fluids_172 -- speed dam      # or fall
cargo run --release -p sim --example fluids_172 -- bench rain     # or calm, breach
cargo run --release -p sim --example fluids_172 -- hash breach --threads 4
```

Options: `--n 1|2|4` (5, 10, 20 cm), `--sub N`, `--reach 1..4`, `--threads N`, `--colour`, `--steps N`.
