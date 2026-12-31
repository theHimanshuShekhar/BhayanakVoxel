# Other far-view methods, compared on paper

For [#788](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/788), part of the map [#785](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/785). Dated 2027-01-01.

Nothing was built or run for this note. It uses papers, engine documents, this repo's records and the [Voxy and Distant Horizons study](voxy-dh-far-look-2027-01-01.md).

## The short answer

**No method looks likely to beat the improved all-voxel far view.** None looks clearly better. Only one could fill the view twice as fast, and that is not shown.

That one is a **coloured surface skin** for open ground, with voxels kept for everything else. It is the strongest rival.

**Recommendation:** do not give any method a trial yet. First measure how much of the fill time a skin could remove. Give the skin a trial only if that share is half or more.

## How to read this note

Each claim has a label.

- **[S]** A source says it. The link or file is given.
- **[C]** Calculated from sourced numbers.
- **[I]** Inferred. It is my judgement and nobody has tested it.

Two terms:

- **Fill** here means the time to load the whole view (`fill_s` in our benchmarks). I assume this is what "fills the view at least twice as fast" means in the map.
- **A column** is one level-sized square of ground and everything above and below it.

## What a rival must beat

The improved voxel far view uses coarse Voxels up to 2 output pixels wide, with average colours, traced on the GPU.

- A rival wins only if it looks clearly better, or looks equal and fills the view at least twice as fast. [S: [map](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/785)]
- It must show arches, sky islands, trees and large Edits, also from orbit. Far shadows and reflections may be simpler. [S: map]
- Ground within 100 m keeps today's detail. So a rival only works beyond that. [S: map]
- Today, full detail ends about 51 m out and the first 2× level ends about 103 m out, on the high-end setting. [C: [LOD note](lod-and-transitions.md), 1,028 px focal length]
- The low-end profile already draws Voxels about 2 pixels wide. So the improved view changes little there. [C: LOD bias 1.95 gives a first boundary at about 26 m]

Two facts limit what any rival can gain in looks.

- Far Voxels are already lit with smooth normals worked out from their neighbours. On a slope, the light follows the slope, not the steps. [S: `smooth_normal` in `crates/render/src/shaders/common.wgsl`] So a smooth surface gains little in lighting. [I]
- At 2 pixels, small blocks are visible, and the map allows that. [S: map]

## Comparison at a glance

| | (a) Surface skin | (b) Block meshes | (c) Columns of runs | (d) Voxel DAG with colour | (d) Gaussian splats |
|---|---|---|---|---|---|
| Look, against improved voxels | Equal at best | Equal at best | Equal or worse | The same | Softer; unproven |
| Fill | Faster; 2× not shown | No faster | Ground only; no better than (a) | No faster | No faster |
| Memory | About the same | Extra | Same or more | Colour dominates | Far more |
| Arches and sky islands | Kept as voxels | Yes | Yes | Yes | Yes |
| New code | Both tracers | A second renderer | Both tracers | Both tracers | Both tracers |

All cells are [I], based on the sections below.

## (a) Coloured surface skin from the Relief height

**What it is.** Store one height and one colour for each column of open ground. Trace that surface. Keep voxel bricks wherever one height is not enough: trees, arches and spires, sky islands, leaning cliffs, cave mouths, water, and any tile with an Edit.

**Look.**
- If the skin steps in level-sized blocks, it looks like the voxel surface. Dick et al. show that below 1 pixel of error, flat-topped height samples are enough. [S: [Dick, Krüger, Westermann 2009](https://www.cs.cit.tum.de/fileadmin/w00cfj/cg/Research/Publications/2009/GPU_Ray-Casting/EG09AreasTerrain.pdf)] So equal looks on open ground are plausible. [I]
- A cliff face gets one colour from the top, so rock layers are lost unless the shader adds them. [I]
- It does not look clearly better. [I]
- Pictures: [PlanetSmith video](https://www.youtube.com/watch?v=nq_bgU5cJmM), whose farthest level is a height and colour skin [S: [our note](loading-planetsmith.md)]; [Bruneton and Neyret's forests on terrain](https://www.youtube.com/watch?v=4Ghulpp6CPw).

**Fill.** This is the only possible win. If a skin removes a share *g* of the fill time, fill gets at most 1 / (1 − *g*) times faster. So 2× needs *g* of at least one half. [C] The evidence on *g* is mixed.

- Against: adding trees raised the 4090 fill from 142 s to about 660 s. Ground work was then at most about 22% of the fill, so a skin could gain at most about 1.3×. [C from S: [far blocky note](far-blocky-2026-12-16.md)] That figure is old, includes near ground and is not at 2 pixels.
- Against: in forest at levels 5 to 8, a brick costs 30 to 97 µs without Plants and 128 to 845 µs with them. [S: [resource audit](../perf/resource-audit.md), `plant_level_cost`]
- For: much of generation today proves that a region is empty air (37%) or solid rock (15%). [S: [loading time budget](loading-time-budget.md), a probe to 100 m] A skin asks for one height per column and needs far less of that. [I]
- For: open biomes have few trees. Nobody has measured their share.
- For: the low-end machine draws trees only to about 200 m (to level 2). Beyond that, its far cost is nearly all ground. [C from S: `PLANT_LEVELS_FLOOR` in `crates/planet-gen/src/planet.rs`] This is the skin's best case. But the near levels still take much of that fill. [I]
- At 2 pixels there are about a quarter as many ground bricks. Tree work may follow the area of forest more than the brick count. If so, the tree share rises and the skin gains less. [I]

A skin also traces fast. In one test, ray casting a 1 m height map was about twice as fast as drawing it as triangles, and a height pyramid made tracing about 5× faster. [S: Dick et al.] That is not a comparison with a voxel tracer.

**Memory.** No clear win.
- Voxels today need about 3.4 bricks of 118 bytes under each brick-sized patch of 64 columns at level 2, trees included. That is about 6 bytes a column. [C from 521k bricks at level 2, and 509 MiB for 4.51 M bricks; [far blocky note](far-blocky-2026-12-16.md), loading time budget]
- A skin at 4 bytes a column plus tile margins is also about 6 bytes. [C, on an assumed format]
- Geometry clipmaps compress a height map to about 0.02 bytes a sample, but only for smooth terrain, and without buildings or plants. [S: [Losasso and Hoppe](https://hhoppe.com/geomclipmap.pdf)] Our Relief has cliffs, and colour compresses worse than height. [I]

**Join with near voxels.** This is the weakest point.
- Trace both in an overlap band and take the nearer hit. Run the skin on below the voxels. Then there are no holes. [I]
- The two surfaces can still differ by one coarse Voxel: about 0.2 m at 103 m, or 2 pixels. That can show as a step or as a false shadow. [C, then I]
- There are seams around every voxel tile (a forest, an arch, an Edit), not only along one ring. [I]
- PlanetSmith draws its skin a little below the real chunks and still shows small gaps. [S: our note]

**On a sphere.** Our voxel grid is Cartesian and gravity is radial. [S: [spherical planets note](spherical-planets.md)] So "height" is not a grid axis. The skin needs tiles on the six faces of a cube-sphere with radial heights. Its cells then do not line up with the Voxels. [I] Small tiles keep curvature simple: a 25 m tile sags under 1 mm on a 100 km Planet. [C] Clipmap authors list the sphere as future work [S: Losasso and Hoppe]; [spherical clipmaps](https://diglib.eg.org/items/7b198898-fef4-4d95-9e5b-2141938ad59b) exist (I read only a summary).

**Edits.** A tile with an Edit becomes voxels. Edits then add no skin code beyond the switch. A large Edit turns many tiles into voxels. [I]

**Both tracers.** The hardware tracer needs a new intersector: one box per tile, then a 2D walk with a height pyramid. The compute tracer needs the same walk as new code. [I]

**Second code path to keep in step.** Height and colour sampling that matches how coarse Voxels choose theirs; tile format and upload; loader and eviction; horizon culling; two intersectors; the CPU Reference; shading; the switch between skin and voxels; goldens and determinism hashes. It also means changing [ADR 0002](../adr/0002-brick-store-all-voxel-lod.md), which chose one all-voxel form to avoid seams and a second renderer. [S for the ADR, I for the change]

## (b) Block meshes, like Voxy

**What it is.** Turn coarse Voxels into quads and draw them as triangles. Details are in the [Voxy study](voxy-dh-far-look-2027-01-01.md).

**Look.** The same cubes, so equal at best. [I] Voxy users report [moiré and shimmer](https://github.com/MCRcortex/voxy/issues/763) at distance ([picture](https://github.com/user-attachments/assets/ea72839c-f801-4d11-991f-c3762f0472a9)). [S: study] Pictures: [one](https://cdn.modrinth.com/data/fxxUqruK/images/4c41eca7952430b00a43f065ddefb0a7eae0ea90.png), [two](https://cdn.modrinth.com/data/fxxUqruK/images/4abc2382f5198157874a19235be49fbcb4db4243.jpeg).

**Fill.** The mesh comes from the same coarse Voxels, then needs meshing on top. It cannot fill faster. [I] Voxy itself does not build far terrain; it shows what you have visited or imported. [S: [our note](loading-far-view-fill.md)] It may cost less GPU time per frame on the low end, but that is not a way to win. [I]

**Memory.** Extra, because rays and Edits still need the voxel data. [I]

**Join.** Voxy has [gaps at level seams](https://github.com/MCRcortex/voxy/issues/663). [S]

**Sphere.** No special problem. [I]

**Edits.** Re-mesh each changed region, at every level. [I]

**Both tracers.** Primary rays would rasterise, then merge depth with traced near Voxels. Shadow and reflection rays need the triangles in the hardware structure, or the voxel data as now. The compute tracer has no triangle path. [I]

**Second code path.** A mesher and a raster renderer beside both tracers: the largest of all. [I]

## (c) Columns of coloured runs, like Distant Horizons

**What it is.** Each column stores a short list of vertical runs: bottom, height, material, light. Details are in the study.

**Look.** Equal or worse. [I] Distant Horizons keeps at most 6 runs a column by default, and real block shapes only at its first level. In its [level picture](https://cdn.modrinth.com/data/uCdwusMi/images/d5f93698471dc707413ec7185a19f3a99aa0b20e.png), caves close and tree crowns turn into slabs and then float. [S: study] Other pictures: [mountains with shaders](https://cdn.modrinth.com/data/uCdwusMi/images/04d77db55375ede5d618dcaf681a0ea48b5d9ba0.jpeg), [very long view](https://cdn.modrinth.com/data/uCdwusMi/images/8a194aa0cdd60a695550eb53110a6f61d880db57.jpeg).

**Fill.** Runs handle overhangs without a voxel fallback. But the generator must give the solid intervals of each column. That saves the same ground work as a skin, at best. Trees become many runs. [I] Distant Horizons fills fast because it first builds a rough surface, not because of the format. [S: [our note](loading-far-view-fill.md)] We could use a cheaper far generator with bricks too. [I]

**Memory.** 8 bytes a run and 1 to 6 runs: 8 to 48 bytes a column, against about 6 for our voxels. [C from S] A tighter format could do better. [I]

**Join.** Like the skin: two kinds of surface must meet. [I]

**Sphere.** Distant Horizons assumes a flat world. Ours would need columns along a grid axis per region of the Planet, or radial prisms. [I]

**Edits.** Rebuild the changed columns and downsample them. [I]

**Both tracers.** A new 2D walk with a run search, in both. [I]

**Second code path.** As for the skin, plus the run builder and run downsampling. [I]

## (d) Other methods

### Sparse voxel DAG with colour

It shares equal subtrees of an octree. It draws the same Voxels, so it looks the same. [I]

- It works very well for shape alone. [S: [Kämpe et al. 2013](https://www.cse.chalmers.se/~uffe/HighResolutionSparseVoxelDAGs.pdf)]
- With materials it grows: one test scene went from 980 MiB to 5,997 MiB, and GPU edits of spheres took 15 to 18 ms. [S: [Molenaar and Eisemann 2024](https://diglib.eg.org/server/api/core/bitstreams/f0c8141c-e493-4993-809d-b2a47c3dfe3f/content)]
- Average colours add more distinct values, so less would merge. [I]
- It saves storage, not generation, so it does not fill faster. [I]
- ADR 0002 already rejected it, for edit simplicity and material cost. [S]

[Aokana](https://arxiv.org/pdf/2505.02017) is a recent voxel DAG renderer that averages colours for far levels. [S] Averaging does not need its DAG. ESVO [contours](https://users.aalto.fi/~laines9/publications/laine2010i3d_paper.pdf) give smoother far surfaces with an octree; that changes the voxel format rather than replacing voxels. [I]

### Gaussian splats

Many soft, coloured ellipsoids.

- Ray tracing them was about 2 to 3 times slower than rasterising them, on a high-end GPU with ray tracing hardware. [S: [Moenne-Loccoz et al. 2024](https://arxiv.org/pdf/2407.07090)]
- A large-scene method stores a few hundred bytes per splat and trains for hours from photographs. [S: [Kerbl et al. 2024](https://www.cg.tuwien.ac.at/research/publications/2024/kerbl-2024-ah3/kerbl-2024-ah3-paper.pdf); [pictures](https://repo-sam.inria.fr/fungraph/hierarchical-3d-gaussians/)]
- We have no photographs, and I found no source for splats made from a procedural voxel world. Edits would mean rebuilding them. [I]

Not suitable.

### Clipmaps

A clipmap is a way to store nested rings of detail around the viewer. Our nested rings of bricks already do this. The skin would use one. It is not a separate rival. [I]

### Better far trees

These are not far-view methods on their own. They matter more than the choice above.

- Nanite Foliage draws far trees as pixel-sized voxels, and repeats tree parts instead of storing each one. It is experimental. [S: [Unreal docs](https://dev.epicgames.com/documentation/unreal-engine/nanite-foliage?lang=en-US)]
- Bruneton and Neyret draw near trees as stored height views and far forests as a shader on the terrain: about 180,000 trees at 30 ms a frame on a GTX 470. [S: [paper](https://inria.hal.science/hal-00650120/file/article.pdf)]

Plants are most of the cost of a far forest brick. [S: resource audit] Making far trees more cheaply (for example, placing a few stored coarse tree models) would help the voxel view just as much as any rival. [I] It deserves its own ticket.

## Does the earlier "no height map" decision still hold?

The [LOD note](lod-and-transitions.md) rejected a height map or impostor as the **top** level: it "removes caves/overhangs, moves the limb". [S]

- **For the top level, yes.** Sky islands and arches are part of the Planet ([ADR 0012](../adr/0012-relief-plus-formations.md)), and the map requires them from orbit. From orbit the whole Planet is only a few hundred bricks, so there is nothing to save. [S, then I]
- **"Moves the limb"** (the Planet's outline) need not happen if the skin rounds heights as coarse Voxels do. [I]
- **It does not by itself reject** a skin from about 100 m with voxels wherever one height is not enough. That is a different proposal. The argument against it is a second code path for a gain that is not shown. [I]

## Ranking

1. **(a) Surface skin with voxel exceptions.** The only one that could fill twice as fast.
2. **(c) Columns of runs.** Handles overhangs, but no faster than the skin and likely to look worse.
3. **(b) Block meshes.** The same look, no faster fill, and a second renderer.
4. **(d) DAG with colour, then Gaussian splats.** Built for other problems.

## Recommendation for #797

Give **no trial now**. Build the improved voxel view. Keep the skin in reserve.

**The gate.** On the improved view, measure the share *g* of whole-fill time that a skin would remove: far ground work, including its empty-air and solid proofs, but not trees, Formations, water or Edits. Measure it:

- on the 4090 and on the low-end profile;
- at a forest start and at an open start;
- on the current 100 km Planet.

Give the skin a trial only if *g* is at least one half in places players will often be. Otherwise drop it.

## What a trial of the skin must show

Stop at the first stage that fails.

1. **Fill, on the CPU only.** Generate the skin and the voxel exceptions for the same rings and seed. Whole-view fill must take at most half the time of the improved voxel view, on the 4090 and on the low-end profile. The result must have the same hash at 1, 4 and all threads.
2. **Pictures, from the CPU Reference.** Skin against voxels, at: open hills, cliffs with rock layers, a coast, a forest hill, an arch, a sky island, orbit, and a large Edit (a crater and a tunnel). Add motion across the join. The user judges it equal or better, with no visible seam.
3. **Both tracers on the GPU.** No holes at the join. Primary rays stay within their budget on the 4090. Low-end frame time is no worse. Memory stays within its floor and ceiling.

It wins if it looks equal and fills at least twice as fast, or if it looks clearly better.

## What I could not verify

- Nothing was built or run.
- There is no current split of fill time by level and by part for the far view alone. The 142 s to 660 s comparison is old, and the generator has changed since.
- Fill at 2 output pixels has not been measured.
- That tree work follows forest area rather than brick count is my inference.
- Brick counts and sizes come from runs on a 320 km Planet.
- The size of Voxy's quads, the cost of putting its triangles in a hardware ray structure, and the size of a DAG with average colours.
- The Far Voxels paper (Gobbetti and Marton 2005): I could not download it safely, so it is not used.
- Spherical clipmaps: I read only a summary.
- I found no pictures that compare a surface skin with voxels side by side.
