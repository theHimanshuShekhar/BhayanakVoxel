# Benchmarking

`client bench` is the project's performance loop (#13): it flies a fixed camera path over the test Planet, times every GPU pass, runs the streaming and convergence checks, and writes `report.json` and screenshots. It answers "is this PR within the budgets?" with numbers measured on the dev's RTX 4090 at 1440p. CI runs it as a smoke test on lavapipe (software Vulkan): the report's shape is checked and its timings mean nothing.

Where to look:

- The numbers that gate: `bins/client/bench-budgets.toml`. The code that holds them: `bins/client/src/bench/budget.rs` and `realtime.rs`.
- The options: `client bench --help`.
- What a report field means: [`docs/perf/bench-report-reference.md`](../perf/bench-report-reference.md).
- Past runs, per-PR results and superseded decisions: [`docs/perf/bench-history.md`](../perf/bench-history.md).

## What blocks a merge until the showcase

**Visuals first, with guardrails** (owner, 2026-12-10). The look comes before perf until the visual showcase. The demo order is "Water and plants first".

- **The hard floors block a merge**, and nothing else from the bench does:
  - holes (`holes` in `gates.over`, or a hole in a stepped run);
  - stalls or out-of-memory (a run that hangs, stops on an error or runs out of memory);
  - determinism (ADR 0003: the determinism matrix, the goldens and the hashes);
  - a graceful low end (`--profile low-end` streams, holds its memory and loads, and never fails, stalls or runs out of memory);
  - memory: the scene peak (`scene_used_peak_mib`) under 4 GiB on the 4090 and 512 MiB on the low-end profile (raised from 704 MiB on 2026-12-16: build the scope first, optimise after) on the real-time run (`memory` in `gates.over`);
  - the look: Primary's settled FLIP at most 0.05 against the Reference's truth in every view (`primary-flip:VIEW` in `convergence.gi.gates.over`; owner, 2026-12-11).
- **Perf is recorded, not gating:** frame time, frame-thread CPU, pass times, soft misses, settle time, the time to control, the clouds' limits and the generation cost. So are the spec's Milestone rule "a benchmark within budget" and M1a's acceptance budgets (owner, 2026-12-11). The run is still exit status 2 when one of these is over, so read `gates.over` for which. The numbers go in the PR comment and in `docs/perf/bench-history.md`.
- **The 4090's real-time run** happens once per group of 3 to 4 merged tickets, plus a labelled PR's own run for its memory and hard floors. The run at the end of a wave is dropped (owner, 2026-12-11).
- **After the showcase:** one optimisation pass. Whether perf gates again is decided then (owner, 2026-12-11). It replaces the pass per group of 2026-11-28.

The budgets below stay as they are: they are what the numbers are recorded against, and what the optimisation pass works to.

## Which PRs are benchmarked

The 4090 is slow (the real-time run takes tens of minutes). The cadence (owner, 2026-11-28; what blocks a merge is the section above):

| PR | What it gets |
| --- | --- |
| Shaders, passes, the tracer, the scene's GPU layout, GPU uploads | `needs-benchmark`: its own 4090 run of `client bench` before merge, for its hard floors; its timings are recorded. |
| The loader, prefetch, eviction, the scene thread's streaming | `needs-stream-bench`: its own 4090 run of `client bench --streaming --real-time` before merge, for its memory and hard floors. |
| Both kinds of change | Both labels. One real-time run answers both. |
| A terrain or generator PR | Merges on green CI, plus the dev box's generation cost in µs per brick against the budget of #247: `cargo run --release -p planet-gen --example gen_cost -- --json out.json` (one thread, the spawn ring's level-0 bricks at the tall relief; median and spread, plus a range, a coast and a river set that are read and not gated). The PR posts its median against the baseline in `docs/terrain.md` ("Cost budget and the measure"). Until the showcase the cost is recorded, not gating (owner, 2026-12-10). |
| Any other PR, including CPU-only work that is performance-sensitive (brick packing, the sim hot path) | Merges on green CI. The bench measures GPU passes and cannot see CPU-only work: CI targets and tests guard its throughput. |

**A group run, in place of a run for each PR.** Once per group of 3 to 4 merged tickets, the orchestrator runs `client bench --streaming --real-time` on the 4090 against `main`. It is not run for each PR.

- If a group run breaks a hard floor, the orchestrator bisects it with the merged commits' CI artifacts (`bench-pr.sh` with `SHA=<commit>`, a script on the orchestrator's machine and not in the repo) and fixes forward before the next group starts.
- ~~One optimisation pass per group, at the group boundary.~~ Superseded (owner, 2026-12-10): after the showcase, one optimisation pass; whether perf gates again is decided then.

**The PR body** says which label applies and why, which passes or gates it expects to change, and **what the 4090 must report** for it: the report fields and the limits they are held to (for example "`passes[shadows]` mean at most 0.4 ms; `streaming_real_time.gates.over` empty; `convergence.shadows.first_frame.flip.flip_mean`"). A ticket's acceptance names the fields in the same way. Until the showcase it says which of them are hard floors and which are recorded. A PR that deliberately changes a budget in `bench-budgets.toml` says so and why.

## What the orchestrator does

1. Check the PR's comments first, so that a head is not benched twice.
2. Run on the 4090 (over SSH, from the PR head's `client-windows` CI artifact, with no `--no-fail`, so that the exit status shows the gates):
   - `needs-benchmark`: `client.exe bench --out bench-out`.
   - `needs-stream-bench`, and every group run: `client.exe bench --streaming --real-time --out bench-out`. Run it once per invocation: `--runs` defaults to 3 inside the process, and the report keeps each run with the least and the most of every number (`min`, `max`) and gates on the worst. A PR that changes the load or the loader also runs it with `--profile low-end` (below).
   - A PR whose acceptance asks for convergence curves: add `--truth-spp 8192` (ADR 0005's baseline, about 2.5 minutes for the phase).
3. Post `report.json` in a PR comment with a screenshot or two, and the fields the PR body asked for.
4. A broken hard floor blocks the merge (see "What blocks a merge until the showcase"). A pass or gate over its budget that is not a hard floor is recorded in the comment, and does not block. Remove the label once the report is in and no hard floor is broken; merge on green CI and review.

Run a release build (the artifact is). A debug build's CPU side distorts the frame times. Do not run a bench while the owner is gaming; the 4090 runs with both clocks locked and the live wallpaper stopped (`bench-pr.sh` does it). The throttled low-end run locks them much lower and passes the clocks it set to `--gpu-clocks` (see "The throttled low-end run" below).

Report headers that decide whether the numbers mean anything: `machine.device_type` is not `Cpu`, `machine.profile` says which profile ran, `config.bias` is 1, `config.diag` is empty, and the report's `gpu.tracer` (the same as `rt.active`) is `hw` on the default 4090 run and `compute` on `--profile low-end`.

### Flags that matter

| Flag | Use |
| --- | --- |
| `--out DIR` | Where `report.json` and the screenshots go (default `bench-out`). |
| `--streaming` | Also run the stepped streaming mode on the test Planet: deterministic counts, a hash, a hole in any frame is status 2. CI runs it. |
| `--real-time` | With `--streaming`: the full-size 320 km Planet with real loader workers and scene thread on the machine's clock, along the paths, `--runs` times. Not deterministic; for the 4090. |
| `--runs N` | With `--real-time`, runs in this process (default 3). |
| `--no-fail` | Exit 0 over a budget or gate. For sweeps and diagnosis. An error still exits 1. |
| `--profile low-end` | Before the subcommand (`client --profile low-end bench ...`, or `BHAYANAK_PROFILE=low-end`): 4 threads, 5 GiB of free memory, 4 GB of video memory, no ray queries (the compute tracer), the process pinned to 4 logical processors. The project's low end (GTX 1650 / RX 570 class) on any machine. The client measures its own GPU memory (the allocator's reserved blocks) against the profile's video memory (4 GiB here), reports the allocated and reserved peaks and the cap in `gpu`, and names `gpu_memory` in `gpu.gates.over` if the reserved peak goes over (see "The throttled low-end run" below). `machine.profile` in the report says what ran. A `--real-time` run on the low-end profile (`Profile::is_low_end`, which `--threads 4` or fewer also is) is held to the low end's own limits for the scene's memory, the ring and the time to control (see the gates below); a run lowered by another flag is not comparable with the budgets, and shows whether the low end streams, holds its memory and loads in reasonable time. `--threads N`, `--memory-mib N`, `--video-memory-mib N` and `--no-ray-queries` lower one thing at a time. |
| `--gpu-clocks SET_G,SET_M,READ_G,READ_M` | Record two graphics/memory clock pairs, in MHz, for the throttled low-end run (#400): what the bench script asked `nvidia-smi` to lock (`SET_G,SET_M`) and what the driver reported (`READ_G,READ_M`). The client never sets clocks; the report records both pairs in `gpu.clocks.set` and `gpu.clocks.read` (null if not given). |
| `BHAYANAK_SPEED_DEPTH=D` (environment, #312) | With `--real-time`: the depth, in levels (half steps, at most 8; a bad value is ignored with a warning), that ADR 0009's speed ramp ends at, in place of the machine's (3 on every profile as built; `LOW_END_DEPTH` is the floor of the line from 4 to 16 threads). For fitting the curve with one build on the machine it is for; the stepped run ignores it. The report's `machine.profile.speed_ramp_depth` says which depth ran. |
| `--gen-extra-us N` | With `--real-time` (#242): N µs (0 to 1000) of artificial CPU for each brick generated, at every level. For the headroom curve of the streaming gates before a costlier terrain. The report's `gen_extra_us_measured` should be near `gen_extra_us_asked`; far from it, the machine was too busy for the point to mean what it says. |
| `--peak-m M`, `--trench-m M` | With `--real-time` (#242): the world map with its heights stretched to peaks of M m (default 8000, the map's own) and trenches of M m (default 4000); either alone changes only that side. A cost proxy for another ground column (the map's own is 12 km, #287). `report.relief` says what ran. |
| `--rt-backend auto\|compute\|hw\|hw-nearest\|both` | How rays find the Planet. `auto` (default) is what the game does: hardware ray queries where the adapter has them, else compute with the reason in `rt.fallback`. `compute` measures the player's compute setting. `hw` must not fall back (an error in the real-time mode on an adapter without ray queries). `both` compares them. |
| `--clouds` | Also run the cloud cases (#335): the Primary view's `clouds` pass timed from seven places under a Weather override, each over 90 frames at the output resolution. Adds a `clouds` block and its gates (the pass's mean and each case's frame p99, the budgets' `[clouds]` table). Run it on both profiles (see "The cloud cases" below). |
| `--water` | Also run the water cases (#366): the Primary frame from a river, a lake shore, a sea shore and a fall, places the look-dev tour's searches find on the 320 km Planet (about 25 s for the map, a few seconds a place), 60 frames each at the output resolution, the water time held. Adds a `water` block: each case's whole-frame GPU time, **every pass's time** (ticket 3b's `water` pass appears in it by itself), the frame p99 and the side table's entries and bytes at the place. Recorded, not gated: no exit status 2. A place that is not found says why. Run it before and after a water PR (3a, 2, 3b) for the numbers. |
| `--no-convergence` | Leave out the convergence phase (it runs by default, about 45 s at `--truth-spp 1024`). |
| `--short` | A tiny run that checks the bench runs and the report's shape. CI uses it; its timings mean nothing. |
| `--diag LIST` | `no-follow`, `no-upload`, `no-flush`, `gap-ms=F`: finding out where time goes. The budgets are not checked, and it is an error with `--real-time`. |

A headroom sweep is one process per point, each `client.exe bench --streaming --real-time --no-fail --out sweep/NAME --gen-extra-us N --peak-m M --trench-m M`, then, per report, `streaming_real_time.gates` (`over` and each gate's `worst` against its limit) and the cold start, path and frame-thread figures.

Other flags (`--size`, `--bias`, `--budgets`, `--truth-spp`, `--shadow-rays`, `--shadow-weight`, `--converged-frames`, `--flip-gamma-2-2`, `--flat-ambient`, `--stream-slice-ms`, `--hw-group-regions`, `--hw-build-blas`, `--hw-wait`, `--time-of-day`, `--day-cycle`, `--day-seconds`) are in `--help`, and each is described in [the reference](../perf/bench-report-reference.md#running-it). **A report that changes `--size` or `--bias` is not comparable with the budgets.**

## Exit status

- **0**: every budget and gate is met (or `--no-fail`).
- **2**: a pass is over its budget, or has a budget and could not be timed (`no-data`: the GPU has no timestamp queries); with `--streaming`, a frame had a hole; with `--real-time`, a gate of `[streaming]` is over; the convergence phase's Primary-against-truth gates are over (`convergence.gi.gates.over`); with `--day-cycle`, a frame or the p99 is over 16.7 ms; with `--clouds`, a case's `clouds` pass is over its mean limit or a case's frame p99 is over 16.7 ms (`clouds.gates.over`); or the client's reserved GPU memory went over the profile's cap (`gpu.gates.over` names `gpu_memory`).
- **1**: the bench could not run (no Vulkan device, an unreadable budgets file, a bad option, `--real-time` with budgets that have no `[streaming]` table), or a real-time run stopped on an error. That is 1 even with `--no-fail`; `report.json` is still written with what was done and `streaming_real_time.error`.
- A panic in the normal bench before the real-time mode ends the process with status 101 and no report; a process abort leaves only stderr.

## The gates and where their limits are

A pass is `within` when its **mean** over the run is at most its budget; `p95_ms` and `max_ms` are for stutter. The pass and total budgets (`[passes]`, `[gpu_total]`) are GPU milliseconds on the 4090 at 1440p output (1280x720 traced): `primary`, `reference` (one sample, catches a gross regression), `upscale`, `shadows`, `atmosphere`, `gi`, `denoise`, the totals, and, as CPU time, `edits` (the Edit stress's mean per frame, hardware acceleration-structure update included) and `edit_frame_thread` (its longest Edit). A pass with no budget is `no-budget`; a stage's budget is uncommented when its pass exists, named as the pass is.

The `[streaming]` gates are held to the worst of the runs of `--streaming --real-time`, and `gates.over` names the ones that are over. Until the showcase only `holes` and `memory` among them block a merge; the rest are recorded (owner, 2026-12-10). In the convergence phase, `primary-flip:VIEW` is a hard floor and blocks a merge (owner, 2026-12-11). All limits are in `bins/client/bench-budgets.toml`; do not copy them here.

| `gates.over` | Means |
| --- | --- |
| `frame_time`, `frame_cpu` | p99 of a path's frame time (CPU, then the wait for the GPU, with no presentation, so it is the pessimistic figure) and of the frame thread's CPU alone. |
| `holes` | A Split brick with its children not resident, found by the scene thread's looks (sampled every 5 s and forced at the end of each path, so a hole that lasts less than that is not seen). No look at all is over. |
| `memory` | The scene's buffers in use (`scene_used_peak_mib`), not VRAM, and the store's size against its own limit. A low-end run (`Profile::is_low_end`) is held to `low_end_scene_mib` (512 MiB) in place of `scene_mib` (4 GiB): the low-end run holds about 216 MiB today (hardware research, PR #428), so 2 GiB would never catch a regression. The scene cannot actually grow past about 2 GiB today: wgpu caps a storage buffer binding at 2 GiB − 1, so the bricks buffer has to be split into pages first (a ticket for that is being filed). |
| `soft_misses` | Frames in which the ground straight below the camera is drawn coarser than the speed-scaled bands ask, summed over the flights at 2 m and 50 m, the take-off and the turn (ADR 0009). |
| `scene_lag` | How far behind the camera the drawn scene is, in `d0`, at the most over those flights. Its limit is main's plus a margin, to tighten once the follow fixes land (comment in the budgets file). |
| `spawn_ring`, `time_to_control` | Seconds to make the 20 m ring round the Spawn, and to the window opening (the ring, the visible part of the Guard, the first scene). A low-end run (`Profile::is_low_end`) is held to `low_end_spawn_ring_s` (13.5 s) and `low_end_time_to_control_s` (15 s) in place of `spawn_ring_s` (4.5 s) and `time_to_control_s` (5 s): the time to control is the binding gate on the low end as it is on the 4090, and the ring's limit leaves the rest of it 1.5 s (owner, 2026-11-29, #287). |
| `settle` | Seconds from the camera stopping after a flight to a scene that is at the camera with no soft miss. A run unsettled at the 120 s cap is over. |
| `gi` | Primary's `gi` pass mean and p99 on the full-size Planet. No timed path is over. |
| `starting_bias` | A full-size default-profile run whose client did not start at LOD bias 1.0 (the gates are budgeted for 1.0). A `--profile low-end` run is not held to it. |

Reported and not gated: the time to level 0 under the camera, the scene thread's own soft misses, the Guard's completion time and Edit latency (ADR 0006's bound is held by tests; the 4090 gives the number).

**The convergence phase** (ADR 0005) scores Primary and the Reference against 8192-sample truths with FLIP. Its gates are in `convergence.gi.gates`: Primary's settled FLIP mean at most 0.05 in every view (`primary-flip:VIEW`), the GI image no further from truth than the flat one (`no-further:VIEW`), the dig settling within 500 ms (`settle`), and the emissive room's Reference reaching FLIP 0.05 within 0.3 s of GPU time (`reference-room`; owner, 2026-11-20). The outdoor views' still-view acceptance (FLIP at most 0.05 at 0.25 s) is reported ("met" or "NOT met"), and a regression is a curve worse than main's by more than the floor, compared per checkpoint from two reports with the same `--truth-spp`. A truth is for the machine, driver and build that made it: never compare one between machines, and never put one in `tests/golden/`.

**A regression in a pass whose work did not change** (`upscale` does not read the Planet) points at how the frames are paced, not at the pass: the bench draws a frame at a time and the GPU idles while the CPU follows the camera. Run with `--diag` and compare: `no-follow` bringing `upscale` back to main's means following the camera; `no-follow,gap-ms=N` (N about `scene_update_ms`) staying high means the idle gap; `no-upload` staying high means the CPU's time, not the writes; `no-flush` bringing it back means the writes being sent ahead of the frame.

## The cloud cases

A PR that changes the Primary view's cloud pass (`crates/render/src/clouds.rs`, `cloud_shadow.rs`, `shaders/clouds.wgsl`, `shaders/cloud_shadow.wgsl`) carries `needs-benchmark` and the 4090 runs the cloud cases on both profiles (#335, `docs/clouds.md` "The gates", ADR 0013). The cases are their own part of a bench run (`--clouds`); the flight and every phase before it run under the clear sky, which draws no clouds and runs no pass, so none of their numbers change.

```
client.exe bench --clouds --no-convergence --out bench-clouds
client.exe --profile low-end bench --clouds --no-convergence --out bench-clouds-low
```

Read `clouds` in each `report.json` (and `exit status 2` if over; no `--no-fail`). Until the showcase these limits are recorded and do not block a merge (owner, 2026-12-10):

| Field | Limit |
| --- | --- |
| `clouds.cases[].clouds_pass.mean_ms` (`passes[clouds]` in each of the seven cases: `broken-cumulus`, `overcast`, `inside`, `peak`, `gap`, `towers`, `orbit`), default profile | at most `[clouds] mean_ms`: **2.0 ms** |
| the same under `--profile low-end` (the floor tier: quarter resolution, one octave, no density cache, the 256² shadow map of one cascade, which is the whole of that machine's ladder; the default profile on a ray-query adapter is pinned at its ceiling for the gated run: since #337 the full internal resolution, three octaves, the cache's levels, the extras and cascaded shadow maps) | at most `[clouds] low_end_mean_ms`: **0.25 ms** |
| `clouds.cases[].frame_p99_ms` | at most `[clouds] frame_p99_ms`: **16.7 ms** |
| `clouds.gates.over` | empty |

Since #336 `clouds_pass` is the sum of the three passes of the clouds, frame by frame: `clouds_march` (the `clouds` pass alone), `shadow_fill` (the `cloud_shadow` pass, **`shadow fill ms`**: the rows a frame fills of the shadow map's next generation; its `max_ms` is the worst frame, and a whole generation is this over `clouds.tier.shadow.rows_per_frame / total_rows`; the spike's worst full fill was 0.44 ms on the 4090) and `sky_composite` (the `cloud_sky` pass). Read `clouds.tier.shadow` too: the map's `size`, `cascades`, `fill_frames` (the frames a generation takes, which follow the measured fill), `bytes` (the shadow map's GPU memory: 2 MiB at the floor, 24 MiB at three cascades of 512²) and `finest_texel_m`. Reported and not gated beyond the sum: the policy of 2026-12-10.

**Slice 1c's scaling measures (#337)**, recorded and not gated: where the machine has a ladder (not under `--profile low-end`, where `scaling` is null), `clouds.cases[].scaling` has the case at three other pinned tiers and under the controller. `no_cache` is the ceiling with no density cache: **the cache's gain** is `scaling.cache_gain`, its `(no_cache - ceiling) / no_cache` on `passes[clouds]` (the spike: 23% under broken cumulus, 30 to 41% inside a cloud, about 0 in the gap and overcast; the fill's own cost is `cache_fill`, one of the passes `clouds_pass` sums, as `clouds.cases[].cache_fill`). `quarter` and `half` are the ceiling at those resolutions, and **half against quarter** is `scaling.half_over_quarter` (the spike: 1.7 to 2.1). `auto` is the case under the controller from the top of the ladder, drawn until its rung held for 3 s (at most 15 s): `rung` of `rungs - 1`, the `budget_ms` it held to (8% of the frame at the machine's target rate; the bench has no display, so 60 Hz, 1.33 ms), `settled_after_s`, the `tier` it settled at, its `clouds_pass` there and its frame p99; the frame p99 of `auto` is held to the same 16.7 ms and is in `gates.over` if it is not. Read `frame_p99_ms` of each variant for the frame p99 per case. The scaling runs make a cloud run longer: three variants of the case's frames and, for `auto`, up to 15 s of wall time a case for the controller to settle (7 cases: up to about two minutes more); `--short` draws only the warm-up frames of `auto` and its numbers mean nothing.

Also read, reported and not gated: `clouds.tier` (the machine's ceiling, which the gated run is pinned at: `block`, `octaves`, `cache_levels`, `ground_bounce`, `step_transmittance`, `shadow`), `clouds.cases[].counters.steps_per_ray_mean` and `steps_per_ray_worst` (the march's steps), `history_depth_rejected` (pixels of the cloud history thrown away by the front-depth check; large next to `history_valid` means the reprojection is failing), `bad` (marched radiances that were not finite: must be 0) and `clouds.bytes`. A report with `machine.device_type` `Cpu` or no timestamp queries means nothing (the pass is `no-data`).

The cases look at the sky from the real Planet's heights, where the bench's scene is out of view: every ray is a sky ray, which is the pass's most work, so the times are an upper bound for a frame with ground in it. The low-end profile's 0.25 ms is the floor's work measured on the 4090 (about 3 ms on a GTX 1650 by throughput, an estimate).

## The throttled low-end run (#400)

There is no real GTX 1650 to test on. `--profile low-end` already holds the client to 4 threads, 5 GiB of free memory and the compute tracer, pinned to 4 logical processors; on the 4090 it still ran at the 4090's clocks and could use the 4090's 24 GB. A throttled low-end run makes the 4090 a **measured stand-in for a GTX 1650-class card**:

- **The GPU memory cap is in the client.** Under `--profile low-end` the client measures its own GPU memory (the buffers and textures it makes through wgpu: the scene, caches, history and render targets) and gates it at 4 GiB, from `machine::profile().gpu_memory_cap()`; `--video-memory-mib N` and `BHAYANAK_VIDEO_MEMORY_MIB` lower it (to at least 1 MiB, the floor; an explicit card size has no ceiling), and the default profile, which does not know its video memory, has no cap. The client samples wgpu's allocator report and keeps the peaks over all contexts of the run: `gpu.memory_peak_mib` is the live allocations and `gpu.memory_reserved_peak_mib` is the reserved blocks, which is what a real card must hold (the patched gpu-allocator keeps empty blocks, so reserved can be hundreds of MiB higher). **The cap gates the reserved peak.** Sampling runs in the bench (outside its timed spans) and in the game only when a cap exists; the default game pays nothing. A reserved peak over the cap is the named failure `gpu_memory` in `gpu.gates.over` (exit status 2 unless `--no-fail`), not a silent spill into the 4090's spare memory. The budgets already sized from 4 GB under low-end (`clouds::march_image_budget`, 128 MiB for the cloud march's images; the low-end streaming scene's 512 MiB gate) are checked against this cap in the client's tests (`bench::budget`): together they are under a quarter of the 4 GiB.
- **The clock lock is outside the client.** The bench script locks the 4090's clocks before the run with `nvidia-smi --lock-gpu-clocks=G,G --lock-memory-clocks=M,M` (and resets them with `nvidia-smi --reset-gpu-clocks --reset-memory-clocks` afterwards, also when the run fails or is interrupted). Never touch any other system setting on the 4090 PC. The script passes the pair it requested and the driver's reading as `--gpu-clocks SET_G,SET_M,READ_G,READ_M`, for example
  ```
  client.exe --profile low-end bench --streaming --real-time --gpu-clocks 210,810,210,810 --out bench-out-low
  ```
  The report states both in `gpu.clocks.set` and `gpu.clocks.read` (each `graphics_mhz` and `memory_mhz`), along with `gpu.tracer` (`compute` under low-end, from the same choice as `rt.active`). The script should pass what the driver actually reports for `READ_G,READ_M`, since the lock may settle on the nearest supported clock.
- **The proposed clocks are 210 MHz graphics and 810 MHz memory**, the lowest supported pair the 4090 will hold. Its supported memory clocks are only 10501, 10251, 5001, 810 and 405 MHz; with memory at 810 the graphics clock can go to 3105, but at 210 the card's supported pair is 210/810, so 1333 MHz cannot be set. From published figures, the reference GTX 1650 has 896 FP32 cores at a 1665 MHz boost, 2.98 TFLOPS, and 128 GB/s of memory bandwidth; the RTX 4090 has 16384 FP32 cores at a 2520 MHz boost, 82.6 TFLOPS, and 1008 GB/s (nvidia-smi reports 10501 MHz; 10501 × 2 × 384/8 = 1008 GB/s). At 210 MHz the 4090 gives 16384 × 2 × 0.210 = **6.88 TFLOPS**, **2.31×** the 1650; at 810 MHz it gives 810 × 2 × 384/8 = **77.8 GB/s**, **0.61×** the 1650's bandwidth. The compute tracer's numbers on this stand-in are therefore an **optimistic floor for compute- and cache-bound work** (2.3× the FP32, 9× the SMs, and 72 MB of L2 against the 1650's 1 MB) and **pessimistic for bandwidth-bound work** (0.61× the memory bandwidth). They are a fixed, reported low-end stand-in, not a claim to match every part of a GTX 1650.
- **What the report says.** `gpu.tracer`, `gpu.memory_cap_mib`, `gpu.memory_peak_mib`, `gpu.memory_reserved_peak_mib`, `gpu.clocks.set`, `gpu.clocks.read` and `gpu.gates.over`. The client never changes clocks; the script does, and resets them even after a failed or interrupted run.

## The machine profile and the world map cache

The client and the bench size their threads and memory from the machine (`crates/machine`; `docs/perf/resource-audit.md`). Every run prints `machine: ...` first. The 320 km world map takes 25 to 27 s to build cold on the dev box's 8 threads (36 to 37 s on `--profile low-end`; it was 12.5 to 14 s, and 21 s on the low end, before #290) and is cached in a file afterwards (`BHAYANAK_CACHE_DIR` sets the folder, `BHAYANAK_NO_MAP_CACHE=1` turns the cache off). A report that wants the cold figure runs `client map-build` first, or runs with `BHAYANAK_NO_MAP_CACHE=1`.

## The dev box's streaming run with no GPU

A terrain or generator PR that moves the Spawn or the land around it reads the scene thread's counts on the dev box (they are what the 4090 has to within the machine's speed; the frame times are not): `cargo test --release -p client --bin client -- --ignored --nocapture a_full_size_run_with_no_gpu` (the full-size 320 km Planet, `NoGpu`; `BENCH_RUNS` sets the runs, `PEAK_M`, `TRENCH_M` and `GEN_EXTRA_US` the tall relief and the extra cost). It takes about 15 minutes a run. Report, base against head on the same box and at its load (`uptime`): the camera soft misses of the flight at 2 m, the loader's queue mean and the bricks generated and arrived. The box's load moves them by a factor of ten, so run the two back to back.

## Showcase capture

`client flythrough PATH.toml` (a scripted camera, in the window or as offline PNG frames) and `client lookdev --at LAT,LON` / `--shots FILE` (look-dev shots by coordinates) are #364's tooling for the showcase video and for a look at any place. Nothing in them gates or is measured. How to record, the script's format and the commands for the 4090 are in `docs/showcase.md`.

## The look-dev tour

`client lookdev --tour --out DIR` (#288) is the yardstick of the terrain build (`docs/terrain.md`, "The look-dev tour"). It is not a `client bench` mode: nothing in it gates, and nothing but its own time is measured. Every ticket that changes generation posts its sheet from the 4090.

- **The command** (the 4090, from the PR head's `client-windows` artifact, with the 320 km world map made or read from the cache first): `client.exe lookdev --tour --out tour-out`. The defaults are 1280×720, 64 samples a pixel for the Reference, and the Primary image settled over 32 frames; the sun is 60° up (noon), and 1° up for the range's dusk shot. `--shot NAME` (repeatable) draws only the shots with NAME in their name. On the dev box's lavapipe, for a look at the framing: `client lookdev --tour --out DIR --size 480x270 --spp 4`.
- **What it writes.** `tour.png`, the contact sheet: a row for each shot with its name, what its search found (for example "highest peak 1998 m at ..."), the time it took to draw, and its Primary image; the first lines give the whole tour's time (world map, searches, places and images). `NN-name/primary-settled.png` and `reference.png` for each shot, and `features.txt`, one line a shot: `found NAME: ...` or `MISSING NAME: why`. The same lines are on stderr. Post `tour.png` and `features.txt` on the PR, with the run's last line (`wrote ... (N s)`).
- **The shots find themselves.** Each searches the world map for its feature (`bins/client/src/bench/lookdev/tour.rs`, one function a shot): orbit, 30 km over the biggest continent, the greatest range at noon and at dusk, a valley floor, a river mouth, a canyon rim, a cliff coast, a plateau edge, a volcano, a sky island, an underground river, a crystal cave and a lake. A shot whose feature is not there (or is weaker than the least that counts, shown with the best that was found) is `MISSING` on the sheet and on stderr, and the tour goes on; the exit status is still 0. The ticket that adds a feature replaces its search (#291, #292, #299, #300, #303). Since #290 the searches for the orbit, the continent, the range, the valley floor, the cliff coast and the plateau edge read the world map's `family` of each node (`Survey::family`): the range is on `Range`, the valley floor on `Valley`, the plateau edge on `Plateau`, the cliff coast starts from `Coast` or `Range`, and the continent is the nodes that are not `Ocean`. **Check on the sheet:** the orbit over the biggest land mass, the range's peak (7 890 m on the client's seed), a valley floor with a high wall, the canyon rim, the cliff coast, the plateau edge and the crystal cave; the volcano, sky island, underground river and lake stay `MISSING` until #299, #303, #300 and #291.
- **The searches are deterministic.** A search depends on the seed and the world map alone: it scans the survey's nodes (one for each 8×8 block of texels, 2 km apart) in a fixed order on `machine::bulk_threads()`, in pieces of 256 nodes, and breaks a tie by the lowest index. They take about a second on the dev box. A unit test holds each to the same answer twice and at 1, 4 and all threads.
- **The look.** The tour sets its own haze and exposure so that the ground shots read clear, with no change to a shader (`tour/shoot.rs`): the tint's haze, the look's haze and the air's Mie scattering are thinned to a share of the game's for each shot (0.5% to 1.5% of 0.3 of it), and the orbit is shot at a fixed exposure with a dimmer sun. The cave keeps the game's look.
- **Heights follow the relief.** The prototype's thresholds ("a range is 6 km", "a canyon is 800 m deep") are shares of the map's own peak, so they hold for today's 2 km relief and for the spec's 8 km.
- **The place build** is on all the threads: the ring and the Guard (`Planet::crust_around`, `hold_guard`) and the scene's children (`caves::fill`, on `bulk_threads()`), as in #264. The sheet gives each shot's time.
