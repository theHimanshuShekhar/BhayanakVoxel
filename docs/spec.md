# Vertical-slice spec: BhayanakVoxel

This spec is where the [wayfinder map](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/1) ends. It lives in this file and changes only by PR; [#21](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/21) points here. It was reshaped by the plan review of 2026-11-10 (ADRs 0008–0010) and the game-direction review of 2026-11-11 (ADR 0011, M6–M8). Since then it has followed the owner's decisions on the tracking issue [#41](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/41) (the M1a-2 order, last brought up to date on 2026-11-28), on the terrain map [#238](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/238) (ADR 0012) and on survival (M7). The PlanetSmith scope session of 2026-12-15 (ADR 0015) set the Planets' size, the solar system and what follows the slice.

- **Vocabulary:** [`CONTEXT.md`](../CONTEXT.md)
- **Architecture decisions:** [`docs/adr/`](adr/)
- **Detail behind each decision:** the linked tickets.

Break this spec into build tickets with `/to-tickets`, one Milestone at a time.

## What we're building

BhayanakVoxel is a hobby / tech-demo voxel game. Its **Planets** are fully voxel, editable and spherical, made of **5 cm Voxels** (ADR 0007, was 10 cm). The home **Planet** is **100 km in radius** on the showcase's pinned seed (ADR 0015; it was 320 km, ADR 0008, and 16 km before that). Every Planet is generated procedurally and randomised per save, with a radius between 50 and 200 km, and a save ends up as a **Solar system** of them. Lighting is path-traced, inspired by John Lin's *Crystal Islands*. The **Zoom** runs continuously from first person out to the whole Planet as a small disc. The game targets native desktop (Windows and Linux, Vulkan). It ends up as dedicated-server multiplayer, designed for 100 or more players on one shared save and shipped for 16, with **Debris** and **Fluids**.

**What the game is** (decided 2026-11-11). The Vertical slice is a shared creative sandbox: shape the Planet with Brushes and build on it with **Pieces**, with friends, with free Materials and no rules. The headline is the Planet itself: its scale, its Zoom and its look. After the slice it grows, in this order, into moving Pieces, survival with Tools and creatures, and a solar system of 4 to 7 Planets reached by rocket (see *After the Vertical slice*).

**The experience target** (owner, 2026-12-11). PlanetSmith by Incandescent Games, ["Infinite Draw Distance on a Planet Made of Hexagons"](https://www.youtube.com/watch?v=nq_bgU5cJmM), is the reference for how the game feels to move through. The owner: "I love the look of this game and the seemless camera from space at planet scale down to ground level", and "Almost exactly (bar visual look) what I am envisioning for our project". The target is one whole Planet seen from space, a seamless camera down to ground level, and infinite draw distance, with distant forests still reading as trees (see *Dense vegetation* in M1b-1). It is not the art reference: our look is our own ([`look.md`](look.md)). Nothing of its art, hexagons or names is copied. Notes on the video are in [`INSPIRATION.md`](../INSPIRATION.md). **Its scope is the target too** (2026-12-15): Planets seen from orbit to the ground, Climate and Biomes, building and survival, multiplayer, and rockets to the other Planets of a solar system. The art and the implementation are our own. How the project stood against that vision on 2026-12-15, and what we decided about each gap, is in [`vision-review-2026-12-15.md`](vision-review-2026-12-15.md).

- **Who builds it:** AI agents write most of the code. The dev, a graphics beginner, steers, reviews, playtests and merges.
- **Reference hardware:** M0–M4 target an **RTX 4090** at 1440p60. M5 brings the game down to RTX 3060 / RX 6700-class cards.

## Architecture at a glance

| Area | Decision | Detail |
|---|---|---|
| Engine | Custom **Rust + wgpu** engine, wgpu version pinned, **Vulkan only**, WGSL shaders. A Cargo workspace with the crates `brick-store`, `machine`, `materials`, `planet-gen`, `prefetch-sim`, `sim`, `net` and `render`, plus `client` and `server` binaries (the server never links wgpu). Plain structs, no ECS. The game uses the whole machine, scaled both ways: budgets come from the machine with a floor and a ceiling, the low-end floor being 4 threads, 8 GB RAM, 4 GB VRAM and no ray queries (`--profile low-end`); see `AGENTS.md` and #264. | [ADR 0001](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/main/docs/adr/0001-custom-engine-rust-wgpu.md), [Choose engine foundation & language](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/7) |
| Planet | 5 cm Voxels (ADR 0007, #147; was 10 cm), a radius **between 50 and 200 km drawn per save**, the home Planet **100 km** on the pinned seed (ADR 0015; was 320 km, ADR 0008, and ~16 km before that), diggable to the core, fixed 9.8 m/s² gravity toward the centre. The Zoom reaches ~20 R. One Spawn, the best spot the seed offers, where every character starts. In the slice no travel aid beyond walking and flying; Waystones come after it, on the same Planet. Integer Voxel coordinates, f64 simulation positions, camera-relative f32 on the GPU. | [Choose Voxel size & Planet radius](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/8), [Research: spherical voxel Planets](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/4) |
| Storage and LOD | Sparse **8³ bricks**: an occupancy mask plus palette-compressed 16-bit Materials. Unedited bricks are a regenerable cache; edited bricks persist. **All-voxel LOD rings to orbit** using majority downsampling, with Edits propagated to every level. The LOD band distance shrinks with camera speed, so a fast camera draws coarser levels (ADR 0009). | [ADR 0002](adr/0002-brick-store-all-voxel-lod.md), [ADR 0009](adr/0009-speed-scaled-lod.md), [Choose voxel data structure & LOD scheme](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/9) |
| Rendering | One `trace()` function with two backends; every lighting pass is built on it. **Hardware RT** (wgpu ray queries over brick AABBs) is the default where the adapter has them, since 2026-11-27 (#50, #236; ADR 0001's amendments); the **compute DDA** is the player's setting and the fallback. 1-bounce GI plus a world-space radiance cache. Emissives, glossy reflections, glass, volumetrics, and a Hillaire atmosphere. Tracing at half resolution per axis, followed by our own WGSL denoiser (temporal accumulation, then A-SVGF, #55) and TAAU. A reference path-tracer mode. **≈ 8.6 ms of GPU work on the 4090.** | [Choose lighting & rendering pipeline](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/10), [Research: voxel path tracing](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/5) |
| Terrain | Earth-like with fantasy accents. ~50% ocean, peaks to 8 km and trenches to 4 km (a 12 km column, #287), 4 biomes, dense vegetation, rivers and lakes, caves to ~300 m, a molten core. A **precomputed per-seed cube-sphere world map** that is coarse (~77 m a texel at 100 km, following the radius: continents, climate, biomes, large drainage), with everything finer made by deterministic functions at generation, then per-brick generation at any LOD. Trees, caves, strata, river widths and Formations are in metres; continent size, peak height and the Climate's bands scale gently with the radius, clamped (ADR 0015). Deterministic on the CPU. This row is the generator as built; the terrain map [#238](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/238) is replacing it in place (a Relief plus Formations, ADR 0012), and [`docs/terrain.md`](terrain.md) is its spec, with the new numbers and the build tickets. | [Choose terrain generation for M1](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/14), [Research: bit-identical Planet generation](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/12) |
| Materials and Edits | A creative palette of 63 data-defined Materials (`crates/materials/materials.toml`; ~55 when #15 was decided) with PBR and physical properties. Sphere, cube and cylinder Brushes up to ~4 m, plus smooth/flatten. Local-tangent snapping. Hardness-timed digging. **Pieces**: 1 m ready-made Voxel models placed in one Edit, which become ordinary Voxels and line up with their neighbours (ADR 0011). | [ADR 0011](adr/0011-pieces-are-stamped-voxels.md), [Choose M1 Materials & Edit tools](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/15) |
| Player | Walk, run, crouch, jump, swim, stamina-limited climbing, and fly up to 50 m/s. The capsule sweeps against Voxels, with the same code on client and server. Over-shoulder third person. Zoom by scroll or a cinematic key. A voxel humanoid avatar. | [Choose character controller, camera & Zoom control](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/16) |
| Network | **Clients generate terrain; the server replicates only ~24 B Edit operations Planet-wide.** The server is authoritative at 60 Hz. The transport is **iroh if its prototype passes, otherwise renet** (decided 2026-11-11, ADR 0003 as amended); the `net` crate hides it behind the message protocol. Every message has one binary format, the **wire codec** (`net::codec`, which documents the layout; [#182](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/182)): little-endian, fixed-width, decoded without panics or allocation. It carries a **protocol version**, and any change to the bytes takes a new one: each end of a connection says its version first and refuses another, and each Journal entry is written with it. An Edit names its body (the home Planet, the one there is today). Join and brick-hash checks. Single-player runs the real server in-process over a loopback that carries the same bytes, and can delay, lose and reorder them from a seed for tests. | [ADR 0003](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/main/docs/adr/0003-client-generated-terrain-edit-ops.md), [Choose network architecture](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/11) |
| Persistence | One SQLite `world.db` per world. Every accepted Edit is appended to a journal as it is applied; a checkpoint of the diverged bricks every ~1 min lets the journal be truncated. Backups about an hour, a day and a week old. **Until 1.0 Saves are disposable:** an update that changes the land or the save schema moves them to "Deleted worlds" for 30 days. From 1.0 on they last: the generated land within about 16 m of every Edit is stored too (Kept ground), with migrations and a Backup before every generator change (ADR 0010, amended 2026-12-27 and 2026-12-30). A ~2 GB client cache. | [Choose save format & world persistence](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/17) |
| Debris | 5 cm Voxels. A connectivity search by whole bricks; a felled tree is found from the generator. rapier3d on the server with **simple collision shapes** (boxes for small pieces, a coarse shape for trees), not parry3d `Voxels`. Fracture by hardness, except felled trees. Debris merges back after ~3 s at rest. ≤ ~1,000 live pieces, each ≤ 500 m³ (4M Voxels); a felled tree ≤ about 30M Voxels (2027-01-02, #172). Each body keeps an object-local 8³ brick grid and is traced as one instanced BLAS (amended by #136). | [Choose Debris detection & physics](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/18) |
| Fluids | Simulated on the server, with 26-direction radial down. **Water in 10 cm cells, written back as 5 cm Voxels; sand in 5 cm Voxels** (2027-01-02, #172). The method for water is chosen by a trial with pressure or momentum. Rivers and the ocean simulate near players. 20 Hz, about 50,000 active water cells, ≤ 4 ms. Rivers have spring and sink cells, and placed water is finite (amended by #136). | [Choose Fluid simulation model](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/19) |
| Dev loop | A PR per ticket; the orchestrating agent merges on green CI and review (while CI is off: on our own test runs, [`agents/ci.md`](agents/ci.md)), and the dev playtests. The public repo runs fmt/clippy and the tests in cargo-nextest shards (#263), a Linux+Windows determinism hash matrix, lavapipe golden images, and a Windows `.exe` artifact. A `needs-benchmark` label triggers `client bench` on the 4090 (run by the agent over SSH), `needs-stream-bench` the full-size real-time streaming run. Until the home Planet is optimised, no PR waits for the 4090: it runs after the merge, once per group, and speed, memory and FLIP are recorded. Low-end runs are paused (2027-01-01; what blocks is in [`agents/benchmarking.md`](agents/benchmarking.md)). The real-time run is also made once per group of 3 to 4 merged tickets (owner, 2026-11-28; `docs/agents/benchmarking.md`). The streaming bench gates frame time, frame-thread CPU time, holes and soft misses on the full-size Planet (see M1a). | [Choose build, test & playtest loop](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/13) |

## Milestones

Every Milestone is **done** only when all of the following hold:

1. All automated gates are green: CI, the determinism matrix, lavapipe goldens, and a benchmark within budget. *CI is switched off for now, and a list of known failures stands in for it ([`agents/ci.md`](agents/ci.md), 2027-01-01). Until the home Planet's optimisation ends, "a benchmark within budget" is recorded, not gating, and so are M1a's acceptance budgets below (owner, 2026-12-11). From the end of that step ([#661](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/661)) on, a change that breaks a speed or memory limit on the 4090 does not merge, unless the dev allows an exception (2026-12-30). It is checked once per group of 3 to 4 merges on the 4090, and each land change also gets a quick check of its loading cost ([`agents/benchmarking.md`](agents/benchmarking.md)).*
2. The dev has run the Milestone's playtest checklist on the 4090 and ticked it off in that Milestone's tracking issue.

### Order of the work

**Decided on 2027-01-01. It replaces the order of 2026-12-30.** The home Planet's world and visuals come first, as fast as possible. Then the home Planet is optimised, then the Solar system gets its first places, then everything is optimised. Gameplay comes after that. The tracking issue [#41](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/41) follows this order.

1. **World and visuals of the home Planet.** Work runs side by side wherever it does not touch the same code. The order below says what gets the machines and the dev's reviews first, not what may start.
   1. **Far view** (map [#785](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/785)).
   2. **Zoom** out to orbit ([#58](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/58)). The avatar ([#59](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/59)) stays with gameplay, so third person has no finished character yet.
   3. **Light redesign** (map [#812](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/812)). The missing sunlight at a low sun ([#806](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/806)) is fixed first, on its own.
   4. **Clouds and Weather** ([#341](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/341) to [#347](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/347), [`clouds.md`](clouds.md)).
   5. **Land,** once the loading design is chosen ([#563](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/563), which waits for the far view):
      - fixes to today's land: [#655](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/655), [#627](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/627), [#649](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/649), [#571](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/571), [#333](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/333), [#334](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/334), [#419](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/419), and the leftover trees and ground cover ([#436](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/436), [#437](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/437), [#595](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/595), [#629](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/629));
      - then the underground with ores: [#298](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/298), [#300](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/300), [#285](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/285);
      - then new places: [#299](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/299), [#301](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/301), [#303](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/303), [#207](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/207), [#304](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/304).
   6. **Physics and flowing water.** They count as part of the world (2027-01-01).
      - The throwaway prototype ([#172](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/172)) is done, and its results changed M3 and M4 (2027-01-02). Two short trials follow, on the CPU only. Cutting loose a giant tree, before Debris, is done and it worked ([report](research/debris-trees-trial-695.md)). Water with pressure, before flowing water, is still running.
      - Then **Debris** (M3, [#695](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/695)): what is cut loose falls and breaks, and a felled tree comes down.
      - Then **flowing water,** with lava and sand (M4, [#696](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/696)).

      Both are built for one player, on the server that already runs inside the game. Sending them to other players, and the checks with a second player, come with multiplayer. Doors and hatches stay with gameplay, because they need Pieces.
   7. **Polish,** after the light redesign because both change the same code: glass, reflections and sway ([#677](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/677) to [#681](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/681)) with the leftovers [#594](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/594), [#641](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/641), [#650](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/650) and [#589](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/589). The light redesign already took over #680 and parts of #641.

   Two other lanes run beside it:
   - **Loading, only what the world needs:** the new loading order near the player, ground made on the GPU ([#562](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/562)), and the loading design ([#563](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/563)) with only the trials it cannot be decided without.
   - **Saves and the menu:** [#766](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/766), then [#184](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/184) and [#63](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/63). The first menu ([`menus.md`](menus.md)) is [#830](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/830) and [#831](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/831), then [#832](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/832), [#833](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/833), [#834](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/834), [#835](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/835) and [#836](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/836). [#63](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/63) builds the full Worlds screen after [#184](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/184) and [#832](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/832).
2. **Optimise the home Planet** ([#661](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/661)). It ends when every speed, memory, loading and FLIP limit is met on the 4090 at normal settings, with no freezes. It takes in the rest of the loading map ([#551](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/551): [#482](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/482), [#573](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/573), [#672](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/672), [#561](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/561), [#658](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/658), [#576](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/576)), the search for what made bounce light slower on the 4090, the slow server tick of the kilometre walk ([#671](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/671)), the traversal-cost heatmap ([#149](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/149)), and the versioned bench path with the soak ([#64](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/64)). The full list is on the ticket.
3. **The Solar system, places first** ([#694](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/694), [`solar.md`](solar.md)): its sky and orbits, the Moon, and two or three other Planets with their land and skies. The player reaches them with a simple travel command. Only the trials these places need run now. The design spike ([#398](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/398)) runs beside this step, on paper.
4. **Optimise everything** ([#230](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/230)): the home Planet and the other places, on strong, mid-range (M5) and low-end machines. The low-end faults [#667](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/667), [#668](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/668), [#395](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/395) and the slowed-down 4090 ([#400](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/400)) belong here.
5. **Gameplay,** in this order:
   1. **A small trial with two computers:** they connect to one Save, walk and dig. It looks for design faults before Pieces and undo are built.
   2. **Creative building:** avatar [#59](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/59), Edit HUD [#151](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/151), the prototype that reads a Piece back from its Voxels ([#183](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/183)) and Pieces ([#171](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/171)), then digging feel ([#662](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/662)), placing feel ([#663](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/663)), undo ([#664](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/664)), area tools ([#665](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/665)), copy, Paste and Blueprints ([#666](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/666)), and the Piece catalogue ([#682](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/682)). **Sound** runs beside it (M1b-3: [#674](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/674), [#675](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/675), [#676](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/676), then rain and thunder [#348](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/348)).
   3. **Multiplayer** (M2, [#693](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/693)). It starts with one decision: how flight speed follows the server's machine ([#360](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/360)). It also sends Debris and flowing water to every player.
   4. **The rest of the Solar system's first version** (M8, [#694](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/694)): Rockets, crews, the other kinds of Planet and the trials not yet run.
   5. **Moving Pieces** (M6, [#697](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/697)): doors and hatches.
   6. **Survival** (M7, [#698](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/698)): Tools, crafting, creatures and animals, and building, fuelling and damaging Rockets.

- **The list in step 1 is closed.** A new idea for the world becomes a ticket for later, and joins step 1 only if the dev says so.
- **What is ready merges as soon as it is done.** The visual showcase was dropped as a target on 2027-01-01, and a ticket that is ready does not wait for an earlier one.
- **Until step 2 ends, the gates are loose.** Speed, memory and FLIP are recorded and do not block a merge, and no PR waits for a run on the 4090. What blocks is in [`agents/benchmarking.md`](agents/benchmarking.md). Each recorded cost goes on the list for step 2. From the end of step 2 on, a change that breaks a limit on the 4090 does not merge, unless the dev allows an exception.
- **A playtest build every Sunday,** with a short list of what changed and 3 to 5 things for the dev to check. Work does not wait for the answers.
- **The Solar system, multiplayer and everything after it are outlines.** Each ticket is split into build tickets when its turn comes.

### M0: Skeleton

**Scope**
- The Cargo workspace with all crates and both binaries.
- All CI gates wired up: fmt, clippy, test, the determinism matrix, lavapipe goldens, and the Windows artifact.
- A winit window with a wgpu Vulkan device.
- The in-process server with the message loopback and a fixed 60 Hz tick.
- The brick store and an `apply(EditOp)` stub.
- A `planet-gen` stub: a sphere with noise, `GENERATOR_VERSION`, and golden hashes.
- The compute DDA `trace()` and the **reference progressive path tracer** on a test scene.
- Per-pass GPU timers and the debug overlay (egui).
- The `client bench` harness.

**Acceptance**
- A test sphere Planet is rendered by the reference path tracer and converges while the camera is still.
- The brick-hash test matches across Linux and Windows × debug and release.
- A lavapipe golden image of the test scene passes.
- `client bench` emits JSON with per-pass timings.
- A Windows artifact launches on the dev's PC.

**Playtest checklist:** launch the artifact, fly a free camera around the test sphere, toggle the reference mode, and read the timers.

### M1a: Walk the Planet

**Scope**
- **Terrain**
  - The world-map pass: elevation, erosion, biomes and sea level.
  - Core terrain: 4 biomes, caves and overhangs, strata and the core, oceans as static water.
  - **Coarse LOD generation to orbit.**
  - The Planet at its size: coarse world map, detail at generation (ADR 0008), and since ADR 0015 a 100 km home Planet on the pinned seed, a seed and a radius of 50 to 200 km drawn on each launch (a player can set 25 km and up, #543), and radius-aware continents, peaks and Climate bands. The shrink (#397) is merged (2026-12-20).
- **Rendering**
  - The brick LOD rings, the 360° shell and the Guard (ADR 0004), and speed-scaled LOD (ADR 0009).
  - The hardware RT `trace()` (#50): the default where the adapter has ray queries, with the compute `trace()` as the player's setting and the fallback.
  - Primary visibility, sun shadows, radiance-cache GI, and emissive Voxels.
  - Denoise (temporal → A-SVGF), TAAU, and the Hillaire atmosphere.
- **Player**
  - The character controller: walk, run, crouch, jump, swim, climb with stamina, fly.
  - The camera modes and the full **Zoom** to ~20 R (scroll plus the cinematic key, with an orbit look-around).
  - The voxel avatar.
- **Editing:** the Material set loaded from a data file, the palette and hotbar UI, Brushes (dig, place, smooth/flatten), hardness-timed digging, and local-tangent snapping. **Editing is switched on and off** by a key (`B` by default) and is off each time the game opens: off, there is no hotbar and no Ghost, a click changes nothing and the tool keys do nothing (decided 2026-12-29).
- **Saves:** SQLite, the Edit journal, checkpoints, backups, named worlds, the start menu, and the generator-version guard (until 1.0 it retires old Saves, ADR 0010).
  - **The start menu** (2026-12-30) calls a Save a "World". It can create, open, rename, duplicate and delete one (30 days to undo), go back to a Backup as a new World beside the current one, and export and import a World as one file, which holds the seed and the changes and not the land.
  - **Opening a World** shows the real place, live, sharpening from where the player stands. The player can move once the 25 m around them are solid and sharp, and nothing harms them before that. Every long jump (waking at a Home, a Waystone) works the same after a short fade; the Home is kept ready, and a Waystone's place starts loading when it is picked in the list.
  - **Esc pauses everything** for a player alone in their Save, and makes a checkpoint; ground goes on loading. With other players in it the Save runs on.
  - **How the menus look and move,** and the saved pictures behind them: [`menus.md`](menus.md) (2027-01-01).

**Acceptance**
- **60 fps at 1440p output on the 4090**, with core stages within their budgets:

| Stage | Budget |
|---|---|
| Primary visibility | 1.0 ms |
| Sun shadows | 0.4 ms |
| GI | 1.5 ms |
| Denoise | 1.0 ms |
| Atmosphere | 0.3 ms |
| Upscale | 0.5 ms |
| Edit and BVH updates | 1.0 ms |

- Generation and streaming (restated 2026-11-10, measured by the streaming bench on the full-size Planet on the 4090):
  - The player has control in ≤ ~5 s, on a 20 m full-detail ring, with the ring done in ≤ 4.5 s and control in ≤ 15 s on the low-end profile (relaxed from ~2 s by the owner on 2026-11-28, #247; the gates move with #287); loading continues nearest first behind it.
  - **No holes, ever**, and **zero soft misses at the speed-scaled level** on the 50 m/s flight paths, the vertical take-off and the 180° turn.
  - Full detail returns within a settle time after the camera slows or stops. The time is reported first and becomes a gate once measured.
  - The Guard (the whole Planet, coarse) is ready ≤ ~10 s after start, behind control (relaxed from ~5 s by the owner on 2026-11-28; the 4090 measured 8.4 s after #264), and the world map takes ≤ ~2 min (relaxed from ~1 min by the owner on 2026-11-26, #246).
  - Frame time p99 ≤ 16.7 ms and frame-thread CPU p99 ≤ 8 ms; memory within budget.
- Edits are visible from orbit (majority propagation).
- Edits persist across a restart.
- Determinism and golden gates stay green.

**M1a-2 order (reset 2026-11-14 by the owner; before that 2026-11-11; brought up to date with the tracking issue on 2026-11-28).** The tracking issue is [#41](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/41), and it is the source of truth for what is done. **What is still open in items 5 to 9 now follows *Order of the work* (2027-01-01), above;** the items stay here for their detail. Measured numbers are in [`docs/measurements.md`](measurements.md).

The visuals, lighting and world come before saves and networking, so that generator changes need no migrations. #146 comes before #167, because the 320 km scene does not fit 512 MiB without the horizon cap.
1. Done: #177 CI (the client tests that run real threads move to a job that does not gate; Rust and the runner images pinned; the GPU-free crates tested on Windows), #180 a stepped mode for the client's tests, #181 the streaming bench in CI, #162 the full-size real-time run on the 4090 with its four gates, #145 uploads (per-buffer growth and a per-frame budget), #166 the 320 km generator (radius and seed are a value passed to the generator, the world map is 2048² a face, the ground has its detail added at generation, caves are made on demand per cube, the Spawn is seeded; measured in `measurements.md`), #148 the look-dev flythrough (the owner's picks are on #148), the 320 km chain (#146 the horizon cap, #167 the renderer's levels, Guard and sizes, #168 speed-scaled LOD and the 20 m spawn, #220 the Guard built in the background so control comes within 2 s, and #213 the horizon cap's sea-level flip re-checking every node in one update), the Reference view (#187, #188 and #189), #202 the art direction in the renderer, #217 scene patches while the view is Still restart the Reference view, #52 sun shadows, #53 the atmosphere, #226 a camera held under the sea keeping the cap-off scene within 512 MiB, #54 radiance-cache GI and emissive Voxels, #55 the denoiser, #50 hardware RT (the spike in #233; adopted as the default, with a player setting for compute, in #254, after #236 kept its acceleration structures in step with streaming off the frame thread and #251 made main's streaming bench pass reliably), #203 the day/night cycle, #204 placement rules and crystal clusters, #263 CI on nextest shards, #264 use the whole machine, #260 the compute device without the experimental features, and #242 the generation-cost bench hooks.
2. **The 320 km chain** (done): #146 the horizon cap, #167 the renderer's levels, Guard and sizes, then #168 speed-scaled LOD and the 20 m spawn, with #220 (the Guard built in the background) and #213 (the cap's sea-level flip) found in the reviews of #168 and #146. #167 and #168 measured the sizing constants again.
3. **A playtest on the 4090**: walk, fly, orbit and edit on the full-size Planet (100 km since ADR 0015). What it finds becomes tickets. It has been ready since 2026-11-21 (main at e5af211).
4. **Lighting.** The Reference view first (ADR 0005, done): #187 the bench's convergence phase, #188 the reference estimator, #189 the still-frame policy. Then #202 the art direction in the renderer (M1b-1's first ticket, so that shadows and GI are judged through it), #217 scene patches while the view is Still restart the Reference view, #52 sun shadows, #53 atmosphere, #54 GI, #55 the denoiser and #50 hardware RT. All done.
5. **Parallel start and the terrain build** (the owner, 2026-11-27 and 2026-11-28: terrain and vegetation soon, to show the project to friends; a showable world is targeted for about 2026-12-08). #269 parallel start (the scene thread's arrive work and the spawn ring off one core), then the #267 prototype of per-brick ridge and gully detail, then the terrain build of the terrain map [#238](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/238), specified in [`docs/terrain.md`](terrain.md). Its build tickets (#287 to #304, #285) land in place on main one at a time, each with a `GENERATOR_VERSION` bump and new goldens, as a **show-friends cut**: wave-1 terrain first (ranges, valleys, plains, coasts, rivers and lakes, wave-1 Biomes, ridge detail and the Spawn); then trees and fallen logs (#205); then the rest of the terrain (caves, volcanoes, landmarks, wave-2 Biomes and ocean-floor detail); then ground cover (#273) and the Plants of [`docs/plants.md`](plants.md) (#522 to #534). Nothing is dropped.
   Then #271 (a hardware tracer that fails at start falls back to compute), then **the cloud and Weather build** (the map #316, specified in [`docs/clouds.md`](clouds.md): the Primary cloud pass, the clock's date and the Seasons sun, the Weather fields, the Reference's clouds, the orbit stand-in, Weather on the ground; owner, 2026-12-04, #331), then the rest of the **M1b-1 world block** (#201): #207 sky-island waterfalls and glowing Plants. #203 and #204 are done, and #206's rivers and lakes are part of the terrain build.
6. **Gameplay and UI:** #57 swim, climb and fly, #58 camera and Zoom, #59 avatar, #150 bindings, #151 Edit HUD, #171 Pieces (the system and about 12 Pieces, ADR 0011), #149 heatmap.
7. **Saves and networking:** #182 the wire codec (every message encoded, with a protocol version, the Planet's id in an Edit, golden bytes, and seeded delay, loss and reordering on the loopback), #62 the core Save (the schema, the Edit Journal in the codec's bytes, checkpoints, loading and crash tests), #144 Edit epochs, #163 uploads, #184 backups, the version guard and disk trouble (any time before #63), #183 a throwaway prototype that recovers a Piece's frame from its stamped Voxels (its result decides whether a stamped Piece also keeps a record; before Pieces, and no longer before saves), and #169 the server bot soak.
8. #63 start menu (it no longer waits for Pieces, #171), then #195 counting holes exactly at every publish in the real-time streaming bench and #196 a named failure when the brick store goes over its limit (both triaged 2026-11-21 by the owner), then #64 final budgets and soak.
9. **Last:** #230 the final performance pass (a first one, #661, is for the home Planet alone), which optimises and scales dynamically from low-end to high-end hardware (the owner, 2026-11-20). It comes after #64 and the Solar system's first places, and before gameplay (2027-01-01, *Order of the work*), and its scope is set with the owner when it starts. On the 4090 the game uses at most 30–35% of the GPU and CPU today (vsync at 60 Hz plus the headroom held for the work still to come), and the pass spends the spare on quality and smoothness.

The Reference view's contract (#100–#103) was decided on 2026-11-12 and is [ADR 0005](adr/0005-reference-view-contract.md). It adds scope to #53 (a sun-free sky table, sky sampling in the Reference, the haze bound), #54 (direct sampling of emissive Voxels in the Reference) and #55 (its gate was first derived from the Reference's curve; on 2026-11-21 the owner set it to Primary's FLIP ≤ 0.05, settled, in every bench view on the 4090, and the ADR is amended).

**Playtest checklist**
1. Create a world and spawn.
2. Walk, climb and swim.
3. Dig a tunnel, and build a wall of Pieces that stands upright on the curve.
4. Fly at 50 m/s with no holes in the terrain.
5. Zoom from first person to the Planet disc (~20 R) and back without hitches.
6. See the crater from orbit.
7. Watch a sunset from the ground and from orbit.
8. Quit and reload the world.

### M1b: Make it gorgeous

M1b is built in three ordered parts (2026-11-10; this replaces the single M1b of #138). Each has its own tracking issue, acceptance and playtest. The decisions behind the items are in [#135](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/135)–[#138](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/138), [#152](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/152) and [#153](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/153); [#139](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/139) records their detail here.

**M1b-1: Look**
Its world block runs inside M1a's order, after the lighting and before gameplay and saves (the terrain build and the vegetation come first, see the M1a-2 order). The tracking issue is [#201](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/201). Undo (#664) and the Piece catalogue stay in M1b-1 and come after saves (#62) and Pieces (#171), as part of Creative building (*Order of the work*). M1b-2 is the polish at the end of the home Planet's world and visuals, and M1b-3 (sound) runs beside Creative building, before M2.
- **The art direction** is [`docs/look.md`](look.md): crisp and clear days, warm golden hours, hazy mornings and violet nights, from real light and a Grade ([ADR 0017](adr/0017-real-light-and-a-grade-for-the-mood.md)). It was decided on the look map ([#462](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/462)) on 2026-12-21 and 2026-12-22, and is built before the visual showcase. It replaces the first direction (#135, #148, built in #202): hazy, soft and pastel, with hero light B, the AgX-like curve, picture-metered auto-exposure and a 0.12 rad sun, which `main` draws until [the new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486) lands. Smooth computed normals stay. Look-dev and golden images pin golden hour to a date as well as a time of day, late spring at the Spawn's latitude, because the sun's path is tilted by the date and the latitude of the point under the camera, at every height (#329, #326).
- **Dense vegetation**: tree species, undergrowth, vines and logs, with placement rules (#136; #204 done, then #205 trees and fallen logs, #273 ground cover and undergrowth, then the 21 realistic tree kinds, vines and sea Plants of [`docs/plants.md`](plants.md), #522 to #534, which replace #274). The placement rules are per-brick tests that give the same answer at any LOD: "sunlit" from slope, aspect and sky openness on the world map, "cave wall" from the 3D density gradient, and "open area" from local density.
  - **Far trees stay visible** (owner, 2026-12-11, [#205](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/205)). Forests read as trees on distant hills, not as a flat tint, and a single tree does not vanish at the boundary to the coarse levels. The Plants' shapes are made up to level 8 (`MAX_LEVEL`, 12.8 m Voxels), the last level where a tree is about a Voxel across; past it the canopy is a tint. Level 9 was measured and left out: it costs 6 times as much a brick, and catching up takes 85% longer ([`perf/resource-audit.md`](perf/resource-audit.md), "The Plants (#205)").
- **Fantasy accents**: glowing crystal caves, floating islands with static waterfalls (their look, a curtain with streaks and mist, is `docs/water.md`'s), giant arches and spires, bioluminescent flora (#204 done; #207 keeps the sky-island waterfalls and the glowing Plants, and the terrain build makes the islands, arches and spires, #238). The crystal-cluster generator makes radiating hexagonal prisms with pointed tips, aligned to the surface normal, as a deterministic stamp at every LOD; its smallest size is set by readability (a 0.3 m prism is 6 Voxels at 5 cm).
- **Rivers and lakes** as static water (the #206 prototype is done; they are built in the terrain build, #238). With the coarse world map (ADR 0008) rivers need a new design: the map gives large drainage only.
- **The look of moving water** ([#363](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/363), owner, 2026-12-10; [`docs/water.md`](water.md), ADR 0014). The water stays static Voxels and only its look moves: rivers flow by a per-brick side table, the sea and lakes have waves and shore foam, falls are a curtain of water Voxels with streaks and mist, the bed shows through shallow water and is drawn to the same depth (2 m on the low-end floor to 8 m on the 4090), and water reflects (a traced ray where the machine has ray queries, the sky on the floor; clouds in reflections are [#677](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/677)). Six build tickets (the five approved, with the third split in two). Fluids stay M4.
- The **day/night cycle**: a world clock that can be paused and set, moon light and a starfield (#138; #203, done).
- Each Material also gets, as data, a **sway stiffness** for the wind (#152), and the `acoustic` and `sound` fields for audio (#153).
- **Undo** of a player's own last ~32 Edits (#138, ADR 0010). It needs the server's brick snapshots, so it comes after saves.
- The **Piece catalogue** grows to 50 or more as data: walls, slabs, stairs, posts, fences, roofs, window and door frames, lamps (ADR 0011). It comes after #171 and is #682.

A throwaway **Debris and Fluids prototype** at 5 cm ([#172](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/172); CPU only, on the real brick store) measured whether M3 and M4 are feasible. They were not as specified, so both are re-specified below (2027-01-02). Reports: [`debris-trial-172.md`](research/debris-trial-172.md) and [`fluids-trial-172.md`](research/fluids-trial-172.md).

**M1b-2: Light transport**
- Glossy reflections, glass (one layer, #136) and transparency, transparent water, and volumetric fog with god rays. *Water's showcase look comes first, in M1b-1 ([`docs/water.md`](water.md), ADR 0014, 2026-12-10): a mirror reflection and a shallow see-through without refraction. What stays here for water is refraction, transparent shadows, the view from under the water, and the sea opened to the depth light reaches.* *The Weather's ground fog and mist are built in the cloud pass, not here ([`docs/clouds.md`](clouds.md), #325); whether any other volumetric fog or god rays stay in M1b-2 is not decided.*
- Deep water stops being proven solid for the renderer when water becomes transparent (ADR 0007). *Amended 2026-12-10 (ADR 0014): from ticket 3a of `docs/water.md`, water within the tier's see-through depth (2 to 8 m) of its surface stops burying the bed beside it, for M1b-1's shallow see-through; the deep sea stays sealed until this item.*
- A measured **spike for coarser-LOD secondary rays** (reflection, GI and AO rays; #136), against the 0.7 ms reflection and 1.5 ms GI lines. It is adopted only if the image-difference metric against the Reference holds. Primary and shadow rays stay full resolution, and the Reference always traces full resolution.
- Vegetation **wind sway**, in the tracer only, never in the brick store (#152). Budget **≤ 0.3 ms** of GPU time. One closed-form wind field drives two tiers:
  - Tier A wobbles the foliage's shading on both backends, for under 0.05 ms.
  - Tier B is a hardware-RT-only spike that shifts each nearest-LOD foliage brick's leaves by up to one Voxel inside the ray–brick test, with no per-frame BVH work. Foliage bricks pad their AABB by one Voxel, once. Tier B is estimated at about 0.45 ms, so expect its fallbacks: a 51 m radius, fewer swaying Materials, or Tier A only. Tier B is adopted only if it holds the line, keeps Primary's FLIP against the Reference at a frozen wind time no worse than wind-off, and reads as sway in #148. The owner adopted hardware RT on 2026-11-21 (the default since 2026-11-27), so Tier B stays open; on the compute setting M1b ships Tier A alone.
  - Hardware RT `trace()`'s goldens run with Tier B off.
  - The wind clock is client-only and freezes while the Reference accumulates. The freeze covers **sway only**; wind audio keeps playing. *Amended by the clouds and Weather map (#325, [`docs/clouds.md`](clouds.md)): the wind is the Weather's one wind field, and the wind clock is the shown World clock time, so it freezes with the Reference and steps fixed in the bench and goldens. Wind audio reads the running Weather (#330).*
  - The TAAU and the denoiser take per-pixel object motion, so swaying leaves do not smear.

**M1b-3: Audio**
- Positional audio: footsteps by Material, dig and place, biome ambience, water and wind. This is the floor, built first, on kira in a new client-only audio crate with no middleware (#153).
- Ray-traced occlusion and reverb behind a toggle, after the floor and only if it fits its CPU budget (#153): per-emitter occlusion (9 rays at 5 Hz, up to 32 emitters) and listener reverb (32 rays of 4 bounces at 10 Hz), through the existing CPU `trace()`. The look-dev listening pass gates it. Steam Audio is deferred to a spike after M1b.
- Audio's budget is **≤ 0.5 ms of frame-thread CPU per frame, ≤ 1.0 ms at p99**, and no GPU. It is the first per-system CPU line. The ray-traced layer is estimated at 0.14–0.47 ms at 5 cm.
- Every sound asset needs a recorded licence.

**Acceptance**
- 60 fps at 1440p on the 4090 within the **full ≈ 8.6 ms GPU budget**. The added stages are reflections 0.7 ms, glass 0.7 ms and volumetrics 1.0 ms.
- Generation and streaming targets still hold with dense vegetation.
- Wind sway stays within 0.3 ms and audio within its CPU line.
- The image-difference metric against the reference path tracer stays under its threshold on fixed camera paths. The metric and threshold are [ADR 0005](adr/0005-reference-view-contract.md)'s.

**Playtest checklist:** visit each biome and each fantasy feature, see a crystal cave lit by emissive GI, look through glass and water, see god rays in a forest, follow a river to the sea, watch a day pass into night, undo a dig, and repeat the full M1a checklist.

### M2: Multiplayer

**Scope**
- **Designed for 100 or more players on one shared save; shipped and gated at 16** (2026-12-15). Nothing in the server's design may block 100 or more. Interest management, shared region ground in place of each player's own Ground, and the snapshot size are set by the design spike (#398) before this Milestone is broken into tickets.
- **Two ways to host**, on the same server code: a player opens their world to friends from the client (the in-process server, which single-player already runs with that player as its Host, starts listening, and the world stops when the host quits), or a dedicated headless server keeps a world always on.
- **The transport replaces the loopback.** Iroh, if its prototype passes: Edit operations on a reliable stream, state snapshots as datagrams, connections that pass home routers, joined by an id or ticket. Otherwise renet, joined by address and port. The prototype runs during M1b, before this Milestone is broken into tickets. It must deliver the codec's bytes once and in order: the protocol resends nothing and takes order for granted (`crates/sim/tests/faults.rs` shows what fails without it).
- **Relays:** when two networks cannot connect directly, iroh's public relays carry the traffic by default. A server can name its own relay or turn relays off.
- The join flow: version and probe hashes, then edited-brick snapshots.
- **Shared ground** (2026-12-31): the server and the clients send each other generated ground that is ready, and each client uses whichever is faster, that or making its own. Rules in ADR 0003, amended 2026-12-31.
- Prediction and reconciliation, and interpolation of other players.
- Prioritised snapshots, Edit-op broadcast, and brick-hash checks near Edits.
- Server config (one save per process: one Solar system, its seed and every Planet's Edits, shared by every player on it) and the ~2 GB client cache.
- **Player identity is a keypair** the client makes on first run. The public key names the player's record in the save, and nobody can join as another player.
- **Friends-only servers**: a server has a password, and optionally an allow-list of keys that an admin fills by approving join requests. Everyone on a server is trusted; there are no roles. Guilds and Claims come after the slice.
- **Admins** are keys named in the server config; the host is one. They can kick, ban a key, approve a join, set or pause the world clock, save now and list backups, from an in-game prompt or the dedicated server's console. Restoring a backup is done with the server stopped.
- **Playing together:** a player rejoins where they left, and a new player starts at the Spawn (ADR 0008). Other players have name tags nearby, a direction-and-distance marker beyond that, and a marker in the Zoom. Text chat; no voice.
- The server owns the world clock (#138), which stops while nobody is playing in the save (ADR 0010, amended 2026-12-27), and undo is tested with two players.

**Acceptance**
- The server holds **60 Hz with 16 players**: 14 scripted bot clients (walking, flying and digging at the rate limits, spread over the Planet) plus 2 humans. A run with 32 bots is reported and does not gate. The protocol and the server's design allow 100 or more.
- The same holds when a player hosts from the client, with the frame-time gates of M1a still met on the host.
- ≤ ~1 Mbit/s per client, Shared ground not counted.
- **Zero brick-hash mismatches over a 1-hour soak.**
- Server memory per player stays within a budget set from the bot soak (#169). The earlier figure, ~0.25 GB for 30 players, was worked out at 10 cm.

A headless bot soak against the in-process server runs from M1a on (tick time and memory per player), so the server's per-tick Edit budget and the memory target are measured before this Milestone.

**Playtest checklist:** two humans on separate PCs see each other move smoothly, dig and build together, see each other's Edits from orbit, find each other by their markers, chat, and rejoin where they left to a cached world. One of them hosts from the client; then both join a dedicated server.

### M3: Debris

**When** (2027-01-01): with the home Planet's world and visuals, before M2. Snapshot replication, "consistent across clients" and the second player in the playtest wait for M2. The time limits are recorded and are met in step 2 of *Order of the work*.

**Scope**
- **Voxels stay 5 cm** (2027-01-02, #172). A coarser grid closes thin cuts and removes leaves.
- **Finding what is loose:** a connectivity search by whole bricks. It goes down first and stops at the ground, so a thing that still holds is usually proved held in under 3 ms. Its budget is the same number as the largest body, 500 m³ or 4M Voxels. The old 1M budget could never find a body between the two.
- **Felled trees** have their own way to be found and their own limit, about 30M Voxels, so that every tree falls as one piece, the giant redwood (25M) too. See *Felling a tree* in M7.
- **Collision shapes:** rapier3d with one box or a few for a small piece, and a coarse shape for a tree: a capsule (a rod with round ends) for every limb, the thin ones too, plus 2 to 4 convex pieces round the foot of the trunk. 5 cm `Voxels` colliders are too slow: one oak took 47 ms a step. Mass comes from the 5 cm Voxels, not from the shape. A tree may sink slightly into the ground or float a little above it. The terrain's own collider is open too.
- **Cutting a tree loose** is a job spread over ticks (trial of 2027-01-02, CPU only: [`debris-trees-trial-695.md`](research/debris-trees-trial-695.md)). A redwood of 25M Voxels started to fall 1.8 s after the cut with 7 workers and 7.6 s with one. The slowest tick on the main thread was 4.4 ms, and the slowest physics step 2.9 ms.
  - The tree stands until the job ends. One tick then takes it out of the ground and adds the falling body.
  - The tree is found from the seed. The search may pass through places above the cut that a neighbouring Plant took, but the body takes only the tree's own Voxels.
  - **Edits on a falling tree** (decided 2027-01-02): an Edit made before the fall starts goes with the tree. Once the tree moves, it cannot be edited until it has landed and is ground again, like all Debris (#18). In the job's first one or two ticks every Edit waits, because the tree is not known yet. Edits elsewhere happen at once.
  - Changed ground bricks move into the store through a queue, never all in one tick. Limits and threads come from the `machine` crate.
  - **Voxels that two trees claim** (about 1%) go to the falling tree. A check then drops any pieces of the neighbour that are left hanging; if it does not fit in the 8 ms step, it is spread over several. This is a default (2027-01-02) and may change.
  - Not tested: drawing, the network, collision with the real Voxel ground, two fellings at once, and a slower machine.
- Fracture by hardness. A felled tree is the exception: its body is marked as one that does not fracture, so it stays whole when it lands.
- Merging back after ~3 s at rest.
- **Saving** (2027-01-02, ADR 0010): a Save keeps each falling piece with its place and speed, and the fall goes on when the World opens again.
- One client-only particle system: dust and Voxel-sized rubble, never replicated (#138).
- Players are pushed by and can ride Debris.
- TLAS instances for Debris: each body keeps an **object-local 8³ brick grid** anchored at its origin and traced as **one instanced BLAS**, never resampled into the Planet's grid (#136). The ~1,000 live-Debris cap stays.
- Server spawns plus snapshot replication.

**Acceptance**
- With **1,000 live Debris** the server step stays ≤ ~8 ms and client BLAS/TLAS updates stay within 1 ms.
- Felling the largest tree causes no stall, and its step stays within the same ~8 ms.
- Over budget, the oldest and farthest Debris merge early.
- Debris state is consistent across clients.

**Playtest checklist:** undercut an overhang and watch it fall and fracture, ride a falling slab, watch rubble merge and dig into it, and do the same with a second player watching.

### M4: Fluids

**When** (2027-01-01): after M3, with the home Planet's world and visuals, before M2. Delta replication and M2's network gates wait for M2, and the sound of water waits for [#675](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/675). The time limits are recorded and are met in step 2 of *Order of the work*.

**Scope**
- **Water and lava in 10 cm cells** with fill levels, written back as 5 cm Voxels (2027-01-02, #172). 2M active Voxels at 5 cm took 22 to 190 ms a step. Down is one of 26 directions.
- **Granular sand in 5 cm Voxels.** It behaved well and comes to rest at 33° to 46°.
- **The flow method is open.** In the prototype's cellular automaton nothing pushes from above, so a breached pond drained about 100 times too slowly at any budget. A short trial of a method with pressure or momentum comes before the build and decides it.
- **Thin walls:** 10 cm water leaks through walls only 5 cm thick unless an extra rule for each cell face stops it. The same trial tests such a rule.
- **Rivers:** the generated river section that was tested is flat and does not flow by itself. Whether rivers get a set flow or stay still is decided after the trial.
- Rivers and the ocean surface simulate near players (~500 m), sleeping elsewhere; the ocean is an infinite source.
- Interactions: lava + water → rock, sand sinking, currents, and Debris buoyancy and pushing.
- Path-traced water and lava surfaces. *The look of water's surface (flow, waves, falls, see-through, reflections) comes earlier, in M1b-1 (`docs/water.md`); M4's is the simulated surface.*
- **Spring and sink cells**: world-map river heads are infinite sources and river mouths drain into the ocean. Placed water is always finite.
- Water never flows into a brick that is not simulated: at the edge of the active set such bricks act as walls, and the cell is woken later, never dropped.
- Fluid debug views (active, asleep, source and sink, flow direction), and, as design guidance, parallel per-brick steps. Compare 8-colour bricks with a serial merge for transfers between bricks: colouring was faster in heavy churn and about equal in a breach (#172).
- The client particle system adds spray and foam (#138).
- Delta replication.

**Acceptance**
- 20 Hz, about 50,000 active water cells of 10 cm in ≤ ~4 ms per tick, and deltas ≤ 20 Hz. The trial may change the count.
- A breached pond empties at a believable speed, and no water is lost.
- The same start gives the same end at 1, 4 and all threads.
- Over budget, the farthest regions sleep first.
- M2 network and perf gates still hold.

**Playtest checklist:** dig a channel from the sea and watch it flood, dam a river, pour lava into water, drop sand into a lake, and get carried by a current.

### M5: Mid-range GPUs

It is built last, with the final optimisation pass (#230), and not between M4 and M6 (2026-12-30).

**Scope:** a quality-preset system, plus profiling and optimisation on the RTX 3060 / RX 6700 class, using a borrowed or cloud mid-range GPU for verification.

**Acceptance**
- **60 fps at 1080p output** (~960×540 internal) on an **RTX 3060 / RX 6700** with all features at a "medium" preset.
- The 4090 targets still hold at "high".
- Compute DDA and hardware RT are each benchmarked on AMD and NVIDIA. Hardware RT stays the default (since 2026-11-27, #254), and the default changes only for a vendor where compute wins.

**Playtest checklist:** the full M1a/M1b checklist on a 3060-class GPU at 1080p.

## After the Vertical slice

Decided 2026-11-11, and widened to PlanetSmith's scope on 2026-12-15. Except for M8 ([`solar.md`](solar.md)) they are not designed. They are built in the order of *Order of the work*, not in the order of their numbers: M8's first places come before all gameplay, the rest of its first version comes after M2 and before M6, and M6 comes before M7. M3 and M4 come before M2. **The design spike** ([#398](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/398)), run with Opus beside the Solar system's first places, writes their ADRs and a roadmap of build tickets before M2 locks its formats (the wire codec, #182, and the core Save, #62, no longer wait for it: Saves are disposable until 1.0, 2026-12-30, ADR 0010): the entity model and its renderer path for moving, animated things, the server for 100 or more players, boats and rockets, Waystones, Guilds and Claims, creatures and dangerous nights, the goal chain, and the player features of M7 (Graves and Homes, Exposure, Ruins).

- **M6: Moving Pieces.** Doors and hatches, on Debris's moving bodies.
- **M7: Survival and Tools.** Gathering, an inventory, health. A Tool is what a character holds; it owns the Brushes its holder can dig with, and replaces free Brush choice in Survival. Creative keeps free Brushes and Materials. Decided with the owner on 2026-11-28:
  - **Tools:**
    - **Kinds:** axe, shovel and pickaxe.
    - **Which Tool digs each Material:** a `tool` field in `materials.toml`, added in M7. Each Material is axe, shovel, pickaxe or any.
      - **Axe:** bark, wood, planks, cactus.
      - **Shovel:** soil, grassy soil, clay, gravel, sand, red sand, mud, peat.
      - **Pickaxe:** the rocks, ice, coal, crystals, bricks, concrete, marble, metals, glass, roof tiles and lights.
      - **Any, hands included:** snow, leaves, grasses, moss, flowers, mushrooms, cloth, rope, thatch.
      - **Water and lava** wait for Fluids.
    - **Wrong Tool or bare hands:** about 5–10× slower, never blocked.
    - **Tiers** (for example wood, stone, iron, steel) set the speed. Digging time comes from the Material's hardness, then whether the Tool is right, then its tier. A low tier on very hard Materials is as slow as the wrong Tool.
  - **Brush shapes by Tool:**
    - **Pickaxe:** small and precise, up to about 0.5 m.
    - **Shovel:** wide and shallow, plus smooth and flatten.
    - **Axe:** a thin planar slab, the felling cut.
    - Placing needs no Tool.
  - **Building** (owner, 2026-11-28, #283):
    - **Every Piece is crafted** from bare Materials at a station, the plain brick Piece included (stone makes stone stairs, planks make a door), and stacks in an item slot. A Piece costs exactly the litres it stamps. Fired brick, planks and glass are Materials made by conversion recipes.
    - **Digging a placed Piece** is an ordinary dig at full Yield: it returns its Material's litres, not the Piece. The Planet keeps no record of it.
    - **Loose ground:** the shovel pours soil, sand, gravel and snow straight from the Ledger; nothing else goes down except as a crafted Piece.
    - **Containers** hold litres and stacks of crafted Pieces; a broken one spills its Pieces as their Material (ADR 0011).
    - **A Blueprint in Survival** is never pasted: it shows as the player's own Ghost, kept in their player data, which they fill with crafted Pieces at the usual cost. The Ghost marks the Voxels still missing; any Piece that fills them counts.
    - **Creative's building helpers** are two tickets after saves (#62), uploads (#163) and Pieces (#171), the area tools ([#665](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/665)) and then copy, Paste and Blueprints with files ([#666](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/666)): a box or plane of Pieces, fill, hollow and outline with one Material, masked replace, mirror (the plane in the build's own frame), copy and Paste, and Blueprints. A Paste uploads its Clipboard or Blueprint once as a blob named by its hash; the Paste Edit names the blob, a position and a 90° turn, and the server applies it at the Edit rate and replicates it like a snapshot. Helpers queue Edits at the Edit rate with the Ghost showing progress; a server setting can raise it for Creative players up to the tick budget. Blueprints are kept per player on the server under a quota sized from its free disk, with a floor, and export and import as files.
    - **Structural integrity** is not specified yet: only Debris connectivity (M3).
  - **Felling a tree** (decided 2026-12-23, [#275](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/275)): cut through the trunk with an axe and everything above the cut comes down as one piece. It stays whole when it lands, a trunk with its branches, and is then chopped up for wood like any other Voxels. Some leaves may break off on impact. The fall comes with Debris (M3), the axe with Tools. **How the tree is found** (2027-01-02, [#172](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/172)): the generator works out again from the seed which Voxels are that tree's. Of those, the ones still there are searched from the cut, which shows that the trunk is cut through and drops loose bits. A plain flood fill felled only 36 of 100 trees: a cut tree can stay held by a neighbour's crown or by sloping ground. Every tree falls, up to about 30M Voxels; that a giant can do so without a stall is tested before it is built. The Planet still remembers no Plants (ADR 0011).
  - **Breaking behaviour** (walls coming down, placed items breaking) is decided later. It works from the Voxels alone: Materials and connectivity, with unsupported parts falling as Debris (M3). The Planet keeps forgetting Pieces and Plants (ADR 0011).
  - **Creatures** (2026-12-15): wildlife and hostile creatures, and dangerous nights. They need an entity model, which does not exist yet; the design spike makes it. The other Planets' animals come with them ([`solar.md`](solar.md), "Life").
  - **An authored chain of goals** gates the rocket and the other Planets (2026-12-15). The spike writes it.
  - **Player features** (2026-12-15, after what most Minecraft modpacks carry; terms in `CONTEXT.md`):
    - **Recipe book**, built in. In Survival it shows unlocked recipes, and locked ones as hints naming what unlocks them. Once a Material has been in the player's Ledger, it also shows where that Material is found and which Tool and tier digs it. Creative shows everything.
    - **Map:** the Zoom is the map, with no separate map screen and no fog of war. **Pins** are named and coloured, the player's own unless shared with their Guild, and one drops where a player dies.
      - An always-on **compass strip** shows heading to the north pole, Pins, activated Waystones and Guild-mates; latitude, longitude and altitude sit on a toggle.
      - A corner **minimap** is drawn from the World map and the Edits, not path traced.
    - **Pack:** worn, crafted in tiers, small at the start. It caps the Ledger as one total of litres (not weight, not per Material) and sets the item slots.
      - A **Container can be carried** whole with what it holds: slower, no Tool in hand.
      - **A sort key** sorts the slots. **Deposit nearby** sends litres and Pieces to Containers within a few metres that already hold them, only those the player or their Guild may open. No networked storage.
    - **Death** (Survival): everything in the Ledger and slots goes into a **Grave** at the nearest safe open spot, marked by the death Pin; the Pack stays on.
      - A Grave lasts until it is emptied. Its owner and their Guild can open it at first, then anyone after a while (a server setting).
      - The player comes back at their **Home** (a bed, or an activated Waystone chosen as Home), or at the Spawn without one.
      - No other penalty. Creative players cannot die.
    - **Needs:** health, a gentle hunger, and **Exposure**: cold, heat and a lack of air in harsh Biomes and on hostile Planets, kept off by clothing, suits and shelter. Exposure is a rung of the goal chain on the way to the Rocket. How it works on other Planets (one bar, one suit with parts, bases with air) is in [`solar.md`](solar.md).
    - **HUD:** minimal and fading. Bars show while they change or run low; the compass strip and minimap stay; one key hides everything. Survival has no Editing switch, which is Creative's: what the character holds decides what a click does (a Tool digs, a Piece places).
      - A small, always-on **look-at label** names what the player aims at: its Material or Plant, the Tool and tier that digs it, and whose Container, Grave or Claim it is.
    - **Ruins:** dense and of many kinds (towers, camps, cave shrines, empty villages, alien sites on other Planets), each kind tied to Biomes and Planets. They are made from Ruin kinds fitted to the ground by placement rules, as forgotten Voxels like Plants; only their loot Containers and Waystones keep a record (ADR 0011).
      - A Ruin holds progress on the goal chain (Recipe book unlocks, rare Materials), often a Waystone, and modest loot.
      - No NPCs: Ruins are abandoned, and creatures are the only life.
      - A Ruin shows in the Zoom from the start, but is marked and named only once the player or their Guild has been near it.
      - Dense Ruins are much content and generator work per brick; the spike sizes both.
- **M8: Solar system.** Its spec is [`docs/solar.md`](solar.md), from the talks of 2026-12-27 to 2026-12-30 (map [#602](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/602)), which replaces what was written here on 2026-12-15. In short:
  - **A Save** has one sun (two in about 1 of 20) and 4 to 7 Planets, no two of the same kind. Their Moons come on top of that number.
  - **Every Planet turns,** so sunrise depends on where a player stands. One World clock drives every orbit and rotation.
  - **Travel** is one seamless Rocket flight, with no loading screen: about 3 minutes to the Moon and 8 to the next Planet.
  - **It is built in two parts** (2027-01-01). First come places: the sky and orbits, the Moon, and two or three other Planets, reached with a simple travel command, before gameplay. The rest of the first version comes right after multiplayer (M2): ready-made Rockets picked in Creative, with free fuel and no damage, and the first eight kinds of Planet with land, Plants, skies and Weather but no animals. The rest comes with Survival (M7).
- **Also decided on 2026-12-15**, placed in the roadmap by the design spike:
  - **Vehicles:** boats and buildable rockets. Rockets are ready-made in M8's first version and built from parts in M7. Other vehicles are not in for now.
  - **Waystones** (like the Minecraft [Waystones](https://modrinth.com/mod/waystones) mod): stones found on a Planet or built. A player activates one for themselves by visiting it, and can mark one shared. A Waystone teleports only to another on the same Planet; rockets go between Planets. Survival pays a cost (for example a crafted item); Creative is free. There is no other teleport; since 2026-12-29 a Rocket can also hop from place to place on one Planet, at a price in fuel (#635).
  - **Saves:** one save is one whole Solar system, its seed and every Planet's Edits, on one dedicated server, shared by every player on it. Places with no player are paused and catch up when one returns; a Rocket whose whole crew is offline waits at its place on the route, and a player who logs off in flight stays aboard; the other Planets' World maps are made in the background, nearest first (2026-12-27, ADR 0010).
  - **Guilds and Claims:** a Guild is a named group of players that shares Containers, placed stations (a furnace and the like) and Waystones. A Claim is an area that a Guild or a lone player owns: inside it only members may Edit and open locked doors and Containers, and outsiders' destructive actions are blocked. The spike sets a Claim's size, cost and limits.
  - **Performance:** world and visuals first, then the home Planet is optimised, and everything is optimised after the Solar system's first places (2027-01-01, *Order of the work*).
- **Deferred from the inspirations** (#136, #137, #138):
  - Scorch and paint marks, snow build-up, moss growth and seasons, a spline-camera photo mode, and a gamepad. *Seasons are no longer deferred: the clouds and Weather map ([#316](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/316), [`docs/clouds.md`](clouds.md)) adds a 16-day Year and a 23° tilt, with snow cover and autumn colour as shading only. Snow build-up as Voxels and moss growth stay deferred.*
  - Lumpy, rock-like Brush shapes: deferred to Edit-tool polish after M1b, with a prototype for the dev first.
  - Two-way Fluid coupling (objects displacing water), past M4.
  - **Volumetric clouds**, past M1b: only after research plus a 4090 cost spike covering ground level, inside a cloud and orbit during Zoom. Not scheduled. *Superseded by the clouds and Weather map ([#316](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/316), 2026-12-04): the research and the 4090 spike are done (#317, #323), the spec is [`docs/clouds.md`](clouds.md) with ADR 0013, and the build is scheduled right after #271, before the rest of M1b-1.*

Two seams are kept open for them now, and nothing else is built:

- **For more Planets:** code takes the Planet as a value (radius, seed), not as global constants, and saves and the Edit protocol carry a body id (a Planet's, and room for Moons and rocks).
- **For survival:** an applied Edit reports the Voxels it removed and added of each Material, and a save holds a record for each player that can grow.

## Explicitly out of scope

Of the Vertical slice; the first two items are M7 and M8's, and Waystones, boats and rockets come after the slice.

- Gameplay loop, progression, crafting, survival, inventory, health and fall damage.
- Multiple planets, moons or space travel.
- MMO scale and sharding.
- Web, console and mobile.
- Commercial concerns.
- Paint and landscape-scale area sculpting. (Line/box and copy-paste are no longer deferred: they are Creative's building helpers, after saves and uploads; see M7's *Building*, #283.)
- Travel aids other than Waystones: Waystones only, on the same Planet. There is no other teleport. (A Rocket's hop on one Planet is a flight, M8.)
- Land and air vehicles (boats and rockets are in), fire and explosives, mechanisms (moving Pieces are M6's), and recreating real places (#138).
- Public servers and per-player rollback.
- Structural-stress collapse.
- NRD and DLSS integration.

## Known risks

- **Snapping a Piece to a build whose Voxels do not remember being Pieces** (ADR 0011). The Piece ticket must show it working on a build picked up again after a reload.
- **Giant trees and large water are unproven** (#172). No collision shape for a tree is shown within 8 ms a step, and no flow method is shown that drains a pond at a believable speed. A trial for each comes before the build.
- **Generation is 7–8× short of strict full detail at 50 m/s at 5 cm** (about 150 K generated bricks/s against 1.1–1.3 M). Mitigated by speed-scaled LOD (ADR 0009), the Guard, and the streaming bench's soft-miss gate.
- **Terrain below the world map's ~240 m texels has no precomputed erosion** (ADR 0008). Mitigated by the look-dev prototype and a landscape golden; rivers need a new design in M1b-1.
- **wgpu's ray queries are experimental.** Mitigated by pinning wgpu and keeping the compute `trace()` fallback.
- **Every lighting feature is in scope**, and glass complicates denoising. Mitigated by splitting M1a from M1b and comparing against the reference path tracer.
- **`planet-gen` is the heaviest CPU workload**: dense vegetation, rivers and fantasy features. Mitigated by throughput targets in CI.
- **"Bigger" Debris limits and ocean simulation near players** stress the server. Mitigated by graceful degradation and per-Milestone budgets.
- **Bit-identical generation is a hard requirement** inside one version of the game: the same seed makes the same world on any hardware and operating system. Only the Materials of distant ground, above level 0, may differ between machines of different strength (2027-01-02, ADR 0003). Versions may differ from each other (2027-01-01, ADR 0010). Mitigated by the determinism matrix plus runtime hash checks.
- **The dev is a beginner and agents work blind on visuals.** Mitigated by goldens, the reference mode, per-pass timers and benchmark gates.
