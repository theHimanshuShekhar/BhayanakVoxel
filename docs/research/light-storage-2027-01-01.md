# How to store light in a world of 5 cm Voxels

Research for [#814](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/814), map [#812](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/812). Written 2027-01-01. It builds on [voxel-path-tracing.md](voxel-path-tracing.md) and [grain-free-close-shots.md](grain-free-close-shots.md).

Words used here. The **radiance cache** is a table in GPU memory that keeps the average light arriving at a small piece of surface. A **cell** is that piece. A **hash table** finds a cell from its position without storing empty space. A **leak** is light that shows on the wrong side of a wall, or under an object. **Lag** is the time light takes to follow a change. **FLIP** is our image difference score against the Reference view (0 is identical).

## Short answer

Keep the hashed world-space cache. Change what a cell covers and how a lookup picks it. Do not move to probe grids or surface cards.

- Our cell is larger than we thought. The shader makes it a cube of 8 Voxels (40 cm) for each of six face directions. It is not a slab one Voxel thick. Surfaces that face the same way, up to 35 cm apart in depth, can share one average. Fix this first: it is cheap.
- Then add the guard that three other caches use: a ray shorter than the cell must not trust that cell.
- Then test smaller cells near the camera, with a coarser cell as the stand-in while a small one is young. The risk is too few samples per cell.
- Showing the cache directly on screen is possible, and some voxel engines do it. Test it by eye before you build anything for it.

No source we found compares these storage methods on one scene and one card. So every ranking here is a judgement until the trials run.

## What we have now

Read from [cache.wgsl](../../crates/render/src/shaders/cache.wgsl), [gi.wgsl](../../crates/render/src/shaders/gi.wgsl) and [tracer.rs](../../crates/render/src/tracer.rs) at `98ea9e88`.

- **Table.** 524,288 slots of 96 bytes, so 48 MiB. A comment in `tracer.rs` says a frame fills at most a tenth of it.
- **Cell.** `cache_cell_of` is `voxel >> (3 + level)` on all three axes. The key adds the face direction, the level and a "split" value. The split value separates the two sides of a thin wall, and marks crevices. Level 0 lasts to 12.8 m. Beyond that the level rises with distance.
- **Correction.** [ADR 0005](../adr/0005-reference-view-contract.md) says a level 0 cell is "one Voxel thick along the face's normal". The key does not include the Voxel coordinate along the normal, so the code does not do that. Our reading: a floor and a low ledge or step above it in the same 40 cm cube share light, unless the crevice or wall test separates them.
- **Use.** The cache is read only where a bounce or reflection ray lands. It is never the light of the pixel you see. Pixel light comes from per-pixel rays and the denoiser.
- **Lookup.** The nearest cell only. No blend between cells and no random offset, except for glossy surfaces, which already blend four cells ([shade.wgsl](../../crates/render/src/shaders/shade.wgsl), `glossy_cell`).
- **Average.** A cell keeps up to 48 samples' worth of history, or 4 after an Edit or a new sun. Sums are whole numbers.
- **Error.** Our own measurement: a settled frame's distance from the denoised mean is mostly the cache's error, not frame noise. It does not change from frame to frame, so time averaging cannot remove it ([bench-history.md](../perf/bench-history.md), #55, dev box, 640x360).
- **Time, 4090.** Bounce light is 0.27 ms of a 2.2 ms frame (flight of 2026-12-30, traced at 1280x720).

## Ranked shortlist

### 1. Fix the cell and the lookup

Three changes to the cache we have. Each can be tried alone.

1. **Make the cell a thin slab.** Add the normal-axis Voxel coordinate (or a group of 2) to the key. This is what ADR 0005 already describes.
2. **Short-ray guard.** If the ray that landed is shorter than the cell, use a finer cell or keep tracing. SHaRC says to keep tracing until the ray is long enough ([Integration.md](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)). GI-1.0 adds "ray shorter than cell" to the key ([paper, section 2.2.2](https://arxiv.org/pdf/2310.19855)). Bevy Solari forces its finest level ([0.19 notes](https://jms55.github.io/posts/2026-04-12-solari-bevy-0-19/), [PR 22348](https://github.com/bevyengine/bevy/pull/22348)).
3. **Soft edges.** Move the lookup point by a random step of up to one cell, so the denoiser sees a blend and not a hard block. Solari turned this on again in 0.19. Never insert a cell at the moved point: Solari found that about 37% of its inserts landed behind geometry that way ([PR 26626](https://github.com/bevyengine/bevy/pull/26626), RTX 3080, Bistro).

**Smallest trial.** On the dev box, no 4090 needed. Render golden, pit, room and one leak view (a thin floor with a lit room under a dark one, and a step in shade) with each change on and off. Record FLIP against the Reference, the blotch score, and live cells.

**What rules it out.** FLIP and blotches do not improve in any view, or live cells rise so far that the table overflows. A slab key costs few extra cells on flat ground and more on rough ground (our estimate; measure it). The random step adds frame noise: drop it if flicker rises.

### 2. Smaller cells near the camera, with a coarse stand-in

Use cells of 2 or 4 Voxels near the camera. While a small cell has few samples, read its 8-Voxel parent. GI-1.0 does this with tiles of 8x8 cells and averaged lower-detail copies, and reads the finest copy that has enough samples ([section 2.2.3](https://arxiv.org/pdf/2310.19855)). SHaRC picks cell size by distance and can blend levels ([SharcCommon.h](https://github.com/NVIDIA-RTX/SHARC/blob/main/include/SharcCommon.h)).

The numbers below are our estimate.

- Our camera's vertical field of view is 70 degrees. At 12.8 m one traced pixel covers 2.5 cm at 720 rows. So a Voxel is 2 pixels wide there, and an 8-Voxel cell is 16 pixels wide. Closer cells are larger still on screen. This is why contacts look soft.
- Cells of 2 Voxels mean up to 16 times as many cells on a flat surface. From "a tenth full" that is about 800,000 cells, more than the table holds. A cell size tied to pixels (for example 8 pixels wide) costs less than one fixed size.
- The frame adds roughly 40,000 to 60,000 samples to the cache, from the feed rates in `gi.wgsl`. That is about one sample per live cell per frame today. With 16 times the cells it is one sample in 16 frames. This is the real limit: noise and lag, more than memory.
- A table of 2 million slots at 96 bytes is 192 MiB. SHaRC's entry is 40 bytes, and its suggested table of 2^22 entries is 160 MiB ([Integration.md](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)). So a smaller slot is possible. The low-end profile needs a smaller table and larger cells.

**Smallest trial.** Set the level 0 edge to 4, then 2, with a larger table, on the dev box. Keep the sample count fixed. Measure FLIP, blotches, live cells, and frames to settle after a new lamp. The wall-split code assumes 8 Voxels, so it needs care.

**What rules it out.** FLIP or blotches are no better at the same rays, or a new lamp takes visibly longer to settle.

### 3. Show the cache directly (light per Voxel face)

Store light per face (or per 1 or 2 Voxels), and shade the pixel from it. Per-pixel rays then only feed the store. There is much less left to denoise, and the light does not crawl when the camera moves.

Engines that do this:

- A Bevy plugin keeps light per visible Voxel face, keeps nearby faces when you look away, and falls back to per-pixel history for faces that look small. After an Edit it discounts old light in proportion to the change ([README](https://github.com/nathanaelneveux/global-illumination/tree/voxel-global-illumination), [architecture](https://github.com/nathanaelneveux/global-illumination/blob/voxel-global-illumination/docs/architecture.md)). Its README shows a lamp response within 0.2 to 0.3 seconds on an Apple M4. Its notes call the cache biased. We did not find a per-pass time for the light store alone.
- Another hobby engine shades each pixel from two randomly offset cells of a face cache with 2^18 slots (about 9 MB), and traces one bounce ray per 8x8 pixels ([Cubiq-Engine PR 22](https://github.com/Rffsilva/Cubiq-Engine/pull/22)). It gives no GPU times.
- A third averages per Voxel and still needs an edge-aware filter ([VoxelEngine3.0](https://github.com/AnghelusAndrei/VoxelEngine3.0)).

**Smallest trial.** A debug view that shades each pixel's diffuse bounce light from the cache, blended over four cells as `glossy_cell` does. Compare it side by side with the normal frame, still and moving. It needs no new storage. Run it after trial 2, with that cell size.

**What rules it out.** You see blocks, blotches or lost contact shading, or a new lamp visibly creeps in. A stored average cannot be sharper than its cell, so 8-Voxel cells will almost certainly fail.

## Comparison

"Not given" means the source we read states no figure.

| Method | Memory | Measured GPU time | Leaks | Lag after a change | Frame-to-frame noise | Deterministic? | Show directly? |
|---|---|---|---|---|---|---|---|
| Ours | 48 MiB | 0.27 ms bounce pass, 4090, 720p | Between surfaces in one 40 cm cube | 48-sample history; 4 in the Edit box | Stable, but blotchy error | Sums yes; see below | Not at this cell size |
| Smaller cells, same design | 48 to 192 MiB (our estimate) | Not measured | Fewer | Longer: fewer samples per cell | More in young cells | As ours | Maybe at 1 to 2 Voxels |
| Light per Voxel or brick face | Grows with visible faces | Not given | None across a face; brick faces leak like large cells | Samples per face set it | Needs blend or filter | Yes with integer sums | Yes, the point of it |
| SHaRC | 40 B per entry; 160 MiB baseline | Not given | Guarded by ray length | Up to 1024 frames of history; optional fast path | Depends on settings | Integer sums, as ours | Designed not to |
| GI-1.0 caches | Not found | 1.9 to 3.4 ms whole method, RX 6900 XT and RTX 3080, 1080p | Guarded by ray length | Moving average | Screen cache hides blocks | Not stated | Through screen probes |
| Solari world cache | Not found | 0.29 ms, RTX 3080, 3200x1800, Bistro | Less with guard, not gone | 7 frames to settle after a reset | Jitter | Not stated | No |
| kajiya irradiance cache | 65,536 entries at most | 0.55 ms, RX 6800 XT, 1080p | "Quite resistant", thin surfaces still hard | "Very quick" | "Not temporally stable" | Races accepted | No |
| Lumen surface cache | 4096x4096 atlas, about 90 MB (sum of slide) | 8 ms whole GI and reflections, consoles, 1080p | Missing coverage goes black | 4 frames of indirect history | Spread over frames | Not stated | Yes, as the second bounce |
| DDGI probe grid | Per probe textures | 2.6 ms, RTX 2080 Ti, 8,192 probes, resolution not stated for this table | Thin walls leak | Slow; small bright lights ghost | Very smooth | Not stated | Yes, blurry |
| Split Radiance Cascades | Not found | 8.6 to 11.5 ms, RTX 3080 Laptop | Yes, below probe spacing | Single frame | Low | Not stated | Yes |

## Details

### Smaller cells and leaks

A leak happens when one cell holds two places with different light. Smaller cells shrink the problem, but do not end it. The guards aim at the worst case: a ray from a corner that lands closer than one cell away. kajiya also shifts the lookup point along the surface normal, and gives cells a rank so that far bounces cannot take over a cell that the camera's rays use ([gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md)).

Contact shadows have two sources. At the pixel you see, they come from that pixel's own bounce ray, which the denoiser may blur. At the bounce landing, they come from the cache. A smaller cell helps only the second. Ticket #821 (which part causes the error) should settle this before large work. If the denoiser removes the contacts, #815 matters more than this ticket.

### SHaRC and other spatial hash caches

SHaRC has three passes: update a sparse set of paths, resolve every entry, and query at later bounces ([Integration.md](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)). It shares most of our design. It has options we lack:

- a second, fast-reacting signal for moving lights such as torches;
- a history reset when a cell's brightness keeps falling;
- direction-aware storage (64 bytes per entry);
- levels that give finer cells near the camera.

Its [licence](https://github.com/NVIDIA-RTX/SHARC/blob/main/License.md) is proprietary. Take the ideas, not the code.

Solari is the best public log of what goes wrong. Its author was "not super happy" with the cache in April 2026 ([0.19 notes](https://jms55.github.io/posts/2026-04-12-solari-bevy-0-19/)). Later fixes matter to us:

- Check values that collide can hand one cell another cell's light ([PR 26626](https://github.com/bevyengine/bevy/pull/26626)). Ours is 32 bits and hashes the cell on its own, but we have not counted collisions.
- Resetting light in every cell leaves old light bouncing between cells for about 100 frames. Deleting the cells settles in 7 (same PR). Our cache clears on a large sun or sky jump; check that a clear leaves nothing behind.
- Updating 40,000 random cells costs 0.47 ms, all cells 2.65 ms (Bistro, card not stated, [0.19 notes](https://jms55.github.io/posts/2026-04-12-solari-bevy-0-19/)). Smaller cells make such a budget necessary. A budget must come from the machine, with a floor and a ceiling.
- History was cut from 32 to 24 to react faster ([PR 26677](https://github.com/bevyengine/bevy/pull/26677)).

### Surface caches (Lumen, GI-1.0)

Lumen stores light on "cards": flat views of each mesh, made ahead of time, packed in an atlas. It updates a fixed budget of texels per frame (1024x1024 for direct light, 512x512 for indirect) and keeps at most 4 frames of indirect history to limit ghosting. Its authors chose surface storage because volume storage struggles with thin walls ([SIGGRAPH 2022 slides](https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf); [Epic docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine)). Areas without cards give no bounce light. We have no meshes, and a Voxel face is already a natural card. So the idea to copy is a fixed update budget, not the cards.

GI-1.0 has two levels: probes on the screen, and a hash cache in the world. The world cells are grouped in flat 8x8 tiles, which gives cheap filtering within a tile ([paper](https://arxiv.org/pdf/2310.19855)). The screen probes belong to #813. The flat tiles fit our face directions well and are worth copying with option 2.

### Probe grids (DDGI and successors)

A probe is a point in space that records light from all directions. DDGI stores distance as well, to reject probes behind walls. NVIDIA's own guide says walls thinner than the probe spacing leak ([DDGIVolume.md](https://github.com/NVIDIAGameWorks/RTXGI-DDGI/blob/main/docs/DDGIVolume.md)). The 2019 paper measured 2.6 ms on an RTX 2080 Ti with 32x8x32 probes and 64 rays each (the table does not state the screen resolution) ([paper](https://jcgt.org/published/0008/02/01/)). The 2021 follow-up reports remaining ghosting from small bright lights such as torches ([paper](https://jcgt.org/published/0010/02/01/)). Split Radiance Cascades, a newer probe method, still leaks at geometry smaller than its probe spacing ([preprint](https://arxiv.org/pdf/2607.20384)).

Our walls can be 5 cm thick. A probe spacing that fine is far too costly (our estimate). So probe grids are out for bounce light near the camera. They could serve mist or moving things later, as a coarse second store.

### What other voxel engines do

- **Per-face hash caches:** the three projects under option 3.
- **A grid of six 3D textures,** one per cube side, doubled for static and moving light, with time filtering ([Cosin Ayerbe, 2025](https://onlinelibrary.wiley.com/doi/10.1111/cgf.15262)). We only saw a search summary; the site refused our fetch.
- **No world light store.** NAADF (2026) path traces voxels with ReSTIR, a method that reuses samples between pixels and frames. It keeps the past 32 frames of samples for the screen instead of world cells: 29 MB per 1440p frame, and a 0.67 ms denoiser on an RTX 3090 Ti ([paper](https://www.cg.tuwien.ac.at/research/publications/2026/ulschmid-2026-naadf/ulschmid-2026-naadf-paper.pdf), [code](https://github.com/cg-tuwien/NAADF)). This is the other road: spend on samples (#813), not on stored light.

### Determinism

[ADR 0003](../adr/0003-client-generated-terrain-edit-ops.md) requires bit-identical world generation and Edits. It does not require bit-identical light. Still, steady results help our image tests.

- Whole-number atomic sums give the same total in any order. Our cache does this, and so does SHaRC.
- One part is not order-free (our observation from `cache_add`). Threads race to claim an empty slot. The slot a cell gets can differ between runs. When a probe window is full, which cell is left out can also differ. With a mostly empty table this should be rare. Smaller cells fill the table and make it more likely.
- A random lookup step stays repeatable if it comes from pixel and frame numbers.
- Blending between levels is repeatable if lookups read only the previous frame's resolved values.
- Different GPUs may round floating-point values differently. We have no source that any of these caches gives the same light on two cards.

### Edits and new lamps

No storage choice removes this trade: a long history is steady and slow. Ideas to keep for any option:

- Lower the history cap by how much changed, not only inside a box. The Bevy face plugin does this per face.
- Delete cells that an Edit clearly changed, instead of fading them.
- Our Edit box reaches 6.4 m past the Edit. A lamp lights farther than that, so distant cells adapt at the slow rate (our reading of `tracer.rs`). Measure this in #821.

## What we could not find

- A comparison of cell sizes, per-face storage and probes on the same voxel scene and card.
- GPU times for SHaRC, and for any per-face voxel cache as a separate pass.
- Memory figures for the GI-1.0 and Solari world caches.
- Any write-up from Douglas Dwyer, Gabe Rundlett or John Lin on how they store light, or a source on Teardown's light storage. Our search was short.
- The Cosin Ayerbe paper text.
- A 4090 measurement of our own cache: live cells by view, how much of the 0.27 ms is the resolve over all slots, and collisions. #821 and #822 can add these.

## Sources

- SHaRC: [repository](https://github.com/NVIDIA-RTX/SHARC), [Integration.md](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md), [licence](https://github.com/NVIDIA-RTX/SHARC/blob/main/License.md)
- GI-1.0: [Boissé et al., 2023](https://arxiv.org/pdf/2310.19855)
- Bevy Solari: [0.19 notes](https://jms55.github.io/posts/2026-04-12-solari-bevy-0-19/), PRs [22348](https://github.com/bevyengine/bevy/pull/22348), [26626](https://github.com/bevyengine/bevy/pull/26626), [26677](https://github.com/bevyengine/bevy/pull/26677)
- kajiya: [gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md)
- Lumen: [Epic docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine), [SIGGRAPH 2022 slides](https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-Lumen-Wright%20et%20al.pdf)
- DDGI: [Majercik et al., 2019](https://jcgt.org/published/0008/02/01/), [2021](https://jcgt.org/published/0010/02/01/), [RTXGI-DDGI](https://github.com/NVIDIAGameWorks/RTXGI-DDGI)
- Split Radiance Cascades: [preprint](https://arxiv.org/pdf/2607.20384)
- Voxel work: [global-illumination](https://github.com/nathanaelneveux/global-illumination/tree/voxel-global-illumination), [Cubiq-Engine PR 22](https://github.com/Rffsilva/Cubiq-Engine/pull/22), [VoxelEngine3.0](https://github.com/AnghelusAndrei/VoxelEngine3.0), [NAADF](https://www.cg.tuwien.ac.at/research/publications/2026/ulschmid-2026-naadf/), [Cosin Ayerbe 2025](https://onlinelibrary.wiley.com/doi/10.1111/cgf.15262)
