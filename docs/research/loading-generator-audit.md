# Moving our generator to exact maths and the GPU, stage by stage

Ticket: #558 (map #551). Date: 2026-12-25. Code read at `09ffc832` (`main`). Reading and arithmetic only: nothing was built, run on a GPU or timed for this note.

How to read a claim: **[S]** is stated by a source that is linked, **[C]** is calculated here with the sum shown, **[I]** is what I infer.

## The answer

1. **A straight port of today's generator is not worth it.** The noise and Voxel work that a GPU is good at is about a fifth of the loader's generation time, so moving only that makes loading at most **1.26 times** faster [C]. About **half** the time goes on proving that bricks are all rock or all air [C], and that code (interval bounds, branches, caches) is what a GPU is worst at [I].
2. **The proofs should be replaced, not ported.** The Relief depends only on the direction from the Planet's centre, not on the depth. Work the ground's height out once per surface point, in **ground tiles**, and keep each tile's least and greatest height. A brick is then rock or air by comparing a few numbers, and every brick above and below the same ground shares the work. Tiles aim at the 72% that is proofs plus terrain [C].
3. **Do the tiles on the CPU first, in whole numbers.** By my count the ground from the eye out to about 200 m is some 23 million surface points at full sharpness [C]. That is roughly 3 to 63 seconds of one thread, from our own two costs per point [C]. If tiles perform near the low figure, the ground may not need a GPU on the 4090 PC. That has to be measured before a port starts.
4. **Exact maths is possible for every stage, and the look would barely move.** For the seven detail octaves, rounding moves the ground by 0.0003 Voxels on average with 64-bit steps and 0.05 with 32-bit ones [C]. In other words, about 1 surface point in 3 000, or 1 in 20, shifts by one 5 cm Voxel. **The hash must stay as it is**: a new one gives different hills.
5. **If a GPU is still needed, the order is:** ground tile heights, then filling ground bricks from tiles, then drawing Plants from a list of shapes. The world map, the river, cave and Formation lists, and choosing and growing Plants stay on the CPU.
6. **The CPU version never goes away.** The server and CI have no GPU, and the map asks for a proof against the CPU. So each ported stage is written twice and held together by tests. That lasting cost is the main argument for porting few stages.

### What it means for us

| When | What | Changes the world? |
|---|---|---|
| Before the showcase | The leftovers of #544: remember repeated `Detail::bounds`, a loop over arrays for the warped box, share the Plant-reach question between siblings | No, bit-identical |
| With #418 to #420 | Follow the "avoid" list below, so the new stages fit tiles | Only as those tickets plan |
| After #420 | Prototype ground tiles on the CPU in whole numbers. Compare speed and pictures | Yes: this is the one allowed change |
| Only if the targets are still missed | The GPU, in the order above, starting with tile heights | No, if the CPU and GPU share the whole-number formula |

**For you to decide**, once a prototype has numbers and pictures:

- whether to spend the one world change on tiles;
- whether levels 1 and up may ever differ slightly between machines. I suggest no.

### Assumption about GPUs (#553 owns the question)

I assume 32-bit whole-number add, subtract, multiply, shift, compare and table reads give the same bits on every GPU, that 64-bit ones can be built from them (or used where the GPU has them), and that **no floating-point result is trusted**. Our earlier note reached the same position: GPU floats cannot be authoritative, whole numbers are "exact on paper", and CI has no GPU to prove it ([deterministic-generation.md](deterministic-generation.md)) [S]. If #553 finds otherwise, points 1 to 3 still stand, because they do not need a GPU.

## Where the time goes today

From the #544 split of a standing-still cold start: `docs/perf/resource-audit.md`, section "Where the first fill's time goes near the player (#544)", commit `46e1318f` of branch `perf/generation-cost-544` [S]. That commit was only on the dev box when this was written, not yet pushed, so it has no link; its figures are copied here. The box was overloaded and the timers overlap, so use the shares and not the seconds. Shares are each figure over 3 464 worker-seconds [C].

| Work | Worker-s | Share |
|---|---|---|
| `air_below` (is all below this air?) | 1 251 | 36.1% |
| `solid_below` (is it all rock?) | 537 | 15.5% |
| Terrain of the bricks made | 711 | 20.5% |
| Trees of the bricks made | 635 | 18.3% |
| Ground cover | 38 | 1.1% |
| Children's answers | 40 | 1.2% |
| Crystals | 4 | 0.1% |
| Water entries | 3 | 0.1% |
| Not listed by the source | 245 | 7.1% |

- 11.85 million bricks were made and 2.02 million kept (17%). 83% were air [S].
- The branch's first cut has since taken a 200 000-job replay from about 200 to about 155 CPU seconds. After it, making bricks is about 55% and `air_below` about 37% [S]. The table is from before that cut, so proofs are a little smaller now.
- An earlier, shorter run splits the inside of brick making [S]. As shares of its 558 worker-seconds [C]: terrain 306 (55%), trees 185 (33%), rivers 57 (10%), undergrowth 7, carvers 2 and crystals 1 (under 2% together).

**The most a port can gain** if the ported part became free (1 / (1 − share)) [C]:

| Moved | Share | Limit |
|---|---|---|
| Terrain of made bricks | 711 / 3 464 = 20.5% | 1.26 times |
| Terrain and both proofs | 2 499 / 3 464 = 72.1% | 3.6 times |
| Those and trees | 3 134 / 3 464 = 90.5% | 10.5 times |

The second row slightly flatters the ground: `air_below` also asks how far Plants reach, and the source does not separate that part.

## Stage by stage

"Share" uses the table above. "—" means nobody has measured it apart. "Look" is what whole-number maths alone would change.

| Stage | Maths and data today | Share | Suits a GPU? | Can it be exact? | Look |
|---|---|---|---|---|---|
| **World map build** | f64 grids, erosion, basin graphs, integer drainage. 4096² texels a face, cached on disk | Not in the fill | Parts (erosion, blur); routing and lakes poorly | Already exact on the CPU | None: leave it |
| **Map lookup and shared warp** | `sqrt`, 3 divides, a face choice, a 4-texel blend. Warp: 5 octaves × 3 parts of value noise | In terrain and proofs. The exact warped box is about 8% of what was left after the first cut | Yes, with the texels near the camera uploaded | Yes, with 64-bit steps or the node trick below | Under a Voxel sideways, depending on node spacing |
| **Height: detail octaves** | 7 octaves of gradient noise on a whole-number lattice, corner gradients of −1, 0, 1, three folded | In terrain | **Best of all** | **Yes, easily** | 0.0003 to 0.05 Voxel |
| **Ridged layer** | Up to 5 octaves. Corner vectors come from the map's slope (`sqrt`, divides) | In terrain; mountains only | Yes, if the CPU sends the corner vectors | Yes: round the vectors once | Similar [I] |
| **Provinces and Biomes** | Bytes and tables, 4 weights, a mixing noise per column | In terrain | Yes | Yes | A few border columns swap Biome |
| **Strata** | Depth and height against a table; #418 adds a one-way remap of height | In terrain. #418's steps cost ranges +19%, steep ground +46% | Yes, per column | Yes: a table of straight pieces | Layer edges by under a Voxel |
| **Rivers and lakes** | Scan of texels, a list of curved edges, nearest point on 6 straight parts each, width, bank and gorge rules | 10% of brick making; `Near::build` also in proofs, about 10% of what was left | List: no. Shape of a point from the list: possible, branchy | Yes, but the most work of the ground stages | Bank edges by under a Voxel |
| **Caves** | Seeded walks make tubes per 1 km cube; distance to a tube plus wall noise | Under 1% (carvers) | Not worth it | Yes | Wall roughness by under a Voxel |
| **Formations** | Trait objects: arches, spires, cliffs, stacks | Not listed apart; carvers under 1% | Not worth it. No virtual calls on a GPU, so each kind is rewritten | Yes | The same |
| **Trees: where and which** | Hashed candidates in 6.4 m cubes, each asking the ground, slope, Biome, water; a cache shared by threads | Inside the 18%, and in `air_below` | **Poor**: lists of unknown length, caches, many branches | On the CPU it is already | None if left |
| **Trees: growing** | Recursive branches into capsules, blobs and cones (`f32` stored, `f64` tested) | Inside the 18% | Poor | Already, on the CPU | None if left |
| **Trees: shapes to Voxels** | Point in capsule, ellipsoid, cone; leaf holes from hashed masks | Inside the 18% | **Good**: a flat list, the same test for many Voxels | Yes, after rounding shape sizes | Edge Voxels of twigs and leaves |
| **Ground cover** | The trees' code with small clumps | 1.1% | Only together with trees | As trees | As trees |
| **Crystals** | Prisms, wall and room probes | 0.1% | No | Not needed | None |
| **Materials** | A byte id per Voxel; colours are the renderer's | In terrain | Yes, comes with the fill | Already whole numbers | None |
| **Finding exposed Voxels** | 6 neighbours, up to 2 more ground questions at the border | 56 of the 306 terrain worker-s in the short run | Yes with tiles: compare two heights | Yes | Follows the height |
| **Coarse levels** | Most are made directly by the generator at that level. `downsample` folds 8 children after an Edit, whole numbers only | 1.2% ("children's answers") | Fold: yes, but no gain in the fill | Already exact | None |
| **Proofs that skip bricks** | Interval arithmetic, slope and curvature bounds, warped boxes, river and Plant reach | **51.6%** | **No**: long, branchy, cached | Need only be *safe*, not exact | None, but see "region size" below |

Main sources in the code [S]:
[`detail.rs`](../../crates/planet-gen/src/detail.rs) and [`ridged.rs`](../../crates/planet-gen/src/detail/ridged.rs),
[`noise.rs`](../../crates/planet-gen/src/noise.rs),
[`world_map.rs`](../../crates/planet-gen/src/world_map.rs) (`position`, `fields_and_blend_on_map`) and [`warp.rs`](../../crates/planet-gen/src/world_map/warp.rs),
[`rivers.rs`](../../crates/planet-gen/src/rivers.rs),
[`caves.rs`](../../crates/planet-gen/src/caves.rs) and [`formation.rs`](../../crates/planet-gen/src/formation.rs),
[`trees/`](../../crates/planet-gen/src/planet/trees/),
[`planet.rs`](../../crates/planet-gen/src/planet.rs) (`terrain`, `ground_below`, `expose`, `solid_below`, `air_below`),
[`lod.rs`](../../crates/brick-store/src/lod.rs).
The shares of "what was left" are from the #544 handoff notes on the dev box (a 60 000-job replay with timers), and #418's cost from its plan there; neither is in the repo.

**Region size.** Bounds only skip work, so a looser or tighter one changes no Voxel. The exception is the size of the region round the player, which comes from them and is pinned by a hash [S: `planet.rs`]. Replacing the bounds moves that hash once.

## Why ground tiles, and not a port

**What the code already says.** `ground_below` takes `elevation + relief offset`, then compares it with the point's distance from the centre [S: `planet.rs`]. The detail is read at the point brought to sea level along its radius (`Detail::lattice`) [S]. The map and rivers read the direction [S]. So height, water level, Biome and bank are functions of direction and level alone, and only depth differs down a column [I]. Caves, Formations and Plants are truly 3D and stay on top.

**What is wasted.** Every brick asks for these again, for its own points, and the proofs ask for a guaranteed range instead of the answer. #544 found that sharing columns between sibling bricks cannot be *bit-identical*, because the points lie on radial columns and not on the brick's square footprint [S]. That is right for today's world. It stops being an obstacle inside the one allowed world change.

**What a tile is** [I]. A square of the cube-sphere at one level, sampled about one Voxel apart, holding height, water level, Biome and the least and greatest height. The Plants standing on it can add the highest Plant top. Then:

- `solid_below` and `air_below` become comparisons with the tile's range;
- the air over a forest can be skipped by the real tops of its Plants, not by a ball round each Plant and the 42 m longest reach, as today [S: `tree.rs`, `place.rs`];
- filling a ground brick is a comparison per Voxel;
- a tile is flat, equal work, which suits both CPU vector instructions and a GPU.

**How many points.** Bands from `render::lod`: level 0 to `d0`, level L from 2^L·d0 to 2^(L+1)·d0 [S]. The client's own measurement used `d0` = 1 028.2 Voxels, 51 m [S: `main.rs`]. In each level's own Voxels [C]:

- level 0: π × 1 028.2² = 3.3 million points;
- every further level: 3 × that = 10.0 million;
- levels 0 to 2 (about 206 m): **23 million**; levels 0 to 12: **123 million**, before the horizon hides any.

The time for one thread, at our two recorded costs [C]:

| Cost of a point | 23 M points | 123 M points |
|---|---|---|
| 0.14 µs (a worked-out Voxel in a brick, caches warm [S]) | 3.3 s | 17 s |
| 2.7 µs (1.4 µs for seven octaves of a lone candidate [S], plus 1.3 µs for a two-level warp [S]) | 63 s | 332 s |

Neighbouring points in a tile share lattice cells, so I expect the low end [I]. Rivers, mountains, strata and gullies cost more, and neither figure includes filling the bricks, Plants, margins round the bands or storing the result. **This is a reason to prototype, not a forecast.** The 1.3 µs was measured for a map-building warp, not today's shared warp, so it is only a stand-in.

**Limits.** Caves and Formations can put rock or air anywhere, so their short lists must still be asked. Plants are 18% and tiles only cut their placement and reach questions. On cliffs, a sample per Voxel sideways is coarse for the height, but today's detail lattice is already 10 cm.

## Making it exact

"Exact" does not mean closer to true maths. It means **one whole-number formula defines the world**, and the CPU and GPU both run it.

**1. The hard part is the size of the Planet, not the noise.** A 200 km Planet has a radius of 4 000 000 Voxels. The square of a point's distance, in half Voxels with 8 km of peak, needs [C]:

- 100 km: log2((2 × 2 160 000)²) = 44.1 bits;
- 200 km: log2((2 × 4 160 000)²) = 46.0 bits.

A whole-number square root good to 1/512 of a half Voxel (about 0.05 mm) adds 18 bits: 62.1 and **63.98 bits**. It just fits in 64 at 200 km, with nothing to spare. Map coordinates need about 12 bits for the texel and 20 for the place inside it: 32 to 33 bits in all to be right to 1/1000 of a Voxel [C]. This is far beyond 32-bit floats or whole numbers.

**2. So do the big numbers once, on the CPU, at nodes.** Work out distance and map position at the corners of a fixed grid in f64, which is already bit-identical on every CPU ([ADR 0003](../adr/0003-client-generated-terrain-edit-ops.md)) [S]. Round them to whole numbers, send them, and blend between them. Everything after that is small numbers. The error of a straight blend over a spacing `s` is about s² / (8 × radius), summed over three axes [C]:

| Spacing | 100 km Planet | 200 km Planet |
|---|---|---|
| 64 Voxels (3.2 m) | 0.0008 Voxel | 0.0004 Voxel |
| 128 Voxels (6.4 m) | 0.003 Voxel | 0.0015 Voxel |

- The grid must be fixed to the world and not to each brick, or two bricks could disagree on the Voxel between them [I].
- The warp bends more than the sphere. Its 100 m octave alone gives up to 0.35 Voxels sideways at a 64-Voxel spacing, and 0.09 at 32 (240 × 2 × 6 / 2 048² × s² / 8) [C]. Either is invisible.
- Coarse levels can use a node per brick corner, since their Voxels are larger than the error [I].

**3. The noise is nearly whole-number already.** Lattice points are integers, cells are powers of two, so the place inside a cell is exact, and gradients are −1, 0 or 1 [S: `noise.rs`]. I compared today's formula with a fixed-point one at 20 000 random points of the seven octaves, at full mountain roughness and without the ridged layer [C, script below]:

| Fraction bits (value / fade) | Widest product | Mean change of height | Worst |
|---|---|---|---|
| 14 / 14 | 30 bits: fits 32-bit steps | 0.054 Voxel (2.7 mm) | 0.20 |
| 16 / 14 | 32 bits: too tight with a sign | 0.023 | 0.11 |
| 20 / 16 | 38 bits | 0.005 | 0.026 |
| 24 / 20 | 46 bits | 0.0003 | 0.0016 |

The share of surface points that shift by one Voxel is about the mean change [I]. Lowlands move less, as the detail is scaled down there. On the CPU, fixed-point noise with 64-bit products was about 10% slower than f64 one sample at a time (27.7 to 27.9 ns against 25.1 to 25.5) ([deterministic-generation.md](deterministic-generation.md)) [S], so exact maths is not itself a speed-up.

**4. Keep the hash.** Both hashes use 64-bit wrapping multiplies [S: `noise.rs`, `lib.rs`]. A GPU can do them with 32-bit pieces, slower but exact, and a tile hashes each lattice corner once. Or the CPU can send the corners. A cheaper 32-bit hash would keep the *style* but move every hill and tree, which I would not spend the world change on.

**5. Yes-or-no tests can flip.** A tree that only just passes a slope or Biome test may appear or vanish. Those tests stay on the CPU, but they read the ground's height, so a few Plants change with any new height. Goldens, the generator version and saved Edits near the surface are affected once.

## The proposed split

**First, and maybe enough: CPU tiles.** Whole-number heights from nodes, a tile cache with a floor and a ceiling from `machine`, fixed-size tiles so 1, 4 and all threads agree. Measure against the map's targets on both profiles.

**To the GPU, in this order, each only if measurements ask for it:**

1. **Tile heights**: detail octaves, ridged layer (corner vectors sent), strata steps, gully offsets. Small upload, flat work, easy to compare number by number with the CPU.
2. **Ground bricks from tiles**: masks, Materials, exposed Voxels.
3. **Plant shapes to Voxels**, from lists the CPU grew. Shapes reach about 840 Voxels from their anchor [S: `shape.rs`]. At 1/256 of a Voxel that is 18 bits and its square 36 [C], so work relative to the brick or use 64-bit steps.

**Stays on the CPU:** the world map, nodes, texel paging, river edges, cave tubes and Formations, Plant placing and growing, crystals, water entries, folding after Edits, and everything the server checks.

**Costs a port brings that tiles on the CPU do not** [I unless marked]:

- **Bringing results back.** The scene thread packs from a store in main memory, and the frame thread, character and ghost read level 0 from it ([ADR 0006](../adr/0006-scene-thread.md)) [S]. GPU-made bricks must be read back, or the scene must be owned by the GPU: a much larger change.
- **Two versions of each stage**, with a test that compares them on real GPUs, which CI lacks.
- **The same GPU is drawing the frame.** On the GTX 1650 class it is the scarce part, so the low end may still prefer the CPU.
- **Nothing here says how fast the GPU version would be.** I found no measurement of ours and give no number.

Only level 0 is read by physics and Edits [S: ADR 0006], so the far levels could in principle tolerate tiny differences. I would still keep them exact: it costs little with whole numbers, and goldens and the CPU's Reference view rely on it.

## What #418 to #420 and the Plant tickets should avoid

**All of them:** keep the ground a function of *direction, level and height*. Avoid new noise per Voxel in 3D for anything that could be per column. Avoid new square roots, divides or searches per Voxel. Store results as whole numbers with a stated unit.

- **#418, strata steps.** Good as planned: a one-way remap of height with fixed values per Province. Express it as a small table of straight pieces. Do not let it read the depth or the brick.
- **#418, past ice, fjords, Glaciers.** On the map they cost the fill nothing. **Crevasses** should be a cut in the column's height, not a 3D carve; if they must overhang, make them a Formation with a short list.
- **#419, gullies.** This is already a ground tile. Save its result as whole-number offsets (for example 1/256 Voxel), blend the up to 4 tiles once per surface sample and not per Voxel, and use a tile grid and cache that a later height tile can share. The erosion itself can stay f64 on the CPU: only its rounded output matters. Keep each tile's least and greatest.
- **#420.** Choose the look-dev places so they also serve as the before and after pictures for the world change: a range, a gorge, a coast, a Biome border, strata cliffs. The thermal pass is on the map, so either choice is fine.
- **#522 to #534, Plants.** Keep a grown Plant a flat list of a few shape types. Neighbours may be read as *sites*, never as grown Plants, or one tree waits on another. Bark relief should be a hashed offset or shading, not a new shape type per kind. Give each Plant its top height, so tiles can skip the air above it. More kinds make placing and growing dearer, which no GPU step here helps.

## What I could not find out

- The time of each terrain stage (map, warp, octaves, ridged, Materials) apart. The timers stop at "terrain", so no share is given.
- How much of `air_below` is Plants and how much is ground, on the current head.
- How many of the 9.86 million air bricks are canopy air and how many are loose ground bounds. It decides how much tiles save.
- Any quiet-box timing: the split comes from an overloaded machine.
- GPU speed of any stage, and the cost of reading bricks back.
- How the look moves for rivers, ridges, caves and Plants in numbers. Only the detail octaves were calculated; the rest is judgement until there are pictures.

## The next step I suggest

One prototype after #420, on the CPU only: ground tiles for levels 0 to 4 at five places, in whole numbers from nodes. It should report CPU seconds per tile, how many bricks the tiles' ranges decide, how many Voxels differ, and side-by-side pictures. Continue to a GPU only if the measured time still misses 5 s near and 30 s for everything on the 4090 PC, or 15 s and 90 s on the low end.

## The script behind the noise table

Run with `python3`. It uses random corner gradients from the same 16-entry table, not the Planet's hash.

```python
import math, random
OCT = [(2048,1),(1024,1),(512,1),(256,0),(128,0),(64,0),(32,0)]   # cell in 10 cm points, ridged
G = [(1,1,0),(-1,1,0),(1,-1,0),(-1,-1,0),(1,0,1),(-1,0,1),(1,0,-1),(-1,0,-1),
     (0,1,1),(0,-1,1),(0,1,-1),(0,-1,-1),(1,1,0),(-1,1,0),(0,-1,1),(0,-1,-1)]
UNIT = 1.68 / math.sqrt(1.5); rnd = random.Random(1)
def blend(v, f, mul):
    for a in range(3): v = [v[2*i] + mul(v[2*i+1]-v[2*i], f[a]) for i in range(len(v)//2)]
    return v[0]
def real(cell, k, g):
    t = [x/cell for x in k]; f = [a*a*a*(a*(a*6-15)+10) for a in t]
    return blend([sum(g[i][a]*(t[a]-((i>>a)&1)) for a in range(3)) for i in range(8)], f, lambda d, w: d*w)
def fixed(cell, k, g, B, F):
    s = cell.bit_length()-1; up = lambda x: x << (B-s) if B >= s else x >> (s-B)
    f = [(a**3*(a*(a*6-15*cell)+10*cell*cell))*(1<<F)//cell**5 for a in k]
    v = [sum(g[i][a]*up(k[a]-cell*((i>>a)&1)) for a in range(3)) for i in range(8)]
    return blend(v, f, lambda d, w: (d*w) >> F) / (1<<B)
for B, F in ((14,14),(16,14),(20,16),(24,20)):
    worst = total = 0; N = 20000
    for _ in range(N):
        e = 0
        for cell, ridged in OCT:
            k = [rnd.randrange(cell) for _ in range(3)]; g = [G[rnd.randrange(16)] for _ in range(8)]
            a, b = real(cell, k, g), fixed(cell, k, g, B, F)
            e += cell*2*0.05*UNIT*((2*abs(b)-2*abs(a)) if ridged else b-a)
        worst = max(worst, abs(e)); total += abs(e)
    print(B, F, "mean", round(total/N, 5), "worst", round(worst, 5))
```
