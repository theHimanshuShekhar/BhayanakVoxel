# Loading finished ground from disk: trial (#576)

2026-12-31. Issue #576, research from #555. Measured on `origin/main` `fbceacad` (generator 41) plus the trial example `bins/client/examples/ground_disk_trial.rs`; nothing in the game was changed. MB = 10^6 bytes, GB = 10^9 bytes, GiB = 2^30 bytes. "The PC" is the 4090 PC: Ryzen 7 5800X (8 cores / 16 threads), 32 GB RAM, RTX 4090, Samsung 980 PRO 2 TB NVMe (`C:` 189 GiB free).

Labels: **[measured]** is a number from a run of this trial on the PC; **[scaled]** is measured data scaled to a larger area or count, with the factor shown; **[sampled]** is a whole-planet estimate from sampled sites; **[calc]** is arithmetic. The trial was run on the shared PC while another worktree's `streaming-*` and `proof_482` tests ran: Windows processor load was 82–100% and other `cargo`/`rustc` processes were active throughout the final run. CPU times are reported beside wall times, and where shared load moved a number the second run is given.

## Answer against the pass marks

**Sharp within 100 m in 1 s: no, on today's scene path.** In the best cold 16-thread run the store was ready in 1.79 s (51.7 MB read in 0.056 s, zstd 0.041 s, decode 0.303 s, store apply 1.29 s, Guard 0.024 s), and the scene then took another 23.2 s to arrive, 28.4 s to the finished scene (27.3–32.7 s over three cold runs). Disk read, decompression and decode together took 0.39–0.74 s, but applying records to the store alone took 1.29 s and scene arrivals ~19 µs a brick; even #564's 4.2 µs a brick target would spend 5.0 s on 1.19 M arrivals, so the 1 s mark needs a region/batch path into the store and scene, not this per-record path.

**Whole view in 30 s: no, estimated, not measured.** Scaling the exact 100 m file to #564's measured whole fill (4.92 M jobs, 11.20 M arrived bricks) gives 473 MB packed / 1,397 MB raw, 9.8–15.8 s to a ready store on a cold disk, and 129–216 s of scene arrivals on today's path, 139–232 s in all. Even at #564's 2.7 µs a brick scene target arrivals alone are 30.2 s, so disk work plus arrivals is 40–46 s; the 30 s mark needs whole regions inserted into the scene without per-brick arrivals. The ring sample independently predicts 11.62 M bricks with the radial margin (within 4% of #564's 11.20 M) and 234 MB packed at planet-average compressibility, so the file size estimate is 0.23–0.47 GB packed and 1.13–1.40 GB raw.

**Never slower than making the ground again; a slow disk switches it off: yes, with a wide margin.** The cold 16-thread load to the finished scene took 28.4 s wall and 42.1 CPU-s, against 186.3 s wall and 764.0 CPU-s to generate the same 100 m at the same place (6.6× faster wall, 18.2× faster CPU; an earlier run under lighter load generated in 128.8 s wall). Reading loses only if 51.7 MB takes more than 157.9 s to read, i.e. below 3.1 MB/s (0.327 s per MB; the helper now prints MB/s), against 626–919 MB/s cold and 1.67–1.94 GB/s warm measured here. So measure the read rate when a disk is first used and switch the cache off below about 3 MB/s (or when the total cached path would exceed regenerating time).

**Edits are never in it: yes.** The file stores only generator answers (each loader job's finished ground and Plant output, water and answers, plus the Guard), never store state or Edits; the loaded store's hashes equal the generated store's (`content_hash 13777297465396706083`, `lod_hash 10894552274987429128`, `water_hash 14695981039346656037`), and the generated path was itself checked against the real two-step children/plant path on 24 sampled bricks (`same true`, `answers_ok true`). Applying an Edit after load changes the store hash (`edit_differs true`), and Edits live only in the store on top of loaded ground and are never written into this file.

## Method

- **Machine profile:** the 4090 PC is emulated from `machine::profile()` by setting 16 threads, 32 GiB RAM, 24 GiB VRAM and no ray queries, so `Levers::for_profile` gives the ceiling levers (`mass_from 6`, `detail_reach 1.25`, all densities 1.0, `plant_levels 8`) and the client's bias formula gives bias 0.8, `d0` 1285.33 voxels (64.27 m), `floor1` 128.53 m, `floor2` 257.07 m, `horizon_want` 6504 m with 20 m vertical margin. Seed `0xB4A7A9AC`, 4096 map, 100 km sea radius, generator 41, spawn camera from main (spawn height 4 m, pitch −25°), `WaterTier::CEILING` reach.
- **Scene:** `Scene::rings_reserving(..., 2_000_000 refs, 50_000_000 words)` then `scene.reserve(2_000_000, 300_000, 100_000)`, `Horizon::new(sea_radius)` and `Margins::standard()`. **Deviation:** the client sizes the scene from its own `expected_words` (~2 GB of words at bias 0.8), so the trial scene is smaller than shipping. It is populated through the real `store.stream_from(GUARD_FIRST)` and `scene.arrive` path, holds the full Guard first, and near generation releases every scene-wanted key whose brick box is within 100 m of the camera (`radius = 100 * VOXELS_PER_METRE = 2000` voxels, the #564 rule) and drops the rest (18,627 keys). The trial's 883,179 near job records and 1,200,922 job bricks are close to #564's 1.19 M kept bricks; its final scene has 781,271 refs (vs #564's 814,297 drawn), 24,796,706 words, 1,675,984 nodes and 0 holes, and loaded and generated scenes have identical level counts.
- **What is stored:** one record per loader job holding the final merged ground+Plant bricks, solid flags, water entries (computed by `children_water` from the ground bricks as the loader does, not from the finished bricks), and `ChildAnswers`; jobs that kept nothing are stored with their answers. Guards are stored as 56 cell records. Loading replays through `hold_ground_children_with_water`, `set_children_answers` and `scene.arrive`.
- **File:** 4,096-byte header (`BVXGND01`, format 1, key = generator version 41, seed, map size, radius, map `build_key`, levers hash, water reach, extra hash, plus FNV-64 checksum), 56-byte index entry per block (first/last kind, level and coord, offset, packed and raw length, checksum, record count), blocks of 256 KiB raw split at key-level boundaries, records ordered coarsest level first, Guard before Jobs, Morton order within a level and kind, streams split into HEAD/PAL/MASK/IDX (brick serialization as #632), each block zstd level 1 with its own FNV-64 checksum. Blocks are 4,096-aligned and padded so the same file can be read unbuffered. Writing ends with `sync_all()`.
- **Cold and warm:** cold reads use Windows `FILE_FLAG_NO_BUFFERING` with a 4,096-aligned buffer, offset and length, so the read goes to the device and bypasses the OS cache; warm reads use normal buffered `ReadFile` after one full warm-up pass. The OS cache and drivers were never flushed. Cold runs repeat at 0.056–0.083 s of read time while warm runs drop to 0.027–0.029 s (typical), which is the expected cache hit difference.
- **LZ4 was skipped:** the LZ4 crate is not in the tree or the local cache, and adding it would need a network fetch; #632 already measured zstd 1 smaller than LZ4 (26–106 MB vs 44–149 MB for 200 m), so zstd level 1 is the format here.
- **The machine was busy:** during the final run the Windows processor load was 82–100% and other agents' cargo, `streaming-*` and `proof_482` processes were running. That is why wall times of scene setup and generation vary (scene setup 2.7–8.2 s, generation 186.3 s vs 128.8 s earlier) while per-stage CPU figures are steadier. One run is used per number except where a pass mark hangs on it (three cold runs, one warm-up plus three warm runs, and a repeat of the size sample for CPU time).

## 1. Size of finished ground

### Exact 100 m at spawn

| Measure | Value |
|---|---:|
| Records / bricks | 883,235 (883,179 jobs + 56 Guard) / 1,239,394 (1,200,922 job + 38,472 Guard) |
| Generated bricks (jobs) / plant passes | 6,295,732 / 119 |
| Raw records | 154,273,434 B (124.5 B/brick) |
| Zstd 1 packed blocks | 51,660,270 B (41.7 B/brick, ratio 2.99:1) |
| File (header + index + padding) | 52,883,456 B (overhead 1.22 MB, 2.4%) |
| Guard alone (levels 13–17) | 56 records, 38,472 bricks, 4,969,589 B raw, 1,045,355 B packed, 1,085,440 B file, ratio 4.75 |
| Store in memory after load | 1,239,394 bricks, index 129.6 MiB + bricks 186.0 MiB |

Per key level of the level-then-place file (`L` is the job key level; its child bricks are at `L-1`):

| Key level L | Blocks | Records | Raw B | Packed B | Child bricks |
|---|---:|---:|---:|---:|---:|
| 1 | 443 | 736,256 | 116,292,119 | 40,621,323 | 916,537 |
| 2 | 96 | 119,360 | 25,098,837 | 8,001,727 | 215,106 |
| 3 | 22 | 21,780 | 5,694,636 | 1,546,069 | 51,518 |
| 4 | 6 | 4,453 | 1,552,051 | 299,599 | 13,154 |
| 5 | 2 | 994 | 464,912 | 92,434 | 3,360 |
| 6 | 1 | 242 | 134,332 | 33,556 | 862 |
| 7 | 1 | 64 | 43,477 | 13,709 | 243 |
| 8 | 1 | 20 | 14,559 | 3,633 | 89 |
| 9 | 1 | 5 | 4,184 | 1,423 | 23 |
| 10 | 1 | 2 | 1,657 | 491 | 10 |
| 11 | 1 | 1 | 1,211 | 406 | 8 |
| 12 | 1 | 1 | 1,300 | 349 | 8 |
| 13 | 1 | 1 | 570 | 196 | 4 |
| 17 (Guard) | 16 | 56 | 4,969,589 | 1,045,355 | 38,472 Guard bricks |
| **Total** | **593** | **883,235** | **154,273,434** | **51,660,270** | **1,239,394** |

Costliest single level: key level 1 is 443 blocks, 116.3 MB raw, 40.6 MB packed (44 B per level-0 brick).

### Sampled per square kilometre, by level

**[sampled]** 8 land and 4 sea sites picked by area weight over the map texels (land share 0.446, matching the 44.4% in #632), using 3×3 parent cells through the surface (vertical extent ±(12 m + parent side)) and run at every level 0–12. Per site the sampled area is 5.8 m² at L0, 0.38 km² at L8 and 96.6 km² at L12; fine-level densities are therefore rough (the land L0 density, 26.9 M bricks/km², agrees within 8% with the exact 100 m spawn figure, 916,537 L0 bricks over 31,416 m² = 29.2 M/km²). Bytes per brick are combined land+sea and include the empty-job headers of the sampled column, so they are lower than the rich spawn mix (44 B/brick at L0 in the file above). A second run of the same sample reproduced every size and brick count; CPU thread-hours moved by up to 25% with shared load.

| Level (voxel) | Kept bricks/km² land / sea | Raw B/brick | Zstd 1 B/brick | Water entries (land sample) |
|---|---:|---:|---:|---:|
| 0 (5 cm) | 26,866,319 / 24,392,361 | 107.7 | 18.9 | 0 |
| 1 (10 cm) | 6,689,453 / 7,638,889 | 90.2 | 16.8 | 0 |
| 2 (20 cm) | 1,844,618 / 1,947,700 | 76.0 | 16.1 | 0 |
| 3 (40 cm) | 508,965 / 458,442 | 89.1 | 18.3 | 0 |
| 4 (80 cm) | 113,932 / 113,932 | 97.6 | 21.8 | 0 |
| 5 (1.6 m) | 24,033 / 25,982 | 106.7 | 25.5 | 0 |
| 6 (3.2 m) | 5,123 / 6,538 | 137.3 | 30.8 | 0 |
| 7 (6.4 m) | 1,164 / 1,425 | 136.6 | 34.2 | 0 |
| 8 (13 m) | 257 / 348 | 127.6 | 33.4 | 0 |
| 9 (26 m) | 56 / 76 | 119.6 | 28.7 | 2 |
| 10 (51 m) | 14 / 20 | 115.5 | 24.4 | 13 |
| 11 (102 m) | 3 / 5 | 124.2 | 26.6 | 20 |
| 12 (205 m) | 1 / 1 | 122.7 | 28.1 | 19 |

### Whole planet, coarse levels 8–12 — test of #597

**[sampled]** Whole-planet estimate over 125,664 km² from the sites above:

| Level | Bricks | Raw GB | Zstd 1 GB | Thread-hours |
|---|---:|---:|---:|---:|
| 8 | 38,588,792 | 4.925 | 1.290 | 95.07 (76.67 in the earlier run) |
| 9 | 8,447,777 | 1.010 | 0.243 | 3.82 (2.45) |
| 10 | 2,203,033 | 0.255 | 0.054 | 0.47 (0.51) |
| 11 | 525,385 | 0.065 | 0.014 | 0.13 (0.14) |
| 12 | 128,768 | 0.016 | 0.004 | 0.04 (0.04) |
| **L8–12 total** | **49,893,755** | **6.271** | **1.604** | **99.54 (79.81)** |
| L8–10 subtotal | 49,239,602 | 6.190 | 1.587 | 99.36 (79.63) |

#597 states 1.35 GB / 119 thread-hours for levels 8+ (from #632: L8 1.09 GB / 117 thread-h, L9 208 MB / 1.6, L10 48 MB / 0.5; 12 land + 4 sea sites, generator 37). With generator 41 and these 8+4 sites the bytes are **+17% (1.587 GB) and the thread time is 16–33% lower (79.6–99.4 vs 119 thread-h)**, so #597's size should be raised to about 1.6 GB (raw 6.3 GB) and its CPU figure treated as 80–100 thread-h on this PC. Guard levels 13–17 add 1.05 MB and 0.010 thread-h.

### Whole view at spawn

**[sampled / scaled]** Two independent estimates, both labelled estimates rather than measurements:

| Whole-view estimate | Bricks | Raw | Zstd 1 packed | Thread-hours (gen) |
|---|---:|---:|---:|---:|
| Ring sample L0–6 within 6504 m horizon (radial margin 1) | 7,436,790 | 723.0 MB | 149.6 MB | 2.14 (1.81 earlier) |
| Ring sample × radial margin 1.25 (area ×1.5625) | 11,619,984 | 1.13 GB | 234 MB | 3.34 (2.83) |
| Scaled from exact 100 m file to #564's 11.20 M bricks (×9.33) | 11,200,000 | 1.397 GB | 473 MB | — |
| #564 measured whole fill (reference) | 11.20 M arrived, 4.51 M drawn | — | — | 1,093 s wall |

The ring sample with the standard radial margin matches #564's 11.20 M arrived bricks within 4%, which supports the sampling method. Its bytes are lower than scaling the spawn file because the planet-average sample has sea and thinner biomes and compresses better; the spawn-scaled file is the conservative size for a return to spawn. The working range for the whole view is therefore **0.23–0.47 GB packed, 1.13–1.40 GB raw** (plus 1 MB Guard).

**[scaled]** Whole-view speed estimate, scaling the measured 100 m rates to #564's 4.92 M jobs / 11.20 M bricks (the whole fill itself was not run here):

| Stage | Whole-view estimate |
|---|---:|
| File packed / raw | 473 MB / 1,397 MB |
| Cold read | 0.52 s (typical cold 0.68 s, warm ~0.27 s) |
| Decompress (zstd 1) | 0.37 s |
| Decode blocks | 1.7–2.8 s |
| Apply records to store | 7.2–12.0 s |
| Apply Guard | 0.02 s |
| Disk pipeline total (cold) | 9.8–15.8 s |
| Scene arrivals at measured 100 m rate | 129–216 s |
| Total today | 139–232 s |
| Scene arrivals at #564's 2.7 µs/brick target | 30.2 s |
| Total at that target | 40–46 s |
| #564 measured regenerating whole view (reference) | 1,093 s wall, 4.92 M jobs, 11.20 M bricks |

The lower and upper bounds scale the measured 100 m stage by record count (×5.57) and brick count (×9.33); the real path lies between them. Even the most optimistic combination (disk pipeline lower bound plus target-speed arrivals) is over 30 s.

### 100 m, 200 m, 1 km and cache capacity — test of #597

| Region | Bricks | Raw | Zstd 1 packed (jobs) | Full file | Generation thread-hours | #597 stated |
|---|---:|---:|---:|---:|---:|---|
| 100 m measured | 1,239,394 | 154.3 MB | 0.0506 GB | 52.9 MB | 0.22 | — |
| 200 m **[scaled ×4 area]** | 4.96 M | 617 MB | 0.202 GB | 0.21 GB | 0.89 | 0.2 GB / 0.9 th |
| 1 km × 1 km **[scaled ×100]** | 124 M | 15.43 GB | 5.06 GB | 5.29 GB | 22.21 | 5 GB / 23 th |

Scaling agrees with #597 for 200 m and 1 km (sizes within 1–6%, thread time within 3%). The cache cap on this PC is min(20 GiB, 10% of 189 GiB free) = 18.9 GiB = 20.29 GB. Using job-packed bytes 4 × 1 km regions fit (20.24 GB); using full file size (5.29 GB each) only 3 fit, so the cap arithmetic should use full file size plus a little headroom. The whole planet's Guard (levels 13–17) is 1.05 MB, so it always fits in RAM.

## 2. Writing, reading and the cold/warm/threads table

Write of the 52.9 MB file with 16 threads: encode + compress + write in 0.53 s wall / 1.09 CPU-s total, of which compression 0.084 s wall / 0.70 CPU-s (1,831 MB/s) and writing 0.107 s (483 MB/s, including `sync_all`; 650 MB/s in the earlier, less loaded run). Writing in generator/load order instead of level+Morton order produced a file 4,096 B smaller (52,879,360 vs 52,883,456 B; packed 51,658,314 vs 51,660,270 B, 0.004%) and the same hashes and scene; level+Morton order is kept because it enables reading coarse levels alone (#633).

All times are seconds; `verify` is the post-load hashing of store and scene (not part of `total`). `MB/s` is packed file bytes over read time. Cold uses `FILE_FLAG_NO_BUFFERING`; warm uses buffered reads after a warm-up pass. Total CPU includes the scene setup's worker threads.

| Run | total wall | total CPU | read (MB/s) | decompress | decode | guard apply | scene setup | store apply | scene arrive | verify |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| cold t16 r1 | 28.40 | 42.09 | 0.056 (919) | 0.041 | 0.303 | 0.024 | 3.406 | 1.291 | 23.202 | 13.68 |
| cold t16 r2 | 32.67 | 42.73 | 0.083 (626) | 0.090 | 0.567 | 0.044 | 7.612 | 1.285 | 22.906 | 12.66 |
| cold t16 r3 | 27.27 | 43.34 | 0.074 (697) | 0.053 | 0.263 | 0.022 | 2.679 | 1.288 | 22.823 | 11.41 |
| cold t1 | 33.51 | 47.05 | 0.139 (372) | 0.311 | 2.451 | 0.026 | 7.260 | 1.283 | 21.967 | 12.04 |
| cold t4 | 30.36 | 46.44 | 0.071 (727) | 0.083 | 0.684 | 0.024 | 4.953 | 1.326 | 23.154 | 12.66 |
| warm t16 r1 | 31.13 | 45.08 | 0.027 (1,942) | 0.042 | 0.279 | 0.023 | 3.734 | 1.542 | 25.421 | 18.91 |
| warm t16 r2 | 40.02 | 45.20 | 0.110 (471) | 0.194 | 0.701 | 0.031 | 8.224 | 1.677 | 29.002 | 12.74 |
| warm t16 r3 | 27.22 | 42.77 | 0.029 (1,759) | 0.049 | 0.252 | 0.022 | 3.798 | 1.273 | 21.738 | 12.87 |
| load-order cold t16 | 38.14 | 45.41 | 0.086 (601) | 0.076 | 0.351 | 0.038 | 4.042 | 1.820 | 31.631 | 18.37 |

- Cold reads repeat at 0.056–0.083 s (372–919 MB/s; single thread 0.139 s) while buffered warm reads are 0.027–0.029 s (1.7–1.9 GB/s); warm r2 is a shared-load outlier (its read, decode, scene setup and arrivals all spiked together) and load-order ran under the same burst.
- Threads help decompression and decode: decode 2.45 s on 1 thread, 0.68 s on 4, 0.26–0.30 s on 16; decompression 0.31 → 0.08 → 0.04–0.05 s. Read itself is 0.071–0.083 s even on 4–16 threads; cold single-thread read is 0.139 s. `store_apply` (1.27–1.33 s typical) does not use the thread count and is now the largest disk-side stage after decode; `scene_setup` and `scene_arrive` dominate total wall time.
- Every run reported `match true` (store hashes equal), `edit_differs true` and `scene_match true`. The generated scene had 1,242,877 changed entries and level counts `[775253, 2217, 1077, 532, 228, 94, 44, 35, 7, 5, 6, 7, 3, 1162, 284, 173, 114, 30]`, matching every loaded run.
- Guard alone: file 1.09 MB, cold read 0.003–0.004 s, warm 0.001–0.002 s, decode 0.006–0.013 s, apply 0.018–0.024 s; it fits in RAM at 1 MB.

## 3. Compare with regenerating, and the slow-disk switch-off point

| Measure | Generate the same 100 m | Cold load from disk | Ratio |
|---|---:|---:|---:|
| Wall to finished scene | 186.26 s (128.78 s in the earlier, lighter run) | 28.40 s | 6.56× faster load (4.5× on the earlier wall) |
| CPU to finished scene | 764.05 s (job CPU 717.64 s) | 42.09 s | 18.15× |
| Jobs / bricks | 883,179 / 1,200,922 | 883,235 records / 1,239,394 bricks | same ground |

The comparison covers the same pipeline end to end (generation plus applying records plus 13 batch `scene.arrive` calls for the generated side; load plus decode plus apply plus scene for the read side). Reading loses only when the disk read takes longer than the generation time minus the non-read load path: `186.26 − (28.40 − 0.056) = 157.9 s` for 51.66 MB, i.e. **3.1 MB/s** break-even. Measured cold reads are 200–300× faster than that, so on the PC's SSD the disk is never the reason to regenerate; on a disk or connection measured below ~3 MB/s (or if the read path itself becomes slower than generation, e.g. a 1 s budget that generation meets) the cache should switch off and generate.

## 4. Other #633 / #634 / #597 ideas tested

| Idea | Result |
|---|---|
| #633 far levels stored beside fine, read by level prefix | Reading only levels ≥8 + Guard read 22 of 593 blocks (1,051,853 B, 86 records: 6 job levels + 56 Guard) in 0.0069 s read, 0.0670 s decompress, 0.0370 s decode, 0.0334 s apply (0.144 s of stages; 0.435 s including header/index parsing and store summary), and far levels 7–17 exactly matched the full load's counts `[89, 23, 10, 8, 8, 4, 31103, 5798, 1236, 279, 56]` (`far_counts_match true`). Storing far levels in the same file works: far view fills without reading the 571 fine blocks. |
| #634 list of saved pieces in RAM | A per-job key list for 100 m is 883,235 keys, 28.9 MiB, 0.33 s to build; a hit takes 324 ns vs 1,856 ns for binary search of the 593-entry block index (9.26 probes average); 200,000 miss probes took 1.66 µs per pair (with 2 accidental hits). 28.9 MiB per 100 m region would be 2.9 GiB for a 1 km region, far too big for a 20 GB cache; keep the block/segment directory in RAM instead (593 blocks × ~16 B = 9.5 KiB per 100 m region), so a miss still costs no disk read. |
| #634 compressed ground in spare RAM | 100 m ground is 51.66 MB packed (Guard 1.04 MB, jobs 50.62 MB, jobs raw 149.30 MB, 2.95:1), decompressed in 0.041 s. A 100 m region is only 51.7 MB compressed, so the compressed nearest region is a cheap cache tier in spare RAM, and the 1 MB Guard is always resident. |
| #634 limited write queue dropping writes | 593 blocks, per-block compress p50 1.16 ms, p95 1.53 ms, max 13.11 ms (27.58 ms in the earlier loaded run), raw mean 254.1 KB, packed mean 85.1 KB, write 0.18 ms per block at 483 MB/s (650 MB/s earlier) against generation of 0.3 MB/s; with a 64 MiB cap the queue peaked at 0.0 MiB and dropped 0 of 593 blocks. A cap protects RAM on a slow disk, and compression must run off the frame thread because the worst block exceeds a 16.7 ms frame when the PC is loaded. |
| Records in load order vs level+Morton | Same hashes and scene; load-order file was 4 KB (0.004%) smaller, and level+Morton is required for the #633 prefix read, so level+Morton is kept. |
| #597 eviction order | Starting with 16 old 1 km regions, then current home (1 km), current build (200 m) and current coarse Planet (Guard), cap 20.29 GB: 14 old regions evicted, 2 old kept plus home, build and Guard; used 15.39 GB; protected `home true`, `builds true`, `coarse true`. Oldest-first with the current world last behaves as #597 asks. |
| #634 deadlines per level | Not tested as a live scheduler here. The level-ordered file supports it: load Guard first (1 MB, ~0.02 s apply), then the levels ≥8 prefix (0.14 s of stages), then fine levels; deadlines should pause between levels rather than mid-load. |
| #597 background/coarse policy (battery, motion, CPU-heavy programs, optional setting) | Not tested here; this trial measures sizes, speeds and eviction only. |

## 5. Damaged files, generator version and Edits

| Case | Result | Time |
|---|---|---:|
| Wrong magic | `Corrupt("bad magic")` | 0.067 s |
| Bad header checksum | `Corrupt("header checksum")` | 0.090 s |
| Wrong generator version in key (42 vs 41) | `WrongKey` | 0.003 s |
| Header generator version changed to 214 | `WrongKey` | 0.077 s |
| Truncated file (13,220,864 B vs header's 51,701,230 B) | `Corrupt(...)` | 0.066 s |
| Bit-flip in block (block 296) | `Corrupt("block 296 checksum")` | 0.222 s |
| Loaded ground vs generated ground | all hashes equal; `two_step true`; 24/24 sample bricks same; answers same | — |
| Edit after load | hash differs (`edit_differs true`); Edit wins and is absent from cache | — |

All damage is caught by the header checksum, key check, length check or the per-block FNV-64 checksum before bad data reaches the store; a real cache deletes the bad segment/file and regenerates that region. A generator version change rejects the file on the key before reading blocks; the real version should delete old-version files. Edits never enter the file because only generator answers are written, and the Edits layer is applied over loaded ground.

## What a real version needs

1. **Store format in `brick-store`:** split-stream encoding, `Brick` constructor from stored parts, 256 KiB blocks ordered by level then place, zstd 1, checksummed header/index/blocks, keyed on generator version, seed, map size, radius, map build key, levers and water reach. Partial reads by level prefix come for free.
2. **Loading path to the scene:** disk, decompress and decode are already ~0.4 s for 100 m cold and would be ~10–16 s for the whole view; `store_apply` (1.29 s for 100 m) needs batching or parallel pieces, and `scene.arrive` (23 s for 100 m, 129–216 s whole view) must be replaced by whole-region insertion/direct upload. The 1 s within-100 m mark and the 30 s whole-view mark both depend on that scene path, not on disk or zstd.
3. **Writer:** compress and write on a worker thread with a bounded queue (64 MiB measured never filled at 0.3 MB/s generation against 0.48–0.65 GB/s writing; drop new blocks when full), append segments in level+Morton order, `sync_all` a segment before recording it as saved, and never block the frame.
4. **Eviction and cap:** cap min(20 GiB, 10% free) = 18.9 GiB on this PC, oldest first, current world's home/builds/coarse Planet last; count full file sizes (3 × 1 km files fit here, not 4); keep the 1 MB Guard in RAM; delete old generator-version files wholesale.
5. **RAM directory:** do not keep a per-job key list (28.9 MiB per 100 m region); a block/segment directory is ~9.5 KiB per 100 m region and answers misses without a disk read. Compressed nearest ground (51.7 MB per 100 m region) is a viable spare-RAM tier.
6. **Damage and Edits:** reject wrong key, header checksum, length and block checksum; drop the region and regenerate on any failure; never store store state or Edits, and apply Edits over loaded ground.

## Decisions for you, with our recommendation

1. **Build the cache around finished generator answers, keyed as above, with Edits kept separate.** Recommend yes: cold return is 6.6× faster in wall time and 18× in CPU than regenerating on this PC, and the switch-off threshold is a measured 3.1 MB/s disk read.
2. **Use split streams, level-then-place 256 KiB blocks, zstd 1, a 4 KB keyed header/index, per-block checksums, and far levels in the same file.** Recommend yes; LZ4 stays out because zstd 1 is smaller and LZ4 is not a dependency. Keep level+Morton ordering rather than load order, since the size cost is 0.004% and it gives #633 prefix reads.
3. **Accept 1.60 GB (raw 6.27 GB) and 80–100 thread-hours for coarse levels 8–12, and keep the #597 200 m / 1 km figures.** Recommend updating #597's coarse-Planet size from 1.35 GB to ~1.6 GB and treating 119 thread-h as 80–100 thread-h on this generator/PC; 200 m (0.202 GB, 0.89 th) and 1 km (5.06 GB, 22.2 th) agree as stated. Count full file sizes for the 18.9 GiB cap (3 × 1 km files fit, 4 only by job-packed bytes).
4. **Do not ship this load path behind the 1 s / 30 s pass marks without a region/batch consumer.** Recommend building the disk format and writer now, but treating the 100 m and whole-view time marks as blocked on the scene path: today store+scene is 28 s for 100 m and an estimated 139–232 s for the whole view; even #564's 2.7–4.2 µs/brick scene target leaves 35–47 s of arrivals plus disk, over 30 s for the whole view and 5–10 s for 100 m.
5. **Writer, eviction and RAM directory as above.** Recommend a worker-thread writer with a bounded queue dropping writes, oldest-first eviction under 18.9 GiB protecting the current home/builds/coarse Planet, and a block/segment directory in RAM instead of #634's per-job key list.

## How to run

The trial is `bins/client/examples/ground_disk_trial.rs`, with `zstd = "0.14.0"` added to `bins/client`'s `[dev-dependencies]` (the only dependency change; the game binary does not use it). It writes its map cache and files under `C:\Users\hshekhar\bvx-agent\576-work` (change `work_dir()` in the example to move it; about 1.6 GB map cache + 100 MB trial files, deleted after the trial).

```powershell
$env:CARGO_TARGET_DIR = 'C:\Users\hshekhar\bvx-agent\576-work\target'
$env:CARGO_BUILD_JOBS = '5'
cargo build --release -p client --example ground_disk_trial --offline
& "$env:CARGO_TARGET_DIR\release\examples\ground_disk_trial.exe" size     # per-level and planet sampling
& "$env:CARGO_TARGET_DIR\release\examples\ground_disk_trial.exe" guard    # Guard file/read/apply
& "$env:CARGO_TARGET_DIR\release\examples\ground_disk_trial.exe" hundred  # 100 m file, reads, policy, damage
& "$env:CARGO_TARGET_DIR\release\examples\ground_disk_trial.exe" all      # guard + size + hundred
```

`cargo fmt --all --check` and `cargo clippy -p client --all-targets -- -D warnings` pass with the trial example (run before restoring the minimal `Cargo.lock` diff; the local offline build resolved newer cached versions of unrelated crates, so only the zstd packages were kept in the committed lock).
