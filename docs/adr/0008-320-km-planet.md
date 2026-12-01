# A 320 km Planet with a coarse world map

Status: accepted, 2026-11-10 (the plan review, #165). Amended 2026-11-14, 2026-11-26 and 2026-11-29, below.

The Planet's radius is 320 km, twenty times the 16 km of [Choose Voxel size & Planet radius](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/8). This supersedes that radius, and the sentence in ADR 0007 that let it stand; the Voxel stays 5 cm. It was decided in the plan review of 2026-11-10. A 16 km Planet is crossed in half an hour of flying and shows a horizon 250 m away from the ground; at 320 km the horizon is about 1.1 km away, the surface is 1.3 million km², and the view from orbit is of a world and not of a hill.

The switch is made early in M1a-2, right after the streaming bench exists and before the rest of the streaming work (#143–#146), so that every later budget is measured at the real size.

What makes a Planet this size affordable is that nothing the player pays for scales with its area:

- **The world map stays one global cube map of 6 × 2048² texels**, which is about 240 m a texel at this radius (it was about 12 m). It carries only what is large: continents, climate, biomes and the large drainage. It still takes well under a minute.
- **Everything finer is made at generation**, by deterministic functions evaluated per brick: relief, small valleys, caves, strata, placement. Nothing is precomputed below the map's texel, so there are no seams and the result is bit-identical on every machine, as ADR 0003 needs.
- **Features stay metric.** Peaks were 2 km (8 km since #287, `docs/terrain.md`), caves and strata keep their sizes (ADR 0007). Continent and biome noise gets a fixed size in km (continents of about 30–60 km), so a bigger Planet has more continents, not bigger ones. The core scales with the radius.
- **The Guard gets coarser, not bigger.** It is still the whole Planet in about 74 MiB and about 5 s, which puts it about four levels coarser than levels 9–13. **Decided and measured in #167: levels 13 to 17, 274 488 bricks, 44.8 MiB (49.0 with the brick handles), 3.9 to 4.6 s on eight cores at a load of about 8 (7 s at a load of 10 to 15)** (level 12 would be 1.29 million bricks, 192 MiB and 13 s, which is over both; level 13 is the first inside them: 45 MiB of 74, and 4 s of 5 on a box that is not busy). The prefetch simulator run at 320 km (#167) has no hole with this Guard on any path, and holes without a Guard on the take-off, the zoom out and the teleport.
- **The Zoom reaches about 20 R** (6,400 km), not the 20–50 R of #8. The pyramid grows from 14 levels to 18 (level 17's Voxels are 6.6 km, a pixel at 6 740 km, the far side of the Planet seen from 20 R; #167 made it so). With the horizon cap (ADR 0004) the extra levels are what is drawn beyond the horizon: a few thousand bricks where 14 levels drew 211 thousand at level 13, which took 45 MiB of the scene out (510 to 466 MiB at the ground on the dev box).
- **There is one seeded world spawn**, chosen by the server from the seed, where every character starts.
- **There is no travel aid.** The Planet is crossed by walking and by flying at 50 m/s (11 hours around), and seen whole from the Zoom. The Zoom does not move the character.

## Considered Options

- **Stay at 16 km:** everything measured stays valid. Rejected: the horizon and the orbital view are too small for the game the art direction describes.
- **240 km (15×):** the same work as 320 km for a smaller result.
- **A finer world map** (keep 12 m texels): 20× the resolution a side, and erosion scales with size³. Minutes to hours a seed.
- **Regional maps, made on demand:** erosion does not tile, so seams, or a blend that is no longer the eroded result.
- **A Zoom to 50 R:** 19–20 levels and an orbital view of a Planet a few dozen pixels across. 20 R already shows the disc whole.
- **Travel by Zoom** (zoom out, pick a place, zoom in): cheap to build, but it makes the Planet's size a menu. Left out of scope; it can be added without changing anything here.

## Consequences

- `GENERATOR_VERSION` goes up; every existing world and golden is remade.
- The radius is one constant. Today `planet-gen` holds it twice (`WORLD_RADIUS` and `NOISE_RADIUS` in `world_map.rs`).
- **Terrain between 240 m and a few metres has no precomputed erosion.** It is noise shaped by the map's fields, and how good that looks is the main risk of this decision. The look-dev prototype (#148) and a landscape golden judge it.
- **Rivers need a new design** in M1b-1: the map gives drainage at 240 m, and a river is narrower than that.
- **The renderer cannot hold the scene in Voxels in `f32`.** The Zoom at 20 R is 128 million Voxels from the centre, past the 2^24 that a float holds exactly (ADR 0007 relied on 16 million). The scene bound (`MAX_BOUND_RADIUS`) and far ray lengths are stored in coarse units; #58 carries that with the Zoom. Coordinates stay inside `i32`, and an Edit's coordinates inside `sim`'s 2^24 (838 km).
- `prefetch-sim` keys a brick in 20 bits an axis, which a 320 km Planet overflows; it is widened with the re-run.
- The shell reaches a horizon four and a half times as far, so it has more rings. The bands are in Voxels, so each ring holds about as many bricks as before; the scene and store sizes are measured again and the 512 MiB limit re-decided on the numbers.
- Everything measured at 16 km is stale: the Guard's levels and bytes, the shell sizes of ADR 0004, the world map's time, and the constants ADR 0007 lists.
- **Amended 2026-11-14 (#166): the radius is a value.** `NOISE_RADIUS` is gone. `planet-gen` takes the Planet's radius and seed as values; `world_map::WORLD_RADIUS` (320 km) is the default of the one Planet, and a test Planet is an eighth of it. The world map is 2048² texels a face (`WORLD_MAP_SIZE`), about 240 m a texel at this radius, and the ground has its detail added at generation.
- **Amended 2026-11-26 (#246): the world map takes about 2 minutes, not under one.** The owner relaxed the build budget for the Landform model (plates, splines and ridge noise, warped coasts, and stream-power erosion on the map). The Guard stays at about 5 s. Since #264 the map is built on all the machine's threads and kept in a cache file, so a launch reads it in about 0.1 s (the cold build was 6.8 s on the 4090 PC in #264, with the generator as it was then; `docs/perf/resource-audit.md`).
- **Amended 2026-11-29 (#287): the Guard at level 13 is over the 5 s.** With the 12 km column it has 412 111 bricks and 51.9 MiB with handles (inside the 74 MiB) and takes 5.27 s on eight cores at a load of 6.7 to 7.7, where #167 had 274 488 bricks in 3.9 to 4.6 s at a load of about 8: about 50% more bricks and about 1 s longer at a comparable load. `docs/perf/bench-history.md` has it; what to do is the owner's decision.
- **Amended 2026-11-29 (#290, the owner's decision): the continents are the landform model's.** "Continents of about 30–60 km" above is the noise continents of #166, which the plates and splines replace. A seed has 4 to 8 continents (land masses of 20 000 km² or more, the prototype's measure), hundreds of km across, with island arcs and archipelagos between them, and none is a supercontinent (the largest is 20.5%, 40.3% and 26.7% of the land on the three seeds the ticket measured). Their size is set by the plates and not by a noise size, so "a bigger Planet has more continents" holds through the plates' number, which follows the Planet's area (`docs/terrain.md`). The model's limit is that the bounds are held on the three seeds the ticket measured and not on every seed: of eighteen seeds at 1024² (the three and 1 to 16) 12 have 4 to 8 continents and a largest of at most 42% of the land, 17 have 4 to 8, and the misses are one with two groups of continental plates fused at a neck (68.6% in one mass), four with a largest of 43 to 49%, and one with 9 continents (`docs/terrain.md`). `crates/planet-gen/tests/landscape.rs` holds the claim on the three seeds, on the 1024² map, where the count agrees with the game's 2048² one.
