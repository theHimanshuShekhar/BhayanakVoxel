# How PlanetSmith loads, shows and saves its Planet

2026-12-28, for ticket #633 on the map #551. PlanetSmith is made by Incandescent Games in Unity and is not released yet.

Facts come from the developer's own videos, read as YouTube's automatic captions, and from the Steam page. Times in brackets are places in the video. **"Calculated"** marks our own arithmetic. The videos span 2024 to 2026 and the game changed between them, so each fact has a date.

## Short answer

- **Far view:** five levels of detail. The last is a simple coloured skin over the whole Planet that is always drawn, so there is never a hole, only coarser ground.
- **Generation:** on the player's machine, with a cheaper, simplified generator for the far levels. The far ground is corrected when the real chunks are generated later.
- **Saving:** whole areas, not just the changes, compressed with gzip. 270 MB became about 1 MB in 2024.
- **Return visits:** the area is read from disk if a file exists, and generated if not.
- **Scale:** its blocks are 1 m and its Planet has about 1/1,200 of our surface. Its ideas carry over; its speeds and sizes do not.

## The far view (video of 2026-12-09)

Source: [Infinite Draw Distance on a Planet Made of Hexagons](https://www.youtube.com/watch?v=nq_bgU5cJmM).

| Level | What it holds | Hands over at ("high" setting) |
|---|---|---|
| 0 | Every block, full mesh | not stated |
| 1 | Every 1 m block, simpler shape, faces joined | about 460 m |
| 2 | 4 m blocks | just under 1.9 km |
| 3 | 16 m blocks | about 7.5 km |
| 4 | One point per chunk with a height and a colour, no blocks | everything beyond |

(Levels: [5:52] to [7:12], [8:36] to [11:25]. Distances: [15:00] to [16:03].)

- A level hands over when its blocks shrink to a set size on a 1080p screen: 2 pixels on high, about 6 on low, 3.5 on mid, 0.75 on best [15:00] to [16:03].
- The skin is always drawn, a little below the real chunks and without writing depth, so real chunks always cover it [7:32] to [8:14].
- Small gaps still show where two levels meet, and switches are visible on low [16:24] to [17:06].
- Before this, chunks appeared inside the draw distance and were reused when far away, with a hard edge to the world seen from the air [1:59] to [2:39].

## Generating the ground

- **On the player's computer, while playing.** This is said of the levels of detail [5:31]. World generation runs as processor jobs on worker threads ([Stopping multithreading traffic jams](https://www.youtube.com/watch?v=T1YBB2xZSIk), 2025-08-12, [3:30], [8:22]).
- **Speed:** about 5,000 chunks a second, so a Planet of 400,000 chunks takes well over a minute at full detail [13:56]. In 2025 it was "around 1 second for 1 billion blocks" (traffic jams, [8:43]).
- **A cheaper generator for the far levels.** Levels 2 and 3 first needed the full chunk. Now a simplified generator makes them directly, and level 3 of the whole Planet takes under a second. When the real chunk is made later, it corrects the far levels [13:36] to [14:40].
- **Half the threads only.** Generation was put on half of the threads and cut into pieces 32 times smaller, so that urgent per-frame work never waits behind it (traffic jams, [8:43] to [9:26]). Before that, frame rate collapsed on machines below a certain speed.
- **2D first, 3D only near the surface.** 3D noise is calculated about 20 blocks above and below the 2D height ([I Rebuilt My Game's Planets From Scratch](https://www.youtube.com/watch?v=23L0Sfk1aus), 2025-12-16, [7:22]).
- **The GPU** culls and draws from large shared buffers ([Custom GPU-Driven Rendering Pipeline](https://www.youtube.com/watch?v=LzivS_KzffY), 2026-09-21, [4:22] to [9:30]). Nothing says it generates ground.

## Memory

- Each chunk part of 16×16×16 blocks holds a list of its block types and a small index per block. Empty parts store nothing; parts of one type store one value ([Storing Planets In RAM Efficiently](https://www.youtube.com/watch?v=zt8alb9vA6s), 2025-09-22, [2:24] to [4:33]). The developer gives a cut of about 91% ([5 Years](https://www.youtube.com/watch?v=-QL42dGHsmY), 2026-03-31, [38:20]).
- A whole Planet at full detail would still take over 30 GB of RAM (draw distance video, [11:47]).
- So level 2 keeps its own array of 64 blocks, about 1% extra, and level 3 is the first entry of the type list. Far chunks load only those [12:09] to [13:36].

## Saving

Source: [Saving Worlds, Episode 9](https://www.youtube.com/watch?v=lUcDWMNpBCg), 2024-05-15. This is the only description found of the save files, and it is older than the memory change.

- **Whole ground, not changes only.** Saving only changes and generating the rest again was "slower than saving the entire world to disk and loading the world directly", with only a small gain in size, because the data compresses so well [1:03] to [1:44].
- **One file per zone** of 32×32 chunks, 512 blocks each way: 134 million blocks, 270 MB in memory [2:04] to [2:47].
- **gzip brings it to about 1 MB** [4:52] to [5:34]. That is about 270 to 1 (calculated).
- **Written in the background:** the zone is copied, compressed on another thread and written. If it changes meanwhile, it is queued again [4:52] to [5:13].
- **Coming back:** a chunk asks for its zone. If there is a file it is loaded; if not, the chunk is generated [5:34] to [5:57].
- **The new far levels are in the saved format too** (draw distance video, [13:36]).
- Calculated: a Planet of 400,000 chunks is about 390 zones, so roughly 400 MB if all of it were saved in the 2024 form. The [Steam page](https://store.steampowered.com/app/2539340/PlanetSmith/) asks for 4 GB of storage, 10 GB recommended.

## Scale beside ours

| | PlanetSmith | Ours |
|---|---|---|
| Block | 1 m | 5 cm |
| Blocks in one cubic metre | 1 | 8,000 |
| Surface | about 100 km² (calculated: 400,000 chunks of 16×16 m; the press kit says 100 km²) | about 126,000 km² (100 km radius) |
| Whole Planet at full detail in memory | over 30 GB | not possible |
| Levels | 4 of blocks and chunks, plus a skin | 18, all real Voxels |

270 to 1 does not carry over. It starts from 2 bytes for every block including air, and we already store no air and pack the rest. Ours is measured in #632.

## What fits us

1. **Coarse cover for the whole Planet, always there.** We have this already: the always-resident coarse copy (the Guard).
2. **Handing over by size on screen.** We have this already, and stricter: one Voxel to one pixel when slow.
3. **A cheaper rough far view first, corrected later.** Same idea as Distant Horizons. It would get the far view up sooner. For us the rough version must be replaced by the exact one, and must never be saved or used for collision, because ADR 0003 needs the same ground on every machine.
4. **Storing the far levels beside the fine ones on disk,** so that a return visit reads the far view without touching fine ground. Worth including in the disk store trial (#576).
5. **Small pieces of work and room kept for frame work.** We cut work small already. A fixed half of the threads goes against our rule on fixed caps; the need behind it is the same as `bulk_threads()`.

**What does not fit:** saving whole areas as the real save. Its reason is that loading beats generating, which is true for us too, but at our scale it only makes sense as a throwaway cache with a size limit. Edits stay the real save (ADR 0010).

## Not known

- In what order ground is built while flying fast, and what happens when flight outruns it.
- Whether ground you only visited is written to disk, or only zones you changed. The video says saving happens when a player changes a block, but does not rule out the other.
- Whether files are still one zone each with gzip, and their size today.
- Whether a multiplayer server sends the ground or each player generates it.
- Whether saved ground has a size limit or is ever removed.
