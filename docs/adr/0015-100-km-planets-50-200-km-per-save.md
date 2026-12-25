# 100 km Planets, 50–200 km per save

Status: accepted, 2026-12-15 (the PlanetSmith scope session). Supersedes the radius of ADR 0008; the rest of ADR 0008 stands except where this ADR says otherwise.

The home Planet's radius is **100 km**, not 320 km. Every Planet, the home Planet included, is generated procedurally and randomised per save, with a radius **between 50 and 200 km**. The Voxel stays 5 cm (ADR 0007). It was decided on 2026-12-15, when the game's scope became PlanetSmith's: a solar system of several Planets in one save, reached by rocket, with Moons and seamless flight between them (`docs/spec.md`, M8).

At 320 km one Planet is 1.3 million km² and 11 hours around at 50 m/s. A save of 4 to 7 Planets at that size multiplies everything that scales with a Planet (the world map's build and cache, the Guard, the stand-ins of the other Planets, the server's state) by the number of Planets, for ground no group of players can visit. At 100 km a Planet is 126 000 km², about 3.5 hours around at 50 m/s, and the horizon from the ground is about 630 m away. The orbital view is still of a world.

## What changes

- **The radius is per save.** The save's seed draws each Planet's radius between 50 and 200 km. The home Planet is drawn the same way; the showcase's pinned seed gives a home Planet of about 100 km. A Moon is a Planet near 50 km (`CONTEXT.md`).
- **Before saves exist, every launch draws a seed and a radius.** A chooser (a command-line flag and an in-game control) sets both; with neither, they are random. Tests, goldens, benches, look-dev and the showcase use pinned seeds and radii.
- **Budgets are measured at 200 km**, the largest radius a save can draw: the scene's MiB, the Guard and the Zoom's levels. A smaller Planet fits inside them.
- **Features are mostly metric.** Trees, Caves, strata, river widths and Formations keep their size in metres at any radius. **Continent size, peak height and the Climate's latitude bands scale gently with the radius, clamped**, so a 50 km Planet is not a single mountain and a 200 km one is not flat. The curves and their clamps are set by the shrink ticket and tested at 50, 100 and 200 km. This amends ADR 0008's "features stay metric" and its "a bigger Planet has more continents, not bigger ones".
- **The Spawn is the best spot the seed offers.** #296's temperate valley with a range in view is a preference, scored, not a requirement. The generator does not reshape the land to make a Spawn, and the seed is not rerolled to find one.

## Amended 2026-12-25: a radius can be set down to 25 km (#543)

- **Two lower limits.** A player can set a radius of **25 to 200 km** (`--radius-km`, the Planet panel). A seed alone still draws **50 to 200 km**, the same radius as before for every seed.
- **The curves run on below 50 km**: continent size and the Climate's bands stay at their 50 km clamps, and peak height goes on falling with the square root of the radius. Nothing at 50 km or above changes, and neither does the test fixture, so there is no new `GENERATOR_VERSION`.
- **The 40 km test fixture is one exact Voxel radius** and stays unscaled. A player's 40 km Planet is one Voxel (5 cm) bigger and gets the curves.
- **The seed can be any text.** A whole number or `0x` hex means what it did; anything else is hashed, trimmed and in lower case, with a fixed hash (FNV-1a 64 and a splitmix64 finaliser) that is the same on every machine and in every version.

## What stays from ADR 0008

- One world map a Planet, a cube map of 6 × 2048² texels, made once from the seed, with everything finer made per brick.
- The Guard gets coarser, not bigger: the whole Planet, always resident.
- The Zoom reaches about 20 R.
- The radius is a value passed to the generator, not a constant (amended 2026-11-14, #166).
- Coordinates in `i32`, an Edit's coordinates inside `sim`'s 2^24 (838 km), and the scene bound and far ray lengths in coarse units.

ADR 0008's "There is no travel aid" is replaced by the spec: Waystones teleport between stones on the same Planet, and rockets go between Planets (`docs/spec.md`). The Zoom still never moves the character.

## Considered Options

- **Keep 320 km.** Everything measured stays valid. Rejected: a solar system of 4 to 7 Planets at that size costs several times one Planet in the map, the Guard and the server, for ground nobody reaches.
- **A 100 km diameter (a 50 km radius) for every Planet.** The cheapest. Rejected as the home size: the horizon from the ground is about 450 m and the world reads as small. 50 km stays the smallest a save can draw, and the size of a Moon.
- **Everything scales with the radius.** Trees, Caves and rivers would change size from Planet to Planet. Rejected: the character, the Edits and the Voxel are metric, so the world must be too.
- **All-metric, as ADR 0008.** Continents and peaks keep their size in km. Rejected: on a 50 km Planet an 8 km range and continents hundreds of km across do not fit, and on a 200 km one they look sparse.

## Consequences

- **The world map's texel follows the radius.** At 2048² a face a texel is about 77 m at 100 km, 38 m at 50 km and 153 m at 200 km (it was 245 m at 320 km). Fields read per brick stay interpolated between texel centres.
- **The Guard and the Zoom's levels are measured again at 200 km**, and set from that. A smaller Planet uses the same levels or fewer.
- **`GENERATOR_VERSION` goes up and every golden is remade.** There are no saves yet, so nothing migrates.
- **The tuning done at 320 km is redone at the new size.** #296's Spawn rules and the water tickets (#370, #371) are re-tuned on the 100 km pinned seed.
- **Tests use pinned seeds and radii.** A test that holds a figure (continent counts, ocean share, a Spawn) names its seed and its radius; the scaling's tests run at 50, 100 and 200 km.
- **Determinism (ADR 0003) is per save:** a client and the server agree on a Planet from the save's seed, `GENERATOR_VERSION` and the Planet's radius drawn from that seed. The map hash holds at 1, 4 and all threads at each tested radius.
- **Everything measured at 320 km is stale** (the Guard's bricks and seconds, the shell sizes, the world map's build time, the scene's peak) and is measured again at 200 km and recorded in `docs/measurements.md`.
- **The timing.** The shrink lands before the visual showcase, after the generator PRs in flight (#394, #392, #362) merge, so that the showcase is taken at the new size.
