# Average colour in coarse Voxels, without shimmer

Research for [#789](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/789), part of the map [#785](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/785). Date: 2027-01-01. Code read at `abdd52fb` (main).

Each claim has a label:

- **[source]** a paper, engine document or talk says it.
- **[code]** read in our code or in the repository's records.
- **[calculated]** worked out from numbers that are given here.
- **[inferred]** a judgement. Nobody measured it.

Nothing was built or run for this note.

## Short answer

1. **A coarse Voxel today keeps one Material, the winner. No colour is stored for any Voxel.** The shader takes the Material's colour and adds noise from the position of a **5 cm** Voxel, also on a coarse Voxel. That noise is finer than a pixel on far land. It is a likely source of shimmer. [code, the shimmer is inferred]
2. **Others average, but pay per Voxel.** Aokana averages the colours of the children. Research voxel renderers store colour, and often the spread of normals, in every Voxel: about 5 to 20 bytes each. [source] Our bricks cannot afford that on a weak machine. [calculated]
3. **The cheapest mix that fits our bricks is a new Material that means a mix**, such as "grass three quarters, rock one quarter". The brick format, the GPU record and the shader stay as they are. Only the Material table and the rules that build coarse Voxels change.
4. **Trial:** fade the colour noise by Voxel size, and build coarse Voxels with mix Materials. Show each alone and both together. Measure shimmer, colour error between levels, scene memory and build time.

## 1. How we do it today

| Part | What happens | Where |
|---|---|---|
| CPU brick | A mask of 512 bits, a palette of 16-bit Material IDs, and a 1, 2, 4, 8 or 16-bit index for each set Voxel. A uniform brick stores one Material. | [brick.rs](../../crates/brick-store/src/brick.rs#L51) [code] |
| GPU scene | 16 mask words, 1 header word, the palette (two IDs a word), then the indices. At most 1023 palette entries. | [scene.rs](../../crates/render/src/scene.rs#L402) [code] |
| Coarse Material, built from finer Voxels | Solid if at least 4 of 8 children are solid. The commonest Material among the children that touch air; with none, among all. Ties go to the lowest ID. | [lod.rs](../../crates/brick-store/src/lod.rs#L502), [ADR 0002](../adr/0002-brick-store-all-voxel-lod.md) [code] |
| Coarse Material, made directly by the generator | One sample at the middle. A Voxel that touches air takes the top of the ground, or water (river tint), or leaves (canopy tint). | [planet.rs](../../crates/planet-gen/src/planet.rs#L2124) [code] |
| Colour | `colour = Material colour, turned in hue and brightness by a hash of the position`. | [common.wgsl](../../crates/render/src/shaders/common.wgsl#L175) [code] |
| Roughness, emission | One value per Material. | [gpu_materials.rs](../../crates/render/src/gpu_materials.rs) [code] |
| Normal | For Natural Materials, from the solid Voxels in a 5³ window at the hit's level. No spread of normals is kept. | [common.wgsl](../../crates/render/src/shaders/common.wgsl#L232) [code] |

Three things matter for this question.

**The noise ignores the level.** `hit_level_voxel` gives the shader the 5 cm Voxel under the ray, inside the coarse Voxel ([trace.wgsl](../../crates/render/src/shaders/trace.wgsl#L281)). `noise_scale` is 1 Voxel for most Materials, grass, rock and leaves among them. A level 3 face therefore shows up to 8 × 8 different colours. That face is under 1 output pixel wide. Grassy soil changes by ±12% in brightness, leaves by ±20%, and both turn in hue. [code] We trace at half resolution and jitter, so one traced pixel sees a different patch each frame. [inferred] The history averages it when the camera is still. With a short history it can sparkle. [inferred]

**It is a texture with no mipmaps.** Voxy and Distant Horizons keep one block per coarse Voxel too. Their colour is calm partly because a texture's smaller copies (mipmaps) or a flat average colour replace the detail far away. [inferred, from the facts in section 2]

**The two tint rules are thresholds on a fraction we already compute.** The river tint applies when the river is at least 1/8 of the Voxel wide ([rivers.rs](../../crates/planet-gen/src/rivers.rs#L1530)). The canopy tint applies when the trees cover more than half the ground, where cover is `1 − e^(−load)` ([kinds.rs](../../crates/planet-gen/src/planet/trees/kinds.rs#L353)). [code] Both fractions could be weights in a mix.

## 2. How others do it

| Who | What a coarse Voxel holds | Size | Direction (grass top, rock side) | Thin things |
|---|---|---|---|---|
| [Aokana](https://arxiv.org/pdf/2505.02017) (preprint, 2025), §3.3–3.4 | The average colour of the non-empty children. Colours sit apart from the geometry, in blocks that share a colour within an error of 0.05. | Not given per Voxel | None | Solid if at least 2 of 8 children are filled [source] |
| [Efficient Sparse Voxel Octrees](https://users.aalto.fi/~laines9/publications/laine2010i3d_paper.pdf) (2010) | One colour and one normal, block-compressed like a DXT texture. A blur pass hides block edges. | About 1 byte colour, 2 bytes normal, 5 bytes with geometry [source] | None | Contour planes shape surfaces |
| [Voxel cone tracing](https://maverick.inria.fr/Publications/2011/CNSGE11b/GIVoxels-pg2011-authors.pdf) (Crassin and others, 2011), §4.3, §9 | Coverage, colour weighted by coverage, and the mean normal. A short mean normal means a wide spread. Coarse levels hold **6 values, one per axis direction**. | The 6 directions cost 1.5× memory [source] | Yes. Each direction is summed front to back, so the near surface wins. Without it, two walls mix "as if semi-transparent". | One coverage value for all directions: poor for large thin objects [source] |
| [Heitz and Neyret](https://inria.hal.science/hal-00704461v1) (2012), §3–5 | A distance field and the mean and spread of normals and colour. It models colour that depends on height in the surface, so the colour changes with the view. | 15 to 20 bytes a Voxel [source] | Yes, through height | Not covered: thin parts smaller than a Voxel are out of scope [source] |
| [SGGX](https://research.nvidia.com/sites/default/files/pubs/2015-08_The-SGGX-microflake/sggx.pdf) (2015), §4.4 | The spread of normals as an ellipsoid that can be averaged linearly. | 6 bytes a Voxel [source] | Normals only, not colour | Made for fibres and leaves as volumes |
| [Palette compression for voxel DAGs](https://timothykol.com/pub/compression.pdf) (Dado and others, 2016) | Attributes apart from geometry, as indices into local palettes. Colours cut to 14 or 12 bits look nearly the same. | Depends on the scene | Not covered | Not covered |
| [GigaVoxels](https://maverick.inria.fr/Publications/2009/CNLE09/CNLE09.pdf) (2009) | Small bricks of pre-filtered colour and normal, one set per level, blended between levels. | Bricks take almost all the memory [source] | None | Partial coverage as opacity |
| [Unreal Nanite Foliage](https://dev.epicgames.com/documentation/unreal-engine/nanite-foliage?lang=en-US) (experimental) | A spread of normals per voxel. Each pixel picks one normal at random, which gives noise. | Not given. Colour storage is not documented. | Normals only | This is what the voxels are for [source] |
| [Teardown](https://blog.voxagon.se/2020/12/03/spraycan.html) | 1 byte per voxel into a palette with colour, roughness and emission. | 1 byte a Voxel [source, via our [earlier note](voxel-data-structures.md)] | None | Not covered |

Voxy and Distant Horizons (from an earlier study of their source; ideas only, no code copied):

- Voxy lets **any non-air child win** over air and picks one block. There is no colour average. Each block has six face textures with mipmaps averaged in linear light, so sides can differ from tops. [source: [Voxy at 62d5ef5](https://github.com/MCRcortex/voxy/tree/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b)]
- Distant Horizons picks the **commonest block** of 2 × 2 columns. Its flat colour is the linear average of the texture. It keeps vertical runs, so a side keeps its own colours. Plants that it drops **tint the block below**. [source: [Distant Horizons core at fcd9e51](https://gitlab.com/distant-horizons-team/distant-horizons-core/-/tree/fcd9e51f64bed36ca036e41b5345f71cc7683669)]

**Summary.** Nobody here stores a single "true" colour that is right from every side. There are two families. Games keep one block and let mipmapped textures do the averaging. Research renderers store filtered values in each Voxel and pay for it in memory. [inferred]

## 3. How light uses it

- **Albedo** is the part that must be averaged in linear light, weighted by the area that is seen. Our table colours are linear. [code]
- **Roughness.** Mixed normals act like extra roughness. [Toksvig's method, used by cone tracing](https://maverick.inria.fr/Publications/2011/CNSGE11b/GIVoxels-pg2011-authors.pdf), reads the spread from the length of the mean normal. [LEAN mapping](https://www.csee.umbc.edu/~olano/papers/lean/lean.pdf) stores the mean and the second moments so that they average linearly. [source] Most of our Materials have roughness 0.75 to 1.0, so ground has little glint to alias. Water, ice and glass are the exceptions; water has its own model. [code, the effect is inferred] **Do not add a normal spread in the first trial.**
- **Normals.** Our far normal already comes from the neighbours at the hit's level, so it widens with the level. [code] It needs no new data.
- **Emissive Materials.** Light is made from level 0 Voxels only ([emitters.rs](../../crates/render/src/emitters.rs#L29)). [code] A coarse emitter only affects what the camera sees. **Never put an emissive Material in a mix.** A mix would need the emission weighted by area, and a lone lamp would fade out. [inferred]
- **Water, glass, Plants' leaves.** The code treats these by ID (water surface, transmission, translucency). Keep them out of the first trial's mixes, except the river weight described below. [inferred]

## 4. What stops shimmer and moire

What the sources say:

- **Filter the shading inputs before the temporal pass.** The [UE4 TAA talk](https://advances.realtimerendering.com/s2014/epic/TemporalAA.pptx) (Karis, 2014; speaker notes) points to Toksvig and LEAN for this. It clamps history to the 3 × 3 neighbourhood, and warns that features smaller than a pixel then flicker, because a frame that misses them throws the history away. [source]
- **FSR 2** advises a jitter cycle of `8 × n²` frames, so 32 at our 2× scale, and keeps "locks" on thin features so that history is not clamped away. [source: [FSR 2 documentation](https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/README.md)] Our cycle is 16 frames ([upscale.rs](../../crates/render/src/upscale.rs#L62)), our clamp is 3 × 3 with a slack of 1.5, and we have no locks. [code]
- **Pre-filtered Voxels read at the pixel's footprint, blended between levels**, anti-alias by design (GigaVoxels, cone tracing, Heitz and Neyret). [source] We pick one level per brick and switch. [code]
- **Real projects still shimmer.** Voxy users report [moire on far slopes](https://github.com/MCRcortex/voxy/issues/763). Distant Horizons had [canopy shimmer from mipmap selection](https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1331). [source: user reports]

For us there are three separate sources. [inferred; none measured]

1. **Colour noise finer than a pixel** (section 1). A filter fixes it at no cost in memory.
2. **Flips between neighbouring Voxels and between levels**, because one Material wins. A mix fixes much of this.
3. **Shape:** 1-Voxel terraces and silhouettes. No colour rule fixes this. The smooth normal, the jitter and the upscaler must handle it.

## 5. Options

### Numbers used for sizes

- 2.91 million bricks, 464 MiB, 167 bytes a brick at the Spawn on a strong machine ([bench history](../perf/bench-history.md)). [code]
- About 65% of kept bricks are mixed. A mixed brick takes about 145 bytes: 64 mask, 9 palette, 70 index, 4 header ([ground split, meadow](loading-ground-compression.md)). [calculated]
- About 200 set Voxels in a mixed brick. **This is an estimate**: 70 index bytes means about 140 Voxels at 4 bits or 280 at 2 bits. [calculated]
- About 80% of bricks are at level 1 or higher (from [the brick counts by level](far-blocky-2026-12-16.md)). [calculated]
- So 1 more byte in each coarse mixed brick adds about 0.52 bytes a brick, or about 1.4 MiB. [calculated]
- Low-end scene: about 253 MiB recorded on 2026-12-11; the limit is 512 MiB. [code] The low-end column scales that figure by bytes a brick. [calculated]

### All options compared

Extra bytes apply to **coarse mixed** bricks. CPU and GPU grow by about the same palette and index bytes.

| Option | Extra bytes a coarse mixed brick | Extra on the strong machine | Low-end scene | Verdict |
|---|---|---|---|---|
| A. Filter the noise by Voxel size | 0 | 0 | 253 MiB | Do it |
| B. Mix Materials (blend IDs) | +10 to +70 | 14 to 100 MiB | 261 to 308 MiB | Try it |
| C. Two Materials per palette entry: top and side | +10 to +70 | 14 to 100 MiB | 261 to 308 MiB | Second step, if pictures need it |
| Colour (RGB565) per palette entry | +10 | 14 MiB | 261 MiB | Reject: see below |
| Two colours per brick and 2 bits per Voxel | +54 | 78 MiB | 295 MiB | Possible, but larger work than B |
| One tone byte per set Voxel | +200 | 290 MiB | 411 MiB | Too costly |
| RGB565 per set Voxel | +400 | 580 MiB | 568 MiB, **over the limit** | Reject |
| Cone tracing or Heitz and Neyret data | +1,000 to +4,000 | gigabytes | over the limit | Reject |

All extra-byte figures are [calculated] from the estimates above.

Why not a colour per palette entry: one entry serves every Voxel with that Material in the brick, so the colour changes only brick by brick. Our palettes also never drop unused entries and keep first-use order, so a value derived per entry would depend on the brick's history unless the whole brick is made again. [code, inferred]

### A. Filter the colour noise (no new data)

Scale the hue and brightness noise down as the Voxel grows, or take the hash from a cell no finer than the Voxel. Fade it smoothly with distance so that no ring shows at a level boundary. Near ground is unchanged.

- **Generation and Edits:** no work.
- **Same output at 1, 4 and all threads:** yes. It is a shader function.
- **Reference view:** both views call the same function, so they agree. [ADR 0005](../adr/0005-reference-view-contract.md) calls it a function of position; the row would add "and the level or distance".
- **Special rules replaced:** none.
- **Risk:** far land can look flat. Distant Horizons users [asked for noise](https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/236) for that reason. Variation at the scale of many Voxels (patches, Biomes) may then be needed. [inferred]

### B. Mix Materials (recommended for the trial)

Add Material table entries that mean a fixed mix: two Materials and a weight of a quarter, a half or three quarters. Each record holds the averaged colour, roughness and noise. Level 0 never holds a mix, so digging and items are unchanged. [inferred: check that nothing else reads a coarse Voxel's Material by name]

- **Table size:** 12 ground Materials give 66 pairs × 3 weights = 198 records of 64 bytes, about 13 KiB. IDs are 16-bit, so there is room. [calculated]
- **Brick and shader:** no change of format or of shader code.
- **Built from finer Voxels:** count Materials over the children that touch air, as now. Keep the two commonest, round the share to a quarter, and look up the ID. Children that are mixes add their two parts with their weights. All integers, ties to the lowest ID. The work is about the same as today. [inferred]
- **Made by the generator:** this is the real cost. The river weight is width ÷ Voxel size and the canopy weight is the cover, both known already. Ground mixes such as soil and rock need more than one sample a Voxel, or a rule from slope. [inferred]
- **Palette and indices:** **limit a brick to 16 entries**, else the indices go to 8 bits and the extra reaches about 170 bytes. Use the nearest plain Material beyond the limit. The pick must not depend on thread order. A brick that had one Material and now has several also needs indices. [calculated]
- **Edits:** the existing remake of coarse levels does it. **A remade brick can differ in colour from a generated one**, so a far Edit could make a brick-sized patch pop. [inferred]
- **Same output at 1, 4 and all threads:** yes, if weights come from integer counts. Coarse bricks change, so `GENERATOR_VERSION` and goldens change once.
- **Reference view:** automatic. It reads the same scene and table.
- **Special rules it could replace:** the river's 1/8 threshold and the canopy's "more than half", both with weights. It keeps the "touches air first" rule, which decides what is counted. It does not replace the wood width rule or the leaf coverage bands, which are about shape. Ground cover could tint the ground below, as Distant Horizons does. Per the map, a rule goes only if the pictures without it are approved.
- **Risk:** rounding to quarters adds up over many levels, so colour can drift. Averages can turn a lively hillside into one dull mixed tone. Two Materials drop the third.

### C. Top and side Materials in the palette entry

A palette entry holds two IDs (4 bytes): what is seen from above and from the side. The shader mixes them by how much the hit's normal points up (the Planet's local up).

- This is the only option here for "grassy top, rocky side". Cone tracing uses six directions for this; two fit a Planet's ground. [inferred]
- **Format work:** brick, GPU record, stored bytes, Shared ground pieces and shader all change.
- **Generation:** count side-touching and top-touching children apart. The generator needs a second sample for the side.
- **Edits, threads, Reference:** as B.
- **Rules replaced:** the canopy tint could keep trunk or soil on the sides.
- **Risk:** terraces on a gentle slope have side faces too. Their sides must not turn to rock. A smooth normal helps, since it points up on such a slope. [inferred]
- It can be combined with B: each of the two IDs can be a mix.

## 6. Recommended trial

**Trial A and B together, on coarse levels of natural ground, on a test area whose coarse bricks are all built from finer Voxels.** This shows the best case without new generator code. Do the generator only if the pictures are approved.

Render four variants from the same places: today, A alone, B alone, A and B. Include a meadow to rock slope, a wide river, a forest edge and a distant mountain, still and in motion.

| Measure | How | Why |
|---|---|---|
| Pictures and video | For the owner to judge | The map's rule: looks decide |
| Shimmer, still camera | Frame-to-frame difference of the output on far pixels only, over 32 frames | Finds sparkle |
| Shimmer, moving camera | The motion score of #399 (moving frame against the settled frame, [benchmarking](../agents/benchmarking.md)) on a new far-slope path | Its current scene is close objects |
| Colour truth | Against the same view drawn with **finer level bands** and many samples (a narrow view or test Planet, to fit memory) | The Reference view shares our levels, so it cannot judge them [code] |
| Level boundary | For one patch of ground, mean linear colour at levels 0 to 8, on the CPU | A cheap test of drift and pops |
| Edit pop | Dig far away; compare the brick before and after | The two builders may disagree |
| Memory | Palette entries and index width by level; scene MiB on both profiles | The 200-Voxel estimate is unproven |
| Time | Microseconds a brick to build and to remake; frame time | B should be near free to draw |
| Determinism | Same brick hash at 1, 4 and all threads | Hard floor |
| Primary against Reference | FLIP at most 0.05, as now | Hard floor |

Drop B if A alone gives the same pictures and scores.

## 7. Not verified

- Nothing was built, run or rendered. Every size for an option is calculated from older records.
- Set Voxels and palette entries per coarse brick were not measured.
- Which of the three shimmer sources matters most is not known. The noise mechanism was read in the code only.
- No search was made for gameplay or physics code that reads a coarse Voxel's Material.
- Cook and others, [Stochastic Simplification of Aggregate Detail](https://dl.acm.org/doi/10.1145/1276377.1276476) (2007), on keeping area and contrast when detail is removed, could not be downloaded. No claim here rests on it.
- Epic's talks on voxel foliage were not watched. The documentation does not say how colour is stored.
- Aokana is a preprint and was not reproduced.
- The GigaVoxels thesis was downloaded but only searched.
- The Voxy and Distant Horizons facts come from an earlier study, not checked again here.
- The Teardown figure comes from an earlier note in this repository.
