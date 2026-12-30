# Prior art: loading, generating and saving a very large voxel world at speed

Date: 2026-12-28. Issue #634.

Labels: [S] source code or project docs, [P] paper, [C] my arithmetic, [I] my inference. Engine names mean the commits in the link list.

## TL;DR

- **NEW, empty work:** 76% of our jobs keep nothing (#551). Luanti drops occluded blocks before generating them [S]. Bonsai puts nodes whose siblings have geometry first [S].
- **NEW, revisits:** FarPlaneTwo keeps tiles zstd-compressed even in RAM [S]. A compressed RAM tier for evicted Bricks is worth measuring [I].
- **NEW, speed:** Luanti narrows its view cone as speed rises and adds a cone along the motion [S]. Unreal can sort cells by velocity [S].
- **NEW, deadlines:** Insomniac turned flight speed into a load deadline per tile, then split tiles into "needed now" and "later" [S].
- **NEW, disk hygiene:** limit the pending-write backlog (C2ME), and keep an in-RAM index of stored keys so a miss never touches disk (godot_voxel) [S].
- **NEW, size:** coding each voxel from its neighbours gets chunks to 43% of zlib [S], and label volumes to 0.9–2.8% of raw, where 8³ palette blocks reach 3.7–13.6% [P].
- **It costs CPU.** At the published speed, one of our Bricks would take about 15 µs to decode [C]. That suits cold storage or the network better than the load path [I].
- **None of the engines code I read shows a long-range motion predictor** [I]. Our 1 s and 2 s prefetch (ADR 0004) is already further ahead.

## 1. Open-source engines

### Order, cancelling, limits

| Engine (licence) | What loads first while moving | Stale work and limits |
|---|---|---|
| Luanti (LGPL-2.1) | Expanding shells around the player's position, shifted one MapBlock along velocity. The cone is `fov / (1 + dot(view, velocity)/300)`, plus a narrow cone along the motion. Occluded blocks are skipped before load or generation | Scan restarts when the centre block changes or the view turns. Per-player queue 150; the emerge queue is FIFO [S] |
| godot_voxel (MIT) | Coarser LOD first, then nearest to any viewer. No view or velocity term found | Jobs carry cancellation tokens and are dropped beyond a distance [S] |
| Veloren (GPL-3.0) | Client asks for at most 12 chunks at once, 2 per tick | A chunk leaving all view distances sets a flag that the generator polls while running [S] |
| Cubic Chunks (MIT) | Lists bucketed by distance, one bucket re-sorted per tick | At most 784 cubes and 50 ms of generation per tick [S] |
| Terasology (Apache-2.0) | Distance from the player's region centre | Cancels chunks that stop being relevant [S] |
| C2ME (mostly LGPL-3.0) | Priority follows the game's chunk level, updated in place | No velocity term found [S] |
| Bonsai (WTFPL) | Nodes outside the frustum are pushed back. Each sibling with geometry pulls a node forward | [S] |
| FarPlaneTwo (MIT) | Load before update, then by level. Has a separate rough generator | No velocity term found [S] |
| Chunky (GPL-3.0), a pre-generator | Selectable patterns, including region by region | Fixed number in flight; skips chunks already generated [S] |

Luanti's source comments that speed narrows the cone by at most about 50–60% [S]. This trades side coverage for reach ahead. With our path tracer, the sides still matter for light and turns, so use it to order work, not to drop it [I].

Cancelling inside a running job (Veloren, godot_voxel) pays only if single jobs are long [I]. ADR 0004 already drops unwanted work when a worker reaches it.

### What is saved, and when it is removed

| Engine | Saved | Removed | Format |
|---|---|---|---|
| Luanti | Generated blocks. Unloaded from server RAM after 29 s; client keeps up to 9,300 blocks or 600 s | — | zstd, database row per block (already in loading-disk-store.md) [S] |
| Veloren | Only changed blocks; recently unloaded ones in an LRU | LRU limit of 64,000,000 blocks | Network terrain goes as DEFLATE or PNG-like images, some lossy [S] |
| godot_voxel | Edited blocks by default (already in loading-disk-store.md) | — | LZ4 or zstd; optional in-RAM set of the keys present per LOD [S] |
| Bobby (LGPL-3.0) | Chunks the server sent, on the client | Unload delayed 60 s. Deleting old regions by last access exists but is off by default | Region files [S] |
| Nvidium (LGPL-3.0) | Meshes on the GPU only; keeps regions past view distance | 2,048 MB geometry setting | [S] |
| FarPlaneTwo | Tiles for all levels. Edits mark parents dirty up every level | — | RocksDB with zstd; also compressed in RAM [S] |
| C2ME | — | Soft and hard limits on pending chunk writes; over the limit, writes are forced | [S] |
| Terasology | Chunks | — | gzip protobuf, optionally grouped in zip files [S] |

### Newer small projects

- **Cubiquity** (public domain per its README): an editable SVDAG with per-voxel materials. It says to avoid generating on the fly while the camera moves. Its headline that a sub-cm Quake level fits on a floppy gives no method [S].
- **Voxelot** (MIT): claims 500 million voxels in about 50 MB [S], about 0.8 bits per voxel [C]. The data is not described.

## 2. Papers

| Work | Ratio or speed | Data | Small pieces? Editable? |
|---|---|---|---|
| Piochowiak & Dachsbacher, *Fast Compressed Segmentation Volumes*, TVCG 2023 (code CC BY-NC 4.0) | 0.9–2.8% of raw with 64³ bricks, 1.5–3 GB/s to compress on a Ryzen 7 5800X; about 10 GB/s GPU decode [P] | Integer label volumes: cells, fibres, mouse cortex | Per brick, and to a chosen LOD. Editing not offered |
| Molenaar & Eisemann, *Transform-Aware SVDAGs*, 2025 | Shares more subtrees using child permutations and translations. I read only an abstract summary, so no numbers [P] | Binary voxel scenes | Geometry only |

The first paper matters most here. Each node says "same as my parent", "same as my neighbour along x, y or z", "reuse an earlier palette entry" or "new label". A stop bit ends uniform subtrees. Entropy coding with one set of frequency tables for the whole data set keeps bricks independent [P].

Against other methods on the same data [P]:

| Data | gzip (128³) | 8³ palette blocks (Neuroglancer) | This method |
|---|---|---|---|
| Cells | 7.2% | 13.6% | 2.8% |
| Fibres | 2.5% | 4.0% | 0.9% |
| Cortex (subvolume) | 3.1% | 3.7% | 1.6% |

Smaller bricks compress worse, because neighbours are not referenced across brick edges. With 16³ bricks, the figures are 3.6%, 1.7% and 1.9% [P]. An 8³ Brick coded alone would likely lose more, so group Bricks before coding [I].

The DAG basics, HashDAG editing, attribute compression and Aokana are already in voxel-data-structures.md.

## 3. Developers' own talks, posts and docs

### Marvel's Spider-Man (Insomniac, GDC 2019, preliminary slide export) [S]

- Top speed 32 m/s, 128 m tiles, about 3×3 loaded. That means 3–5 new tiles per 128 m, so under 0.8 s per tile.
- "Only really need the regions ahead" when steering straight; after a sharp turn there is time to load the rest. That gives 3 tiles per 128 m, or 1.33 s each.
- "Always be streaming": use all the bandwidth all the time, load some parts up front and spread out the rest. Some detail loads only when the disk is otherwise idle.
- Decompression is a thread of its own that is not tied to frames.

For us, the same sum per level gives a measurable deadline: new cells per second at a given speed, against cells built per second [I].

### Horizon Zero Dawn (Guerrilla slides, copy on a third-party host) [S]

- Rings of tiles: 9 full, 9 medium, 9 low, and 12 very low that are always loaded.
- Separate outer and inner hulls: one hints "load", one hints "activate".
- Pack files stay open with their directory in memory. Files are ordered along streaming dependencies for mostly linear reads.

For our disk store, write records in the order the loader will ask for them: coarse first, then by neighbourhood [I].

### Unreal Engine 5 World Partition (docs) [S]

- A streaming source has a computed velocity and a flag to use it when sorting cells. A console variable weights the angle to the source's facing.
- At most 4 cells load at once by default.
- An extra source can be placed at a teleport target to preload it.

### Teardown multiplayer (Voxagon blog, 2026-03-13) [S]

- It sends deterministic edit commands, not voxels. A full scene is commonly 30–50 MB or more.
- A late joiner replays the commands, which can take a while. The buffer is capped, and late joining is disabled when it fills.

We already save Edit operations (ADR 0003). The lesson is that replay cost grows without limit, so bake heavily edited regions into stored Bricks from time to time [I].

### No Man's Sky (GDC 2017)

I read only the Vault overview: voxel generation, then polygons, then population, built continuously [S]. It gave nothing on priority or saving.

## 4. Lossless ideas for our Brick

### Measured on Minecraft chunks: shulker

Five vanilla worlds; each tested with a prior trained on the other four [S]:

| Method | Mean bytes per chunk | Against zlib |
|---|---:|---:|
| zlib 6 (vanilla) | 3,848 | 100% |
| zstd 19 with trained dictionary | 3,434 | 89% |
| Basic neighbour contexts, no prior | 2,426 | 63% |
| Plus prior, richer contexts, tables | 2,111 | 55% |
| Plus neighbour candidates | 1,667 | 43% |

- It encodes and decodes at about 33 million blocks per second on one thread [S].
- **Change coding:** between two real backups, 50.8% of chunks were identical. Changed chunks averaged 92 changed blocks and cost 65 B as a delta against 1,455 B coded whole. One synthetic edit cost 8 B [S].
- No licence file, so ideas only.

For us [C]: 512 voxels at 33 million per second is about 15 µs per Brick. The near load is 11.85 million Bricks, 17% kept (#551), so about 2 million kept Bricks and about 31 thread-seconds, or about 2 s on 16 free threads. That is too much beside a 5 s target. Our layout and data differ, so measure before relying on this.

### AnvilPacker (MIT)

Context modelling with arithmetic coding. On a vanilla 1.16.5 world: 112.4 MB of files, 77.2 MB with LZMA2, 18.9 MB with AnvilPacker. Decode took 22 s against 3 s [S]. Read the ratio with care: the input is probably already deflated inside, and the tool can also drop lighting and heightmaps [I].

### What fits a Brick

| Idea | Evidence | Note for us |
|---|---|---|
| "Same as neighbour or parent" operations, stop bit for uniform parts | [P], above | Works on the mask and the materials alike. Decodes per group of Bricks |
| Shared entropy tables trained once | [P], [S] | Keeps each record independent |
| Delta against a good predictor | 65 B vs 1,455 B [S] | For us the predictor would be the generator, for Edited Bricks. No published ratio found for generator-based prediction |
| Predict from the coarser Brick | The paper does this inside a brick [P] | Our levels are generated directly (ADR 0002), so the coarser one is only a guess. It must exist at decode time [I] |
| Trained zstd dictionary | Only 89% of zlib even at level 19 [S] | Expect little |
| Run lengths along the height | No measurement found | Measure in #632 |

## Ideas for us

| Idea | Source | Helps | Fits? | Why |
|---|---|---|---|---|
| Order jobs by "parent or sibling has surface" | Bonsai | First visit | Yes | Changes order only, so output stays identical. Attacks the 76% empty jobs |
| Defer Bricks that cannot be seen | Luanti | First visit | Partly | Defer, do not skip: path-traced light and shadows need off-screen ground |
| Narrow the priority cone with speed, add a motion cone | Luanti | First visit | Yes | Small change next to the view-cone order |
| Sort key includes velocity; re-sort one bucket at a time | Unreal, Cubic Chunks | First visit | Yes | Keeps the order fresh without a full sort |
| Deadline per level from speed and cell size | Spider-Man | First visit | Yes | Says what speed each level can sustain |
| Compressed RAM tier for evicted Bricks | FarPlaneTwo | Return | Yes, measure | Size it from `machine::profile()`; needs a floor and a ceiling |
| In-RAM index of stored keys | godot_voxel | First and return | Yes | A miss costs no disk read |
| Bounded write queue | C2ME | Flying | Yes | Ours is only a cache, so drop writes instead of forcing them [I] |
| Records on disk in load order | Horizon | Return | Yes | Turns loads into mostly linear reads |
| Neighbour-context coder | shulker, CSV paper | Size | Cold data or network | Too slow for the hot path without proof |
| Delta of Edited Bricks against generated ground | shulker | Size | Possibly | Needs the generator run on load; compare with plain Edit operations |

## Not found

- A 2010–2026 paper that measures camera-motion prefetch for voxel worlds. I searched briefly, not exhaustively.
- A measured lossless result for run lengths along the height, or for prediction from a terrain generator.
- A developer source on streaming or save size from Enshrouded, Valheim, 7 Days to Die, Space Engineers, Star Citizen or Outer Wilds. Searches surfaced mostly third-party pages.
- Dreams: Media Molecule's slide host did not resolve.
- Microsoft Flight Simulator: the disk cache's eviction rule. I opened no developer statement.
- Not examined: Voxel Plugin, newer planet-scale projects beyond those above, and Octo beyond what loading-cpu-techniques.md has.

## Links

Engines, at the commit read:

- [Luanti 81b84b8](https://github.com/luanti-org/luanti/blob/81b84b8e8a5e17c09e56dbb14dd3090b2a87f2ba/src/server/clientiface.cpp) (2026-12-27)
- [godot_voxel 920d9e2](https://github.com/Zylann/godot_voxel/tree/920d9e2c43e1c1d50cd25a8db51c9ce635ef6f8e) (2026-12-27)
- [Veloren ec255cd](https://gitlab.com/veloren/veloren/-/tree/ec255cd99bd4d96eba0db1d450196ac7d5a8566e) (2026-12-25)
- [Cubic Chunks f002581](https://github.com/OpenCubicChunks/CubicChunks/tree/f002581b58cbba7d27ad2d9f84e9bec6d353ceca) (2026-12-25)
- [C2ME f8ff377](https://github.com/RelativityMC/C2ME-fabric/tree/f8ff37722bbf33b8b1f29347c15b2d0835b08561) (2026-12-22)
- [Terasology 75fbe9e](https://github.com/MovingBlocks/Terasology/tree/75fbe9e5c283686e29913332e8b1c88186e69f5a) (2026-12-20)
- [Bobby 9651962](https://github.com/Johni0702/bobby/tree/9651962f1623043aaf1d8c6201304c4428e676bf) (2026-12-12)
- [Nvidium f2028b2](https://github.com/MCRcortex/nvidium/tree/f2028b2ba9a5dc95d69e73a9eaeadcb447367d7d) (2024-08-20)
- [Bonsai 024c70b](https://github.com/scallyw4g/bonsai/blob/024c70b6b5460d1e67b67f70ec2c62413c77b77f/src/engine/world.cpp) (2026-11-30)
- [FarPlaneTwo 58308ae](https://github.com/PorkStudios/FarPlaneTwo/tree/58308ae30f19b532b5ab4a5dcbde92c1d4c5d0cd) (2026-02-19)
- [Chunky 91637c3](https://github.com/pop4959/Chunky) (2026-12-18)
- [Cubiquity cf5125c](https://github.com/DavidWilliams81/cubiquity) (2026-07-17)
- [Voxelot a769a94](https://github.com/Roenbaeck/voxelot) (2026-10-04)
- [shulker 2a8e883](https://github.com/jt31415/shulker) (2026-11-27)
- [AnvilPacker ac5253c](https://github.com/Rafiuth/AnvilPacker) (2021-09-04)

Papers:

- [Fast Compressed Segmentation Volumes](https://arxiv.org/pdf/2308.16619)
- [Transform-Aware SVDAGs](https://doi.org/10.1145/3728301), abstract via [Semantic Scholar](https://api.semanticscholar.org/graph/v1/paper/DOI:10.1145/3728301?fields=title,abstract,year)

Talks, posts and docs:

- [Spider-Man technical postmortem, preliminary slides](https://www.dropbox.com/s/cngcqlvb8zoqxq5/ElanRuskin_gdc2019_marvels_spider-man_preliminaryexport.pdf?dl=0)
- [Streaming the World of Horizon Zero Dawn](https://d3d3g8mu99pzk9.cloudfront.net/AstridHuntjens/Streaming%20the%20world%20of%20Horizon%20Zero%20Dawn.pdf)
- [Unreal World Partition](https://dev.epicgames.com/documentation/en-us/unreal-engine/world-partition-in-unreal-engine) and [streaming source API, 5.9](https://dev.epicgames.com/documentation/unreal-engine/API/Runtime/Engine/FWorldPartitionStreamingSource?lang=en-US) (proprietary)
- [Teardown multiplayer](https://blog.voxagon.se/2026/03/13/teardown-multiplayer.html)
- [No Man's Sky, GDC Vault overview](https://www.gdcvault.com/play/1024265/Continuous_World_Generation_in__No_Man_s_Sky_)
