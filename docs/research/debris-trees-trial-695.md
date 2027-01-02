# Falling giant trees: trial results (#695)

CPU-only trial, 2027-01-02. The code is in `crates/debris-trial` on the branch `proto/debris-trees-695`, not on `main`, and is
meant to be thrown away. Run the commands below on that branch.
This follows [the Debris and felling trial](debris-trial-172.md) (#172).

Words used here:

- **Tick:** one step of the game, 16.7 ms.
- **Main thread:** the thread that runs the ticks. A long tick there is a visible stall.
- **Capsule:** a rod with round ends. The collision shape uses one for each limb.
- **Butt:** the wide foot of the trunk, just above the cut.

## Answers

| question | answer |
|---|---|
| Can a giant be cut loose without a stall? | **Yes, in this CPU-only test.** A 25.1 million Voxel redwood starts to fall 1.8 s after the cut with all threads, or 7.6 s with one worker. With all threads the worst main-thread tick was 4.4 ms. Memory rose by about 240 MB. |
| Which collision shape? | **A capsule for every limb, plus 2 to 4 convex pieces round the butt.** The slowest physics step was 2.9 ms for the redwood and 4.4 ms for ten oaks at once. No wood rests more than 10 cm inside the ground. |
| Do trees that a plain flood fill holds come loose? | **Yes, all 64 of 64** (ordinary trees, not giants). |

The trial did not draw anything, send anything over a network or run the rest of the game.
Read [What was not tested](#what-was-not-tested) before you rely on these answers.

## Recommendation

1. **Build felling as a job spread over ticks.** The tree stands until the job ends. Then one tick
   takes it out of the ground and adds the falling body.
2. **Use capsules for all limbs, plus the butt pieces.** Do not drop thin limbs: thin trees then
   sink into the ground.
3. **Find the tree from the seed, and let the flood pass through places that a neighbour took.**
4. **Before it ships, fix the four costs in [Costs to fix](#costs-to-fix).** The most serious one:
   two fellings that end close together can cost one long tick.
5. **Decide what happens to Voxels that two trees claim** (about 1 % of a tree).

## 1. Cutting a giant loose

The job grows the tree's shapes from the seed, finds its Voxels, checks that the cut goes through,
builds the body and its collision shape, and then swaps. The main thread only copies ground bricks
to the workers and does the swap.

"Workers" are the threads beside the main thread. "Load" is the 1-minute load average when the run
started. The load includes the trial's own threads.

| tree | workers | cut to fall | worst main tick | median main tick | process memory: before → peak, after | load |
|---|---|---|---|---|---|---|
| redwood | 7 | 1.78 s (107 ticks) | 1.49 ms | 0.69 ms | 949 → 1182 MB, 265 MB | 2.31 |
| redwood | 7 | 1.81 s (109) | 4.39 ms | 0.09 ms | 950 → 1186 MB, 291 MB | 2.54 |
| redwood | 7 | 1.80 s (108) | 1.98 ms | 0.09 ms | 948 → 1189 MB, 295 MB | 3.11 |
| redwood | 1 | 7.53 s (451) | 0.46 ms | 0.21 ms | 949 → 1153 MB, 258 MB | 3.59 |
| redwood | 1 | 7.60 s (455) | 0.71 ms | 0.22 ms | 950 → 1153 MB, 259 MB | 3.01 |
| redwood | 1 | 7.59 s (454) | 0.99 ms | 0.21 ms | 948 → 1151 MB, 257 MB | 3.11 |
| oak | 7 | 0.13 s (9) | 0.97 ms | 0.04 ms | 913 → 923 MB, 95 MB | 3.41 |
| oak | 1 | 0.47 s (29) | 0.30 ms | 0.16 ms | 909 → 918 MB, 90 MB | 3.41 |
| birch | 7 | 0.08 s (6) | 0.71 ms | 0.01 ms | 909 → 911 MB, 83 MB | 3.14 |
| birch | 1 | 0.13 s (9) | 0.25 ms | 0.11 ms | 908 → 909 MB, 81 MB | 3.14 |

- **Threads really used:** at most 8 running at once in every row. For the redwood the whole
  process averaged 5.2 to 5.5 CPUs with 7 workers, and 3.0 with 1 worker (its set-up uses all
  threads). No other build or test ran during any row.
- **Memory "before"** is mostly the trial's own test scene. "After" holds the ground and the body.
- **After the fall** the changed ground bricks move into the store, at most 1 ms each tick. That
  took 37 to 47 ticks for the redwood, and 1 to 3 for the oak and birch.
- **One tick over 8 ms was seen once.** An earlier version of the job (without the butt pieces)
  took 14.85 ms in one tick of a 1-worker run. It did not happen again in 10 more 1-worker runs.
  We do not know the cause.
- **Same result at any thread count.** The redwood's body has the same hash in every run:
  25,140,086 Voxels (15.8 million wood, 9.3 million leaf), 1,017 t, 96,384 bricks. 58,631 loose
  Voxels stay behind and are removed from the world.

### Finding the tree's Voxels

The new method asks the generator only about bricks near a limb or a leaf cluster. It gave the
same Voxels as the old method for all three trees (0 bricks differ).

| tree | Voxels found | new, 8 threads | new, 1 thread | old, 8 threads | old, 1 thread |
|---|---|---|---|---|---|
| oak | 1,050,283 | 81 ms | 381 ms | 0.1 s | 0.7 s |
| birch | 184,705 | 38 ms | 98 ms | 0.0 s | 0.2 s |
| redwood | 27,709,403 | 1.18 s | 7.28 s | 4.8 s | 29.9 s |

The old times include the comparison. These counts are the tree as the generator makes it, so they
are larger than the falling body (they include the stump and places that other things hold). Load at the start of these
runs was 3.6 to 4.5.

## 2. Which collision shape

Each tree was pushed over at its stump in rapier 0.36.1, at 60 steps a second. Physics ran on one
thread. The ground was a height-map (25 cm cells for oak and birch, 40 cm for the redwood and ten
oaks). Where we checked, it differs from the real ground by 15 cm at most. The weight and balance of each body come
from its Voxels. Each run lasted up to 20 s of game time. Load at the start: redwood 3.2, oak 3.7,
birch 3.5, ten oaks 3.9.

### The recommended shape

| tree | parts | step: median / p95 / slowest | rests after | wood inside the ground at rest | leaves inside the ground |
|---|---|---|---|---|---|
| oak, 16 m | 303 | 0.43 / 0.78 / 0.90 ms | 8.5 s | 0.0 % (5 cm deep at most) | 2.7 % (to 185 cm) |
| birch, 17 m | 347 | 0.46 / 0.53 / 0.71 ms | 9.2 s | 0.1 % (5 cm) | 1.9 % (to 55 cm) |
| redwood, 67 m | 254 | 1.77 / 2.64 / 2.91 ms | 14.1 s | 0.0 % (0 cm) | 0.0 % (to 95 cm) |
| ten oaks at once | 303 each | 1.43 / 3.60 / 4.37 ms | 13.8 s | 0.0 % (10 cm) | not measured |

The whole server step has 8 ms. Ten falling oaks use up to 4.4 ms of it for physics alone.

### All shapes

Each cell is: slowest step (ms) / time to rest (s) / share of wood inside the ground. "never"
means that the tree still moved after 20 s.

| shape | oak | birch | redwood | ten oaks |
|---|---|---|---|---|
| capsules, limbs from 40 cm radius | 0.06 / never / 89.6 % | no such limbs | 2.80 / 12.0 / 0.2 % | not run |
| capsules, limbs from 20 cm | 0.12 / never / 32.6 % | no such limbs | 3.28 / 15.8 / 0.6 % | 1.20 / never / 24–46 % |
| capsules, limbs from 10 cm | 0.69 / 12.5 / 2.2 % | 0.38 / never / 45.3 % | 3.31 / 15.8 / 0.6 % | 2.69 / 13.1 / 1.4–3.3 % |
| capsules, all limbs | 1.11 / 7.6 / 0.0 % | 0.66 / 13.6 / 0.0 % | 3.46 / 15.8 / 0.6 % | 3.89 / 14.9 / 0.0–0.3 % |
| **capsules, all limbs + butt** | **0.90 / 8.5 / 0.0 %** | **0.71 / 9.2 / 0.1 %** | **2.91 / 14.1 / 0.0 %** | **4.37 / 13.8 / 0.0 %** |
| boxes, all limbs | 0.99 / 15.8 / 0.0 % | 0.64 / 9.1 / 0.1 % | 3.11 / 14.3 / 0.0 % | 3.99 / 16.2 / 0.0 % |
| 40 cm cells | 1.08 / 15.1 / 0.0 % | 0.69 / 13.2 / 0.0 % | **16.64** / 18.6 / 0.0 % | 4.69 / 19.9 / 0.0 % |
| 20 cm cells | 1.31 / 16.1 / 0.0 % | 0.77 / 10.5 / 0.0 % | **65.15** / never / 0.0 % | **8.17** / never / 0.0 % |
| convex pieces every 4 m | 2.29 / 7.2 / 0.0 % | 1.40 / 10.2 / 0.0 % | 5.36 / never / sinks through | 6.13 / never / 0.0 % |

- **Capsules without the butt** leave the redwood's root flare bare. It rests up to 3 m inside
  the ground (0.6 % of the wood).
- **Boxes** rest well, but the redwood's trunk box starts 1.6 m inside the uphill slope before
  the push. Capsules do not.
- **Cells** are too slow for the redwood.

### Pictures

In each picture the columns are: standing, tipped 45°, at rest. The top row looks from the side
of the fall. The bottom row looks along the fall. Red lines are the collision shape. The tan band
is the range of ground heights across the view, and the black line is the ground in the middle.
Blue marks tree that is under the ground.

Redwood, recommended shape:

![Redwood falling with capsules and butt pieces: it rests on the ground](debris-trees-695/redwood-capsules-with-butt.png)

Oak, recommended shape:

![Oak falling with capsules and butt pieces: it rests on its limbs](debris-trees-695/oak-capsules-with-butt.png)

Oak with shapes on thick limbs only (from 10 cm radius). The crown sinks into the ground:

![Oak with thick limbs only: much of the crown ends up under the ground, shown in blue](debris-trees-695/oak-thick-limbs-only.png)

## 3. Trees that a plain flood fill holds

The same sample as #172: the 100 trees up to 30 m tall that are nearest the Spawn, each cut at
1 m. It took 10.7 s on 8 threads (load 3.4).

| | result |
|---|---|
| held by a plain flood fill | 64 of 100 |
| of those, come loose with the generator method | **64 of 64** |
| loose Voxels in those trees: least / median / most | 3,529 / 187,113 / 1,040,548 |
| what held them | a neighbouring Plant, in all 64 |
| left behind if the flood stays inside the tree's own Voxels | 574,456 Voxels (4.44 %); 16 trees leave more than 5 %, 3 more than 25 % |
| left behind with the **pass-through rule** | 21,461 Voxels (0.17 %); worst tree 3,380 |

**Pass-through rule:** when a neighbour holds a place that the tree also wanted, the flood may
cross that place, above the cut only. The body takes only the tree's own Voxels. Without the
rule, a limb that crosses a neighbour's leaves is cut off and stays in the air.

## 4. What the real build needs

### The generator (`planet-gen`)

The trial changed one shipped crate. It added 185 lines, still marked as a prototype:

- `ProtoTree::shapes`, `ProtoTree::shape_bricks` and `ProtoTree::claim_near`, which find the
  tree's Voxels without asking about every brick round it.
- A re-export of `ProtoTree` in `planet.rs`. The list of limbs (`ProtoTree::limbs`) came with
  #172.

The real build needs a proper, tested form of this. It also needs the **three maths fixes**: the
new code first used `powi(2)` three times. Lint rules forbid it in the generator, because its
result can differ between platforms. Plain multiplication replaces it. Keep it that way.

### Edits while the job runs

- An Edit to a Voxel of the falling tree waits. It goes to the body when the tree starts to fall.
- Any other Edit happens at once. The swap rebuilds that brick from the ground as it is then.
- In the first tick or two the job does not yet know the tree, so every Edit waits that long.
- The job never starts again, so it always ends. If the tree turns out to be held, the waiting
  Edits happen then.

So a player's hit on the falling tree shows up to 1.8 s late (7.6 s with one worker). In
multiplayer the server must apply this rule, in its own order of messages.

### Voxels claimed by two trees

Where two trees want the same place with the same material, the world holds one Voxel. Over 100
ordinary trees this was 1,664 wood and 198,627 leaf Voxels of 19,559,231 (1.02 %); the worst tree
had 6.5 %. The trial gives them to the tree that falls. We did not measure whether this leaves a
neighbour's limb or leaves hanging. You need a rule for this.

### Butt pieces

Take the wood within one trunk radius of the axis, from the cut up to the height of one trunk
radius (at least 0.5 m). Keep only what stands above the ground. Make convex pieces from it, split by side of the trunk. This gives 4
pieces for the redwood and birch and 2 for the oak. It adds 0.3 s to the redwood's delay.

### Costs to fix

| cost | measured | fix |
|---|---|---|
| A second felling that ends while the first one's ground bricks are still moving in moves all of them in one tick | not measured; from the code, up to about 50 ms for a redwood | queue them; never move all at once |
| The butt pieces are built on one thread | 0.3 s for the redwood | split into pieces of a fixed size |
| Finding the bricks near the tree's shapes does not get faster with more threads | 126 ms on 8 threads, 139 ms on 1 (redwood) | run it in parallel |
| The main thread's limits are fixed numbers (3 ms to copy, 1 ms to move bricks in), and each job starts its own threads | — | size them from the machine; use the game's shared threads |

## What was not tested

- Drawing, lighting and meshing the moving body, GPU uploads, the network and saves.
- Physics next to real play: players, other bodies, buildings, or a tree that hits a tree.
- Collision with the real Voxel ground (the trial used a height-map), with overhangs or caves.
- Two fellings at the same time, and ten giants at once.
- Giants in the two-trees count, and the effect of shared Voxels on the neighbour.
- Leaves under the ground: they have no collision shape, so some sink in (up to 2.7 % of the
  leaves, 185 cm deep).
- Other giants and species, other slopes, other push directions (one each, where the ground
  changes least) and other cut heights.
- A slower machine or the low-end profile. One worker is not the same as a slow CPU.
- The fracture flag that keeps the tree whole.

## How the numbers were made

| item | value |
|---|---|
| Machine | shared dev box, Ryzen 7 5700G (8 cores, 16 threads), 16 GB |
| Share for the trial | 8 logical CPUs at low priority (nice 10), set by the box's load manager |
| Other work during the runs | 0.4 to 0.7 CPUs; no build or test |
| Build | release |
| Code | job rows: commit `79d831b8`; all other rows: `3b08e58f` (only the job, its test and the run script differ) |
| Trees | oak at 1447810, 1338083, 357916; birch at 1448115, 1338072, 356471; redwood at -516286, 1350820, -1394208 (Voxels) |

Run everything on a quiet machine:

```
flock -x /tmp/bvx-timing.lock crates/debris-trial/run-695.sh
```

Add `JOBS=1` before it to repeat only the felling job. `BHAYANAK_THREADS=N` limits the threads.
Tests: `cargo test --release -p debris-trial` (11 pass).
