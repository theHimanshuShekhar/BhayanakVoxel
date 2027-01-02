# Debris and felling at 5 cm: trial results (#172)

> **Decided 2027-01-02:** Voxels stay 5 cm, collision shapes get simpler, and every tree falls in one piece, up to about 30 million Voxels. See M3 and M4 in [`spec.md`](../spec.md).
> The throwaway code (crates/debris-trial) is only on the branch `proto/debris-172`.

CPU-only prototype on the real brick store, 2027-01-02. Code: `crates/debris-trial` (throwaway). This file covers Debris and felling. Fluids are measured separately.

## Answer

| question | answer |
|---|---|
| Can we find what an Edit cuts free at 5 cm? | **Yes**, if the search works on whole bricks. Not one Voxel at a time. |
| How should a felled tree be found? | **Ask the generator which Voxels are that tree's, then search only inside that set.** A plain flood fill leaves most trees standing. |
| What size limit does it need? | A 16 m oak is 1.04 million Voxels (130 m³). The giant redwood is 25 million (3,150 m³). The 1 million budget and the 500 m³ limit are both too small. |
| Can rapier simulate it with 5 cm `Voxels` colliders? | **No.** One oak costs 47 ms per step (median). 1,000 small pieces cost 23 ms. The whole server step has 8 ms. |
| How is it kept from breaking on impact? | Mark the body "does not fracture". This is a design proposal. Fracture was not built. |
| What should M3 do? | **Keep 5 cm Voxels. Change the collider and re-size the budgets. Do not use a coarser grid.** |

## Recommendation

1. **Find a felled tree from the seed.** Take the generator's Voxels for that tree that are still there. Then flood fill inside that set from the cut, to check it is cut through and to drop loose bits.
2. **Give felled trees their own size limit.** 2 million Voxels covers the largest tree that fell in the 100-tree sample (1.2 million). We did not measure the size of the trees that stayed held. Giants need about 30 million (3,800 m³), or a different rule. You decide this: you already chose that a felled tree falls as one piece.
3. **Keep it whole with a flag** on the body: no hardness fracture. Drop some leaves as client-only particles if wanted.
4. **Set the flood budget to the body limit.** Today the spec has a 1 million Voxel budget (125 m³) and a 500 m³ limit (4 million Voxels). A body between the two can never be found.
5. **Search by brick bits, stop at the ground, go down first.** Add a kept-ready graph of brick pieces if the worst case matters.
6. **Do not use 5 cm Voxels as the collider.** Small pieces: one box, or a few. Felled trees: a coarse wood-only collider (20 cm) or shapes from the tree's limbs. No option is proven to meet 8 ms yet: see *Physics*.
7. **Do not make the connectivity grid coarser.** It closes cuts and removes leaves.

## How the numbers were made

| item | value |
|---|---|
| Machine | shared dev box, Ryzen 7 5700G (8 cores, 16 threads), 16 GB |
| Threads | a load governor limited most runs to **5 CPUs**. The forest tree run had 8. |
| Load | 1-minute load 4 to 12 during timing runs. Other work was running. Times are probably higher than on a quiet machine. |
| Timing | each figure is the middle of 3 runs. Physics steps are the median and 95th percentile of one run. |
| World | seed 3030886828, map size 4096 |
| Cut | through the trunk, 20 cm thick, 1.0 to 1.2 m above the tree's base |
| Ground | a Voxel more than 1 m below the tree's base counts as ground |
| Neighbours | 26 unless a row says 6 |

| tree | Species | place (Voxels) | height | width | neighbour crowns |
|---|---|---|---|---|---|
| lone | oak | 1447810, 1338083, 357916 | 16.4 m | 9.2 m | 0 |
| forest | birch | 1448115, 1338072, 356471 | 17.3 m | 4.2 m | 7 |
| giant | redwood | -516286, 1350820, -1394208 | 66.6 m | 22.2 m | 0 |

Run any case with `cargo run --release -p debris-trial -- <trees|tree|held|sample|terrain|coarse|collide|many> [lone|forest|giant]`. `terrain` takes `overhang`, `wall` or `blocks`.

Parallel results (wave search, brick-piece labelling, generator method, coarse grid) gave the same hash at 1, 4 and all threads. Five unit tests with known answers pass: a cut column detaches completely, an attached one does not.

## 1. Finding what an Edit cuts free

### Speed, and the largest thing per 16.7 ms tick

Search cost only. It does not include making the body.

| search | Voxels per ms | largest in one tick |
|---|---|---|
| one Voxel at a time, 1 core (what the spec describes) | 8,000 to 15,000 | 0.14 to 0.25 million (17 to 31 m³) |
| the same with 6 neighbours | 23,000 to 45,000 | 0.4 to 0.76 million |
| brick bits, 1 core | 40,000 to 200,000 | 0.7 to 3 million |
| brick bits in waves, 8 threads (on 5 to 8 CPUs) | 200,000 to 330,000 | 3.3 to 5.5 million |
| walk of kept-ready brick pieces, 1 core | about 350,000 to 1,000,000 | 6 to 17 million |

- Trees are at the low end of each range. Solid blocks and overhangs are at the high end.
- Eight threads give only about 1.7 times one thread (birch region: 38 ms to 22 ms for 4.4 million Voxels).
- The graph must be built first: about 2 µs per brick on 1 core. The oak's region (36,000 bricks) takes 70 ms on 1 core, 27 ms on 5, and 7 MiB. The giant's (405,000 bricks) takes 1.0 s, 0.5 s, and 79 MiB.
- After an Edit, relabelling only the cut bricks takes under 1 ms.

### The worst case: the cut thing is still attached

A sliver or a neck is left. Times in ms. "gave up" means the 1 million budget ran out.

| search | oak | birch | redwood | overhang 16×10×3 m | wall 10×3 m |
|---|---|---|---|---|---|
| one Voxel at a time | 76, gave up | 113, gave up | 75, gave up | 75, gave up | 67, gave up |
| one Voxel, stop at ground | 2.8 | 66 | 45 | 71, gave up | 5.5 |
| brick bits | 7.3, gave up | 16, gave up | 7.8, gave up | 5.6, gave up | 5.6, gave up |
| **bits, stop at ground, go down first** | **0.10** | **0.20** | **0.27** | **2.4** | **0.11** |
| bits from both sides of the cut | 0.45 | 9.4 | 6.3 | 3.5 | 0.26 |
| both sides + ground + down first | 0.40 | 0.30 | 5.9 | 2.9 | 0.46 |
| walk of brick pieces | 0.012 | 0.022 | 0.48 | 0.25 | 0.029 |

- **Stopping at the ground and going down first gives the big gain.** An attached thing is usually proved attached in under 3 ms.
- Searching from both sides adds nothing on top of that.
- When the thing really is free, there is no shortcut. The search must visit all of it.
- A free overhang of 3.97 million Voxels exceeds the 1 million budget. The graph walk finds it in 5 ms.

## 2. Felling

### A plain flood fill leaves most trees standing

100 trees up to 30 m tall, the nearest to Spawn, each cut at 1 m:

| rule | fall | still held | median Voxels that fall | largest that falls |
|---|---|---|---|---|
| 26 neighbours | 36 | 64 | 186,000 | 1.21 million |
| 6 neighbours | 37 | 63 | 186,000 | 1.21 million |
| leaves carry nothing | 47 | 53 | 14,000 (wood) | 154,000 |

What holds the trees we checked:

| tree | falls by flood fill? | what touches it | falls if only its own Voxels count? |
|---|---|---|---|
| lone oak | yes | nothing | yes, 1,037,046 |
| forest birch | **no** | neighbours' leaves and bark, 7.5 to 17 m up | yes, 183,305 |
| giant redwood | **no** | sloping ground up to 3 m (the cut is under it on one side), small conifers, a neighbour's crown at 44 m | yes, 25,140,086 |

So crowns that touch through leaves do hold a cut tree. Six neighbours does not fix it. Making leaves carry nothing helps only a little, and leaves the leaves behind.

The sample does not say why each held tree is held.

### Flood fill against the generator

| | lone oak | forest birch | giant redwood |
|---|---|---|---|
| Voxels the generator gives | 1,040,059 | 183,770 | 25,198,717 |
| of them wood | 87,657 | 13,538 | 15,805,294 |
| volume | 130 m³ | 23 m³ | 3,150 m³ |
| fits the 1 million budget | **no**, just | yes | no |
| fits 500 m³ | yes | yes | **no** |
| generator, 1 thread | 900 ms | 330 ms | 128 s |
| generator, 5 threads (birch: 8) | 260 ms | 135 ms | 32 s |
| flood fill, 1 core (26) | 15 ms | 0.3 ms, finds nothing | 8 ms, finds 43 |
| flood fill result | 1,037,046 | 0 (held) | 43 (held) |

- The generator's answer includes a few loose bits (oak: 3,013 Voxels). A flood fill inside the set drops them.
- Things on the tree that are not the tree (vines, snow, placed items) are not in the generator's set. The oak had none. The other two trees were held, so we could not compare.
- **The generator times are an upper bound.** The prototype asks brick by brick over the tree's whole box and does not cache limbs. The whole redwood region (3 million bricks) generates in 13 s, so one tree should take far less. We did not optimise it.
- The generator method needs the same generator that made the ground. If a Save keeps bricks from an older generator, it finds the wrong set.

## 3. A coarser grid (10 cm and 20 cm)

Connectivity on a coarse grid, written back to 5 cm. "any": a cell is solid if any of its Voxels is. "half": if at least half are.

| oak (5 cm frees 1,037,046) | frees | 5 cm Voxels missed | tree Voxels that vanish |
|---|---|---|---|
| 10 cm, any | **nothing** | all | 0 |
| 10 cm, half | 883,320 | 154,291 (15%) | 83,836 (8%), 73,229 of them leaves |
| 20 cm, any | **nothing** | all | 0 |
| 20 cm, half | **nothing** | all | 216,752 (21%), 185,355 of them leaves |

| vanishing under "half" | birch | redwood |
|---|---|---|
| 10 cm | 17,402 (9.5%) | 887,486 (3.5%) |
| 20 cm | 45,253 (25%) | 2,240,491 (8.9%) |

- A 20 cm cut is only 4 Voxels. The grid is not aligned with the tree, so coarse cells bridge the cut.
- "any" also joins things: the oak region has 289 separate pieces at 5 cm, 47 at 10 cm, and 7 at 20 cm.
- The search gets cheaper (2 ms or less), but making the coarse grid costs more than it saves: 140 ms on 1 thread, 31 ms on 5, for the oak region. An update of only the changed bricks was not measured.

## 4. Physics

rapier3d 0.36.1 with parry3d 0.31.1, one thread, density 500 kg/m³. The body starts with a tipping turn about the cut. Two grounds: a shell of 5 cm Voxels (the top layer of the real terrain), and one flat box.

Step times are **median / 95th percentile**. The server has about 8 ms for a whole step.

### One felled tree

| collider | oak: build | oak: step, Voxel ground | oak: step, flat box | redwood: build | redwood: step, Voxel ground | redwood: step, flat box |
|---|---|---|---|---|---|---|
| 5 cm Voxels, whole tree | 106 ms | 47 / 64 ms | 328 / 443 ms | 2,130 ms | 300 / 377 ms | 3,400 / 4,500 ms |
| 5 cm Voxels, wood only | 12 ms | 0 / 11 ms | 46 / 54 ms | 1,190 ms | 250 / 265 ms | 1,070 / 1,880 ms |
| 10 cm Voxels, whole tree | 17 ms | 0 / 15 ms | 69 / 86 ms | 317 ms | 71 / 100 ms | 680 / 800 ms |
| 10 cm Voxels, wood only | 4 ms | 0 / 7 ms | 9 / 20 ms | 197 ms | 49 / 54 ms | 184 / 205 ms |
| 20 cm Voxels, whole tree | 3 ms | 0 / 7 ms | 11 / 18 ms (unstable) | 48 ms | 0 / 26 ms (fell off) | 130 / 188 ms |
| 20 cm Voxels, wood only | 1 ms | 0 / 5 ms | 3 / 4 ms (unstable) | 24 ms | 9 / 17 ms (fell off) | 46 / 66 ms (unstable) |
| capsules, one per limb | 0.1 ms | 239 / 526 ms | 0.3 / 0.3 ms | 0.1 ms | 64 / 854 ms | 0.24 / 0.26 ms |

How to read this table:

- A median of 0 means the body was at rest and asleep for most steps. Use the 95th percentile.
- "fell off": the tree left the prototype's ground (the region is only a little wider than the crown). Its later steps are free fall and cost little.
- "unstable": the body sank far into the flat box. Do not trust that run.
- The slow runs cover only the first part of the fall (4 to 300 steps in 12 s of real time).
- A coarse Voxel collider is too heavy: the oak weighs 65 t at 5 cm and 137 t at 20 cm. Wood only: 5.5 t at 5 cm, 22 t at 20 cm. A real version would set the mass from the 5 cm Voxels.
- Capsules weigh about right (oak 6.6 t) and are almost free on a flat box. Against a Voxel ground they are very slow. They need a simpler ground collider, which we did not try.

### Many small pieces (40 cm cubes, 180 steps)

| pieces | 8³ Voxel collider, Voxel ground | one box each, Voxel ground |
|---|---|---|
| 100 | 2.0 / 2.8 ms | 0.22 / 0.29 ms |
| 300 | 6.2 / 11 ms | 0.68 / 0.96 ms |
| 1,000 | **23 / 37 ms** | **5.6 / 9.2 ms** |

So 1,000 live pieces with `Voxels` colliders do not fit 8 ms on this machine. With one box each they nearly do.

### What this means

- The spec's `Voxels` collider at 5 cm does not work for trees or for 1,000 pieces.
- Small pieces: use one box, or a few boxes.
- Felled trees: 20 cm wood-only Voxels is the cheapest stable option measured on Voxel ground. One oak still takes up to 5 ms of the 8 ms.
- Before M3, try limb capsules and box colliders against a box or height-map terrain collider. No option here is proven to meet the budget.

## What we did not measure

- Anything on the 4090 PC or the low-end profile. All numbers are from one shared dev box.
- A quiet machine. Eight real threads for most runs.
- Fracture by hardness, impact forces, or leaves breaking off.
- Merging a body back into the world, and what rotating it to the grid does to thin twigs.
- Replication, ray tracing (BLAS) of a body, or its memory in the renderer.
- Terrain colliders other than a Voxel shell and a flat slab.
- rapier with more than one thread.
- Colliders made of a few boxes for uneven pieces (only single cubes were tried).
- The largest Plant anywhere. "Giant" is the largest in the three groves nearest Spawn.
- The generator method with a sliver of trunk left. The prototype keeps only Voxels above the cut. The real version must test reach to the stump as well.
- A faster generator method.
- A tree that a player has edited or built on.
