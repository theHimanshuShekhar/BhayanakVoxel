# A 4096² world map, Provinces and a gully pass

Status: accepted, 2026-12-16 (the terrain-wave session after studying Sprez's Realistic Terrain Generator). Amends ADR 0008 and ADR 0015 on the world map's size; the rest of both stands.

The world map is **4096² texels a face**, not 2048², on every machine, and its cache on disk is **memory-mapped**, so a process keeps resident only the part it reads. The Planet is divided into **Provinces**, large areas with one geological character taken from a table of **Province kinds**, which set the rock's hardness, how the land was lifted, how far apart its valleys are, its strata and how far a past ice age carved it. Near the player a **gully pass** erodes the land again on an 8 m grid, in tiles, and adds only its fine detail.

It was decided on 2026-12-16, after comparing our generator with Sprez's Realistic Terrain Generator (a Minecraft mod whose generator is a Rust crate; we take its ideas, not its code, which is LGPL-3.0). Its land reads as carved by water and ice because it erodes on a 32 m grid and adds an 8 m gully pass. Ours erodes on a 245 m map (77 m at 100 km), so every valley, spur and drainage line finer than that is noise, and the map caps how steep the land can be (about 4% of the land is over 30°).

## What changes

- **The world map is 4096² a face**: about 19 m a texel at 50 km, 38 m at 100 km and 77 m at 200 km. The size is the same on every machine, since the terrain must be identical everywhere; a texel is not fixed in metres, because 8192² at 200 km (about 6.4 GB) does not fit the low end.
- **The cache is memory-mapped.** It is about 1.6 GB. A low-end machine keeps the pages near the player resident and the OS pages the rest out; the build is parallel and sized from `machine`, and a new save shows a progress screen while it runs (about 80 s at 12 threads, about 160 s on the low-end profile, measured by the ticket).
- **Provinces** are a warped Voronoi over the sphere, cells 30–60 km across (about 15–40 a Planet, scaled with the radius and clamped). Each takes the Province kind that fits how its plates meet (a collision belt is alpine or coastal ranges, a cold passive coast fjordland, an interior canyon country, karst, badlands, highland moor or rolling lowland). They blend over a band of a few km. The kinds are rows of `provinces.toml`.
- **Hardness** comes from the Province (its range plus noise) and scales how fast erosion cuts, in the map's stream-power pass and in the gully pass, so hard rock stands as knobs, caps and ridges. Hillslope diffusion joins the stream-power pass.
- **Strata** alternate hard and soft, tilted by the Province's dip, and step the per-brick Relief into cliff bands, mesas and benches; the colour bands follow the same strata.
- **A past ice age** (a snowline about 1 km below today's) carves U-valleys, cirques and fjords, which are cut below the sea with a sill at the mouth. **Glaciers** lie where today's Climate keeps ice, as static ice on the Relief.
- **The gully pass** runs stream-power erosion with no uplift on an 8 m grid in 1 km tiles with 256 m margins, and keeps only its high-pass result, so it never moves the map's valleys or rivers. The loader workers build tiles near the player, a cache sized from the machine holds them, and beyond a few km the map alone is used. Gullies carry no water.
- **One shared warp** reads the map for every stage (the Relief detail, the rivers, the Biome lookup, the strata), generalising #362's Biome warp, so the 38 m grid does not show and the rivers stay in their valleys.

## Considered Options

- **Keep 2048² and steepen per brick.** Cheapest. Rejected: noise can fake ridges but not drainage; valleys finer than a texel would still not join into networks.
- **A tiled pass alone, on the 2048² map.** No world-creation cost. Rejected: at 77 m the map still decides every valley a player can walk along, and a tile pass can only add detail inside them.
- **A finer map alone.** Rejected for the look near the player: 38 m does not reach gullies and the ribs of badlands.
- **A map fixed in metres (8192² at 200 km).** Rejected: about 6.4 GB for the largest Planet, beyond the 8 GB low end even mapped.
- **Simulate each continent alone, as the mod does.** Rejected: our Planet is one connected sphere with plates and drainage across it; the mod's regions meet in low valleys by construction.
- **Regional character from the Landform families.** Rejected: families follow local noise, not large areas, so they cannot give a place the coherent character of a real range or coast.

## Consequences

- **World creation is slower and the cache bigger**: about 4× the build and about 1.6 GB on disk a Planet. The memory a process holds does not grow with it, because the cache is mapped.
- **`GENERATOR_VERSION` goes up** with each ticket of the wave, and the goldens, hashes and look-dev shots are remade.
- **The thermal pass of #383 is measured again.** If hardness and diffusion keep the share of land over 30° at about today's 4%, it is removed; otherwise it stays, and its presets become Province scale factors.
- **Rivers keep their levees** (decided in the same session).
- **The look is judged on the look board**, one look-dev place a Province kind, by eye, with numbers recorded beside it (the share of land over 30°, valley spacing, lakes).
