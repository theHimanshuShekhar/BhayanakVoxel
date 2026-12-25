# Water is a look both views share

Status: accepted, 2026-12-10 (#363, the owner's decisions of that day, and the owner's answers to the review of its PR the same day). Amended 2026-12-22 ([ADR 0017](0017-real-light-and-a-grade-for-the-mood.md)): the Sky row's non-physical tint, named below as the precedent for the Water row, is retired. Water's shared look stands on its own, and the sun's glint goes to its real strength.

Water stays static Voxels of Material 27. Only its look moves, and both views draw that look from the same data and the same functions. Four changes to the renderer's contract carry it (the first four below), and the falls' mist follows the clouds' path (the fifth). The spec is `docs/water.md`.

We chose it because the owner wants rivers that flow, a sea that moves and falls that fall for the showcase, without a fluid simulation (Fluids stay M4 and #172). The Reference view must stay unbiased (ADR 0005), so every moving part has to be something the Reference can evaluate exactly.

- **A sparse per-brick water side table, uploaded with bricks.**
  - The generator writes one small entry for each brick with river or lake water or a fall: a flow velocity on the tangent plane (direction from the channel's Hermite tangent, whose ends come from the world map's `Texel::flow`; speed from drainage and slope), a calm factor (a lake's fetch), and flags with a fall marker. The target is 4 bytes.
  - It is a pure function of the seed, the world map, the level and the brick's coordinate, the same at 1, 4 and all threads, with a pinned hash of its own (ADR 0003).
  - It is evicted with its brick and never saved. Only those bricks have entries. The sea has none, and a water face with none shades as the sea near sea level and as still water elsewhere, which keeps it inside the scene's 512 MiB.
  - Both backends reach a brick's entry already, so it works on hardware RT and on the compute walk.
  - Before this ADR a brick carried nothing besides its Voxels, and a hit nothing besides its Voxel and Material.
- **A water time, held with the Reference.**
  - Primary's and the Reference's frame uniform gain a water time: the shown World clock in seconds, wrapped on the CPU to a period P.
  - Every animated layer is one of a fixed bank, with a fixed direction and a temporal frequency of 2πk/P. The wind only weights the layers, so neither the wrap nor a change of wind makes a phase jump. The detail reads the hit's whole-number Voxel modulo its tile, not the f32 position.
  - It is held while the Reference view accumulates a Still view, by the gate that holds the shown sky (#94), and catches up in one step when the view moves.
  - Animation is a pure function of the water time, the Voxel and the side table, so the Reference sees the same water on every sample, and goldens pin a time and a tier.
- **Water partly see-through in the Primary view, with the deep sea still sealed.**
  - At a water surface both views evaluate one model:
    - a Fresnel mirror reflection about an animated normal;
    - and, for the rest, an albedo that mixes the bed's (found by one straight-on ray, no refraction) with a depth tint, by a falloff that is 1 at the surface and 0 at the see-through depth D.
  - D is 2 m on the low-end floor and 8 m at the ceiling, from `machine::profile()` as `CloudTier` is. There are no tiers between them yet.
  - The bed takes the light that reaches the surface, so nothing new travels under the water. Shadow and bounce rays still meet water as a surface.
  - The Reference traces the same straight-on ray and uses the same functions. ADR 0005 gains a "Water" row, "approximate, shared model", as the Sky row's non-physical tint is, when the first water shading lands. The mirror reflection is exact. Its departures are recorded in ADR 0005: the first-hit rule for the animated normal and foam, the hazed mirror segment, and an escaping mirror ray that reads the sky with the sun disc, whose lobe the sun's and the sky's next-event samples leave out.
  - Clouds show in reflections only through the sky table, once #336 puts them there. No cloud is marched along a mirror ray.
- **The bed drawn to D, by a new query beside the sea proof.**
  - The bed is drawn to the tier's D (owner, 2026-12-10), as deep as the straight-on ray reads. Water deeper than D under its surface stays solid to the generator's proofs and the renderer's burial test, so the deep sea is still neither made nor drawn (ADR 0007).
  - `Planet::solid_below` keeps its sea proof, because a false there means "unknown, so generate", and the loader would make every all-water brick to the reach across the resident sea. A separate query, "clear water within reach", is read by both `children_to_generate` and the renderer's burial test: such a neighbour does not bury a bed brick beside it, though water bricks still bury one another. What is made stays what the source proves: the sea's all-water bricks stay unmade where they are today, and lake and river water keeps being made, so it reads as water to every reader of the store. In a streaming store an unmade brick reads as air unless proven solid (`unheld_is_made`), so leaving lake water unmade would turn it to air for `voxel_at` and Edits. Teaching the store the new query instead would change that rule for every reader and make the query a second proof of solidity, which buries the bed again.
  - What is drawn depends on the tier, so the stepped streaming run, its hash, the selection tests and the goldens pin one.
- **The falls' mist rides the clouds' march**, and so follows ADR 0013's path through ADR 0005 (owner, 2026-12-10). It is "primary only" until the Reference's clouds land (#342), then "approximate, shared model" with them.

## Considered Options

- **A fluid simulation, or Voxels that move.** Rejected by the owner (2026-12-10): it is M4's work, has state that saves and clients would have to share, and changes the brick store and both tracers.
- **Flow read from the world map on the GPU.** The map's texel is 245 m and a river is 5 to 113 m wide. The tangent lives in the carved spline, which only the generator has.
- **A flow vector per Voxel.** 512 times the side table for a direction that turns over tens of metres.
- **A screen-space flow or velocity buffer.** It needs a history and has seams at the screen's edge, and the Reference has nothing like it.
- **Wave layers whose speed and direction follow the wind.** The phase jumps when the wind changes, and the wrap at P shows. A fixed bank weighted by the wind has neither.
- **See-through with the bed lit by its own rays under the water.** It needs a shadow ray and GI at the bed. With water opaque to shadow rays the bed would be dark, and making water clear to them is M1b-2's transparent shadows. Lighting the bed with the light at the surface costs one short ray and keeps the denoiser's signals as they are.
- **Leaving lake and river water under the surface unmade, and teaching `unheld_is_made` the reach query so it reads as water.** It changes what "not held" means for every reader of the store, and the query would bury the bed again through `is_full_known`. Lake and river water is made today, so keeping it costs nothing new.
- **Un-proving sea bricks within the reach in `Planet::solid_below`.** A false there means "generate", so the loader would make and hold every all-water brick to the reach under the whole resident sea.
- **A reach fixed at 8 m on every machine.** It kept the drawn scene the same on every machine, but drew beds the low end never shows. The owner chose the tier's D (2026-12-10), and runs pin a tier.
- **Opening the whole sea to the renderer.** It would draw every all-water brick and the deep floor, far over the 512 MiB floor. The tint hides the depth where the bed stops being drawn.

## Consequences

- **The scene grows:** river, lake and fall entries (ticket 1), and the beds within D of a water surface (ticket 3a). Both are measured on the full-size real-time paths against the 512 MiB floor, and ticket 3a records the low end's spawn ring.
- **New rays:** one straight-on ray a water pixel at both tiers (at most 2 m on the floor), and one mirror ray at the ceiling, in a timed `water` pass (ticket 3b). Their cost is recorded, not gated (owner, 2026-12-10, "visuals first, guardrails").
- **Shore foam reads Materials,** which the smooth normal's window does not, so it costs a palette read a Voxel. It is drawn within about 30 m only (owner, 2026-12-10).
- **The curtain changes brick content.** It bumps `GENERATOR_VERSION` and remakes the terrain goldens, in the falls ticket.
- **The Material table's `ior` and `transparency` get their first readers.** M1b-2's glass and full water transport (refraction, transparent shadows, the view from under water) build on this model and replace parts of it.
- **The mist needs the cloud pass to run when a fall is near,** even under a clear sky.
- **Sea Plants stand in the water** (decided 2026-12-23, #501; built with #531 and #532). The water look treats their Voxels as under water, and the shore foam skips them. See [`docs/plants.md`](../plants.md), section 8.
