# What many more Plant kinds cost, and the cheapest ways to grow them

Research for #497, part of the trees map #495. It builds on
[voxel-trees-2026-12-16.md](voxel-trees-2026-12-16.md). No code changed, nothing was built or run.
The only new numbers are arithmetic, shown where they are used.

**Read at:** `main` = `cc240280`. PR #426 (`t3/crown-gaps-403`) = `2f963a9b`, called "PR" below.
The PR was still being changed. Its timings and counts come from its description and review
comments, which were measured on **older heads** of the branch.

**Tags:** **[M]** measured (by us earlier, in the repo or PR). **[E]** estimated, working shown.
**[I]** inferred from reading code. **[S]** secondary source. **[U]** not verified.
Code links are `file:line`; `trees.rs` is `crates/planet-gen/src/planet/trees.rs`.

## Short answer

1. **The number of kinds is cheap.** A new kind of a shape we already grow costs a table row, a few
   Materials (64 B each on the GPU) and biome rows. It costs almost no time or scene memory [I].
2. **The cost is in three other things:** how many trees there are, how detailed each is, and how
   **far the tallest one reaches**. Reach is global today, so one 100 m giant would make every
   forest pay.
3. **Cheapest way to grow:** one grower per **body plan**, with a table of numbers per kind. PR #426
   already does this for broadleaf, jungle and savanna.
4. **A library of ready-grown skeletons** is not needed yet. It saves growing time and cache memory,
   not bricks. Keep it as the fix if either one hurts.
5. **Reusing bricks between trees does not work** in our grid. Do not try.
6. **Give giants their own layer.** Kelp is the dearest new Plant to add, because the sea is free
   today.

## What this means for the waiting tickets

| Ticket or topic | What to take |
|---|---|
| #504, what forests give up on weaker PCs | The levers, in order of what they save: far-tree levels, then ground cover share, then detail. Kind count is not a lever. See [Weaker PCs](#weaker-pcs-input-for-504). |
| #504, multiplayer | Anything that changes level 0 to 2 Voxels per machine can break ADR 0003 fingerprints. Ground cover share already differs per machine (`planet.rs:409-412`). Settle this. |
| Kinds list | Add kinds freely within the body plans. Count new body plans, not kinds. |
| Giants | Own layer, own reach. Do not raise `UP_REACH`. |
| Kelp and seagrass | Needs work in the sea shortcuts, not only a new grower. Ticket it on its own. |
| Bark and wood colour | One Material per kind × per colour will pass the Material limit. Share colours. |

## 1. What a tree costs today

### How it works

- The Planet is cut into cubes of 6.4 m. Each cube has 2 tree candidates and 8 ground cover
  candidates (`trees.rs:143-145`, `:170`).
- A tree is a list of shapes (capsules, blobs, cones). It is grown from the seed and kept in a
  cache of cubes. Every brick that the tree reaches rasterises it again (`trees.rs:2296`).
- There is no instancing. A Plant is ordinary Voxels in the brick. It only fills air
  (`trees.rs:37`).
- Trees have shapes up to level 8, ground cover up to level 2 (`trees.rs:133`, `:168`).

### What grows with what

| Thing that grows | What it costs | Scales with |
|---|---|---|
| Kinds | Code or a table row, Material records, biome rows. No new per-brick or per-tree data [I]. | kinds |
| Trees | Candidate tests, cache slots, bricks. | density × area |
| Detail | Shapes per tree (cache bytes, growing time, per-Voxel tests), mixed bricks. | shapes per tree, leaf surface |
| Tallest and widest kind | Cubes each brick reads, the band of air that must be checked, the Spawn region's height. | **one global number** |

### Sizes and times

| Number | `main` | PR #426 | Source |
|---|---|---|---|
| Bytes per shape (`Prim`) | about 120-130 | 48 | [M] PR comments, research §5 |
| Cache: nominal bytes per cube | 8 KiB | 12 KiB | `trees.rs:1228`; PR `trees.rs:2595` |
| Cache: mean / largest non-empty cube | under 6 KiB largest | 11 154 B / 31 776 B (1 997 cubes) | [M] `trees.rs:1225-1227`; PR body |
| Cubes the low-end cache holds | about 4 480 | about 3 000 (35 MiB) | [M] PR comments |
| Cache size | 1/128 of memory, 32-512 MiB | same | `trees.rs:1223` |
| Shapes per tree tested at level 8 | 14 | 50-75, **before** level bands | [M] PR review of head `3fdc13f` |
| Mixed level-0 bricks, 16 m forest region | 7 533 | 22 031 (2.9×) | [M] PR body |

PR generation time, µs a brick, PR / `main` [M, PR body, dev box at load about 47, one run, so
read only the ratios]:

| Level | Temperate forest | Jungle |
|---:|---:|---:|
| 0 | 283 / 320 | 125 / 185 |
| 4 | 779 / 1 213 | 656 / 996 |
| 8 | 19 694 / 31 999 | 4 236 / 7 490 |

An earlier head without level bands was 1.45-3.7× **slower** than `main` at levels 7 and 8 [M, PR
review]. So the level bands are what keeps detailed trees affordable far away. Every new kind needs
them. The final head has not had a quiet run or a 4090 run.

On `main`, for one candidate: the ground height is 1.4 µs and a tree's own shape is 2.4 µs
(`docs/perf/resource-audit.md:732-735`) [M]. Growing time per tree **on the PR was not measured**.

Scene memory [M]:

| Measurement | Without Plants | With Plants | Source |
|---|---|---|---|
| 4090 full run, scene peak (before #380) | 502.9 MiB | 640.0 MiB | resource-audit `:754-755` |
| Test forest at 50 m, after #380 | 2 844 KiB | 4 037 KiB | resource-audit `:1255` |
| Low-end run, scene held today | | about 216 MiB (limit 512) | `docs/agents/benchmarking.md:106` |

The limits are 4 GiB, and 512 MiB on low end, with process RAM at most 5 120 MiB
(`benchmarking.md:21-22`).

**PR #426's scene memory at its current head is not known.** [E, rough upper bound: plants added
137 MiB on the 4090 before #380; #380 cut about 28% of the test scene, so about 100 MiB; if every
level grew like level 0's mixed bricks (2.9×), about 290 MiB. Coarse levels do not carry the
clumps, so the real figure should be well below this.]

## 2. Ways to grow more kinds

| Way | Cost per new kind | Run time | Cache memory | Bricks / scene | Limits |
|---|---|---|---|---|---|
| A. One grower, one table per kind | about 15 numbers + Materials + goldens | same as now | same | set by the shape | Only shapes the grower can make |
| B. One grower per kind | 30-200 lines of code + tests | same | same | same | None; most work to keep |
| C. Library of skeletons, varied per tree | the grower, plus picking variants | less growing | **much less** | **no change** | Repeats; hard to shape by surroundings |
| D. Reuse bricks between trees | large | unclear | | little or none in our grid | See below |

### A and B: one grower per body plan is the middle that fits

- PR #426 has `struct CrownShape` with limbs, branching, fork heights, lengths, clump size and
  flatness (PR `trees.rs:333`), and three tables: broadleaf, jungle, savanna (PR `:352-385`). One
  grower, `leafy_crown`, serves all three (PR `:1451`). Height, trunk and lean are still a short
  function per kind (PR `:1757`, `:1942`, `:1981`).
- It still has a few tests on table values to tell kinds apart. Make those table fields before the
  table gets many rows [I].
- Vintage Story also uses one tree generator with a settings file per tree
  ([research §2.4](voxel-trees-2026-12-16.md)) [S, via our earlier research].

Body plans we seem to need [I]:

| Body plan | Kinds | State |
|---|---|---|
| Branching crown | common trees, cherry, giants, snags (no leaves) | PR #426 |
| Tiered cone | conifers | built |
| Stem with fronds | palms | new |
| Hanging strand | vines, hanging moss | new |
| Water strand | kelp, seagrass | new |
| Small special shapes | cactus, stump, log | built |

So about three new growers, then every further kind is a row.

### C: a library of skeletons

- Dynamic Trees stores a tree's branch shape as a short code of 3-bit steps (six directions, fork,
  return) and replays it
  ([JoCode.java](https://github.com/DynamicTreesTeam/DynamicTrees/blob/release/1.21.1/common/src/main/java/com/dtteam/dynamictrees/worldgen/JoCode.java),
  read at `8bf66d83`) [primary source].
- SpeedTree advises a few base models per tree, varied by turn, size and colour
  ([docs](https://docs.speedtree.com/doku.php?id=keeping_memory_usage_low)). The page refused our
  fetch, so this rests on search snippets [U].
- **What it would save us** [I]: growing time, and cache memory. PR shapes are already in the
  tree's own frame, so a cached tree could be "library number, anchor, frame, size" instead of all
  its shapes.
- **What it would not save:** bricks, scene memory, or per-Voxel tests. The tree is still
  rasterised into the grid.
- **Library size** [E]: 20 kinds × 64 skeletons × 150 shapes × 48 B = 9.2 MB.
- **Costs:** repeats in a forest; one-sided or wind-bent crowns need extra tricks (hide limbs,
  shear). It must be built from the seed the same way everywhere (ADR 0003).
- **Verdict:** not now. First measure growing time per tree and low-end cache misses on PR #426.

### D: reusing bricks between trees

- Two trees give the same brick only if their Voxels match exactly. Ours almost never do: each
  anchor is at any point, its frame follows "up" on a sphere, its yaw is free, its leaves are carved
  by its own seed, and it merges with the ground and neighbours [I].
- Sparse voxel DAGs do share equal blocks and cut node counts by one to three orders of magnitude
  ([Kämpe, Sintorn, Assarsson 2013](https://www.cse.chalmers.se/~uffe/HighResolutionSparseVoxelDAGs.pdf)),
  on static yes/no voxel grids [primary source]. It says nothing about our edited, multi-Material
  trees. We did not measure how often our brick masks repeat [U].
- The other route is instancing: one stored model, placed many times. John Lin seems to do this
  ([research §3](voxel-trees-2026-12-16.md)) [I]. We rejected it for M1b so that Edits work on
  Plants like any Voxel (same file, `:408`). The low-end tracer has no ray queries, so it would need
  its own two-level trace. NVIDIA warns that heavily overlapping instances, like a forest, hurt ray
  tracing ([RTX best practices](https://developer.nvidia.com/blog/?p=50632)) [primary source].
- **Verdict:** no.

## 3. Trees that know their surroundings

The rule that keeps every brick and level in agreement: a tree may read things that are a **pure
function of the seed and a place**. It may read a neighbour's **site** (where it stands, its kind,
a rough size). It must not read a neighbour's **grown shape**, or growing would chase itself [I].

| What it reads | How | Cost per tree | Tag |
|---|---|---|---|
| Slope | Already in the site (`spot.slope`) | none | [I] |
| Ground tilt | 3 ground heights, as ground cover does (`trees.rs:2107`) | about 4 µs | [E] 3 × 1.4 µs |
| Wind | A function of place from the Climate's wind pass (`world_map.rs:616`). Whether the baked map keeps a direction to read was not checked. | near zero if kept | [U] |
| Forest edge, cheap | The copse noise, or the Biome at a few points | under 1-2 µs | [E] |
| Real neighbours within about 10 m | Sites of the nearby cubes | about 30 µs uncached; about one more pass over candidates if sites are cached and shared | [E] about 10 ground cubes × 2 candidates × 1.5 µs |

To do real neighbours cheaply, split the work in two: a small cached **site** (anchor, kind, rough
size), then the **shape**, which reads the sites around it [I]. A site does not depend on the
brick's level, so all levels agree.

Two limits hold whatever we read:

- A tree that leans or spreads away from a neighbour must stay inside its layer's side reach.
- Each neighbour read widens the ring of sites by up to one cube, at every level.

## 4. Giants, vines and kelp

### Reach

Each layer has one reach: up, side and down (`trees.rs:358`). Trees: 42 m up, 12.5 m to the side
(`trees.rs:148-150`). It is used three ways:

1. every brick reads all cubes a tree could stand in and still reach it (`trees.rs:2192`);
2. a brick of air within 42 m of the ground must ask before it can be called air
   (`planet.rs:1896-1903`). `main` pays 1.76× the bricks on the spawn ring for this
   (resource-audit `:644`) [M];
3. the Spawn region's top rises by the whole reach if any tree reaches it (`planet.rs:1649`,
   `trees.rs:2259`).

**Cubes in the box one brick reads** [E]. From `plant_box`: along each axis, (length of the brick +
reach) ÷ cube size + 1, multiplied. "Up" along one axis, or along the diagonal (worst case). This
counts the box; blocks that hold only sky or rock are skipped cheaply (`trees.rs:1209-1215`), so
real work is lower. The level 7 figure agrees with the audit's measured "about 5 500".

| Brick level | Today: 42 / 12.5 m | One global reach 105 / 20 m | Extra for a giants' layer: 105 / 20 m in 25.6 m cubes |
|---:|---:|---:|---:|
| 0 | 196 - 553 | 967 - 4 051 | +35 - 106 |
| 5 | 618 - 1 390 | 2 062 - 6 742 | +62 - 164 |
| 7 | 4 756 - 8 359 | 9 617 - 22 017 | +225 - 467 |
| 8 | 21 571 - 34 254 | 34 116 - 65 008 | +697 - 1 260 |

So one global giant reach costs **2 to 7 times the cubes** near and mid range. A separate layer
costs **about 3 to 20% more cubes** [E].

**Recommended:** a third `Layer` for giants, with a larger cube (25.6 m), its own reach, its own
cache, and few candidates. `Layer` already gives each set of Plants its own candidates, reach and
cache (`trees.rs:345-385`). The cube size is one shared constant today and would become per layer.
Test the rarity draw early, so most candidates cost nothing [I].

A smaller step, already on the follow-up list: give each Biome its own tallest Plant
(resource-audit `:878`). It helps short Biomes but not the ones with giants.

### What a giant itself costs

All [E], very rough. A 100 m tree is 5× the height of a 20 m one, so about 25× the leaf surface if
clumps stay the same size.

| | 20 m tree | 100 m giant | Working |
|---|---|---|---|
| Shapes | about 100 | about 2 500 | 25× |
| Cache bytes | about 5 KB | about 120 KB | × 48 B |
| Mixed level-0 bricks, if all near | about 2 500 (research estimate) | about 60 000 | 25× |
| Scene bytes at level 0 | about 0.35 MB | about 8 MB | × 140 B |

This is fine for a few rare giants on 4 GiB. Watch low end. Each brick also tests every live shape
of the tree (`trees.rs:2345`), so a giant wants its shapes grouped by limb, or bigger clumps. `f32`
local coordinates stay precise enough: at 2 000 Voxels the step is about 0.0002 Voxel [E].

Trees stop at level 8 (12.8 m Voxels). A giant could be kept one or two levels further cheaply in
its own layer [I].

### Vines and hanging moss

- **On trees:** grow them as part of the host tree. No new reach, no neighbour question [I].
- A strand is one Voxel wide. As single capsules, 100 strands a tree are 100 shapes, about 4.8 KB
  [E]. Better: one "curtain" shape that picks strand columns by hash.
- Thin strands fill many bricks a little, which is the worst case for memory. A 10 × 10 × 5 m
  curtain is about 7 800 level-0 bricks, about 1 MB [E: 25 × 25 × 12.5 bricks × 140 B].
- They should drop out above level 1 or 2 by the width rule, so they cost only near.
- **On cliffs:** today a Plant anchors on the ground along "up". A wall anchor is a new rule. Its
  cost was not studied [U].

### Kelp and seagrass

This is more than a grower [I]:

- Plants are refused where water stands (`trees.rs:1547`) and only fill air.
- The sea's all-water bricks are returned before Plants run (`planet.rs:1071-1082`), and a uniform
  brick gets no Plants (`planet.rs:1003`). So water bricks are free today.
- The loader skips deep water, and reads bricks it never made as water (ADR 0014). Kelp needs a
  "no kelp within reach" proof there, like `air_below` for air, or Edits and the drawn world
  disagree.
- ADR 0014 draws the bed only to 2 m (low end) to 8 m (high end) from above. Deeper kelp is not
  seen until we have an underwater view.
- **Memory** [E]: a mixed water and kelp brick is about 136 B (all 512 Voxels set, two Materials:
  34 words) against nothing for uniform water. A 100 × 100 × 15 m bed with strands in 16% of its
  bricks is about 370 000 bricks, about 50 MB at level 0. If strands touch every brick, about
  300 MB. Cap kelp by depth, density and level.

Seagrass is ground cover height: levels 0 to 2, on the bed, far cheaper. It hits the same water
shortcuts.

## 5. Materials

- A Material id is 16 bits (`crates/brick-store/src/brick.rs:11`). The GPU record is 64 B
  (`crates/render/src/gpu_materials.rs`).
- A brick stores a palette of **only the Materials in it** (`crates/render/src/scene.rs:1-60`). One
  Material: no per-Voxel index. Two: 1 bit per set Voxel. Three or four: 2 bits. Five to sixteen:
  4 bits.
- So **more kinds do not make bricks bigger**. A trunk already holds bark and wood. Only bricks
  where two kinds or two leaf shades meet grow, by at most about 64 B [I].
- **Limit:** a test keeps defined Materials × 4 within 1 023, so **255 Materials**
  (`scene.rs:96`, `:1411`). There are about 80 today.

| Choice | New Materials [E] | GPU table | Verdict |
|---|---|---|---|
| 20 kinds × (bark, wood, 3 leaves) | 100 | 6.4 KB | Fits (about 180 of 255) |
| Also 8 builder colours of wood per kind | 160 more | 10 KB | **Over the limit** |
| 8-16 wood colours shared by all kinds | 8-16 | about 1 KB | Fits |

Recommendation: bark per kind (share where two look alike), wood colours from one shared set, leaf
shades shared between kinds where possible. All wood still counts as wood in recipes.

## Weaker PCs (input for #504)

Levers that exist today, best saving first:

| Lever | What it changes | Effect [M unless said] |
|---|---|---|
| Far-tree levels (`plant_levels`, floor 2 on low end, `planet.rs:100`, `:517`) | No tree shapes past level 2; a tint instead | No-GPU low-end cold fill: 1 375 s (all levels, before the fix) → 431 s (floor 4) → **265 s** (floor 2); `main` 242 s (resource-audit `:848-858`) |
| Level bands inside a tree (PR) | Fewer shapes far away | Levels 7-8 from 1.45-3.7× slower to at or under `main` |
| Ground cover share (`COVER_DENSITY` 0.35-1.0, `trees.rs:174`) | Fewer clumps near you | Cover adds at most about 20 MiB [E, audit] |
| Site cache size (1/128 of memory) | Automatic | Bigger trees mean fewer cubes held (4 480 → 3 000) |

- On low end, scene memory is not the first thing to run short: about 216 MiB held against 512.
  **Loading time and the settle are** [I, from the table above].
- A new far-distance lever that is cheap to add: fewer levels or fewer shapes for giants and vines
  only.
- Thinning **trees** would need the same candidate-rank trick ground cover uses, so a thin set is a
  subset of the full one. It would remove trunks you can walk into, so other players would disagree.
  Do not thin near trees [I].

## Ranked recommendation

| # | Do | Cost or saving | Tag |
|---:|---|---|---|
| 1 | One grower per body plan, a table per kind. About 3 new growers. | Per new kind: a table row, about 5 Materials (320 B GPU). Run time about unchanged. | [I] |
| 2 | Every kind has level bands and a shape budget, checked by `plant_level_cost` against `main`. | Keeps levels 7-8 at or under `main`; without it 1.45-3.7× | [M] |
| 3 | Giants in their own layer. Do not raise `UP_REACH`. | +3-20% cubes read, against 2-7× | [E] |
| 4 | Surroundings from slope and noise first; neighbour **sites** only if the look needs it. | near zero; then about 30 µs a tree uncached | [E] |
| 5 | Bark per kind, shared wood colours and leaf shades. | stays under 255 Materials | [E] |
| 6 | Vines as part of the host tree, one curtain shape. | about 1 MB per big curtain tree at level 0 | [E] |
| 7 | Kelp as its own ticket, with the water proofs and a memory cap. | tens to hundreds of MB if uncapped | [E] |
| 8 | Skeleton library: only if measured growing time or low-end cache misses hurt. | about 9 MB library; shrinks cache; no brick saving | [E] |
| 9 | No brick reuse or instancing. | | [I] |

## What is not known

- PR #426's final head: no quiet timing, no 4090 run, no low-end run, no scene memory figure.
- Growing time per detailed tree. It decides whether a skeleton library is ever worth it.
- Shapes per tree at level 0 on the PR. The cache bytes suggest about 230 shape records' worth per
  non-empty cube (11 154 ÷ 48), counting reserved space.
- All giant, vine and kelp figures. Nothing like them exists in the code.
- Whether the baked world map keeps a wind direction.
- How server and client will fingerprint bricks when ground cover share differs.

A cheap next step for someone allowed to build: on PR #426's final head, time `grow` alone per kind
and count shapes per tree. Those two numbers settle rows 2 and 8.
