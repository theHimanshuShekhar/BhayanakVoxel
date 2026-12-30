# How small finished ground gets on disk

2026-12-28. Issue #632. Measured at `9904ae84` (main, generator 37) on daedalus. MB = 10⁶ bytes, GB = 10⁹.

## TL;DR

- 200 m of ground is **160–310 MB** as plain records (calculated before: 390), **26–106 MB** with zstd 1, 44–149 MB with LZ4.
- 4 GB holds **37–152** such places with zstd 1, not about ten.
- Best: split streams, level and place order, 256 KiB blocks, **zstd 1**.
- Reading takes 300–1,400 times less CPU than generating; building `Brick` values is most of it.
- The whole Planet's Guard is about **1 MB**.
- Generating ahead (calculated): levels 6–10 take **26 GB and 400 thread-hours**; every level takes 110 TB and 651,000.

## Method

The measuring tool, `ground_pack`, is not on main. It is kept under the tag [`research-code/loading-ground-compression`](https://github.com/theHimanshuShekhar/BhayanakVoxel/tree/research-code/loading-ground-compression/crates/planet-gen/examples/ground_pack.rs); check that tag out to run it.

```
export CARGO_LOCK_FILE=/tmp/cargo-planet.lock CARGO_LOCK_TIMEOUT=14400 CARGO_BUILD_JOBS=4
cargo build --release -p planet-gen --example ground_pack
L="flock /tmp/cargo-planet.lock target/release/examples/ground_pack"
$L --places meadow,forest,mountain,coast,guard,far
$L --per-km2              # levels 10–5 used; a 2-hour limit cut it during level 4
$L --per-km2 --levels 5   # levels 4–0
$L --per-km2 --levels 1   # level 0 again, with solid share by site
```

- Default seed, 100 km Planet; `gen_cost`'s fixed meadow, forest, highest mountain and coast.
- **200 m set:** every kept brick is split by distance out to 205.6 m (level 0 to about 103 m). This models the loader, with no horizon, view or budget cuts.
- **Record**, one per loader job: 18 B header (children present, solid and air answers, water mask), bricks, water entries.
- One thread's CPU time; 5 worker threads from the load governor; load about 6–20; Ryzen 7 5700G (16 threads).
- Every decoded `Brick` equalled the original.

## Before compression

| 200 m set | Kept bricks | Jobs (empty) | Raw MB | B/brick | Mask / palette / index / header | Solid | Air, of built |
|---|---|---|---|---|---|---|---|
| Meadow | 2.40 M | 0.60 M (30%) | 230 | 96 | 42 / 6 / 44 / 5 | 35% | 17% |
| Forest | 4.33 M | 1.02 M (28%) | 310 | 72 | 42 / 4 / 21 / 4 | 35% | 21% |
| Mountain | 3.00 M | 0.80 M (41%) | 161 | 54 | 29 / 4 / 16 / 5 | 54% | 11% |
| Coast | 2.32 M | 0.53 M (21%) | 162 | 70 | 39 / 4 / 23 / 4 | 40% | 21% |

"Solid" means one material throughout.

| B/brick (solid, air) | Level 0 | Level 1 | Level 2 |
|---|---|---|---|
| Meadow | 102 (28%, 17%) | 88 (45%, 17%) | 107 (25%, 19%) |
| Forest | 68 (36%, 21%) | 72 (36%, 21%) | 78 (30%, 20%) |
| Mountain | 44 (59%, 12%) | 55 (55%, 10%) | 72 (42%, 10%) |
| Coast | 87 (21%, 25%) | 59 (52%, 17%) | 68 (44%, 19%) |

A sixteenth-wedge beyond 205.6 m (levels 2–8) gives 63–99 B/brick; zstd 1 leaves 21–27% of raw.

The old 390 MB assumed 180 B/brick and 2.02 M kept bricks; here bricks are smaller but more numerous. Its 1.73 M jobs, 76% empty, came from older code and did not recur.

## 200 m of ground, packed

Split streams, place (Morton) order, 256 KiB blocks. Each cell: **MB · B/brick · share of raw**.

| Place | Raw MB | LZ4 | zstd 1 | zstd 3 | zstd 9 |
|---|---|---|---|---|---|
| Meadow | 230 | 95 · 39.7 · 41% | 68 · 28.5 · 30% | 67 · 27.9 · 29% | 62 · 25.9 · 27% |
| Forest | 310 | 149 · 34.4 · 48% | 106 · 24.5 · 34% | 103 · 23.8 · 33% | 98 · 22.5 · 31% |
| Mountain | 161 | 44 · 14.7 · 27% | 26 · 8.7 · 16% | 25 · 8.4 · 16% | 22 · 7.3 · 14% |
| Coast | 162 | 48 · 20.6 · 30% | 30 · 12.9 · 18% | 28 · 12.1 · 17% | 24 · 10.3 · 15% |

With 1 MiB blocks, sizes are at most 5% smaller.

Distant Horizons' rough example figures are LZ4 45% and zstd 26% of raw, in a different format.

## Layouts and codecs

**Share of raw**, mean of the four places (24 MB samples). "Near-first" stands for load order.

| Layout, block | LZ4 | zstd 1 | zstd 3 | zstd 9 | zstd 19 |
|---|---|---|---|---|---|
| (a) whole records, near-first, 256 KiB | 42.3% | 30.1% | 28.9% | 26.4% | 24.3% |
| (b) split, near-first, 256 KiB | 40.0% | 28.2% | 27.3% | 25.0% | 22.8% |
| whole, Morton, 256 KiB | 38.2% | 26.6% | 25.6% | 23.3% | 21.4% |
| (c) split, Morton, 64 KiB | 37.5% | 25.8% | 25.0% | 22.9% | 20.9% |
| (c) split, Morton, 256 KiB | 36.8% | 24.9% | 24.0% | 21.9% | 19.9% |
| (c) split, Morton, 1 MiB | 36.5% | 24.3% | 23.6% | 21.3% | 19.1% |
| split, Morton, masks as differences | 37.2% | 25.4% | 24.6% | 22.5% | 20.5% |
| Speed of (c) at 256 KiB | 805 / 2,108 | 470 / 1,226 | 360 / 1,243 | 74 / 1,504 | 4 / 1,234 |

Place order gains more than split streams. Storing each mask as its difference from the one below made things slightly worse. Speeds are pack / unpack MB/s.

**One record per block** (mean 200–430 B) is much worse, even with a 112 KiB dictionary (trained on half the meadow records):

| Share of raw | LZ4 | zstd 1 | zstd 3 | zstd 3 + dictionary | zstd 9 + dictionary |
|---|---|---|---|---|---|
| Meadow | 56% | 47% | 46% | 39% | 38% |
| Forest | 64% | 53% | 53% | 52% | 50% |
| Mountain | 46% | 40% | 39% | 41% | 38% |
| Coast | 54% | 44% | 43% | 42% | 40% |

## Reading against generating

About 160,000–185,000 kept bricks a place, same run. µs of CPU per kept brick.

| Place | Generate: whole jobs / kept bricks only | Unpack + `Brick::from_masks` | Speed-up (whole jobs) | With a direct constructor (estimate) |
|---|---|---|---|---|
| Meadow | 564 / 493 | 1.7–1.8 | 316–337× | 0.16–0.22 |
| Forest | 489 / 337 | 0.67–0.79 | 622–734× | 0.08–0.14 |
| Mountain | 809 / 689 | 0.58–0.61 | 1,330–1,400× | 0.06–0.08 |
| Coast | 336 / 267 | 0.72–1.0 | 334–464× | 0.07–0.11 |

`brick-store` has no constructor from stored parts, hence `from_masks`; the last column times a stand-in.

## What fits (calculated)

| Separate 200 m places, LZ4 / zstd 1 | 1 GB | 4 GB | 10 GB |
|---|---|---|---|
| Meadow | 10 / 14 | 42 / 58 | 105 / 146 |
| Forest | 6 / 9 | 26 / 37 | 67 / 94 |
| Mountain | 22 / 38 | 90 / 152 | 227 / 381 |
| Coast | 20 / 33 | 83 / 134 | 208 / 335 |

| Walked ground, zstd 1 | 1 GB | 4 GB | 10 GB |
|---|---|---|---|
| Separate places (0.133 km² each) | 1.2–5 km² | 4.9–20 km² | 13–51 km² |
| Land, every point walked (1.58 GB/km²) | 0.63 km² | 2.5 km² | 6.3 km² |
| Sea floor, every point walked (0.30 GB/km²) | 3.3 km² | 13 km² | 33 km² |

A separate place holds level 0 only in its inner quarter; the other rows sum all levels below.

**The Guard** (levels 13–17, whole Planet): 38,429 bricks, 7,618 records, 4.57 MB raw, 1.60 LZ4, 1.05 zstd 1, 0.91 zstd 9. Generating it took 20.2 CPU s; reading it back 0.039 s.

## Per square kilometre, by level

12 land sites at even steps through land area by landform, biome and height: Glacial peaks, Rocky mountains (two), Jungle mountains, Temperate forest, Meadow (two), Jungle, Savanna (two), Snowy plains, Sandy beach. 4 sea sites by depth: Warm deep (two), Temperate deep, Frozen (114 m).

**Measured**, each cell land / sea; MB per km². "Built" includes air. Speed is built bricks per CPU second per thread, on 5 threads at load 7–19. Sampled area falls from 8,107 / 2,702 km² at level 10 to .0079 / .0026 at level 0.

| Level (voxel) | Kept/km² | Built/km² | Raw MB | zstd 1 MB | zstd 19 MB | Built/s/thread |
|---|---|---|---|---|---|---|
| 10 (51 m) | 25 / 29 | 27 / 30 | .0021 / .0027 | .00041 / .00036 | .00030 / .00026 | 1,432 / 2,906 |
| 9 (26 m) | 101 / 127 | 111 / 129 | .0086 / .012 | .0018 / .0015 | .0013 / .0011 | 1,713 / 3,979 |
| 8 (13 m) | 411 / 549 | 465 / 605 | .041 / .052 | .011 / .0067 | .0087 / .0044 | 67 / 1,178 |
| 7 (6.4 m) | 1.6 k / 2.3 k | 1.9 k / 2.6 k | .20 / .23 | .051 / .028 | .040 / .018 | 308 / 4,348 |
| 6 (3.2 m) | 6.6 k / 9.8 k | 7.5 k / 9.9 k | .87 / .95 | .22 / .11 | .17 / .066 | 900 / 4,501 |
| 5 (1.6 m) | 32 k / 38 k | 35 k / 39 k | 3.3 / 3.0 | .82 / .33 | .65 / .20 | 1,307 / 5,137 |
| 4 (80 cm) | 153 k / 151 k | 172 k / 153 k | 14 / 12 | 3.2 / 1.2 | 2.5 / .71 | 1,680 / 5,778 |
| 3 (40 cm) | 719 k / 605 k | 845 k / 612 k | 57 / 45 | 13 / 4.2 | 9.9 / 2.4 | 1,947 / 5,829 |
| 2 (20 cm) | 3.2 M / 2.4 M | 3.9 M / 2.4 M | 243 / 154 | 63 / 15 | 52 / 8.0 | 2,107 / 5,831 |
| 1 (10 cm) | 14 M / 9.2 M | 17 M / 9.2 M | 1,026 / 632 | 299 / 58 | 247 / 30 | 2,083 / 2,026 |
| 0 (5 cm) | 65 M / 37 M | 79 M / 41 M | 3,979 / 2,690 | 1,205 / 225 | 1,006 / 114 | 5,039 / 5,587 |

**Whole Planet, calculated:** 125,664 km², 44.4% land by the map's own texels. Running totals go from level 10 down.

| Level | zstd 1 | zstd 19 | Thread-hours | Total zstd 1 | Total zstd 19 | Total thread-hours |
|---|---|---|---|---|---|---|
| 10 | 48 MB | 35 MB | 0.5 | 48 MB | 35 MB | 0.5 |
| 9 | 208 MB | 147 MB | 1.6 | 256 MB | 182 MB | 2.1 |
| 8 | 1.09 GB | 0.79 GB | 117 | 1.35 GB | 0.98 GB | 119 |
| 7 | 4.8 GB | 3.5 GB | 106 | 6.2 GB | 4.4 GB | 225 |
| 6 | 19.6 GB | 14.1 GB | 171 | 25.7 GB | 18.5 GB | 397 |
| 5 | 69 GB | 50 GB | 566 | 94 GB | 69 GB | 963 |
| 4 | 261 GB | 187 GB | 2,100 | 355 GB | 255 GB | 3,060 |
| 3 | 1.0 TB | 0.72 TB | 8,760 | 1.4 TB | 0.97 TB | 11,800 |
| 2 | 4.6 TB | 3.4 TB | 36,900 | 6.0 TB | 4.4 TB | 48,700 |
| 1 | 21 TB | 16 TB | 216,000 | 27 TB | 20 TB | 264,000 |
| 0 | 83 TB | 64 TB | 387,000 | 110 TB | 84 TB | 651,000 |

- On 16 such threads, scaling perfectly: levels 8–10 take 7 hours, 6–10 a day, 5–10 two and a half days.
- zstd 19 packs at about 4 MB/s, adding about 6% to the thread time (calculated). It unpacks as fast as zstd 1, so it suits data generated once.
- One km² of land at all levels: about 1.6 GB (zstd 1) and 7 thread-hours; of sea, 0.3 GB and 3.5.

**How this differs from the game's loader:**

- Every kept brick is split, with no distance, horizon or view cuts.
- Plant passes are included; they occur at levels 7 and 8 here and make land slow there (Temperate forest is over a third of level 8 land time).
- Children proven air or buried are not built. Their answers are in the record.
- A level is charged only for the jobs that make it, not for those above.
- Fine levels are small patches: 25.6 m square at level 0. Snowy plains holds 35% of level 0 land bricks, 90% of them one solid material (I infer the generator cannot prove them buried). Without that site, kept/km² there is 29% lower.
- Sea level 1's low speed is unexplained.

## Recommendation for "Trial: keep finished ground on disk" (#576)

1. Order by level, then Morton; separate streams for headers, palettes, masks, indices.
2. **256 KiB blocks**; 1 MiB gains little.
3. **zstd 1**: about a third smaller than LZ4; unpacks at 1.2 GB/s against 2.1, packs at 0.47 against 0.8. zstd 3 gains 4% more; zstd 9 gains 12% but packs at 74 MB/s.
4. No dictionary, no mask differences.
5. Add a `Brick` constructor from stored parts to `brick-store`, and unpack blocks in parallel. With `from_masks`, the meadow's 2.4 M bricks cost about 4 CPU s (calculated); the trial wants 100 m sharp in 1 s.

A live writer cannot sort a whole place, so expect sizes between the near-first and Morton rows.

## What moves the numbers

Terrain and tree work is still landing on generator 37: more Plants, more bytes and bricks. Site choice moves a 200 m ground's size by up to 4 times.

## Not measured

Disk reads and writes, eviction, the scene-packed form #576 names, parallel unpacking, a replay of real loader jobs, the 4090 PC, an idle machine.
