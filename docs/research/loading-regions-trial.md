# Trial: which region size (#768, part 1)

A throwaway trial. The code on `proto/regions-768` is not for merging.

## Short answer

**Decided on 2026-12-31: a region is 8³ bricks** (64 × 64 × 64 Voxels, 3.2 m at full detail) for
making, loading and sending ground, at every level. On disk, many regions share one 256 KiB block. Do
not give each region its own file or its own 4 KiB slot. The size stays a parameter. Compare it with
4³ and 16³ on the 4090 PC.

**Why not 4³:** it costs less to make and shows the first ground sooner. But it gives 6 to 7 times
more pieces, and the scene thread pays 1.5 times more to take them in (27.8 against 18.0 µs a
brick). **Why not 16³ or 32³:** the ground within 20 m costs 2.6 to 6.5 times today's work.

## Sizes side by side at the Spawn

Within 100 m, 962,925 bricks drawn. All sizes drew the same bricks with the same content as today's
path.

| | Today | 4³ | 8³ | 16³ | 32³ |
| --- | --: | --: | --: | --: | --: |
| Making: CPU time against today | 1.00 | 1.10 | 1.13 | 1.22 | 1.77 |
| — spread of 3 runs | | 1.05–1.23 | 1.09–1.44 | 1.13–1.31 | 1.48–2.60 |
| Ground within 20 m: CPU time against today | 1.00 | 1.21 | 1.54 | 2.61 | 6.5 |
| Ground within 20 m: bricks kept against today | 38,092 | +10 % | +31 % | +90 % | +249 % |
| One region job, level 0: median, ms | | 1.6 | 12 | 82 | 509 |
| One region job, level 0: 95th of 100, ms | | 8 | 47 | 215 | 1,580 |
| Loaded but not drawn (within 100 m) | 0 | 4 MiB | 10 MiB | 23 MiB | 49 MiB |
| Disk bytes a drawn brick, region compressed alone | | 36.1 | 34.0 | 35.0 | 38.1 |
| Disk total, 256 KiB blocks | | 29.7 MB | 30.7 MB | 32.6 MB | 36.6 MB |
| Disk total, each region in 4 KiB slots | | 167 MB | 57 MB | 39 MB | 38 MB |
| One Edit: code and compress the region again, ms (median) | | 0.015 | 0.04 | 0.17 | 0.85 |
| Regions to manage (of which hold nothing) | | 102,745 (61,941) | 16,220 (6,960) | 2,932 (761) | 617 (89) |
| Height tiles a region reads | | 2.5 | 4.3 | 9.2 | 24.7 |
| Scene thread, µs a brick | 32.6 (one brick at a time) | 27.8 | 18.0 | 17.8 | 16.2 |
| — the same, tree ahead | | 4.5 | 3.3 | 2.9 | 2.9 |

## The same at the coast

Within 50 m, 235,454 bricks drawn. The 100 m fill at the coast has 3.9 million jobs, 5 times the
Spawn's, so it was not run here. Here 96 of 100 bricks built are thrown away.

| | Today | 4³ | 8³ | 16³ | 32³ |
| --- | --: | --: | --: | --: | --: |
| Making: CPU time against today | 1.00 | 1.06 | 1.17 | 1.54 | 2.50 |
| — spread of 3 runs | | 1.01–1.08 | 1.16–1.22 | 1.42–1.60 | 2.35–2.60 |
| Ground within 20 m: CPU time against today | 1.00 | 1.14 | 1.44 | 2.58 | 5.9 |
| Ground within 20 m: bricks kept against today | 34,586 | +10 % | +34 % | +100 % | +297 % |
| Loaded but not drawn: extra bricks (within 50 m) | 0 | +5 % | +17 % | +47 % | +139 % |
| Disk bytes a drawn brick, region compressed alone | | 10.5 | 9.9 | 12.2 | 19.3 |
| Disk total, 256 KiB blocks | | 1.8 MB | 2.1 MB | 2.8 MB | 4.5 MB |
| Disk total, each region in 4 KiB slots | | 38 MB | 9.3 MB | 4.4 MB | 5.0 MB |
| One Edit: code and compress the region again, ms (median) | | 0.009 | 0.024 | 0.07 | 0.31 |
| Regions to manage (of which hold nothing) | | 93,751 (84,432) | 13,125 (10,901) | 2,023 (1,421) | 373 (191) |
| Height tiles a region reads | | 2.0 | 3.1 | 5.9 | 14.8 |

## What each use wants

| Use | Best size | How sure |
| --- | --- | --- |
| Making (today's CPU generator) | 4³; 8³ is within the noise at the Spawn | Medium: CPU times on a busy PC |
| First sight | The smaller, the better | High: these are counts of bricks |
| Disk | Any size, if regions share blocks | High: byte counts |
| Scene | 8³ or more; 4³ is clearly worse | Medium: a replay on a busy PC |
| Digging | The smaller, the better; none is a problem | High |
| Sending to players | 4³ or 8³ (not measured; same bytes as disk) | Low |

## How it was measured

- **Machine:** the dev box (daedalus, 16 GB). The process had 5 logical processors, so 4 made
  ground. The program read about 7.2 GiB as free to use. No graphics card was used.
- **Load:** the box was busy. Other work ran beside every run, including the #577 worker. The load
  average went from 5 to 17 in the Spawn run.
- **Commit:** `3c59a21c`, on main `9ed50a4f` (with #770).
- **Runs:** 3 at each place. In these runs the sizes ran in the same order each time. The harness
  now takes them backwards in every second run.
- **Scene replay:** the same commit with two more modes (4³, and tree ahead for 4³ and 8³), 3 runs.
- **Method:** record one fill as today's client makes it. Keep the jobs of parents within 100 m.
  Make the same ground again, first as today's jobs (one parent brick's 8 children), then as whole
  regions. Time is CPU time for each thread, so waiting for a processor does not count. A busy box
  still slows each processor, so compare sizes within one run.
- **Fair cost:** a size pays for every region that today's jobs reach, also regions that turn out to
  hold nothing. The game cannot know that before it works the region.
- **Checks:** within 100 m of the Spawn, all sizes gave 962,925 of 962,925 bricks with equal
  content, 0 different, 0 missing. In an 8 m run, 1, 4 and all threads gave the same hash for every
  size. No plant bricks arrived in these fills, so plants are **not** checked here.

## Making

A region job is not faster than today's jobs. It runs today's job on each parent in the region.
Today's generator shares nothing between neighbour bricks that a bigger job could reuse.

- Today: 320–384 s of CPU for 962,961 bricks (333–399 µs a brick). 81 of 100 bricks built are air
  or buried and thrown away.
- Regions build more, because they are taken whole: 4³ builds 1.6 % more bricks than today, 8³ 5 %,
  16³ 11 %, 32³ 22 %.
- A large region is one long job. At level 1, a 32³ region takes 1.1 s at the median and 5 s at the
  worst. Nothing of it can be shown until the job ends, unless the job is split inside.
- Coarse levels cost more for each region. At level 6 the median is 19 ms for 4³, 108 ms for 8³,
  0.9 s for 16³ and 5 s for 32³. These rest on only 1 to 18 regions each, so treat them as rough.

## Height tiles

A height tile (#561) is 8 bricks wide, the same width as an 8³ region. They still do not line up.
The region grid is a cube in space. The tile grid lies on the sphere and is turned against it.

| | 4³ | 8³ | 16³ | 32³ |
| --- | --: | --: | --: | --: |
| Tiles a region reads | 2.5 | 4.3 | 9.2 | 24.7 |
| Tiles if the two grids lined up | 0.25–1 | 1 | 4 | 16 |
| Regions that read each tile | 20.5 | 7.6 | 3.5 | 2.0 |

So a tile cache shared between jobs is needed at any size. With one, no tile is made twice, and the
region size hardly matters for tiles. These counts come from brick corners, not from a tile
generator.

## Disk

The format is the one tried in #576: four streams (head, palettes, masks, indices), zstd level 1.

- About 103 bytes a brick raw and 30–35 compressed, at every size.
- **Small regions must share blocks.** 4³ regions have a median of 0.6 KiB. In 4 KiB slots they
  take 5.6 times the space.
- Encoding costs about 0.3–1.1 µs a brick, decompressing 0.1–0.4 µs, rebuilding bricks 1.1–4.1 µs.
  These are wall clock times on a busy box, and the spread does not follow the size.

## Memory

Bricks that are loaded but not drawn, within 100 m: 2 % more for 4³, 6 % for 8³, 14 % for 16³,
29 % for 32³. Only the 100 m ground is measured. The share over the whole view is not known.

## Digging

One Edit changes one Voxel. Setting it costs 3–5 µs at every size. The brick is rebuilt, coarser
levels are updated and the scene takes the brick as today. None of that depends on the region.

Only a region that is saved as one piece grows with size: coding and compressing it again takes
0.015 ms (4³), 0.04 ms (8³), 0.17 ms (16³) and 0.85 ms (32³) at the median, moving 1.7, 8, 42 and
222 KiB. All are small. Digging does not decide the size.

## Scene

A replay of one fill within 100 m of the Spawn, with #770 in the code. No ground is made in the timed
part. Figures are µs a brick on the scene thread, medians of 3 runs. "Tree ahead" means that other
threads work out the region's tree first (`Selection::prepare` and `link`, the #564 trial).

| Way in | 4³ | 8³ | 16³ | 32³ |
| --- | --: | --: | --: | --: |
| Whole regions | 27.8 | 18.0 | 17.8 | 16.2 |
| — spread | 26.2–29.4 | 17.8–18.1 | 16.2–19.0 | 13.7–17.6 |
| Whole regions, tree ahead | 4.5 | 3.3 | 2.9 | 2.9 |
| — spread | 3.6–4.5 | 2.6–3.8 | 2.6–3.1 | 2.5–2.9 |

Today, one brick at a time: 32.6 (29.4–36.4).

- **4³ is the outlier.** The scene's own region is 8³ bricks, so a 4³ piece fills an eighth of one.
- **8³, 16³ and 32³ are close.** With the tree ahead, 8³ and 16³ overlap. #564 set a mark of 4.2 µs:
  8³ is under it, 4³ is over it.
- **The picture is the same.** Every way drew the same bricks as today's path, with 0 pixels
  different.
- **The tree is not the same as today's.** All eight region ways give one tree, and today's recorded
  order gives another, with the same number of nodes. The likely cause is the replay, not the size:
  that fill had 129,915 dropped jobs, and a replay by region applies all drops after everything
  else. #564 found the same. A check within 50 m, on low-end budgets, had no dropped jobs, and there
  8³ gave the same tree as today. The differing nodes at 100 m were not listed: the replay that
  prints them ran out of memory.
- The box was busy (load average 10 to 12 on 5 logical processors), so read the order, not the
  values.

## Why 8³

- It has 6 to 7 times fewer regions than 4³ to ask for, store, look up and send. At the coast, 9 of
  10 regions of 4³ hold nothing. This is a judgement: 4³ costs less to make, by 3 to 10 % over the
  whole fill and by about 20 % within 20 m.
- At 16³, the ground within 20 m needs 2.6 times today's CPU time and holds 90 to 100 % more
  bricks. That is the first ground you see. 8³ needs 1.4 to 1.5 times.
- It is the size the scene already uses. The scene thread takes 8³ pieces in at two thirds of the
  cost of 4³ pieces, and as cheaply as 16³ within the spread.
- It is as wide as one height tile.
- Disk does not push the other way, as long as regions share blocks.

**The weakest point: these figures come from today's CPU generator.** It shares nothing between
neighbour bricks. A new generator, on the graphics card or working by columns, could make a large
piece much cheaper for each brick. That could favour 16³. It need not: the graphics card can take
many small regions in one dispatch (estimated, not tried). Check the size again with that generator.

Two more weak points:

- At the first 20 m, 8³ is still 54 % more work than today. To show near ground as fast as today,
  make the first ring as today's jobs or as 4³ regions, or give the generator more speed.
- The CPU times come from a busy box. The order of 4³, 8³ and 16³ for the whole 100 m is inside the
  spread of the runs.

## What is not measured

- The 4090 PC.
- The scene cost at the coast. The replay needed more than the 8 GiB this session may use, and was
  stopped by the system.
- Radius above 100 m, so levels 4 to 8 rest on few regions.
- Plants: no plant bricks arrived, so their cost and their output are not covered.
- A region job split over several threads.
- The cost of scheduling many small jobs.
- Disk files and reads from a real drive. #576 has the drive figures.

## What part 2 must do

- **Moving while walking and flying:** replay a path. For each size, count the new regions a second,
  the bricks made that are never drawn, and whether near ground waits for a far region. Set how far
  ahead to read.
- **Sending between players:** choose the unit of a message. A region can be checked and dropped by
  itself. Measure bytes a second while two players walk, and the cost of a sample check.
- **Final file layout:** block size, order of regions in a block, index, what is dropped first, and
  the header of a piece (generator version, full or thinned, which player made it).

## The 4090 run

One command. It compares 4³, 8³ and 16³ at the Spawn within 100 m, 3 runs, with the sizes backwards
in the second run. Run it in Git Bash on an idle PC: on Windows the program times with the wall
clock, so other work spoils the figures.

```sh
git fetch origin && git checkout proto/regions-768 && git pull && CARGO_BUILD_JOBS=5 cargo build --release -p client && target/release/client.exe regions-trial --radius-m 100 --runs 3 --sizes 4,8,16
```

**Expected time: about 10 minutes after the build** (estimated from the dev box; allow 20). The build
takes 5 to 10 minutes more. The Windows build of the harness has not been compiled.

Read, for each size: `us a kept brick` against `today`, the `ring 20 m` CPU seconds, and
`same-as-today` (must be 0 differ, 0 missing).

The scene cost on the 4090, if it is wanted, takes about 5 minutes more (estimated):

```sh
target/release/client.exe scene-trial --radius-m 50 --runs 3 --modes today,region4,region8,region16,tree4-all,tree8-all,tree-all
TRIAL_PLACE=coast target/release/client.exe scene-trial --radius-m 50 --runs 1 --modes today,region4,region8,region16,tree8-all,tree-all
```

The coast line loads the planet again for every way, about 3 minutes each on the dev box, and needs
more than 8 GiB of memory.

## What is on the branch

- `client regions-trial`: the harness (`bins/client/src/regions_trial.rs`), with one test.
- The scene trial of #564, merged onto current main, with its trial switches in `render`,
  `brick-store` and the loader.
- `TRIAL_PLACE=coast`: starts the client at the shore. It is read in the game's normal start, so
  this branch must never be merged.
