# Vision review, 2026-12-15

> **Note, 2026-12-22:** the violet, hazy-orange look described here was replaced from 2026-12-21 by [`look.md`](look.md). This review stays as it was written.

How the project stands against the vision, and what we decided about it on the same day. **The vision:** PlanetSmith's scale and scope, with the look and feel of John Lin's voxel game, path traced and performant. John Lin's game is an inspiration for the feel, not a 1:1 copy. PlanetSmith's scope is the target, and the art and the implementation are our own (`docs/spec.md`, the experience target).

Three read-only research agents did the analysis (scope, look, perf), working from `main`, the issue tracker and the 4090's run records. The main perf numbers were checked against the run logs.

**In short:** the engine heads toward the vision on scale and on the one-Planet, orbit-to-ground experience. Up close, the look is on track. It did not head toward PlanetSmith's scope, and the perf trend is going the wrong way.

| Pillar | Verdict | What we decided (2026-12-15) |
| --- | --- | --- |
| PlanetSmith **scale** | ✅ Ahead | The home Planet shrinks to **100 km**, and every Planet draws **50–200 km** per save ([ADR 0015](adr/0015-100-km-planets-50-200-km-per-save.md), [#397](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/397), before the showcase). |
| PlanetSmith **scope** | ❌ Large gaps | Filled in by #396's spec changes (see [Scope](#2-scope-the-main-gap)), designed by the spike [#398](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/398) after the showcase. |
| John Lin-like **look** | 🟡 On track up close; gaps at distance, in foliage and at night | The look gate is widened ([#399](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/399), [#400](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/400), [#342](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/342)), and five look tickets are filed ([#402](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/402)–[#406](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/406)). |
| **Path traced** | 🟡 Yes, as a hybrid checked against a true path tracer | No change: the structure is right. |
| **Performant** | ❌ Going the wrong way | "Showcase first" stays; perf waits for the optimisation pass ([#230](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/230)). Perf tickets that do not touch planet-gen run in free slots now: [#380](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/380) and [#407](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/407). |

## 1. Scale: ahead of PlanetSmith

- **Size:** the Planet was 320 km in radius with 5 cm Voxels. PlanetSmith's press kit says "100 km²", about 2.8 km in radius. Ours was roughly 10,000 times the surface, with far finer Voxels.
- **Draw distance:** designed in and mostly built. There are 18 all-Voxel levels, the whole Planet always stays loaded at a coarse level, and the levels coarsen as you move faster. The scripted showcase flight (#364) goes from orbit to a valley floor; the zoom out to orbit (#58) is still open.
- **The cost of that scale:**
  - Going round the Planet took 11 hours at flight speed, with no vehicles and no fast travel; the spec ruled both out.
  - Filling 1.29 M km² with content is a much bigger job than PlanetSmith's small worlds.
  - A solar system of 320 km Planets would multiply every cost, so the size needed a conscious decision.

**What we decided:** the home Planet is 100 km in radius on the pinned seed, and every launch (later, every save) draws a seed and a radius between 50 and 200 km. The Voxel stays 5 cm. Big features scale gently with the radius, with clamps; small features stay metric. That is [ADR 0015](adr/0015-100-km-planets-50-200-km-per-save.md), and [#397](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/397) builds it before the showcase.

## 2. Scope: the main gap

| PlanetSmith pillar | Us, before | What we decided (2026-12-15) |
| --- | --- | --- |
| Walk and fly a sphere, orbit to ground | Built | — |
| Biomes from a climate model, day and night | Built | — |
| Building with Voxels, creative mode | Brushes built; placed objects ticketed (ADR 0011) | — |
| Crafting, inventory, health | Specced (M7: #275, #280, #282) | The modpack player features join M7: the Recipe book, Pins and the minimap, the Pack, Graves and Home, Exposure, and dense Ruins. |
| Sailing | Absent; vehicles out of scope | Boats, in M8. |
| **Creatures, dangerous nights, quests** | **Absent**; the spec ruled out creatures | Creatures, dangerous nights and an authored goal chain, in M7. |
| **Multiplayer at 100+** | Specced for **16** players; only a loopback exists | 100+ players designed, 16 shipped. |
| **Rocket and solar system** | **One line** (M8), "not designed" | The solar system in M8: boats, rockets, Waystones, Guilds and Claims. |

All of this is in `docs/spec.md` and `CONTEXT.md` through #396. **The design spike [#398](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/398)** designs it with ADRs and a roadmap right after the showcase, before saves (#62), the wire codec (#182) and M2 lock their formats.

**Architecture risks.** The scope gaps need redesign, not just new features, and they are what the spike answers:

- **One Planet:**
  - one brick store with `i32` coordinates centred on the Planet;
  - one bounding sphere, one always-loaded coarse layer, one atmosphere and one cloud shell;
  - no Planet id in the Edit messages.
  - A solar system needs a coordinate frame per Planet, stand-ins for distant Planets, and moving bodies.
- **No entity system:**
  - The spec says "plain structs, no ECS", and there is no AI.
  - Physics is just the player's collision capsule.
  - The renderer has no path for animated objects yet.
- **100 players don't fit the server design:**
  - Each player gets their own server-side copy of the ground, up to 308 MB each (about 30 GB for 100).
  - Each fast-moving player costs about 7 ms of server CPU per tick (#360).
  - Joining sends the whole world's Edit history.

## 3. Look and path tracing

- **What it is:**
  - The playable view is a real-time hybrid. It traces at half resolution, with two soft sun-shadow rays and one bounce ray per 2×2 pixels. Further bounces come from a world-space cache of stored light, then a denoiser and an upscaler.
  - It is checked against an unbiased full path tracer (the Reference view), and Primary's FLIP is 0.037–0.048.
  - The structure is right for "path traced and performant".
- **Present:** soft bounced light with its colour, soft sun shadows, atmosphere and distance haze in your pastel violet and hazy-orange look, and dense trees and ground cover.
- **Missing for a John Lin-like feel**, and the tickets for each (filed 2026-12-15):

| Gap | Found in the code | Ticket | When |
| --- | --- | --- | --- |
| Leaves are opaque: no backlit glow, no light through the crowns | Every view stops at the first leaf; a face the sun is behind gets nothing | [#402](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/402) Leaf translucency | In the showcase; starts now (renderer only) |
| Crowns read as smooth topiary blobs | A crown is a solid ellipsoid or cone with a 2–4 Voxel shell broken by per-Voxel speckle, only where Voxels are at most 2 wide | [#403](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/403) Gaps in crowns | In the showcase, after #394, #401 and #362, in the generator queue beside #397 |
| No specular | `roughness` and `metalness` are uploaded (`gpu_materials.rs`) and read by no shader | [#404](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/404) Specular | After the showcase |
| Night reads as a tinted day: exposure lifts it, one light from the sky (sun or moon), no torches | The moon's light is a twentieth of the sun's and auto-exposure lifts it up to 5 stops; emitters are sampled from the 8 nearest boxes per 3.2 m cell only | [#405](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/405) A proper night | After the showcase |
| Bounced light stops at 820 m, so far valleys light like open sky | `GI_REACH` = 16384 Voxels, a fixed reach along each bounce ray from the shaded surface (not from the camera) | [#406](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/406) Bounced light past 820 m | After the showcase |
| No fog, mist or light shafts | — | Clouds slice 6 (`docs/clouds.md`), #371 (mist at falls) | As planned |

- **The quality gate doesn't see this content.** The FLIP views are on the test Planet, with no trees, no far landscape and no night. Clouds aren't in the Reference view yet (#342). Nothing measures ghosting while moving.

**What we decided for the look gate:**

- [#399](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/399): forest-floor, far-landscape and night-with-emitters FLIP views and a ghosting measure. They are recorded now and gate from the optimisation pass.
- [#400](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/400): the 4090 with its clocks locked low, a 4 GB cap and the compute tracer, as a measured stand-in for the low end.
- [#342](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/342): the clouds in the Reference view, gated at the same time as #399's views.

## 4. Performance: the biggest risk

From the 4090's records, before trees (#367, 11 Dec) against ground cover (#391, 13 Dec):

| | Before | Now | Limit |
| --- | --- | --- | --- |
| Settle after a flight (default / low end) | 37 s / 57 s | **120 s (the cap)** both | 55 s |
| Cold fill (default) | 142 s | **736 s** | – |
| Bricks generated at cold start | 9.0 M | **24.0 M** | – |
| Edit latency (default) | 69 ms | **272 ms** | – |
| Scene memory | 503 MiB | **648 MiB** | 704 |
| Low-end process memory | 5.15 GiB | **5.71 GiB** | 5.0 |
| Frame-thread CPU p99 (default) | 8.6 ms | **9.2 ms** | 8.0 |
| Clouds, worst case | 2.1 ms | **3.75 ms** | 2.0 |

- **GPU tracing is fine.** About 4.1 ms per frame, flat.
- **The real problem is the brick count.** Every visual layer multiplies the bricks: trees 2.6×, ground cover 2× on the low end. Everything downstream scales with it: generation, memory, settle time, Edit latency, and the scene thread, which does most of its work on one core. On #391's default run that thread did 577 s of timed work on the cold start path (pack 220 s, publish 341 s) against 139 s before trees, and 1 827 s over the whole run (see [#407](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/407) for the table).
- **The low end has never run on a low-end GPU.** `--profile low-end` limits threads and memory but still runs on the 4090. An estimate from the perf audit's own scale factor puts a GTX 1650 at about 25–35 fps, and its memory is already over the 8 GB machine's budget.
- **One pass after the showcase may not be enough.** The settle cap hides further regressions, and the generation-cost measure counts the cost per brick, not how many bricks there are.

**What we decided:** you kept "showcase first". Perf waits for the post-showcase optimisation pass ([#230](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/230)), and the hard floors still gate every merge (`docs/agents/benchmarking.md`). Perf tickets that don't touch planet-gen run in free implementer slots now:

- [#380](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/380), the sparse brick index (an estimated 648 → ~490 MiB);
- [#407](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/407), spreading the scene thread's work across cores on a persistent pool ([#359](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/359)).

**New evidence, the same day:** on the 4090, #394 (the Formations) builds the look-dev places 5–8 times slower than earlier tours (134–581 s against 35–110 s). An A/B run is under way to find the cause.

## What was recommended, and what happened to it

| Recommendation | Outcome |
| --- | --- |
| Stop adding brick-heavy layers until the brick count is fixed; pull #395, #380 and a parallel scene thread forward before falls and mist (#370, #371) | Not taken as a stop: the showcase comes first. #380 and #407 run in free slots now; #395 stays open. |
| A design spike before saves (#62) and the wire codec (#182) lock things in; decide the Planet size | Taken: #398 after the showcase; the size decided in ADR 0015 and built by #397. |
| Fix the look gate: forest floor, far landscape, night with lights, ghosting; clouds in the Reference; a real low-end card | Taken: #399, #342, #400 (a throttled 4090 in place of a real card). |
| After the showcase, the look work with the most leverage: leaf translucency, gaps in crowns, fog and mist with light shafts, a proper night with many lights, bounced light past 820 m | Taken, and two pulled into the showcase: #402 and #403 in it; #404, #405 and #406 after it; fog and mist stay with the clouds' slices. |
