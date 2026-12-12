# Clouds are a shared model that both views read

Status: accepted, 2026-12-02 (#322, on the clouds and Weather wayfinder map #316). Amended 2026-12-03 (the cost spike's measurements, #323), and 2026-12-04 (the scaling, #324, and the owner's decision on #326 that Clouds are "primary only" in ADR 0005 until the Reference's clouds land).

A **Cloud** (`CONTEXT.md`) is a soft volume in the sky, part of the **Weather**. Its density is procedural, on the GPU, and shaped by the Weather fields. The Primary view marches it in a pass of its own. The Reference view integrates the same model without bias, and a cloud shadow map and the sky tables carry its light to the ground. The spec is `docs/clouds.md`.

We chose it because the two views must describe the same sky, and because every shipped renderer that does this well marches a density function with single scattering plus a cheap multiple-scattering stand-in, at a fraction of the resolution, with temporal reconstruction (#317). That costs 0.9 to 4 ms on a console, and 0.15 to 0.29 ms of cloud passes on the 4090 in the spike (#323). The Reference's contract (ADR 0005) is that it adds up the light of the Planet that Primary describes, without bias, so the cloud model has to be one that it can integrate without bias too.

- **The density is procedural, on the GPU, in the Nubis style.**
  - A height profile per regime, shaped by the Weather fields and eroded by tileable 3D noise.
  - A **camera-following grid cache** in clipmap levels (for example 8, 32 and 128 m) holds it for the light and shadow marches. Its size comes from `machine::profile()`.
  - **Motion is pseudomotion:** storms travel because the Weather fields move, and the noise detail drifts with the wind. The density has no time axis of its own.
- **"The same sky" means the Weather fields are bit-identical** on every client and in tests, with the determinism test at 1, 4 and all threads (ADR 0003). The GPU noise detail only has to look the same.
- **The Primary view** has its own compute pass between `shade` and `post`, at a fraction of the internal resolution set by the machine.
  - It marches from the camera to the G-buffer's hit distance, or to infinity for sky pixels, and composites as `L = L_cloud + T_cloud · L_surface`.
  - It has its own temporal history, reprojected with the cloud's transmittance-weighted front depth, never through the TAAU's surface history. The history is never turned off.
  - Haze is applied once, with `hazed`, at that front depth.
  - The denoiser never blurs clouds. The pass is the same on hardware RT and the compute fallback, because it reads textures and the G-buffer only.
- **The Reference view integrates the shared model without bias.**
  - Both views define a Cloud's light as single scattering plus N multiple-scattering octaves (Wrenninge), by one WGSL function that both kernels call. The Reference estimates it with delta tracking along camera segments and ratio tracking along key-light rays, with no deep paths, so the 256-event cap never applies. FLIP gates against this.
  - **Until the Reference's clouds land, Clouds are "primary only"** in ADR 0005's table (owner, 2026-12-04, on #326): the Primary's pass comes first, and the convergence gate runs under the clear-sky Weather override. The cloud cases join the convergence views as `primary-flip:VIEW` gates with the Reference's clouds. The cost gates apply from the first pass.
  - **A look-dev truth** (an uncapped path-traced medium mode) judges the model in the look-dev tour. It is not gated.
  - **Bounce rays** through low clouds and mist use ratio tracking. The spike found it affordable (about 1.4–2.3 ms a sample at one ray per hit), so the ledger fallback that #322 kept in reserve is not needed (#323).
  - **A coarse majorant grid** keeps null collisions down: one majorant for the layer gave 16–41 per camera ray against 0.2–0.7 real, worst 793 (#323).
  - **Weather time is held while the view is Still,** as the World clock is (#94, ADR 0005).
  - ADR 0005's table has a Clouds row, and its ledger has a Clouds row for what the shared model leaves.
- **Cloud shadows:** a **Beer shadow map** from the key light (the sun or the Moon, following `KEY_FADE`), storing front depth, mean extinction and maximum optical depth, in cascades that widen toward the horizon of the 320 km Planet. Both views read it. Its fill scrolls with the camera and is spread over frames on every machine (#324, from #323: the worst full fill was 0.44 ms on the 4090 and about 5 ms on a GTX 1650).
- **Sky light under clouds:** clouds are rendered over black into the sun-free sky table (Frostbite's recipe), so overcast days are soft and the Reference's sky sampling picks the clouds up with no new code. Each place is also dimmed by the cloud cover above it, read from the shadow map.
- **Orbit and Zoom:** the 3D march uses steps that grow with distance and skips the cloud layer below the horizon. Beyond a distance it fades into a **column-integrated impostor**: optical depth through the layer from the Weather fields, lit like cloud tops with the key light, with haze applied at its own front depth. It takes over from **16 km, moving down to 8 km** on a machine short of time (#323, #324); every distance from 8 km stayed within 0.004 of the dense march. Tests on the orbit path use a fixed exposure.
- **Scaling (#324):** the clouds take about 8% of the frame, adaptive. The **floor** is quarter resolution, one octave, no density cache and a 256² shadow map filled over frames, with no ray queries. The **ceiling** is up to full resolution, three octaves (not #322's second octave), the full cache, cascades, per-step transmittance and a ground-bounce term. They degrade in the order extras, octaves, resolution, cache levels, shadows. The player's setting is Auto with a cap. **As built (#337):** a controller steps along that order by the measured time of the cloud passes against 8% of the frame at the display's rate (a window of a second, hysteresis, a hold on a rung that did not fit); the floor is the whole ladder of the low-end class, and a pinned tier (tests, goldens, kept pictures) is never stepped (`docs/clouds.md`, "As built (slice 1c, #337)").

## Considered Options

- **Voxel clouds.** A Cloud is a separate sky layer, not Voxels and not Edits: nobody can dig a Cloud or stand on it. The owner ruled Voxel clouds out (2026-12-02), and solid land in the sky stays a Formation (ADR 0012). "Voxel" describes only how a density may be cached, as a coarse grid.
- **A full volumetric simulation.** No shipped game publishes a fluid simulation of its clouds (#318). A simulation has state, so it is not a function of the seed and the clock: saves would hold it, clients would drift apart, and the server would have to run it. Weather has no gameplay effect, so a simulation buys nothing the player can use. It is out of scope (#316).
- **A path-traced medium as the Reference's gate, under ADR 0005's path cap.** ADR 0005 caps a path at 256 events and holds the 1% bias rule with that cap. In a homogeneous slab with albedo 1, paths past the cap carry 4–9% of the light at optical depth 30 and 10–23% at 100 (#317 §3.4). The cap holds the rule at optical depth 10 or less, or at albedo 0.99 or less. A thick, bright Cloud is beyond both. Kept as the ungated look-dev truth.
- **Thin clouds only, under the cap:** the cap holds the 1% rule at optical depth 10 or less, but that limits the clouds' look to thin ones. #317 listed it beside the shared model and the look-dev truth, and #322 chose the shared model.
- **Stored density (Nubis³'s grid) as the source:** it stores 8 m cells (16.8 MB for 4 km × 4 km × 512 m), gives pseudomotion only, and spent 40% of its render time on lighting that a cache can hold (#317). A pure function of the seed and the World clock fits a procedural density, with a grid as a camera-following cache of it.
- **Clouds through the TAAU's surface history:** the TAAU reprojects with the surface's distance (#317), and a cloud's front is not there. The Primary keeps its own history, reprojected at the cloud's front depth.
- **A long direct march from orbit:** the spike found it buys nothing from orbit under the game's haze (#323). The march keeps a short range with its step capped at 300 m, and the impostor takes the far field.

## Consequences

- **A new pass costs frame time** on every machine, held by gates (the spike's 2560 × 1440 output, #323): a `clouds` pass of at most 2.0 ms mean at the ceiling in the cloud cases, the frame p99 of the cloud cases within the existing frame limit, and at most 0.25 ms of floor work under `--profile low-end` (about 3 ms on a GTX 1650, estimated). Slices that change shaders carry `needs-benchmark`. The FLIP gate with clouds on starts with the Reference's clouds (slice 4 of the build).
- **The Reference with clouds costs more per sample** (+1.3–3.5 ms on 6.6–8.9 ms for the surface in the spike) and converges at 1.4–1.75× the surface's error at the same rate.
- **The two views are only the same sky if they call the same cloud-light function.** A difference between the views in a Cloud's light is a bug, as any other difference under ADR 0005, and a test holds that both kernels call the one function.
- **Sky light under broken cloud is an approximation,** bounded by the ledger row in ADR 0005 that the build must test.
- **Goldens and tests set a Weather override** (a kind of cloud, a cover, a wind and a held time), and goldens pin a quality tier and a date, so that neither the adaptive quality nor the seeded Weather changes a hash. The seeded Weather has a determinism hash of its own.
- **The look is judged by the owner by eye** against the cloud board (#319). The spike's clouds read brown and murky and need tuning; that changes no cost.
- **The Primary's cloud pass reads the Weather fields as textures,** so the CPU's Weather (slice 3 of the build) and a Weather override feed it through the same interface.
