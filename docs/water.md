# Water spec: rivers that flow, a sea that moves, falls that fall

This spec is for [#363](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/363). It records the owner's decisions of 2026-12-10 for the look of moving water, and the build tickets that follow from them. The renderer's contract changes are [ADR 0014](adr/0014-water-is-a-look-both-views-share.md). It changes only by PR.

- **Vocabulary:** [`CONTEXT.md`](../CONTEXT.md). Material, Voxel, Fluid, World clock, Weather, Weather override, Primary view, Reference view and Still are defined there. Water here is the water Material in static Voxels. It is not a Fluid until M4, because nothing here makes a Voxel flow.
- **Architecture decisions:** ADR 0002 (one brick store at every level), ADR 0003 (determinism), ADR 0005 (the Reference's contract), ADR 0007 (deep water is proven solid), ADR 0013 (clouds, whose march the falls' mist reuses) and ADR 0014 (this spec).
- **Whole-machine rules:** `AGENTS.md`, "Use the whole machine", and [`perf/resource-audit.md`](perf/resource-audit.md).
- **Related specs:** [`terrain.md`](terrain.md), "Rivers and lakes", says how the water is carved. [`clouds.md`](clouds.md) gives the Weather wind, the volume march and the tier pattern this spec copies.
- **Related research** (background for the build only, and not the owner's look board): `research/inspiration-john-lin-water.md` and `research/inspiration-elements-engine.md`, "Water".

## Summary

Rivers flow downstream, the sea and lakes move, falls pour, and mist hangs at their foot. The water stays static Voxels. Only its look moves.

- **Scope** (owner, 2026-12-10). The look of moving water for a showcase, not a fluid simulation. No Voxel moves. Fluids stay with M4 and #172.
- **Flow** (owner, 2026-12-10). Each water brick (8³ Voxels) carries one flow vector in a small side table. The generator writes it, and it is uploaded with the brick.
- **Waves** (owner, 2026-12-10). Animated normals in shading only, scaled by the Weather wind. Lakes are calmer by fetch. Shore foam comes from a neighbour test.
- **Falls** (owner, 2026-12-10). A thin curtain of water Voxels down each drop, marked in the side table. The shader streaks it downward, and a light mist sits at its foot.
- **See-through** (owner, 2026-12-10). In the Primary view the bed shows through shallow water: to 2 m on the low-end floor and 8 m on the 4090. The colour fades to opaque with depth. The deep sea stays sealed, and the tint hides where it starts.
- **Reflections** (owner, 2026-12-10). One traced reflection ray per water pixel where the machine has ray queries. Sky and clouds only on the floor.
- **Style** (owner, 2026-12-10). Stylised clear: turquoise shallows into deep teal, crisp white foam, glinting sun. The hero look over physical accuracy.
- **Cost** (owner, 2026-12-10, "visuals first, guardrails"). Perf is recorded, not gated. The hard floors still gate: no holes, no stalls or out-of-memory, determinism, a graceful low end, and the scene's memory under 512 MiB.

## What it is and is not

- **It is a look.** Every moving thing is a pure function of the World clock's shown time, the position and the side table. Nothing has state or history, so two players at the same moment see the same water, and saves store nothing.
- **It is not a fluid simulation.** A river never drains, a lake never fills, and digging beside a river floods nothing. Those are M4 and #172. When Fluids arrive, a simulated brick's flux can replace its side-table entry. The side table stays for the water the simulation does not wake.
- **Out of scope** (owner, 2026-12-10, unless named):
  - refraction, transparent shadows (light reaching the bed through water, caustics), and opening the sea to the depth light reaches: all M1b-2;
  - the view from under the water (a swimmer's camera, #57): unchanged, M1b-2;
  - moving geometry (a wave never raises a Voxel), splash particles, spray, ice and frozen rivers, and the sound of water (M1b-3).

## What the code has today

Verified on `main` at d58a9b2.

- **Water is Material 27** (`crates/materials/materials.toml`): colour [0.1, 0.3, 0.5], roughness 0.02, transparency 0.9, IOR 1.33, `fluid = "water"`, category natural. It is stored like any Voxel in palette-compressed 8³ bricks (`crates/brick-store/src/brick.rs`; the GPU layout is in `crates/render/src/scene.rs`). A brick that is all water is one word, `SOLID_FLAG | 27`. No brick carries any data besides its Voxels.
- **Water shades as an opaque, diffuse surface.** `transparency` and `ior` are uploaded in the Material table (record 3, `common.wgsl`, `gpu_materials.rs`), and no shader reads them. Roughness and metalness are not read either: there is no specular term anywhere. Being natural, water takes the smooth computed normal of #202 within 30 m.
- **A hit knows its Voxel and Material, not its brick.** The tracer's `Hit` (`trace.wgsl`) holds `t`, the position, the face normal, the level-0 Voxel and the Material. Both backends walk a brick with the same `walk_brick`. The hardware backend (`trace_hw.wgsl`) runs it on each candidate box, one box per non-empty brick.
- **Only the clouds have a time.** The cloud pass gets the Weather's time in `CloudU.cam.w` (`clouds.wgsl`). The sky gets only the sun's direction. Primary's frame uniform (`Frame`, `common.wgsl`) has no time.
- **The shown sky is held while Still. The Weather's time is not, yet.** `bins/client/src/day.rs` holds the shown sky while the Reference view accumulates. `bins/client/src/weather.rs` steps the Weather's time every frame (`Controls::step`, called from `main.rs`). Holding it while Still waits on the Reference's clouds (#342).
- **The World clock** (`sim::WorldClock`) holds a whole-day count, the day's fraction, the day's length and a pause.
- **Flow on the world map.** `Texel::flow` is the mean flow direction as a pseudo-angle of 256 steps, `Texel::drainage` the drained area (16 × log₂ texels) and `Texel::lake` the lake's level (`crates/planet-gen/src/world_map.rs`). A river edge is a Hermite spline whose end tangents come from `Texel::flow` (`crates/planet-gen/src/rivers.rs`, `Near::make`). Its water level falls from the upstream node along `level_at`.
- **No drop is marked.** `Near::by_a_fall` finds a test-only fall: channels whose water meets at a node 2 m or more apart. #334 plans to cap those junction walls at about 0.5 m.
- **The bed under water is mostly not drawn.**
  - The generator proves a brick wholly inside the sea solid (`Planet::solid_below`), and the loader does not make it.
  - The renderer's burial test (`render::scene::select::classify`) counts any full brick as solid, and water fills a brick. So a brick with full bricks on all six faces is not drawn, in a river and a lake as much as in the sea.
  - About two bricks of water under the surface are drawn at each level. At level 0 that is 0.4 to 0.8 m.

## The water data (ADR 0014)

### The per-brick side table (owner, 2026-12-10)

The generator writes one water entry for a brick that holds river or lake water or a fall. It is made with the brick, uploaded with it and evicted with it.

- **Fields** (the target is 4 bytes; ticket 1 measures it and may change it):
  - **flow**: a velocity on the local tangent plane, two signed bytes. The direction is the river edge's Hermite tangent at the nearest point of its polyline. The world map's `Texel::flow` sets the tangents at the edge's ends. 0 on a lake.
  - **calm**: one byte, how much of the open sea's waves the water has. From the lake's fetch on a lake, and from the river's width on a river.
  - **flags**: one byte. Bit 0 is **fall**: the brick holds a drop's face or a curtain. Bit 1 is **river** (else lake). The rest are reserved and 0.
- **Speed** comes from drainage and slope. Bigger rivers run faster, and steeper stretches faster again (the slope is the fall of `level_at` along the edge). The curve is clamped so that nothing reads as a flood. Its numbers are open.
- **The sea has no entries.** Its flow is zero, and its calm is the open sea's. A water face with no entry is the sea if it is within about a metre of sea level, and still water otherwise. This keeps the table to river, lake and fall bricks, which are a small share of what is resident. Water an Edit places has no entry either and shades as still water.
- **Coarse levels:** a coarse brick's entry is the flow of the channel nearest its centre. A river below the 1/8 cutoff has no channel and no entry (`terrain.md`, "Narrower than a texel").
- **Why per brick:** a river turns over tens of metres, and a level-0 brick is 0.4 m, so a vector per brick is finer than the look needs. A vector per Voxel would be 512 times larger. The GPU cannot read the world map for this, because the map's texel is 245 m and the tangent lives in the carved spline, which only the generator has.
- **Memory** (a hard floor, owner, 2026-12-10). The scene's peak must stay under 512 MiB (`[streaming] scene_mib`). The owner puts it at about 500 MiB today, and the last full-size runs recorded read 465 to 467 MiB (`docs/measurements.md`). At about 156 bytes a brick (`WORDS_PER_BRICK` 39), 466 MiB is about 3 million bricks. An entry of 4 bytes on every one of them would be about 12 MiB, all of the headroom the owner's figure leaves. River, lake and fall bricks only should be far smaller. Ticket 1 measures it on the 320 km Planet's real-time paths and puts the number in its PR.
- **Layout** is ticket 1's choice. Two candidates, measured against each other:
  - a word inside a mixed brick's record, flagged by a header bit (bit 31 is free), plus a home for the rare all-water brick with an exposed face;
  - a small table keyed by the brick's entry in `brick_refs`.

  Both backends reach the brick's entry already (`hw_brick_entry`, `hit_brick`), so either works on hardware RT and on the compute DDA. Every listed river or lake brick with an exposed water face must find its entry, and a test holds it.

### The water time (owner, 2026-12-10)

- **A water time joins Primary's and the Reference's frame uniform.** The client sets it from the **shown** World clock, in seconds: (day + time of day) × the day's length. The renderer is only given a number. Offscreen renders and goldens set it themselves, and leave it 0 when unset.
- **It is held with the Reference.** While the Reference view accumulates a Still view the shown clock is held, by the gate `day.rs` already has (#94, ADR 0005), so every sample sees the same water. When the view moves, the water catches up in one step, as the sky does.
- **It does not wait for the clouds.** The Weather's time is not held while Still today (above). The water's time is held from ticket 1, because the Reference draws water.
- **Precision:** the CPU keeps the time in f64 and wraps it to a period P before it becomes an f32. Every animated layer's period divides P exactly, so the wrap never shows. P is open.
- **A paused World clock holds the water.** That follows from "a function of World time". Look-dev gets a held water time of its own, like the Weather override's held time.

### The wind

- **Waves read the Weather's wind** (`clouds.md`, "One wind field": the clouds drift in it and the Plants will sway in it).
- **Until the seeded Weather lands** (#340), that is the Weather override's wind (`WeatherOverride::BREEZE` by default). Under the clear sky, which has no override, the water takes the breeze. The water reads the wind through the interface the clouds use, so #340 changes no water code.

## How the water moves (owner, 2026-12-10)

### Rivers: flow-mapped normals

- **Method.** The shading normal of river water is a function of the surface point, the brick's flow and the water time. A tileable normal detail is scrolled along the flow in the two-phase flow-map form: two copies offset by half a cycle and blended by a triangle weight, so it never stretches and the seam never shows. The detail is a small tileable texture made once on the GPU, as the cloud noise is.
- **What moves** is the normal: glints, foam lines and reflections slide downstream. The silhouette and the Voxel edges do not.
- **Why this method** (the issue asked for a comparison):

  | Option | Primary | Reference | Verdict |
  |---|---|---|---|
  | Flow-mapped normals from the side table | a few ALU and two detail reads a water pixel; no history, no geometry | evaluates the same function at the held time; no bias | chosen |
  | Moving Voxels or displaced geometry | brick store, BVH and both tracers change | the same | rejected: a fluid simulation by another name |
  | A screen-space velocity buffer | a pass, a history, and seams at the screen's edge | no equivalent | rejected |
  | Particle streaks on rivers | a particle system and noise | no equivalent | rejected; John Lin's spray read as "too noisy" |

### The sea and lakes: waves

- **The sea:** a few directional wave layers of animated normals, with no geometry. Their direction and size follow the Weather wind: a calm dawn is a low ripple, and a gale is a steep chop.
- **Lakes are calmer by fetch.** The generator takes the fetch from the lake's size: the share of the texels around the brick (the 5 × 5 that a brick reads) that are under the same lake. It writes the result as the entry's calm, so the shader reads no map. A pond is nearly still. A lake of a few kilometres approaches a calm sea.
- **Rivers** get a small ripple on top of their flow, scaled by speed.
- **The body's light uses the still normal.** The animated normal drives the reflection, the Fresnel term, the glints and the foam. The diffuse light of the water's body uses the still smooth normal, so the denoiser's signals at a water pixel do not flicker with the waves.

### Shore foam

- **A neighbour test:** a water surface Voxel is foamy where Voxels beside it, or just under it, are solid and not water. It reuses the window of Voxels that the smooth normal already reads (`normals`, 5 × 5 × 5), so it adds no new walk. Like the smooth normal, it fades out over 24 to 30 m.
- **The look:** a crisp white line broken by noise, which pulses with the water time and the waves' size. There is also foam at the foot of a fall, from the fall flag.
- **Width, pulse and the far fade** are open. A wider line than the window gives would need a wider search, which is a cost to measure.

## Falls (owner, 2026-12-10)

- **Where the drops are:**
  1. A river's stepped ledges, where channels with water at different heights meet at a node: `by_a_fall`'s rule, made a generator function.
  2. Stretches where a river's surface falls faster than a threshold slope along its edge. Today that is where a river reaches a cliff coast: the channel cuts down to the sea along `level_at`.
  3. Later, #207's sky-island falls, which use the same fill.
- **The curtain.** The generator fills a thin sheet of water Voxels down the face of each drop, a Voxel or two thick and as wide as the river at the lip, from the upper water to the lower water or the ground. It sets the fall flag on those bricks. The curtain is Material 27, so both tracers draw it and walking and swimming meet water.
- **It is a pure function** of the same carve as the river (the seed, the world map and the brick's coordinate), so it is the same at every level and thread count. At coarse levels a curtain follows the river's cutoff: it is drawn while the river is.
- **The streaks.** A water face with a horizontal normal in a fall brick scrolls its detail downward with the water time. It is stretched along the fall, and whiter and brighter than flat water. The Voxels do not move.
- **The mist** sits at the foot of each fall. It is a low, light volume in the clouds' march (`clouds.md`, "Fog": fog and mist are a low-lying regime of the same march), lit and shadowed like the clouds. The client hands the cloud pass a short list of the falls' feet near the camera, read from resident fall bricks. Its length has a floor and a ceiling.
  - The cloud pass does not run under the clear sky today. Ticket 5 runs it when a fall is near, with only the mist in it, and measures that cost.

## See-through and colour (owner, 2026-12-10)

### The model

At a water surface hit from the air, both views evaluate the same water model:

```
F       = Fresnel(view, animated normal, ior 1.33)
d       = how far the straight-on ray travels in water before it meets the bed (D if it meets none)
T(d)    = transparency * falloff(d / D), smooth: 1 at d = 0, 0 at d = D, zero slope at D
albedo  = T(d) * bed albedo  +  (1 - T(d)) * body tint(d)
L       = F * reflected radiance  +  (1 - F) * albedo * (the light that reaches the surface)
```

- **D** is the see-through depth from the tier: 2 m on the floor and 8 m at the ceiling.
- **The bed is lit by the light that reaches the surface above it:** its sun weight, sky and bounce light. Nothing travels under the water: no shadows on the bed from things under the water, no caustics, and no dimming of the light on its way down. Those are M1b-2's transparent shadows. So the see-through only changes the albedo of the water pixel. It costs one short straight-on ray to find the bed's Material and d, and it needs no shadow or bounce ray of its own.
- **No refraction.** The bed seen is the one straight along the view ray.
- **The Material's fields get their first readers.** `ior` gives the Fresnel term, and `transparency` gives how much of the bed shows at zero depth.
- **Rays other than the camera's** (shadow rays and bounce rays) meet water as they do today: a surface. Water is still opaque to them.
- **The first hit gets all of it.** The animated normal and the foam apply at a camera path's first hit, as the smooth normal does (ADR 0005's ledger). At a later hit on water both views use the same model with the face normal and no foam.

### The colour

- **The body tint** runs from turquoise in the shallows to deep teal at depth D, as a function of d. Where the ray meets no bed within D (the deep sea, or a deep lake) the water is the deep teal. So the deep sea shows its tint, and the depth where the bed is no longer drawn never shows as an edge.
- **Style** (owner, 2026-12-10): stylised clear. Saturated but soft, so that it sits with the hazy pastel sky (`clouds.md`, "The look"). Foam is a crisp white, and the sun's glints are bright. The owner judges it by eye.
- **The numbers** (the two tints, the falloff's shape, the foam's white) are tuned by eye in tickets 2 and 3.

### The deep sea stays sealed (owner, 2026-12-10; ADR 0007 amended)

- **Beyond the reach, nothing changes.** Water deeper than the see-through reach under its own surface stays solid to the generator's proofs and to the renderer's burial test. The deep sea is neither made nor drawn (ADR 0007).
- **Within the reach, water no longer buries the bed.** Without that, a bed under more than about two bricks of water is not drawn (see "What the code has today"). The straight-on ray would then pass through where the bed should be, and show the deep tint over a shallow bed.
- **What ticket 3 changes:**
  - **The sea:** `Planet::solid_below` stops proving a sea brick solid within the reach of sea level.
  - **Every water body:** the burial test stops counting water within the reach of its surface as full for the bricks around it.
  - **All-water bricks under the surface are not drawn.** The straight-on ray skips water anyway, so they would only add bricks and hardware boxes.
- **The reach is the ceiling's 8 m on every machine,** not the tier's depth. Then what is drawn is the same on every machine, and the stepped streaming run and its hash do not depend on the tier.
- **What it costs:** the bed of shelves, coasts, rivers and lakes down to 8 m is drawn, where today it is not. The cost is the bricks drawn, the hardware boxes, upload and memory. Ticket 3 measures it on the real-time paths, and the 512 MiB floor holds.
- **The straight-on ray never reads past D,** so it cannot reach the sealed sea below. The tier's D is never more than the reach.

## Reflections (owner, 2026-12-10)

- **At the ceiling** (ray queries): one mirror ray per water pixel, along the reflection of the view about the animated normal. It sees the banks, the trees and the sky, weighted by F.
  - The reflected hit is lit from the radiance cache, as GI's later bounces are (`cache_incident`), so a reflection costs one ray and one cache read.
  - The reflected segment gets the same haze (`hazed`) as a camera ray of that length, so that distant hills are as hazy in the water as above it.
- **At the floor:** no ray. The reflected direction reads the sky from the sky tables.
- **Clouds** show in reflections at both tiers once #336 renders them over black into the sun-free sky table, which the reflected direction then reads for them. That table is coarse (64 × 32), so the reflected clouds are soft. Until #336, reflections show the clear sky. A sharper reflected cloud (a march along the mirror ray) is open.
- **Glints** are the sun's disc mirrored in the animated normals, so they move with the waves. They are visible only where the surface's own sun weight says the sun reaches it.
- **Which machines** follow `CloudTier::for_machine`: the floor on the low-end profile or an adapter with no ray queries, and the ceiling elsewhere. A player who picks the compute backend on a capable GPU keeps the traced reflection, on the compute walk.

## The Reference (ADR 0005, ADR 0014)

The Reference describes the same world as Primary, without bias. Each part:

- **The animated normals: one function.** Waves, flow and streaks are a deterministic function of the position, the side table and the water time. Both views call the same WGSL function at the same held time, so the Reference shades exactly Primary's surface.
- **The see-through: the same path, so no ledger row.** At a water hit the Reference traces the same straight-on ray, finds the same bed and d, and uses the same T, D and tint, so the albedo is identical. The lack of refraction and light transport under water is part of the shared model, not a bias between the views. The model is judged by eye, as the sky's tint is.
- **The reflection: exact.** The Reference follows the mirror path with weight F (or chooses it with probability F; ticket 3 states which, and both are unbiased).
  - A mirror ray that escapes reads the sky *with* the sun disc, because next-event estimation cannot sample a mirror lobe. Every other escaping ray reads the sun-free table as now.
  - The reflected segment is hazed as in Primary.
  - Primary's floor (sky only) and its reflected hits lit from the cache are Primary's shortcuts. FLIP measures them on the 4090, at the ceiling.
- **Foam and the body tint** are shading functions of the same data, shared by both views.
- **The curtain** is geometry, so both views trace it.
- **The mist** follows the clouds' approach (owner, 2026-12-10). It is part of the cloud march, so it is "primary only" until the Reference's clouds land (#342). It then becomes "approximate, shared model" with them, integrated by the same tracking. Until then the bench's FLIP views carry no fall.
- **The tier** is part of the model in that frame, as the clouds' octaves are. Both views read the same tier and the same D, and goldens pin it. The FLIP gate runs on the 4090 at the ceiling.
- **ADR 0005's table** gets a "Water" row, "approximate, shared model", with the `// lighting: Water` markers, in ticket 2 (the first ticket that shades water differently). Ticket 3 extends it. From ticket 2 the Reference follows the full mirror path, while Primary reflects only the sky until ticket 3's traced ray. That gap is Primary's, and the convergence phase reports it.

## Scaling (owner, 2026-12-10)

A `WaterTier` (in `crates/render`) holds the choices, with `FLOOR`, `CEILING` and `for_machine`, tested at both ends, as `CloudTier` is. Ticket 2 adds it, and ticket 3 extends it.

| | Floor (low-end profile, or no ray queries) | Ceiling (the 4090) |
|---|---|---|
| See-through depth D | 2 m | 8 m |
| Reflection | sky tables, no ray | one traced mirror ray a water pixel, its hit lit from the radiance cache |
| Wave layers | the fewest that read as waves | more, with finer detail (counts open) |
| Foam | the neighbour test | the same, with the pulse |
| Falls' feet given mist | a few, nearest first | more (counts open) |

- **Never fails:** the floor casts at most one 2 m straight-on ray a water pixel on the compute walk, and needs no ray queries.
- **Between the floor and the ceiling** there are no tiers yet. A controller and a player's cap like the clouds' (#337) are open.
- **Recorded, not gated:** the water's rays run in a timed pass of their own, `water` (`passes[water]`), so their cost has a line in the bench. Each ticket records it at the floor and the ceiling, on the 4090 and under `--profile low-end`. Anything not cheap goes into `perf/resource-audit.md` with its cost.

## Determinism (ADR 0003)

- **The animation is a pure function** of the water time, the position and the side table. It has no state and no history.
- **The side table is CPU work and bit-identical.** It uses only the operations `terrain.md` lists ("Determinism and the whole machine"). It is quantised to integers, and it is a function of the seed, the world map, the level and the brick's coordinate alone.
- **The same at 1, 4 and all threads:** a test makes the bricks round a river, a lake, a fall and a coast at 1, 4 and all threads and hashes their entries (and in ticket 4 the curtain's Voxels). The side table has a pinned hash of its own, so a change to it changes that hash and not every golden.
- **Goldens pin a time and a tier.** A golden that shows water sets the water time and a `WaterTier`, as the cloud goldens pin a Weather override and a tier.
- **The GPU's detail only has to look the same** on every machine, as the clouds' noise does. The side table, the water time and the curtain must be bit-identical.

## Testing and look-dev

- **Look-dev controls:** hold and scrub the water time, set the wind, and pin the tier, in the debug UI and as `client lookdev` flags.
- **Tour shots** (`terrain.md`, "The look-dev tour"): the river mouth and the lake shots show the water as it is, and ticket 4 adds a shot that finds a fall. Each water ticket posts its sheet from the 4090.
- **Bench cases** for the `water` pass: a river, a lake shore, a sea shore and a fall. Ticket 1 adds the pass's line and the cases, and each later ticket fills them.

## What changes in today's code

| Where | Today | Becomes |
|---|---|---|
| `crates/planet-gen` (`rivers.rs`, `planet.rs`) | channels and lakes carved; no water data; `by_a_fall` test-only | the brick's water entry (ticket 1); drop detection and the curtain (ticket 4, `GENERATOR_VERSION` bump); `solid_below` within the reach of sea level (ticket 3) |
| `crates/brick-store` | a brick is its Voxels | the entry kept beside a brick, evicted with it, never saved |
| `crates/render/src/scene.rs`, `scene/select.rs` | no water data; water buries like rock | the entry packed and uploaded (ticket 1); water within the reach does not bury (ticket 3) |
| `crates/render` shaders | water opaque and diffuse; no time | a shared water module (normals, flow, foam, tint, T, Fresnel) included by both views; the water time; the straight-on and mirror rays in a `water` pass; the mist in the cloud march |
| `crates/render` (new) | none | `WaterTier`, as `CloudTier` |
| `bins/client` | the shown sky held while Still | the water time from the shown clock; look-dev controls; bench cases |
| `docs/adr/0005` | "Glass and transparency" holds water | a "Water" row (ticket 2); Volumetrics notes the mist (ticket 5) |

## The look reference board

The owner judges the look by eye against a board. The style targets (owner, 2026-12-10):

- turquoise shallows into deep teal;
- crisp white foam lines;
- glinting sun highlights;
- saturated but soft, so it sits with the hazy pastel sky;
- the hero look over physical accuracy.

**References: none named yet.** *Placeholder: the owner's games, footage or screenshots go here.* The tuning passes of tickets 2 to 5 wait for them, and this spec does not guess them.

## The build tickets (owner, 2026-12-10)

Five tickets, in this order. The drafts are in the PR that records this spec, and the orchestrator files them. Each carries `AGENTS.md`'s whole-machine check and a cost note, and merges on green CI. Each changes shaders or GPU uploads, so each is `needs-benchmark` (recorded, not gated). Tickets 1 and 3 are also `needs-stream-bench`: ticket 1 for the scene's memory, and ticket 3 because what the loader makes and the scene draws changes.

1. **Water data:** the per-brick flow, the fall marker and the water time.
2. **The moving surface:** river flow, sea and lake waves, shore foam. The motion shows through the Fresnel reflection of the sky from the sky tables and the sun's glints, on every machine: the floor's reflection, so that the animated normals are seen before ticket 3.
3. **Shallow see-through, depth tint and reflections,** with the tiers: the straight-on ray, the bed drawn to 8 m, and the traced mirror ray at the ceiling.
4. **Falls:** curtains and streaks.
5. **Mist** at the foot of falls.

**The curtains are in ticket 4, not ticket 1** (decided in this spec, 2026-12-10). A curtain changes brick content, so it bumps `GENERATOR_VERSION` and remakes the terrain goldens. In ticket 4:

- Ticket 1 changes no Voxel. It can merge quickly with only its own hash pinned, and its memory and determinism numbers measure the side table alone.
- The curtain is judged with the streaks that make it read as a fall. A curtain landing in ticket 1 would stand as a frozen wall of water for two tickets.
- The junction ledges are the same geometry #334 reshapes (it caps the junction water walls at about 0.5 m). Ticket 4 comes after #334, so the curtain is drawn on the final ledge and the goldens are remade once.
- Ticket 1 still writes the fall marker for the drops that exist today, which ticket 4 extends to the curtain's bricks.

## Open in the build

None of these blocks the build. Each is for the ticket named, or the owner.

- **The side table's bytes per brick and the total memory** (ticket 1). The target is 4 bytes for river, lake and fall bricks only. Measure the total on the 320 km Planet against the 512 MiB floor, and choose the layout.
- **Speeds** (tickets 1 and 2): the speed curve from drainage and slope, the scroll rate in metres a second, the flow-map's cycle and the detail's tile size, and the wrap period P.
- **The waves** (ticket 2): layer counts per tier, the wind-to-size curve, and the fetch's formula (the 5 × 5 share, or a lake's size stored with the world map, which would change the map).
- **Foam** (ticket 2): its width, its pulse and its far fade, and whether a wider search than the normal's window is worth its cost.
- **The see-through** (ticket 3): the falloff's shape and the tints, how the burial test learns the depth under a lake's or a river's surface, and the measured cost of the beds drawn to 8 m.
- **The Reference's water** (ticket 3): splitting at F or choosing by F, and the Sobol dimensions it uses.
- **The TAAU and moving glints** (tickets 2 and 3): whether water pixels need a lighter history to avoid smearing.
- **Falls** (ticket 4): the drop threshold (`by_a_fall` uses 2 m), the threshold slope of a steep stretch, the curtain's thickness, and how a fall that lands in the sea ends. Whether a river mouth on a cliff coast should become a lip with a free fall (a change to the channel's shape, for the owner) or keep its steep gorge marked as a fall.
- **Mist** (ticket 5): its size and density, the falls' list floor and ceiling, and the cost of running the cloud pass under a clear sky.
- **Per-tier costs** of the straight-on ray, the mirror ray, the wave layers and the mist, at the floor and the ceiling (tickets 2 to 5).
- **The look board** (owner).

## Decided with the owner (2026-12-10, on #363)

1. **Scope:** the look of moving water for a showcase, not a fluid simulation. No Voxel moves. Fluids stay M4 and #172.
2. **River flow:** per-brick flow. One flow vector per water brick, direction from `Texel::flow` and the channel's Hermite tangent, speed from drainage and slope. It is uploaded with the brick as a small side table, is deterministic, and works on both tracers.
3. **See-through:** shallow, in the Primary view, to a depth from `machine::profile()`: 2 m on the floor, 8 m on the 4090. The colour fades to opaque by depth. The deep sea stays sealed, and the tint hides it. Refraction, transparent shadows and unsealing stay in M1b-2.
4. **Reflections:** one traced reflection ray per water pixel on ray-query machines (banks, trees, clouds). Sky and clouds only on the floor.
5. **Falls:** a voxel curtain down each drop, marked in the side table, streaked downward by the shader, with a light mist at the foot that reuses the clouds' volume code.
6. **Waves:** animated normals in shading only, scaled by the Weather wind. Lakes are calmer by fetch. Shore foam comes from a neighbour test.
7. **Style:** stylised clear. Turquoise shallows into deep teal, crisp white foam lines, glinting highlights, saturated but soft.
8. **Perf:** recorded, not gated. The hard floors hold (no holes, no stalls or out-of-memory, determinism, a graceful low end, the scene under 512 MiB), as does the whole-machine rule.
9. **Tickets:** the five above, in that order.
10. **The look board:** no references yet. The spec holds the targets and a placeholder.
