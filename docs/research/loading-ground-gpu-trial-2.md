# Ground generation on the GPU: trial, part 2a (#562)

This is a throwaway trial. No code here goes into the game.

"Ground generation" means two jobs: working out the surface height of each column, and filling
the bricks (small cubes of Voxels) under that surface. "The floor" means the load time we would
get if those two jobs cost nothing. A move of Ground to the GPU cannot be faster than the floor,
as long as everything else stays as it is now.

## Result against the pass marks

| Pass mark | Result | Why |
| --- | --- | --- |
| 100 m around the player in 5 s | **Fail** | The floor is 38.6 s at spawn and 107 s at the coast (measured). |
| Whole view in 30 s | **Fail** | The whole view contains the 100 m, so its floor is at least 38.6 s. |
| At most 4 ms of GPU time a frame | Not shown yet | See "Frame time". |
| No wrong Voxel on a second card or driver | Partly shown | An AMD card passes (part 1). DX12 and WARP are not run yet. |

The rule for the decision changed on 2026-12-31: we move to the GPU if it is clearly faster than
today, even if it misses 5 s. So the next table is the important one.

## Load floor against today

All **measured** on the Windows PC (RTX 4090, 16 threads), 2026-12-31, on the trial branch with
`origin/main` f342d595 merged in. The PC was quiet: no other build or test ran during these runs.
Each run was a new process.

"Today" is the game's own load. "Floor" replays the terrain from a recording, so heights and brick
fill are almost free. Trees, Caves, Formations (rock shapes), proofs (checks that let the game skip
empty or solid space), packing and uploads run as they do today.

Times count from the start of the load. Spawn has two runs of "today"; the coast has one run of each.

### Spawn

| Load | Today | Floor | Times faster | Today CPU s | Floor CPU s |
| --- | --- | --- | --- | --- | --- |
| First ring (20 m) | 4.93 s | 1.33 s | 3.7 | 72 | 14 |
| You can move | 8.48 s | 4.65 s | 1.8 | 100 | 39 |
| 100 m complete | 56.8 s | 38.6 s | 1.47 | 758 | 381 |
| Whole view | more than 70 min | at least 38.6 s | not shown | about 30,000 | not measured |

- "Today" is the mean of two runs (100 m: 55.4 s and 58.2 s).
- CPU s ("CPU seconds") is the time all threads worked, added up.
- The whole view figure is from a separate run on a partly busy PC. We stopped it after more than
  70 minutes, before the view was complete. In that run, 800 m was complete at 689 s.

### Coast

A harder place: much more water, slopes and rock shapes. The game makes 43.5 million bricks here,
against 6.3 million at spawn.

| Load | Today | Floor | Times faster | Today CPU s | Floor CPU s |
| --- | --- | --- | --- | --- | --- |
| First ring (20 m) | 6.53 s | 3.00 s | 2.2 | 95 | 43 |
| You can move | 11.93 s | 7.70 s | 1.55 | 125 | 69 |
| 100 m complete | 122.1 s | 107.0 s | 1.14 | 1,549 | 971 |

## Can a Ground-only move reach 5 s and 30 s?

**No.** At spawn the floor for 100 m is 38.6 s: 7.7 times the 5 s mark, and already over the 30 s
mark for the whole view. At the coast it is 107 s.

The gain is also small where the load is slow today: 1.47 times at spawn and only 1.14 times at
the coast, for 100 m.

**What is left is mostly one thread.** One thread, the "scene thread", packs every brick into the
form the GPU reads. In the floor run it spent 30.0 s packing and 3.7 s uploading (wall time,
counted from the start of the load). That is most of the 38.6 s. The other 15 threads mostly wait
for it. At the coast it spent 88.8 s packing and 10.4 s uploading, of 107 s.

So this stage must shrink:

- For 100 m in 5 s, packing must be at least 10 times faster, and other stages must shrink too:
  you cannot move until 4.65 s even in the floor run.
- This can be done by packing on many threads, or by not packing Ground bricks on the CPU at all.

**One thing the floor does not cover.** The floor still packs Ground bricks on the CPU. If the GPU
made those bricks and wrote them straight into the scene, the CPU might not pack them at all. That
could put the real result below this floor. We have **not measured** it, and the trial code does
not do it. So read the floor as: "Ground on the GPU, with the results sent back to the CPU".

**CPU work the GPU cannot take in a Ground-only move:** packing and uploads, trees and Plants,
proofs, Formations and Caves.

## How the floor was measured

- A record pass runs the real load and stores every terrain result.
- A second pass in the same process replays them. 99.8 % of the calls found a stored result. The
  rest were worked out as usual.
- Looking up a stored result costs a little time, and the recording uses a lot of memory
  (the process held 17 GB). So the floor may be a little too high.
- A third mode also skips Formations and carving. It gave about the same answer (100 m in 37.7 s).
- The load runs the real loader, scene thread and an off-screen GPU renderer (1440p picture from a
  720p render). It has no window.

Commands, from `bins/client`:

```sh
cargo test --release -p client --bin client --no-run
# today
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> --ignored --exact \
  bench::realtime::tests::trial_load_floor --nocapture
# floor (the "ground" pass), add TRIAL_PLACE=coast for the coast
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> --ignored --exact \
  bench::realtime::tests::trial_load_floor --nocapture
```

## A second graphics card (from part 1)

The part 1 check (commit 12b230aa) passed on the AMD GPU of a Linux box (RADV RENOIR, Mesa 25.0.7,
Vulkan): 0 height differences in 2,420,736 points and 0 Voxel differences in 4,224 bricks. The
fill hash, `c80b1b111ec986c0`, is the same as on the 4090. **Measured** by the agent running this
trial's plan; the numbers are in a comment on #562.
