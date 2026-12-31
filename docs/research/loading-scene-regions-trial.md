# Trial: packing off the scene thread (#577, second attempt)

Status on 2026-12-31: **trial branch, not merged.** Branch `proto/scene-regions-577-2`.
Everything in this note was measured on the shared 12-thread Linux dev box unless marked
estimated. Absolute times on that box move a lot when other workers run; shares, counts and
per-arrival costs are the useful part.

## Short answer

The lead in the brief was not the main cost. A region is indeed written many times (mean 39–42
writes per region, about 15–17 times the final words copied and about 19 times the final bytes
uploaded), but that write work was only **6.5%** of the old scene thread's packing time on the
dev box. The dominant cost was the header update: `sync_header` calls `Selection::nearest_stuck`,
and on the old path that walks every stuck brick on every batch. In the 100 m Spawn run it was
**60.1 s of 95.7 s** of packing (62.8%).

I built three cheap changes, each selectable from one build with `BVX_SCENE_OLD`:

1. **Distance heaps for stuck bricks** (`BVX_SCENE_OLD=stuck` turns it off). While the camera and
   bands stand, each level keeps a heap of stuck bricks by distance. The header then reads the
   nearest from the heap instead of walking all stuck bricks. The heap is exact. In the 100 m
   Spawn run the header fell from **60.14 s to 0.16 s**, and packing per arrival fell about
   **3–4 times** (range across noisy runs; stage shares are stable).
2. **Filter beside keys before sorting** (`BVX_SCENE_OLD=beside` turns it off). The old path
   collects faces of every child, sorts and dedups them, then checks which are in the selection.
   The new path drops keys that are not in the selection before sorting. The result is the same.
   Beside time fell from 5.41 s to 1.28 s in the two 100 m profiles (different work counts; per
   arrival 38 µs to 23 µs), and 0.05 s to 0.03 s in the fixed-arrival test.
3. **Reuse resident child answers in the probe** (`BVX_SCENE_OLD=answers` turns it off). The loader
   already sends what the source says of each parent's eight children, and the store keeps it
   beside the parent's resident mark. The new probe reads that once for the parent, reads unheld
   children from it, and asks a face neighbour's parent answers only when the face is reached.
   `probe.read` fell about 39% per probe across four old/new pairs, and `select.probe` fell 4–7%
   per probe in the two lighter pairs. Wall time did not move beyond noise: the gain is about
   0.1–0.2 s of a 20–26 s load, under 1%. `probe.faces` and `select.beside` still dominate
   selection.

`BVX_SCENE_OLD=all` runs the old path. The new path is the default. `BVX_SCENE_OLD=answers`
turns off only the third change; `stuck` and `beside` turn off the first two.

I did **not** build worker-side region packing. After the header fix, selection is the largest
remaining cost (47.8% of packing; `select.probe` alone 27.1%), and region writes are 14.3%. The
answers reuse is a small step inside `select.probe`; `probe.faces` is now the largest part of it.
Moving the write to loader workers could at best remove a few seconds of a 13 s dev-box pack, not
make packing several times faster. The region-block design is still the right next step for
GPU-made or disk-read regions; what it must hand over is below.

On the dev box in **today** mode, wall time is now mostly loader ground generation. The faster
scene thread stops holding the loader back, so 100 m wall times barely move and are noisy. The
scene-thread gain should show on the 4090 in **floor** mode, where generation is replayed for free.
The 4090 timings were not run here.

## Profile: old path, 100 m at Spawn, today mode

Run: `NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base TRIAL_PROF=1`, one process, 5 threads and
7.8 GiB held. This run arrived 226,676 times (803,324 parents, 1,082,779 bricks arrived) and
packed 95.73 s on the scene thread (`pack_ms`). Timers nest, so they do not add up. Shares are of
`pack_ms` unless noted. All numbers are measured.

| Timer | Seconds | Share of 95.73 s pack | Calls |
|---|---:|---:|---:|
| `pack_arrive` (whole arrive path) | 88.77 | 92.7% | 226,676 |
| `select` (all of `arrived`) | 17.88 | 18.7% | 226,676 |
| `select.probe` | 8.08 | 8.4% | 750,431 |
| `select.beside` | 5.41 | 5.7% | 226,676 |
| `select.queue` | 0.34 | 0.4% | 1,864,629 |
| `group` | 0.14 | 0.1% | 226,739 |
| `read` | 0.22 | 0.2% | 1,180,503 |
| `encode` | 0.29 | 0.3% | 917,148 |
| `compare` | 0.03 | 0.0% | 400,241 |
| `write` | 6.18 | 6.5% | 400,241 |
| `write.run` | 4.76 | 5.0% | 180,981 |
| `patch` (header + boxes + groups) | 61.89 | 64.6% | 226,740 |
| `patch.header` (`sync_header` → `nearest_stuck`) | 60.14 | 62.8% | 226,740 |
| `patch.occupy` | 0.07 | 0.1% | 226,740 |
| `patch.groups` | 1.61 | 1.7% | 226,740 |
| `hold` (store hold, in `pack_hold`) | 2.51 | 2.6% | 226,700 |
| `pack_request` | 2.30 | 2.4% | — |
| `pack_receive` | 1.82 | 1.9% | — |
| `upload_ms` (separate from `pack_ms`) | 23.23 | — | — |

Region counts and bytes (measured, same run):

| Measure | Old path | New path (12 threads, 100 m Spawn) |
|---|---:|---:|
| Arrive calls | 226,676 | 56,281 |
| Parents | 803,324 | 230,006 |
| Regions written | 9,547 | 3,415 |
| Writes per region (mean / median / p90 / max) | 41.9 / 24 / 117 / 421 | 39.2 / 22 / 104 / 330 |
| Region writes | 400,238 | 134,022 |
| Runs moved | 180,981 | 60,014 |
| Words copied, old bricks | 305,697,704 | 97,381,906 |
| Words written, new bricks | 25,641,801 | 8,911,021 |
| Words written in place | 0 | 0 |
| Patch bytes handed out (uploaded) | 1,567,688,412 | 552,197,908 |
| Patch copies | 890,452 | 265,451 |
| Kept brick words at end | 19,683,693 | 6,990,450 |
| Kept refs words at end | 668,126 | 227,795 |
| Stuck bricks peak | not recorded in that run | 3,839 |

Derived from those counts (calculated):

- Old path copied `305,697,704 + 25,641,801 = 331,339,505` words = **1.325 GB** against
  **78.7 MB** of kept brick words: **16.8×** copy amplification.
- Old path uploaded **1.568 GB** against **81.4 MB** kept (bricks + refs): **19.3×** upload
  amplification.
- New path copied 106,292,927 words = **425 MB** against **28.0 MB** kept: **15.2×**. Uploaded
  **552 MB** against **28.9 MB** kept: **19.1×**.
- Every write moved the run; no words were written in place. The repeated rewrite cost is real,
  but its share of the scene thread was only 6.5% old (14.3% after the other fixes).

Why the header was so slow: in the new 100 m run the stuck set peaked at **3,839**, just under
`MANY_STUCK = 4,096`. Below that threshold the old `nearest_stuck` did a full walk of all stuck
bricks on every batch. At 43,502 calls it spent 24.35 s = **560 µs per call**; at 3,839 bricks
that is about 146 ns per brick (estimated from the two measured numbers). The heap answers in
**2.8 µs per call** (0.16 s / 56,349 calls). When the stuck set is larger than 4,096 the old path
switches to a bound and a 16,384-brick scan step, which is cheaper per call. That is why the
fixed-arrival test below shows a smaller header gain (8×) than the real runs (about 200×).

## Profile after the changes

Same command, new path, 12 threads and 4.4 GiB held, 100 m Spawn today. This run arrived 56,281
times (230,006 parents, 387,112 bricks arrived). `pack_ms` was 12.97 s; `upload_ms` 3.84 s. This
profile is after the header and beside changes, before the answers reuse; the next selection
section measures that change.

| Timer | Seconds | Share of 12.97 s pack | Calls |
|---|---:|---:|---:|
| `pack_arrive` | 10.29 | 79.3% | 56,281 |
| `select` | 6.20 | 47.8% | 56,281 |
| `select.probe` | 3.51 | 27.1% | 208,537 |
| `select.beside` | 1.28 | 9.9% | 56,281 |
| `select.queue` | 0.18 | 1.4% | 902,052 |
| `group` | 0.05 | 0.4% | 56,347 |
| `read` | 0.08 | 0.6% | 408,914 |
| `encode` | 0.11 | 0.8% | 314,900 |
| `write` | 1.86 | 14.3% | 134,033 |
| `write.run` | 1.40 | 10.8% | 60,014 |
| `patch` | 0.63 | 4.9% | 56,349 |
| `patch.header` | 0.16 | 1.2% | 56,349 |
| `patch.groups` | 0.42 | 3.2% | 56,349 |
| `hold` | 1.10 | 8.5% | 56,289 |
| `pack_request` | 0.70 | 5.4% | — |
| `pack_receive` | 0.78 | 6.0% | — |

Stuck counters in this run: `stuck heap 56,349`, `stuck old 0`, peak 3,839. (The heap was built
during setup before the timer reset, so `stuck builds` reads 0.)

Per-arrival comparison (calculated from measured seconds and call counts):

| Metric | Old path | New path | Gain |
|---|---:|---:|---:|
| `pack_arrive` per arrive call | 392 µs (88.77 / 226,676) | 183 µs (10.29 / 56,281) | 2.1× |
| `pack_arrive` per parent | 111 µs (88.77 / 803,324) | 44.7 µs (10.29 / 230,006) | 2.5× |
| `patch.header` per call | 265 µs | 2.8 µs | 94× |
| `select.beside` per call | 23.9 µs | 22.7 µs | 1.05× (beside-only gain is clearer below) |

A same-profile old-path run (`BVX_SCENE_OLD=all`, 12 threads, 4.1 GiB) had 43,437 arrive calls and
154,959 parents: `pack_arrive` 33.13 s = 763 µs per call, `patch.header` 24.35 s = 560 µs per
call, `select` 5.47 s = 126 µs per call, `select.beside` 1.67 s = 38.4 µs per call, `write`
1.49 s = 34.3 µs per call. The new run's `select.beside` is 22.7 µs per call, about **1.7×**
faster; `write` is 33.0 µs per call, unchanged.

Unprofiled wall runs on the shared box (measured, one each, same command without `TRIAL_PROF`):

| Run | Near 25 / 50 / 100 m | `pack_ms` | `upload_ms` | Bricks arrived |
|---|---|---:|---:|---:|
| Old (`BVX_SCENE_OLD=all`) | 15.4 / 27.6 / 48.0 s | 27.06 s | 3.27 s | 522,212 |
| New | 27.0 / 44.4 / 69.0 s | 17.58 s | 4.74 s | 494,323 |

These wall numbers are **not** a reliable gain measure: the shared box was busy and the two runs
saw different load. In today mode the loader's generation work limits the wall time (about 350–490
worker-seconds of generation), so the scene thread's speedup is hidden. The old path's packing was
27.06 s against 17.58 s here (1.5×), while the profiled pair above was 36.7 s against 13.0 s with
different arrival counts. Use the 4090 floor-mode commands below for the real comparison.

## Selection probe after answers reuse

The loader sends `ChildAnswers` for each parent, and the store keeps them beside the resident mark
(`BrickStore::set_children_answers`). Before this change, every probe asked the store again for
each child and for each face of a full child. The new path:

- reads the parent's answers once and uses them to read the eight children: a held brick is read
  as it is; an unheld child is a full stand-in if the source proves it solid, air otherwise;
- uses the parent's air answer for the air-ground check instead of looking it up again;
- for a full child, asks the answers of the parent beside a face only when that face is actually
  checked, and keeps the answer for all eight children of the parent. Held neighbours are read
  from the store and do not ask for answers.

The old path stays behind `BVX_SCENE_OLD=answers` (and `all`).

Profile pair, 50 m at Spawn, today mode, `NEAR_ONLY=1 TRIAL_NEARS=2 NO_GPU=1 ORACLE_PASSES=base
TRIAL_PROF=1`, one old run (`BVX_SCENE_OLD=answers`) then one new run with the same command. This
pair ran while the shared box was lightly loaded (near 50 m took 26.2 s old, 25.8 s new). The two
runs did slightly different work (frames 904 old, 879 new; arrive calls 38,206 old, 37,137 new),
so per-call times are the useful measure:

| Timer | Old µs/call | New µs/call | Change |
|---|---:|---:|---:|
| `probe.read` (per probe) | 2.52 | 1.43 | −43% |
| `probe.air` (per air child) | 0.60 | 0.56 | −7% |
| `probe.faces` (per non-air child) | 3.44 | 3.57 | +4% (noise) |
| `probe.water` (per full all-round child) | 0.90 | 0.81 | −10% |
| `probe.sealed` (per buried child) | 0.68 | 0.64 | −6% |
| `select.probe` (per probe) | 14.34 | 13.37 | −6.8% |
| `select` (per arrive call) | 129.8 | 122.3 | −5.8% |

Four old/new pairs in all (two under heavy shared-box load, two lighter): `probe.read` fell from
2.65 to 1.62 µs per probe (−39%), `probe.air` from 0.81 to 0.71 µs per child (−12%), `probe.faces`
from 3.89 to 4.09 µs per non-air child (+5%, probably noise or cache cost), `select.probe` from
16.15 to 15.48 µs per probe (−4.1%) and `select` from 116.3 to 114.5 µs per arrive call (−1.5%).
In the two lighter pairs `select.probe` fell 4.8% and 6.8% per probe. Wall time did not move beyond
noise: near 50 m was 26.2 s old vs 25.8 s new in the final pair, and 28.6 vs 27.1 s in the pair
before. The gain is real but small: about 0.1–0.2 s of a 20–26 s load, under 1%. In the final pair
`probe.read` fell from 0.47 s to 0.27 s, while `probe.faces` was still 1.93–2.02 s. Selection still
takes about 45–50% of pack time; the next selection work is faces and beside, not writes.

The probe sub-timers (`probe.read`, `probe.air`, `probe.faces`, `probe.water`, `probe.sealed`) are
trial-only and count single-brick `probe()` calls as well as `probe_children`; they are on only
with `TRIAL_PROF=1`. They nest inside `select.probe`, so their times do not add up to it.

## Fixed-arrival CPU-only test (same arrivals, no generation in timed part)

`scene::rings::tests::trial_scene_arrivals_without_generation` in
`crates/render/src/scene/rings.rs` (ignored by default). It builds one generated ground store,
sets a deterministic source (`TrialSource`: rock below the generated region, air above it, unknown
between), streams it from level 4, and feeds the scene 5,694 arrive calls (22,774 parents, 690
regions, 10,741 region writes, 4,789 runs, stuck peak 16,524). The source makes the test cover the
answers path too: `store.set_children_answers` is called on every arrival. Old
(`BVX_SCENE_OLD=all` or `answers`) and new counts are identical. On the shared box the loop took
0.30–0.34 s old and 0.30–0.34 s new (`select` 0.20–0.23 s, `select.probe` 0.09–0.11 s,
`select.beside` 0.03–0.05 s, `patch.header` 0.00–0.01 s, `write` 0.04 s); the 0.01 s timer step is
too coarse to show the answers gain. Before the source was added, the same test measured 0.34 s old
vs 0.25 s new for the header and beside changes. It is now mainly an equality check for selection;
its stuck set is larger than `MANY_STUCK`, so the old header uses the bound/scan path and the heap
gain is smaller than in the real runs where the stuck set stayed under 4,096.

## Design built

- `crates/render/src/scene/select.rs`: `Selection::by_distance` holds one `BinaryHeap` per level
  of `Reverse<(distance bits, coord)>` for the camera and bands of the last call. While they stand,
  `nearest_stuck` pops stale entries from the top and returns the exact nearest from each heap.
  `add_stuck` pushes into the heap. The first call after the camera or bands change takes the old
  path; the next call with the same camera and bands builds the heap. A moving camera therefore
  pays one old walk and one heap build per camera/bands change, then heap lookups for the rest of
  the batches in that frame.
- `crates/render/src/scene/select.rs`: `arrived` keeps only keys present in `self.nodes` before
  sorting and deduping `beside`. This is the same set of keys the old loop would have checked.
- `crates/render/src/scene/select.rs`: `ProbeContext`, `FaceAnswers` and `read_child` reuse the
  parent's resident answers for child reads, air-ground checks and face checks. `FaceAnswers`
  looks up a neighbouring parent's answers only when an unheld face is reached and keeps them for
  the parent's other children. `BVX_SCENE_OLD=answers` keeps the old per-child/per-face lookups.
- `crates/brick-store/src/lod.rs`: `ChildAnswers::solid_below` and `air_below` are public.
- `crates/brick-store/src/store.rs`: `children_answers`, `is_full_known_with` and
  `is_full_known_with_answers` read the kept answers; `is_full_known` delegates to the same path
  with none. The existing kept-answers test now also checks these methods against the old answers
  with and without a source, held edits, and eviction.
- `crates/render/src/scene/trial.rs`: `BVX_SCENE_OLD` selector (`all`, `stuck`, `beside`,
  `answers`), trial counters for stuck heap calls, old-path calls, heap builds and peak stuck
  count, and the probe sub-timers.
- `crates/render/src/scene/rings.rs`: ignored fixed-arrival test above, now with a source and
  answers.
- `BVX_CHECK_STUCK=1` in a test build compares every heap answer against a full walk of `stuck`
  and fails on any difference. It is off by default so test timings are not distorted. The
  `scene::` tests passed with it on (122 passed, 1 ignored, plus the trial test ignored).

No new buffer layout was added. The drawn bricks, levels, Voxels and GPU words are the old path's
by construction: the heap returns the same `nearest_stuck` result (checked against the walk), the
beside filter only removes keys the old loop skipped, and the answers path reads the same child
and face facts the store gave before. For an unheld child of a resident parent, the old path read
it as a full stand-in exactly when the source proved it solid and air otherwise; the new path uses
the parent's kept answer for the same question. The fixed-arrival test with a source and answers
gives identical counts old and new. The scene tests passed with `BVX_CHECK_STUCK=1` (122 passed,
0 failed, 2 ignored), and `following`, `layout`, the loader 1/4/all-thread test and the lake
drawn-set 1/4/all-thread test passed.

## Region size constant

`REGION_BRICKS = 8` and `REGION_VOXELS = 64` are already named constants in
`crates/render/src/scene.rs`. This trial added no new 8×8×8 assumptions. Changing the region size
would still stop at these places:

- `crates/render/src/scene.rs`: `REGION_BRICKS` and `REGION_VOXELS` are separate constants and must
  change together (derive `REGION_VOXELS = REGION_BRICKS * 8`); `REGION_WORDS = 17` assumes 16 mask
  words (512 bits); the bit layout `x | y << 3 | z << 6` (module comment and `bit_of`) assumes 3
  bits per axis; mask loops `0..512` in `Scene` (lines 529 and 875) and tests; region origin/corner
  math uses `REGION_BRICKS`.
- `crates/render/src/scene/rings.rs`: `const BLOCK: usize = 512` (line 141); `change_of =
  [usize::MAX; 512]` and `for bit in 0..512` (`repack_region`); `vec![None; 512]` (`region_entries`);
  `(0..512)` in `write_region`; `bricks.len() == 512` uniform check; `vec![Some(first_ref); 512]`;
  test loops over `0..512`; and `const _: () = assert!(REGION_BRICKS == 8);` (line 2778).
- The GPU scene layout and WGSL shaders assume the same 512-bit mask and 17-word region record.
  I did not audit or change them in this trial.

## What a GPU-made or disk-read region must hand over

For one region at one level:

- the level and region coordinate;
- one block of brick records in today's format, with water entries;
- per brick: absent, solid (with its material), or mixed (offset and length in the block);
- whatever selection asks about a brick (the loader sends this as `answers` today), and plants;
- the source version, so a block made before an edit is thrown away.

A disk file can hold exactly this. A GPU generator must also report the lengths, offsets and
`answers` back to the CPU unless selection moves to the GPU. A region-relative block may hold
bricks that are not drawn; only the refs decide what the tracer sees, so that costs space, not
correctness. Count that waste. One upload per region would remove the repeated-run copies measured
above (mean ~39 writes per region; ~16× copied words; ~19× uploaded bytes against kept bytes).

## What is missing for the real version

- Worker-side packing and region-relative blocks are not built. The measured write share was
  6.5% old and 14.3% after the header fix, so this was not the first bottleneck.
- Selection is still on the scene thread. `select.probe` is 27.1% of the new pack and `select`
  is 47.8% in total. The answers reuse cut `probe.read` by about 39% per probe but is only a small
  step; `probe.faces` (about 2.0 s in the final pair) and `select.beside` (about 0.7 s) are the
  next selection costs. Splitting selection or making faces cheaper is the next big win.
- Moving camera: the heap is rebuilt once per camera/bands change. A static camera gets the full
  gain. For a very large stuck set, the old bound/scan path may still be cheaper than rebuilding a
  huge heap on every camera move; this was not measured on the 4090.
- Edits still use today's per-brick path. Swaps while walking were not built.
- Region-size parameterisation, GPU/disk region handover, versioning and waste measurement are not
  built.
- The 4090 floor-mode timings are not run. They need the 17 GB record/replay set, which does not
  fit on the dev box.

## Memory

Measured on the 100 m Spawn runs:

- New path (12 threads, 4.4 GiB): scene used peak **29 MiB**, reserved **115 MiB**; process peak
  working set **2,804 MiB**, peak commit **4,248 MiB**.
- Old path, same profile (12 threads, 4.1 GiB): scene used peak **21 MiB**, reserved **77 MiB**;
  process peak working set **2,653 MiB**, peak commit **4,077 MiB** (fewer bricks arrived).
- Old path, 5-thread 7.8 GiB run: scene used peak **83 MiB**, reserved **518 MiB**; process peak
  working set **4,735 MiB**, peak commit **6,921 MiB**.

The answers reuse adds **0** retained buffers. `ProbeContext` and `FaceAnswers` live on the stack
for one probe (a few small arrays), and the kept answers were already stored with the resident
mark. In the final 50 m pair, scene memory was the same old and new: peak **24 MiB** used, **253
MiB** reserved; process peak working set **3,499 vs 3,468 MiB**, peak commit **5,396 vs 5,460 MiB**
(noise).

Extra space used by bricks that are not drawn: **0** new retained space. The layout is unchanged;
the kept brick words are drawn bricks only. The counters above show repeated uploads and copies
over the run, not extra memory held at the end.

## 4090 timing commands

From `bins/client` on the 4090 PC (Git Bash), one new process per run. Build once:

```sh
CARGO_BUILD_JOBS=5 cargo test --release -p client --bin client --no-run
```

Then run each of the eight commands below with the new test executable. `BVX_SCENE_OLD=all` is
the old path; leaving it unset is the new path. Do not set `TRIAL_PROF=1` for timing runs.

```sh
# Spawn, today, old path
BVX_SCENE_OLD=all NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Spawn, today, new path
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Coast, today, old path
BVX_SCENE_OLD=all TRIAL_PLACE=coast NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Coast, today, new path
TRIAL_PLACE=coast NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=base <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Spawn, floor (ground generation replayed), old path
BVX_SCENE_OLD=all NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Spawn, floor, new path
NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Coast, floor, old path
BVX_SCENE_OLD=all TRIAL_PLACE=coast NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture

# Coast, floor, new path
TRIAL_PLACE=coast NEAR_ONLY=1 TRIAL_NEARS=3 ORACLE_PASSES=record,free,ground <test exe> \
  --ignored --exact bench::realtime::tests::trial_load_floor --nocapture
```

Add `TRIAL_PROF=1` for the stage table and counters, not for timings. On the dev box the
fixed-arrival test is:

```sh
# old path; remove BVX_SCENE_OLD=all for the new path
BVX_SCENE_OLD=all TRIAL_PROF=1 cargo test --release -p render --lib \
  scene::rings::tests::trial_scene_arrivals_without_generation \
  -- --ignored --exact --nocapture
```

## Done / remaining / traps

- Done: timers and counters, incremental stuck heaps, beside filter, answers reuse in the probe,
  fixed-arrival test with a source, `BVX_SCENE_OLD` old/new switch (`all`, `stuck`, `beside`,
  `answers`), scene and equality tests, clippy and fmt.
- Remaining: selection faces/beside and splitting, worker-side region blocks, GPU/disk handover,
  4090 floor timings.
- Traps:
  - `TRIAL_PROF=1` changes absolute times; use it for shares and counts, not for before/after.
    The probe sub-timers add timer overhead inside the probe when it is on.
  - `BVX_SCENE_OLD=answers` turns off only the resident-answers reuse; `all` turns off all three
    trial changes.
  - The shared dev box load changes wall times a lot; today-mode wall time is loader-generation
    bound. Compare per-arrival costs and floor-mode 4090 runs.
  - `MANY_STUCK = 4096` makes the old `nearest_stuck` behaviour change sharply around 4,096 stuck
    bricks: under it the old path walks all stuck bricks every call; over it the old path scans in
    16,384-brick chunks.
  - `BVX_CHECK_STUCK=1` must be set for test builds to check the heaps against the walk; it is off
    by default so test timings stay clean.
  - `paging` GPU tests on the dev box ran on software Vulkan and timed out; they are not part of
    the scene tests relied on here.
  - The files `rings.rs`, `select.rs` and `realtime.rs` are long; use grep.
