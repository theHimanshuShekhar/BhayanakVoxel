# Plants that hang from walls and grow in water

Research for #506, 2026-12-23. Code read at commit `cc240280`. Nothing was built or run.

Tags: **[M]** measured by us earlier, **[P]** primary (our code or docs), **[I]** inferred, **[E]** estimated (working shown), **[U]** not verified.

## Summary

| Question | Answer |
|---|---|
| Walls | Grow vines, moss beards and woody ropes **as part of their host tree**. For cliffs, add a thin **clinging skin** on steep faces. Add true hanging curtains from lips and cave mouths last. |
| Water | A new **sea layer** of Plants rooted on the sea floor, for both kelp and seagrass. It fills water Voxels, which become "water with a Plant in it". |
| Dearest part | **Plants in the sea.** It is not one grower. It touches the generator, the loader, the renderer, walking, Dig and the foam. It also takes the most memory. |
| Cheapest fallback | Vines on trees only. Seagrass painted on the sand, kelp as a brown patch on the sea. No swimming through either. |
| Build now | Everything except cave-mouth curtains (better after #298). Final tuning of sea Plants after #301 and #487. |

Choices for you:

1. **Sea Plants as real Voxels, or as colour only.** Real ones are what #501 asks for. Colour only fails "cut a sea Plant and water is left".
2. **Jungle has no walls of its own.** Only two Biomes have Formations, and Jungle, Jungle mountains and Wetlands are not among them. Vines "down wet cliffs" will only lie on steep slopes there, unless we give Jungle mountains leaning cliffs. That changes the terrain.
3. **Dig should stop removing water.** Today the brush takes water Voxels too. Cut kelp would leave a hole of air.

### What it means for the other tickets

**#502 (shapes by eye)**

- Show sea Plants **from above**, with the bed drawn to 2 m and to 8 m. There is no view from under water until M1b-2.
- Submerged parts get a flat lit colour and a depth tint. They get no shade or shadow of their own. Don't prototype a look that needs more.
- Show the cliff skin on a slope of about 30° as well as on a sheer face. On a slope it lies flat. It does not hang.
- The number that sets vine memory is **strands per tree**. Show it as a knob.

**#504 (weaker PCs)**

- Things that can go, in order: sea Plant density, vine strands per tree, then the coarsest level with shapes (2, then 1).
- All of these Plants are walk-through, so fewer of them never changes where you can walk or swim. **[I]**
- Fewer of them does change brick contents between machines. That is the ADR 0003 question #504 already asks. Ground cover density already differs by machine today (`planet.rs`, `cover_density`). **[P]**
- On low end the bed is drawn to 2 m only, so only shallow seagrass and the top of the kelp are ever made or seen.

**#505 (spec and build order)**

| Order | Slice | Waits for |
|---|---|---|
| 1 | "Water with a Plant in it" (Material flag, loader, renderer, walking, Dig, foam), with seagrass as its first user | #502 |
| 2 | Kelp | slice 1 |
| 3 | Vines, moss beards, woody ropes on trees | #502, tree shapes |
| 4 | Cliff skin, and curtains from Formation lips (#302 is built) | slice 3 (shares Materials) |
| 5 | Cave-mouth curtains | #298 |

Every slice bumps `GENERATOR_VERSION` and moves goldens. **[I]**

## 1. What the code does today

- A Plant is grown into a brick from site cubes of 6.4 m. It fills **only air** (`planet/trees.rs:2290-2384`). **[P]**
- Each layer (trees, ground cover) has its own reach up, sideways and down, and its own cache (`trees.rs:358-390`). **[P]**
- A Plant is refused where the ground is under water or less than 2 m above the sea (`trees.rs:1547`). **[P]**
- The sea's all-water bricks are returned before anything else (`planet.rs:1082`). A brick of one Material gets no Plants (`planet.rs:1000-1008`). So water bricks are free today, and no Plant can grow in them. **[P]**
- Ground cover has shapes up to level 2. Trees go to level 8, but low end stops at 2 (`trees.rs:133`, `:168`; `planet.rs:103`, `:515-520`). **[P]**

## 2. Walls

### What walls exist

| Wall | Where | Vines wanted there? |
|---|---|---|
| Tree trunks and limbs | all forests | Yes, the main case |
| Formations: leaning cliffs, arches, sea stacks | only **Glacial peaks** (leaning cliffs) and **Rocky cliff coast** (all three) (`biomes.toml:93`, `:591`) | Glacial peaks is too cold. Jungle, Jungle mountains and Wetlands have `formations = []`. **[P]** |
| Steep Relief | a height field: one height per place, no overhangs. A map slope of 0.55 (about 29°) is the steepest 2.5% (`docs/terrain.md:295`). Cliffs inside one gentle map texel reach 20 m (`:296`). | Yes, but how steep jungle faces really are is **[U]** |
| Cave mouths | today's tube Caves (`planet.rs:1559`). #298 adds more on steep ground, about 1 per km² in hills. | Yes |

### Three ways

**A. Grown with the host tree.** A "curtain" shape on the tree picks strand columns by hash. Moss beards are short strands. Woody ropes loop between two limbs of the **same** tree.

- No new reach, no new anchor rule, no neighbour question. **[I]**
- It cannot loop from one tree to another. That would need a tree to know its neighbour's shapes. Not worth it. **[I]**
- Cost: more shape tests per brick, and new bricks in the air under the crown.

**B. A hanging layer with sites at known lips.** Sites sit on a cliff's top edge, under an arch, or on a cave mouth's roof. Strands fall freely below. It fills only air.

- This is the only way to get a real curtain over a cave mouth or an overhang.
- It needs about 15 m of reach **downward**. A level-0 brick would then read about 4 to 16 site cubes **[E: (0.4 + 15) / 6.4 + 1 ≈ 3 along up, times 1 to 2 each way sideways]**. A tree brick reads 196 to 553 (`plant-kind-cost`, section 4). So it is cheap.
- It needs a new anchor rule from Formations and tubes. `air_below` must not call a brick air where a strand can hang. **[I]**

**C. A clinging skin.** An air Voxel within a few Voxels of a steep face, in a wet Biome, becomes vine where patch noise says so.

- Relief: the brick already has its column heights. Formations: the distance value just outside the surface gives it. No sites, no cache. **[I]**
- It works on any steep face, today.
- It does not hang free. On a 29° slope it is a mat lying on the slope.
- A brick can be above its own ground but next to a taller face, so the `air_below` proof must look a few Voxels wider. **[I]**

**Fallback: paint.** Give the rock face an ivy or moss Material. No new Voxels, no memory.

| Way | Looks like | Memory **[E]** | New work | Can build now |
|---|---|---|---|---|
| A, on trees | curtains, beards, ropes | about 15 MB in jungle; up to 100 MB if heavy | one shape | yes, after #502 |
| B, lips | free-hanging curtains | about 0.4 MB per 100 m of lip | new layer and anchor | lips yes; mouths better after #298 |
| C, skin | mats on rock | under 1 MB per 100 × 15 m face | a small pass | yes |
| Paint | green rock | none | a Material rule | yes |

**Recommendation:** A first. Then C for cliffs. Then B for lips and cave mouths. If only one can be done, do A.

Walking works with no new rule. A walk-through Material reads as air (`sim/ground.rs:486-512`), so the wall behind a vine behaves as before. **[P]** Give vine Materials the same light pass-through as leaves. **[I]**

**Unknown:** how steep and how common jungle cliff faces are; whether a skin looks good or looks like paint; the generation time of all three.

## 3. Water

### Three ways

**A. A sea layer.** A third Plant layer with its own site lattice on the sea floor, inside a depth band. It reuses the shapes, the cache and the level rules. It fills water Voxels only.

- Depth bands from #501: seagrass 1 to 5 m, mostly warm seas beside reefs (reefs exist, #294); kelp 3 to 8 m, cool rocky coasts, tops spreading on the surface.
- Gives real blades, stalks and a canopy.
- It runs on uniform water bricks only after a tight test says a Plant may reach the brick (bed within 8 m of the brick, right Biome). Deep and empty sea stays free. **[I]**

**B. A hash per column inside the water fill.** No sites and no cache. A column is kelp if its hash says so.

- Simple, but only straight stalks. No blades or canopy worth the name.
- "May this brick hold kelp" can only be answered loosely, so many more bricks get made. **[I]**

**C. Colour only.** Seagrass is a bed Material patch on sand. It already shows through the water. Kelp is a brown patch.

- No new Voxels, no changes to loader, walking or Dig.
- You cannot swim through it or cut it.

A fourth way, drawing strands only in the shader, is out: #501 says they are ordinary Voxels.

**Recommendation:** A, for both. Build seagrass first, since it is shallow and small, then kelp.

### The dear part: water with a Plant in it

This is needed by A and B. It is the same work for seagrass alone as for both, so dropping kelp saves memory, not code.

| # | Where | What happens today | What is needed |
|---|---|---|---|
| 1 | `materials/materials.toml` | only `walk_through` | a second flag: this Material stands in water ("waterlogged") |
| 2 | `planet.rs:1000-1008`, `:1082` | uniform water bricks get no Plants | run the sea layer on them when the tight test passes |
| 3 | `planet/water.rs:127` `clear_water` | proves a brick is all water from geometry alone | must say **no** where a sea Plant may stand, or it would be a false proof |
| 4 | `brick-store/lod.rs:115-160` (loader) and `render/scene/select.rs:422` (renderer) | burial rule, below | ask two questions, not one |
| 5 | `sim/ground.rs:486-576` | walk-through reads as **air** | waterlogged reads as **water** |
| 6 | `sim/brush.rs:937` | Dig takes every occupied Voxel, water included | cut sea Plant writes water; water itself is left alone |
| 7 | `render/src/shaders/water.wgsl:139-188` | foam wherever a solid non-water Voxel is beside or just under the surface | skip waterlogged Materials, or every strand near the top gets a foam ring |

**Walking is wrong today for this case.** You were right to ask. In `Footing`, a walk-through Material becomes air in all three readers (`cell`, `content`, `wet`). A swimmer inside kelp would read as standing in air. Row 5 fixes it. **[P]**

**Burial.** A full brick is not drawn or loaded when all six neighbours are full. The exception: a neighbour that is clear water within reach does not count, so the bed under the water is drawn. A brick of water and kelp is full but not clear water. So, with no change, it would **hide the bed under it**: a hole in the sand under each strand. And kelp bricks could be left out, because their water neighbours count as full. The fix: **[I]**

- About a **neighbour**, ask "can you see through it?" (water, or water with a sea Plant).
- About the **brick itself**, ask "is it only water?" (no, if a sea Plant may stand in it).

Kelp deeper than the drawn depth D stays buried and is not made. That is right: you cannot see it, and walking reads it as water either way. Edits still make it from the same seed.

**Unknown:** what share of water bricks near a coast hold a strand; the time to make them; whether flat-coloured blades under tinted water read as kelp; the FLIP score on the water views.

## 4. Edits

| Case | What happens |
|---|---|
| Cut a vine, beard or kelp | Ordinary Voxels go. Land Plants leave air. Sea Plants must leave water (row 6). |
| Cut the limb, rock or stem above | Nothing falls. The rest floats, as trees do today. Felling comes with M3 Debris. **[I]** |
| Coarse levels after an Edit | A coarse Voxel is solid if 4 of 8 children are (`lod.rs:290`). Thin strands vanish into air or water. Water counts as solid there, so kelp turns into water. **[P]** |

## 5. Drawing in both views

| Thing | Primary view and Reference |
|---|---|
| Vines on land | ordinary Voxels, the same in both |
| Sea Plant under the surface | both walk the same straight ray to the bed (`water.wgsl:307`, `pathtrace.wgsl:262-297`). A blade is the first solid that is not water, so it shows as "bed": its own colour, depth tint, no shadow of its own. **[P]** |
| Kelp canopy at the surface | an ordinary solid Voxel, lit and shadowed, matte. No foam (row 7). |
| Depth | drawn to D: 2 m (low end) to 8 m (4090). On low end only meadows at 1 to 2 m and the top 2 m of kelp show. **[P]** |
| Under the water | no view until M1b-2. Swimming through kelp will not look special yet. **[P]** |

So sea Plants need no new drawing code to appear, only the foam fix. **[I]**

## 6. Far away

Stop shapes at level 2, like ground cover. At 1440p and LOD bias 1 that is about 411 m (level 0 reaches about 103 m, level 1 about 206 m; `render/src/lod.rs:131`). **[E]**

Beyond it, change the Material, never the shape, as the far canopy tint does (`trees.rs:2447`):

- **Vines:** tint the surface Voxel of a vined cliff green. Vines on trees are inside the canopy colour already.
- **Kelp:** give the top water Voxel over a kelp bed a "kelp water" Material. The water shader draws it as water with a brown-gold body, so it keeps its sky reflection. A plain matte Material would be simpler but would look like land. **[I]**
- **Seagrass:** nothing, or a darker bed patch. It is flat.

## 7. Memory

All figures are **[E]**. A full mixed brick with two Materials is 34 words, 136 B (16 occupancy, 16 index, header, palette). A third Material makes it about 200 B. The CPU store and ray-tracing structures are not counted.

### Kelp, redone for an 8 m bed

Worst case: the whole circle round you is kelp bed. Mean bed depth 5.5 m. Share of bricks with a strand: 16% at level 0 (the earlier study's assumption), 40% at level 1, 60% at level 2 (guesses).

| Level | Area | Columns of bricks | Bricks deep | 4090 (D = 8 m) | Low end (D = 2 m) |
|---|---|---|---|---|---|
| 0 (0 to 103 m) | 33,300 m² | 208,000 | 14, low end 5 | 65 MB | 23 MB |
| 1 (to 206 m) | 100,000 m² | 156,000 | 7, low end 3 | 60 MB | 26 MB |
| 2 (to 411 m) | 397,000 m² | 155,000 | 4, low end 2 | 50 MB | 26 MB |
| **Total** | | | | **about 175 MB** | **about 75 MB** |
| Stop at level 1 | | | | 125 MB | 49 MB |

- A real coast is a strip, not a circle: about a third of this. **[E]**
- Against budgets: 4 GiB scene on the 4090; 512 MiB on low end, with about 216 MiB already held **[M: `benchmarking.md:106`]**. Low-end kelp at worst takes a quarter of what is left.

### Seagrass

Bed bricks are already drawn and mixed (sand and water). Seagrass adds a third Material (+64 B) and sometimes one more brick above.

| | Worst case |
|---|---|
| Level 0 | about 28 MB |
| Levels 0 and 1 | about 50 MB |
| Levels 0 to 2 | about 70 MB |

Low end only makes meadows at 1 to 2 m.

### Walls

| Case | Figure |
|---|---|
| A 10 × 10 × 5 m curtain | about 1 MB (earlier study) |
| Jungle within 103 m: about 830 trees, one in three vined, 30 strands each, about 375 bricks a tree | about 15 MB |
| The same with seven times the strands | about 100 MB |
| 100 × 15 m cliff skin, 30% covered | under 1 MB |

### Caps

Take them from `machine::profile()`, each with a floor and a ceiling: coarsest level with shapes, sea Plant density, strands per tree, cache size. See #504 for what that does to multiplayer.

## 8. Build now, or wait

| Part | State |
|---|---|
| Water-with-a-Plant plumbing, seagrass, kelp | Now. Today's sea floor has the depths needed. Re-place after #301 (ocean floor). Re-judge colour after #487 (water's look). |
| Vines, beards, ropes on trees | Now, after #502 approves shapes. |
| Cliff skin | Now. More faces after #298 and #300. |
| Curtains from Formation lips | Now (#302 is built). |
| Cave-mouth curtains | Possible on today's sparse tube mouths. Better after #298. |
| Looking at kelp from under water | M1b-2. |

## 9. What is still unknown

- The real share of bricks a strand or a vine touches. All memory figures rest on guesses.
- Generation time for any of this. Nothing was run.
- How steep jungle and wetland faces are.
- How flat-lit blades look from above, and the FLIP score on water views.
- Memory in the ray-tracing structures and the CPU store.
- Whether low end draws level 0 as far as the 1440p figure used here. A lower resolution would cut these numbers.

## Sources

- Code and docs at `cc240280`, cited inline.
- `docs/water.md`, ADR 0002, 0003, 0012, 0014, `docs/terrain.md`, `CONTEXT.md`.
- `docs/research/plant-kind-cost-2026-12-23.md` (branch `research/plant-kind-cost`), sections 1, 3 and 4.
- `docs/research/voxel-trees-2026-12-16.md`, F4.
- Tickets #495, #501, #502, #504, #505, #298, #300, #301, #302, #487.
- No web sources were needed.
