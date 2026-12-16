# Research: how voxel games make trees and vegetation read well, and what #403 should do

2026-12-16. Written for [#403](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/403) (gaps in crowns) after the playtest of `main` (9ccf113): the bushes read well, and the big trees read as lollipops. Sources were checked on 2026-12-16. There are no pictures in the repo; every source is linked.

**Tags.**
- **[P]** primary: read in the source code, the paper, or the developer's own post, video or transcript.
- **[S]** secondary: a guide, wiki or summary by someone else.
- **[I]** our inference or judgement.
- **[E]** our estimate, with the working shown.
- **[U]** looked for and not verified.

**Budgets.** You raised the scene memory limit on 2026-12-16 from 704 MiB to **4 GiB on the default profile and 2 GiB on the low end** (the 2 GiB is provisional): "we can optimize and reduce the budget later once we have all the scope built in." `main` uses about 491 MiB since #380. #403's text still says 704 MiB; this report sizes everything against the new limits, and still gives each step's memory cost.

## TL;DR

1. **Everyone whose trees read well makes the crown out of the branches.** Leaves sit only at the ends of the last, thinnest branches: Veloren, Vintage Story, Dynamic Trees, Twilight Forest and Weber–Penn all do it. The gaps, the uneven silhouette and the per-tree variety then come for free. Spheres placed on the trunk are what the lollipop is. #403's direction is right; this sharpens it from "smaller clumps" to "**clumps only at twig tips, on a recursive skeleton**".
2. **Scale is the reason the bushes work and the trees don't.** A good bush is about 20 Voxels across, with a ragged shell 2–4 Voxels deep. That is the Minecraft ratio of 4–7 blocks per clump. An 8 m crown is 160 Voxels across, so the same shell is a fuzz. Clumps of 0.5–1.5 m (10–30 Voxels) put the crown back at the scale where our Voxels read.
3. **Three scales of break-up.** Big masses (a limb's cluster, 3–5 m), medium clumps (0.5–1.5 m) and small breaks (1–4 Voxels). Today we have the big and the small and are missing the medium. Builders call the failure modes "broccoli", "hedge on a stick" and "bottle brush".
4. **Hollow crowns.** Dynamic Trees caps the leaves to 4 deep from the top (it "smothers" the rest). Real crowns are a leaf shell about 1–2 m deep with bare limbs inside. That shows the limbs from below and saves bricks: the interior becomes air, not uniform leaf.
5. **Weber–Penn plus Veloren is the algorithm for #403.** It is a recursive, per-level parameter table: forks partway up, `split_range`, a golden-angle spiral (about 137.5°), child length and radius about 0.6–0.75, a radius blend for taper, curvature in segments, and per-tree scale and straightness. It needs only `+ − × ÷ sqrt`, with turns from constant rotation pairs. Space colonization is good but iterative; save it for later.
6. **The level rule bloats leaves at distance.** It says "a part shows while it is at least 1/8 of a Voxel wide, then at least half a Voxel in radius". That is right for wood, and wrong for 0.5–1.5 m clumps:
   - at level 5, a 0.5 m clump is drawn with a 0.8 m radius, about 27× its volume;
   - at level 8 every clump is gone, so a tree of clumps would vanish, against your 2026-12-11 "keep far trees" decision.
   
   #403 needs a **level-aware crown**: clumps where they are at least about 2 Voxels across, then limb-cluster masses, then a coverage-preserving crown envelope.
7. **John Lin's dense forests were made with about 6 cm Voxels, essentially ours** (§3). His building grid is "16^3 voxels" per Minecraft-style block. His 2019 scene was "5 million blades of grass, thousands of flowers and hundreds of trees". Our trees per hectare and our canopy cover already match his. What we lack:
   - the crown structure (#403);
   - **a wall-to-wall grass fur**, about 20–50× denser than our tuft clumps;
   - a middle storey of bushes and young trees;
   - per-plant shade variety.
   
   Against the new 4 GiB / 2 GiB budgets the memory fits easily. Generation time and the settle are what to watch (§7).
8. **Avoid:** a 3D noise carve of today's big blobs as the main fix (costly per Voxel, and the holes don't relate to branches), more sphere lobes, a lighter wood Material for branches, and `new Random()`-style unseeded draws (Regions Unexplored).

---

## 1. Our trees today, and why they read the way they do

From `crates/planet-gen/src/planet/trees.rs` on `main` (generator 21):

- **Broadleaf** (`Builder::broadleaf`):
  - Height `8 + 22u²` m. The trunk is three capsules, `BARK` up to `clear` (0.38–0.5 of the height) and then a `WOOD` leader, all straight.
  - The crown is one top ellipsoid `crown·0.85` wide (`crown = min(0.2·h + 1.5, 8)`), plus 4–6 lobes `crown·0.6` wide.
  - Each lobe hangs on one straight `WOOD` capsule from `clear·(0.75..1.0)` on the trunk, out at `crown·(0.45..0.6)`. So all the branches leave from the top 25% of the bare bole: **the umbrella**.
  - `heading()` draws random directions, but the lobe heights are `phase = (heading + k) % 1`, evenly spaced.
- **Colour.** Branches are `WOOD` (tan) and the trunk is `BARK` (brown): the "lighter tan" in the screenshots.
- **Leaves.** `Shape::Blob` is solid. `prim_has` breaks only a shell `SHELL = 2–4` Voxels deep, with the chance depth/shell per Voxel, and only at `size <= BREAKS_UP_TO = 2`. On an 8 m lobe this is a 10–20 cm fuzz on a smooth ball: the "fuzzy sphere".
- **Bush** (`cover.rs::bush`): 0.5–1.5 m tall, 3–5 twigs from the root to the clumps, each clump `width·0.45`. That is 10–30 Voxels across with the same shell. **This is why the bushes read well [I]:** the ragged shell is 10–20% of the clump's radius, so it breaks the silhouette, and the twigs sit under the clump, where they show.
- **Levels.** `MAX_LEVEL = 8` (12.8 m Voxels). A part shows while `width·8 ≥ size` and is drawn at least half a Voxel in radius (`Tree::depth`). Beyond level 8 the forest is a tint of the canopy (`canopy_tint`).
- **Placement and density.**
  - `SITE_CELL` is 6.4 m with `SLOTS = 2`, so one candidate per about 20 m².
  - Temperate forest: broadleaf 0.5 and conifer 0.15, about **325 trees a hectare** [E: 0.65/20 m²]. The canopy covers 70–92% of the ground, from 1 m Voxels seen from above (`the_canopy_covers_the_share_of_the_ground_that_the_biomes_ask_for`).
  - Jungle: 0.12, about 60 a hectare with 220 m² crowns. Boreal: conifer 0.5, about 250 a hectare, 50–72% cover.
- **Cost today** (`docs/perf/resource-audit.md`, "The Plants (#205)"):
  - The forest set is 13.05 µs a brick against 5.24 without Plants.
  - A level 8 forest brick is 845 µs (mean). Trees, built once per 6.4 m cube in the shared `Sites` cache, are reused by every brick they reach.
  - The scene went from 503 to 640 MiB with trees (before #380).

**The one-line diagnosis [I]:** the crown is modelled at the scale of the whole tree (5–8 m lobes) while our Voxel is 5 cm. Every source below that reads well models the crown at the scale of the clump at a twig's tip: 4–7 blocks in Minecraft, 2–5 blocks in Veloren, 10–30 Voxels for us.

---

## 2. Sources

### 2.1 John Lin

See §3, the deep section.

### 2.2 PlanetSmith

**Links.**
- [Steam page](https://store.steampowered.com/app/2539340/PlanetSmith/).
- The devlogs on YouTube:
  - [world-generation episode](https://www.youtube.com/watch?v=FRPGY-Ovdjs) (biomes and tree placement, 11:01–14:40);
  - [block format episode](https://www.youtube.com/watch?v=eqU7rPSe0Js) (grass cards, 6:34);
  - ["5 years" retrospective](https://www.youtube.com/watch?v=-QL42dGHsmY) (cutout leaves at 8:54; the structure editor at 14:54).
- Transcripts pulled with yt-dlp.

**Technique [P].**
- **Trees are hand-built.** They are built in a **structure editor**: "collections of blocks that can be placed into the world as a single object during generation. That makes it easy to create things like trees and buildings, which would be too difficult and expensive to procedurally generate from individual blocks" (5-year video, 14:54–15:13). There are "quite a lot of variations for the generator to choose from" (world-gen episode, 12:45).
- **Placement is a jittered grid with a minimum gap.** The world is split into 6×6 cells, and each tree sits somewhere in the inner 4×4, "so there has to be at least a two unit space between trees". A hash picks the tree type (13:39–14:01). The aim is "random but not too random", because "a tree will [steal] the light of its surrounding area".
- **Leaves and grass.** Leaves are a cutout material on blocks (8:54). Grass is "grass cards" (6:34).

**From frames [I].**
- The blocks are at Minecraft scale (about 1 m).
- Trees are a few blocks across: blocky conifers and boxy broadleaf crowns.
- From orbit, forests read as dark green specks on green.
- A later devlog's slide shows a 4×4×4 "LOD2 array" kept beside each 16³ chunk ("about 1% more"). That is a majority-style coarse level **[U: which video it is from was not identified]**.

**Take [I].**
- PlanetSmith is our target for **scope**, not for the look of vegetation. Its trees are authored props at 1 m blocks.
- Two things transfer:
  - The **minimum-gap placement**. Our cube lattice with `SLOTS` already does the same job. Keep it when #403 makes crowns wider and more open, so that two clumpy crowns don't merge into one blob.
  - **Hand-picked variety** from a set of variants. #403's habits (R1) are the procedural version.

### 2.3 Veloren (Rust, open source): the closest procedural model to what #403 wants

**Links.**
- [world/src/layer/tree.rs](https://gitlab.com/veloren/veloren/-/blob/master/world/src/layer/tree.rs): `ProceduralTree` and `TreeConfig`.
- [world/src/all.rs](https://gitlab.com/veloren/veloren/-/blob/master/world/src/all.rs): `ForestKind`, `leaf_color`.
- [assets/world/style/colors.ron](https://gitlab.com/veloren/veloren/-/blob/master/assets/world/style/colors.ron).
- All at commit `e9bd5eb5` (2026-12-13).

**Technique [P].**
- **Trunk.** Its direction is `(rand(-1..1), rand(-1..1), 10).normalized()`, a small per-tree lean, plus four root segments pointing down.
- **Branches recurse to `max_depth`.** For each of `splits` children (a range, so the count is fractional per tree):
  ```rust
  let dist = lerp(rng(0..1), i/(splits-1), proportionality);          // random vs even spacing
  let screw = sin/cos(screw_shift + i*TAU*0.618) on (x_axis, y_axis);  // golden-angle spiral
  let split_factor = lerp(split_range.start, split_range.end, dist);   // where along the parent
  let tgt = lerp(start, end, split_factor) + lerp(rand_vec3, screw, proportionality);
  let branch_dir = lerp(tgt - branch_start, dir, straightness).normalized();
  child_len = len * branch_child_len * (1 - (split_factor - 0.5) * 2 * branch_len_bias);
  child_radius = radius * branch_child_radius;
  ```
- **Taper.** The radius blends from the parent's to the child's along a segment (`branch_child_radius_lerp`).
- **Leaves only at `depth == max_depth`.** They form an ellipsoid around the *nearest point on the twig segment* (a capsule of leaves along the twig, z scaled by `leaf_vertical_scale`), not a sphere at a node.
- **Sampling.** Per voxel, it walks the branch graph and skips subtrees whose box misses the voxel.
- **Species are just parameter rows:**
  - Oak: `trunk 11×1.5, child_len 0.75, child_radius 0.75, leaf_radius 2–2.5·log_scale, straightness 0.3 + crowding·0.3, max_depth 4, splits 4.25–6.25, split_range 0.75–1.5`.
  - Birch: `depth 4, splits 1.75–2.5, straightness 0.6, leaf_vertical_scale 0.5`.
  - Acacia: `leaf_vertical_scale 0.2`, the flat crown.
  - Pine: `depth 1, splits 34–35, straightness −0.25` (drooping whorls), `proportionality 1`.
- **Per-tree variation.**
  - `scale *= 0.8 + 0.5·r²`.
  - `log_scale = 1 + log2(scale)`, so leaf size grows only logarithmically with tree size: big trees get *more* clumps, not *bigger* ones.
  - Straightness follows how crowded the forest is.
- **Colour.** The leaf colour mixes 80% a field at the tree's position and 20% a field at the voxel: one tree reads as one colour, with speckle.

**Why it reads well [I].** Veloren's block is about 1 m, so its 2–5-block leaf capsules are the same number of Voxels as our 0.5–1.5 m clumps. Branch points spread along the parent. The golden-angle screw avoids both even spacing and clumping on one side.

**Take.**
- The whole scheme is a near-direct template for `broadleaf`.
- Clump size should **not** scale with tree size; the number of clumps should. That is `log_scale` in Veloren, where today we scale `crown` with height.
- Leaves as a capsule around the last twig make clumps elongated along the twig, not round.
- Mix the leaf colour mostly per tree.
- Its `sin/cos` are not allowed under ADR 0003; use the constant-rotation trick in §2.10.

### 2.4 Vintage Story

**Links.** [Wiki: Modding:Trees](https://wiki.vintagestory.at/Modding:Trees) (1.19.8); the code in vsessentialsmod: [TreeGen.cs](https://github.com/anegostudios/vsessentialsmod/blob/master/Systems/WorldGen/Standard/ChunkGen/8.GenVegetationAndPatches/Treegen/TreeGen.cs) and [TreegenBranch.cs](https://github.com/anegostudios/vsessentialsmod/blob/master/Systems/WorldGen/Standard/ChunkGen/8.GenVegetationAndPatches/Treegen/TreegenBranch.cs). The vanilla `treegen/*.json` are not public **[U]**; a mod's [walnut.json](https://github.com/captanredbeard/Biodiversity/blob/master/bdtree/assets/game/worldgen/treegen/walnut.json) shows the syntax.

**Technique [P].**
- **Width and leaves.**
  - A branch walks and loses `widthloss` each step until `width < dieAt`.
  - It places a log while `width ≥ 0.3`, then "branchy leaves" (leaf blocks with twigs inside) from 0.3 to 0.1, then plain leaves. **The leaves are where each branch has thinned out.**
- **Branch points.**
  - Children start once `reldistance ≥ branchStart`, then recur at `branchSpacing·(1 − reldistance)`, so they crowd toward the tip.
  - `branchQuantity` uses its fractional part as a chance.
  - Siblings are kept at least `min(π/5, var/5)` apart in heading.
- **Bending.** `gravityDrag` droops horizontal branches. `angleVertEvolve` and `angleHoriEvolve` curve a branch as it grows.
- **Per-depth table.** `branches[]` holds settings per depth, and the last row is reused.

**Take.**
- A **twig-plus-leaf band** between wood and leaf: the last 10–20% of a terminal branch carries leaf around it, so twigs show *inside* the clump's lower edge. This is what our bush already does by accident.
- A minimum heading gap between siblings (no two limbs on one side).
- Gravity droop proportional to how horizontal and long a branch is.

**Not to take [I]:** its gaps are partly the alpha-cutout texture on 1 m blocks, which we can't use.

### 2.5 Gabe Rundlett's gvox_engine (6.25 cm Voxels: our scale)

**Links.**
- [gvox_engine](https://github.com/GabeRundlett/gvox_engine) (`LOG2_VOXELS_PER_METER 4`, so 6.25 cm **[P]**).
- [generate.comp.glsl](https://github.com/GabeRundlett/gvox_engine/blob/master/src/voxels/animation_playground/generate.comp.glsl) and [brushes.glsl](https://github.com/GabeRundlett/gvox_engine/blob/master/src/voxels/brushes.glsl).
- Videos: [Procedural Voxel Trees](https://www.youtube.com/watch?v=N18MHngl8Ug), [Autumn Maple Trees](https://www.youtube.com/watch?v=A9bVHSTy7Mc) and [Animated Voxel Flowers and Trees](https://www.youtube.com/watch?v=NlXC8w_oqfU), whose description says "heavily inspired by John Lin's art-style".

**Technique [P].** Trees are SDFs from Inigo Quilez's primitives.
- **Branches.**
  - Taper `rad·(1 − 0.8·t)`.
  - A wobble `pos.xz += sin((rand + y)/len·10)·0.25·rad`.
  - Joints by smooth union.
  - Rings of 6, 5 and 3 branches, each with its own random height offset and tilt.
- **Leaf clump.** A sphere of radius 1.6 m at the tip plus four satellite spheres at 0.9×, about 1 m off.
- **The key step: noise erosion of the leaf volume.** A voxel is leaf only if `leaf_dist + fractal_noise(p, scale 6.5)·5 < 0`, which cuts a jagged, gappy edge. The brush version uses per-voxel white noise.
- **Normals.** Leaf normals are `normalize(0.4·tree_normal + clump_normal)`, so a crown shades as soft masses, not as single Voxel faces.

**Take.**
- At our scale, his crowns read as masses because the *edge* of each clump is eroded at a frequency of about half the clump, not per Voxel. Our `SHELL` breaks are per Voxel (white noise), which is a fuzz.
- **#403 should break each clump's edge at a frequency of about 20–40 cm.** It can do that cheaply with a few hashed "bite" spheres per clump rather than fractal noise per Voxel (§4, R4).
- The blended canopy normal is a renderer idea for later (§6).
- His 3 m clumps are too big for the look we want.

### 2.6 Douglas Dwyer

[Devlog #22](https://www.youtube.com/watch?v=YTZBFz3Et40) **[P, transcript]**: when a volume is uploaded, surface Voxels of grass or leaf generate rasterised "decorations" (a blade, a group of leaves) composited onto the ray-marched image, which sway: "there are no voxels moving". No video on how he generates trees was found **[U]**.

**Take:** none for #403. A non-voxel leaf layer doesn't fit the path-traced pure-Voxel scene (ADR 0002).

### 2.7 Asset-built trees: Lay of the Land, Teardown, Hytale, Enshrouded, Voxel Plugin, Cube World

- **Lay of the Land** ([Steam news API](https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?appid=2776090&count=200&maxlength=0), [forest video](https://www.youtube.com/watch?v=wQgkubpaV7w)):
  - It mentions "LOD fading … to reduce visual pop-in" and a placement overhaul so trees "look much more natural", plus "the biomes modelset".
  - No write-up on generation was found **[U]**; the trees look like hand-made model sets **[I]**.
- **Teardown** ([modding docs](https://www.teardowngame.com/modding/)) **[P]**:
  - Assets are made in MagicaVoxel, with no foliage material.
  - The docs' tree example splits the crown and trunk into two objects to avoid empty space.
- **Hytale** ([2019 worldgen intro](https://hytale.com/news/2019/1/worldgen-introduction), [2020 landscape post](https://hytale.com/news/2020/6/a-closer-look-at-landscape-generation-in-hytale)) **[P]**: hand-built prefabs (3,785 counted then) placed like ground cover.
- **Voxel Plugin** ([v1 spawners](https://docs.voxelplugin.com/1.2/core-systems/voxel-spawners), [v2 foliage](https://docs.voxelplugin.com/knowledgebase/foliage/)) **[P]**: instanced meshes, not Voxels.
- **Enshrouded, Cube World:** no primary source on trees was found **[U]**.

**Take [I].** The best-looking voxel trees are mostly *authored*. We are procedural by decision (#14; and #130 rules out others' assets). So the procedural rules have to supply the authored traits: hierarchy, uneven spacing, a clear trunk silhouette, clumps at the tips. Teardown's crown/trunk split is the bounding-volume idea we already have per Prim (`Prim::sphere`).

### 2.8 Procedural World, "Lean Trees" (2013)

[procworld.blogspot.com/2013/08/lean-trees.html](https://procworld.blogspot.com/2013/08/lean-trees.html) **[P]**. Thin trunks vanish at coarse LOD. The fix was shifting each tree to line up with the grid of the coarsest level that should still show its trunk: "the limit is not … how thin a feature can be, but how close two thin features can be."

**Take:** we already solve "thin parts vanish" with the 1/8-then-half-a-Voxel rule (ADR 0002). Snapping is not needed for wood.

### 2.9 Minecraft vegetation mods and builders

**Dynamic Trees** ([repo](https://github.com/ferreusveritas/DynamicTrees), commit `8bf66d83`) **[P]**:
- **Thickness from the tips, by the pipe rule.** Each block's radius is `sqrt(Σ child r²) + tapering` ([BasicBranchBlock.java L320–348](https://github.com/ferreusveritas/DynamicTrees/blob/8bf66d83ac3a707fe482782fe21d2cb732527c66/common/src/main/java/com/dtteam/dynamictrees/block/branch/BasicBranchBlock.java#L320-L348)), with radius 1–8 sixteenths of a block and oak `tapering 0.3`.
- **World generation doesn't simulate.** It replays a pre-grown skeleton (`JoCode`, 3-bit direction codes: 16 codes per radius, 4 rotations) ([JoCode.java](https://github.com/ferreusveritas/DynamicTrees/blob/8bf66d83ac3a707fe482782fe21d2cb732527c66/common/src/main/java/com/dtteam/dynamictrees/worldgen/JoCode.java)).
- **Leaves.** It stamps a small **leaf cluster** (5×4×5, corners cut, hollow at the branch; [LeafClusters.java](https://github.com/ferreusveritas/DynamicTrees/blob/8bf66d83ac3a707fe482782fe21d2cb732527c66/common/src/main/java/com/dtteam/dynamictrees/systems/cell/LeafClusters.java)) at *every* branch end.
- **Smother.** It then removes any leaf more than 4 below the top of its column run (`smotherLeavesMax`, [JoCode.smother](https://github.com/ferreusveritas/DynamicTrees/blob/8bf66d83ac3a707fe482782fe21d2cb732527c66/common/src/main/java/com/dtteam/dynamictrees/worldgen/JoCode.java#L398)): **a hollow canopy** whose underside shows the branches.
- **Take:**
  - the pipe-rule radius (sqrt only);
  - one small clump per tip;
  - **cap the leaf depth under open sky** (bricks saved, limbs shown);
  - optionally, a library of pre-grown skeletons replayed by a hash pick and rotation.

**Biomes O' Plenty** ([repo](https://github.com/Glitchfiend/BiomesOPlenty), commit `42b8112c`) **[P]**: [BigTreeFeature.java](https://github.com/Glitchfiend/BiomesOPlenty/blob/42b8112c7f105916f4f909d16e4413142b84aba5/common/src/main/java/biomesoplenty/worldgen/feature/tree/BigTreeFeature.java) ports vanilla's "fancy oak".
- **Foliage cluster points come first.** Each layer above 0.3 of the height gets `1.382 + (density·h/13)²` points at a random angle, out to `shape(y)·(rand + 0.328)`.
- **Then a straight branch to each point**, leaving the trunk at `clusterY − horizontalDistance·0.381`, so branch points are staggered for free and longer branches leave lower.
- **Clusters are small:** discs with radius 2, 3, 3, 2.
- **Colour.** `BasicTreeFeature` mixes a quarter of the leaves from an alternate block.
- **Take:** "scatter clump points in the envelope, then grow a branch to each" is the cheapest route to irregular crowns; fix its straight, untapered branches.

**Oh The Biomes We've Gone** ([repo](https://github.com/Potion-Studios/Oh-The-Biomes-Weve-Gone), [tree library](https://github.com/CorgiTaco-MC/Oh-The-Trees-Youll-Grow)) **[P]**:
- Each tree is a trunk-base template, plus a random-height straight run, plus a canopy template (43 species; oak has 3 trunks and about 18 canopies).
- The result is rotated, and the placeholder leaves are swapped for a list of leaf providers (mixed colour).
- **Take:** combinatorial variety from a few parts (trunk variant × height × crown variant × rotation × palette). We can do the same with parametric parts.

**Terralith** ([repo](https://github.com/Stardust-Labs-MC/Terralith), 1.20 branch) **[P]** is a datapack recombining vanilla trunk placers (straight, forking, bending, fancy, giant) with foliage placers (blob, fancy, random spread). Variety comes from a small set of parametric shapes with per-biome parameters.

**Regions Unexplored** ([repo](https://github.com/UHQ-GAMES-MODS/RegionsUnexplored)) **[P]**:
- Hand-coded leaf offsets with corners added at random, plus thin "branch blocks" for twigs.
- **Its corners use `new Random()` with no seed** ([MapleTreeFeature.java](https://github.com/UHQ-GAMES-MODS/RegionsUnexplored/blob/e6d3e7c4160fc1fe73cb8eeaa0ebd47b8fbb4493/src/common/main/java/net/regions_unexplored/world/level/feature/tree/MapleTreeFeature.java)), so they are not reproducible from the seed: a reminder of ADR 0003.

**Twilight Forest** ([repo](https://github.com/TeamTwilight/twilightforest), commit `becc346c`) **[P]**:
- **Canopy tree** ([BranchingTrunkPlacer.java](https://github.com/TeamTwilight/twilightforest/blob/becc346c4ae7c334256dc0ddbf567f3af1270289/src/main/java/twilightforest/world/components/feature/trees/treeplacers/BranchingTrunkPlacer.java#L82)):
  - 3–4 branches, **each one block higher than the last** and turned a further 0.3 of a circle (108°), tilted 36°.
  - Foliage ([LeafSpheroidFoliagePlacer](https://github.com/TeamTwilight/twilightforest/blob/becc346c4ae7c334256dc0ddbf567f3af1270289/src/main/java/twilightforest/world/components/feature/trees/treeplacers/LeafSpheroidFoliagePlacer.java#L65)) is a flattened spheroid plus a **"shag" of 24 small 2×2 clusters** over its surface. They are placed by drawing z uniformly in [−1,1] with a ring radius of `sqrt(1−z²)`: sqrt only.
- **Hollow tree** ([HollowTreeLargeBranch.java](https://github.com/TeamTwilight/twilightforest/blob/becc346c4ae7c334256dc0ddbf567f3af1270289/src/main/java/twilightforest/world/components/structures/hollowtree/HollowTreeLargeBranch.java#L90)):
  - **Medium branches start at 30–60% of a large one**, at length ×0.6 and **alternating sides**.
  - Each medium branch carries 1–3 small shoots (×0.3) and 1–3 leaf balls of radius 2–3, plus one at the tip.
- **Blob metric.** [`drawBlockBlob`](https://github.com/TeamTwilight/twilightforest/blob/becc346c4ae7c334256dc0ddbf567f3af1270289/src/main/java/twilightforest/world/components/structures/hollowtree/HollowTreePiece.java#L120) uses `max + ½·mid + ¼·min` of |d|: a sqrt-free rounded blob with ragged corners.
- **Take:**
  - The **three-level large/medium/small hierarchy with its fractions**: children start at 0.3–0.6 of the parent, at length 0.6× and then 0.3×, on alternating sides.
  - The Archimedes surface scatter for "shag" on a clump.
  - A cheap blob metric if sqrt per Voxel ever shows in a profile.

**Builders' rules** ([minespecs custom-trees guide](https://minespecs.com/blog/custom-trees-guide/), [9Minecraft](https://guides.9minecraft.net/basics/how-to-build-trees/), [AstroWorld](https://guide.astroworldmc.com/how-to-build-a-custom-tree), [Conquest Reforged 1.5.2 notes](https://www.conquestreforged.com/news/conquest-reforged-v-1-5-2-mc-1-20-1), [VoxelSniper `/b gt`](https://intellectualsites.gitbook.io/fastasyncvoxelsniper/brushes/environment-brushes)) **[S]**:
- **Trunk:** the base is a 3×3 with the corners cut, with **2–5 root buttresses** 3–8 blocks long ("one long dominant root, two medium, one stub"). It narrows 3×3 → 2×2 → 1×1, and "a branch that starts 2×2 should be 1×1 within four blocks".
- **Limbs:** they leave at **50–60% of the height**, at a run-to-rise of 2:1 to 3:1; "three to five major limbs is plenty".
- **Clumps:**
  - Discs **wider than tall** (5–7 across, 2–3 thick), staggered 2–4 blocks in height.
  - Keep each clump's core solid and thin only at the edges.
  - Leave sky gaps between clumps.
  - Let a few leaves hang below the mass, and mix 2 leaf types for colour.
- **The named failures:** "broccoli" balls, perfect circles, symmetry, the "bottle brush", and the "hedge on a stick" (all clump tops at one level).
- **Conquest's palette** has distinct blocks for branch, thin branch, branch tip, mossy log and leaf variants.
- **Not found [U]:** "Tree Giant", "ArborCulture", goBrush tree brushes.

**Take [I].** In voxel terms: clumps wider than tall and staggered in height; the trunk narrowing in steps; the limbs leaving at half the height and running out more than up; buttress roots. Our lollipop breaks every one of these rules.

### 2.10 Algorithms, and how each maps to our float rules

ADR 0003 allows only `+ − × ÷`, `sqrt` and comparisons. Rust's IEEE `f64` ops are correctly rounded and not fused into FMA unless `mul_add` is written, so the following are deterministic on every machine, as long as they run on the CPU in a fixed order **[I]**.

- **Weber & Penn 1995**, "Creation and Rendering of Realistic Trees", SIGGRAPH '95 ([PDF](https://courses.cs.duke.edu/fall02/cps124/resources/p119-weber.pdf)) **[P]**:
  - **Structure.** A parameter table per level of recursion:
    - curvature in `nCurveRes` segments (S-curves with `nCurveBack`, plus jitter `nCurveV`);
    - splits per segment (`nSegSplits`), with a **fractional count spread by a carried error term**;
    - children at `nDownAngle`, rotated by `nRotate` ("any number near 140 degrees works well"; negative means alternating sides);
    - a crown-shape envelope (`ShapeRatio`), `nTaper` and a pruning envelope.
  - **Distance.** It fades **items in groups** (16 stems, 4 leaves) so that "resolution waves" don't sweep across a forest.
  - **Mapping [I].** O(segments) per tree, no global iteration: **the best fit for #403.** Turns need no trig:
    - use constant `(cos, sin)` pairs written as float literals (the 137.5° spiral is one constant pair applied repeatedly by a 2D rotation, `x' = cx − sy`, `y' = sx + cy`);
    - or the rational circle `((1−t²)/(1+t²), 2t/(1+t²))` with `t` from the hash, which is `+ × ÷` only and gives a random angle.
    - The error-carry trick turns `splits = 2.4` into a deterministic 2, 3, 2, 2, 3 …
- **Space colonization**, Runions, Lane & Prusinkiewicz 2007 ([EG diglib](https://diglib.eg.org/handle/10.2312/NPH.NPH07.063-070)) **[P]**:
  - **Method.** N attraction points ("hundreds or thousands") fill the crown. Each iteration, every point pulls its nearest node within `dᵢ`, and the node grows a step `D` along the normalised mean direction (tropism: `(n̂ + g)/|n̂ + g|`). A point dies within `d_k`.
  - **Parameters.** Few points and a large `d_k` give sparse, irregular crowns.
  - **Radii.** `rⁿ = Σ rᵢⁿ`, with n from 2 to 3.
  - **Mapping [I].** All `+ × ÷ sqrt`. Deterministic if points and nodes iterate by index and ties go to the lower index. **But it is iterative: iterations × points per tree, serial within a tree.** We build trees per 6.4 m cube *on demand for every level up to 8*, and a level 8 brick reaches about 500 trees [E: (102 + 25 m)² × 325/ha], so SC's cost per tree hits every coarse brick.
  - **A strong later option** (§6) if each skeleton is cached or replayed (Dynamic Trees' JoCode idea): a few hundred pre-grown skeletons per kind, picked by hash, scaled, rotated and jittered.
  - Placing its points in clump-sized sub-volumes gives the gaps directly.
- **L-systems**, Prusinkiewicz & Lindenmayer, *The Algorithmic Beauty of Plants* (1990; [free PDF at algorithmicbotany.org](http://algorithmicbotany.org/papers/#abop)) **[S]**. Deterministic rewriting, with the turtle's turns as rotation tables and stochastic rules drawing from `hash(tree, module index)`. For a voxel tree they add nothing over Weber–Penn's table but string bookkeeping **[I]**.
- **Pipe model / Leonardo's rule** ([Eloy 2011, PRL 107 258101](https://arxiv.org/abs/1105.2591): exponent 2 from wind loading) **[P]**. Use `r_parent = sqrt(Σ r_child²)` from the tips down, plus Dynamic Trees' small constant taper. The tips are 1–2 Voxels in radius (5–10 cm), and the trunk follows from the number of tips. Tip-first radii make the trunk thickness follow the crown's size, which reads "right" without tuning **[I]**.
- **Rasterising wood** **[I]**. A tapered capsule per segment, as `Shape::Limb` already does. A gentle bend is a quadratic Bezier per limb: control point = midpoint + bend·⊥ + droop·(−up), sampled into 3–5 capsules (de Casteljau is `+ ×` only). Capsule chains have no seams, because each joint is a sphere.
- **Leaf-clump placement** **[I]**:
  - one clump at each tip of the last order, plus 0–2 along the last 30% of that twig (Vintage Story's "branchy leaves" band);
  - flattened (`rz ≈ 0.55–0.75·rx`), centre offset up by about 0.2·rz (leaves sit on top of twigs);
  - a deterministic spacing test against earlier clumps in build order (reject or shrink a clump whose centre is within `0.8·(ra + rb)` of an accepted one), which keeps sky gaps without a Poisson pass.

### 2.11 Distance: how others keep trees reading far away

- **Distant Horizons** ([core](https://gitlab.com/distant-horizons-team/distant-horizons-core), `FullDataSourceV2.determineMostCommonValueInColumnSlice`) **[P]**:
  - Each level keeps the **most common non-air** block per vertical slice ("always overwrite air to prevent holes"), so canopies fill in solid and spread sideways.
  - Dynamic Trees show only as sticks in it ([GitLab #671](https://gitlab.com/jeseibel/distant-horizons/-/issues/671)) **[S]**.
- **Voxy** ([Mipper.java](https://github.com/MCRcortex/voxy/blob/1db539c05e86e9d655f4ba4af1a349ef239c938f/src/main/java/me/cortex/voxy/common/world/other/Mipper.java)) **[P]**:
  - 2×2×2 → 1 where **any non-air child wins**: an OR, so thin parts survive and canopies bloat a little each level.
  - Opacity-aware mipping is a TODO in its own comments.
- **Research:**
  - [Bruneton & Neyret 2012, "Real-time Realistic Rendering and Lighting of Forests"](https://diglib.eg.org/items/9de7c594-877a-4d97-a2e0-bcab5acb10bf) ([video](https://www.youtube.com/watch?v=4Ghulpp6CPw)) **[P]**: near trees are individual, far ones are a shader on the terrain for "the combined subpixel effects", with a smooth transition and no popping. That is the role our `canopy_tint` plays past level 8.
  - [Heitz & Neyret, HPG 2012](https://diglib.eg.org/handle/10.2312/EGGH.HPG12.125-134) **[S]**: prefiltered coverage in voxel octrees.
  - Loubet & Neyret 2017, "Hybrid mesh-volume LoDs" **[S]**: sub-voxel surfaces such as foliage become a volume density.
  - Weber–Penn's per-item fading **[P]**.
- **For us [I].** There are two failure modes, and we sit at both ends:
  - **Majority** (ADR 0002's rule for the edited pyramid: a coarse Voxel is solid when at least half its children are) *erodes* a gappy crown. At 40% leaf fill, coarse crowns thin out and vanish.
  - **The generator's "1/8 wide, then half a Voxel"** *bloats* it. A 1 m clump is drawn 1.6 m wide at level 5 and 6.4 m wide at level 7, and is gone at level 8 (1 m < 12.8/8). So a tree of only clumps grows as you leave, then vanishes at 13–26 km, which breaks your 2026-12-11 "keep far trees".
  
  The cure is **coverage-preserving levels** (§4, R3): each level draws the largest structure that is at least about 2 Voxels across, with its volume or coverage kept within about 1.5×. That is the same tolerance as ADR 0012's Formations rule ("in volume within 1.5× below 4 Voxels across").

### 2.12 Painterly reference: Ghibli-style masses

[GVAAT, "How to Paint Ghibli Backgrounds"](https://gvaat.com/blog/how-to-paint-ghibli-backgrounds/), [mclelun, "Anime Tree Tutorial"](http://www.mclelun.com/2015/10/anime-tree-tutorial.html) and [mattarang/ghibli-treejs](https://github.com/mattarang/ghibli-treejs) **[S]**:
- **Masses.** Leaves are painted as masses, with a lit side and a shadow side kept apart. The interior is darker because the sky can't reach it.
- **Distance.** "Don't show leaf patterns on distant trees" (noise).
- **Procedural version (ghibli-treejs).** Clumps at branch tips, grouped into larger masses.

**Take [I].** In a path tracer, separated clumps give exactly this: lit tops, self-shadowed undersides and a dark interior, with no art pass. That is only true if the clumps are separate and the interior is hollow; a solid ellipsoid has one lit side and one terminator. Since you want the Ghibli cumulus for clouds (1d), the crowns sharing that "massed" read is consistent.

---

## 3. John Lin's vegetation, and closing the density gap

You said on 2026-12-16 that John Lin's vegetation "looks absolutely phenomenal and the density of vegetation and trees is very impressive. maybe not the art design but everything else is a goal for us to achieve." So this section is about **density, richness and technique**, not his palette of red, magenta and orange trees.

### 3.1 Sources

Everything here was pulled on 2026-12-16 with yt-dlp (descriptions, comments, frames) and Twitter's syndication endpoint. None of his vegetation videos has a caption track, so the only spoken words are in the descriptions.

| Key | Source | What it gives |
|---|---|---|
| L1 | [@ProgrammerLin, 23 Dec 2019](https://x.com/ProgrammerLin/status/1209000354676760576) and its clip | "**5 Million blades of grass, thousands of flowers and hundreds of trees** coming together to make one #voxel scene … 100% #rtx using the … Vulkan ray tracing extension." The clip shows his editor UI (see below). |
| L2 | ["Path Traced Voxel Project – it all started with a single arch"](https://www.youtube.com/watch?v=VQv1OEm_www), 6 Mar 2020 | "making path tracing noiseless and run 20x faster (**60fps HD!**)" |
| L3 | ["Exploring an Infinite Voxel Forest"](https://www.youtube.com/watch?v=1wufuXY3l1o), 16 Jun 2020 | From a "small, fixed voxel scene" to a procedural world that "expands infinitely". He wants to improve "the tree generation as a whole". He moved from RTX to "a custom ray tracer written with Vulkan Compute … an extremely lightweight acceleration structure that actually allows for this type of dynamic scene". |
| L4 | ["Animated Voxel Trees"](https://www.youtube.com/watch?v=BObFTsNeeGc), 27 Sep 2020 | Trees blowing in the wind (covered in `vegetation-wind.md`). |
| L5 | ["The most fun I've had working with voxels"](https://www.youtube.com/watch?v=2iP4qR8supk), 19 Dec 2020 | "By default, there is a grid and shape size of **16^3 voxels so players more familiar with mining and crafting** will have no trouble transitioning." |
| L6 | ["Voxel Summer Forest Meadows"](https://www.youtube.com/watch?v=CnBIq9KRpcI), 26 Dec 2020 | "butterflies, new flowers, **improved scene composition**, improved terrain gen, and the return of **falling leaves**" |
| L7 | ["New Voxel Engine Reveal – Crystal Islands"](https://www.youtube.com/watch?v=8ptH79R53c0), 13 May 2021, and his pinned comment | See below. Detailed in [inspiration-john-lin-crystal-islands.md](inspiration-john-lin-crystal-islands.md). |
| L8 | ["The Perfect Voxel Engine"](https://voxely.net/blog/the-perfect-voxel-engine/), voxely.net, Sep 2021 | "Generating voxel vegetation by converting 'seed data' into voxels"; "We don't want to store vegetation growth state deep underground in some cave"; per-voxel albedo and normal attributes; hardware-RT BLAS and TLAS instances with intersection shaders per format. |

**L7 in full.**
- **Description:** "An 8x (512 cubic) detail increase with animation support, high compression rates"; vegetation from "PlantFactory/PlantCatalog … converted and processed into voxels"; "Ray-traced world generation that could easily place trees, grass, flowers … in sunlight, on cave walls, in big open areas"; "**object intersections occurring**"; a "level-of-detail threshold"; the island "generated once upon startup … about a minute".
- **Pinned comment:** "**3GB of VRAM**". A month later he shelved "micro-voxels" for the "pixel art" style.

### 3.2 Voxel size: his dense forests are at our scale

- **The "pixel art" engine** (2019–2020; the one he went back to): about **6 cm Voxels [I, from L5]**. Building defaults to a 16³-Voxel shape so that Minecraft players feel at home, which makes a 16-Voxel cube the stand-in for a 1 m block. That is 1/16 m ≈ 6.25 cm. The frames agree: grass blades are 1 Voxel wide and a few tall, and flowers are 2–3 Voxel blobs.
- **Crystal Islands** is "8x" finer, so **about 0.8 cm [I]**. The earlier research guessed 1–3 cm from branch thickness.

**This is the most important finding of the section.** The forests the user is pointing at were made with **Voxels almost exactly our 5 cm**. The density is not something only a finer Voxel can buy. It comes from what is generated and how it is drawn.

### 3.3 How he reaches the density

**Grass: a dense fur of single-Voxel blades over all the ground.**
- **Stated:** 5 million blades in the 2019 scene (L1).
- **Seen in the 2019 clip [I]:** the editor panel has **"Sculpt" and "Grass" modes**, a brush **radius of 15** and a **"Flower Chance 0.025"** slider. So grass is applied over surfaces as a layer, and about 2.5% of blades become flowers. Two frames show the options panel reading about 98 fps and "107.3 (9.32ms)".
- **In every frame from L1, L3 and L6 [I]:**
  - The grassy ground is covered **wall to wall**: blades 1 Voxel wide, about 3–8 Voxels tall (20–50 cm), every one or two Voxels.
  - There are two or three greens per blade and lighter tips.
  - Grass grows up the sides of boulders and around tree roots, and carries on under the canopy.
- **[E] density.** 5 M blades over a fixed scene of a few hundred metres across (the size is not stated) works out to roughly **50–250 blades a square metre**, a blade every 1–2 Voxels. That matches the frames.

**Trees: hundreds per scene, procedural or voxelised assets, placed as objects.**
- **Old engine [I, from frames of L1, L3 and L6]:**
  - Crooked trunks fork into 3–5 limbs, which fork again.
  - Crowns are **many pom-pom clumps of about 1–2 m**, with sky between them.
  - The clump edges are a scatter of loose leaf Voxels (a stochastic edge, much coarser than our `SHELL` fuzz), and falling leaves drift (L6).
  - **One colour per tree.** Several species and colours mix in one view.
- **Crystal Islands [P]:** the trees are voxelised PlantFactory models (L7). The same broadleaf tree, lupin, cycad and conifer **repeat** throughout ([crystal-islands research](inspiration-john-lin-crystal-islands.md), "the same … shapes repeat"), and "object intersections" happen.
- **Inferred, medium confidence:** placed plants are **instances of a few voxel models**, each an object in a top-level acceleration structure (L8 names "the top level instance" and BLAS geometry). They are not unique Voxels baked into one grid. Repeating models is how a scene of 256K³ fits in 3 GB.
- The 2020 compute engine's "lightweight acceleration structure" (L3) is consistent with many dynamic objects too.

**Undergrowth and life [I, from frames of L3 and L6].** Between the trees, every gap holds something:
- bushes about 1 m and **young trees of 2–5 m**;
- big fern-like plants;
- flower drifts in one colour, and mushroom caps;
- butterflies and falling leaves (L6).

The forest has **three layers**: the canopy, a middle storey of bushes and small trees, and the ground's grass and flowers.

**Placement [P, L7]: ray-traced world generation.** Plants are placed by what a ray sees: in sunlight, on cave walls, in open areas. That is why the scene composition looks deliberate (L6's "improved scene composition").

### 3.4 Distance, canopies and shimmer

- **[P]** Crystal Islands mentions a "level-of-detail threshold" and "lighting refresh rates" as tuning knobs, and a temporal-only denoiser. Nothing else is published.
- **[I]** His scenes are small: a "small, fixed voxel scene" (L3), and an island generated at startup (L7). The farthest views are a few hundred metres, so he never had to solve canopies at 5–25 km.
  - Distant crowns in the frames simply merge into a lumpy, many-coloured canopy.
  - Grass at distance reads as a textured green carpet.
  - Shimmer is hidden by temporal accumulation and by motion blur in the video encode.
- **For us** this means his look gives no answer past a few hundred metres. Our levels (§2.11, R3) and `canopy_tint` remain our own problem. The far-landscape look is ours to design: forests as a lumpy, many-shade canopy at 1–5 km, then the tint.

### 3.5 Memory and performance, and what they mean for us

- **His numbers [P]:**
  - 2019 (RTX): about 98–107 fps in the editor (L1's UI).
  - March 2020 (RTX): "60fps HD" (L2).
  - May 2021: 3 GB of VRAM for the island (L7).
  - **No GPU model is ever stated** [U].
- **Why the comparison is uneven [I]:**
  - He keeps a *small world in memory* and *repeats models*.
  - We keep a *whole Planet* at 18 levels, with every plant generated into the bricks from the seed (ADR 0002, ADR 0003).
  - We don't instance plants: `dynamic-content.md` and `vegetation-wind.md` rejected rigid instances for vegetation in M1b, so that Edits work on plants like any Voxel. ADR 0011 stamps pieces into bricks.
  - Our "instancing" is regeneration: unedited bricks are a cache rebuilt from the seed. **So density costs us generation time and resident bricks, not storage**, and it costs only in the levels where the plants are drawn.
- **Where the scene memory goes, measured on `main`:**
  - Trees took the scene from 503 to 640 MiB (#205, 4090), before #380.
  - Ground cover (#273, levels 0–2 only, about 30% of grassy ground in patches) came with **at most about 8 MiB** (640 → 648 MiB, between runs that also include other merges).
  - Cover is cheap in scene memory because the ground bricks at levels 0–2 are mixed already, and those levels are a small, near part of the scene.
  - The cost of cover was **generation**: twice the bricks generated on the low end, and the settle at its 120 s cap (vision review §4).
- **Against the new budgets** (4 GiB default, 2 GiB low end, `main` about 491 MiB): his density fits our memory with room to spare. What will hurt first is **generation time, the settle and edit latency**, which the vision review already flags.
  - Every density step below states its generation cost as well as its memory.
  - The low end keeps thinning ground cover through `COVER_DENSITY` (0.35 at 4 threads, 1.0 at 12 and up), and may thin trees (your 2026-12-12 decision).
  - The low end has 4 GB VRAM and no ray queries, so the compute tracer pays per Voxel step. Grass blades add steps near the ground, so thin them first there.

### 3.6 The gap, from `main` to his density

The figures for `main` are from `biomes.toml`, `trees.rs` and `cover.rs` at 9ccf113. His are **[E]** from frames.

| | `main` today | John Lin (old engine) | Gap |
|---|---|---|---|
| Voxel | 5 cm | about 6 cm | none |
| Trees per hectare, forest | about 325 (Temperate forest 0.65 × 1 per 20 m²), 250 boreal, 60 jungle | "hundreds" per scene; about 200–400/ha **[E]** | **none**: ours is as dense |
| Canopy cover, forest | 70–92% (test bounds) | about 50–80% **[E]** | none |
| Crown structure | 4–6 smooth 3–8 m lobes on an umbrella | forked limbs, many 1–2 m clumps, sky gaps, loose-leaf edges | **large → #403** |
| Colour variation | one leaf Material per kind | one colour per tree, many trees side by side | **medium → #403 R5** (shades, not his hues) |
| Grass on grassy ground | clumps of 7–14 cone tufts, 1 clump per about 11 m² (Lush valley 0.45; Temperate forest 0.25 → 1 per 20 m²); about 30% of ground inside a clump, **about 2–5 blade-equivalents/m² [E]** | wall-to-wall single-Voxel blades, **about 50–250 blades/m² [E]** | **very large: about 20–50×** |
| Flowers | drifts as a cover kind (0.04–0.3 of candidates) | about 2.5% of blades ("Flower Chance 0.025") plus drifts | medium |
| Middle storey (bushes, young trees) | bushes 0.12 in forest (1 per about 42 m², about 240/ha); no young trees | bushes and 2–5 m young trees in every gap **[E]** | **large** |
| Ground cover past the near field | none past level 2 (`COVER_MAX_LEVEL`, 20 cm Voxels, the nearest few hundred metres); the ground is its Material | small scenes; carpet to the edge | ours: by design, but nothing replaces it far away |
| Life | none | falling leaves, butterflies (L6) | renderer and particles, later |
| Low end | cover at 0.35 of `main`'s | n/a (RTX-only for the fine engine, L7) | ours scales; keep it |

**In one line:** our trees are already as many as his. What is missing is **the crown's structure (#403)**, **the grass fur**, **the middle storey**, and **variety in colour and life**.

### 3.7 What makes his density read [I]

1. **The ground is never bare.** The grass fur continues under the trees, up the rocks and around the roots. A forest reads as dense when the ground between the trees is busy, more than when the trees are closer together.
2. **Three layers.** Canopy, middle storey and ground, so that every view has something at every depth.
3. **One clump scale everywhere.** Tree clumps, bushes and flower drifts are all about 1–2 m masses of small Voxels, so the whole scene has one consistent grain.
4. **Variety by individual.** Each tree, bush and drift has its own shade, so the eye counts individuals.
5. **Light does the rest.** Path-traced sun through gaps makes dappled light on the fur, which reads as depth. Our #402 (translucency) and #403 (gaps) are exactly this.

---

## 4. What makes trees read well at voxel scale (synthesis)

1. **Clump scale fixed to the Voxel, not to the tree.** A clump is 10–30 Voxels across, with its edge broken at a few Voxels. A big tree gets *more* clumps, not *bigger* ones (Veloren's `log_scale`). This is the bush's ratio, and the reason the bushes work.
2. **The crown is the branching.** Leaves only at the tips of the thinnest branches. The silhouette, the gaps and the variety follow from the skeleton (Veloren, Vintage Story, Dynamic Trees, Twilight Forest, Weber–Penn).
3. **Hierarchy of three to four orders:** trunk → limbs (3–5) → branches → twigs. Each child starts partway along its parent (0.3–0.9 of its length, staggered), has a length of about 0.6–0.75 of the parent and a radius by the pipe rule, alternates sides or follows the golden angle, and droops more the longer and more horizontal it is.
4. **The trunk tells the species.** A flared base and buttress roots; a split at 40–60% of the height into a few leaders for broadleaf trees (decurrent), or a leader through to the top for conifers (excurrent); a slight lean and S-curve; one bark Material everywhere.
5. **Hollow, massed crowns.** A leaf shell 1–2 m deep under open sky, empty inside, so from below you see limbs against the sky and dark undersides of lit masses. Path tracing then supplies the Ghibli shading for free.
6. **Clumps wider than tall, staggered in height**, a few hanging lower. No common top plane ("hedge on a stick"), no round ball ("broccoli").
7. **Variety is combinatorial:** habit (2–3 archetypes per kind) × size × limb count × split heights × lean × clump size × leaf shade. Colour is mostly per tree, with only a little per clump.
8. **Distance keeps coverage, not shape.** At each level, draw the largest structure that is at least about 2 Voxels across (clumps → limb masses → crown), with its volume within about 1.5×. Never let small parts inflate to half a Voxel each, and never let a tree vanish before the tint takes over.

---

## 5. Recommendations for #403, ranked

Each has the expected look, the rough cost, and how it fits our rules. The costs **[E]** are worked from today's broadleaf (h = 20 m: crown about 5.5 m, envelope about 700 m³ = about 11 k level-0 bricks of 0.064 m³, of which about 2.5 k are a one-brick shell of mixed bricks and about 8 k uniform leaf). A one-Material mixed brick is about 140 bytes in the scene (`resource-audit.md`: 35 words); a uniform brick is a flag.

**R1. A recursive skeleton for `broadleaf` (Weber–Penn levels with Veloren's rules).** *Must have; the core of the ticket.*
- **Trunk.**
  - Lean `(rand, rand, 10)` normalised, as in Veloren.
  - An S-curve from 3–4 capsules on a quadratic Bezier: control-point offset 2–6% of the height, droop 0.
  - A flare: a short capsule 1.3× wide at the foot, as `stump` already has. Roots and buttresses are §6.
- **Habit, drawn per tree from 2–3 archetypes:**
  - (a) **decurrent spreading**: the trunk forks at 35–55% of the height into 2–4 leaders, 25–45° from vertical (oak, maple);
  - (b) **excurrent**: a leader to about 90% of the height, with 5–9 laterals staggered from 30% up (ash, birch-like, taller and narrower);
  - (c) rarely, **multi-stem**: 2–3 trunks from the foot.
- **Each order** (limb → branch → twig):
  - 2–4 children (fractional, by error-carry);
  - starting at `split_range` 0.35–0.95 of the parent, never at one point;
  - turned by the golden-angle pair, plus a hashed jitter of up to ±25°;
  - down-angle 25–55° from the parent, smaller for the dominant child;
  - length 0.6–0.75×; radius by the pipe rule with one dominant child (a 0.6–0.7 share);
  - an upward bend for the dominant child (tropism `+up·k`, renormalised) and a droop for the rest, growing with length.
  - Three orders below the trunk, ending in twigs of radius 1–2 Voxels (5–10 cm), which the level rule keeps to about level 3–4.
- **Material.** `BARK` for every part. Drop `WOOD` from trees (it stays for twigs inside bushes, where it is meant to be paler).
- **Look.** Visible limbs that split partway up and fork outward, getting thinner; a different skeleton per tree; no umbrella.
- **Cost.**
  - Wood bricks barely matter: a trunk is about 1–2% of a tree's bricks.
  - The Prims per tree go from about 12 to about 60–120 capsules. `Prim` is about 130 bytes, so about 15 KB a tree in the `Sites` cache against `CUBE_BYTES = 8 KiB` per cube: **update `CUBE_BYTES` and the `SITE_MEMORY` floor test, or the low end's 40 MiB cache thrashes.**
  - Build time is O(prims) per tree. Keep it under about 10 µs a tree **[E]** so a level 8 brick (about 500 trees reached, each shared with a few bricks) doesn't regress much past 845 µs: no SC here.
- **Rules.** Only `+ − × ÷ sqrt`; turns from constant pairs and the rational circle; `Dice` draws in a fixed order; `debug_assert!` on `UP_REACH` / `SIDE_REACH` as now.

**R2. Clumps only at the tips, bush-scale, flattened and spaced.** *Must have.*
- **Placement.**
  - One clump per last-order twig tip, plus 0–2 along its last 30% (Veloren's capsule-of-leaves or Vintage Story's branchy band).
  - Radius 0.3–0.75 m, **independent of tree size**; flattened `rz = 0.55–0.75·rx`; offset up by 0.2·rz.
  - Reject or shrink a clump within `0.8·(ra + rb)` of one already accepted.
- **Hollow crown (Dynamic Trees' smother, recast).** No clumps nearer the trunk axis than about 45% of the crown's radius, except a few "water-sprout" clumps on the limbs (Twilight Forest's balls along the branch). Only twigs reach the outer 1–2 m, so this mostly falls out of R1.
- **Look.** Bush-sized masses with sky between them from below and the side; limbs visible inside; dark undersides; an irregular outline per tree.
- **Cost** (level 0, h = 20 m):
  - Today: about 2.5 k mixed + 8 k uniform bricks ≈ 0.35 MiB of mixed bricks.
  - With a 1.5 m leaf zone over the same outer surface (about 400 m² × 1.5 m ≈ 600 m³ ≈ 9.4 k bricks, about 80% touching a clump): about 7–8 k mixed bricks ≈ 1.0–1.1 MiB, and the uniform core becomes air.
  - **About 3× the mixed bricks per crown at levels 0–3** **[E]**; at level 4 and up a crown is a few bricks either way.
  - Scaled to the scene: trees and cover added about 140 MiB before #380. If the tree part of it triples at the fine levels, expect **+150 to +300 MiB** [E, low confidence], so about 650–800 MiB in all. That would have broken 704 MiB; it fits 4 GiB and 2 GiB easily. Measure it as #403 asks.
- **Rules.** As today: wood first; `Shape::Blob` unchanged.

**R3. Level-aware crowns: coverage, not inflation.** *Must have, or #403 makes far trees worse.*
- **Each leaf structure carries its level band.**
  - **Clumps** are drawn at levels where a clump is at least about 2 Voxels across (0.5–1.5 m clumps: levels 0–3, plus level 4 for the biggest).
  - **Limb masses:** one flattened ellipsoid per limb or branch, fitted to its clumps' bounding box and **shrunk so its volume is the clumps' total volume** (`r_mass = r_box · cbrt(ratio)`, which needs a cube root; or `sqrt` on the area if coverage is matched as seen from the side). These are drawn at levels 4–6.
  - **The crown envelope**, shrunk the same way, is drawn at levels 7–8.
  - One width test decides: a structure shows at the levels where it is 2–16 Voxels across, the level below that takes the next structure up, and wood keeps today's rule.
- **Gaps at coarse levels.** Within a limb mass or envelope, drop coarse Voxels by `hash(cell) < 1 − fill`, where fill is the clumps' volume over the mass's volume. Keep about 70% so the outline stays ragged without speckle. This is the "dither by coverage" idea, deterministic per cell.
- **Look.** A far forest keeps its massed, lumpy canopy texture at 1–5 km (levels 4–6), at the scale of limbs. Trees don't swell as you fly away or vanish before level 8.
- **Cost.** It makes coarse levels **cheaper** than today: fewer, bigger prims per tree at levels 4–8, since `shapes_in` skips the clumps by width. Bricks at levels 4–8: about the same.
- **Rules.**
  - **Replace** the leaves' use of the "1/8, then half a Voxel" rule (keep it for wood) and amend ADR 0002's Plant sentence. This is a deliberate rule change, recorded in the ADR.
  - **The cube root:** avoid it by matching *area*, not volume (`r = r_box · sqrt(area_ratio)`, sqrt only). Or use a bisection on `r³`, which is only `+ × ÷` and comparisons.

**R4. Break each clump's edge at clump scale, not per Voxel.** *Should have.*
- **Bites.** Keep `SHELL`'s per-Voxel breaks (they are what the bushes have). Add 3–6 hashed "bite" spheres per clump, each 0.25–0.4 of the clump's radius, centred on its surface: a Voxel inside a bite is air. This is Gabe Rundlett's noise erosion at a fraction of the cost (a few sphere tests per Voxel near the clump, not octaves of noise).
- **Shag** (optional). Twilight Forest's surface scatter: 4–8 tiny 1–3-Voxel clumps over each clump's lower half, a few hanging below the mass.
- **Look.** Clumps read as lobed leaf masses, not as balls.
- **Cost.** About 10% more Voxel tests near clumps; bricks unchanged (they are mixed already).

**R5. Per-tree variety beyond the skeleton.** *Should have; cheap.*
- `scale = 0.8 + 0.5·r²` (Veloren).
- Straightness from crowding: the density of the Biome row.
- Clump radius per tree within 0.3–0.75 m.
- A **leaf shade per tree** from 2–3 leaf Materials per kind (e.g. `LEAVES`, a yellower one, a bluer one). One Material per tree keeps nearly every brick single-palette; only bricks where two crowns touch get a 2-entry palette (+1 bit per set Voxel, at most +64 bytes).
- **Look.** A forest of distinct individuals, with colour patches readable at 1–5 km.

**R6. The other kinds**, with the same machinery and different rows:
- **Conifer.** Keep the stacked silhouette, but build each tier as a whorl of 4–8 drooping branches (straightness < 0, Veloren's pine) carrying flat needle pads 0.3–0.6 m thick at their outer halves. Leave a gap of 0.3–1 m between tiers on some trees, drawn by hash, and a thin spire on top.
  - **Cost.** Bricks rise like R2's at the fine levels. Today's cones are already mixed throughout their shell, so it is less of a jump.
- **Savanna.** Fork low (30–50% of the height) into 2–4 sinuous limbs (S-curves). The crown is 3–6 **flat plates** (`leaf_vertical_scale` about 0.2) at slightly different heights, not one disk.
- **Jungle.** A tall clear bole (keep the buttresses, which read well). Limbs only in the top 25%, carrying large clumps (0.6–1.2 m). Leave room for lianas (§6).

**Where R1–R6 meet #403's acceptance.**
- **"Sky through the crowns at every tree level"** is R2 at levels 0–3 and R3 at levels 4–8.
- **The brick test** ("the leaf share falls by X, the bricks rise by no more than Y"): with a hollow crown the leaf share falls by roughly 40–60% **[E]** and the bricks at levels 0–3 rise about 2–3×.
- **The scene guard** should become your new 4 GiB / 2 GiB, which #403's text should be updated to say.

---

## 6. What #403 should not do

- **Don't carve today's big ellipsoids with 3D noise as the main fix.** Several octaves per Voxel is the most expensive option per brick, and the holes don't follow branches, so the crown reads as Swiss cheese on a lollipop. If noise is used at all, use it as R4's few bites per clump.
- **Don't add more or smaller spheres to the trunk's top.** That is still an umbrella. The fix is the skeleton.
- **Don't scale the clump size with the tree.** Scale the count (Veloren's `log_scale`).
- **Don't keep the "half a Voxel" floor for leaves at coarse levels.** It inflates sub-Voxel clumps up to 8× in width (R3).
- **Don't use a lighter wood Material for branches** of trees.
- **Don't run space colonization per tree on demand.** It is iterative per tree, and every coarse brick builds hundreds of trees. If wanted, it goes in a replayed skeleton library later.
- **Don't use any trig, `powf` or `exp` in the generator** (ADR 0003): Veloren's `sin/cos` screw becomes a constant rotation pair. No unseeded randomness (Regions Unexplored's `new Random()`), and no iteration over a `HashMap` into output.
- **Don't add per-tree work to a serial path.** Trees are built inside the parallel brick generation through the shared `Sites` cache (AGENTS.md).
- **Don't touch wind, translucency or normals here.** Those are renderer tickets (#402, `vegetation-wind.md`, §8).

---

## 7. Closing the density gap with John Lin: ranked steps

The steps are ranked by look first, as you asked, and sized against the new budgets (4 GiB default, 2 GiB low end; `main` about 491 MiB). **New tickets need your approval: the "new ticket" rows below are proposals, not filed.**

| # | Step | Where | Look | Scene memory **[E]** | Generation and other cost |
|---|---|---|---|---|---|
| D1 | **Branching crowns**: skeleton, tip clumps, hollow crown, level-aware coverage (R1–R4, R6) | **#403** | The biggest single change: trees read as trees, with light through them | +150 to +300 MiB (§5 R2) | More prims per tree; coarse levels get cheaper (R3) |
| D2 | **Grass fur**: wall-to-wall single-Voxel blades on every grassy surface (details below) | **New ticket (proposed)** | Very large: the ground stops reading as a flat Material. It is the main thing the user is seeing in his videos | **+25 to +80 MiB** (levels 0–2 only: blades sit in the mixed surface bricks and the layer of bricks just above; cover's patchy 30% cost about 8 MiB) | Per surface column, no sites: a few hashes per exposed grassy Voxel, inside the parallel brick generation. Thinned on the low end by `COVER_DENSITY`. The compute tracer pays extra steps near the ground: measure on #400's throttled 4090 |
| D3 | **Per-tree and per-plant shade variety**: 2–3 leaf and grass Materials per kind, one per tree, bush or drift; blade shades per blade | Trees: **#403 R5**. Grass and bushes: with **D2** | Medium-large: individuals become countable; far forests get texture | +0 to +10 MiB (2-entry palettes at borders) | None |
| D4 | **Middle storey**: young trees of 2–5 m (the #403 grower at small scale, few orders) and bushes clustered around trunks, at forest edges and in canopy gaps; raise forest bush and fern shares | **New ticket (proposed)**, after #403 | Large inside forests: fills the band between the ground and the canopy | +40 to +120 MiB (young trees as Plants to `MAX_LEVEL`, but small, so they drop out from about level 4–5 by the width rule) | Plants layer: more candidates per cube (a third `Layer` or extra `SLOTS` for the small kind) |
| D5 | **Flowers as a share of the fur**: about 1–3% of blades take a flower Material by Biome (his "Flower Chance"), plus today's drifts | With **D2** | Medium: meadow colour everywhere, not only in drifts | about 0 (in D2's bricks) | None beyond D2 |
| D6 | **Far ground tint for cover**: levels 3–8 take a grass, dry-grass or flower-drift Material on the top Voxel where the cover's density says so (the river and canopy tints' rule: the Material changes, never the shape) | **New ticket (proposed)**, small | Medium at 0.5–10 km: meadows and forest floors stay green and varied instead of going to soil | 0 (Material only) | One lookup per coarse surface Voxel |
| D7 | **Forest-floor litter and moss**: leaf-litter Material under crowns; moss on the upper faces of roots and boulders in wet Biomes (the Crystal Islands caps, crystal research F) | **New ticket (proposed)**, or fold into F3 | Small-medium | 0 | `canopy_tint`-style test per column |
| D8 | **Life**: falling leaves from crowns, butterflies over flower drifts (L6) | **Later**: renderer or particle ticket, after the showcase | Medium in motion | GPU particles, not bricks | Needs the animated-object path the vision review says is missing |

**D2, the grass fur, in more detail** (a sketch for the ticket):
- **Where:** every exposed Voxel of a grassy surface Material (`grassy soil` and the like, by Biome) with open sky over it, at levels 0–2. Not under water, on paths, on steep rock, or where a Plant's wood stands.
- **Blades:**
  - each grassy surface column holds a blade with a chance set by the Biome (meadow 0.6–0.9, forest floor 0.3–0.5, thinned under dense canopy);
  - height 2–8 Voxels from `hash(column)`, shaped by a low-frequency clumping field so that patches are taller or shorter;
  - 1 Voxel wide, leaning by at most 1 Voxel at the tip;
  - 2–3 shades by hash, with a lighter tip Voxel.
  - Our tuft cones stay as the bigger clumps.
- **Levels:** at level 1 a blade is half as many Voxels, and at level 2 a blade is the top Voxel's Material only. Past that is D6.
- **Rules:** a function of the column's ground and a hash, so it is deterministic per Voxel, the same at any thread count, and needs no sites cache. It is generated with the ground, not as Plants, so the sky and air shortcuts stay as they are, bounded by 8 Voxels (40 cm) above the ground.
- **Cost check:** settle, cold fill and edit latency on both profiles (`client bench --streaming --real-time`), plus `gen_cost`, plus the compute tracer's frame time on #400's throttled 4090. Those are the costs that matter, not scene MiB.

**Order** (look first, then the risk to the settle):
1. D1 (#403, now).
2. D2 with D5 and D3's grass part (one ticket).
3. D6.
4. D4.
5. D7.
6. D8 after the showcase.

D2 is the step that most changes how far we are from his look; it should be proposed to you as the next vegetation ticket after #403.

---

## 8. Follow-ups beyond #403 (separate tickets; none filed)

Each needs your approval before it is filed.

- **F1. Roots and buttresses for every broadleaf.** 2–5 root capsules from the flare, 1–3 m out, diving into the ground at 10–25°, one dominant (the builders' rule). Jungle already has fins. Cheap: a few wood prims, at most a few hundred bricks a tree.
- **F2. Leaf colour by clump, and autumn and dry shades by Biome and season.** R5 gives one shade per tree. A second step is a shade per clump from a 3-entry palette (2 index bits in the bricks at clump borders), or a renderer-side hash tint by world cell (zero bricks, but it doesn't follow clumps).
- **F3. Leaf litter and fallen leaves.** A ground Material under crowns, from a `covered`-style test of the canopy over the column (as `canopy_tint` does). Material only, zero bricks. John Lin's falling-leaf particles are §7 D8.
- **F4. Vines and lianas** for jungle and wetland trees: hanging capsule chains from limbs (catenary approximated by a quadratic Bezier), 2–4 Voxels thick, plus moss Material on the upper faces of limbs (by `up` dot).
- **F5. The blended canopy normal** (Gabe Rundlett), shading a leaf Voxel by `0.4·crown normal + clump normal`. This is a renderer change: it needs the clump or crown centre at shading time, for example an extra per-brick or per-Material hint. It pairs with #402's translucency.
- **F6. Wind:** `docs/research/vegetation-wind.md` (Tier A shading flutter, Tier B per-brick sway). Hollow crowns with separate clumps make per-brick sway look right, because a brick is mostly one clump.
- **F7. A skeleton library by space colonization or Dynamic Trees' JoCode.** Grow a few hundred skeletons per kind offline or at start-up (deterministically), and pick, scale, rotate and jitter them per tree. This gives the most natural branching, at a one-time cost. It needs a design note on whether the library is generated (seed-stable) or shipped.
- **F8. Snags, dead branches and broken tops** at 5–10% of trees (a bare twig order with no clumps), so a forest isn't uniformly healthy.
