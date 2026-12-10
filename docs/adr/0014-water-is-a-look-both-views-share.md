# Water is a look both views share

Status: accepted, 2026-12-10 (#363, the owner's decisions of that day).

Water stays static Voxels of Material 27. Only its look moves, and both views draw that look from the same data and the same functions. Three changes to the renderer's contract carry it. The spec is `docs/water.md`.

We chose it because the owner wants rivers that flow, a sea that moves and falls that fall for the showcase, without a fluid simulation (Fluids stay M4 and #172). The Reference view must stay unbiased (ADR 0005), so every moving part has to be something the Reference can evaluate exactly.

- **A per-brick water side table, uploaded with bricks.**
  - The generator writes one small entry for each brick with river or lake water or a fall: a flow velocity on the tangent plane (direction from the channel's Hermite tangent, whose ends come from the world map's `Texel::flow`; speed from drainage and slope), a calm factor (a lake's fetch), and flags with a fall marker. The target is 4 bytes.
  - It is a pure function of the seed, the world map, the level and the brick's coordinate, the same at 1, 4 and all threads, with a pinned hash of its own (ADR 0003).
  - It is evicted with its brick and never saved. The sea has no entries, and a water face with none shades as the sea near sea level and as still water elsewhere, which keeps it inside the scene's 512 MiB.
  - Both backends reach a brick's entry already, so it works on hardware RT and on the compute walk.
  - Before this ADR a brick carried nothing besides its Voxels, and a hit nothing besides its Voxel and Material.
- **A water time, held with the Reference.**
  - Primary's and the Reference's frame uniform gain a water time: the shown World clock in seconds, wrapped on the CPU to a period that every animated layer divides.
  - It is held while the Reference view accumulates a Still view, by the gate that holds the shown sky (#94), and catches up in one step when the view moves.
  - Animation is a pure function of the water time, the position and the side table, so the Reference sees the same water on every sample, and goldens pin a time and a tier.
- **Water partly see-through in the Primary view, with the deep sea still sealed.**
  - At a water surface both views evaluate one model:
    - a Fresnel mirror reflection about an animated normal;
    - and, for the rest, an albedo that mixes the bed's (found by one straight-on ray, no refraction) with a depth tint, by a falloff that is 1 at the surface and 0 at the see-through depth D.
  - D is 2 m on the low-end floor and 8 m at the ceiling, from `machine::profile()` as `CloudTier` is.
  - The bed takes the light that reaches the surface, so nothing new travels under the water. Shadow and bounce rays still meet water as a surface.
  - The Reference traces the same straight-on ray and uses the same functions, so the see-through needs no row in the bias ledger: it is part of the shared model. ADR 0005's table gains a "Water" row, "approximate, shared model", when the first water shading lands. The mirror reflection is exact: an escaping mirror ray reads the sky with the sun disc, and the reflected segment is hazed in both views.
  - Water deeper than 8 m under its surface stays solid to the generator's proofs and the renderer's burial test, so the deep sea is still neither made nor drawn (ADR 0007). Shallower water no longer buries the bed beside it, so the bed within 8 m is drawn. The reach is 8 m on every machine, so what is drawn does not depend on the tier.
- **The falls' mist rides the clouds' march**, and so follows ADR 0013's path through ADR 0005 (owner, 2026-12-10). It is "primary only" until the Reference's clouds land (#342), then "approximate, shared model" with them.

## Considered Options

- **A fluid simulation, or Voxels that move.** Rejected by the owner (2026-12-10): it is M4's work, has state that saves and clients would have to share, and changes the brick store and both tracers.
- **Flow read from the world map on the GPU.** The map's texel is 245 m and a river is 5 to 113 m wide. The tangent lives in the carved spline, which only the generator has.
- **A flow vector per Voxel.** 512 times the side table for a direction that turns over tens of metres.
- **A screen-space flow or velocity buffer.** It needs a history and has seams at the screen's edge, and the Reference has nothing like it.
- **See-through with the bed lit by its own rays under the water.** It needs a shadow ray and GI at the bed. With water opaque to shadow rays the bed would be dark, and making water clear to them is M1b-2's transparent shadows. Lighting the bed with the light at the surface costs one short ray and keeps the denoiser's signals as they are.
- **A ledger row for straight-through see-through.** Not needed, because the Reference traces the same path.
- **Opening the whole sea to the renderer.** It would draw every all-water brick and the deep floor, far over the 512 MiB floor. The tint hides the depth where the bed stops being drawn.

## Consequences

- **The scene grows:** river, lake and fall entries (ticket 1), and the beds within 8 m of a water surface (ticket 3). Both are measured on the full-size real-time paths against the 512 MiB floor.
- **New rays:** one straight-on ray a water pixel at both tiers (at most 2 m on the floor), and one mirror ray at the ceiling, in a timed `water` pass. Their cost is recorded, not gated (owner, 2026-12-10, "visuals first, guardrails").
- **The curtain changes brick content.** It bumps `GENERATOR_VERSION` and remakes the terrain goldens, in the falls ticket.
- **The Material table's `ior` and `transparency` get their first readers.** M1b-2's glass and full water transport (refraction, transparent shadows, the view from under water) build on this model and replace parts of it.
- **The mist needs the cloud pass to run when a fall is near,** even under a clear sky.
