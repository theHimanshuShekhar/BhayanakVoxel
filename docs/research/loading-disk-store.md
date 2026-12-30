# Keeping finished ground on disk (#555)

Research for the loading map (#551). Read on 2026-12-25. No builds, no benchmarks and no drive tests
were run. Labels: **[S]** stated by the linked source or read in the repo, **[C]** calculated here
(the sum is shown), **[I]** inferred.

## Answer

- **Store what the generator returns, one record per loader job** (one Unit: the up to 8 children of
  a brick), including the jobs that kept nothing. It is a memo of a pure function, so **Edits never
  invalidate it**: the diverged brick still wins over the generator's answer, cached or not. Write
  only what the generator returned, never what the store holds. **[I]**
- **Group records into blocks of about 1 MB, by level and place, and append the blocks to segment
  files.** Never one file per job, and never one synchronous small read per job. **[I]**
- **Compress each block with LZ4** and try zstd level 1 against it. Ratio and speed on our bricks
  are not measured. **[I]**
- **Evict the oldest segment whole** (delete one file). Checksum every block, never `fsync`, drop
  what does not verify. **[I]**
- **Key it on everything that changes the generator's answer**: seed, radius, the world map's
  `build_key`, `GENERATOR_VERSION`, the store's format version, and the machine-sized settings
  (plant levels, ground cover density, water reach). Delete stores with other keys. **[I]**
- **Drive speed.** At about 180 B a kept brick: NVMe 41 M bricks/s, SATA SSD 3.1 M, hard disk
  1.2 M, if read in order. One 4 KB read per job, one at a time: 26 k, 15 k and 92 bricks/s. **[C]**
- **Against generating** (16-thread PC: about 16 k to 47 k jobs/s): reading in blocks wins on every
  drive, provided enough of each block is wanted. Reading a job at a time does not: it is about level
  on an SSD and hopeless on a hard disk. **[C]**

## What it means for us

- It does nothing for the **first** load of a place. It is for returning: a second launch at the same
  spot, or walking back. How often that happens is not known.
- A revisit of the near 200 m is about **390 MB** uncompressed, so a 4 GB store holds about ten such
  neighbourhoods. **[C]**
- **A small gain for before the showcase:** store the **Guard**. It is the same wherever the camera
  is, it was 45 MiB and 274 k bricks at a 320 km radius
  ([ADR 0004](../adr/0004-residency-360-shell.md)), its build was 8.4 s of the full load on the
  4090 PC, and reading 49 MiB takes 0.01 s on NVMe and 0.3 s on a hard disk. **[C]** One file, no
  eviction. Its size at the current default radius has not been measured.
- **The full store is a larger change**, so after the showcase by the map's own rule. It also wants
  to come after the terrain waves and the one world change, each of which empties it.
- With bricks coming from disk, the next limit is taking them into the scene. It is not measured.
- [ADR 0002](../adr/0002-brick-store-all-voxel-lod.md) says only bricks touched by Edits are
  persisted. A disposable cache needs a line there.

## Evidence

### How others keep voxel ground

| Who | Unit and container | Compression | Notes |
|---|---|---|---|
| Minecraft Java ([region files](https://minecraft.wiki/w/Region_file_format)) | chunks in region files of 4 KiB sectors, with a 1024-entry location table | per chunk: zlib (default), gzip, none or LZ4 (added in 24w04a) | an oversized chunk goes to its own file; inside a chunk, [palette and packed indices](https://minecraft.wiki/w/Chunk_format), and a one-state section stores no indices |
| Luanti ([world format](https://github.com/luanti-org/luanti/blob/master/doc/world_format.md)) | one SQLite table, one row per MapBlock | the whole block, zstd since format 29 (zlib before) | |
| godot_voxel ([streams](https://github.com/Zylann/godot_voxel/blob/master/doc/source/streams.md), [region format](https://github.com/Zylann/godot_voxel/blob/master/doc/source/specs/region_format_v3.md)) | SQLite (called the most featured) or sector-based region files | | saves only edited blocks by default; can be told to save every generated block when the generator is costly |
| Voxy, a far-view mod ([default config](https://github.com/MCRcortex/voxy/blob/1db539c05e/src/main/java/me/cortex/voxy/common/StorageConfigUtil.java)) | one value per section in RocksDB | zstd level 1 | a section that does not deserialise is [deleted](https://github.com/MCRcortex/voxy/blob/1db539c05e/src/main/java/me/cortex/voxy/common/config/section/SectionSerializationStorage.java) |
| Distant Horizons ([compression modes](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/raw/main/api/src/main/java/com/seibel/distanthorizons/api/enums/config/EDhApiDataCompressionMode.java)) | one object per LOD column block | LZ4, zstd or LZMA2 | table below |

Distant Horizons' own figures, which its source calls examples for rough comparison only **[S]**:

| Mode | read ms | write ms | size |
|---|---|---|---|
| none | 6.09 | 6.01 | 1.00 |
| LZ4 | 3.25 | 5.99 | 0.45 |
| zstd (block) | 2.10 | 4.90 | 0.26 |
| LZMA2 | 13.29 | 70.95 | 0.21 |

Compressed reads were faster than raw ones because less was read. LZMA2 is said to make the whole
computer stutter.

### Our data

- A Brick is a 512-bit occupancy mask, a palette of `u16` Material IDs and packed indices for set
  Voxels only, at 1 to 16 bits; air and solid bricks are flags with no heap
  (`crates/brick-store/src/brick.rs`). This is already a compact form; more run-length coding by hand
  is not worth trying before a general codec has been measured. **[I]** There is no serialised form of
  a Brick yet.
- Size: the Guard is 44.8 MiB / 274,488 = **171 B** a brick (187 B with handles), and the scene is
  178.5 B a drawn brick (`crates/prefetch-sim/src/report.rs`). **180 B** is used below. **[C]** The
  mix of levels changes it.
- A load to "near 200 m complete" built 11.85 M bricks and kept 17%; 83% were air; 76% of jobs kept
  nothing (#551, from #544).
- From the #544 replay: 1.73 M jobs, 2.02 M bricks kept. So 1.17 kept bricks a job over all jobs,
  and 2.02 M / (24% × 1.73 M) = **4.9** a job that kept any. **[C]**
- Record size: 0.24 × 4.9 × 180 B + about 16 B of header and answers ≈ **230 B** a job on average.
  Near 200 m: 2.02 M × 180 B + 1.73 M × 16 B ≈ 364 + 28 = **390 MB**. **[C]** The 16 B is a guess at
  a layout, not a measurement. Water entries (4 B each) are not counted.

What a record must hold, from `Arrival::Children` (`bins/client/src/loader.rs`): the bricks and their
solid flags, the water entries, the list of bricks still owed a plant pass, and `ChildAnswers`. An
empty job's record is only those answers, so keeping all 76% costs about 1.31 M × 16 B = 21 MB.
**[C]** How much **time** the empty jobs take is not measured. The nearest figure: `air_below` and
`solid_below` were 197 and 78 of 635 worker-seconds on the dev box
([resource audit, #544](../perf/resource-audit.md)).

Plant jobs cost far more than ground jobs (10.5 against 2.1 ms in the same section, times inflated by
load), so the finished brick, after its plant pass, is the most valuable thing to keep per byte. **[I]**

### Compression

[lzbench](https://github.com/inikep/lzbench), one thread of an EPYC 9555P, Silesia corpus **[S]**:

| Codec | compress MB/s | decompress MB/s | compressed size |
|---|---|---|---|
| LZ4 1.10 | 550 | 3,832 | 47.6% |
| LZ4 HC -9 | 32 | 3,703 | 36.8% |
| zstd 1.5.7 -1 | 411 | 1,351 | 34.5% |
| zstd -8 | 62 | 1,301 | 28.2% |
| zlib -6 | 27 | 314 | 32.2% |

- [zstd's README](https://github.com/facebook/zstd): small inputs compress badly, and a trained
  dictionary helps a lot at about 1 KB. Our records average a few hundred bytes, so compress blocks,
  not records. **[I]**
- [lz4_flex](https://github.com/PSeitz/lz4_flex) is LZ4 in safe Rust; its README reports 548 MiB/s
  compress and 5,045 MiB/s decompress on 10 MB of English text (EPYC 9R45).
- Decompressing one 230 B record: 0.06 µs at LZ4's speed, 0.17 µs at zstd -1's, against 300 to
  900 µs to generate the job. **[C]** Either is free. Building the `Brick` allocations from the bytes
  is the CPU cost that is left, and it is not measured.
- Saving on the writing side matters more than it looks: 390 MB at 550 MB/s is 0.7 s of one thread.
  **[C]**

**None of these ratios is for our bricks.** Occupancy masks and palette indices may compress far
better or worse than text.

### GPU decompression: not for this

- [`VK_EXT_memory_decompression`](https://docs.vulkan.org/spec/latest/chapters/memory_decompression.html)
  ([proposal](https://docs.vulkan.org/features/latest/features/proposals/VK_EXT_memory_decompression.html))
  is a multi-vendor Vulkan extension for GDeflate. Driver support was not established, and whether
  `wgpu` 30 exposes it was not checked (assume not). **[I]**
- [DirectStorage 1.4](https://devblogs.microsoft.com/directx/directstorage-1-4-and-the-game-asset-conditioning-library-1-2-are-now-available/)
  adds Zstd on CPU and GPU, falling back to the CPU on some GPUs. It is a Direct3D API; we are Vulkan
  only ([ADR 0001](../adr/0001-custom-engine-rust-wgpu.md)).
- Our bricks go to the CPU's Brick store whatever happens, and CPU decompression is already free by
  the sum above. **[I]**

### Drives, and how many bricks a second

Vendor best cases **[S]**:

| Drive | sequential read | 4 KB random read, one at a time | deep queue |
|---|---|---|---|
| NVMe, [Samsung 990 PRO](https://download.semiconductor.samsung.com/resources/data-sheet/Samsung_NVMe_SSD_990_PRO_Datasheet_Rev.1.0_10129514072296.pdf) | 7,450 MB/s | 22 k IOPS | about 1.2 M+ IOPS |
| SATA, [Samsung 870 EVO](https://download.semiconductor.samsung.com/resources/data-sheet/Samsung_SSD_870_EVO_Data_Sheet_Rev1.1_230509.pdf) | 560 MB/s | 13 k IOPS | 98 k IOPS |
| Hard disk, [Seagate BarraCuda](https://www.seagate.com/www-content/product-content/barracuda-fam/barracuda-new/en-us/docs/100804187g.pdf) (ST1000DM010 and others) | 210 MB/s outer, 156 average | 8.5 ms seek + 4.16 ms latency | |

The 870 EVO figures are from a search summary of the sheet (its text did not extract). The drive in
the 4090 PC was not looked at.

**Read in order**, bandwidth / 180 B **[C]**: NVMe 41 M bricks/s; SATA 3.1 M; hard disk 1.17 M
(outer), 0.87 M (average).

**One 4 KB read per job, one at a time [C]**: jobs/s is the IOPS (hard disk: 1 / 12.66 ms = 79), and
bricks/s is that × 1.17: NVMe 26 k, SATA 15 k, hard disk 92.

**Generating [C]**, at the ticket's 0.3 to 0.9 ms a job and `machine::loader_workers()` = threads − 2:

| Machine | workers | jobs/s | kept bricks/s (× 1.17) | all bricks built/s (× 6.85) |
|---|---|---|---|---|
| 16 threads | 14 | 15.6 k to 47 k | 18 k to 55 k | 107 k to 320 k |
| 4 threads | 2 | 2.2 k to 6.7 k | 2.6 k to 7.8 k | 15 k to 46 k |

The low-end row assumes the same time per job, which a slower CPU will not reach.

**Block reads [C]**, time = seek and latency (or 1 / IOPS) + size / bandwidth, jobs a block =
size / 230 B, one reader, every record in the block wanted, the hard disk at its 156 MB/s average:

| Block | NVMe jobs/s | SATA jobs/s | hard disk jobs/s |
|---|---|---|---|
| 64 KiB | 5.3 M | 1.5 M | 22 k |
| 256 KiB | 14 M | 2.1 M | 80 k |
| 1 MiB | 24 M | 2.3 M | 235 k |

**When reading beats generating.** If a share f of each block is wanted, divide by 1/f. On the hard
disk with 16 threads generating, reading wins when f × 80 k > 15.6 k to 47 k (256 KiB: f above 20% to
59%) or f × 235 k (1 MiB: f above 7% to 20%). On an SSD it wins at any f above a few percent. **[C]**
So on an SSD the block size hardly matters, and on a hard disk it must be large and well clustered.

**The whole near 200 m, 390 MB [C]**, against 37 to 111 s to generate its 1.73 M jobs on 16 threads:

| Layout | NVMe | SATA | hard disk |
|---|---|---|---|
| one contiguous run | 0.05 s | 0.7 s | 1.9 to 2.5 s |
| scattered 256 KiB blocks | 0.1 s | 0.8 s | 21 s |
| scattered 1 MiB blocks | 0.1 s | 0.7 s | 7 s |
| scattered 4 MiB blocks | 0.1 s | 0.7 s | 3.7 s |

These assume an empty OS cache. A second read in the same session usually comes from memory
([Windows file caching](https://learn.microsoft.com/en-us/windows/win32/fileio/file-caching)).

### Layout for millions of small items

- One file per job is out. [SQLite's measurement](https://sqlite.org/fasterthanfs.html) (2017,
  10 KB blobs): separate files took about 20% more space, reads on Windows 10 were several times
  slower than from one database, and antivirus software slowed direct file writes by an order of
  magnitude.
- Embedded stores, random reads on a Ryzen 9950X3D, from [redb's README](https://github.com/cberner/redb)
  (keys/s, 1 thread / 16 threads): LMDB 1.59 M / 23.9 M, redb 1.18 M / 13.7 M, RocksDB 423 k / n.r.,
  SQLite 370 k / 2.72 M. These are far above what we need, and are probably reads from memory. **[I]**
- **Once records are grouped into blocks there are only thousands of items** (4 GB / 256 KiB ≈ 15 k),
  so the choice of container matters little. **[C]**

| Choice | For | Against |
|---|---|---|
| **Own segment files** (recommended) **[I]** | eviction is deleting a file; no free-space handling; no new dependency; `world_map/cache.rs` is the pattern | our own index and checks |
| SQLite, block as blob, its own database beside `world.db` | `rusqlite` comes with the save ticket (#62); crash handling done | deleting rows [does not shrink the file](https://sqlite.org/pragma.html#pragma_auto_vacuum) without vacuum, which does not defragment |
| LMDB, redb, RocksDB | fast, proven | a new dependency for a disposable cache |

Index in memory by block, not by job: 4 GB of 230 B records is about 17 M jobs, about 400 MB of index
at 24 B each, against about 400 KB for 15 k blocks. **[C]** The low-end profile cannot afford the
first.

**The hard part is clustering.** Jobs finish in the loader's order (coarse to fine, near first), not
by place. The writer has to gather records per region and level and write a block when it is full or
old, which costs a bounded write buffer. **[I]** Measure how much of a block is wanted on a replayed
walk before fixing the block and region sizes.

### Reading and writing on Windows and Linux

- Ordinary positional reads of whole blocks:
  [`read_at`](https://doc.rust-lang.org/std/os/unix/fs/trait.FileExt.html) on Linux,
  [`seek_read`](https://doc.rust-lang.org/std/os/windows/fs/trait.FileExt.html) on Windows (which
  moves the file cursor). With a few hundred 1 MiB reads for the near 200 m, io_uring and
  overlapped I/O are not needed. **[I]**
- Not memory mapping for a store that is appended to and deleted from. The world map's mapping is one
  fixed file, a different case. **[I]**
- One reader thread and one low-priority writer, off the frame and scene threads. A block not in yet
  means generate; never wait. Buffers sized from `machine::profile()` with a floor and a ceiling.
  Time the reads and stop using the store if it is slower than generating (a bad or busy drive),
  since `machine` knows nothing of drive type. **[I]**
- Cache hits must not change the result: test that generated and read-back bricks are equal, and
  that the store hash is the same cold, warm, and at 1, 4 and all threads (ADR 0003). Turn the store
  off in benches, goldens and determinism runs. **[I]**

### Safe writes

- Application-level crash consistency depends on file system behaviour that varies, and
  [widely used programs have got it wrong](https://www.usenix.org/conference/osdi14/technical-sessions/presentation/pillai).
  A cache does not need durability, only **detection**: append a block with a header (magic, key,
  length, checksum), never `fsync`, verify on read, drop what fails. **[I]**
- If SQLite is used, WAL with `synchronous=NORMAL` is
  [safe from corruption](https://sqlite.org/pragma.html#pragma_synchronous); `OFF` can corrupt on
  power loss, which for a disposable database means delete and start again.
- The world map cache already writes to a temporary file and renames it, and verifies a checksum
  (`crates/planet-gen/src/world_map/cache.rs`). Do the same for the Guard file.
- Lock the store so that two running games do not append to it. **[I]**

### Size limit and eviction

- RocksDB's [FIFO compaction](https://github.com/facebook/rocksdb/wiki/FIFO-compaction-style) deletes
  the oldest table file once the total passes a limit: the map's "oldest removed first", at almost no
  cost.
- Oldest **written** can throw out home. A read from one of the oldest segments can append the block
  again, which is the idea of [S3-FIFO](https://s3fifo.com/) (objects used again are kept in a main
  queue). **[I]** Add it only if a replay shows it is needed.
- Segments of 16 to 64 MiB would make the limit fine-grained enough for "a few GB". **[I]**
- Delete stores with other keys first.

### When to throw it away

| Change | Effect |
|---|---|
| `GENERATOR_VERSION`, seed, radius, map `build_key` | whole store, as for the world map cache |
| record layout or loader meaning (`ChildAnswers`, water entries) | whole store, by its own format version |
| plant levels (`Planet::plant_levels_for`), ground cover density (`cover_density_for`) | they differ by machine and change bricks ([ADR 0003](../adr/0003-client-generated-terrain-edit-ops.md), amended by #504): in the key |
| water reach (`with_water_reach`, a setting the player can cycle) | no Voxel changes, but it changes what the loader makes: in the key |
| a player Edit | **nothing**: the store holds only the generator's answer; diverged bricks come from the world database over it |

A generator change that someone forgets to number would serve stale ground. `build_key` catches changes
to the map, not to the bricks. Adding a hash of the generator's source, or of a few probe bricks, to
the key during development would cover it. **[I]**

The Edit rule rests on the cache sitting **where the generator is called**, and on every path that
takes the diverged brick over a generated one doing the same for a cached one. The save ticket (#62)
is not built, so this is a constraint on it. **[I]**

## Not found, not measured

- Compression ratio and speed on our bricks, and the real bytes per kept brick by level.
- The time empty jobs take, which decides how much an "empty answers only" store would give.
- Cold-read speed on the 4090 PC or on a hard disk.
- How fast the scene takes bricks in when they cost nothing to make.
- How much of a spatial block a return visit wants, and how often players return.
- Zstd or GDeflate GPU throughput in GB/s from a primary source.

## Trials, in order

1. Dump the bricks of one spawn load; run lzbench on them in 64 KiB to 1 MiB blocks.
2. Store and reload the Guard; time to control and to full load, cold and warm.
3. Store job records from a load and replay them with no generator: how long the load takes then, and
   what limits it.
4. A walk out and back with a cap on the store: share of each block wanted, hit rate.
