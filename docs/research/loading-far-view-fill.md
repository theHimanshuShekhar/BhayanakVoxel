# How Voxy and Distant Horizons fill and save the far view (#596)

Read 2026-12-27. Voxy at [`62d5ef5`][vx] (branch `dev`, mod 0.2.21-beta), Distant Horizons (DH) at [`7090010`][dh] and its core at [`fcd9e51`][core] (mod 3.5.1-dev; latest release 3.5.0, 2026-12-23). Labels: **[S]** the source says it, **[C]** my arithmetic, **[I]** my inference. "User report" means one person's claim on an issue tracker, not checked. Nothing was built or run.

Voxy's drawing and upload side is in [voxy-adaptation-plan.md](voxy-adaptation-plan.md). Our disk store research is [loading-disk-store.md](loading-disk-store.md) (#555). Neither is repeated here.

**Licences.** Voxy is closed: its [LICENSE.md][vx-lic] says "All rights reserved. Do not redistribute." DH is open source under the LGPL v3 (both repositories ship the GPL and LGPL texts; the file headers name the LGPL). We take ideas only, never code.

## TL;DR

- **Voxy does not build far terrain at all.** It shows what you have visited or imported. A new world's far view is empty. [S]
- **DH does build it**, and its fast path is close to ours: a "rough surface" generator that makes coarse terrain directly from the world's noise, without making the full chunks. The slower, exact chunk pass follows. [S]
- **Both save everything they make** to a database, compressed with zstd. I found **no size limit and no eviction** in either. Users report 12 GB (DH) and 190 GiB (Voxy). [S, user reports]
- **Staying out of the way is mostly crude:** a thread count (half the logical processors by default in DH, about two thirds of the physical cores in Voxy), optional sleeping between tasks, and a few pause rules. I found no check of battery, heat or frame time in either. [S]
- **Neither publishes how long a radius takes to fill.** The one hard user figure: DH, chunk generation, 17 chunks a second, about 6 h left for a radius of 320 chunks (5 km). [S, user report]
- **For us**, their saving ideas only help a return visit. What could help a first visit is narrower: order, rough-first passes and cheaper stand-ins, and we have a form of most of these already. Our one advantage is that our far data can always be made again, so the disk store may drop writes, evict and fail without harm. [I]

## 1. What they save

| | Voxy | DH |
|---|---|---|
| Unit | A section of 32³ voxels [S] | 64×64 columns, each a list of vertical runs packed in 64 bits (material id, height, bottom, two lights) [S] |
| Levels | 5 (0 to 4) [S] | Any level of one quadtree; 3.5.0 raised the coarsest from 8 to 20 [S] |
| Key | 8 bytes: level, x, y, z [S] | (level, x, z) [S] |
| Database | RocksDB (LMDB, Redis and memory backends also exist) [S] | SQLite, WAL, one file per dimension [S] |
| Format | 8-byte key, 8 bytes of metadata, 32,768 × u16 indices, then a table of 8-byte entries [S] | Blobs for data, generation step per column, compression mode per column, id mapping, edge columns; plus format version, compression mode, checksum, two timestamps and dirty flags [S] |
| Compression | zstd level 1 by default [S] | zstd block by default; LZ4 and LZMA2 readable [S] |
| Where | In the single-player world folder, or `.voxy/saves/<server address>` [S] | In the world's data folder, or `Distant_Horizons_server_data/<server>/<dimension>` [S] |
| Limit, emptying | None found [S] | None found; a single file, shrunk by hand with VACUUM [S] |

Sources: Voxy [SaveLoadSystem3][vx-save], [RocksDBStorageBackend][vx-rocks], [StorageConfigUtil][vx-cfg], [WorldEngine][vx-engine], [VoxyClientInstance][vx-client]. DH [table script][dh-sql], [FullDataPointUtil][dh-point], [Config][dh-config], [ClientOnlySaveStructure][dh-paths], [wiki FAQ][dh-faq], [3.5.0 release notes][dh-rel].

**Versions.** Voxy has a storage version constant that it does not write into the data (a TODO), and no checksum. A section that fails to read is deleted and left as air; a TODO says it should be rebuilt from its children ([SectionSerializationStorage][vx-sss]). DH keeps a format version on every row and upgrades with SQL scripts. One script [deleted every coarse level and rebuilt it from the full ones][dh-0100] to fix a bug; another [marked old full-detail rows to be generated again][dh-0130]. So in DH the coarse levels are treated as something that can be rebuilt. [S]

**Sizes.** DH's authors' figures per compression mode are already quoted in our disk store research. Its default "visually equal" setting, which drops hidden blocks such as ores, is expected to store 0.7 of the exact setting ([Config][dh-config]). [S] Reported totals are in section 6.

## 2. How they fill the far view

### Voxy

- **Visited chunks only.** A chunk is turned into voxels when it loads, when it unloads, and when Sodium first meshes it ([ingest hooks][vx-sodium], [VoxelIngestService][vx-ingest]). [S]
- **Imports:** Minecraft region files or a zip of them, a Bobby cache, or a DH database (its full-detail rows only, nearest first) ([WorldImporter][vx-imp], [DHImporter][vx-dhimp]). [S]
- **Pre-generation is another mod's job.** With Chunky installed, Voxy takes each chunk Chunky generates ([mixin][vx-chunky]). [S]
- **No server side.** The source has a TODO about asking a server; the [request for server streaming][vx-188] is open. [S]
- **Coarse levels come from finer data,** all five in one pass per 16³ chunk section, stopping where nothing changed ([WorldUpdater][vx-upd]). A coarse voxel takes the most opaque of its 8 children ([Mipper][vx-mip]). [S]
- **Order:** level-4 columns (512 m square) inside a ring of 8 km by default are added 40 a frame, in hash-map order, not nearest first ([RenderDistanceTracker][vx-rdt], [RingTracker][vx-ring]). Finer levels are then asked for by what is on screen. [S]

### DH

Two separate settings ([Config][dh-config], [generator plan][dh-plan], [generator mode][dh-mode]): [S]

| Plan | What it does |
|---|---|
| `SURFACE_THEN_CHUNKS` (default) | Rough surface over the whole radius first, then a second pass of real chunks. The second pass can be limited to a share of the radius. |
| `SURFACE_ONLY` | Rough surface only. Advised for weak machines. |
| `CHUNKS_ONLY` | Real chunks only. |
| `DISABLED` | Visited chunks only. |

The chunk pass has its own mode: `PRE_EXISTING_ONLY`, `FEATURES` (default: generated but not written to the world; trees and structures may come out differently) or `INTERNAL_SERVER` (generated and saved like normal play; "may cause server/simulation lag"). The [wiki FAQ][dh-faq] says that even with helper mods "world gen is still quite slow".

**The rough generator** ([DhRoughSurfaceGenerator][dh-rough], first released in 3.3.0, 2026-09-17): [S]

- It makes **any level directly**, sampling at that level's spacing. Real chunks are made at full detail only.
- It finds the height of every second column each way (1 in 4) and averages the rest.
- Real tree generation runs only at the finest level; above it a ready-made canopy is stamped (trees came in 3.5.0). The code comment puts Minecraft's tree generation at about 1 ms a chunk.
- Structures are skipped above level 2, because searching for them would cost more than the terrain.
- Each column records **how far it was made** (surface, rough features, features…), so the later pass knows what to replace.

**Order.** The quadtree collects the missing areas of what it wants to draw and sorts them by distance from the player, or from the point looked at when zoomed ([LodQuadTree][dh-tree]). The queue then takes the smallest *distance divided by detail level*, which favours coarse areas a little, and hands out only as many as there are free workers, so the order stays fresh as the player moves ([WorldGenerationQueue][dh-queue]). [S] Pre-generation (`/dh pregen`) walks a spiral from a chosen point, at full-detail positions ([PregenManager][dh-pregen]). [S]

**Coarse from fine** happens too: a changed row is flagged, and a thread every 250 ms merges children into parents, closest first, stopping where the parent does not change ([FullDataUpdatePropagatorV2][dh-prop]). Coarse generated data is also pushed *down* to empty children so there are no holes. [S]

**Servers.** With DH on the server, it generates for clients and sends the result. Defaults: 20 generation requests a second per client, out to 4096 chunks, within a bandwidth limit ([Config][dh-config]). [S]

## 3. Keeping out of the game's way

| | Voxy | DH |
|---|---|---|
| Threads | Physical cores ÷ 1.5. When sharing Sodium's chunk builders, their number is taken off its own, and their idle threads run Voxy jobs after their own work. [S] | Presets: 10, 25, 50 (default), 75 or 100 % of logical processors. [S] |
| Priority | Java priority 3 (normal is 5) [S] | 5 (normal) by default; a [request for a priority setting][dh-1181] was closed [S] |
| Duty cycle | None found | A run-time ratio: a worker sleeps after a task. 0.5 in the "minimal impact" preset. [S] |
| Back-pressure | If more than 5,000 sections wait to be saved, the producer saves some itself. Imports pause while 1,200 or more wait. [S] | Generation and updates pause if more than 1,000 chunks wait to be converted. [S] |
| Pauses | None found | Camera faster than 20 blocks a second; server thread unhealthy (both on by default, both optional). [S] |

Sources: Voxy [VoxyClientInstance][vx-client], [VoxyConfig][vx-conf], [UnifiedServiceThreadPool][vx-pool], [MultiThreadPrioritySemaphore][vx-sem], [SectionSavingService][vx-saving], [VoxyInstance][vx-inst]. DH [ThreadPresetConfigEventHandler][dh-presets], [RateLimitedThreadPoolExecutor][dh-rate], [ThreadPoolUtil][dh-pools], [Config][dh-config].

DH's database setting is the one place its authors give figures for disk load, at full throughput ([Config][dh-config]): `FULL` about 2k saves a second at about 70 % disk use; `NORMAL` (default since 3.3.0) about 14k at 40 %; `OFF` about 16k at 6 %, risking corruption on power loss. [S]

**What users report** (all one-person reports):

| Trouble | Report |
|---|---|
| Disk busy | DH 2.4: flying left thousands of chunk updates queued, disk near 100 %, minutes to sharpen ([#1199][dh-1199]) |
| CPU after quitting | DH 3.3.3 server: about 10 cores for over 25 minutes after everyone left, rereading rows ([#1362][dh-1362]) |
| Memory | DH 3.3.4 server, 2 vCPU: heap from 620 MB to 3.67 GB in an hour, then constant collections ([#1365][dh-1365]) |
| Freezes, stutter | Voxy: 20 to 30 s freeze on changing dimension ([#162][vx-162]); a 2 to 3 s stop every minute or two with shaders, garbage collection suspected ([#566][vx-566]) |

The DH FAQ's answer to stutter is more Java memory (6 to 16 GB) and another garbage collector. I found no report about heat.

## 4. Refreshing a far area after an edit

- **Voxy** overwrites. A change that removes a block on a 16-block section border re-ingests that section at once ([MixinClientLevel][vx-edit]); other changes arrive when the chunk is meshed again or unloads. All five levels are updated together. An area you are not near is never refreshed, and nothing detects that it is stale. [S, the last sentence I]
- **DH** keeps a hash of each chunk's blocks and biomes and skips unchanged ones ([ChunkUpdateQueueManager][dh-chunkq]). A change is written, flagged, and merged upwards as above. A DH server pushes live updates within 256 chunks, and on joining or loading, the client sends its copy's timestamp and gets the area only if the server's is newer ([request handler][dh-sync]). [S]

Both compare against finished chunks, because those are their source of truth.

## 5. While data is missing

- **Voxy:** the parent stays drawn until all the wanted children have meshes ([NodeManager][vx-node]). A section never ingested reads as air, so nothing is drawn there. [S]
- **DH:** parents load first; a child waits until its parent can be drawn, and a parent is kept while a child lacks terrain that can still be generated ([LodQuadTree][dh-tree]). Since 3.0.0 saved data "initially load[s] at a lower quality" and sharpens over time ([release notes][dh-rel]). [S]
- **The change to finer data:** DH's dithered fade is between Minecraft's own chunks and its far terrain. I found no fade between two far levels in either. [S]

## 6. Times and sizes

I found **no measured fill time by the authors of either mod**, and no size by radius.

| Figure | Setup | Kind |
|---|---|---|
| 17 chunks/s, "ETA 6h 19m" at radius 26.6 of 320 chunks | DH 2.4.5, Minecraft 1.21.1, `/dh pregen`, before the rough generator; hardware not given ([#1214][dh-1214]) | User report (a log line) |
| "2 hours" for the default radius (256 chunks) | DH 2.4.5, 1.20.1; CPU not given ([#1209][dh-1209]) | User report |
| 12 GB database, one dimension, generated to "550 block radius" (I read that as chunks) | DH, a large modpack, 2025-03 ([#981][dh-981]) | User report |
| Almost 3 GB of server cache after mapping "a large area" | DH 2.0.0a, 2023 ([#592][dh-592]) | User report, old |
| 190 GiB of far data beside a 185 GiB world, zstd level 8 | Voxy; radius not given ([#423][vx-423]) | User report |

My arithmetic [C]: a 256-chunk radius (4.1 km) is a circle of about 206,000 chunks; at 17 a second that is 3.4 h. Voxy's default ring (8 km radius) is about four times that area, and only exists once visited or imported.

## 7. What is different for us

- Their far data comes from **finished Minecraft chunks**. Making one is slow and a client may not be able to make it at all, so saving is essential and freshness must be checked against the server. [I]
- Ours comes from **a generator every client has, bit-identical** (ADR 0003), which makes coarse bricks directly (ADR 0002). The disk store is only a speed cache. It may skip a write, evict anything or lose a file, and the ground is made again. Nothing about unedited ground has to travel between players. [I]
- DH's direct coarse path is a **second generator** that only approximates the first. Ours is one set of rules per level, and our two-pass coarse Plant levels already end bit-for-bit as one pass (ADR 0002, #431). [S for our ADR, I for the comparison]

## Ideas

| Idea | Helps first visit | Helps return | Fits us | Why |
|---|---|---|---|---|
| Save what was made, keyed by level and position, zstd (both) | No | Yes | Yes | #555 already proposes it, with our keys. |
| Treat a bad or old entry as missing and rebuild it (Voxy deletes; DH scripts) | No | Yes | Yes, simply | We can always regenerate. |
| Size limit with oldest removed (neither has one) | No | Yes | Keep ours | Their reported 12 GB and 190 GiB show what happens without. |
| On return, read coarse first, then sharpen (DH 3.0.0) | No | Yes | Yes | Our loader order is already coarsest-first when far too coarse; a store should be read in the same order. |
| Make coarse levels directly (DH rough) | Yes | No | Already have | ADR 0002. |
| Sample 1 column in 4 and average, at coarse levels (DH) | Yes | No | Maybe | Cuts noise work, but it changes the ground (a generator version) and can differ more between levels, which shows as popping. Not measured. |
| Find the surface first and skip what is plainly air or buried (from DH's height map) | Yes | No | Maybe | 83 % of our bricks are air and 76 % of jobs keep nothing (#551). A cheap surface bound could skip them, but cliffs and caves mean it must be a proven bound, not a guess. Our idea, prompted by theirs. [I] |
| Rough first, exact later, over the whole view (DH's two passes) | Yes | No | Only if the end result is identical | We do this for Plants at levels 7 and 8. More levels means some work done twice. |
| Cheaper stand-ins for far detail (canopy, no structures) | Yes | No | Mostly have | ADR 0002's coverage bands, smallest-first dropping and canopy tint. |
| Order by distance ÷ level; hand out only as much as there are free workers (DH) | Yes | No | Small gain at most | Our order is finer already. The short in-flight list matters for background work: a view job must never wait behind it. |
| Aim the order at where the player looks or zooms (DH) | Yes | No | Yes | Cheap; matters for any zoom view. |
| Background building as a spiral round a point (DH pregen) | No | Yes | Yes, for #597 | Simple and resumable: a ring number says how far it got. |
| Duty cycle and presets (DH) | No | No (comfort) | Maybe | A simple lever for heat and battery. We size from the machine already. |
| Pause on fast camera, backlog, or an unhealthy game (DH) | No | No (comfort) | Yes | Spare-time-only already covers backlog. Speed and frame time are extra signals. |
| Low thread priority (Voxy) | No | No (comfort) | Yes, as an extra | Cheap. It is only a hint to the operating system. |
| Never let saving block making; drop writes when the disk is slow (contrast with Voxy's "save it yourself") | Yes (no harm to it) | Partly | Yes | A lost cache write costs us only a later regeneration. |
| Flag the edited area and merge upwards, stopping when nothing changes (both) | No | No (edits) | Yes, for Edits | ADR 0002 already propagates Edits up every level; the stop-early rule and doing it in the background are the useful parts. |
| Parent stays until all children are ready (both) | Yes | Yes | Already have | ADR 0004. |

## Where in the source

The files are linked above; these are the functions the findings come from.

| What | File, function |
|---|---|
| Voxy's storage stack and record | `StorageConfigUtil.createDefaultSerializer`, `SaveLoadSystem3.serialize`, `SectionSerializationStorage.loadSection` |
| Voxy's coarse levels | `WorldUpdater.insertUpdate`, `Mipper.mip` |
| Voxy's threads and import throttle | `VoxyClientInstance.updateDedicatedThreads`, `ServiceManager.runAJob0` (picks jobs by weight), the `savingServiceRateLimiter` field in `VoxyInstance` |
| DH's pause rules | `ThreadPoolUtil.worldGenThreadsCanRun`, `updatePropagatorThreadsCanRun` |
| DH's order | `LodQuadTree.startQueuedRetrievalTasks`, `WorldGenerationQueue.tryStartNextWorldGenTask` |
| DH's rough and direct coarse generation | `DhRoughSurfaceGenerator.generateSurface`, `DhWorldGenerator.getLargestDataDetailLevel`, `GeneratedFullDataSourceProvider.getRequiredWorldGenStep` |

## Open questions for "Decide how the game builds ground in the background" (#597)

1. **"Around the player":** finer levels in a ring that fades with distance (DH limits its second pass to a share of the radius), or places likely to be visited (the way ahead, Home, what a zoom looks at)?
2. **Rough first:** is showing a simpler far view that later changes acceptable, for more levels than the two that do it now?
3. **What stops it:** view jobs waiting only, or also frame time, camera speed, battery and temperature? Neither mod checks the last two that I could find, so there is nothing to copy.
4. **A player setting:** off, or presets like DH's (how many threads, how hard)?
5. **Slow disk or full limit:** drop writes and carry on, or stop background building? (What it builds is only useful if it reaches disk or memory.)
6. **What goes first when the limit is full:** plain oldest, or keep the areas near Home longer?

## Not found, not measured

- No fill time or size-by-radius measured by either mod's authors; no user report with named hardware.
- No size limit or eviction in either; I searched the storage code, not every file.
- No battery, heat or frame-time check. No report about heat.
- No fade between two far levels.
- No compression ratio or size per area for Voxy from its author.
- DH issue comments need a login, so only issue descriptions were read.
- I did not measure either mod, or how much of our generation a surface-first test would save.

[vx]: https://github.com/MCRcortex/voxy/tree/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b
[vx-lic]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/LICENSE.md
[vx-save]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/SaveLoadSystem3.java
[vx-rocks]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/config/storage/rocksdb/RocksDBStorageBackend.java
[vx-cfg]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/StorageConfigUtil.java
[vx-engine]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/WorldEngine.java
[vx-client]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/VoxyClientInstance.java
[vx-sss]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/config/section/SectionSerializationStorage.java
[vx-sodium]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/mixin/sodium/MixinRenderSectionManager.java
[vx-ingest]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/service/VoxelIngestService.java
[vx-imp]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/commonImpl/importers/WorldImporter.java
[vx-dhimp]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/commonImpl/importers/DHImporter.java
[vx-chunky]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/commonImpl/mixin/chunky/MixinFabricWorld.java
[vx-upd]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/WorldUpdater.java
[vx-mip]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/other/Mipper.java
[vx-rdt]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/core/rendering/RenderDistanceTracker.java
[vx-ring]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/core/util/RingTracker.java
[vx-conf]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/config/VoxyConfig.java
[vx-pool]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/thread/UnifiedServiceThreadPool.java
[vx-sem]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/thread/MultiThreadPrioritySemaphore.java
[vx-saving]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/common/world/service/SectionSavingService.java
[vx-inst]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/commonImpl/VoxyInstance.java
[vx-edit]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/mixin/minecraft/MixinClientLevel.java
[vx-node]: https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main/java/me/cortex/voxy/client/core/rendering/hierachical/NodeManager.java
[vx-162]: https://github.com/MCRcortex/voxy/issues/162
[vx-188]: https://github.com/MCRcortex/voxy/issues/188
[vx-423]: https://github.com/MCRcortex/voxy/issues/423
[vx-566]: https://github.com/MCRcortex/voxy/issues/566
[dh]: https://gitlab.com/distant-horizons-team/distant-horizons/-/tree/70900104e88b4858b3f6eb3af80e8c5a91132f16
[core]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/tree/fcd9e51f64bed36ca036e41b5345f71cc7683669
[dh-sql]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/resources/sqlScripts/0020-sqlite-createFullDataSourceV2Tables.sql
[dh-0100]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/resources/sqlScripts/0100-sqlite-deleteLowDetailDataForRegen.sql
[dh-0130]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/resources/sqlScripts/0130-sqlite-regenerateOldLods.sql
[dh-point]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/util/FullDataPointUtil.java
[dh-config]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/config/Config.java
[dh-paths]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/file/structure/ClientOnlySaveStructure.java
[dh-plan]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/api/src/main/java/com/seibel/distanthorizons/api/enums/worldGeneration/EDhApiGeneratorPlan.java
[dh-mode]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/api/src/main/java/com/seibel/distanthorizons/api/enums/worldGeneration/EDhApiDistantGeneratorMode.java
[dh-tree]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/render/QuadTree/LodQuadTree.java
[dh-queue]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/generation/queues/WorldGenerationQueue.java
[dh-pregen]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/generation/PregenManager.java
[dh-prop]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/file/fullDatafile/V2/FullDataUpdatePropagatorV2.java
[dh-presets]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/config/eventHandlers/presets/ThreadPresetConfigEventHandler.java
[dh-rate]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/util/threading/RateLimitedThreadPoolExecutor.java
[dh-pools]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/util/threading/ThreadPoolUtil.java
[dh-chunkq]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/api/internal/chunkUpdating/ChunkUpdateQueueManager.java
[dh-sync]: https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main/java/com/seibel/distanthorizons/core/multiplayer/server/FullDataSourceRequestHandler.java
[dh-rough]: https://gitlab.com/distant-horizons-team/distant-horizons/-/blob/70900104e88b4858b3f6eb3af80e8c5a91132f16/common/src/main/java/com/seibel/distanthorizons/common/wrappers/worldGeneration/DhRoughSurfaceGenerator.java
[dh-faq]: https://gitlab.com/distant-horizons-team/distant-horizons/-/wikis/1-user-guide/1-frequently-asked-questions/2-problems-and-solutions/Problems-and-Solutions
[dh-rel]: https://modrinth.com/mod/distanthorizons/changelog
[dh-592]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/592
[dh-981]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/981
[dh-1181]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1181
[dh-1199]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1199
[dh-1209]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1209
[dh-1214]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1214
[dh-1362]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1362
[dh-1365]: https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1365
