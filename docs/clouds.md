# Clouds and Weather spec: soft clouds you can fly through, and the sky's changing conditions

This is where the wayfinder map "Clouds and Weather" ([#316](https://github.com/theHimanshuShekhar/BhayanakVoxel/issues/316)) ends. It gathers the owner's decisions from #316's children into one buildable spec. The rendering decision is also [ADR 0013](adr/0013-clouds-are-a-shared-model-both-views-read.md). The ordered build slices are in "The build slices" below. It changes only by PR.

- **Vocabulary:** [`CONTEXT.md`](../CONTEXT.md). Weather, Cloud, Weather system, Weather map, Climate grid, Season, Year and Weather override are defined there (#326), and the World clock and Climate entries changed with them. "World" and "map" are on the Avoid list: this spec says Planet, and "world map" only for the 245 m texel map.
- **Architecture decisions:** ADR 0003 (determinism), ADR 0005 (the Reference view's contract, which has a Clouds row in its features table and in its ledger), ADR 0008 (the 320 km Planet and its world map), ADR 0015 (the 100 km home Planet and the 50–200 km radii, #397) and ADR 0013 (clouds).
- **Whole-machine rules:** `AGENTS.md`, "Use the whole machine" (#264), and [`perf/resource-audit.md`](perf/resource-audit.md).
- **Where each decision came from:** every number below names its ticket. Where a later ticket changed an earlier one, the later one wins, and "Where the tickets disagree" lists those places. The research is in [`clouds-rendering`](research/clouds-rendering.md) (#317) and [`weather-from-climate`](research/weather-from-climate.md) (#318). The cloud board (#319) and the cost spike (#323) live on throwaway branches that never merge: `prototype/cloud-board` (3a9e6c0) and `spike/clouds-323` (3789ac9, draft PR #327).

## Summary

The Planet gets a sky that changes: soft, lit Clouds you can fly through, rain, snow, storms, fog, and Seasons. All of it is a pure function of the seed and the World clock, so every client sees the same sky at the same moment and saves store nothing.

- **What it is** (owner, 2026-12-02). A Cloud is a separate sky layer, not Voxels and not Edits. Weather is look and feel only: cover and kinds, rain and snow falling, storms, lightning, fog and mist, wind in the Plants, and wet and seasonal shading. It has no gameplay effect and never changes a Voxel.
- **The look** (#319). Soft, lit volumes in the style of Horizon's Nubis and the Elements reveal. Four regimes: puffy white cumulus, a low deck with cirrus, sparse towers with anvils, and a sea of clouds in the valleys. About 40% cover over the Planet. The layers are lower than Earth's: cumulus 0.6–1.8 km, towers to 6.5 km.
- **The model** (#320, #321). A Climate weather map, plus travelling Weather systems hashed from a space-time lattice, on the CPU, from a Climate grid baked when the world map is built (at most 2 km a cell: 1.23 km at the 100 km home radius). The Climate picks the regime, the Landform adds modifiers, and the Biome adds biases and mist as data.
- **Seasons** (#320). A Year of 16 days of the World clock with a 23° axial tilt, half Earth's swing. Seasons change Weather and ground shading only. Biomes and Voxels never change.
- **The rendering** (#322, #323, ADR 0013). Procedural density on the GPU with a camera-following grid cache. The Primary view has its own cloud pass and history. The Reference integrates the same model without bias. A cascaded Beer shadow map and a local dimming of the sky light carry the clouds' light to the ground. An orbit stand-in takes over from 16 km down to 8 km.
- **The cost** (#324). About 8% of the frame, adaptive, between a floor (quarter resolution, one octave, no cache) and a ceiling (up to full resolution, three octaves, the full cache, cascades). The cloud passes took 0.15–0.29 ms at quarter resolution on the 4090 in the spike.
- **The sun** (#329). One time of day for the whole Planet, but the sun's path is tilted by the latitude of the point under the camera, at every height, and the date (owner, 2026-12-04, on #326).
- **The ground** (#325). Streaks and flakes near the camera, shafts in the cloud pass far away, lightning, a deterministic wetness field, snow cover and autumn colour as shading, and one Weather wind for the clouds and the Plants.
- **The build** (#331). Slices 1, 2 and 3a are built. The rest (#341 to #347) starts when the first of the three lanes after the showcase is free ([`spec.md`](spec.md), "Order after the showcase"). The Sound of Weather (#348) comes with sound, after #674, #675 and #676.

## What a Cloud and Weather are

- **A Cloud** is a soft volume of droplets or ice in the sky, part of the Weather. It is not made of Voxels. Nobody can dig a Cloud or stand on one. Solid land in the sky stays a Formation (a sky island, ADR 0012).
- **"Voxel" describes how a Cloud's density may be stored**: a coarse 3D grid, as a cache. Clouds do not look blocky.
- **Weather** is the sky's changing conditions at a place and moment: its Clouds, rain or snow, fog and wind. It is set by the seed, the Climate and the World clock. The Climate is the yearly average that chooses the Biome; the Weather is what is happening now.
- **What Weather covers**: the look and the feel only.
  - Cloud cover and kinds, rain and snow falling, storms and lightning, fog and mist, wind in the Plants, and wet and seasonal shading of the ground.
  - Its sound (see "The Sound of Weather").
- **What Weather never does** (out of scope, owner, 2026-12-02): gameplay effects (visibility, cold, footing), anything that changes Voxels (snow piling up, rain feeding Fluids, lightning fires), and a server-run weather simulation.

## The Weather model (#320)

### Structure

- **A base weather map** is worked out from the Climate at each place:
  - **cover** from moisture;
  - **the regime** (cumulus, deck, tower, sea of clouds) from temperature, moisture and Landform;
  - **slowly drifting noise**, advected by the band wind and blended in two phases so that its offset stays bounded.
- **Weather systems** travel on top, hashed from a space-time lattice, as in Worley noise with time as an axis. A front arrives, rains and clears. A Weather system is one travelling front, low or storm cell that arrives, lives and leaves.
- **No saved state.** Everything is a pure function of the seed and the World clock. The integer hash uses salts distinct from the terrain's, so a terrain change never re-rolls the sky.

### Size and time

The home Planet is 628 km around (2,011 km before #397; scaled with the radius), and an Earth cyclone is 1,000–3,000 km, so the systems are shrunk (#318, #320). The 30-minute day is 48× Earth's, so the time is compressed too.

| System | Speed-up | Size | Life |
|---|---|---|---|
| Fronts and lows | 48× | about 50–150 km at 320 km (16–47 km at home, shrunk by the radius ratio); rain bands at least a few km wide | an Earth front of 3–5 days lasts 90–150 minutes at 48× (#318); it crosses a place in about an hour (#320) |
| Storm cells | about 8× | their real 5–10 km | about 5–8 minutes |

- **Sun-driven Weather** (afternoon cumulus, dawn fog) follows the time of day, so it compresses for free.
- **A changed day length** rescales the Weather's timing, as it does the sun.

### How often

- **Cover:** about 40% averaged over the Planet (#319). Broken clouds, with the sky and the sun mostly visible. Fully clear and overcast days both happen.
- **Rain or snow** falls:
  - about 10% of the time at temperate, moist places;
  - 20–30% in the wet tropics and on windward ranges;
  - almost never in deserts and rain shadows.

### The World clock's date (#320)

- The World clock gains a **whole-day count**: an integer plus the day's fraction, never one float. Setting the time of day keeps the day. The server holds it from M2.
- **The date** is the day count's place in the Year. The **Year is 16 days of the World clock**, which is 8 real hours at the default day length. It has four Seasons of 4 days each, so a Season lasts 2 real hours.
- **The Year is counted from the spring equinox of the Spawn's hemisphere** (owner, 2026-12-04, on #326, and 2026-12-05 on #339): spring is days 0–3, summer 4–7, autumn 8–11 and winter 12–15, with the two hemispheres opposite. A southern Spawn's day 0 is the north's autumn equinox.
- **A new Planet starts in late spring** at the Spawn: **day 3 after the spring equinox** (owner, 2026-12-04, on #326). That is the start date and the date that look-dev and goldens pin.

### Seasons (#320)

- **The tilt** is Earth-like, about 23°. The sun's path changes, the hemispheres have opposite seasons, the tropics get wet and dry seasons as the rain band follows the sun, and there is polar day and night.
- **What a Season changes:** Weather and ground shading. Storm rates, temperature, rain or snow and the snowline move. Snow cover and autumn leaf colour show as shading on the ground and Plants, **never as Voxels**.
- **The swing is about half Earth's:** the tropics ±1 °C, mid-latitudes ±5–8 °C, the poles ±10 °C, and larger inland than on coasts.
- **The Climate is the yearly average** and still picks each Biome once, so **Biomes and Voxels never change** (`docs/terrain.md`, "Climate").
- **Look-dev and goldens pin a date** as well as a time of day: late spring, day 3, at golden hour (#329, owner 2026-12-04).

### The Climate grid and the weather map (#320, #321)

- **Source:** a **Climate grid baked when the world map is built** (each cell at most 2 km). Per cell it holds:
  - temperature, moisture and elevation;
  - the Landform family and the Biome;
  - the **moisture arriving on the band wind before rain-out**, and the **uplift** (#321).
  The arriving moisture fixes the risk in #318 §8: the stored moisture is what is left after rain-out, so a wet windward range could read as dry.
- **Size:** about 1.6 MB, sized from the machine with a floor.
- **Evaluation:** on the **CPU**, into a weather map around the camera, spread over the machine's threads. The clouds, rain, fog, wet shading and audio all read the same values. Orbit reads a coarse version for the whole Planet.
- **Fields exposed:** cover, regime weights, precipitation amount and kind, the wind vector, fog density, and storm strength (for lightning).

### Determinism

- **ADR 0003 applies.** The fields use only the operations that `docs/terrain.md` lists ("Noise toolkit" and "Determinism and the whole machine"): `+ - * /`, `sqrt`, `abs`, comparisons, conversions and the integer hash, with `wrapping_*` in hash and salt arithmetic, and no transcendentals or `mul_add`.
- **The tests:**
  - the Climate grid is the same at 1, 4 and all threads;
  - the Weather at the same place and time is the same however it was evaluated (at 1, 4 and all threads, and per place or as a weather map);
  - the seeded Weather has a determinism hash of its own, so a change to the Weather model changes that hash and not every golden (#328).
- **Parallel, never serial** (`AGENTS.md`): the Climate grid and the weather map are cut into fixed pieces with `machine::par_fill`, `par_pieces`, `par_map` or `par_chunks`, and threads come from `machine::threads()` and `bulk_threads()`.

### As built (slice 3a, #340)

- **The Climate grid** (`crates/planet-gen/src/world_map/climate_grid.rs`). Baked at the end of the world map's build (`BuildTimes::climate_grid`) and rebaked in parallel on a cache load, never stored in the cache file (the map format stays `BVXWMAP7`; the map's content hash is unchanged). A cell is 8 bytes: temperature, moisture, arriving moisture before rain-out, uplift, elevation and the Landform family and Biome, averaged from the world-map texels the cell covers (temperature, moisture and elevation are means; the family and Biome are majorities). The wind pass (`world_map/climate.rs`) keeps the arriving relative humidity and the along-wind rise as side outputs of the same sweep, so the grid has them for a windward range. **The extent is one fixed power-of-two cell count for a Planet's radius, the same on every machine** (each cell at most 2 km): 128 cells a face at the 100 km home radius (98 304 cells, 768 KiB, 1.23 km cells), 256 at 320 km (393 216 cells, 3.0 MiB), and 32 a face on the 40 km test Planet. Every client sees the same sky for the same Planet: the ticket's floor and ceiling for the grid's extent gave way to that shared-sky rule, and the machine's floor and ceiling are the weather maps' resolution and refresh rate in `WeatherPlan`.
- **The Weather** (`crates/planet-gen/src/weather.rs`). `WeatherTime` is the World clock's whole day count and day fraction; its seconds are at the default 30-minute day, so a changed day length rescales the Weather's pace as it does the sun's. The base map's cover, regime weights, rain, fog and wind follow the Climate cell (temperature, moisture, arriving moisture, uplift and Landform), with gradient noise under Weather salts advected by the band wind in two phases (a triangle-weighted pair half a phase apart, so the offset stays bounded; each phase takes a fresh seed for each cycle, so the base clouds do not repeat every hour). The wind bands are the Climate's (`TRADE_WINDS_END` and `WESTERLIES_END`), scaled with the Planet's radius through `Weather::with_band_scale` (`Weather::from_map` takes the Climate's `Scaling::climate`). Travelling systems are a space-time lattice hashed under Weather salts distinct from the terrain's: fronts and lows 50-150 km across on the 320 km Planet (scaled with the radius), living 90-150 minutes at 48x, and storm cells 5-10 km across, living 5-8 minutes. Each system has its own birth time within its slot and the current and previous slots are checked, so the share of the Planet under weather is steady rather than born and dying in unison. The exposed fields are cover, the four regime weights, precipitation amount and kind (rain above 2 °C, sleet 0-2 °C, snow below 0 °C; none below 0.05), the wind vector, fog density and storm strength.
- **The maps and their plans** (`WeatherPlan`): the camera map is a 128 km square on the tangent plane (scaled with the Planet's radius), side 32, 64 or 128 cells for the floor, default and big machine, refreshed every 0.5, 0.25 or 0.1 s; the coarse Planet map is the cube-sphere at 32, 64 or 128 cells a face, refreshed more slowly at 2, 1 or 0.5 s. Both are filled in fixed pieces of 64 cells with `machine::par_chunks`, so the map is the same at 1, 4 and all threads, and the same sample however it is evaluated (per place, in a camera map or in the Planet map).
- **The interface to the cloud pass.** `render::Weather::seeded` and `WeatherOverride::from_seeded` take a `WeatherSample` and its `WeatherTime` into the same `WeatherOverride` values the debug keys and goldens set (the dominant regime, cover, wind and time); the pass does not know where they came from. That is why `render` depends on `planet-gen` (the CPU-only Weather sample types; the server does not depend on `render`).
- **Determinism.** The Climate grid is one fixed grid, the same at 1, 4 and all threads and under the low-end, default and ceiling profiles; the Weather is the same at a place and time however evaluated and at 1, 4 and all threads; and `golden_weather_hash` pins the seeded Weather's own determinism hash over a fixed grid, places and times.
- **Still for slice 3b:** Landform modifiers (cap clouds, lenticular lines, valley/coast/canyon fog, plateau shadows), the sea's own rules (beyond the subtropical ocean deck proxy), Biome bias and mist columns, the 5 km blends and Seasons; the base Weather here has the Landform's part in the regime and fog weights and the coldest places already snow.
- **Follow-ups:** wire the seeded Weather into the window's default (the debug override stays); the camera and Planet maps are CPU arrays until the cloud pass reads a texture of them; the Weather's constants are the first pass and wait on look-dev; the subtropical ocean proxy still uses the home latitude ratios and can follow #425's scale. (#425 passed its Climate `band_scale` through `Weather::from_map` and merged `climate::Grid::build`'s signature.)

## Weather by Climate, Landform and Biome (#321)

All three inputs are in the first build (the owner chose this over adding Biome flavour later). The Climate sets the base, the Landform adds modifiers, and the Biome adds flavour as data.

### Climate to regime

| Climate | Regime |
|---|---|
| Hot and wet | cumulus that grows into towers in the afternoon |
| Temperate and moist | cumulus on fair days, decks when a front passes |
| Cold | low decks and snow |
| Hot and dry | mostly clear, cirrus only |
| Cold subtropical ocean downwind of land | stratocumulus decks and sea fog |
| Moist valleys at dawn | a sea of clouds |

The Climate has no cold-current field, so "cold subtropical ocean" is the subtropical ocean (about 15–35°) downwind of land along the band wind. This is a proxy (#321).

### The regimes and their altitudes (#319, #320)

| Regime | Altitude | Seen when |
|---|---|---|
| A. Cumulus | 0.6–1.8 km | the default, fair sky |
| B. Deck (stratocumulus), with cirrus | deck 0.45–1.1 km; cirrus about 5 km | overcast, when a front passes |
| C. Towers with anvils | up to 6.5 km | storms and the tropics |
| D. Sea of clouds | below 0.9 km | dawn, valleys, cold coasts |

The Weather picks the regime per place. The ranges reach into the cumulus and stand above the decks and the sea of clouds, which reads the altitudes as above sea level.

### Rain and snow

- **Rain or snow is set by the ground temperature**: the Climate, its lapse rate and the Season.
  - Snow falls below 0 °C. Wet snow or sleet falls from 0 to 2 °C.
  - So one cloud can snow on the peaks and rain in the valley.
- **Lightning strikes only where rain falls.**
- **Windward cloud:** windward slopes are cloudy and wet, from the arriving moisture and the uplift, and lee sides get clear gaps, which agrees with the rain shadows.

### Landform modifiers

| Landform | Modifier |
|---|---|
| Range | cap clouds on windward crests; lenticular lines downwind when the air is stable |
| Valley | dawn fog that becomes a sea of clouds |
| Coast | sea fog and onshore stratus |
| Canyon | morning mist that burns off (owner's addition) |
| Plateau | fast cloud shadows sweeping across it (owner's addition) |
| Plains | nothing extra |

Volcanic land (group B) can add an ash plume later, as data.

### The sea

The sea's Weather follows the Climate, like the land:

- warm seas: cumulus and towers, with weak daily swings;
- temperate seas: fronts and decks;
- polar and frozen seas: low decks, snow and ice fog.

### Biome columns in `biomes.toml`

`biomes.toml` is planned in `docs/terrain.md` ("Data files") and was made by the terrain build (#293). The Weather's columns are not in it yet: slice 3b (#341) adds them. They are biases and mist, with no overrides.

- **A row can set:**
  - regime biases (multipliers on the Climate's regime weights);
  - a scale on how often it rains;
  - ground mist or haze, with a density and a tint.
- **No forced weather:** an empty column means pure Climate.
- **First data, for look-dev to tune:**
  - Wetlands: mist;
  - Desert dunes: dust haze;
  - Frozen sea and Frozen coast: ice fog;
  - Jungle and Jungle mountains: a tower bias;
  - Glacial peaks: a snow bias.

### Blending and Seasons

- **About 5 km** across Biome and Landform borders, read from the Climate grid and smoothed, so the sky never steps, from the ground or from orbit.
- **Seasons move all of it:** the tropical rain band follows the sun, and winters bring more decks and snow.

## Rendering (#322, #323, #324; ADR 0013)

### The density

- **Procedural, on the GPU, in the Nubis style:** a height profile per regime, shaped by the Weather fields and eroded by tileable 3D noise.
- **A camera-following density grid** caches it for the light and shadow marches, in clipmap levels (for example 8, 32 and 128 m). Its size comes from `machine::profile()`. The spike's cache was one level of 192 × 192 × 64 cells of 16 m, rebuilt on a move over 512 m or every 240 frames.
- **Motion:** storms travel because the Weather fields move, and the noise detail drifts with the wind. This "pseudomotion" is enough. The density has no time axis of its own.
- **"The same sky":** the Weather fields are bit-identical on every client and in tests. The GPU noise detail only has to look the same, since Weather has no gameplay effect.
- **The light** of a Cloud is single scattering plus N multiple-scattering octaves (Wrenninge), which both views define. The spike's starting values were a = 0.45, b = 0.62, c = 0.5, with 1 to 4 octaves, an extinction of 0.02 per metre and a light march of up to 8 steps. They are starting points for the build to tune to the board (see "The look").

### The Primary view

- **Its own compute pass** between `shade` and `post`, at a fraction of the internal resolution set by the machine.
  - It marches the cloud layer from the camera to the G-buffer's hit distance, or to infinity for sky pixels, so terrain reaches into clouds correctly.
  - It composites as `L = L_cloud + T_cloud · L_surface`.
  - Each block's pixel is jittered by a Bayer pattern, so a still camera integrates all of them (the spike's method).
- **Its own temporal history,** reprojected with the cloud's transmittance-weighted front depth, never through the TAAU's surface history. The history is never turned off. In the spike it stayed valid inside a cloud.
- **Haze** is applied once, with `hazed`, at that front depth. The orbit stand-in applies it at its own front depth (#323).
- **The denoiser never blurs clouds.** The pass runs after `shade`, so the denoiser never sees it.
- **Hardware RT and the compute fallback:** the pass is the same on both, because it only reads textures and the G-buffer.

### The Reference view

- **The gate is the shared model, integrated without bias.**
  - Both views call one WGSL cloud-light function (single scattering plus the octaves), and a test holds that both kernels call it, as `primary_and_the_reference_take_their_colours_from_the_one_function` does for colours.
  - The Reference uses delta tracking along camera segments, and ratio tracking along key-light rays, with no deep paths. This sidesteps the failure of ADR 0005's 256-event cap on thick cloud (ADR 0013, "Considered Options").
  - FLIP gates against it, **from slice 4**.
- **Clouds are "primary only" until then** (owner, 2026-12-04, on #326). ADR 0005 is amended in this PR: its Clouds row is "primary only" from the Primary's cloud pass (slice 1a) until the Reference's clouds land (slice 4). Until then the convergence phase's FLIP gate runs under the clear-sky Weather override, and the cloud views are not FLIP-gated. The cost gates apply from the first pass. Slice 4 switches the row to "approximate, shared model" and adds the cloud cases to the convergence views as `primary-flip:VIEW` gates.
- **The look-dev truth (ungated):** an uncapped path-traced medium mode, used in the look-dev tour to judge the model.
- **Bounce rays** through low clouds and mist are tracked with ratio tracking. The spike found it affordable, so no ledger fallback is needed (#323). The existing "no haze on bounce rays" row is not reused.
- **A coarse majorant grid** keeps the null collisions down. The spike used one majorant for the whole layer and counted 16–41 null collisions per camera ray against 0.2–0.7 real ones, worst 793, so the grid is worth building.
- **Weather time is held while the view is Still**, like the World clock, and the wind-driven noise reads the shown time. The Planet already freezes this way (#94).
- **The "Clouds" row** is already in ADR 0005's table ("primary only"). The shader's `// lighting: Clouds` markers land in the same PR as the Primary's pass (slice 1a).

### Cloud shadows and sky light

- **A Beer shadow map** from the key light (the sun or the Moon, following `KEY_FADE`). It stores front depth, mean extinction and maximum optical depth, in **cascades** that widen toward the horizon of the Planet (sized at 320 km, scaled with the radius since #397). Both views read it, and plateaus get their sweeping shadows (#321).
- **Its fill scrolls with the camera and is spread over frames on every machine,** never filled at once (#324). The worst full fill was 0.44 ms on the 4090 and about 5 ms on a GTX 1650 (estimated).
- **Sky light under clouds:**
  - Clouds are rendered **over black into the sun-free sky table** (Frostbite's recipe). Overcast days are soft, and the Reference's sky sampling picks the clouds up with no new code.
  - **Local dimming:** each place is dimmed by the cloud cover above it, read from the shadow map, so the ground under a cloud is darker than in a gap.
  - **A ledger row** in ADR 0005 bounds what is left (see ADR 0013, "Consequences").

#### As built (slice 1b, #336)

- **The map** (`crates/render/src/cloud_shadow.rs`, `shaders/cloud_shadow.wgsl`, `shadow_fill` in `clouds.wgsl`). A plane across the key light through the Planet's centre; each texel is the line along the light, and stores the front `dot(p, light)` of the first cloud, the mean extinction from there to the last and the maximum optical depth. A place's depth is `min(max_od, mean * max(front - depth, 0))`, which is exact for the nearest cloud and a bound for the rest (a mean over a line with gaps). Texels are four f32 (16 bytes), two generations of every cascade, one array layer a cascade.
- **Plan from the machine.** `ShadowPlan::FLOOR` is 256² of one cascade (a 24 km square, 94 m texels, 12 km half side); the ceiling is 512² of three cascades (half sides 3, 12 and 48 km, finest texel 11.7 m). `ShadowPlan::for_machine` gives the floor to the low-end profile and to a machine with no ray queries (the adapter's answer, as the tier's), two cascades on a machine under 12 threads or 24 GiB, three above. `with_measured` spreads a generation over `ceil(fill_ms / 0.1)` frames, never under 4 or over 64: the fill is held to about 0.1 ms a frame. The measure is a running mean of the last frames' `cloud_shadow` pass scaled to a whole generation, and the frames change only when it asks for two more or fewer. A tier that a test or golden pinned does not adapt (8 frames).
- **Never filled at once, and not by the frame that reads it.** A generation is filled over its frames in row chunks into one slot while the other is read; it is read from the frame after its last row and re-centred on the camera, snapped to its own texel grid, so a still camera has no shimmer and a moving one scrolls a generation at a time. A new regime, a new plan size or a clear Weather starts over.
- **The apply: the key light after the denoiser, the sky's light once, at its source.** The spike applied the shadow before the denoiser; here `shade_pass` multiplies the denoised sun weight by the light that gets through (`exp(-od)`, four texels blended, cascades blended at their edges), and the radiance cache's feed (`gi_trace`) and the sun's landing in `gi_sun` take the same. A cloud's shadow is no noise, so the denoiser never sees it and cannot smear its edge (`tests/clouds.rs`, `the_denoiser_does_not_smear_a_cloud_shadows_edge`, with its golden). **The sky's dimming (`cloud_sky_dim`) is not applied to the bounce light as a whole**: the light a bounce gathers is the emitters', the sun's bounce and the sky's together, and only the last is the clouds' to take. It is taken where a bounce ray escapes to the sky table, by the dim at the place that gathers it (`gi_gather` at the pixel's, `gi_fill` at a landing's), and nowhere else, so an emitter or the sun's bounce is not dimmed and the cache's cells hold light that was dimmed once (`a_room_lit_by_a_lamp_is_as_bright_under_an_overcast_sky_as_with_no_cloud_shadows`). It reaches the denoiser as part of the gathered light, a soft change over many texels, not an edge. **A place with the Planet between it and the key light has (1, 0)**: the fill stores the clouds on the light's side of the plane through the Planet's centre only, so on a night with no Moon (the key light falls back to the sun, below the horizon) the map holds the far hemisphere's clouds for it, which are nothing to it (`cloud_light_is_behind_planet`, `light_is_behind_planet`; `clouds_on_the_far_side_of_the_planet_do_not_dim_a_place_in_the_night`). With no map bound the factor is exactly (1, 0) and the frame is bit for bit what it was.
- **Clouds over black.** `sky_clouds_pass` marches the 64 x 32 sun-free table's directions (two mirrored azimuths a texel, averaged: the table is of the azimuth from the sun) and writes `clouds + transmittance * clear` into the table the views read; the cloud march's own ambient reads the atmosphere's separate clear copy (`ground_sky_clear`), so the clouds' light never feeds back into itself. The sky's sampling distribution is made again from the result. A frame that draws no clouds (the Reference's, a clear Weather) writes the clear table back first, so the Reference is bit for bit what it was.
- **Cost accounting.** Three timed passes: `clouds` (the march, as before), `cloud_shadow` (the fill, reported as `shadow fill ms` in `clouds.cases[].shadow_fill`) and `cloud_sky`. `passes[clouds]` in the bench is their sum frame by frame, and is the gated number. The apply is a few instructions inside the `shade` and `gi` passes and is not a pass of its own (see the audit's follow-up).
- **Look constants** (for slice 1d's eye): the sky's light loses at most `SKY_DIM` = 0.5 under a thick cloud, with `1 - exp(-0.35 od)` towards it. Measured on lavapipe with GI on (the window's), the open ground under a sea of cloud (od 14) has 0.53 of the light of the ground in a gap (0.909 against 1.703): the key light is gone and the sky's is cut by `SKY_DIM`.

### Orbit and Zoom

- **The 3D march** uses steps that grow with distance and skips the cloud layer below the horizon. The spike's steps were 12 m plus 0.016 × the distance, never over 300 m. On the 320 km Planet a limb ray crosses 36–72 km of the cloud layer (#317; the layer scales with the radius).
- **The stand-in:** beyond a distance, the march fades into a **column-integrated impostor**. Its optical depth through the layer comes from the Weather fields, lit like cloud tops with the key light. The cloud layer sits inside the limb glow.
- **Where it sits:** it takes over from **16 km, moving down to 8 km** when the machine is short of time (#324, #331). Every distance from 8 km stayed within 0.004 mean absolute error of the dense march at the six keyframes, and the 8 km stand-in cut the cloud passes by 34% on the default profile and 60% on the low-end (#323). Zoom crosses the fade smoothly.
- **Tests on the orbit path** use a fixed exposure and no bloom, because auto-exposure adapts over seconds and made each configuration inherit the last one's exposure in the spike (#323, #324).

### The look (#319, #323)

- **The art direction is [`look.md`](look.md)** (2026-12-22): the clouds take their light, haze, Camera exposure and Grade from there. **Built** ([Clouds and water retuned to the new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/487), "As built (#487)"):
  - **White at noon** with blue-grey shade, **gold at sunset**, **violet at night**. The gold and the violet come from the Grade and the low sun, never from a tint on the cloud.
  - The cumulus shapes, the cover, the darker bases and the absence of dark hollows (#452) stay.
  - The shading made for the old peach sky is gone: the 2.1× sun boost (`CLOUD_DIRECT`), the shade tints (`CLOUD_SHADE`, `PUFF_SHADE`) and the wash toward grey. If the clouds then look dull, their own scattering is corrected, never the sun.
- **The board's two notes** (#319): the night is darker, with the violet kept; and the cloud bases are darker, for more contrast under the lit tops, as in the Elements reveal.
- **The spike's clouds read brown and murky (tuned in 1d, #338),** and broken cumulus looked like overcast, because the haze and the ambient term flatten it. The board is bright. Tuning to the board was slice 1d. It does not change any cost.
- **The cumulus regime's 1d target is Ghibli-style puffy cumulus** (owner, 2026-12-11: "Love the look of ghibli style clouds in planetsmith"; `INSPIRATION.md`). Bright white bodies, crisp billowy cauliflower tops and soft shading. The other regimes keep their spec (the deck with cirrus, the towers with anvils, the sea of clouds). It is a target for the owner's eye, with no automatic gate (#328).
- **The owner judges the look by eye** on the look-dev contact sheet, next to the board's images. There is no automatic look gate (#328).

### As built (#487)

The cloud's light under the new clear sky (`cloud_light`, `shaders/clouds.wgsl`). Where it differs from slice 1d's light above, this one holds.

- **No sun boost and no tints.** The key's single scattering is the sun's (the moon keeps the puffs' 1.22 lift). The sky's light on a cloud is the sun-free table's own colour, by day and by night, with no cooling and no wash toward grey. `CLOUD_DIRECT`, `CLOUD_SHADE` and `PUFF_SHADE` are removed.
- **The puffs' own scattering is stronger in daylight.** Without the boost a cumulus was grey at noon (a lit side about 0.39 of the key, under half of a white wall). Each octave of a puff now carries as much light as the first (`PUFF_OCTAVE_SHARE` 1.0, was 0.62), about 0.60 of the key, and each later octave keeps more of the extinction (`PUFF_OCTAVE_EXTINCTION` 0.6, was 0.45), so the shade stays a shade. A tier with one or two octaves takes the rest of the three as isotropic ones, so a low-end machine's puffs are as white. Decks, cirrus, the sea and the moon's light are as before. The value is for your eye (#487).
- **Kept:** the phase function, `ISOTROPIC` (0.4), the octave count of each tier, the darker bases, the puffs' more contrasted day ambient, the ground bounce, and every shape, cover and cost of the march.
- **Reflected clouds** on strong machines are read from a larger sky table of the water mirror's own, filled by `sky_mirror_pass` in the `cloud_sky` pass (`water.md` "As built in #487").
- **Violet at night** comes with the night look (#490).

## The sun and the sky (#329)

The sky is drawn in each camera's own frame (`crates/render/src/daylight.rs`), so today the sun has no latitude: every place sees the same sun path from its own up.

- **One time of day for the whole Planet stays** until M8, when every Planet turns and the time of day depends on the place (2026-12-28, #612, [`solar.md`](solar.md)), so multiplayer stays simple and everyone shares dusk. The alternative, a spinning Planet with local time by longitude, was turned down: friends 500 km apart would see different times, and golden hour would hold at one longitude only.
- **The sun's path is tilted by the latitude and the date** (a 23° tilt and a 16-day Year). That gives a lower winter sun, polar day and night, and opposite seasons in the two hemispheres.
- **The latitude is that of the point under the camera, at every height, from the ground to orbit and during Zoom** (owner, 2026-12-04, on #326). #329 said that from orbit the light stays as it is today; the owner's rule replaces that, so there is no blend to design. Because the sun is one time of day, the point under the camera sets only the tilt.
- **The Moon** is the sun's antipode (the opposite declination, half a turn of the sky away, with today's 15° lead so it is up before sunset), and is always full. Polar nights are moonlit and the winter Moon is high.
- **The sky tables** follow the sun's direction as they do now. They are not rebuilt per date.
- **`DaySky` becomes a function of the time of day, the date and the latitude of the point under the camera.**
  - **Built (#339).** `DaySky::on(&fit, time_of_day, date, latitude)` in `crates/render/src/daylight.rs`; `DaySky::at(time)` stays as the sky with no place, which the goldens that name a time of day alone hold. `sim::WorldClock` has `day()` (a `u64`), `date()` (`day % 16`), `set_date` and `set_day`; a new clock starts at day 3 and running past midnight moves the day on.
  - **The model is the real geometry of a tilted axis** (owner, 2026-12-05, on #356: the first build's lean toward today's path is gone). The declination is 23° times the sine of the Year's phase, which is 0 at the start of day 0 (the equinox) and runs on through every day, so the sun never jumps at midnight or at the New Year. The hour angle is the time of day. The noon sun is `90° − |latitude − declination|` high, the days are as long as the geometry makes them (about 15.3 h and 8.7 h at 45° on the solstices), the hemispheres are truly opposite (the southern tropics have the south's seasons) and past the polar circle there is polar day and night. No lean, no 12-hour bend, no special latitude.
  - **Fitted to each Planet's Spawn** (owner, 2026-12-05). A `SkyFit` is a deterministic function of the Spawn's latitude, so of the seed: (1) the date counts from the Spawn hemisphere's spring equinox, so a southern Spawn's day 0 is the north's autumn equinox and a new Planet starts at day 3 of late spring wherever the Spawn is; (2) the pinned time is the Spawn's evening golden hour on that date, the sun 8° up on its way down in the evening; (3) the sky is turned about the zenith so that the sun is then at azimuth 110°, where the look-dev shots have always had it. The client and look-dev read the Spawn's latitude from the generator (`planet.spawn`), so a new Spawn (#296) needs no constant changed. At the real Spawn of the client's seed (36.3° S, as #293 left it), on day 3 at golden hour, the sun is within 1° of the pinned direction (az 110°, el 8°).
  - **The start is the morning golden hour, and it cannot also be today's morning mirror.** Today's morning mirror of the pinned golden hour is az −62.5°, el 8°, 172.5° of azimuth from the evening's. On day 3 real geometry has the sun's two golden hours about 223° of the compass apart (the sun rises north of east in the north, south of east in the south), so one turn of the sky fits one of them. The turn fits the evening, which the goldens and the owner's picks are of; the morning start is 8° up and rising but its azimuth is about 50° from the old morning mirror at the real Spawn. A clock that starts at the evening's golden hour instead is exact, at the cost of a sunset within minutes at the default pace.
  - **What is equal to today's.** The goldens that name a time of day alone use `DaySky::at` and do not move. Look-dev's day sheet pins day 3 and fits the sky to a Spawn at its latitude (the client's real Spawn by default), so its golden-hour sun is the pinned one.
  - **The latitude** is that of the point under the camera, `latitude_degrees(camera.position)`, at every height (the Planet's poles are on the world's ±y axis). The sky stays in the camera's own frame. The tilt is a function of the latitude alone, so there is no blend with height, and the sun is continuous over the poles, the equator, midnight and the New Year. Nothing here is parallel or machine-sized.
  - **Controls.** The debug panel has a date slider; `client lookdev --day` takes `--date N` and `--latitude DEG` (an error without `--day`) and defaults to day 3 at the latitude of the Spawn of the Planet it runs on. Look-dev pins the latitude for every shot.
- **Season shading** (snow cover, autumn leaves) reads the season from the Weather fields, which already carry it.
- **Look-dev and goldens pin late spring** (day 3) at golden hour. The pinned light holds at the Spawn's latitude, so the Spawn's sun direction at the pinned date and time is within 1° of today's and its goldens do not move.

## Weather on the ground (#325)

- **Rain and snow:**
  - **Near:** GPU streaks and flakes in a volume that follows the camera, slanted by the Weather's wind.
  - **Occlusion:** a **top-down height map of the scene around the camera** stops them under overhangs, roofs and in Caves. The same map tells the shading which surfaces face the open sky.
  - **Far:** **rain and snow shafts are drawn by the cloud pass** as precipitation density below the cloud base, so storms read from a distance and from orbit.
- **Lightning:**
  - frequent in-cloud flashes that light storm clouds from inside and briefly light the ground;
  - rare branching bolts to the ground, only where rain falls;
  - strikes are hashed from the Weather systems, so every player sees the same flash at the same moment;
  - nothing flashes while the Reference accumulates, because Weather time is held while Still.
- **Wetness, with no per-Voxel storage:**
  - each place's wetness comes from its recent rain, worked out from the Weather systems, so it is deterministic and the same for everyone;
  - surfaces facing the open sky go darker and glossier, and flat low ground gets puddles from a noise mask;
  - everything dries over a few real minutes after the rain stops, and the ground under overhangs stays dry.
- **Seasonal ground shading (shading only):**
  - **Snow cover** shows on surfaces facing the open sky where the ground is below 0 °C. Its strength follows the Season and recent snowfall, and it melts over about a day of the World clock once warm.
  - **Autumn colour:** foliage in temperate and boreal Biomes turns gold and red in autumn and back in spring. Evergreens and the tropics don't change.
- **Fog:**
  - Ground fog and mist (valley fog, sea fog, canyon mist, Biome mist) are a **low-lying regime in the same volume march as the clouds**, driven by the Weather's fog field and lit and shadowed like clouds, so fog sits in valleys with clear air above.
  - The atmosphere's haze density rises with humidity, giving one model, not two.
- **What each part is in ADR 0005's table** (review of #326; each row is written by the slice named):
  - **Lightning is a new light source** and gets its own row, written with slice 6d. Whether the Reference has it is that slice's decision, and it states it in the row.
  - **Wetness, snow cover and autumn colour are shared shading:** both views read the same functions of the same Weather fields (slice 6c).
  - **Near rain and snow** are either drawn in the Reference too, or excluded from the FLIP gate (slice 6b says which).
  - **Fog and mist in the cloud march** update the Volumetrics row (slice 6a).
- **One wind field:**
  - The Weather's wind vector drives the clouds' drift, the rain's slant and the mist's motion, and it is the wind field that the Plants' sway will read (direction and strength: storms bend trees harder, and calm dawns are still). **Plant sway is not built yet:** it is M1b-2 work (#152). The build here provides the Weather wind field and amends the records; M1b-2's sway ticket reads it.
  - **The vegetation wind clock becomes the shown World clock time:** it freezes with the Reference and steps fixed in the bench and goldens. This amends `docs/research/vegetation-wind.md`'s "client-only wind clock" decision and the matching line in `docs/spec.md`'s M1b-2.

## Scaling (#324)

The clouds follow `AGENTS.md`, "Use the whole machine": no fixed millisecond budget, quality that steps up and down, a floor that never fails and a ceiling that uses the big machine.

- **GPU time:** about **8% of the frame time** at the machine's target rate, about 1.3 ms at 60 fps. Quality steps up and down between the floor and the ceiling, driven by the measured time of the cloud passes.
- **The floor** (the low-end profile: GTX 1650 / RX 570 class, 4 GB, no ray queries):
  - quarter resolution;
  - one octave;
  - no density cache;
  - a **256² shadow map** whose fill is spread over several frames, so cloud shadows still cross the ground;
  - no secondary marches, and no ray queries.
  - That is about 2 ms on a 1650, estimated from shader throughput (the spike measured 0.13–0.18 ms of work on the 4090 under `--profile low-end`).
- **The ceiling** (the 4090):
  - up to **full internal resolution** when the share allows it;
  - three octaves;
  - the full set of density cache levels;
  - cascaded cloud shadows;
  - per-step atmospheric transmittance;
  - a ground-bounce term.
  - That is about 1–2 ms expected.
- **The order of degrading,** on a smaller machine or in a heavy scene:
  1. the extras (ground bounce, per-step transmittance);
  2. octaves, 3 → 1;
  3. resolution, full → half → quarter;
  4. the density cache's levels;
  5. the shadow map's size and cascades.

  The orbit stand-in moves closer, from 16 km to 8 km. The cloud's temporal history is never turned off.
- **The player's setting:** **Auto by default**, with a cap of Low, Medium, High or Auto. Quality changes over about a second with hysteresis, so it doesn't pump. Tests and goldens pin a tier, so the adaptation never changes a hash.

### As built (slice 1c, #337)

The code is `crates/render/src/cloud_control.rs` (the ladder, the controller and the cap, no GPU), `cloud_cache.rs` (the density cache's plan and schedule, no GPU), `clouds.rs` and `shaders/clouds.wgsl` (what the pass does at a tier), and the tracer's `cloud_tier()`.

- **The ladder.** The order of degrading is a list of tiers, floor first (`cloud_control::ladder`). From the machine's ceiling each step is one knob, in the spec's order: the per-step transmittance, the ground bounce, octaves 3 → 2 → 1, resolution full → half → quarter, the cache's levels (the fine ones first) down to none, the shadow map's cascades 3 → 1 and then 512² → 256². The march's steps follow the resolution (quarter 40 steps and 4 light steps; half or full 64 and 6), and the history is no rung: it is on at every tier. A big machine's ladder:

  | Rung | What it adds to the one below |
  |---|---|
  | 0, the floor | quarter resolution, one octave, no cache, the 256² map of one cascade |
  | 1 to 3 | the shadow map at 512², then a second and a third cascade |
  | 4 to 6 | the cache's levels: 128 m cells, then 32 m, then 8 m |
  | 7, 8 | half resolution, then the full internal resolution |
  | 9, 10 | the second octave, then the third |
  | 11, 12 | the ground bounce, then the per-step transmittance: the ceiling |

- **What the machine fixes.** `CloudTier::for_machine` gives the most the machine carries, and the controller steps below it. The shadow map's cascades are the machine's own (`ShadowPlan::for_machine`) and the cache has all its levels on every machine above the floor (`cloud_cache::MachineClass`: it is 6 MiB and a fill of a fraction of a millisecond spread over frames, which no machine with ray queries is short of, and what a weak GPU cannot afford is for the controller to take away); the resolution, octaves and extras are the controller's, since they depend on the GPU, which `machine::profile()` does not read (no video memory's figure yet):

  | Machine | Cache | Shadow map | Ladder | GPU memory of both |
  |---|---|---|---|---|
  | the floor: the low-end profile, no ray queries off, or an adapter with none | none | 256² × 1 | 1 rung: the floor alone | 2 MiB |
  | in between (under 12 threads or 24 GiB free: the dev PC with the 4090, 21 GiB free, is here) | 3 levels | 512² × 2 | 12 rungs | 6 + 16 MiB |
  | big (12 threads and 24 GiB or more) | 3 levels | 512² × 3 | 13 rungs | 6 + 24 MiB |

  The floor never fails, stalls or runs out of memory because it is the bottom: its ladder is one rung, so the controller has nowhere to go and nothing is added on the low end (`--profile low-end`, or a GTX 1650 / RX 570 class GPU) beyond the 1b floor; on it the `clouds` pass is 0.13 to 0.18 ms on the 4090 and about 2 ms estimated on a 1650.
- **The budget** is 8% of the frame at the machine's target rate (`budget_ms`): 1.33 ms at 60 frames a second, 0.56 ms at 144, held between 24 and 360 Hz. The target rate is the display's refresh rate, which the client reads from the window's monitor (60 where it does not say). The measure is **all of `passes[clouds]`**: `clouds`, `cloud_shadow`, `cloud_sky` and `cloud_cache` (the amortised refresh of the density cache joins the sum, as it did in the spike's). The device's timestamps are read as the profiler gives them, a frame or two late; a device that does not time its passes has nothing to measure, and the controller holds the Medium rung at most.
- **The controller steps by about a second, with hysteresis.** It takes the mean of a one-second window of the measure with the worst tenth thrown away, so a stall of the driver is not a load. Over 1.05 of the budget it goes **down** one rung, or up to four if it is far over (half a doubling of the budget a rung). Under 0.65 of the budget for two windows in a row it goes **up** one rung, or up to three if the room is wide (it expects the next rung to cost 1.3 times this one). Between the two it holds. A rung that was left for being over is **not tried again** for 8 s, and longer each time it fails again (16, 32, 64, then 120 s), so a scene whose next rung does not fit is not tried every few seconds. What it measures in the first quarter second after a change is thrown away (the history and the cache fill again). It **starts at the Medium rung** (half resolution, one octave) or at the cap's if that is lower, and climbs when the time says there is room: it does not start at the ceiling, where a slow machine would draw its first seconds over the budget and allocate the full resolution's images for them. A climb is **predicted by what a rung costs**: 1.3 times within a resolution but the pixels' ratio (4 times) at a change of it, a climb of several rungs stops short of a change of resolution, and a step is only taken if the prediction fits 0.85 of the budget (`cloud_control::growth`; a machine whose cost jumps 4 times at each resolution is over its budget for no window of five minutes). The constants are `cloud_control::{WINDOW_S, DOWN_ABOVE, UP_BELOW, UP_WINDOWS, MAX_DOWN, MAX_UP, RUNG_GROWTH, BACKOFF_FIRST_S, BACKOFF_MAX_S, SETTLE_S}`; the tests are `cloud_control::tests` (a synthetic machine whose cost is a function of the rung: the controller reaches the floor under a heavy load and the ceiling under a light one, holds under a long load, does not pump a cost that wobbles across the budget inside a second or afterwards, is not moved by a hitch, and tries a rung that does not fit less often each time).
- **The player's setting** is `cloud_quality` in `settings.toml` (`auto`, `low`, `medium` or `high`; the `O` key steps it and the window saves it). It is a cap on the controller's top rung: **Low** is the floor, **Medium** half resolution with one octave and the machine's cache and shadows, **High** the full resolution with two octaves and no extras, and **Auto**, the default, the machine's ceiling (three octaves and the extras). On a machine whose ladder is the floor alone the four are the floor.
- **The march's images are the machine's budget, by the view's size** (`clouds::march_image_bytes` and `march_image_budget`; `CloudTier::for_machine_at`). The march, the history and the composite are 56 bytes an internal pixel at the full resolution (196 MiB at 2560 × 1440, 442 MiB at 4K), 20 at half and 11 at quarter. The budget is a thirty-second of the video memory where the profile has it (`--video-memory-mib`, the low end's 4 GiB), held between 64 MiB and 1 GiB, and 256 MiB (an 8 GiB card's) where it does not: so a 4 GiB card has full resolution to 1080p, half at 1440p and quarter at 4K, a 16 GiB card has it at 4K, and the ceiling of the ladder is the coarsest resolution that fits, with its octaves, extras, cache and shadows. A view that changes size starts the controller again if that moves the ceiling. Since #646 the profile has a discrete card's own memory without a flag (`machine::Card`), and 256 MiB is what an integrated or software GPU gets.
- **What the caches hold clouds of.** The density cache, the shadow map and the history are of a Weather: the regime, the cover and the wind (the drift is `wind × time`), and a change of any of them, or a jump of the Weather's time of more than half a second (a scrub), drops them, and for the frames a generation takes the light march reads the density function. A generation is read **at the drift since its fill** (`drift_since`: the wind times the time since the mean of its fill, passed as `cl_shift`), so a gale does not lag the cache by 59 m. The drift moves the noise and not the layers, so only a place's direction is shifted and its height is its own (`cache_ext`, #492); a wind that points up or down also moves the noise up or down, which that read cannot follow, and the error grows with the generation's age. The shadow map is not shifted: its lag is the 64 frames of a generation, as in #336.
- **The density cache** (`cloud_cache.rs`): a grid of 64 × 64 × 32 cells in up to three clipmap levels, 128, 32 and 8 m a cell (8 km, 2 km and 512 m across), about the camera. A level holds the density function's extinction (the function without its detail) at its cells, in half floats; a place's horizontal coordinates are the gnomonic ones about the camera's direction from the Planet's centre, its vertical one its height over sea level, from a floor that follows the camera and never goes under the lowest cloud's base. The light march (`light_od`) and the shadow map's fill read the **finest level that holds a place with a cell to spare** and the density function elsewhere, so a place outside every level, a place on the floor (no cache) and a camera far from the clouds all work. The fill is the shadow map's: never at once, a few layers a frame into the generation that nothing reads, which is read from the frame after its last layer; a generation takes 8 frames, and follows the measured `cloud_cache` pass at 0.1 ms a frame (4 to 64 frames). A camera that no level reaches a cloud from (400 km up) fills nothing. Memory is 1 MiB a level a generation (6 MiB at three levels), well inside the scene's budget. **Measured** on the dev PC's GPU (`tests/clouds.rs`): the cache serves 62% of the march's light samples from inside a cumulus layer, and the shadow map filled through it has the optical depths of the one filled from the function to within 0.3%.
- **Octaves 1 to 3.** The octaves are the light's multiple scattering (`sun_scatter`) and the density's erosion: the third octave erodes at a quarter of the second's size. **Resolution up to full:** a block of 1 marches every pixel with the jitter of its own ray, and the history is blended a third a frame.
- **The extras.** The **ground bounce** (`ground_bounce`) is the ground's albedo (0.22) times the key light on the ground below and the horizon sky's, weakening with the height over the ground and towards the layer's top. The **per-step transmittance** takes the air's transmittance between the camera and each sample of the march (two `hazed` evaluations a sample, the light through and the air's own) in place of the one at the cloud's front, and then adds the air's own light in proportion to the cloud there is. Both are looks that slice 1d tunes; their cost is what the controller drops first.
- **Determinism (ADR 0003).** The controller's input is a GPU time, which is never the same twice, and its output is the tier of the **Primary view's cloud pass**: the world, the Weather's fields (CPU, bit-identical on every client) and the Reference view never see it, so no determinism hash and no golden of terrain, Weather or the Reference can move. **Tests and goldens pin a tier** (`Offscreen::set_cloud_tier`): a pinned tier never asks the controller anything and never feeds it, so it draws the same bytes whatever the machine's speed. `tests/clouds.rs` renders a pinned tier under a synthetic load that sends an unpinned one to the floor (and under every cap) and gets the same bytes, and the existing goldens (all at the floor) are unchanged. The look-dev tour, look-dev's contact sheets and the showcase's capture pin the machine's ceiling (`Offscreen::pin_cloud_tier_to_machine`), so a kept picture does not follow this run's timings; the bench's gated numbers are pinned at the ceiling too.
- **The orbit stand-in's distance** (16 km, moving down to 8 km as the machine runs short of time) is slice 5's: the controller does not move it.
- **The bench** (`client bench --clouds`) draws each case at the machine's ceiling, pinned (the gated run), and, where the machine has a ladder, also with the cache off, at quarter and at half resolution, and under the controller from its start (Medium) (`clouds.cases[].scaling`: `cache_gain`, `half_over_quarter`, and `auto`'s rung, budget, pass time and frame p99). Recorded, not gated beyond the existing gates and the controller's frame p99.

### As built (slice 1d, #338)

The look of the clouds, tuned by eye. It changes constants and the shape of the density, not the scaling: the ladder, the controller, the tiers and every budget of 1c are as they were, and no new budget is added. The files are `shaders/clouds.wgsl` (`layer_ext`, `weather`, `puff_bump`, `cloud_light`, `sun_scatter`, the march), `tests/clouds.rs` (`cover_is_the_share_of_the_ground_the_clouds_stand_over`, the goldens) and the look pictures' tool, `bins/client/src/bench/lookdev/cloud_pairs.rs`.

- **The pictures** (`client lookdev --out DIR --clouds [--look BEARING] [--shot NAME] [--compare BEFORE_DIR]`): the bench's cloud cases (`broken-cumulus`, `overcast`, `towers` from the ground; `inside`, `gap`, `peak` at altitude) and four more views (`cumulus-horizon`, `cumulus-below`, `cumulus-above`, `towers-above`), over the real Planet at the Spawn so there is land under the sky, at the machine's ceiling, the Weather's time held at 0, at golden hour, at noon and at night (the world clock's, with the moon). Run it before and after a change with `--compare` and `index.html` pairs them. The owner's judge is the eye; there is no gate.
- **Cover is the cover.** The weather field was stretched so hard that a cover of 0.42 clouded a tenth of a layer, and broken cumulus read as an empty sky. The field is now ranked (a smoothstep of its sum, `WEATHER_SPREAD` 2.10 for the one-octave noise field) and a cover has about that share of the ground under cloud (measured from above, over 192 places: cover 0 / 0.2 / 0.42 / 0.7 is 0 / 0.15 / 0.35 / 0.64 of the ground). The synoptic variation is a fifth either way and not 0.6 to 1.5 times. The field's value noise keeps one octave (4 cells a tile): the finer octaves were narrow ridges thinner than a cloud's billows, and their bumps became detached crumbs, holes, lone balls and thin fingers beside the large shapes instead of shaping them. `cover_of` adds 22% and 0.03 over the cover, since the erosion takes about a fifth of what is clouded.
- **Cumulus and towers are puffs.** The large-scale shape (the ranked weather field and the height profile) dominates the density, and the cumulus's weather field is sampled a little further out with height (0.45 of the height over the layer's base): the footprint varies in 3-D instead of extruding a 2-D contour as a vertical box with straight sides and a flat top. The two billow scales round and carve that body so its sides bulge out and in and its top is billowy: `puff_raw` reads the noise's **b** channel (two smooth Worley scales, 4 and 8 cells a tile; the 16- and 32-cell octaves of `g` and `a` are only 2 to 4 texels a cell and their grid showed as facets once the edge was crisp) at a period scaled to the cloud: `cell * 1.50` for the broad lobe and `cell * 0.34` for the finer cauliflower (the towers use `cell * 1.25` and `cell * 0.32`), amplitudes 1.8 and 1.5 for cumulus (1.15 and 0.68 for towers) times `size`. `size` is `mix(0.50, 1.0, smoothstep(0, 0.25, core_raw))` for cumulus and `0.30` for towers: a big cloud gets big billows, a small one little erosion, and there is a floor so a thin part still rounds. The billows' gain is asymmetric (the outward half `v * 0.50` normally; the cumulus gates its outward lobes by `smoothstep(0.03, 0.14, core_raw)` so a lobe cannot stand out as a lone ball or crumb): eroded bays round the body while the lobes stay bumps on it. The cauliflower's erosion saturates (round 10, #452): its cells are only 130 to 250 m across, and a deep bay of one cut a round pit, with a thin skin over it, inside a lit billow, which read as a dark hollow with an eye in it (`broken-cumulus-hero`, `cumulus-below-hero`). A shallow crease is cut as deep as it was (`v / (1 - v / FINE_BITE)` for the negative `v`, the slope 1 at 0), and a deep one stops short of `FINE_BITE` (0.5 of the edge value): the crisp, cauliflower silhouette stays and no pit goes deep enough to be a hole. (A first attempt cut the erosion to a quarter everywhere: no hollows, but the cauliflower was gone and the clouds read as smooth blobs.) A small edge floor (`-0.03` cumulus) suppresses tiny weather peaks, and cloud exists only where `core_raw > 0`, so no pieces float free. The base is a continuous soft `smoothstep` of height alone (zero at the base plane, no jump), and the march's density edge is crisp (`0.008` cumulus, `0.009` tower). For the cumulus `thr` is `0.03 + 0.35 hf + 1.32 hf³ + 0.66 hf⁴`: the linear term tapers the footprint from the base upward in a rounded shoulder instead of rising as a straight-sided cylinder, and the cubic and quartic close the top in a soft dome. For the towers the body narrows up the stem (`0.42 * (0.25 hf + 0.75 * smoothstep(0, 0.50, hf))`), flows out into an anvil just below the top (`0.22` over `smoothstep(0.66, 0.78)` down from `0.94`) and closes in a puffy crown (`1.65 * smoothstep(0.76, 0.99, hf)`), so each tower is one big column silhouette with rounded billows on its sides and top; their weather weights are `0.45, 0.45, 0.10` rather than the cumulus's `0.3, 0.4, 0.3` so the smallest weather scale's 1.4 km ridges do not extrude as the thin wavy ribbon fingers beside the towers. The puff's cauliflower is geometry now (the old near-surface edge-offset wisp is gone), so the edge search finds every lump and a puff no longer takes a second density evaluation at its near surface. The deck, the cirrus and the sea of clouds keep their shapes.
- **The light.** The light march, the shadow map and the density cache read `ext_soft`: the same density with the puffs' edge ramp widened (`smoothstep(-0.38, 0.008, edge)` for cumulus, `-0.10` for towers, in place of the crisp ramp from zero). The six coarse light steps then integrate a smooth optical depth instead of jumping by a whole step whenever one crosses the silhouette, which was the stair-step bands across the towers, the smeared ribbons on their sides, and the fine vertical hair along a steep cumulus edge (the cumulus's steeper contour needed the wider ramp than the tower's); the march's own silhouette still uses `ext_at`, the crisp density. The sky's light on a cloud is half washed towards its own brightness and cooled (`CLOUD_SHADE`), so the hero sky's peach and mauve no longer turn a shaded side brown; the base is darker than the top (0.45 against 1, the Elements reveal's); 40% of the scattering is isotropic (`ISOTROPIC`), so a puff lit from the side is bright on its lit side and not only with the sun behind it. The octaves' constants are as they were. For the hand-painted look the puffs lift the key's single scattering by `CLOUD_DIRECT` (2.10 by day; 1.22 under the moon) and take a slightly more lavender shade (`PUFF_SHADE`, 0.86 / 0.93 / 1.15), so their lit bodies read bright white over a soft pastel shadow; by day the puffs' ambient is also more contrasted (sky `amb_hor * 0.70` to `amb_top * 1.20`, base 0.28 to 1, times 0.78) for bright sunlit tops and a shadowed underside. The deck, cirrus and sea keep the key, the original sky ambient and `CLOUD_SHADE`; under the moon all are uncooled with a sixth of a wash and the original ambient so the violet stays.
- **The march** had to change for a crisp outline: a puff's edge is found by four halvings between the last empty sample (the segment's start, for a ray that starts in cloud) and the first full one, then the first sample steps `0.8 + 0.0003 t` m into the density ramp at a fixed distance (a jittered depth there dithered the silhouette); a puff is crossed in strides of at most 1.2 of optical depth (a deck, cirrus and the sea keep the march's step and have no refinement: their edge is soft), a puff's surface (the first 25 m and three thousandths of the distance) is crossed at 5 m and three tenths of a percent of the distance, and in a thin or deep cloud at `24 m + 3%` of the distance (never over 300 m), the empty air before a puff is walked in strides growing 1.25 times to at most twice the step (1.4 and 3 times for the other kinds) capped at 450 m, and where the density cache says there is cloud at a quarter or three quarters of any stride over 60 m a 60 m step replaces it (a sparse stride could jump clean over a thin lobe and leave dots; the cache now holds the widened light density, so the probe also catches thin skirts), the light march's steps are deterministic midpoints of shorter steps (`10, 20, 35, 70, 130, 230, 380, 560` m: jittered point samples turned the self-shadow into noise and striped bands), the per-pixel start offset is interleaved gradient noise turned by the golden ratio each frame (deterministic, no RNG state), a sample of a cloud's fringe that is under two thousandths of the ray is not lit, and on the floor tier alone (quarter resolution, `cloud_control::light_reuse_for`) a lit sample's optical depth towards the light is the next samples' for 120 m along the ray (`LIGHT_REUSE_M`; every tier above, even one degraded to quarter resolution, lights every sample). Without these the outline was rows of teeth (the stride is a different fraction of each ray's segment). Some fine serration is left on towers seen at a grazing angle, from the step being the segment over a whole number of samples.
- **Night.** A cloud's light follows the sky table, which follows the atmosphere: under the world clock's night the clouds are darker violet shapes in a violet sky and the moon lights the bodies a little. Under the moon (`key_rad.w`) the sky's light is washed a sixth of the way towards grey (half by day) and is not cooled, so the night clouds keep their violet. The night's sky itself (how bright, what violet) is the atmosphere's and the exposure's, not the clouds', and is not changed here.
- **Cost.** Measured only as the march's counters on the floor tier (`every_regime_draws_and_the_pass_yields_finite_light`, a 256 x 144 view under the goldens' 0.8 cover, steps in all): 1c to the head of this slice: cumulus 33 762 to 40 864, deck 49 793 to 41 066, tower 48 571 to 36 280, sea 9 312 to 9 482. The light march's samples (the cache's hits and misses of the counters) went from 9 156 to 27 340 for the cumulus and from 33 972 to 40 068 for the tower, because there is now cloud to light: the cumulus's cloud pixels went from 625 to 2 127 of 2 304, so a cloud pixel takes 12.9 light samples (it took 14.6 in 1c) and a tower's 17.4 (it took 54; its cloud fills all 2 304 pixels). (Before the floor's reuse, the first version of this slice took 27 and 36.) The deck and the sea, whose look paths are unchanged, read 39 908 and 14 556 (within two samples of before). The 3D-billow fix raises the density march's steps about 15% for the cumulus and 5% for the tower over the previous head, and the light samples 3% and 9%; no new pass or texture sample was added and a density sample and a lit sample have the same sample counts as before (the weighted sample work is about 6% and 8% more). **Look fix round (2026-12-16, head 2a6c088):** the march's counters against the previous head (35 240 cumulus steps and 26 352 light samples, 34 554 tower steps and 36 832 light samples): cumulus 41 096 steps (+16.6%) and 26 272 light samples (-0.3%); tower 37 677 steps (+9.0%) and 40 564 light samples (+10.1%); deck 41 072 steps and 40 000 light samples and sea 9 495 and 14 608 (all within 0.5%); the ceiling's long empty-air strides pay one density-cache probe where the cache is live (a quarter-resolution floor has no cache and makes no probe), and no new pass was added. The GPU times of the `clouds` pass are the 4090's run (`needs-benchmark`): expected around the previous head's 2.64 / 3.60 / 2.94 ms (broken-cumulus / overcast / towers), within about +10%; the floor's 0.25 ms limit was already over in `overcast` (see "Open in the build"). Not measured here. **Round 7 (towers not popcorn):** against 2a6c088 (41 096 cumulus steps and 26 272 light samples, 37 677 tower steps and 40 564 light samples): cumulus 40 346 steps and 26 128 light samples; tower 35 881 steps and 43 696 light samples; deck 39 888 and 41 432, sea 9 530 and 14 744. Each density evaluation and each lid light sample now makes one Worley lookup for the billows where round 6 made two (the second, smaller billow field is gone; the weather field's fbm is two octaves instead of four), so the tower pass at the ceiling should read below 2a6c088's 4.72 ms; the 4090's run measures it. Not measured here. **Round 8 (stair-step bands, smears, stray ball, stumps):** against round 7: cumulus 40 346 -> 37 517 steps (-7.0%) and 26 128 -> 27 540 light samples (+5.4%); tower 35 881 -> 35 509 steps (-1.0%) and 43 696 -> 43 860 light samples (+0.4%); deck 39 888 -> 33 397 steps (-16.3%) and 41 432 -> 39 192 light samples (-5.4%); sea 9 530 -> 9 671 steps (+1.5%) and 14 744 -> 15 052 light samples (+2.1%). The deck and sea move because the weather field's value noise is one octave now (smoother clouds with no thin weather ridges). Each density and light evaluation makes one more Worley lookup (the finer cauliflower billow) and a puff's near surface drops its second density evaluation; the cache still fills with one evaluation a cell and no new pass or image was added, so the ceiling's GPU times are expected near round 7's and the 4090 run measures them. Not measured here. **Round 9 (billowed cumulus sides, no hair, no tower ribbons):** against round 8: cumulus 37 517 -> 38 916 steps (+3.7%) and 27 540 -> 25 760 light samples (-6.5%), a total of 64 676 against 65 057 (-0.6%); tower 35 509 -> 35 742 steps (+0.7%) and 43 860 -> 43 828 light samples (-0.1%), total +0.3%; deck 33 397 / 39 192 and sea 9 671 / 15 052 unchanged. The cumulus's strided empty air before puffs grows 1.25 times to 2.0 times the step (was 1.2 to 1.5), the density and light sample counts and texture lookups are unchanged by the vertical weather term and billow gates (the same two Worley samples, recombined), the wider cumulus soft ramp is arithmetic only; no pass or image was added. Not measured on the 4090 here; the chain's run is the call.
- **Goldens.** The cumulus, tower, shadow-map and shadow-edge goldens were re-recorded on lavapipe in the 1d look fix (the 2a6c088 round): cumulus and towers for the signed-core billows, smooth b-channel Worley, crisp edge, near-surface wisps, deterministic light steps and brighter puff lighting; the shadow map (cover 0.45) because the puffs' density changed; and the synthetic shadow-edge golden because its scene is drawn under the cumulus Weather and moved with the cloud light and density. In round 7 (the population of the towers, on the merged main) the shadow-map golden is re-recorded again (cover 0.45, now 34 516 of 65 536 texels under a cloud against 34 552) because the two-octave weather field and the size-scaled erosion changed the puffs' density; the cumulus, tower, deck, sea and shadow-edge goldens still pass within tolerance and are not re-recorded, as are all determinism hashes. The 4090's shadow map differs from lavapipe's by more than its tolerance on that map. The Weather the tests name changed in two tests (`gap()` is a cover of 0.4 and the sweep's is 0.6, where the field no longer leaves a gap at 1.0). In round 8 (the stair-step bands, smears, stray ball and stumps) three goldens are re-recorded on lavapipe, where the look changed: the deck's (the one-octave weather field smooths its shapes: mse 4.87 against the 4 limit, no far-off pixels), the shadow map's (cover 0.45, now 32 670 of 65 536 texels under a cloud against 34 516; the puffs' two-scale billows, rounded shoulder and one-octave weather moved the density and optical depth) and the synthetic shadow edge's (its scene is under the cumulus Weather; the sharpest step stays 45 against 44); the cumulus, tower and sea goldens still pass unchanged within their tolerances, as are all determinism hashes. In round 9 (billowed cumulus sides, widest cumulus light ramp, tower weather weights) the shadow-map golden is re-recorded on lavapipe (cover 0.45, now 35 967 of 65 536 texels under a cloud against 32 670) and the shadow-edge golden (its scene is under the cumulus Weather; sharpest step 45 against 44), because those densities and optical depths moved; the cumulus, tower, deck and sea goldens still pass unchanged within their tolerances, as do all determinism hashes. In round 10 (#452, no dark hollows in cumulus billows) the shadow-map golden is re-recorded on lavapipe (cover 0.45, 35 975 of 65 536 texels under a cloud on the 4090 against 35 967): the cauliflower's saturated erosion moved the density a little; the other goldens and all determinism hashes are unchanged.
- **A frame is of its own time** (the cloud reset). The cloud pass kept three things from frame to frame that `reset_accumulation` did not clear: the frame counter (the Bayer block's phase and the jitter), the history, and the shadow map's and the density cache's generations (which fill over `fill_frames` frames and are dropped only by a change of the Weather or a jump of its time). An offline frame, or a look picture, then depended on the frames drawn before it. `Offscreen::reset_accumulation` now calls `Clouds::reset`: the counter and the history start over, the measured fills are forgotten, and the next frame fills a whole generation of each (`FillSchedule::reset_whole`) and reads it in the same frame (the fills are encoded before the reads). A reset that comes before the pass was made applies to it when it is made. The offline case `a_frame_is_the_same_whole_from_the_middle_with_a_stride_and_after_a_warm_pass` (of the test `the_flights_over_one_test_planet`) holds it, with `MOST_HISTORY_LSB` as it was; the render test `a_reset_makes_the_next_frame_of_its_own_time_whole_generations_and_all` holds a whole generation of both the shadow map and the density cache in the reset frame. A look picture still depends a little on the views before it, through the renderer's world-space radiance cache (a view drawn alone differs from the same view in a whole run by up to 15 levels by day and 50 at night, and the same with the sky clear): not the clouds' state, and open (a reset of the radiance cache).
- **What the cover means for the other regimes.** Only the cumulus meets "a cover is the share of the ground under cloud" (the test above). The towers' shares are over their covers (cover 0.3 / 0.6 / 0.9 is 0.41 / 0.72 / 0.88 of the ground, seen from above: the anvil's outflow is wider than the stem under it), and the deck regime's share has a floor of 0.31 at a cover of 0 that does not depend on the height (probably its cirrus sheet, whose cover is fixed at 0.55; not chased), then 0.45 / 0.60 / 0.70. `the_share_of_towers_and_decks_rises_with_their_cover_and_is_measured` holds that they rise. The defaults (towers 0.28, deck 0.72) are left as they were: the owner sets them from the pictures. **Slice 3a's cover "from moisture"** (about 40% on average) has to be calibrated against this definition, and the regimes' own: a cover of 0.4 now means 35% of the ground for the cumulus and about 57% for towers.

### The gates (on the 4090)

| Gate | Limit |
|---|---|
| A `clouds` pass (`passes[clouds]`), at the ceiling, in the cloud cases | at most **2.0 ms** mean |
| Frame p99 of the cloud cases, inside a cloud and under overcast | at most the existing frame limit, `[streaming] frame_time_p99_ms` (16.7 ms). The cloud cases are their own bench run, not the streaming run, so slice 1a gives them a `[clouds]` table in `bins/client/bench-budgets.toml` with this limit, held on the spike's `frame_wall_ms.p99`. (The spike measured 2.3–3.9 ms at 2560 × 1440, #323.) |
| Primary against the Reference, with clouds on in the cloud cases, as `primary-flip:VIEW` gates | FLIP ≤ **0.05** (ADR 0005). **From slice 4 only** (owner, 2026-12-04, on #326): until then the convergence phase runs under the clear-sky Weather override and the cloud views are not FLIP-gated. The Reference with clouds converged at 0.013–0.017 FLIP mean at 64 samples in the spike. |
| The floor's cloud work (`passes[clouds]`), the cloud cases under `--profile low-end` on the 4090 | at most **0.25 ms**, about 3 ms on a 1650 by throughput (the report marks this as an estimate). It must never fail, stall or run out of memory. |

### What the spike measured (#323)

On the 4090 at head 3789ac9, both clocks locked, the live wallpaper stopped, 2560 × 1440, the Reference's truth at 8,192 samples.

| Measure | Result |
|---|---|
| Cloud passes, quarter resolution with the grid | 0.15–0.29 ms mean, p99 at most 0.72 ms |
| Cloud passes, half resolution with the grid | 0.26–0.48 ms mean, 1.7–2.1× quarter |
| Frame p99 increase | +0.3–0.6 ms at quarter, +0.4–0.8 ms at half |
| Steps per ray | 11–30 mean, worst 57 |
| The grid cache's gain | 23% under broken cumulus, 30–41% inside a cloud, about 0 in the gap and under overcast, 8% around a peak |
| Beer shadow map fill | at most 0.44 ms |
| History inside a cloud | stays valid; half rejects 4× the pixels quarter does |
| Reference FLIP at 64 samples | 0.013–0.017 with clouds against 0.010 without (1.4–1.75×, the same rate); inside a cloud, equal |
| Reference cloud cost | +1.3–3.5 ms a sample, on top of 6.6–8.9 ms for the surface |
| Null collisions, one majorant for the layer | 16–41 a ray against 0.2–0.7 real; worst 793 |
| Bounce rays through low cloud | about 1.4–2.3 ms a sample, at 1 ray per hit |
| The orbit stand-in | from 8 km, within 0.004 of the dense march; −34% cloud cost (−60% at the low end) |
| The low-end floor | 0.13–0.18 ms on the 4090; about 1.6–2.2 ms on a GTX 1650 (estimated from throughput, not measured) |

The spike's cases were: the ground with clouds overhead and at the horizon, inside a thick cloud, a low layer around a peak with terrain in front and behind, orbit and a full Zoom descent as one path, and the gap between two layers. The spike did not build the majorant grid or the look-dev truth mode. A haze-free sweep of the orbit view was not run.

## Testing (#328)

- **A Weather override for each shot.** Goldens and tests set a Weather override, as they do for the World clock. It sets a regime, a cover and a wind, and holds Weather time.
  - The seeded Weather is tested on its own, with a determinism hash at 1, 4 and all threads. A change to the Weather model then changes that hash and not every golden.
  - Goldens also pin a quality tier (#324) and a date (#329).
- **New look-dev shots:**
  - the four board regimes (cumulus, decks with cirrus, towers, sea of clouds);
  - inside a cloud;
  - a cap cloud on the greatest range;
  - the orbit pull-out.

  The existing shots keep their own Weather, mostly fair.
- **Controls,** in the debug UI and as `client lookdev` flags, not in the player's settings:
  - set the regime, cover and wind;
  - pause and scrub Weather time, as with the World clock;
  - jump the date;
  - a clear-sky switch.
- **The look is judged by the owner by eye,** on the contact sheet beside the board. The automatic gates stay cost and FLIP (#324).
- **The cloud cases on the bench** are those of the spike: broken cumulus, overcast, inside a cloud, a peak with a low layer, the gap between layers, and orbit with a full Zoom. They run on the default profile and on `--profile low-end`, at the machine's ceiling pinned (and from #337, where the machine has a ladder, with the cache off, at quarter and half resolution and under the controller: "As built (slice 1c, #337)"), and the Reference's FLIP curve at 1, 4, 16 and 64 samples runs against an 8,192-sample truth (`--truth-spp 8192`).

## The Sound of Weather (#330)

This wayfinder map writes what Weather sounds like. The engine has no audio stack yet: `docs/research/voxel-audio.md` plans one for M1b, with kira, ray-traced enclosure and an escape direction. The build tickets for this section wait on that stack and go into that build, not the cloud build.

- **Rain:**
  - A rain bed follows the Weather's rain rate.
  - Enclosure ducks and muffles it, under overhangs and in caves.
  - It is heard from the escape direction, for example from a cave's mouth.
  - Later, nearby surfaces tint it by Material: leaves, rock, water, metal.
- **Thunder:**
  - Each flash and bolt (deterministic, #325) sends a thunder after its distance at 343 m/s, so you can count the seconds.
  - The thunder rolls longer and duller with distance, and isn't heard past about 10 km.
- **Wind:**
  - Its loudness follows the one Weather wind field × altitude × (1 − enclosure), and leaves rustle in it.
  - **Sound reads the running Weather,** never the frozen Weather shown while the Reference accumulates, so wind and rain never fall silent. This replaces `voxel-audio.md`'s reading of #152's wind clock with the Weather wind.

## What changes in today's code

| Where | Today | Becomes |
|---|---|---|
| `crates/sim` World clock (`WorldClock`) | a time of day in `[0, 1)`, the day's length and a pause | an integer day count plus the fraction, and the date in the Year; setting the time keeps the day; the Weather override holds its own time |
| `crates/render/src/daylight.rs` (`DaySky`) | the sun path is the same for every place; no latitude | a function of the time of day, the date and the camera's latitude (#329) |
| `crates/render/src/atmosphere.rs` and the sky tables | clear-air tables, both views | the sun-free table is rendered with the clouds over black; the tables follow the sun as now and are not rebuilt per date |
| a new cloud pass in `crates/render` | none | the Primary's pass between `shade` and `post`, its history, the Beer shadow map and the density cache; the same pass draws rain and snow shafts and ground fog (#325) |
| the Reference estimator | no medium | delta and ratio tracking, the majorant grid, bounce rays by ratio tracking, and the look-dev truth mode |
| `world_map` build | Climate: temperature and moisture, 8 bits each per texel | also bakes the Climate grid (at most 2 km), with the arriving moisture and the uplift |
| `crates/planet-gen/biomes.toml` (#293) | every Biome, with no Weather columns | the table gains regime biases, a rain scale and ground mist, as data |
| a new Weather module on the CPU | none | the weather map around the camera, the coarse Planet map, the systems, and the Landform and Biome effects |
| vegetation wind (`docs/research/vegetation-wind.md`) | a client-only wind clock; no sway is built yet (M1b-2, #152) | the Weather's wind field, on the shown World clock time, provided by slice 6d for M1b-2's sway ticket to read |
| `bins/client/bench-budgets.toml`, `bench/` | no cloud pass | a `clouds` pass budget, the cloud cases, the floor's work limit, FLIP with clouds |
| `bins/client/src/bench/lookdev/` | existing shots, mostly fair | the new cloud shots and the override, pause, scrub, date and clear-sky controls |

**Records to update as the build lands:**
- ADR 0005: its table's Clouds row ("primary only") and its ledger's Clouds row are written (#326). Slice 4 makes the table row "approximate, shared model" and fills the ledger's bound; slice 6a updates the Volumetrics row for fog; slice 6d adds the lightning row.
- `docs/spec.md`: the Rendering row (volumetrics), and M1b-2's wind clock, once the build lands.
- `docs/agents/benchmarking.md`: the cloud cases, the `clouds` gate and the floor's limit.
- `docs/research/vegetation-wind.md`: the wind clock, once slice 6d lands.
- `docs/perf/resource-audit.md`: a row for anything not cheap, with its measured cost.

## The build slices (#331)

Slices 1, 2 and 3a are built. The rest starts when the first of the three lanes after the showcase (loading, saves, the first optimisation pass) is free: [`spec.md`](spec.md), "Order after the showcase" (2026-12-30). It replaces the order that #331 gave.

Visible clouds come first. #331 gave six slices. The review of this record (2026-12-04) split the big ones into tickets of a reviewable size, which keep the slice's number. Each merges on green CI and its own checks; the labelled ones also take their own 4090 run, and besides those the usual group run happens once per 3–4 merged tickets (`docs/agents/benchmarking.md`; the run at the end was dropped by the owner on 2026-12-11).

1. **The Primary cloud pass** (#322, #324, #328). `needs-benchmark` on each part.
   - **1a** (#335, merged in #358; its 4090 run is under "Open in the build"): the pass, its history and haze, the Weather override interface, the look-dev and debug controls, the cloud bench cases and the `clouds` budget, and the Clouds markers in the shaders (ADR 0005's row is "primary only"). Floor tier. The FLIP gate runs on the clear-sky views only.
   - **1b** (#336, merged in #372, 2026-12-11; the 4090's hard floors passed on `1fb38ff`, default and low-end): the Beer shadow map (256² up to cascades, scrolling, filled over frames), terrain dimming, and clouds over black in the sun-free sky table.
   - **1c** (#337, built; its GPU timings are the orchestrator's 4090 run, and are not in this record yet): the clipmap density cache, octaves 1–3, resolution up to full, the extras (ground bounce, per-step transmittance), the adaptive controller, the Auto, Low, Medium and High cap with hysteresis, and floor and ceiling tests. See "As built (slice 1c, #337)" under "Scaling".
   - **1d** (#338, built; its GPU timings are the orchestrator's 4090 run): look tuning against the board (#319) and the look pictures, judged by the owner by eye. See "As built (slice 1d, #338)" under "Scaling".
2. **The World clock's day count and date, and the Seasons sun** (#320, #329). The sun's path is tilted by the date and the latitude of the point under the camera. CPU and render state only. It merges on green CI with its tests and the goldens' pinned date. Merged (#339, in #356).
3. **The Weather fields on the CPU** (#320, #321), after the terrain build's Biome table (#293) and Landform families.
   - **3a:** the Climate grid, the base weather map, Weather systems, the determinism test at 1, 4 and all threads with a hash of its own, and statistical tests. Built (#340); see "As built (slice 3a, #340)".
   - **3b:** Landform modifiers, the sea, Biome columns, 5 km blends, Seasons, and the cap-cloud shot.
4. **The Reference's clouds** (#322, #323): delta and ratio tracking with the coarse majorant grid, bounce rays by ratio tracking, the one shared cloud-light function, the row switch to "approximate, shared model", and the cloud cases as `primary-flip:VIEW` gates. `needs-benchmark`, plus convergence curves (`--truth-spp 8192`). **4b (optional):** the look-dev truth mode and the ledger row's test.
5. **The orbit stand-in,** fading in at 16 km down to 8 km, with haze at its own front depth (#322, #323, #324), after 3a and 1c. `needs-benchmark`.
6. **Weather on the ground** (#325). `needs-benchmark` on each part.
   - **6a:** fog and mist in the march, haze rising with humidity, far shafts, and the Volumetrics row.
   - **6b:** near rain and snow with the top-down height map, with particle count and map size floors and ceilings from `machine::profile()`.
   - **6c:** wetness, puddles, snow cover and autumn colour, as shared shading in both views.
   - **6d:** lightning, with its own lighting row, and the Weather wind field with the records it amends.
7. **Sound of Weather** (#330; ticket #348) comes with sound, after #674, #675 and #676.

The tickets are drafted, ready to file, in the body of the PR that records this spec (#326). Every one carries `AGENTS.md`'s "Use the whole machine" check.

## Open in the build

Nothing here blocks the build. Each is for the slice named, or the owner, to settle, and is not decided by any ticket.

- **Which hemisphere's spring the Year counts from** (slice 2). Settled by the owner on 2026-12-05: the Spawn hemisphere's (#339). Places in the other hemisphere are at the opposite season of the same date.
- **Whether the clock's day count is saved** (slice 2). The server holds the clock from M2; what the saves hold is not decided. "Saves store nothing" is about Weather.
- **Where the altitudes are measured from** (slice 1a, settled in #335 for the layers). The layers' altitudes are heights above sea level, as #319 and #321 read, and the build has them so. Whether ground fog and the sea of clouds follow the ground instead is still not said.
- **The Climate grid's storage** (slice 3a). Whether it lives in the world map's cache file or beside it, and whether that needs a new magic. It is about 1.6 MB, sized from the machine with a floor; what the floor is, is not said.
- **The weather map's extent and resolution around the camera,** the coarse Planet map's resolution, how often each is re-evaluated, and the Climate grid's floor and ceiling (slice 3a). #320 says CPU, around the camera, spread over the threads, and a coarse version for orbit.
- **The Weather's wind speeds** (slice 3a). #320 and #325 give the wind as a vector that drives the clouds, the rain's slant and the Plants. No speeds are given.
- **The shadow map's cascades** (slice 1b, built in #336 as three of 512² at most, 3 / 12 / 48 km half sides). The 4090's run of #372 (`1fb38ff`) drew two cascades of 512² (16 MiB) on the default profile and passed the hard floors. That is the default actually drawn on the 4090; whether it should be three is a 1d question for the owner (2026-12-11). Whether the sizes and the ceiling's 24 MiB are right is still the owner's call in 1d, as `SKY_DIM` is. The density cache's levels are 128, 32 and 8 m (slice 1c, #337: the example of 8, 32 and 128 m, coarse first).
- **What Low, Medium and High mean** (slice 1c, settled in #337 for the owner's eye in 1d). Low is the floor, Medium half resolution with one octave and the machine's cache and shadows, High the full resolution with two octaves and no extras, and Auto the machine's ceiling; the hysteresis constants are in "As built (slice 1c, #337)". Whether the names should be other rungs of the ladder is the owner's call.
- **How the `clouds` budget is counted** (slice 1a, settled in #335). The gate is the one `clouds` pass entry (`passes[clouds]`, `clouds.cases[].clouds_pass` in `report.json`): the march, the history's resolve, the composite and the copy of its result over the lit image, as four dispatches of one pass. `cloud_noise`, the one-time noise, is outside it (a submission of its own, once). Slice 1b's shadow map joins it (settled in #336): `passes[clouds]` is the sum of the `clouds`, `cloud_shadow` (the fill) and `cloud_sky` passes, and the apply, inside the lit image's passes, is not counted (it is a follow-up in the resource audit). Slice 1c's cache refresh joins it (settled in #337, as in the spike's sum): `passes[clouds]` is the sum of `clouds`, `cloud_shadow`, `cloud_sky` and `cloud_cache`, and it is the controller's measure.
- **The Reference's majorant grid** (slice 4). Its resolution, and a limit for null collisions a ray. The spike's number to beat is 16–41, worst 793, against 0.2–0.7 real.
- **Whether the Reference draws near rain and snow** (slice 6b). Either it draws them too, or they are excluded from the FLIP gate; the ticket says which.
- **Lightning's row in ADR 0005** (slice 6d). Lightning is a new light source, so it gets its own row; whether it is exact, a shared model or primary only is for that slice to state.
- **Lightning rates, puddle size and the look of sleet** (slices 6c and 6d). #325 gives frequent in-cloud flashes and rare bolts, and the dry-out and melt times, not the rates.
- **Whether other volumetric fog or god rays remain** (slice 6a). `docs/spec.md` lists "volumetric fog with god rays" in M1b-2. #325 puts ground fog and mist in the cloud march. Whether anything else stays in M1b-2 is not decided.
- **The Weather override's flag names** (slice 1a, settled in #335): `client lookdev --weather REGIME [--cover F] [--wind X,Z] [--weather-time S]` and `client bench --clouds`. The window's keys are K (clouds on and off, **off at launch**), J (regime), `,` and `.` (cover), M (wind), `;` and `'` (time) and L (hold time).
- **Low-end overcast is over the floor's limit on the 4090** (slice 1c, and the optimisation pass). The 4090's run of #335 (3 runs) measured `passes[clouds]` at 0.32 ms for the `overcast` case under `--profile low-end`, against the 0.25 ms `low_end_mean_ms`; the default profile held every gate. Perf numbers are recorded, not merge gates (owner, 2026-12-10); nothing was tuned in #335. The run of #372 (`1fb38ff`, slice 1b's three passes) read 0.70 ms in `overcast`, 0.30 in `inside`, 0.39 in `gap` and 0.55 in `towers` on the low end, with every frame p99 within its limit.
- **Slice 1c's costs are not measured in the PR** (#337). The tests hold the controller's logic, the cache's agreement with the function and the floor and ceiling at both ends, on the dev PC's GPU and lavapipe; the GPU timings are the 4090's run: the ceiling's `passes[clouds]` against 2.0 ms at full resolution with three octaves and the extras (the spike measured 0.26 to 0.48 ms at half resolution with the grid), the cache's gain per case (`scaling.cache_gain`; the spike's 23% under broken cumulus, 30 to 41% inside, about 0 in the gap and overcast; the fill's own cost is `cache_fill`), half against quarter (`scaling.half_over_quarter`; the spike's 1.7 to 2.1) and where the controller settles at the machine's target rate (`scaling.auto`). The controller's constants (a one second window, 1.05 and 0.65 of the budget, the holds) and the ladder's order are the spec's and mine, to be tuned on those numbers. The fine cache level (8 m, 512 m across) serves only a camera inside a cloud; whether it earns its fill is for the 4090's `no_cache` against `cache` runs per level.
- **The TAAU refilters the clouds** (still open after slice 1d; the owner's follow-up). The composite writes the clouds into `lit_hdr`, which the TAAU upscaler then reprojects at the surface's depth, so the clouds go through the surface's history. The spec says they never do. Not fixed in 1a: the fix is to composite after the upscale, or to give the upscaler the cloud's own history, and it belongs with the look in 1d, which judges the result by eye.
- **The Biome mist and bias numbers** (slice 3b). #321 gives the first Biomes and says look-dev tunes them.
- **The Sound of Weather's build** (#348). It comes after the sound tickets #674, #675 and #676; its acceptance is written then.

## Decided with the owner (2026-12-04, on #326)

The review of the record settled three questions, which refine #324, #329 and ADR 0005:

1. **ADR 0005 and slice 1.** Clouds may be "primary only" from slice 1a until slice 4. Until then the convergence FLIP gate runs under the clear-sky Weather override and the cloud views are not FLIP-gated; the cost gates still apply. Slice 4 switches the row to "approximate, shared model" and adds the cloud cases to the convergence views as `primary-flip:VIEW` gates. (This moves #324's "FLIP ≤ 0.05 with clouds on" gate to slice 4.) ADR 0005 is amended in the same PR.
2. **Late spring is day 3 after the spring equinox,** in a Year of 16 days with 4 per season. That is the start date of a new Planet and the date that goldens pin.
3. **From orbit and during Zoom, the sun's path is tilted by the latitude of the point under the camera,** at every height. This replaces #329's "from orbit, the light stays as it is today", so there is no blend to design.

## Where the tickets disagree

Where a later ticket revises an earlier one, the later wins. These are the places the record had to choose:

- **The density cache at the floor.** #322 gave the floor "one grid level". #324 (later, from the measurements) gave the floor **no density cache**, and made the cache levels the fourth thing to degrade. #324 wins.
- **The shadow map's fill.** #323 called a scrolling fill optional on the 4090. #324 (later) made it scroll and spread over frames **on every machine**. #324 wins.
- **Where the orbit stand-in takes over.** #323 found it can take over "from 8 km", and #322 left the distance to the spike. #324 and #331 say 16 km, moving down to 8 km. The record reads that as 16 km at the ceiling and 8 km as the machine runs short of time, which is a cheaper stand-in; both are within 0.004 of the dense march.
- **The ceiling's octaves.** #322 gave the ceiling "a second octave". #324 (later, from the measurements) gave it **three octaves** and the degrading order 3 → 1. #324 wins.
- **The Weather's wind and the vegetation's.** `docs/research/vegetation-wind.md` (#152) had a client-only wind clock. #325 makes it the shown World clock time and the Weather's wind. #325 wins; `docs/research/voxel-audio.md`'s reading of that clock is replaced the same way by #330.
- **The sun.** #320 gave the Year and the tilt. #329 found the sky has no latitude today and chose a per-place tilt with one global time of day. #329 wins for the renderer.
