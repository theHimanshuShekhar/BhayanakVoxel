# Research: cheaper "is it solid / is it air" checks (#562)

Date: 2026-12-31. Issue: [#562](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/562).
Code read at `b0a831ad` on `research/solid-checks-562`. Reading, code inspection and arithmetic only: no build, test, benchmark or GPU run was made for this note.

How to read a claim:

- **[S]**: our code or a linked source says it.
- **[M]**: a measured number reported on the dev box or in a trial; not measured again here.
- **[C]**: arithmetic done here, with the sum shown.
- **[I]**: inference or recommendation.

## The answer

1. **Do not make the proof fuzzier. Make it read what the fill already knows.** `solid_below` and `air_below` are proofs, not content checks. A wrong "yes" can make a hole. A "no" only means "not proved", so it costs work but is safe.
2. **Almost all the cost in a plain Region is answering the same brick questions many times.** One 8³-brick Region holds 64 families and asks for at most 4,096 `solid_below` answers, but only 896 brick coordinates can be asked about: 512 core bricks plus 384 face-shell bricks. The fill already knows those answers.
3. **After the GPU fill, the `solid_below` time is still 5.6–6.1 ms in a ~10 ms Region.** The filled source has no cache. Each duplicate inside the fill scans a Mixed brick's 512 Voxels again. Duplicates outside the filled core call the CPU generator. A wider edge fill removes the CPU calls, but not the repeated scans. The follow-up run with the edge layer was reverted without recording its numbers, so the edge saving is not measured [S/M].
4. **First choice: an exact answer bitset per Region, built once from the fill classes and used by all three family questions.** Also reuse answers inside `Family::make`, and fill the face shell on the GPU where the wider box is plain. This is small, exact, and fits the 31 December decision to fill bricks first and not add a separate air/solid step. The ceiling for the filled path is the 5.6–6.1 ms `solid_below` share: about 4–5 ms left out of ~10 ms [C].
5. **Second choice: region and block height bounds from the #777 tiles.** Use a Region's least and greatest ground once. Then most boxes are air or deep solid by a comparison, before any per-brick field work. This needs #777, and it is the main route for the CPU path, for the non-plain fallback, and for `air_below`, which fill classes cannot answer because plain ground can still hold Plants, crystals and ground cover that make air false. Trial target: 43–46 ms to 20 ms or less, with identical answers.
6. **Skip tighter intervals, Lipschitz work and SIMD for now.** They may help later. First stop asking twice and use the cheap bounds we already have.

## What the two checks ask

| Question | True means | False means | Safe error direction |
|---|---|---|---|
| `Planet::solid_below(level, coord)` | Every level-0 Voxel under the brick at `level` is solid, for certain. | Not proved solid. It does not say the brick contains air. | Never say true unless all Voxels are solid. |
| `Planet::air_below(level, coord)` | Every level-0 Voxel under the brick at `level` is air, for certain. | Not proved air. It does not say the brick contains ground. | Never say true unless all Voxels are air. |

Sources: [`planet.rs`](../../crates/planet-gen/src/planet.rs), `solid_below_with`, `air_below` [S].

**What `solid_below` accepts:**

- A brick wholly inside the Planet's solid interior [S].
- A brick wholly below the lowest ground its box can cover, when no Cave can carve it [S].
- A brick wholly under the sea surface, above the ground, which is water or ice, and has no Cave there [S].
- Strata and deep rock count as solid. Added Formations also count as solid: they add rock, they do not remove it [S].
- Water below sea level counts as solid for this proof. Ice counts as solid [S].

**What `solid_below` checks before saying no:**

1. It first tries the height at the middle of the box. This rejects most bricks that are not wholly solid without bounding the whole box [S].
2. Otherwise it calls `ground_range` on the box's corners. That asks the World map, Relief, detail, strata and rivers over the box [S].
3. It tests the sea, then `formations.may_carve_box`, which asks whether any allowed Cave kind may touch the box [S].

**What `air_below` checks:**

1. It says true at once above the Planet's maximum radius, and false at once below sea level [S].
2. It tries the middle height first [S].
3. Otherwise it must clear the ground, lake and river surfaces, crystals, added Formations and Plants. It tests the longest Plant reach first to clear high sky, then checks shorter layers only in the band where they can matter [S].
4. It rejects water and ice below sea level, and anything on or under the ground [S].

`air_below` is usually the harder question near the tree and ground-cover bands, because it must know where Plants stand [S/I].

## Who asks, and at which levels

- **Loader families.** `Family::make` in [`region.rs`](../../crates/brick-store/src/region.rs) runs `children_generated_plants`, `ChildAnswers::of`, `BesideAnswers::of` and `children_water`. The normal loader source is `PlanetSource` inside the store's shared `Memoized` wrapper [S: `loader.rs`, `store.rs`, `memo.rs`].
- **The GPU region maker.** Its `FillSource` in [`gpu_maker.rs`](../../bins/client/src/loader/gpu_maker.rs) answers from `RegionFill` classes inside the fill and calls `Planet::solid_below` outside it. `FillSource` is not wrapped in `Memoized` [S].
- **The scene.** `may_have_ground_below` uses `air_below` or a `ChildAnswers` bit when it decides whether an empty coarse brick may hide ground [S: `brick-store/src/store.rs`, `render/src/scene/select.rs`].
- **The Guard.** `guard_cell` records `solid_below` with each Guard brick [S: `planet.rs`].
- **Store and edit paths.** The store's source supplies missing bricks and proofs. Its wrapped `Memoized` table is shared by every thread [S: `brick-store/src/store.rs`, `memo.rs`].

**Level 0 does not ask `air_below` in the loader.** `PlanetSource::builds_to_find_air()` and `FillSource::builds_to_find_air()` both return true. `asked_air` therefore skips the call when the children are level 0 [S: `planet.rs`, `lod.rs`].

**Coarse levels ask both.** `ChildAnswers::of` asks `solid_below` for all eight children and `air_below` where it applies. `children_generated_plants` asks the same questions again while deciding what to generate. At a coarse parent, `air_below` is asked in both places, with no local reuse [S: `lod.rs`].

**What the GPU maker takes today.** `GpuMaker::takes` accepts only level 0. All other levels stay on the CPU [S: `gpu_maker.rs`]. The loader's region jobs exist at all levels; made levels 7 and above are split back to one-family jobs because a coarse Region held a thread for 0.7–2.2 s [S: `loader.rs`]. Region jobs default to 8 bricks a side [S: `intake.rs`].

## Where the time goes

Reported one-thread measurements for one plain 8³-brick Region (Spawn and coast, 64 families):

| Path | Total ms per Region | `solid_below` ms | Making bricks ms | Water ms |
|---|---:|---:|---:|---:|
| CPU `PlanetSource` directly [M] | 43–46 | 29–31 | 10–13 | about 1 |
| Filled ground [M] | about 10 | 5.6–6.1 | not split here | not split here |

Two cautions on the table:

- The CPU measurement timed `PlanetSource` directly, not `Memoized<PlanetSource>`. It shows the cost of the raw calls and how often the family code asks. It is not a measurement of the production loader with a warm shared cache. The normal store source is wrapped in `Memoized` [S: `store.rs`, `memo.rs`]. The filled source in the GPU maker is not wrapped [S: `gpu_maker.rs`].
- The trial that measured the filled path filled the core box only in its first version. A later temporary change filled the face shell as classes too, but it was reverted before its numbers were recorded (`b0a831ad`) [S].

A full-start split before the early middle-height exits gave `air_below` 36.1% and `solid_below` 15.5% of worker seconds. Those are old machine shares from an overloaded run, not this one-Region split [M/S: `loading-generator-audit.md`]. A trial comment reports both proofs at 7.7–30.7 µs a brick on one thread, and a GPU range pass at 0.25 ms for 591 tiles [M: #562 comment, 31 December].

### The call count in one Region

| Item | Count | How |
|---|---:|---|
| Core bricks in 8³ Region | 512 | 8 × 8 × 8 [C] |
| Families under the parent level | 64 | 4 × 4 × 4 [C] |
| Face-shell bricks outside the core | 384 | 6 faces × 8 × 8 [C] |
| Distinct brick coordinates that can be asked about | 896 | 512 + 384 [C] |
| `solid_below` calls asked per family, worst case | 64 | 8 children + 8 `ChildAnswers` + 24 `BesideAnswers` + up to 24 external face checks [C/S: `lod.rs`, `region.rs`] |
| Raw `solid_below` calls per Region, worst case | 4,096 | 64 families × 64 calls [C] |
| Duplicate calls if all 4,096 are made | up to 3,200 | 4,096 − 896 [C] |
| Calls from the core to face-shell bricks outside it | up to 768 | 384 `BesideAnswers` + up to 384 external face checks [C] |

At 7.2 µs per raw call, 4,096 calls cost 29.5 ms [C: 4,096 × 7.2 µs], which matches the 29–31 ms raw CPU measurement. The same rate for 768 outside calls costs 5.53 ms [C: 768 × 7.2 µs], close to the 5.6–6.1 ms filled-path `solid_below` measurement.

| Cost view | Arithmetic | Result |
|---|---:|---:|
| Raw CPU average per call | 29–31 ms / 4,096 | 7.1–7.6 µs [C] |
| One-thread proof range reported in trial comment | — | 7.7–30.7 µs [M] |
| Filled path, cost spread over all raw calls | 5.6–6.1 ms / 4,096 | 1.4–1.5 µs [C] |
| Filled path, if all cost is 768 outside calls | 5.6–6.1 ms / 768 | 7.3–7.9 µs [C] |

**What this arithmetic says:** the edge fallback is a strong explanation for the filled-path cost when only the core is filled. It is consistent, not proved. A Mixed brick scan inside the fill can also add cost, and the edge-layer run that would separate the two has no recorded result [S/I]. The arithmetic counts calls, not their varying cost. Different coordinates cost different amounts: interior bricks return early, while near-surface bricks ask fields and Caves. The 29–31 ms and 5.6–6.1 ms measurements combine Spawn and coast; no per-place split for `solid_below` was reported.

## Why the filled path still spends about 6 ms

`FillSource::solid_below` has three steps [S: `gpu_maker.rs`]:

```rust
if let Some(index) = self.index(coord) {
    return full(self.fill.class(index));
}
let solid = self.planet.solid_below(level, coord);
```

Three costs remain:

1. **No cache for repeated answers.** `FillSource` is not wrapped in `Memoized`. It has no per-Region bit table. The same sibling or neighbour brick is asked again.
2. **Mixed bricks are scanned on every call.** `full` matches `Class::Mixed(voxels)` and runs `voxels.iter().all(|&v| v != 0)`. That is 512 Voxel tests per call. A 512-bit mask test can do the same check with eight `u64` words. A one-bit answer per brick does it with one bit.
3. **Bricks outside the core go to the CPU.** In the core-only version, up to 768 outside calls per Region reach `Planet::solid_below`. Each call repeats the work that the fill has already done. The edge layer in #781 fills 10³ bricks: the 512 core bricks get contents, the 384 face-shell bricks get only a class, and the 104 edges and corners are marked as "not solid" [S: `render/src/fill.rs`, `ask_edged`, `edged`]. This is exactly enough for `solid_below` on the face shell. It cannot answer `air_below`, because `Class::Air` on a face brick means "not all solid", not "all air".

The current GPU edge layer is used only when the wider 10³ box is also plain [S: `gpu_maker.rs`]. Where the wider box is not plain, the CPU fallback remains. The PR #781 notes report plain-region counts of 3090/3090 at Spawn, 3091/3091 at forest, and 879/3031 at coast [S]. A plain core does not guarantee a plain wider box, and coast has many non-plain regions. Any solution must work there too, by caching the CPU fallback answers once per coordinate.

## Techniques, in ranked order

Ranks are by likely gain and effort for the checks. They overlap, so do not add the percentages.

### 1. Exact answer bits from filled ground (recommended first)

**What to do.**

- In `FillSource` (or in the Region result), build a small exact table for the filled box. One bit per brick means "all 512 Voxels are solid". For a Mixed class, scan its 512 Voxels once when the table is built, not on every question.
- Read `solid_below` from that bit table. Read the 8 child bits and 24 `BesideAnswers` bits for `Family::make` from the same table. Keep false for Air, for edge/corner placeholders, and for anything outside the fill.
- Use the 10³ `ask_edged` class layer where the wider box is plain. For a non-plain wider box, cache the CPU fallback answer by coordinate in the same per-Region halo table, so 768 repeated outside calls become at most 384 CPU calls and then lookups.
- Have `Family::make` pass its child answers into generation, or compute `ChildAnswers` once and reuse its bits. This removes the child solid calls from `children_generated_plants` and the coarse-level duplicate `air_below` calls. A local reuse patch is useful even before the Region table.
- In the #781 fill pass, emit the one-bit "all solid" summary while the brick's material mask is already in registers. The existing code has 512-bit `VoxelMask` and `solid_mask` on `Brick`, plus bitwise `block_bits` and `exposed_mask` helpers in `lod.rs` [S: `brick.rs`, `lod.rs`]. No new pass is needed, and this follows the 31 December decision of "fill first, no separate air/solid step".

**Fit here.** Very good. #780 gives the Region/family interface. #781 gives exact fill classes and the face-shell classes. The current trial already reads classes, so this is mostly removing repeated work and adding a table. CPU-only games and servers still need the CPU fill or CPU source; #777 gives the CPU tile fill path.

**Saving arithmetic.** The table reduces at most 4,096 solid calls per Region to 896 distinct answers, removing up to 3,200 repeated calls (78%) [C]. If the whole 5.6–6.1 ms `solid_below` share in the filled path goes away, the ~10 ms Region becomes ~3.9–4.4 ms [C: 10 − 6.1 = 3.9, 10 − 5.6 = 4.4]. That is a ceiling, not a forecast. It assumes all of the 5.6–6.1 ms is the per-call work; the edge-layer split was not recorded, and Mixed scan cost is not separated. It also does not include the cost of building the table, which is one pass over 896 bricks or 10³ classes.

For a CPU path that already has the fill (the #777 version), reading proof answers from fill classes replaces proof calls with bit reads once the fill exists. Do not subtract the raw 29–31 ms from production CPU load yet: the production store uses `Memoized`, and the fill itself has its own cost.

**Exact or conservative?** Exact when built from the same fill bytes. `Class::Solid` is all solid. `Class::Air` is not all solid, so false is correct. `Class::Mixed` is true only if all 512 Material ids are non-zero. `dress_over` skips the crystal and tree layers for a uniform solid brick; other growth writes Plants into the brick. The fill tests compare dressed bricks with the CPU source. Build the summary from the final brick if any growth can remove solid [S/I: `dress_over`, fill tests].

**Hole risk.** Low if the fill bytes are exact and `Class::Mixed` is checked for all non-zero. A wrong true would be a hole, so keep the compare-to-CPU test over every asked coordinate, not just brick bytes. Keeping false for unknown coordinates is safe.

**Determinism.** Exact bytes and fixed bit positions; no hash-map iteration or thread order in the result. Same table at 1, 4 and all threads, and same bytes on CPU and GPU as the existing fill spot checks [S: #781/#562 trials; ADR 0003]. Cache eviction cannot change an answer because the table is pure.

**Effort.** Small. Most work is in `gpu_maker.rs` and `Family::make` plumbing, plus the fill summary bit. No new maths.

**Dependencies.** #780 and #781 directly. #777 only for the CPU fill version. #779 is not needed.

### 2. Region and block height bounds (recommended second trial)

**What to do.**

- Use the exact tile heights from #777 to keep each tile's 8 × 8 block least and greatest height. The `wip/ground-from-tiles-562` branch already has this in `planet/filled.rs`: `FillTile.blocks`, `Planet::region_ground`, and per-Region face bounds [S].
- For each box, compare its bottom and top with the least and greatest ground of the Region or block. If the box is below the least ground and no Cave may carve it, `solid_below` is true. If it is above the greatest ground, water, ice, crystal and Plant top, `air_below` is true.
- Use these bounds before `height_in` and `ground_range`. Keep the existing `may_carve_box` test unless a conservative Region Cave check also proves no Cave can touch.
- Add a conservative Cave/Formation presence volume per Region or height slab. If no Cave kind is allowed and near, one check covers the whole Region instead of 512 per-brick checks. If a kind may carve, keep the exact per-brick test. The current `carvers_near` and `may_carve_box` are the fallback [S: `formation.rs`].

**Fit here.** Strong for the CPU path, coarse levels, the non-plain fallback, and `air_below`. It does not replace the fill bits for plain `solid_below`: if the fill has already made the brick, its class is cheaper and exact. It does replace many proof calls before fill exists, which is what the 43–46 ms CPU source spends 29–31 ms on. #777 tiles are the source of exact heights; #779 is the optional GPU height service, and it was paused in the 31 December order.

**Saving arithmetic.** The ceiling is the whole 29–31 ms proof share of a 43–46 ms Region. Bricks (10–13 ms) and water (~1 ms) remain, plus bound checks. If proof calls fall to near zero, the floor is roughly 11–14 ms plus bound work [C]. That makes a target of 20 ms or less reasonable, but it is conditional. The #777 tile trial found tile ranges decided about 42% of job bricks at Spawn and 43% at the border; that was a terrain fill measurement, not a `solid_below` measurement, so do not copy the percentage here [S/M: `loading-ground-tiles-trial.md`]. Exact fraction of proof boxes answered by ranges is unknown.

A Region check can replace up to 512 per-brick `may_carve_box` calls with one when no kind touches [C: 512 boxes]. The total time share of `may_carve_box` is not measured, so claim no milliseconds for that part.

**Exact or conservative?** Exact only if the bounds are proven. Exact block min/max from exact whole-number tile heights is safe. A sampled height range is not a proof by itself. Trial 4 found one wrong answer with no margin; trial 6B traced that specific case to a strata-step bug, which was fixed. With a margin of 1 point, the trial got 0 wrong in about 145,000 bricks [M: #562 comments]. That is evidence, not a written proof. The exact CPU tiles do not have this sampling issue. Any bound that may miss a peak or a Plant top must return false.

**Hole risk.** Higher than rank 1 because bounds cover many bricks. Too-tight ground, water, Plant or Cave bounds can say "solid" where there is air, or say "air" where there is ground. A missed Cave makes a solid answer wrong. Use integer min/max from exact heights, a proven margin, and tests that compare every answer with `Planet::solid_below` and `air_below` on sampled and boundary bricks. Keep the existing direct tests.

**Determinism.** Exact whole-number tile heights and integer min/max give the same answers at any thread count. Building a Region bound must not depend on which worker asked first; compute from the tile or Region key alone. ADR 0003 applies.

**Effort.** Medium. The WIP branch has the block and Region height data, but wires it only into terrain (`filled_terrain`), not yet into `solid_below` or `air_below` [S]. Wiring proofs, adding Cave presence bounds and checking every boundary case is the main work.

**Dependencies.** #777 for tiles and exact heights. #780 for Region batching and sharing. #781 is independent (fill classes give the plain path). #779 optional for GPU heights; not required for CPU trial.

### 3. Stop asking the same family questions twice

This is a small part of rank 1, but it is worth doing even before a Region table exists.

**What is asked twice today.** In `children_generated_plants`, each child's `solid_below` is remembered in a local `solid` array only for that function. Then `ChildAnswers::of` asks all eight `solid_below` again and asks `air_below` at coarse levels. `BesideAnswers::of` asks 24 bricks, some of which are another family's children. `children_generated_plants` also calls `solid_below` on external neighbours while testing "buried", on top of the same neighbours later asked by `BesideAnswers` [S: `lod.rs`, `region.rs`].

**Saving arithmetic.** Reusing the 8 child answers inside a family removes 8 of up to 64 solid calls per family: 512 calls per Region, 12.5% of the 4,096 worst case [C: 8 × 64 = 512; 512 / 4,096 = 12.5%]. At 7.2 µs that is up to 3.7 ms raw [C: 512 × 7.2 µs]. The normal CPU store's `Memoized` already hides repeats, so this is mainly a win for `FillSource` and for the raw family path. At coarse levels, reusing the 8 `air_below` bits removes another duplicate set [S]. The larger repeat cut (3,200 calls) comes from the Region table in rank 1.

**Exact or conservative?** Exact. Same pure question, same coordinate and level, same answer. Reusing an answer changes nothing.

**Hole risk.** None if the key includes level and coordinate. A wrong bit-map index or wrong level would be a hole; use an array indexed from the Region's first coordinate and a test.

**Determinism.** Same answer regardless of thread; no shared mutation. The result is a fixed set of bits.

**Effort.** Small. Pass `ChildAnswers` or the child bits into `children_generated_plants`; or compute the bitset first. Region table does the larger part.

**Dependencies.** The local reuse needs nothing new. Sharing across families needs #780's Region jobs. Richer `BesideAnswers` reuse does not need #781, but its main caller is the GPU maker.

### 4. GPU exposure and occupancy masks, and bitwise neighbour tests

**What to do.** Have the #781 fill write the one-bit "all solid" summary per brick, and optionally per-face "all solid" masks for neighbour tests. Use `VoxelMask` and bitwise tests in the CPU twin when a Mixed brick is queried. The existing code already uses `VoxelMask` and bitwise `block_bits` / `exposed_mask` in `downsample` [S: `brick.rs`, `lod.rs`]. The fill pass can compute the summary from the same 512-bit material mask it already builds; no extra pass and no extra readback of voxel contents is required.

**Fit here.** This is the implementation form of rank 1, not a separate extra saving. It also gives a cheap exact neighbour answer: "all solid" is `mask == full`, and "not all solid" is `mask != full` (with `full` built from eight `u64::MAX` words). It does not answer `air_below` for Plain ground that can hold Plants or crystals; that needs rank 2's top bound or the final dressed brick.

**Saving arithmetic.** Same call reduction as rank 1: 512-bit scan per duplicate becomes eight word compares or one bit test. The table is 1,000 bits = 125 bytes for a 10³ box, or 896 bits = 112 bytes for the core plus face shell [C: 1,000 / 8 = 125; 896 / 8 = 112]. Cost of the summary at fill time is part of the existing per-brick mask work [I].

**Exact or conservative?** Exact from the fill mask. Be careful not to call a 10³ edge/corner placeholder Air "all air"; only "not solid" is known there.

**Hole risk.** Low, with the same condition as rank 1: all-solid must mean all 512 Voxels are solid after the fill and after dressing.

**Determinism.** Bit masks are fixed-size arrays and pure functions. Same on all threads and GPU/CPU. ADR 0003.

**Effort.** Small as part of #781. Filling a separate mask service or readback would not be worth it.

**Dependencies.** #781 and #780. #777 only if the CPU path uses tiles.

### 5. Conservative Cave and Formation presence volumes

**What to do.** Cache per Region, or per height slab, whether any allowed Cave kind can touch it. `formations.may_carve_box` already narrows by allowed kind, band, `near_box` and `kind.touches` [S: `formation.rs`]. For a box where no kind is allowed or near, answer "no carver" once for the whole Region. For a box where a kind may touch, call the current exact test. The map's allowed-kind checks are already shared; the remaining cost is per-brick iteration through entries.

**Fit here.** It helps deep and mid-depth `solid_below` boxes where ground bounds alone cannot prove solid because `may_carve_box` is asked every time. Plain regions reject Cave and Formation up front [S: `plain.rs`], so this mostly helps non-plain ground and the CPU path. Formations add solid and do not block solid; they affect `air_below` through their reach, which must stay conservative [S: `planet.rs`].

**Saving arithmetic.** One Region check in place of up to 512 per-brick `may_carve_box` calls when no carver is present [C: 512 = 8³]. The share of proof time inside `may_carve_box` is not measured. Do not claim a millisecond saving until counters show the call count and time.

**Exact or conservative?** Conservative. A "no Cave" answer must cover every allowed kind and every shape that can enter the box, including the `touches` fallback for coarse or wide Voxels and the water/sea rule. If the cache cannot prove absence in that box, return "maybe" and call `may_carve_box`.

**Hole risk.** High if a presence volume misses a Cave. A missed Cave makes `solid_below` true and can bury or delete a Cave wall. Test with the existing `may_carve_box` oracle and Cave-heavy places, not just Spawn.

**Determinism.** Pure function of seed, map and box. Build in fixed order or on demand per key. No thread-count dependence.

**Effort.** Medium. Needs Cave placement volumes or a two-level cache. The existing `carvers_near` work is a useful base [S].

**Dependencies.** #777 or #780 help share per-Region results. #781 is not needed. #779 is not needed.

### 6. Remove or delay hidden-brick questions

**What to do.** Skip proofs for bricks that are provably hidden, or delay `BesideAnswers` until a Region reaches the scene. The current code already skips a child as "buried" only when `solid_below` proves the child and all six neighbours solid, and the water path does not expose it [S: `lod.rs`]. Other hidden-brick skipping would need a proof from the store or Region bounds.

**Fit here.** Limited. The scene needs `BesideAnswers` to know whether neighbouring bricks hide faces when the region arrives [S: #577, `store.rs`, `render`]. Deciding not to ask because the brick is out of view today can be wrong when the player turns. ADR 0004 keeps the whole circle resident, so culling by view is an ordering choice, not a saving for all time [S]. Luanti skips blocks its occlusion test proves hidden before generation [S]. That is a valid model, but it depends on a conservative occlusion proof and fits the scene's needs.

**Saving arithmetic.** Unknown. If a hidden brick is skipped before its children are asked, it saves all its child and neighbour proof calls. We have no count of safe hidden bricks and no proof ready. Do not credit a number.

**Exact or conservative?** Must be conservative. Do not guess air or buried from geometry alone. A wrong hidden claim is a hole. Delaying is safe only if a fallback runs before the brick can be seen; it saves latency, not total CPU work.

**Hole risk.** High for hiding by view or incomplete occlusion; low for delaying with fallback. Our rule is that holes are hard failures.

**Determinism.** Order-only hiding can be deterministic if driven by the final proof, not by worker timing. Any hidden claim must be independent of thread count and view history.

**Effort.** Medium to large because it touches the scene and store. Not a first trial.

**Dependencies.** #577 scene intake, #780 Region sharing, #781 only if Regions expose hidden bits. Not needed for first wins.

### 7. Tighter intervals, affine arithmetic and Lipschitz bounds

**What we have.** Interval bounds per noise cell (`noise.rs`, `lattice_range`), detail bounds (`detail.rs`, `bounds`), a middle-height shortcut, and box bounds on eight corners [S]. Outside work shows the family of methods: Keeter's MPR uses interval arithmetic to skip full and empty regions and simplify each region's expression [S]; Fidget does similar on the CPU and reports 351 of 752 active 2D tiles and average tape length from 254 to 20 clauses in its example. Its JIT is 31× faster than its interpreter on brute force, yet only about 25% faster (6 to 4.6 ms) in its optimised renderer [S: [Fidget](https://www.mattkeeter.com/projects/fidget/)]. Lipschitz pruning builds a smaller shape tree per region with the same result [S: [paper](https://onlinelibrary.wiley.com/doi/10.1111/cgf.70057), [code](https://github.com/wbrbr/LipschitzPruning)]. A recent blog describes tree pruning from a Lipschitz bound on SDF gradients [S: [Gradients are the new intervals](https://www.mattkeeter.com/blog/2025-05-14-gradients/)].

**Fit here.** These methods help when a bound is much simpler than the exact function and most boxes are far from the surface. Our tiles and fill now provide an even cheaper exact bound for plain ground. What remains is non-plain ground, Caves, Formations and Plants. Tightening those bounds might help, but it is branchy per-brick work, and the existing proofs already use intervals and early exits. The Fidget result is the warning: after culling is good, a faster evaluator helps much less [I].

**Saving arithmetic.** None credited. It can at best reduce the remaining proof calls or field evaluations after ranks 1–2. There is no count of those calls yet.

**Exact or conservative?** Bounds must be conservative. If a bound is widened or rounded wrongly, the "solid" answer can be wrong. Keep the existing direct tests. The world must not change, so no new noise formula or hash.

**Hole risk.** Medium. A real-valued interval bug, a missed octave or a wrong gradient bound can cause a false solid answer. Test against the exact function at corners, ridges and high roughness.

**Determinism.** Exact f64 interval arithmetic on a fixed operation order is deterministic across CPUs under ADR 0003. Avoid fast-math, fused multiply-add reassociation and different libm calls. Whole-number bounds are simpler and match ADR 0003.

**Effort.** Large. It touches the maths core and needs proof tests for every bound.

**Dependencies.** None required, but measure after #777 and #781. Do not spend the first trial here.

### 8. SIMD batches

**What to do.** Vectorise the field and detail evaluations that remain in proof boxes using element-wise operations. [`pulp`](https://docs.rs/pulp/latest/pulp/) gives runtime dispatch to AVX2 and other targets; [`wide`](https://docs.rs/wide/latest/wide/) gives `f64x4` but I saw no runtime dispatch in its docs [S/I].

**Fit here.** Poor as a first step. It speeds arithmetic inside each call; it does not remove duplicate calls, Mixed scans or edge fallbacks. The baseline x86-64 target gives two `f64` lanes; four or eight lanes need a runtime-chosen AVX2 path [S/I: build target, `pulp`]. The only speed table checked here is FastNoise2: 261.10 M points/s with AVX2 against 47.93 M points/s for FastNoise Lite, 5.4× [S: [FastNoise2](https://github.com/Auburn/FastNoise2)]. That is another library, single-precision output and bulk uniform grids, not our result. Do not apply its factor to us.

**Saving arithmetic.** If arithmetic is a fraction `f` of proof time and SIMD makes it `k` times faster, proof time falls to `(1 − f) + f/k`, so the saving is at most `f(1 − 1/k)`. Without measuring `f`, no honest number exists. Do not use the FastNoise2 factor for our forecast.

**Exact or conservative?** Exact only if each lane performs the same IEEE 754 operations in the same order. Rust does not fuse `a*b + c` or reassociate floats by default ([RFC 3514](https://github.com/rust-lang/rfcs/blob/master/text/3514-float-semantics.md)) [S]. No fast-math, no reordered sums, no approximate transcendentals. A conservative scalar fallback makes it safe but adds branches.

**Hole risk.** Low if element-wise and tested bit-for-bit. A reordered operation changes heights and can change proof answers; that violates ADR 0003.

**Determinism.** Element-wise SIMD can be bit-identical across CPUs (the same single-precision or double-precision operations per lane), if the target is chosen at run time and the operation order is fixed. Test at 1, 4 and all threads and against scalar, and on different CPUs.

**Effort.** Medium to large. Vectorising branchy noise and warped boxes is harder than flat arrays. Do not start here.

**Dependencies.** None; after ranks 1–2.

## Outside sources and what to take from them

These sources share ideas, not our measurements. None reports a gain for BhayanakVoxel.

| Source | What the source says [S] | What I infer for us [I] |
|---|---|---|
| Keeter, [Massively Parallel Rendering of Complex Closed-Form Implicit Surfaces](https://www.mattkeeter.com/research/mpr/) (SIGGRAPH 2020) | Subdivides space on the GPU, uses interval arithmetic to skip empty and full regions, and shortens the expression per region. | Cheap proven bounds before evaluation are the main lever. Our fill classes are the strongest bound for plain ground. |
| Keeter, [Fidget](https://www.mattkeeter.com/projects/fidget/) | CPU compiler and evaluator; in its 2D example, 351 of 752 tiles are active and average tape length drops from 254 to 20 clauses. JIT is 31× faster than its interpreter, but only about 25% faster in the optimised renderer. | Once culling works, faster arithmetic matters less. Fix repeated questions and classification first. |
| [Lipschitz Pruning](https://onlinelibrary.wiley.com/doi/10.1111/cgf.70057) ([code](https://github.com/wbrbr/LipschitzPruning)) | Builds a smaller hierarchical tree of shapes per region with the same result. | Useful later for Cave and Formation primitives; no usable numbers found for our kind of terrain. |
| Keeter, [Gradients are the new intervals](https://www.mattkeeter.com/blog/2025-05-14-gradients/) | Describes hierarchical pruning from the Lipschitz property of signed distance fields and bounds on gradients. | A later bound improvement, not a substitute for exact fill or tile bounds. |
| [PlayCanvas VoxelOccupancy](https://api.playcanvas.com/engine/classes/VoxelOccupancy.html) | Solid voxels are stored as a solid/empty grid in a sparse octree, with CPU queries for position and ray hits and a texture for shaders. | A one-bit-per-brick summary and per-brick masks are ordinary, proven representations. Their use is collision/ray queries; ours is proof, so the fit is partial. |
| [Luanti / Minetest occlusion PR #8812](https://github.com/luanti-org/luanti/pull/8812) and [map.cpp](https://github.com/luanti-org/luanti/blob/master/src/map.cpp) | Checks whether blocks are occluded before loading or generating them, and skips hidden blocks. | Hidden-brick skipping can pay, but only with a safe occlusion proof. Our view can turn, so do not hide by view alone. |
| Tevs et al., [Maximum Mipmaps](https://dl.acm.org/doi/10.1145/1342250.1342279) | The page is gated and I could not read the full text here. The title and the usual meaning of maximum mipmaps point to a hierarchy of maximum/minimum height maps for fast ray traversal. | Same idea as block and Region min/max heights in #777. Verify the paper details before relying on them; use proven min/max, not a sample. |
| Laine and Karras, [Efficient Sparse Voxel Octrees](https://research.nvidia.com/sites/default/files/pubs/2010-02_Efficient-Sparse-Voxel/laine2010i3d_paper.pdf) | Uses a sparse voxel octree with occupancy information for fast traversal and rendering. | Occupancy summaries and bit masks are standard. We can keep them small: 1 bit per brick. |

For SIMD determinism, see [RFC 3514](https://github.com/rust-lang/rfcs/blob/master/text/3514-float-semantics.md), [`pulp`](https://docs.rs/pulp/latest/pulp/) and [`wide`](https://docs.rs/wide/latest/wide/). For the FastNoise2 figure, see its [repository](https://github.com/Auburn/FastNoise2).

## Top two trials

### Trial A: answer filled ground from an exact Region bitset

**Question.** Does reading answers from the fill, instead of asking `FillSource` again, remove the 5.6–6.1 ms `solid_below` cost in a filled plain Region?

**Setup.** Use plain 8³-brick Regions at Spawn and coast, as in the reverted split. Compare three runs of the same Region: core-only fill with CPU edges, wider `ask_edged` fill where plain, and the new bitset/halo cache. Time `solid_below` and total family time on one thread. Also run 1, 4 and all threads for hashes.

**Change to try.** Build one exact all-solid bit per brick for the 10³ box. Fill it from classes; scan Mixed bricks once. For outside coords whose class is unknown, cache the CPU answer once in the same table. Read all child, child-answer and beside-answer bits from the table. Record `cpu_edge_bricks`, calls, and time in `solid_below`.

**Pass mark.**

- Same families, bricks, bytes and hash as today and as the CPU source on the same places.
- Every true `solid_below` equals `PlanetSource::solid_below`, and every false is allowed to be "not proven". No false true.
- Zero `cpu_edge_bricks` for Regions whose wider 10³ box is plain, and no repeated CPU calls for the same coordinate where cached.
- `solid_below` time for the plain Region drops from 5.6–6.1 ms to 1 ms or less, **or** total Region time drops from about 10 ms to 5 ms or less, one thread.
- Same results at 1, 4 and all threads, and same bytes on GPU and CPU.

**Fail mark.** Any byte, family, hash or true-answer mismatch; any hole on the compared seeds; or no clear drop in the measured `solid_below` time. If wider edge regions are rare at the coast, report the plain-wide share and judge the cache on the non-plain cases separately.

**What it settles.** How much of the 5.6–6.1 ms is CPU edge fallback, how much is Mixed rescans, and whether the one-bit table is enough. It also tells us whether to keep `Memoized` for CPU edge misses.

**Dependencies.** #780 and #781. It does not wait for #777 or #779.

### Trial B: use Region and block height bounds for the CPU proof path

**Question.** Can exact Region/block min/max heights replace most per-brick field and Cave checks, and at least double the plain Region CPU speed?

**Setup.** On the #777 tile branch with the `wip` 8×8 block ranges and `region_ground` bounds, wire the bounds into `solid_below` and `air_below` for plain Regions first. Compare against today's CPU source on the same Spawn and coast Regions. Include non-plain regions separately for the Cave/Formation bounds. Test all 1/4/all threads and compare answers with `Planet::solid_below` / `air_below` for every ask, not just sampled bricks.

**Pass mark.**

- Plain Region one-thread time drops from 43–46 ms to 20 ms or less (at least 2×).
- Every `solid_below` and `air_below` answer equals today's exact answer for every asked coordinate. No false true.
- Same bricks, families, bytes and hashes at 1, 4 and all threads; zero holes on the checked seeds and places.
- Report the share of boxes decided by a Region bound, by a block bound, and still needing a per-brick proof. Report where `air_below` still needs Plant/crystal reach.

**Fail mark.** Any answer or byte mismatch, any unproven bound, or less than 2× on the target Regions. If it fails, inspect the bound-hit share before making the bounds tighter; do not add a sampled margin without a written proof.

**What it settles.** Whether tile height ranges are enough for proofs, and whether the CPU fallback can use the same cheap path as the GPU fill.

**Dependencies.** #777 and #780. #779 optional, not needed. #781 is not required for the CPU trial.

## Skip list for now

- **Do not add a separate GPU air/solid pass.** The 31 December decision puts fill first; #781's fill already knows the solid mask. Emit a summary bit there if needed.
- **Do not sample height bounds without a proven margin.** Trial 4 showed one wrong answer with no margin. A sample is not a proof.
- **Do not skip hidden bricks by view direction alone.** The player can turn, and a wrong hidden claim is a hole. Keep the existing proof-based buried check; delay only with a fallback.
- **Do not rewrite intervals, Lipschitz bounds or SIMD first.** They do not fix the repeated-ask and fallback costs. Measure them only after the bitset and height bounds are in.
- **Do not change the noise, hash or world to make checks cheaper.** These checks must keep the same answer for the same world. A new ground formula belongs to #777/#781 and its own picture approval, not to this cleanup.
- **Do not remove `air_below` everywhere.** Level 0 of the loader already skips it, but coarse levels and the scene still use it. Removing it where Plants can be would make holes.

## What we still do not know

- How much of the filled path's 5.6–6.1 ms is CPU edge fallback and how much is Mixed rescans. The edge-layer run was reverted before recording numbers.
- How often the normal store's `Memoized` cache misses in a real multi-threaded load, and how much lock contention costs. The 29–31 ms raw measurement did not include it.
- What fraction of `solid_below` calls say true, false, or "not proved near the surface", and how that changes between Spawn, coast, forest and mountains.
- The cost share inside `may_carve_box` and `formation_reach`, and how many Regions have no Cave or Formation nearby.
- The fraction of plain Regions whose wider 10³ box is also plain. PR #781 gives plain core counts, but not wider-box counts for each place.
- Whether exact height bounds decide enough coarse-level `air_below` boxes, where Plant reach is the remaining cost.
- The cost of building the Region bitset and reading Mixed classes, and whether the GPU fill can return the summary bit without extra readback.
- A written proof for any GPU height margin. Exact CPU tiles and fill do not need that margin; a GPU height path still does.

## Sources in our code

- [`crates/planet-gen/src/planet.rs`](../../crates/planet-gen/src/planet.rs): `solid_below_with`, `height_in`, `air_below`, `PlanetSource`.
- [`crates/planet-gen/src/formation.rs`](../../crates/planet-gen/src/formation.rs): `carvers_near`, `adds_near`, `may_carve_box`, `reach_over`.
- [`crates/planet-gen/src/planet/plain.rs`](../../crates/planet-gen/src/planet/plain.rs): `Planet::plain`, `NotPlain`, 8³ Region rules.
- [`crates/planet-gen/src/fill.rs`](../../crates/planet-gen/src/fill.rs): whole-number fill definition, column ground.
- [`crates/planet-gen/src/planet/filled.rs`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/wip/ground-from-tiles-562/crates/planet-gen/src/planet/filled.rs): WIP 8 × 8 block min/max and `region_ground` (branch `wip/ground-from-tiles-562`).
- [`crates/brick-store/src/lod.rs`](../../crates/brick-store/src/lod.rs): `children_generated_plants`, `ChildAnswers::of`, `BesideAnswers::of`, `asked_air`.
- [`crates/brick-store/src/region.rs`](../../crates/brick-store/src/region.rs): `Region`, `Family`, `Family::make`, `RegionMaker`.
- [`crates/brick-store/src/memo.rs`](../../crates/brick-store/src/memo.rs): shared `Memoized` table.
- [`crates/brick-store/src/store.rs`](../../crates/brick-store/src/store.rs): source wrapping, `may_have_ground_below`.
- [`crates/brick-store/src/brick.rs`](../../crates/brick-store/src/brick.rs): `VoxelMask` and `solid_mask`; `block_bits` and `exposed_mask` are in `lod.rs`.
- [`crates/render/src/fill.rs`](../../crates/render/src/fill.rs): `RegionFill`, `Class`, `ask_edged`, `edged`, `SPOT_CHECK`.
- [`bins/client/src/loader/gpu_maker.rs`](../../bins/client/src/loader/gpu_maker.rs): `FillSource`, `full`, `box_of`, `GpuMaker::takes`.
- [`bins/client/src/loader.rs`](../../bins/client/src/loader.rs): region jobs, `split_coarse`, `SPLIT_FROM_LEVEL`.
- [`bins/client/src/intake.rs`](../../bins/client/src/intake.rs): `JOB_REGION_SHIFT`, loading regions.
- [`crates/render/src/scene/select.rs`](../../crates/render/src/scene/select.rs): scene `air_below` / `may_have_ground_below` use.
- Prior research: [`loading-generator-audit.md`](loading-generator-audit.md), [`loading-cpu-techniques.md`](loading-cpu-techniques.md), [`loading-ground-tiles-trial.md`](loading-ground-tiles-trial.md).
- Related work: [#777](https://github.com/theHimanshuShekhar/bhayanakvoxel/pull/777), [#780](https://github.com/theHimanshuShekhar/bhayanakvoxel/pull/780), [#781](https://github.com/theHimanshuShekhar/bhayanakvoxel/pull/781), [#768](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/768), [#562](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/562).
- Decision trail: #562 comments of 31 December 2026 (fill first, no separate air/solid step; plain ground first; exact results; one world change; #779 paused).
