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
- **Flow** (owner, 2026-12-10). Each river, lake or fall brick (8³ Voxels) carries one flow vector in a small, sparse side table. The generator writes it, and it is uploaded with the brick.
- **Waves** (owner, 2026-12-10). Animated normals in shading only, weighted by the Weather wind. Lakes are calmer by fetch. Shore foam comes from a neighbour test, near the camera only (owner, 2026-12-10).
- **Falls** (owner, 2026-12-10). A thin curtain of water Voxels down each drop, marked in the side table. The shader streaks it downward, and a light mist sits at its foot.
- **See-through** (owner, 2026-12-10). In the Primary view the bed shows through shallow water, to the tier's depth D: 2 m on the low-end floor and 8 m on the 4090. The colour fades to opaque with depth. The bed is drawn to the same D, and the deep sea stays sealed. The tint hides where the bed stops.
- **Reflections** (owner, 2026-12-10). One traced reflection ray per water pixel where the machine has ray queries, and the sky alone on the floor. Clouds show in reflections from the sky table, where #336 puts them (merged in #372, 2026-12-11). Ticket 3b marches no clouds.
- **Style** (owner, 2026-12-10). Stylised clear: deep, cool teal with turquoise only at shallow edges, crisp white foam, glinting sun. Its light, haze and Grade are [`look.md`](look.md)'s.
- **Cost** (owner, 2026-12-10, "visuals first, guardrails"). Perf is recorded, not gated. The hard floors still gate: no holes, no stalls or out-of-memory, determinism, a graceful low end, and the scene's memory under 704 MiB (raised from 512 on 2026-12-11 for the trees of #205; #380 aims to win it back). Primary's FLIP at most 0.05 against the Reference is a hard floor too (owner, 2026-12-11; `docs/agents/benchmarking.md`).

## What it is and is not

- **It is a look.** Every moving thing is a pure function of the World clock's shown time, the position and the side table. Nothing has state or history, so two players at the same moment see the same water, and saves store nothing.
- **It is not a fluid simulation.** A river never drains, a lake never fills, and digging beside a river floods nothing. Those are M4 and #172. When Fluids arrive, a simulated brick's flux can replace its side-table entry. The side table stays for the water the simulation does not wake.
- **Out of scope** (owner, 2026-12-10, unless named):
  - refraction, transparent shadows (light reaching the bed through water, caustics), and opening the sea to the depth light reaches: all M1b-2;
  - the view from under the water (a swimmer's camera): unchanged, M1b-2;
  - foam far from the camera, for example a shore band from the world map: a follow-up (owner, 2026-12-10), listed under "Open", not a build ticket;
  - moving geometry (a wave never raises a Voxel), splash particles, spray, ice and frozen rivers, and the sound of water (M1b-3).

## What the code has today

Verified on `main` at d58a9b2.

- **Water is Material 27** (`crates/materials/materials.toml`): colour [0.1, 0.3, 0.5], roughness 0.02, transparency 0.9, IOR 1.33, `fluid = "water"`, category natural. It is stored like any Voxel in palette-compressed 8³ bricks (`crates/brick-store/src/brick.rs`; the GPU layout is in `crates/render/src/scene.rs`). A brick that is all water is one word, `SOLID_FLAG | 27`. No brick carries any data besides its Voxels.
- **Water shades as an opaque, diffuse surface.** `transparency` and `ior` are uploaded in the Material table (record 3, `common.wgsl`, `gpu_materials.rs`), and no shader reads them. Roughness and metalness are not read either: there is no specular term anywhere. Being natural, water takes the smooth computed normal of #202 within 30 m.
- **The smooth normal's window reads occupancy, not Materials.** `solid_at` (`trace.wgsl`) asks whether a Voxel is solid, from the brick's occupancy bits or its uniform flag. It never reads the palette.
- **A hit knows its Voxel and Material, not its brick.** The tracer's `Hit` (`trace.wgsl`) holds `t`, the position, the face normal, the level-0 Voxel and the Material. Both backends walk a brick with the same `walk_brick`. The hardware backend (`trace_hw.wgsl`) runs it on each candidate box, one box per non-empty brick.
- **Only the clouds have a time.** The cloud pass gets the Weather's time in `CloudU.cam.w` (`clouds.wgsl`). The sky gets only the sun's direction. Primary's frame uniform (`Frame`, `common.wgsl`) has no time.
- **The shown sky is held while Still. The Weather's time is not, yet.** `bins/client/src/day.rs` holds the shown sky while the Reference view accumulates. `bins/client/src/weather.rs` steps the Weather's time every frame (`Controls::step`, called from `main.rs`). Holding it while Still waits on the Reference's clouds (#342).
- **The World clock** (`sim::WorldClock`) holds a whole-day count, the day's fraction, the day's length and a pause.
- **Flow on the world map.** `Texel::flow` is the mean flow direction as a pseudo-angle of 256 steps, `Texel::drainage` the drained area (16 × log₂ texels) and `Texel::lake` the lake's level (`crates/planet-gen/src/world_map.rs`). A river edge is a Hermite spline whose end tangents come from `Texel::flow` (`crates/planet-gen/src/rivers.rs`, `Near::make`). Its water level falls from the upstream node along `level_at`.
- **No drop is marked.** `Near::by_a_fall` finds a test-only fall: channels whose water meets at a node 2 m or more apart (at `level_at` nearest points), or any point in a channel's half-width where two channels within the fall range differ by more than the 0.5 m junction-wall limit. Generator 23 (#389, #334) caps the junction water walls at about 0.5 m and takes the higher channel's surface where the channels overlap; at a junction step of 2 m or less a dry lip gets a thin wet film so the river continues, and only a real >2 m fall leaves its dry ledge for ticket 4 to dress. The overlap fall flags remain on the side table (wet points at falls 1.65 M against main's 0.80 M): #370's curtain reads them for both the small junction cascades and the >2 m ledges, intended.
- **The bed under water is mostly not drawn.**
  - The generator proves a brick wholly inside the sea solid (`Planet::solid_below`). The loader leaves out a child that is proven solid with proven-solid bricks on all six faces (`children_to_generate`, `crates/brick-store/src/lod.rs`). A brick the source does not prove solid is unknown, and unknown means generate. `solid_below` proves sea water only, so today all lake and river water is made, and so is sea water beside a bed brick that is not proven solid.
  - **An unmade brick reads as air unless it is proven solid.** In a streaming store, a brick that is not held under a parent whose children are resident reads as air, unless the source proves it solid (`BrickStore::unheld_is_made`, `store.rs`). Every reader of the store sees that: the renderer, `voxel_at` and an Edit's neighbours.
  - The renderer's burial test (`render::scene::select::classify`) counts any full brick as solid, and water fills a brick. For a neighbour it does not hold it asks `BrickStore::is_full_known`, which in a streaming store is the source's proof. So a brick with full bricks on all six faces is not drawn, in a river and a lake as much as in the sea.
  - About two bricks of water under the surface are drawn at each level. At level 0 that is 0.4 to 0.8 m.

## The water data (ADR 0014)

### The per-brick side table (owner, 2026-12-10)

The generator writes one water entry for a brick that holds river or lake water or a fall. It is made with the brick, uploaded with it and evicted with it. **The table is sparse:** only those bricks have entries, not every brick ref.

- **Fields** (built in ticket 1, 4 bytes, `brick_store::WaterEntry`):
  - **flow**: a velocity on the plane that is tangent to the Planet at the brick, two signed bytes in steps of 1/16 m/s (at most 7.9 m/s either way; the generator clamps to 6). The direction is the river edge's Hermite tangent at the nearest point of its polyline, downstream, whose ends come from the world map's `Texel::flow`. 0 on a lake. **The frame is the brick's own and is in the entry:** `a` is the axis along which the vector from the Planet's centre to the brick's middle is longest, kept with its sign in the flags. The two bytes are the velocity's components along `b = (a + 1) % 3` and `c = (a + 2) % 3`, and the component along `a` follows from the velocity being tangent (`v . up = 0`). `up[a]` is the largest of up's, so the division is safe, and there is no pole to trip on.
  - **calm**: one byte, how much of the open sea's waves the water has. A lake's is the share of the 5 by 5 texels about the brick's that are under the same lake (its fetch: a pond of a texel is nearly still, a lake of a few kilometres is as rough as the sea). A river's is its width in metres times 1.1, to 128: the widest river is about half as rough as the sea.
  - **flags**: one byte. Bit 0 is **fall**, bit 1 is **river** (else lake), bit 2 and 3 are the frame's axis `a`, bit 4 is its sign (set when up is negative along it). Bits 5 to 7 are reserved and 0.
- **Speed** (built): from the river's width (the root of its drainage, so bigger rivers run faster, 0.5 m/s for the smallest, 5 m wide, to 2 m/s for the widest, 113 m) plus 12 m/s for each metre the surface falls a metre along the edge, clamped to 0.25 to 6 m/s. Nothing reads as a flood.
- **Which bricks have an entry** (built): a brick that holds a water Voxel (Material 27) at or above the sea's radius, which a river's channel or a lake's water reaches. The sea's water is below that radius and has none. **A brick of water alone more than three brick widths under a lake's surface has none** (the reach, ADR 0007 as amended, is the tier's D and un-buries the bed, not water bricks: water on water stays buried under 3a, so no face of a brick down there is drawn, and 3b's ray needs only the entry of the surface brick it hits. Measured in brick widths, so the table is the same at every tier; without this rule a third of a 20 m ring over a lake had an entry, 421 000 of 1.1 million bricks, and with it 4 percent). **A brick with a drop but no water has none until ticket 4**: there is no water face there to shade, and the curtain brings the water to the fall's bricks. The fall flag is written for the drops that exist today: a stretch steeper than 0.3 (a metre of fall in three along the edge), or a brick by a ledge (`by_a_fall`'s rule, 2 m at a node).
- **The sea has no entries.** Its flow is zero, and its calm is the open sea's. A water face with no entry is the sea if it is within about a metre of sea level, and still water otherwise (built in ticket 1 as `WaterEntry::read` and the shader's `water_read`, held equal by a probe test; nothing calls it until ticket 2, so no pixel changes). This keeps the table to river, lake and fall bricks, which are a small share of what is resident. Water an Edit places has no entry either and shades as still water.
- **Coarse levels:** a coarse brick's entry is the flow of the channel nearest its centre. A river below the 1/8 cutoff has no channel and no entry (`terrain.md`, "Narrower than a texel").
- **Why per brick:** a river turns over tens of metres, and a level-0 brick is 0.4 m, so a vector per brick is finer than the look needs. A vector per Voxel would be 512 times larger. The GPU cannot read the world map for this, because the map's texel is 245 m and the tangent lives in the carved spline, which only the generator has.
- **Memory** (a hard floor, owner, 2026-12-10). The scene's peak must stay under 704 MiB (`[streaming] scene_mib`; 512 when this was written, raised on 2026-12-11 for the trees of #205, and #380 aims to win it back). The owner puts it at about 500 MiB today, and the last full-size runs recorded read 465 to 467 MiB (`docs/measurements.md`). At about 156 bytes a brick (`WORDS_PER_BRICK` 39), 466 MiB is about 3 million bricks. An entry of 4 bytes on every one of them would be about 12 MiB, all of the headroom the owner's figure leaves. That is why the table is sparse: river, lake and fall bricks only should be far smaller. Ticket 1 measures it on the 320 km Planet's real-time paths and puts the number in its PR. *Measured (#373, 2026-12-11):* the 4090's default real-time run peaked at 502.4 MiB of the 512 (main 502), so about 10 MiB of headroom is left (`docs/perf/bench-history.md`).
- **Layout** (chosen in ticket 1): **a word inside the brick's record**, flagged by bit 31 of its header (`WATER_FLAG`, `scene.rs`), at the end of the record after the palette's indices. The other candidate, a table keyed by the brick's entry in `brick_refs`, was not built: a keyed table has to be rebuilt as the rings repack regions and reorder their entries, and the word moves with its brick for free, through every patch and every repack. The tight box and the palette are read through masks that leave bit 31 alone, so no ray and no Voxel changes. **A brick of one Material that has an entry is packed as a mixed brick** (a full mask, a palette of one, 1 bit an index: 35 words with the entry) so that it has a record to hold the word. That costs only the bricks that have an entry and are drawn: the all-water brick with air above. Both backends read the word the same way: `walk_brick` reads it when it finds a Voxel (`Hit.water` in `trace.wgsl`, `water_entry`), and the hardware path reaches `walk_brick` too. The CPU reference (`reference.rs`) is a line-for-line copy. Every listed river or lake brick with an exposed water face finds its entry, and `render/tests/water_entry.rs` holds it at levels 0 to 8, on the CPU, the compute path and (where the adapter has ray queries) the hardware path.
- **In the store** the entries are a table beside the bricks of each level (`BrickStore::hold_water`, `water_at`): kept with the brick, taken out with it (`remove`, `discard`, `evict_children`), put back from the source when an Edit is taken back, never saved and not in `content_hash`. The workers make them with the brick (`BrickSource::water`, `children_water`, `guard_water`) and send them with it, and the spawn ring and the Guard hold theirs.

### The water time (owner, 2026-12-10)

- **A water time joins Primary's and the Reference's frame uniform.** The client sets it from the **shown** World clock, in seconds: (day + time of day) × the day's length. The renderer is only given a number. Offscreen renders and goldens set it themselves, and leave it 0 when unset.
- **It is held with the Reference.** While the Reference view accumulates a Still view the shown clock is held, by the gate `day.rs` already has (#94, ADR 0005), so every sample sees the same water. When the view moves, the water catches up in one step, as the sky does.
- **It does not wait for the clouds.** The Weather's time is not held while Still today (above). The water's time is held from ticket 1, because the Reference draws water.
- **A paused World clock holds the water.** That follows from "a function of World time". Look-dev gets a held water time of its own, like the Weather override's held time.

### Wave time and coordinates (precision)

- **The time wraps without a seam.** The CPU keeps the time in f64 and wraps it to a period P before it becomes an f32. **P is 4096 s** (`tracer::WATER_PERIOD`, a power of two: an f32 keeps a millisecond to about 16 000 s). The animation's cycles are chosen to divide it.
- **A fixed bank of layers.** Every animated layer has a fixed direction and a temporal frequency of 2πk/P, for a whole number k. The flow map's cycle divides P too. So at the wrap every layer is back at the same phase, and the wrap never shows. **In space, likewise,** every layer and the detail have a whole number of cycles across the tile, because they read the Voxel modulo the tile (below): any other frequency seams at the tile's edge.
- **The wind only weights the bank.** It never sets a layer's speed or direction, because a phase that follows a changing wind jumps when the wind changes. The wind's strength sets how much of the long, steep layers shows, and its direction weights the layers that point nearest it. A change of wind fades layers in and out, and nothing jumps.
- **The detail's coordinates come from the Voxel, not the position.** The f32 position has a spacing of about half a Voxel at 320 km. The detail and the waves read the hit's i32 level-0 Voxel modulo the tile (a whole number of Voxels), plus the hit's offset inside its Voxel, which f32 holds finely.

### The wind

- **Waves read the Weather's wind** (`clouds.md`, "One wind field": the clouds drift in it and the Plants will sway in it).
- **Until the seeded Weather lands** (#340), that is the Weather override's wind (`WeatherOverride::BREEZE` by default). Under the clear sky, which has no override, the water takes the breeze. The water reads the wind through the interface the clouds use, so #340 changes no water code.

## How the water moves (owner, 2026-12-10)

### Rivers: flow-mapped normals

- **Method.** The shading normal of river water is a function of the hit's Voxel, the brick's flow and the water time. A tileable normal detail is scrolled along the flow in the two-phase flow-map form: two copies offset by half a cycle and blended by a triangle weight, so it never stretches and the seam never shows. The detail is a small tileable texture made once on the GPU, as the cloud noise is.
- **What moves** is the normal: glints, foam lines and reflections slide downstream. The silhouette and the Voxel edges do not.
- **Why this method** (the issue asked for a comparison):

  | Option | Primary | Reference | Verdict |
  |---|---|---|---|
  | Flow-mapped normals from the side table | a few ALU and two detail reads a water pixel; no history, no geometry | evaluates the same function at the held time; no bias | chosen |
  | Moving Voxels or displaced geometry | brick store, BVH and both tracers change | the same | rejected: a fluid simulation by another name |
  | A screen-space velocity buffer | a pass, a history, and seams at the screen's edge | no equivalent | rejected |
  | Particle streaks on rivers | a particle system and noise | no equivalent | rejected; John Lin's spray read as "too noisy" |

### The sea and lakes: waves

- **The sea:** the fixed bank of directional wave layers above, as animated normals with no geometry. The wind weights them: a calm dawn is a low ripple, and a gale is a steep chop.
- **Lakes are calmer by fetch.** The generator takes the fetch from the lake's size: the share of the texels around the brick (the 5 × 5 that a brick reads) that are under the same lake. It writes the result as the entry's calm, so the shader reads no map. A pond is nearly still. A lake of a few kilometres approaches a calm sea.
- **Rivers** get a small ripple on top of their flow, scaled by speed.
- **The body's light uses the still normal.** The animated normal drives the reflection, the Fresnel term, the glints and the foam. The diffuse light of the water's body uses the still smooth normal, so the denoiser's signals at a water pixel do not flicker with the waves.

### Shore foam (owner, 2026-12-10: near the camera only)

- **A neighbour test:** a water surface Voxel is foamy where Voxels beside it, or just under it, are dry: solid at the surface's level (or just under it) with no water over it. A submerged bed is not a shore (#521).
- **Near the camera only** (owner, 2026-12-10). Foam is drawn within about 30 m and fades out over 24 to 30 m, as the smooth normal does. Far foam, for example a shore band from the world map, is a follow-up (see "Open in the build").
- **It is a new cost.** The smooth normal's window reads occupancy only (`solid_at`, above), which cannot tell water from rock. The foam test needs the Material of each Voxel it reads: a palette read per Voxel on top of the occupancy bit. Ticket 2 measures it, and may read fewer Voxels than the 5 × 5 × 5 window (the face neighbours and the Voxels under them) if the line still reads.
- **The look:** a crisp white line broken by noise, which pulses with the water time and the waves' size. There is also foam at the foot of a fall, from the fall flag.
- **Width and pulse** are open.

## Falls (owner, 2026-12-10)

- **Where the drops are:**
  1. A river's stepped ledges, where channels with water at different heights meet at a node: `by_a_fall`'s rule, made a generator function.
  2. Stretches where a river's surface falls faster than a threshold slope along its edge. Today that is where a river reaches a cliff coast: the channel cuts down to the sea along `level_at`. **Those mouths stay a steep gorge marked as a fall** (owner, 2026-12-10). The channel's shape does not change into a lip with a free fall.
  3. Later, #207's sky-island falls, which use the same fill.
- **The curtain.** The generator fills a thin sheet of water Voxels down the face of each drop, a Voxel or two thick and as wide as the river at the lip, from the upper water to the lower water or the ground. It sets the fall flag on those bricks. The curtain is Material 27, so both tracers draw it and walking and swimming meet water.
- **It is a pure function** of the same carve as the river (the seed, the world map and the brick's coordinate), so it is the same at every level and thread count. At coarse levels a curtain follows the river's cutoff: it is drawn while the river is.
- **The streaks.** Steep water in a fall brick scrolls its detail downward with the water time. It is stretched along the fall, and whiter and brighter than flat water. The Voxels do not move. Steep is the surface's smooth normal against the Planet's up (none below about 37°, all from 53°), not the Voxel face's: the grid lies at any angle to the up, and a test of the face left most of the Planet's falls without streaks.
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
- **The first hit gets all of it.** The animated normal and the foam apply at a camera path's first hit, as the smooth normal does. At a later hit on water both views use the same model with the face normal and no foam. ADR 0005's ledger records it (see "The Reference").

### The colour

- **The body tint** runs from turquoise in the shallows to deep teal at depth D, as a function of d. Where the ray meets no bed within D (the deep sea, or a deep lake) the water is the deep teal. So the deep sea shows its tint, and the depth where the bed is no longer drawn never shows as an edge.
- **Style** (owner, 2026-12-10): stylised clear. Foam is a crisp white. The owner judges it by eye. **Decided 2026-12-22 and built** ([Clouds and water retuned to the new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/487), "As built in #487"), so that it sits under the clear sky of [`look.md`](look.md):
  - Variant D stays the base: deep, cool teal. Its deep colour goes back from `#224857` to `#062f45`, because the lift was made for the old brown sky.
  - The shallows, and the leans toward A and C, are calmed until noon water is not neon. Turquoise stays only at shallow edges.
  - The sun's glint has its real strength, scale 1.0 for every body of water. If it is too busy, the small ripples are calmed, not the sun.
  - Clouds reflected in water read a larger sky table than 64 × 32 on strong machines, sized from `machine::profile()`. The low end keeps 64 × 32.
- **The numbers** (the two tints, the falloff's shape, the foam's white) start from the five style targets ("The look reference board"). Ticket 2 sets its starting numbers from them, and 3b sets the tints' from them. A look pass after 3b retunes the tints, the foam and the glints to the owner's picks from the board (owner, 2026-12-11).

### The bed within reach is drawn; the deep sea stays sealed (ADR 0007 amended)

- **The reach is the tier's D** (owner, 2026-12-10): 2 m on the floor and 8 m on the 4090. The bed is drawn as deep as the straight-on ray reads, and no deeper.
- **Beyond the reach, nothing changes.** Water deeper than D under its own surface stays solid to the generator's proofs and to the renderer's burial test. The deep sea is neither made nor drawn (ADR 0007).
- **Within the reach, water no longer buries the bed.** Without that, a bed under more than about two bricks of water is not drawn (see "What the code has today"). The straight-on ray would then pass through where the bed should be, and show the deep tint over a shallow bed.
- **What ticket 3a changes:**
  - **The sea proof stays.** `Planet::solid_below` keeps proving sea bricks solid. A false there means "unknown, so generate" (`children_to_generate`, `BrickStore::is_full_known`), so un-proving it would make the loader generate and hold every all-water brick down to the reach across the whole resident sea.
  - **A new query beside it: "clear water within reach".** The source answers whether a brick is all water and lies within D of its water body's surface: sea level, the lake's level (`Texel::lake`) or the river's `level_at`. At a coarse level a brick is within reach if any part of it is. It is a pure function like `solid_below`, asked without generating, and memoised the same way (`memo.rs`).
  - **Both readers use it, for the bed only.** `children_to_generate` and `classify`'s `full_at` (for a neighbour the store holds and for one it does not) count a neighbour that is clear water within reach as not full **when the brick being tested is not clear water itself**. The bed brick beside the water is then not buried, so it is made and drawn. Water bricks still bury one another as today, so a water brick under the surface is not drawn.
  - **The clear-water rule alone left holes (#584).** On a sloping bed most bed bricks beside the water touch only bricks of bed and water together, which are full and so buried them: at level 0 the bed was a pattern of triangles, and at a coarse level such a brick was proved sealed and left out with its children. So the selection also unburies a brick that holds water and bed together, and a brick that has water against one of its faces (`BrickStore::water_shows`, within reach). The loader did not have to change: a brick of water and bed is never proved solid on the Planet, so it and the bricks beside it are generated.
  - **What is made stays what the source proves** (decided in this spec, 2026-12-10, on the review). Only bricks that `solid_below` already proves solid stay unmade, exactly where they are unmade today: the sea's all-water bricks among proven-solid neighbours. A water brick's own burial test is unchanged, so no sea water brick is made that is not made today. **Lake and river water keeps being made,** as it is today, so it reads as water to every reader of the store. The other fix, teaching `unheld_is_made` and `source_solid_below` the new query so that unmade lake and river water reads as water, was not taken:
    - it changes what "not held" means for every reader of the store (`voxel_at`, Edits, the burial test), where this keeps the store's one rule, "not held reads as air unless proven solid";
    - it would make the reach query a proof of solidity, which then buries the bed again through `is_full_known` unless every reader tells the two apart;
    - lake and river water is made today, so keeping it costs no memory over today. It is a small share beside the sea.
  - **As built (#367):**
    - **The reach is of the lowest surface over the brick.** A brick over a fall has an upper pool and a lower one, and "any part of it is within D" is read from the lowest water (`Bounds::water_low`), the safe end: measured from the highest, the bed under the lower pool read as out of reach.
    - **The selection unburies only a brick that has Voxels.** The loader makes a bed brick unless every neighbour is proved solid and none is proved clear water within reach. The selection reads a held neighbour's Voxels, which can be water that the source could not prove clear (a shore, sea ice). Where it unburies a brick the loader left out, the store reads a stand-in (`read`), and the stand-in is never drawn: such a brick stays buried, which is the loader's view. (The other way to agree, making every brick the selection might unbury, would make the rock under the whole shelf.)
    - **The tier follows the renderer's adapter**, the one the clouds' tier follows (`Tracer::set_adapter_ray_queries`): the loading thread waits for the renderer to say whether it has ray queries, once the world map is made (the map takes longer than the window), and an adapter without them, the low-end profile or a window that never says gets the floor. The windowless runs (benches, tests) never ask the GPU: a test is the floor, a bench is the profile's tier, and `BHAYANAK_WATER_TIER=machine|floor|ceiling|none` pins any of them (a value that names none is a warning); every report says the depth it ran at.
    - **A brick of ice over water is not clear water** (the edge of a polar sea's ice, 60 cm at the top of the sea): the sea proof says it is solid and it is within reach, but `Planet::clear_water` says no, so the loader buries a bed brick that touches only such bricks, and the selection (which reads the Voxels of a held neighbour) keeps it buried. Since #584 the selection unburies a brick that has water against a face, so a bed brick with such a neighbour is drawn where the loader made it (`a_brick_across_the_edge_of_a_polar_seas_ice_...`).
  - **A test holds it:** in a streaming store, a lake's and a river's water under the surface reads as water (`voxel_at`, `brick_at`, an Edit's neighbour), not air.
- **What it costs:** the bed of shelves, coasts, rivers and lakes down to D is drawn, where today it is not. The cost is the bed bricks made and drawn, the hardware boxes, upload and memory. Ticket 3a records it on the real-time paths at both tiers, and the spawn ring's time and memory under `--profile low-end`. The 512 MiB floor holds.
- **What is drawn now depends on the tier.** The stepped streaming run, its hash and the goldens pin a tier (see "Determinism"). The source takes D from the tier when it is built. What happens when the tier changes while the game runs: **nothing, as built (ticket 3a).** The client reads the tier once, when it builds the Planet (`planet_of`, `BHAYANAK_WATER_TIER`), so D is fixed for a run; a change takes a restart. Re-selecting the resident bricks on a change is left to the ticket that makes the tier a player setting.
- **The straight-on ray never reads past D,** so it reaches neither the sealed sea below nor a bed that is not drawn.

## Reflections (owner, 2026-12-10)

- **At the ceiling** (ray queries): one mirror ray per water pixel, along the reflection of the view about the animated normal. It sees the banks, the trees and the sky, weighted by F.
  - The reflected hit is lit from the radiance cache, as GI's later bounces are (`cache_incident`), so a reflection costs one ray and one cache read.
  - The reflected segment gets the same haze (`hazed`) as a camera ray of that length, so that distant hills are as hazy in the water as above it.
- **At the floor:** no ray. The reflected direction reads the sky from the sky tables.
- **Clouds in reflections wait for #336** (owner, 2026-12-10). #336 renders the clouds over black into the sun-free sky table, and is merged (#372, 2026-12-11). The reflected direction reads the clouds there at both tiers. That table is coarse (64 × 32), so the reflected clouds are soft. Ticket 3b marches no clouds along the mirror ray. A strong machine reads them from a larger table of the mirror's own (#487, "As built in #487").
- **Glints** are the sun's disc mirrored in the animated normals, so they move with the waves. They are visible only where the surface's own sun weight says the sun reaches it.
- **Which machines** follow `CloudTier::for_machine`: the floor on the low-end profile or an adapter with no ray queries, and the ceiling elsewhere. A player who picks the compute backend on a capable GPU keeps the traced reflection, on the compute walk.

## The Reference (ADR 0005, ADR 0014)

The Reference describes the same world as Primary, without bias. Each part:

- **The animated normals: one function.** Waves, flow and streaks are a deterministic function of the Voxel, the side table and the water time. Both views call the same WGSL function at the same held time, so the Reference shades exactly Primary's surface.
- **The see-through: the same path.** At a water hit the Reference traces the same straight-on ray, finds the same bed and d, and uses the same T, D and tint, so the albedo is identical. The lack of refraction and light transport under water is part of the shared model, not a bias between the views. The model is judged by eye, as the sky's tint is.
- **The reflection: exact.** The Reference follows the mirror path with weight F (or chooses it with probability F; ticket 2 states which, and both are unbiased).
  - Primary's floor (sky only) and its reflected hits lit from the cache are Primary's shortcuts. FLIP measures them on the 4090, at the ceiling.
- **Foam and the body tint** are shading functions of the same data, shared by both views.
- **The curtain** is geometry, so both views trace it.
- **The mist** follows the clouds' approach (owner, 2026-12-10). It is part of the cloud march, so it is "primary only" until the Reference's clouds land (#342). It then becomes "approximate, shared model" with them, integrated by the same tracking. Until then the bench's FLIP views carry no fall.
- **The tier** is part of the model in that frame, as the clouds' octaves are. Both views read the same tier and the same D, and goldens pin it. The FLIP gate runs on the 4090 at the ceiling.

### ADR 0005's accounting

Each of these is a dated note or row in ADR 0005, written by this spec as a note and filled in by the ticket named:

- **A "Water" row, "approximate, shared model"** (orchestrator, 2026-12-10). The precedent was the Sky row's hero tint (retired by ADR 0017), a non-physical look both views read as "approximate, shared model" (the Clouds row is "primary only" today), with the `// lighting: Water` markers, in ticket 2, the first ticket that shades water differently. The "Glass and transparency" row's "must enter as exact" gets a dated note: it holds for glass and for M1b-2's full water transport, and the showcase water is its own row.
- **"Glossy reflections"** gets a dated note: water's mirror reflection enters with the Water row. The row stays absent for the glossy reflections of other Materials.
- **The first-hit rule** extends the ledger row "Smooth computed normals at the first hit only": the animated normal and the foam apply only at a camera path's first hit, and face normals with no foam at every later hit, in both views. Ticket 2 adds its test.
- **The hazed mirror segment departs from "No haze on bounce rays".** Both views haze the mirror segment, so it is not a bias between them. That row still holds for every other bounce. A dated note in it says so.
- **An escaping mirror ray reads the sky with the sun disc,** which departs from the Estimator's "Sky" rule (an escaped ray reads the sun-free table). Next-event estimation cannot sample a mirror lobe, so the mirror ray carries the sun itself. **The sun's next-event sample and the sky's sampling must leave out the mirror lobe:** they weight only the (1 − F) body, or the sun is counted twice. A dated note in the Estimator says so, and ticket 2 adds a test that a mirror under the sun is not counted twice.
- **From ticket 2 the Reference follows the full mirror path,** while Primary reflects only the sky until ticket 3b's traced ray. That gap is Primary's, and the convergence phase reports it.

## Scaling (owner, 2026-12-10)

A `WaterTier` (in `crates/render`) holds the choices, with `FLOOR`, `CEILING` and `for_machine`, tested at both ends, as `CloudTier` is. Ticket 3a adds it with D only. Ticket 2 extends it with the wave layers and the reflection mode, and ticket 3b reads the reflection mode for its traced ray.

| | Floor (low-end profile, or no ray queries) | Ceiling (the 4090) |
|---|---|---|
| See-through depth D, and the bed drawn to it | 2 m | 8 m |
| Reflection | sky tables, no ray | one traced mirror ray a water pixel, its hit lit from the radiance cache |
| Wave layers | the fewest of the bank that read as waves | more of the bank, with finer detail (counts open) |
| Foam | the neighbour test, near only | the same, with the pulse |
| Falls' feet given mist | a few, nearest first | more (counts open) |

- **Floor and ceiling only, for now** (orchestrator, 2026-12-10). "Scaled to the machine" is met by a floor and a ceiling with no tiers between them, as `CloudTier` is. `WaterTier` leaves room for middle tiers, and a controller and a player's cap like the clouds' (#337) are open.
- **Never fails:** the floor casts at most one 2 m straight-on ray a water pixel on the compute walk, and needs no ray queries.
- **Recorded, not gated:** the water's rays run in a timed pass of their own, `water` (`passes[water]`), from ticket 3b, the first ticket with water rays. Each ticket records its cost at the floor and the ceiling, on the 4090 and under `--profile low-end`. Anything not cheap goes into `perf/resource-audit.md` with its cost.

## Determinism (ADR 0003)

- **The animation is a pure function** of the water time, the hit's Voxel and the side table. It has no state and no history.
- **The side table is CPU work and bit-identical.** It uses only the operations `terrain.md` lists ("Determinism and the whole machine"). It is quantised to integers, and it is a function of the seed, the world map, the level and the brick's coordinate alone.
- **The same at 1, 4 and all threads:** a test makes the bricks round a river, a lake, a fall and a coast at 1, 4 and all threads and hashes their entries (and in ticket 4 the curtain's Voxels). The side table has a pinned hash of its own, so a change to it changes that hash and not every golden.
- **What is drawn depends on the tier, so every run that is hashed pins one.** "Clear water within reach" is a pure function of the seed, the world map, the brick and D, so at a pinned tier it is the same on every machine and thread count. The stepped streaming run, its hash, the selection tests and the goldens pin a `WaterTier` (and so a D), as the cloud goldens pin a Weather override and a tier. Ticket 3a remakes the stepped streaming golden once, at its pinned tier, and a test shows the same drawn set at 1, 4 and all threads at both tiers.
- **Goldens pin a time and a tier.** A golden that shows water sets the water time and a `WaterTier`.
- **The GPU's detail only has to look the same** on every machine, as the clouds' noise does. The side table, the water time, the reach query and the curtain must be bit-identical.

## Testing and look-dev

- **Look-dev controls:** hold and scrub the water time, set the wind, and pin the tier, in the debug UI and as `client lookdev` flags.
- **Tour shots** (`terrain.md`, "The look-dev tour"): the river mouth and the lake shots show the water as it is, and ticket 4 adds a shot that finds a fall. Each water ticket posts its sheet from the 4090.
- **Bench cases** (built, ticket 1): `client bench --water` times the Primary frame from a river (the tour's river mouth), a lake shore (the tour's lake), a sea shore (the tour's cliff coast) and a fall (the biggest river texel whose water has the fall flag, from 50 m north and 15 m up). It records the whole frame, **every pass's time** and the frame's p99, with the side table's entries and bytes at the place, and gates nothing. Ticket 3b adds the `water` pass, which shows up in each case's `passes` by itself; 3a and ticket 2 read their before-numbers from these cases.

## What changes in today's code

| Where | Today | Becomes |
|---|---|---|
| `crates/planet-gen` (`rivers.rs`, `planet.rs`) | channels and lakes carved; no water data; `by_a_fall` test-only | the brick's water entry (ticket 1); "clear water within reach" beside `solid_below`, which keeps its sea proof (ticket 3a); drop detection and the curtain (ticket 4, `GENERATOR_VERSION` bump) |
| `crates/brick-store` (`lod.rs`, `memo.rs`, `store.rs`) | a brick is its Voxels; full water buries | the entry kept beside a brick, evicted with it, never saved (ticket 1); `children_to_generate` reads the reach query, and the memo holds it (ticket 3a) |
| `crates/render/src/scene.rs`, `scene/select.rs` | no water data; water buries like rock | the entry packed and uploaded (ticket 1); `full_at` reads the reach query (ticket 3a) |
| `crates/render` shaders | water opaque and diffuse; no time | a shared water module (normals, flow, foam, tint, T, Fresnel) included by both views; the water time; the straight-on and mirror rays in a `water` pass (ticket 3b); the mist in the cloud march |
| `crates/render` (new) | none | `WaterTier`, as `CloudTier`: D (ticket 3a), the wave layers and the reflection mode (ticket 2) |
| `bins/client` | the shown sky held while Still | the water time from the shown clock; look-dev controls; bench cases |
| `docs/adr/0005` | "Glass and transparency" holds water | a "Water" row and the notes of "ADR 0005's accounting" (ticket 2); Volumetrics notes the mist (ticket 5) |

## As built in ticket 2 (#368)

What ticket 2 decided where this spec left a number open. Nothing here changes a decision above.

- **One shared module.** `shaders/water_waves.wgsl` is pure (no binding, so a test runs it alone) and has the animated normal, the river's flow-mapped ripple, the Fresnel term and the foam's noise. `shaders/water.wgsl` has the hit's surface (`water_surface`), the foam's neighbour test, and the mirror's sky with the sun's disc (`water_sky`). Both views are joined with both files and call `water_surface` and `water_sky` at the camera path's first hit on water and nowhere else.
- **The wave bank** (`WAVE_BANK` in `water.rs`, read back from the shader by a test): eight layers on a 51.2 m (1024 Voxel) tile, whole cycles across it and whole cycles in P = 4096 s, so neither the tile's edge nor the wrap shows. Their speed follows deep-water dispersion (`WAVE_SPEED_SCALE` 0.6 of it). The floor draws the first four layers, the ceiling all eight. The wind weights each layer by a smooth need of its own (the long, steep ones need a stronger wind, the short ripples are there in a breeze), by how near its direction is to the wind's, and by the master curve `water_wind_master` (0.03 with no wind up to 1 at 16 m/s). A layer fades out where its wavelength would be under about two pixels. A lake's calm scales every layer.
- **The river's detail** is six whole-cycle ripples of fixed phase made by arithmetic, **not a baked texture** (a deviation from "a small tileable texture made once on the GPU": it needs no upload, no binding and no mip, and is the same on every machine). **Decided (owner, 2026-12-12): the computed ripple is accepted.** It is revisited only if the 4090 shows a real cost. It is scrolled along the entry's flow in the two-phase form, a cycle of 4 s (it divides P) with the copies half a cycle apart and a triangle blend, and its phase varies over the tile so the river does not pulse at once. The ripple's strength follows the river's speed to 1.5 m/s.
- **Foam** tests four directions of the surface's tangent plane out to 4 Voxels (20 cm), at the surface's own level, for a dry neighbour column: a bed Voxel with no water over it, or air or nothing with a bed Voxel under it (#521: along the grid's planes, and counting any bed just under, the staircase striped one- and two-Voxel shallows white). A Voxel costs a palette read (`material_at`). The line is broken by a noise that drifts with the water time, is drawn out to 30 m and fades over 24 to 30 m. It is the foam's white in the body's colour and takes its share from the mirror. The foam at a fall's foot (the fall flag) waits for the curtain (ticket 4).
- **The look** (set in ticket 3b to the owner's pick, variant D, see "As built in ticket 3b"): the body's deep colour is the Material's, [0.0018, 0.0284, 0.0595] (#062f45), with a hue jitter of 0.08 degrees (the water is one colour).
- **The Voxel staircase on the Planet (#521).** The smooth sea is drawn on steps of one Voxel, so three things read the step and not the sea. A side face of a step mirrors as the step's tread (a face with water over it is a wall and keeps the sky alone); the riser rule reads the same face. The sun's ray from water starts up to 1.75 Voxels over the hit along `up` (`water_sun_ray`), so a tread is not shadowed by the next step; casters lower than that are skipped, which is a few centimetres near and more at a coarse level.
- **The mirror.** Primary mirrors the sky table as the surface sees it (`escaped_sky`, with the stars) and draws the sun's disc where the sun reaches the surface: its sun weight over the still normal's cosine to the sun, clamped to 0 to 1. The Reference chooses the mirror with probability F and follows it. Both are unbiased for the one model, and the Reference's second surface is lit as any other.
- **The first-hit rule is stricter than the spec's sentence:** a later hit on water has no mirror and no foam in either view (it is the Material's diffuse colour with the face's normal), because the radiance cache and the bounce rays have no model of the water. ADR 0005's "Water" row says so.
- **The G-buffer carries the entry.** Primary's `shade` needs the brick's water entry, which the G-buffer did not hold, so the G-buffer is now `Rgba32Uint`: the third word is `Hit.water` (and the fourth is spare). It costs 8 bytes a pixel of the traced resolution (7.0 MiB at 1280 x 720, 15.8 MiB at 1920 x 1080; a render target, not part of the 512 MiB scene). No per-brick memory was added.
- **The tier** gained `wave_layers` and `reflection` (`Reflection::Sky` at the floor, `Reflection::Traced` at the ceiling, which only 3b reads). The frame uniform has `water_wind` (the wind, then the sea's radius in Voxels) and `water_tier`.
- **Look-dev:** `client lookdev --water-wind X,Z` and `--water-tier floor|ceiling`, beside `--water-time`. **In the game:** `BHAYANAK_WATER_TIER=floor|ceiling` pins the renderer's tier as it pins the Planet's bed; `U` steps the water's wind (the Weather's own, then the Weather's presets) and `I` its tier (the machine's, the floor, the ceiling).
- **Frame axis switches.** The tile is read in the frame of the up's longest axis, so on the Planet the wave pattern is cut along the 12 arcs where two axes are as long. Across a band of 0.15 of the up's components' difference (about 6 degrees of arc) the tilt is the mix of the two frames' (`water_frames`), so there is no seam; the band costs the waves twice. The wind is projected on the surface's plane and read at its own speed in any frame (it was 3.5 m/s on one axis and 7.8 on another).
- **Foam** is widened and narrowed by the waves' size and has a swash of 6.4 s that swings with it (`water_foam_scale`): 0.7 of the reach on a flat sea up to 1.2 in a gale, plus or minus 0.3 of that at the swash's crest.
- **Convergence views.** `water_shore` (the bank in the mirror, foam, waves, glint) and `water_open` (looking away from the bank: sky in the mirror) are in the convergence phase at the ceiling's tier, a breeze and a pinned time, drawn under their own low sun. **The gate (owner, 2026-12-12):** #379 merges when `water_open` is at most 0.05 on the 4090. `water_shore` was recorded and not gated until 3b's traced mirror ray closed the bank-in-mirror gap. **From 3b (#369) both are gated: `water_shore` and `water_open` at most 0.05 on the 4090 (owner, 2026-12-12).**
- **Still open:** the TAAU upscaler's history smears a moving glint (a lighter history at water pixels is 3b's to try); the mirror has no moon halo (the disc is the key light's, counted once); the mirror's first hit is hazed with the aerial volume at the pixel's own place in the image.

## As built in ticket 3b (#369)

What ticket 3b decided where this spec left a number open. Nothing here changes a decision above.

- **The straight-on ray is one function, `water_straight_on`** (`water.wgsl`), which both views call through `water_see_through`. It walks the view ray, unrefracted, from the water hit (the Voxel traversal of Amanatides and Woo) **at the hit's own level**: `water_hit_level` finds the finest level whose bricks hold the hit's Voxel, and the walk takes that level's Voxels (2^L wide), so it is 2^L times shorter in steps and finds the bed where the surface is drawn, at a coarse level too (test: `distant_shallows_keep_their_bed_at_the_coarse_level_they_are_drawn_at`). It reads each Voxel with `material_at` (through `cache_at_level`): **water, and a Voxel that no brick lists (`NO_MATERIAL`), are water**, because an all-water brick under the surface is not in the scene (ADR 0007 as amended), so the ray goes through the sea's buried bricks without finding them; **a Voxel of air in a listed brick (`AIR_MATERIAL`) ends the walk** with no bed (a water Voxel with air under it is a drop, not a bed), except on the Planet for air less than a Voxel below the hit along `up`: the surface is a Voxel staircase, a grazing ray comes out over a lower step on its way to the bed, and ending there striped the near water (#521). The first Voxel of any other Material is the bed: its colour is `surface_albedo` at that Voxel (the Per-Voxel colour variation, and the flat colours in the Reference's option), and `d` is the distance to it in metres along the ray (a ray that sees a bed at a grazing angle has a long `d`, and fades sooner: the water is as deep along the ray as it is long). **How far it walks is the falloff** `min(D, WATER_FALLOFF_M)` (3.5 m: the owner's look, below), clamped to 64 m in the shader, at most `1.8` steps a Voxel of that depth (the diagonal's 1.74) and 4 more: **76 steps at the floor (D = 2 m) and 130 at the ceiling (3.5 m) at level 0**, half as many a level up. A ray that goes up (water seen from under) sees no bed. D comes from the tier, in the frame uniform (`water_tier.z`, the bits of an f32), so that a pinned tier reaches both views. **Where two levels meet,** the bed is farther from the camera than the surface over it and can be listed one level coarser: where the walk's level lists no brick, it reads the next level up, and takes a bed Voxel from it (#584; without that there was a ring of deep colour in the shallows). A bed two levels coarser than its surface is not looked for: with bands that double, the see-through depth does not span a whole band.
- **The blend** is the pure `water_see_through_blend` (`water_waves.wgsl`), checked alone on the GPU: `T(d) = transparency * (1 - smoothstep(0, 1, d / F))` (the Material's 0.6 at the surface, 0 and no slope at `F = min(D, 3.5 m)`, no step anywhere), `albedo = T * bed + (1 - T) * tint(d)`, and the tint is `mix(shallow, deep, smoothstep(0, 1, d / F))`: the shallows' `[0.0203, 0.2307, 0.2623]` (#27848c since #487, #2ea7ae before) and the Material's deep colour `[0.0018, 0.0284, 0.0595]` (#062f45), both linear. The foam goes over the result as before (`water_body`).
- **The look (owner, 2026-12-12, from the look board: variant D, "deeper, cooler teal, less glint", picked in all 24 cells, is the base for all water).** Board hexes are sRGB, the Material and the tint are linear (converted). The board's falloff of 3.5 is in board metres (a board Voxel is 0.25 m): taken as **3.5 m as it stands** (14 board Voxels, 70 of ours), and never past the tier's D, so the floor (2 m) falls off sooner than the owner's board and the ceiling (D 8 m) is exactly it. Foam 0.5 is `WATER_FOAM_STRENGTH` (the foam's weight, half of ticket 2's). Glint 0.35 is `WATER_GLINT`, which scales the sun's disc in the mirror in both views (the owner rejected bright, glinty day water). Transparency 0.6 is the Material's. **Pastel 0.05 is not applied:** a 5 percent mix toward white would lift the dark deep colour (0.06 in linear light) a third over and wash the hue the board picked out, so the deep colour stands as the hex gives it; it is for the owner to say if the board's pastel meant something else. **Lakes and falls may lean to C** (clearer: shallow #14e3d0, deep #00788c, falloff 8, glint 1.35; the owner picked Moraine Lake, Havasu and Verzasca) and the river and sea to A or B: **not built, a follow-up**, as the Material table has one water colour; per-body colours need a water kind in the side table's entry. The look pass is therefore D everywhere for now. (The leans were built by #386; #487 set the glint to 1.0 and calmed the shallows and the leans.)
- **Primary's `water` pass** (a timed pass, between `gi` and `denoise`; kernel `water_pass` in `shade.wgsl`, one thread a pixel, pixels that are not water return at once) writes two images at the traced resolution that `shade_pass` reads: the water's albedo (the straight-on ray's) and, at a tier that traces the reflection, the light of the mirror ray's hit. The mirror ray is the surface's reflected direction (`water_surface`, folded as in ticket 2), cast with `trace_within` out to `frame.gi_reach.x` (the machine's bounce reach, #406) as a bounce is. Its hit is lit as a bounce's landing is: the hit's emitted light, plus its colour times the radiance cache's incident light there (`cache_incident`, which holds the sun's light and the bounces', counted once), worked out for the pixel with `gi_fill` where the cell is not there or is old and added to the cache, and then the air along the segment (`hazed`, with the segment's length) as the Reference hazes its mirror's first hit. A mirror that finds the sky has alpha 0, and `shade_pass` takes the sky and the sun's disc (`water_sky`, ticket 2's) for it, so the disc is not in a mirror that found a surface, as in the Reference. The floor tier writes no mirror: the sky alone, no ray. `Reflection::Traced` is read by this pass (`water_tier.y`).
- **The Reference** takes the body's albedo from the same `water_see_through` at the first hit, and follows the mirror as it did; nothing else changed in it.
- **Tests (the order of writing: the blend's, then the straight-on ray's, then the mirror's).** The shapes of T and the tint, with D at 2 and 8 m, on the GPU (`water_tests.rs`); that the bed shows through shallow water and fades out over the falloff, at the floor's 2 m and the ceiling's 8 m (a bed at 2.5 m shows at the ceiling and not at the floor, one at 4 m at neither, the falloff's 3.5 m being under the ceiling's D), and at the coarse level a distant pond is drawn at; that Primary and the Reference see through 4 and 24 Voxels of water as one colour (within 12 %: in these small scenes Primary's diffuse is 10 % under the Reference's, which is not the water's); that a bank of lamp material (sun down, full GI, the real emission) changes Primary's traced picture as it changes the Reference's (1.88 against 1.91 of mean luminance change) and the floor's far less (0.27), and that a sunlit rock bank is lit from the radiance cache as the Reference lights it (0.227 against 0.215 at the ceiling, 0.255 at the floor), the lit hit and the cache path being what the lamp's test does not reach; and the lighting check's rules for the new binding, kernel and reads (`shaders.rs`).
- **Goldens remade:** `water_shore_192x108.png` and `water_shore_reference_192x108_16spp.png`, the only ones with water: the bank is now seen through the water at its foot, in both views. Nothing else changed (golden, pit, room and the landscape do not show water).
- **Sea ice and mixed bricks (built by #584, for the bricks the store holds).** A bed brick that touches a brick of ice over water, or of rock and water, is unburied where that brick has water on the face between them (`water_shows`). A neighbour that a streaming store does not hold still counts only if it is clear water within reach.
- **The mirror's reach** is `frame.gi_reach.x` (the machine's bounce reach, #406: 820 m at the floor to 3.3 km at the ceiling), as a bounce's, where the Reference's mirror path is unbounded: a bank further than that reads as sky in Primary. It is on the ledger (ADR 0005, Water).
- **Risers mirror the sky alone** (found in review, from the 20 km landscape golden). The far sea is a staircase of coarse Voxels, and a riser (a side face more than 60 degrees from up) had its mirror folded to the face's side, which turned it back at the camera: treads and risers showed two skies, as stripes of row to row alternation (26 levels of luminance against 1.2; neither the waves, which are faded out by 5.7 km, nor the bed walk). `WaterSurface.riser` is set for them; their mirror is the plane's (not folded), and the sky's alone in both views (Primary casts no ray there, the Reference adds `water_sky` and ends the sample). The landscape test checks the 20 km sea's rows (`SEA_STRIPES_MAX`). The body's own light on a riser still follows the face's cosine (the sun's and the GI's signals are the face's): not measured as a stripe, a follow-up.
- **Still open:** a mirror that finds the sky has no clouds marched along it (the sky table has them, soft); the mirror's lit hit is one sample of the cache's light with no filter of its own, so a rough mirror's hit noise is the upscaler's to average; the mirror texture is allocated at the floor too, where nothing writes it (8 bytes a pixel).

## As built in the look polish (#386)

The look polish of #386, on top of ticket 3b, closes the close-range staircase stripes, lifts D and gives the water bodies their leans.

- **The close-range staircase stripes.** The dark diagonal dotted lines in the river-mouth sea were not the body's shading: they were the traced mirror hitting the smooth sea's own Voxel staircase. A grazing reflection ray left a tread, crossed a few metres of air and met the next step's water Voxel, whose body is dark, instead of the sky. Both views now skip a water hit only when it is a step of the same body's staircase: the same body kind, the same level, and a height over the sea within about one Voxel of the origin's at that level. They trace again from just past that Voxel, so a cliff behind a step or another body's water (a fall into a pool, a river above a lake) still shows; any other water hit is the real surface. The test `a_near_range_sea_staircase_has_no_dark_mirror_or_sun_stripes` (`crates/render/tests/water_surface.rs`) builds a grazing staircase sea within one Voxel of sea level and holds its rows smooth to within one level; it fails when the mirror rule is removed.
- **Risers' sun and GI.** The water body's shading normal at a camera path's first hit is now the still plane's (`water_lighting_normal`, the Planet's up on a Planet, in `water.wgsl`), in the normals pass, `shade` and the Reference (`radiance`), so a staircase's treads and risers take the same sun and GI cosine. A shadow ray from water that meets a step of its own staircase traces past it, as the mirror does, so risers on the far side of the sun light like treads and a cliff or sea stack behind a step still casts its shadow at a low sun. The cheap facing test runs before any shadow ray is cast in both views, and non-water shadow rays keep the any-hit `occluded` call. The test above also holds the riser rule.
- **D lifted.** Variant D stays the base, and its deep colour is lifted from `#062f45` to `#224857` (linear `[0.016, 0.0648, 0.0953]`), the Material's colour and `WATER_D_DEEP` in `water_waves.wgsl`, so the deep sea reads cooler and lighter under the hazy sepia sky rather than near-black. Shallow `#2ea7ae`, falloff 3.5 m, foam 0.5, glint 0.35 and transparency 0.6 are unchanged. `water_see_through` passes the hit's varied deep colour into the pure blend, so the body keeps its per-Voxel hue and value jitter.
- **Per-body leans.** `water_look` in `water_waves.wgsl` is the one look table both views call. Still water (an Edit's water, or water with no entry outside the sea band) is D; the sea and rivers lean a third of the way from D toward A (`#3ed2c4` shallow, `#0c5f6b` deep, falloff 6 m, foam 0.6, glint 1.0, transparency 0.8); lakes and falls lean a third toward C (`#14e3d0`, `#00788c`, falloff 8 m, foam 0.5, glint 1.35, transparency 0.9). The body kind comes from the water entry's flags (`WATER_ENTRY_FALL` and `WATER_ENTRY_RIVER`, held to `WaterEntry::FALL` and `RIVER` by `water_tests.rs`): fall, river, else lake; a face with no entry is the sea within the sea band widened by one Voxel of the hit's level (so far sea faces at levels 5 and 8 read as sea and get the lean rather than plain D) and still water otherwise. `water_read`, `water_kind` and `water_look` are read once per pixel into `water_style` and passed to the surface and the see-through. Shallow and deep colours, falloff, foam strength, glint scale and transparency all move with the body, and the glint scales the sun's disc in both views (`WaterSurface.glint`). `water_tests.rs` holds the table, the leans, D's lifted luminance, the deep jitter, and the sea kind at levels 5 and 8.
- **Goldens:** the three landscape goldens and the `water_shore` goldens are remade for the new look; no terrain or other golden changes. `water_shore` is recorded; the FLIP gate on the 4090 (`water_open` and `water_shore` at most 0.05) is unchanged and still to be run on the 4090.
- **Still open:** the leans lengthen the straight-on walk at the ceiling from D's 3.5 m to 4.33 m (sea and river) and 5 m (lake and fall); its GPU cost is not measured on the 4090 (listed in the PR's follow-up list and `docs/perf/resource-audit.md`).

## As built in ticket 4 (#370)

What ticket 4 decided where this spec left a number open. Nothing here changes a decision above.

- **The drops** are `rivers.rs`'s: a junction ledge at or over `LEDGE` 2.0 m (`by_a_fall`'s 2 m), and a steep stretch of a river over the slope `STEEP` 0.3. A cliff-coast river mouth stays a steep gorge marked as a fall, and the channel's shape is not changed. On the client's seed: 859 junction drops of 2 m or more, 19,788 steep edges (slope over 0.3) and 146,800 river edges/texels in all on today's Planet (100 km radius, the 4096² map); the tallest junction drop is 25 m, the tallest single steep edge 75 m, and 117 steep edges drop over 4 m into the sea, up to 56 m. (On the 320 km Planet with its 2048² map, before #397: 42,869 drops, 43,498 at any level, 64,797 steep edges and 449,464 edges.)
- **The curtain** is `CURTAIN` 6 Voxels of Material water (27), measured straight up (1 to 2 across a face of slope 4), down each drop's face, as wide as the higher river at the lip, from the upper water down to the lower water or the ground. Its bricks carry the fall flag in the side table, its water entry says `WaterEntry::FALL`, and `Near::bounds` holds the curtain and every Voxel near the fall at levels 0 to 8 (tested like the river and lake bounds). Just under the lower water's level the sheet stands out of it by what is left of its 6 Voxels, so the foot has no step. A Glacier's ice lying on a face, however thin, leaves no curtain over it. Each junction drop's curtain is continuous from lip to foot (a test walking the lower channel over the higher cap's reach), with no rock between neighbouring Voxel columns (a test walking it a Voxel at a time; 2 Voxels left rock showing in 76 of 1355 pairs), and coarse levels draw it exactly while the river is drawn (`CUTOFF`, 1/8 of a Voxel).
- **The streaks** are one shared function, `water_fall_streak` in the pure `water_waves.wgsl`, called by both views through `water_surface` (`water.wgsl`): steep water in a fall brick (its smooth normal against the Planet's up) scrolls its detail downward at 6.4 m/s with the water time, stretched along the fall (three bands, 2/3/5 vertical cycles a 51.2 m tile and 19/31/47 across it), whiter (`FALL_WHITE` 0.72 toward `FOAM_WHITE`) and brighter (`FALL_BRIGHTEN` 0.55) than flat water, fading out where the detail would be finer than a pixel. The top water in a fall brick is the foot and carries foam broken into churned patches by drifting noise (warped by itself and mixed with a finer copy: the shore's noise alone read as a regular lattice over a broad patch), near only (out to 30 m, fading over 6). The fall flag covers more than the foot (within 3 half-widths and 10 m of a junction), so the patches spread over the pool round the fall; every other water face and flat water is unchanged, bit for bit. Neither view changes the Voxels or the side table for the look. Tests: `water_tests.rs` (`a_fall_streaks_a_horizontal_normal_face_and_leaves_flat_water_unchanged`, `the_fall_streak_scrolls_downward_stretched_along_the_fall_and_foams_at_the_foot`, `a_fall_streaks_wherever_it_is_on_the_planet`), and `shaders.rs` holds the function to the shared module.
- **The tour shot** `fall` searches the biggest rivers first for a texel whose water entry has the fall flag (as `bench --water`'s fall case already did), and frames it from 50 m north and 15 m up. It is the nineteenth tour shot, after `lake`; the tour's own report and its name test include it.
- **Goldens and hashes.** The curtain's generator version is given by the next train (`planet-gen`'s version history). The planet-gen golden boxes hold no junction drop, so the pinned brick, region and coarse hashes are unchanged by the curtain; the side table's test entries hold no fall either (`PINNED_ENTRY_HASH` stays `0x7937_fb80_49d2_ae11`). The new test hashes the fall bricks' Voxels and entries across levels 0, 1, 2 and 4 and holds them equal at 1, 4 and all threads.
- **Costs** are in `docs/perf/resource-audit.md` ("Falls: curtains and streaks"). `gen_cost` on the dev box is within the noise of the base. The 4090 tour sheet with the `fall` shot and its passage cost are not measured from this environment.

## As built in ticket 5 (#371)

What ticket 5 decided where this spec left a number open. Nothing here changes a decision above.

- **The falls' list** is `brick_store::BrickStore::fall_feet(camera, profile)` over the pure `gather_fall_feet`. Of the resident level 0 water entries with the fall flag it keeps one foot a fall (`fall_clusters`: from the lowest up, a brick is a foot unless one already taken is within `FALL_FOOT_SPACING_M` 10 m of it across and no more than `FALL_FOOT_RISE_M` 48 m below it; the store keeps the answer until its fall bricks change), at the brick's foot (the bottom centre of its box along the radial down, in Voxels in the Planet's frame). It takes those within `FALLS_NEAR_M` 256 m of the camera, sorts them nearest first with ties broken by the brick's coordinate, and keeps `falls_limit(profile)`: `FALLS_FLOOR` 8 on the low-end profile (`Profile::is_low_end`, 4 threads) and `FALLS_CEILING` 24 otherwise (`MAX_FALLS`, the uniform's cap). Any gathering order gives the identical list (tests in `crates/brick-store/src/water.rs`: floor, ceiling, nearest order, coordinate tie-break, near cutoff, reversed/rotated entries and store fill order).
- **The mist** is `mist_ext` in `clouds.wgsl`: a light, low Gaussian puff at each foot, summed over the list (sigma 2.8 m horizontal, 2.5 m height, extinction 0.3 per metre, bounded by a 7 m sphere), its wisps drifting with `frame.water_wind.xyz * frame.water.x` (the water time and the wind the water reads). `march_core` intersects the ray with each foot's bounding sphere, sorts and merges the spans, marches each with `march_mist` (0.5 m target steps, at most 128) and composites them with the cloud layers in ray order. `march_mist` calls the one `cloud_light` with `// lighting: Clouds`; `ext_lit` adds the mist so the light march and the shadow map's fill see it, while `ext_at`/`ext_soft` (the cloud densities and the density cache's fill) stay cloud-only. The sky table stays cloud-only too. The cloud uniform carries the feet (`falls`, 24 `vec4`, 384 bytes; `cfg.w` is the count). The cloud march's pixel jitter and history stay as they were.
- **The pass.** The client hands the list to the renderer on every frame (the real-time loop, the flythrough, the tour and water bench's `place`, the look-dev sheets and the offline showcase). `Tracer::set_falls` converts the Voxels to metres from the Planet's centre. `note_clouds` runs the pass when `(!weather.is_clear() || !falls.is_empty()) && ground_level > 0`: under a clear sky with no fall near it never prepares the pass and holds no cloud bytes, and the frame is bit-for-bit the clear sky. Under a clear sky with a fall near it is the mist-only pass: no cloud layers, no shadow map, no density cache, the sky pass writes the clear table (the flag bit 17, and `sky_clouded` stays false), its history key is `None` and its time is the water time (so a scrub restarts the history). Under a Weather override the mist is added to the cloud pass. The timing pass is still `clouds`, recorded on both profiles in `tests/clouds.rs` (`the_mist_only_pass_is_recorded_on_both_profiles`), alongside tests that a clear sky with no fall runs no pass, a fall adds mist (20,199 of 36,864 pixels differ at 256 x 144 on the floor, max 12), and the mist holds at a held water time and moves with the water time and the wind.
- **ADR 0005:** the `cloud_light` call in `march_mist` carries the `// lighting: Clouds` marker; the Clouds row notes the mist and stays "primary only" until #342, and the Volumetrics row's note records the mist as built and Primary only with the clouds. The lighting check passes.
- **Costs** are in `docs/perf/resource-audit.md` ("Mist at the foot of falls"). The 4090 measurements (mist at both tiers, the `passes[clouds]` times with and without a fall, and a tour sheet showing mist while the Reference accumulates) are not available from this environment and are listed as open.

## As built in #487 (clouds and water retuned to the new light)

What #487 changed under the clear sky of [`look.md`](look.md). Where it differs from the sections above, this one holds.

- **D is `#062f45` again** (linear `[0.0018, 0.0284, 0.0595]`), the Material's colour and `WATER_D_DEEP`. #386 had lifted it for the old sepia sky.
- **Calmer shallows and leans.** D's shallow is `#27848c` (was `#2ea7ae`), and the sea, rivers, lakes and falls lean a fifth of the way (`WATER_LEAN`, was a third) from D toward A and C. So the sea's and a river's falloff is 4.0 m with foam 0.52 and transparency 0.64, and a lake's and a fall's 4.4 m, 0.5 and 0.66.
- **The glint is the sun's:** scale 1.0 for every body (`WATER_D_GLINT`, `WATER_A_GLINT`, `WATER_C_GLINT`). The ripples are as they were.
- **A sharper sky for the mirror on strong machines.** `WaterTier::mirror_sky` is the size of the table a water mirror's sky is read from, by `cloud_cache::MachineClass`: the floor (the low end, or no ray queries) reads the views' own 64 × 32 table and makes nothing; a mid machine has 256 × 64 and a big one (12 threads and 24 GiB free) 512 × 128. The larger table goes all the way round in azimuth from the sun (the views' table is mirrored about it), so a reflected cloud is on the side the real one is. `sky_mirror_pass` (`clouds.wgsl`) fills it in the `cloud_sky` pass of every frame that draws clouds, one march a texel; without clouds (a clear Weather, the Reference) both views read the views' table (`reflected_sky`, `sky.wgsl`). No clouds are marched per water pixel. The Reference has no clouds, so it reads the clear 64 × 32 table, as before.
- **Not re-recorded:** the water and cloud goldens, and the 4090's FLIP gate (`water_open`, `water_shore`), are owed to the final run.

## Tall falls and far spray (#370, #371 fix round, owner 2026-12-28)

What this round changed. Where it differs from the sections above, this one holds.

- **Wanted:** a tall fall comes down as one joined white stream from lip to foot, as wide as the river at the lip, in a narrow rock channel; never a staircase of scallops or a braid of threads. Close, small falls keep their look.
- **Why tall falls broke up.** Three causes. The drainage routing gives one river for each line of world-map texels down a uniform steep face, about 38 m apart and joining on the diagonal: a net of threads. The eased level profile (u²) with a round end cap held each texel's end level out over the next steep reach: a pool disc at every texel, seen as rows of arcs. And a river's head could sit on a cliff with nothing running into it: a strip of water that starts partway up.
- **The routes** (`rivers/falls.rs`, derived from the map, not stored and not hashed). A reach that falls more than `FALL_SLOPE` 0.6 from texel to receiver is steep, and two or more steep reaches in a row are a tall fall. A river on a tall fall goes sideways into the lowest of those beside it, up to `JOIN_STEPS` 4 texels, so one stream runs down. A river that nothing then runs into is not drawn, and neither is a head on a cliff (`CLIFF_SLOPE` 0.9) with the sea or a lake a few texels on.
- **The channel.** A tall reach falls evenly (its level is straight in the distance along it, not eased), its end does not hold a level out over the next reach, its walls are at least `CHUTE_WALL` 1.5 and it is `CHUTE_DEEPER` 0.4 m deeper than a river of its width. A tall reach and the reaches before and after it do not hold each other's beds up. The rock beside the channel is as it was.
- **No gaps.** A test walks each column of 61 tall reaches of the client's seed from lip to foot: no dry column and none with rock showing between it and the next, the same at 1, 4 and all threads.
- **The spray from afar.** The generator lists the great falls (`WorldMap::great_falls`: each run of steep reaches that drops `GREAT_FALL_DROP_M` 12 m or more, at its foot), made once on the loading thread. `fall_feet` merges it with the resident brick feet: great falls within `great_falls_near_m` (1536 m; 512 m on the low-end profile), brick feet within 256 m as before, a brick foot inside a listed great fall's mist left to it, nearest first with ties by coordinate, cut to `falls_limit`. Each foot has its own mist size: 0.7 × the river's width (2.8 to 14 m) across and 0.12 × the drop (2.5 to 16 m) high, thinner the wider it is. With no fall near and a clear sky the pass still does not run.
- **Pinned tests and generator version.** The version is not changed here; the train that lands this gives it one.

## The look reference board

The owner judges the look by eye against a board. The style targets (owner, 2026-12-10):

- turquoise shallows into deep teal;
- crisp white foam lines;
- glinting sun highlights;
- a colour that sits with the clear sky of [`look.md`](look.md) (2026-12-22; the board was picked under the older hazy pastel sky).

**The board is #374** (owner, 2026-12-11). It is the water counterpart of the cloud board (#319). It is one private claude.ai page in two halves:

- **Outside stills:** 12 to 20, from Sea of Thieves, Breath of the Wild and Tears of the Kingdom, Genshin Impact, Teardown, John Lin's voxel engine, the Elements engine, Ghibli backgrounds, and real Caribbean or alpine shallows. Each is credited with its title and source link. They cover each body at least once, and each light where a source has it.
- **In-engine variants:** an HTML and WebGL prototype, like #319's. It ray-marches a stand-in river, lake shore, sea shore and fall, with mist at the fall's foot, under our sky's colours. Each body is shown at golden hour, at sunset and at night, from eye height and from about 50 m: about 24 cells. Each cell shows four variants:
  - A: the targets taken literally;
  - B: softer and more pastel;
  - C: more saturated, tropical turquoise;
  - D: deeper, cooler teal, with less glint.

  Sliders set the shallow and deep tints, the falloff depth, the foam's width and the glints' strength.
- **Picking:** each still and each cell has a pick or reject toggle and a note box, kept in the page's shared store. The owner picks one variant, or mixes them per part, and records the slider values settled on. The orchestrator reads the picks back.

**The outside stills stay off the repo** (owner, 2026-12-11), because the repo is public. The repo gets only their titles, links and the owner's notes. Our own renders and the prototype go on a throwaway branch, `prototype/water-board`, that never merges, as #319's did.

**No ticket waits for the board** (owner, 2026-12-11). Ticket 2 (#368) builds now and sets its starting numbers from the five targets above. A look pass after 3b retunes the tints, the foam and the glints to the owner's picks. A second PR, after the picks, fills in this section with the references picked and the owner's notes.

## The build tickets (owner, 2026-12-10)

Six tickets, in this order: 1, 3a, 2, 3b, 4, 5 (3a moves before 2 because it creates `WaterTier`). The owner approved five; the review split the third in two (orchestrator, 2026-12-10), and the orchestrator notes the split when filing. The drafts are in the PR that records this spec. Each carries `AGENTS.md`'s whole-machine check and a cost note, and merges on green CI. Each changes shaders, GPU uploads or what is drawn, so each is `needs-benchmark` (recorded, not gated). Tickets 1 and 3a are also `needs-stream-bench`: ticket 1 for the scene's memory, and ticket 3a because what the loader makes and the scene draws changes.

- **1, water data:** the per-brick flow, the fall marker and the water time. Merged (#366, in #373, 2026-12-11).
- **3a, beds within reach are drawn:** the reach query in the generator, the loader and the selection, with no shading change, and `WaterTier` with D. It follows ticket 1. In review (#367, PR #377).
- **2, the moving surface:** river flow, sea and lake waves, shore foam. The motion shows through the Fresnel reflection of the sky from the sky tables and the sun's glints, on every machine: the floor's reflection, so that the animated normals are seen before ticket 3b. It follows 1 and 3a, whose `WaterTier` it extends.
- **3b, see-through, depth tint and reflections,** with the tiers: the straight-on ray, the tint, and the traced mirror ray at the ceiling, in the `water` pass. In review (#369).
- **4, falls:** curtains and streaks.
- **5, mist** at the foot of falls.

**The curtains are in ticket 4, not ticket 1** (decided in this spec, 2026-12-10). A curtain changes brick content, so it bumps `GENERATOR_VERSION` and remakes the terrain goldens. In ticket 4:

- Ticket 1 changes no Voxel. It can merge quickly with only its own hash pinned, and its memory and determinism numbers measure the side table alone.
- The curtain is judged with the streaks that make it read as a fall. A curtain landing in ticket 1 would stand as a frozen wall of water for several tickets.
- The junction ledges are the same geometry #334 reshapes (generator 23 caps the junction water walls at about 0.5 m and takes the higher channel's surface where they overlap, so the water steps down with the ground at a fall; a junction the cap lets go dry is a fall). Ticket 4 comes after #334, so the curtain is drawn on the final ledge and the goldens are remade once.
- Ticket 1 still writes the fall marker for the drops that exist today, which ticket 4 extends to the curtain's bricks.

## Open in the build

None of these blocks the build. Each is for the ticket named, or the owner.

- ~~The side table's bytes per brick and the total memory~~ (ticket 1, built: 4 bytes an entry, `docs/perf/resource-audit.md` has the measured totals).
- **Speeds** (ticket 2): the scroll rate in metres a second, the flow map's cycle and the detail's tile size. (Ticket 1 built the river's speed curve and P = 4096 s.)
- **The waves** (ticket 2): the bank's layers and their whole numbers k, the counts per tier, the wind-to-weight curve, the frame the layers' directions are fixed in, and the fetch's formula (the 5 × 5 share, or a lake's size stored with the world map, which would change the map).
- **Foam** (ticket 2): its width and pulse, the Voxels its test reads, and the measured cost of its Material reads.
- **Far foam** (owner, 2026-12-10: a follow-up, not a build ticket): foam beyond about 30 m, for example a shore band from the world map.
- **Sea ice and coarse mixed water** (ticket 3b): the polar sea's ice edge (above) and a coarse brick of rock and water are never "clear water", so a bed brick next to only such bricks is not unburied and stays sealed, as the rule is written. Once 3b makes water see-through they would show as holes in the bed at the ice's edge and at a coast or a lake shore at the coarse levels. 3b decided (see "As built in ticket 3b"): not built, a follow-up; the ray reads an unlisted brick as water, so it is deep colour, not a hole.
- **Coarse bed beside mixed water** (ticket 3b, as above): a coarse brick of rock and water is never "clear water", so a coarse bed brick next to one is not unburied and stays sealed, which follows the rule as written. Once 3b makes water see-through it would show as a hole in the bed at a coast or a lake shore at the coarse levels. Decided in 3b as above: a follow-up.
- **The reach** (ticket 3a): the tier is read once, at the build (a restart changes it); a runtime change that re-selects is open. The measured cost of the beds drawn to D is in the 3a section of `docs/perf/resource-audit.md`.
- ~~The see-through~~ (ticket 3b, built: `1 - smoothstep`, and a turquoise to deep teal tint, retuned by the look pass).
- **The Reference's water** (ticket 2): splitting at F or choosing by F, and the Sobol dimensions it uses.
- **The TAAU and moving glints** (tickets 2 and 3b): whether water pixels need a lighter history to avoid smearing.
- ~~**Falls**~~ (ticket 4, built: `LEDGE` 2.0 m, `STEEP` 0.3, `CURTAIN` 2 Voxels; see "As built in ticket 4"). **Still open:** how a fall that lands in the sea ends.
- ~~**Mist**~~ (ticket 5, built: sigma 2.8 m, height 2.5 m, extinction 0.3/m, bound 7 m; the falls' list floor 8 and ceiling 24; see "As built in ticket 5"). **Still open:** the 4090's costs and sheet.
- **Per-tier costs** of the straight-on ray, the mirror ray, the wave layers and the mist, at the floor and the ceiling (tickets 2 to 5).
- **Middle tiers** between the floor and the ceiling, and a player's cap (orchestrator, 2026-12-10: room is left, none built).
- **The look board's picks** (owner, #374), and the look pass after 3b that tunes to them.

## Decided with the owner (2026-12-10, on #363)

1. **Scope:** the look of moving water for a showcase, not a fluid simulation. No Voxel moves. Fluids stay M4 and #172.
2. **River flow:** per-brick flow. One flow vector per water brick, direction from `Texel::flow` and the channel's Hermite tangent, speed from drainage and slope. It is uploaded with the brick as a small side table, is deterministic, and works on both tracers.
3. **See-through:** shallow, in the Primary view, to a depth from `machine::profile()`: 2 m on the floor, 8 m on the 4090. The colour fades to opaque by depth. The deep sea stays sealed, and the tint hides it. Refraction, transparent shadows and unsealing stay in M1b-2.
4. **Reflections:** one traced reflection ray per water pixel on ray-query machines (banks, trees, the sky). Sky only on the floor. Clouds in reflections, at both tiers, wait for #336 (see 12; merged in #372, 2026-12-11).
5. **Falls:** a voxel curtain down each drop, marked in the side table, streaked downward by the shader, with a light mist at the foot that reuses the clouds' volume code.
6. **Waves:** animated normals in shading only, scaled by the Weather wind. Lakes are calmer by fetch. Shore foam comes from a neighbour test.
7. **Style:** stylised clear. Turquoise shallows into deep teal, crisp white foam lines, glinting highlights, saturated but soft.
8. **Perf:** recorded, not gated. The hard floors hold (no holes, no stalls or out-of-memory, determinism, a graceful low end, the scene under 704 MiB), as does the whole-machine rule.
9. **Tickets:** five, in the order data, moving surface, see-through and reflections, falls, mist. The review split the third into 3a and 3b (see "The build tickets").
10. **The look board:** no references yet. The spec holds the targets and a placeholder.

The owner's answers to the review of this spec's PR (2026-12-10):

11. **The reach is the tier's D:** water stops burying the bed to the see-through depth, 2 m on the low end and 8 m on the 4090, not a fixed 8 m. Tests, the stepped streaming run and goldens pin the tier.
12. **Clouds in reflections wait for #336,** which was in progress then (merged in #372, 2026-12-11). Ticket 3b marches no clouds.
13. **Shore foam is near only for the showcase,** within about 30 m. Far foam (for example a shore band from the world map) is a follow-up, listed as open, not a build ticket.
14. **Cliff-coast river mouths stay a steep gorge marked as a fall.**
15. **The look board stays a placeholder** until the owner names references.

The orchestrator's decisions on the review's other questions (2026-12-10):

16. **Water enters ADR 0005 as its own "approximate, shared model" row,** as the Sky row's non-physical tint is (the precedent, corrected on the re-check of 2026-12-10), with a dated note on the "must enter as exact" wording.
17. **"Scaled to the machine" is met for now by a floor and a ceiling** with no tiers between them, as `CloudTier` is, leaving room for middle tiers.

The owner's decisions on the look board (2026-12-11, on #374). They replace 10 and 15:

18. **The board is #374:** one private claude.ai page with 12 to 20 outside stills and an in-engine prototype of four variants (A to D) over the four bodies, three lights and two heights, with a pick or reject toggle and a note on each (see "The look reference board").
19. **The outside stills stay off the repo,** which is public. The repo gets titles, links and the owner's notes. Our renders and the prototype go on `prototype/water-board`, which never merges.
20. **The build does not wait for the board.** Ticket 2 (#368) builds now and sets its starting numbers from the five targets. A look pass after 3b retunes the tints, the foam and the glints to the owner's picks.
