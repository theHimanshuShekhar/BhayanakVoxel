# How much sooner does ground arrive when the GPU makes plain ground? (#562)

**Update, 1 January 2027:** this work is now being merged into main, off by default, and the game window is connected: the player can choose GPU ground there. The text below is the trial as it was measured.

**Update, 3 January 2027:** GPU ground is now on by default, on every PC but a low-end one (`loader::gpu_maker::default_for`). Without `--gpu-regions`, the load measure and the real-time run follow the same default.

A trial for timing only. Do not merge it. Measured on 31 December 2026.

## Main result

On the RTX 4090 PC, with the switch on:

- **Ground to 100 m arrives 17% sooner at Spawn** (54.9 s to 45.5 s) **and 8% sooner at the coast**
  (116.7 s to 106.9 s).
- Ground to 25 m and 50 m arrives 5% to 9% sooner. Ground to 20 m does not change.
- **The frame thread has many more slow publishes** (62 to 100 a run, against 3 to 11 without).
  See "Slow publishes".
- **The coast gains less** because the maker refuses 46% of its regions: they may reach the sea.
- More regions in flight does not help.

On the dev box, with a small integrated AMD GPU, ground does not arrive sooner.

## What was built

- `--gpu-regions on|off` (off by default, needs `--region-jobs`). It works in the load measure
  (`client bench --load-near`) only, not in the game window.
- A maker behind `RegionMaker` for level 0 regions that `Planet::plain` accepts. The CPU makes all
  others. The code is in `bins/client/src/loader/gpu_maker.rs`.
- The plain check, trees and plants, and families run on worker threads.
- "Is it air", "is it solid" and the child and beside answers come from the filled bricks.
- The CPU adds trees, plants, ground cover and crystals to the filled bricks (`Planet::dress`).
- `--gpu-edges gpu|cpu` picks who answers for the bricks just outside a region.
- `--gpu-wanted N` caps the regions held at once (0: four for each thread).

## The 4090 run

Times are from the start of the load until ground is complete to that distance. Medians of 3 runs.
"Main" is `origin/bench/load-near-main`. "Off" and "on" are this branch with `--region-jobs`.

| Place, build | 25 m | 50 m | 100 m |
|---|---|---|---|
| Spawn, main | 11.7 s | 19.5 s | 53.2 s |
| Spawn, off | 12.2 s | 21.1 s | 54.9 s |
| Spawn, on | 11.5 s | 19.3 s | 45.5 s |
| Coast, main | 15.5 s | 29.8 s | 114.8 s |
| Coast, off | 16.1 s | 31.8 s | 116.7 s |
| Coast, on | 15.3 s | 29.1 s | 106.9 s |

Against main, ground to 100 m arrives 15% sooner at Spawn and 7% sooner at the coast.

More regions in flight, one run each (the usual cap on this PC is 64):

| Regions at once | Spawn, 100 m | Coast, 100 m |
|---|---|---|
| 64 | 45.5 s | 106.9 s |
| 128 | 48.0 s | 105.1 s |
| 512 | 45.3 s | 105.0 s |

With the switch on:

- At Spawn the GPU made 99% of the level 0 families. At the coast it made 53%.
- The loader's generating time fell from 612 to 491 worker-s at Spawn, and from 1,304 to 1,086 at
  the coast.
- The scene thread's time rose against "off": 18.8 s to 25.9 s at Spawn, 68.5 s to 78.2 s at the
  coast. It is still below main (30.0 s and 83.8 s).

### GPU regions by stage, on the 4090

Milliseconds for each region. Waits include time in queues.

| Stage | Spawn | Coast |
|---|---|---|
| Plain check | 0.33 | 0.03 |
| Waiting for the GPU | 9.8 | 8.8 |
| GPU time | 0.046 | 0.040 |
| Readback | 0.30 | 0.09 |
| Waiting for a thread | 1.6 | 1.7 |
| Edge answers | 0 | 0.06 |
| Trees and plants | 6.6 | 5.3 |
| Making families (includes the two above) | 6.7 | 5.4 |
| Asked to answered | 20.8 | 16.6 |

**Trees, plants and ground cover are now almost all of the CPU cost of a GPU region.** At Spawn,
level 0 took 343 worker-s of CPU with the switch off. With it on, the GPU regions took about 200
thread-seconds (28,400 regions of 7 ms) and the CPU's own level 0 took 5.

## Time to near ground on the dev box

One run each, `client bench --load-near <place> --region-jobs`, 12 threads, AMD integrated GPU.
The GPU also draws the frames. One region waits 0.4 to 0.7 s for it, and the maker holds at most
32 regions, about 46 a second. The loader asks for 400 to 700 a second.

| Place, setting | 25 m | 50 m | 100 m |
|---|---|---|---|
| Spawn, off | 17.6 s | 31.8 s | 80.8 s |
| Spawn, on | 18.3 s | 31.9 s | 80.6 s |
| Spawn, on, CPU edges | 18.4 s | 33.2 s | 85.7 s |
| Coast, off | 25.9 s | 51.6 s | 192.0 s |
| Coast, on | 26.4 s | 50.7 s | 185.3 s |
| Coast, on, CPU edges | 26.3 s | 50.6 s | 184.4 s |

## Regions refused

The maker refuses a region for one of seven reasons. Only "sea" occurred:

- Spawn: none refused.
- Coast: about 44,400 refused and 51,000 accepted (46% refused).

## Sea regions: what the fill needs

At the coast, level 0 on the CPU still costs about 575 of 1,070 worker-s (about 915 with the switch
off). Not all of that is in sea regions that the GPU could take.

The fill needs:

1. **Water and sea ice.** The CPU's rule: a Voxel above the ground and below sea level is water;
   it is ice in the top 0.6 m where the Biome has sea ice. The fill gives air there now. It
   already knows each Voxel's height over the sea, so this is a few lines in `fill.rs` and
   `fill.wgsl`, and one flag for each Biome row. The "all air" shortcut must not apply under the
   sea.
2. **Reefs.** The CPU grows reef in patches on shallow sea floors (`planet/surface.rs`). The fill
   has no reef. It needs the patch noise in whole numbers. **This is the largest unknown.**
3. **The plain check** must stop refusing for sea. The sea check comes before the Formation, cave
   and vines checks, so some of the 44,400 may then be refused for one of those. Count that first:
   it is cheap.
4. **Answers.** Today the maker says a region has no water inside it. With water, the burial rule
   needs "water in reach" for bricks inside too, and "clear water" and "see-through" from the
   brick's contents. No water entries are needed: only rivers and lakes have them, and those
   regions stay refused.
5. **Sea plants.** `dress` already runs the seagrass, kelp and mangrove passes. They should work on
   filled water. This needs a test.

**Size:** moderate, about one ticket. Items 1, 4 and 5 are small. Item 2 is real work. Item 3 is
small, but its count could show that further kinds of region are needed. The shore will move by up
to 4 Voxels (20 cm) against the CPU's, because the fill's heights are whole numbers. That is why
the plain check keeps a margin over the sea today.

## Slow publishes

A "publish" time is what the frame thread spends to take in one publish of the scene thread and
write it to the GPU. The load measure counts those over 4 ms.

| Runs | Spawn | Coast | Longest |
|---|---|---|---|
| Main | 7 to 11 | 6 to 7 | 18 ms |
| Off | 3 to 6 | 4 to 7 | 15 ms |
| On | 62 to 94 | 79 to 100 | 33 ms |
| On, 128 regions | 92 | 97 | 75 ms |

**Most likely cause (read from the code, not measured):** the fill shares the renderer's `wgpu`
device and queue.

- `wgpu` 30 guards writes and submits with device-wide locks (the pending writes, the command
  index and the resource "snatch" lock). A submit also runs the device's clean-up, as a poll does.
- While a batch is in flight, the fill thread polls the device every 100 µs (`NAP` in
  `crates/render/src/fill.rs`). It also writes and submits about 6,600 batches in a Spawn load.
- The frame thread's writes and submit can wait behind these.

The size of publishes is a weaker explanation. Bricks in each publish rise from 36 to 65 at Spawn,
but hardly change at the coast (22 to 24). Yet the coast goes from about 6 slow publishes to about
90. Region jobs alone ("off") add none.

**Smallest fix (not tried):** give `FillService` its own `wgpu` device and queue. Nothing is shared
with the renderer, because the results come back through the CPU. `FillService::new` already takes
them, so only the place that starts it changes (`bins/client/src/bench/realtime.rs`). If the slow
publishes remain, print the parts of each slow one (recentre, write, flush, hardware; the run
already times them). If "recentre" is the long part, the cause is the size of publishes, and the
fix is a cap on the bricks in one publish.

## The edge layer, both ways

A region of 8 bricks a side has 384 bricks that touch its six faces from outside. Measured on the
dev box.

| | GPU classes them | CPU is asked |
|---|---|---|
| Extra GPU time for each region | about 0.2 to 0.3 ms | none |
| CPU time for each region, Spawn | none | 1.7 ms (226 asks of 7.5 µs) |
| CPU time for each region, coast | under 0.1 ms | 0.75 ms (313 asks of 2.4 µs) |

**Use the GPU for the edges.** It costs less. On the 4090 at the coast, 5,032 of 51,233 regions
still asked the CPU, because the wider box was not plain. That cost 0.06 ms a region on average.

## Where the CPU time goes

One thread on the dev box, the same 80 plain regions of 64 families near the ground point, with the
CPU's usual source and with filled ground. The fill itself is not counted: the GPU does it.

| ms for each region | Spawn | Coast |
|---|---|---|
| CPU's usual source | 42.98 | 45.81 |
| Filled ground, no edge layer | 10.32 | 9.58 |
| Filled ground, with the edge layer | 4.27 | 3.72 |

The usual source's figure is near the 52 to 74 ms measured on the 4090 PC for today's CPU path.

| Question to the source, ms for each region | Usual, Spawn | Usual, coast | No edges, Spawn | No edges, coast | Edges, Spawn | Edges, coast |
|---|---|---|---|---|---|---|
| Bricks | 10.53 | 13.42 | 3.90 | 3.34 | 3.87 | 3.31 |
| Is it solid below | 31.25 | 28.96 | 6.06 | 5.61 | 0.17 | 0.18 |
| Water in reach | 0.97 | 0.80 | 0.16 | 0.14 | 0.04 | 0.04 |
| See-through | 0 | 2.37 | 0 | 0.29 | 0 | 0 |

So the air and solid checks are the CPU's main cost today, not the ground itself.

### What "is it solid below" asks on filled ground

About 3,400 calls a region. Each family asks:

- for the burial rule: its eight bricks and the bricks that touch them,
- for the child answers: its eight bricks again, and
- for the beside answers: the 24 bricks round the family.

For a brick inside the region, the answer already comes from the filled brick. The 5.6 to 6.1 ms
was for the bricks **outside** the region, on a fill with no edge layer. Each went to
`Planet::solid_below` (about 9 µs), with no memory of earlier asks.

With the edge layer, the GPU's classes answer them. That cuts 6.06 to 0.17 ms (Spawn) and 5.61 to
0.18 ms (coast): **a saving of about 5.5 to 5.9 ms a region.** The load measure's default already
has it, so the 4090 times include the saving.

What is left is about 50 ns a call. A mixed brick's Voxels are read again at each ask. One flag
for each brick, made once, would save at most about 0.1 ms a region. It is not worth it.

### Trees, plants and cover

In filled ground, the "bricks" time is these:

| ms for each region | Spawn | Coast |
|---|---|---|
| Ground cover (blades) | 2.46 | 1.74 |
| Trees | 0.71 | 1.09 |
| Undergrowth | 0.37 | 0.15 |
| All other passes | 0.2 | 0.2 |

Do they ask the ground again on the old path? **No heights and no `terrain`** (0 calls). One thing
repeats: the blades ask the ground bounds once for each brick (0.6 to 0.8 ms a region). `dress`
gives them nothing to reuse.

Work that could be done once a region, not once a brick (about 1.5 to 1.8 ms of the 4):

- Finding the plants near a brick: 0.5 to 0.6 ms.
- The country over a brick: 0.3 to 0.5 ms.
- The blades' ground bounds: 0.6 to 0.8 ms.

## Joins and holes

- Filled ground uses whole-number heights. The CPU asks for heights in `f64`. A test in
  `planet-gen` holds them to under 0.25 Voxel apart on average and under 4 Voxels (20 cm) at worst.
  So expect small steps where filled ground meets today's ground. They are not fixed here.
- Plants stand on the generator's heights, not the fill's. A plant may float or sink by the same
  amount.
- Holes: a unit test checks that no brick with contents is left out, and that no answer claims air
  or solid for a brick whose filled contents are not. Nothing checks the joins on screen.

## With the switch off

The loading path is the same as on `feat/region-jobs-768`, apart from two timing counters. The
generator changed in one way: `generate` is split in two so that `dress` can run the plant passes
alone. The `planet-gen` hash and golden tests check that the world is the same.

## Run it again

On a machine that does nothing else, from the repository folder, on this branch:

```
powershell -ExecutionPolicy Bypass -File scripts\gpu-regions-4090.ps1 -Runs 3
```

It builds `origin/bench/load-near-main` as the base. It runs main, switch off and switch on in
turn, at Spawn and the coast. It prints medians of the time to 25, 50 and 100 m and the time by
stage. `-Wanted <n>` sets the cap on regions at once.

## Open issues

- The game window is not wired up, only the load measure.
- The fill service is not told about frames. It uses the loading share of the GPU.
- A region the maker passes over is offered to the CPU after at most 256 others.
- The fill knows exactly what is solid. Today's CPU check is cautious. So the counts of
  "generated" bricks differ (6.5 million off, 1.0 million on, at Spawn on the 4090).
- "Scene thread" time is for the whole run, not split by maker.
- The runs on the dev box and with 128 and 512 regions ran once each.

## Repeat the split

The split used temporary timers. They are in the branch's history. Commit `31f1d9ee` holds the
version with the edge layer, and `a442b655` the version without. Apply one with
`git cherry-pick -n <commit>`, then run the ignored test
`how_much_cpu_time_a_filled_region_saves` in the client.

## Second round on the dev box (2027-01-01)

AMD Radeon (RADV RENOIR), integrated. Branch `feat/gpu-fill-igpu-562`. Spawn only, one run
each. The load governor gave each run 5 or 8 threads, and other workers used the machine, so
treat single times as rough.

### The cause of the slow ground

- **The fill alone is fast:** 600 edged regions in 0.60 s, about 1,000 regions a second,
  0.94 ms of GPU each.
- **The frames take the GPU.** In the load measure (1280×720 traced, 2560×1440 shown) one
  frame takes about 360 ms of GPU. Frames run back to back.
- The fill's work waits behind a frame. It needed two submissions a batch, so two frames.
- The default memory (96 MiB on an integrated GPU) holds about 4.5 regions a batch, four
  batches at a time. The maker also holds at most 4 × threads regions.
- The loading screen ends before this phase. So the game counts it as play.

### Changes

- **One submission a batch.** The mixed bricks come back with the classes. The fill tests pass
  (the GPU gives the CPU's bytes).
- **The fill has its own device and queue** on the same adapter. wgpu allows this on Vulkan
  and DX12. Both devices still share the GPU's one hardware queue. Its memory cost is not
  measured yet.
- **The GPU default is in one place**, `gpu_maker::default_for(profile)`. `--gpu-regions
  on|off` overrides it. A normal PC uses the GPU where the loader works by region
  (`--region-jobs`). Low-end stays on the CPU until you choose. The game window still does not
  start the fill service.
- The load measure prints each publish over 4 ms in its parts, and the frames' GPU time.

### Measurements (Spawn)

| Run | Threads | 25 m | 100 m | GPU regions | Publishes over 4 ms (longest) |
|---|---|---|---|---|---|
| Off | 8 | 18.5 s | 84.8 s | 0 | 0 (3.2 ms) |
| On, default limits | 8 | 23.7 s | 105.7 s | 4,197 | 0 (3.1 ms) |
| On, 256 MiB, 96 regions held | 5 | 27.0 s | 114.9 s | 10,699 | 0 (1.8 ms) |
| On, 256 MiB, 192 held, 48 ms a batch | 8 | 18.9 s | 77.1 s | 7,636 | 0 (3.2 ms) |
| On, shared device (old way), default limits | 8 | 19.4 s | 224.7 s | 12,141 | 26 (16.0 ms) |

The memory, held-regions and share settings were temporary switches. They are not in the code.

- **Slow publishes:** with its own device there were none in three runs. With the shared
  device there were 26, and 18 in an earlier run. In all 26 the frame thread also waited more
  than 2 ms for a CPU, so lock waits and CPU load act together.
- **Speed:** the goal is not shown. One run with large limits was 9% sooner to 100 m than
  "off" and no sooner to 25 m. Repeat runs are needed: the same setting has varied by more
  than that. The shared-device run at 225 s is not explained.
- **The 4 ms rule:** 4 ms a frame at about 2.7 frames a second is about 10 regions a second.
  Under that rule the GPU cannot help here. The measure never tells the fill about frames, so
  it uses the loading share. Any gain takes GPU time from the frames.
- **A basis for the low-end choice:** the GPU alone here makes about 1,000 regions a second
  (ground only). Under play it makes what its share allows: about 1 region per ms of GPU.

### Open work

1. Final table: 3 runs each of off and on, at Spawn and the coast, on a quiet machine.
2. Size the limits from the machine, with a floor and a ceiling: memory for an integrated GPU
   (from system memory), regions held (from the fill's limits, not 4 × threads), and the share.
3. Choose the share while playing. This needs your decision, because of the 4 ms rule.
4. Make "on" never slower than "off": give the maker only what the GPU can do soon, from its
   measured rate. "On, default limits" was slower than "off" in this round.
5. Four points from an early review (line numbers: heights at `af72ceb3`, fill at
   `a90819c6`). **All must be done before the GPU can be the default.** None is started.
   1. `heights.rs:721` `feed_gpu`, `heights/pass.rs:20,102,389,471`: before any measurement
      the height service sends 4-tile batches up to its tile limit. Each batch has a readback
      buffer of at least 1 MiB that is never freed (about 48 to 256 MiB). The 5 s limit starts
      at submit, so a slow, healthy GPU can be given up. Limit unmeasured and in-flight
      batches, use smaller buffers, and start the 5 s when the batch before is done.
   2. `heights/pass.rs:423`, `fill/pass.rs` (`poll`): after sleep or a long stall a batch may
      look lost, and the GPU is given up for the session. Check several times over running
      time, or try again later. Not tested by the reviewer.
   3. `heights.rs:661`, `fill.rs:1018,1170`: going over a frame's share is never paid back,
      the fill always sends at least one whole region, and the two services have separate
      shares (3.0 and 3.5 ms). Carry the debt, split large regions if needed, share one
      budget. Measure on the AMD GPU first.
   4. `fill.rs:104` `Limits::within`: heights (up to 16 MiB), ridge corners (up to 32 MiB) and
      ice are not counted, so the 96 MiB floor can be passed by about 50 MiB. Count them and
      test the real buffer sizes.
   - Add tests of the frame share really used, and of a device lost with a batch in flight.
6. Measure the second device's memory cost.
7. `heights::tests::a_buffer_that_cannot_grow_leaves_no_tile_unmade` failed once in a group
   run and passed alone. The height code is unchanged here.

### Handoff: the third round (2027-01-01)

#### Done

- `feat/gpu-ground-parts-562` (`c1e7fca9`) is merged in. The GPU default is **off on every PC**
  until the third merge. The one place is `gpu_maker::default_for`, with a test.
- Open work 4 (`de4fdab0`): the loader gives the GPU only what it finishes soon.
  - The maker holds what the measured rate makes in 200 ms: 8 before the first measurement,
    then between 1 and a limit from the machine (16 to 384).
  - The loader keeps one job a worker back for the processor.
  - An idle worker takes a region back from the GPU (`outside::Lent`), so none waits for it.

#### Spawn after that change (one run each, 5 threads, busy machine)

| Run | 25 m | 100 m | GPU regions | Publishes over 4 ms | Frames waited for the GPU |
|---|---|---|---|---|---|
| Off | 27.6 s | 111.3 s | 0 | 1 (4.2 ms) | 348 ms |
| On, default limits | 27.9 s | 105.3 s | 3,423 of 20,086 | 0 (2.0 ms at most) | 359 ms |

- The load average was 4 to 11, and other workers ran at the same time. One run each does not
  show a difference smaller than about 10%.
- "On" was not slower here: 1% later to 25 m and 5% sooner to 100 m. Before the change it was
  28% later to 25 m and 25% later to 100 m.
- A region given to the GPU still took 0.63 s on average to come back. The aim was 200 ms. The
  work waits behind frames of about 350 ms. Look at this with the shared budget.
- No region was taken back: the workers were never idle in this run. The test
  `idle_workers_take_back_what_the_maker_holds_...` covers that path.

#### Decision on GPU time (settled)

- Behind the loading screen the fill may use all the GPU time it can.
- In play its share a frame is the larger of 4 ms and 10% of the recent GPU time of a frame,
  and frames get at most 10% longer.
- The fill and the height service have **one** budget.
- One submission stays inside that share, so work must be split.

#### Left to do, with a design (none is started)

- **Shared budget** (open work 5.3), for example `heights/share.rs`:
  - `Share(Arc<Mutex<Budget>>)`. A new frame sets `credit = share + min(credit, 0)`: debt is
    carried (bounded), unused time is not saved, and loading clears the debt.
  - Charge the estimate at submit and the difference at completion. Each service has its own
    `Share` unless it joins one.
  - Keep `frame(frame_ms, loading)`. Add `frame_with_gpu(frame_ms, gpu_ms, loading)` for the
    game window to call.
  - Play share: `without = frame_ms - ours`, `idle = max(0, without - gpu)`,
    `share = max(4, 0.10 * gpu).min(idle + 0.10 * without)`. Without `gpu_ms`: 4 ms, or 1 ms
    when frames are over 20 ms.
  - Loading: no credit limit, and a larger time a batch (32 to 48 ms).
- **Splitting in play:** send a part of the front region when it is larger than what is left.
  One part of a region in flight at a time, only the tiles that part needs, and the whole
  region goes to the processor if any tile is not made. Never split while loading.
- **Open work 5.1:** at most 1 or 2 batches before the first measurement, a limit on batches in
  flight (about 4), buffers rounded to 64 KiB, and a bounded spare list.
- **Open work 5.2:** count running time at each check (at most 100 ms a check), only for the
  oldest batch in flight, instead of `elapsed() > give_up`.
- **Open work 5.4:** in `fill::Limits::within`, take the height buffers out of the budget first.
  `heights::Limits::within` shows how to count them. Also limit ridge corners in `Build::add`.
- **Open work 2:** an integrated GPU gets `(memory / 64)` between 96 and 512 MiB (16 GB gives
  256 MiB, which measured better). A GPU with its own memory stays at `video / 32`.
- **Tests:** the share really used, and a device lost with a batch in flight.
- **Open work 6:** not looked at.
- **Open work 1:** the final table (off and on, Spawn and coast, 3 runs each).

#### The flaky test (open work 7, fixed)

`a_buffer_that_cannot_grow_leaves_no_tile_unmade` needs a full batch of 32 tiles, so that a
buffer passes the device's 1 MiB limit. The service sizes batches by how fast the GPU is at the
time, and on a slow or shared GPU each batch stays small and fits. `5e16db58` on
`feat/gpu-ground-parts-562` fixes it (`full_batches`, only in tests), and it is merged here.

#### Gotchas

- The load measure never calls `service.frame()`, so the fill uses the loading share there.
- `heights.rs` `feed_gpu` has no limit on batches, only on tiles.
- The coast worker changes `air_below`. The game window, settings, `plain.rs` and the region
  border tests belong to the `feat/gpu-ground-562` worker.
- Merge `origin/main` when the parts have landed there.

### Handoff: the fourth round (2027-01-01)

#### Done

- Open work 2 and 5.1 to 5.4 of the third round, and the two tests. The GPU default stays off.
- One budget for both services: `render::share::Share`. The game window calls
  `FillService::frame_with_gpu(frame_ms, gpu_ms, loading)`. `HeightService::join` shares it.
- While loading there is no limit. In play the fill may take the larger of 4 ms and 10% of the
  frame's GPU time, but no more than the time the GPU stands idle plus 10% of the frame
  without the fill. Over-use is paid back. This replaces "4 ms, or 1 ms on long frames", which
  could make short frames more than 10% longer.

#### Spawn and coast, dev box, 3 runs each (medians)

AMD built-in GPU, compute backend, 8 threads allowed, load average 6 to 15. All 12 runs under
one exclusive lock, mixed order, but for coast on run 3, which ran again alone after a server
restart. Command: `bench --load-near <place> --region-jobs --gpu-regions off|on`.

| Run | 25 m | 100 m | Publishes over 4 ms | Mean frame |
|---|---|---|---|---|
| Spawn off | 19.0 s | 89.8 s | 2 (4.4 ms at most) | 360 ms |
| Spawn on | 18.1 s | 84.5 s | 1 (4.1 ms) | 369 ms |
| Coast off | 26.1 s | 173.4 s | 0 (4.0 ms) | 273 ms |
| Coast on | 25.6 s | 169.2 s | 0 (2.9 ms) | 288 ms |

- With the GPU on, the ground is not later: 2% to 6% sooner. The coast ranges overlap.
- Frames are 2.5% (Spawn) and 5.5% (coast) longer. The frame's own passes change by 2% at most.
- This measures loading only. The load measure never calls `frame()`, so the share in play is
  covered by tests, not by these runs.

#### A region still takes 0.5 to 0.66 s to come back

- A batch takes 272 to 363 ms from submit to back. That is one frame: the batch waits behind
  the frame's long submission on the one hardware queue. The GPU work is about 1 ms a region
  and 5.4 ms a batch at most.
- A region first waits for one of the 4 batches in flight, then for its own batch.
- The budget does not change this. While frames take over 200 ms, 0.2 s is out of reach with 4
  batches in flight. With short frames the wait should be much shorter. Not measured.
- Idea, not tried: while loading, allow more small batches in flight, so a region is sent in
  the middle of a frame.

#### Memory of the second device (one run, AMD built-in GPU)

Read from `/proc/self/fdinfo` and `VmRSS` with a temporary test.

| Step | GPU memory added | PC memory added |
|---|---|---|
| The second device alone | 14 MiB | 1 MiB |
| The fill service on it | 34 MiB | 4 MiB |
| After 284 regions | 35 MiB | 46 MiB |

The fill's buffers were 39 MiB of this. The PC memory in the last row includes work on the
processor.

#### Open

- The share in play needs a run in the game window.
- The 4090 run.
- The report line `most at once` prints the last value, not the most.

### The run for the 4090

```
git fetch origin && git checkout origin/feat/gpu-fill-igpu-562
powershell -ExecutionPolicy Bypass -File scripts\gpu-regions-4090.ps1 -Runs 3
```
