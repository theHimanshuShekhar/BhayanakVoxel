# Resource audit: does the game use the whole machine?

Opened by #264 (the owner's rule, 2026-11-27: the game and its tools use the CPU, GPU and memory
of the machine they run on to the full, and the low end runs as well as it can). The rule and what
it asks of a change are in `AGENTS.md`, "Use the whole machine". This file is the audit it points
to: every place where a serial path, a fixed thread count or a fixed budget was found, what it cost
**measured**, what it does at the low end and at the high end, and what was done or is left.

Add to it when you find another or change one.

## How it was measured

- **Machine:** the dev box, a Ryzen 7 5700G (its affinity gives `available_parallelism` 8), 16 GB,
  **no GPU** (lavapipe only), Linux. So **every number here is a CPU number on 8 threads**, and none
  is a GPU or a 4090 number. The 4090 PC's figures are what the PR for #264 asks the orchestrating
  agent to report (below).
- **Per-thread CPU:** `/proc/PID/task/*/stat` sampled every 250 ms (the process's CPU use and how
  many of its threads were running). A stage on "1.0 cores" is serial.
- **Low end:** `--profile low-end` (or `BHAYANAK_PROFILE=low-end`): 4 threads, 5 GiB of free memory (the
  8 GB machine's: Windows at idle leaves 4.5 to 5 GiB), 4 GB of video memory and no ray queries.
  The process is **pinned to 4 logical processors** (`sched_setaffinity` on Linux,
  `SetProcessAffinityMask` on Windows), so that the threads of it (the frame thread, the scene
  thread, the simulation, the driver's) compete for them as on a 4-thread machine. On Windows the
  process's mask binds every thread; **on Linux a thread can set its own mask, and Mesa's shader
  disk-cache thread (`client:disk$0`) does, so it runs on any processor** (a thread of little
  work; the game's threads stay pinned). The processors
  are the first 4 the process was allowed (here 2 to 5) and are reported in
  `machine.profile.pinned_cpus`. It is not a slower CPU, so the low-end times are what 4 threads of
  this CPU do. If the system refuses, the run goes on unpinned and says so.
- **Before** is `main` at 89273fd, **after** is this branch, the same box and seed (`0x5e17b93e79b28f9e`
  is the hash of the 2048-texel map at both, and at 1, 4 and 8 threads).

## The machine crate

Everything below that says "from the machine" reads it in `crates/machine` and nowhere else
(`available_parallelism` is called in one place). What it gives:

| | Default | `--profile low-end` | Floor |
| --- | --- | --- | --- |
| `threads()` | the machine's | 4 (or fewer if the machine has fewer) | 1 |
| `bulk_threads()` (work the frame thread must not wait behind) | threads − 1 | 3 | 1 |
| `loader_workers()` | threads − 2 | 2 | 1 |
| memory | the least of `MemAvailable` and the cgroup's room (v2 `memory.max` less `memory.current` less `inactive_file`; v1 `memory.limit_in_bytes` less `memory.usage_in_bytes` less `total_inactive_file`; the least over the process's own cgroup, from `/proc/self/cgroup`, and each ancestor up to the root); Windows `GlobalMemoryStatusEx` | 5 GiB | no floor on what is read; `bias_for` starts at most 3.0 (`MOST_BIAS`) coarser, a machine with under 1.8 GiB runs at that and says it is short |
| processors | all the process may use | pinned to 4 of them | |
| video memory | not read (see below) | 4 GiB | none read |
| ray queries | the adapter's | off (the compute tracer) | |

Overrides, for a machine that has more than the profile says: `--profile NAME`, `--threads N`,
`--memory-mib N`, `--video-memory-mib N`, `--no-ray-queries` on the command line (before or after
the subcommand), or `BHAYANAK_PROFILE`, `BHAYANAK_THREADS`, `BHAYANAK_MEMORY_MIB`,
`BHAYANAK_VIDEO_MEMORY_MIB`, `BHAYANAK_RAY_QUERIES` in the environment. They only **lower** what the
machine has (`Profile::limited_to`); a profile never asks for threads that are not there. The client
prints the profile it runs with on its first line (`machine: ...`).

## Fixed here, and the numbers

| # | Where | Before | After | Low end | High end |
| --- | --- | --- | --- | --- | --- |
| 1 | `WorldMap` build, `crates/planet-gen/src/world_map.rs` (`erode`, `drainage`, `normalise`, `area_weights`) | **23.7 s** at 2048 on 8 threads: raw 4.7 s, normalise 0.15 s, **erode 14.6 s, drainage 1.4 s**, texels 2.8 s. On `main` the erosion already ran on all threads (`par_fill`: one contiguous share a thread, threads made again for each of its 128 passes) and was the slow stage because each texel found its 4 neighbours through `split`, `step` and `join`; `normalise`, `area_weights` and the drainage (a serial highest-first walk) were serial | **11.0 s** (12.6 s with the box busy): raw 4.95 s, normalise 37 ms, **erode 2.96 s, drainage 0.41 s**, texels 2.64 s. The same hash. **The erosion's gain is from reading the interior texels' neighbours by index (the seams still use `step`) and from fixed pieces, and I did not separate the two**; the drainage's is from the leaf-first rounds on all threads, `normalise` and `area_weights` from pieces | 4 threads pinned to 4 processors: 17.8 to 19.5 s, the same hash (4 unpinned, earlier: 17.1 s) | pieces are fixed: 8 192 texels (`PIECE`), 8 rows for the erosion, so more threads are used up to the pieces |
| 2 | The map's disk cache, `world_map/cache.rs` | every launch built the map: 24 s before the first frame | **hit 157 ms** (a 201 MB file, read and checked on all threads; 80 times faster than the build), written in 236 ms, the same hash | the same file. The key is the generator version, the seed, size and radius, and the hash of a 16-texel map that the build makes at the radius (a few ms) with a hash of its main constants: any input of the build that reaches a texel is another key, version bump or not | a corrupt, short or other-key file is rebuilt and written over; temporary files of killed launches older than 5 minutes are deleted on the next write; the folder keeps the 3 maps used last (a hit is a use); `BHAYANAK_NO_MAP_CACHE=1` turns it off |
| 3 | `caves::fill`, `bins/client/src/bench/caves.rs`, which the look-dev's shot build runs | **362.75 s on exactly one core** at the first shot (no worker alive): one thread made every child of every brick in turn | **92 to 131 s**, 3.4 to 3.7 cores. Children are made on `bulk_threads()` in rounds of 400 and held in the order the 400 were taken in. What is left is row 7 | 3 generating threads, the same order and bricks | bounded by row 7, not by generation (48 to 62 s of it on 7 threads) |
| 4 | `look_at_due`, `holes`, `par_map` and `map_shared`, `crates/render/src/scene/select.rs` | `MOST_THREADS = 4` (and half the machine's) for the look at due entries; `PARALLEL_FROM` 32 768; the holes: every thread walked the whole table to take every n-th node (more threads were no faster); a share a thread, so a share with a slow node left the rest idle | all `bulk_threads()`; pieces of a fixed 2 048 entries (`LOOK_PIECE`), the next free thread takes the next, results in piece order; `PARALLEL_FROM` is two pieces; the holes list the split keys in one pass and share them in pieces | 3 threads | 31 on a 32-thread machine, not 4. **Not measured on the 4090** |
| 5 | `par_bricks` (the spawn ring, `generate_region`, `generate_planet`, `Planet::guard`) and `Planet::guard_in` (the Guard's cells), `planet-gen` | slabs of constant x (about a hundred for the spawn ring, so that a slab that held the surface left the others idle at the end) | columns of constant x and y, the next free thread takes the next; a cell a piece in `guard_in`. Output in the order of x, y, z whatever the threads (it was in no order) | `threads()` = 4 | all `threads()` |
| 6 | `loader::workers_for`, `GUARD_WORKERS` | `cores − 2`; the Guard's background share 2 workers whatever the workers | `workers_for` is `machine::loader_workers_for`, so a constrained profile gets 2 workers on 4 threads; the Guard's share is `max(2, workers / 3)` (`guard_share`) | 2 workers; the Guard has all but one when the queue is empty, one beside it | 30 workers on a 32-thread machine, 10 on the Guard beside the queue (was 2) |
| 7 | **Not fixed:** `Selection::arrived` and `Scene::arrive`, the scene thread's tree update (`select.rs`, `rings.rs`) | 43 to 54 s of the shot fill's 92 to 131 s, on one core: `decide` for each brick that arrived and its children was 43 s of the 131 s of the full-size fill (2.8 million decisions, 15 µs) | **A parallel plan was tried (#269) and reverted: it did not help on the 4090 and cost the frame thread** (follow-up 1). #309: the source's answers are shared by every thread (`brick_store::Memoized`, below), 43% of the scene thread's source queries hit it and `decide` fell from 12.6 to 9.3 µs a call on the dev box | | follow-up 1 below |
| 10 | The start of the load (`load`, `crust_around`, `Scene::pack_rings`' buffers, `BrickStore::build_lod`) | 1.77 to 1.88 s to control on the dev box (the spawn ring 0.85 to 0.93 s and 0.92 to 1.00 s of setup, on one thread): the ring's table grew a dozen times over its 1.1 million bricks, `build_lod(0)` collected 1.1 million keys to remake no level, and the scene's two buffers (813 MiB at full size) were written on one thread | **1.41 to 1.53 s** (the ring 0.81 to 0.90 s, the setup 0.60 to 0.63 s): the ring's store reserves room for what it found before inserting (about 0.1 s), `build_lod(0)` returns at once (80 ms), and the buffers are made in pieces of 1 MiB on `bulk_threads()` (`rings::extended`, 0.3 s; the pool's workers run below the frame thread; `make_room` uses it, and the frame thread's copy, `mirror`, is the code it was; **a buffer that grows now keeps the old one beside the new until it is copied, where `resize` could move it in place on Linux: about 400 MiB more at the peak of the load at full size**). The same words | the same pieces on 3 threads | the load's remaining serial setup is listed in follow-up 8 |
| 8 | The LOD bias the client starts at, `bias_for` in `bins/client/src/main.rs` | 1.0 whatever the memory | 1.0 where the machine has the room (the peak is estimated as `MEMORY_FIXED` 3265 MiB + `MEMORY_SCALED` 4927 MiB / bias², and may be 90% of the memory; the fit holds 8192 MiB at bias 1.0, 90% of **9 GiB free**, so a median 16 GB PC with 9–11 GiB free starts at 1.0; the 4090's 18.7 GiB has the room). The two runs it is fitted to differ in more than the bias (hardware RT vs compute, 32 vs 4 threads, Plant levels 8 vs 2, cover density, site caches 146 vs 40/48 MiB), so the fit is an approximation: it keeps the measured low-end point (5455 MiB at 1.5) and the default's 9 GiB threshold rather than charging all of that difference to `1/bias²`. Coarser in the square root of the shortfall, up to 3.0, below that. The tables (`room_for`, `budget_for`, `expected_words`) scale with `d0²`, so a larger bias is a smaller resident set. A multiple of 0.05. **The report says it** (`machine.profile.starting_bias`) and a full-size real-time run of the default profile that did not start at 1.0 has `starting_bias` in `gates.over`: the gates are budgeted for 1.0. The store's budget keeps its measured 19.8 per `d0²` on every profile (#439): the low end's 8.53 M bricks at bias 1.5 scale to about 5.05 M at bias 1.95, under the 6.06 M limit (`19.8 × 1.1 × d0²`), so cutting it is not needed and would only coarsen. The site caches are a 128th of memory with floors and ceilings (`SiteBudget`); the loader queue cap was taken out of #439 (follow-up below) | the low-end reference (5 GiB) gets **1.95** (estimated peak 4561 MiB, 89% of its 5 GiB); never fails, never below the Guard and the ring | the ceiling is the default 1.0: spending spare memory and GPU on quality is #230's |
| 9 | The constrained profile's ray queries, `request_gpu_for` in `crates/render/src/lib.rs` | the adapter's | `ray_queries = false` removes `EXPERIMENTAL_RAY_QUERY` from the requested features and the experimental opt-in from the device, as the compute setting does (#260), so the compute tracer runs on any machine. A hardware tracer that fails to build at start, or a device request that fails, falls back to compute or to fewer demands (#271) | the compute tracer | the adapter's |
| 11 | The world map's plates and shape stages (#290), `world_map/plates.rs`, `landform.rs` | the old shape stage: **12.5 to 14 s in all** at 2048² on 8 threads (75 s of CPU, 540% of a core), **365 MiB** peak; 21 s, 70 s of CPU and 347 MiB on 4 pinned processors | **plates 10.7 s and shape 5.5 s, 25 to 27 s in all** on the shared dev box (136 to 165 s of CPU, 440 to 540% of a core; **788 MiB** peak: the stage's `Cell`s of 16-bit fields for 25 million texels). Every stage is in fixed pieces on `machine::par_*`, reduced in piece order; the same hash at 1, 4 and 8 threads. The sea early-outs to the sea-floor terms (the same heights). CPU adds up: 130 s of CPU over 4 processors is 33 s, and the low end took 36 to 37 s at 350% | **36 to 37 s, 350% of the 4 pinned processors, 787 MiB** (plates 16.6 to 17.3 s, shape 5.7 to 5.8 s): in the 5 GiB, and under the 2 minutes. Never fails | all threads, to the pieces |
| 12 | The world map's stream-power erosion, lakes and routing (#291), `world_map/erosion.rs`, `routing.rs` | no such stage: **20.1 s** in all at 2048² on 8 threads (base `ac9a2c5`, generator 9), 788 MiB; 35.1 s on 4 pinned processors | **stream 2.4 s, lakes 0.3 s, drainage 0.7 s: 22.6 s in all** on 8 threads (167 s of CPU, 2 s of it system, 847 MiB; owner's coarse to fine, 17 + 3 steps, 2026-12-02), 37.8 s on 4 threads, 141.6 s on 1; amplify 20 on equal terms 30.6 s (stream 10.3 s, 224 s of CPU, 787 MiB). Every phase is in fixed pieces on `machine::par_*` or a `machine::Crew` that stays for the stage (the rounds of the levels), reduced in order, with integer heights and areas; the same hash at 1, 4 and 8 threads, and the map at 1, 2 and 64 threads with every round shared. **The stream stage scales 4.1 to 4.3 times** from 1 thread to 8 (round 1: 2.8; its 16.9 s of system time is 2.0 s now) and runs at 545 to 745% of 8 cores (round 1: 340 to 370%). Not cheap: area and solve scale 3.6 and 3.9 times (memory-bound rounds), follow-up 10 below | **56.6 s, 4 processors, never fails** | all threads, to the pieces |
| 13 | The world map's climate (#293), `world_map/climate.rs` and the texels stage | no such stage: the texels stage was **2.5 s** at 2048² on 8 threads (base `0d9a270`, generator 10) and the Biome was a 4-kind rule per texel | **climate 16 to 20 ms** (a grid of 512 sine-latitude rows by 1 024 columns, each row its own ring walked twice, in pieces of 8 rows on `machine::par_chunks`, read back bilinearly by the texels) and **texels 2.3 s** (the bytes and the choice of the Biome, `par_fill`): **23.9 and 24.6 s in all** on 8 threads against 23.5 and 23.6 s for the base (`ba0b329`), back to back, two runs each, at the final head after the review's choice (a load of 4.6 to 8.1 from other work; plates 10.5 to 11.1 s), **peak 831 and 863 MiB** (837 and 828), 173 s of CPU (169 to 170); the same hash at 1, 4 and 8 threads, and the climate alone at 1, 4 and all. The Biome is a nearest-row search of at most 7 rows, no allocation | **84.1 s** on 4 pinned processors (`BHAYANAK_PROFILE=low-end`, `taskset -c 0-3`) against 81.9 s for the base (the box was at a load of 7 to 10 from other work: the 4 processors shared with it; #291's quiet figure was 38 s), peak **787 MiB** (787); the cache is 16 bytes a texel (14), 403 MB. Never fails | all threads, to the pieces; the grid's size is the map's (a quarter of its rows, 16 to 512) |
| 14 | The detail's gradient octaves, bounds and ridged layer (#295), `detail.rs`, `detail/ridged.rs`, `noise.rs` | `main` `ddb6d64`, `gen_cost`, one thread, 5 runs, `--stride 4`, a load of 2.5 to 3.5, two runs back to back: spawn ring **3.66 and 3.65 µs a brick** (1 136 977 bricks, 92.6% decided by bounds), range 4.66, coast 4.05, river 14.46, border 8.84, **steep ground 33.88** (51.8%) | spawn ring **4.18 and 4.04** (1 273 525 bricks, +12%; 93.1%), range 4.74 and 4.61 (2 372 850 bricks, +49%; 95.3%), coast 7.26 and 6.95 (91.1%), river 13.78 and 13.35, border 8.55 and 8.19, **steep 34.10 and 32.39 (54.5% decided), -1.3 to +0.4 µs against `main`'s 33.7 to 33.9: inside the owner's 10 µs and #247's 25 to 35 µs**; the kilometre walk's p99 10.4 to 10.8 ms (`main` 11.4). After the profile (below): `lattice_box` 9 to 13 points wide for a brick and the worst-case remainders of the octaves' ranges were the cost, not the noise. Coarse levels, one thread, µs a brick over the test Planet's Spawn, `main` -> head: levels 0 to 6 about 15 to 35 -> 30 to 60 (1.7 to 2 times), levels 7 to 13 equal. Nothing serial; the caches are per thread. **The cut into pieces of the first version is off** (a piece is 25 µs; a coarse brick of levels 4 to 9 was 140 to 580 µs against 20 to 35, and the real-thread tests did not finish their cold start in 600 s on CI), which gave the real-thread suite back 3 times (the lib tests 420 s -> 130 s) | not measured | the same per brick; every thread |
| 15 | The sim's ground fill, `sim::Ground::fill` and `follow_moving` (#355), `crates/sim/src/ground.rs` | a **fixed 1024 bricks a fill**, made one after another on the calling thread (`RATE`), whatever the speed: a boosted flier (50 m/s) was held at the edge of the leash to **17.1 m/s**, the client snapped back 10 times in 10 s (the 4090 saw 17 to 19 m/s). Per tick on the dev box (the loopback flight, `sim/examples/flight_cost`): server 3.66 ms and client 3.80 ms of CPU, all on one thread, wall the same; a walk at 7 m/s 2.47 and 2.53 ms | The rate is **what the speed needs**: the bricks of the ball's cross-section for each brick the character goes in a tick, 1.25 times, between the floor (1 345, the one-brick crescent of the full 160-Voxel ball that a leash's centre can ask for in one tick, which is every walker's and the goldens') and the machine's ceiling (`Ground::ceiling_for`: the bulk threads' half of a tick at 12.5 µs a brick). The ball shrinks from 8 m to 6 m from 12 to 50 m/s (the cross-section goes with its square) and its centre leads the character by up to 3 m along its velocity. The bricks are made on the machine's threads, in pieces of 16 (`par_map_joined`, a thread for each 64 bricks of a fill at least), put in their slots in order. **Boosted flight: 49.9 m/s, 0 corrections in 10 s**; server 7.1 and client 7.1 ms of CPU a tick on all threads, 1.6 and 1.7 ms of wall time (about 1.9 times the CPU for a flight that is 2.9 times as fast, on a dev box whose load was 7 to 18; the ceiling there is 4 666). A walk: 2.8 to 3.0 ms of CPU, wall 0.9 to 1.1 ms (it was 2.5, all on one thread). The ground is the same at 1, 4 and all threads (hash of a flight, `the_ground_of_a_boosted_flight_is_the_same_on_1_4_and_all_threads`; the loopback flight too) | **4 threads (`--profile low-end`): ceiling 2 000** (3 bulk threads): **49.9 m/s with no snaps in 10 s** at 2 000, server 4.4 ms and client 4.5 ms of CPU a tick (the 3 threads that make bricks, with the one that ticks), 1.7 ms of wall time; a walk 2.7 ms. At **1 or 2 threads the ceiling is the floor, 1 345**: the flight is held to the leash as it was, never stalled (**26.0 m/s** over 10 s with 14 corrections, deterministic; the old code's 17.1 at 10 cm) | the ceiling goes on up with the threads (10 000 at 16, 20 000 at 32); the rate is what the speed needs (2 095 at 50 m/s), so a big machine does not make more than that, and its cores are used for the pieces and the rest is the loader's and the renderer's |
| 16 | The Formations' cache of cubes (#297), `formation::cached`, `formation::cache_cells`; the tubes' `caves::KEPT` | a fixed **48 cubes** a thread whatever the machine | **a 512th of the machine's memory shared among its threads, in cubes of 16 KiB, from 48 (the floor) to 256 (the ceiling)**; one cache, **one budget a thread in all** (a ring of every type of cube, not a ring per type), for the tubes and every other kind; a cube is the same however it is got, so only cost depends on the size. Generator cost against the base (`gen_cost`, 1 thread, 3 runs, 2048² map, generator 16 against 17, back to back on a shared box with other builds running, so the spread is wide): spawn ring **5.53 µs (4.58 to 7.32) -> 5.89 (5.33 to 7.80)**, range 9.10 -> 7.79, coast 10.25 -> 11.24, river 23.92 -> 17.59, border 7.57 -> 9.79, forest 14.85 -> 14.57, steep 49.93 -> 50.51; the sets are the same bricks (counts and the share decided by bounds are equal) and the medians move both ways by more than the spread: no cost that the change adds is measurable. Recorded, not gating | 4 threads and 5 GiB: **160 cubes a thread** (2.5 MiB); a machine with next to no memory 48 | 64 GiB and 16 threads or more: 256 cubes a thread. The scan of the map for where an added kind is allowed (`Allowed`, #302: a bit a texel and kind) is on all the threads in rows, and runs only for a Planet with an added kind; its cost at 2048² is in the #302 section |
| 17 | The `par_*` helpers' thread spawns per call (#359), `crates/machine/src/pool.rs` and `src/lib.rs`; the sim's ground fill on every tick | Every `par_*` call opened `std::thread::scope` and spawned `threads - 1` OS threads: the ground fill (`par_map_joined`) did it on every server input and every client tick. On the shared dev box (12 visible threads, 3 interleaved base/head runs of release `sim/examples/flight_cost`, 10 s = 600 ticks, client and server stepped together; the box was loaded, so take the medians): default walking **8.44 + 8.58 ms of CPU a tick** (server + client, all threads, process `/proc/PID/task` CPU), process CPU 10.21 s; default boost **35.69 + 35.93 ms**, process CPU 42.98 s. Low end (`--profile low-end`, 4 pinned processors): walking **7.17 + 7.26 ms**, process CPU 8.66 s; boost **22.77 + 22.95 ms**, process CPU 27.43 s. The per-thread sample at the end showed only the caller alive because the helpers had exited: 4.34 s walking and 4.30 s boosted in the first pair, the rest of the process CPU in ended threads | **One persistent pool**, made lazily on the first call with more than one thread, of `machine::profile().threads - 1` workers. Every `par_*` call publishes its fixed pieces to the pool; the caller also takes pieces at its own priority, so nested or re-entrant calls cannot deadlock and an oversubscribed caller is never idle. Workers yield after each piece to a newer job with a free slot (each job has a push sequence number; a worker on a preferred `par_map_joined` job stays, and a bulk worker prefers a newer preferred job, so a newer bulk pass cannot pull the tick's workers off it and a worker never falls back to an older job), and `par_chunks`/`par_fill` take one chunk per pool piece so they yield between chunks; a long bulk pass does not hold every worker while a per-tick call waits. Workers run at intermediate priority (Linux nice `max(current, 10)`, Windows `THREAD_PRIORITY_BELOW_NORMAL`), below the frame thread and above the loader's nice 19 / `LOWEST`. Panics in a piece are caught, the caller raises the first once every piece is done, and the pool goes on. Results are unchanged at 1, 4 and all threads. **Medians of the 3 interleaved runs:** default walking **8.04 + 8.27 ms** (-4.7% / -3.6%), process CPU 9.79 s; default boost **30.09 + 30.31 ms** (-15.7% / -15.6%), process CPU 36.24 s; low-end walking **6.16 + 6.27 ms** (-14.1% / -13.6%), process CPU 7.42 s; low-end boost **21.25 + 21.42 ms** (-6.7% / -6.7%), process CPU 25.60 s. Per-thread samples now persist: in the first pair, default walking caller 3.15 s plus 11 `mach-worker` threads at 0.55 to 0.62 s each; default boost caller 4.05 s plus 11 workers at 2.80 to 3.03 s each; low-end walking caller 4.28 s plus 3 workers at 1.27 to 1.32 s each; low-end boost caller 8.97 s plus 3 workers at 5.59 to 5.64 s each. **The boost saving is larger than #359's 60 µs a thread start:** a boosted ground fill starts 10 helper threads a side a tick (20 a loop tick, 12,000 over the 10 s), which at 60 µs is only 0.72 s of the 6.74 s process-CPU saving; the rest is thread create/join and cold helper stacks/caches under the loaded box, not separated further. A test counts `/proc/self/task` and `gettid()` across 40 ground fills (none started after the pool's first call; fails on the old scoped code), a unit test records the thread ids inside 100 rounds of every helper, a subprocess test runs `BHAYANAK_PROFILE=low-end` and counts the 3 started workers, a scheduling test holds every worker in a long call and shows a short call still gets a helper, that a newer bulk job does not pull workers off a preferred tick call, and that a bulk worker does not fall back to an older job when a newer one is full; `sim`'s 1/4/all-thread hash tests and goldens are unchanged | 4 threads: 3 workers, counted in the subprocess test; boost still 49.3 m/s with no corrections (the same base and head); walk and boost medians above. 1 or 2 threads: 0 or 1 worker (none for 1), the caller does the pieces inline, same results | 12 threads: 11 workers, the ceiling uses all bulk threads through the pieces; the pool is sized from the profile, so a 16- or 32-thread machine gets 15 or 31. The 4090 `needs-stream-bench` run has to say that the helpers at intermediate priority give the loader no lag |
Rows 1 to 3 are what the owner saw: the load, and the look-dev's shot build.

The 4090 PC (16 threads) measured this branch (56a26fb) against `main` (89273fd), back to back, default profile, all gates passing, two runs: Guard 16.0 s to 8.4 s; the map at launch 15.5 to 16.0 s to 6.8 s cold and 0.09 to 0.12 s from the cache; time to control 1.10 s to 1.10 and 1.14 s; scene lag d0 max 1.49 to 1.46 to 1.52; frame time p99 9.78 ms to 9.62 to 10.4 ms; fill 119 s to 120 s; `resident_peak_mib` 8508 to 8607 to 8377 to 8850. `map-build`: 6.50 s cold on 16 threads, 23.1 s cold on 4 pinned threads, 81 ms from the cache, the same hash. During the load 15 threads ran at about 40% and one, the scene thread (follow-up 1 below), at 100%. The low-end profile (pinned to CPUs 0 to 3, bias 1.35) completed with no holes, over its soft-miss and time-to-control gates (108 frames, 2.25 s; #230 sets those), and its `resident_peak_mib` of 4941 to 5228 was over the 5 GiB: the memory model of item 8 was recalibrated from it (see the checklist below).

## Time to control and the fill, profiled (#269)

The bench's time to control is the load (`load` in `bins/client/src/main.rs`): the spawn ring, the
Guard's visible part and the scene, before the first frame. The scene thread does not run until
it ends. The profile is `a_full_size_cold_start_with_no_gpu_reports_the_cpu_of_the_load_and_the_fill`
(`bins/client/src/bench/realtime.rs`, ignored, Linux: the full-size cold start with no GPU, the
process's CPU sampled every 100 ms from `/proc/self/task/*/stat`, by window and by thread name).
On the dev box (Ryzen 7 5700G, 8 threads, shared with other agents, load average about 7, so
**each figure is one run of three or more with 10% or more between them**):

| | Before | After |
| --- | --- | --- |
| Time to control (the load) | 1.77, 1.87, 1.88 s | 1.41, 1.47, 1.53 s |
| of it the spawn ring (1.1 million bricks) | 0.85, 0.88, 0.93 s | 0.81, 0.85, 0.90 s |
| of it the rest | 0.92 to 1.00 s, serial | 0.60 to 0.63 s |
| Cores used in the second after the ring | 1.8 (one thread at 0.86) | 3.1 then 5.2 |

The two runs side by side, one after the other on the same quieter box (the last of each): before
(`main`, 9b349e8) load 1.86 s (ring 0.91 + 0.95), 1.7 cores in the second after the ring; after,
load **1.32 s** (ring 0.72 + 0.60), 3.6 then 5.9 cores. (The "after" runs of the first table and
this one had the parallel plan below in them, which does not run before the load ends.)

**What bounds the time to control is not the scene thread (it is not running) and not the ring's
parallelism (`par_bricks` already uses every thread: 8 threads over 0.5 s, 6.3 cores): it is about 0.9 s of
serial setup in `load` after the ring** (the table of the ring's bricks growing, the pyramid's
`build_lod`, writing the scene's 813 MiB of buffers), which the fixes above cut to 0.6 s. The ring
itself is 0.7 s of generation (`region_bricks`) and 0.1 s of inserts. The 4090's 30 threads make the
ring's part smaller and the serial part more of the whole, so this is where the remaining time is.

**What bounds the fill is the scene thread on its one core while the loader's workers wait for it**
(one thread at 0.99 of a core from 12 s to 120 s with the others under half a core). The #242
slope stays generation work, about 1.1 million bricks divided by the threads.

**The parallel plan of `Selection::arrived` that was tried here did not help and was reverted.**
The decisions (`decide`, 43 s of the fill) were made on `bulk_threads()` in pieces of 8 bricks and the
tree changed on the scene thread in order (the same tree at 1, 4 and all threads). On the dev box the
fill did not measurably improve (a batch is about 70 bricks, a call 1.2 to 1.8 ms where one thread
takes about 1 ms; the threads cost 70 to 350 µs to start and start with no `remembered` answers, so
the source was asked about twice as often, 4 604 against 2 312 asks for 244 parents). **On the 4090**
(`client bench --streaming --real-time`, median of 3, `main` 9b349e8 against the PR at e77e2a1):

| | `main` | the plan |
| --- | --- | --- |
| time to control | 1.14 s | 1.00 s (this is the load's setup above, not the plan) |
| Guard complete | 8.66 s | 8.68 s |
| fill | 120.0 s | 114.5 s |
| `pack_arrive` total | 103.9 s | 101.9 s |
| frame_cpu p99, worst path | 6.25 ms | 7.56 ms (the gate is 8.0) |
| frame_cpu p99, sea-level crossing | 3.27 to 3.58 ms | 6.94 to 7.56 ms, in all 3 runs |
| frame_cpu p99, flights at 2 m and 50 m, vertical take-off | | each +0.5 to 1.5 ms |
| time to control with `--gen-extra-us` 25 and 50, `--peak-m 8000 --trench-m 4000` | 3.58 s and 5.83 s (b08d5ca) | 3.39 s and 5.85 s |

No gain in the fill or in the sweep's slope, and a frame thread that is slower in every path
that was measured: the threads that plan compete with the frame thread for cores. **If arrival
planning is made parallel again, it has to run on `bulk_threads()` (the one tried did, at lowered
priority) and must not raise the frame thread's p99** (the worst path 6.25 ms on `main`, the gate 8.0). The sea-level
crossing's p99 doubling is also the thing to look at in `make_room`'s threaded `extended` (a rebuild
calls it), which stayed.

## The scene thread on `flight at 2 m`, and the answers every thread shares (#309)

At the default relief the 4090 missed 64 frames of `flight at 2 m` (9 lag side, 55 loader side) and
182 on the low-end profile (all loader side). The scene thread is the loader's one consumer
(ADR 0006), so a soft miss on the loader side is the scene thread falling behind the take-in.
Profile: `a_full_size_flight_at_2_m_with_no_gpu_reports_the_cpu_by_thread`
(`bins/client/src/bench/realtime.rs`, ignored, Linux; the full-size run with no GPU at the
`Spawn` of the 12 km column, `PATHS="flight at 2 m"`, the process's threads sampled from
`/proc/self/task/*/stat`, the scene thread's phases timed with `CLOCK_THREAD_CPUTIME_ID`, 1.9 µs a
probe, which is why those figures are not in the tree). **The dev box (8 threads) was shared with
other agents the whole time, at a load of 8 to 50: a run's miss count says who else was running as
much as what the code does (a build with the memo gave 15 misses on a quiet box and 403 on a loaded one), so
the CPU per call is the figure to read, and the 4090 decides.**

Where the scene thread's CPU went in 10 s of the flight (one run each, quiet box, the table's
shares are what carries over to other runs): `Selection::update` (the follow) 3.9 s,
`relook_some` (the reband) 3.5 s, `arrived` 1.7 s, and under `show_diff` 3.7 s for 1 598 arrivals
(2.3 ms each): `apply`'s repack of a region 2.8 s (75%), `sync_header` 0.57 s (15%), `take_patch`
0.17 s. The scene thread was at 86% of a core: it is the bottleneck, and it is one thread.

What `MAX_AHEAD` does (jobs the loader may be ahead of the take-in, 512): 128, 512 and 2 048 gave
20, 15 and 361 misses at the default profile and 393, 445 and 423 on the low-end profile (one run
each, with the memo below, on a shared box), so the knob does not explain the misses; it is a symptom (a longer queue is more bricks generated that the scene
thread is not yet ready to take) and is not changed.

What changed:

- **`brick_store::Memoized`** (`crates/brick-store/src/memo.rs`): the source's `solid_below` and
  `air_below` are pure functions of the brick, and every thread asked them again (the store's
  `remembered` was one thread's, for `solid_below` only; a plan on fresh threads asked twice as
  often, follow-up 1). Only these two are remembered: `brick` and `guard_cell` are passed to the
  source, and `clusters_near` is not remembered (it is a method of the crystal generator in `planet-gen`,
  not of the source's trait). They are one direct-mapped table of 64 shards, each behind a mutex that **no thread waits for** (`try_lock`: a taken shard is a miss, the answer is worked out and not kept; the loader's workers run at the lowest priority and a preempted one holding a shard would hold up the frame thread or the scene thread, #309 review), with 2^16
  slots a thread of the machine (`slots_for(machine::threads())`, 16 bytes a slot) between a floor
  of 2^18 slots (4 MiB; a 4-thread machine is at it) and a ceiling of 2^21 (32 MiB; 32 threads),
  allocated on first use. The table is a cache of pure functions, so a hit changes no answer (a test
  holds the memo to the source) and the goldens and the determinism hashes are unchanged. It hit 43%
  of the queries of the flight (645 k of 1.5 million) and `decide` went from 12.6 to 9.3 µs a call.
  **Sizing** (`flight at 2 m`, the full-size no-GPU run on 8 threads, the table's total slots set
  to 2^17, 2^19 and 2^21, which is 2^14, 2^16 and 2^18 a thread; hits over queries, one run each):
  in the flight alone 40.8%, 40.1% and 42.7% (about 1.2 million queries in each); in the whole run
  with the cold start (89.6 million queries) 49.4%, 53.4% and 54.6%. The flight asks each brick a
  few times and the same bricks do not come back after the camera has passed, so a larger table
  gains nothing there, and in the cold start 2^16 a thread gets 4 of the 5.2 points that 2^18 does
  at a quarter of the memory (8 MiB against 32). The size stays at 2^16 a thread, with the floor
  and the ceiling: the evidence does not support more, and 2^14 loses 4 points of the cold start.
- **One walk of the stuck set** in `Selection::nearest_stuck_in_full` (it walked it twice).
- **The bench reports its ground** (`streaming_real_time.runs[].ground`, schema 39): at the default
  relief the full-size Planet's Spawn is re-picked for the stretched map (toward
  (0.4066, -0.3235, -0.8544) in face 5, texel [452, 551], 65 m, roughness 0.82, crystal country;
  `flight at 2 m` is 76% crystal country, roughness 0.82), and the report says it, so that a number
  is read against its ground. (The test that a stretched relief moves the Spawn uses the test map,
  where seed 12 is the one that moves at 12 km; its texel is not the full-size one.)
- **The Edit's ghost no longer makes its bricks on the frame thread** (`Predictor::warm_for`,
  called by `World::show_ghost_at` when the scene worker exists). The largest Edit at the Spawn
  reads about 700 level-0 bricks the store does not hold, which the generator makes at about 40 µs a
  brick: 13 to 18 ms on the frame thread, against the real-thread test's 10 ms. There are two
  paths, with different thresholds:
  - `warm_for` (the ghost, with a scene worker) starts at **64 bricks that the store would
    generate** (those it reads as air without generating are not counted, `BrickStore::unheld_is_made`).
    One thread, kept for the life of the `Predictor`, makes them with the store's *source* and **holds
    no lock on the store** (a look at which bricks to make, under one short read guard on the
    frame thread, is all that touches it: a worker preempted while it held the read lock kept the
    scene thread's write waiting, and the frame thread's read behind that, #309 review). The thread
    makes a job on `bulk_threads()` in fixed pieces of 8 (`machine::par_map`), **below the frame
    thread's priority and above the loader's** (`machine::lower_worker_priority`), one job at a
    time; a call for another aim while one
    is made waits for it. **The bricks of every job are kept in the cache whatever aim it was for**
    (the cache is valid for any coordinate), so an aim that moves a little finds most of what the
    last one made; and `take_warmed` says which aim the last job was for, so that an aim that
    moves on faster than a job still gets a ghost, of where it was, and keeps the last ghost until
    one is made (the sweep of a large Brush shows a ghost at every frame:
    `the_ghost_stays_up_while_the_aim_sweeps_and_is_for_the_aim_when_it_rests`). `GHOST_BACKOFF`
    is back: after a ghost is made a new job is not started for 8 times the time from the ask to
    the ghost (the bricks' time included).
  - `Reads::prefetch` (the plan of a click, and of the ghost with no scene worker) starts at **16
    bricks**, in pieces of 4 on `bulk_threads()` at the frame thread's own priority, because the
    frame thread waits for it; the frame thread is one of the threads (`machine::par_map_joined`),
    so that it makes the pieces that the others are late to take instead of idling at the join. It gave 4.7 to 5.5 ms on 8 CPUs and 12 to 18 ms on 4 for the ghost,
    which is why the ghost no longer waits for it.

  A brick is what the store reads whichever thread makes it, so the plan is the one the serial
  path makes (a test holds the plan and the cache equal with and without the warming; the
  prefetch's own test holds them equal at 1, 4 and all threads).
  The real-thread test on the dev box (8 CPUs, loaded to 11 to 15 by other agents), 6 interleaved
  runs of `main`, of the PR before the fix of the store's lock (dabece0) and of that fix (7e8416f): the worst read of the
  store 0.6 / 13.0 / 0.9 / 9.2 / 0.8 / 0.8 ms on `main` (2 of 6 over its 2 ms), 4.0 / 0.7 / 1.2 / 0.6 /
  0.7 / 1.0 on the PR before, and 0.7 / 0.9 / 12.0 / 0.8 / 0.8 / 0.6 here. The outliers are on all
  three at the same loads (a thread woken under that load waits a time slice), so the figure is read
  at a quiet box.

**The click under heavy load (#309 review, dev box, 8 CPUs).** The real-thread test's click median
(limit 5.0 ms) on `main`, on the PR before this fix (bfd5c65) and with it, interleaved, 8 rounds
each, with 16 busy-loop processes (`while :; do :; done`, started and killed by the script, PIDs
kept) on top of the other agents' load (the box at 11 to 40 during the runs; a ghost made after a
click is 10 to 50 ms and the test fails on every run, as it is not built for this load): click
median in ms, main 6.69 / 2.83 / 13.59 / 14.20 / 6.89 / 5.53 / 3.31 / 2.77 (median 6.1), before
14.66 / 19.19 / 6.17 / 18.58 / 9.74 / 13.77 / 6.70 / 8.43 (11.8), after 10.67 / 14.08 / 29.21 /
12.68 / 4.00 / 9.34 / 9.92 / 8.06 (10.3). **The gap to `main` at this load is not closed, and the
runs do not say it is the memo.** The frame thread's plan in a click, read from
`/proc/thread-self/schedstat` (CPU, run delay; the rest of the wall is blocked), summed over the 8
clicks, 6 rounds each at 12 busy loops, before / after: wall 46.0 / 29.8, 65.8 / 67.2, 45.6 / 64.7,
42.7 / 46.0, 69.3 / 42.2, 76.0 / 80.7 ms; **blocked** 14.1 / 9.0, 18.6 / 24.5, 10.7 / 10.1, 11.8 /
10.7, 20.6 / 7.3, 14.3 / 8.3 ms (median 14.2 before, 9.9 after); CPU 16 to 24 ms either way; run
delay 4 to 51 ms. A variant that took the shards with `try_lock` alone (before the change to
the prefetch) had the same blocked time as the mutex (8.5 / 8.5, 17.0 / 5.6, 41.0 / 40.6 ms, mutex
/ `try_lock`): the memo's locks are not what the frame thread waits for; what it waits for is the
join of the prefetch's threads, and a thread of the 7 that is not given a core for a time slice
(which at a load of 3 to 4 times the cores is milliseconds) holds it. A serial prefetch removed
the blocked time (1 to 7 ms) and added the same in run delay (12 to 75 ms) and CPU (20 to 25 ms):
no better in the click median (13.96 / 12.68 / 10.44 / 4.77 / 10.10 / 9.39 ms against 10.65 / 16.44 /
8.11 / 12.93 / 15.58 / 12.71 for the prefetch on threads, 6 rounds at 16 busy loops). `main`'s
plan in the clicks after the first is 1 to 3.5 ms of CPU where the cache has what the last Edit read;
the PR's is the same CPU, and a few ms more where the thread join is. Both changes are kept (no
thread waits for a lock of the memo, which cannot be worse; the frame thread makes pieces itself,
which cut the blocked time by about a third at the median and the click median by about 1.5 ms,
inside the noise) and **the remaining difference at a load of 3 to 4 times the cores is not
reduced**: at a load of about 9 on 8 CPUs the PR was 0.2 to 0.4 ms above `main`. A click whose
ghost is up does not prefetch (its bricks are in the cache: `missing=0`); the test hides the ghost
before each click, which is what makes it the worst case.

**Run delay, low-end `flight at 2 m` (#309 review).** `taskset -c 0-3`,
`BHAYANAK_PROFILE=low-end`, the full-size no-GPU run, two runs, the box at a load of 10 to 11
(other agents' threads share these 4 CPUs). The test now prints, for each thread name, the run
delay (the second field of `/proc/PID/task/TID/schedstat`: the time the thread was runnable and
waiting for a core) next to its CPU. Over the 10.1 s of the flight, run 1 / run 2: **the scene
thread** 8.48 / 8.34 s of CPU (84 / 83%) and 0.34 / 0.49 s of run delay (3 / 5%), so it is
87 / 88% on a core or waiting for one, and the other 12 to 13% it is neither (blocked, for the
loader's results or a lock); **the one loader worker** 5.90 / 5.34 s of CPU (59 / 53%), run delay
0.87 / 2.22 s (9 / 22%), and `loader_held_back_s` 3.2 / 2.5 s (32 / 25%): 59 + 9 + 32 = 100% and
53 + 22 + 25 = 100%. So the loader worker's idle time is `MAX_AHEAD` holding it back (the scene
thread is behind) and, for 9 to 22%, waiting for a core, not waiting for the scene thread for
work; the scene thread is not waiting for a core for more than 3 to 5% of the time. The floor on
this profile is the scene thread's own CPU (83 to 84%, with `follow` and `reband` 8.0 to 8.7 s of
it); soft misses 476 / 478 (loader side 428 / 455). Run delay includes the other agents' load on
these CPUs, so the loader's 9 to 22% is an upper bound of what the 4 CPUs of a quiet machine
would cost it.

**The low-end floor, and what is not done.** `--profile low-end` (4 threads: `taskset -c 0-3`,
`BHAYANAK_PROFILE=low-end`; one loader worker) on the full-size no-GPU `flight at 2 m`, two runs
(the box at a load of 15 and of 10.6): 466 and 449 frames with a soft miss (466 loader side; 439
loader side and 10 lag side), the scene thread at **95% and 99% of one core** (9.55 s and 9.90 s of CPU in 10 s), the one
loader worker at 58% and 71%, `loader_held_back_s` 0.6 and 2.0 (`MAX_AHEAD` holds the loader back
for little of the time here, so it is not the limit), the loader's queue mean 6.4 k and 4.9 k. The
scene thread's phases, in ms of the 10 s: follow 4 556 / 4 481, reband 3 953 / 3 738, pack 944 /
1 272 (of which `arrive` 664 / 953), upload 257 / 217. **So the floor on this box is the scene
thread itself: it is one thread, and `follow` (`Selection::update`) and `reband` (`relook_some`)
are 8.2 to 8.5 s of the 9.9; zero soft misses on the low-end profile is not reached, and the
dev box's misses (about 450) are what a saturated scene thread leaves, on a shared box.** What
would remove the rest: `follow` and `reband` off the one thread (a plan on `bulk_threads()` and an
apply, which is what #269 tried for `decide` and the 4090 did not reward), or fewer bricks to
follow at 2 m on that profile (ADR 0009's speed curve, which is the owner's decision). It is the
owner's to choose; the 4090 low-end run decides whether the floor there is the same.

The **write amplification of `show_diff`** (a region the scene thread changes by a brick has all
its bricks written to a new run, `write_run`) is real and measured, and it is not the floor. In
the flight at the default profile (one run): 49 398 runs written for 7.1 million words of new or
changed bricks, 123.7 million words copied, 17 times as many (about 495 MB over the 10 s, 2 500
words a run). The free list is already blocked and does not search long (`Pool`, a test holds its
placement to a linear first fit). `pack`'s `arrive`, where it lives, is 0.80 s of the scene
thread's 7 s at the default profile and 0.66 to 0.95 s of its 9.6 to 9.9 s on low-end: **removing
it altogether would give 7 to 12% of the scene thread, not the margin.** A bounded fix is not at
hand: the order of a region's bricks in memory (the mask's order, for the rays' coherence, the
module docs) is what makes the whole run be written again, and keeping it with a slack at the end
of a run, or appending, changes the layout the GPU reads, which the dev box has no GPU to measure.
Writing only the touched bricks (a lookup of only those) was tried and gained nothing. The follow-up
for the owner: `follow` and `reband` first (8.2 to 8.5 s), and the layout of a region's run second (0.7 s).

## The speed ramp from the machine (#312)

ADR 0009's ramp ended at 3 levels on every machine; on the low end the scene thread (follow and
reband 8.2 to 8.5 s of its 9.9 s, #309's entries above) could not keep up with a flight at 50 m/s,
and the owner chose "curve from the machine" (2026-12-02). `render::lod::most_depth_for(threads)` is
a depth between `LOW_END_DEPTH` at 4 threads and under (the low-end reference) and 3 at 16 and over
(the 4090 PC: its curve, bands and goldens are unchanged), a line in the doublings of the threads in
half levels. **`LOW_END_DEPTH` is 3 as built** (see the 4090's sweep below: the dev box's 5 did not
hold on the 4090), so the curve is flat today and the mechanism is what is kept; `--profile low-end` is the floor on any machine. The stepped run has
the ceiling's curve always. `BHAYANAK_SPEED_DEPTH` sets another depth for a fit and the report's
`machine.profile.speed_ramp_depth` (schema 41) says which one ran. Tests: the floor, the ceiling,
the steps and the order at 1 to 64 threads, a deeper ramp's bands in order, and the environment's
override (`render::lod`); the stepped counts' committed hash on a 4-thread profile.

**Measured** (dev box: 8 CPUs allowed, the process pinned to 4 of them with `taskset`,
`BHAYANAK_PROFILE=low-end`, `a_full_size_run_with_no_gpu_reports_what_the_scene_thread_did`, one run
each, the same base binary with the test-only `SPEED_DEPTH` set (since replaced by `BHAYANAK_SPEED_DEPTH`, which the printed depth follows); the box is shared with other agents and its load
moves every count, so the 1-minute load at the start is in the table and the runs at a load of 30 to
45 (depth 4.5, 5 and 5.5: 170, 483 and 379 frames; and 183 at 5.5 at 32) are left out). The flight at 50 m, the take-off,
the turn, the sea-level crossing and the held path had 0 camera misses and 0 holes in every run. Camera
misses are of `flight at 2 m`, frames under the camera, split into lag side and loader side; the
settle is the stop's, in seconds (reband + fill).

| Depth | Load at start | Camera misses (lag / loader) | Scene thread follow / pack / reband, ms | Settle, s |
| --- | --- | --- | --- | --- |
| 3 (before) | 9.6 | 311 (11 / 300) | 4 838 / 923 / 3 622 | 50.8 (11.6 + 39.2) |
| 3 | 1.7 | 122 (2 / 120) | 4 091 / 1 578 / 3 901 | 65.6 (12.0 + 53.6) |
| 3 | 6.0 | 62 (0 / 62) | 3 846 / 1 871 / 3 795 | 31.1 (6.7 + 24.4) |
| 3.5 | 3.4 | 102 (7 / 95) | 3 491 / 1 637 / 3 836 | 36.6 (10.1 + 26.5) |
| 4 | 7.3 | 421 (26 / 395) | 4 376 / 1 045 / 4 148 | 46.0 (22.9 + 23.0) |
| 4 | 3.2 | 151 (9 / 142) | 3 076 / 1 326 / 3 879 | 37.9 |
| 4.5 | 3.4 | 155 (14 / 141) | 2 947 / 1 126 / 4 073 | 38.3 (20.5 + 17.8) |
| 5 | 8.5 | 159 (32 / 127) | 2 660 / 850 / 3 990 | 46.2 (10.4 + 35.8) |
| 5 | 10.7 | 140 (48 / 92) | 2 759 / 782 / 4 071 | 39.6 (21.2 + 18.4) |
| 5 | 3.2 | 120 (28 / 92) | 2 591 / 701 / 3 928 | 38.5 (20.3 + 18.2) |
| 5 (then the machine's depth) | 5.6 | 141 (48 / 93) | 2 775 / 744 / 4 060 | 39.2 (20.7 + 18.5) |
| 5.5 | 3.4 | 207 (93 / 114) | 2 456 / 530 / 3 910 | 39.0 |
| 6 | 11.9 | 204 (200 / 4) | 4 095 / 575 / 4 818 | 70.2 (12.4 + 57.8) |

**Re-check on main after #292 (generator 12, `ba0b329`), a quiet box (load 3 to 4), same method:** depth 3 85 camera misses (2 / 83), settle 33.6 s (7.8 + 25.8); depth 5 141 (30 / 111), settle 42.4 s (23.3 + 19.0). Other paths 0 and holes 0 in both. The same shape as before the rebase: on a quiet box 5 is not better than 3 (the spread of the quiet runs at 3 was 62 to 122); the case for 5 is the loaded one (311 at 3, 140 to 159 at 5), and the 4090's sweep decides. (The r3 run's `speed ramp ends at 5` line printed the machine's depth: the test-only `SPEED_DEPTH` that set 3 for it was not read by the print. That knob is gone and the print follows `BHAYANAK_SPEED_DEPTH`.)

What it says: **the follow shortens with the depth** (4.8 s at 3, 2.5 to 2.9 s at 5), but **the camera
misses do not fall with it on a quiet box** (62 and 122 at 3, 120 at 5, 151 to 207 between and
beyond), and **fall to under half on a loaded one** (311 at 3, 140 to 159 at 5), which is the low-end
CPU's case: the scene thread there has half a core. At 5 the loader's queue is empty (mean 75, against
3 200 at 3) and the late misses of depth 3 (seconds 7 and 8 of the flight, the loader's one worker at
100%) are gone; early ones come in their place, in seconds 1 to 5, **while the scene thread's reband is
at 70% of its time** (`reband` 670 to 760 ms in each of those seconds, the nodes of the change listed
and parked, `Selection::park_relook`, so those under the camera cannot split until the relook reaches
them) and are gone when the reband ends. At 5.5 and 6 the lag side is most of the misses (level 0 is
within 1.6 m of the camera at 6, the scene a frame or two behind it). **Zero is not reached on this box
at any depth.** The dev box suggested 5 as the depth that is within the spread of 3 on a quiet box and half
of it on a loaded one. The settle is not longer with the depth (3: 31 to 66 s, 5: 38 to 46 s, `fill_s`
being the loader's one worker).

**Follow-up (#312 review, for #230): the line between 4 and 16 threads is unmeasured.** Only the two ends are fitted (the dev box's 4 threads; the 4090's 16 and over keep the old curve); 8 threads getting 4 levels is interpolation. And the thread count stands in for two different things: the loader's capacity (workers: `machine::loader_workers()`) and the scene thread's speed (one thread whatever the count, and its clock is not the count's). The candidate is an adaptive curve, driven by how the scene thread keeps up (its follow and reband time against the frame's, or the camera misses it is causing), which needs no machine table; it belongs with #230. The owner accepts the line for now. The relook's order is #351.

**The 4090's sweep (2026-12-10, head `2a91e06`, `--profile low-end`, real-time streaming, depth set with `BHAYANAK_SPEED_DEPTH`), and what it decided.**

| Depth (`BHAYANAK_SPEED_DEPTH`) | `flight at 2 m` camera soft-miss frames, 4090, `--profile low-end` |
| --- | --- |
| 3 | 62 to 66 |
| 4 | 85 to 123 |
| 5 | 72 to 80 |
| 6 | not run: the trend ruled it out |

Default profile, same head (`2a91e06`): exit 0, every gate within, `speed_ramp_depth` 3.0.

The 4090 reverses the dev box's reading: on the 4090's low-end run **depth 3 is the best measured**, and 4 and 5 are worse (a deeper ramp costs the relook of a change of depth more than it saves the loader). So `LOW_END_DEPTH` is 3 (the floor equals the ceiling), the dev box's 5 is not used, and the dev box's no-GPU run is a poor proxy for this choice (it cannot tell the scene thread's relook from the loader's). Depth 6 was not run. Zero is not reached at any depth; the follow-up is the relook's order (#351). Perf is recorded, not gating (owner, 2026-12-10).

**For the owner, not done:** the relook of a change of depth parks the split nodes nearest the
camera last (coarsest first), which is what the 2 m flight's early misses at depth 4 and over look
like; fixing it is the scene thread's relook order and not the curve.

**What the 4090 has to report** (the low-end run, the full-size real-time run): see the PR's list of
commands, and `streaming_real_time.gates.over`, `camera_soft_miss_frames` per flight, `settle_s`
(limit 55) and `machine.profile.speed_ramp_depth`.

## The water side table (#366)

The generator's per-brick water entry (`docs/water.md`, ADR 0014): 4 bytes, one word of the brick's record in the scene, a table beside the bricks in the store. Measured on the dev box (Ryzen 7 5700G, 8 threads, no GPU), the full-size Planet (2048 texels a face, 320 km), the tall relief.

- **What an entry costs.** In the scene, **4 bytes**: one word at the end of a mixed brick's record (the header's bit 31 says it is there). A brick of one Material that has an entry is packed as a mixed brick, **35 words (140 bytes)**: only a brick that has an entry and is drawn pays it, which is the all-water brick with air above. In the store, **16 bytes** (a brick coordinate and the entry) in a hash table, so about 18 to 36 bytes with the table's own room.
- **How many.** The 20 m spawn ring has none at the Spawn (a meadow, no water). Round **a river** (the middle of the big rivers, drainage 160): 27 101 entries of 1 462 015 bricks in the ring (1.9 percent). Round **a lake** (the middle of the lakes): about 46 600 of the ring's 1.1 million (4.1 percent), after the depth rule below; **421 000 (36 percent) before it**, because the depths of a lake are bricks of water alone. The Guard (levels 13 to 18, 330 824 bricks) has 1 098 entries: 17 KiB. At the first Guard level the client could have chosen, level 11, 48 020 of 15.5 million bricks.
- **The totals.** At the lake's ring, if every entry were drawn, 25 293 are bricks of water alone (35 words) and 21 297 are mixed (1 word): **3.5 MiB of the scene at the very worst**, and 1.8 MiB at the river. Drawn bricks are the surface's and the shore's, a fraction of it. The store's table at the lake is under 2 MiB. Against the memory floor (scene peak under 512 MiB, about 500 MiB today, the last full-size runs 465 to 467 MiB), the worst case is under 1 percent. **The 4090's `streaming_real_time` `scene_used_peak_mib` is the figure that confirms it** (the PR asks for it).
- **The depth rule.** A brick of water alone more than three brick widths under a lake's surface has no entry (`LAKE_DEPTH_BRICKS`): water on water stays buried under ticket 3a (the reach un-buries the bed, to the tier's D, not water bricks), and ticket 3b's ray needs only the surface brick's entry. The planet-gen test checks that no brick without an entry has a face open to air. Owner accepted three widths (orchestrator, 2026-12-10). It takes the lake ring's entries from 421 334 to about 46 600.
- **What it costs the generator** (`gen_cost`, one thread, 3 runs, median µs a brick; the brick's own cost is unchanged, `Planet::brick` is not touched, and the "after" is the same code on a quiet box, so the differences are noise): spawn ring 4.32 before, 4.11 after; range 7.92, 5.62; coast 8.43, 7.99; river 17.10, 16.54; border 9.14, 9.04; steep 31.79, 31.99. **The entry adds** 0.003 µs a brick over the spawn ring's bricks (it finds no water and returns), 0.014 µs a brick over the river's ring (about **0.75 µs for each of the 27 101 bricks that have one**, the near scan being the one that made the brick: `Near::build` is run again for these bricks, and a thread keeps the last few). Gated: the spawn ring stays at 4.11 to 4.32 µs a brick, within #247's budget.
- **It is made on the threads that make the brick.** The loader's workers (`children_water`, `guard_water`), `crust_around` (`par_map` in pieces of 512) and the client's Guard (`par_map` in pieces of 256). The entries are the same at 1, 4 and all threads (`planet::water`'s test, hash pinned `0x5049_4208_dba0_9680`).
- **Bench cases (built).** `client bench --water` times the Primary frame from a river, a lake shore, a sea shore and a fall, with every pass's time and the side table's entries and bytes at the place; ticket 3b's `water` pass appears in it by itself. The 4090's numbers are the before-numbers of 3a and ticket 2 (a run is in the PR's commands).
- **Not made yet (follow-ups).** (1) A debug view of the flow and the fall flag is not built (a new shading mode in the tracer, not small): the probe (`trace_rays`) reads the entry exactly, which is what the tests need. It can come with ticket 2, which is the first to read the flow. (2) The entries of the loader's coarse bricks are made on the workers, one scan of the near rivers for each; if the cost shows on the 4090's real-time run, the memo (`Memoized`) can hold the scan for a brick's eight children.

## Not fixed: what is not cheap, and what it measured

For the owner. None is filed (the ticket said to list them).

1. **`Selection::arrived` and `Scene::arrive` are serial on the scene thread** (row 7). Of the
   scene thread's 130 to 160 s in a full-size fill on the dev box: about 43 s the decisions
   (`decide`), 12 s `revisit_whole_as`, 18 s the recheck of the neighbours, **48 to 54 s `show_diff`**
   (`sync_header` about 15 s, `write_region` 14.5 s, the rest read and encode), 30 s `publish`.
   **The parallel plan was tried and reverted** (the table above: no gain on the 4090, the frame
   thread's p99 up 0.5 to 3.9 ms). What would take the work off the core without that cost: a pool
   of threads that lives between batches (`unsafe` for the borrow, which the workspace has only in
   `priority.rs`, or the store and tree behind `Arc`), planning the next batch while the tree takes
   the last (the tree split from the plan, a larger change to ADR 0006), (the per-process cache of
   the source's answers instead of the per-thread `remembered` is done, #309, below), and `show_diff` per region on threads (it writes into the shared buffers, so it is a
   plan and an apply too). A look at the neighbours on threads was also tried and dropped: 5% of
   the calls reached 2 048 bricks. A round of 4 000 instead of 400 took the fill from 110 s to
   92.65 s (the part of `arrive` that grows with the number of rounds falls) but it changes the
   order the bricks are loaded in, which the look-dev's stills depend on, so it is not done.
2. **The adapter's video memory is not read.** (Done in #646, see the end.) `wgpu` does not expose it. `Profile::video_memory`
   is only what `--video-memory-mib` or the low-end profile's 4 GiB says; `Profile::scene_budget`
   and the clouds' budget use it when it is known, but the default profile has `None` until a read
   through the adapter's raw handle (Vulkan's memory heaps, DXGI's `QueryVideoMemoryInfo`) is
   added. The low-end profile's 4 GB figure is now the scene budget's floor when it is known.
3. **The frame-time budgets are fixed and were measured on the 4090 only:** `UPLOAD_BUDGET` (8 MiB
   and 2 048 writes a frame, `scene_worker.rs:113`), `hw::BUILD_BUDGET` (1 << 18 boxes of BLASes a
   frame, `hw.rs:102`) and `batch::BATCH_BUDGET_MS` (12 ms of the 16.7, `batch.rs:39`). They bound a
   frame's CPU or GPU time and not a resource, so a faster machine can only go under them, but a
   much slower one has no smaller figure. Scaling them needs measurements on the low-end GPU and
   on the 4090, and #230 owns the quality a faster GPU buys. They are not touched, which is why the
   PR has no `needs-benchmark` label: no GPU timing changes.
4. **`MAX_AHEAD = 512`** (`loader.rs:60`): the jobs the workers may run ahead of the frame thread's
   taking in. It is 256 a worker on the low end's 2 workers and fewer a worker the more there are. It is
   not known to bind on either; it is a bound on the queue's age (ADR 0009), not on the CPU.
5. **`PLAN_CHUNK = 1 << 16`** (`select.rs:472`) is the size of a chunk of the scene's first plan,
   which runs a chunk ahead of putting the last in the tree: a fixed piece, as the rule asks, with
   a pipeline two deep whatever the machine.
6. **The simulation and the server** are one thread each: by design (ADR 0003: the tick is
   deterministic and in order). Not a defect under the rule, but a tick that grows past its time
   would be the first thing it finds.
7. **`prefetch-sim`** runs a thread per path or variant (`std::thread::scope`, `report.rs:260, 275,
   525`): bounded by the handful of paths, so a 32-thread machine uses a fraction of itself and a
   4-thread one oversubscribes a little. It is a tool for the developer's box and not on the path of
   anything slow measured here; a `machine::par_map` would do and is cheap.
8. **The load's remaining serial setup, about 0.6 s on the dev box:** the held tables' `reserve`
   (0.17 s), the server store's clone (0.05 s), the first selection and its packing (0.12 s), and
   the scene's `reserve`, horizon and margins (0.08 s). Each is made on one thread; a `reserve`
   that touches its pages in pieces is cheap and the next place to look if time to control is to
   go lower.

9. **The landform model's build is dear (#290):** plates (about 52 noise calls a texel) and shape
   are 16 of the 25 to 27 s of a cold full-size build on 8 threads (the old one was 12.5 to 14 s in
   all, 75 s of CPU against 136 to 165 s), and 22 to 23 s of the 36 to 37 s on the low end, with a
   peak of 788 MiB (365 MiB before). The map is cached after the first launch, so it is a cold
   start only. **Follow-up:** the prototype ran the model at 1024² a face and upsampled to 2048²,
   about 4× less work in those two stages (a saving of about 12 s on 8 threads and 17 s on the low
   end); it changes the coasts a little and so every golden, which is why #290 did not do it. The `Cell`s could also be released after the
   shape stage, which would lower the peak (not measured).

10. **The stream-power erosion scales 4.1 to 4.3 times, not 8 (#291, round 2):** the `stream` stage is
    2.4 s of the 22.6 s of a cold full-size build on 8 threads (10.0 s on 1: 4.1 times; amplify's
    20 steps, on equal terms, 10.3 s against 44.2 s: 4.3 times), at 545 to 745% of the 8 cores
    (round 1: 17.3 s of 38.5 s, 340 to 370%, 2.8 times, 16.9 s of system time). The parts, 1 thread
    / 8 threads, amplify's 20 steps: fill 14.5 / 3.0 s (4.9 times), receivers 4.8 / 1.05 s
    (4.6 times), levels 4.6 / 0.86 s, area 9.9 / 2.75 s (3.6 times), solve 10.1 / 2.6 s
    (3.9 times); round 1 was 17.4 / 4.1, 5.7 / 1.8, 6.7 / 3.1, 8.3 / 3.7 and 8.4 / 3.7 s. The levels
    pass is now the area pass's first round (it was 3.1 s), the step's
    arrays are allocated once and reset by `par_fill`, and the rounds run on a `machine::Crew`.
    **Corrected figures** (round 1 said): of 1 180 levels, 1 080 are small, but they hold about
    0.98 million texels a step, 1.27 s in all, not 4.2 million of the 11.3 million land texels.
    **Follow-up:** the area and solve rounds are memory-bound and keep a level's order; the basins of
    the river systems as the unit of work, and the basin graph's spanning tree in parallel
    (Borůvka), would take them further. A guess of 1.5 times on the stage, under 1 s of the cold
    build now; it is a cold start only (the map is cached), so we decide.
11. **The build's peak is 847 MiB (#291, round 2):** 837 to 847 MiB in the default mode, 787 MiB
    in amplify's, 786 MiB on 1 thread; round 1's was 874 MiB and the target 806 MiB. `route` drops its
    copy of the heights, the basin ids and the fill's arrays as it goes. The step's arrays are 572 MB
    held for the stage. **Follow-up:** the client's own run was measured by the review at about 100 MB
    above the build's peak; its cause is not traced here (the map is 352 MB at 14 bytes a texel and
    stays for the game), so it is the owner's to look at, and so is lowering the arrays of the stage.

12. **The Spawn moved with the map, each new Spawn cost more, and it now avoids water (#293):** the
    Spawn's first choice is the table's Meadow, Temperate forest and Lush valley rows
    (`SPAWN_BIOMES`, until #296), so it moves with every change of the Biomes. #291's Spawn was face 4
    texel [1520, 241] (65 m, rough 0.35, crystal country); the rebase onto #292 gave face 4 [303, 330]
    (72 m, a Meadow); the owner's review of the Biome choice (the moisture at 0.3 of the temperature,
    a snowline) gave face 5 texel [361, 180] (a Meadow, 46 m up, rough 0.55, **beside a river: every
    brick of its ring has water near**). **Why the ring cost more, per site** (`gen_cost` is per
    brick, so the number of bricks cannot raise it; the cost is the ground of the site; one thread, a
    quiet box, medians of 5 runs, back to back, the Spawn pinned with a scratch hook): main `ba0b329`,
    its own site [1520, 241]: **3.85 µs**; main at [303, 330]: 3.93; this PR's map at [1520, 241]:
    3.85; at [303, 330]: 4.30; at [361, 180] (1.32 million bricks): **7.49**, where every brick of the
    ring has a river or lake near it and the river set, which is all such bricks, pays 12 µs a brick.
    The scene's peak was the site's too, not the map's (one full-size no-GPU run each, back to back):
    pinned to #291's site **464 MiB** (2.91 million bricks, 167 bytes a brick; main's 493.5),
    unpinned at [303, 330] 573 MiB (3.34 million bricks, 179 bytes a brick; +94% at level 9), at
    [361, 180] 517 MiB.

    **The fix (owner, 2026-12-05): the Spawn avoids rivers.** Of the places that pass the first
    choice, those with a river or lake within reach of the ring (`Planet::water_in_reach`, the
    rivers' scan over the ring's square) are rejected; the first twelve that are left, in the
    order of the seeded tries (`SPAWN_CANDIDATES`), are weighed by `Texel::rough` and the least wins,
    the earliest of equals (fixed order and count, deterministic, ADR 0003). The client seed's Spawn
    is now **face 1 texel [1849, 61]**, direction (-0.6432, -0.5925, 0.4850), a Meadow, 36.5 m up,
    rough 59, with 0.0% of the ring's bricks near water. **Measured at the head** (`gen_cost`, one
    thread, 5 runs, back to back with main `ba0b329`, a load of 2.3 to 5): spawn ring **3.96 and 3.93
    µs a brick against main's 3.84** (1 136 977 bricks against 1 168 862; the budget is 3.79 and main
    is over it too; the scan is 0.27 µs a brick against 0.07), range 4.40 and 4.45 (4.87), coast 4.10
    and 4.09 (4.57), river set 11.98 and 12.10 (11.94). The ring is 3% over main and no longer 94%.
    **The scene's peak is still over the gate**: the full-size no-GPU run is **518.9 MiB** at the end
    of the cold start and **521.4 MiB** at the most (the same in two runs, 10 minutes each; the gate
    is 512, main's 493.5; holes 0; 3.1 million bricks, [453 935, 344 825, 348 553, ...] at levels 0 to
    2 against [418 754, 314 569, 325 933, ...] at #291's site): the water was not the whole of the
    peak, the site's own ground is, with about 8% more bricks at levels 0 to 6 and 45 thousand
    against 35 thousand at level 9. `flight at 2 m`: 87 camera misses in ten seconds (47 and 40 in
    two of them, all on the loader side and none on the lag side), `flight at 50 m` none, with the
    box at a load of 3 rising to 20 from other work during the run (so the misses are read as a
    ceiling). **For the owner:** a Spawn that is also cheap in bricks (smooth ground, not only dry)
    would bring the peak under the gate: that is #296's rule (a valley with a range in view), and
    the 4090 run decides whether 521 MiB matters before it.

13. **Bricks in a Biome border's mixing band (#294):** a brick over a cell where the Biomes of
    the four texels differ, and within the band where more than one weighs (a texel weighs only
    above 0.2 of its bilinear weight), cannot be decided as one layer while the mixing noise can
    pick more than one Biome over it. The brick's narrowed set (`Planet::layers_over`: the noise's
    range over the brick, `Mixer::mixing_range`, against the weights' range, `CellBox`) keeps
    the Biomes that can be picked, and the brick is decided by bounds where one is left: the border
    set (the middle of a cell between two land texels of different Biomes) is 8.74 µs a brick
    against 5.68 before the review's bedrock rows and main's 4.69 (the review's run) (15.5 before the narrowing; 88.3%
    of the bricks decided by bounds against 92.0% and 92.6%: the border is the Cold steppe against
    the Frozen coast, whose bedrocks now differ, so the bricks 30 to 48 m down in the band are
    worked out), the spawn ring 3.60 against 3.62 before the review's changes (main's 3.92 in the
    review's runs), coast 4.02 against 3.97, range 4.67 against 4.57, river 14.28 against 14.29
    (`--stride 2`, medians of 5, back to back at a load of 3 to 4).
    The kilometre-walk tick p99 was 13.1 ms against main's 10.7 (mean 3.16 against 3.2 ms) before
    the review's changes (at a load of 27), and 10.4 ms (mean 2.67) after them (at a load of 5); it
    is to be measured again with #295 on top. The share
    of the land in a band was not measured. **Follow-up:** the per-Voxel `Blend` (the slope's square
    root, the column's setup) could be kept in the elevation cell: a brick that is worked out
    costs 10 to 20% more than on main (the river set's +20%: 11.95 -> 14.35 µs).

14. **The cloud pass's tier is read from the profile's threads and the adapter's ray queries, not from its video memory (#335):**
    `CloudTier::for_machine(profile, adapter_ray_queries)` takes the floor (quarter resolution, one octave, 40
    steps and 4 light steps, no density cache, no shadow map) on the low-end profile (4 threads or fewer, or
    `--no-ray-queries`) or **an adapter that has no ray queries** (a GTX 1650, an RX 570: the compute tracer's
    class of GPU), and the ceiling of this slice (**half** resolution, the same octave, 64 steps and 6 light
    steps) otherwise. The adapter's answer is `RtDevice::unavailable`, which the offscreen context and the window
    hand to the tracer; the profile's `ray_queries` only says they are allowed. A player who picks the compute
    backend on a capable GPU keeps the ceiling (the setting is not the GPU), and the tier is read when it is
    used, so a backend switch cannot carry the old one. Tested at both ends (`clouds::tests`,
    `crates/render/tests/clouds.rs`); `passes[clouds]` is held at 0.25 ms at the floor and 2.0 ms at the
    ceiling (`[clouds]` in `bench-budgets.toml`, the pass including its copy over the lit image). It is a
    proxy: a machine with ray queries and a weak GPU gets the ceiling, and the 4 GB of video memory is not read (read since #646)
    (item 2). **Follow-up, done in #337 (item 17):** the adaptive controller steps the tier by the pass's
    measured time, with a cap, and the resolution, octaves, density cache, extras and shadow map scale up
    from the floor there; `for_machine` is now the ceiling it steps down from, and the proxy only fixes
    the cache's levels and the shadow map's cascades. The pass's memory is 1.4 MB at 256 x 144 at the floor (the noise texture 1 MiB, and
    the history and the marched image at a sixteenth of the pixels; at the ceiling the images are four times
    that), so at 1280 x 720 about 4 MB (about 10 MB at the ceiling): not measured on a machine. It is freed
    when the Weather goes back to clear. **Not fixed:** the serial CPU part is nothing (one uniform write); the
    GPU time of the ceiling at half resolution is unmeasured until the 4090's run.
16. **The cloud shadow map scales from the machine, and what it holds (#336):** `ShadowPlan::for_machine`
    gives the floor (256² of one cascade, 24 km square, 94 m texels) to the low-end profile and to an adapter
    with no ray queries, two cascades of 512² on a machine under 12 threads or 24 GiB, and the ceiling (three
    cascades of 512², half sides 3, 12 and 48 km, finest texel 11.7 m) above. **GPU memory, measured
    (`the_floor_map_is_256_squared_and_the_ceiling_is_cascaded_and_each_is_the_memory_it_says`): 2.0 MiB at the
    floor (2 x 256² x 16 bytes), 16 MiB at two cascades, 24.0 MiB at the ceiling (2 x 3 x 512² x 16), so the
    cloud pass holds 3.0 MiB at the floor and 25.0 MiB at the ceiling at 256 x 144,** against the scene's peak
    of 512 MiB: the maps are not the memory's limit on any tier. **The fill's time is not fixed:** the frames
    a generation takes follow the measured `cloud_shadow` pass (a running mean scaled to a whole generation,
    held to 0.1 ms a frame, 4 to 64 frames, moved only by two frames or more), so a slow GPU takes longer for
    a generation and never stalls a frame; the floor and the ceiling are tested (`cloud_shadow::tests`, and
    `tests/clouds.rs`: never all rows in a frame on either). The spike's worst full fill was 0.44 ms on the
    4090 and an estimated 5 ms on a GTX 1650, which the plan spreads over 5 and 50 frames; the 4090's run
    of this PR measures `shadow fill ms` per tier (`clouds.cases[].shadow_fill`). **Not measured here:** GPU
    times (the dev box has lavapipe only). **Follow-ups for the owner:** (a) **the apply is not a pass of its
    own:** the dimming is a map lookup (four texel loads a cascade, up to three cascades blended at an edge)
    in `shade_pass`, `gi_trace` and `gi_sun`, so its cost is inside `passes[shade]` and `passes[gi]`
    and not in `passes[clouds]`; the 4090's A/B is `shadow: None` against the tier's plan (the tests have
    both) for the real figure. (b) **The sky composite marches 2 x 64 x 32 rays every frame** with one jitter
    (`cloud_sky`); it could be spread over frames like the map, and a thick regime would want its own
    jitter. (c) **The fill's march is 8 to 48 steps a texel and the density is the function, not the cache**
    (slice 1c's cache would make the fill cheaper). (d) **The ceiling's cascades are fixed in metres** (3, 12,
    48 km), not from the camera's height; a high flight sees the finest cascade as a speck.
    (e) **Look notes for slice 1d, not perf:** a generation goes live whole, so a cloud shadow jumps by the
    wind's travel in the frames a generation took and shears in a wind (there is no blend between the two
    generations); and the fill's march is capped at 48 steps a texel, which at a low sun is too few for a
    long slant through a thick layer. **Where the sky's dimming is taken (review of #336):** once, where a
    bounce ray escapes to the sky table (`gi_gather` at the pixel's place, `gi_fill` at a landing's), and
    on nothing else, so an emitter's or the sun's bounce is not dimmed, and the cache holds light that was
    dimmed once at its source; a place with the Planet between it and the key light has (1, 0).

17. **The clouds' quality follows the machine and the measured time, with a floor and a ceiling (#337, slice 1c):**
    `CloudTier::for_machine` gives the most the machine carries (the floor alone on the low-end profile and on
    an adapter with no ray queries; the cache's three levels and the shadow map's two or three cascades
    above it, by `cloud_cache::MachineClass` and `ShadowPlan::for_machine`: under 12 threads or 24 GiB free, or above), and the controller
    (`cloud_control.rs`, no GPU, tested) steps below that by the measured time of `passes[clouds]` (the march,
    the shadow fill, the sky composite and the cache fill) against 8% of the frame at the display's refresh rate
    (the client reads it from the window's monitor; 60 Hz if it does not say): **no fixed millisecond budget
    and no fixed cap**. Every budget has its floor and its ceiling and is tested at both (`cloud_control::tests`,
    `cloud_cache::tests`, `tests/clouds.rs`): the ladder is 1 rung on the floor, 12 on a middling machine and
    13 on a big one; the controller reaches the floor under a heavy synthetic load and the ceiling under a light
    one, holds under a long load, and does not pump inside a second. **GPU memory of the march's images** (`clouds::march_image_bytes`; the first version of this item left them out): the march, the history's two and the composite are **56 bytes an internal pixel at the full resolution** (196 MiB at 2560 x 1440, 442 MiB at 4K, 111 MiB at 1080p), **20 at half** (70 MiB at 1440p, 158 at 4K) and **11 at quarter** (39 and 87). They are held to a budget by the machine, a thirty-second of its video memory held between 64 MiB (floor) and 1 GiB (ceiling), 256 MiB where it is not known (`march_image_budget`; `CloudTier::for_machine_at`): a 4 GiB card (an RTX 3050 4 GB) has 128 MiB, so the full resolution to 1080p, half at 1440p, quarter at 4K, and never the 196 MiB at launch (the controller also starts at Medium, half resolution, and climbs). Tested at the floor, the budget and the ceiling (`clouds::tests`, `tests/clouds.rs`). **Follow-up, done in #646: the adapter's video memory was not read** (`wgpu` gives no figure), so an unknown profile was an 8 GiB card's: a 24 GiB 4090 at 4K gets half resolution until `--video-memory-mib` says what it has. **GPU memory of the cache:** the density cache is
    64 x 64 x 32 half-float cells a level (1 MiB), two generations of up to three levels: 0 at the floor and 6 MiB on every
    machine above it, against the scene's 704 MiB; the shadow map's 2, 16 and
    24 MiB are as in item 16. **CPU:** the controller is one trimmed mean a second and a comparison, on the frame
    thread, nothing parallel to be; the cache's plan is a few arithmetic operations a frame. **The cache's fill is
    never at once** (a generation over 8 frames, following the measured `cloud_cache` pass at 0.1 ms a frame, 4 to
    64): the density function at 3 x 131 072 cells is about 0.4 M evaluations, which the 4090 does in far under
    a tenth of a millisecond (the shadow map's fill of 1M texels of 8 to 48 steps was 0.44 ms in the spike), and
    a 1650 in a few tenths, so it is spread to stay under the share on both. **Not measured here:** the GPU times
    (the cache's gain per case, half against quarter, the ceiling's `passes[clouds]` at full resolution with
    three octaves and the extras, and where the controller settles), which the 4090's run records
    (`clouds.cases[].scaling`). **Follow-ups for the owner:** (a) **the fine cache level (8 m cells, 512 m
    across) only serves a camera inside a cloud**, so on the ground it is fill and memory for nothing; the
    controller drops it with the cache's levels, but the bench's `no_cache` run is of all the levels at once, so
    a run per level would say whether it earns its fill. (b) **The shadow map's fill reads the cache only in its
    nearest 4 km** (the 8 km coarse level), and its far cascades are the function: a coarser level of 512 m
    cells over the 48 km cascade would serve it. (c) **A cache generation is not blended with the one before**
    (as the shadow map's): a cloud's light jumps by the wind's travel in 8 frames (a metre in a breeze, under
    a cell of the finest level) and a camera that moves fast sees the cache's edge, where the light march
    falls back to the function, as a change of detail. (d) **A change of the cache's levels throws the live
    generation away** (the next is 8 frames away, so the pass costs the cache-less price for them): the
    controller throws a quarter second of the measure away after a change, which does not cover all eight
    frames at 30 frames a second. (e) **The shadow map is not read at the drift** since its fill as the density cache is (`cl_shift`): a generation of 64 frames in a gale is 59 m behind against its cells of 32 m, and a shift of its lookup is not done. **A device with no timestamps** holds the Medium rung (it cannot measure
    to come down), which is a guess; the drivers' timestamps are on every adapter the game runs on today.

15. **The detail's bounds are looser than the value noise's exact corners, and the roughness makes the coast's thicker (#295):** the share of bricks that the bounds decide went from 92.6% to 92.1% on the spawn ring, 93.4% to 87.2% on the coast and 51.8% to 43.1% on steep ground (the rest are worked out Voxel by Voxel, 55 to 76 µs); the sets' own bricks are the crust that the bounds leave, so they are more (ring +12%, range +49%). What was done (all proved bounds, ADR 0012): the ridged layer has its own interval bound (`blend_cell_range`); the octaves' bounds are joined across octaves through the gradient's interval and the shape's slope (`noise::lattice_linear`: the sum of seven octaves' own widths is the loose part, and with the octave bounds set to zero the ring would be 6.9% undecided and steep ground 12.5%, so most of the looseness is there). A gradient bound alone moved the share 0.1 to 0.4 points and only joined across octaves did it pay (ring 9.9% to 8.5% undecided, steep 60% to 51.6%, before main's #294 changed the counter). **Pieces, which the owner asked for (boxes over 32 points cut into 8 an axis), are off:** a piece is 25 µs, a coarse brick 30 to 60, and the pieces made every brick of levels 4 to 9 5 to 20 times dearer than on `main` (the test Planet, one thread: 140 to 580 µs a brick against 33 to 20), which the gen_cost sets (level 0 only) do not see, and the real-time tests of the client could not finish their cold start in 600 s on CI; a level 0 brick is never cut. Pieces of 4 points gave nearly exact shares (ring 7.4%, steep about 40% undecided) at 34 to 68 µs a brick for the bounds themselves. **Profile of the ring** (a SIGPROF sampler on one thread, frame pointers, 955 000 brick-runs): before the round of work `main` 3.65 µs a brick, the head 6.4: `ground_range_water` 1.85 of the head's 4.38 after the first fixes, `evaluate_with` 1.93 against `main`'s 1.67, with 222 calls of `fields_and_blend_at` for each worked-out brick against `main`'s 86. The cause was the looseness of the ground bounds (a worked-out brick is Voxel by Voxel, about 140 ns a Voxel in the band the bounds leave), in two places: **`lattice_box`** rounded each corner to the lattice and then added a whole point each way and another for the sphere's curve (a brick's box of 9 to 13 points for a 5-point brick), now the room is added to the real projections before one rounding (5 to 8 points); and the octaves' ranges (the gradient's interval and the blend's, two passes of interval arithmetic each) are two to ten times the variation of a box that is 0.008 of a cell, so a box of at most 16 points in one cell of 256 points or more is its **expansion at the centre** (`lattice_expansion`, a value, an exact gradient and the Hessian's worst case as the remainder: the ring 4.36 µs against 5.39 with none; from 128 it is 4.55 and the joint is 4.07 times what the box holds, which failed the tightness test's 3.5), and a plain octave of a smaller cell takes its linear form once (4.36 -> 4.06). A box of a ring's or a region's width has the ranges as before: with the expansion there the region grew by 2 094 bricks of deep rock and air (looser, since the remainder grows with the square of the box). After the box and the expansion (before the linear form and the small-box limit were added) a worked-out brick made about 107 evaluations (7.0 million for 65.6 thousand worked-out bricks of 955 thousand) against `main`'s 86 and the 222 before; the profile was not made again after those two. **Measured at the head against `ddb6d64`** (the row above): ring +0.4 to +0.5 µs a brick (+10 to +14%), range +0.0 to +0.1, coast +2.9 to +3.3 (the roughness), river -0.5 to -0.9, border -0.2 to -0.5 and steep ground -1.3 to +0.4 µs; the kilometre walk's tick p99 10.4 to 10.8 ms against 11.4 for `main` on the same box (four processors, debug; the limit is 16.7). **Left, with what each costs:** the ridged layer's strength is 0 under a slope of 0.08, so its bound could skip the layer where the box is under it; a Hessian bound per octave from the measured maximum (14, not 122) if the owner accepts a declared bound with a test and not a proof (the expansion's remainder, the largest term of what is left, would fall by 3 to 8 times); the brick's `ground_range_water` is made twice (once for the decision and once in `evaluate_with`, about 0.1 µs); the roughness back at 1.0 (4.3 µs of the coast's excess, an earlier measure). The sets' bricks are more (ring +12%, range +49%): the total cost of the ring is +25% and the range's +48%, so a set costs more than its µs a brick says. **Follow-up (#294's):** the ridged faces are steep where the map is gentle, so they keep their soil: #361's steep-ground limit, not fixed here.

    **The ring's own bound (#295, review of 2026-12-10).** The brick sets' excess (ring +12%, range +49%, coast +20% over `main`) was **slack of the region's height bound, not a thicker crust**: `Planet::heights_near` took `ground_range` over the one square of the ring (hundreds of lattice points wide), whose detail bound is the octaves' worst cases (range: 60.9 m of bound for 6.9 m of ground, against `main`'s 24.1 for 10.6). It is now the union over 8 by 8 tiles of the square (`RING_TILES`; 64 evaluations once per region, 0.2 to 1.1 ms), a tile being two or three lattice points. `the_rings_height_bounds_hold_the_ground_and_are_near_its_variation` holds it. The sets' brick counts are in the PR.

    **For the optimisation pass (dropped from #295 by the owner's decision of 2026-12-10: the look first, the µs recorded and not gating):** the coast set is +70% a brick (4.0 -> 6.9 µs; the share decided fell from 93.4% to 91.1%) and was not profiled: profile it as the ring was (a SIGPROF sampler, `ground_range_water` and `evaluate_with` by call). `noise::scale_interval` could use `Iv::mul_nonneg`; `MIN_CELL` and `has` are copied in `ridged.rs` and could be shared with `detail.rs`; `blend_cell_d` is a pass-through; the stale shares in this item's text above (92.1%, 87.2%, 43.1%) are those of the first version and row 14 and `docs/terrain.md` have the current ones. Spec gaps of #295 for the A-3 tour: the ridged octave is folded and its corner vectors follow the slope (`ridged.rs`), but the **sample point is not slope-warped** as #289's ridges are; and the acceptance's **per-layer cost shares** (plain octaves, ridged layer, bounds) **against #267's prototype figures** (+38.3 / +11.0 µs) are not measured.

## The Plants (#205): what they cost, and what is not cheap

Measured on the dev box (12 threads, a load of 12 to 45 from other work, so read the ratios and not
the figures), one thread, medians of 3 runs, µs a brick. The sets are `gen_cost`'s, back to back
with `main` (31c2b0d, the same bench file); the bricks of each set are in brackets.

| set | main | the first cut of the PR (46ff9f2) | head |
|---|---|---|---|
| spawn ring | 4.38 (1 166 330) | 7.20 (2 051 885) | **4.63** (2 051 885) |
| range | 5.90 (1 513 752) | 5.89 | 5.88 (1 513 752) |
| coast | 8.08 (1 252 372) | 8.37 | 8.39 (1 252 372) |
| river | 17.10 (1 462 015) | 19.95 (2 347 508) | 13.36 (2 347 508) |
| border | 9.21 (1 235 978) | 12.72 (1 235 978) | 7.26 (2 121 511) |
| forest (new, #205) | 5.24 (1 382 029) | 21.85 (2 267 524) | **13.05** (2 267 524) |
| steep | 33.08 (25 014) | 39.52 | 35.38 (25 014) |

The range and the coast have no Plants and are the noise of the box. **The ring has 1.76 times the
bricks** of `main` (a Plant is up to 42 m tall, `UP_REACH`, so a brick of air within 42 m above the
ground of a country with Plants can no longer be decided to be air, `air_below` and `region_top`):
its time on one thread is 2 051 885 x 4.63 µs = **9.5 s**, against 5.1 s on `main` (14.8 s at the
first cut, which the review found; the earlier text of this section said "+2.8 µs a brick", which
was the mean of the ring's mostly-air bricks and hid the bricks that have Plants). The border set
has 1.7 times the bricks since the dry Biomes' riparian bands (below) carry Plants too. The forest
set is the one that is all Plants: 13.05 µs a brick against 5.24, 29.6 s against 7.2 s for the set.
#247's 30 µs a brick is for the ring and for the other sets, which hold.

**At the merged head (f0c1aa5 and after, with #377's beds, `MAX_LEVEL` 8)** `gen_cost` was run once
at a load of 50 to 67 from other work, 3 runs, median µs a brick: spawn ring 4.99, range 7.11, coast 9.75,
river 13.75, border 8.17, forest 13.90, steep 54.8. The range, the coast and the steep ground have no
Plants and are 10 to 50% over their quiet figures above (steep 35), so these are the load's, and
the ring and the forest are within it of the head figures above (4.63 and 13.05): **the level 0
brick's cost did not move with the far trees** (the levels 8 and 9 are not in `gen_cost`; they are in
the table below). A quiet re-run is for the 4090's.

### The cost by level (`plant_level_cost`)

`cargo run --release -p planet-gen --example plant_level_cost -- --levels 0..9`: a block of 343
bricks of one level round the ground of a forest (air, ground and rock, as a ring of the level has),
made on one thread with the Plants and without them (`Planet::without_plants`), in µs a brick.
The first cut is the PR's head before the review (46ff9f2), measured with the same probe at the
same load.

| Biome, level | without: mean | with, first cut: mean | with, now: mean | p99 | worst | now / without |
|---|---|---|---|---|---|---|
| Temperate forest 5 | 97 | 316 | **229** | 675 | 772 | 2.4 |
| Temperate forest 6 | 74 | 505 | **250** | 995 | 1 371 | 3.4 |
| Temperate forest 7 | 59 | 2 079 (p99 14 600, worst 24 600) | **296** | 1 319 | 2 013 | 5.0 |
| Temperate forest 8 | 43 | not made (a tint) | **845** | 5 935 | 9 389 | 19.6 |
| Jungle 5 | 63 | | **128** | 378 | 414 | 2.0 |
| Jungle 6 | 49 | | **147** | 718 | 835 | 3.0 |
| Jungle 7 | 36 | 789 | **128** | 613 | 739 | 3.5 |
| Jungle 8 | 30 | not made | **266** | 1 188 | 1 769 | 8.8 |

(Level 9 and up are the tint, which costs what the bare brick does: 45 and 31 µs at levels 9 and 10.)
`MAX_LEVEL` is 8 now (the section below). At level 7 the Plants cost 35 times the brick before, and
5 times now. The goldens did not move (the pruning is lossless: the Plants' hashes, the plant
bricks' and the landscape's are the same bit for bit, apart from the savanna's flat crowns, `middle`,
which the coarse levels keep), and the hash at 1, 4 and all threads is the same (the coarse
bricks of a forest up to level 9 are tested at 1, 4, all and three times all threads).

**What the cost was.** A level 7 brick is 51 m wide and a tree reaches 42 m up and 12.5 m to the
side, so it read the cubes of sites of a box 100 m by 100 m by 145 m: about 5 500 cubes of 6.4 m,
each a hash, a lookup in the thread's table and, on a miss, the candidates' ground (`ground_height`
of the detail). Almost all of those cubes are **air above the ground
or rock under it**, which hold no Plant. The cache of the first cut made the empty ones cheap to
look up, but a cube was still a lookup, and a table of 65 536 per thread did not hold the ring
of cubes of a level 7 brick, so the cubes were made again (a bigger table, tried, only took the
level 7 brick from 1 900 to 540 µs). The cure is not to ask about them:

- a **block** of 4 x 4 x 4 cubes keeps a word that says which of its cubes are known and which are
  empty, and **a block that the ground cannot be in** (the bounds that a brick is decided by: the
  detail's, the map's and the channels', `ground_range`) has all 64 cubes known to be empty without
  a hash. A level 7 brick asks for about 90 blocks and nearly all of them are air or rock;
- a candidate's **ground is bounded by the fields** (`Detail::height_bounds_at`) before its height
  is worked out: a candidate whose anchor cannot be in its own cube is dropped without the noise;
- the cube order (z, y, x) is kept, because the first tree of the list claims a Voxel.

**The cache is sized from the machine** (AGENTS.md: a fixed budget is a defect). The first cut's tables were
per thread and fixed: 4 096 cubes with Plants and 65 536 without, about 20 MiB a thread (the review's
reading, up to 800 MiB at the 4090's thread count). Now there is **one table for all the threads** (a 64-shard `Mutex`
table, so a cube is made once and read by every thread: the threads of the ring share it), a 128th
of the machine's memory (`machine::profile().memory`), from the floor of 32 MiB to the ceiling of
512 MiB (`SITE_MEMORY`): 40 MiB on the low-end reference (5 GiB), about 150 MiB on the 4090 (18.7 GiB
free), 512 MiB from 64 GiB. Tested at both ends (`SiteBudget::of`). No result depends on its size.

### Far trees: levels 8 and 9 (`MAX_LEVEL`)

**The owner's decision of 2026-12-11 is to keep far trees**: a forest reads as trees on a distant hill
and a single tree does not vanish at the border of two levels (`docs/terrain.md`). The first cut
stopped the shapes at level 7. Measured with `MAX_LEVEL` set to each, the same probe on a quiet box,
and the walk of `crates/render/tests/streaming.rs` (480 frames, the squeezed bands, `D0` 64 Voxels),
which counts the rays that hit a Plant in the oracle and miss it in the scene because a stand-in
above the last level with shapes has none (or one coarser than the oracle's brick, in a catch-up):

| `MAX_LEVEL` | Plants missed on the walk (of about 1 685 hits) | Temperate forest level 8: mean (p99, worst) | level 9 | Jungle level 8 / 9 | the catch-up test (Linux, release, quiet) |
|---|---|---|---|---|---|
| 7 | 140 (8.3%) | 45 (245, 556) | 46 | 30 / 28 | 7.8 s (`main` 7.2 to 8.4) |
| **8** (now) | 18 (1.1%) | **845 (5 935, 9 389)** | 45 | 266 / 27 | 8.2 s |
| 9 | 10 (0.6%) | 845 | **7 600 to 8 000 (50 000, 91 000)** | 266 / 1 730 (8 300, 14 800) | 13.2 s |

(Level 8's brick is 102 m wide, level 9's 205 m.) The cost a brick follows the ground it holds: a
level 9 brick has 4 times the ground of level 8 and 6 to 9 times the cost, the trees' candidates
being 2 a 6.4 m cube over 3 600 cubes. **Where a level 9 brick's time goes** (a profile with the
cycle counter, 1.9 million candidates for the 343 bricks): 2 candidates of 3 are dropped by the chord
and the fields' bounds in 0.1 to 0.3 µs, the rest need the height of the ground at the candidate (the
seven octaves of the detail, 1.4 µs) and 72% of those are for a ground that is not in the cube after
all (the cube is 6.4 m and the ground's bounds are tens of metres in rough country): that is, the
height is the cost (86% of `plant_spot_with`), and a tree's own shape is 2.4 µs. Done, and
lossless (the goldens): **the coarse octaves of the detail as they are at the candidate and the
fine ones as bounds** (`Detail::height_bounds_near`, four octaves cached for the cell the neighbouring
candidates share) judge the candidate before its height, which is 5 to 15% of a level 9 brick (the
runs are noisy). Tried and not kept: a per-cube radial prune from the block's ground range (no
gain), a lattice on the surface instead of cubes (a new placement, which the goldens and
all the Plants would follow; too much for this ticket).

**The owner's two limits meet here.** "Keep far trees" asks for 9 ("at least 9, or shapes in
every level where a tree covers about a pixel"), and "the catch-up test and the 4090's 512 MiB must still
pass" is a floor. Level 9 costs the catch-up test 13.2 s against 8.2 s at 8 (and 7.2 to 8.4 on
`main`): the test is 104 to 115 s on a Windows runner on `main` (cap 120 s, `docs/agents/ci.md`:
not to be raised), so level 9 would not pass it there and level 8 may only just. A tree of 12 to 20 m is 1 to 1.5
Voxels at level 8 (a pixel at its bands) and 0.5 to 0.8 at level 9. **Recommendation: 8 now** (the
trees are kept to 26 km at the standard bands, level 8's reach, where one is about a pixel), and level 9 when the loader's cost of a Plant brick
is cut by the surface lattice below or by the 4090's threads being worth it; it is one constant
and a golden.

**The scene's peak is over the 512 MiB floor, and no cut of the Plants alone brings it under.** The 4090's
`--streaming --real-time` run on 632d1e1 (default profile): `scene_used_peak_mib` **640.0** ("flight at 50 m"),
against 502.9 on `main` (340bd74). The full-size no-GPU run on the dev box (`a_full_size_run_with_no_gpu`,
12 threads, 11.2 GiB, one run of 61 minutes at a load of 5 to 17) gives **638.8 MiB** and **the same bricks at
every level** as the 4090 (610 406, 564 015, 518 399, 501 176, 454 182, 434 686, 387 501, 326 324, 158 828 at levels
0 to 8): the scene's size is deterministic and a no-GPU run measures it (the 492.7 recorded at the first cut was an earlier head, before the shared cache, the border country and the flat
crowns; it was not bisected which of them added the rest).

*Where it is.* The extra bricks over `main` at the peak (the 4090's counts): level 0 +156k, 1 +219k, 2 +169k, 3 +149k,
4 +98k, 5 +73k, 6 +31k, 7 +12k, 8 +3k: **910k bricks**, and a Plant brick is about 40 words (160 bytes: 16 mask
words, 1 header, 1 to 2 of palette and 16 to 64 of one index to each of the 512 Voxels), so **139 MiB**, which is
the 137 MiB over. By level (MiB): 23.8, 33.4, 25.8, 22.7, 15.0, 11.1, 4.7, 1.8 and 0.5. **The far trees (levels 7
and 8) are 2.3 MiB**: the memory is the crowns near the camera, the fine bricks of the air above a forest, which
the rings take whole. Over a forest at 50 m (the render probe `print_the_scenes_size_with_and_without_plants`,
squeezed bands) the scene is +50%; at the Meadow spawn +7.5%.

*What would cut it* (a throwaway probe, not committed, of 343 bricks per level in a block of a Temperate forest's air at 3 to 20 m above the ground,
where the crowns are, words counted in the scene's format; not the scene):

| cut | words | fits under 512? |
|---|---|---|
| no Plants at all | 503 MiB (main) | yes, with 9 MiB to spare |
| no Plants at levels 0 to 4 (-121 MiB) | 519 MiB | **no**: far trees and level 5 and 6 crowns only |
| one-Material bricks keep no index words (all 0; the header says the palette has one entry: one branch in the shaders) | most Plant bricks at levels 0 to 3 are one Material and air (18 words instead of 34): L0 and L1 -45%, L2 and L3 -28%, L4 -7%, L5 -3%, L6 -2% | **no**: about -40 MiB of the Plants' 139 (640 -> 600) |
| coarser crowns at fine levels | the bricks are the crowns' surface: halving the fine levels' Plant bricks is -70 MiB | no, and the look goes |
| **an index only for the set Voxels** (the mask says which; rank by popcount), which includes the row above | words, with Plants: L1 -27%, L2 -26%, L3 -27%, L4 -32%, L5 -32%, L6 -22%, L7 -21%, L8 -23% (at the crowns' heights of 3, 6, 10, 15 and 20 m); the bricks of the ground without Plants -17 to -24% too | **about 480 to 500 MiB** (a scene-wide -22 to -25%, estimated from the blocks and not measured on the scene: a narrow margin) |
| raise `scene_mib` | | **done (owner, 2026-12-11): 704 MiB**; 640 passes with 9% to spare |

**Decided (owner, 2026-12-11): the scene under 704 MiB (raised from 512 for the trees of #205; #380 aims to win it back with the sparse index; it is not in this PR).** **`main`'s 503 MiB left 9 MiB for every Plant**, so the floor cannot be kept with Plants by a cut of the Plants
alone: removing every Plant brick at levels 0 to 4 leaves 519 MiB. The way that keeps the trees and the look is a
smaller format for the bricks of the whole scene (the sparse index: a change to `Scene`, the brick view and the
tracer's shaders, which has to be timed on the 4090), or a higher limit; both are the owner's call, and the first
is its own ticket.

*The settle* (the run's `settle_s`, 120.0 s against `main`'s 37.2 s on the 4090). It was **slow, not stalled**:
"stop after a flight" reached the camera after 105 s (`main`: 0.8 s, then a reband of 13 s and a fill of 22.5 s;
settled), and was at 15 s of its fill at the cap with the loader's queue at **1.11 million bricks** (`main`:
355k), and the cold start's queue (977k, `main`: 483k) did drain: the fill took 648 s on the 4090 against 142 s.
The loader makes 910k more bricks at the peak, each of the fine Plant bricks several times dearer than its air
(the table above, `gen_cost`), so its backlog after a flight is three times `main`'s and takes four times as long.
The no-GPU run on the dev box has the same shape (cold fill 1 646 s at that load, the stop's walk to the cap).
It is a perf figure that the owner's policy of 2026-12-10 records and does not gate. **Recorded: the settle 105 s
walk and 120 s cap (against 37.2 s), the cold fill 648 s (against 142 s).** The expected fix is #380 (less memory to
move and pack: the sparse index) with the cost of a Plant brick (the lattice on the surface, below) and the air bricks
above a forest (follow-up 1).

### The far canopy: a dome for each living tree at levels 7 and 8 (#793, generator 47, 2027-01-02)

Measured on daedalus (AMD Ryzen 7 5700G), one thread, release build. The base is generator 46 with
`main` (`00eb2613` and `c8dc0c2a`). Levels 7 and 8 have no GPU path: all of this is work for the
CPU, on the loader's threads. Levels 0 to 6 do not change.

**A brick with Plants.** `plant_level_cost --runs 1 --half 2 --levels 7..8 --biomes "Temperate
forest,Jungle"`: 125 bricks for each Biome and level, three rounds. Each figure is the middle one of
the three rounds, in ms a brick: the mean, then the 99th percentile in brackets.

| Biome, level | bricks that the Plants change, base → new | base | new | new without the crown cache (mean) |
|---|---|---|---|---|
| Temperate forest 7 | 59 → 62 | 13.2 (75) | 9.4 (36) | 18.7 |
| Temperate forest 8 | 47 → 47 | 27.5 (321) | 31.5 (166) | 49.3 |
| Jungle 7 | 41 → 42 | 4.8 (35) | 3.0 (34) | 5.6 |
| Jungle 8 | 38 → 39 | 10.9 (85) | 9.0 (56) | 17.5 |

- The whole of level 7 costs 31% less than before (2.25 s → 1.55 s for the 250 bricks). The whole of
  level 8 costs 5% more (4.80 s → 5.06 s).
- The middle brick (median) is dearer: 2.3 → 4.8 ms and 5.2 → 12.6 ms in the temperate forest.
  The dearest bricks are cheaper.
- **The crown cache is kept**: it saves 36 to 50% of the mean (the line was 10%). Its size comes from
  the machine's memory, from 8 to 128 MiB.

**Asking whether a Plant may be in a box** (`plant_reach`, which `air_below` asks; levels above 8 ask
at level 8 with their wider box). A temporary probe asked 288 boxes of levels 7 to 12, for giants and
trees: forest ground, the air 2 and 4 boxes above it, desert dunes and snowy plains. The answers were
the same on the base and on both builds. Total of the middle of three rounds, in ms:

| | base | dome search as first written | dome search that remembers empty cubes (kept) |
|---|---|---|---|
| all boxes | 12 165 | 19 825 | 16 715 |
| of these, the giants at level 12, none with a dome | 3 350 | 6 057 | 4 088 |

A box with no dome asked for the sites of its cubes twice: once for the domes, then again for the
grown trees. The dome search now marks a cube with **no site at all** as empty, as the grown search
does, so the second search skips it. A test holds this to the crowns of every cube
(`a_cube_remembered_as_empty_has_no_site_and_the_answer_is_that_of_every_cube`). A cube with sites
and no dome is not marked. Not done: leaving out the sort of the blocks (it was not measured to cost
anything that matters beside the sites).

**What is still not cheap (follow-up):**

| boxes of trees with a Plant in some of them | base | new |
|---|---|---|
| level 8 | 477 ms | 818 ms |
| level 9 | 506 ms | 937 ms |
| level 10 | 415 ms | 887 ms |
| level 11 | 1 353 ms | 2 260 ms |
| level 12 | 3 992 ms | 5 286 ms |

(20 boxes at level 8, 16 at each of the others.) The dome search reads the blocks of a box in order
from one corner, and it is slower to meet a dome than the grown search is to meet a tree. Reading the
blocks nearest the ground first, or asking the grown trees first where the far forest is whole, are
ways to try. The second changes which question may answer `true`, so it needs its own proof.

### The loader on the low-end profile (4 threads, 5 GiB): what the Plants cost it, and the cut

The 4090's `--profile low-end --streaming --real-time` run on 8be43bf took 3 202 s and 3 286 s a pass
against `main`'s 367 to 423 s, and the third pass did not finish its cold start in 5 400 s; the Windows
`real-thread-tests` job failed the catch-up (20.0 s at the cap, twice) in the same way. On this box the
no-GPU full-size run (`a_full_size_run_with_no_gpu`, `BHAYANAK_PROFILE=low-end`, pinned to 4 logical
processors) shows the same: cold fill 1 375 s against `main`'s 242 s, 9.74 M bricks generated against
4.26 M, the loader generating for 2 724 s against 474 s, and the stop after a flight not settled at
the 120 s cap (`main`: 54.7 s).

What it was (per-level timers on the source's `brick`/`air_below` and on the site cache):

* **The cache of sites thrashed.** A brick at level 6 to 8 reads the Plants of every cube of sites in a
  box of hundreds of cubes across (a level 8 brick: about 10^5 cubes), and the cache (a 128th of the
  memory: 40 MiB, 4 480 cubes and 131 000 blocks on the low-end profile) was swept by one such brick
  after another: 60% of the cube lookups missed (231 M cubes made against 160 M served at 15.5 M calls)
  and each miss makes the cube's candidates again. A 512 MiB cache did not cure it (the same sweep
  made 66 M cubes), so it is the wide boxes and not the size.
* **`air_below` read the Plants first**, for every child of every job, at every level, where the crystals
  and the ground decide most bricks without them (level 8: 638 µs a call against 4.5 without Plants).
* **The brick of a coarse level costs a Plant walk that the ground does not**: level 7 570 µs and level 8
  2 ms a brick (`main`: about 100 µs) at 420 000 bricks each: with the 4 threads, over 1 000 s.

What was done (the Voxels of every brick are the same, the goldens and hashes did not move):

1. `air_below` asks the ground with the crystals' reach first, and the Plants (the dear question) only
   for the bricks in the 42 m band over the highest ground that the crystals leave air
   (`air_below_is_the_same_whichever_of_the_reach_and_the_ground_is_asked_first` holds it to the
   old order's answer over a sweep of levels 0 to 9).
2. A wide box finds the blocks that the ground can be in a part of the box at a time (the bounds on the
   ground over the whole of a part, halved down to 8 blocks), instead of asking and keeping each block of it, and
   `tree_reach` of a wide box stops at the first Plant that reaches it
   (`a_wide_box_has_the_same_cubes_whether_or_not_its_blocks_are_found_a_part_at_a_time`).
3. `plant_trees` goes shape first (each shape over the Voxels of its own sphere, not each Voxel over the
   shapes): 1.3 to 2 times on the bricks with crowns, the same Voxels (`the_bricks_with_plants_have_the_voxels_that_each_asks_of_the_plants`).
4. **The levels with Plants' shapes are the machine's** (`Planet::plant_levels_for`, the owner's
   decision of 2026-12-12: a small machine may have fewer or nearer trees, so long as nothing stalls and
   the frame time degrades gracefully): the floor is **levels 0 to 2** (the low-end reference, 4 threads,
   and below), three more levels for each four threads over 4, the ceiling **all 8** from 12 threads
   (a test holds both ends). The client sets it where it makes its Planet (`planet_of`,
   `generate_ground`); a Planet that a test makes has all 8, so the tests do not depend on the machine.
   Above the machine's last level a coarse ground Voxel takes the canopy's tint, as it does above level 8 on
   every machine: only the far trees change, and the levels up to the machine's are the same Voxels on
   every machine (a test holds it). A coarse brick is how far ground is drawn and is remade from its
   children when an Edit changes them, so a machine with fewer levels draws fewer far trees and no more.
   The loader's order is unchanged (the ground and the near bricks first, by distance in each class).
   The floor was measured at 4 (below) and at 2.

No-GPU full-size run, `--profile low-end`, this box, 4 logical processors:

| | `main` | 8be43bf | floor 4 | **floor 2 (shipped)** |
| --- | --- | --- | --- | --- |
| cold fill | 242 s (372 s in a second run) | 1 375 s | 431 s | **265 s** |
| bricks generated in the cold fill | 4.26 M | 9.74 M | 7.86 M | 4.97 M |
| loader generating (cold fill) | 474 s | 2 724 s | 840 s | 514 s |
| the whole test | 513 s | about 3 000 s | 941 s | **532 s** |
| stop after a flight: bricks generated | 1.0 M | | 3.1 M | 1.6 M |
| stop after a flight: settle | 54.7 s, settled | 120 s cap, reband 119.9 s | 120 s cap (walk 0.1, reband 22, fill 98) | **68.7 s, settled** (walk 0.05, reband 13.8, fill 54.8) |
| still after a flight: catch-up | 0.03 s | 120 s cap | 34.7 s | **1.1 s** |
| scene peak | 252.8 MiB | 314.8 MiB | 277.6 MiB | 253.7 MiB |

Floor 2 is back to `main`'s figures within the noise of the box (the cold fill 265 s against 242 to 372 s, the
test 532 s against 513 s, settled in 69 s against 55 s). The GPU side of the low-end frame time (the
4090's p99 of 56 ms against 7.7 ms for `main`) is not measured here (no GPU run): it should follow the
bricks with Plants, which are 2 of the 9 levels now; the 4090 run says.

**Recorded for the optimisation pass (owner, 2026-12-12: "we can focus on optimization later"), not fixed here:** the
4090's low-end frame time p99 (56.1 ms against 7.7 ms, camera soft-miss frames 533 against 193, on 8be43bf: re-measure on the
head with the levels cut), the stop-after-a-flight settle (69 s against 55 s on 4 threads) and the soft misses; the loader's
Plant cost itself (the sweeps of the wide boxes through a cache they flood, the Plants' own bricks at levels 0 to 2, 2.0 M against
0.27 M at level 0 in the cold fill, the air bricks of the 42 m band that have to be made to be found air).

The test planet's catch-up that failed on Windows (the real-thread set, debug, 4 logical processors, this box,
the test planet keeps all 8 levels): `main` 8.1, 2.2 and 1.9 s; before this change 14.8 and 20.0 s (and
the 20.0 s at the cap on the Windows runner, twice); now 10.5, 10.5 and 10.1 s (the set of 17 real-thread
tests run together), and 0.96 to 1.13 s run alone (`main` 1.09 to 1.11 s). The cap is 20 s.

For the owner, **not cheap**:

1. **The air bricks above a forest** (the ring's 1.76 times the bricks, and the 4090's scene has them
   too). `UP_REACH` is the tallest tree of any kind, 42 m; a Biome whose tallest Plant is 15 m (the
   Meadow's lone trees) could carry its own, which `air_below` and `region_top` would take
   (`Biome::tallest`, a table's data). It would take the bricks 15 to 42 m above a Meadow back to the
   decided-air path. Not measured; the ring's loader work is the most of it.
2. **Levels 5 to 8 have the dearest Plant bricks** (130 to 850 µs a brick against 30 µs for the
   ring's; 1.3 ms at the p99 of level 7 and 5.9 ms at level 8 in a forest, 9.4 ms the worst). They
   are few in a ring, but **not noise in the full-size loader**: it makes about 420 000 bricks of each
   of the levels 5 to 8 (the cold fill), and on the low-end profile (4 threads) they were most of the
   Plants' cost (measured in the section below, "The loader on the low-end profile"). Lowering
   `MAX_LEVEL` to 7 saves them and was the first cut (8% of a walk's Plant rays missed, and every
   single tree gone at level 8's border); the machine-sized levels below keep all of them on a
   machine of 12 threads or more.
3. **Level 9 for far trees** (7.6 to 8 ms a brick in a forest, 91 ms at the worst, 1.7 ms in a jungle,
   +5 s on the catch-up test): **the height of the ground at a candidate is the cost**
   (1.4 µs, and 72% of the candidates that get one are for a ground outside the cube). The cure that
   is left is **a lattice of sites on the surface** (a cell of the ground's own coordinates, so a
   candidate's anchor is its cell's and no height is wasted): a new placement, so every Plant moves
   and all the goldens are remade; about 3 times cheaper at level 9 by the counts, and it would
   take level 9 into the budget. Not done here.
4. **Wind sway** (#152) and the leaf Materials' look at dusk are the other tickets'.
5. **The Plant tour's look**: the forest tint covers only the dense Biomes (a row whose trees
   cover over half the ground), so the Savanna, the copses, the riparian bands, the cacti and the
   Alpine, Rocky and Snowy rows lose their trees above level 8 with no tint.

## Ground cover (#273): what it costs, and what is not cheap

Grass tufts, flowers, ferns, bushes, shrubs and mushrooms as clumps, a second layer of the Plants' machinery (`planet/trees/cover.rs`; `docs/terrain.md`, "Ground cover and undergrowth"). Generator 19. The owner's policy of 2026-12-10 applies: the hard floors gate (holes, stalls or out-of-memory, determinism, a graceful low end, the scene under 704 MiB, FLIP), and the perf below is recorded.

### The scene's memory (the hard floor)

The 4090's default run has the scene at **646 MiB** with the trees (the recorded 640.0 on `632d1e1` and 638.8 for the no-GPU run; 704 is the limit). The cover has no trunk to hold up a crown: it is a layer of air a few metres over the ground, and a tuft (16 to 40 cm) is inside the brick that the ground is in, so **most of what it adds is words in bricks that were already there** (a palette with more Materials and more index bits) and a few bricks of the air over them. So it is kept out of every brick that cannot show it:

- **Every kind at levels 0 to 2** (`COVER_MAX_LEVEL`, 20 cm Voxels). Above them a tuft is under a Voxel (the same 1/8 rule as every Plant) and a coarse brick keeps no air for it. Since #790 levels 3 and 4 still keep bushes, shrubs and the grass tint (see "Bushes and shrubs at levels 3 and 4" below). There are no cover bricks at levels 5 and up, and `air_below` returns at once for a brick above the cover's 2.8 m reach (`COVER_UP_REACH`), whatever the trees' reach is.
- **The low end thins it** (owner's decision for the trees, which applies here): `Planet::cover_density_for(profile)`, a share of the candidates between **0.35 on the 4-thread floor and 1.0 from 12 threads**, steps of an eighth of the 8 threads between; the clumps that a thin machine keeps are a subset of the full one's, bit for bit.

*Estimate, not a 4090 figure.* The render probe `print_the_scenes_size_with_and_without_plants` (squeezed bands, `BIOME=Meadow` or `Temperate forest`, the world's Planet with the trees and a copy with the cover; `cargo test -p render --test streaming print_the_scenes -- --ignored --nocapture`) at 4 m over the ground:

| | words, trees only | words, with cover | change | bricks added |
|---|---|---|---|---|
| Meadow, level 0 | 46 818 | 49 334 | +5.4% | +62 of 1 377 |
| Meadow, level 1 | 48 399 | 52 240 | +7.9% | +39 of 1 565 |
| Meadow, level 2 | 44 319 | 48 601 | +9.7% | +15 of 1 621 |
| Meadow, level 3 and up | | | none | none |
| Meadow, the scene | 4 750 KiB | 4 792 KiB | **+0.9%** | |
| Temperate forest, the scene | 7 656 KiB | 7 706 KiB | +0.7% | |

and at 50 m over the ground (the flight) the scene has no level 0 to 2 brick over the Meadow, so it is the same. Put on the 4090's peak (the bricks of levels 0 to 2 are 1.69 million of 3.9 million, about 86 + 93 + 79 MiB of the 646): **+5.0, +6.8 and +7.7 MiB at levels 0, 1 and 2 if the whole peak scene were Meadow ground, so at most +20 MiB, 666 MiB**, with +6 MiB (0.9%) the probe's own figure and the more likely one, since a ring over a range, a coast or the sea has no cover. Either is under 704. The 4090's run decides it (`needs-stream-bench`).

### Generator cost (`gen_cost`, one thread, the median of 3 runs, µs a brick)

One thread of the dev box (12 threads, shared with the owner), `--runs 3`, generator 17 built twice from the same tree: `--cover-density 0` (the Planet as it was, the baseline) and the default (all of the cover). The ring is `Planet::crust_coords`, air included, so most of its bricks are sky and rock that the cover never asks about; the cache of cover cubes is the process's, so runs 2 and 3 of a set read it warm (the first run of the meadow, cold, was 6.41 µs).

| set | bricks | baseline (no cover) | with cover | change |
|---|---|---|---|---|
| spawn ring (Meadow, gated figure) | 2 051 885 | 5.34 | 5.09 | -0.25 (noise) |
| range | 1 513 752 | 5.55 | 5.40 | -0.15 (noise) |
| coast | 1 252 372 | 7.86 | 7.62 | -0.24 (noise) |
| river | 2 347 508 | 16.21 (13.6 to 20.3) | 13.45 | noise (the baseline's runs spread by 6 µs: the machine was in use) |
| border | 2 121 511 | 8.49 (7.6 to 24.5) | 7.48 | noise |
| forest | 2 267 524 | 10.67 | 10.63 | -0.04 |
| meadow (new set) | 2 189 505 | 6.37 | 6.39 | +0.02 |
| steep | 25 014 | 32.22 | 32.03 | -0.19 |

So the cover's share of a ring brick is **under the machine's noise (about 0.2 µs, 4%)**: about 1 to 2% of a ring's bricks are in the air within 2.8 m of the ground, and a tuft is read from the cube cache. This is the generator only (`Planet::brick`); the loader's `air_below` for the bricks of the band of air over the ground, and the loader's wall time on the low-end profile, are not in it and are the 4090 run's.


The cost is in the **bricks of the ground and of the air within 2.8 m of it, at levels 0 to 2** (the ring is level 0); a brick of the air above that is not asked where the clumps are (`air_below`, as for the crystals), and a brick of level 5 and up never is (nor was one of level 3 or 4 until #790). A cube of cover candidates is made once and read from the cache for every brick near it: 2.0 µs a cube of sites, 8 candidates, 15 µs a clump, measured in a Meadow and a forest (`explore_cost`, thrown away), 86 µs for the cube that has the ground in it, which is a 6.4 m cube of about 800 bricks of level 0 (0.1 µs a brick), and the cover's cache has room for 5 376 nominal cubes in the 48 MiB that the low-end reference gives it (#403; a square of ground about 470 m a side).

### Not cheap, and what is known (for the owner)

- **The clump's shapes are 48 bytes each (`Prim`, packed `f32` local shapes, #403).** The largest of the test Planet's cubes of cover is 6 336 bytes (`COVER_CUBE_BYTES` is 8 KiB, and a test holds the cubes to it), 8 clumps of 10 to 17 parts; a flower is 2 parts and a leaf cone, a bush 10. The smaller `Prim` (it was about 130 bytes) holds several times as many cubes in the same memory.
- **The tilt of the ground under a clump is 3 `ground_height`s** (a fresh `detail::Cache` each, as `log_rise`'s are, so the clump does not depend on the thread's last rivers). Its cost was not measured apart; a tilt cached per cube would make it once for the clumps of a cube.
- **The cover has no tint of its own at the coarse levels.** Since #790 the blades' tint (#434) goes on to levels 3 and 4; a Meadow of grass at level 5 and up is the ground's grassy Material, as it was; a tint of the ground's Material over the cover's density (as the canopy's) would show the tufts' green from a hundred metres. Not built: it would change every coarse brick of the land, and the ticket's "open ground stays the grassy Materials".
- **The low-end profile run** (`--profile low-end --streaming --real-time`, the cold fill and the stop after a flight) and the 4090's default run are the owner's; the figures above are the single-thread cost.
- **The landscape goldens** (`bins/client/golden/landscape_*.png`) and the look-dev tour's shots of a meadow, a forest floor and a savanna at eye height and from 50 m need the GPU; they are not remade in this PR (see its description).

### Bushes and shrubs at levels 3 and 4 (#790)

Levels 3 and 4 keep bushes and shrubs (half of them at level 4) and the grass tint. Thin far trunks take their tree's leaves. Measured on the shared PC, release build, in one Temperate forest area, against the code before the change. CPU time is one thread, the median of repeated rounds, so it is what the change costs the processor.

| | bricks that are not air | CPU time | CPU time, low end |
|---|---|---|---|
| level 3 | 12 466 to 12 476 | 3 575 to 3 764 ms (+5%) | 2 919 to 3 187 ms (+9%) |
| level 4 | 1 964 to 1 964 | 658 to 703 ms (+7%) | 518 to 606 ms (+17%) |
| level 5 | 1 689 to 1 689 | 718 to 718 ms | 492 to 494 ms |

The scene in the render probe `print_the_scenes_size_with_and_without_plants` grows by 2.1% at 4 m over the ground (6 108 to 6 236 KiB) and by 1.9% at 50 m (4 360 to 4 445 KiB).

The low end draws the same bushes: the cover does not follow `plant_levels`, and `cover_density` never thins bushes or shrubs. Its trees still stop at level 2.

## Grass blades and flowers (#434): what they cost, and what is not cheap

Blades of grass on the grassy Biomes' ground: Voxels at levels 0 and 1, a tint of the ground's surface Voxel at levels 2 to 4 (level 2 only until #790), nothing above (`planet/trees/blades.rs`; `docs/terrain.md`). The figures below are of generator 31, with the tint at level 2 only. No image golden was re-recorded and no 4090 or low-end run was made (no gates until the showcase); the streaming, frame-time and FLIP runs are owed at the final run.

### Generator cost: the bricks that hold blades

One thread of the dev box (shared, in use), release, CPU time, the median of 7 rounds after a warm one, the same Planet with and without its blades (`without_blades()`), on a patch of bricks on the ground round the Spawn meadow (-36.3331, 142.9814; about 7,800 bricks a level). "Before" is the blades as first built, "after" with the savings below; the two were run in turn, three times each, and the blade cache starts each round empty. A throwaway example, not committed.

| level (Voxel) | bricks | without, µs a brick | with, before → after, µs a brick | ratio before | ratio after |
|---|---|---|---|---|---|
| 0 (5 cm), bricks the blades change | 4,989 | 95 to 97 (125 in a loaded round) | 315 → 159 (209 loaded) | 3.27 to 3.33 | **1.64 to 1.67** |
| 0, all bricks with anything in them | 7,085 | 98 to 100 | 261 → 145 | 2.61 to 2.62 | **1.44 to 1.48** |
| 1 (10 cm), bricks the blades change | 4,111 | 267 to 269 | 478 → 328 | 1.76 to 1.80 | 1.18 to 1.22 |
| 2 (20 cm), bricks the blades change | 3,982 | 311 to 320 | 485 → 370 | 1.55 to 1.56 | 1.16 to 1.19 |

**Level 0 is now under the doubling line**: what the blades add to a brick they change fell from about 218 µs to 63 µs. The same bricks come out, bit for bit (the value goldens did not move with this work, and a test compares it with a plain evaluation over many bricks at 1, 4 and all threads).

What did it:

- A column is asked only if its line, as far as the blade can lean, passes through the brick's box, not a sphere round it.
- A column's ground is kept by tiles of 8 × 8 columns for the bricks beside and over it (`planet/trees/blade_columns.rs`): a 256th of the machine's memory from 8 to 256 MiB (20 MiB on the low-end reference), 256 locks, direct-mapped. It only saves work. Each column starts from an empty river lookup (`forget_near`), so what is kept does not depend on which column was asked before it.
- The bricks' Voxels are written in one go (`Brick::fill_masks`), not one `set` at a time.
- The pass is left out with the looser ground bound, a column the chance or the radius rules out is dropped before its ground or its drawing, and the Plants and carvers are only fetched when a column needs them.

What is left at level 0, from timers put round the parts (µs a brick the blades change, the timers' own cost included): 166 in all, 70 of it the blades: walking about 250 columns (the hash, the column's way up, the box tests, the lean) and the tile lookups about 34, drawing 13, evaluating the columns the cache did not hold 11 (29 a brick), the ground bound 4, the crowns over them 4, writing the Voxels 3, carvers 1.

Wall figures of `gen_cost --runs 3 --stride 4` (every 4th brick of a 20 m ring, level 0, one thread), from **before the savings**: `main` and the branch in turn, twice; both built on the same base (`5b3edfb2`), before the later merge of `main`:

| set | `main`, median µs a brick (two rounds) | branch, round 1 | branch, round 2 (loaded) |
|---|---|---|---|
| spawn ring (Meadow, gated figure) | 15.66, 14.26 | 18.64 | 27.41 |
| forest | 43.74, 46.32 | 42.62 | 68.99 |
| meadow | 13.36, 13.45 | 25.91 | 37.07 |

The machine was busy, and in the branch's second round every set ran about 1.5 times slower, the forest too, which the blades barely touch, so round 1 is the fair one: **meadow ×1.9, spawn ring ×1.25, forest unchanged**.

### The scene's memory (the hard floor)

*Estimate, not a 4090 figure.* The render probe `print_the_scenes_size_with_and_without_plants` (squeezed bands), here with and without the blades, at 4 m over the ground:

| | without | with | change |
|---|---|---|---|
| Meadow, level 0, bricks / words | 3,622 / 81,732 | 3,999 / 115,125 | +10% / +41% |
| Meadow, level 1, bricks / words | 4,056 / 90,991 | 4,212 / 119,446 | +4% / +31% |
| Meadow, level 2, bricks / words | 6,441 / 134,855 | 6,441 / 147,831 | 0 / +10% |
| Meadow, level 3 and up | | | none |
| Meadow, the scene | 4,710 KiB | 5,004 KiB | **+294 KiB, +6.2%** |
| Temperate forest, the scene | 6,106 KiB | 6,357 KiB | +251 KiB, +4.1% |

At 50 m over the ground the scene is the same with and without. +6.2% of the recorded 491 MiB full-size scene would be about +30 MiB; the worst case, a whole scene of Meadow reckoned with the word changes above on the older 646 MiB scene's levels 0 to 2 (86, 93 and 79 MiB), is +72 MiB. Both are far under 4 GiB, and under 512 MiB on the low-end profile (279 MiB recorded, and it thins the blades by the cover's density, down to 0.35).

### Not cheap, on the follow-up list (we decide)

- What is left of the blades' cost at level 0 is mostly the walk over the columns. Keeping each column's way up in the tile too would take more of the cache's bytes (not measured). One ground evaluation for 2 × 2 columns would save about 8 µs and move the blades' feet; blades at level 0 only as far as half of its reach would be a second transition to hide.
- `air_below` now answers "not air" for bricks within 8 Voxels (40 cm) of grassy ground, so the loader makes a few more bricks in the band over the ground. It is in the scene figures above; its wall time is the stream bench's.

## What the 4090 run has to report

For the `needs-stream-bench` run, on **the default profile and on `--profile low-end`** (the same
Windows artifact: `client.exe --profile low-end bench --streaming --real-time`):

- **The map build, cold and cached.** `client.exe map-build` builds cold, writes the cache, reads it
  back, checks that the hashes agree and prints the times and the stages; then the real-time run
  once with the cache warm (the cache is in `%LOCALAPPDATA%\bhayanakvoxel`, or `BHAYANAK_CACHE_DIR`).
- **The Guard time** (the cold start's Guard) and the **time to control** (the 20 m ring).
- **The CPU utilisation during the load:** per-thread CPU of the client process from the start to
  the first frame (how many threads were at 100%, not Task Manager's total). Before this change the
  map's erosion and drainage ran at about one core for 16 s of the 24 on the dev box.
- **`resident_peak_mib` on the low-end profile:** it must be at most 90% of the profile's 5 GiB
  (4608 MiB), and the #439 gate holds the whole process's peak (`whole_process_peak_mib`,
  `process_ram`) to 5120 MiB (warning above 4608; a missing reading is over). The memory model is
  `MEMORY_FIXED` 3265 MiB + `MEMORY_SCALED` 4927 MiB / bias²: it reproduces #380's low-end
  5455 MiB at bias 1.5 (`3265 + 4927/2.25 = 5455`) and holds 8192 MiB at bias 1.0, 90% of 9 GiB
  free, so a median 16 GB PC (9–11 GiB free) does not start coarser. The low-end reference
  (5 GiB) gets **1.95**, estimated `3265 + 4927/1.95² = 4561 MiB` (89% of 5 GiB). The confound:
  the two fitted runs differ in hardware RT vs compute, threads, Plant levels, cover density and
  site caches; the 4090's next low-end run at 1.95 is the third point to refit on. The store keeps
  its 19.8-per-d0² budget (the low end's 8.53 M bricks at 1.5 scale to about 5.05 M at 1.95,
  under the 6.06 M limit). The report's `machine.profile` says the profile, the
  processors the run was pinned to, the memory found and the starting bias; the Windows memory read
  (`GlobalMemoryStatusEx`) is run by CI's `windows-tests` (the `machine` crate's, since #268's fix
  added `-p machine` to them) and by this run, and `machine: ...` on its first line says what it
  found. The pinning (`SetProcessAffinityMask`) is run by a test of the `machine` crate on the
  Windows runners, which pins that test's process to one processor and puts the mask back.
- **The scene's lag and the scene thread's latency**, against `main`: `gates.scene_lag_d0_max` (and
  every latency of the scene thread the report has: the paths' `scene_lag_d0_max`, the settle times,
  the soft misses of the scene thread). The look at due entries went from at most 4 threads at normal
  priority, starting at 32 768 entries, to `bulk_threads()` at the lowered priority of the client's
  workers, starting at 4 096. It should be faster on the 4090 (more threads) and is not measured
  there: the run compares it with `main`'s, and a rise is this change's.
- **The ground cover (#273):** `scene_used_peak_mib` against the estimate in "Ground cover" (646 MiB with the trees; about 652 expected and 666 at the most, the limit 704), the bricks by level 0 to 2 against the trees-only run, and on `--profile low-end` (density 0.35) the cold fill and the stop after a flight against the figures above.

## Process RAM breakdown (#439)

The low-end profile's process peak was **5.45 GiB** on the 4090 run of #380's head (69bc874),
against about 5 GiB free on the 8 GB reference (`docs/research/pc-hardware-2026-12-16.md` §10).
The default profile peaked at 10.5 GiB. The real-time report's `memory.breakdown` now records what
the **sampled** resident peak (`resident_peak_mib`, with the step in `resident_peak_in`) was made
of, and the stepped mode's `streaming.memory` has the same block. `whole_process_commit_peak_mib`
records committed memory (`PeakPagefileUsage` on Windows, `VmPeak` on Linux), and the OS peak has
its step in `whole_process_peak_in`.

**Local measurement** (dev box, shared with other jobs, release, lavapipe, `client --short
--size 64x36 bench --streaming --no-convergence --no-fail`, under each profile; the stepped
run is the test Planet, so the absolute figures are much smaller than the 4090's full-size run and
does not exercise the full-size store bias or eviction; the "after" column is the same stepped
test Planet with the gate/breakdown changes in; the box's free memory moved between runs):

| Part (MiB) | Low end, before | Low end, after | Default, before | Default, after |
|---|---|---|---|---|
| brick store (index + mixed-brick heap) | 200.5 (117.9 + 82.5) | 200.5 (117.9 + 82.5) | 200.4 (118.0 + 82.4) | 200.5 (117.9 + 82.5) |
| site cache: trees | 8.0 | 6.4 | 9.1 | 6.4 |
| site cache: cover | 6.8 | 6.8 | 6.8 | 6.8 |
| World map (texels + derived cache) | 6.0 + 0.1 | 6.0 + 0.1 | 6.0 + 0.1 | 6.0 + 0.1 |
| loader queue + tables (peak jobs × 80 B) | 1.7 (7 835 × 80 B = 0.6) | 1.7 (7 835 × 80 B = 0.6) | 1.7 (7 835 × 80 B = 0.6) | 1.7 (7 835 × 80 B = 0.6) |
| scene host copy (growth peak) | 8.5 (0.0) | 8.5 (0.0) | 8.5 (0.0) | 8.5 (0.0) |
| scene thread (buffers + selection) | 12.1 (8.5 + 3.6) | 12.1 (8.5 + 3.6) | 12.2 (8.5 + 3.6) | 12.1 (8.5 + 3.6) |
| upload staging | 12.0 | 12.0 | 12.0 | 12.0 |
| parts total | 255.7 | 254.1 | 256.9 | 254.1 |
| allocator, runtime, driver and rest (sampled resident peak less parts) | 413.9 | 396.6 | 426.2 | 406.5 |
| sampled resident peak (`/proc/PID/status`) | 669.7 | 650.8 | 683.2 | 660.8 |

The box is shared with other jobs, so its free memory moved between the runs; the stepped test
Planet (a 256-texel map, a 64-Voxel `d0`) is far below the full-size store budget, and its loader
queue peaked at 7 835 jobs. The stepped before/after table therefore shows the breakdown
instrumentation and noise, not the full-size bias effect: that is the model's 5455 -> 4561 MiB at
the low end (bias 1.95), and the 4090's `needs-stream-bench` run reports the measured full-size
breakdown after. `#380`'s totals (5 455 MiB low end, 10 757 MiB default) are the "before" for the
4090 run, since main's head did not have `memory.breakdown`.

The `allocator_mib` share is the sampled resident peak minus the listed parts (the glibc/Windows
allocator that retains freed pages, the runtime, the Vulkan driver's host mappings and, on
lavapipe here, the render targets and device allocations, which count in the process on Linux: a
lavapipe low-end read is about 1.1 to 1.5 GiB higher than a discrete GPU on Windows, which is what
the 5120 gate is calibrated for). On the 4090's full-size run the same parts scale with the bias;
the model's low-end point 5455 MiB at 1.5 includes this residual, and bias 1.95 brings the model
to 4561 MiB while leaving the store budget at 19.8 and the default profile unchanged.

**Budgets, all from `machine::profile()` with a floor and a ceiling, tested at both:**

- **The brick store's budget** stays **19.8 per `d0²`** (the ceiling and the floor; #395 measured
  8.53 M bricks at bias 1.5 = 18.1 per d0², and at bias 1.95 that scales to about 5.05 M, under
  the limit `19.8 × 1.1 × d0² = 6.06 M`). Cutting it to 12.0 was below the low end's held store
  and was removed in review.
- **The site caches** (`SiteBudget::of`, `SiteBudget::of_layer`): a 128th of the memory, trees
  from 32 to 512 MiB and cover from 48 to 512 MiB (existing; low end 40 + 48 MiB).
- **The World map**: its texels (2048² now, 16 bytes a texel) and derived wet/river masks are fixed
  by the generator and its hash (ADR 0003); there is no profile-derived budget to change the map
  itself, and #417 will memory-map the 4096² cache. Its memory is reported (`world_map_mib`,
  `world_map_cache_mib`) and is not gated.
- **The scene tables and host copies** scale with `d0²` (through `bias_for`, itself from the
  profile's memory; the low end now starts at 1.95).
- **The loader queue** is reported (`loader_queue_peak_jobs × loader_job_bytes`) but has no cap in
  this PR: a cap that dropped jobs caused a re-request loop on the serial scene thread and a serial
  prune under the lock. The 4090's 1.13 M-job peak is 80 B × 1.13 M = **90.4 MiB** of jobs alone
  (plus the queue's capacity and requested table the breakdown reports). **Follow-up:** admission
  control in `Loader::request` (the rest stay wanted, no `unwant`/re-decide, prune off-lock in the
  worker's `reordered` with fresh classes, ceiling above the default's 1.13 M), reconciled with
  #440's new job order; recorded in the report as a dropped-jobs counter.

**The gate:** `low_end_process_ram_mib = 5120.0` blocks a low-end run (`Profile::is_low_end`) when
`whole_process_peak_mib` is over it; over 4608 MiB warns (`process_ram_target_mib`); a run whose
system reports no peak counts as over; the sampled `resident_peak_mib` is reported beside it with
`resident_peak_in` and `whole_process_peak_in`. Whether it blocks a merge is your call; this PR
treats it as a blocking hard floor (graceful low end / no out-of-memory) and recommends yes.

**Follow-ups (not cheap, with what is known):**

- **Loader queue admission** (above): 1.13 M jobs peak, 80 B a job = 90.4 MiB raw, plus queue
  capacity and requested table; no cap here; coordinate with #440's job order.
- **World map memory**: 268 MiB (2048²) now; #417's memory-mapped 4096² cache is the fix for its
  1.6 GB on disk/partial residency, not something this change can alter without changing the map
  hash.
- **Allocator residual**: the sampled resident peak less the parts is the largest share in the
  local breakdown (~397–426 MiB on lavapipe, where render targets and device allocations are host
  memory; the 4090's share is included in the refitted model). The report's `memory.breakdown` now
  makes the 4090's exact share visible.
- **Site-cache accounting**: `MemoryBreakdown::measure` takes the 64 site-cache shard locks and
  walks their slot tables only when the sampled resident peak advances (at most every 30 frames);
  it was not timed separately on the 4090. If it shows, move it to the scene thread's 250 ms
  `Slow` sample.
- **Refit the model on the 4090's bias-1.95 low-end run**: the current fit is between two
  confounded runs; the third point (plus the default's 10 757 MiB at bias 1.0) will separate
  the hardware/profile terms from `1/bias²`.

## Specular (#404)

- **Every tier:** `shade_pass` shades the lobe for pixels whose Material shines (a dielectric under roughness 0.6, or a metal): the sun's highlight by formula and, with bounce light on, a split-sum term over the sky table and the radiance cache (four cache reads a shining pixel, blended between the cells nearest it, so a metal face is not drawn in 40 cm blocks). Every other pixel returns before any of it. A radiance cache slot grows from 12 words to 18 (word 11, which was padding: the share of bounce rays that escaped; words 12 to 17: the light from surfaces and emitters and its running sum), so the buffer is **36 MiB instead of 24** on every machine. It is a fixed size, as the cache already was: sizing it from the machine is a follow-up. No new ray.
- **Ceiling tier only** (`SpecularTier`: ray queries and at least 6 GiB of video memory, unknown counting as enough): the `specular` pass traces one mirror ray for each pixel at roughness under 0.2 that shines. It has its own timer. On the floor tier the pass is begun and dispatches nothing, so the pass list is the same everywhere. No memory budget of its own beyond one internal-size texture. The diffuse part's share (`diffuse_kept`) is one polynomial per shining pixel and per Reference hit.
- **Not measured:** the cost on the 4090 and the low-end profile; both are owed to the showcase run. Follow-ups: read video memory from the adapter (done in #646; before it, `machine::Profile::video_memory` is unset on the machines that do not report it, so a small card with ray queries gets the ceiling), and the water tier judges the machine by CPU class.

## Where the first fill's time goes near the player (#544)

Measured with temporary counters and timers (not committed) over the first 73 s of a CPU-only cold
fill (until the drawn ground within 800 m was at its band's level), standing still,
`BHAYANAK_MEMORY_MIB=3000` (which starts the LOD
bias at 3.0, its most: the bands are a third as far out as at the default, and the near bubble ends
at about 69 m, not 206 m), 14 logical processors shared with other work (load average 23 to 33).
**The times are wall times of nice-19 workers on an overloaded box, so they are inflated by
preemption**; the shares are what to read.

- **Jobs.** 303 858 ground jobs, 635 worker-s (2.1 ms a job of eight children); 8 402 Plant jobs,
  88 worker-s (10.5 ms a job, levels 6 and 7). 192 257 of the ground jobs (63%) gave no brick at
  all.
- **Inside the jobs.** Making bricks 334 worker-s (1.79 million, 186 µs each); **`air_below`
  197 worker-s** (2.40 million calls, 82 µs each); `solid_below` 78 (30 µs); `has_plants` 35
  (2.2 ms); the water entries 2. At level 0 `air_below` costs 71 µs a call, about a level 0 brick
  (61 µs), and it is true for only about 13% of them.
- **Inside the generator** (with the spawn ring and the Guard): terrain 306 worker-s, of which the
  Voxels are 166 and finding the exposed ones 56; trees 185 (levels 7 and 8 take 4.0 ms and 17 ms
  a brick: the far Plant passes); rivers 57; undergrowth 7; carvers 2; crystals 1.
- **Order.** Held-back time was small (26 worker-s; 45 of 3 749 frames at `MAX_AHEAD`), so in this
  stage the workers, not the scene thread, bound the fill.

### The split at the default budget, and what the first cut took (#544)

Temporary counters again, after the coarse-first load order (#548): standing still,
`BHAYANAK_MEMORY_MIB=10000`, 14 logical processors shared with other work (load 23 to 43).

- **Bricks.** 1 733 889 jobs to "near 200 m complete" generated 11.85 million bricks and kept
  2.02 million (17%): 9.86 million were air (83%), 0.33 million uniform, 1.72 million mixed. 76% of
  the jobs kept nothing. Level 0 alone was 1.12 million jobs and 8.03 million bricks, 7.0 million
  of them air. The two-pass levels had 156 Plant jobs, so skipping proved-empty ground there is
  worth next to nothing.
- **Time** (inclusive worker wall seconds inside the job's ground half, 3 464 in all): `air_below`
  1 251, `solid_below` 537, making bricks 1 368 (terrain 711, trees 635, cover 38, crystals 4), the
  children's answers 40, water 3.
- **The cut.** `solid_below` and `air_below` now say "not solid" or "not air" from the ground height
  at the box's middle, before any bound over the whole box. The answers are the same as the bounds
  alone give (tested over every Biome, water and tree line, levels 0 to 9). A replay of 200 000
  recorded jobs on 12 threads gave the same output hash and went from about 200 to about 155 CPU
  seconds (about 860 µs to 660 µs a level 1 job).
- **What is left**, on a 60 000 job replay with timers (inclusive, so they overlap): making bricks
  about 55% and `air_below` about 37%. Inside them: `Detail::bounds` (36% of its calls ask for a
  lattice box already asked for, so a per-thread memo is bit-identical), the exact warped box (2
  square roots and 6 divides a lattice point: a structure-of-arrays loop), the river `Near::build`,
  and the trees' query, placing and reach. Columns cannot be shared between sibling bricks
  bit-identically: a brick's points are on radial columns, not on the job's axis-aligned footprint.

### The empty-air check, level by level (#544)

`Planet::air_below` over 408 000 bricks (one piece in four of the jobs a replay recorded about the
Spawn), each asked and then built, thread CPU time, unmemoised. The brick is built straight after
the ask, so its own time (the last column) is flattered by a warm cache.

| level | calls | yes | yes % | µs a call | all asks, ms | brick builds the yes ones saved, ms |
|---|---|---|---|---|---|---|
| 0 | 26 624 | 1 299 | 4.9 | 31.4 | 836 | 23 |
| 1 | 30 720 | 2 362 | 7.7 | 34.7 | 1 067 | 45 |
| 2 | 23 376 | 2 055 | 8.8 | 28.2 | 658 | 47 |
| 3 | 23 728 | 2 833 | 11.9 | 41.3 | 980 | 61 |
| 4 | 18 432 | 2 780 | 15.1 | 51.0 | 941 | 71 |
| 5 | 16 384 | 2 276 | 13.9 | 49.0 | 803 | 66 |
| 6 | 18 216 | 887 | 4.9 | 59.9 | 1 091 | 62 |
| 7 | 26 840 | 2 847 | 10.6 | 79.5 | 2 134 | 290 |
| 8 | 23 976 | 2 681 | 11.2 | 68.1 | 1 632 | 529 |
| 9 | 31 320 | 6 120 | 19.5 | 62.8 | 1 968 | 288 |
| 10 | 20 480 | 3 503 | 17.1 | 67.5 | 1 383 | 242 |
| 11 | 30 720 | 5 232 | 17.0 | 55.3 | 1 698 | 286 |
| 12 | 30 720 | 5 701 | 18.6 | 61.7 | 1 894 | 365 |
| 13 | 20 480 | 4 125 | 20.1 | 98.5 | 2 017 | 112 |
| 14 | 4 096 | 912 | 22.3 | 145.4 | 596 | 15 |
| 15 | 1 536 | 169 | 11.0 | 12.4 | 19 | 0 |
| 16 | 512 | 80 | 15.6 | 5.9 | 3 | 0 |

- **Which test refuses.** At levels 0 to 3 it is mostly the trees' reach over a brick that then
  turns out to be air (level 0: 18 713 of 26 624 calls, 37 µs an ask against 43 µs a build), then
  the ground at the middle (cheap, 3 to 5 µs; 4 348 calls at level 0). Higher levels add "below the
  sea" (about 1 µs) and, at levels 6 to 13, the crystals and Formations.
- **The ask against the build.** At every level the asks cost more than the builds they save. Only
  at level 0 can the ask be dropped and not just moved: nothing reads the air answer kept for a
  level 0 brick, while the store reads it for the coarser ones, and a coarse brick built all air
  does not prove that all the level 0 ground under it is air.
- **The change.** `PlanetSource::builds_to_find_air`: the loader builds a level 0 brick without
  asking first. Kept bricks, child answers above level 0 and the output hash are the same; the
  `generated` count rises by the all-air bricks now built (0.5% of this replay's).
- **Replay** (21 760 jobs, three runs each, alternating, CPU time, load 45 to 75): a level 1 job
  went from 735 / 715 / 703 µs to 477 / 510 / 480 µs (**33% less**), and the other levels stayed
  within the noise. The replay as a whole did not move (74.6 to 74.5 CPU s), because it holds far
  more coarse jobs than a real fill: there level 1 jobs were 1.12 million of 1.73 million.
- **Goldens.** Four tests of the stepped run now fail, by design and not re-recorded: the counts
  hash goes from `4e3bfb3629b3e57f` to `67e21325a16d688a` (the same at 1 and 4 threads), and with
  the speed scale off from `028fb89b27176c56` to `39fbe2894d85b7ba`. With the frames' `generated`
  left out of the hash, both are the same with and without this change.
- **Left.** The trees' test is still the dearest ask at levels 1 and up.

### What is looked at loads first (#544)

The loader's queue puts the jobs in a view cone (70° either side of the way looked, wider than the
55° to the corner of a 16:9 frame) before the others of their class and coarse rank. The near
bubble comes first whatever the direction, ground more than two levels too coarse still comes
before fine ground far off, and the whole circle is still loaded (ADR 0004). A turn of more than
15° puts the queue in order again. The stepped loader takes no direction, so its order and counts
are as before.

A simulated cold fill (one job at a time on a bare sphere, a job's children queued when it is done;
the real `Job` order and `reordered`; 739 436 jobs at the default d0; the camera still). The numbers
are **jobs done** until everything within the reach is done, so less is sooner:

| within | before | cone first: ahead | cone first: behind |
|---|---|---|---|
| 100 m | 110 000 | 74 700 | 348 000 |
| 400 m | 208 000 | 113 000 | 408 000 |
| all | 730 000 | 313 000 | 739 000 |

A turn of 180° early on (after 74 000 jobs): the new view's 100 m is done at job 97 000 (before:
110 000), its 400 m at 135 000 (208 000) and all of it at 335 000 (730 000). Half way through
(370 000 jobs): 100 m was done already, 400 m at 394 000 (before it was done by 208 000), all at
595 000 (730 000).

The price is behind the player: the ground there within 100 m finishes 3 times later. Ground more
than two levels too coarse, behind as well, still comes before any finer ground far off, so a turn
shows coarser ground and not a hole, and the turn puts it at the front. A softer rule, in which a brick out of view counts as 4 times farther, gives 100 m ahead at 74 700, behind
at 148 000, but all of the view ahead only at 633 000.

### Release build settings and PGO (#544)

The same replay (21 760 jobs), four runs each, alternating, CPU time, load 38 to 68, Linux,
rustc 1.99.1. The output hash is the same for every build.

| `[profile.release]` | CPU s (mean) | against now | replay tree build, wall | client clean build: wall, CPU, binary (8 jobs, load 25 to 62) |
|---|---|---|---|---|
| as now (16 codegen units, no LTO) | 76.3 | | 42 s | 156 s, 771 CPU s, 27.6 MB |
| `lto = "thin"` | 77.5 | +1.5% | 42 s | 129 s, 711 CPU s, 27.3 MB |
| `lto = "fat"` | 75.1 | -1.6% | 59 s | 219 s, 553 CPU s, 21.3 MB |
| `codegen-units = 1` | 76.7 | +0.5% | 57 s | 159 s, 596 CPU s, 22.2 MB |
| thin, 1 unit | 78.0 | +2.2% | 63 s | 135 s, 536 CPU s, 22.3 MB |
| fat, 1 unit | 77.9 | +2.1% | 63 s | 199 s, 497 CPU s, 20.2 MB |

**None is kept**: fat LTO's 1.6% is within the runs' spread, and the rest are slower. One unit and fat
LTO make the binary a quarter smaller; that alone was not reason enough.

**Profile-guided optimisation** does win: trained on one job in 31 pieces and timed on one in 8, the
replay took 65.6 CPU s against 75.9, **13.5% less** (5 to 8% at levels 1 to 6, 12 to 21% from
level 8 up). The output hash is the same, and the `planet-gen` and `sim` golden hashes pass in the
PGO build (27 tests). It is not built here. For the Windows client job in CI it would be:

1. `rustup component add llvm-tools` (`llvm-profdata` of the pinned toolchain).
2. A training program to run: the GitHub Windows runners have no GPU and `client bench` needs a
   Vulkan device. A small headless example that loads the jobs about the Spawn through
   `planet-gen` and `brick-store`, as this replay does, has to be committed for it.
3. `RUSTFLAGS="-Cprofile-generate=<dir>"`, build and run the example in `--release`.
4. `llvm-profdata merge -o pgo.profdata <dir>`.
5. `RUSTFLAGS="-Cprofile-use=<pgo.profdata>" cargo build --release -p client`.
6. A determinism job that runs the golden hashes with the same flags, since what ships is then not
   what the release leg tests (ADR 0003).

The profile has to be made on Windows, with the same toolchain and features; it covers the
functions the training ran (the generator and the brick code, where the loader's time goes) and
leaves the rest as now. The cost is two release builds and the training run for each push to main,
and the dependencies of the two builds cannot share the build cache with the plain ones.

## GPU ground at levels 0 to 5 (#562): what is not cheap

Full figures: `docs/research/gpu-coarse-levels-count-2027-01-01.md`. With the GPU on (it is off by
default), it saves 5% to 24% of the processor's brick-making time at six places. Follow-ups:

- Plants are most of what is left, and they stay on the processor.
- Levels 6 to 8 stay on the processor: they gain about nothing on the GPU.
- Sea, water, Glacier and Cave regions are not taken. At levels 7 and 8 they hold most of the
  time.
- The maker lays the vines' skin on the processor, from its own ground tiles. Those tiles are
  made on the graphics card too, so this work is done twice.

## Rules this file keeps

- Every budget derived from the machine has a floor (the low end degrades and never fails) and a
  ceiling (a big machine uses the work it has), and a test at both (`bias_for`, `workers_for` and
  `guard_share`, and the `machine` crate's).
- Parallel code here is deterministic: pieces of a fixed size, reduction in piece order, no shared
  RNG or atomic id counters or `HashMap` order in output. The tests that hold it: the map is the
  same at 1, 4 and all threads and as it was before the build was parallel (`world_map`), the
  drainage of rounds is that of the texels highest first (`world_map`), the cache reads back to the
  same hash (`world_map::cache`), and the bricks of a box and the Guard's cells are the same at 1,
  4 and all threads (`planet-gen`).

## The bed within reach (#367, water ticket 3a)

What the reach adds, `docs/water.md` "The bed within reach is drawn". The dev box (Ryzen 7 5700G class, 12 threads, no GPU, other sessions running), release build, `a_full_size_run_with_no_gpu` (the real loader and scene thread at full size), one run each, `BHAYANAK_MEMORY_MIB=5300` so that all runs have the same budget (an unpinned first set had 5.2 and 6.6 GiB and is not comparable). `BHAYANAK_WATER_TIER=none|floor|ceiling` pins the tier (`none` is no reach, as `main`).

| run | scene used peak, cold start (worst path) | level 7 bricks at the end of the cold start | level 8 | holes |
|---|---|---|---|---|
| no reach | 267.4 MiB (268.0) | 160 768 | 134 829 | 0 |
| floor, D = 2 m | 267.5 MiB (268.1) | 161 113 (+345) | 134 959 (+130) | 0 |
| ceiling, D = 8 m | 267.5 MiB (268.3) | 161 365 (+597) | 135 004 (+175) | 0 |

- **The scene's peak does not move** (+0.1 to +0.3 MiB) on this box's paths: the Spawn is a meadow and the flights fly over land, so they pass few coasts. Levels 0 to 6 hold the same counts (the budget governs them); the added bricks are the bed at the lakes and the sea shelf at levels 7 and 8 of the paths' end. **This does not measure the 4090's `streaming_real_time` peak (502 of 512 MiB)**, which is a different, budget-capped run; the PR says so and the orchestrator's run is the figure that confirms it.
- **Per place** (the test Planet, `the_bed_within_reach_adds_drawn_bricks...`, ignored, release): drawn bricks / scene words, no reach, floor, ceiling. River 5 077 / 199 150, 5 111 / 200 850, 5 227 / 206 389 (the ceiling +3.0 percent bricks, +3.6 percent words). Lake shore 4 613 / 174 867, 4 874 / 184 041, 4 874 / 184 041 (+5.7 percent, +5.2). Fall 4 485 / 188 298, 4 552 / 191 051, 4 758 / 198 420 (+6.1 percent, +5.4). The sea shore case has no place on the test Planet. So a place with water draws about 3 to 6 percent more at the ceiling, which is a few MiB over a full-size ring; the 4090's run decides the 512 MiB floor.
- **`--profile low-end`** (4 threads, ray queries off, 5.0 GiB, 4 GB of video memory; D = 2 m): load 2.9 s, level 0 under the camera 3.2 s with no reach; with the floor 4.5 s and 4.8 s (one run each on a box shared with other sessions: the same Spawn and a ring with no water, so this is run-to-run spread, not measured to be the reach; the first run's load took 6.5 s and 4.6 s unpinned and pinned at 12 threads, 1.9 s and 2.0 s for the floor and the ceiling); scene used peak 252.8 MiB both; holes 0; no stall, no out-of-memory.
- **`gen_cost`**: `Planet::brick` and the generator's version are untouched, so the brick's cost is as before (the reach is asked by the loader's burial test and the renderer's classify, not by the generator). Not re-measured.
- **The queries are memoised** (`Memoized`, 16 bits a slot now: solid, air, clear water, water within reach). The reach is asked **of every solid neighbour of every solid child** in the loader (`brick-store` `lod.rs`, `children_to_generate`: the neighbour's `water_in_reach` first, its `clear_water` only if that says yes) and of **all six faces** of every full brick in the selection (`render` `select.rs`, `classify`: `is_clear_water_in_reach`), not only of a full brick beside water. Per answer: a brick under the sea's surface band answers from the radii alone; a land brick runs `Near::build`, which for a brick far smaller than a texel over a texel the map's bit says has no lake or river near it (`wet_near`) returns `None` from one lookup. The memo keeps each answer for the next ask. The per-thread CPU below is the measure.
- **Per-thread CPU** (`/proc/PID/task/*/stat`, sampled each second, the full-size no-GPU run `a_full_size_run_with_no_gpu`, release, 12 threads, memory pinned to 5300 MiB (`RUN 1` said 5.2 GiB to use both times), `BHAYANAK_WATER_TIER=none` against `ceiling`, one run each on a shared box): the ring loader's ten workers 839 s -> 822 s of CPU, the scene thread's `par_map` threads 261 s -> 217 s, total 1 112 s -> 1 047 s; load 2.1 s -> 1.9 s, level 0 under the camera 2.9 s -> 2.6 s, fill 125 s -> 81 s. **So the reach's cost is below this box's run-to-run spread** (the first `none` run, on a box with a load average of 60, got 3.9 GiB to use and 623 s / 213 s, so it is not comparable). The sampler misses threads that live under a second (the scoped threads of a `par_map`), so the scene figure is a floor for both runs; read the loader's, which is ten long-lived threads, and the totals.
- **Not cheap, on the follow-up list (we decide):** the tier is read once at the Planet's build (a runtime change needs a restart; measured: nothing, it is a restart); the client waits for the renderer's own adapter flag (`Tracer::set_adapter_ray_queries`'s, `Renderer::rt_unavailable`) after the world map is made, so the wait is at most what the window takes beyond the map (0.8 s cached, 25 s built); I could not measure it here (no window or GPU on this box), the 4090's `load` line is the figure; the coarse mixed rock-and-water neighbour and the polar sea's ice edge are buried by the loader and the selection until 3b makes water see-through (`docs/water.md`); the 4090 numbers are the orchestrator's.

## The moving surface (#368, water ticket 2)

What it costs, and what is not cheap. The 4090's `passes[shade]` and `primary` numbers on both profiles are the benchmark job's (`needs-benchmark`); nothing here was measured on a GPU that is not lavapipe, and the numbers below say which they are.

- **CPU:** none new. The water time and the wind are two writes to the frame uniform; the tier is read once. No thread's work changed, so the determinism hashes at 1, 4 and all threads are those of before (the new goldens and the old ones all hold).
- **GPU, per water pixel in `shade_pass`:** the wave layers (4 at the floor, 8 at the ceiling: a `cos` each), the river's ripple (two copies of six `cos`) where the brick has a flow, and the foam's neighbour test within 30 m: up to 4 Voxels in 4 directions, one palette read each, and a second read under it where the first is air or water, so at most 32 reads, with an early out at the first shore found. Open water far from any shore pays all 32, within 30 m only. No new ray.
- **GPU, the frame blend (review of #379):** where the Planet's up has two axes within 0.15 of each other in length (about 6 degrees of arc either side of each of the 12 arcs where the frame switches, so a few percent of a sea's surface) the waves, the river's ripple and the foam's noise are computed in two frames and mixed: twice the layers' `cos`es there, none elsewhere. The wind's projection is a few multiplies. The foam's swash is one `sin`. Not measured on a GPU that is not lavapipe.
- **GPU, in the Reference:** one coin and, with probability F, the mirror's ray (about 2 % at a steep view and most at a grazing one); the water's body path is as it was.
- **Memory:** the G-buffer is 8 bytes a pixel wider (`Rgba32Uint`, 16 B against 8 B): 7.0 MiB at 1280 x 720 traced (the 4090's) and 15.8 MiB at 1920 x 1080; a render target, not part of the scene's 512 MiB. The per-brick scene did not grow.
- **Follow-ups (not cheap), with what is known:**
  - The foam's 32 palette reads on open water within 30 m: not measured on a GPU here (lavapipe is not the 4090); the 4090 run reports `shade`. A coarser test (the two nearest directions, or one read of the Voxel under the surface only) is the fallback if `shade` moves by more than the owner's tolerance.
  - The convergence phase has two water views more (`water_shore`, `water_open`): about 40 % more wall-clock on the 4090's run of the phase (two views against five; at 96 x 54 on lavapipe each took about as long as the golden view).
  - A moving glint under the TAAU's history smears (water pixels with a lighter history, ticket 3b).
  - Far foam beyond 30 m, from the world map (the owner's follow-up).

## See-through and the traced mirror (#369, water ticket 3b)

What it costs, and what is not cheap. The 4090's `passes[water]` (the new timed pass) at the floor and the ceiling, with `passes[shade]` and `primary`, are the benchmark job's (`needs-benchmark`, and `needs-stream-bench` for the beds that are unburied); nothing here was measured on a GPU that is not lavapipe.

- **CPU:** none new. D is one more word of the frame uniform, written with the rest; the tier is read once. No thread's work changed.
- **GPU, `water` pass, per water pixel** (a pixel that is not water returns after two G-buffer reads; the dispatch is one thread a pixel over the traced resolution, 8 x 8 groups, so the machine's whole GPU is used): the straight-on ray, a Voxel walk, at the hit's own level, of at most **76 steps at the floor (2 m, 40 Voxels) and 130 at the ceiling (the falloff's 3.5 m, 70 Voxels) at level 0**, half as many a level up; one `material_at` (a brick-cache read, one palette read in a mixed brick) a step. It ends at the first Voxel that is not water, or at air; water deeper than the falloff, and over the unlisted bricks of a sea, pays the cap, and shallow water is a handful of steps. At the ceiling, one mirror ray (`trace_within` to `frame.gi_reach.x`, the machine's bounce reach), one `cache_incident` read and, where the cell is not there yet or is old (one reader in 16), one `gi_fill` (a sun ray, an emitter sample and a bounce): the cost of one `gi_trace` pixel, for the water's pixels only. The floor casts no ray.
- **GPU, `shade_pass`:** two `textureLoad`s at a water pixel, and the straight-on ray is no longer there (it was not before either); the lit image's pass is not dearer.
- **GPU, in the Reference:** one straight-on walk of the same length at the first hit of every sample on water (the walk is deterministic, so it could be cached per pixel across samples: not done; up to 130 steps a sample at the ceiling).
- **Memory:** two `Rgba16Float` render targets at the traced resolution (the albedo and the mirror): 16 bytes a pixel, **14.1 MiB at 1280 x 720 and 31.6 MiB at 1920 x 1080**; render targets, not part of the scene's MiB. The per-brick scene did not grow, and 3b adds no brick: the limit of the scene (704 MiB) is not touched.
- **Beds seen through water:** the beds within D that 3a un-buries were already drawn. The `needs-stream-bench` label is for them: with the water see-through they are now seen, so a hole or a stall there is a visual defect.
- **Follow-ups (not cheap), with what is known:**
  - **The mirror's target is allocated at the floor too** (8 bytes a pixel: 7.0 MiB at 720p, 15.8 MiB at 1080p), where nothing writes it. Allocating it lazily at the ceiling only is a small change, held back because the tier can change at run time (the `I` key).
  - **A mirror's hit is one sample.** The cache's light at the hit is a mean of many samples, but an unfed cell is one `gi_fill`; the noise is the upscaler's to average. A denoised mirror is not built.
  - **The Reference's straight-on walk is repeated per sample** at a water pixel: up to 130 steps a sample at the ceiling. Cached per pixel it would be once; not measured on the 4090.
  - **Ice edges and coarse mixed bricks** (see `docs/water.md`, "As built in ticket 3b"): a band of deep colour, as wide as the falloff (3.5 m at most), where the bed is buried; loader, selection and memo would change.
  - **A bed in the next level at a ring boundary** reads as deep colour (the walk reads the surface's level only) for a stretch within the falloff of the boundary; walking on into the next level is a follow-up, not measured.
  - **Per-body water colours** (lakes and falls toward the board's variant C, rivers toward A): the Material table has one water colour; a water kind in the side table's entry would carry them.
  - **Clouds are not marched along the mirror ray** (the sky table has them, soft, from #336).

## Look polish (#386, water)

What it costs, and what is not cheap. Nothing here is measured on a GPU that is not lavapipe; the 4090's `passes[water]`, `passes[shade]` and `primary` are the benchmark job's (`needs-benchmark`).

- **The leans' longer see-through walk:** the straight-on ray now walks the look's falloff: **4.33 m for sea and river and 5 m for lake and fall**, against the base D's 3.5 m. At the ceiling and level 0 that is up to about **160 steps (87 Voxels) for sea/river and 184 steps (100 Voxels) for lake/fall**, against 130 steps at 3.5 m; the floor's D of 2 m caps it at 40 Voxels (76 steps) as before. Shallow water finds the bed early; deep water pays the cap. **Not measured on the 4090; record it in the water bench.**
- **The staircase trace:** only a mirror or shadow pixel whose ray meets its own staircase step casts the extra ray (`trace_within` past the step, at most eight steps); a ray whose first hit is stone or sky pays nothing extra. The shadow pass calls the cheap facing test before casting any shadow ray, and non-water shadow rays keep the any-hit `occluded` call.
- **The look once per pixel:** `water_style` reads `water_read`, `water_kind` and `water_look` once per water pixel and passes them to `water_surface` and `water_see_through`; no new texture or uniform.

## Relief drama (#383)

What it costs, and what is not cheap. Measured on the dev box (12 threads, 16 GB, a load of 4 to 10 from other work, release, the 2048² map, `BHAYANAK_NO_MAP_CACHE=1`); `main` is `bdc65f4`, the head is this PR with `main` merged (generator 17). The 4090's runs are the orchestrator's.

| | `main` | head (`strong`) |
|---|---|---|
| map build, 12 threads, seeds 3030886828 / 7 / 123456789 | 19.4 / 20.2 / 19.6 s | 20.7 / 20.7 / 20.5 s |
| the thermal pass in it | 2.27 / 2.86 / 2.37 s | **3.52 / 3.63 / 3.58 s** |
| map build, `BHAYANAK_PROFILE=low-end` (4 threads), seed 3030886828 | 38.6 s | 40.6 s |
| the thermal pass in it | 4.13 s | **6.37 s** |
| the build's peak memory (the process's high-water mark when the build ends, from `gen_cost`) | 844 MiB | 844 MiB |
| CPUs busy in the build (process CPU time over wall time, 0.5 s samples; 12 threads) | 10 to 12 through the stages | 10 to 12; the thermal pass 10.4 to 11.8 |
| canyon / valley share of the land, the three seeds | 0.80 / 0.86, 0.75 / 0.80, 0.87 / 0.84 % | 0.95 / 0.83, 0.88 / 0.77, 1.02 / 0.80 % |

- **The thermal pass** costs 1.2 s more at 12 threads and 2.2 s more on the low end (why is not profiled: the steeper talus leaves more slopes to settle, which is the likely part). It is the same rounds in piece order as before, so the map is the same at 1, 4 and all threads (`the_map_is_the_same_at_1_4_and_all_threads_and_as_the_hashes_hold`), and no CPU sits idle in it. The whole build is 1.3 s (6%) dearer at 12 threads and 2 s (5%) on the low end.
- **Memory:** `uplift` (the plates' uplift byte) now lives through the thermal pass, and `young` (a byte a texel, 25 MiB at 2048²) with it: at most 50 MiB of the build's own, which is under the stream-power stage's peak, so the high-water mark of the whole build is unchanged (844 MiB in `gen_cost`, which also holds the Planet; sampled every 2 s from the start of the build, both versions read the same at every sample).
- **The canyon family** is 0.75 to 0.87% of the land on `main` (the owner tuned it to 0.78% in #292, on the client's seed) and 0.88 to 1.02% with the strong preset: the steeper talus lets more of the walls reach the classification's 120 m at 10 texels. Recorded, not retuned; the valleys did not move (0.77 to 0.83%).
- **The generator's cost** (`gen_cost`, one thread, `--stride 4`, five runs, medians, µs a brick; a load of 6 to 10 from other work, so the second figure of each pair is a rerun back to back): spawn ring 4.77 → 4.68. **A forest at the same place** (face 3 texel [251, 195], the `main` set's: the Temperate forest's middle, which moves with the map, so I held it by hand): **10.40 / 10.46 → 11.14 / 11.19** (+7%), 2 267 524 → 2 268 036 bricks; the trees' pre-check reads `Detail::height_bounds_at` and `height_bounds_near`, which now read the ridged layer's wider `ridged::REACH` (72.1 m, against 13.4 m): the bounds are looser by about 60 m, so more bricks of a forest's ground are worked out (decided by bounds 95.0% → 93.6%). That is what the +0.7 µs is. The other sets are on other ground (the map changed: the highest texel, the coast, the river, the border and the forest's own middle all moved) and are not pairs: range 5.82 → 9.22 (the new highest texel's ranges, 7 985 → 7 994 m, are rougher: more of its bricks are worked out), coast 7.90 → 5.10, river 13.45 → 20.69, border 7.37 → 6.39, forest at its new middle (a river site, all of its bricks with water near) 10.26 → 27.57, steep 34.10 → 43.13 (bricks 25 014 both; decided by bounds 54.5% → 43.6%). Recorded, not gated (owner, 2026-12-10).
- **The rock's slope per texel (round 3, #383):** `Blend::slope` is the bilinear blend of each texel's central-difference steepness, so `fields_and_blend_at` (and `elevation_cell`) read the elevation of up to 16 texels (the corners and the four neighbours of each) and not 4. Measured (`gen_cost`, one thread, `--stride 4`, 3 runs, medians, a load of 5.7): spawn ring **5.07** µs a brick (4.68 before, +8%, 95.7% decided by bounds), range 9.60, coast 5.49, river 20.98, border 6.82 (the sets' places moved with the map and the loads differ, so only the ring is compared). **Follow-up (we decide):** the steepness of a texel is a pure function of the map; a per-texel byte in the record (25 MiB at 2048²) or a small per-thread cache of the last cell's four steepnesses would take it back to 4 reads; not done, for the cost is under 0.4 µs a brick and only on bricks that are worked out Voxel by Voxel.
- **The river cache** (`Near::for_texel`): a point's rivers are made for the four corners of its texel, once, and kept while the points asked are within the corners' hull (`Near::covers`), so what a lookup finds does not depend on where the cache was last or on how far a walk has gone. A texel with no river within three texels is still one bit's lookup. The test of the river cliffs walks one cache over the whole profile now (it made a new one every 20 m, to hide this), and passes with 0 cliffs, 0 walls and 6 excused falls in 7 377 profiles.
- **Not cheap, on the follow-up list (we decide):**
  - **Tighter bounds for the trees' pre-check**: the ridged layer's `REACH` is the sum of the strongest preset's amplitudes (72.1 m); the plants' bounds could read the preset's own (the `mild` and `medium` ones are 16 m and 47 m) or, better, the amplitude at the slope and height of the box (the layer's strength is 0 below a slope of 0.03 and a height of 100 m), which would take back most of the +7% on gentle ground. Not done: it changes what a box says it holds and so needs ADR 0012's proof again.
  - **The thermal pass's extra 1.2 s** (2.2 s on the low end): not profiled, no idea yet whether it can be cut; the pass keeps 10 to 12 CPUs busy, so the cost is work and not idle threads.

## Clouds, the look (#338)

The look changed constants and the shape of the puffs' density (round 7: one broad, size-scaled Worley billow field as edge erosion of a smooth weather shape, two-octave weather noise, no detached crumbs; crisp edge, near-surface wisps, deterministic light steps and brighter puff lighting; round 8: a second finer cauliflower billow in the shape, asymmetric lobe gain, a rounded shoulder/dome height profile, a one-octave weather field and a widened light-density edge ramp for the light march, shadow map and density cache; round 9: cumulus weather sampled with height, stronger gated cumulus billows, a -0.38 cumulus soft light ramp and tower weather weights `0.45, 0.45, 0.10` removing the 1.4 km fin scale; puff empty-air stride 1.25 up to 2.0 step), and lifted the puffs' key light; no budget or scaling changed (the ladder and the controller are 1c's) and no new pass was added. What it costs: the march's counters at the floor tier are in `docs/clouds.md`, "As built (slice 1d, #338)": round 9 against round 8 is cumulus 37 517 to 38 916 steps and 27 540 to 25 760 light samples (64 676 total samples against 65 057, -0.6%) and tower 35 509 to 35 742 steps and 43 860 to 43 828 light samples (+0.3%), with deck 33 397/39 192 and sea 9 671/15 052 unchanged (round 8 against round 7 was 40 346/26 128 to 37 517/27 540 cumulus, 35 881/43 696 to 35 509/43 860 tower, 39 888/41 432 to 33 397/39 192 deck, 9 530/14 744 to 9 671/15 052 sea). Each density and light sample makes one more Worley lookup for the finer cauliflower billow where 2a6c088 made two; round 8 removed the puff's second near-surface density evaluation and round 9 recombines the same two billow samples and adds no texture lookup, pass or image, and the cache still fills with one evaluation a cell. The distance-based puff stride and the cache probe on long empty strides add no pass and one or two cache taps on a ceiling empty-air stride over 60 m. The GPU times are the 4090's run.

- **Not cheap, on the follow-up list (owner decides):**
  - **The light march's samples rise** where there is now cloud to light (cumulus 9 156 to 27 340 on the floor view, 12.9 a cloud pixel against 14.6 in 1c; tower 33 972 to 40 068, 17.4 against 54): the sky was empty before. The floor tier reuses a lit sample's optical depth for 120 m along the ray (`cloud_control::light_reuse_for`); every tier above light every sample, and a reuse there (or one light march for a few samples of the same ray) is the likely saving at the ceiling; not profiled. The controller's `RUNG_GROWTH` (1.3 for every rung) is not changed: the 4090's run measures each rung's growth first (the octave rungs change only the scatter's ALU loop, the extras rung runs two `hazed` calls a lit sample).
  - **The TAAU still refilters the clouds** (`docs/clouds.md`, "Open in the build"): composite after the upscale, or give the cloud its own history.
  - **The floor tier's sparse far stride can still miss a thin lobe** (the ceiling probes the density cache mid-stride when the stride is over 60 m and takes 60 m there; the floor has no cache and keeps the old stride): a cheaper far-stride test for the low end, whose cost on the 4090 needs measuring.
  - **The night sky's brightness** is the atmosphere's and the exposure's; the board's "darker night, violet kept" needs a change there.
  - **A look picture depends a little on the views before it** through the renderer's world-space radiance cache (up to 15 levels of 255 by day and 50 at night between a view drawn alone and the same view in a whole run, with the sky clear as well): a reset of the radiance cache would make them independent. The cloud pass's own state is reset for every picture.
  - **The pictures are of the machine's own ceiling** (cascades 2 or 3 by the free memory), so a run on another machine or at another free memory differs a little.

## Leaf translucency (#402)

What it costs, and what is not cheap. This is a Materials and renderer change only: the generator's
output, `GENERATOR_VERSION`, the goldens and the determinism hashes do not move. The 4090's
`passes[shadows]`, `passes[gi]` and `passes[primary]` on both profiles are the benchmark job's
(`needs-benchmark`); nothing here was measured on a GPU that is not lavapipe.

- **CPU:** none new. The shadow-ray depth is one word of the frame uniform (`frame.gi.w`), read
  from `machine::profile()` with the clouds' `MachineClass` pattern (`leaf_transmission_depth`)
  and the **active backend**: 4 at the floor (the low-end profile and the compute tracer, whichever
  the adapter), 6 in the middle, 8 at the ceiling (12 threads and 24 GiB with the hardware
  ray-query backend active). Offscreen pins the floor so goldens do not depend on the machine. The
  worst-case error of the bound is `T_max^D` of the direct light behind more foliage than the
  bound, where `T_max = 0.30` is the largest foliage transmission: 0.81% at the floor and 0.0066%
  at the ceiling, inside ADR 0005's 1% rule and in its bias ledger. Both views read the same word,
  so they agree at every machine; the table-load check holds `max(colour) * (1 + T) + T <= 1` for
  every Material (the seven bright foliage transmissions were retuned).
- **GPU, each shadow ray through foliage:** a foliage Voxel is crossed by finding its exit face
  (`hit_exit_t`, the level-0 box rebuilt from the hit's level) and starting the next walk just past
  it (`advance_ray`), losing the Material's `transmission` per level-0 Voxel (a level-L Voxel loses
  `share^(2^L)` and counts 2^L toward the cap). A shadow ray that hits no foliage is the old single
  walk plus one table read (`materials[2].w`); a ray through `k` foliage level-0 Voxels pays `k + 1`
  walks on the compute tracer, up to the machine's bound (so up to 5 walks under a canopy at depth
  4, and 9 at depth 8). On the hardware backend `occluded_any_hit` runs an any-hit ray query first:
  no candidate box is 1, an opaque hit is 0, and only a ray that met a box runs the nearest-hit
  `trace_through` walk; emitters and the Reference's next-event samples use the same
  `trace_through` walk, so no new pass or buffer exists. The leaf lobe itself is a cosine and two
  `max`es.
- **Memory:** none. The Material record stays four `vec4`s (the transmission lives in record 2's
  unused `w`), the frame uniform is unchanged in size, and no scene buffer or texture grew.
- **Follow-ups (not cheap), with what is known:**
  - **A shadow ray through foliage restarts the walk per leaf Voxel: the compute tracer pays up
    to 5 walks under a canopy at depth 4** (and up to 9 at depth 8 on hardware), and every
    `shadows`/`gi` landing ray that meets a crown pays it. On the 4090 the compute tracer's
    `passes[shadows]` and `passes[gi]` p95 against main are what record whether it matters; a
    continuation walk that skips the per-level clipping and region search between leaves would take
    the cost down to one walk, not done here to keep the sparse-brick work (#380) and the
    brick-fetch functions untouched.
  - **Indirect transmission and sky transmission through leaves are not in the shared model.**
    Both views sample direct sun and emitters through a leaf, and both stop bounce and sky rays at
    the first leaf; the shared model is exact for that (ADR 0005's "Leaf translucency" row). A
    full thin-leaf BSDF for indirect paths is a later extension; it would double the bounce work
    in a forest and needs its own depth bound.
## Sparse brick index (#380)

What it costs, and what is not cheap. The `Scene` mixed-brick record keeps palette indices only for set Voxels, in occupancy-mask order (a Voxel's slot is the popcount of the mask bits before it), and a brick whose palette has one entry (one Material plus air, or a one-Material brick carrying a water entry) stores no index words at all. The CPU `BrickStore`/`BrickView` and the tracer's CPU reference use the same sparse layout; the compute and hardware ray-query shaders rank the hit Voxel by popcount and skip the index read for a one-entry palette (`trace.wgsl` `mixed_material`, `water_entry`). The generator's Voxels, Materials and `GENERATOR_VERSION` are untouched: `planet-gen`'s golden hashes pass unchanged.

- **Measured on the dev box** (12 threads, 16 GB, shared with other work; release; the test Planet's Temperate forest, `cargo test --release -p render --test streaming print_the_scenes -- --ignored --nocapture`, baseline `c0728e7c` against the head): scene words per level, and the scene's used size, at 4 m and 50 m above the ground, with the plants and cover and without them. The brick counts and refs are identical before and after; only the words change. Words are 32-bit.

| level | with plants, 4 m: before -> after (change) | without plants, 4 m: before -> after (change) |
|---|---|---|
| 0 | 132 515 -> 84 402 (-36.3%) | 45 016 -> 34 559 (-23.2%) |
| 1 | 171 085 -> 115 047 (-32.8%) | 48 280 -> 39 486 (-18.2%) |
| 2 | 210 743 -> 136 662 (-35.2%) | 41 752 -> 33 695 (-19.3%) |
| 3 | 200 220 -> 138 334 (-30.9%) | 45 934 -> 37 924 (-17.4%) |
| 4 | 187 835 -> 130 955 (-30.3%) | 63 410 -> 54 854 (-13.5%) |
| 5 | 173 915 -> 120 242 (-30.9%) | 71 162 -> 60 065 (-15.6%) |
| 6 | 144 436 -> 104 656 (-27.5%) | 72 267 -> 59 031 (-18.3%) |
| 7 | 130 831 -> 98 329 (-24.8%) | 90 745 -> 74 480 (-17.9%) |
| 8 | 106 779 -> 80 017 (-25.1%) | 88 115 -> 66 535 (-24.5%) |
| 9 | 88 610 -> 60 995 (-31.2%) | 87 983 -> 60 960 (-30.7%) |
| scene, used | 7 968 KiB -> 5 668 KiB (-28.9%) | 4 383 KiB -> 3 428 KiB (-21.8%) |

At 50 m over the same forest the scene's used size is 5 574 KiB -> 4 037 KiB (-27.6%) with the plants and 3 668 KiB -> 2 844 KiB (-22.5%) without them. This is the #376 probe's model on a test Planet view, not the client's real-time 4090 peak: the 4090's `--streaming --real-time` `scene_used_peak_mib` is the orchestrator's measurement (640.0 MiB on `632d1e1`; 646 MiB with the cover; if it drops under 512 MiB the 512 limit can be proposed to be restored). `--profile low-end` was not measured here beyond the test Planet and the lavapipe tests.

- **GPU, per hit in a mixed brick:** the compute DDA and the hardware ray-query DDA both pay one rank calculation in `mixed_material` (one popcount of the lower bits of the hit's mask word plus a popcount of the mask words before it, up to 15 words), and `water_entry` sums the 16 mask words for a brick with a water entry; a one-palette brick returns after one palette read. That extra ALU work on the walk is the cost the `needs-benchmark` 4090 run measures (`primary`, `water`, `reference`, `shadows`, `gi` timings against `main`). No GPU timing was run here (no 4090).
- **CPU:** the brick store's sparse indices shift their packed slots when a Voxel is added or removed below existing slots (at most 512 entries per `set`/`clear`), and `Scene::mixed_words`/`encode_mixed` count mask bits when packing a brick. The generator's Voxel-by-Voxel writers no longer insert or remove one Voxel at a time on a non-empty brick: `Planet::carve` collects a `VoxelMask` and calls `clear` once, the exposure, tree/crystal writers collect masks per Material and apply them in one pass with `fill_masks`, and the terrain build collects per-Material masks and calls `from_masks`, so a brick stays O(512) rather than shifting slots per Voxel. The generator output is unchanged (`planet-gen` golden passes). On the test Planet the probe's scene-thread work is the same brick count, with about a fifth to a third fewer words to pack and upload. The client's `WORDS_PER_BRICK` sizing constant goes 39.0 -> 30.0 against the new measured 33.973 words a brick (the test Planet's stepped run), shrinking the scene's first reservation and the GPU's bricks buffer by 23%.
- **Follow-ups, not cheap:** the short-term rank popcount on every mixed-brick hit is not cached across the walk (a running rank in `walk_brick` would avoid the per-hit popcount at the next brick if a profile shows it); the 4090's scene peak, low-end profile and pass timings are still to be measured; the earlier #205 table's estimates are superseded by the measured figures above.

## Standing Formations (#302)

What the spires, sea stacks, arches (with their windows) and leaning cliffs cost. Measured on the dev box (12 threads, 16 GB, other builds running, so the spread is wide), release, the 2048² map of the client's seed, `cargo run --release -p planet-gen --example standing_cost`; the 4090's runs are the orchestrator's.

- **The allowances** (`formation::Allowed`, one bit a texel for each added kind, 3 MiB a kind at 2048², 12 MiB for the four): built once by `Formations::new` in rows of the map on all the threads (`machine::par_pieces`, concatenated in row order): **0.38 to 0.39 s at 12 threads and 1.1 to 1.3 s at 4 (`BHAYANAK_PROFILE=low-end`)** for the four kinds' 100 million texel tests, with the cheap `Kind::may_allow` first. `standing_cost` times `Planet::from_shared_map` against `Planet::without_standing_kinds`, so this is the game's one scan (the earlier 0.72 to 0.77 s and 1.8 s were two scans, because `from_shared_map(..).with_formations(standing_kinds())` built the standing kinds twice). It is in the Planet's build, on the critical path of the first brick. Memory 12 MiB, inside the scene's 704 MiB (the Planet's, not the scene's).
- **The generator's cost** (one thread, a ring of 30 m round the ground at three places of each kind, every 8th brick, medians of 3 runs, µs a brick; the base is the same bricks of a Planet without the kind, back to back): **spires 9.22 -> 9.83 (+6.6%), sea stacks 4.66 -> 5.22 (+12%), arches with windows 6.36 -> 9.97 (+57%), leaning cliffs 9.38 -> 11.36 (+21%)**. These are at the places where a shape is in the ring, which is a small share of the Planet; a brick far from every allowed texel asks for nothing (`Allowed::near`, a few bit reads). Recorded, not gating (visuals first). Spires have no allowed texel on the game's map now (the Glacial peaks' spires were removed, owner, 2026-12-13), so the example reports no sites for them; the spires figure above is from when Glacial peaks listed them.
- **The windows' gate** (`gen_cost --stride 4 --runs 3`, one thread, head against head with `Windows` removed from `standing_kinds`, the two run at the same time on the dev box at a load of about 2, on the game's seed with the Spawn unchanged; medians in µs a brick, with run ranges that did not overlap on the spawn ring, range and coast):

  | set | head | no Windows | |
  |---|---|---|---|
  | spawn ring | 6.14 | 6.00 | +2.3% |
  | range | 6.34 | 6.22 | +1.9% |
  | coast | 7.03 | 6.71 | +4.8% |
  | border | 8.01 | 7.87 | +1.8% |
  | river | 22.67 | 22.47 | +0.9% |
  | forest | 30.97 | 30.77 | +0.6% |
  | steep | 53.4 | 53.3 | noise |

  None of these places has an arch. That cost came from `Windows` being a carving kind with `Allowed::none` and a band 150 m above the Relief: every brick in that band ran `carvers_near` for both carving lattices, and the result was unused for a brick wholly above the ground. Now `Kind::allowed_as` has the windows share the arches' bits (`Allowed`), `carvers_near`, `may_carve` and `may_carve_box` gate on them, and a brick wholly above the ground with no added shape near it skips the carving search. Recorded, not gating (visuals first).
- **Coarse levels:** `Kind::seen_at(size)` leaves the standing kinds out of every brick above level 10: a level-15 brick's box is millions of the cliffs' 200 m cubes, and asking was minutes a golden test (`golden_coarse_brick_hashes`); now 0.2 s, the same hashes. The arch fins are asked through level 10 by the volume of the biggest fin (`size³` against its bounding box), keeping the normal 1.5× rule. The leaning cliffs are asked through level 9 only (2026-12-23; they were asked through level 10, by the biggest slab's volume), since a slab is under one Voxel thick from level 10. The land sweep (release, dev box at load 32 to 37, old and new alternated, 3 rounds): level 10 was 240 to 288 µs a brick and is 191 to 257 (means 267 and 218, −18%); 4 of 6750 land bricks changed (18 Voxels of 1.71 M solid, 13 of them air to solid or back); levels 9 and 11 are bit-identical.
- **Not cheap, on the follow-up list (we decide):** the arches' cost per brick (16 boxes a band, each a `Shape::value`; a bound per piece before the pieces would cut it); the cliffs' 27 cubes of 200 m a level-0 brick (a lattice of 200 m with an overhang of 200 m: a cube of 400 m would take 8); the Allowed scans are 0.38 to 0.39 s of the Planet's build that could be cut by reading the map's texels in rows once for all four kinds instead of once for each.

## Weather on the CPU (#340, clouds slice 3a)

What it costs, and what is not cheap. Measured on the dev box (12 threads, 16 GB, shared with other work, so the wall times are noisy), release, the 2048² map for the bake and the test Planet's Climate grid at a fixed 32 cells a face for the maps. After the #449 review's fix round, the Climate grid is one fixed power-of-two grid for the Planet's radius (each cell at most 2 km), is not stored in the map cache, and is rebaked in parallel on a cache load.

- **The Climate grid's bake** is a new stage of the world map's build (`BuildTimes::climate_grid`): **32.7 ms** on 12 threads and **54.1 ms** on `BHAYANAK_PROFILE=low-end` (4 threads), inside full 2048² builds of 40.5 s and 96.5 s on the loaded box, same map hash `0xaba3d0b54270e1e6`; the low-end peak was 800 MiB. Both use the same fixed grid for the radius: at 320 km 256 cells a face (393 216 cells, **3.0 MiB**), averaging the 8 x 8 world-map texels each cell covers (48.1 million texel reads in all, integer sums); at the 100 km home radius #397's map uses 128 cells a face (98 304 cells, **768 KiB**, 1.23 km cells), sampling up to 8 x 8 texels of each cell. The measurement here is the 320 km grid. A cache load rebakes the same grid with the climate wind pass on the load's threads; a 2048² cache hit took 2.3 s in all (the file read was 2.0 s before the fix on a quieter box), and the grid does not grow the map file or change its `BVXWMAP7` format. The fixed grid is inside the low-end floor's time and memory (3.0 MiB against 5 GiB, 54 ms against the 96.5 s build).
- **No per-brick cost.** No terrain generator code changed (`Planet::brick`, detail, formations, rivers, caves, Plants, cover and the world-map texels are untouched; the map hash and all golden brick hashes pass unchanged). `gen_cost --stride 4 --runs 3` on this shared box (many other agents, so the wall clock was 3 to 4 times the CPU time) read the spawn ring at a median of 13.76 to 19.97 µs a brick of wall time and 8.99 to 9.86 µs of CPU across two runs (against the quiet-box baseline's 5.07 µs, #383): that is the box's contention and cache pressure, not a change in the per-brick path.
- **The Weather maps** (`cargo run --release -p planet-gen --example weather_cost`, per map; the box was less loaded than the first run and parallel speedup is visible):

  | Plan | Map | Cells | 1 thread | 4 threads | 12 threads | Refresh (camera / orbit) |
  |---|---|---|---|---|---|---|
  | floor (low end) | camera | 32 x 32 | 2.4 ms | 2.0 ms | 2.5 ms | 0.5 / 2 s |
  | floor | Planet | 6 x 32² | 17.8 ms | 8.9 ms | 7.8 ms | 2 s |
  | default | camera | 64 x 64 | 14.7 ms | 5.5 ms | 9.9 ms | 0.25 / 1 s |
  | default | Planet | 6 x 64² | 70.5 ms | 37.0 ms | 28.6 ms | 1 s |
  | ceiling (12 threads, 24 GiB) | camera | 128 x 128 | 46.1 ms | 17.6 ms | 16.2 ms | 0.1 / 0.5 s |
  | ceiling | Planet | 6 x 128² | 313 ms | 104 ms | 71.5 ms | 0.5 s |

  The wall times move with the shared box's load (the CPU cores shown by the example were 0.6 to 3.6), and the same hash printed for all three thread counts. The work per cell is about 2 to 2.5 µs: four gradient-noise calls, two kinds of system each checking the current and previous slot (with their own birth times) and 27 cells with a reach precheck before each hash, and the climate-to-fields arithmetic. Both maps are filled in fixed pieces of 64 cells with `par_chunks`. The orbit map's own interval is 4 times the camera's, so the ceiling's 71.5 ms map (about 140 ms of CPU) is refreshed twice a second instead of ten times.
- **Not cheap, on the follow-up list:**
  - **The weather maps are CPU arrays only.** The cloud pass still reads its uniform `WeatherOverride` (the seeded sample's dominant regime, cover, wind and time); uploading the camera map as a texture and the weather fields into the pass's density function is the next slice's interface, and the orbit stand-in (slice 5) would read the coarse map.
  - **The seeded Weather is not yet the window's default.** The debug keys still drive the override and `Weather::seeded` is the tested conversion; wiring the client to evaluate the camera map on a background thread and feed it is a follow-up, so nothing on screen moved in this PR.
  - **Two 3D lattices per sample, now over two slots.** Fronts and storm cells each check 27 cells in the current and previous slot (with the reach precheck); a surface (cube-face) lattice would cut that by about three times, and an incremental update reusing the previous map's systems would cut the camera map's cost again. Not done: the cost is measured above and the floor has no stall.
  - **#425 overlap.** The Weather reads the Climate's band constants and has `Weather::with_band_scale`, fronts and the camera extent scale with the Planet's radius, and storm cells keep their real size; #425 now passes the Climate's `band_scale` through `Weather::from_map` and merged `climate::Grid::build`'s signature. The subtropical ocean proxy still uses the home latitude ratios.
  - **The Weather's constants are a first pass** (cover, the regime weights, front and cell rates, rain thresholds, winds) and wait on look-dev and slice 3b's Landform modifiers, sea, Biome columns, 5 km blends and Seasons.

## Paging the bricks (#438)

What it costs, and what is not cheap. Measured on the dev box (12 threads, 16 GB, no GPU,
lavapipe; a shared box, so the bench's timings mean nothing; the memory figures are the scene's
bytes); the 4090's pass times, streaming peaks and the past-2-GiB run are the orchestrator's
(`needs-benchmark` and `needs-stream-bench`).

- **The layout.** `ScenePaging` (`crates/render/src/paging.rs`) picks a page of a power-of-two
  number of words, at most `min(1 GiB, max_storage_buffer_binding_size, max_buffer_size)` and at
  least 128 MiB where the device allows it; it is not capped by the profile's scene budget. The
  number of pages is `ceil(profile budget / page)`, clamped to the storage bindings left after the
  nine other storage buffers (`OTHER_STORAGE_BINDINGS`, counted from Naga's reflection of the
  shaders by a test) and to the 2^31-word address ceiling (bit 31 of a `brick_refs` word is
  `SOLID_FLAG`). Pages are plain separate storage bindings, bindings 4 onwards, allocated lazily
  on the GPU. The scene's in-use budget (`budget_words`) is the profile's budget
  (`machine::Profile::scene_budget`: 4 GiB default, 512 MiB low end), capped by `page * pages`,
  less a fifth of it for the growth a quarter-length growth step needs. The CPU packer keeps every
  mixed-brick record inside one page (`DEFAULT_BRICKS_PAGE_WORDS`, 128 MiB of bytes, so a larger
  device page is a whole number of layout units and no brick crosses it); `trace.wgsl`'s
  `brick_word` selects the page from the high bits of the word offset and the word's index in the
  page. One page is compiled apart as `bricks_0[at]` with no shift, mask or compare. The hardware
  backend's boxes (`hw_boxes.wgsl`) and the Reference use the same function; no other reader of the
  bricks exists.

  | Device limits | Page | Pages | Address space | Scene budget (gate) |
  | --- | --- | --- | --- | --- |
  | 4090 / NVIDIA (binding 2 GiB − 1, allocation 4 GiB − 2 MiB) | 1 GiB | 4 | 4 GiB | 3.2 GiB |
  | AMD (binding 2 GiB − 1, allocation 2 GiB) | 1 GiB | 4 | 4 GiB | 3.2 GiB |
  | Intel Arc (binding 1 GiB − 4, allocation 4 GiB − 64 KiB) | 512 MiB | 8 | 4 GiB | 3.2 GiB |
  | Low-end profile (512 MiB budget, binding ≥ 1 GiB) | 1 GiB | 1 | 1 GiB | 409.6 MiB |
  | Old 128 MiB binding (binding room for 32 pages) | 128 MiB | 32 | 4 GiB | 3.2 GiB |

  `max_buffer_size` caps one page and each unpaged buffer, not the sum of pages: AMD gets four
  1 GiB pages, not 2 GiB of scene. The low-end profile's one 1 GiB page leaves address room for the
  rings' ~2× reserve past its 409.6 MiB gate. Where the profile knows the card's VRAM,
  `Profile::scene_budget` also caps the budget at the research's section 11 arithmetic: half of
  VRAM less the Windows/driver share (512 MiB on a 4 GB card, 1 GiB above) and the non-scene
  buffers (1.1 GiB compute, 1.9 GiB hardware), held between the 512 MiB floor and 4 GiB ceiling.
  A 4 GB 8-thread hardware card gets 842 MiB (674 MiB after growth reserve), a 4 GB compute card
  1.2 GiB (floored to 512 MiB only at or under 4 threads); the adapter's own VRAM is still not
  read (`video_memory: None` on the default profile), so that cap applies when a flag or the
  environment gives it.

- **Memory on this box.** `client --profile low-end bench --short --no-convergence` on lavapipe
  (binding 128 MiB): "the Planet takes **2.2 MiB** of GPU memory" before and **2.2 MiB** after.
  The `--streaming --real-time --short` low-end smoke run on the test Planet reported
  `scene_used_peak_mib` **2.85 MiB**, `scene_reserved_mib` **5.58 MiB**,
  `scene_gpu_peak_growth_mib` **8.4 MiB** and `scene_gpu_peak_rebuild_mib` **11.4 MiB**, holes 0.
  A ring scene's pages are allocated at the device page size, so a page that fills is followed by
  a new page with no old page copied; a flat scene (the patch bench and its tests) allocates pages
  to the scene's reserved extent, so small scenes keep their small buffers, and a page whose
  reserve grows before it is full grows and copies only itself (`SceneBuffers::ensure_pages`). A
  ring rebuild reuses the fixed-size page buffers and writes the new words into them, so it does
  not hold two sets of pages. On the 4090 the full-size 491 MiB scene's 1 GiB page replaces the old
  ~971 MiB reserved single buffer; the streaming run's `scene_used_peak_mib` and
  `scene_gpu_peak_growth_mib` are the orchestrator's figures.

- **GPU cost of the page read.** Measured on lavapipe with a `ScenePaging` whose only difference
  is the declared page count, on the reference-golden patch view at 96×54 (release):
  **1 page (the direct `bricks_0[at]` read, as `main`): median 17.4 ms** over 6 frames (14.4 to
  21.8); **4 pages: median 12.0 ms** (11.4 to 12.0); both images had the same hash. The difference
  is software-driver noise on a shared box, not a slowdown from paging. No GPU timing was run
  here: the 4090's `needs-benchmark` run decides the hot-loop cost, and if it shows the page
  branch, the next step is one compare for page 0 before the chain (already first) or recompiling
  the shader for fewer declared pages when a page is added.

- **Per-thread CPU samples.** `client bench --streaming --real-time --short --size 1x1 --runs 1
  --no-convergence` under `BHAYANAK_PROFILE=low-end` (pinned to 4 CPUs), sampled from
  `/proc/PID/task/*/stat` every 100 ms. Before (`origin/main`) and after (this branch): wall 118.9
  s vs 124.5 s, process worker CPU 310.97 s vs 327.00 s, `scene` thread CPU 7.09 s vs 8.46 s,
  `ring loader 0`/`1` CPU 5.28/5.31 s vs 6.41/6.45 s, llvmpipe threads 0.68–0.72 s each both.
  The scene and loader threads moved by the same ~19–21% (shared-box drift); the scene share of
  process CPU is 2.3% vs 2.6%. The new per-round work is one device-cap check; the rare
  `recover_size_limit` path is not hit in this smoke run. `scene_thread` reports pack 239 ms
  (arrive 158 ms) and coarse 72 ms on the branch.

- **No new serial hot path.** The page layout is computed once per device; the scene packer's extra
  check is one division and a copy only when a record would cross a page boundary. The packing is
  the same at 1, 4 and all threads: the goldens and determinism hashes pass unchanged.

- **Tests.** `crates/render/tests/paging.rs`: the flat 1024-word 4-page scene is bit-identical to
  one page on compute and the Reference, and on the hardware backend where it runs; a scene that
  needs more pages than it has is a hard `Err` (not cut off); the multi-page streaming ring test
  streams 256 bricks through two 4096-word pages, adds the second page mid-stream, checks the GPU
  made that page once, checks `holes = 0` at every update, steps the camera out and back so one
  uploaded copy crosses the page boundary (the tracer splits it at the page), and compares the
  compute render, Reference and the hardware box pass with the same ring scene at the default
  layout (`crates/render/src/scene/rings.rs` checks pack and `rebuild_after_limit` return
  `BufferLimit` over the limit). `crates/render/src/paging.rs`: floor/ceiling, 4090-class 4×1 GiB,
  Arc 8×512 MiB, AMD 4×1 GiB, low-end one 1 GiB page with room for the reserve, binding-room cap,
  VRAM floor/ceiling, and the `BHAYANAK_BRICK_PAGE_MIB` override (power-of-two MiB the device can
  bind, else warned and ignored). `bins/client/src/streaming_tests.rs`: the device-cap test
  asserts the tight budget and holes = 0, and a new test forces `recover_size_limit` from a
  `BufferLimit` with a budget above the scene and asserts coarsening, no fail, holes = 0 and
  `bricks.len() <= bricks_words`.

- **Not cheap, on the follow-up list (owner decides):**
  - **A page grow copies the page.** A flat scene page whose reserved extent grows beyond its
    current capacity copies that one page on the GPU (up to its device page size; ring pages add
    a new fixed page without copying, and a ring rebuild reuses its pages). On the test Planet the
    short run's `scene_gpu_peak_growth_mib` was 8.4 MiB; the 4090's `scene_gpu_peak_growth_mib`
    measures it at full size.
  - **The adapter's VRAM is still not read** (done in #646), so the 4 GB card cap only applies when a flag or the
    environment gives `video_memory`; the default profile's budget stays the 4 GiB ceiling until
    follow-up 4 of the hardware research.
  - **The 4090's pass times, streaming peaks and the run past 2 GiB** are not measured here
    (lavapipe, no GPU): the orchestrator's report answers the acceptance. The past-2-GiB command is
    `client.exe bench --streaming --real-time --bias 0.7 --no-fail`, and `scene_reserved_mib` >
    2048 is the line showing the old 2 GiB wall is gone.

## Bounce reach (#406)

- **Follow-ups, not cheap:** a runtime rung on the cloud controller's ladder so a small GPU on a
  big-CPU machine lowers the reach when its `gi` pass is over budget: today the tier keys on the
  CPU's `MachineClass` and whether the active backend is the hardware ray-query one (the compute
  tracer is the 820 m floor), and `window.rs` rebuilds do not lower it at runtime. The 1.6 km,
  6.6 km and 13 km costs on the 4090 and the `far_landscape` FLIP error against the Reference are
  not measured here: `client bench --gi-reach` and `client lookdev --gi-reach` run them, and the
  report's `machine.gi_reach` records the reach that ran; the ADR's 1.42 and 2.73 ms at 3.3 km are
  projected until that run replaces them.


## The Spawn (#296)

The Spawn search runs in the world map's build, on the machine's threads (`planet::spawn::find`), after the texels and before the map is stored. Measured on the dev box, 14 threads, the client's seed on the 2048² map, release: the map build was **19.46 s**, of which the Spawn stage was **0.63 s** (the previous Spawn rule cost nothing in the build), within the 2-minute build (another loaded run: 27.2 s and 0.70 s). The stage searches 512 seeded tries per rule set in fixed pieces of 8 on `machine::par_map`; its temporary range-target list holds the Range texels 2 km or more above the sea (about 1.5 million on this map, a `Target` of 40 bytes each, about 60 MiB held during scoring), and the line-of-sight tests sample the map levelled at half a texel. It is the same Spawn at 1, 4 and all threads (`golden_spawn`). **World-map build peak RAM on `--profile low-end`** (`client map-build --profile low-end --no-write`, 4 pinned processors): **920 MiB** (`VmHWM`), in a build of 41.28 s with the Spawn stage 1.34 s, under the 5 GiB of the profile. **Per-thread CPU of the Spawn stage** (`/proc/PID/task/*/stat`, sampled every 20 ms in a 12-thread build): 4.25 core-seconds of CPU over the 0.70 s stage, about 5.9 cores on average in the sample window; the evaluation scope ran 12 threads for 0.27 s (each 0.24 to 0.27 s of CPU, 12 busy at the peak) and the scoring and range-target scopes used further 12-thread scopes. The stage is parallel, not serial. **What it adds to the process's peak:** an A/B on the same box and release of the 2048² map, `origin/main` (generator 23, no Spawn search) against this head (generator 24), measured peak `VmHWM`: **840 MiB** (build 18.91 s) to **936 MiB** (build 19.46 s, Spawn 0.63 s), **+96 MiB**; it is the 60 MiB target list plus the parallel row vectors and flat copy (about 120 MiB transient) freed before the map is returned, and the retained `Spawn` is 119 bytes. The 4090's `whole_process_peak_mib` is the OS high-water since process start, including the normal bench's full-size Planet generation, rendering and driver allocations before the real-time run, and is not gated; the gate's scene peaks (713.6 MiB default, 279 MiB low end) are unaffected by that high-water number; the `Ground::RATE` 1024→1345 change keeps the same 262,144 fixed slots (ground bytes at most 14,356,404 each side in the kilometre walk) and its fill scratch is at most 1,345 coordinates (16 KiB), so neither explains a GB.

- **Done (#573, PR #723):** the range-target list is no longer made for the whole map. Targets are found in blocks of 64 x 64 texels, only within 30 km of a try being scored, and the search stops at the first try with the best score. The same Spawn, old against new, on five 4096 maps (50, 100 and 200 km): 48 to 130 s of wall before, 0.9 to 6 s after, on 5 logical processors of a loaded dev box (load 10 to 38; the table is on the docs PR). The build's peak memory and per-thread CPU were not sampled again. The entry as it was: `best_view` checks its ~1.5 million range targets for every candidate, and the target list is rebuilt by scanning every texel for each scoring stage and held as 1.5 million directions (about 60 MiB); a per-face spatial index would cut both the per-candidate checks and the list's memory, and a smaller rank+texel target (with the direction computed only for targets within 30 km) would shrink the build's memory and scan time too. The stage's 0.66 to 0.70 s is about 3% of the build and the memory is under the build's 943 MiB peak, so it does not block.
- **The test Planet's sizing check:** #296's Spawn moves the test Planet into a rougher valley and it measures 4.613 bricks per `d0` squared, over `BRICKS_PER_D0_SQUARED` 3.25 times `HEADROOM` (4.06). The production constant stays 3.25 for the 320 km Planet; the test Planet's check uses its own `TEST_PLANET_BRICKS_PER_D0_SQUARED` (4.0) until the full-size run measures it (`needs-stream-bench`, low-end run).
- **The generator's cost** moved with the Spawn (`gen_cost --stride 8 --runs 3`, one thread, back to back with `origin/main` at the pre-Spawn base, load 4 to 5, medians): the old spawn ring (face 1 [1849, 61], 36.5 m, rough 59) **2 051 885 bricks, 6.29 µs a brick**; the new one (face 5 [1181, 2012], 229.2 m, rough 131) **2 262 598 bricks, 11.38 µs a brick** (+10.3% bricks, +5.09 µs a brick, the higher rougher ground of the new site). Against the version 8 baseline of 3.28 µs the new ring adds 8.1 µs, inside #247's 25–35 µs. Recorded, not gating (visuals first).
## Upscaler history and the ghosting measure (#399)

What it costs, and what is not cheap. The ghosting fix measured on the dev box's lavapipe and the synthetic two-path motion probe (160×90 output, 80×45 traced: `close_object_sweep` and `strafe_past_trunk`, 12 moving frames against 32 settled frames each); nothing here is a 4090 number (the benchmark job records `passes[upscale]`, `motion`, `wall_s` and the frame pairs).

- **GPU memory:** two `R32Float` history-depth textures at the output resolution, ping-ponged with the history: 4 bytes an output pixel each, **8 bytes an output pixel** — 7.4 MiB at 1280×720, 16.6 MiB at 1920×1080, 29.5 MiB at 2560×1440, **63.3 MiB at 3840×2160** (66.4 MB). They are render targets, not part of the scene's memory.
- **GPU, `upscale` pass:** a still camera only writes the current depth (one 4-byte store a pixel), with the original colour path bit-identical (still and panning golden MSE unchanged). A translating camera, or a turn over 1 output pixel a frame, reads the **5×5 history-depth footprint** around the reprojected pixel — 25 `R32Float` loads, 100 bytes a pixel — for the range test and the per-texel plane match (the footprint covers Catmull-Rom's 4×4 colour taps and the jittered sample either side), plus the footprint's forward-depth write (one 4-byte store) and the plane/range arithmetic. That is 104 bytes read and written an output pixel on moving frames: 383 MB a frame at 1440p (55 GB/s at 144 fps) and 863 MB at 4K (104 GB/s at 120 fps), a few percent of the 4090's bandwidth and about 13 GB/s (under 7% of a GTX 1650's) at 1080p 60 Hz — not measured on the 4090; `passes[upscale]` reports it. The shader is shared by the hardware and compute backends. The missing per-object motion vectors remain.
- **Motion measure cost (full phase only):** the synthetic scene now has a textured 130×81-brick far wall as well as the close trees (cheap), but there are **two paths**, each 16 warm-up + 12 moving + 12×32 settled frames at the report's output resolution (2560×1440 by default): 824 frames of Primary in the full convergence phase, about twice the first PR's one path. `--short` skips it. The 4090's `wall_s` will say what it adds.
- **Follow-ups (not cheap / owner decides):**
  - **Pack the history depth** with the history or store it at half precision: an `R16Float` would halve the memory, but half overflows past 65 504 Voxels (3.3 km), so it needs `1/z` or a log encoding (relative precision about 0.05% is plenty against the 2% tolerance); not done.
  - **Cut the 25 depth loads** if `passes[upscale]` moves: a 3×3 range plus the 4×4 colour footprint's plane taps, or an R16 packed texture, are the candidates; the 5×5 footprint is what brackets the subpixel jitter on a grazing slope.
  - **The motion score's settled references are 32 frames per moving frame per path** (768 settled frames at 1440p for both paths): a shared settle or a coarser settle could cut it, at the cost of matching the still-view settling definition.
  - **The upscaler still has no per-object motion vectors** (spec/TAAU): camera reprojection only; the fix rejects changed surfaces and speeds the history down, not animated Voxels (the Plant sway, #152/#51, would need motion vectors).
## Rivers at the junctions and the cliff test (#389, #334 items 1 and 2)

What the river junction cap and the slope-limited skirts cost. The final code holds a channel `r`'s floor cap against each other channel `q`'s higher water across `q`'s true half-width (`raw_half`; `near` eases outside it over `max(0.4 * drop, 2) m` at a slope under 5), keeps the cap held across that half-width while the level gap exceeds the junction-wall limit and eases it out over 30% of the drop beyond it, and eases the remaining cap inside `r`'s own half-width over only the inner 36% (`smoothstep(0, 0.36 hw, s)`), so a lower bed keeps its depth away from a fall; away from a fall channels within the 0.5 m junction-wall limit are not capped. It takes the higher channel's water surface at overlaps (no blend), keeps the near-sea levee fade at `smoothstep(0.3, 0.5, w)` so mouth junctions stay within the wall cap, and splits `rise` (cut and fade only above water) from `levee_rise` (the levee's lift). A shared-node fall compares `level_at(t)` at each edge's nearest point (`meet_fall_strength`), and the fall strength ramps to zero over `0.5 * fall_span` of the distance to the `3 hw + 10 m` range edge, so the cap cannot step at the range boundary. At a junction step of 2 m or less a dry lip gets a thin wet film (ground lowered 0.03 or 0.25 m by dry depth, surface 0.12 m over it), so the river continues and only a real >2 m fall leaves a dry ledge. A point in a channel's half-width where two channels within that range differ by more than the 0.5 m wall limit is treated as a fall (`edges_overlap_in_fall`), since the cap may let the junction go dry; those fall flags stay on the side table (wet points 1.65 M against main's 0.80 M), intended for #370's curtain. The cut's core also widens with `r.rise + lift.max(0)`, the material lifted here by any levee, so a lower channel cutting through a perched levee stays under the slope limit (the `face 1, texel 140, 243` secondary cliff). The fall and deep checks no longer excuse `by_fall`; at a fall the tests require the water to step down with the ground rather than stand up over the lower channel. The Biome-border continuity test no longer skips water walks (`steepest 7.62 over 1126 borders, 7.21 inside Biomes`). The river cliff test passes **12 295 profiles: 0 cliffs, 0 steps, 0 walls, 0 deep** (274 lake profiles: 0, 0, 0); the centreline test passes **615 edges / 321 801 samples, 330 dry (all at real >2 m falls), 0 dry away from a fall, 0 shallow away from a fall**, and the dry-lip test has **0 dry under 2 m and 0 dry across the full width** (round 4: 496 dry, 155 under-2 m runs, 39 full-width); the continuity test passes **312 690 pairs, 314 seams, 0 small downward ledges**; the junction-wall test passes with **238** away-from-fall junction walls of `[53, 70, 115, 0]` against main's **1 983** `[1 483, 377, 123, 0]` (old head `42cb2d0f`: **5 806**, `[3 198, 2 271, 337, 0]`, 4 246 new walls at 749 nodes), and the exposed-face gate (away from real >2 m falls) passes with **391** `[207, 70, 114, 0]` against the previous head's 395 and main's 1 688. On the grid's 0.5 m ground steps, >2.25 m falls from main's 9 960 to 475, and the worst step is 4.10 m against main's 4.42 m (old head 7.55 m). The secondary `(140, 243)` climb is 1 136.8 → 1 152.0 m over 5.5 m (slope 2.8; main's probe 5.5), not the old 1 136 → 1 157 m over 1.5 m. The water side table's sampled river bricks are **20 621 entries of 540 230** on this head, the same as main's 20 621 (`55810370` had 14 491; `42cb2d0f` had 20 829); the pinned side-table hash changed from `0xcfd28b1f41d13302` to `0x7937fb8049d2ae11` (main `0xa681391b8a7a34ae`).

`gen_cost` also measures the Spawn's coarse levels 11–17 (#334 item 3): the 27 bricks round the Spawn's brick at each level, per brick.

One thread, `gen_cost --stride 4 --runs 3`, release, the 2048² map of the client's seed, back to back on the dev box **while other jobs kept about 9.5 cores busy (load average 19–27; main ran at 27, head at 19)**, so the absolute figures are inflated and the spawn-ring/coarse differences are load noise; the river set and CPU medians are the comparison. The spawn ring and river sets are sampled every 4th brick, while the coarse sets measure all 27 bricks round the Spawn's brick at each level (`--sets`). Median µs a brick (range of the three runs):

| set | main (generator 21) | head (generator 23) |
|---|---|---|
| spawn ring (level 0) | 14.92 (11.30–14.93) | 8.62 (8.57–8.71) |
| river | 31.14 (28.53–40.79) | 37.09 (36.75–42.80) |
| spawn 11 | 110.26 (107.80–112.70) | 75.33 (74.56–96.82) |
| spawn 12 | 120.54 (119.87–120.68) | 78.39 (76.81–79.69) |
| spawn 13 | 153.61 (153.40–156.75) | 151.36 (150.30–152.19) |
| spawn 14 | 217.63 (216.55–372.39) | 215.32 (189.70–219.88) |
| spawn 15 | 363.07 (357.45–376.64) | 353.52 (244.25–362.26) |
| spawn 16 | 886.73 (621.70–899.88) | 875.42 (679.79–904.53) |
| spawn 17 | 2 151.70 (1 980.04–2 176.62) | 2 033.81 (1 977.43–2 089.27) |

- **The river set's +5.95 µs a brick (+19.1%)** is the wider bounds interval and the second pass over the channels in `Near::shape` for the floor cap, the lake rim and the water surface, plus the fall-range ramp, the `raw_half` cover `smoothstep` and the widened cut core (`cut_rise = rise + lift`) in the ground loop (the river set has 88.9% decided by bounds on both sides; CPU median 30.25 → 32.36 µs a brick, +7.0%). The water side table's sampled river bricks are **20 621 entries of 540 230** on the head against main's **20 621** (the `55810370` head had 14 491; `42cb2d0f` had 20 829; entry cost 0.051 against 0.061 µs a brick). The spawn ring is 8.62 against 14.92 µs (the load changed between the runs) and the Spawn's coarse levels 11–17 total 102.15 ms a run against 108.10 ms on main (-5.95 ms, -5.5%, all 27 bricks at each level), so item 3's measurement is recorded and not gated.
- **The cost** is the wider bounds interval and the second pass over the channels in `Near::shape` for the floor cap, the lake rim and the water surface, plus the fall ramp, cover and widened cut skirt; no budget is changed (the river set is read, not gated). The spawn ring (the gated figure) stays within #247's budget.

- **Follow-up (not cheap):** the floor-cap loop in `Near::shape` is quadratic in the channels that reach a point (each channel's floor checks every other channel; the stack holds 12 and `spill` the rest; the reviewer counted at most 4 channels a sample). The widened core and cover add a `smoothstep` per channel in the ground loop and per cap; a cull of channels that do not overlap or a precomputed order would take it linear, and is not done here. #334 item 4 (the river-sampling bricks' per-column evaluation, cull and `wet` bit) remains for later. The cliff test and the bounds proofs were run (12 295 profiles, 0 cliffs, 0 steps, 0 walls, 0 deep, no fall exemptions; bounds hold at levels 0 to 8 and over the hashed boxes); the hashes are the same at 1, 4 and all threads.

## Edge lake and river water in `air_below` (#382)

`Planet::air_below` takes its height from `ground_range_water` now and includes the lake's or
river's water surface as well as the ground. A water surface can sit above the ground under it (and
less than a Voxel above it at the edge), so the old ground-only bound proved some edge water bricks
air, and the loader (`children_to_generate`) never made them. The water is included before any reach
is added, so the bound stays conservative for the Plants, crystals and formations over it.

- **Generator unchanged.** `Planet::brick`, the Voxels and `GENERATOR_VERSION` are untouched: no
  `planet-gen` golden, map hash or side-table hash moved. `gen_cost` never calls `air_below`: the
  cost is the same call, its `water` read (`Near::build` and `Near::bounds` were already asked by
  `ground_range`), so it adds nothing against #247's 25–35 µs a generator brick.
- **Loader counts.** Over 400 sampled test-Planet wet texels (200 lake, 200 river; 2 800 level-1 and
  2 800 level-2 parents around the ground), the before had 36 of 4 556 clear-water bricks proved air
  and kept 13 417 level-1 and 16 926 level-2 children; the head has 0 proved air and keeps 13 466
  (+49, 0.37%) and 16 970 (+44, 0.26%). The stepped streaming run's counts are unchanged: its golden
  hash (`bins/client/src/bench/streaming-counts.golden`, `3f4c45e21b26a201`) and the
  speed-scale-off hash (`717c671a6bd17615`) both still pass. On the merged head (generator 23,
  #416) the pinned drawn set beside a river moved with the edge bricks
  (`streaming_tests::pinned_drawn_hash`, dropped with #713): River 2 m
  17 529 770 235 660 245 081 -> 51 201 139 111 122 900 and 8 m
  7 749 559 925 358 149 788 -> 16 324 207 758 576 580 613; the lake and sea sets did not move. So
  the loader's extra bricks are a few water-edge bricks and no `needs-stream-bench` label is
  needed.
- **Determinism.** `air_below` is the same at 1, 4 and all threads near lakes and rivers
  (`reach_tests::air_below_is_the_same_at_1_4_and_all_threads_near_water`), and the
  world-map/generator thread-count tests are unchanged and green.

## The 100 km home Planet and 50–200 km radii (#397)

What it costs, and what is not cheap. The ADR 0015 generator: 100 km home radius on the pinned
seed, 50 to 200 km per seed, the clamped horizontal, height and Climate-band curves, the metric
small features, and the Spawn's scored preferences. Measured on the shared dev box (12 threads,
other worktrees running, load 25 to 35 unless said); the 4090's runs are the orchestrator's.

- **World map build** (`map_build`, 512² a face, 12 threads, seed `0xB4A7A9AC`): 50 km 7.36 s (plates
  1.53, shape 1.30, erosion 2.60, 79 MiB peak RSS), 100 km 6.62 s (2.18, 0.90, 1.97, 73 MiB) and
  200 km 6.99 s (2.69, 0.77, 1.61, 74 MiB). The map's size in texels is the same and the layout
  curves keep the stages about equal; the content hashes are in `docs/measurements.md`.
- **The generator's cost** (`gen_cost --stride 32 --runs 3`, one thread, the 2048² map of generator
  25 at 100 km, the shared box at load 6 to 16): spawn ring **18.37 µs wall / 18.34 µs CPU a brick**,
  2 076 738 bricks (95.7% decided by bounds); range 16.14 / 16.18 (5 895 292 bricks), coast 7.87 /
  7.89, river 20.59 / 20.56, border 17.48 / 17.41, forest 21.81 / 21.77, meadow 21.91 / 21.88 and
  steep 47.31 / 51.15. The whole table is in `docs/measurements.md`. This is recorded, not gated
  until after the showcase; the load's CPU contention is in the figures.
- **Scene sizing constants:** `BRICKS_PER_D0_SQUARED` stays 3.25 (limit 4.06) for the real Planet;
  the test Planet's sizing check uses its own `TEST_PLANET_BRICKS_PER_D0_SQUARED` (4.0), as
  #296's Spawn puts its 40 km ground in a rougher valley (4.613 bricks per `d0` squared).
  `REFS_PER_BRICK` 1.0, `WORDS_PER_BRICK` 30 and `STREAMED_PER_D0_SQUARED` 19.8 pass. The 4090's
  `streaming.sizing.measured.bricks_per_d0_squared` at 100 and 200 km sets the real constant.
- **Metric rivers and wall reach:** the river threshold is 6.5449847 km² of catchment, computed
  as a drainage code from each map's mean texel area, and width is `1.990046 m × sqrt(km²)`, so the
  same catchment is the same river at every radius and map size (#417's 4096² map included).
  `WALL_REACH_M` is 2 454.37 m, converted to texels of each map. At the test map's 245 m texel the code is 112
  and the width is `0.45 × sqrt(texels)`, bit-for-bit main's fixture; `landscape.rs` measures the
  formula's channel width at 50 and 200 km and a real stratum, Cave and Formation.
- **The air scales with the radius** (`Atmosphere::at_radius` and `Tracer::set_planet_radius`):
  shell top, scale heights and ozone lengths scale with `r`, scattering and absorption inversely,
  so sunset and halo keep their approved shape at 50, 100 and 200 km. The extra haze's density is
  derived from its visibility, 1 km layer height and the ground radius (#422), so its horizon
  half-fade is the same at every radius. The tables are CPU-built per Planet (one-off when the
  scene is set); `set_ground_level` remains for local test patches.
- **World-map cache:** files are named by seed and radius (`world-map-{seed}-{radius}.bin`) and the
  header's build key includes the generator, size and build parameters, so a 200 km run cannot
  overwrite the pinned 100 km map. `MOST_MAPS` still keeps the three most recently used files.
- **The Spawn search** is #415's (#296), merged into main: this branch keeps its scored search,
  cached `Spawn`, cache format (`BVXWMAP7`) and `golden_spawn` checks beside the radius curves.
- **Not cheap, on the follow-up list (owner decides):**
  - **Face-seam fallback:** a ring whose square crosses a cube-face seam still makes `ground_range`
    return the whole 12 km relief. For a face-corner site the region's axis-aligned box has ~10^11
    candidates; `Region::z_span` cuts enumeration to the 259 M-brick cylinder in **8.5 s on one
    thread**, and at the measured spawn-ring 18.37 µs a brick generating it is about **1.3 core-hours**
    (still ~7 minutes on 12 threads, with the memory of 259 M held/streamed bricks), so a later
    change that asks `region_around` near a seam must sample across the seam instead.
  - **Erosion's 17 + 3 passes** are still in map texels; the river threshold and wall reach are
    metric now. The passes' metric footprint is the remaining texel-tuned constant.
  - **4090 runs:** `client bench --streaming --real-time` on the default (100 km) and low-end
    profiles at 100 km, both profiles at 200 km with prebuilt maps, cold `client map-build` at both
    radii and profiles, the look-dev sheet at 100 km beside main's 320 km sheet, orbit shots at 50
    and 200 km, and recorded `gen_cost`, cloud cases, soft misses, settle and spawn ring.

## Coarse smooth normals (#433)

What it costs, and what is not cheap. Nothing here is measured on a GPU that is not lavapipe; the 4090's `passes[normals]`, `passes[reference]` and `passes[shade]` (and the compute tracer's `--profile low-end` frame time) are the benchmark job's (`needs-benchmark`).

- **GPU, `normals` pass, per hit:** the same 5 x 5 x 5 window (125 occupancy samples, one weighted sum) is now read at the hit's own level through `solid_at_drawn`. A sample in the hit's level's listed brick is unchanged (one mask read). A sample in an unlisted brick of that level is classified once for the brick: a coarser level that holds the brick whole is looked up (any coarser level, up to the scene's top, because streaming leaves bricks whole until their children are resident and the horizon cap leaves them whole too; only the box/hole tests of the levels between are paid), and whether any finer level can reach the brick is tested against the level boxes once; the per-sample finer loop then only checks levels whose boxes could contain the sample. `fine` and `coarse` caches are separate, so moving between a finer and a coarser candidate no longer resets the cache. An adjacent finer neighbour (L - 1) is read by the coarse half-solid rule (the 8 children, 4 or more solid); a deeper finer neighbour at the sample's centre. A coarse level's window is not smaller than a near one. The research note's estimate was +0.3 to 1.0 ms at 1440p for the 125 reads; the border check adds the per-brick classification and the box/hole tests/probes above. No hardware GPU was available here.
- **Measured on this box (software llvmpipe, not a GPU; `client bench --short --no-convergence --no-fail`, 160 x 90 patch scene, pass mean over 6 frames, alternating main and this branch under a shared box at load ~37, so the spread is large):** default profile (`12` threads): main `passes[normals]` median **27.7 ms** (range 22.7 to 35.9, 5 runs), branch median **46.5 ms** (range 20.8 to 55.9, 5 runs); `--profile low-end` (4 threads pinned): main median **23.8 ms** (range 19.3 to 29.1, 3 runs), branch median **25.8 ms** (range 22.3 to 37.9, 3 runs). The short patch is one level and its absolute timings mean nothing; they show the 125-read pass is not free on the software tracer, so the 4090 run must read `passes[normals]` (and the compute tracer's low-end frame time). The per-brick answer and separate finer/coarser caches above are already in this branch; the 3 x 3 x 3 window at coarse levels is the next cut if the 4090's `normals` is dear.
- **No new pass, binding, texture or GPU memory (0 MiB):** the G-buffer's unused fourth word carries the hit's level (`primary.wgsl` writes it, `shade.wgsl` reads it); `Hit.level` is in `trace.wgsl` and the CPU `reference.rs`, and the probe returns it (agreement tests now compare it too).
- **Determinism:** no new threads, ordering, RNG or atomics: the same integer window and level lookup every run. Probe/trace agreement and the tests hold at 1, 4 and all threads; the determinism hashes are unchanged.
- **Follow-ups (not cheap), with what is known:**
  - Measure `passes[normals]` and the Reference's `reference` on the 4090. If the pass is dear, a 3 x 3 x 3 window at coarse levels (27 samples against 125) is the first thing to give up, then re-check the slope angle in the look-dev sheets.
  - If the per-brick level classification shows in the profile, cache the drawn level for every hit-level brick the 5 x 5 x 5 window touches (the current `SampleBrick` keeps the last brick's answer, so revisiting a brick across a window row classifies it again), or store per-level outer radii so the coarser scan is skipped by distance; not measured on a GPU here.
  - The border rule reads the neighbour's own level; falling back to the face normal near a border would save the lookups but leaves a flat-shaded ring at every LOD boundary.

## Peak memory of `prefetch-sim::suite` and the sun-cache test (#476)

Measured on the 14-CPU, 23.6 GB Linux dev box, each test alone in a process of its own (peak RSS from `getrusage`, so the process and its threads; nothing else of the same size running), 2026-12-21.

| Test | Before | After |
| --- | --- | --- |
| `prefetch-sim::suite` (one test, nine paths on nine threads) | **6.27 GB**, 75 s wall, 367 s CPU | nine tests, one path each: 0.71 to **1.46 GB** a test (below), 9 to 53 s each, 262 s CPU in all |
| `the_cache_keeps_up_with_a_drifting_sun_...` | **0.81 GB** (808 MB again with CI's `render` opt-level 2), 82 s wall | **0.38 GB**, 61 s wall |

- **The suite:** the memory was the nine paths at once, not any one. A path alone holds, at its peak: Flight at 2 m 0.97 GB, Flight at 50 m 0.94, Take-off 0.85, Teleport 0.91, Turn 180 0.71, Turn 360 0.81, Zoom in from 20 R 1.20, Zoom in from 50 R 1.24, Zoom out to 50 R **1.46**. Of that, for Zoom out: the demand's changes are 19.6 million of 32 bytes (**0.60 GB**: `Change` is a `u128` key, 16-byte aligned, and two bytes of masks), the rest is the cache's hash maps over the 2.5 million bricks of the shell (`mask`, `resident`, `under`, `evictable`, `kids`, `queued`, ...: about 0.45 to 0.6 GB) and the demand build's own maps before them (peak 0.45 to 1.06 GB, freed on return). The tests run the same paths at the same model and rates, with the same two assertions (no hole on any path; no soft miss at all on a turn), so no assertion is weaker; `every_path_has_a_test` holds the count of paths to the nine tests (it fails when a path is added without one) and each test checks the path it runs is the one it is named for.
- **The same crate through nextest** (`cargo nextest run -p prefetch-sim`, 4 test threads, CI's opt-levels): all 49 pass in 146 s; the nine path tests run two at once (the `heavy-bench` group), and the peak of the suite binary's processes together was **2.4 GB** (two path tests), against 6.3 GB for the one test. The paths are CPU-bound and single-threaded each, so the nine take 262 s of CPU and, two at a time, about 135 s of wall on an idle box (the one test was 75 s with 14 CPUs and 4 vCPUs' worth on CI): the price of the lower memory is wall time on a machine with more than two spare CPUs. The shard times in the PR say what it cost on CI.
- **The sun-cache test:** the 4.7 GB of the issue did not reproduce (0.81 GB alone, in a process of its own, with or without `render` at opt-level 2, and 0.81 GB is also what a sample of the process's RSS every 0.5 s through nextest gave). `follow` kept three offscreen renderers alive until its end (the drifting one, the settled one and the stale one); it now lets each go once its image is taken, which halves the peak (0.81 to 0.38 GB) and the wall time with it. It is out of the `heavy-bench` group: at 0.4 GB it is not a "scene of a gigabyte or more", and its 2 slots are better left to the tests that are.
- **Follow-ups, not cheap:**
  - `Key` as a `u128` makes every `(Key, u8)` entry of a hash map 32 bytes and every `Change` 32 (16-byte alignment): a key of two `u64` halves, keeping the hash and the order (`Hash` through `write_u128`, `Ord` by high half then low) so that nothing's iteration order changes, would make them 24, about a quarter of the demand and of the cache's maps (Zoom out 1.46 to about 1.15 GB, estimated, not built).
  - The demand is built whole, then replayed, because `Cache::budget_from_demand` needs its peak shell before the first frame; building and replaying frame by frame would drop the demand's 0.2 to 0.6 GB but needs the peak shell from a cheap pre-pass or a different budget rule (a change to what the cache tests assert on).
  - A path is single-threaded in build (4 to 21 s) and replay (6 to 29 s). Making the two parallel inside a path (the changes of a frame are independent until applied) would bring the wall back to what the one test took with fewer paths in flight; not measured.

## Table reservations (#494)

On the 100 km Planet (generator 26) the store, the resident set, the selection, the loader and the water side tables grew in the middle of a frame during the fill, on the low-end and the default profile.

**Why.** Low end did not ask for more than it can use: the bricks waiting are the fill's frontier, 2.3 per `d0²` at the low end and 2.6 at the full band. The reservations were measured on the 320 km Planet (#167) and were out of date on both profiles. The water side tables were never reserved. The scene's two word buffers were not too small for the walk either: the release rebuild (the scene made again at the finer depth) sized them to twice the words in use, past the size they were given.

**What changed.** `room_for` takes, per table, the peak measured at the low-end band and at the full band (in proportion to `d0²` below the low one, on the line between them above it) with `HEADROOM`, and never less than the #167 figures (their flight and climb were not measured again). Water tables are reserved at levels 0 to 13. A scene made again keeps the size it was given until its words come within a quarter of it. `the_tables_are_made_roomy_for_the_full_size_planet_at_both_bands` and `a_scene_made_again_keeps_the_size_it_was_given_while_its_words_have_room_in_it` hold this without the full-size run.

**Low end** (4 threads pinned, the ignored full-size test, release, a loaded 14-CPU dev box; growth times are from that box, under load):

| Table | Reserved before | Grew to (needed) | Growth | Reserved after |
| --- | --- | --- | --- | --- |
| store level 7 bricks | 458,752 | 917,504 (550,503) | 2.0 s | 917,504 |
| store resident | 917,504 | 1,835,008 (1,528,506) | 3,228 shard growths | 1,835,008 |
| store water, levels 7 to 12 | 0 | (up to 1,353) | not timed | 14,336 each |
| selection nodes | 3,670,016 | 7,340,032 (4,462,974) | 214 ms | 7,340,032 |
| selection waiting | 458,752 | 917,501 (641,299) | 19 ms | 917,504 |
| loader requested | 458,752 | 917,497 (641,299) | 27 ms | 917,504 |
| loader queue | 290,344 | 1,161,376 (641,295) | 12 ms (the first) | 802,714 |
| scene `brick_refs` words | 1,468,516 | 1,916,062 (970,899 used) | a rebuild's | 1,468,516 |
| scene `bricks` words | 44,055,503 | 56,135,930 (28.2 M used) | a rebuild's | 44,055,503 |

Peak memory: VmHWM 4,240 MiB before and 4,117 MiB after (mapped, `VmPeak`, which is what Windows commits: 5,151 before and 5,061 after). A table reserved at its size takes no more than one that grew to it, and the growth held the old and the new at once. Under the 4,608 MiB warning.

**Default profile** (bias 1.0, unpinned, the same box):

| Table | Reserved before | Grew to (needed) | Growth | Reserved after |
| --- | --- | --- | --- | --- |
| store level 6 bricks | 1,835,008 | 3,670,016 (2,194,752) | not timed | 3,670,016 |
| store resident | 3,670,016 | 7,340,032 (6,511,608) | shard growths | 7,340,032 |
| store water, levels 6 to 12 | 0 | (up to 3,626) | not timed | 14,336 each |
| selection nodes | 14,680,064 | 29,360,128 (20,226,529) | 964 ms | 29,360,128 |
| selection waiting | 1,835,008 | 3,670,016 (2,715,901) | 185 ms | 3,670,016 |
| loader requested | 1,835,008 | 3,670,010 (2,715,901) | 183 ms | 3,670,016 |
| loader queue | 1,101,166 | 4,404,664 (2,715,884) | not timed | 3,396,339 |
| scene `brick_refs` words | 5,584,035 | 7,340,058 (3.69 M used) | a rebuild's | 5,584,035 |
| scene `bricks` words | 167,521,059 | 205,581,938 (103 M used) | a rebuild's | 167,521,059 |

Peak memory: VmHWM 12,215 MiB before and 11,827 MiB after (mapped 14,119 before and 13,866 after).

**Checked.** After the change no table grew and the scene was not made again in any frame, on either profile. The fills' brick counts (generated, drawn per level, held) are what they were. The test itself still fails on this loaded box, on its timing limits and not on a table: the fill's worst frame was 10.3 ms (low end) and 30.2 ms (default) against 8, with the frame thread running 0.1 ms of it and waiting for a core the rest (27.4 ms worst before, default), and the fill took 943 s and 3,144 s against 300 s.

**Not measured, and follow-ups:**

- The climb to 5 km and the 5 km flight were not run again on the 100 km Planet; their #167 figures stay as floors for the levels they measured, so a level may be reserved larger than it needs.
- Several tables are more than half full at their peak (nodes 61% and 69%, waiting 70% and 74%, the loader queue 80%, the resident set 83% and 89%, low end and default). They did not grow in the fill or the walk, but a hash table that takes entries out and puts them in again only cleans itself in place while at most half full, so a long flight could still double one; and a generator change that adds a tenth to the resident set's peak grows it. Reserving twice the peak instead would double the nodes table (the largest) for a case not seen. The full-size test is what says so, and `MEASURED_HELD` and the like are where to put new peaks.
- The measured peaks are constants in `room_for`: the sizes follow the profile's band, not the Planet's radius. A save with another radius needs them as a function of the horizon, not measured here.

## Crown limbs and holes (#403)

Measured on the 14-CPU Linux dev box, 2026-12-23 and 24, `main` at 608fdef5 against this ticket's final crowns. CPU only: no GPU number and no 4090 number. The box was shared, so a µs figure is good to about 10%. The limbs, clusters and holes are in `docs/terrain.md` ("Crown gaps"). These figures are from the ground before generator 26 (the terrain wave), which moved the forest regions they were taken in, so the region rows do not compare with a run made after it; they were not measured again. The forest-floor test now takes its rays round nine places in each of three regions (8.0% reach the sky on generator 26's ground, and the same with the crowns as they were before the merge), so its figure is not the table's either.

| | main | final |
| --- | --- | --- |
| Upward rays that reach the sky through one broadleaf crown | 3.2% | 33.5% |
| Same, conifer / jungle / savanna | 0.0 / 0.0 / 0.0% | 14.9 / 23.4 / 33.0% |
| Same, from the floor of a fixed forest region | 27.6% | 14.2% |
| Leaf share, 32 m forest region | 15.9% | 4.4% |
| Mixed bricks, level 0, 32 m region | 50 902 | 103 550 |
| Mixed brick data, level 0 (MB) | 6.9 | about 14.1 |
| `gen_cost`, spawn ring, µs a brick | 11.13 | 17.47 |
| Plant bricks, Temperate forest L0 / L4 / L8, first pass, median µs | 65 / 284 / 709 | 114 / 360 / 939 |
| Same, Jungle | 43 / 106 / 43 | 93 / 152 / 43 |

**Plant bricks by level** (2026-12-24, `main` at cc240280): the 7³ bricks of `plant_level_cost` round one spot of each forest, one thread, one process a level, the same bricks made twice over (the second pass reads the site cache the first one left); the median of three runs of each binary, `main` and the final crowns in turn, on a shared box (load 2 to 50). Both columns of each pair are `main` / final. Default budget, 22 GiB:

| | first, mean | first, median | first, worst | second, mean | second, median | second, worst |
| --- | --- | --- | --- | --- | --- | --- |
| Temperate L0 (µs) | 88 / 181 | 65 / 114 | 6 300 / 21 900 | 67 / 115 | 60 / 105 | 205 / 297 |
| Temperate L4 (µs; worst first ms) | 356 / 473 | 284 / 360 | 11.7 / 23.1 ms | 297 / 349 | 269 / 333 | 1 070 / 1 100 |
| Temperate L7 (ms) | 2.33 / 3.24 | 1.03 / 1.14 | 17.1 / 21.8 | 0.58 / 0.67 | 0.42 / 0.38 | 2.6 / 3.9 |
| Temperate L8 (ms) | 7.84 / 11.55 | 0.71 / 0.94 | 66 / 92 | 1.82 / 5.07 | 0.50 / 0.52 | 11.7 / 40.4 |
| Jungle L0 (µs) | 51 / 123 | 43 / 93 | 3 840 / 16 200 | 39 / 73 | 43 / 91 | 108 / 153 |
| Jungle L4 (µs; worst first ms) | 159 / 239 | 106 / 152 | 2.2 / 8.6 ms | 143 / 194 | 97 / 145 | 826 / 894 |
| Jungle L7 (ms) | 0.43 / 1.08 | 0.15 / 0.16 | 3.6 / 12.9 | 0.25 / 0.38 | 0.11 / 0.13 | 1.7 / 2.5 |
| Jungle L8 (ms) | 0.95 / 2.98 | 0.04 / 0.04 | 11.6 / 40.8 | 0.39 / 0.76 | 0.04 / 0.04 | 2.3 / 5.9 |

The low-end budget (`BHAYANAK_PROFILE=low-end`, the cache only: the box's own cores), mean ms a brick, `main` / final:

| | Temperate L7 | Temperate L8 | Jungle L7 | Jungle L8 |
| --- | --- | --- | --- | --- |
| first pass | 2.44 / 3.47 | 8.47 / 14.44 | 0.45 / 1.09 | 1.05 / 4.04 |
| second pass | 0.79 / 1.77 | 2.99 / 8.74 | 0.27 / 0.46 | 0.56 / 3.69 |

The worst first brick of a run at L0 (and part of its mean) holds the one-time setup of the two caches' slot tables: about 5 ms at the low-end budget and 10 to 25 ms at this box's, once a process, on the thread that asks first.

- **Accepted trade:** the level-0 mixed bricks are 2.03 times `main`'s (about 14.1 against 6.9 MB, 1.7% over twice) and the spawn ring is generated in 1.57 times `main`'s time (17.47 against 11.13 µs a brick, one run of the full set on a quiet machine). The cost is the limbs' and clusters' many surfaces, not the holes.
- **Parallel:** the crowns and their holes are pure functions of the Voxel and the tree, inside bricks that are already generated in parallel. No new serial path, thread count or budget.
- **The site cache.** `Prim` is packed to 48 bytes (`f32` local shapes; it was 120), and `Sites` counts each cube's real bytes against its byte budget (`CUBE_BYTES` is 12 KiB nominal a cube: about 35 MiB of the trees' Plants on the low end). There are eight slots for each nominal cube (23 552 for the trees there, a table of 0.9 MiB; 43 008 and 1.6 MiB for the cover), since with one the far levels, whose cubes are mostly small, ran out of slots and grew whole trees over and over. The caches can now fill their byte budgets; after the level runs above the trees' cache held at most 40 MiB at the low-end budget and 126 MiB at the default, slots and blocks included.
- **Follow-ups (not done):**
  - A cheaper broadleaf crown, if the memory or the generation time is not worth its look: a broadleaf fill of (0.10, 0.28) instead of (0.12, 0.33) gives 100 010 mixed bricks (1.96 times `main`'s) and 17.48 µs a brick, with more sky through the crown (35.4% against 33.5%) and more on the floor (15.7% against 14.2%).
  - The constants sized from the test planet (`TEST_PLANET_BRICKS_PER_D0_SQUARED`, `TEST_PLANET_STREAMED_PER_D0_SQUARED`) and the full-size stream bench on the 4090; the client's full-size constants were last measured before the Plants.
  - The scene's memory and the gated views on the 4090, against 4 GiB and, on the low-end profile, 512 MiB.
  - The far levels' generation: at levels 7 and 8 a brick holds many trees, more than before, and each is a much costlier tree to grow. At the default budget the first pass's mean is 1.4 to 3.1 times `main`'s and the worst level-8 brick takes 92 ms of one loader thread (66 on `main`); at level 8 in the temperate forest the second pass is still about 2.8 times `main`'s (5.07 against 1.82 ms, and 8.74 against 2.99 at the low-end budget). The bricks are generated in parallel and off the frame thread; the stream bench, on the default and the low-end profile, says whether cold fill and settle still pass. Growing only what a far level draws cannot help, since the masses of levels 6 and 7 and the envelope of level 8 are sized from all of a tree's clusters, so the whole tree is grown for them. A far form of each cube (the masses and the envelope alone) cached apart from the fine one would keep many more cubes in the same bytes; not tried.

## Fast fill: coarse Plants as a second pass, and a coarse cache (#431)

Measured locally on the dev box (Ryzen 7 5800X, 16 logical CPUs, 32 GiB RAM), release. The 4090
real-time run (`client bench --streaming --real-time` on the default and low-end profiles) and
per-thread CPU samples of a full cold fill are not run here and are left for the user; this section
records the generator and cache measurements that were run.

- **Which levels take the second pass.** Warm `plant_level_cost --levels 5..8 --half 1 --runs 3
  --biomes "Temperate forest"`, mean µs a brick with/without Plants: level 5 **645/569** (1.13×),
  level 6 **560/405** (1.38×), level 7 **999/418** (2.39×), level 8 **3050/340** (8.97×). The
  Plants dominate from level 7, so `PLANT_PASS_FROM = 7`: levels 7 and 8 are made in two passes
  when the Planet has Plants at that level (`Planet::two_pass`), and the low-end profile
  (`plant_levels = 2`) makes none of them. The ground pass (`Planet::terrain`) is held and drawn
  as a valid ground-only brick, then the Plant pass (`Planet::plant_layer`) rewrites it and it is
  uploaded again. The final brick is bit-identical to the one-pass brick: `GENERATOR_VERSION` (24)
  and the generator goldens are unchanged; `PLANT_PASS_FROM` is above `CRYSTAL_MAX_LEVEL` and
  `COVER_MAX_LEVEL`, and the Guard (level 13 and up) is above `PLANT_MAX_LEVEL`, so no Guard brick
  takes two passes.
- **Loader order and counts.** In #430's key (with #459's near bubble) a Plant job ranks after
  ground jobs of the same class and levels too coarse, before distance. On the branch base
  (generator 24) the stepped run re-recorded at `4e6891e451f0b12d` (speed scale off
  `0bdf0a3c1c768d32`). Merged onto main's #403 crowns and generator 27, the stepped run's
  `Arrival` and upload counts change (more ground arrivals and re-uploads, same final scene; the
  air-ground bricks with Plants are queued for their Plant pass): the re-recorded stepped hash is
  `4973d5f0b7bc7391` (`streaming-counts.golden`) and the speed-scale-off hash is
  `c10634e46adadda5`; the final scene's words and brick counts are unchanged. The branch's
  `gen_cost` figures above were taken at generator 24; after the merge the generator goldens
  (`golden_generator_version` 27, all brick/plant/world-map hashes) pass unchanged, and
  `the_coarse_plant_levels_are_made_in_two_passes_and_end_as_the_one_pass_brick` holds the two-pass
  brick equal to the one-pass brick bit for bit.
- **Coarse-level cache.** The cache in `crates/planet-gen/src/planet/trees.rs` holds, for each
  `4×4×4`-cube block, the non-empty cubes' Plants in cube order, in 64 shards shared by every
  brick and thread (a lossless cache; `the_coarse_cache_is_sized_at_both_ends_and_changes_no_cube_at_any_thread_count`
  checks the same boxes at 1, 4 and all threads with the cache off, at its floor and at its
  ceiling). `CoarseBudget::of` is `profile.memory / 128` clamped to `COARSE_CACHE_MEMORY = (16 MiB,
  256 MiB)`: **16 MiB floor, 40 MiB on the low-end reference (5 GiB), 256 MiB ceiling**. On the
  test boxes the retained coarse bytes were **4 021 984 bytes (3 981 024 entry bytes) at the
  low-end floor and 4 388 976 bytes (4 126 832 entry bytes) at the ceiling**; the entry bytes stay
  within each budget, and `site_cache_bytes()` includes it (the bench's site breakdown reports it
  under `sites_trees_mib` / `sites_cover_mib`). The cache saves work only; output is the same with
  it off, at the floor and at the ceiling.
- **Generator cost (`gen_cost --json`, seed 3030886828, generator 24, one thread, 5 runs, stride 1,
  median µs a brick and run range):** spawn ring **9.884** (8.703–10.546, 2 262 598 bricks), range
  **8.431** (7.990–10.190, 1 403 441), coast **7.994** (7.124–10.035, 4 519 226), river **25.324**
  (25.245–25.584, 2 160 918, 83 237 water entries), border **8.219** (8.124–8.348, 2 172 684),
  forest **38.995** (30.682–43.487, 2 665 742), meadow **14.045** (9.860–15.209, 2 213 113),
  steep **51.371** (50.944–79.540, 25 014). Spawn coarse levels 11 to 17 (27 bricks each): 121.752,
  109.611, 93.781, 124.226, 214.644, 416.133 and 1 119.452. Recorded, not gating; the forest set is
  38.995 µs a brick (30.682 least).
- **Not measured here / follow-ups for the 4090 run (not cheap, owner decides):** per-thread CPU
  samples of a full cold fill split by level and ground vs Plants before/after, the re-check of
  whether the single scene thread still bounds the fill (#269), the `fill_s` reached on the 4090
  default and low end, `far_ring_within_*`, soft misses and upload MiB/s. The scene thread's serial
  `follow` / `reband` remains the known candidate if those samples show it bound; the coarse cache
  is one 64-shard lock per block and could be sharded or leaf-sized differently if profiling shows
  its lock or eviction cost. Existing `streaming-counts` test covers the loader order and arrivals;
  the timed shots and bench are the user's run.

## The water mirror's sky table (#487)

Clouds reflected in water are read from a table of their own on strong machines (`WaterTier::mirror_sky`, by `cloud_cache::MachineClass`): 64 × 32 at the floor (the views' own table: nothing made, nothing marched), 256 × 64 at mid and 512 × 128 at big. It is filled every frame that draws clouds, one march a texel, on the GPU.

**Measured** on the 4090, a 256 × 144 view, the ceiling's cloud tier, cover 0.6, the compute tracer, the median of 60 frames of the whole `cloud_sky` pass (which also builds the sky's sampling distribution):

| Regime | floor 64 × 32 | mid 256 × 64 | big 512 × 128 |
| --- | --- | --- | --- |
| Cumulus | 0.69 ms | 1.01 ms (+0.33) | 1.06 ms (+0.37) |
| Deck | 0.39 ms | 0.63 ms (+0.24) | 0.76 ms (+0.36) |
| Tower | 1.22 ms | 1.86 ms (+0.63) | 1.90 ms (+0.68) |

Memory is 0.1 MiB at mid and 0.5 MiB at big.

**Follow-up (not done):** the table is marched whole every frame. Filling it over several frames, as the shadow map is filled, or only in frames where water is on screen, would take most of the +0.2 to +0.7 ms back.

## Many lamps: the emitter light tree (#405)

The tree (`emitters.rs`, `emitters.wgsl`) replaces the list of 8 boxes a 3.2 m cell and its 26 neighbours. It holds every emitter box of level 0 up to the machine's budget, and both views sample it.

- **Budget, by threads** (`EmitterBudget::for_machine`): 16 384 boxes at 4 threads or fewer (the low end) to 131 072 at 16 or more, linear between. Over it, boxes are ranked by emitted power over squared distance to the camera, and ranked again when the camera has moved 10 m.
- **Memory:** 112 bytes a box (two nodes of 10 words less one, 8 words a box): 1.8 MiB at the floor, 14 MiB at the ceiling, in one storage buffer.
- **Build** (release, dev box, 14 threads and shared with other work; best of 7 runs of `time_the_build`). The nodes of one depth are split in parallel, the words are packed in fixed pieces of 4 096, and the tree is the same at 1, 4 and all threads.

  | boxes | 1 thread | 4 threads | 14 threads |
  |---:|---:|---:|---:|
  | 1 024 | 0.19 ms | 0.20 ms | 0.19 ms |
  | 4 096 | 0.83 ms | 0.58 ms | 0.55 ms |
  | 10 000 | 2.37 ms | 1.34 ms | 1.11 ms |
  | 16 384 | 5.38 ms | 3.72 ms | 3.28 ms |
  | 131 072 | 60.53 ms | 33.33 ms | 25.32 ms |

  A second run, on a busier box, took 88.9 / 55.0 / 48.7 ms at 131 072. Up to 4 096 boxes the tree is built in line; above that it is built, and its GPU buffer filled, on its own thread and swapped in, so no frame waits for it.
- **The frame thread when a lamp is added** (release, dev box, lavapipe, five updates each): 0.21–0.25 ms in the update and about 9 µs to swap the tree in at 10 200 boxes; 1.6–4.0 ms in the update and 9 µs to 1.3 ms to swap at 102 400 boxes. With the buffer filled on the frame thread the swap was 0.3–1.3 ms and 2.8–13.7 ms.
- **Noise at equal work against the old lists** (measured by #448 on the base before #486's light, not measured again): a 4 m closed room, a bright lamp 4 m up beyond the old lists' reach and up to 10 000 dim emitters over 420 m, 32×24, 16-sample Reference with three seeds. Mean-luminance spread across seeds 0.00226 → 0.00016, floor-centre spread 0.01062 → 0.00076, per-pixel RMSE between seeds 0.0785 → 0.0112. Wall time 0.51–0.58 s → 0.53–0.66 s (about 1.0× at 100 and 1 000 boxes, 1.3× at 10 000).
- **Owed to the 4090 run:** `passes[gi]` and the other passes, the night streaming run on both profiles (`update_times.emitters`, `scene_emitters`, box and node counts, frame-thread max) and the settled FLIP.
- **Not cheap, on the follow-up list:**
  - A sample reads a path of the tree, about log₂ N nodes of two children each, where it read one short list. `emitter_hit_pdf` visits every node whose box holds the hit and reads both its children, so overlapping boxes cost more; watch `passes[gi]`.
  - What is left on the frame thread when lamps change: the index's update and a copy of its region map. A rebuilt scene (`SceneUpdate::Rebuilt`) still rescans all of level 0 there, as before #405.
  - The tree is rebuilt whole after any change to an emitter. A tree kept per region, under a small top tree, would rebuild only what changed.

## Fill throughput: the Plant rewrite on the scene thread (#483)

- **What bounded the fill on main after #456.** Thread CPU timers in a CPU-only full cold fill
  (no GPU) showed the one scene thread as the consumer, and `Selection::rewrite` (#431's Plant
  pass) as its largest cost: 132 of 230 CPU-seconds. It widened the set it rechecked at every
  level up to the top (13.9 million rechecks for 111 thousand rewritten bricks), and probing a
  neighbour that the tree has no node for and the store does not hold generates that brick on the
  scene thread (about 1.4 ms each at the coarse levels). It now rechecks the brick, its parent,
  and the neighbours that have a node, and those only if the brick is now full.
- **Measured** on the dev box (14 logical processors, 12 loader workers, shared and loaded, load
  average 6 to 15), release, `a_full_size_cold_start` (CPU-only, default profile, memory forced
  with `BHAYANAK_MEMORY_MIB` to shrink the fill), main `5a4ef8a2` and this change run in turn:

  | Memory, run | `fill_s` | held back, worker-s | frames at `MAX_AHEAD` | pack, s | publish, s | far ring 2 / 1, s | peak MiB |
  |---|---|---|---|---|---|---|---|
  | 3000, main | 439, 445 | 1860, 1853 | 22% | 192, 193 | 18.7, 19.0 | 22/50, 24/53 | 2939, 2994 |
  | 3000, after | 374, 377 | 985, 1008 | 0.3% | 67, 66 | 16.4, 16.5 | 22/46, 21/44 | 2975, 2938 |
  | 5120, main | 1058 | 2909 | 26% | 543 | 48.6 | 59/114 | 4410 |
  | 5120, after | 855 | 558 | 0.06% | 176 | 44.1 | 53/99 | 4390 |
  | 5120, after, distance order without #430 | 849 | 532 | 0.05% | 227 | 43.5 | 172/172 | 4397 |

  Bricks generated and arrived are the same to within 0.7%, and the committed streaming counts are
  unchanged. At 5120 the workers' generating time (9 600 worker-s over 12 workers, 800 s) is now
  most of the fill, so generation bounds it and not the scene thread.
- **The ahead cap stays 512.** With the fix 0.3% of frames or fewer find the loader at the cap, and
  a run with the cap at 4096 gave 370 s against 374 to 377 s and 955 held-back worker-s against
  about 1 000: no gain that stands out of the noise. It is still a fixed number; size it from the
  machine if the 4090 run shows frames at the cap.
- **Not measured here (owed at the final 4090 run).** `fill_s`, held-back seconds, `Part::Publish`
  and `far_ring_within_*` on the 4090. The issue's figures (#440: publish 857 → 1939 s) were taken
  before #456 added the Plant rewrite, and publishing is a small cost in the CPU-only fill here, so
  this change does not show that the 4090's publish cost is gone.
- **Follow-ups, with their cost.** The scene thread's remaining work in the 3000 fill (CPU-s of
  about 100): splitting arrived bricks (`Selection::arrived`, 36), packing what it shows (`show_diff`,
  17), publishing (19), coarsen and relax (16). Workers still wait about 1 000 worker-s with jobs
  queued although few frames are at the cap; by elimination this is mostly the queue's re-sort,
  which the other workers wait out, and it was not timed.

**Night precision (#490):** a radiance cache slot grows from 18 words to 24 (the parts of the frame's sums under the day's step of 1/1024 U, kept where the light is pre-exposed, so that moonlight is not rounded to nothing), so the buffer is **48 MiB instead of 36** on every machine. Fixed, as the cache already is (the same follow-up). GPU cost not yet measured (owed at the showcase run).

**Lamp highlights (#490):** after dusk the metering also counts a 32-bin histogram: up to two atomic adds a metered pixel into workgroup memory and at most 64 a workgroup into a 256-byte buffer. It is off by day. It is in the metering dispatch, so it scales with the GPU as that does. GPU cost not yet measured (owed at the showcase run).

## The client's ground (#544)

The client used to make a ball of ground of its own around the character, 8 m in radius, on the frame thread, though its store already held nearly all of those bricks from the loader. Every time the ball was moved, one tick made up to 1 345 bricks. Now a tick makes only the bricks that it touches and neither the store nor its ground holds, and is run again from where it began (`sim::ground`, "The client makes only what a tick touches"). The server keeps its ball: its Leash is what it has made.

`cargo run --release -p sim --example ground_fill_cost`, 60 s of steady walk on the dev box (14 threads, busy with other builds), with **no** loader store at all, which is the worst case:

| | Before | After |
|---|---|---|
| Most bricks in one tick | 1 345 | 67 (74 at a run) |
| Slowest fill in one tick | 200 to 230 ms | 4.3 ms (5.6 ms at a run) |
| Ticks over 4 ms, of 3 600 | 737 | 2 (11 at a run) |

## The loader's queue is put in order by every worker (#544)

Since #548 a walk's queue is up to about 2.3 million jobs, and it is put in order again every 3.2 m. One thread did that: the others waited, and giving up jobs went through the whole queue on the frame thread with the lock held. The queue is now max-heaps of at most 32 768 jobs (`SHARD`, a fixed piece size). The next job is the greatest of their tops, so jobs are taken in the order that one heap would give. Each worker puts a shard in order and then takes a job; a worker with no job to take goes on sorting. Jobs given up on are taken out the same way. After a sort the next one rests three times as long as the sort took the workers at it side by side (`REST_AFTER_SORT`), so that at most a quarter of the time goes into sorting; a queue of one shard is all out while it is sorted. A stepped loader sorts all of it before a job, so it makes the same bricks as before.

`cargo test --release -p client -- --ignored --nocapture --test-threads=1 the_cost_of_a_long_queue` runs both measurements on 2 300 000 jobs of 80 bytes. Dev box, 14 logical processors, shared and loaded (load average 9 to 54).

**A minute's walk** at 5 m/s: workers that sleep 1 ms for each job, and a frame thread that syncs every 16 ms. Main and this change run back to back, twice (load 25 to 54):

| Threads, workers | Jobs, main | Jobs, after | Longest wait, main | Longest wait, after | Waiting, main | Waiting, after |
|---|---|---|---|---|---|---|
| 1, 1 | 38 856, 38 540 | 41 951, 41 908 | 330, 290 ms | 21, 36 ms | 30.3, 28.8 % | 22.3, 22.1 % |
| 4, 2 | 77 458, 78 184 | 90 430, 90 066 | 322, 245 ms | 84, 126 ms | 29.3, 28.3 % | 16.1, 16.0 % |
| 14, 12 | 471 724, 469 255 | 589 778, 589 218 | 263, 398 ms | 92, 95 ms | 27.3, 28.1 % | 7.0, 6.8 % |

Time sorting counts as waiting. The longest wait includes being preempted on a loaded machine. Sorts in a minute: 92, but 77 and 83 after on one worker, where the rest is longer than the walk takes to move 3.2 m.

**One sort** (main at load 9 to 24, after at load 21 to 50):

| | Main | After |
|---|---|---|
| All of the queue, 1 / 4 / 14 threads, best run | 135 / 122 / 116 ms | 108 / 54 / 35 ms |
| Longest that one worker is at it | the whole sort | 2 to 6 ms at 1 thread, 2 to 11 ms at 4, 20 to 42 ms at 14 (preempted) |
| Popping 14 336 jobs, lock held | 28 ms | 19 to 20 ms |
| Giving up a quarter of the jobs, frame thread, lock held | 215 ms | none: the workers do it |

Keeping back the 1 024 nearest jobs for each worker while one thread sorted the rest (tried first) left waits of 280 to 320 ms.

**Follow-ups, with their cost.**

- On one or two workers sorting is still a large share of the time: 110 to 170 ms of one thread a sort, 1.5 sorts a second at a walk, so up to about a quarter of one worker and an eighth of two. Far jobs change order little in 3.2 m; sorting them less often would cut most of it.
- On the 4090 a walk leaves the workers idle about half the time, and this harness found 18 to 30 % on main, more on a busier machine. The sort does not explain all of it: the final 4090 run should read the idle time again.
- One worker is below the low-end reference (4 threads, 2 workers).

## Bricks on a Glacier (#418 slice 3a)

`gen_cost`, 2048 map, one thread, median CPU per brick: a ring on a Glacier 75.7 µs, against 53.1 on a river and 14.1 at the Spawn. Measured on a loaded box, about ±30%.

**Follow-up.** The bounds decide 72.5% of the bricks on a Glacier against about 96% elsewhere. Deciding solid ice bricks from the ice's height would close most of that gap; not tried.

## Tree bark, moss and leaf shading (#525)

Measured on the 4090 at 1280×720 over 34 shots, each a corridor of bricks cut from a forest or an open stand, so not a whole loaded scene.

- **Scene memory** is 14.9 % more than on main in total (339.7 MB to 390.1 MB), from 0.1 % (larch) to 26 % (oak and pine stands). The solid Voxel counts are the same, so it is more Materials in a brick. With one part switched off, on the oak crown and pine trunk shots, the bark patterns were 12 to 16 % of the increase and the crown shading 18 to 22 %; the rest was not split further.
- **GPU time** is 2.0 % more than on main over the same shots (139.9 ms to 142.7 ms, summed).
- **The bark relief alone** (level 0) costs nothing measurable: 10 close shots, on and off, are within 0.15 % of memory and within the run-to-run noise in time.

**Follow-up.** A tighter brick palette, or fewer tones per bark and crown, would win the memory back. Check the 512 MiB low-end floor with an oak and pine forest at the showcase run.

## The loader's threads waited for the Windows heap (#587)

On the 4090 PC the game used about 4 of 16 threads after the first minute, and ground 25 to 100 m away came after 160 to 310 s. Measured with a temporary instrumented build (per second: jobs, queue, what each worker and the scene thread were doing, CPU of each thread from the OS; publishes over 4 ms), seed `0xc83e69ec39b590db`, 50 km, standing at the spawn, Windows. Frames were about 13 a second in every run (also on main), all of it in "surface acquire".

**The cause.** All 14 workers were inside a job, most of the time, yet used only 2.6 to 4.2 cores between them: they were waiting for the Windows process heap, which is behind one lock. A Plant pass makes about 11 000 allocations (18 MB). Outside the game, the same jobs run on their own, the process heap against mimalloc:

| Jobs a second (cores busy) | Heap, 1 thread | mimalloc, 1 thread | Heap, 14 threads | mimalloc, 14 threads |
|---|---|---|---|---|
| Plant passes, level 8 | 97 | 106 | 236, 161 (5.3, 3.8) | 805, 788 (13) |
| Children, level 9 | | | 473, 431 (10.2 to 10.7) | 620, 626 (13.1 to 13.3) |
| Children, level 2 | | | about 8000 | about 8000 (13) |

At 14 threads 71 to 81 % of the threads' time was in the heap (4.5 % with mimalloc). Mutex waits in the loader and its caches were small. They were not short of work: the queue held 150 000 to 900 000 jobs, so no queue limit, in-flight limit or gate on parents held them back. The scene thread used at most 0.15 of a core before and 0.8 after, the frame thread under 0.3. So the client now uses mimalloc on Windows. The server, the tools and the Linux build are as before.

**In the game**, old (main, `bb43eb08`), new, new, old, about 340 s each, one straight after the other:

| | Old | New | New | Old |
|---|---|---|---|---|
| Jobs finished | 485 000 | 4 519 000 | 5 404 000 | 472 000 |
| Cores used, mean | 4.31 | 11.34 | 13.26 | 4.14 |
| Last brick within 25 m | 6.4 s | 6.5 s | 4.8 s | 5.0 s |
| Within 50 m | 308 s | 187 s | 153 s | 320 s |
| Within 100 m | 311 s | 224 s | 179 s | 322 s |
| Whole view | not in | not in | not in | not in |
| Publishes over 4 ms (longest) | 1 (4.8 ms) | 0 (3.3 ms) | 0 (2.4 ms) | 2 (5.1 ms) |
| Peak working set | 6917 MB | 9033 MB | 9082 MB | 6955 MB |

The peak is higher by about 2.1 GB, with about ten times as many jobs finished; how much of it is the allocator and how much is more of the world loaded was not separated.

**Why near ground still waits.** The queue's order (strict view first, chosen on 2026-12-26) puts all ground that is more than two levels too coarse, anywhere on the Planet and in view or not, ahead of near ground that is less coarse than that; only the bubble within about 25 m is exempt. That is millions of jobs. The order is unchanged here. What other orders would give, measured only (not in the code; one run each, on a busier machine):

Seconds until no job within that distance is waiting (ground is the children jobs, trees the Plant passes; ">270": not by the end of the run):

| Order | Ground in view, 25 / 50 / 100 m | Ground all round, 50 / 100 m | Trees within 100 m, in view |
|---|---|---|---|
| As now (three runs with mimalloc) | 5 to 10 / 150 to 190 / 180 to 225 | >270 / >270 | 10 |
| A. All within 100 m counts as the bubble | 10 / 15 / 50 | 70 / 155 | 50 |
| B. What is in view within 100 m counts as the bubble | 10 / 15 / 50 | >270 / >270 | 50 |
| A, with trees waiting for ground only in the 25 m bubble | 5 / 15 / 70 | 85 / 160 | 70 |
| C. Three steps: the 25 m bubble as now, then all within 100 m, then the rest | 10 / 15 / 55 | 70 / 170 | 15 |

In every one of them nothing beyond 100 m is refined until that near ground is in. In A and B the trees next to the player also come late: they queue behind all the ground of the wider bubble. C avoids that and is the one to take if near ground should come first; its middle step could also take only what is in view, as B does (not measured).

The targets of the issue (100 m in 5 s, everything in 30 s) are not met by any of them.

**Follow-ups, with their cost.**

- ~~Choose the order (table above).~~ Chosen and built: "100 m in view first", next section.
- The allocations themselves: `join_clusters` (`trees/crown.rs`) makes about 70 % of a Plant pass's calls, `Near::scan` (`rivers.rs`) 13 to 51 %, and the tree builder's vectors most of the bytes. With mimalloc the heap is 3 to 5 % of the threads' time, so reuse of these would gain about that.
- The dedicated server and the Linux client use glibc's allocator, which was not measured.
- A low-end run has to check the peak memory with the new allocator (owed with the showcase run).

## 100 m in view comes second (#587)

The order is now: the bubble within about 25 m (ground and its trees), then what is in view within 100 m (ground and its trees), then the rest, view first as before. The same PC, seed and spawn; old (main, `acde0e50`), new, new, old, 260 to 365 s each, one straight after the other. Seconds until no job within that distance is waiting, from a census every 5 s:

| | Old | New | New | Old |
|---|---|---|---|---|
| Ground in view, 25 / 50 / 100 m | 5 / 145 / 170 | 5 / 10 / 40 | 5 / 15 / 70 | 5 / 140 / 200 |
| Trees in view, 25 / 50 / 100 m | 10 / 10 / 10 | 5 / 10 / 10 | 10 / 10 / 10 | 5 / 5 / 5 |
| All round 50 m, 100 m, whole view | not in | not in | not in | not in |
| Jobs finished | 4 550 000 | 5 370 000 | 5 360 000 | 5 340 000 |
| Publishes over 4 ms | 0 | 0 | 0 | 0 |
| Peak working set | 9064 MB | 9159 MB | 7797 MB | 8734 MB |

(The first old run was shorter in loading time: the World map was built in its first 120 s.)

- **Turning round.** After a 180° turn at 20 s the middle step follows the view: nothing within 25 m was waiting, ground within 50 m was in 5 s after the turn and within 100 m 25 s after it, while ground behind (25 m and out) stayed queued.
- **Behind you** nothing past the 25 m bubble comes in until the whole view has: that is the chosen order. A fourth step (100 m all round, after 100 m in view) would change it; not built.
- **Walking.** 100 m at 6 m/s from 20 s (with the noclip camera: a walker stops at the trunks): at every census nothing within 25 m was waiting, and nothing in view within 50 m. In view within 100 m a few thousand jobs trailed while moving and were in about 8 s after stopping. That camera ends up inside the ground uphill, so no picture of it was judged; a shorter run on foot showed no holes.
- **The far view** at 5 s is a rough cover (a few pale patches in the canopy, on main too); from 15 s it shows no holes. The spawn is in a forest, so trees hide most of it; it was not judged from open ground, and no run reached its final level.
- **The 13 frames a second** of these runs is the present wait, not the game. With Fifo the GPU is 0 to 25 % busy and each frame waits about 65 ms for the surface; with vsync off (instrumented build) the same scene ran at 80 to 170 frames a second with the GPU at 99 %. `nvidia-smi` reported no active display on the card during the runs, so the likeliest cause is a monitor that is off or on another input; that was not checked at the desk. Workers held back (512 jobs not yet taken in) were 0.6 to 0.7 of 14 in the first 29 s with Fifo and 1.1 with vsync off.
- **The scene thread** used 0.47 to 0.50 of a core on average, over 0.7 of one in about a third of the seconds (mostly taking finished bricks in), and held the workers back by 0.1 to 0.2 of 14 on average: not what limits loading here.
- **Memory with mimalloc.** At the same number of finished jobs (480 000) the peak working set so far was 6.9 GB with the process heap and 7.2 to 7.5 GB with mimalloc, so about 0.2 to 0.6 GB of the 2.1 GB above is the allocator and the rest is more of the world loaded (4 million further jobs). The heap also gave memory back late in its runs (down to 4.4 to 5.5 GB), mimalloc did not.

## The middle step reaches 200 m (#551)

On the 4090 PC ground within 100 m was complete after 63 s and within 200 m after 695 s (200 to 400 m took 122 s). Between 100 and 200 m the ground is at most two levels too coarse, so it waited for every brick anywhere more than that. `NEAR_VIEW` is now 200 m (ADR 0004).

Measured headless on the dev box (the no-GPU cold start, 4090's Spawn and tree settings, 2 loader workers, temporary job counters; bias 0.8 does not fit that box, so two coarser biases):

| Seconds to "near N m complete" | 100 m | 200 m | 800 m |
|---|---|---|---|
| Bias 3, 100 m then 200 m step | 222, 154 | 577, 191 | 675, 445 |
| Bias 1.5, 100 m then 200 m step | 272, 207 | 1699, 335 | 1927, 1228 |

The box's load fell between the runs, so the times are not compared one to one. The counts do not depend on it: between "100 m" and "200 m" the old order spent six to seven times as much CPU on far jobs as on the ring (bias 1.5: 1 744 CPU s of far jobs, 249 of ring jobs); the new one does under 200 far jobs. The total work is the same.

**Follow-up.** Far tree passes are the largest part of the far work: beyond 800 m at bias 1.5, 25 800 passes took 1 027 CPU s (40 ms each), against 5.7 ms for a ground brick at the same distance. Making them cheaper shortens the far view and the whole fill, which no order does (the 4090 run's fill: 95 580 worker-seconds, 6 970 s).

## The middle storey (#435)

A third layer of Plants: young trees and bushes, at most 2 candidates a 6.4 m cube, in levels 0 to 4.

- **Memory.** Its own cache of sites: a 128th of the memory to use, from 16 MiB to 192 MiB (`MIDDLE_SITE_MEMORY`), 64 KiB nominal a slot with the real bytes counted (largest measured cube: 36 KiB), plus the coarse-level cache of blocks that every layer has, which this one rarely asks (boxes of more than 64 blocks).
- **Threads.** It adds no serial path: it is made with the brick, on the thread that makes the brick.
- **Scene memory** was not measured (owed with the showcase run). Young trees add leaves above the ground bricks of a forest, up to about 5 m.
- **Generation cost** (`gen_cost --runs 1 --sets forest,meadow`, CPU µs a brick, `main` then this branch, one straight after the other, on a shared machine): forest 32.65 then 30.83, and 30.40 then 30.52; meadow 16.67 then 15.31, and 15.21 then 15.34. No difference beyond the spread between runs. An earlier five-run set, on an older base and before the young trees' last shape fixes, read forest about 8% dearer (30.5 to 33.0). No memory beyond the cache above was measured.

## Curtains on trees (#529)

Vines, beards and woody ropes are more shapes on the trees that have them (`planet/trees/curtains.rs`). Nothing new runs on its own thread and nothing is kept outside the caches there were.

- **Generation**, `gen_cost --sets forest,meadow`, CPU µs a brick, without and with curtains from one binary, one straight after the other: forest 33.90 → 35.35 (+4.3 %); meadow, which has no curtains, 15.82 → 18.41 (+16 %), which is the noise of the shared dev box in that pair. A pair before the cords were given their clumps: forest 31.20 → 33.50 (+7.4 %), meadow 15.78 → 15.81.
- **Where curtains hang** (25.6 m cubes of level-0 and level-2 bricks in the Jungle, the Wetlands and the Temperate forest): two pairs of runs disagreed in sign (+26 % to −8 %), so the load of the shared dev box hid the difference in time. Owed on an idle machine.
- **Brick heap bytes** in those cubes: Jungle +3.5 % (level 0) and +3.0 % (level 2), about 0.7 MB a spot; Wetlands +0.8 % and +0.2 %; Temperate forest +0.2 % and none.
- **Plant cache**, the forest cubes of `a_cube_with_plants...`: mean 22 827 → 23 693 bytes a cube (+3.8 %), the fullest 63 440 → 65 324. No budget was raised. **Follow-up:** the test limits a cube to 65 536 bytes, so about 200 bytes are left for the other tree tickets.
- **The low end** keeps 35 % of the curtains (`Planet::with_curtain_density`, sized from `machine::profile()`), a stable subset.
- **Longer, ragged swamp cypress beards** (about 19 a tree and to 3 m, from 14 and to 2 m, each one narrower), over 1340 wetland cubes of the test Planet: a cypress with beards holds 23 143 → 23 789 bytes of shapes (+2.8 %); a cube 46 586 → 46 891 bytes on average (+0.7 %). No shape holds anything new, and the forest cubes that the 65 536-byte test measures do not change (65 324). **Follow-up:** the test does not measure wetland cubes, and 279 of the 1340 were already over 65 536 bytes before this (279 after; the fullest 286 832 both times, a cube of willows).

## Tree levers on weak and strong machines (#534)

One function, `Levers::for_profile` (`planet/levers.rs`), sizes the five levers of `docs/plants.md` §9 from the machine. A machine of 12 threads, 6 GiB of video memory and 11 GiB of free memory or more has every lever at its ceiling (12 GiB of video memory, and the free memory only where that was unknown, until #646). A strong one (from 12 threads and 12 GiB, all of it at 16 and 16) also starts at a finer LOD bias, down to 0.8, where the memory holds it. That needs the video memory to be known, which it is for a discrete card since #646.

**Scene memory, calculated, not measured** (brick records and `brick_refs` of a full ring at all nine levels in one Biome, sampled from the generator's own bricks, the same columns before and after; water, buffer slack and the reserve are not counted):

| MiB | low end before | low end after | high end before (bias 1.0) | high end after (bias 0.8) |
|---|---|---|---|---|
| Temperate forest | 191 | 191 | 798 | 1 241 |
| Jungle | 250 | 252 | 1 107 | 1 687 |
| Meadow | 185 | 185 | 735 | 1 121 |

The change between the columns is good to a few percent. The absolute figures are not: take them as ±50 % (the recorded measurements of earlier generators are higher than this sum for the low end and lower for the high end). The limits are 512 MiB and 4 GiB.

**Generation** (`gen_cost --stride 8 --runs 1`, level 0, one thread, CPU µs a brick, `8da4f3a9` then this branch, a shared and busy box):

| set | high end | low end | low end again (`--runs 3`, medians) |
|---|---|---|---|
| spawn ring | 15.4 → 14.9 | 17.8 → 18.4 | |
| forest | 44.3 → 45.7 | 49.5 → 49.0 | |
| meadow | 30.7 → 29.6 | 28.0 → 30.9 | 46.3 → 26.9 (a slow spell in the first) |
| grove | 32.3 → 30.9 | 29.6 → 28.5 | |
| jungle | 43.5 → 46.7 | 34.5 → 38.2 | 33.3 → 41.9 |
| forest edge | 36.0 → 37.2 | 29.2 → 34.3 | 28.2 → 30.4 |

Follow-ups, not cheap:

1. **The low end's Jungle and forest edge cost more to generate at level 0** (Jungle +11 % and +25 % in two pairs, forest edge +17 % and +8 %). A weak machine now keeps every bush and shrub, and a ground-cover candidate that it leaves out is rejected only after its spot and kind are worked out (before, at once). A cheaper early rejection needs the kind to be known from the pick without the spot.
2. **The strong machine's finer bias is 55 % more scene** (table above) and about as many more bricks to make at the load; load times on the 4090 are not measured.
3. **Video memory is never read.** (Done in #646, see below.) `machine::detect` leaves it unknown, so the strong machine's reach (and every other budget that asks for it) sits at the unknown case on every real machine, the 4090 included.
4. **Cliff curtains (#530) are not thinned on a weak machine.** No lever covers them; their cost on the low end is not measured.

## The card's memory is read (#646)

`render::read_card`, called at the client's start, reads the adapter that the renderers ask for on a thread of its own and hands it to `machine` (`machine::Card`), which does not depend on wgpu. The figure is the biggest device-local Vulkan heap of a discrete card, rounded up to 512 MiB (the total, not what is free). Integrated and software GPUs stay not known, the server reads no card, and `--video-memory-mib`, the variable and `--profile low-end` still only lower it. `machine::profile()` waits for the read; `machine::threads()` and the pool do not.

It reaches the levers of the Plants (#534), the scene's budget, the clouds' march images and the mirror ray. The levers' video memory range is now 4 to 6 GiB (4 to 12 before), so only a card under 6 GiB is thinned, a 4 GiB one to the floor. The levers follow the weakest of the threads, the video memory and the free memory (the free memory counted only where the card was unknown before), so a good card does not thicken the Plants of a PC short of memory. With full Plants the calculated scene (the #534 table, ±50%) is 735 to 1107 MiB at bias 1.0, against a budget of 1610 MiB at 6 GiB.

**Cost**, on lavapipe in a release build: a second adapter request from the same instance takes 0.16 to 0.18 ms and reading the heaps 1 to 20 µs. The instance (21 ms) and the first request (8 ms) were made at every start before; they are now made on the read's thread, and the window's renderer shares the instance. The main thread waits for them before it opens the window. On a real driver the start-up line `card: …; read in X` gives the instance and first request; the second request is not measured there.

## Falls: curtains and streaks (#370)

The generator's part is the curtain in `Near::shape` and its Voxels for a junction drop at or
over `LEDGE` 2 m, a steep stretch over `STEEP` 0.3, and the face that the lower channel's
ground-step shows; the render's part is `water_fall_streak` in the shared pure
`water_waves.wgsl`, called by both views through `water_surface` (`water.wgsl`), with no new
pass, texture or buffer.

- **`gen_cost`**, one thread, release, the client seed's 2048² map, `--sets "spawn ring,river"
  --runs 5 --stride 4`, back to back on the dev box (14 threads, load average 2.2, both map
  builds 19.0 s), median µs a brick with the range of the five runs:

  | set | base (`e735348`, generator 24) | head (generator 25) |
  |---|---|---|
  | spawn ring (level 0, gated) | 10.31 (10.19–10.52) | 10.29 (10.22–10.40) |
  | river | 23.86 (23.78–24.29) | 24.19 (23.89–24.34) |

  The spawn ring is unchanged within the run noise and stays well inside #247's 25–35 µs. The
  river set adds **0.33 µs a brick (+1.4%)** for the curtain's column pass at a fall; the side
  table's sample is the same 20,829 entries of 540,230 bricks on both sides (entry cost 0.038 µs
  a brick), since the curtain changes the bricks' Voxels, not the number of water entries.
  Recorded, not gating.
- **Client-seed counts** (2048² map): 42,869 junction drops of 2 m or more (43,498 at any level),
  64,797 steep edges (slope over 0.3) and 449,464 river edges/texels in all. `GENERATOR_VERSION`
  is 25; the pinned brick, region, coarse and side-table hashes did not move because their golden
  boxes hold no junction drop. The curtain and fall entries are equal at 1, 4 and all threads
  (`planet/water.rs::fall_bricks_and_their_entries_are_the_same_at_1_4_and_all_threads`).
- **Not measured here:** the 4090 tour sheet with the `fall` shot, the GPU cost of the streak and
  foot foam, and `gen_cost` on the 4090; the `needs-benchmark` run covers them. The streak is a
  branch and a few noise evaluations on a fall-flagged water face, fading out past 100 m, and flat
  water is bit-for-bit unchanged; no GPU timing gate is added.

### Brought onto main (generator 37, 100 km Planet)

The numbers above are from the old 320 km Planet. Today, client seed, 4096² map:

- **Counts**: 859 junction drops of 2 m or more, 19,788 steep edges (slope over 0.3), 146,800 river
  edges; 117 places where a river drops over 4 m into the sea (up to 56 m). The tallest junction
  drop is 25 m and the tallest steep edge falls 75 m.
- **`gen_cost`**, one thread, release, `--sets "spawn ring,river" --runs 5 --stride 4`, main
  `9904ae84` then this change, back to back on a shared Windows box (16 threads, other jobs and a
  game open), median µs a brick with the range of the five runs:

  | set | main `9904ae84` | with falls (`fbc801b6`) |
  |---|---|---|
  | spawn ring (level 0, gated) | 35.14 (29.27–37.67) | 32.76 (31.45–40.57) |
  | river | 127.46 (110.73–200.95) | 83.48 (76.91–91.81) |

  No regression shows, and nothing finer can be read from it: main's run took the load (and built
  the map first), so the lower river number is not a speed-up. The river set's bounds scan reads
  1.75 µs a brick on main and 2.64 µs with falls, though on the quieter run. Recorded, not gating.

Follow-ups (none blocks the merge):

- **Breaks in the sheet.** The tall falls are covered from lip to foot: a test walks each column of
  61 tall reaches. The walk round four falls that found breaks, the worst a step of about 5.5 m
  (16.63° S, 177.10° W), was made before the tall-fall round and has not been walked again.

### The tall-fall round (generator 41)

`gen_cost` on its 2048² map, one thread, release, `--sets "spawn ring,river" --stride 8 --runs 1`,
main `cfbfd90d` and the branch back to back on the dev box (14 threads, load average 8 to 14 from
other jobs), two rounds in opposite orders, µs a brick:

| set | round 1: main, branch | round 2: main, branch |
|---|---|---|
| spawn ring (level 0, gated) | 15.08, 14.98 | 13.47, 18.35 |
| river | 47.04, 38.89 | 31.93, 33.34 |

The load makes one run swing by a third (the spawn ring, which has no fall, reads 13.47 to 18.35),
so no difference between the sides shows. The river set is 17% lower on the branch in one round and
4% higher in the other. Recorded, not gating.

## Mist at the foot of falls (#371)

The list is the generator's (`WorldMap::mist_falls`), made once on the loading thread in all
threads; each frame `brick_store::nearest_fall_feet` filters it by distance, sorts and truncates it
to `FALLS_FLOOR` 8 on the low-end profile or `FALLS_CEILING` 24 otherwise. The cloud uniform carries
24 feet (384 bytes) and `cfg.w` is the count. The cloud pass runs the mist as its own march
(`march_mist`, 0.5 m target steps, at most 128, spans merged from up to 24 bounding ellipsoids, one
per foot, sized from its mist) beside the clouds, or as a mist-only pass under a clear sky
(`Weather::Clear` with a fall near: no cloud layers, no shadow map, no density cache; no fall near
runs no pass and holds no cloud bytes). `ext_lit` adds the mist to the light march, while the
density cache's fill remains cloud-only.

- **Dev box tests** (lavapipe, release): the clear-sky mist test at 256×144 on the floor tier
  changes 20,199 of 36,864 pixels, max channel difference 12, counters 2,304 rays, 17,051 steps,
  max 12 steps a ray, 0 bad, with the `clouds` pass recorded; the low-end and big profiles both
  record the pass with 0 bad (`tests/clouds.rs`). A clear sky with no fall has no pass, no timing
  entry and `cloud_bytes() == 0`, and after the fall is removed the frame is bit-for-bit the clear
  sky. The same held water time gives the same image; water time 0 vs 5 s and wind `None` vs
  `Some([-17, 0, 11])` both change pixels. `cargo fmt` and the shader lighting check pass.
- **The list's CPU cost.** The list holds 802 feet on the client's 4096² map (497 at the ends of
  steep runs, 305 at junction drops), made once on the loading thread. On the dev box (8 threads,
  load average 8 to 13 from other work, so these are upper figures; release), the map read from the
  cache: 50 to 72 ms at 4 to 8 threads and 108 ms at 1. The first call in a process that had just
  built the map was 1.38 s for the runs' part, which includes routing the rivers. The list of the
  497 runs alone took 23 ms on the 4090 PC.
- **The per-frame filter** was 1.4 µs median and 2.7 µs p99 on the 4090 PC with 497 feet. It now
  walks 802 and sorts twice (for the fade); not measured again.
- **Pixels.** The mist is up to 18 m across and 22 m of spread (10 and 12 before), and a great
  fall's is listed out to 1920 m (1536 before), so more rays march it and march it further. The GPU
  cost on the 4090 is not measured (`needs-benchmark`).
- **Follow-ups:** the per-frame filter walks the whole list; a grid over it would cut that if a
  timing shows it.
- **The sun at the mist** (`mist_sun`, the land's shadow on it): 18 shadow rays a fall in the list, 432
  a frame at most and none with no fall near, through the surfaces' own traversal. Its GPU time is
  not measured; it is for the `needs-benchmark` run.
- **Open for the 4090** (`needs-benchmark`): real-time costs with a fall near and away on both
  cloud tiers, `passes[clouds]` recorded on both profiles in the real-time timing, and the mist while
  Reference accumulates in a tour sheet. The mist-only clear-sky pass adds a cloud pass where there
  was none; its wall cost on the 4090 is unmeasured from this environment. Stream bench not expected
  to move (the loader and culling are unchanged): the `needs-stream-bench` run records it.

## Cheaper bricks after terrain wave 2 (#482, #671)

2026-12-30, generator 41, every brick and hash as before. Three hot paths, found with a sampled
profile of the Spawn ring and of 300 000 level-0 bricks replayed from the kilometre walk. The shares
are of those profiles; the box was shared (5 cores, load 10 to 22), so shares are firmer than times.

| Path | Before | After |
| --- | --- | --- |
| Bare ground check (`Planet::may_be_bare`): asks the box's middle and a loose range first, the exact field range only when they cannot tell | `brick_layers` 12.4%, `warped_box` 12.5% of the ring | 2.2%, 3.3% |
| Glacier block read (`Glaciers::block`): a row in one or two pieces, not sixteen texels one at a time | lookup 12.5% of the replay | 0.8% |
| Bed step (`Strata::step`): the bed's pair of layers read once per point, not twice | 22.6% of the replay | 14.8% |

Then in the same #482 work, also 2026-12-30: the ground's range is found once a brick for the
terrain and the grass blades (spawn ring, one brick in 16: 33.3 to 32.0 µs a brick); empty plant cubes
are passed over together and a row's blocks found once; the warped texel box of the Formations is
found once for all kinds; and a plant's kind and mode are read from the Biome table once, not parsed at
each candidate. Far bricks, one old/new pair on the dev box (load about 20), forest, about 210 bricks
a level: level 7 cold 6.0 to 5.6 ms a brick, level 8 37.6 to 28.6 ms, the whole run of
levels 6 to 8 39.7 to 36.1 CPU s. The ring at one brick in 16 showed no difference in CPU time (its
run is mostly Planet setup). Every brick and hash as before.

The coarse cache (#431) does thrash at level 8. It has about 5,300 slots and 128 MiB a layer on a
16 GB machine, about 95% of the blocks a far brick asks of are empty, and empty entries take slots.
Measured with a temporary instrumented build at the forest, 444 level-8 bricks: 128 MiB gave 37.7 ms a
brick cold and 28.2 ms warm; 2048 MiB gave 28.7 and 5.8, with 342 MiB held in about 1,800 non-empty
blocks of 170 to 190 KB each. Level 7 was not limited by the cache in that test. Follow-ups, in order:
a smaller far entry (or a larger budget, from the `machine` crate, floor and ceiling tested) so
non-empty blocks stay; then the candidate's height work (`relief_and_steepening`, `Detail::height`,
`ridged`, about half of a cold far pass) and `Tree::new`. Leaving empty entries out of the coarse table
alone was tried and gave no clear gain (63.5 to 67.1 CPU s for levels 7 and 8, one pair), so it is not
in.

**Far-tree coarse cache, later on 2026-12-30.** The coarse cache now keeps compact far copies
(`Tree::far`): only the shapes that show at levels 6 to 8 (the leaf masses, the envelope and wood at
least 8 Voxels wide) and the fields a far brick and `reaches` read; `coarse_entry` makes them once
per block, while the cube cache keeps the whole trees for the tools, hashes, sites, hollow rooms and
point queries (`plants_in_box` reads the cube cache directly). `keep_coarse` keeps an empty block
only in a free slot or one holding another empty block, so air does not push out a block with
Plants, and the slot table is sized at 2 KiB a slot (was 8 KiB), with its own bytes taken out of
each shard's budget, so the budget rather than direct-mapped collisions limits a full cache and the
whole cache stays within `CoarseBudget`. `CoarseBudget::of` is unchanged: 16 MiB floor, 40 MiB on
the low-end reference, 256 MiB ceiling; the low-end budget does not grow. On the test boxes the
coarse cache's entries fell from 3 981 024 to 3 285 780 bytes at the low-end budget and from
4 126 832 to 3 286 284 at the ceiling; with the slot tables (0.16 and 1.05 MB) the caches held
3 449 620 and 4 334 860 bytes, both within their budgets (down from 4 021 984 and 4 388 976 bytes).

Far bricks, one old/new pair on the dev box (same harness, `BHAYANAK_MEMORY_MIB=2048`, cache hit,
load about 14, forest, 217 level-7 and 207 level-8 bricks): levels 6 to 8 took **44.2 to 34.9 CPU
s**; level 7 cold/warm 5.21/1.07 to 4.82/0.95 ms a brick; level 8 cold/warm 31.46/22.54 to
23.30/6.47 ms a brick. A memory probe with the same budget (coarse 16 MiB, site floor) at level 8
held 7 MiB of coarse trees against 6 MiB (more non-empty blocks kept, within the budget), 39 MiB of
site trees either way, RSS 1 736 160 to 1 735 808 KiB and peak RSS 1 806 788 to 1 806 676 KiB.
`check.sh` (ring, walk replay, 39 level hashes, Guard), the golden tests and the pinned brick tests
are equal; the coarse cache test holds the same boxes at 1, 4 and all threads at both ends of the
budget, and the far copy test checks the shapes and claims at levels 6 to 8. Still to do in #482:
the candidate's height work (`relief_and_steepening`, `Detail::height`, `ridged`, about half of a
cold far pass), `Tree::new`, and the `dead.rs` piece-pair box test.

**Far-tree generation, later on 2026-12-31.** Four more bit-identical changes, all in how a result
is reached and never what it is:

- `Detail::height_bounds_near` keeps the sum of the first four octaves (and `Ridged::bounds_near`
  the first two of the ridged layer) in the cache, and `Detail::height` / `Ridged::height` at
  Voxel size 1 start from that sum and add the remaining octaves in the same order.
- `dead.rs`: `hold` skips a pair of pieces whose boxes do not overlap before the exact ends-in-box
  test; `carried` tests reach boxes and axis boxes before exact distances, uses one point for a
  blob or a cone and three for a limb, exits `within` on any squared axis term over 1 (all terms
  are not negative), and finds the nearest axis by the least squared distance with box-gap pruning
  (the square root keeps the order).
- Tree cube sites: `plant_sites_in` keeps up to 2048 cubes of the trees' layer in a thread-local
  table keyed by the planet's `sites_id` and the cube. Crowding asks for the sites of the cubes
  round a tree before those cubes are built, which used to recompute every candidate of about
  13 500 neighbour cubes at level 8; the later `make_plants` pass reads them back instead. Layer
  `Trees` only; the 2048 entries take a few MiB at most per thread and are keyed per planet.
- `Site::about` returns the height and the crown radius from the same draw stream rather than
  running it twice for each neighbour.

Far forest bricks, one old/new pair of saved baseline and new release binaries
(`bench_482`, `BHAYANAK_MEMORY_MIB=2048`, `--half 2`, 125 bricks a level, cold pass, Temperate
forest and Jungle, medians of four alternating runs, other apps on the box so times moved by up
to 10% between rounds): level 8 cold Temperate forest **2.992 to 2.477 CPU s** (23.9 to 19.8 ms a
brick, -17%), Jungle **1.993 to 1.625 s** (15.9 to 13.0 ms, -18%); levels 6 to 8 together **6.97
to 5.84 CPU s** (-16%). Every level hash matches the baseline at 125 bricks a level (Temperate
forest 6/7/8 `ddb99708b5647bd9` / `473d30036d3ec7b8` / `f6c41915ff89068c`, Jungle
`c92f85d270ecad44` / `3549590e94509c33` / `1fc812cf53befbf5`). The golden tests, pinned bricks,
coarse-cache determinism at 1, 4 and all threads, forest, dead-wood and detail tests and
`fmt`/`clippy` pass. Remaining in #482: `Tree::new` (`Builder` and harmony, the largest piece of the
level-8 profile after the sites reuse) and the rest of the candidate's field blending and
`relief_and_steepening`.


### The ground cell's Biome order and warp reuse (#482)

2026-12-30, generator 41, every brick and hash as before. The 4-thread Spawn-ring profile put the
ground cell path (`GroundBounds::ground_at`, 207,081 worked-out bricks, 106,025,472 calls) at
about 12 s of 75-80 CPU s: each point of a brick whose corners lie in one map cell (`ElevationCell`)
sorted the four corners by Biome row (a table lookup in every comparison), computed their bilinear
weights twice, and on a miss of the cell warped the point again in the fallback.
`ElevationCell` now keeps the Biome order of its four corners; `Blend` takes that order and
computes the bilinear weights once; the cell returns the direction it already warped for the
fallback, and `GroundBounds::ground_at` passes the radius it already has.

`proof_482` (local harness, cached client-seed 4096 map; ring coords 2,193,940, kept 1,218,393),
old and new alternating three times on the dev box (8 cores, 16 threads; shared load, CPU seconds
more stable than wall):

| ring | old 4 threads | new 4 threads | old 16 threads | new 16 threads |
| --- | --- | --- | --- | --- |
| CPU s, median (three runs) | 69.36 (68.92, 71.59, 69.36) | 65.61 (65.05, 69.83, 65.61) | 77.39 (77.22, 78.28, 77.39) | 75.70 (75.00, 75.70, 75.77) |
| wall s, median (three runs) | 17.57 (17.37, 23.29, 17.57) | 16.94 (16.37, 18.22, 16.94) | 6.02 (5.64, 8.56, 6.02) | 6.69 (5.64, 6.69, 13.07) |
| CPU s, one full run | 68.03; 76.61 at one thread | 66.92; 65.03 at one thread | 77.48 | 74.41 |

The 4-thread CPU median is 5.4% lower; ring wall at 16 threads is too noisy under the shared load
to read (one full pair 5.54 vs 5.56 s). Every hash is equal: ring `0113adfef54bbcf6` at 1, 4 and
all threads, far whole `f32ce11ff58e58de` and all 18 levels, Guard `40b76f241a2b4c83` (38,472
bricks). `cargo test -p planet-gen --release` passed 633 and failed the 8 already failing on main
(the #630/#673 terrain and pin tests, and two `rivers::tests` cases whose paths (`fields_at_map`,
`Near::build_map`) this change does not touch); `cargo clippy -p planet-gen --all-targets -- -D
warnings` and `cargo fmt --all --check` clean.

### Cheaper detail and warp bounds (#482)

2026-12-31, generator 41, every brick and hash as before. A profile of the Spawn ring put the
bounds work of a brick at about a fifth of its CPU time: `Detail::bounds` was 12.1 s of 79.7 CPU s
at four threads (of which `ridged.bounds` 4.2 s), `field_range_loose` 4.1 s, and the warp's
`octave_range` 22.4 million calls. All of the range and linear-form arithmetic is kept bit for bit;
only repeated work is removed.

- `Warp::octave_range` shares the x and y lerps of the eight corners of an octave's cell (24 lerps
  where each corner did its own 7, 56), the same operations on the same operands.
- `noise::blend_cell_range` hoists the per-axis weight and offset intervals out of the eight-corner
  loop (same products in the same order); `fade_range` reads the peak derivative at 1/2 as the
  constant 1.875 instead of evaluating `fade`; `blend_cell_gradient_range` hoists the offset
  intervals.
- `lattice_linear` reuses its cell's corner vectors and evaluates the centre with `blend_cell`
  instead of a second `lattice_gradient_d` cell lookup and `cell_value_d`.
  `lattice_range_linear` gives the range, Taylor bound and linear form of a ridged octave in one
  cell from one read of the cell and one evaluation of its centre, with the same bits as
  `noise_range` + `lattice_taylor` + `lattice_linear`.
- `Detail::octaves_bounds` borrows all the octave caches once per bounds pass (`with_kept_all`) and
  no longer retries `lattice_linear` on a box known to cross cells or already tried;
  `Ridged::bounds` borrows the cell table once per pass (`with_cell_in`), not once per piece.

`proof_482` (local harness, cached client-seed 4096 map; ring coords 2,193,940, kept 1,218,393),
old (`origin/main` 77c2dac0) and new alternating three times on the dev box (8 cores, 16 threads;
shared load 70-100% from other builds, so CPU seconds are firmer than wall):

| ring | old 4 threads | new 4 threads | old 16 threads | new 16 threads |
| --- | --- | --- | --- | --- |
| CPU s, median (three runs) | 70.08 (67.06, 70.30, 70.08) | 67.16 (66.77, 67.81, 67.16) | 76.70 (76.70, 76.70, 77.05) | 75.30 (76.03, 75.30, 75.16) |
| wall s, median (three runs) | 17.67 (16.85, 17.67, 18.74) | 17.39 (16.96, 17.39, 17.71) | 6.14 (7.23, 6.14, 5.98) | 6.18 (6.56, 6.18, 5.14) |

The new build was faster in CPU in all three pairs at four threads (-0.29, -2.49, -2.92 s; median
-4.2%) and all three at 16 threads (-0.67, -1.40, -1.89 s; median -1.8%); ring wall was too noisy
under the shared load to read. The full proof run gave 1 thread 68.92 CPU / 73.58 wall s, 4 threads
65.22 / 17.79 and 16 threads 75.77 / 14.92. Every hash is equal: ring `0113adfef54bbcf6` at 1, 4
and all threads, far whole `f32ce11ff58e58de` and all 18 levels, Guard `40b76f241a2b4c83` (38,472
bricks). `cargo test -p planet-gen --release --lib` filtered to `noise::tests` (43 passed),
`detail::tests` (13), `detail::ridged::tests` (6) and the warp-box and air-below tests passed;
`cargo test -p planet-gen --release --test golden --test pinned_bricks` passed 19 + 4 (3 ignored
printers); `cargo clippy -p planet-gen --all-targets -- -D warnings` and `cargo fmt --all --check`
are clean.

## Edits: the coarse levels, and what an Edit reports (#144)

The scene thread now remakes the coarse levels once for all the Edits that wait together, not once
for each. Measured on the dev box (12 threads), release, round digs of 1 m radius half a metre
apart, on the 40 km test Planet, at its Spawn and at its pole
(`cargo test --release -p sim --test edit_cost -- --ignored --nocapture`):

| Edits in a frame | Spawn, one pass each | Spawn, one pass | Pole, one pass each | Pole, one pass |
| --- | --- | --- | --- | --- |
| 1 | 195 ms | 194 ms | 1.19 ms | 1.16 ms |
| 4 | 457 ms (114 a click) | 226 ms (57 a click) | 3.32 ms | 1.50 ms |
| 8 | 854 ms (107 a click) | 303 ms (38 a click) | 6.01 ms | 2.30 ms |

At the Spawn nothing is held, so the pass also generates the bricks beside the dig. That is the
worst case. At the pole all the bricks are held.

The count of removed and added Voxels by Material adds 0.1 to 0.3 ms to writing the largest Brush
(267 761 to 511 911 Voxels, 0.6 to 0.9 ms without it). The client's frame thread pays it.

Not cheap, and not changed here:

1. **A coarse remake with nothing held costs 195 to 570 ms for one Edit.** The generator makes the
   bricks beside the Edit, on the scene thread, one after another. A remake spread over the
   machine's threads would take this off the one thread.

## The scene takes finished ground in by region (#577)

The loader's arrivals used to go into the scene in arrival order, so one batch's bricks were spread over many of the scene's regions (8³ bricks), and each was packed, uploaded and built again for every batch that touched it. Now the bricks wait in the store until their **loading region** (8³ made bricks; 16³ until 2026-12-31) is ready (`bins/client/src/intake.rs`): nothing of it is still asked for, or it has a brick in the near bubble, or its oldest brick has waited 50 ms. Ready regions are taken in the order of the loader's queue. (At first the workers also asked the generator about the 24 bricks beside each job; that is removed, see below.)

**Sizes.** The region and the 50 ms are a shape and a time, the same on every machine; nothing here is a budget. A batch is sized by the measured cost of a brick, as before, so a slow machine takes smaller ones. What waits is each brick's key and its urgency, about 150 bytes a brick with the set that finds it (10 000 waiting is under 2 MB). The bricks are the store's, which they were already. The low-end profile does the same as a big machine.

The identity test (`taken_in_by_region_the_buffers_are_the_same_at_1_4_and_all_loader_workers`) holds the scene's buffers equal at 1, 4 and all loader workers, and the drawn bricks equal to arrival order.


### In the game, before and after (2026-12-26)

The 4090 PC (16 threads), standing still at the Spawn of seed 0xc83e69ec39b590db, 50 km, release: old is e43263aa, new is 943fcb26, run in turn (old, new, new, old) with nothing else heavy running, about 276 s each. No monitor was attached and the compositor ran at about 13 Hz, which paced the frame loop, so both measuring builds presented without vsync and were held to 144 frames a second. The logging and that change are temporary, not in the branch.

| | Old (runs 1, 4) | New (runs 2, 3) |
| --- | --: | --: |
| First ground, s | 0.34, 0.28 | 0.25, 0.25 |
| Last arrival within 25 m, s | 5.1, 4.9 | 4.7, 5.2 |
| Last arrival within 50 m, s | 161, 157 | 161, 152 |
| Last arrival within 100 m, s | 162, 160 | 163, 156 |
| Bricks taken in by the end, thousands | 325, 325 | 324, 325 |
| Scene thread µs a brick, within 100 m | 81.3, 84.6 | 63.6, 66.9 |
| Scene thread µs a brick, all | 85.0, 85.6 | 66.1, 68.7 |
| Batches, thousands | 77.0, 79.5 | 50.9, 54.7 |
| Frame-thread publishes over 4 ms, their ms | 5.9; 11.4, 6.1 | 14.2, 10.3; five of 4.0 to 5.1 |
| Peak working set, MB | 6733, 7243 | 7225, 7180 |
| Cores used after the first minute | 4.0, 3.9 | 3.8, 3.9 |
| Loader worker time a job, ms | 4.98, 5.11 | 5.20, 5.02 |
| of it the 24 neighbour questions, µs | none | 103, 98 |

- The scene thread is 21% cheaper a brick and takes a third fewer batches. **Nothing loads sooner**: 25, 50 and 100 m are within the spread of the runs. The scene thread is not what paces this load: it was busy about a tenth of the time (325,000 bricks at 66 to 86 µs in 276 s).
- The neighbour questions are about 2% of a worker job, about 25 thread-seconds over 253,938 jobs (wall time at the lowest priority, so the CPU time is at most that). The scene thread saved about 6 s in all.
- The whole view was not in by the end of any run (about 886,000 pending in all four).
- **Follow-up, not measured:** after the first minute the load uses about 4 of the 16 threads, old and new alike. What the loader's workers wait for is the next thing to find.

### The tree asks the parent's answers once (2026-12-31)

To decide what each of eight children is, the tree now reads the parent's kept answers once, and asks for a neighbouring parent's answers only when a full brick has a face to check. Before, it looked them up again for each brick and face. The same bricks are drawn.

A temporary test (not kept) replayed fixed arrivals over a small made-up ground, and timed `Scene::arrive` alone by this thread's CPU time. Dev box, 12 threads, release build, 182,192 bricks, 5 runs each, old and new in turn, medians:

| Parents in a batch | Old, µs a brick | New, µs a brick |
| --- | --: | --: |
| 4 | 1.86 | 1.77 (5% less; the runs overlap) |
| 64 | 1.21 | 1.07 (12% less) |

This is small: the whole scene thread costs tens of µs a brick in the game, so a load should not be measurably sooner. It keeps nothing more in memory.

### The 24 questions removed, and the loader by region (#768, 2027-01-01)

**The 24 questions.** The workers asked the generator about the 24 bricks beside each job, so that the scene thread did not have to. The questions cost more than they saved, so they are gone. Coast, switch off: ground to 100 m was 142.2 s with them (2 runs) and 133.3 s without (3 runs); in the one round that ran both, 142.7 and 136.9 s. Loader worker time was 711 and 654 worker-s (714 and 669 in that round).

**The intake's own cost.** A call of `Intake::take` went over every held region for every batch. Now a batch costs what has come and what it takes. In an early run at the coast, `take` fell from 71.5 s to 4.2 s with `--region-jobs` off, and from 2.5 s to 1.2 s with it on.

**Measured** with `client bench --load-near`: daedalus, AMD Renoir graphics (shares memory), 8 threads, release, memory pinned with `BHAYANAK_MEMORY_MIB=6144` (starting LOD bias 1.5), one load at a time, no other build running when each load started. Pin the memory: without it, free memory sets the starting LOD bias, and the brick count then moves by more than the difference measured. Main is `origin/bench/load-near-main` (main with the measure). Medians, in seconds unless said.

| Coast | main | switch off | switch on |
| --- | --: | --: | --: |
| Runs | 5 | 3 | 6 |
| Ground to 25 m | 25.1 | 25.1 | 26.2 |
| Ground to 100 m | 129.8 | 133.3 | 119.9 |
| Scene thread packing | 54.7 | 57.5 | 45.3 |
| Loader workers, worker-s | 654 | 654 | 594 |
| Bricks arrived, thousands | 802 | 802 | 860 |

| Spawn | main | switch off | switch on |
| --- | --: | --: | --: |
| Runs | 2 | 2 | 3 |
| Ground to 25 m | 17.0 | 16.8 | 17.9 |
| Ground to 100 m | 66.8 | 66.1 | 66.8 |
| Scene thread packing | 20.9 | 20.4 | 13.7 |
| Loader workers, worker-s | 325 | 320 | 325 |
| Bricks arrived, thousands | 747 | 747 | 793 |

- **Switch off:** near main. At the coast the scene thread spends about 2 to 3 s more, which is the intake's `take` (3.7 s in the run looked at).
- **Switch on:** at the coast, 100 m comes about 10 s sooner and the scene thread does about 17% less. At Spawn, 100 m comes no sooner, though the scene thread does about a third less.
- **More bricks with the switch on** (6 to 7% more arrive, 6 to 9% more are generated). They are not thrown away: none arrived that was already held, and at most 5 were dropped. Our reading, not proven: a job asks for its whole region, so some ground is made earlier than it would be.
- **25 m comes about 1 s later with the switch on.** A region's job takes the queue place of its most urgent family, and one worker makes all of it (up to 64 families) before it looks at the queue again. So farther families of one region come before nearer families of the next. Two changes brought 25 m back to main's time at the coast, which shows the cause: one family a job (100 m then 131 s), and a check after each family that queues the rest again (100 m then 129 to 132 s). Both lose the gain at 100 m.
- **Follow-up, not in the code:** the same check only near the camera. It is about 60 lines in `bins/client/src/loader.rs`. Two coast runs kept both (25 m 24.0 and 24.4 s, 100 m 117.5 and 118.3 s); two others were slow throughout (25 m 28.3 and 28.7 s, 100 m 134.6 and 134.9 s), with more CPU time for the same work, and at Spawn it did not help (slow period too). It also released far more regions by the 50 ms hold (90,553 against 1,904). It needs a decision on that and timing on a quiet machine.
- **With the GPU on, a fast low flight had coarse ground under the camera (3 January 2027, 4090 PC):** in 16, 18 and 11 of about 153 frames, against 0, 1 and 2 with it off. Two changes, not yet flown again there. While the camera moves, ground near it is not handed to the GPU, and a worker takes it a family at a time. And a worker takes no more of a region than its share of the 512 jobs the workers may be ahead, which changes nothing up to eight workers. A region that is split now gives the worker its most urgent families, not the first of a list made for where the camera was.
