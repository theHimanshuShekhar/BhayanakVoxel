# Research: faster voxel loading without the GPU (#554)

Date: 2026-12-25. Reading and analysis only: nothing was built or timed for this note.

Marks used below:

- **[source]** stated by the linked source, or read in our code or docs.
- **[calc]** my arithmetic, with the sum shown.
- **[inference]** my judgement. Not measured.

## Short answer

The techniques that pay elsewhere are all one idea: **do not evaluate what a cheap bound, a shared result or a coarser level already answers**. We already do much of it. Our waste is near the player, at level 0:

- **The "is this brick air?" test costs about as much as the brick and rarely says yes.** Of the level 0 bricks we build, 87% are air ([calc] 7.0 M / 8.03 M), and the test can have skipped at most about 10% of the children it was asked about ([calc], below).
- **So the first step is to find out why `air_below` says "not sure"**, and to try the loader without it at level 0. Both are cheap experiments and both keep our output identical.
- **After that**: make air bricks cheap (bound by the plants actually placed, not by the most a plant could reach), reuse bounds across sibling bricks, try release build flags, then vectorise.
- **Ordering by view direction** does no less work, but the screen is sharp sooner. ADR 0004 allows it.
- **Everything ranked 1 to 8 below keeps the output identical.** Only sampling the terrain more coarsely or using cheaper noise changes it, and that belongs to the one allowed world change.

No source gives a gain we can copy. The published numbers are for other workloads (GPU rendering of implicit shapes, other noise libraries, other games). The estimates for us come from our own audit and are rough.

What this does not promise: the #551 targets. The far view was close to full detail at about 40 s against a target of 30 s, and level 1 ground at 25 to 100 m was still behind at 100 s against a target of 5 s for ground within 100 m ([source] #551, measured before [#548](https://github.com/theHimanshuShekhar/bhayanakvoxel/pull/548) changed the load order). The second gap is at least 20 times ([calc] 100 s / 5 s). Nothing here that keeps output identical is likely to close it alone [inference].

## Where we stand

From [docs/perf/resource-audit.md](../perf/resource-audit.md), section "Where the first fill's time goes near the player (#544)", on branch `perf/generation-cost-544` [source]:

- To "near 200 m complete": 11.85 M bricks built, 2.02 M kept (17%). 9.86 M air (83%), 0.33 M uniform, 1.72 M mixed. 76% of jobs kept nothing.
- Level 0 alone: 1.12 M jobs, 8.03 M bricks, 7.0 M of them air.
- Time inside the ground half of the jobs (inclusive worker wall seconds, 3,464 in all): `air_below` 1,251, `solid_below` 537, making bricks 1,368 (terrain 711, trees 635, cover 38, crystals 4).
- Already done: `solid_below` and `air_below` answer early from the ground height at the box's middle (about 200 to 155 CPU seconds on a 200,000 job replay, same hash). Also #548's coarse-first order.
- Left after that cut (60,000 job replay, inclusive, so they overlap): making bricks about 55%, `air_below` about 37%.
- In an earlier run on the same branch (before the cut): at level 0, `air_below` cost 71 µs a call, a level 0 brick 61 µs, and the test was true for about 13% of calls.

All these times are from an overloaded box. Read the shares, not the seconds.

**The skip limit** [calc]: 1.12 M jobs × 8 children = 8.96 M children; 8.03 M were built; (8.96 − 8.03) / 8.96 = 10%. That 10% also includes buried bricks and bricks already held, so air proofs are at most that.

**Not known:** how much of the brick-making time goes into the air bricks, and which of the tests inside `air_below` (ground, water, trees, cover, crystals) refuses the air bricks we then build. Both decide the ranking. Counting them is a small job.

## The techniques

### 1. Finding the surface first, and bounds

What others do:

- Keeter's [Massively Parallel Rendering of Complex Closed-Form Implicit Surfaces](https://www.mattkeeter.com/research/mpr/) (SIGGRAPH 2020, GPU) subdivides space, uses interval arithmetic to skip empty and full regions, and also shortens the expression for each region. The paper reports that expression complexity falls by two orders of magnitude in one benchmark [source].
- Its CPU successor [Fidget](https://www.mattkeeter.com/projects/fidget/) shows the same: in its 2D example only 351 of 752 tiles (8×8) are active, and the average tape drops from 254 to 20 clauses. Its compiler to machine code is 31 times faster than its interpreter on brute force, but in the optimised renderer it gains only about 25% (6 ms to 4.6 ms) [source]. The lesson: once empty space is culled well, a faster evaluator matters much less [inference].
- [Lipschitz Pruning](https://onlinelibrary.wiley.com/doi/10.1111/cgf.70057) ([code](https://github.com/wbrbr/LipschitzPruning)) builds a smaller shape tree per region with the same result, and [Segment Tracing](https://onlinelibrary.wiley.com/doi/abs/10.1111/cgf.13951) uses local Lipschitz bounds instead of one global bound [source]. I got no usable numbers from either.

What we have [source]: interval bounds per noise cell (`noise.rs`, `lattice_range`), a gradient (Lipschitz) bound and a second-derivative bound, `solid_below` / `air_below` proofs that skip a child before it is built (`lod.rs`), early exits for air, water and deep rock in `Planet::terrain`, and the narrowing of Biomes and carvers per brick. So the method is in place. What fails is how tight and how cheap it is near the surface.

What is left, all identical if the bounds stay proven [inference]:

- **Why does `air_below` refuse?** My guess is tree and cover reach: the test must allow for the tallest thing that could stand there, so the air between and above plants is never proven. This is a guess and needs the count.
- **Bound by what is placed.** Plant placement is deterministic, so the plants near a region can be queried once and their real boxes used instead of the largest reach.
- **One answer for many bricks.** A ground-height range (and a plant ceiling) computed once for a region or a parent box can rule out every brick above it, instead of one test per child.
- **Is `air_below` worth it at level 0?** A brick that is generated and comes out air is its own proof, and the store drops it anyway. With the pre-cut figures: with the test, 71 + 0.87 × 61 = 124 µs a child; without, 61 µs [calc]. With the post-cut shares: 37% saved, minus up to 0.13 × 55% = 7% for the extra bricks built, is about 30% of job time [calc, rough]. Both assume a skipped brick would cost as much as an average one, which is not measured. `ChildAnswers::of` asks `air_below` again, so it would have to take the answer from the built brick, or the cost comes straight back.

Inside a brick, `evaluate_with` computes all 512 voxels with no smaller step [source]. Bounding 4³ octants and filling the uniform ones is the same method one level down. It helps mixed bricks most, which are 1.72 M of 11.85 M built, 15% [calc], so it ranks low.

### 2. Sharing work between neighbouring bricks and levels

- Columns cannot be shared between sibling bricks bit-identically: a brick's points are on radial columns, not on the job's axis-aligned box ([source] the audit).
- `Detail::bounds` is asked for a lattice box it was already asked for in 36% of calls, so a per-thread memo is bit-identical ([source] the audit). Its own share of time is not recorded, so the gain is unknown.
- Bounds, unlike voxels, can be passed from parent to children: a proof over the parent box holds for every child [inference]. This may change which bricks get skipped, not what any brick contains.
- A coarse brick cannot be computed from fine ones and stay identical: we generate coarse levels directly (ADR 0002) [source].
- The river `Near::build` is also listed by the audit as a remaining cost and is a candidate for reuse across siblings.

### 3. Vectorised noise and maths in Rust with identical results

- Element-wise SIMD is safe in Rust: each lane does the same correctly rounded operation and Rust does not reorder float sums or fuse `a*b + c` by itself. See [deterministic-generation.md](deterministic-generation.md) §1.1 and §1.4, which cites [RFC 3514](https://github.com/rust-lang/rfcs/blob/master/text/3514-float-semantics.md). `sqrt` is correctly rounded ([std docs](https://doc.rust-lang.org/std/primitive.f64.html)) [source]. So no `mul_add`, no fast-math, no reordered sums.
- [`pulp`](https://docs.rs/pulp/latest/pulp/) gives runtime CPU dispatch with `f64` types. [`wide`](https://docs.rs/wide/latest/wide/) has `f64x4`, but I saw no runtime dispatch in its docs, so it follows the build target [source and inference].
- Our build targets baseline x86-64 and `planet-gen` uses no explicit SIMD [source]. Baseline means two `f64` lanes; four need AVX2 chosen at run time [inference].
- The one published speed table I found: [FastNoise2](https://github.com/Auburn/FastNoise2) with AVX2 makes 261.10 M points/s of 3D Perlin against 47.93 for FastNoise Lite [source], a factor of 5.4 [calc]. **This is not our gain**: it is another library, single precision (`float*` output), on bulk uniform grids. It also [makes no cross-CPU identity claim](deterministic-generation.md), so using it as is would break ADR 0003.
- I found no measured SIMD-on against SIMD-off figure for `f64` gradient noise.
- The audit names a better first target than noise: the warped box (2 square roots and 6 divides a lattice point) as a structure-of-arrays loop [source]. Our per-voxel noise branches and caches the last cell's gradients, which makes four-wide noise harder than a bulk grid [inference].

### 4. Build flags

The workspace sets no `[profile.release]` [source], so release uses the [Cargo defaults](https://doc.rust-lang.org/cargo/reference/profiles.html#release): `lto = false` (which still does thin local LTO) and `codegen-units = 16`. The [Rust Performance Book](https://nnethercote.github.io/perf-book/build-configuration.html) says LTO can give 10 to 20% or more and PGO 10% or more, with no figure for `codegen-units = 1` [source]. These are general claims, not about us. Output should stay identical, and CI already compares determinism between debug and release builds [inference and source]. `target-cpu=native` would not be portable; the earlier research measured identical noise digests across targets.

### 5. Loading by view and visibility

Order only, so output is identical.

- **Distant Horizons** ([core source](https://gitlab.com/distant-horizons-team/distant-horizons-core), read at `0d2579a`): the generation queue picks by distance divided by detail level, commented "generate low detail LODs first" (`WorldGenerationQueue.java`). Its quad tree loads parents first and orders sections in the zoom cone, then by angle to the screen centre or crosshair (`LodQuadTree.java`) [source].
- **Voxy** ([source](https://github.com/MCRcortex/voxy), read at `1db539c`): a GPU traversal with frustum and depth-pyramid culling requests children only for visible nodes (`traversal_dev.comp`) [source]. It builds its levels from chunks the game already has, so it is a streaming lesson, not a generation one.
- **GigaVoxels** ([paper](https://maverick.inria.fr/Publications/2009/CNLE09/CNLE09.pdf)): rays ask for data, so only what the image needs is produced [source].
- **Aokana** ([paper](https://arxiv.org/abs/2505.02017)): the abstract's gains (up to 4.8 times faster rendering, up to 9 times less memory) are for rendering, not generation. Its load order, coarse levels first then nearest, is already in [residency-prefetch-eviction.md](residency-prefetch-eviction.md) [source].

For us: ADR 0004 keeps the whole circle of the shell resident and lets view direction order the work only [source]. Our loader key has no view direction [source]. With a 70° vertical field of view at 16:9, the horizontal field is 2 × atan(tan 35° × 16/9) = 102°, or 28% of the circle [calc]. Putting that sector first could make what is on screen sharp in roughly a third of the time, if work is spread evenly around the player [calc and inference]. Turning around would show coarser ground for longer. The near bubble should stay first whatever the direction.

Occlusion is already judged in [visibility-and-culling.md](visibility-and-culling.md) (about rendering): the horizon test is the one that pays. It could also put ground behind the horizon last [inference].

### 6. Coarse first, then refine

We have it: coarse-first while a place is more than two levels too coarse (#430, #548), and ground before Plants at levels 7 and 8 (#431) [source]. Distant Horizons does the same with its levels [source].

One step left: **ground first, trees second, near the player too.** Trees are 635 of 1,368 worker-seconds of brick making, 46% [calc]. Deferring them does not reduce total work, but the #551 first target is about ground, so it would be reached sooner. The price is trees appearing after the ground. That is a look choice for you.

### 7. Other engines

- [Octo](https://github.com/DouglasDwyer/octo-release): its README listed octree-accelerated Perlin terrain generation (noted as removed during a renderer rewrite) and a fix to nearby-chunk priority [source]. I found no numbers.
- **Teardown**: I found no first-party description of how levels load. Its [quicksave post](https://blog.voxagon.se/2020/11/18/teardown-quicksave.html) is about saving small hand-made levels made of many voxel volumes, not about generating a world.
- **John Lin**: I found nothing public on world generation or loading.
- Minecraft mods: [Noisium](https://github.com/Steveplays28/noisium) speeds up world generation with identical results, gaining "a few seconds to a few dozen seconds", mostly from cheaper block writes [source]. [C2ME](https://github.com/RelativityMC/C2ME-fabric) has native math, a compiler for the density functions and scheduling changes; I found no measured gains [source].

## Ranking

By likely gain for the total load, best first. "Identical" means every brick the store holds has the same content.

| # | Change | Likely gain for us | Output |
|---|---|---|---|
| 0 | Count why `air_below` refuses, and the time spent on air bricks | None itself; settles 1 and 2 | Identical |
| 1 | At level 0 (and any level where it loses), do not ask `air_below`; take "air" from the built brick | Up to about 30% of job time [calc, rough]; a day's work [inference] | Identical |
| 2 | Make air cheap: one ceiling per region from ground range and placed plants; skip tree and cover passes above it | Possibly the largest; upper bound set by the 87% air at level 0; unmeasured | Identical |
| 3 | Release flags: LTO, `codegen-units = 1`, then PGO | General claims of 10 to 20%; unmeasured for us; very cheap to try | Identical (check with the determinism hashes) |
| 4 | Memo `Detail::bounds`; reuse river `Near` and tree queries across a job's children | Moderate; 36% of bounds calls repeat | Identical |
| 5 | SIMD: the warped box first, then noise, with runtime AVX2 | Moderate; only the vectorised part speeds up; unmeasured | Identical if element-wise |
| 6 | 4³ octant bounds inside a brick | Small to moderate; mixed bricks are 15% of built | Identical |
| 7 | Order by view direction (and behind the horizon last) | No less work; screen sharp up to about 3 times sooner | Identical (order only) |
| 8 | Trees as a second pass near the player | No less work; ground sooner by up to the tree share | Identical at the end; visible pop-in |
| 9 | Sample terrain on a coarser grid and interpolate; fewer octaves or cheaper noise | Probably large [inference, no source checked] | **Changes the world** |

Items 1 to 6 overlap: once fewer air bricks are built or they are cheap, every later gain shrinks. So the percentages must not be added.

Suggested for before the showcase: 0, 1 and 3. They are small and keep the world as it is [inference].

## Not found

- Any description of how Teardown or John Lin's engine loads or generates a world.
- A measured SIMD-against-scalar gain for `f64` gradient noise.
- Usable numbers from the Lipschitz pruning and segment tracing papers.
- Our own split of brick-making time between air and other bricks, and which test refuses in `air_below`.
