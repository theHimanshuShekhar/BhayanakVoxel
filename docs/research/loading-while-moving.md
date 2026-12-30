# Loading while moving: Minecraft, Voxy, Distant Horizons, and us

Date: 2026-12-28. For issue #631; feeds #597.

**Versions and commits read**
- Minecraft Java Edition 26.4.1 (released 2026-12-17) is the latest [release listed](https://minecraft.wiki/w/Java_Edition_version_history). Wiki pages were read today; mappings are Yarn 1.21.11+build.4, an older version.
- Voxy `62d5ef5` (2026-12-25). Distant Horizons (DH) `7090010`, core `fcd9e51` (2026-12-27).
- Project `origin/main` `9904ae8`; research branches `far-view-fill` `63e568e`, `disk-store` `41218e6`, `time-budget` `54b4ba4`.

**Labels:** [S] source, [C] my arithmetic, [I] inference, "user report" one person's claim. "Wiki" is the Minecraft Wiki (second best), "mappings" is Fabric Yarn. I used no official Mojang documentation. A block is 1 m.

## TL;DR

- Minecraft keeps every chunk in view distance loaded by "tickets". The client tells the server how fast it can take chunks, and the server waits for its answers.
- All three keep what they made: Minecraft in region files, the mods in their own databases. I found no automatic removal or size limit.
- Generation is the usual wall. At one published vanilla rate (42 chunks/s, 16 threads), new ground is outrun above about 27 blocks/s at view distance 12 and about 10 at 32. [C]
- DH pauses generation above 20 blocks/s. It does not pause reading or building the far view.
- Voxy makes no terrain. Flying over new ground shows nothing beyond Minecraft's own range; over visited ground it shows coarse areas first, then finer ones.
- Disk compresses well: earlier research shows DH's data at 0.45 of raw size with LZ4 and 0.26 with zstd.
- We already do most of what is worth copying. The new idea for #597 is to stop background building while the player moves fast or the save queue is deep, judged on an average speed.
- Our newest measured scene-thread rate (7,000–15,000 bricks/s) may be under what 10 blocks/s of flight needs. This is not measured directly. [I]

## 1. Minecraft itself

**Tickets and load levels** (wiki, [Chunk](https://minecraft.wiki/w/Chunk)) [S]
- Every chunk in render distance gets a "player loading" ticket at level 31, removed when the chunk leaves that range.
- A chunk's level rises by 1 per chunk away from a ticket. Up to 31 entities tick; 32 ticks blocks; 33 is a border; 34 and up is not accessible, though generation still happens there. Above 44 it unloads.
- Simulation distance is separate and controls what ticks. Server defaults for [view and simulation distance](https://minecraft.wiki/w/Server.properties) are both 10 chunks.

**Generation steps** (wiki, [World generation](https://minecraft.wiki/w/World_generation)) [S]: `empty`, `structure_starts`, `structure_references`, `biomes`, `terrain`, `features`, `initialize_light`, `light`, `spawn`, `full`. Only `full` chunks are playable. Older versions split `terrain` into noise, surface and carvers [I].

**Order and throttling while moving**
- Since 1.20.2, chunks are sent in batches sized to the connection, and [only within the client's render distance](https://minecraft.wiki/w/Java_Edition_1.20.2) (wiki) [S].
- The client times each batch and asks for `25 / (ms per chunk)` chunks a tick, averaged over 15 batches. The server waits for acknowledgement, allowing up to 10 unacknowledged batches after the first (wiki, [protocol](https://minecraft.wiki/w/Java_Edition_protocol/Packets)) [S].
- The sender's batch builder takes the player's chunk position (mappings, [ChunkDataSender](https://maven.fabricmc.net/docs/yarn-1.21.11+build.4/net/minecraft/server/network/ChunkDataSender.html)) [S]. So it probably sends nearest first [I]. I did not confirm this.
- Paper, a popular server fork, [caps each player by default](https://docs.papermc.io/paper/reference/global-configuration/) at 100 chunk loads/s and 75 sends/s; chunk reads get one thread [S].

**Unloading and saving**
- Chunks unload when their tickets end (wiki) [S].
- New terrain is written even if nobody changes it. A Paper developer says it "has to be saved either way", and that Paper currently rewrites even unchanged loaded chunks on unload ([Paper PR 14498](https://github.com/PaperMC/Paper/pull/14498), open, about Paper) [S]. Vanilla is very likely the same for new chunks [I].

**Disk and memory format** (wiki)
- [Region files](https://minecraft.wiki/w/Region_file_format): 32×32 chunks each, 4 KiB sectors, an 8 KiB header of positions and timestamps. Very large chunks (over 255 sectors) go to their own file. [S]
- Compression: zlib by default; gzip, none and LZ4 (added in 24w04a) also exist. The server setting `region-file-compression` offers `deflate`, `lz4`, `none`. [S]
- [Chunk data](https://minecraft.wiki/w/Chunk_format): each 16³ section has a palette of its block states and packed indices, at least 4 bits each. A section with one state stores no indices. [S]

**Removal:** I found no automatic removal of unvisited or unedited chunks. Players use third-party tools such as [MCA Selector](https://mcaselector.com/) or [Thanos](https://github.com/aternosorg/thanos), some of which pick chunks by how long players spent there [S for the tools; I for "vanilla never removes"].

**Bytes a chunk:** no official figure. A [size calculator](https://onlinemo.de/world) uses 9.82 KiB per overworld chunk (26.1.2) without saying how it was measured. Guides quote far higher values. One sector (4 KiB) is the floor.

## 2. Speeds and new chunks a second

A square of view distance `VD` is `2·VD+1` chunks wide. Moving straight, new chunks a second ≈ width × speed / 16. So VD 12: speed × 25/16 = ×1.5625. VD 32: speed × 65/16 = ×4.0625. [C] Diagonal movement meets up to 1.41 times more. [C]

Speeds are from the wiki's [Transportation](https://minecraft.wiki/w/Transportation) page [S]; the rates are [C].

| Movement | blocks/s | new chunks/s, VD 12 | new chunks/s, VD 32 |
|---|---|---|---|
| Walk | 4.317 | 6.7 | 17.5 |
| Sprint | 5.612 | 8.8 | 22.8 |
| Creative flight | 11 | 17 | 45 |
| Creative sprint flight | 22 | 34 | 89 |
| Elytra glide, level | 30 | 47 | 122 |
| Elytra with rockets | 33.5 | 52 | 136 |
| Spectator, maximum | 43.6 | 68 | 177 |
| Spectator, sprint | 87.1 | 136 | 354 |

**Published generation rates**

[C2ME's own benchmark](https://modrinth.com/mod/c2me-fabric) [S]: Xeon Platinum 8558P limited to 3.2 GHz, Minecraft 26.2 with the Terratonic and Terralith terrain packs (heavier than vanilla terrain). Chunks a second:

| Threads | Vanilla | Paper | C2ME |
|---|---|---|---|
| 1 | 13.2 | 12.8 | 29 |
| 2 | 20 | 24 | 55 |
| 16 | 42 | 142 | 459 |
| 96 | 42 | 167 | 1382 |

DH: 17 chunks/s ([user report](https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1214), DH 2.4.5, Minecraft 1.21.1, hardware not given). Chunky's [wiki](https://github.com/pop4959/Chunky/wiki/Pregeneration) gives no typical rate.

**When is generation outrun?** Speed limit = rate × 16 / width. [C]

| Rate | VD 12 | VD 32 |
|---|---|---|
| 20/s (vanilla, 2 threads) | 13 blocks/s | 5 |
| 42/s (vanilla, 16 threads) | 27 | 10 |
| 142/s (Paper, 16 threads) | 91 | 35 |

This ignores the extra margin of half-built chunks that generation needs, so real limits are lower [I]. Paper's 75/s send cap alone is exceeded by sprint flight at VD 32, even on ground already generated [C].

**What the player sees:** missing chunks are not there, so the world ends early [I]. A [Mojang bug report](https://bugs.mojang.com/browse/MC/issues/MC-90026) describes elytra flight desyncing when flying into unloaded chunks (user report; I read it only through a search summary).

## 3. The mods in fast flight

### Distant Horizons

**Speed measurement** [S] ([ClientApi](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/api/internal/ClientApi.java)): camera distance over time, sampled at least 50 ms apart, averaged over 40 samples, so a window of 2 s or more [C].

**The pause** [S] ([ThreadPoolUtil](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/util/threading/ThreadPoolUtil.java))
- Above 20 blocks/s (their rocket speed of 30, minus 10) two thread pools stop starting tasks: world generation and the "update propagator", which copies data between detail levels. It is optional and on by default.
- Not paused by speed: file IO, the render loader (which has raised priority), turning chunks into far-view data, and network compression.
- A paused pool is checked again every 1,000 ms and resumes once the average is at or under 20.
- So sprint flight and elytra pause generation; ordinary creative flight does not [C].
- Generation also stops if more than 1,000 chunks wait to be converted, or the server is unhealthy.

**Work now behind the player** [S] ([WorldGenerationQueue](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/generation/queues/WorldGenerationQueue.java), [LodQuadTree](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/render/QuadTree/LodQuadTree.java))
- Waiting tasks stay in a set. Each start picks the closest to the current position, with distance divided by detail level, so coarse areas win.
- Tasks whose area leaves the view tree are cancelled.
- Only about one task per thread (plus one) is committed, so the order can change until the last moment.

**Draw set** [S]: the tree re-centres on the player. Parents load first and stay drawn until all their children can draw. Above 10 blocks/s DH also lets the far view come closer to the camera, gradually, to cover chunks Minecraft has not loaded ([RenderUtil](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/util/RenderUtil.java)). Where no level has data, nothing is drawn [I].

**What you see** [I]
- (a) New ground above 20 blocks/s: no new far terrain from generation. Ahead stays coarse or empty until you slow down. Chunks Minecraft itself loads are still converted.
- (b) Visited ground: it loads from disk as you fly, coarse first. The speed pause does not stop this.

A [user report](https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1199) describes thousands of queued updates, a busy disk and minutes to sharpen after flying.

### Voxy

**Taking in chunks** [S] ([VoxelIngestService](https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/service/VoxelIngestService.java), [Sodium hook](https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/mixin/sodium/MixinRenderSectionManager.java))
- Chunks are queued when they load, unload, or are added to or removed from the renderer.
- Only sections that already have light data are taken.
- The queue has no size limit and I saw no dropping by distance. So a briefly loaded chunk is still converted later [I].
- Past 5,000 sections waiting to be saved, the thread adding work [saves some itself](https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/service/SectionSavingService.java).

**Moving the far view** [S] ([RenderDistanceTracker](https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/core/rendering/RenderDistanceTracker.java), [traverser](https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/core/rendering/hierachical/HierarchicalOcclusionTraverser.java))
- The ring of 512 m columns moves only after the player has gone more than 128 blocks. It adds or removes at most 40 columns a frame.
- A jump of more than the radius plus one column replaces the whole ring.
- The GPU asks for finer data only for what is on screen: at most 50 requests a frame, fewer as the mesh backlog nears 4,000.
- The [mesh queue](https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/core/rendering/building/RenderGenerationService.java) orders by level and retry count, not distance, and a TODO says removing queued tasks is not implemented.

**What you see**
- (a) New ground: only Minecraft's own chunks; never-seen areas read as air ([earlier research](loading-far-view-fill.md)) [S]. Chunks you pass near are recorded for later.
- (b) Visited ground: coarse columns appear, then finer detail for what you look at [I].

## 4. Return visits

| | Minecraft | DH | Voxy |
|---|---|---|---|
| Reads | Region files | SQLite | RocksDB |
| Threads | IO threads (Paper: one by default) | IO and render loader pools | Its worker pool |
| Coarse first | No levels | Yes | Yes |
| Made again | Meshes on the client [I] | Draw buffers [I] | Meshes [I] |
| Published timing | None found | None found | None found |

The mods' storage facts come from the earlier research and are [S] there. Saved Minecraft chunks skip generation, but still count against load and send limits [I].

**Compression** ([disk-store research](loading-disk-store.md)): DH's published sizes are none 1.00, LZ4 0.45, zstd 0.26, LZMA2 0.21. Our own bricks have not been measured. None of the three has a size limit that I found; user reports mention a 12 GB DH database and 190 GiB of Voxy data.

## 5. Us

**Speeds** [S]: walk 4.5 and run 7 (`crates/sim/movement.toml:9-10`), fly 10 (`:59`), boost 50 (`:60`).

**The same arithmetic for bricks** [C]. A level-L brick is 0.4·2^L m. Its band reaches about 103·2^L m at rest. The band's leading edge meets 2 × radius × speed / brick area new ground bricks a second, about 1,288·v/2^L. Summed over levels that is about 2,575·v. It assumes one brick thick ground, so cliffs and Plants add to it.

| Movement | m/s | New ground bricks/s |
|---|---|---|
| Walk | 4.5 | about 12,000 |
| Run | 7 | about 18,000 |
| Fly | 10 | about 26,000 |
| Boost, speed-scaled | 50 | about 17,000 |

The boost row uses ADR 0009's coarser bands: 3 levels for levels 0–4 (`crates/render/src/lod.rs:312-320`) and 1.5 beyond. At full detail it would be about 129,000.

**Measured rates** [S]
- Flight at 2 m and 50 m/s on the 4090: about 30,000 generated and 27,000 taken in a second, with 28 and 36 missed frames (`docs/measurements.md:471`). After a later fix, about 25,600 taken in and no missed frames (`:658`).
- Full detail at 50 m/s was estimated at 1.07–1.29 million bricks/s against about 150,000 generated on eight cores (`docs/adr/0009-speed-scaled-lod.md:7`). That counted the shell, not just new ground.
- Newest (`docs/research/loading-time-budget.md:104-105`): about 135,000 generated/s standing; the scene thread takes 7,000–15,000/s. While walking a small circle neither was the limit (`:184`).
- The sim's ground keeps up with boost flight (49.9 m/s, `docs/perf/resource-audit.md:73`).

So generation is not the first wall at our speeds. The scene thread may be, above walking pace on new ground [I]. Those rates come from a cold fill, not a straight run, walk or flight on current terrain.

**Ideas**

| Idea | Verdict | Reason |
|---|---|---|
| Re-pick nearest and coarse first; cancel what left range (DH) | Already have | The queue re-sorts after 3.2 m; unwanted jobs are dropped (`bins/client/src/loader.rs` top comment) |
| Keep the parent drawn until children are ready (both) | Already have | Coarse fallback and Guard (ADR 0004) |
| Load ahead of travel | Already have | Looks 1 s and 2 s ahead (`bins/client/src/scene_worker.rs:275-279`). I saw no velocity lead in the parts of DH or Voxy I read |
| Coarser detail when fast | Already have | ADR 0009, which is gentler than a hard pause |
| Pace intake by measured time per item (Minecraft) | Copy for #597 | Sizes background work to the machine, not a constant |
| Pause optional work above an average speed (DH) | Copy, background only | The average avoids flicking on and off. Never pause the view's own loading |
| Pause when the save queue is deep or the frame is unhealthy (DH) | Copy | Prevents the backlog in the user report |
| Save unchanged generated ground (all three) | Copy, with a size limit | Our ground is deterministic, so any saved piece can be deleted and made again |
| Unbounded queues; no removal of stale mesh tasks (Voxy) | Avoid | Memory and time spent on places already left |
| No disk limit | Avoid | Reported stores reach tens to hundreds of GB |

**For #597** [I]: background order could be (1) the rest of the current view, coarse first; (2) ground ahead of travel; (3) around the player and known places. Run it only when the foreground queue is near empty, average speed is low, the save queue is short and frames are on time. Stop on a low disk limit.

## Not found, not measured

- Official confirmation of vanilla's chunk send order, autosave interval, or in-memory chunk layout.
- An official or measured bytes-per-chunk figure.
- A vanilla generation rate on ordinary terrain with named hardware.
- What vanilla draws when outrun; my description is inference.
- Return-visit timings for any of the three.
- Why DH chose 20 blocks/s beyond its code comment.
- Our loading rates at walk, run or fly speed on current terrain; and compression ratios on our own bricks.
- Web pages were read through a summarising fetch tool, so wiki wording is paraphrased. Neither mod was run.

## Links

- Minecraft Wiki: [versions](https://minecraft.wiki/w/Java_Edition_version_history), [Chunk](https://minecraft.wiki/w/Chunk), [World generation](https://minecraft.wiki/w/World_generation), [Chunk format](https://minecraft.wiki/w/Chunk_format), [Region file format](https://minecraft.wiki/w/Region_file_format), [server.properties](https://minecraft.wiki/w/Server.properties), [protocol](https://minecraft.wiki/w/Java_Edition_protocol/Packets), [1.20.2](https://minecraft.wiki/w/Java_Edition_1.20.2), [Transportation](https://minecraft.wiki/w/Transportation)
- [Yarn ChunkDataSender](https://maven.fabricmc.net/docs/yarn-1.21.11+build.4/net/minecraft/server/network/ChunkDataSender.html), [Paper configuration](https://docs.papermc.io/paper/reference/global-configuration/), [Paper PR 14498](https://github.com/PaperMC/Paper/pull/14498), [C2ME](https://modrinth.com/mod/c2me-fabric), [Chunky wiki](https://github.com/pop4959/Chunky/wiki/Pregeneration)
- [Size calculator](https://onlinemo.de/world), [MCA Selector](https://mcaselector.com/), [Thanos](https://github.com/aternosorg/thanos), [MC-90026](https://bugs.mojang.com/browse/MC/issues/MC-90026)
- DH: [issue 1199](https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1199), [issue 1214](https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1214); source links are inline in section 3
- Project research: [far view fill](loading-far-view-fill.md), [disk store](loading-disk-store.md)
