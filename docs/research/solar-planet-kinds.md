# How a seed becomes Planets that really differ

Research for ticket #614 of the map #602 (2026-12-27). Marks used below: **[source]** a source
states it; **[calc]** worked out here, with the sum; **[infer]** our reading or proposal;
**[not found]** looked for and not found.

## Short answer

1. **Draw few numbers and derive the rest.** The accretion generators draw a star, an orbit and a
   mass, then compute heat, air, water, ice and day length from them, in that order. The block game
   closest to us (Advanced Rocketry) draws air, orbit and gravity, and derives heat, day length and
   biomes. **[source]**
2. **No source gives a number of kinds after which it all looks the same.** What the sources agree on
   is that new numbers are not new places: a difference counts only if a player can *sense* it.
   The complaints are about repeated content (the same terrain pieces, the same core
   assets), not about too few values being drawn. **[source]**, then **[infer]**
3. **The start is protected by restriction, not luck.** No Man's Sky keeps a list of biomes allowed
   for the start Planet, Astroneer always starts on the same hand-set Planet, PlanetSmith on an
   Earth-like one. StarGen guarantees nothing: you filter its output and roll again. **[source]**

## What it means for us

All **[infer]**.

- **Deal kinds, don't roll them.** Six kinds are in the spec and 3 to 6 Planets are not home. Rolled
  independently from the 5 non-temperate kinds, a repeat is likely (52 % with 3 Planets, 81 % with
  4, 96 % with 5; sum below). Shuffle the kinds and deal them without replacement.
- **Home is a narrow draw, not a reroll.** Its numbers come from a band where today's Spawn rules
  already work. This matches ADR 0015 and `planet/spawn.rs` (the seed is not rerolled, the land is
  not reshaped).
- **Name the kind from a few axes** (heat × water × air), as SpaceEngine does, so that two Planets
  of one kind still differ along the other axes.
- **Physics is for flavour.** At 50 to 200 km and 9.8 m/s² no Planet of ours could hold air (sum
  below), so air and water are drawn or dealt, and only heat follows the orbit.
- **Each axis needs something to see.** Today's Climate can take most of the numbers cheaply, but
  the Biome table is Earth-only: without new rows, land and sky, an alien or volcanic Planet is a
  recoloured Earth. That content is the real cost, not the drawing.

**One choice to make in the talk** (#602): *kind first* (deal the kinds, order them by heat, give
them orbits, then draw each number inside the kind's band) or *physics first* (draw orbits and air,
and let the kind fall out, as StarGen does). Kind first guarantees variety; physics first can give
four ice Planets. We would take kind first.

## Which numbers are drawn, in which order

### StarGen (accretion)

Source code: [C port of Burrows' StarGen](https://github.com/zakski/accrete-starform-stargen/tree/f029fbf06bbedb6dbedbaee43c3686a8a1d3745d/originals/burrows/src/main/c),
Apache-2.0. All **[source]**.

Per system ([`generate_stellar_system`](https://github.com/zakski/accrete-starform-stargen/blob/f029fbf06bbedb6dbedbaee43c3686a8a1d3745d/originals/burrows/src/main/c/stargen.c#L347)):
star mass (0.7 to 1.4 solar if not given) → luminosity → "ecosphere" radius `sqrt(luminosity)` →
star lifetime → accretion of Planets from a dust disc (random orbit and eccentricity) → system age
(1 to 6 billion years, capped by the star's life).

Per Planet ([`generate_planet`](https://github.com/zakski/accrete-starform-stargen/blob/f029fbf06bbedb6dbedbaee43c3686a8a1d3745d/originals/burrows/src/main/c/stargen.c#L555)),
in order: orbit zone and period → axial tilt (grows with distance, plus spread) → temperature of the
upper air → core radius, density, radius, surface gravity → which gases it holds → day length (from
mass, radius and tidal braking over the age; it can lock to the star) → escape velocity →
greenhouse or not → gas inventory → surface pressure → boiling point → surface temperature, iterated
with water, cloud, ice and albedo until they settle → **type**.

The type is a label read off the result
([rules](https://github.com/zakski/accrete-starform-stargen/blob/f029fbf06bbedb6dbedbaee43c3686a8a1d3745d/originals/burrows/src/main/c/stargen.c#L750-L795)):
almost no pressure → rock; very high with hydrogen kept → gas dwarf; tide-locked → "1Face";
water ≥ 95 % → water; ice ≥ 95 % → ice; water > 5 % → terrestrial; hotter than boiling → Venusian;
thin air → Martian; below freezing → ice.

Useful formulas ([`enviro.c`](https://github.com/zakski/accrete-starform-stargen/blob/f029fbf06bbedb6dbedbaee43c3686a8a1d3745d/originals/burrows/src/main/c/enviro.c#L447)):
water share = `min(1, 0.71 × volatiles/1000 × (R_earth/R)²)`; ice share = `((328 − T)/90)⁵`, capped
at 1.5 × water and at 1.

### Advanced Rocketry (Minecraft)

Source: [`DimensionManager.java`](https://github.com/Advanced-Rocketry/AdvancedRocketry/blob/c5cd5af62fc07cd4e0d24f06a16033f181c47c04/src/main/java/zmaster587/advancedRocketry/dimension/DimensionManager.java#L246-L326). All **[source]**.

- **Drawn:** air pressure, orbit distance (then nudged until at least 4 units from every other
  Planet), gravity (0.05 to 1.3), orbit angle and two tilt-like angles; 1 airless Planet in 5 may
  get a liquid-oxygen ocean; 1 in 10 a random sea level; rings 1 in 50; sky colour (random, shifted
  by temperature).
- **Derived:** temperature from star, distance and pressure
  ([formula](https://github.com/Advanced-Rocketry/AdvancedRocketry/blob/c5cd5af62fc07cd4e0d24f06a16033f181c47c04/src/main/java/zmaster587/advancedRocketry/util/AstronomicalBodyHelper.java#L92):
  `T_star × sqrt(R_star / 2a) × 0.7^0.25 × max(1, 1.125 × (P/100)^0.25)`); day length from
  gravity alone (`(1/g)³ × 24000` ticks); the
  [biome list](https://github.com/Advanced-Rocketry/AdvancedRocketry/blob/c5cd5af62fc07cd4e0d24f06a16033f181c47c04/src/main/java/zmaster587/advancedRocketry/dimension/DimensionProperties.java#L1072)
  from temperature and pressure classes (six temperature bands, five pressure bands).
- **Spread is forced by index**
  ([loop](https://github.com/Advanced-Rocketry/AdvancedRocketry/blob/c5cd5af62fc07cd4e0d24f06a16033f181c47c04/src/main/java/zmaster587/advancedRocketry/dimension/DimensionManager.java#L708-L742)):
  the two base values cycle with the Planet's index. The call passes them in the reverse order of
  the method's parameters, so in effect the index picks the base air (170, 30 or 100) and the base
  distance (75, 0 or 120).

### No Man's Sky

Data layouts reverse-engineered by the community ([MBINCompiler](https://github.com/monkeyman192/MBINCompiler/tree/00532d66edfb28781cabeed95417f4a137f61c2e/libMBIN/Source/NMS),
**not** an official source). They show fields, not the order of drawing or the odds.

- The input to one Planet's generator is small
  ([`GcPlanetGenerationInputData`](https://github.com/monkeyman192/MBINCompiler/blob/00532d66edfb28781cabeed95417f4a137f61c2e/libMBIN/Source/NMS/GameComponents/GcPlanetGenerationInputData.cs)):
  seed, biome, biome subtype, size (large, medium, small, moon, giant), star type, two substances
  and a few flags (rings, continents, "prime", kind of system). **[source]** So the **biome is chosen
  first** and colours, weather, hazard, water, life and clouds follow it. **[infer]**
- Outputs include weather type, storm frequency, day, dusk and night colours, temperature,
  radiation, toxicity, resources, buildings. **[source]**
- Star colour weights the biomes. The [community wiki's table](https://nomanssky.miraheze.org/wiki/Biome)
  (game version 5.54, relative weights) gives a normal yellow system Lush 2, Dead 2 and 1 each for
  Toxic, Scorched, Irradiated, Frozen and Barren; red, green, blue and purple systems add the
  exotic kinds. **[source]** So Lush and Dead are 2/9 = 22 % each there. **[calc]**
- The developer's own account: everything comes from one seed, computed when the player is near,
  with hand-made art parts varied by the generator
  ([Wikipedia](https://en.wikipedia.org/wiki/No_Man%27s_Sky)). **[source]**

### Elite Dangerous

- Frontier's generator simulates the system's birth: material, age, neighbours and nearby stars,
  stepped through time, lighter material pushed outward
  ([PC Gamer, quoting a Frontier programmer](https://www.pcgamer.com/the-mind-bending-science-behind-the-planets-of-elite-dangerous/)). **[source]**
- A scanned body reports class, atmosphere and its gases, volcanism, gravity, temperature,
  pressure, ice/rock/metal shares, tidal lock, tilt, rotation period, orbit and rings; a star
  reports type, mass, radius, age and luminosity
  ([journal](https://elite-journal.readthedocs.io/en/latest/Exploration.html), a community copy of
  Frontier's [manual](https://hosting.zaonce.net/community/journal/v34/Journal_Manual_v34.pdf)). **[source]**
- The [value lists](https://elite-journal.readthedocs.io/en/latest/Appendix.html) have 19 planet
  classes (gas giants included), 21 atmosphere classes, and volcanism as none or 7 magma and 7
  geyser types, each minor or major. **[source]**, counted here.

### SpaceEngine

The kind is a name built from four axes
([manual](https://spaceengine.org/manual/making-addons/scenario-scripts/),
[2017 post](https://spaceengine.org/news/blog170924/)): **temperature** (frigid, cold, cool,
temperate, warm, hot, torrid) × **volatiles** (airless, arid, lacustrine, marine, oceanic,
superoceanic) × **mass** × **bulk make-up**. **[source]**, read through search excerpts: the manual
refused our fetch (HTTP 403). The Kelvin limits of the temperature classes we only found on
third-party pages, so we don't give them.

### Games with no random Planets

- **Starfield:** more than a thousand Planets built from generated land and placed set pieces; we
  found no published list of what is drawn. **[not found]**
- **Astroneer:** a fixed set of hand-set bodies ([wiki](https://astroneer.wiki.gg/wiki/Planets)):
  Sylva (start, easy), Desolo, Calidor, Vesania, Novus, Glacio, Atrox. They differ in resources,
  gases, sun and wind power, power-gateway cost, day and night, plants; full Planets share one size
  and gravity, moons are half the diameter. **[source]**
- **Outer Wilds:** hand-made, no seed. It began as a roguelike idea and moved to a set system
  ([interview](https://medium.com/@cordialkobold/interview-with-alex-beachum-creative-director-of-outer-wilds-a01bb9631e20)):
  points of interest are spread over the worlds, each with its own rule. **[source]**
- **PlanetSmith:** a [simulated climate](https://planetsmith.world/) puts deserts, rainforest,
  tundra and ice from temperature, rainfall, height and latitude
  ([Steam page](https://store.steampowered.com/app/2539340/PlanetSmith/)); other bodies are harsher,
  with odder creatures and better resources, some with molten oceans or maze-like ground over the
  whole globe. **[source]** Which numbers it draws per Planet: **[not found]**.

## How many kinds before it looks the same

No source gives a count. **[not found]** What we have:

- Kate Compton calls it the
  ["10,000 bowls of oatmeal" problem](https://galaxykate0.tumblr.com/post/139774965871/so-you-want-to-build-a-generator):
  every bowl is unique and nobody can tell. *Perceptual differentiation* (this is not the last one)
  is easier; *perceptual uniqueness* (this one is memorable) is far harder. The advice: let most be
  background and make a few vivid. **[source]**
- **No Man's Sky** at launch was called repetitive; the reused core assets were quickly exhausted.
  Later updates reworked planet generation (NEXT, Origins, Worlds I and II) and added kinds
  ([Wikipedia](https://en.wikipedia.org/wiki/No_Man%27s_Sky)). **[source]**
- **Starfield:** a former Bethesda designer, Bruce Nesmith:
  ["when the planets start to feel very samey"](https://frvr.com/blog/starfield-designer-says-sci-fi-rpg-still-a-great-game-but-procedural-generation-stopped-fallout-elder-scrolls/)
  is where it falls apart. A former Bethesda artist, Nate Purkeypile,
  [called the planet count a mistake](https://www.vgchartz.com/article/468695/veteran-bethesda-artist-on-starfield-having-1000-planets-i-dont-think-this-is-a-good-idea/). **[source]**
- **Elite Dangerous (Odyssey):** a
  [long forum thread](https://forums.frontier.co.uk/threads/new-planet-tech-is-killer-of-exploration-all-terrain-is-tiling-repeating-not-procedural-random.577719/)
  says the same craters and terrain pieces recur on one Planet and across Planets; others there
  disagree. **[source]**, read through search excerpts only (the forum refused our fetch).
- **Praise** goes to Outer Wilds, with six hand-made bodies: reviewers praised how unique and
  varied they are ([Wikipedia](https://en.wikipedia.org/wiki/Outer_Wilds)). **[source]**

So with 4 to 7 Planets we are on the few-and-vivid side: each can differ in something a player
notices from orbit and on foot (land shape, sky, what grows, a rule of its own), if we build that
content. **[infer]**

## Against unusable or boring results, and the start

| Game | Guard | Start |
|---|---|---|
| StarGen | None in generation; output filters ([`main.c`](https://github.com/zakski/accrete-starform-stargen/blob/f029fbf06bbedb6dbedbaee43c3686a8a1d3745d/originals/burrows/src/main/c/main.c#L111-L113): habitable, 2+ habitable, earthlike) | none |
| Advanced Rocketry | Values clamped, orbits kept apart, bases forced apart by index | the fixed Overworld system, outside this draw **[infer]** |
| No Man's Sky | Weights per star colour; special system classes, one named `GameStart` | [`ValidStartPlanetBiome`](https://github.com/monkeyman192/MBINCompiler/blob/00532d66edfb28781cabeed95417f4a137f61c2e/libMBIN/Source/NMS/GameComponents/GcBiomeFileList.cs), a list of allowed biomes (its contents are game data we did not read) |
| Astroneer | Hand-set | always Sylva |
| PlanetSmith | Climate simulation | an Earth-like Planet (Creative can pick) |

All **[source]** unless marked. Players report that No Man's Sky usually starts them on a *hazardous*
Planet; we found no official statement. **[not found]**

The repeat odds in "What it means for us": kinds rolled independently and evenly from 5, chance of
at least one repeat among n Planets = `1 − 5!/(5−n)!/5ⁿ` → n = 3: 1 − 60/125 = 52 %; n = 4:
1 − 120/625 = 81 %; n = 5: 1 − 120/3125 = 96 %; n = 6: 100 %. **[calc]** With 7 Planets, 6 are not
home, so one kind must repeat.

## The planet science worth borrowing

- **Heat from the orbit.** Advanced Rocketry uses `T_star × sqrt(R_star / 2a)`; StarGen uses
  `sqrt(r_eco / a)` with `r_eco = sqrt(L)`, L the star's luminosity. **[source]** So heat goes with
  `L^0.25 / sqrt(a)`. **[calc]** It needs only `sqrt`, which ADR 0003 allows.
- **Habitable zone.** Its edges are at `d = sqrt(L / S_eff)` AU
  ([Kopparapu et al. 2013](https://arxiv.org/abs/1301.6674), eq. 3). For the Sun, S_eff 1.0140 and
  0.3438 give 0.99 and 1.70 AU. **[source]**, check **[calc]**: `1/sqrt(1.0140)` = 0.993,
  `1/sqrt(0.3438)` = 1.705.
- **Who keeps air.** Bodies with air and without divide along insolation ∝ escape velocity⁴, the
  "cosmic shoreline" ([Zahnle & Catling 2017](https://arxiv.org/abs/1702.03386)). **[source]**
  Ours: `sqrt(2 × 9.8 × 100 000)` = 1.40 km/s at 100 km radius, against
  `sqrt(2 × 9.8 × 6 371 000)` = 11.17 km/s for Earth; `(1.40/11.17)⁴` = 0.00025, so it would keep
  air only under 1/4000 of the starlight Earth could stand on the same line. **[calc]** Air on our
  Planets is fiction; draw it.
- **Size from mass.** Rocky worlds follow `R ∝ M^0.279` up to about 2 Earth masses
  ([Chen & Kipping 2017](https://arxiv.org/abs/1603.08614)). **[source]** Not needed: we draw the
  radius and fix gravity.

## What our generator takes today

Read from this branch (`origin/main`, 582c654d). **[source]**

- Inputs to the world map are **seed, size and radius** only (`world_map.rs`,
  `radius_km_from_seed`, `WorldMap::with_radius`; drawn radius 50 to 200 km).
- Water share is a constant, `OCEAN_SHARE = 0.55` (`world_map/landform.rs:43`).
- Climate is constants in `world_map/climate.rs`: sea-level temperature by sine latitude (30 °C to
  −30 °C), `LAPSE_RATE` 6.5 °C/km, rain zones by latitude (`ZONES`), wind belts
  (`TRADE_WINDS_END`, `WESTERLIES_END`), `WET`. `climate::key()` hashes them for the cache, so a
  per-Planet value must go in that hash.
- Stored temperature is a byte over **−50 to 50 °C** (`biomes.rs:31-32`), clamped outside.
- `SNOWLINE_METRES` 1000 (`biomes.rs:224`). The Biome table has 26 rows, all Earth-like.
- Axial tilt is a render constant, 23° (`render/src/daylight.rs:75`). Climate doesn't read it
  (Season shifts Weather and shading, never Climate). Day length is the World clock's setting.
- Gravity is a sim config value, 9.8 m/s² by the spec.
- The air is already a value struct, `Atmosphere` (`render/src/atmosphere.rs`): scattering colour,
  heights, haze, sun colour. Changing it per Planet doesn't touch terrain or `GENERATOR_VERSION`.

## Numbers worth drawing for us

All **[infer]**; ranges are left to the talk.

| Number | Drawn or follows | What a player sees | Can today's Climate or generator take it? |
|---|---|---|---|
| Star luminosity and colour | drawn once per system | light colour, how far the green band lies | colour: render only (`sun_light`) |
| Orbit distance | drawn per slot, spaced apart | size of the sun, order of the Planets | no orbit input yet |
| Kind (temperate, desert, ice, ocean, volcanic, alien) | dealt without repeat; home is temperate | what it looks like from orbit | no |
| **Heat** (°C offset, pole-to-equator span) | from L and distance, plus air; kept inside the kind's band | snow, desert, forest | **yes, small change** to `SEA_LEVEL_TEMPERATURE`; clips at ±50 °C |
| **Water share** | dealt by kind, drawn in band | seas and continents | **yes, small change** to `OCEAN_SHARE` (landform, so it moves the land) |
| **Wetness** (rain multiplier) | drawn; low on desert, none on airless | green or bare | **yes, small change** to `ZONES`/`WET` |
| Air amount | dealt by kind | sky, haze, clouds, need for a suit | render yes (`Atmosphere`); Climate has no air input (lapse rate and wind are the nearest) |
| Ice and snowline | follows heat and water | caps, sea ice, snow peaks | follows from heat; `SNOWLINE_METRES` is fixed |
| Radius | drawn (today) | size of the horizon, travel time | **yes, already** |
| Gravity | fixed 9.8 by spec; per kind only if the spec changes | jumping, building | sim config, not Climate |
| Axial tilt | drawn | seasons, polar day | render only |
| Day length | drawn in a playable range; a Moon is locked to its Planet | pace of night | World clock, not Climate |
| Volcanism | dealt by kind | lava, ash, vents | no; needs new landforms and Materials |
| Colour set (ground, water, plants) | drawn per Planet from hand-picked sets | the strongest "another world" cue | no; Biome and render data |
| Age | not drawn; only if it drives craters or erosion | nothing by itself | no |
| Rings, Moons | drawn, rare | the sky | render and orbit work |

## Open points and what we couldn't find

- Does "4 to 7 Planets" count Moons? The kind arithmetic above assumes it counts Planets that orbit
  the star.
- One star or twins is open again on the map; twins change the heat sum (add the two L).
  **[infer]**
- No official statement on No Man's Sky's drawing order or start rules, none on
  Starfield's per-Planet numbers, and none on PlanetSmith's. **[not found]**
- No study or developer talk giving a number of kinds at which Planets start to feel alike.
  **[not found]**
- Galacticraft and Ad Astra (other Minecraft space mods) were not read.
