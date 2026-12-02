# Research: deterministic Weather tied to climate and biomes

Resolves issue [#318](https://github.com/theHimanshuShekhar/BhayanakVoxel/issues/318), part of the wayfinder map [#316](https://github.com/theHimanshuShekhar/BhayanakVoxel/issues/316), "Clouds and Weather". It feeds [#320](https://github.com/theHimanshuShekhar/BhayanakVoxel/issues/320) ("Weather model") and [#321](https://github.com/theHimanshuShekhar/BhayanakVoxel/issues/321) ("Weather by Climate, Landform and Biome"). Researched 2026-12-02. Terms in **bold** follow [`CONTEXT.md`](../../CONTEXT.md): Planet, Climate, Landform, Biome, World clock. **Weather** and **Cloud** are the map's proposed terms; the record ticket writes them in.

**The question.** How do games and procedural systems make Weather that is deterministic, has no simulation, and is tied to climate and biomes? What could this Planet's Weather be, as a pure function of the seed and the World clock?

**Labels.** Every claim carries one:
- **[stated]**: the source says it. The source ID follows (table at the end).
- **[inferred]**: my reading of a source or of the repo. No source says it directly.
- **[estimate]**: my arithmetic, with the working shown.
- **[community]**: a fan wiki or forum, not the developer. It is useful but is not a primary source.
- **[unverified]**: I could not check it against a primary source. Mine and from memory, or reported second hand.

No GPU or game was run. Nothing here is measured on this repo's code.

## TL;DR

1. **The industry's answer is one idea, used at three levels of effort: a low-resolution weather map, read by the cloud renderer, with the map set by something cheap.**
   - Horizon's weather map is a 2D texture whose channels are coverage (red), precipitation (green) and cloud type (blue). A "weather simulation" modulates it in play, and it can be replaced with painted textures for cutscenes (S1). Nubis Evolved keeps the same idea with more fields ("NDFs") and weather *states* blended by regional influence (S2).
   - Valheim sets it with a table: every Biome has a weighted list of weather, and one roll seeded by elapsed game time picks from it (S9, S10).
   - Minecraft and Terraria set it with timers and a temperature rule (S8, S11).
   - None of these publishes a fluid simulation. Horizon's "weather simulation" is not described (S1), and the cloud renderers take the map as given.
2. **What the repo already has fits the map's inputs, and one input is missing.** The Climate gives temperature and moisture per 245 m texel, and moisture already carries the wind bands, windward rain-out and rain shadows (#245). The **World clock** does not give Weather a time: it holds a time of day in `[0, 1)` that wraps, with no day count (`crates/sim/src/world_clock.rs`). Weather needs an absolute time, so "a pure function of the World clock" needs a **day count** added to the clock (see §6).
3. **The Planet is too small for Earth's synoptic weather.** A mid-latitude cyclone is 1,000–3,000 km across (S18); the Planet's circumference is 2,011 km **[estimate]**: 2π × 320 km. One system would cover the whole Planet. Weather features have to be scaled down for the Planet: 50–150 km for the big systems at the Planet's 1/20 of Earth's radius **[estimate]**. Convective cells, at 5–10 km, can keep their real size.
4. **A 30-minute day is 48× Earth's (86,400 s ÷ 1,800 s) [estimate].** Anything driven by the sun compresses for free if it is tied to `time_of_day`: cumulus peaks in mid-afternoon (S21), radiation fog forms before dawn and burns off with the sun (S16). Anything driven by the pressure pattern (fronts, cyclones, which last 3–5 days, S18) does not: at 48× a 3-day cyclone lasts 90 minutes, which is 3 game days and reads well, but the size and speed that go with it do not (§5).
5. **A stateless, travelling storm is possible without a simulation.** The method is a space-time lattice: hash a point of the lattice for a storm's start, place, lifetime and velocity, and test the few lattice cells that can reach a position **[inferred]** (the same trick as Worley noise, with time as an axis). A storm "moves" because its position is a closed-form function of time. This is §4, Option C.
6. **Most of the Climate work is a lookup.** Cloud kinds follow temperature, moisture and the Landform: stratocumulus on cold subtropical ocean (S19), cap clouds and windward cloud on ranges (S13), fog from the radiation, advection and upslope recipes (S16), snow where the ground is under 0 °C, which the lapse rate already gives (§3).
7. **The wind in Weather and the vegetation wind are the same wind.** `vegetation-wind.md` made the wind clock client-only and separate from the World clock. If Weather's wind is a function of the World clock, the two should read one wind field, or sway and clouds will disagree. §6 lists it as an open decision.
8. **Three options for "Weather model" (#320):** a table (Valheim-like), a map-and-noise (Nubis-like), or the space-time lattice with the map as base. Recommended: **C** on top of **B**. §4.
9. **For "Weather by Climate, Landform and Biome" (#321):** the Climate chooses the *base state* (which kinds, how much cover, how often it rains), the Landform family chooses *modifiers* (cap clouds, valley fog, sea fog), and a Biome row adds *flavour* (ash fall, mist, a forced precipitation kind) as data. §7.

## 1. What the repo gives Weather

All **[stated]** by the repo files named.

- **Climate** (`docs/terrain.md`, "Climate (#245)"; #245's resolution, 2026-11-25).
  - Temperature is Earth-like: about 30 °C at the equator, −30 °C at the poles, a lapse rate of 6.5 °C per km. The snowline is about 5 km at the equator and drops toward the poles.
  - Moisture comes from Earth-like wind bands (trade winds, westerlies, polar easterlies) carrying it off the oceans, raining out on the windward side of ranges, and leaving rain shadows. The wet equator and dry subtropics (about 25–35°) follow.
  - Noise shifts both by up to about 15%. The map stores both as 8 bits per texel. The pass runs once, at map build, after erosion.
  - Latitude enters as `sin(latitude)`, the unit direction's component along the axis, and bands and temperatures are splines over it (ADR 0003 allows no `asin` or `cos`).
- **What is not stored.** The wind itself is not: only its effect on moisture is. A *windward / leeward* measure is not, nor distance from the sea. **[inferred]** from the `Texel` struct in `crates/planet-gen/src/world_map.rs`, which holds elevation, erosion, biome, family, variant, rough, drainage and the receiver, and from the Climate text. The Climate pass already needs the wind direction and the windward test to rain out moisture, so a stored 8-bit "uplift" would be a by-product, not a new stage. **[inferred]**
- **Scale.** The Planet's radius is 320 km (ADR 0008): a surface of 1.3 million km² and a horizon about 1.1 km from the ground. The world map is 6 × 2048² texels, about 245 m each, so about 25 million texels **[estimate]**: 6 × 2048². Mountains reach 8 km (`docs/terrain.md`). The atmosphere's top is at 100 km with a Rayleigh scale height of 19.7 km (`crates/render/src/atmosphere.rs`), which is Earth's, so the sky is Earth-like in height on a Planet 1/20 of Earth's radius. **[estimate]**: 320 ÷ 6,371 = 0.050.
- **Landforms and Biomes.** The eight families are range, plateau, canyon, valley, plains, coast, volcanic and ocean. There are 42 Biomes (26 + 16) in one data table, with about six Cave Biomes. A Biome has an allowed Landform family, a temperature and moisture box and its surface (`docs/terrain.md`, "Biomes").
- **World clock** (`CONTEXT.md`; `crates/sim/src/world_clock.rs`). It is four numbers: `time_of_day` in `[0, 1)` (0 midnight, 0.25 sunrise, 0.5 noon, 0.75 sunset), `day_length_seconds` (1,800 by default), `paused` and `epoch`. Changing the length never moves the sun. In M2 the server holds it and sends it. Shown time is held only while the Reference accumulates a Still view.
- **Determinism** (ADR 0003, `docs/terrain.md` "Determinism and the whole machine"; `deterministic-generation.md`).
  - Only `+ - * /`, `sqrt`, `abs`, comparisons, conversions and an integer hash. No `sin`, `cos`, `exp`, `ln` or `powf`. No `mul_add`.
  - Fixed-size pieces and piece-order reductions. No shared RNG, no `HashMap` order in output.
  - The GPU cannot be authoritative for bit-identical results: WGSL and SPIR-V let implementations reassociate and fuse, and WGSL's `sin` is only good to 2⁻¹¹ (`deterministic-generation.md` §TL;DR 3, citing the WGSL spec).
  - **For Weather this is softer:** Weather changes no Voxels and is hashed nowhere, so two clients that differ by a pixel of cloud edge are not a bug. It is still worth keeping the *decisions* (where a storm is, what it is) on the CPU in exact arithmetic, so that the audio, the wet shading and the tracer's input agree. **[judgement]**
- **Vegetation wind** (`vegetation-wind.md`). A stateless closed-form wind `w(x, t)`, a gust noise scrolled downwind, a wind clock that is client-only and separate from the World clock, which freezes while the Reference accumulates, and runs on a fixed step in the bench and the goldens.

## 2. How games and procedural systems do it

### 2.1 Weather maps that drive the clouds

- **Horizon Zero Dawn, 2015** (S1). **[stated]** unless marked.
  - Two controls, cloud coverage and cloud type, "are a FUNCTION of our weather system"; a third, precipitation, draws rain clouds (slide 41).
  - The weather map covers "our section of world map": red is coverage, green is precipitation, blue is cloud type. "The weather system modulates these channels with a simulation that progresses during gameplay", with "controls to bias the simulation to keep things art direct-able" (slide 42).
  - Low blue with high red gives stratus; the default is "a combination of cumulus and stratus"; the precipitation signal "transitions the map from whatever it is to cumulonimbus clouds at 70% coverage" and also makes the rain effects (slides 43–45).
  - Wind speed up with a chance of rain gives "Storm clouds rolling in" (slide 46).
  - Clouds on the horizon are driven so they "are always interesting and poke above mountains": from 15,000 m out, the weather transitions to cumulus at about 50% coverage; clouds are drawn within a 35,000 m radius (slide 47).
  - The cutscenes override the system with painted textures (slide 49). The clouds are "all animated in a given wind direction" (slide 50).
  - **Layers:** low volumetric "strato class" clouds between 1,500 and 4,000 m, and 2D alto and cirro clouds above 4,000 m as scrolling textures, "not very thick", so a cheap place to save cost (slide 75).
  - **Meteorology used:** the team's best source was a 1961 book, "The Clouds", and it took from it a list of abstractions (density rises as temperature falls; temperature falls with height; dense regions precipitate; wind direction varies with height; heat makes things rise in round shapes; atmospheric turbulence distorts them) (slides 22–23).
  - **The simulation itself is not described.** Weather there is a modulated map, not a published algorithm.
- **Nubis Evolved, SIGGRAPH 2022** (S2). **[stated]** from the slide text.
  - The Skies structure puts "Tropospheric Clouds" in three bands, 1,500 m, 4,000 m and 8,000 m, with kinds placed in them: stratus, stratocumulus and cumulus low; altocumulus and altostratus in the middle; cirrostratus, cirrus and cumulonimbus (which spans them) above.
  - "NDFs" (Nubis Data Fields) are 2D fields mapped over a 16 km extent (slide 18), with a **vertical profile model** whose fields are "Cloud Min Height", "Cloud Max Height", "Cloud Coverage", "Cloud Bottom Type" and "Cloud Top Type" (slide 20).
  - **Weather states** are authored as cloudscapes (a "Calm Cloudy" state is a partly cloudy cumulus cloudscape; "Stormy" a stormy cumulus one; "Calm Clear" a light cirrus one), each with "Regional Influence NDFs" (slide 78). The current weather blends between them.
  - **Read:** the weather state and the regional influence fields are *data*, and the blend is a lerp. That is the same shape as Valheim's list and Minecraft's flags, with a map instead of a global.
- **Horizon Forbidden West, GDC 2022** (S3). **[stated]** (the talk's summary page only): superstorms extended the tropospheric system "to allow fast movement and internal lighting effects", "without expensive simulations". I read the page and the Nubis Evolved slides, not the talk; details of storm size and lifetime there are **[unverified]**.
- **Microsoft Flight Simulator** (S4, S5, S6).
  - The weather data is from meteoblue: "a grid of approximately 250,000,000 square boxes" with "60 vertical layers" up to the stratosphere **[stated]** (S4). How clouds are made from it is not given: the page names only the real-time rendering challenge (S4).
  - The SDK's weather presets are `CloudLayer`s with `CloudLayerAltitudeBot`, `CloudLayerAltitudeTop`, `CloudLayerDensity` (0.0 to 1.0) and `CloudLayerScattering` (S5). The docs list no cloud-*type* element: layers are defined by altitude, density and scattering **[stated]**.
  - **The "procedural fallback" in the issue's text is not documented in any first-party source I found.** The community's account (cloud layers from METAR blended into a model; "32 layers") is **[community]** (S6) or from press (S7). Nothing here is usable as a primary source. **[unverified]**
  - Its lesson is real data, not a method: it does not apply, since Weather has nothing to sample.
- **Star Citizen** (S12). The Planet Tech v4 notes: "Temperature and Humidity maps infer biome selection", and "Snow, wind, dust and sandstorm weather types are generated by a rotating planet-scale texture" **[stated]**, as the wiki records CIG's notes (the wiki links to its own update pages, not to CIG, so the primary wording is **[unverified]**). Wind speed caps per planet keep landing zones navigable. Volumetric clouds came later, and "dynamic rain" in Alpha 4.2 (S13, **[community]** press).
  - **Read:** the closest published match to the Climate: temperature and humidity maps choose the Biome *and* feed the weather, and the weather is a texture that is moved over the Planet. **[inferred]**

### 2.2 Per-biome weather in games

- **Valheim** (S9, S10; **[community]**). The wiki's numbers are the game's data, read by fans; no Iron Gate source was found.
  - Weather is "deterministic": a pseudo-random generator seeded by elapsed game time, "the same in all worlds", with no repeating pattern (S9).
  - One roll per period: the roll changes every 666 s of world time (S10, a fan tool; with a 30-minute day this is 8.9 game hours **[estimate]**: 666 ÷ 1,800 × 24). **[unverified]** against the game's code.
  - Every Biome reads *the same roll* against its own weighted list, so weather is correlated across Biomes (S10).
  - Lists, from the wiki (S9): Meadows clear 86%, fog 3%, light rain 3%, rain 3%, thunderstorm 3%; Mountain snowing 83%, blizzard 17%; Plains clear 71%, fog 14%, light rain 14%; Swamp rain 100%; Deep North snowing 50%, blizzard 25%, clear 25%.
  - **Wind** has a direction and a strength from 0.05 to 1, and each weather has a wind range (rain 0.5–1, thunderstorm 0.8–1) (S9).
  - **Forced weather:** Swamp, Mistlands and Ashlands hold an effect on entry, and a portal between Biomes blends them (S9).
  - **Read:** it is the cheapest deterministic design on this list, and it is deterministic by the same rule the owner chose (a function of time). Its fault for the Planet is that it is *global*: all of one Biome has one sky at one moment. **[inferred]**
- **Minecraft** (S8; the wiki records the game's rules). **[stated]**
  - Rain needs the Biome's temperature above 0.15; below it, or high enough, it snows; deserts, savannas and badlands never get it. Rain and snow are one weather effect.
  - Two flags, rain and thunder, each with a countdown that is reset to a random value when it flips: rain on 12,000–24,000 ticks (10–20 min), off 12,000–180,000 (10 min–2.5 h); thunder on 3,600–15,600 (3–13 min).
  - The wiki never mentions the world seed. **[inferred]** Weather is a stateful timer there, not a function of time, so a server has to send it. That is what the owner ruled out.
  - Lightning strikes only on blocks exposed to the rain.
- **Terraria** (S11; the wiki cites the game's source). **[stated]** Rain is a random event; in a Snow biome it appears as a blizzard; Light, regular and Heavy forms are visual only; it lasts 8 min to 61.5 min, 19.8 min on average; the chance works out to about 17–23% per in-game day. Windy Day plus rain makes a thunderstorm. It is also a stateful random event.
- **No Man's Sky** (S14; **[community]**). A planet has no, occasional or extreme storms; the type of storm follows the Biome (frozen: cold storms and blizzards; barren: heat and dust storms; lush: rain and, when extreme, superheated rain). The weather *name* is random and does not say whether storms occur. How Hello Games makes it is **[unverified]**: none of the pages say.
- **What the games share.** Precipitation follows temperature (a threshold), the Biome sets what falls and how often, and wind strength is a property of the weather and not an input. None runs a fluid simulation. Valheim alone makes weather a pure function of time.

### 2.3 Making a stateless, travelling weather

The sources above never publish a stateless *travelling* storm; Horizon's moves because its map is simulated and scrolled (S1). Three published techniques give the pieces. **[inferred]** that they compose.

- **Advection by position, not by state.** A texture or a noise sampled at `p − w·t` moves downwind and needs no state (Horizon's clouds are "animated in a given wind direction", S1; `vegetation-wind.md` does the same for gusts). The trap is *unbounded offsets*: `w·t` grows without limit, and a float loses its fraction.
- **Two-phase blending to bound the offset.** Valve's flow maps distort a texture by an offset that grows over a phase, and blend two copies half a phase apart so the restart is hidden: the weight is `|0.5 − frac(t)| / 0.5` (S15). The same wrap keeps a drift offset small however long the Planet has run, and keeps differential drift between wind bands from shearing a pattern without limit. **[inferred]** (S15 is about water, not clouds.)
- **A space-time cell lattice** (my proposal, not a published weather method **[inferred]**). Cut space into cells and time into slots. Each (cell, slot) pair hashes to a storm: whether there is one, where in the cell and slot it starts, how long it lives, how big and how fast. A position at time `t` finds the storms that could reach it by checking the cells within `radius + speed × lifetime` and the last two slots, and takes the strongest. This is Worley noise with a time axis. It is exact, order-free (no shared state, ADR 0003) and costs a bounded number of hashes per evaluation.

## 3. The meteorology worth faking

Cloud kinds and where they come from. Heights are Earth's; §5 says what to do with them.

| Kind | Where and when it forms | Source |
|---|---|---|
| **Stratus, stratocumulus, nimbostratus** (low) | Bases below about 2,000 m (6,500 ft) | **[stated]** S17 |
| **Stratocumulus decks** | Cover over 40% and up to 60% of the cold subtropical eastern oceans. Limited by an inversion on the boundary layer (200–300 m deep there), under cold-air advection and large-scale subsidence; the cold surface is the main reason | **[stated]** S19 |
| **Cumulus** (fair weather) | Over land: forms in the morning, grows, peaks in mid-afternoon and fades by evening. Over water the cycle is weak and peaks after midnight. The boundary layer is deepest at 15:00 local over land, 12:00 over sea | **[stated]** S21 |
| **Cumulonimbus** | Vertical, from near the ground to over 50,000 ft. A cumulus base can be above 6,500 ft in dry summer country | **[stated]** S17 |
| **Altostratus, altocumulus** (middle) | Bases 2,000–6,000 m (temperate: 6,500–23,000 ft) | **[stated]** S17 |
| **Cirrus, cirrostratus, cirrocumulus** (high) | Above 6,000 m (20,000 ft) in the middle bands; ice crystals. High clouds are 10,000–25,000 ft in polar regions, 16,500–45,000 ft temperate, 20,000–60,000 ft tropical | **[stated]** S17 |
| **Cap cloud** | Orographic lift forms it along the ridge; the wind carries it down the lee slope, where warming dissolves it. Base near or below the peaks, top a few thousand feet above | **[stated]** S13 |
| **Lenticular** | Smooth, stationary lens shapes in lee-wave crests, in bands parallel to and downwind of the mountain, when the air is stable | **[stated]** S13 |
| **Windward cloud and rain shadow** | "The windward side is cloudy and wet as the air ascends, and the leeward side is warmer and drier as the air descends" | **[stated]** S13 |

**Fog** (S16, NWS) **[stated]**:
- **Radiation fog:** clear sky, light or no wind, cooling below the dew point; moist ground helps; it lifts and burns off as the sun rises, and more wind speeds that up. Most common in autumn and winter.
- **Valley fog:** radiation fog made stronger by cold air draining into sheltered valleys and by moist soil from earlier rain.
- **Advection fog:** warm moist air over a cold surface, with wind up to about 15 kt; above that it lifts into low stratus. Sea fog is the common case, and it "can persist for days".
- **Upslope fog:** moist, stable air carried up a slope; it needs wind.
- **Rule:** fog forms when the temperature and the dew point are within about 5 °F.

**Systems, sizes and speeds:**

| Thing | Value | Source |
|---|---|---|
| Ordinary thunderstorm cell | 30–60 min (sources say 20–30, 30–45 and 30–60); a cell is 3–5 mi (5–8 km) across | **[stated]** S20 (NWS, NSSL) |
| Multicell cluster | Cells last about 30 min, the cluster several hours, moving as a unit | **[stated]** S20 |
| Squall line | Hundreds of miles long but typically 10 or 20 miles wide; cells 30–60 min, the system many hours | **[stated]** S20 |
| Supercell | More than 1 hour; its rotating updraft as large as 10 miles across | **[stated]** S20 |
| Mesoscale convective system | Can cover a state and last over 12 hours | **[stated]** S20 |
| Warm front | Moves at 20–30 mph; the rain shield ahead of it is hundreds of km wide (200–300 km in one study) | **[stated]** S22 |
| Cold front | Moves at 40–50 mph; the rain is a narrow convective band, 5–50 km wide and hundreds of km long | **[stated]** S22 |
| Extratropical cyclone | 1,000–3,000 km across; lasts 1 day to 2 weeks, typically 3–5 days; moves at 12–15 m/s | **[stated]** S18 |

**What this gives the Climate's fields** (all **[inferred]** unless a source is given):
- **Temperature → what falls.** The Climate's temperature is physical, with the lapse rate. A threshold at 0 °C on the *ground* temperature gives snow on the peaks and rain in the valley under one cloud, which Minecraft approximates with a Biome constant and a height rule (S8). The 8 km summits are snow-capped even in the tropics (#245).
- **Moisture → how much cloud and how often.** The Climate's moisture already includes windward rain-out and rain shadows, so a low value is a dry leeward place or a dry subtropical one, and Weather does not need to redo the wind (the map's "Already decided elsewhere").
- **Moisture × temperature → the kind.** Hot and wet: afternoon cumulus growing into cumulonimbus. Wet and temperate: stratus, nimbostratus, frontal. Cold: low stratus and snow. Hot and dry: little cloud, high cirrus only. Dry deserts get no rain (S8 does the same).
- **Ocean × cold → stratocumulus deck and sea fog** (S19, S16). The Climate has no cold-current field, so a rule is needed: the ocean in the subtropics (about 15–35°) *downwind of land along the band wind*. **[estimate]** It is a proxy, not a measurement, and the real cause (cold upwelling and subsidence, S19) is not modelled.
- **Landform family → local clouds and fog.** Range: cap cloud on the windward crest, lenticular lines downwind when stable (S13). Valley: valley fog at dawn when moist (S16). Coast: sea fog and onshore stratus (S16). Plateau, canyon, plains: nothing extra.
- **Time of day → the diurnal terms**, which are free with the 30-minute day: cumulus 0.4 → 0.625 (15:00) → 0.8 of the day, fog from about 0.15 to 0.3 (before dawn to mid-morning). The windows are mine, from S21 and S16. **[estimate]**

## 4. Options for "Weather model" (#320)

All three keep the owner's rules: a pure function of the seed and the World clock, no simulation, nothing on the network, look and feel only.

### Option A: a Biome table with a global roll (Valheim)

- **How.** Each Biome row gets a weighted weather list. Once per period (a fixed number of game hours), a hash of `(seed, period index)` gives one roll, and every Biome reads it against its list (S9, S10). Blend between periods by smoothstep.
- **Gets.** The cheapest build. A data edit adds a weather. Easy for look-dev to scrub. Biome-specific weather is exact (swamp rain, blizzards on peaks).
- **Costs.** One sky for the whole Planet at a time. On a 2,011 km circumference the player sees the same weather everywhere in a Biome, and ranges and coasts do nothing. No storms that travel. Biome borders jump unless blended (Valheim holds the effect on entry, S9).
- **Fits the repo.** Fully. Nothing is added to the world map.

### Option B: a weather map from the Climate plus noise (Horizon, Star Citizen)

- **How.** A coarse **weather map** (coverage, precipitation, kind) is *evaluated* from the Climate at the place: base coverage from moisture, kind from temperature × moisture × Landform, precipitation from coverage and temperature, then modulated by a time-varying noise advected by the band wind (`p − w·t`, two-phase blended, S15). It is what Horizon's map is, with the simulation replaced by noise (S1, S2).
- **Gets.** Clouds that follow the land: more over wet places, none over deserts, caps on ranges. Smooth in space and time. One field set feeds the clouds, the rain, the fog, the wind and the audio.
- **Costs.** No *events*. Without a storm that arrives, lives and leaves, the weather is a slow shimmer of cover around a mean. Rain will not feel like weather.
- **Fits the repo.** Needs a coarse Climate grid built at map build (see §6).

### Option C: B as the base, with travelling systems from a space-time lattice

- **How.** B gives the *climate of the sky* (what is typical here). On top, storms and fronts are hashed from a space-time lattice (§2.3): each has a start, a place, a lifetime, a size, a velocity and a kind. A system's size and speed depend on the Climate: tropical cumulonimbus clusters in the wet band and in the afternoon, frontal systems in the westerlies, none in the dry subtropics. A position's weather is B's base, lifted toward the strongest system near it.
- **Gets.** Weather that *happens*: a front arrives, it rains, it clears; the player and a friend 100 km away see storms at the right times; save files and the network hold nothing. Storms still follow the Climate, because the Climate sets how often and what kind.
- **Costs.** More to build and tune; a bounded number of hashes per cell **[estimate]**: for cells of radius `R`, lifetime `L` and speed `v`, a lattice cell of at least `R + v·L` per side means 3 × 3 cells on the surface and 2 slots, so 18 hashes per kind per position; 3 kinds is about 54. A 128 × 128 map around the camera is 16,384 positions, so about 885,000 hashes per refresh, which is a few milliseconds on one thread and a fraction of that spread over `bulk_threads()`. Not measured. Sphere seams need care: use the 3D position (not a face grid), as the caves do for directions.
- **Fits the repo.** Fully; adds the day count, and a coarse Climate grid.

**Recommendation: C, built on B.** It is the only one that gives *events* without state, and its base (B) is what #321 needs anyway. A is a fallback and a good test fixture. **[judgement]**

### Questions #320 must settle (from this research)

- **The weather's time scale.** See §5. The table gives the choice; the owner's 30-minute day makes full compression too fast for convective storms and workable for fronts.
- **Where the evaluation runs.** CPU into a small weather texture each frame or tick (Horizon's map, S1; exact; cheap), or in the tracer. The tracer would not agree across vendors to the last bit, but nothing here is hashed. **[judgement]** Recommend the CPU, because the audio and the wet shading read the same values.
- **Layer heights.** The owner's decision: lower and stylised. For reference, Horizon puts strato clouds at 1,500–4,000 m and everything else above (S1); Nubis Evolved's bands are 1,500, 4,000 and 8,000 m (S2); the NWS bands are below 2,000, 2,000–6,000 and above 6,000 m (S17). The terrain's *typical* range is 2–5 km, with 6–8 km rare (`docs/terrain.md`), so Earth's heights would put most terrain below the cloud. Lower layers put the cloud on the ranges. The choice is the owner's; this research only supplies the anchors.
- **Seasons.** The Climate has none. A slow modulation of the temperature and the storm rate is possible but not asked for, and no source here needs it. **[judgement]** Leave it out.

## 5. The 30-minute day and the Planet's size

**Time.** One real second is 48 s of the sun's day **[estimate]**: 86,400 ÷ 1,800.

| Thing | On Earth | At full 48× compression | At 12× | At 4× |
|---|---|---|---|---|
| Diurnal cycle (cumulus, fog) | 1 day | 30 min | n/a (follows the sun) | n/a |
| Ordinary thunderstorm, 30–60 min | 30–60 min | 38–75 s | 2.5–5 min | 7.5–15 min |
| Multicell cluster, several hours | say 3 h | 3.75 min | 15 min | 45 min |
| Cyclone, 3–5 days | 3–5 days | 90–150 min (3–5 game days) | 6–10 h | 18–30 h |

(Cyclone at 48×: 3 × 86,400 s ÷ 48 = 5,400 s = 90 min, and 5 days is 150 min. **[estimate]** Compression by `k` only divides every duration by `k`, so a game day is always one Earth day.) **The sun-driven terms need no choice: they follow `time_of_day`.** The *systems* need one, and it is not the same for each size:
- **Convective cells** compressed 48× last under a minute and a half, too short to read as a storm. Compress them less (about 4–12×, 3–15 minutes). **[judgement]**
- **Fronts and cyclones** at 48× last 90–150 minutes, which is 3–5 game days, so "a few days of weather" is a few of the owner's days. That is the natural fit.
- **So the weather's own clock can be the day count of the World clock with a per-kind speed-up**, not one global factor. **[judgement]**

**Space.** The Planet has a circumference of 2,011 km and a surface of 1.29 million km² **[estimate]**: 2π × 320 and 4π × 320². A 2,000 km cyclone covers π × 1,000² = 3.1 million km² **[estimate]**, more than twice the Planet. The synoptic scale has to shrink. At Earth ÷ 20 (the radius ratio, **[estimate]** 6,371 ÷ 320 = 19.9):
- Cyclone 1,000–3,000 km → 50–150 km.
- Warm-front rain shield 200–300 km → 10–15 km. Cold-front band 5–50 km → 0.25–2.5 km, which is thinner than the terrain's features. Keep the bands at least a few km wide. **[judgement]**
- Convective cells 5–8 km (S20): *do not scale*. The camera sees them at their real size, and a 250 m storm would be a toy. **[judgement]**

**Speed** follows: a size scaled by `s_x` over a time scaled by `s_t` moves at the real speed × `s_x / s_t`. For a cyclone: 13 m/s × (1/20) ÷ (1/48) = about 31 m/s **[estimate]**, or 112 km/h of ground speed for a 100 km system, which crosses a point in 54 minutes **[estimate]**: 100,000 m ÷ 31 m/s = 3,200 s. A fast sky, in keeping with a day that races, and slow enough to walk under. At 4× compression, the same system moves 13 × 4 ÷ 20 = 2.6 m/s, too slow to see. The choice is a look-dev number, not a physics one.

**Wind in vegetation.** The rule "wind is a property of the weather" (Valheim: each weather has a wind range, S9; Horizon: wind speed up gives storms, S1) means the wind field should come from the Weather. `vegetation-wind.md` made the wind clock client-only and cosmetic. If Weather is a function of the World clock, both can read the same wind, and the wind clock becomes a *view* of it (frozen with the Reference, stepped in the bench) rather than a second clock. **[judgement]**

## 6. What Weather needs added to the repo

1. **A day count on the World clock.** `WorldClock` holds `time_of_day` in `[0, 1)` and wraps; two days that are 30 minutes apart look the same to it. Weather needs the absolute time. **[inferred]** from `world_clock.rs`. Keep a whole-day integer (a `u32`) plus the fraction, never one float of days: an `f32` has 24 bits, so past 2¹² = 4,096 days its step is coarser than 1/1,800 of a day (one second of a 30-minute day) **[estimate]**. An `f64` of days would last, but the weather's hash wants integers. Open questions: does `set_time_of_day` change the day (scrubbing back); does a changed day length rescale the weather (it should, as the sun does not move when the length changes); does the server send the day (M2).
2. **A coarse Climate grid for Weather.** The map's texels are 245 m; weather features are 250 m to 150 km. Reading texels directly would be correct but costly for a 128 × 128 map. A box-filtered grid built once at map build (2 km cells give 6 × 256² = 393,216 cells **[estimate]**; 8 km give 24,576) holds temperature, moisture, elevation, the Landform family, the Biome and a windward measure. At two bytes each, a few hundred KB to about 1.6 MB for four bytes at 2 km **[estimate]**. This also fixes "Weather doesn't recompute the Climate" (the map's note).
3. **A windward / uplift field and the wind vector.** The wind is `sin(latitude)` splines, so it is cheap to evaluate in the same arithmetic, and one 8-bit uplift per texel is a by-product of the Climate pass. **[inferred]**
4. **A Weather override for look-dev, goldens and the bench**, like the clock's: a fixed weather time. The vegetation-wind and Reference rules apply (freeze while the Reference accumulates, then resume). The map's "Not yet specified" lists this.
5. **Hash-based randomness in the integer hash only**, with the `(seed, cell, slot, kind)` salts kept distinct from the terrain's so that a terrain change does not re-roll the sky. **[inferred]**
6. **A determinism test** of the kind `world_map` has: the same coarse grid at 1, 4 and all threads, and the same weather at the same `(position, time)` however it was evaluated.

## 7. Options for "Weather by Climate, Landform and Biome" (#321)

The three levels of input have different jobs:

| Input | Decides | Example | Where it lives |
|---|---|---|---|
| **Climate** (temperature, moisture) | The *base state*: which cloud kinds are possible, typical coverage, how often it rains, what falls (rain or snow at 0 °C) | Hot and wet: afternoon cumulus and thunder; cold: stratus and snow; hot and dry: clear, cirrus | A small function over the coarse grid, a spline table |
| **Landform family** | *Modifiers* that follow the shape of the land | Range: cap cloud windward, lenticular lee, rain shadow already in moisture. Valley: dawn valley fog. Coast: sea fog, onshore stratus. Ocean: stratocumulus deck | A table row per family |
| **Biome** | *Flavour*, as data, for places that want something specific | Swamp: ground mist; wetlands: glowing mist; volcanic: ash fall (Valheim's Ashlands, S9); frozen: ice fog | A column in the Biome table (#245 makes Biomes a data table) |

**Option 1: Climate only.** A function of temperature and moisture picks the kind and the amount. The simplest, with no Landform or Biome input. It cannot do cap clouds, valley fog or a swamp's mist. Good enough as the first build ticket.

**Option 2: Climate plus Landform modifiers.** Adds the table of §3's modifiers by family. It is what makes ranges look right (the thing the Climate's rain shadows were built for) and costs one column of data. Recommended as the core of #321. **[judgement]**

**Option 3: Option 2 plus Biome flavour rows.** Each Biome row can say "this precipitation kind", "this ground mist", "this ambient override", with a weight. Valheim does this with forced weather (S9). Its cost is a **border**: a Biome's weather at its edge must blend, over a distance, or it pops. Valheim's forced weather does pop on entry (S9; portals blend). The Biome blend weights exist per brick from the 3×3 texels around it (`docs/terrain.md`), but weather needs a much wider blend, so it should read the coarse grid and smooth over kilometres, not hundreds of metres. **[inferred]**

**Recommendation: Option 2 first, Option 3 as a later ticket.** The Climate and Landform give almost every look worth having; Biome rows are a flavour pass that look-dev can add as data without code. **[judgement]**

**Rules that apply to all of them:**
- Precipitation falls only where there is cloud, and the *kind* follows the ground temperature. Minecraft lets lightning strike only where the rain falls (S8); keep the same rule for the look.
- Snow where the ground is under 0 °C is already a function of the Climate's lapse rate. It needs nothing stored.
- Dry places are dry: deserts and the leeward side of ranges get no rain, as in Minecraft and in the Climate (S8, #245).
- Weather must be a *smooth* function of position and time, never a lookup that can step, since a pop in the sky is visible from orbit.

## 8. Risks and open points

- **Moisture is a rain-out *result*, not a cloud source.** After the wind pass, a texel's moisture is what is left, not the cloud above it. Windward ranges with low stored moisture (it rained out) may read as dry when the sky above is wet. **[inferred]** An "uplift" field (§6) or a pre-rain-out moisture would fix it. Worth a check against the Climate code once it is built (the `Texel` struct has no Climate fields today).
- **The wind bands shear.** A different drift speed per band tears a pattern at each band edge, without limit over time. Two-phase blending (S15) bounds it. **[inferred]**
- **Sphere seams and poles.** A lattice on a cube face has seams; a 3D lattice does not. Use the 3D position.
- **Float precision with a long-running clock.** Keep the day count as an integer and the fraction small (§6). A cell's local time is `t − slot start`, which is small.
- **The Reference.** Both views render the same clouds and the Reference freezes the weather time (map notes). The weather time must be part of the View key, as the wind clock is in `vegetation-wind.md`.
- **Unverified here:** Valheim's 666 s period and its code; MSFS's cloud pipeline; Horizon Forbidden West's storm sizes; No Man's Sky's weather generator; the Nubis Evolved weather *blend* beyond the slide titles. None of these changes a recommendation.

## Sources

| ID | Source | Kind | Used for |
|---|---|---|---|
| **S1** | A. Schneider, "The Real-time Volumetric Cloudscapes of Horizon Zero Dawn", SIGGRAPH 2015 Advances course ([slides](https://advances.realtimerendering.com/s2015/The%20Real-time%20Volumetric%20Cloudscapes%20of%20Horizon%20-%20Zero%20Dawn%20-%20ARTR.pdf)); slide text extracted by me | **First-party** | The weather map's channels, types, layers, wind |
| **S2** | A. Schneider, "Nubis, Evolved: Real-time Volumetric Clouds for Skies, Environments and VFX", SIGGRAPH 2022 Advances course ([slides](https://advances.realtimerendering.com/s2022/SIGGRAPH2022-Advances-NubisEvolved-NoVideos.pdf)); slide text only, the video not seen | **First-party** | NDFs, vertical profile, weather states, tropospheric bands |
| **S3** | A. Schneider, "The Real-time Volumetric Superstorms of Horizon Forbidden West", GDC 2022; [Guerrilla's GDC 2022 page](https://www.guerrilla-games.com/read/guerrilla-at-gdc-2022) and [schneidervfx.com](https://www.schneidervfx.com/) (summary only; slides not read) | First-party summary | Superstorms |
| **S4** | meteoblue, ["How meteoblue Powers Weather in Microsoft Flight Simulator"](https://business.meteoblue.com/articles/microsoft-flight-simulator-partnership-meteoblue) | **First-party** (the data provider) | MSFS data grid |
| **S5** | Microsoft, [Flight Simulator SDK, "Weather Definitions"](https://docs.flightsimulator.com/html/Content_Configuration/Flights_And_Missions/Weather_Definitions.htm) (read through a search summary; not opened in full) | **First-party** | Cloud layer fields |
| **S6** | MSFS forums, ["5 years in and pretty much zero improvements to clouds"](https://forums.flightsimulator.com/t/5-years-in-and-pretty-much-zero-improvements-to-clouds/637016?page=9) and related threads | **[community]** | MSFS cloud sources (unofficial) |
| **S7** | PC Gamer, ["Here's how Microsoft Flight Simulator creates its realistic weather"](https://www.pcgamer.com/heres-how-microsoft-flight-simulator-creates-its-realistic-weather/) | Press; the page body did not load, so only the search summary was used | MSFS (unverified) |
| **S8** | Minecraft Wiki, ["Weather"](https://minecraft.wiki/w/Weather) | Wiki that records the game's rules | Rain and snow rules, timers |
| **S9** | Valheim Wiki, ["Environment"](https://valheim.gamecore.wiki/en/game_mechanics/environment/) (and the [Fandom page](https://valheim.fandom.com/wiki/Environment), which returned HTTP 402) | **[community]** | Per-Biome lists, wind, forced weather, determinism |
| **S10** | [valheim.tools weather forecast](https://www.valheim.tools/weather) (read through a search summary) | **[community]** | The 666 s period, the shared roll |
| **S11** | Terraria Wiki, ["Rain"](https://terraria.wiki.gg/wiki/Rain) (cites the 1.4.4.9 and 1.4.5.8 source) | Wiki that records the game's code | Rain timing and chance |
| **S12** | Star Citizen Wiki, ["Planet Tech v4"](https://starcitizen.tools/Planet_Tech_v4) | **[community]**; records CIG's notes, but links its own pages | Temperature and humidity maps, the weather texture |
| **S13** | WMO International Cloud Atlas, [windward](https://cloudatlas.wmo.int/en/orographic-influences-on-the-windward-side.html) and [leeward](https://cloudatlas.wmo.int/en/orographic-influence-on-the-leeward-side.html) orographic influence, and NWS Houston/Galveston training pages (via search summaries) | **First-party** (WMO, NWS) | Cap, lenticular, windward and leeward |
| **S14** | No Man's Sky Wiki, ["Weather"](https://nomanssky.fandom.com/wiki/Weather) (via a search summary) | **[community]** | Storms per Biome |
| **S15** | A. Vlachos (Valve), ["Water Flow in Portal 2"](https://advances.realtimerendering.com/s2010/Vlachos-Waterflow(SIGGRAPH%202010%20Advanced%20RealTime%20Rendering%20Course).pdf), SIGGRAPH 2010 Advances course (via a search summary of the two-phase blend) | **First-party** | Two-phase blending |
| **S16** | NWS, [Radiation Fog](https://www.weather.gov/safety/fog-radiation), [Glossary: fog](https://w1.weather.gov/glossary/index.php?word=fog) and the [Houston fog guide](https://www.weather.gov/media/zhu/ZHU_Training_Page/fog_stuff/fog_guide/fog.pdf) (via a search summary) | **First-party** | Fog kinds |
| **S17** | NOAA/NWS JetStream, [Cloud Chart](https://w2.weather.gov/jetstream/cloudchart) and [The Four Core Types of Clouds](https://w2.weather.gov/jetstream/corefour) (via a search summary) | **First-party** | Cloud heights |
| **S18** | B. Stull, [*Practical Meteorology*, ch. 13 "Extratropical Cyclones"](https://www.eoas.ubc.ca/books/Practical_Meteorology/mse3/Ch13-Cyclones.pdf) (via a search summary); the Springer Encyclopedia of World Climatology entry for the size | Textbook | Cyclone size, life and speed |
| **S19** | R. Wood, ["Stratocumulus Clouds"](https://journals.ametsoc.org/view/journals/mwre/140/8/mwr-d-11-00121.1.xml), *Monthly Weather Review* 140(8), 2012 (via a search summary) | **First-party** (a review paper) | Stratocumulus decks |
| **S20** | NSSL, [Severe Weather 101: Thunderstorm Types](https://www.nssl.noaa.gov/education/svrwx101/thunderstorms/types/); NWS [Spotter's Field Guide](https://www.weather.gov/spotterguide/types); NWS Houston thunderstorm slides (via a search summary) | **First-party** | Storm sizes and lives |
| **S21** | WMO Cloud Atlas, ["Cumulus"](https://cloudatlas.wmo.int/en/explanatory-remarks-and-special-clouds-cumulus.html), NOAA JetStream "Ten Basic Clouds" and an AMS *Journal of Climate* boundary-layer climatology (via a search summary) | **First-party** | The diurnal cycle of cumulus |
| **S22** | Met Office, [Air masses and weather fronts, factsheet 10](https://www.metoffice.gov.uk/binaries/content/assets/metofficegovuk/pdf/research/library-and-archive/library/publications/factsheets/factsheet_10-air-masses-and-weather-fronts_2023.pdf); rain-band studies in *J. Atmos. Sci.* and *Mon. Wea. Rev.* (via a search summary) | **First-party** | Front speeds and widths |

Many of the meteorology figures reached me through a search summary of the page, not the page itself; the figures are as the summary gave them and should be checked against the page before an ADR leans on one.

## What this research does not settle

- Altitudes of the layers (the owner's call, in #320).
- Whether the lattice's storm kinds are tuned by look-dev or authored in a table.
- Sound (rain, wind, thunder): a separate ticket against `voxel-audio.md`.
- The cost of drawing the clouds. #136 asks for a 4090 spike; this ticket measured nothing.
