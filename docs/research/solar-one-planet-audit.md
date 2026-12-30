# What our code assumes about one Earth-like Planet

Research for [#618](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/618) of the Solar system map [#602](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/602). Written 2026-12-27.

This is an audit by reading. Nothing was built, run or timed. Every link goes to commit `582c654d` (main on that day, generator 36).

How claims are marked:

- A link to a line means the code or doc says so.
- **(calc)** means I worked it out, with the sum shown.
- **(inferred)** means it follows from the code but nobody has tested it.

## Summary

**The Planet is already a value, but only a small one: a seed and a radius.** Several Planets can exist in one process today. What makes a Planet Earth-like is compiled in as constants and process-wide tables. What makes it the *only* Planet is that everything around it (scene, loader, server, messages, air) holds one of it, centred on the coordinate origin.

| Area | Works today | Easy to open up | Deep |
|---|---|---|---|
| Generator | seed, radius, map size | sea share (about 0.1 to 0.9), temperature, rain, plate and Province counts, molten core share | dry Planets, seas that are not water, Biome, Province and Material tables per Planet, volcanoes, plant kinds |
| Size | 25 to 200 km | down to about 12 km with no code change to the maths; map size by radius | above about 220 km (heights), above 830 km (scene and Edits), below 12 km (another generator) |
| Light and sky | air is a plain struct, scaled by radius | air colour and thickness per Planet, tilt, Year | a second sun, a Moon that is a real body, no air at all, seeing another Planet's air |
| Space | each Planet can keep its own origin | gravity, Planet id in messages | drawing two Planets in one frame, handing over residency, one absolute clock |

**The three assumptions that are hardest to undo:**

1. **One Planet, centred on the origin, per scene, loader, store and server.** "Up", the horizon, the air, the clouds and Edits all read the origin as the Planet's centre.
2. **One sun, given as a direction and a time of day, not a place.** It has one slot in the shaders, one channel in the denoiser, one disc in the Reference and one cylinder of shadow in the air. The Moon is a disc painted opposite it.
3. **Earth is the generator, not a setting of it.** Climate, seas of water, plate tectonics and the Biome tables are constants, and a Planet's whole identity is its seed and radius.

**What it means for us:**

- **Keep every Planet's own frame, with its centre at the origin.** Do not move Planets inside one frame. Then assumption 1 becomes "add a Planet id and a transform between frames", and the generator, `sim`, the horizon and the air keep their maths.
- **Three formats should be settled before saves (#62) and the wire codec (#182):**
  - a Planet id in every message that names a place; there is none today;
  - a Planet's parameters, or the rule that derives them from the Save's seed;
  - a World clock in absolute seconds. Today it counts days of one length.
- **A Planet description passed to the generator is the main refactor.** It would hold sea, heat, rain, tilt, liquid, air and which tables to use, and it must be part of the cache key. The numbers in it are easy; per-Planet tables are the large part.
- **Disk and build time cost more than memory.** Each World map is 1.6 GB. The measured build is 126 s on 14 threads and 328 s on the low-end profile, well over the 80 s and 160 s that ADR 0016 expected. The cache folder keeps only three maps, fewer than one Save needs.
- **A cheap saving:** give small Planets smaller maps. A 50 km Moon at 2048² has the same 38 m texel as the home Planet and takes 0.4 GB, a quarter (calc, below).
- **Twin stars are the most expensive wish on the map for the renderer.** Changing the air's colour, the length of day or gravity is cheap by comparison.

## 1. Generator

### How a Planet is made today

The inputs are [a seed, a map size and a radius](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L1073). The radius itself [comes from the seed](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L135) when the player sets none. There is no Planet index, so a Save's second Planet has no seed or radius rule yet.

Results live on the `WorldMap` value, and a `Planet` [is made from a shared map](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L500). So holding several Planets in one process already works. Two things are process-wide instead: the [relief preset](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/drama.rs#L116), which only the bench uses, and the tables described below.

### What is fixed

| Property | Where | Today | To make it a number per Planet |
|---|---|---|---|
| Amount of sea | [`landform.rs:43`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/landform.rs#L43) | 55% of the area | **Easy from about 0.1 to 0.9 (inferred). Zero is deep**, see below |
| Heat | [`climate.rs:42`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/climate.rs#L42), [`climate.rs:37`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/climate.rs#L37) | a table by latitude (30 °C to −30 °C) and 6.5 °C a km | **Easy**: an offset and a scale. The [stored range is −50 to 50 °C](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/biomes.rs#L31), so hotter and colder places clamp |
| Rain | [`climate.rs:68`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/climate.rs#L68), [`climate.rs:93`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/climate.rs#L93) | Earth's rain zones by latitude; moisture comes only off the sea | A scale is **easy**. Rain without sea is **deep** |
| Winds | [`climate.rs:82`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/climate.rs#L82) | trade winds to 30°, westerlies to 60° (sines 0.5 and 0.866) | **Easy** as numbers, but [the Weather reads the same two](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/weather.rs#L25) |
| Ice | [`planet.rs:221`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L221), [`planet.rs:1052`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L1052) | 0.6 m of sea ice where the Biome row says so | Thickness is **easy**. An ice shell over an ocean is **deep** |
| Spin axis | [`world_map.rs:1329`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L1329) | the y axis: latitude is `direction[1]` | **Leave it.** Tilt the Planet's frame, not the map |
| Tilt | [`daylight.rs:75`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/daylight.rs#L75) | 23°, in the renderer; the generator has none | **Easy** for light. The Climate does not depend on tilt at all, so a strongly tilted Planet would need a new temperature curve |
| Day length | [`world_clock.rs:29`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/world_clock.rs#L29), [`weather.rs:29`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/weather.rs#L29) | 1,800 s; a field on the clock but a constant in the Weather | **Easy**, in both places |
| Relief | [`world_map.rs:157`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L157), [`world_map.rs:160`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L160) | 8 km up, 4 km down, scaled by radius | **Easy up to 8.19 km**, the [limit of the stored height](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L82) (calc: 32,767 ÷ 4 units a metre) |
| Land shapes | [`landform.rs:501`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/landform.rs#L501), [`landform.rs:503`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/landform.rs#L503), [`landform.rs:508`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/landform.rs#L508) | tuned constants | **Easy** one by one; the look of each needs trials |
| Plates | [`plates.rs:31`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/plates.rs#L31), [`plates.rs:45`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/plates.rs#L45), [`plates.rs:48`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/plates.rs#L48) | 36 plates and 8 continents at the model size, 48% continental | Counts are **easy**. A Planet without plate tectonics is **deep**: relief is built from the plates |
| Erosion | [`erosion.rs:126`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/erosion.rs#L126) to [`erosion.rs:140`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/erosion.rs#L140) | rivers carve every Planet | Strengths are **easy** (rain-free Planets need it near off) |
| Volcanoes | [`world_map.rs:1470`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L1470) | the list is always empty, "none until #299" | **Not built** |
| Molten core | [`planet.rs:135`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L135) | a fifth of the radius | **Easy** |
| Provinces | [`provinces.rs:17`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/provinces.rs#L17), [`provinces.rs:352`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/provinces.rs#L352) | 8 kinds, an enum matched to a compiled-in table; [15 to 40 a Planet](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/provinces.rs#L372) | The count is **easy**. New kinds, or a different set per Planet, are **deep** |
| Biomes | [`biomes.rs:27`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/biomes.rs#L27) | 26 rows compiled in, one table for the process | **Deep**, see below |
| Plant kinds | [`kinds.rs:14`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet/trees/kinds.rs#L14), [`kinds.rs:41`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet/trees/kinds.rs#L41) | 22 kind names and 7 cover kinds in Rust | **Deep**: each kind is code. #602 covers this under how life is grown |
| Colours | [`lib.rs:19`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/materials/src/lib.rs#L19), [`lib.rs:259`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/materials/src/lib.rs#L259) | one Material table for the process | **Medium**: a tint per Planet is a shading change. New rocks are new rows |

### The deep ones

**A dry Planet.** Setting the sea share to 0 fails in two ways:

- Sea level is [placed from a histogram](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/landform.rs#L888). A share of 0 stops at its first bin, which puts sea level at the lowest height the format can hold and pushes every height to the upper limit (inferred).
- All moisture comes off the sea, so there would be almost no rain anywhere.

It needs its own path: a height datum with no water, and moisture from something else.

The same datum matters outside the generator. The renderer's horizon cap [relies on the ground never being below sea level](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/lod.rs#L582), because it uses the sea-level sphere as what hides things. On a dry Planet with basins below the datum it could hide ground that should be seen (inferred). Setting the renderer's sphere at the lowest ground would be safe but hides less.

**Seas that are not water.** Below sea level the air is always water: there is one [WATER material](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L131) and [one sea level, 0](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L153). Lava or methane seas touch the generator, the water shaders and M4's Fluids.

**Tables per Planet.** `biomes::table()` is [one static for the process](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/biomes.rs#L619), read directly from the World map, the ground, the Spawn, Formations, water and trees. The nearest Climate point always wins, so a hotter or drier Planet does not fail: it gets the closest Earth Biome. That is a useful first step (one table, more rows), but every Planet then shares one pool of at most 256 rows, since a Biome id is a byte. The surface Materials are also [fixed ids in code](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L116), 3 to 16.

**The sun in the ground.** Crystals grow on [slopes that face the equator, "the sun's side"](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet/crystals.rs#L8). With twin stars or a large tilt that is only a look, not a fault.

### Identity

The cache file is [named by seed and radius](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/cache.rs#L139), and its header adds the generator version, a hash of the build's constants and the map size. Any new parameter must join that key, the Save and the message a client gets on joining. Otherwise two different Planets share one file, or a client generates different ground from the server, which ADR 0003 forbids.

## 2. Size

### The limits in the code

| Limit | Value | Where | What happens past it |
|---|---|---|---|
| Player's range | 25 to 200 km | [`scaling.rs:61`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/scaling.rs#L61), [`scaling.rs:68`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/scaling.rs#L68), checked only [by the client's flag](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/main.rs#L130) and [the Planet panel](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/main.rs#L1333) | Refused; the generator itself accepts more |
| Seed's range | 50 to 200 km | [`scaling.rs:65`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/scaling.rs#L65) | |
| Least radius | just over 12 km | [an assert](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L1220): radius > 8 km + 4 km | Panic |
| Stored height | ±8.19 km | [`world_map.rs:82`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map.rs#L82) | [Clamped](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/landform.rs#L918): flat summits |
| Scene bound | 838.9 km | [`scene.rs:173`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/scene.rs#L173): 2²⁴ − 1 Voxels, exact in `f32` | (calc: 16,777,215 × 0.05 m) |
| Edit coordinates | 838.9 km | [`brush.rs:258`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/brush.rs#L258): 2²⁴ Voxels | Edit rejected |
| Voxel coordinates | ±107,374 km | [`coord.rs:9`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/brick-store/src/coord.rs#L9), `i32` an axis | (calc: 2³¹ × 0.05 m) |
| Pyramid drawn | 18 levels | [`lod.rs:53`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/lod.rs#L53) | Coarsest Voxel is 6.6 km |
| Pyramid storable | 20 levels | [`scene.rs:104`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/scene.rs#L104) | |

### Below 25 km

- **The curves are defined but run out of meaning.** Continent size and Climate bands are [on their lower clamps already at 50 km](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/scaling.rs#L71), and height goes on falling with the square root of the radius. At 12 km the height scale is 0.12 (calc: 0.60 × √(12 ÷ 320)), against 0.56 at 100 km.
- **The 12 km floor is stricter than it needs to be.** It uses the unscaled 8 km and 4 km, though a small Planet's relief is a fraction of that. Using the scaled relief would allow perhaps 5 km (inferred). The interior layers [subtract the same full trench](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L157), so they would need the same change.
- **The horizon gets very close** (calc: √(2 × radius × eye height), eye at 2 m). Hills would show the curve clearly.

| Radius | Horizon | Texel at 4096² | Map size for a texel of about 38 m |
|---|---|---|---|
| 5 km | 141 m | 1.9 m | 205² |
| 12 km | 219 m | 4.6 m | 491² |
| 25 km | 316 m | 9.6 m | 1024² |
| 50 km | 447 m | 19.2 m | 2048² |
| 100 km | 632 m | 38.3 m | 4096² |
| 200 km | 894 m | 76.7 m | 8192² |

(calc: texel = radius × π/2 ÷ 4096.)

- **A flat world map stops fitting.** The map holds one height for each direction. A lumpy body has places with several, or none.

### Above 200 km

- **Heights clip first, at roughly 220 km.** The pinned seed's summit at 200 km is [7,760 m](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/measurements.md?plain=1#L703), against a limit of 8,191 m. Past the clamp height grows with √radius, so 200 × (8,191 ÷ 7,760)² ≈ 223 km (calc; one seed). A lower height curve for big Planets avoids it.
- **The World map blurs.** A texel is 153 m at 400 km (calc). 8192² would be 6.4 GB a Planet, as [ADR 0016](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/adr/0016-a-4096-world-map-provinces-and-a-gully-pass.md?plain=1#L11) notes.
- **The Guard grows with the square of the radius.** From 158,398 bricks at 200 km it would be about 634,000 at 400 km (calc: × 4).
- **The pyramid runs short.** Its 18 levels were chosen so that [200 km fits the Zoom's 20 radii](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/lod.rs#L48). Past about 320 km the far side at full Zoom is beyond level 17's floor of 6,737 km (calc: 21 radii). It would still draw, with Voxels smaller than a pixel. Two more levels fit the scene's 20.
- **830 km is a hard stop** for the scene and for Edits, unless both leave `f32`-exact integers. Nothing on the map asks for it.

### The smallest Planet, and asteroids

**The smallest body for the Planet generator is about 12 km today, and I would keep 25 km as the promise** (inferred): it is the least that [ADR 0015](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/adr/0015-100-km-planets-50-200-km-per-save.md) defines the curves for.

**From 100 m to 5 km, use a different generator.** The seam exists: [`BrickSource`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/brick-store/src/lod.rs#L27) asks for "the brick at this level and coordinate" and does not know about maps, seas or Climate. An asteroid would be a second implementation:

- a 3D shape from the seed: a few merged ellipsoids, noise on the surface and craters cut out;
- two or three Materials; no World map, sea, Climate, Provinces or Weather;
- its own frame, its own Edits and its own Planet id (or body id);
- no horizon cap, unless it has a sphere that is certainly inside the ground.

It would have no build step and no file on disk (inferred). The brick store, Edits, the pyramid and the tracer work on any `BrickSource`. "Up" does not: radial up is wrong on a lumpy body, and gravity there is almost nothing, so walking needs its own rule.

Bodies between 5 and 12 km fall in a gap. The asteroid generator can reach up to them more easily than the Planet generator can reach down (inferred).

## 3. Light and sky

### One sun

| Part | Where one sun is built in |
|---|---|
| Every tracing shader | [`frame.sun`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/common.wgsl#L18) (direction and disc size) and [`sun_radiance`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/common.wgsl#L29): one of each |
| Bounce light | [one sun weight a pixel](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/gi.wgsl#L402) times one radiance |
| Denoiser | [the sun's weight is one channel](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/denoise.wgsl#L5) of a four-channel signal, with [its own variance](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/denoise.wgsl#L404). The other three hold the bounce light |
| Reference | [one disc](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/pathtrace.wgsl#L272) in its weighting of sun rays against bounce rays |
| Air | [`sun_dir`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/atmosphere_model.wgsl#L31) and [`sun_light`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/atmosphere_model.wgsl#L37); the sky table is laid out around the sun's direction |
| Clouds | [one key light](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/clouds.wgsl#L29), which is either the sun or the Moon |
| Exposure | [one sun and its elevation](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/camera_exposure.rs#L119), plus sky and night light |
| Sun itself | [a fixed disc size](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/sun.rs#L10) |

**A second sun** therefore needs a second shadow ray, a second denoiser channel with its variance and history, a second set of sky tables, a second march through the clouds, and a sampling choice between suns in the Reference. I found nothing in our docs that measures this, so I give no cost.

A cheaper route for close twins (inferred): treat both as one light whose direction, colour and disc change as they turn round each other. When they are far apart in the sky that no longer works, because each casts its own shadow.

### One Moon, which is not a place

- The Moon is [the sun's direction plus half a turn and 15°](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/daylight.rs#L332), always full, with [a fixed brightness](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/night.rs#L19).
- It is lit by nothing and casts no eclipse. A real Moon (a Planet that orbits) needs a phase, a position and terrain.
- When the Moon is the key light it takes the sun's slot, so sun and Moon never both cast shadows.

### A sky that is a time of day

- The sky is worked out from latitude, date and time, in the camera's local frame. The time of day is [the same everywhere on the Planet](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/daylight.rs#L11), so there is no night side. Seen from space, a Planet must have one.
- A new Planet's sky is [turned to give the Spawn a good first light](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/daylight.rs#L243).
- M8 says each Planet spins and orbits. Then the sun's direction comes from positions, and the "same time everywhere" rule ends. **This changes how the game plays, not only how it looks**: a flight round the Planet would cross into night, and players far apart would see different times.
- Other Planets have no place in this sky until bodies have positions.

### One air

- The air is [a plain struct](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/atmosphere.rs#L147): scattering colours, haze, ozone, heights. Another Planet's air is another value of it, so an orange or thin sky is **easy**.
- It is [scaled with the radius](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/atmosphere.rs#L169), so that all sizes look like the approved sky.
- **No air** is not handled. Scattering of zero may well work, but there is no such path or test that I found. Exposure, night light, haze and the clouds all expect a sky.
- There is [one air, centred on the origin](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/atmosphere_model.wgsl#L9). A second Planet seen from the first gets no halo without another set of tables or a simple stand-in.
- The [clouds](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/shaders/clouds.wgsl#L27) are shells round the same centre, and the [Weather](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/weather.rs#L25) uses Earth's wind bands.

## 4. Space

| Part | What it holds today | What more Planets need |
|---|---|---|
| Voxel coordinates | [integers in the Planet's frame](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/brick-store/src/coord.rs#L16) | **Nothing**, if each Planet keeps its own frame |
| Planet settings | [one seed and radius a launch](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/main.rs#L195) | a list, from the Save's seed |
| Loading | [one Planet, one store for the client and one for the server](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/main.rs#L734) | one set for each Planet that is near |
| Scene | [one bound](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/scene.rs#L162) (it does have a centre), [always given the origin](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/main.rs#L361); [one core ball](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/scene.rs#L112) "at the Planet's centre" | a scene for each Planet that is drawn in Voxels, and a transform for each |
| Tracer | [one scene](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/tracer.rs#L866) and [one Planet radius](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/tracer.rs#L3698) | rays that visit two scenes during a hand-over |
| Horizon cap | [a sphere at the origin of the frame](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/lod.rs#L579) | one for each scene |
| Loader | [one source](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/loader.rs#L620) for all its workers | one queue shared by several sources, or a budget split between loaders |
| Guard | [planned for one Planet](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/loader.rs#L190) | a Guard each; see section 5 |
| Camera | [up is the camera's own position](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/camera.rs#L144); [flying re-levels every step](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/fly.rs#L102) | in open space there is no up: a free mode for Rockets |
| Characters | [up is the position](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/character.rs#L780), and [gravity is 9.8](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/movement.toml#L6) for all | gravity per Planet is **easy**; walking inside a moving Rocket is not |
| Brushes | [up is the Edit's centre, as integers](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/brush.rs#L299) | **Nothing**, in the Planet's own frame |
| Server | [one store and one spawn point](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/server.rs#L194), one Edit counter | one of these for each Planet with players |
| Messages | [Edit, Spawn, Input](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/net/src/lib.rs#L199) and [Applied, Rejected, Body, Leash](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/net/src/lib.rs#L245): no Planet id, seed, radius or clock | an id on each place, and a join message with the system |
| World clock | [a day number and a fraction of that day](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/world_clock.rs#L46), with [a 16-day Year](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/sim/src/world_clock.rs#L33) | absolute seconds, from which each Planet works out its own day and Year |

**The spec already promised an id.** It says that ["saves and the Edit protocol carry a Planet id"](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/spec.md?plain=1#L331). The Edit protocol does not. The [vision review](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/vision-review-2026-12-15.md?plain=1#L50) noted the same on 2026-12-15. It is cheap now: client and server run in one process, no wire codec exists, and `bins/server` is a stub that only ticks.

**Precision is in good shape.** The camera is `f64`, and the GPU gets [an integer cell and a small offset](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/camera.rs#L12). So flying between frames is a change of numbers on the processor. `i32` Voxels reach 107,000 km from a centre, which is plenty around one Planet. Whether it covers a whole system depends on the distances, which belong to another ticket. With a frame for each Planet it need not.

## 5. Cost of 4 to 7 Planets

### World maps

Measured on 14 threads of the shared dev box, and on the low-end profile with 3 build threads ([table](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/measurements.md?plain=1#L783)):

| | 100 km | 200 km |
|---|---|---|
| Build, 14 threads | 125.7 s | 132.7 s |
| Build, low end | 328.1 s | 349.2 s |
| Peak memory, 14 threads / low end | 3,727 / 3,477 MiB | 3,728 / 3,501 MiB |

The size of the Planet hardly matters; the number of texels does. For a Save (calc, from the 100 km column):

| | 4 Planets | 7 Planets |
|---|---|---|
| Disk at 4096² (1.61 GB each) | 6.4 GB | 11.3 GB |
| Build, 14 threads | 8.4 min | 14.7 min |
| Build, low end | 21.9 min | 38.3 min |

What follows:

- **ADR 0016's ["about 80 s" and "about 160 s"](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/adr/0016-a-4096-world-map-provinces-and-a-gully-pass.md?plain=1#L12) are out of date.** The measured times are 1.6 and 2.1 times that. The 4090's own build time was still pending in the doc I read.
- **Only one map can be built at a time on the low end.** One build peaks at about 3.5 GiB of the 5 GiB that is free.
- **[ADR 0010](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/adr/0010-edit-journal-and-undo.md?plain=1#L49) already has the right order**: home first, the rest in the background, nearest first. A player who flies early on a low-end machine could still arrive before the map does.
- **The cache would throw away its own Save's maps.** The folder [keeps the 3 maps used last](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/world_map/cache.rs#L64) and deletes the others. With 4 to 7 Planets each launch would rebuild some. It must count Saves, not maps, as ADR 0010's disk limit does.
- **Size the map by radius.** A 50 km Planet at 2048² has a 38 m texel, the home Planet's, at 403 MB (calc: 6 × 2048² × 16 bytes). An older 2048² build at 100 km took [19.7 s on 14 threads](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/measurements.md?plain=1#L797). The generator already takes a size; [the client always passes 4096](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/bins/client/src/mapbuild.rs#L82).
- **The memory limit is for each map, not for all.** [`map_pages_budget`](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/machine/src/lib.rs#L164) gives a map 320 MiB on the low end, and each Planet [trims its own map to that](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/planet-gen/src/planet.rs#L519). Seven open maps could keep 2.2 GiB (calc). These pages are backed by the file, so the system can drop them, but the budget should be shared.

### The Guard of each Planet

Measured on a 512² map with 12 threads on a loaded box ([table](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/measurements.md?plain=1#L715)). The 50 km and 25 km rows are my estimates, scaled by the square of the radius:

| Radius | Bricks (levels 13 to 17) | Payload | Time |
|---|---|---|---|
| 200 km | 158,398 | 17.7 MiB | 5.2 s |
| 100 km | 38,657 | 4.5 MiB | 1.3 s |
| 50 km (estimate) | about 9,700 | about 1.1 MiB | about 0.3 s |
| 25 km (estimate) | about 2,400 | about 0.3 MiB | about 0.1 s |

Seven Planets at the largest size come to 124 MiB (calc), 3% of the 4 GiB scene limit on the 4090 but 24% of the low end's 512 MiB. A more likely Save of one 200 km, three 100 km and three 50 km comes to about 35 MiB (calc: 17.7 + 13.5 + 3.3). **Memory is not the problem.** But a Guard needs the World map first, so its real price is the map.

### What must stay loaded for a Planet far away

One output pixel covers a 5 cm Voxel at [51.4 m](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/crates/render/src/lod.rs#L14) (1440p, 70°), so a pixel is 1/1,028 of the distance. For a Planet of 100 km radius, 200 km across (calc):

| Distance | Size on screen | What it needs |
|---|---|---|
| 842 km | 244 pixels | level 14 |
| 6,737 km | 31 pixels | level 17, the coarsest: about 730 Voxels over the disc you see (calc: π × 100² ÷ 6.55²) |
| 20,000 km | 10 pixels | less than a Voxel a pixel: a stand-in |
| 205,600 km | 1 pixel | a point of light |

So past about 6,700 km our pyramid has nothing coarser, and Voxels are the wrong tool. **A distant Planet needs only a small picture of itself**: colour and height at, say, 256² a face, 393,216 texels in all, or about 3 MB at 8 bytes a texel (calc; the 8 bytes are my assumption). I see two ways to get it before its full map exists:

- **Build a small World map from the same seed.** The 512² build took [6.6 s at 100 km](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/582c654d/docs/measurements.md?plain=1#L735) on the loaded box. But the map's size is part of what it generates, so a 512² map is not a shrunk 4096² one. Coastlines may differ from the real Planet's. I did not find a measurement of by how much, and it needs a trial.
- **Shrink the real map when it is done**, and show a simpler ball until then.

Approaching a Planet then goes: point, stand-in, Guard, full loading. The stand-in and Guard must agree in colour, or the change shows.

### What has to be loaded at once (inferred)

| | Planet you are on | Planet you are flying to | The others |
|---|---|---|---|
| World map mapped | yes | yes | no; file on disk |
| Guard | yes | yes | no |
| Fine shells, characters, Edits | yes | from the approach on | no |
| Stand-in picture | not needed | yes | yes, about 3 MB each |

## 6. The three hardest to undo

**1. One Planet, centred on the origin, everywhere.** It runs through `render`, `sim`, `net` and the client, and it is what makes the maths simple and exact. Undoing it by moving Planets would break exact brush directions, the horizon cap and the air's shaders at once. Going round it with a frame for each Planet keeps all of that. What remains is real work: two scenes in one frame, a shared loader budget, and the hand-over.

**2. One sun, as a direction and a time of day.** It has a slot that at least nine shader files read, a channel in the denoiser and a place in the Reference that Primary is judged by. Positions for sun, Moon and Planets are a moderate change, since the shaders only need the resulting direction. Two suns are the large one, because they reach the denoiser and the Reference.

**3. Earth as the generator itself.** The constants are easy to lift out, a few at a time, with goldens to prove that Earth stays the same. The deep parts are the process-wide tables, water as the only liquid, moisture that needs a sea and relief that needs plates. And once Saves exist, a Planet's identity (seed and radius only) is hard to widen, because every Save and client must agree on it.

## 7. What you have to decide

1. **Time of day by place.** Should real spin replace "the same time everywhere on the Planet"? It decides how shared play feels, and the World clock's format depends on it.
2. **Twin stars.** Real double shadows, or one combined light for stars that stay close together in the sky?
3. **World map size by radius.** I recommend yes: 2048² at 50 km, 4096² from 100 km up.
4. **Truly dry Planets in the first version**, or "deserts" that keep at least 10% sea? The second needs no deep change.
5. **Per-Planet Biome tables, or one shared table with more rows?** The shared table is far less work, and I recommend starting there.

## 8. What I did not check

- Nothing was run. The claims marked "inferred" (a sea share of 0, an air of 0, radii under 25 km) are from reading only.
- I did not read every constant in the erosion, tree and Formation code, nor the Reference's scheduling. They may hold more Earth-like numbers than the table lists.
- I found no measurement of a second sun, a second scene, or a small map compared with the full one. Each would need a trial after the showcase.
- I did not look at the asteroid generator's speed, or at distances between Planets.
