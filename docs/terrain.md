# Terrain spec: a Tectonic- and Terralith-like Planet

This is where the wayfinder map "Terrain: a Tectonic- and Terralith-like Planet" ([#238](https://github.com/theHimanshuShekhar/BhayanakVoxel/issues/238)) ends. It gathers the owner's decisions from #238's children into one buildable spec. The ordered build tickets are in [`terrain-tickets.md`](terrain-tickets.md). It changes only by PR.

- **Vocabulary:** [`CONTEXT.md`](../CONTEXT.md). Relief, Formation, Landmark, Landform, Climate, Biome, Cave Biome, Plant, Ore and Vein are defined there (#248, merged 2026-11-28). "World" and "map" are on its Avoid list: this spec says Planet, and "world map" only for the 245 m texel map.
- **Architecture decisions:** ADR 0002 (the LOD pyramid), ADR 0003 (determinism), ADR 0007 (5 cm Voxels), ADR 0008 (the 320 km Planet and its world map), ADR 0009 (LOD bands) and ADR 0012 (a Relief plus Formations).
- **Whole-machine rules:** `AGENTS.md`, "Use the whole machine" (#264), and [`perf/resource-audit.md`](perf/resource-audit.md).

## Summary

The Planet keeps its 320 km radius, its 5 cm Voxels and its 6 × 2048² world map of about 245 m a texel. What changes is everything that the world map holds and everything a brick makes from it.

- **Scale** (#243). There are 4–8 continents of 200–600 km, with island arcs and archipelagos between them. About 55% of the Planet is ocean. Typical ranges reach 2–5 km, with valleys 1–3 km below their ridgelines. Only the greatest range or two reach 6–8 km. Open ocean is 1.5–3 km deep, and trenches reach 4 km. The ground column is about 12 km tall, 4× the 3 km it was before #287.
- **Shape model** (#246, C2). Plates set the continents and the lines of the big ranges. Splines and ridge noise shape the land within the plates. Coasts are warped by noise. Stream-power erosion carves the valleys.
- **Relief plus Formations** (#244, ADR 0012). The Relief, one height per place, covers the whole Planet. Formations add to it or carve from it only where a Landform, Biome or Landmark asks. Carving wins. Every shape has a proven per-brick bound and a declared reach.
- **Landform, then Biome** (#245, #249). The shape fields choose a Landform family. The Climate then chooses a Biome from those the family allows. There are 42 Biomes in two waves, plus about six Cave Biomes, all in one data table.
- **Rivers and lakes** (#206, #266). Rivers are routed by multiple-flow routing (MFD) on the world map and carved per brick. Lakes fill their basins to the spill height. Rivers and canyons narrower than a texel still read from orbit.
- **The build** lands in place on main, ticket by ticket (owner, 2026-11-27). Every ticket that changes what is generated bumps `GENERATOR_VERSION`, remakes the goldens and determinism hashes, and posts images. No saves exist yet, so nothing migrates.
- **Order** (owner, 2026-11-28). The build lands as a show-friends cut, aimed at about 2026-12-08:
  1. Group A, wave-1 terrain.
  2. Trees and fallen logs (#205).
  3. Group B, the rest of the terrain.
  4. Ground cover (#273), then the realistic trees, vines and sea Plants of [`docs/plants.md`](plants.md) (#522 to #534, which replace #274).
- **Cost** (#247). The new terrain may cost one total of extra generation per brick, about 25–35 µs over today's terrain at the tall relief. The exact number is set in #247. There are no fixed shares between features.

## The pipeline

### World-map stages, in order

The world map is built once per seed and `GENERATOR_VERSION`, on all threads, and cached on disk (#264). The whole build takes about 2 minutes or less at full size (owner, #246; it was about a minute in ADR 0008). Each stage is parallel and gives the same result at any thread count (see "Determinism and the whole machine").

1. **Plates** (#246). Hashed plates on the sphere, each with a motion. Each plate edge is converging, separating or subducting, from the two plates' motions.
2. **Shape fields** (#246, #240). These are continentalness, erosion and ridge fields, made from the plates and from gradient noise:
   - **Continents** come from the plates, with the coasts warped by noise so that they do not follow plate edges.
   - **Archipelagos and island arcs** lie between the continents.
   - **Ranges** follow colliding plate edges. **Rifts** follow separating edges. **Island arcs and trenches** follow subducting edges.
   - **Ridgelines** use the slope-warped ridge noise of #240, under a spline mask that keeps ridges in the mountain belts.
3. **Base elevation** (#246, #240). Monotone splines map the shape fields to elevation, Tectonic's way.
   - The highest summits are capped at the map's highest elevation (8 km).
   - The prototype ran this stage and erosion at 1024² a face (about 490 m a texel) and upsampled to 2048². The build may do the same, if the result fits the 2-minute build.
4. **Volcano stamps** (#257, group B). The cones, shields and calderas are added to the elevation before erosion.
5. **Ocean floor profiles** (#258, group B). Each ocean texel measures its distance from the coast and from the nearest plate edge, along with that edge's kind. Monotone splines then give the shelf, slope, ridge and trench profiles. Seamounts are stamped as volcanoes are.
   - **Until then (group A),** the ocean's depth comes from the splines of stage 3.
6. **Normalise.** The elevation is scaled so that about 55% of the area is ocean (#243). Plateaus are about 10% of the land, and one or two massifs rise above 6 km (#246's aims, which depend on the seed and are not gates).
7. **Stream-power erosion** (#241, #246). It runs on land only (#258).
   - **Method:** the stream power law with n = 1 and m = 1/2, solved by Braun & Willett's implicit FastScape solver on one graph over the whole cube. The neighbours come from `world_map::step`, so there are no seams at the faces' edges.
   - **Order:** the passes run level by level in a fixed order (Barnes 2019).
   - **Mode (owner, 2026-12-02): coarse to fine** (`ErosionMode::DEFAULT`): steps on a map a quarter of the size (512²), then a few at the map's size (2048²). Amplify (steps on the shaped heights at full size) stays in the code and is measured beside it, on equal terms, under "Built in #291". The phase lengths are 17 and 3, which is the erosion time of amplify's 20; the coarse phase is **not** at a steady state (measured there): see "Erosion time and the steady state".
   - **Uplift:** from the range belts of the plates (#241's recommendation, decided; see "Decided with the owner").
   - **Erodibility:** active volcanoes are less erodible, so they stay fresh (#257).
   - **Thermal pass:** today's thermal pass runs afterwards as the slope limit. Since #383 its talus follows the land (0.2 on the plains and the lowland, the preset's on high ground, most of all in a collision belt): see "Relief drama (#383)".
8. **Lakes and routing** (#206, #241).
   - **Lakes:** every closed basin fills to its spill height. A basin deeper than about 1 m and larger than a few texels is a lake (the prototype used 1 m and 6 texels). Active craters are skipped, because they hold lava (#257). A caldera fills to the notch in its rim, and a river spills out.
   - **Routing:** MFD (Holmgren) splits the drainage area among all lower neighbours by slope to the fourth power.
   - **Stored per texel:** the dominant receiver (one of 8), the mean flow direction, the drainage area and the lake level.
   - **The water surface** of a river falls downhill: no texel's is above an upstream texel's.
9. **Climate** (#245, built in #293). It runs once, after erosion and routing.
   - **Temperature** is Earth-like, from latitude and altitude.
   - **Moisture** is carried in from the oceans by wind bands, rains out on the windward side of ranges, and leaves rain shadows behind them.
   - **Noise** shifts both by up to about 15%.
10. **Landform family, variant and Biome** (#245, #249; the Biome built in #293, the variant with the rare rows of #304).
    - **The family** comes from the same shape values that made the land (Terralith's rule). The families are range, plateau, canyon, valley, plains, coast, volcanic and ocean.
    - **The variant field** is a low-frequency noise, Terralith's "weirdness".
    - **The Biome** of each texel's centre is the nearest Climate point within its family, with the rare Biomes at the variant field's extremes. It is stored for the readers of the world map: the Spawn, the tour, the Landmarks and the Cave Biomes.
11. **Formation allowances** (#244, #246, #249, group B). The allowances of each Formation kind come from the family, steepness, crest and dryness, and from the Biome's allowances. Regions are retired (#249). **Done in #297:** the Biome row's `formations` give each kind's density scale, a kind reads it with the ground (`formation::Ground`), and the texel stores only what no row gives yet (`Texel::extra`: the crystal country, a stand-in until #300 and #304). Landmarks and the kinds themselves come with their own tickets.
12. **Landmarks** (#256, group B). About 30–60 one-off Landmarks are placed from the seed and kept as a short list on the world map.
13. **The Spawn** (#262, done in #296). The Spawn search runs within the build's time (see "Built in #296" under "The Spawn").

### Per-brick stages, in order

A brick is still a function of the seed, the world map and its coordinate alone (ADR 0003, ADR 0008), at every level (ADR 0002). Most bricks are still decided by bounds without sampling a Voxel (ADR 0012).

1. **Fields.** The brick reads the world map's fields, interpolated between texel centres so that they are continuous. River and Biome work reads the 3×3 texels around the brick (#241, #245).
2. **Relief.** The Relief is the map's elevation plus the detail. The detail is:
   - today's octaves, moved to gradient noise once its centre-plus-gradient bound is built and tested (#240, #244);
   - **the detail layer chosen in #267** (see "Detail below the texel");
   - cinder cones and crater rims on volcanoes (#257, group B);
   - shelf-only detail at sea (#258, group B).
3. **Rivers and lakes** (#206, #266). River channels and lake water, with the river tint and canyon thickening at coarse levels. From the water build (#363, [`water.md`](water.md)): the brick's water entry, and the curtains down the falls.
4. **Biome blend** (#245). The weights of the nearest Biomes come from the 3×3 texels. Landform settings blend smoothly, and surface Materials mix over a few hundred metres with noise.
5. **Surface Materials** (#249). These are the surface, the subsoil, the strata bands and the bedrock by Landform, with the shared rules for steep slopes, the snowline and river banks.
6. **Formations** (#244, #256, #259, group B). Added kinds come first, then carved kinds, so carving wins. Caves are a carving kind.
7. **Content** that fills air only: Crystal clusters (#204), Plants (#205), the ground cover and undergrowth after them (#273), and the kinds of [`docs/plants.md`](plants.md) as they are built (#522 to #534).
8. **Coarse-level rules** (ADR 0002). An exposed coarse Voxel takes the Material at the top of the land within it. A coarse Voxel that a river crosses takes the water Material (#266). Thin Formations and canyons thicken (#256, #266).

## Features

### Scale and storage (#243, #246)

- **Done in #287:** `PEAK` is 8 km and `TRENCH` 4 km (`Relief::DEFAULT`; `with_relief` and `--peak-m`/`--trench-m` stay for the bench). That makes a ground column about 12 km tall, which reaches `Planet::max_radius`, `interior_radius`, the Guard, the LOD bands (ADR 0009) and the `ground_range` shortcuts.
- **Elevation storage** (done in #287). The old `i16` in 10 cm units stopped at 3.27 km. It is now an `i16` in **25 cm** units, which holds ±8.19 km, as the prototype did (#246). See "Decided with the owner".
- **The noise lattice keeps its 10 cm spacing** (done in #287). `ELEVATION_UNITS_PER_METRE` (4, the storage unit) and `LATTICE_POINTS_PER_METRE` (10, `detail.rs`'s `VOXELS_PER_POINT`) are separate constants, so the noise does not move when the storage unit does. The cache's magic is `BVXWMAP2`, and `GENERATOR_VERSION` is 8: the goldens were regenerated on purpose (the column is four times as tall and the erosion is read in the new unit).
- **The texel record** grows from today's 8 bytes (201 MB on disk at 2048²). The target is at most **16 bytes a texel** (about 400 MB). Anything that can be derived cheaply from stored fields per brick is derived, not stored: the Biome blend weights, and the Formation allowances where the family, slope and Biome give them. The low-end profile's memory is measured with the full map (see "Determinism and the whole machine").

| Field | Size | From |
|---|---|---|
| elevation, 25 cm units | 2 B | stages 3–7 |
| erosion, 25 cm units | 2 B | stage 7 |
| lake level, 25 cm units (none outside lakes) | 2 B | stage 8 |
| drainage area, 16 × log₂ texels, as today | 1 B | stage 8 |
| dominant receiver (3 bits) and mean flow direction | 2 B | stage 8 |
| temperature, moisture | 2 B | stage 9 |
| Landform family, variant | 2 B | stage 10 |
| Biome id at the centre | 1 B | stage 10 |
| rough, as today | 1 B | stages 7, 10 |
| `extra`: the allowances the Biome does not give (done in #297: only the crystal country, a stand-in, was ever read; `Regions` and its three other bits are gone) | 1 B | stage 11 |

The table is a plan. The tickets may move a field if a measurement says so, and say so on the PR.

### Landform model (#246)

- **C2: plates plus splines, with noise-warped coasts.**
- **Plates** are hashed, each with a motion. Converging edges raise ranges. Separating edges open ridges at sea (the prototype has no rift valley on land, and the build had a cut of its own that #290's review took out). Subducting edges make island arcs, trenches and arc volcanoes.
- **Splines and ridge noise** shape the land within and along the plates, Tectonic's way: continentalness, erosion and ridge fields through monotone splines. The same values choose the Landform family, so the shape seen from orbit matches the family on the ground.
- **Coasts** are noise-warped, with archipelagos and island arcs between continents.
- **The prototype's figures** are aims, not gates, and they depend on the seed. They are 5 continents, about 55% ocean, the greatest range at about 8.1 km, one or two massifs above 6 km, and plateaus at about 10% of the land. **The continents are the owner's decision of 2026-11-29: 4 to 8 per seed (land masses of 20 000 km² or more) and no supercontinent** (ADR 0008).
- **Sizes stay metric at any radius** (ADR 0008). The number of plates follows the Planet's area, with a floor of two, so a bigger Planet has more continents, not bigger ones. The 40 km test Planet (`TEST_RADIUS`, which 22 test files use) gets two plates, land and sea (about 55% ocean), still has a Spawn, and still has about 55% ocean after the normalise stage.
- **The prototype's code** is on the throwaway branch `prototype/landform-model` at 330ff37 (`crates/planet-gen/src/landform_proto/`). The build ports it, made deterministic and parallel. It is not merged as it is.

### Built in #290: plates, splines and the family field

`crates/planet-gen/src/world_map/plates.rs` (stage 1, `BuildTimes::plates`) and `landform.rs` (stage 2, `BuildTimes::shape`) are the prototype's model ported on #289's toolkit. `GENERATOR_VERSION` is 9, the cache's magic `BVXWMAP3` (10 bytes a texel), and `Texel` has `family` (`Family`: range, plateau, canyon, valley, plains, coast, ocean; volcanic arrives with #299) and `variant`.

- **Stage 1** gives each texel its plate fields in 16 bits each: coast, range, plateau, arc, trench, ridge and convergence. The plates are hashed best-candidate sites (the number follows the area: 2 on the test Planet, 36 at the real radius), 48% of the area continental (the prototype's compact default, `CONTINENTAL_SHARE`; its full one is 58%; see "Where #290 differs from the prototype"), with 8 reference continents grown from seeds and a 60 km strait between touching ones. About 52 noise calls a texel, so it is the dearest stage.
- **Stage 2** ranks the fields by area-weighted integer histograms (the same at any thread count), puts the two giants (collisions) and the splines on top, and gives the land its ridges, hills, canyons, valleys and plateaus. The sea early-outs to the sea-floor terms, which give the same heights. The normalise then sets the ocean to 55%, squeezing the peaks and trenches into the 8 km and 4 km the relief allows.
- **Determinism.** Only `+ - * /`, `sqrt` and integer hashing; the Gaussian is `bell`. Pieces are of a fixed size and reduced in piece order. The map hash is the same at 1, 4 and all threads, at the test radius and at the real one (`the_map_is_the_same_at_1_4_and_all_threads_and_as_the_hashes_hold`).
- **The family** is the shape's own: range where the ridge noise and the plates raise it, plateau on the plateau fields' tops, canyon and valley where the cut noises win, coast within a few km of the sea, plains elsewhere and ocean below the sea. The tour's searches read it (`Survey::family`).
- **`rough`** is retuned for the new slopes (`roughness()`: the steepest at 0.2). Land slope at 2048² is 0.004, 0.013, 0.036, 0.092, 0.232, 0.345 and 0.715 at the 5th, 25th, 50th, 75th, 90th, 95th and 99th percentile, and `rough` (of 255) is 49, 61, 74, 108, 186 and 207 at the 5th, 25th, 50th, 75th, 95th and 99th.
- **What the aims came to** (the full map, `cargo run --release -p planet-gen --example world_map -- 2048 out/<seed> <seed>`; the aims are not gates, except the owner's 4 to 8 continents of 2026-11-29). Before is the first head of #290 (6d83ab8) and after is the model of round 2 of the review (the plates' views mixed at their edges, the share 0.65, the push 1.2; round 3's figures follow the table); "before" was measured by the same example on the same box:

  | Seed | | Ocean | Summit / trench | Continents ≥ 20 000 km² (≥ 50 000) | Largest mass, share of the land | Massifs over 6 km | Range / plateau / canyon / valley / plains / coast, % of the land |
  |---|---|---|---|---|---|---|---|
  | `0xB4A7A9AC` = 3030886828 (the client's) | before | 55.1% | 7 890 m / 3 984 m | 3 (2) | 65.8% | 3 | 30.4 / 12.2 / 2.0 / 1.8 / 44.2 / 9.4 |
  | | after | 55.0% | 7 995 m / 3 831 m | **8** (4) | **20.5%** | 2 | 36.9 / 17.3 / 2.3 / 1.7 / 35.5 / 6.2 |
  | 7 | before | 55.1% | 8 000 m / 3 976 m | 4 (3) | 51.6% | 2 | 27.4 / 12.2 / 1.8 / 3.0 / 46.9 / 8.6 |
  | | after | 55.0% | 7 994 m / 3 887 m | **6** (4) | **40.3%** | 2 | 29.0 / 20.3 / 2.3 / 2.0 / 39.5 / 6.8 |
  | 123456789 | before | 55.2% | 8 000 m / 3 940 m | 2 (2) | 52.9% | 2 | 34.8 / 7.2 / 1.5 / 5.2 / 39.5 / 11.8 |
  | | after | 55.0% | 8 000 m / 3 930 m | **6** (3) | **26.7%** | 4 | 36.7 / 15.4 / 2.5 / 2.2 / 36.2 / 7.1 |

  Islands of 1 000 to 50 000 km² after: 21, 20 and 22 (before 11, 17 and 16). The land masses of 20 000 km² or more, in km², largest first: 118 734, 91 229, 87 570, 64 643, 45 699, 33 203, 25 778, 22 234 (seed 3030886828); 233 651, 98 068, 69 124, 54 986, 29 751, 24 811 (seed 7); 154 593, 116 484, 94 645, 39 734, 33 365, 30 839 (seed 123456789). **Honest misses** against the prototype's other aims: the range share is 29–37% of the land (it was 27–35%), and **the plateau share is 15–20% of the land, above the aim of about 10%** (it was 7–12%). The aims are not gates. Both are figures to tune in the group's later pass, with the 4090's tour sheet.
  - **The plateau share is fitted: `PLATEAU_PUSH` is 0.5, not the prototype's 1.2 (owner's decision, 2026-12-02).** The prototype's aim is plateaus of about 10% of the land. With the prototype's own constants (push 1.2, share 0.48) the port gave 14.3, 18.5 and 15.4% on the three seeds (13–18% on the model before the edges were mixed). The push is the one free knob (next bullet), so it was fitted over the eighteen seeds (the three and 1 to 16) at 1024², at share 0.48, on the model with the faded reach, in a sweep (the family's share of the land):

    | `PLATEAU_PUSH` | median plateau share | range over the 18 seeds |
    |---|---|---|
    | 0.2 | 8.4% | 5.7–14.2% |
    | 0.4 | 9.6% | 6.5–15.6% |
    | **0.5** | **10.15%** | **7.0–16.2%** |
    | 0.6 | 10.7% | 7.6–16.8% |
    | 1.2 (the prototype's) | 14.3% | 11.2–20.3% |

    **0.5 is the round value with a median of about 10%** (10.7, 14.7 and 10.8% on the three seeds, the same at 2048²). It differs from the prototype's 1.2 because the port's plateau share with the prototype's own constants is 13–18%, not 10%: every other difference found is small (next bullet), so the prototype's "about 10%" was presumably measured with another push or another map. The range between seeds is wide (7 to 16%), as the plates decide where a plateau can be: the median is what is fitted, and the share is an aim and not a gate. The push changes heights, and through the 55% calibration the land a little, but the count of seeds that hold 4 to 8 continents is 16 of 18 at 0.2, 0.4 and 0.5 and 15 at 0.6, and 15 hold both bounds at 0.2, 0.4 and 0.5.
  - **Other ways the port's plateau differs from the prototype**, checked against `landform_proto/model.rs` at 330ff37: the selector's formula (`psel` ranked to [-1, 1] by area, plus the push times the belt, clamped to [-1, 1.4]), the plateau mask (`smoothstep(0.42, 0.78, ps) × smoothstep(0.12, 0.35, c) × (1 - smoothstep(0.35, 0.8, mt))`), the family's order and its `pm > 0.5` and the calibrated continentalness are the same. What differs is small and does not explain the excess: **the belt's Gaussian** is `bell` (a longer tail), and with the true Gaussian the shares are 14.5, 18.7 and 15.5% against 14.3, 18.5 and 15.4% (share 0.48, push 1.2); **the 30 km ramp** (`EDGE_RAMP_KM`) takes plateau away next to the edges, which the prototype has not, so it lowers the share; **the selector's noise** has the port's own warp (shared with the erosion field: 50 and 70 km at 1/260) where the prototype has one of 70 km at 1/250, which moves the plateaus about and not their share; and the belts are quantised to 16 bits. No other difference was found, so the push was the knob to fit (above).
  - **Where the claim stops:** the owner's bounds (4 to 8 continents of 20 000 km² or more, the largest at most 42% of the land) hold on the three seeds above at every map size from 256 to 2048 (round 3, share 0.48 and push 0.5; largest at 256, 512, 1024 and 2048: seed 3030886828 28.7, 28.6, 28.4, 28.3%; seed 7 27.0, 26.6, 34.8, 34.7%; seed 123456789 26.5, 26.4, 26.2, 26.1%; 6, 6 and 5 continents at 1024² and 2048², seed 7 has 7 at 256 and 512), with at least 7.2 points under the 42% on the largest and at least one continent over the lower bound. On eighteen seeds at 1024² (the three, and 1 to 16) **15 hold both bounds and 16 hold 4 to 8 continents**; the three that miss are seed 3 (3 continents, 70.9% in one mass: two groups of continental plates fused at a neck), seed 14 (4 continents, 42.3%, 0.3 point over) and seed 16 (3 continents, 32.3%). The test (`landscape.rs`) holds the three seeds, on the 1024² map, counting land masses by their area. The 18-seed table, round 3 (1024², continents of 20 000 km² or more, the largest mass as a share of the land, the range and plateau shares of the land):

  | Seed | Continents | Largest mass | Range | Plateau |
  |---|---|---|---|---|
  | 3030886828 | 6 | 28.4% | 34.0% | 10.7% |
  | 7 | 6 | 34.8% | 28.7% | 14.7% |
  | 123456789 | 5 | 26.2% | 36.1% | 10.8% |
  | 1 | 5 | 32.5% | 36.5% | 7.6% |
  | 2 | 5 | 35.9% | 27.9% | 15.5% |
  | 3 | 3 | 70.9% | 31.6% | 13.4% |
  | 4 | 5 | 41.3% | 35.7% | 8.6% |
  | 5 | 7 | 24.0% | 38.2% | 9.0% |
  | 6 | 4 | 26.9% | 26.8% | 16.2% |
  | 8 | 8 | 16.2% | 39.5% | 9.0% |
  | 9 | 4 | 39.2% | 38.3% | 9.6% |
  | 10 | 5 | 31.3% | 32.9% | 8.1% |
  | 11 | 5 | 37.4% | 34.0% | 13.1% |
  | 12 | 7 | 24.9% | 34.6% | 7.0% |
  | 13 | 6 | 36.1% | 30.7% | 8.5% |
  | 14 | 4 | 42.3% | 31.7% | 12.1% |
  | 15 | 5 | 29.5% | 40.0% | 8.8% |
  | 16 | 3 | 32.3% | 35.3% | 16.0% |

  Median plateau 10.15% (7.0–16.2%), median range 34.3% (26.8–40.0%).
  - **The plates' reach fades out (round 3).** A plate's terms were cut off at `EDGE_REACH_KM` (380 km from its edge): the tail of the plateau belts (`bell(380, 150, 85)` is 0.037 of a closing, which the push makes 0.018 of a selector at 0.5 and made 0.044 at 1.2) and the convergence (a whole `closing`, which has no bell) stopped there with a step. Now every term of a pair is multiplied by `1 - smoothstep(300 km, 380 km, distance from the edge)` (`EDGE_FADE_KM` 80), so it is exactly zero from the reach and no field jumps there. **What it changes on the 320 km Planet:** the greatest distance of a point from an edge is 342 km over 24 seeds, so the cut-off itself is never reached there (the step is not on this Planet); the fade does start at 300 km, and so it lowers the plateau tail and the convergence at 300 to 342 km, which is what changed the map beyond the share and the push. The reach is met on a Planet of 640 km, and `no_field_jumps_at_the_reach_of_a_plate` (`plates.rs`) holds it there: 50 000 points of the spiral on three seeds, each stepped 3 km and bisected to the reach of a plate, `as_if_in` compared on both sides (in f64, so the tolerance is 1e-10 km for the coast and 1e-12 for the others: the bisection's gap of 3 km / 2⁴⁰ times a slope of up to 11 km/km and under 1; measured 2.6e-11 and 3.3e-13), over about 68 000 crossings of each seed in 150 000 points (the test takes 50 000 points, which is over 20 000 crossings). Cut off hard, the same test found jumps of 0.44 in the convergence and 0.18 in range × convergence (the plateau tail is hidden by the nearer plates' belts in these samples, which take the maximum).
  - **Round 3, the full 2048² map** (share 0.48, push 0.5, faded reach; `world_map` example): seed 3030886828: ocean 55.2%, summit 7 982 m, trench 3 944 m, **6** continents (4 of 50 000 km² or more), largest **28.3%**, 3 massifs over 6 km, range / plateau / canyon / valley / plains / coast 34.1 / 10.7 / 1.9 / 1.9 / 44.3 / 7.1%; seed 7: 55.2%, 8 000 / 3 718 m, **6** (4), **34.7%**, 6 massifs, 28.8 / 14.7 / 2.0 / 2.0 / 45.4 / 7.1%; seed 123456789: 55.1%, 8 000 / 3 935 m, **5** (3), **26.1%**, 5 massifs (2.3% of the land over 6 km), 36.2 / 10.8 / 2.2 / 2.5 / 40.5 / 7.8%. The land masses of 20 000 km² or more, in km², largest first: 163 453, 116 048, 76 779, 65 409, 31 647, 20 513 (3030886828); 200 009, 71 783, 71 467, 62 693, 35 937, 20 557 (7); 150 732, 150 339, 106 311, 39 396, 37 617 (123456789). **Steep at plate edges** (inland land within 2 texels of an edge, and its share of the texels over 45°; 2048²): 1.32% of the inland land holds 1.2% of the texels over 45° (seed 3030886828), 1.28% holds 3.0% (7) and 1.29% holds 1.1% (123456789), which are 0.24%, 0.38% and 0.30% of the land: the edges are still no steeper than the land around (round 2: 1.5, 2.2 and 0.6%).
- **The build** at 2048² (release, the dev box at a load of 5 to 8; base is `ac9a2c5`, generator 9, back to back): default mode, on 8 threads plates 10.2 s, shape 3.8 s, **stream 2.4 s**, erode 2.5 s, lakes 0.3 s, drainage 0.7 s, texels 2.5 s, **22.6 s in all** (base 20.1 s), 167 s of CPU (base about 140 s, 2 s of it system time), peak **847 MiB** (base 788 MiB); on 4 threads 37.8 s, 815 MiB; on 1 thread 141.6 s, 786 MiB. Amplify 20, on equal terms: 30.6 s, stream 10.3 s, 224 s of CPU, 787 MiB. Not measured again on `--profile low-end` (4 pinned processors); round 1's 56.6 s was amplify's. Under the 2 minutes, in the 5 GiB. The same hash at 1, 4 and 8 threads (0xff4ca21fbf41ec90; amplify 0x2cd5917e24bb34b5). The peak of 847 MiB is above round 1's 806 MiB target (amplify: 787 MiB): the step's arrays (572 MB, allocated once) are held through the fine phase after the coarse one; see `resource-audit.md`.
- **The Spawn** moved, because the land did: from -18.9° N, -64.6° E (61.5 m, in crystal country) to -33.2° N, 68.1° E (82.4 m, in crystal country; the first review head's) and then, with the plates' edges mixed, to -42.0° N, -54.2° E (direction [0.4343, -0.6696, -0.6025], 37.8 m, Temperate, family Plains, **not in crystal country**; the first head's was 5.7° N, -152.7° E, 90 m, on a coast), and with round 3's share and push back to -33.2° N, 68.1° E (70.0 m, **in crystal country**; see "The ground's Spawn" below). The other two seeds are listed under "Where #290 differs from the prototype".

### Built in #291: stream-power erosion, lakes and MFD routing

`GENERATOR_VERSION` is 10, the cache's magic `BVXWMAP4` (14 bytes a texel), and its key holds the erosion mode (a probe of 16 texels runs every mode at full size, so it could not tell the amplify map's cache from the coarse-to-fine one's; round 2 of the PR had read the old one). Three modules of `world_map/`: `grid.rs` (the cube's 4 and 8 neighbours, by `step`), `erosion.rs` (stage 7) and `routing.rs` (stage 8). The build's stages are `stream` (erosion), `erode` (the thermal pass, kept as the slope limit), `lakes` and `drainage` (`BuildTimes`).

- **Erosion.** Stream power n = 1, m = 1/2, solved implicitly (Braun & Willett): `h = (h0 + F * h_r) / (1 + F)`, `F = KDT * sqrt(area in texels)`, with `KDT` 0.03 (0.04 made walls the shape's relief could not keep; 0.01 and 0.02 carved too little to read as valleys), on one graph over the six faces. Each step fills the basins first (below), takes the steepest receiver of the filled surface (D8, slopes over the cube's real distances), orders the texels in levels (the sea's mouths first, then the texels that drain into them), sums the area from the last level to the first and solves from the first to the last. Uplift is 6 m a step scaled by the plates' collision-belt byte. A texel under a lake takes the lake's surface as its base level. Heights are integers (1/16 of a unit), so a step does not depend on the order of anything.
- **Mode kept: coarse to fine, 17 + 3** (owner, 2026-12-02; `ErosionMode::DEFAULT`). Round 1 kept amplify on a comparison that was not fair: with m = 1/2, `F = KDT * sqrt(texels)` gives the same physical `K dt` in a step at any size of texel, so "coarse 60 + 3" was 63 steps against amplify's 20. At equal erosion time (20 steps: 17 coarse + 3 fine, against 20 at full size), full map, client seed, 8 threads, the dev box at a load of 5 to 8:

  | | amplify, 20 | coarse to fine, 17 + 3 |
  | --- | --- | --- |
  | build, 8 threads / 1 thread | 30.6 s / 175 s | **22.6 s / 142 s** |
  | stream stage, 8 / 1 threads | 10.3 s / 44.2 s | **2.4 s / 10.0 s** |
  | land cut, median / 99th percentile | 17 m / 718 m | 53 m / 1 060 m |
  | summit, massifs over 6 km | 8 054 m, 3 | 7 990 m, 2 |
  | canyon / valley, share of the land | 0.2% / 1.5% | 0.3% / 1.4% |
  | lake bodies, texels under lakes | 592, 72 318 | 943, 52 103 |
  | river heads (drainage 96), big (160) | 62 979, 3 327 | 57 028, 4 336 |

  Coarse to fine is the cheaper by 8 s (the 17 steps run on a sixteenth of the texels) and cuts more for the same time, (the measure is above). **Why it cuts more** (the review of round 2): every texel of the coarse map drains at least one coarse texel, which is 16 fine texels, so hillslopes and divides get √16 = 4 times the incision they get at full size, and the bilinear upsample spreads a coarse channel's cut over about 1 km. The median cut by final drainage, amplify 20 against coarse 17 + 3: under 4 texels 7.5 against 36.2 m (4.8 times), 16 to 64 texels 37.2 against 85.8 m, 256 to 1 024 texels 78.2 against 123.0 m, 4 096 or more 118.0 against 160.0 m (1.36 times). The gap is greatest on the smallest areas, as the area floor predicts, and the median land texel has a small area.. The summit is 64 m lower and one massif of three is gone. Both are in the code, tested at 1, 2 and 64 threads, and `EROSION=amplify:20` or `EROSION=coarse:17:3` runs either in the `world_map` and `map_build` examples. The map's cache is keyed by the mode.
- **Erosion time and the steady state** (the owner accepted 17 + 3, 2026-12-02; **decided on #292, 2026-12-04: `KDT` stays 0.03 and 17 + 3 steps, a real steady state is a ticket of its own**). The brief was "steady state at 512², then a few steps at 2048²". At this `KDT` and uplift, there is no steady state that keeps the ranges: the land outside the collision belts has no uplift and goes on lowering. Measured on the full map (mean land height, mean change a step): 17 coarse steps 1 146 m to 1 041 m, **7.0 m a step still**; 60 steps 703 m; 100 steps 404 m; **200 steps 114 m, 0.8 m a step, summit 2.9 km**. So the default is the erosion time of amplify's 20 (the owner's own numbers, 17 + 3), which is not a steady state; one in which the change a step goes to 0 flattens every range. Reaching one and keeping the ranges needs the uplift to cover the land (or a lower `KDT`), which is #292's call; the code reports the change of each step (`StreamParts::change`, `CHANGE=1 map_build`) for it.
- **Lakes** (Cordonnier's basin graph). The pits are basins; the passes between them make a graph whose minimum spanning tree is rooted at the sea; each basin's level is the greatest of its own pass and its parent's. A basin whose level is above its pit is under water. A **lake is a body**: the basins that rise to one level are one lake, and it counts if it covers more than 6 texels and is 1 m or more deep somewhere. The levels are integers; ties go to the texel index.
- **MFD routing** (Holmgren, slope to the fourth power) replaces the D4 `drainage`. Stored per texel: `receiver` (the dominant one, a slot of 8), `flow` (the mean flow direction, quantised by pseudo-angle), `drainage` (16 x log2 of the area in texels, as `u8`) and `lake` (the level, or none). The area is summed in rounds of Kahn's order with integer shares of 65 536, so it is the same at every thread count; the map's test hashes the exact integer areas (`Stats::area_hash`) at 1, 4 and all threads.
- **What it finds** (the full map, seed 3030886828, `world_map` example, default mode): **943 lake bodies** (bodies are lakes of one level, joined by their eight neighbours: 1 419 pieces of 4-connected texels; the 2 643 of round 1 were pieces of amplify's map), 52 103 texels under them, the biggest 5 043, 2 677, 2 468 texels; size 1 / 9 / 12 / 24 / 61 / 871 / 5 043 texels and depth 0.2 / 12.5 / 29.2 / 54.5 / 83.8 / 214.5 / 786.5 m at 0 / 25 / 50 / 75 / 90 / 99 / 100%. **Rivers** of drainage 96 or more (64 texels): 695 280 texels and **57 028 heads**; big rivers (160, 1 000 texels): 108 116 texels and 4 336 heads. The prototype (#206) had 208 lakes and about 21 700 heads: its lakes were basins of the unfilled map and its heads were counted at another threshold, so the counts are not the same measure. Every land texel drains to the sea or to a lake: 0 land texels with no receiver. Ocean 55.5%, summit 7 990 m; range / plateau / canyon / valley / plains / coast 34.0 / 10.6 / **0.3** / 1.4 / 46.9 / 6.8% of the land. The family is read again from the carved land (a valley is 60 m of wall and a drainage of 96, a canyon 120 m (250 m at generators 9 to 11) and 112, the walls being the rise at exactly `WALL_REACH` (10 texels, 2.5 km at this map's texel; now `WALL_REACH_M` = 2 454.4 m converted to texels of each map) on both sides along each of four axes (the greatest of the four lesser rises, not the greatest rise within 10 texels): the thermal pass limits a slope to 0.2, 49 m a texel at 2048², so a wall of 250 m cannot be found 4 texels from a river that runs along the grid's axes, and round 1's reach of 4 found none in some directions). **The canyon family was thin** (0.3% at 250 m against #290's about 2%, measured with the old reach; 0.8% at the 120 m of generator 12, and the table under #292 has the walls): the greatest wall at 10 texels from a river is 1 476 m, the tour's canyon rim 1 078 m deep within 2.5 km (floor 1 301 m, wall 2 434 m). The thresholds or `KDT` are #292's call. A test finds a canyon in every direction (`a_canyon_is_found_in_every_direction_at_the_steepest_slope_the_thermal_pass_leaves`).
- **#292's measures and the owner's decisions** (2026-12-04; the erosion's defaults stay as #291 left them, `KDT` 0.03 and 17 + 3 steps; the canyon's walls changed, below). The tools: `EROSION=coarse:200:3:kdt=0.015:floor=0.3 cargo run --release -p planet-gen --example world_map` runs `ErosionMode::Tuned` (a `KDT` and a floor of uplift on all land, for measuring only), and `example canyon_share` counts canyons for other thresholds on the finished map. The seed is the client's, 2048², the dev box at a load of 12 to 20 (the shares and heights do not depend on it; the times do).
  - **A true steady state is not near.** Mean land height after the last step, and what the step ten before the last moved it net (a coarse step; negative is lowering), summit, massifs over 6 km, median cut, canyon / valley share of the land, stream stage:

    | Run | Mean land height | Net, ten steps before the last | Summit | Massifs over 6 km | Median cut | Canyon / valley | Stream |
    | --- | --- | --- | --- | --- | --- | --- | --- |
    | **default** (17 coarse, 3 fine, `KDT` 0.03) | 1 036 m | −6.6 m | 7 990 m | 2 | 53 m | 0.3 / 1.4% | 2.9 s |
    | 200 coarse | 118 m | −0.94 m | 2 942 m | 0 | 662 m | 0.1 / 1.1% | 22 s |
    | 200 coarse, floor 0.3 m | 126 m | −0.94 m | 2 942 m | 0 | 651 m | 0.1 / 1.1% | 16 s |
    | 200 coarse, floor 0.6 m | 137 m | −0.94 m | 2 942 m | 0 | 637 m | 0.1 / 1.2% | 13 s |
    | 200 coarse, floor 2 m | 213 m | −0.91 m | 2 966 m | 0 | 556 m | 0.1 / 2.4% | 17 s |
    | 200 coarse, `KDT` 0.015 | 468 m | −3.0 m | 6 892 m | 1 | 440 m | 0.7 / 2.3% | 26 s |
    | 200 coarse, `KDT` 0.01 | 750 m | −2.4 m | 8 105 m | 5 | 239 m | 0.8 / 2.4% | 14 s |
    | 17 coarse, `KDT` 0.015 | 1 107 m | −2.7 m | 8 037 m | 3 | 18 m | 0.2 / 0.8% | 6.3 s |
    | **17 coarse, `KDT` 0.02** (run for the proposal) | 1 084 m | −3.9 m | 8 022 m | 3 | 28 m | 0.2 / 1.0% | 2.6 s |

    A uniform uplift does not help: the land relaxes to it within a few steps and keeps lowering by the same −0.94 m a step (the loss is the ranges', whose relief the stream power eats in proportion). A lower `KDT` keeps the ranges for the 200 steps (`KDT` 0.01: 8.1 km summit, 5 massifs) and cuts the valleys and canyons deeper, but it is not steady either: it still loses 2.4 m a step on a mean of 750 m, 0.3% a step against the 0.8% of the default. A steady state needs the uplift to be where the land is high (the belts' byte is that), at a rate set by the erosion's: that is a change of the plates' uplift model, not of a constant, and does not fit this ticket. **Decided (owner, 2026-12-04, on #292): `KDT` stays 0.03 at 17 + 3** (a map of 20 steps of erosion time that has not yet lost its ranges), and a real steady state (uplift where the land is high, at a rate set by the erosion's) is a ticket of its own. The `KDT` 0.02 that was put to the owner was run, not interpolated: 1 084 m mean land height, an 8 022 m summit, **3 massifs over 6 km** (48 996 texels over 6 km, 0.45% of the land), a median cut of 28 m (the default's 53 m), **canyons 0.2% and valleys 1.0%** of the land, 602 lake bodies, 57 366 river heads, the ocean 55.4%, the last step moving the land −1.1 m net and the one ten before it −3.9 m (the default's ten before the last: −6.6 m), the build 22.7 s with 2.5 s of erosion (hash `0x82554d42eae77d65`). It sits between the 0.015 run (3 massifs, 0.8% valleys, 0.2% canyons) and the 0.03 default (2 massifs, 1.4%, 0.3%), and the third massif is what it buys over the default; the images are [elevation](perf/292/kdt02-elevation.png), [family](perf/292/kdt02-family.png) and [erosion](perf/292/kdt02-erosion.png) (the cube's cross, half size, the client's seed); a real steady state is a ticket of its own.
  - **Canyons.** The family was 0.30% of the land with walls of 250 m at 10 texels from a channel of drainage 112, on four axes (#290 had about 2%); **it is 0.78% with the walls at 120 m, the owner's decision below**. Share of the land by reach (texels), drainage and wall height:

    | Reach / drainage | 250 m | 200 m | 150 m | 120 m | 100 m | 80 m | 60 m |
    | --- | --- | --- | --- | --- | --- | --- | --- |
    | 6 / 112 | 0.20 | 0.33 | 0.53 | 0.72 | 0.89 | 1.11 | 1.42 |
    | 10 / 112 | **0.30** | 0.42 | 0.61 | 0.78 | 0.93 | 1.13 | 1.38 |
    | 10 / 96 | 0.35 | 0.49 | 0.71 | 0.91 | 1.09 | 1.32 | 1.62 |
    | 14 / 112 | 0.38 | 0.51 | 0.70 | 0.87 | 1.02 | 1.20 | 1.43 |
    | 14 / 96 | 0.47 | 0.62 | 0.85 | 1.05 | 1.22 | 1.44 | 1.72 |

    The walls are the rise at exactly the reach on both sides, along each of four axes (the greatest of the four lesser rises), as `reclassify` reads them, not the greatest rise within the reach. The valley share at the build's reach (10), drainage (96) and walls (60 m), when the canyon (drainage 112) takes the walls of the column and is no valley:

    | Canyon walls | 250 m | 200 m | 150 m | 120 m | 100 m | 80 m | 60 m |
    | --- | --- | --- | --- | --- | --- | --- | --- |
    | Valley share of the land | 1.32 | 1.20 | 1.01 | 0.84 | 0.69 | 0.50 | 0.24 |

    No threshold reaches 2%: at 60 m walls it is 1.4%, the valley's own height (the valley is 60 m and 1.4%). **Decided (owner, 2026-12-04, on #292): `CANYON_WALLS` is 120 m** at reach 10 and drainage 112 (generator 12; canyons 0.78%, walls twice a valley's; **the valley that is left is 0.84% of the land**, of 1.32% with the canyon at 250 m, and the two together are still the 1.6% that walls of 60 m at drainage 96 make, `canyon_share`'s last table), and a canyon that is thin stays a Landform of wave 2 (#292's channels already carve a gorge where the Relief is higher than the width). It moved the family and so `rough`, the strata and the map's hash, hence generator 12 (the full map, seed 3030886828, default mode, `world_map` example: range / plateau / canyon / valley / plains / coast 34.0 / 10.6 / **0.8** / **0.9** / 46.9 / 6.8% of the land, hash `0x2976f1e38528f947`, 2 massifs over 6 km, ocean 55.5%); the valleys and the canyons of the Biomes (#293) read it. The water walls at channel junctions (up to 3.6 m) stay, and go to group A's optimisation pass (owner, same day). *Fixed in generator 23 (#389, #334): see "Rivers at the junctions and the cliff test" below.*
- **Debug images** of the full map (the cube's cross, half size, the client's seed): [drainage](perf/291/drainage.png), [receivers](perf/291/receivers.png), [lakes](perf/291/lakes.png), [erosion](perf/291/erosion.png) (cut and raised) and [family](perf/291/family.png); `cargo run --release -p planet-gen --example world_map -- 2048 out/<name>` writes them whole.
- **Detail.** `detail.rs`'s VALLEY is gone (#292, "As built" under "Rivers and lakes"). `rough` is derived again from the carved ground.
- **The build** at 2048² (release, the dev box at a load of 7 to 10; base is `ac9a2c5`, generator 9, back to back): on 8 threads plates 10.6 s, shape 4.0 s, **stream 17.3 s**, erode 2.5 s, lakes 0.3 s, drainage 0.9 s, texels 2.6 s, **38.5 s in all** (base 20.1 s), 220 to 236 s of CPU (base about 140 s), peak **873 to 898 MiB** (base 788 MiB); on `--profile low-end` (4 threads, pinned to 4 processors) **56.6 s** (base 35.1 s), 196 to 202 s of CPU, **863 MiB**. Under the 2 minutes, in the 5 GiB. The same hash at 8, 4 and 4 pinned threads (0xcf1b06ab045a78b8).
- **Per-thread CPU** (a sample of the process's CPU every second on 8 threads, `SAMPLE=1000 map_build`): plates and shape 780 to 800% of a core, **stream 545 to 745%** over its 2.4 s (about 5.2 of 8; round 1: 340 to 370%, 17.3 s), erode 740%, drainage 270%, texels 740%. **The stream stage scales 4.1 to 4.3 times** from 1 thread to 8 (10.0 s to 2.4 s default; amplify 44.2 s to 10.3 s; round 1: 47.3 s to 17.0 s, 2.8 times, with 16.9 s of system time on 8 threads, now 2.0 s). The parts of the stage, 1 thread / 8 threads, amplify (20 steps), round 1 then now: fill 17.4 / 4.1 s then 14.5 / 3.0 s (4.9 times), receivers 5.7 / 1.8 then 4.8 / 1.05 s, levels 6.7 / 3.1 then 4.6 / 0.86 s, area 8.3 / 3.7 then 9.9 / 2.75 s (3.6 times), solve 8.4 / 3.7 then 10.1 / 2.6 s (3.9 times); area and solve do the same work with memory-bound rounds, so they do not reach the fill's scaling. What changed: the step's arrays are allocated once for the run and reset by `par_fill`, the setups of each stage are parallel, the levels pass is the area pass's first round, and the rounds run on a crew of threads that stays (`machine::Crew`, a safe-Rust pool with a ticket and a barrier) in place of a `thread::scope` for each of the 70 000 rounds. The same map at 1, 2 and 64 threads, with every round shared, is tested.
- **The generator's cost** (`gen_cost`, the spawn ring on one thread, the dev box at a load of 5): **3.79 µs a brick** (base 3.80; round 1's Spawn on the rough ground measured 4.02), range 4.79 (base 4.83), coast 4.27 (3.61; read, not gated). Inside #247's budget.
- **The Spawn** is toward (0.3120, -0.5470, 0.7768) in face 4, texel [1520, 241], as round 1's, **65 m up, rough 0.35** (round 1: 62 m, 0.78), **in crystal country**. On the test Planet's map (the goldens') it moved: (-3 888 044, 4 803 446, -1 671 610) Voxels.
- **Tests and goldens.** The map hashes (six), the planet, caves and crystal goldens (the land, cave and crystal sites are found again on the map), the look-dev places, the streaming counts of the stepped run and the spawn ring's counts, and the landscape and crystal images are refit with the map, each for the same reason: the land is another. Two bounds were refit to the measure on the new map (the commonest crystal hue's share of a cave, 0.5 measured, bound 0.4; the count of texels that the erosion raised, now over 280) and no other tolerance changed. `the_routing_...` tests check, on the test Planet and on a 512² full-radius map, that every land texel drains to the sea or a lake with no cycle, that every lake is at its spill height and that the integer areas are the same at 1, 4 and all threads. The thread-count tests (`machine`'s crew, the routing at 1, 2 and 64 threads with a small `Share` threshold so the parallel branch runs, the erosion at 1, 2 and 64 with every round shared) are `cargo test` tests; the `determinism` job runs only tests named `golden`, so the map's hash is held there by `golden_world_map_hash`, and the thread-count tests run in the ordinary test job.

### Built in #293: the climate and the Biome table

`GENERATOR_VERSION` is 13 (12 is #292's canyon walls; this ticket was rebased onto it, 2026-12-04), the cache's magic `BVXWMAP5` (16 bytes a texel), and its key holds `climate::key()` (the constants and splines of the climate) and `biomes::table().content_hash()` (every parsed row of the table, Voxel depths and all), so an edit to the table or the climate cannot be read from an old cache (#291's stale-cache lesson: the key covers every input that changes the map). The 4-kind `Biome` enum, `biome()` and `VOLCANISM` are gone: a texel holds a `BiomeId`, a temperature and a moisture.

- **The table** is `crates/planet-gen/biomes.toml` (`biomes.rs`, compiled in with `include_str!`, parsed once with `deny_unknown_fields`, every property required): the 26 rows of wave 1 in the order range, valley, plains, coast, ocean. A row's position is its id (`BiomeId(u8)`), so rows are only ever appended (wave 2 is #304). `tests/golden.rs` pins the hash of the parsed table beside `GENERATOR_VERSION` (`golden_biome_table_hash`). The ground of a row is its surface, subsoil, strata bands and bedrock, which `planet/surface.rs` reads (`Biome.strata`, the Voxel depths made at load; `surface::strata` is the test-only accessor): the five fixed tables of #79 are gone, and the sea floor, the sea ice and the Spawn's Biomes read the table too. Properties: name, family, Climate point, variant band (wave 2), `min_depth` (the ocean's split), the ground, `bank` (the Material of a river's bank and a lake's shore in the row, read since #294), `roughness`, `sea_ice`, `formations`, `plants` and `cover` (`formations` empty until #297; `plants` are the Plants' kinds and shares, #205: each kind is one of `conifer`, `broadleaf`, `jungle`, `savanna`, `cactus`, `log`, `copse` and `riparian`, and a row's shares add up to at most 1; `cover` is the same for the ground cover, #273: `grass`, `dry_grass`, `flowers`, `fern`, `bush`, `shrub` and `mushroom`).
- **Temperature** is a spline over the sine of the latitude (30 °C at the equator to -30 °C at the poles) less 6.5 °C for each km of height above the sea, plus a noise field of 15% of 60 °C (`WARMTH`): `climate::temperature`. The snowline is about 5 km at the equator. A byte holds -50 to 50 °C.
- **Moisture** comes from a wind pass (`world_map/climate.rs`): parcels of air walk the rings of a grid of sine-latitude rows and pseudo-angle columns (rows = the map's size / 4 clamped to 16..512, 8 rows a piece on `par_chunks`), each ring on its own, twice round so that the first lap's end is the second's start. Over the sea a parcel takes up water toward 90% of what the air holds at that temperature (a Clausius-Clapeyron table); over land it loses a base share of its water in each step, and what the colder air over rising ground cannot hold rains out, so the windward side of a range is wet and its lee dry. The wind goes east in the westerlies (a sine of 0.5 to 0.87, 30 to 60°) and west in the trades and the polar easterlies. Rain is scaled by zonal splines (a wet equator, dry subtropics) and normalised by `WET` x the air's capacity (floored at 0.3), then noise of up to 15% (`ARIDITY`) is added. A texel reads the grid bilinearly. A byte holds 0 to 1; the sea is 0.5.
- **The Biome of a texel** is the row of its family (plateau land takes plains rows and canyon land valley rows until wave 2) nearest to its Climate point, the lowest id on a tie (`BiomeTable::choose`). **The distance weighs the moisture at 0.3 of the temperature, byte for byte** (`100 dt² + 9 dm²`, `TEMPERATURE_WEIGHT` and `MOISTURE_WEIGHT`; owner, #293's review): a temperature byte is 0.39 °C and a moisture byte 1/255, so with equal weights 0.1 of moisture counted as 10 °C and a cold wet texel took the Temperate forest or the Alpine highlands before a colder Biome; at 0.3 the whole moisture range counts as 30 °C. **Above the snowline a snow Biome is always chosen** (`SNOWLINE_METRES`, 1 000 m): land colder than 0 °C and at least that high takes only the rows whose surface is snow (`Biome.snowy`: Glacial peaks in the range family, Snowy plains in the plains family; the valley and coast families have none, so they are chosen by distance), whatever its moisture. Cold low land (the poles' plains) is chosen by distance, so the Cold steppe and the tundra stay. `biomes::choice_key()` (the weights, the snowline, the freezing byte) is in the cache key beside the table's hash, since the tiny map the key holds may not have a texel that a change of them moves. The ocean's rows are first cut to the ones whose `min_depth` is the greatest at most the texel's depth (150 m splits shelf from deep), so a shallow polar sea is Frozen sea and a deep one Polar deep. Altitude follows from the lapse rate: one range runs from Jungle mountains at its foot to Glacial peaks at the top (tested).
- **What it finds** (2048², by area, the share of the land for the land Biomes and of the sea for the ocean ones; the three test seeds, the client's 3030886828 first; `world_map` prints it, and `tests/landscape.rs` holds that every Biome occurs and none is over a quarter of the land on 1024² maps of each; the shares are those after #293's review):

  | Biome | 3030886828 | 7 | 123456789 | | Biome | 3030886828 | 7 | 123456789 |
  | --- | --- | --- | --- | --- | --- | --- | --- | --- |
  | Glacial peaks | 14.10 | 9.21 | 19.61 | | Meadow | 14.61 | 15.07 | 12.80 |
  | Alpine highlands | 2.25 | 2.98 | 2.25 | | Temperate forest | 2.75 | 2.60 | 3.19 |
  | Rocky mountains | 8.96 | 8.46 | 8.70 | | Jungle | 8.24 | 7.40 | 8.56 |
  | Jungle mountains | 5.04 | 5.00 | 3.46 | | Savanna | 11.13 | 12.50 | 11.56 |
  | Arid peaks | 3.61 | 3.25 | 2.82 | | Desert dunes | 2.24 | 2.02 | 3.38 |
  | Lush valley | 0.37 | 0.34 | 0.36 | | Cold steppe | 7.38 | 8.28 | 4.19 |
  | Boreal valley | 0.23 | 0.24 | 0.31 | | Snowy plains | 11.21 | 14.75 | 10.11 |
  | Wetlands | 0.26 | 0.30 | 0.22 | | Sandy beach | 4.18 | 4.26 | 4.60 |
  | Tundra valley | 0.49 | 0.35 | 0.50 | | Rocky cliff coast | 1.77 | 1.69 | 1.55 |
  | Sandstone valley | 0.32 | 0.32 | 0.33 | | Frozen coast | 0.87 | 0.96 | 1.50 |
  | Warm shelf (sea) | 6.43 | 5.87 | 6.73 | | Warm deep (sea) | 48.86 | 48.19 | 45.55 |
  | Temperate shelf (sea) | 3.00 | 3.07 | 2.96 | | Temperate deep (sea) | 25.63 | 26.50 | 25.91 |
  | Frozen sea (sea) | 1.30 | 2.05 | 1.49 | | Polar deep (sea) | 14.78 | 14.32 | 17.36 |

  **The review's figures** (#293, owner; the choice before it weighed a moisture byte as a temperature byte and had no snowline; `world_map` prints these as `snowline:`), by area, on the client seed's 2048² map, before and after, and after on seeds 7 and 123456789:

  | Land | Before (client's seed) | After (client's) | After (7) | After (123456789) |
  | --- | --- | --- | --- | --- |
  | tropical, above 4.6 km (20 °C or warmer at the sea) | **35% Glacial peaks** | **93.6% snow Biomes** (Glacial peaks 94%, Rocky mountains 4%) | 98.1% | 92.8% |
  | colder than −10 °C | 34% Cold steppe, **9% Snowy plains** | **93.1%** (Glacial peaks 51%, Snowy plains 42%) | 93.8% | 92.3% |
  | colder than 0 °C and wetter than 0.6 | 74% Alpine highlands | **91.9%** (Glacial peaks 76%, Snowy plains 16%) | 93.2% | 93.9% |
  | colder than 0 °C and above 1 km | not measured | 98.1% (the rest is valley and coast, which have no snow row) | 98.2% | 97.8% |

  `tests/landscape.rs` (`the_snowline_holds_on_a_real_map_*`, 1024² maps of the three seeds) holds that land colder than 0 °C and above the snowline in a range or plains texel is **exactly** a snow Biome, and that the three sets (tropical above 4.6 km, below −10 °C, cold and wet) are **at least 85% snow Biomes** (they measure 92 to 98%); with the old distance and no snowline the first set fails at 34.6%. A unit test holds the weights (the whole moisture range is 29 to 31 °C of distance) and the snowline for every moisture. The commonest Biome is Meadow (14.6 / 15.1 / 12.8%; Glacial peaks 19.6% on 123456789), none is over 25%, and every Biome occurs.

  The land's temperature at the 5 / 25 / 50 / 75 / 95th percentile is -31 / -4 / 10 / 21 / 28 °C and its moisture 0.03 / 0.18 / 0.35 / 0.56 / 0.98 (the client's seed). The rarest land Biomes are the valleys (Wetlands, Boreal valley, Sandstone valley, Lush valley and Tundra valley, 0.2 to 0.5%: a valley is 1.4% of the land and five Biomes share it; wave 2 adds canyon and plateau rows). The sea is mostly deep (150 m or more) because the shelf is narrow on this map. **Debug images** (the cube's cross, half size, the client's seed): [Biomes](perf/293/biomes.png), [temperature](perf/293/temperature.png) and [moisture](perf/293/moisture.png).
- **The cost.** The climate stage is 16 to 20 ms at 2048² (the grid is 512 x 1024), a thousandth of the build; the texels stage (2.3 s) is the bytes and the choice. The build at 2048², back to back with `origin/main` `ba0b329`, at the final head after the review's choice, on 8 threads: 23.9 and 24.6 s against 23.5 and 23.6 s (a load of 4.6 to 8.1 from other work); peak 831 and 863 MiB (837 and 828 MiB); on `--profile low-end` pinned to 4 processors 84.1 s against 81.9 s (a load of 7 to 10), peak 787 MiB (787 MiB). The cache grows from 14 to 16 bytes a texel (403 MB).
- **The Spawn and the generator's cost** (back to back with `origin/main` `ba0b329`, one thread, medians of 5 runs; the full account is the resource audit's follow-up 12). The Spawn's first choice is the table's Meadow, Temperate forest and Lush valley rows (`SPAWN_BIOMES`, until #296 rewrites it), so it moves with the Biomes: the review's choice of Biome sent it to face 5 texel [361, 180], a Meadow beside a river whose ring cost **7.49 µs a brick** (main 3.86) and whose scene peaked at 517 MiB. **The owner's rule (2026-12-05): the Spawn avoids rivers.** Among the places that pass the first choice (temperate Biome, 20 to 100 m up, gentle, clear of the caves) it now also requires **no river or lake within reach of the ring** (`Planet::water_in_reach`: the rivers' own scan over the ring's square, so a ring with channels is never taken, since the channels' bricks cost three times the rest), takes the **first twelve** such places in the order of the seeded tries and then the lattice, and of those the one with the **least `Texel::rough`**, the earliest of equals (`SPAWN_CANDIDATES`; a fixed order and a fixed count, so it is the same everywhere, ADR 0003). A Planet whose temperate land is all by water falls back to the first place with water in reach, and then to the old rules. The client seed's Spawn is now **face 1 texel [1849, 61]** (direction (-0.6432, -0.5925, 0.4850)), a **Meadow**, 36.5 m up, rough 59 (0.23), not in crystal country, 0.0% of its ring's bricks with water near. `gen_cost`: spawn ring **3.96 and 3.93 µs a brick** against main's **3.84** (+2.5 to +3.1%; the budget is 3.79 and main is over it too; 1.14 million bricks against main's 1.17 million, and the scan is 0.27 µs a brick against main's 0.07 for the rivers beside the ring), range 4.40 and 4.45 (4.87), coast 4.10 and 4.09 (4.57), river set 11.98 and 12.10 (11.94), on a box at a load of 2.3 to 5. **The scene's peak is the site's too**: the full-size no-GPU run is **518.9 MiB** at the end of the cold start and **521.4 MiB** at the most (the same in two runs; the gate is 512, main's 493.5; holes 0), against 517 at the river's site and 464 with the Spawn pinned to #291's site: the water is not what raises it now, the site's ground is (+8% more bricks at levels 0 to 6 than #291's site, and 45 thousand at level 9 against 35 thousand). `flight at 2 m` had 87 camera misses (all on the loader side, none on the lag side; 47 and 40 in two seconds of ten) and `flight at 50 m` none, on a box that rose from a load of 3 to 20 from other work during the run. #296 still makes the Spawn a temperate valley with a range in view and replaces this rule, and its own measure of the ring and the peak comes with it.
- **The golden sites** were found again on the new map. The Meadow site is the old temperate one, still a Meadow, so its bricks are the same and only the coarse bricks at levels 15 and 20 (13 km and 410 km: they see the land round it) changed; Desert dunes, Snowy plains and Rocky mountains replace the old sand, snow and volcanic sites (there is no volcanic Biome until wave 2); the polar floor is Polar deep (another strata table); the two cave boxes are in Desert dunes and Arid peaks, so the strata below the mouths differ (the caves are the same, `golden_caves_hash` did not change), and the Spawn did not move on the test map before the review (`golden_spawn` did not change). The crystal clusters of two boxes changed (15 clusters in the first, from 14; the first brick's cluster is the same one, but it leans differently, so the golden brick is the neighbour that holds most of it: 276 crystal Voxels): the Biome's `roughness` is read for the ground between the texels, so a slope is another. The 128-texel map's hash and the six of `HASHES` are the new map's. **After the review's choice** (the moisture at 0.3 of the temperature and the snowline) the map moved again: the six map hashes, the 128-texel map's, the planet, coarse, crystal and region goldens and the Spawn's bits were remade from the failing run's `actual` column (the sites are the same Voxels; the site that was a Meadow is now a Cold steppe, and the cave box that was in Arid peaks is in Glacial peaks, so the comments in `golden.rs` say so). The look-dev places (`record_the_look_dev_sites`; the forest floor's finder now also asks that the eye and the points 6 m round it are in the open, since the most-drained temperate spot is a river's water on the carved ground), the stepped run's counts `47efecbd771b0aee` (and its speed-scale-off twin `5c6bdfcaf4bedc6c`), the standing and walking counts and the landscape and crystal images (viewed) were remade with the repo's paths. Three tests were fitted to the map and not loosened in what they hold: `the_top_layer_of_the_ground_...` holds to level 8 for the Meadow and 6 for the Snowy plains (9 and 9: the test map's first such texels are in smaller country), `a_stretched_relief_picks_its_own_spawn` uses seed 62 (no seed of 1 to 60 moves its Spawn with the relief any more), and in `flying_away_and_back` the probe brick is 120 Voxels from the crater (at 60 it is in the crater's own unit at the new Spawn, which keeps it). `with_a_budget_well_over_one_operation` takes 2.5 times the largest operation and not 2: the throttle expects a batch to add what the last one did, and one batch passed a budget of twice by 4 268 of 440 456 bytes at the new Spawn.

### Built in #294: the Biomes blend and the land takes each Biome's ground

`GENERATOR_VERSION` is 14, and the Biome table's hash is in the cache key and pinned (`golden_biome_table_hash`). The map is unchanged (`WORLD_MAP_HASH`, the six map hashes and the Spawn did not move); only the Voxels the generator makes from it did. The code is `planet/surface.rs` (the rules), `WorldMap::ground_over` and `fields_and_blend_at` (what is under a point or a brick) and `planet.rs` (the shortcuts).

- **The blend.** A point is between four texels; each weighs by its bilinear weight (the elevation's own, so the weights are continuous across the map and the cube's edges) **less 0.2** (`BLEND_FLOOR`), the four then scaled to sum to 1. A texel's Biome is wholly the point's within a fifth of the cell about its centre, and the Biomes mix only in a band across the middle of the cell: at most 60% of a texel between two centres (from 0.2 to 0.8 of the way, 147 m of 245 m), not the "few hundred metres" of the spec. *This differs from the spec's "weights of the nearest Biomes from the 3x3 texels by climate and distance": the weights are the bilinear ones of the four texels the elevation already reads, so a border has no seam from a second interpolation, and the floor is what lets the bounds decide the bricks that are not in the band (without it a ring at a coast texel's centre cost 14 times more).*
- **Which Biome a column is.** A smooth noise of the column's place (three octaves of cells 2 048, 512 and 128 lattice points, stretched about 0.5, `Mixer`) against the cumulative weights picks one of the weighed Biomes: the share of a Biome among the columns of a place is its weight, the border is patches and tongues within the band (up to 147 m wide) where the prototype's was a straight line, and the column keeps its Biome from the surface to the deep rock (the noise is of the place and not of the depth), so the strata are each Biome's own. A coarse Voxel samples the noise at the point it stands for, the octaves narrower than a few Voxels left out.
- **The strata's depths do not blend (a follow-up for the owner).** The spec has the depths of the strata blend smoothly across a border; here a column's strata, their Materials and their depths, are its picked Biome's own, so the depth of the subsoil steps at the edge of a patch (the Relief does not; the Material of a patch changes there anyway). Blending was built and measured: the depth where a column's surface and subsoil end as the mean of the weighed Biomes' by their weights, with `Cover` bounding it by the least and the greatest over every Biome that weighs over the brick (not only those the mixing noise can pick). It is sound (every brick test held), but it costs the border set **9.51 -> 10.99 µs a brick (+16%, over the 10% that the ticket allows)**, the bricks decided by bounds 88.3% -> 86.4% (ring 4.29 -> 4.42, river 14.92 -> 15.15: +3% and +1.5%, same load, same build otherwise), because the ranges of the ends make the top 14 m of a brick in the band undecidable even where the mixing noise picks one Biome. A cheaper way would be to blend only where the picked Biome's own ends are far from the others (a few Biomes' depths differ by more than a metre), or to bound by the weights' range and not by every Biome that weighs; neither was tried. The Materials of the bands below the subsoil differ in number from row to row, so they could not blend by index in any case.
- **The Relief does not step.** The detail's roughness is the texel's `rough` with the Biome's roughness baked in, interpolated like the elevation, so the height is continuous across a border (`the_relief_has_no_step_at_a_border`: walks of 4 Voxels between the centres of 1 050 pairs of texels of different Biomes change the height by at most 2.6 Voxels a Voxel, the worst walk inside a Biome 4.4).
- **The ground of a column, rule order.** Banks (the Biome's `bank`, top 50 cm, by a river or lake); then **steep ground** shows the Biome's bedrock in place of its surface and subsoil (the map's slope, rise over a texel's width, from 0.28 in patches of a share that rises to all of it at 0.55: 0.28 is the steepest tenth of the land of the client's map, 0.55 the steepest 2.5%); then **snow** on the top 60 cm above 1 000 m where the temperature is colder than 0 °C, the line ragged by the mixing noise (up to 3 °C, 460 m); then the **reef** (the warm shelf, `reef_depth` 40 m: in patches of 60% of the sea floor, on the surface layer); then the Biome's layers (surface, subsoil, bands, bedrock to 48 m, deep rock below). The rules reach only the top (the subsoil's end at most), so everything deeper is the Biome's layers.
- **Limitation, steep.** The slope is the map's, per texel (a gradient over 245 m): a cliff of the detail inside a gentle texel (up to 20 m) keeps its soil. A steeper face than the map shows comes with #295's ridged layer.
- **New Materials** (`materials.toml`, every property): 64 podzol (the Boreal valley's surface, replacing moss), 65 packed ice (the subsoil of the cold Biomes, replacing ice), 66 reef (coral pink, the warm shelf). The bedrock of the sediment Biomes is now sandstone or limestone (it was shale everywhere; the review caught four rows left granite): the Boreal valley, the Tundra valley, the Cold steppe and the Snowy plains sandstone (the cold sediment rows, under their shale). Granite stays in the ranges and the rocky and frozen coasts. The Meadow's limestone merges with its limestone band.
- **The shortcuts.** A brick is one layer where every Biome that can weigh over it agrees on the layer and no top rule can reach it (`Cover`, `one_layer_in`): `ground_over` gives the Biomes of the texels it can be between (those whose weight can be over the floor), the coldest temperature and the steepest cell. Every bound is provable: the tests hold bricks over a border, a steep face and a summit to their Voxels, the bounds to every Voxel, and the same hashes at 1, 4 and all threads.
- **The narrowed set.** A brick over the band keeps only the Biomes that the mixing noise can pick over it: `Mixer::mixing_range` bounds the noise over the brick (the box brought to sea level with a margin, cut at the lattice planes, the noise at the corners of the pieces: in a lattice cell it is multilinear in the fades, so it is least and greatest at a box's corners), `CellBox::picked` turns the range into the Biomes whose cumulative weight interval it meets (`ground_over` keeps the weights' least and greatest over the brick when it is in one elevation cell), and `Planet::layers_over` drops the others, for level-0 bricks of two or more Biomes. Where one is left, the brick is decided by bounds and each Voxel's column takes it without the noise. The test holds the Biome of every Voxel of 1 448 bricks along the bands to the narrowed set (943 narrowed, 216 still of two or more Biomes; the range over a brick is 0.024 wide on average, 0.046 at the widest).
- **The cost** (`gen_cost --stride 2`, back to back with the first cut of this PR and with `origin/main` at different loads; one thread, medians of 5 runs, µs a brick). Against `origin/main` before the review's changes (the review's runs at load 2 to 3, main -> the PR): spawn ring 3.92 -> 3.67, range 4.38 -> 4.64, coast 4.10 -> 4.02, river 11.95 -> 14.35, and a new **border** set (the middle of the cell between two land texels of different Biomes, where they mix: 4.69 -> 5.73; without the narrowing it was about three times main's). After the review's changes, on a quiet box (load 3 to 4), back to back with the commit before them: spawn ring 3.62 -> 3.60, range 4.57 -> 4.67, coast 3.97 -> 4.02, river 14.29 -> 14.28, border 5.68 -> 8.74. The review's rise of the border set is the bedrock rows and not code: the middle border of the map is the Cold steppe against the Frozen coast, whose bedrock was granite beside the Cold steppe's granite and is now sandstone against granite, so the bricks 30 to 48 m down in the band (where the Biomes still can differ) are worked out: **bricks decided by bounds, before -> after: spawn ring 92.6% -> 92.6%, range 92.9 -> 92.9, coast 93.4 -> 93.4, river 88.7 -> 88.7, border 92.0 -> 88.3** (main's: 92.6, 92.9, 93.4, 89.9, 92.6). All are inside #247's 25-35 µs; the spawn ring (the gated figure) is not above main's. The river set is dearer than main's by about 20% on the bricks that are worked out (the per-Voxel blend and column work of the Biomes' mix: follow-up 13). The kilometre-walk tick test (`sim`, release): mean 3.16 ms, p99 13.1 ms at a load of about 27 before the review's changes (main: 3.2 and 10.7), and mean 2.67 ms, p99 10.4 ms at a load of about 5 after them, inside the tick's 16.7 ms.
- **Not done here.** The 4090 tour shots (a border at eye height and from 500 m, a steep face with bedrock, a summit above the snowline); the stepped run's counts moved with the new Materials (the golden and the speed-scale hash were remade). The per-Voxel blend and column work of a brick that is worked out (the river set's +25%) is on the follow-up list (resource audit, 13).

### Where #290 differs from the prototype (review, 2026-11-29)

The review asked for the prototype's constants back, or a measurement for each change. **All four were the prototype's again** (the plateau push is since fitted, below), and none needed a deviation:

| Constant | The first head | Now (the prototype's) |
|---|---|---|
| plateau push (`PLATEAU_PUSH`, `LP_PW`) | 0.2 | 1.2; **fitted to 0.5 in round 3** (owner, 2026-12-02: plateaus about 10% of the land) |
| crest cap (`CREST_CAP`; the prototype has the literal `.min(4600.0)`, not a named constant) | 3 600 | 4 600 |
| giant height (`GIANT_HEIGHT`, `LP_G`) | 7 400 | 4 700 |
| rift valley cut (`.max(f.rift * land)`) | on | removed (the prototype has none, and the field is gone from the plates) |

With the new continents the three seeds have 3, 2 and 3 massifs over 6 km and summits of 7 997, 8 000 and 8 000 m, which is the prototype's "one or two massifs above 6 km" and its 8.1 km. (Restoring the giant height alone on the first head's continents took the client's seed to 5 969 m and no massif; with the continents of this model it is a range of over 6 km again.) The plateau push of 1.2 raised the plateau share to 15–20% of the land (it is 0.5 now: about 10%).

**What differs from the prototype now, and what it was measured by.** Everything below is measured at 1024² on sixteen seeds with the count of the seeds that have 4 to 8 continents and a largest mass of at most 45% of the land (the owner's decision of 2026-11-29: 4 to 8 continents and no supercontinent). The first head had 3, 4 and 2 continents and a largest of 66%, 52% and 53% on the three seeds.

- **Where the land fused.** Four things joined continents, and they were isolated one at a time on the three seeds:
  - *The coast's noise* (`wander`, weight 0.25, about ±53 km) closes a 60 km strait between two continents that touch. A strait of 120 km, with the same noise, left 4, 2 and 3 continents (largest 62%, 81% and 56%): the noise is not what a wider strait outruns, so the strait is deepened instead (below).
  - *The plate arcs* (`2.0 × island`, the island arcs) bridge the continents. With them off (`LP_ISL=0`) the seeds have 4, 5 and 4 continents (largest 59%, 40%, 57%). The archipelagos are wanted, so the arc lift is faded near coasts instead: `2.0 × island × (1 - smoothstep(-0.6, -0.3, base))`, so arcs rise in open sea and not against a continent's shore.
  - *The island chains* (`1.5 × band × chains`) are not the cause: with the chains off the seeds have 3, 4 and 1 continents (largest 69%, 55% and 93%), worse than with them. **The chains are on their own warp again**, as the prototype has them (the first head built them on the coast's warp): the coast's warp gave 3, 4 and 2 continents (largest 66%, 52%, 53%) and their own warp 4, 5 and 2 (67%, 42%, 53%) in the same runs, within the noise of a seed.
  - *The calibration to 55% ocean* makes the land spill over the oceanic plates whenever land is taken away elsewhere, so a wide carve at a strait backfires: an earlier, wider carve (a strait of 90 km with a deepening, share 0.48) left 2 continents and 85% of the land in one mass on the client's seed and 3 and 57% on seed 7, and the deepening of width 40 km gives the 7, 7 and 6 continents above. So the strait is deepened by `150 km × bell(distance to the edge, 0, 40 km)` (`STRAIT_DEEPENING_KM`, `STRAIT_DEEPENING_WIDTH_KM`) on top of the 60 km strait: narrow, so it takes little land from the continents.
- **The continental share is 0.48** (`CONTINENTAL_SHARE`; the prototype's compact default, back to it by the owner's decision of 2026-12-02; its full one is 0.58). The first head had 0.65, chosen on a model where 0.48 left the client's seed with 3 continents and 66% in one mass. **On the model of round 2** (push 1.2, no reach fade) (the plates' views mixed at their edges; 1024²; continents of 20 000 km² or more and the largest mass as a share of the land; the plateau share is the family's, % of the land) it is measured again:

  | Seed | 0.48 | 0.58 | 0.65 |
  |---|---|---|---|
  | 3030886828 | 6, 28.5%, plateau 14.3% | 5, 47.6%, 14.4% | 8, 20.5%, 17.3% |
  | 7 | 6, 34.7%, 18.5% | 7, 21.4%, 20.3% | 6, 40.3%, 20.3% |
  | 123456789 | 5, 26.3%, 15.4% | 5, 26.6%, 15.8% | 6, 26.7%, 15.4% |
  | Of eighteen seeds (the three and 1 to 16), how many hold 4 to 8 continents and a largest of at most 42% | 15 | 12 | 12 |
  | Of eighteen, hold both with 45% | 15 | 13 | 14 |
  | Median plateau share | 14.3% | 15.8% | 16.9% |

  **The owner's decision (2026-12-02): 0.48.** On the three seeds the bounds hold at 0.48 and at 0.65 (0.58 fails the client's seed with 47.6%), and on the eighteen 0.48 holds them on 15 and 0.65 on 12; seed 7's largest mass is 34.7% at 0.48 against 40.3% at 0.65, which was 1.7 points under the bound. 0.48 is the prototype's own value and has the lower plateau share. **Re-measured on round 3's model** (push 0.5, faded reach, 1024²): 15 of 18 seeds hold both bounds (the 18-seed table above), the same count as the table's 0.48 column, and 16 hold 4 to 8 continents.
- **The plates' edges are continuous.** The pair terms of an edge (the two plates' own ranges, plateaus, trenches, arcs and ridges) were made zero at the edge or the same on both sides (the plateau and range terms that only one side had are ramped over 30 km, `EDGE_RAMP_KM`), but **the terms of the other plates and the distance to the coast were measured from the point's own plate's bisectors, and those differ on the two sides of an edge**: a range, a plateau, an arc or the coast of a third plate jumped across every edge, as a cliff along it. The review's test (400 000 points of the sphere, each stepped 3 km, bisected to the edge where the step crossed one, the fields compared on both sides) found, on seed 3030886828 at 320 km, 7 533 crossings with a plateau jump of up to 0.64, range 0.75, range × convergence 0.78 and the coast 92 km (our own run of the same on three seeds: 8 500 to 8 800 crossings and jumps of up to 210 km in the coast and 0.5 to 1.0 in the other fields). **Now every field is the mix, by a smooth weight, of what each plate near the point would make of it** (`Plates::at`): the point is worked out as if it were in each plate whose site is within `BLEND_KM` (60 km) of the nearest one's distance, weighted by `1 - smoothstep(0, 60 km, difference of the two distances)`, so the weight is the same whichever of two plates the point is in and is zero at the band's end. A point far from every edge is its own plate's, as before. The same test now finds no jump at all in every field but the coast, and at most 6e-11 km in the coast (round 3's head); `no_field_jumps_across_an_edge_between_two_plates` (`plates.rs`) holds it on three seeds, at one ulp of each field (3.1e-5 km for the coast, 1.2e-7 for the others). The steep-at-edges figure (the share of the inland land, 3 or more texels from the sea, within 2 texels of an edge, and of the texels over 45° that fall in it; 2048², seeds 3030886828, 7 and 123456789): the land within 2 texels is 1.12%, 1.03% and 1.12% before and 1.17%, 1.13% and 1.22% after; it held **6.3%, 7.0% and 10.3%** of the texels over 45° before and holds **1.5%, 2.2% and 0.6%** now (which are 0.30%, 0.57% and 0.44% of the land); the edges are no longer steeper than the land around, and the `world_map` example prints the figure (`steep_at_edges`). **Cost:** the mix evaluates about 1.7 plates a texel and was made cheaper by skipping the terms of a pair that does not close (a product with a zero); the plate stage on 8 threads (2048², seed 7, release, the dev box at a load of 7 to 10, back to back, twice) went from **9.2 s to 10.5–10.6 s** and the whole build from **18.1–18.2 s to 19.5–20.3 s** (the shape, erosion, drainage and texel stages are the same within the noise of the load). The mix is the first thing to cut if the build time matters: `BLEND_KM` is the only knob, and the plates stage is evaluated per texel on every thread already.
- **The ground's Spawn** (the full 2048² maps, `Planet::spawn(100)`; round 3: share 0.48, push 0.5): the client's seed 3030886828 is at -33.2° N, 68.1° E (direction [0.3120, -0.5470, 0.7768]), 70.0 m, Temperate, family Plains, **in crystal country** (the same place as the first review head's, 82.4 m then; round 2's was at -42.0° N, -54.2° E, not in crystal country); seed 7 at 10.5° N, -85.8° E (direction [0.0722, 0.1827, -0.9805]), 52.0 m, Temperate, Plains, not in crystal country; seed 123456789 at 0.1° N, 157.0° E (direction [-0.9207, 0.0021, 0.3904]), 75.8 m, Temperate, Coast, not in crystal country.
- **Not changed here:** the map's size (2048²) and its 788 MiB peak. The owner put both into group A's later optimisation pass (run the model at 1024² and upsample, as the prototype did).

### Noise toolkit (#240)

- **Gradient noise.** Improved Perlin noise with hashed corners and no period. It uses a quintic fade, `f64`, today's integer lattice with power-of-two cells, a per-cell gradient cache, and analytic derivatives.
  - Cached, it costs 1.5× today's value noise; uncached, 0.6×.
  - Where its axis bias shows, each octave takes a fixed rotation.
  - OpenSimplex2 with radius² 0.5 is the fallback. The reference code, with radius² 0.6, is discontinuous.
- **Domain warp** on the world map only, at about 1.3 µs a sample for two levels (about +4 s on 8 cores). It is too dear per brick. On the sphere, warp by the tangent part of the warp vector.
- **Ridgelines.** A folded low-frequency base, with detail dragged along the base's slope, Tectonic's `base + 0.6·detail(p + 3000·|∇base|)`. A jaggedness spline masks it. With analytic gradients it costs 4 noise evaluations, not 8.
- **Splines.** Monotone cubic Hermite in vanilla's form, with linear ends and nesting. The slopes come from PCHIP, or are checked against Fritsch–Carlson's `0 ≤ α, β ≤ 3`. 8 knots cost about 13 ns.
- **Sphere.** 3D noise is sampled at the 3D point, which has no seams or poles.
- **Bounds.** `Detail::bounds` relied on value noise having its extremes at a box's corners (#166's exact-corners lever), which gradient noise does not have. The detail's octaves are gradient noise since #295, with an interval and a second-order bound over a box (see "Detail below the texel").
- **Arithmetic.** Everything is `+ - * /`, `sqrt`, `abs`, comparisons and the integer hash. Hash and salt arithmetic uses `wrapping_*`; a plain `*` panicked in the debug build (#240).

### Rivers and lakes (#206, #241, #266)

- **Routing: MFD** (owner, 2026-11-28). From 20 km the main stems take the same routes as D8. Up close, MFD's rivers curve and branch, with about 3.5× as many tributary heads.
  - **Fallback:** if MFD does not fit the cost budget, D8 channels are drawn on MFD's flow.
- **Channels per brick.**
  - **Shape:** each river edge between two texels is a Hermite spline between their hash-jittered points. Its tangents are the mean flow directions at its ends, with a noise meander. So a river is smooth through every texel, and tributaries join along the main stem.
  - **Size:** width and depth follow the drainage area.
  - **Inputs:** a brick reads them from its 3×3 texels, with nothing stored below the world map (ADR 0008).
- **Width: about twice the prototype's at every flow.** The prototype gave about 6–8 m at the eye-height river and 46 m at the biggest mouth. The target is about 100 m at the biggest mouths (#206). See "Decided with the owner": #266 says about 200 m.
- **Lakes** are water up to their basin's stored spill level. Their shores take the bank Material (see "Biomes").
- **Mouths.**
  - Rivers end at the sea at the mouth.
  - In group B, rivers above a drainage threshold build a delta or a sediment fan, and the biggest few cut a submarine canyon across the shelf and down the slope (#258).
- **Caves.**
  - Caves meet rivers under the bed.
  - A river never pours into a Cave except at a karst sink (#259, group B).
  - Waterfalls where a river leaves a cliff belong to "Sky-island waterfalls and glowing Plants" (#207). *Amended 2026-12-10 (#363, [`water.md`](water.md)): the river's falls (its stepped ledges and its steep stretches to a cliff coast) get a curtain of water Voxels in the water build (ticket 4, a `GENERATOR_VERSION` bump), and #207's sky-island falls use the same fill.*
- **Water is static** until Fluids (M4). Its look moves from #363 ([`water.md`](water.md), ADR 0014, 2026-12-10): the generator writes each river, lake and fall brick a small water entry (the flow from the channel's tangent and `Texel::flow`, speed from drainage and slope, a lake's calm, a fall marker), and the shader animates it. No Voxel moves.
- **Replaced:** `detail.rs`'s valley (`VALLEY`, `valley()`, up to 3 m where much drains) is gone (#292): the channels cut the drainage's valley, and the detail no longer reads the drainage.

**Narrower than a texel, seen from orbit (#266).** A coarse Voxel is about one pixel (ADR 0002, ADR 0009).

- **The river tint.**
  - A coarse Voxel that a river crosses takes the water Material, and its shape does not change. So from far away a river reads as a blue line one or two pixels wide.
  - A river shows at a level only while it is at least **1/8 of that level's Voxel** wide. As the camera climbs, tributaries drop out smallest first, and the line is never more than 8× the river's true width.
  - The same rule holds at every level, so a river never pops in or jumps as the level changes. It only ends at a distance ring.
- **Canyon thickening.**
  - A canyon narrower than a texel is carved at least about one coarse Voxel wide, and narrows smoothly to its true width closer in, so its shadow line holds from far away.
  - It is thickened at a level only while it is at least 1/8 of that level's Voxel wide. Below that it fills in.
  - In group A the sub-texel canyons are the gorges the channels cut where a channel is deeper than it is wide; the canyon Landform of wave 2 uses the same rule.
- **Bounds and tuning.** Both rules stay inside each kind's per-brick bound and are tested with it. The 1/8 cutoff is tuned on the 4090 look-dev tour.
- **Records.** ADR 0002's generation rule for coarse Voxels gains the river tint, which changes the Material only, never the shape. ADR 0012's thickening exception gains canyons.

**As built (#292).** `crates/planet-gen/src/rivers.rs`; `GENERATOR_VERSION` 12 (11 was the rivers' ground; 12 the canyon's walls at 120 m).

- **Edges.** Every texel with a drainage code of 112 or more (128 texels, 6.5 km²) and a receiver starts an edge to its receiver. The nodes are the texel centres moved by up to 0.2 of a texel by a hash. The edge is a Hermite spline of six parts, with the tangents from `Texel::flow` and a meander that is zero at the ends. A river that runs into a lake ends at the lake's level; one that leaves a lake starts at it. A brick reads the 5×5 texels around it (a test widens the box and finds no more).
- **Size.** Width is 0.45 m × the square root of the texels draining through: 5 m at the head, 113 m at the biggest mouths (about twice the prototype's; #266's 200 m stays an open question for the owner). Depth is 0.6 m + 0.14 × the half-width, up to 12 m. The mouth is flared by 1.3 and at sea level.
- **Water.** The surface is the texel's elevation less a drop that follows the depth, falling along the edge and never rising: stepped where two edges meet (a ledge of a few metres on a steep river, a third of a Voxel at most where a channel is thickened to one). Since generator 23 (#334) the surface where channels overlap is the highest of them, and the lower channel's floor is capped below the higher one's water; where that cap lets the higher water go dry the junction is treated as a fall (see "Rivers at the junctions and the cliff test"). A level is measured along the chord between an edge's ends, not at the nearest point of the polyline, which jumps across the inside of a bend. Lakes are water up to the stored level over the Relief, from the nearest lake texel within 1.25 texels, and only while the texel is 1/8 of the Voxel wide (level 15 and finer); at the coarser levels the basin's flat floor is what the Relief shows.
- **Ground.** The detail is damped towards the channel; the channel is a parabola of the depth; the banks rise from the water at a slope of 8 m / the width (0.35 to 2.5), and the cut fades out between 1.4 half-widths (+3 m) and 2.5 (+30 m) so that a gorge has no cliff where it ends; a levee 15 cm over the water holds it where the Relief dips beside the channel (faded out at sea level). Nothing is cut beyond 190 m.
- **Banks and shores** are the `bank` Material of the Biome of the column, 50 cm deep (#294; before it, sand, or gravel where the Biome's surface was snow).
- **The tint and the thickening** are as above: 1/8 of the level's Voxel for both. A gorge (the Relief over the bed more than the width) is carved at least a Voxel wide (up to a half-width of 128 m), and a coarse Voxel is tinted where a river's centreline is within half a Voxel and the water within a Voxel or so of its height. **The 1/8 cutoff is kept as the ticket has it; the images that tune it come from the 4090.**
- **Bounds.** A brick's `Near` holds the lowest bed, the highest lip and the highest water of the edges and lakes that can reach it. `Planet::ground_range` widens the Relief bound by them only there, and `terrain`'s sky and sea shortcuts use the water's. Tests hold them to every Voxel of hashed bricks near rivers and lakes at levels 0 to 8, the continuity of the ground and the water at three levels (a quarter of a metre apart across texel and face borders), and the seams of the cube.
- **Cost.** A brick with no river within three texels takes one lookup: the map has a bit for each texel, which says whether a river's start or a lake is within three texels (`WorldMap::wet_near`, 3 MiB at 2048², made with the map and on a cache load in parallel, the same at any thread count, not hashed and not stored). The 5×5 scan, which every brick paid at first (0.31 to 0.40 µs a brick), is now 0.07 µs on the ring and the range; the coast, which is near river mouths and scans, is 0.27 µs (0.45 to 0.57 before a thread kept the scan of its last four texel boxes: the bricks of a ring are over a few boxes, so the edges of a box are made once, `Scanned` in `rivers.rs`). `gen_cost` prints the share of the bricks with water near and the scan's cost.
- **MFD fallback:** not needed: the channels are made from MFD's dominant receiver. **The cost did not fit as first built, and does now.** A brick by a river cost 107 µs, 28 times a ground brick, because the bounds on the ground that the shortcuts rest on were those of everything the scan found, so more than half of the bricks of a ring about a big river (55%) were worked out Voxel by Voxel, against 7% of the Spawn's. The bounds are now per brick (`Near::bounds`): for each channel, the brick's own distance from it and place along it, the floor at the lowest and the highest it can be there (the bed's parabola in the channel, rising from the water at the wall's slope beside it), the cut's pull by the least and the most fade the channel has there, the detail damped by the most fade of any, the levee's lip as it falls at half a metre a metre and is never above the channel's own floor, the water only over the channel, and the ground at most the floor where the whole brick is in the channel's core. 10% of the bricks of the river ring are now worked out, and the set costs **11.9 µs a brick** (2.8 times main's 4.22 at the same place; 107 µs before): a test holds the share under a fifth (`the_bricks_around_a_river_are_decided_by_bounds_and_not_worked_out`). It is still above the Spawn's by 8 µs, inside the 25–35 µs that the build adds in total (#247). What is left of it is the channel's own work per Voxel of the bricks that straddle the water (`Near::shape`: the spline's distance to each edge of six parts) and the scan of the first brick of a box; a per-column evaluation or a cull of the parts a brick cannot reach would take more, and goes on the follow-up list.

### Climate (#245)

- **Temperature.**
  - About 30 °C at the equator and −30 °C at the poles, with a lapse rate of 6.5 °C per km.
  - The snowline is about 5 km at the equator and drops toward the poles, so the 8 km giants are snow-capped even in the tropics. The Biome choice holds that (#293): land below 0 °C and above 1 km is a snow Biome (Glacial peaks or Snowy plains), and tests on 1024² maps of three seeds hold that the tropical land above 4.6 km and the land below −10 °C are at least 85% snow Biomes (below 100% because a valley or a coast has no snow row).
- **Moisture.**
  - Earth-like wind bands (trade winds, westerlies and polar easterlies) carry moisture in off the oceans.
  - It rains out on the windward side of ranges. That gives rain shadows behind them, dry continental interiors, a wet equator and dry subtropics (about 25–35°).
- **Noise** shifts temperature and moisture by up to about 15%.
- **Storage:** temperature and moisture are 8 bits each per texel. The Biome and the blend weights are derived per brick from the 3×3 texels around it.
- **Arithmetic.** Latitude enters as the sine of latitude (the unit direction's component along the axis), never as an angle. Bands and temperatures are splines over it, so no `asin` or `cos` is needed (ADR 0003).

### Biomes (#245, #249, #259)

- **How a Biome is chosen** (#249).
  - The Landform comes first. Within its family, a place takes the Biome nearest its temperature and moisture point. There are no gaps or overlaps, and the distances give the blend weights at borders.
  - The rare Biomes (★) sit at the extremes of the variant field, in big patches covering about 10–15% of land.
  - Altitude follows from the lapse rate, so one range can run from jungle mountains at its foot to snow at its top.
- **Blended borders** (#245). Landform settings blend smoothly across Biome borders, so the land never steps. Surface Materials mix over a few hundred metres with noise. The prototype's sawtooth Material edges at the 245 m texels (#246) are what this removes.
- **The ground under a Biome** (#249).
  - A surface Material.
  - A subsoil of a set depth.
  - Optional strata bands by depth, such as the badlands stripes.
  - Bedrock by Landform: granite in ranges, basalt in volcanic land, and sandstone or limestone in sediment.
- **Shared rules** (#249).
  - Steep slopes show the bedrock.
  - Land above the snowline is snow.
  - River banks and lake shores take each Biome's bank Material: sand in deserts, gravel in cold country, mud in wetlands.
- **Strata depth.** Today's `STRATA_DEPTH` (48 m) and deep rock below stay unless a Biome's row says otherwise.
- **Added Formations** take their Biome's strata by depth below their own top, so a sky island has topsoil on top and rock below (#244).
- **Ocean Biomes** split at the shelf break, about 150 m. The shelf Biomes cover the shelf, and the deep Biomes start at the slope. Their borders blend, as on land (#258).
  - **Group A:** the split is a depth of 150 m. **Group B:** it is the profile's shelf break.
  - Reefs grow only on the warm shelf, shallower than about 40 m, including atolls (#258).
  - Today's 60 cm ice on polar seas becomes the Frozen sea Biome's surface.
- **Cave Biomes** (#259). These are about six rows in the same table, as their own family, chosen by the surface Biome's moisture, its rock and the depth:
  - lush caves under wet land;
  - dripstone in limestone and dry land;
  - ice caves under frozen land;
  - basalt and lava caves under volcanic land;
  - crystal caves under the amethyst canyon, and rarely elsewhere;
  - plain rock otherwise.

  A Cave takes the Cave Biome of where it is, and the surface keeps its own Biome.
- **Plants.** Each Biome lists its Plant kinds and a density, as data (`plants` in `biomes.toml`). #205 builds the trees, the cacti and the fallen logs; #273 the ground cover and undergrowth (its own list, `cover`, below). The next build is [`docs/plants.md`](plants.md): 21 tree kinds, vines and sea Plants (#522 to #534, which replace #274). What follows is what is built today.
  - **Done in #205** (`planet/trees.rs`; the module's text is the spec of the build, ADR 0002 has the coarse-level rule). Each Plant is grown from the seed by a parametric grower of its kind (conifer, broadleaf, jungle, savanna, cactus, fallen log or stump): tapering capsule limbs and clumps of leaves (ellipsoids and cones), so no two trees are alike. Where they stand is a lattice of 6.4 m cubes with two candidates each, as the Crystal clusters' (a candidate's anchor must be in its own cube, so every brick, at every level, and the server make the same Plant); a Biome's `plants` are chances laid end to end under one draw. `copse` is broadleaf trees in the patches of a low-frequency noise (a few lone ones outside them: the Meadows), `riparian` broadleaf trees within 40 m of a river or a lake (the dry Biomes' gallery forests: Savanna, Arid peaks, Sandstone valley, Desert dunes and Cold steppe have them at forest density, a 0.65 share, about 80% under crowns; away from the water those rows are what they were). A Plant only fills air. Its proven bound and reach are 42 m up, 12.5 m to the side and 1.5 m down (`UP_REACH`, `SIDE_REACH`, `DOWN_REACH`), and `air_below`, `region_top` and `max_radius_for` know them.
  - **Walk-through** is a Material property (`walk_through` in `materials.toml`: leaves and flowers, and the grass tufts, ferns, flower heads and mushrooms of the ground cover, #273), read by collision on the client and the server (`sim::Footing`): a character walks through leaves, and stands on wood, a branch or a log. Leaf Materials include conifer needles, jungle leaves, savanna leaves, dry leaves and #403's brighter and deeper leaves and blue needles (one shade per tree, R5; a broadleaf tree of a dry Biome has dry leaves, yellower than the Temperate forest's, and the Voxels of a Material vary by its noise).
  - **Crown gaps (#403).** A broadleaf, jungle or savanna tree is no longer a trunk with solid ellipsoids: its trunk leans and S-curves, and draws one of three habits per tree (about 65% decurrent, forking at 35 to 55% of the height into 2 to 4 leaders 25 to 45° from vertical; about 30% excurrent, a leader to 0.9 of the height with 5 to 9 staggered laterals; about 5% multi-stem; savanna always forks low at 30 to 50%, and jungle is a clear bole with limbs only in its top quarter). Each limb, branch and twig has 4, 3 and 2 capsules, turns at its joints by an up tropism for leaders and leading children or a droop growing with length for laterals, and forks by the golden angle and ±25° jitter; angles are turned by `tan(θ/2)` with no trig, and radii follow the pipe rule down to one Voxel. A savanna tree is an umbrella: a low fork into 3 or 4 sinuous limbs, each with two side branches, that climb and spread to one flat canopy. A branch, and the trunk above a quarter of the height, is there at a level only while it is at least half that level's Voxel wide, so that a far crown is not brown. Leaf clusters sit at the ends of limbs, branches and twigs, never along them: flattened ellipsoids 0.62 to 1.3 times their kind's radius, about 0.6 to 1.3 m for broadleaf and savanna (flatter for savanna) and 0.85 to 1.8 m for jungle, with a per-tree leaf shade from two or three Materials and a per-tree scale and straightness (R5). More clusters, on thin twigs, fill the places where the crown is open seen from above, and bridge clusters that would hang alone, so a crown is joined masses with sky between them. **Holes (#403).** At levels 0 to 2 (Voxels up to 20 cm) a cluster is leaf nearly all through its core and lacy at its rim: a mask made once from the hash (value noise in cells of 15 and 30 cm, drawn out upward twofold) takes 10% of its core and up to 66% of its rim, small holes of 10 to 30 cm right through; its outline is cut back by up to 34% of the radius in lumps of 60 cm, so a crown does not read as an ellipsoid; and a few leaning tunnels (8% of the area) run up through the whole crown, so a ray up finds the same place open in every cluster it passes (`planet/trees/holes.rs`). A conifer's pads and fine tiers have the same holes. At levels 3 to 5 a cluster is solid and drawn smaller (0.78 of its radius at levels 3 and 4, a little more at 5): holes of 10 to 30 cm cannot show in 40 cm Voxels, and this size sits between the one that keeps the carved cluster's leaf volume and the one that hides as much sky. A conifer's fine tiers are drawn at 0.95 of their radius at level 3 and 1.03 at level 4: any smaller and a snowy forest was thinner from above far off than near. Above that the crown is level-aware (R3): one shrunk flattened leaf mass per primary limb at levels 6 and 7, and one crown envelope at level 8, sized from the clusters' bounding boxes and volumes; one tree mass at levels 6 to 7 and the envelope at level 8 also claim the coarse Voxel holding their centre, so every tree has at least one Voxel at every level 0 to 8. Leaf volume stays in 0.5 to 2 times level 0 at levels 1 to 4 and up to 3.5 times at 5 and 6 (solid Voxels as wide as a cluster need more volume than the open leaves of level 0 to cover the same ground), and adjacent levels 1 to 6 stay within 0.67 to 1.5 times (1.8 from level 5, and for a conifer's step to level 3); levels 7 and 8 have a one-Voxel floor a tree. A conifer keeps stacked tiers as drooping whorls of branches with flat needle pads, a notch yaw and count (5 to 9) per tier and tree, needles round the trunk between the upper whorls, a narrow leader of needles past the trunk's tip, a fine cone core and pads at levels 0 to 4 (with the same holes at levels 0 to 2), a tier mass at 5 to 7 and an envelope at 8. The trees are denser (`Kind::pack` and a chance draw when a Biome's chances add to more than one), and the canopy cover stays in the test's bands (from above at level 0, Temperate forest and Jungle 70 to 95%, Boreal valley 50 to 72%, Savanna 3 to 14%). The shape stays inside the old reach (`SIDE_REACH`, `UP_REACH`), so no bound was loosened; a Plant only fills air, wood still wins, snow still needs open sky, and the arithmetic is `+ - * /`, `sqrt`, `abs` and comparisons. On the fixed 16 m square of Temperate forest from 1 to 25 m above the ground the sampled leaf share is 8.3%, inside the test's 7.4 to 9.2% band, with 31 654 level-0 mixed bricks, inside the test's bound of 34 800. That is on generator 26's ground: the terrain wave moved the forest the square stands in, which now holds 12 trees where it held 6. On the ground before it, the same square had a share of 6.2% (main then: 23.6%) and 19 668 mixed bricks against main's 7 533 (2.6 times), and the 32 m region (`print_a_forest_regions_leaves_and_bricks`) had a sampled share of 4.4% with 103 550 mixed, 94 881 leaf-bearing and 167 uniform leaf bricks of 678 943 at level 0. The site cache counts the real bytes of each cube against its byte budget and packs `Prim` to 48 bytes (`f32` local shapes), so the low-end cache keeps about 3 000 cubes of the 35 MiB it is given (12 KiB nominal a slot, real bytes counted, against 1 120 in the first crown-gaps cut).
  - **Far levels.** Plants have shapes in the levels up to `MAX_LEVEL` (8, 12.8 m Voxels): wood is there while it is at least 1/8 of the Voxel wide, and then at least half a Voxel in radius, while leaves follow their coverage bands (clusters at 0 to 5, limb masses at 6 and 7, the crown envelope at 8) at their true size, with a coarse centre-claiming mass and envelope so no tree vanishes at levels 6 to 8. Above it a coarse ground Voxel of a Biome whose trees cover more than half the ground takes the canopy Material, so a forest reads as forest from orbit (the shape never changes). **Far trees are kept (owner, 2026-12-11).** A forest must read as trees on a distant hill and not as a flat tint, and no tree may vanish at the border of two levels: a tree of 12 to 20 m is one Voxel or more across at level 8, so the shapes go up to the last level where a tree is about a pixel (the first cut of this ticket stopped them at 7, 6.4 m Voxels, where a level 8 border dropped every single tree and 8 % of the Plant rays of a walk). Level 9 (25.6 m Voxels, a tree under a Voxel across) would have them for 6 times a level 8 brick's cost; it is one constant, `MAX_LEVEL`, and a remade golden, and the cost is in `docs/perf/resource-audit.md`. The streaming tests hold it: in a settled scene no ray misses a Plant in a brick as fine as the oracle's (the oracle being two levels finer all round) and the thin parts that a coarser brick drops, a trunk or a limb under the Voxel's rule, are a tenth of the Plant rays at most (1 of 32 measured); a walk's catch-up misses 1 % of its Plant rays (bounded at 5 %); a scene made afresh at the level the bands say misses none. Snow lies on the leaves of a tree whose ground is snow, with open sky over them: nothing of the tree itself above a leaf and no neighbour's crown above it either (a leaf under another tree stays a leaf).
  - **Cover** (the share of the ground that has a crown over it, from above, measured on the test Planet): about 80% in the Temperate forest and the Jungle, 60% in the Boreal valley, about 8% in the Savanna, a few per cent in the Meadows.
  - **Ground cover and undergrowth (#273, `planet/trees/cover.rs`; its module text is the spec of the build).** Open ground stays the grassy Materials, with no carpet of grass Voxels: the cover is **clumps** grown from the seed on top of it, so the bricks over the ground stay mostly air. A Biome lists them in `cover` (`{ kind, density }`, shares of the cover's candidate places laid end to end, at most 1, `biomes.toml`): `grass` (7 to 14 tufts of cones 16 to 40 cm tall), `dry_grass` (half as tall again), `flowers` (3 to 7 stems with a head of pink, yellow, white or blue, in drifts of a noise 26 m across with a few strays outside), `fern` (4 to 8 arched fronds), `bush` (solid twigs forked from the foot to walk-through leaf clumps, 0.9 to 1.5 m), `shrub` (a low bush, 0.5 to 0.85 m, with dry or needled leaves) and `mushroom` (2 to 6 under red or brown caps, in patches 13 m across). Moss stays a ground Material; the glowing kinds are #207.
    - **Same machinery as the trees, a second layer of it (`Layer`).** A clump is a `Tree` of small parts of its own, so it is placed, cached, bounded and sampled by the code the trees use: the lattice of 6.4 m cubes with 8 candidates a cube (a candidate is kept where the ground is the row's own surface, not snow, a bank or steep bare rock, and under the kind's slope), its own cache of sites (a 128th of the memory to use, from a floor of 48 MiB to a ceiling of 512 MiB: 64 MiB on 8 GB, and the floor on the low-end reference's 5 GiB free), its own reach (2.8 m up, 3 m to the side, 0.9 m down: `COVER_UP_REACH`, `COVER_SIDE_REACH`, `COVER_DOWN_REACH`) and the same rule for a part at a level (there while it is at least 1/8 of a Voxel wide, and then half a Voxel in radius). It is made after the trees and fills only the air that no tree has (`plant_layer`, `plant_in`); `air_below`, `region_top` and the proven per-brick bounds (`plant_reach`) know its reach, and only the bricks in the few metres of air over the ground ask where its clumps are. The clump follows the ground: where the map says the slope is over 5% two probes 1.5 m away give the way it rises, and the tufts stand on that plane with their bases 12 cm under it.
    - **Scene memory (the hard floor: 4 GiB on the default profile and 512 MiB on the low-end profile; 704 MiB when this was written).** The shapes are in the levels 0 to 2 only (`COVER_MAX_LEVEL`, 20 cm Voxels): above them a tuft is under a Voxel, and a brick over the ground would be a brick of air kept for a hand's height of grass. A tuft is under a brick's height (40 cm) of the ground's own brick, so the cover adds few bricks and mostly words to the ground bricks (a palette of more Materials): see `docs/perf/resource-audit.md`, "Ground cover (#273)", for the estimate of what it adds to the scene.
    - **A small machine thins it (owner, 2026-12-12: the low end may thin the cover, as it has fewer levels of trees).** `Planet::cover_density_for(machine::profile())` is the share of the candidates kept: 0.35 on the low-end reference (4 threads and under) and up in steps to all of them from 12 threads (the 4090's PC), set where the client makes its Planet. A candidate's rank is drawn at the same place of its stream whatever the share and the candidate is dropped if the rank is over it, so a thin Planet's clumps are a subset of the full one's, bit for bit; the cache of cover cubes is keyed by the share, so two Planets of one process do not read each other's. A Planet that a test makes has all of them whatever machine it runs on. Twigs are the only solid part of the cover, so a thin machine has fewer of those and a character may meet one the other does not: collision reads the store each side holds.
    - **Generator cost** (`gen_cost`, one thread, against the same tree with the cover off): within the machine's noise on every set (spawn ring 5.34 to 5.09 µs a brick, a Meadow ring 6.37 to 6.39, a forest 10.67 to 10.63); see the audit's "Ground cover".
    - **Measured on the test Planet** (`planet/trees/cover.rs` tests, clumps a hectare): about 1 300 in a Meadow (grass, flowers and bushes), 900 in a Temperate forest (ferns, grass, mushrooms and bushes), 1 300 in the Savanna (dry grass and shrubs) and the Jungle (ferns), 750 in the Wetlands, 440 in a Lush valley and 360 in a Boreal valley (their walls are bare rock since the relief drama, #383) and 50 in the dry Biomes of the desert, and none on snow or in the sea.
- **New Materials** are added as Biomes need them. Expected: terracotta tints, ash, pumice, podzol, chalk, travertine, packed ice, pink leaves and reef. The limit is 255 Materials (a test keeps four entries per Material within 1,023, #497), and `materials.toml` has 79 Materials today (nine of them the ground cover's, #273).

**The catalogue (#249).** ① is wave 1, ② is wave 2, and ★ is rare. Brackets give the Formations a Biome allows; sea stacks are added to the cliff coasts (#256). Look-dev tunes the names, colours, exact Climate points and variant thresholds.

| Family | Wave 1 (26) | Wave 2 (16) |
|---|---|---|
| Range | Glacial peaks (cold; snow, ice, granite) [leaning cliffs]; Alpine highlands (cool and wet; grassy soil, granite outcrops); Rocky mountains (temperate; conifers, granite, gravel scree); Jungle mountains (hot and wet; moss, leaves on steep slopes); Arid peaks (hot or temperate, dry; rock, gravel, dry grass) | ★ Emerald peaks (temperate and wet; vivid moss) [spires, sky islands]; ★ Painted mountains (hot and dry; banded terracotta) [spires] |
| Valley | Lush valley (temperate and wet; grass, flowers, mud on banks); Boreal valley (cold; podzol, conifers); Wetlands (warm, wet and flat; mud, peat, pools; glowing flora); Tundra valley (cold and dry; gravel, moss, snow patches); Sandstone valley (hot and dry; sandstone, red sand) | ★ Cherry valley (temperate; pink blossom) [sky islands] |
| Plains | Meadow (temperate); Temperate forest (temperate and wet); Jungle (hot and wet; glowing flora); Savanna (hot, medium); Desert dunes (hot and dry); Cold steppe (cold and dry); Snowy plains (frozen) | ★ Desert oasis (hot and dry; palms, pools) |
| Coast | Sandy beach (warm or temperate); Rocky cliff coast (temperate; granite) [leaning cliffs, arches, sea stacks]; Frozen coast (cold; gravel, ice) | ★ White cliffs (temperate; chalk or limestone) [arches, sea stacks] |
| Ocean | Warm shelf (pale sand, reef); Temperate shelf (sand, gravel); Frozen sea (sea ice); Warm deep; Temperate deep; Polar deep | |
| Canyon | | Badlands canyon (hot and dry; terracotta bands) [spires]; Desert canyon (hot and very dry; sandstone) [arches]; Glacial chasm (cold; ice walls) [leaning cliffs]; ★ Amethyst canyon (crystal) [crystal spires], crystal caves |
| Plateau | | Mesa (hot and dry; terracotta, flat tops) [spires]; Blooming plateau (temperate and wet; flowers); Frozen plateau (cold; ice cap) |
| Volcanic | | Volcanic peaks (basalt, ash, obsidian, lava vents); Ashen savanna (hot; ash, dry grass); ★ Caldera (a crater lake); ★ Geothermal fields (travertine, hot pools) |

The lists give 26 Biomes in wave 1 and 16 in wave 2, 42 in all; #249's text says 25 and 17. The lists are what is built (see "Decided with the owner"). Trenches are a Landform shape, not a Biome.

### Detail below the texel (#246, #267)

From 5 km and on the ground, #246's shots read as smooth swells, because the value-noise detail had no ridge or erosion detail below about 490 m. **The owner chose in #267: ridged noise along the range, only** (gullies on the stored receivers and talus and scree are not built). #295 builds it, on a detail whose octaves are #289's gradient noise.

- **The seven octaves are gradient noise** (cells of 205 m down to 3.2 m, 20.3 m of amplitude in all, ADR 0003's arithmetic). The MIN_CELL rule (an octave under 4 samples of a brick is left out) and the per-brick cache of sums are kept. **They are as rough as the value noise they replaced** (review of #353): gradient noise filling [-1, 1] has a root mean square of 0.22 where the value noise's was 0.37, so a hill was 40% lower and a ridged octave's valleys were wider. The noise is scaled by `LIFT` (1.68) over its bound before it is shaped, which gives the old RMS back (0.370 against 0.37; `the_octaves_have_the_roughness_of_the_value_noise_they_replaced`) and the ridged fold's mean (-0.399 against -0.395), where scaling the amplitudes would have kept the first and moved the second, and so the ground, 12 m. The hills are 17 m on 205 m, and the rises 0.3 m on 3 m.
- **The ridged layer** (`detail/ridged.rs`) has three octaves, cells of 102 m, 26 m and 6.4 m, each of an amplitude of 10% of its cell (**13.4 m** at most in all; `ridged::REACH`). The noise of a cell is the gradient noise's blend of `v_c . d_c` with the corner vectors `v_c` not from the table but from the map: at each lattice corner of the cell, **the uphill direction there along the ground** (`WorldMap::grain_at`: the slope at each of the four texels around the point, each in its own cube face's frame (central differences of the elevation, across the edge and the corners as `fields_beyond` reads them), interpolated bilinearly, so the direction is continuous between the texels **and across the cube's edges and corners** (the first version took each texel's slope in the frame of the face of the point and jumped at the edges: the relative jump of the slope across them, median 0.23, 90th percentile 0.61 and at worst 1.17 over 4 852 samples, is 0 over 4 946 now; `the_grain_is_continuous_across_the_edges_of_the_cube_and_at_its_corners`)), **turned by up to 40 degrees by a hash of the corner** so that the crests are not terraces, times a strength (none under a slope of 0.08 and under 250 m, all of it above 0.40 and 1 500 m, smoothstepped) times a hashed factor of 0.4 to 1 and a sign. The noise varies mostly along the slope, so its zero surfaces and the creases of the fold run along the contours: the range's own axis. The shape of an octave is #289's `fold` (Vanilla's peaks and valleys) of 1.5 times the noise, raised by one and halved to lie in [0, 1], so that where the strength is 0 the layer is 0 and meets the plain. The layer is added to the detail with a share that rises from 0 at 150 m to 1 at 400 m of the map's elevation, **times the map's `rough` field** (`0.35 + 0.65 rough`, so smooth ground has a layer of a third of its height and rough ground all of it, as `scale` does for the octaves).
- **Bounds and reach** (ADR 0012). A box inside one cell takes the **intersection of proven ranges**: interval arithmetic over the trilinear blend of the corner terms (`noise::blend_cell_range`: tight near a cell's corner, about 3 times the sampled width in mid-cell), for the cells of 128 lattice points and more the **second-order bound** from the value and gradient at the box's centre and the Hessian's bound (`noise::lattice_taylor`; `HESSIAN_BOUND` 122 against a measured maximum of about 14), and the **gradient's interval over the box** (`noise::lattice_linear`: the octave's noise is linear in the box's offset to within the Hessian's bound, with the gradient in an interval). **The octaves' bounds are joined**: the sum of the seven octaves' own ranges adds their widths, and the interval of each octave's gradient, taken together with the shape's slope (a plain octave's is 1, a ridged fold's is -2 or 2 and changes where the noise crosses zero), bounds the sum as a whole; the box takes the tighter of the two. A box wider than 32 lattice points along an axis could be **cut into pieces** (`PIECES`, at most 8 an axis) and the pieces' bounds joined, but **a piece costs about 25 µs and a coarse brick 30 to 60, so the cut is off (`PIECES` = 1: the owner's decision of 2026-12-06, which keeps the look and makes the gradient noise itself cheaper instead)**: with 8 a brick of levels 4 to 9 cost 140 to 580 µs against `main`'s 33 to 20 (one thread, the test Planet's Spawn), and the real-time tests' cold start took 20 times as long on CI. A level 0 brick is 5 lattice points wide and was never cut. **The brick's box is a few points wide, and a brick's own bound is one evaluation.** The box of lattice points under a brick (`Detail::lattice_box`) is made from the corners' real projections onto the sphere of sea level with room for the sphere's curve and one rounding at the ends, 5 to 8 points wide at level 0 (it was 9 to 13, with a whole point each way for the rounding and another for any curve at all), which alone took the worked-out bricks of the ring from 222 evaluations of the elevation cell's fields to about 86 a brick, the number `main` makes: the cost of a worked-out brick follows the looseness of its ground bounds, since the band `[sea + low - radius, sea + high - radius]` is worked out Voxel by Voxel at about 140 ns each. For a box of at most 16 points (`SMALL_BOX`: a brick's, not a ring's or a region's, whose ranges are tighter) in one cell of the octaves of 256 points and more (`EXPAND_FROM`, 0.008 of a cell), the noise is its **expansion at the centre** (`noise::lattice_expansion`: the value, the exact gradient, and the Hessian's worst case `½ Σ |Hᵢⱼ| rᵢ rⱼ` as the remainder, 36 on the diagonal and 42 off it): one evaluation of the noise and its gradient where the gradient's interval and the blend's range are two passes of interval arithmetic, and the joint across octaves adds the remainder as it adds the margin. A plain octave of a smaller cell in one cell takes its linear form once, for its own bound and the joint's. The expansion from 128, 256, 512 and never: the ring 4.55, 4.36, 4.64 and 5.39 µs a brick (one thread; 5% between runs) and the joint's width over what the box's points hold 4.07, 3.55, 3.27 and 2.78 times, so the tightness test holds 3.7 times and its soundness assertions are unchanged. A box across the face between two cells is cut at it into up to eight, each in one cell (the layer's own); the layer's own bound is the interval of its blend and the shape's range, on every piece. Every one is tested against sampling on hashed boxes (`the_octaves_bounds_hold_at_every_lattice_point_of_a_box_and_the_joint_is_tight`, `the_noise_range_over_a_box_holds_at_every_lattice_point`, and the noise module's tests of the interval, Taylor, Hessian and gradient bounds). `detail::REACH` is **62.8 m** and `REACH_DOWN` **25.0 m** (the plain octaves go `LIFT` times their amplitude either way, the ridged fold `-1` down and `2 LIFT - 1` up, and the channels 3 m; the layer's 13.4 m is on top, and only up), which `max_radius_for` (the client's horizon cap) reads as `DETAIL_REACH`. The interior radius reads the downward reach only: the layer only raises the ground, so the strata and deep rock do not move.
- **Retuned for the 12 km column:** `factor`, `ROUGH_FROM` and `scale` are unchanged: the octaves' roughness is the map's `rough` field (slope and Biome), and the ridged layer takes the height, the steepness and the `rough` field itself. A measure of how much a retune would buy at the 4090's sheet is for the tour of group run A-3 (the dev box has no GPU).
- **Cost and the brick count** (`gen_cost`, one thread, `--stride 4`, `main` at `ddb6d64` against this head; the two versions of the head below): **the sets' excess bricks were slack of the region's height bound, not a thicker crust** (the bound over the ring's one wide box was 60.9 m for 6.9 m of ground at the range site, `main`'s 24.1 for 10.6): `Planet::heights_near` is now the union over 8 by 8 tiles of the ring's square (`RING_TILES`, 64 evaluations once per region, 0.2 to 1.1 ms). **Bricks of a set, `main` -> head with the one wide box -> head with tiles:** ring 1 136 977 -> 1 273 525 -> **1 166 330**; range 1 595 683 -> 2 372 850 -> **1 513 752**; coast 1 285 928 -> 1 536 594 -> **1 252 372**; river 1 706 343 -> 1 919 556 -> **1 462 015**; border 1 181 018 -> 1 426 874 -> **1 235 978**; steep 25 014 (a ball of bricks, the same). The ring is +2.6% over main, the range -5%, the coast -3%. µs a brick, `main` -> head (one wide box, a quiet box, five runs, twice, the first column of each pair being the other's): ring 3.67 / 3.66 -> 4.18 / 4.04; range 4.67 / 4.58 -> 4.74 / 4.61; coast 4.00 / 4.06 -> 7.26 / 6.95; river 14.32 / 14.24 -> 13.78 / 13.35; border 8.75 / 8.69 -> 8.55 / 8.19; **steep** 33.88 / 33.68 -> 34.10 / 32.39 (54.5% decided against 51.8%): within the owner's 10 µs of `main` and inside #247's 25 to 35 µs. **With tiles** (a box at a load of 7 to 11 from other builds, three runs, back to back with main: main 3.78 / 4.80 ring, 5.17 / 5.55 range, 4.55 / 5.33 coast, 16.6 / 15.5 river, 10.6 / 8.8 border; head 4.97 / 5.02, 7.33 / 6.88, 8.58 / 9.08, 19.0 / 24.2, 9.6 / 10.7, steep 33.5 / 37.3) a brick is dearer on average than with the wide box, since the bricks the tight bound leaves out were the cheap uniform ones, and a set costs about what it did (ring 5.5 s against main's 4.3 to 5.5): µs a brick is noisy at that load and is recorded, not gated (owner, 2026-12-10). The kilometre walk's tick p99 (debug, four processors, `taskset -c 0-3`): `main` 11.4 ms (mean 3.0), head 10.4 to 10.8 (mean 2.9 to 3.0), CI ubuntu 9.7 (was 18.9; limit 16.7). **What made the bricks cheap** was not the noise's own cost but the looseness of the ground bounds: a brick that the bounds do not decide is worked out Voxel by Voxel (about 140 ns each), and the head made 222 evaluations of the elevation cell's fields a worked-out brick against `main`'s 86; with the box a few points wide (`lattice_box`) and the noise of a brick's box its expansion at the centre (`lattice_expansion`) the ring went from 6.4 to 4.0 µs a brick. Item 15 of `docs/perf/resource-audit.md` has the breakdown, what was tried and what is left.

### Relief drama (#383)

The owner (2026-12-12): the terrain "looks very flat compared to Tectonic and PlanetSmith and Jon Lin's game". Three causes, three changes, one knob. `GENERATOR_VERSION` is 17 (16 is the Plants, #205), the map's cache key holds the knob, and the six map hashes, the goldens and the water's pinned hash were remade. The code is `world_map/drama.rs` (the presets and the youth of the ground), `world_map.rs` (`erode`), `detail/ridged.rs` and `planet/surface.rs`.

- **The knob.** `BHAYANAK_RELIEF=mild|medium|strong`, read once in `drama::current()` (a value that is not one is said on stderr and `strong` is kept). The default is **strong**: the owner's pick from the look board (2026-12-12: CPU renders of 4 km crops of three seeds, before and the three presets). A map carries its preset (`WorldMap::drama()`; `WorldMap::with_drama` builds another for the tests and the example) and the ridged layer and the bare rock read it from the map, so the process's variable is read in one place. The cache's key holds `drama::key()`: every number of the preset in use and the constants of the youth. The knob stays as a dev override; the other two presets keep their bounds, reach and river tests (below).
- **1. The talus follows the land.** The thermal pass's talus was 0.2 everywhere (49 m a texel). A texel now has a *youth* (`drama::young`, 0 to 255) from its height and the plates' uplift byte: nothing under 150 m, all of it from 1 km, and 0.6 of it outside the collision belts rising to all of it in a belt (`YOUNG_BELT` 0 to 0.6 of the uplift). Its talus is 0.2 at youth 0 and the preset's at 255: **0.45, 0.7 and 1.0** (mild, medium, strong), in a straight line between. Two neighbours trade at the greater of their two taluses, the same from either side, so what one sheds the other gains, material only moves (the heights' sum is held by `the_talus_follows_the_land_and_material_only_moves`) and the pass is the same at any thread count. The pass reads one more byte a texel and has the same steps and the same pieces as before: **+1.3 s of the build** (erode 2.1 s to 3.4 s at 16 threads).
  - **Why not "low erosion".** The issue asked for the steep talus where the erosion was low. Measured on the client's seed before the thermal pass (`DBG` run, not kept): of the texels steeper than 30 degrees, 37% have lost 80% of their height or more to the rivers, 60% are outside the collision belts and a fifth are under 500 m. The walls of the incised valleys are the steep ground; making cut ground "worn" (an earlier head of this PR did, with the cut share) left them at today's talus and moved the land over 30 degrees by 0.1 point. The height decides, and the belt raises it.
- **2. The ridged layer** has five octaves, cells of 410 m, 102 m, 26 m, 6.4 m and 1.6 m (`drama::RIDGED_CELLS`; a preset gives each its share of its cell, 0 leaves it out), and a strength that is whole from a lower slope and height. Medium: shares 0.06, 0.16, 0.18, 0.18, 0.12 (it was 0.10 on the three middle cells), the strength from a slope of 0.04 (0.08) whole at 0.24 (0.40), and from 150 m (250) whole at 900 m (1 500). Mild leaves out the widest and the finest and keeps 0.12 on the middle three; strong has 0.10, 0.22, 0.26, 0.26, 0.18. **`ridged::REACH` is the strongest preset's sum, 72.1 m** (it was 13.4 m), so the Planet's radii and the shortcuts' reach are the same whatever the preset: `ridged::whole` is a preset's own, and `Detail::bounds` and the tests use it. The reach adds about 59 m to `max_radius` and the guard, which are metres on a 320 km Planet; the bricks' own bounds are what decide a brick and they are the preset's. The finest octave (1.6 m) is there for a level 0 brick only (`MIN_CELL`: it has four samples at 1 Voxel).
- **3. Bare rock where it is steep.** The Biome's bedrock shows in place of its surface and subsoil from a map slope of `rock.0` in patches of a share that rises to all of it at `rock.1` (`surface::rock_share`): **0.40 and 0.75 (mild), 0.32 and 0.65 (medium), 0.26 and 0.55 (strong)**; it was 0.28 and 0.55 on a map whose steepest was 0.64, so almost no ground reached it. The bands of the strata show below it, so a cliff reads as banded rock (the Biomes' strata are in `biomes.toml`, unchanged). `STEEP_FROM` and `STEEP_FULL` are gone from `planet`: the preset's are the map's.
  - **The rock's slope is continuous across a texel (round 3).** `Blend::slope` was the gradient of the bilinear elevation inside the texel's cell, which steps at the cell's border by what the land rises more in the next texel than in this one (up to 0.5 on steep ground), and the rock rule, steeper than before, drew the texel grid as squares of 245 m (and the snow fields it cuts as squares of rock in them). The slope is now each texel's own central-difference steepness (`WorldMap::texel_steepness`) blended bilinearly like the temperature, so it is continuous; `the_slope_the_rock_reads_does_not_step_across_a_texel_border` holds it at the steepest 300 texels (at most 0.005 across a border, where the old measure steps by more than 0.05 at the same places). The snow reads only the height, the bilinear temperature and the 200 m mixing noise, all continuous: it needed no change. A cost: `fields_and_blend_at` reads the elevation of up to 16 texels (the 4 corners and the 4 neighbours of each) for the steepness and not 4: the spawn ring is 5.07 µs a brick (`gen_cost`, one thread, `--stride 4`, 3 runs, a load of 5.7) against 4.68 before this round (a load of 6 to 10), about +8%; see the resource audit.
- **Bounds.** The ridged tests hold the bounds at every lattice point sampled, at levels 0 to 10 (sample sizes 1, 2, 4, 8, 16, 32, 64, 256 and 1 024 Voxels), for each preset's map, and the continuity, the plain's zero and the independence of the cache and the thread for each; the Relief's own tests (`relief_tests`, `reach_tests`, the border tests) were run under all three presets (`BHAYANAK_RELIEF=mild|medium|strong`, 48 tests each, all pass).
- **What the presets do to the map** (`world_map` example, 2048², the line `relief` it prints; the share of the land by area whose steepest step to a neighbour is over the angle; before is `main` at 8e39298, the same box at a load of 5 to 8; the summit and the mean do not move):

  | Seed | | over 30 deg | over 45 deg | summit | land mean |
  |---|---|---|---|---|
  | 3030886828 | before | 1.18% | 0.15% | 7 990 m | 1 052 m |
  | | mild / medium / strong | 1.41 / 2.66 / 3.94% | 0.19 / 0.25 / 0.69% | 7 995 m | 1 053 / 1 054 / 1 055 m |
  | 7 | before | 1.35% | 0.28% | 8 038 m | 984 m |
  | | mild / medium / strong | 1.57 / 2.66 / 4.01% | 0.32 / 0.39 / 0.66% | 8 038 m | 986 / 987 / 988 m |
  | 123456789 | before | 1.45% | 0.16% | 8 066 m | 1 346 m |
  | | mild / medium / strong | 1.84 / 3.92 / 5.02% | 0.19 / 0.27 / 0.77% | 8 066 m | 1 347 / 1 348 / 1 349 m |

  Land slope at the 90th, 95th and 99th percentile on seed 3030886828: 0.230, 0.305, 0.624 before; 0.245, 0.345, 0.640 mild; 0.246, 0.348, 0.706 medium; 0.248, 0.352, 0.782 strong. **The map alone does not get far** (honest): with no thermal pass at all the same land is 4.24% over 30 degrees and 1.45% over 45 on that seed, so the 245 m texel map's own ceiling is low and the rest of the drama is the ridged layer (a crest of up to 72 m on top of the texel's slope) and the bare rock. The 45-degree share is a follow-up for the owner if the look board wants more: a steeper talus at the same texel size cannot give more than the ceiling, a finer map or a per-brick steepening can.
- **4. The rivers beside the steep walls.** The strong preset's valleys have walls of 50 m and more, and the channel's own floor took the ground over a skirt of 0.5 half-widths and 2 m (`rivers::core_end`): a cliff of a slope of 16 beside a river 95 m under the map. The skirt is now 4 m wider for each metre that the Relief is over 15 m above the bed (the gorge's `cut`), so a wall is at a slope of 8 at the steepest; `Near::bounds` reads the same function with the greatest `cut` over the hull, so the bounds stay proven (the rivers' own bound tests pass under every preset). Low relief is as it was. *Generator 23 (#389, #334) widens that skirt and the cut's fade to a slope of about 5 and stops the skirt under another channel's water: see "Rivers at the junctions and the cliff test" below.*
- **What moved in the tests** (generator 17, the default `strong`): the six map hashes, the golden bricks of the steep ground, the caves' and crystals' hashes (the ground clusters' bricks are the longest cluster of each box now) and the water side table's pinned hash. The Spawn did not move. `sunlit_ground_clusters_are_on_lit_slopes...` takes a normal within 0.47 of the vertical (the least is 0.579; it was 0.80 under the talus of 0.2), the pyramid's exposed-Voxel tolerance is 0.013 and 0.008 at levels 1 and 2 (measured 0.0117 and 0.0072; they were 0.0065), the beach test's seed is +292, `a_river_is_drawn_at_a_level...` needs 300 cases (390), and the river cliff test walks one cache over the whole profile (a cache that is not a brick's used to hold the channels near the point it was made at for the whole texel, so a long walk met a channel it did not hold: a cliff the walk made. It is now made for the texel's four corners and is made again when a point is not within them, `Near::for_texel` and `Near::covers`) and excuses a wall of water that ends at a fall (where channels of two levels meet) up to 13 m, in at most 8 profiles (12.1 m on 6 of 7 377 profiles; 4 m elsewhere, as before). The trees' canopy tests (`the_canopy_covers...`, `the_band_by_water...`) measure the ground under the slope where the bedrock begins to show (`rock.0`): the strong preset's ranges are steep and the rock's patches take the Plants' places there. The golden has rows on the steepest ground of the map (a slope of 1.23) and the range beside it (0.79).
- **The other presets:** `BHAYANAK_RELIEF=mild` and `medium` pass the ridged layer's, the Relief's bound and reach, the border, the rivers' and the river cliff tests (66 of them, as `strong` does) and fail only what pins the default: the map's six hashes and the water's side table.
- **The look board** (CPU renders of the real ground: 4 km crops every 4 m from the low side, before and the three presets, two sites on each of the seeds 3030886828, 7 and 123456789; shares of the crop by area, bare rock by the preset's rule on the map's slope): over 30 degrees went from 2 to 20% before to 24 to 59% with strong, and over 45 degrees from under 1% to 3 to 21%. Mild shows less bare rock than main (its rock starts at a slope of 0.40, main's was 0.28): its thresholds are the ones to ease if mild is ever chosen.

### Rivers at the junctions and the cliff test (#389, #334 items 1 and 2)

`GENERATOR_VERSION` is 23 (21 is #401's coarse polar sea surface, 20 is the standing Formations #302, and 22 is #413's), the map is unchanged and only the river ground and water moved. The code is `crates/planet-gen/src/rivers.rs`; the tests are `planet/tests/river_tests.rs`, `rivers.rs`'s continuity and centreline tests, and the new junction-wall grid test. #334 item 3's measurement is in `gen_cost` (the Spawn's coarse levels 11–17 beside the river and spawn ring sets); item 4 (the river-sampling bricks' per-column evaluation, cull and `wet` bit) is left for later.

- **A floor or skirt under another channel's water (#389).** Where channels overlap the water surface is the highest of them (`#334 item 1`), and every channel `r`'s floor cap sees each other channel `q`: within `q`'s half-width the floor is capped at `q`'s surface; outside it `near` eases over `max(0.4 * drop, 2) m` at a slope under 5. Away from a fall, channels within the junction-wall limit (`q.water - r.water <= 0.5 m`) are not capped at all. Inside `r`'s own half-width the remaining cap is eased in across only the inner 36% (`smoothstep(0.0, 0.36 * hw, s)`), so the lower bed keeps its depth and no sill is raised across a node. Where `q` is more than `0.5 m` higher than `r`, the cap is held across `q`'s true half-width (`raw_half`, the unthickened width) and eased out over 30% of the drop beyond it (`1 - smoothstep(raw_half, raw_half + 0.3 * diff, s)`), so the dry ledge never ends in a ground cliff. At a junction step of 2 m or less the dry lip gets a thin wet film instead of a dry strip (#389 round 5): its ground is lowered (`0.03 m`, or `0.25 m` for a deep lip) and its surface held `0.12 m` over that ground, so the river continues; a dry ledge remains only at a real >2 m fall (#370). The fall strength is continuous: it needs surfaces more than `LEDGE` = 2 m apart among edges within `3 hw + 10 m`, and either an edge slope above `STEEP` or two edges sharing an end node whose `level_at(t)` at their nearest points differ by more than `LEDGE` (not only their end levels; `meet_fall_strength`), times a ramp to zero over `0.5 * fall_span` of the distance to the fall range's edge, so the cap cannot step at the range boundary. A flat edge merely near a higher channel outside both half-widths is not a fall. Where two channels within the fall range differ by the junction-wall limit while the point is inside one half-width, the point is treated as a fall (`edges_overlap_in_fall`), since the cap may let the junction go dry there; the fall and deep checks have no `by_a_fall` exemptions, and `the_centreline_of_a_river_is_wet_except_at_a_fall` holds both dryness and depth with 0 dry and 0 shallow samples away from a fall. The overlap rule keeps the fall flags on the side table: **wet points at falls 1.65 M** on this head against main's 0.80 M (previous head 1.61 M), and #370's curtain reads them — intended, so it dresses these small junction cascades as well as the >2 m ledges. A lake's rim protects the skirt the same way (smoothly, with an ease that keeps its slope under the cliff test's limit), and the levee at the sea fades out at half a metre instead of 1.5 m (`smoothstep(0.3, 0.5, w)`; reverting to 1.5 m left 0.53-0.54 m junction walls at `3 227 131 probe 12`).
- **The cut's skirt through another channel's levee.** The cut's core (`core_end`) widens with `cut_rise = r.rise + lift.max(0)`, the material actually lifted here by any levee, so a lower channel cutting through a perched higher channel's levee at a junction (the secondary `face 1, texel 140, 243` cliff) has a gentle skirt instead of an 8.5 m half-metre step. `rise` is taken only above water (the Relief and the positive detail over the water); the levee's lift uses its own `levee_rise` (the water over the Relief and the negative detail); the bounds proof still holds at levels 0 to 8 (`Near::bounds`).
- **The fall rule at `(151, 144)` and `(226, 14)`.** `meet_fall_strength` now compares `level_at(t)` at each edge's nearest point rather than only end node levels: at the `face 2, texel 151, 144` junction the downstream edge's level is 3.65 m below the upstream one at the nearest point, so the former worst 3.7 m free-standing wall is a fall (`by_a_fall`), where the cap holds the ground at the upper surface and the water goes dry; `face 0, texel 226, 14` stays wet along its centreline (only its 2 dry samples by a fall remain). The old head (`42cb2d0f`) had 315 dry centreline samples, all by fall, but stood water over the lower bed at junctions.
- **Junction wall and exposed-face tests.** A test places a 0.5 m grid over 45 m about the downstream node of every fourth river texel (1 630 nodes, 23 367 299 grid points, 5 954 836 wet) and counts junction walls (water >0.5 m over both the neighbour's ground and water, away from falls, where two channels are near) and the exposed water face (`wp - max(gp, gq, wq)`, water over both its own ground and the neighbour's top, away from real >2 m falls). Junction walls away from falls are **238** (53 / 70 / 115 / 0 of 0.5–1 / 1–2 / 2–4 / 4+ m) against main's **1 983** (1 483 / 377 / 123 / 0; old head `42cb2d0f` 5 806, 3 198 / 2 271 / 337 / 0). The new exposed-face gate catches the overlap-fall points the old wall gate skipped: **391** (207 / 70 / 114 / 0) against the previous head's 395 (211 / 70 / 114 / 0) and main's 1 688 (1 221 / 353 / 114 / 0). The separate dry-lip test walks every 11th river centreline: **330 dry samples, all at real >2 m falls; 0 dry under 2 m; 0 dry across the full width** (round 4 had 496 dry: 155 under-2 m runs, 39 dry across the full width). The grid's 0.5 m ground steps are >1.5 m at 10 191 points, >2.25 m at 475 (main 9 960), >3 m at 93, max **4.10 m** (main 4.42 m, old head 7.55 m).
- **The secondary `(140, 243)` cliff.** The old head's dry ground climbing 1 136 → 1 157 m over 1.5 m there was the cap's `fall_strength` cutting off abruptly at the `3 hw + 10 m` fall range boundary. With the range ramp and the widened cut skirt the same area climbs 1 136.8 → 1 152.0 m over 5.5 m (slope 2.8, main's equivalent probe 5.5), and the worst half-metre step around the node is 4.13 m in a 45 m grid (`face 1, texel 140, 243`, probe: 4.10 m, main 4.42 m).
- **Tests and goldens.** `river_tests` passes: 12 295 profiles, 0 cliffs, 0 steps, 0 walls, 0 deep; 274 lake profiles, 0 cliffs, 0 steps, 0 walls. The centreline test passes: 615 edges, 321 801 samples, **330 dry by a fall, 0 dry away from a fall, 0 shallow away from a fall**; the dry-lip test has **0 dry under 2 m** and no full-width dry channel; the continuity test passes: 312 690 pairs, 314 seams, **0 small downward ledges**; border tests pass without water skips (`steepest 7.62 over 1126 borders, 7.21 inside Biomes`); the bounds, 1/4/all-thread tests pass. `golden_generator_version` is 23; `golden_coarse_brick_hashes`'s level 6 river brick remains `0xa61f402e5b4fcb8b` (main `0x6a622c4246cd2b51`) and `planet::water::tests`'s pinned side-table hash is now `0x7937fb8049d2ae11` (main `0xa681391b8a7a34ae`, previous head `0xcfd28b1f41d13302`); the other planet-gen golden hashes did not move. The client's pinned drawn sets beside the lake, river and sea are unchanged (`17529770235660245081` / `7749559925358149788` for the river at 2 m and 8 m), `streaming-counts.golden` (`14ddd0f2aff9e24e`) and `BEFORE_SPEED_SCALING` (`efae8a6539fc696c`) are unchanged, and the landscape ground, 500 m and 20 km goldens pass unchanged. The look-dev finder is re-run (`RECORDED_FOR = 23`).
- **Water-holding bricks.** The river set's sampled bricks: **20 621 entries of 540 230** made on this head, the same as main's 20 621 (the earlier `55810370` head had 14 491 from the every-node sill; `42cb2d0f` had 20 829).
- **Cost.** See `docs/perf/resource-audit.md` for the back-to-back `gen_cost` table on this head (the river set's extra cost, entries, and the Spawn's coarse levels 11–17).

### Volcanoes (#257, group B)

- **Three kinds**, plus small cinder cones as detail:
  - **Cone** (stratovolcano): steep, with a summit crater, along subduction arcs. It is 10–30 km across and 1.5–4 km above the land around it (rarely 6 km), with a crater 0.3–1.5 km wide.
  - **Shield:** a broad, gentle dome with 3–8° slopes, in hotspot chains. It is 30–120 km across and 1–3 km tall.
  - **Caldera:** a collapsed crater, from either kind. It is 5–20 km wide, with a rim 200–800 m above the floor.
  - **Cinder cones:** 100–300 m cones on the flanks, made by the per-brick detail, not by map stamps.
  - **The summit cap:** a summit never exceeds the map's highest elevation (8 km). Where it would, the cone is lowered.
- **Placement: about 50–100 volcanoes a Planet.**
  - **Arcs:** one volcano every 30–60 km along each subduction arc, on land or as islands.
  - **Hotspots:** 3–6 a Planet. Each is a chain of 3–8 shields that age along the plate's motion, with the tallest at the active end.
  - **At sea:** a volcano whose top stays under the sea is a seamount (#258). Most continents have some volcanoes, but not all do.
- **Shape: a map stamp before erosion.** Each volcano's radial profile is added to the elevation, with its outline warped by noise. Erosion then cuts radial gullies down the flanks. The per-brick detail makes the sharp crater rim and everything below a texel.
- **Active volcanoes: about 1 in 5,** mostly at the active ends of hotspot chains and among the youngest arc cones. Their rock is fresher and darker. Dormant volcanoes are more eroded and greener.
- **Lava.**
  - Some active craters hold a lava lake of static, emissive `lava`. Fluids come in M4.
  - Volcanic peaks have small glowing vents and fissures.
  - Old flows down the flanks are cooled basalt and obsidian tongues, not lava.
- **Lakes.**
  - The lake fill skips active craters. Dormant craters may hold water.
  - The caldera stamp leaves one low notch in its rim, and the fill floods the floor up to it.
  - Some calderas have a central island, a resurgent dome.
  - A caldera is dry where its floor is cut open to the lowland.
- **Biomes by place on the volcano.**
  - Volcanic peaks on cones and crater rims.
  - Ashen savanna on the lower flanks and the apron, in hot and medium Climates. Elsewhere the surrounding Biome continues there, with patches of ash.
  - Caldera on caldera floors.
  - Geothermal fields on some dormant calderas and hotspot plains, through the variant field.
  - A cold volcano is snow-capped above the snowline, by the shared rule.

### Ocean floor (#258, group B)

- **Depths** are #243's: shelves 50–200 m deep, open ocean 1.5–3 km, and trenches to 4 km.
- **How it's made.** The world map's build measures each ocean texel's distance from the coast and from the nearest plate edge, with the edge's kind. Monotone splines turn those distances into the profiles, with noise on top.
- **Shelves are set by the plate edge.**
  - They are 50–200 km wide on coasts far from any plate edge, and 0–20 km wide where a trench or island arc is close.
  - The shelf break is at about 150 m, then a 3–6° slope runs down to about 3 km, then a gentle rise to the deep plain.
- **Mid-ocean ridges** run along separating plate edges and rise 1–2 km above the deep plain, with a central rift valley. Fracture zones break them into segments every 50–150 km.
- **The deep plain.** Flat sediment plains lie near the continents, with abyssal hills (100–300 m of noise) toward the ridges. Seamounts come from the volcano placement, and scattered extinct ones are added, some with flat tops (guyots).
- **Trenches** are long and asymmetric.
  - They are 30–80 km wide and follow the arc's curve for its whole length.
  - The side toward the arc is steep and the ocean side is gentle, with an outer rise 200–500 m high beyond.
  - They are deepest near the middle of the arc, down to 4 km.
  - The arc's volcanoes stand on a raised ridge behind the trench.
- **Detail: full on shelves, coarse in the deep.**
  - Shelves and the upper slope, down to about 200 m, get the full per-brick detail: rocks, sandbars, reefs and ripples. The floor shows through the static water there, whose transparency is 0.9. *Amended 2026-12-10 ([`water.md`](water.md)): from ticket 3a and 3b, through the shallow see-through, to the tier's depth (2 m on the low-end floor, 8 m on the 4090). From ticket 3a, water within that depth of the surface no longer hides the bed from the loader and the renderer; deeper, the depth tint hides it.*
  - The deep floor gets only the map's shape plus cheap noise. Deep detail comes with Fluids (M4), when players can dive.
- **Rivers:** deltas, fans and submarine canyons (see "Rivers and lakes").

### Caves (#259, group B)

Caves become a carving Formation kind, with depth measured from the Relief (#244). Today's tubes (`caves.rs`) keep their look. **Done in #297:** `Caves` is the kind (`formation::Kind`, a carving one with the band from the Relief down to `MAX_DEPTH`), a `Tube` is its shape (`formation::Shape`), and the Planet reaches them through the same interface as any other Formation. The cubes, the walks and the cave hash are what they were (`golden_caves_hash` did not move); the thread's kept cubes (`KEPT`'s fixed 48) are the Formations' cache, sized from `machine::profile()` (see "Built in #297" below).

| Kind | Shape | Depth below the Relief | How common |
|---|---|---|---|
| Tube system (today's random walk) | passages up to 7 m wide | 15–400 m | most land cells of 1 km, as today |
| Big chamber | a cathedral hall 20–150 m across | 50–600 m | about 1 tube system in 4 |
| Noise cave | spaghetti tunnels and cheese caverns: 3D noise inside a stamp's envelope | 15–400 m | patches over about 20% of land |
| Ravine | a slot 5–30 m wide that breaks the surface | the surface down to 200 m | a few per 100 km²; more in canyon and plateau land |
| Lava tunnel | a tube 5–15 m wide that runs downslope | 5–60 m | under most volcanic flanks |
| Crystal cave | a chamber lined with Crystal clusters | 50–600 m | always under the amethyst canyon; about 1% of cells elsewhere |

- **Depth and reach.**
  - The deepest carving is about 600 m below the Relief, up from 300 m (`caves::MAX_DEPTH`).
  - A chamber of up to 150 m keeps every Cave within today's 1 km reach (`caves::CELL`, `SPAN`), so the horizon cap's bound (#81) holds.
  - Chambers and ravines are wider than today's 7.2 m tubes, so Caves appear in coarser levels than today's 0–7. The claims in `Planet::coarse_brick` and the horizon cap that levels 8 and up never show a Cave are re-proved or changed.
- **Underground rivers: karst sinks and springs.** In limestone and dry Biomes, some surface rivers sink into a Cave. They flow underground along the world map's drainage path and come out downstream as a spring. The cave stream is static water on the tunnel floor, stepped as surface rivers are, and the surface river carries on from the spring.
- **Mouths** open mostly on steep ground: in cliff faces, valley sides and canyon walls, about one per km² in hilly land, and rarely on flat plains. Ravines and karst sinks are open by nature. Ravine sites skip river channels and lakes.
- **Light.** Lush caves have glowing Plants, crystal caves glow, and lava caves hold lava. Dripstone, ice and plain rock caves stay dark except near their mouths.
- **The sea.** Carving never goes below sea level under water (ADR 0012), so there are no Caves under the sea floor yet. Coastal Caves above sea level are allowed.

### Formations and Landmarks (#244, #256, group B)

- **The model** (ADR 0012).
  - A place is solid when it is under the Relief or inside an added Formation, and not inside a carved one.
  - The world map says where, and bricks say what. The map holds each kind's allowance, and a brick finds sites on a hashed lattice, as Crystal clusters do, and evaluates their shapes.
  - Every Formation is a distance-like field with a known greatest slope. A brick's bound is the value at its centre ± the slope × its half-diagonal.
  - A brick widens its Relief bound by a kind's reach only where the world map allows that kind. The sky shortcuts and the horizon cap's highest point (`Planet::max_radius`, which `loader.rs` reads) take the largest reach into account.
- **LOD.** A Formation agrees Voxel for Voxel at the levels where it is about 4 or more Voxels across, and in volume (within 1.5×) below that.
- **The kinds** (#256):
  - **Spire:** a banded column, tapered and roughened by noise, 15–120 m tall (rarely 250 m) and 4–8× taller than it is wide. Its sides step along the Biome's strata bands. Spires stand alone or in groups of 3–10.
  - **Arch:** either a free-standing arch (a bent, flattened band spanning 30–150 m, with its feet on the Relief or in the sea), or a window (an elliptic hole carved through a fin or headland that the same Formation adds). Carving wins, so the hole cuts through the fin.
  - **Leaning cliff:** a tilted slab grown out of a slope steeper than about 45°. It is 30–200 m tall and leans downhill by up to 30 m, so the top overhangs the foot.
  - **Sky island:** a domed top with the Biome's soil, over a jagged rocky underside that tapers downward. It is 40–400 m across and floats 150–1,500 m above the Relief. Islands come in groups of 2–6, with small fragments. A site is skipped if the underside would come within 100 m of the Relief anywhere beneath it.
  - **Crystal spire** (amethyst canyon): the Crystal cluster prism of #204, scaled up to 5–40 m long. Crystal spires grow in leaning clusters and glow.
  - **Sea stack:** a spire in the shallows just off the rocky cliff coast and the white cliffs.

| Kind | Reach above the Relief |
|---|---|
| Spire | 250 m |
| Arch | 150 m |
| Leaning cliff | 200 m (its height; the Relief under the overhang is the cliff's foot) |
| Sky island | 2 km |
| Crystal spire | 40 m |
| Landmark | its own, up to 3 km |

- **Density: rare enough to be landmarks.** From most viewpoints in the Biome you see one or two, not a forest. Look-dev tunes the numbers, and #247 bounds them. Where a Biome allows the kind, there is:
  - a spire group every 1–2 km;
  - about one arch per 10 km²;
  - a leaning slab along most steep faces;
  - a sky-island group every 5–10 km.
- **Water.**
  - Spires, leaning slabs and crystal spires skip sites on river channels and lakes.
  - Arches may span a river, and sky islands may float over water.
  - Added Formations may rise from the sea.
- **Far away.** Spires, sea stacks, arch bands and crystal spires stay at least one Voxel of each level across, until their height drops under about 4 Voxels of that level. The thickening is part of each kind's bound and is tested with it. Sky islands and leaning cliffs keep the normal rule; leaning cliffs end at level 9 (a slab is under one Voxel thick from level 10, whose Voxels are 51 m).
- **Landmarks.**
  - The world map's build places about 30–60 a Planet from the seed, such as a 500 m arch, a sky archipelago or a 600 m spire.
  - Each is a scaled-up kind, placed only where its Biome allows that kind.
  - They are at least about 50 km apart, on land the tour can reach. A seed with too little fitting land gets fewer.
  - The list is kept on the world map, so the look-dev tour and the Spawn can find them.
- **Regions are retired** (#249). The world map's `regions` field becomes per-Biome allowances. Crystal clusters, today in `Regions::CRYSTAL_CAVES`, follow the Biome and Cave Biome allowances. **Done in #297** (see below).

#### Built in #297: the Formation interface, caves as a carving kind, allowances in place of Regions

`crates/planet-gen/src/formation.rs` is the interface; its module text is the spec of the build, and `formation/testing.rs` has the test kind that proves it.

- **A `Kind`** has a name (what a Biome row's `formations` calls it: `ALLOWANCE_KINDS`), an `Effect` (`Add` or `Carve`), a declared reach (`reach_above`, `reach_aside` for an added kind; `band` and `inradius` for a carving one), a hashed lattice of sites (`Lattice`: cubes of a fixed edge, a shape reaching at most `overhang` outside its cube), an allowance it reads from the world map (`Kind::allowance` of a `Ground`: the row's density scale, the family, the steepness and the dryness; the crest comes with the first kind that reads it), and `near`, which gives the shapes that may cover a box.
- **A `Shape`** is a distance-like field: `value` is above zero inside, `slope` is its greatest slope. **A brick's bound is the value at its centre plus or minus the slope times its half-diagonal** (`Shape::bound_over`); `reaches` is that bound above zero, and a shape may know a tighter one (a tube's segment against the box). `covers` is the Voxel: an added shape is sampled at the Voxel's middle, a carved one must hold a ball of `CARVE_BALL` (0.6) of the Voxel's `half` round it (what the caves always did; `Effect::shrink`).
- **The rule** is `Planet::terrain` and `Planet::carved`: solid = (under the Relief or inside an added shape) and not inside a carved one. **Carving wins.** An added shape above the Relief takes its Biome's strata by depth below its own top (`Shape::depth`). A carved shape carves within its kind's band of depths from the Relief (the tubes: from the Relief down to 300 m).
- **The sea rule:** carving never goes below sea level under water. Where the Relief is under the sea, a Voxel below the sea's surface is not carved (`height >= SEA_LEVEL || radius >= sea`), and a kind whose band is all under the Relief skips such a brick without asking for shapes. The Voxels of an added shape that stands in the sea (a sea stack) take its Material, and carving may cut it above the water.
- **The reach in the shortcuts:** `Planet::max_radius` (and the horizon cap and the sky shortcuts with it) widens by the greatest reach of an added kind that the map allows anywhere (`Formations::largest_reach`, found once when the Planet's kinds are set); a brick widens its own bound only where the kind is allowed within its reach (`allowed_near`: the texels that the box grown by the reach is over; across a face's edge it is not known and the kind is taken to be allowed, which is a wider bound and so safe). `air_below` and `region_top` take that reach as they take the crystals' and the Plants'. The sky and the water shortcuts of `terrain` are skipped for a brick with an added shape near it, `solid_below` is not claimed where a carving shape may be (`Formations::may_carve_box`, which for the tubes is `Caves::touches`, with the bricks too wide to ask for taken to touch), and a carved Voxel is a Voxel of a brick that is not decided by the shortcuts. **No kind adds in the game's Planet yet, so none of these numbers move:** the code path is held by the test kind (an added ball and a carved ball on a lattice: `planet/tests/formation_tests.rs`), against sampling, and a mutation of either shortcut fails it.
- **The Spawn** is not set down where an added Formation is allowed overhead (`Planet::clear_of_formations`: no kind allowed within its reach of the ring), as it is not set down by a cave.
- **The cache of cubes.** The cubes of sites (the tubes' cubes, and any kind's) are kept per thread, in one cache for all kinds and types of cube (`formation::cached`: one ring a thread, so the budget below is what a thread keeps in all, not for each type of cube), sized from the machine: a 512th of its memory, shared among its threads, in cubes of 16 KiB, from a floor of 48 cubes (what the caves always kept) to a ceiling of 256 (`formation::cache_cells`: the low-end reference's 4 threads and 5 GiB give 160, 2.5 MiB a thread; a PC of 64 GiB and 16 threads reaches the ceiling). A cube is the same however it is got, so the size changes cost and nothing else; both ends are tested.
- **Allowances.** A texel stores `Texel::extra` (one byte) for what no Biome row gives. Crystal clusters (`planet/crystals.rs`, the bench, the look-dev finder and the tour) read `formation::crystal_allowance`: the row's density for "crystals" if it lists it, else **the stand-in: today's crystal country, from the same noise** (`Extra::CRYSTALS`), until #300 and #304 add the crystal and Cave Biome rows. So no crystal brick moved. The tubes read their allowance at each system's anchor (`1` unless a row lists "tubes") **as a density**: a try at a system grows one if its own draw (a hash of the seed, the cube and the try, apart from the walk's numbers) is under it, so `1` is every try, `0` none and `0.4` about four in ten (`caves::system_is_allowed`, tested). **A box wider than `formation::MAX_BOX_TEXELS` (64 texels, about 10 km on the game's map) is not read texel by texel** (`allowed_near`): the kind is taken to be allowed in it, a bound still, so the cost of a region's box has a ceiling however far a kind reaches (#302).
- **Goldens that moved:** only the world map's (`golden_world_map_hash` and the `HASHES` table of `world_map.rs`, because the texel's byte lost the three regions that nothing read) and `GENERATOR_VERSION` (17). `golden_caves_hash`, every brick, crystal, plant and coarse hash, the Biome table's hash and the Spawn did not move; the look-dev finder picks the places it recorded (the crystal caves are still found).

#### Built in #302: spires, arches, leaning cliffs and sea stacks

The standing kinds are in `formation/spire.rs` (spires and sea stacks: one kind, two constructors), `formation/arch.rs` (`Arches` adds the band or the fin, `Windows` carves the fin's hole from the same sites) and `formation/cliff.rs` (`LeaningCliffs`), with the shared helpers in `formation/stand.rs`. `formation::standing_kinds()` lists them; `Planet::from_shared_map` (the game's Planet) has them, and `with_formations` does not unless asked. The Planet's highest radius (`max_radius`) is the highest ground and the greatest reach of an allowed kind over it (about 250 m for a tall spire or slab), so a sky shortcut and the loader's scene reach the tops of the tallest ones.

- **Spires** stand alone (30%) or in groups of 3 to 10 within 120 m of a site, a site to a cube of 1.4 km. 15 to 120 m tall (3% rare, up to 250 m), 4 to 8 times taller than wide, tapering to 0.3 to 0.5 of the foot, with banded layers (the Biome's strata, then 8 m bands below them) and a rough side. Row density is the share of cubes with a site: 0.48 groups a km² of land at 1 on the test Planet (0.24 at 0.5), tested with a rule that allows them over all the land. **No Biome row of wave 1 lists spires** (owner, 2026-12-13, following the catalogue: they are in wave 2's Emerald peaks, Painted mountains, Badlands canyon and Mesa, #304), so the map allows them nowhere yet and the kind costs nothing until a row does.
- **Sea stacks** are spires of 1 to 3 in the shallows (2 to 30 m deep) beside a texel whose row lists "sea stacks"; 8 to 50 m above the water.
- **Arches** are a half-ellipse band of 15 to 75 m of half-span with two piers, a site to a cube of 3.2 km (about 0.1 a km² where allowed, 0.116 on the test Planet), a site rejected where a foot would be more than 60 m under the springing. Half of the sites are a **fin** instead, a slab with an elliptical **window** that **carves** (`Windows`, which shares the sites and reads the "arches" row). A headland's window (an arch cut through a real cliff) is a follow-up: the fin stands on the Relief.
- **Leaning cliffs** are slabs of 30 to 200 m, a face with a lean of at most 30 m (and 0.4 of the height) toward the downhill side, along most steep faces (one a 200 m cube where the map's steepest neighbour texel is at least 1 and the exact slope at the site too).
- **The allowance is a function of the texel** (`Kind::allowance`, `Kind::may_allow`), kept as one bit a texel and kind (`formation::Allowed`, built once in `Formations::new` by rows on all the threads): a site may be stricter than the texel it is in, never looser, because the bit is read for the texels a box is over. So the cliffs read `WorldMap::steepest_near` (the 3 by 3 texels' steepest), and the stacks the greatest density of the texel's neighbours.
- **Thin shapes at a coarse level** (`Shape::covers_sized`, `stand::thickened`): a spire, stack or arch band is at least 0.87 of a Voxel of the level across while it stands 4 or more Voxels of the level tall, and the brick's margin is the level's Voxel size, so the thickening is inside every bound. It is lost when its height is under 4 Voxels. A leaning cliff and an arch's fin keep the normal rule (volume within 1.5 times, tested for the tallest, longest and biggest of each up to the last level it is asked at: 9 for the cliffs, 10 for the fins). **`Kind::seen_at(size)`** says at which levels a kind is asked for at all: a level-15 box takes millions of 200 m cubes, so a thickened kind (spires, stacks, arch bands) is not asked for where it stands 4 Voxels of the level or fewer, the fins where a Voxel is bigger than the biggest fin in volume (**level 10 is the last** for them, 11 the first without; the coarse goldens took minutes before it, and they are the same hashes), and the leaning cliffs through **level 9** only (the user's decision of 2026-12-23: a slab, at most 200 m tall and 30 m thick, is under one Voxel thick from level 10, so bricks of level 10 and up do not ask for it). What the bounds say about the Voxels of level 0 under a brick (`air_below`, `solid_below`, `max_radius`) has the slabs at every level, so the loader still finds them under a coarse brick of air. The windows, which carve, are asked for only where the arches are allowed (`Kind::allowed_as`: their bits are the arches'), and the carving search is not made for a brick wholly above the ground unless an added shape is near.
- **Biome rows** (`biomes.toml`): Rocky cliff coast lists leaning cliffs, arches and sea stacks at 1.0; Glacial peaks list leaning cliffs at 1.0 and **no spires** (owner, 2026-12-13: the catalogue lists only the cliffs for them).
- **Test fixtures that are not about Formations** (the stepped bench's test Planet, the landscape images, `streaming_tests`, `sim`'s walk tests) are pinned to the ground they were fitted to with `Planet::without_standing_kinds` (which does not scan the map for where the kinds are allowed, as `.with_formations(Vec::new())` after `Planet::new` would): the Spawn rule below moves the test Planet's Spawn when the world map is built with the standing kinds, since an Arches texel is by the old one, and their counts, images and goldens are of the loader and the body, not of the Formations. `Planet::spawn()` returns the world map's Spawn, found when the map was built with the standing kinds, and `without_standing_kinds` and `with_formations` do not move it. The render streaming test has one walk with the standing kinds on, from the first allowed texel beside a formation, so the loader's stepped hole check still sees them. The game's seed's Spawn did not move (`gen_cost`: face 1 texel [1849, 61]).
- **The Spawn** moved on the test Planet (`golden_spawn`) because it must be clear of every allowed added kind, and an Arches texel (the rocky cliff coast's) is by the old one. `GENERATOR_VERSION` is 20; the Biome table's hash and the Spawn's bits are the only goldens that moved (no brick, coarse brick, crystal, plant, cave or world map hash did).

### Ores and Veins (#281, #285, group B)

Ore is ordinary Voxels of ore Materials, placed by the generator from the seed, as Crystal clusters are (#281). #285 is the build ticket; #281's resolution is its spec.

- **Ores.**
  - Coal, copper, tin, iron ore, silver and gold. Gems are the crystal Materials, in pockets.
  - Skyrite on sky islands, Emberite beside active lava, Lumenite (it glows) in crystal and lush caves, and Abyssal ore in trenches and the deepest rock.
  - A few stained-rock Materials (rusty, green).
- **Veins in four shapes,** each with a proven per-brick bound and a declared reach:
  - seams along the strata;
  - streaks (thin, winding sheets) through hard rock;
  - pockets;
  - flecks in river and beach sand downstream of gold Veins.
- **Where, by geology and depth.**
  - Coal is in the sediment under plains and valleys, and iron in sedimentary bands.
  - Copper, tin, silver and gold are in range granite and volcanic land.
  - Each fantasy ore is only in its place, and ore is richer deeper down.
- **Cues.** Veins outcrop on cliffs, cave walls and canyon sides, with stained rock round them.
- **Depends on** the bedrock by Landform, the Cave Biomes, sky islands, active lava and trenches, so it comes last in group B.

### The Spawn (#262)

> **Amended by ADR 0015 / #397 (2026-12-16):** #415 (#296, the Spawn valley) is merged, and this
> branch keeps both its scored Spawn search and the radius curves around it. The text below is the
> original decision.

The Spawn moves when this lands, so the bench paths that start there and the goldens are remade with its `GENERATOR_VERSION` bump.

- **Where: a valley with a view of a range.**
  - Valley or plains land.
  - Meadow, temperate forest or lush valley, all wave-1 Biomes.
  - 20–100 m above the sea.
  - A range of 2 km or more in sight within about 30 km.
- **Safety: every Spawn passes all of these.**
  - The land across the spawn ring varies by at most 40 m.
  - No water, river channel or lake is in the ring.
  - No Cave, cave mouth or ravine is within the ring, or a brick or two below it.
  - No Formation may be allowed overhead: no sky island, overhang or arch.
  - It is at least 30 km from an active volcano.

  The Formation and volcano rules hold trivially in group A. They become live as group B adds those things, and each group B ticket that adds one keeps the Spawn's test of it.
- **Search: the best of a few hundred seeded tries.**
  - The tries that pass the safety rules are kept, and each is scored: a range in sight, a river or lake within a few km, and a Landmark in view. The best one is taken.
  - "In sight" is a line-of-sight test over the world map's texels. The character starts facing the best view.
  - The search is a pure function of the seed and the world map (ADR 0003). It runs in the world map's build, within its time.
- **Fallback: the rules relax step by step.**
  1. Drop the view first.
  2. Then the Biome.
  3. Then the height band.
  4. The safety rules are kept to the last.

  The final fallback is today's "land that varies least", so every world map has a Spawn. The report says which step was used.
- **Replaced:** today's `Planet::spawn` and `spawn_where` (temperate land 20–100 m above the sea within the first of 4096 seeded tries, with no river or lake in reach of the ring and the least rough of the first twelve such places, #293).

#### Built in #296
`crates/planet-gen/src/planet/spawn.rs` is the Spawn search (#262), run in the world map's build after the texels and kept in the `WorldMap` and its cache file (`BVXWMAP7`; the key holds `spawn::key()`, and the Spawn is a fixed 119 bytes after the texels, covered by the checksum with them). `Planet::spawn()` returns the point, `Planet::spawn_info()` the `Spawn` (point, direction, facing, view, score and fallback step), and `Planet::spawn_facing()` the facing. The client's `spawn_camera` starts the character facing the view; the in-process server starts on the same `WorldMap`'s Spawn.

- **The rules and the search.** A Spawn is valley or plains land whose column Biome (`Planet::biome_at(point, 1.0)`, not the texel's stored Biome) is a Meadow, Temperate forest or Lush valley, 20 to 300 m above the sea, with a range (a Range-family texel) 2 km or more above the sea in line of sight within 30 km, and safe: the ground across the 20 m spawn ring varies by at most 40 m; no river, lake or sea is in the ring; no Cave is in the ring or two bricks below it; no added Formation is allowed overhead (the standing kinds of #302 are real now; the formation test kind holds the rule too); and it is at least 30 km from an active volcano (the list is empty until #299). The line of sight is over the world map's texels: the straight ray from an eye 1.6 m over the map's height at the Spawn to the highest visible range target stays above the map's ground and the sea. A few hundred (512) seeded tries are drawn in hash order for each rule set, those that pass its cheap map filter are evaluated on `machine::par_map` in fixed pieces of 8 in try order, and the safe ones are scored: a range in sight (1), a river or lake within 5 km (2), a Landmark in view (4, none until #303). The best score wins, the earliest try on a tie; the facing is the tangent toward the best range target.
- **Fallback.** Step 0 is every rule. If none passes, the view is dropped (step 1), then the Biome and Landform family (step 2), then the height band (step 3), safety staying on any land; step 4 drops safety to today's "land that varies least" over the map's lattice, and step 5 is the highest ground for a map with no land. `SpawnStep` reports the step.
- **What it found.** On the golden seed (`0x5EED_B41A_2024`, the 128-texel 320 km map): **step 0**, score **1** (range only), at face 1 texel [90, 116] (direction (-0.7657, 0.5905, 0.2551)), a **Meadow** column 206.5 m above the sea (map elevation 211.2 m), family Plains; its view is a **3 418 m range** 28.7 km away toward (-0.7839, 0.5318, 0.3205), facing (-0.2375, -0.6281, 0.7410). On the client's seed (3030886828, the 2048-texel map, 12 threads): **step 0**, score **3** (range and water), face 5 texel [1181, 2012], a **Meadow** column 225.5 m above the sea (map elevation 229.2 m), family Plains, view a **2 968 m range** 27.6 km away. A coarse map with no range in sight (seed 1, 64 texels) falls to step 1 and still gives a Spawn; the formation test kind allowed everywhere falls to step 4; the volcano test holds the 30 km clearance.
- **Build time and determinism.** On the dev box, 14 threads, the client seed's 2048-texel map built in **19.46 s** with the Spawn stage **0.63 s** of it (about 3%, with the standing Formations of #302 live), within the 2 minutes; another loaded run was 27.2 s with the Spawn stage 0.70 s. On `--profile low-end` (4 pinned processors) the build was 41.28 s with the Spawn stage 1.34 s and peak RAM 920 MiB (`docs/perf/resource-audit.md`). The 128-texel goldens' map's Spawn stage is tens of milliseconds. The tries are in try order, ties by try index, and `golden_spawn` holds the Spawn and its bits to the same value at 1, 4 and all threads. The texels did not change: the world map hashes, every brick hash and `golden_region_hash` stayed as they were; `golden_spawn` moved to the new point (bits 13930395120500821213, 4705375040400309798, 4699767909306077473), with the Biome read from the column (`Planet::biome_at(point, 1.0)`) so it stays its Biome when #362's border warp lands. `GENERATOR_VERSION` is 24 (21 is #392's coarse polar sea surface, 22 is #413's border warp, and 23 is #389's river junctions, merged beside this).
- **Cost** (`gen_cost --stride 8 --runs 3`, one thread, back to back with `origin/main` at `dde18553`, load about 4 to 5, medians in µs a brick): the old spawn ring (face 1 texel [1849, 61], 36.5 m up, rough 59) was **2 051 885 bricks, 6.29 µs a brick**; the new one (face 5 texel [1181, 2012], 229.2 m up, rough 131) is **2 262 598 bricks, 11.38 µs a brick** (+10.3% bricks, +5.09 µs; the new valley's higher, rougher ground costs more a brick). Against the version 8 baseline of 3.28 µs the new ring adds 8.1 µs, inside #247's 25–35 µs budget. Recorded, not gating. The search's own 0.66 to 0.70 s stage and its temporary range-target list are on the resource audit's follow-up list.

## The 100 km Planet and the 50–200 km radii (#397, 2026-12-16)

ADR 0015 shrinks the home Planet to **100 km in radius** and draws every launch's radius between
**50 and 200 km** from its seed. The Voxel stays 5 cm (ADR 0007). This is what was built.

- **The radius.** `world_map::WORLD_RADIUS` is the pinned seed's 100 km (`2 000 000` Voxels);
  `TEST_RADIUS` is its own 40 km fixture (`800 000` Voxels) and no longer an eighth of the home
  radius. `radius_km_from_seed(seed)` draws whole kilometres 50..=200 with a splitmix64 finaliser
  and a salt chosen so the pinned seed `0xB4A7A9AC` draws 100 km; `radius_from_seed` gives Voxels.
  Every world-map function already took the radius as a value, and the cache key holds it. A launch
  with no flags draws a random seed and the radius from it; `--seed N` and `--radius-km R` (on the
  client, before or after a tool subcommand) set either alone, and the in-game Planet panel shows
  the drawn pair and makes another Planet from entered values. The seed and radius are printed on
  launch (`planet: seed 0x…, radius … km`) so a fresh draw can be repeated with the flags. Since #543
  the seed can be any text, in the panel and in `--seed`: a whole number or `0x` hex means itself,
  and anything else is hashed, trimmed and in lower case, with a fixed hash
  (`bins/client/src/seed.rs`); the log prints the hex.
- **The three radius curves and clamps** (`world_map/scaling.rs`). The 40 km test fixture alone
  has them all at 1 and runs the landform model on its own radius, so it is main's ground
  untouched. Below 50 km, where only a player can set a radius (down to 25 km, #543, ADR 0015's
  amendment), the same curves go on: continents and Climate stay at their 50 km clamps and the
  height falls with `sqrt(r)`. At the home 100 km radius `horizontal` and `climate` are exactly 1 and
  `height` is `sqrt(100 / 320) = 0.559`. Let `u = radius_km / 100`:
  - **continents** `horizontal = clamp(sqrt(u), 0.75, 1.35)`: the landform model runs on the old
    320 km model sphere scaled by `u / horizontal` (`feature_radius_km`), so every km in its plates,
    noises, coasts and giants becomes `(100/320) * horizontal` km on the real sphere. 50 km runs
    the model on a 213 km sphere (16 plates, ~4 continents); 200 km on a 474 km sphere (79 plates,
    ~18 continents).
  - **peaks and trenches** `height = clamp(u^0.75, 0.60, 1.15) * sqrt(r / 320 km)` (`sqrt * fourth
    root`, then the square root of the radius over the 320 km model sphere): 0.237 at 50 km,
    0.559 at 100 km and 0.909 at 200 km. This is the #397 review's **variant C**, chosen on
    2026-12-17: the board's slope and peak numbers below make it the halfway look that keeps
    relief while bringing the home ground close to the 320 km tuning; the A/B/D/REF320 switch was
    removed and C is the only shipped look.
  - **Climate latitude bands** `climate = clamp(u^0.25, 0.90, 1.10)` (the fourth root): the sine
    of latitude read by the temperature, wind and rain zones is multiplied by it and clamped to the
    sphere.
- **Measured on the pinned seed `3030886828`** (512² a face; land masses at least 1.5% of the
  Planet's area; the climate is the mean sea-level temperature of texels in the 0.9..1.0
  |sin latitude| band, and in the 0.6..0.7 band):

  | radius | ocean | continents | largest mass | summit | trench | pole band | 0.65 band |
  |---|---|---|---|---|---|---|---|
  | 50 km | 55.7% | 3 | 40.6% | 2 310 m | −886 m | −7.5 °C | 14.5 °C |
  | 100 km | 56.4% | 6 | 28.9% | 4 119 m | −2 204 m | −22.3 °C | 11.1 °C |
  | 200 km | 57.3% | 8 | 19.2% | 7 760 m | −3 408 m | −30.1 °C | 7.8 °C |

  The continents, the largest mass's share, the summit and trench and the climate bands all move
  with the radius inside the clamps. (At 50 km the largest mass is 40.6% of the land; the 100 km
  three-seed tests below hold 4..=8 continents and the largest at most 44%.)
- **Small features stay metric.** Trees (at most 42 m high, 12.5 m wide), Caves (tubes at most
  3.6 m in radius, 300 m deep), strata (48 m thick), river widths and Formations keep their metres
  at every radius. The river threshold is a catchment area ([`rivers::THRESHOLD_KM2`], 6.54498
  km², 128 texels of the old 245 m map) and its width `1.99005 m × sqrt(catchment km²)`, so the
  same catchment gives the same river at every radius and map size; `WALL_REACH_M` is 2 454.4 m,
  converted to texels of each map; the erosion's 17 + 3 passes are still in
  texels and are on the follow-up list. `tests/landscape.rs` measures a real stratum boundary
  (48 m), a river's width against its drainage, a Cave's tube, a Plant and a Formation at 50 and
  200 km. The world map's texel is about 38 m at 50 km, 77 m at 100 km and 153 m at 200 km at 2048²
  a face.
- **The scene's sizing constants.** `BRICKS_PER_D0_SQUARED` stays 3.25 (limit 4.06) for the real
  Planet; the 40 km test fixture's sizing check uses its own
  `TEST_PLANET_BRICKS_PER_D0_SQUARED` (4.0), since #296's Spawn puts the test Planet in a rougher
  valley (4.613 bricks per `d0` squared), while the client still sizes from 3.25 until the
  full-size run measures it. `WORDS_PER_BRICK` stays 30 and the refs and streamed checks pass.
  The 4090's full-size run sets the real Planet's constant from
  `streaming.sizing.measured.bricks_per_d0_squared`.
- **The Spawn search is #415's.** #415 (#296, the Spawn valley) is merged; this branch keeps its
  scored Spawn search, cached `Spawn` and goldens beside the radius curves. `Planet::spawn()` takes
  no argument and `WorldMap` holds the `Spawn`; `golden_spawn` checks it at 1, 4 and all threads.
  The pinned seed and radius still give a Spawn on every map.
- **Budgets at 200 km.** The Guard stays at level 13 through 17 (`GUARD_FIRST` 13): measured with
  `guard_size` on a 512² map, level 13 at 200 km is 158 398 bricks, 17.7 MiB payload (20.1 MiB
  with handles) and 5.2 s on the loaded 12-thread dev box; at 100 km it is 38 657 bricks, 4.5 MiB
  and 1.3 s. Level 12 at 200 km is 925 668 bricks, 77 MiB and 22 s, too coarse a cost, so 13 is
  kept. The Zoom's levels stay 18 (`LEVELS` 18): the farthest 200 km Zoom at 20 R and across is
  4 200 km; level 16's floor is 3 368 km and level 17's 6 736 km, so 17 levels stop short and 18
  are needed, no more. A smaller Planet uses the same levels or fewer; the 512² map build at 50, 100
  and 200 km takes 7.36, 6.62 and 6.99 s on 12 threads (table in `docs/measurements.md`).
- **The air scales with the Planet.** `Atmosphere::at_radius` scales the shell's top and scale
  heights, the ozone layer and the scattering coefficients inversely, so the halo from orbit and
  sunset reddening stay the approved look from 50 to 200 km. (#422's extra haze layer
  was removed with the new light, #486: the air is the physical one of [`look.md`](look.md).) `Tracer::set_planet_radius`
  (used by the client, benches, look-dev and the frame flythrough) sets the air's ground sphere
  with the Planet's; `set_ground_level` remains the local ground height for test patches.
  Atmosphere goldens were regenerated; the sunset reddening tests are back to the 2.0× and 1.5×
  bounds.
- **The terrain look board (#397 review) and the chosen scaling.** Before the choice the
  dev-only `BHAYANAK_TERRAIN_LOOK` switch rendered variants A–D and main's 320 km reference; it has
  been removed and **variant C is the generator's only look**. On the pinned seed's 512² map:
  A (heights unchanged) median slope 0.1817, 11.89% steeper than 0.6, peak 7 284 m; B (×0.3007)
  0.0538 / 0.92% / 2 265 m; C (`clamp(u^0.75, 0.60, 1.15) * sqrt(r / 320 km)`, ×sqrt(100 / 320)
  at 100 km) 0.0994 / 3.76% / 4 119 m; D (heights unchanged, relief widths metric) 0.1793 /
  14.19% / 6 455 m; main 320 km 0.0535 / 2.01% / 7 284 m. C is halfway between the first cut and
  the 320 km tuning: it keeps peaks above 4 km without B's flattening, and its slopes are near
  main's. The board and its singles are under `docs/pr/425/` (rendered before the switch was
  removed; its C column is the shipped look).
- **The world-map cache file is keyed by seed and radius** (`world-map-{seed}-{radius}.bin`), so a
  200 km run cannot overwrite the pinned 100 km map; the header's build key also includes the
  generator, map size and build params.
- **Generator version 25 (main is 24: #415's Spawn, #449's Climate grid, #393's clouds, #416's
  river junctions and #442/#446's low-end and water changes are merged; variant C bumps it to
  25).** Goldens and determinism hashes were re-recorded for variant C and the merged generator:
  `world_map.rs`'s `HASHES` at home 100 km, 50 km and 200 km (the 40 km test entries are
  unchanged); `tests/golden.rs`'s `WORLD_MAP_HASH`, `SPAWN_BITS`, `REGION_GROUND` and
  `REGION_HASH`, `PLANET_GOLDEN` (its spawn samples moved to #415's Spawn), `COARSE_GOLDEN`,
  `CAVES_GOLDEN`, `CRYSTALS_GOLDEN`/`CRYSTAL_BRICKS`, `PLANTS_GOLDEN`/`PLANT_BRICKS` and
  `COVER_GOLDEN`/`COVER_BRICKS`, with `golden_generator_version` 25; the look-dev `shots.rs`
  (`RECORDED_FOR` 25) and `lookdev-sites.toml` places; and the 512² content hashes in
  `docs/measurements.md`. The look-dev sites are re-found for generator 25 (summit 4 522 m, biome
  border 104 m). The 40 km test fixture's goldens are unchanged (the curves are the identity
  below 50 km), as are `GOLDEN`, `WEATHER_HASH` and `BIOME_TABLE_HASH`.

## The terrain wave: a finer map, Provinces, strata, ice and gullies (2026-12-16, ADR 0016)

Decided with you on 2026-12-16, after studying **Sprez's Realistic Terrain Generator** (a Minecraft world-gen mod; its generator is a Rust crate under the LGPL-3.0). **We take its ideas, not its code.** Its land reads as carved by water and ice because it erodes on a 32 m grid, adds a high-pass 8 m gully pass, varies the rock's hardness, steps the land on strata, and carves glacial valleys and fjords; every continent takes the character of a real place. Ours erodes on a 245 m map (77 m at 100 km), where everything finer is noise, and "the map alone does not get far" (Relief drama, above). What it does worse and we keep doing our way: one connected sphere (its continents are islands simulated alone, meeting in low valleys), an ocean kilometres deep (its is at most 48 m), a Climate by latitude with rain shadows (its is one Climate a continent), relief to 8 km (its is mostly 100–400 m), rivers with levees (its only cut; we keep ours), and all the machine's threads (its uses a fixed half).

The wave lands **after #397** (the 100 km Planet) and **before the showcase**. Every number below is at 100 km unless it says otherwise.

### A 4096² world map, memory-mapped

- **4096² texels a face on every machine**: 38 m a texel at 100 km, 19 m at 50 km, 77 m at 200 km. The terrain must be the same on every machine, so the size cannot shrink on a small one.
- **The cache is memory-mapped** (about 1.6 GB on disk). A process keeps the pages it reads resident; a low-end machine holds the part near the player, not the whole map. Nothing else holds a second copy of the map's fields.
- **A new save shows a progress screen** while the map builds: about 80 s at 12 threads and about 160 s on the low-end profile (estimates, about 4× today's; the ticket measures them). Every stage stays parallel in fixed pieces and sized from `machine`; the map hash is the same at 1, 4 and all threads.
- Everything tuned in texels (the warp's reach, `WALL_REACH_M`, river heads in texels, the Spawn's lattice) is re-stated in metres or re-checked at the new size.

### Provinces

- **A Province** is a large area of the Planet with one geological character (`CONTEXT.md`). Provinces are a warped Voronoi over the sphere, cells **30–60 km across** (about 15–40 a Planet, scaled with the radius and clamped), blended over a band of a few km.
- **A Province kind** is a row of `crates/planet-gen/provinces.toml`. The first eight: **alpine** (Himalaya, Alps), **fjordland** (Norway, Patagonia), **canyon country** (Colorado Plateau), **rolling lowland** (the default between), **karst towers** (Guilin, Ha Long), **coastal ranges** (Big Sur), **badlands** and **highland moor** (Scotland). A row gives ranges for the rock's hardness, the uplift's style and strength, the spacing of valleys, the strata (thickness, hard and soft, dip) and how much the past ice age carved.
- **The kind fits the plates**: a collision belt takes alpine or coastal ranges; a cold passive coast fjordland; an interior canyon country, karst, badlands, highland moor or rolling lowland; each drawn from the seed among those that fit.
- A Province shapes **how the land was made**. The Landform still says what shape the land has at a place (read from the result), and the Climate still chooses the Biome.
- **A value that sets a noise's wavelength is never blended** (#511). Across a blend band it would sweep the noise through many phases and draw straight ridges and trenches along the border. The valley noise is sampled at each Province's own fixed width, and the cuts are blended by the Provinces' weights, so one network of valleys fades out as the next fades in. Values that scale an amplitude (hardness, uplift strength) are blended as before.

### Hardness and hillslope diffusion

- The Province gives a **hardness** field (its range plus noise). It scales the erodibility in the map's stream-power pass and in the gully pass, so hard rock stands as knobs, caps and ridges and soft rock is cut into basins.
- **Hillslope diffusion** joins the stream-power pass (implicit, as the solver is), rounding soft ground and leaving hard ground steep.
- **The thermal pass of #383** is measured again once hardness and diffusion are in: if the land over 30 degrees stays at about today's 4% without it, it is removed, and `BHAYANAK_RELIEF`'s presets become scale factors of the Provinces; if not, it stays.

### Strata steps

- **Strata alternate hard and soft**, with the thickness and dip of the Province, and step the per-brick Relief: a hard layer holds a cliff, a soft one a bench or a slope of scree. That gives mesas, buttes, canyon benches and banded walls.
- **The step is built** (`src/strata.rs`). The layer coordinate of a point is its height above the sea less a plane dipping from its Province's site, in a direction drawn from the seed. Pairs of one soft and one hard layer have the Province's thickness, with each boundary moved by up to 0.3 of a pair and a soft share of 0.3 to 0.5. A continuous, rising remap of the coordinate, with both ends of a pair fixed, makes the hard layer a riser (up to 1/0.15 of the ground's own slope) and the soft one a bench. The strength is the Province row's `step` (`provinces.toml`: canyon country 1, badlands 0.8, 0 to 0.2 elsewhere) times the hard-to-soft contrast. It falls to 0 at a Province's border (nothing blends the beds of two), on gentle ground (the map's `rough`), near sea level (no land becomes sea) and at levels whose Voxels are too wide for the layers. It moves the ground before the rivers and lakes are cut, so beds and water levels stay where they were. A row may move the ground 40 m at most; `Strata::range` bounds it over a brick, and the Plants take it exactly at their point, since a stepped height rises with the height.
- **Strength 1 stays, and the beds may stand as cliffs beside a river** (your picks of 2026-12-25, from the pictures `docs/pr/418/strata-*.png`). The river test looks for cliffs on the ground without the steps, where each would be the rivers' own, and holds the water to its rules on both.
- **The rock's colour bands follow the same layers** (`src/planet/surface.rs`, `src/strata.rs`). A Biome row's `bands` list in `biomes.toml` gives the hard and soft Materials of its layered rock (empty for granite ranges, rocky coasts and seas). In a Province whose row sets `bands = true` (`provinces.toml`: canyon country and badlands), below the subsoil the Biome's bands follow the layer coordinate `w` instead of depth: the hard layer (the riser) takes the row's hard Material and the soft layer (the bench) its soft one, with the pair picked by a hash of the bed's key and the pair index. Steep bare rock shows the same layers right up to the surface, so a wall is banded from outside. **The face of a step is bare rock on gentle land too** (your pick of 2026-12-25): bareness is judged on the map's slope times how much steeper the step makes the ground there (`Steps::steepening`), so a small cliff loses its soil and its Plants while the ground above and below it keeps both. Surface, subsoil, banks, snow, reef, added Formations and deep rock stay by depth below their own top. At a Province border the switch from the depth strata to the beds' layers is faded by a two-octave noise within the same `PROVINCE_BLEND_KM` inside share as the step, so there is no line at the border. A whole brick in one layer is still decided by `one_layer_in`, with the same bounds; at levels whose Voxels are too wide for the layers (thickness at most four times the Voxel width) the strata fall back to depth. Strata depths no longer step at a Biome patch's edge.

### The past ice age, fjords and Glaciers

- **A past ice age** carves with a snowline about 1 km below today's Climate: U-shaped valleys, cirques, glacial stairs and scoured lake basins on high ranges anywhere, and down to about 45–50 degrees of latitude.
- **Fjords**: the largest glacial valleys that reach the sea are cut below it, deepest inland, with a sill at the mouth.
- **Glaciers** (`CONTEXT.md`) lie where today's Climate keeps ice, from a mass balance along the valleys: an ice Material on the Relief, filling cirques and valleys, ending in a tongue, a lake or the sea. They do not move.

Settled with you on 2026-12-24 (#418):

- **Where fjords are.** Mostly in fjordland Provinces, which get whole fjord coasts; rare single ones where a big valley of another cold range meets the sea. A Planet has at least one of those and at least three fjords in all where its valleys allow (decided in the build: fjordland lies only on cold passive coasts, and most Planets have little or none of it under the ice), the highest-walled valleys first, each 20 km or more from any other. A fjord is only cut, so its walls are as high as the land beside it. A typical one is 10 to 25 km long and 0.6 to 2 km wide, with water 150 to 400 m deep inland and walls 500 to 1,200 m high.
- **Carved walls stand at 45 to 60 degrees**, bare rock over a flat floor, in U-valleys and fjords alike. Carved valleys therefore have their own slope limit: the thermal pass's would flatten them to about 11 degrees on low ground. A wall that is a bug (a seam, a texel edge, a step in the water) is still a defect.
- **Hanging valleys.** A side valley is carved less deeply than the main one, so its river falls over the wall: several falls a fjord, wherever a real side river meets it.
- **Ice lakes are common in icy Provinces**: small ones in cirques, long ones in every few big valleys. Their count is recorded against the map without them.
- **Glaciers fill valleys and cirques only.** Flat polar land stays snow over ground; an ice cap waits for the Frozen plateau Biome. The largest tongues reach about 1 km below today's snowline, into green land.
- **A Glacier's surface** is snow on its upper part and bare blue ice on its tongue, with dark stripes of rubble along its edges. Crevasses are real gaps, 0.5 to 2 m wide and up to about 10 m deep, in groups across the flow where the ice bends or steepens. They are never hidden under snow.
- **Its end.** In the sea or a lake it is an ice cliff 20 to 40 m high standing on the bed. On land the valley's river starts at the tongue; there is no open water on, in or under the ice.
- **Not in this wave:** icebergs, meltwater tunnels, ice caps and ice sheets.

### Built in #418: where the Glaciers lie (slice 3a)

`world_map/glacier.rs`, after the climate, on a grid of at most 1024² a face:

- **Mass balance** down the carved valleys and cirques: snow is gained where today's temperature is below 0 °C (more where it is moist and colder), and melted on the way down where it is above. The snowline is the height of 0 °C itself, not the 1,000 m the surface snow starts at, so near the poles it lies under the sea and Glaciers reach the shore. A tongue on land ends by 6.5 °C, about 1 km below the snowline.
- **The ice body** is 20 to 140 m thick on its spine and 100 to 600 m wide, wider and thicker with its flux, with a gently convex top across the valley. It thins to the ground at its snout and rim, and stands as a cliff of about 30 m where it ends in the sea or a lake.
- **Stored** beside the texels as tiles of 32² tops (25 cm units), only where there is ice, and in the map's cache. `content_hash` covers it.
- **In the Planet** it is packed ice with snow on its upper part, over the Relief and the water; no Plant and no Spawn stands on it. Its looks (bare tongue, rubble stripes, crevasses) are slice 3b.

### The gully pass

- **Stream-power erosion with no uplift on an 8 m grid**, in **1 km tiles with 256 m margins**, keeping only its high-pass result (the change minus its blur), so it never moves the map's valleys or rivers. It reads the hardness, so badlands get ribs and hard rock stays clean.
- **Near the player only**: the loader workers build tiles as the land streams in, a cache sized from the machine holds them (a floor on the low end, a ceiling on a big one), and beyond a few km the map alone is used, faded so there is no line.
- **Gullies carry no water.** Rivers and lakes stay the map's, and the gully detail fades to nothing near them so their levels hold.
- A tile is a pure function of the seed and its position; the same tile is the same at any thread count.

### One shared warp

- **One warp** reads the map for every stage: the Relief detail, the rivers, the Biome lookup and the strata. It generalises #362's Biome warp, so the 38 m texel grid never shows and rivers stay in their valleys.

### The look gate

- **One look-dev place for each Province kind** (an alpine valley, a fjord, a canyon, a lowland river, karst towers, a coastal range, badlands, a moor) on the local look board. You judge them by eye, with Sprez's frames as a mood reference, not a copy. The numbers are recorded beside them: the share of land over 30 and 45 degrees, the valley spacing, the lakes and the Glaciers' area.
- The hard floors apply as always (holes, stalls and out-of-memory, determinism, a graceful low end, the scene under 4 GiB on the 4090 and 512 MiB on the low-end profile, Primary's FLIP at most 0.05).

### Tickets (filed 2026-12-16)

1. **#417 Map and Provinces**: the 4096² map, its memory-mapped cache and the progress screen; Provinces, `provinces.toml` and the eight kinds; hardness in erosion and hillslope diffusion; the shared warp. First.
2. **#418 Strata and ice**: the strata steps; the past ice age, fjords and Glaciers. After 1.
3. **#419 The gully pass.** After 1, beside 2.
4. **#420 Look-dev and the thermal pass**: a place for each kind with its numbers; the thermal pass measured and removed or kept. Closes the wave.


## Data files

- **The Biome table:** `crates/planet-gen/biomes.toml`, one `[[biome]]` table a row, in the style of `materials.toml`. Every property is required, and a missing or unknown one is a load error. A row has:
  - its name and family (one of the seven Landform families, ocean, or cave);
  - its Climate point (temperature and moisture);
  - for a rare row, its variant band;
  - its surface Material, subsoil Material and depth, its strata bands by depth, and its bank Material;
  - its bedrock rule, or the family's bedrock;
  - its Formation allowances (kind and density scale);
  - its flags (glowing flora, crystal caves);
  - its Plant kinds and densities, which #205 fills, and its ground cover (#273, `cover`).
- **Materials** are named by their `materials.toml` names and resolved to ids when the table is loaded. `materials` becomes a normal dependency of `planet-gen`, not a dev-dependency. Ids are stable (`materials.toml`), so the output depends on the ids and `GENERATOR_VERSION`, as it does now.
- **Loading.** The table is compiled in with `include_str!` and parsed once, never read from disk at run time, so every machine has the same table.
- **The table is generator input** (#249). A test pins a hash of the parsed table beside `GENERATOR_VERSION`, so an edit to the table without a version bump fails CI.
- **`materials.toml`** gains the new Materials, each with every property.
- **The Landmark list and the Spawn** are on the world map and in its cache file. Nothing else is a data file: the splines' knots, the plate counts and the feature sizes are constants in code, each with its issue number.

## Determinism and the whole machine

- **ADR 0003.**
  - Only `+ - * /`, `sqrt`, `abs`, comparisons, conversions and the integer hash, with `wrapping_*` in hash and salt arithmetic.
  - No transcendentals: no `sin`, `cos`, `asin`, `exp`, `ln` or `powf`. MFD's slope to the fourth power is two products.
  - No `mul_add`. #240 found the `target-cpu=native` build used no FMA, and it stays that way.
  - Directions come from normalised random vectors, not angles, as the caves do.
- **The same output at any thread count.** The world map's hash, the cave hash, the brick hashes and the Spawn are the same at 1, 4 and all threads. Every new stage gets the test `world_map` already has (`the_map_is_the_same_at_1_4_and_all_threads...`).
- **Parallel, never serial** (`AGENTS.md`, #264).
  - Every world-map stage is cut into fixed pieces (`PIECE`, or a fixed number of rows) with `machine::par_fill`, `par_pieces`, `par_map` or `par_chunks`.
  - Reductions are integer sums, least and greatest, or in piece order. Drainage area is an integer.
  - **FastScape** runs level by level (Barnes 2019), never as one serial stack walk.
  - **The lake fill** must not be one serial priority flood over the cube (7.5 s a step, #241). It is a basin graph (Cordonnier, Bovy & Braun 2019): pits found per piece, then a small graph of basins, with the same lakes at their spill heights (see "Decided with the owner").
  - **The Spawn's tries** run with `par_map` in try order, and ties are broken by try index.
  - **Landmarks** are placed in a fixed order of hashed candidates.
  - No shared RNG, no atomic counters handing out ids, and no `HashMap` iteration order in output.
- **Threads** come from `machine::threads()`, `bulk_threads()` and `loader_workers()`. Nothing calls `available_parallelism`.
- **Budgets scale both ways.** Every new cache or budget takes `machine::profile()` and has a floor and a ceiling, tested at both. That covers the per-thread Formation site cache, the per-thread river texel cache, and any per-thread cache of Cave cells (today's `caves::KEPT` is a fixed 48 and goes on the audit's list).
- **The low end** is 4 threads, 8 GB RAM (about 5 GiB free), 4 GB VRAM and no ray queries (`--profile low-end`).
  - It must build the full world map, cache it and start without failing, stalling or running out of memory.
  - The world map's peak RAM during the build is measured on the low-end profile and reported on the PR.
- **Each ticket's PR** carries per-thread CPU samples from before and after for the stages it changes, as `AGENTS.md` asks. It adds rows to `docs/perf/resource-audit.md` for anything not cheap, with its measured cost.

## Cost budget and the measure (#247)

- **One total.** The terrain build may add about **25–35 µs of generation per brick, over today's terrain, at the tall relief** (`--peak-m 8000 --trench-m 4000`). The exact number is set in #247, from the 4090 runs on PR #272. It is the lowest of three limits:
  - 4090 start-up at 5 s, about 45 µs;
  - low-end start-up at 15 s, about 35 µs;
  - the extra cost at which flying first misses on the 4090, 25–50 µs.

  It replaces #166's +10% rule for this effort.
- **No fixed shares.** Each ticket measures its own cost and posts it, with what is left of the total.
- **The measure** is a generator bench: the spawn ring's bricks at the tall relief, generated on one thread, in µs per brick (#247). It arrived in #287 as `crates/planet-gen/examples/gen_cost.rs`, with a baseline of today's terrain, and every later ticket reports against that baseline. It runs on the dev box, which is what a ticket's merge is judged by (#238's loop).
  - **Run it:** `cargo run --release -p planet-gen --example gen_cost -- --json out.json` on a quiet box (`uptime` beside it). It makes the bricks that `Planet::crust_around` asks the generator for at the Spawn's 20 m ring, air included (`Planet::crust_coords`), with `Planet::brick` on one thread, five times, and prints the **median** and the mean, least and most of the runs. The default relief is the map's own, the tall one; `--peak-m` and `--trench-m` stretch it (the bench's hook) and `--reach`, `--size`, `--seed`, `--stride` and `--runs` change the rest.
  - **Four sets.** The **spawn ring** is the one that is gated. A **range** (at the map's highest texel), a **coast** (the land texel in the middle of the land that has sea beside it) and a **river** (the middle of the big rivers, #292, where bricks sample a river; the run also prints the cost of the bricks with water near against those without, and what the scan for them costs) are fixed by the map and read, not gated: a ticket whose cost depends on where the ring is reads all of them.
  - **The baseline** (#287, the generator at version 8, today's terrain on the 12 km column, the dev box's one thread, 2048² map, seed `0xB4A7A9AC`, five runs): the spawn ring (1 475 367 bricks, the ground at 62 m) **3.28 µs a brick** (median; mean 3.29, runs 3.26 to 3.33); the range (1 482 561 bricks, 7 968 m) 4.45 µs (4.40 to 4.50); the coast (1 522 845 bricks) 4.58 µs (4.55 to 4.59). Both figures were taken on a loaded dev box, and later tickets A/B their base against their head back to back, not against these. Before the column, generator 7 on the old 2 km map stretched to the tall relief (`--peak-m 8000 --trench-m 4000`, the #242 hook) took 3.21 µs on the ring (3.19 to 3.22; 1 302 543 bricks, the ground at 167 m, which is a different Spawn), 4.55 on the range and 3.40 on the coast. The terrain build's total of 25–35 µs is on top of 3.3 µs: **a build's figure is the baseline plus what it adds.**
  - **#290's A/B** (generator 8 against 9, back to back on the same loaded dev box, load average 8–19, two runs each; the baseline's quieter-box figures above are not comparable): spawn ring 4.11 and 4.11 µs against 4.02 and 3.96 (the ring of generator 9 is 1 501 311 bricks, the ground at 90 m, against 1 424 217 and 61.5 m: a different Spawn); range 5.16 and 5.39 against 4.63 and 4.63; coast 5.20 and 5.50 against 3.90 and 3.87. The model costs nothing a brick: all its work is in the world map's build.
  - **#292's A/B** (main (generator 10) against this head (generator 11), back to back on the same box at a load of 5 to 11, five runs each, `--stride 4`; main ran the same bench file, with `Planet::water_near` stubbed to false): spawn ring **3.80 µs against 3.87** (+1.8%), range 4.79 against 4.94 (+3.1%), coast 4.28 against 4.57 (+6.8%; read, not gated), **river 4.22 against 11.92** (2.8 times; the same place, a drainage of 160 or more, the median land texel in the map's order; main's ring has 1 374 615 bricks and the head's 1 706 343, because the channels' bounds change which bricks the ring asks for). The part that is the change's on the ordinary sets is the scan, `gen_cost`'s "scan" column: **0.07 µs a brick** on the ring and the range, 0.27 on the coast (near river mouths: the ring is over texels with a river within three, and none reaches it). **0.0% of the bricks of the ring, the range and the coast have a river or a lake that can reach them** (the ring is 20 m round the Spawn, which is chosen clear of water; the figure is of level 0). The "river" set is every brick sampling a river by construction: the head's cost went **106.95 µs** (28 times a ring brick) with the first build of the bounds, 69 µs with the per-brick interval bounds, 38 µs with the cap of a brick wholly in a channel, 14 µs with the carved range of the ground (the floor, the banks' pull, the damped detail and the lip) and **11.9 µs** with the thread's scan of its boxes. The sets are not the same bricks at each of those (`crust_coords` takes the bricks the ground's bounds say are near it, and tighter bounds change the set), so the per-brick figures are of different sets. What share of the bricks of a real flight sample a river is not measured here; the loader's own counts would give it.
- **The start-up gates** change in the first build ticket (owner, 2026-11-28):
  - on the default profile, time to control ≤ **5 s** (from 2 s, #220) and spawn ring ≤ **4.5 s** (from 2 s);
  - on the low-end profile, time to control ≤ **15 s**, a new limit, and spawn ring ≤ **13.5 s** (`low_end_spawn_ring_s`, owner, 2026-11-29, #287: it keeps the time to control the binding gate on the low end, as on the 4090). It must never fail, stall or run out of memory.
  - Flying keeps the zero camera-soft-miss gate. The frame gates, holes, scene memory and settle are unchanged.
- **When a ticket goes over:**
  1. Optimise first: proven bounds that skip bricks, cheaper noise, caching per column.
  2. Then give up far detail, so shapes stop at a coarser level.
  3. Then the owner decides.
- **The loop** (#238).
  - Each ticket merges on green CI plus its dev-box generator cost staying within the total.
  - The 4090's full-size real-time streaming run (`client bench --streaming --real-time` at the tall relief, default and `--profile low-end`) is once per group of 3–4 tickets, and at the end of wave 1.
  - There is one optimisation pass per group.
  - No further terrain ticket merges while a group's streaming run has a gate failing; the group's optimisation pass comes first.
  - A ticket that changes shaders, the loader, uploads or streaming code gets its own 4090 run (`docs/agents/benchmarking.md`).
- **The world map's build time** is reported per stage (`BuildTimes`, `client map-build`) on every ticket that changes it, and is held to about 2 minutes or less at full size on the dev box (#246).

## The look-dev tour (#239)

The tour is the yardstick every terrain step is judged by on the 4090, against the reference board of 66 shots (kept on the dev box at `target/refboard/board.html`; the images are third-party and stay out of the repository). It is built first, so every later step is judged by it.

- **Shots find their own feature.** Each shot searches the world map for its feature and frames it, so the tour survives terrain changes. A shot reports when its feature does not exist yet, on stderr and on the sheet. The prototype's `client lookdev --landform` (`bins/client/src/bench/lookdev/landform.rs` on `prototype/landform-model`) is the model.
- **Render settings:** 1280×720 at noon (the sun 60° up), with the existing look-dev tooling (`lookdev-pr.sh` on the 4090).
- **The shots:**
  1. orbit, the whole Planet;
  2. 30 km up, over a continent;
  3. a range from 5 km, plus a dusk variant;
  4. a valley floor, looking up at peaks;
  5. a river mouth;
  6. a canyon rim;
  7. a cliff coast;
  8. a plateau edge;
  9. a volcano;
  10. a sky island;
  11. an underground river;
  12. a crystal cave;
  13. a lake from 500 m above the shore, looking across (#206);
  14. a forest floor at eye height, looking at a trunk 12 m away (#205);
  15. snowy conifers from 50 m (#205);
  16. a jungle's canopy from 500 m up and 500 m back (#205);
  17. a forest's edge from 20 km and 3.5 km up (#205).
- **Added later:** #205 added four shots (14 to 17 above), and #285 adds two (an ore-streaked cliff from 10 m, and a Lumenite pocket in a Cave).
- **When each shot finds its feature:**
  - shots 1–4 and 6–8 from the landform model and its erosion (#246's prototype found a canyon rim 1.26 km deep);
  - shots 5 and 13 from the rivers and lakes;
  - shot 9 from the volcanoes, 10 from the sky islands, and 11 from the karst sinks;
  - shot 12 finds today's crystal caves from the start.
- **The haze.** #246's ground shots had a heavy brown haze from the atmosphere and exposure settings. It is a look setting for the tour (see "Decided with the owner").
- **Every ticket that changes generation** posts the tour's sheet from the 4090 on its PR, with the world map's debug images (`examples/world_map.rs`: elevation, family, Climate, Biome, rivers and lakes, and later allowances).

## What changes in today's code

| Where | Today | Becomes |
|---|---|---|
| `crates/planet-gen/src/lib.rs` | `GENERATOR_VERSION` 7; trilinear `value_noise` only | Bumped by every generating ticket; a `noise` module beside `value_noise` (the caves and crystals keep theirs) |
| `world_map.rs` constants | `PEAK` 2 km, `TRENCH` 1 km, `i16` elevation in 10 cm units, `ELEVATION_UNITS_PER_METRE` as both storage unit and lattice | `PEAK` 8 km, `TRENCH` 4 km, 25 cm storage units, a separate lattice constant; `Relief::DEFAULT` is the tall relief and `with_relief` stays for the bench |
| `world_map.rs` build (`generate_on`) | `raw_elevation` (jittered continent balls and 7 octaves), `normalise`, thermal `erode`, D4 `drainage`, `biome`, `regions`, `roughness` | The stages of "World-map stages": plates, shape fields, splines, stamps, ocean profiles, normalise, stream-power erosion, lakes and MFD, Climate, family, Biome, allowances, Landmarks, Spawn; `BuildTimes` gains a field a stage |
| `Texel`, `Fields`, `FieldRange`, `ElevationCell` | elevation, erosion, `Biome` (4 kinds), `Regions`, rough, drainage | The fields of the texel table; `Biome` becomes an id into the Biome table; `Regions` is retired (#297: `Texel::extra`) |
| `world_map/cache.rs` | `BVXWMAP1`, 8 bytes a texel | A new magic and encoding for the new texel; the Landmark list and Spawn in the file |
| `detail.rs` | 7 value-noise octaves (3 ridged), `REACH` ±23 m, `VALLEY` cut, exact-corner `bounds` | Gradient-noise octaves with the centre-plus-gradient bound, the #267 layer, no `VALLEY` (the channels replace it), a new `REACH` |
| `planet.rs` strata | `strata()` by 4 `Biome`s, `SEABED`, `ICE_THICKNESS` on snowy seas | The Biome table's surface, subsoil, bands and bedrock, blended at borders, with the shared rules |
| `planet.rs` `terrain()` shortcuts | `single_texel` + `one_layer`; `ground_range` from the map and detail | The same shortcuts, made aware of blended borders, river channels and the Formations' reach |
| `planet.rs` Spawn | `spawn`, `spawn_where`, `SPAWN_TRIES`, `SPAWN_ELEVATIONS`, `GENTLE` | A `planet/spawn.rs` with #262's rules, a facing, and the fallback report |
| `caves.rs` | Random-walk tubes, `MAX_DEPTH` 300 m, levels 0–7 | A carving Formation kind (done in #297); new kinds beside it; 600 m |
| `planet/crystals.rs` | `Regions::CRYSTAL_CAVES` | The Biome and Cave Biome allowances (#297: `formation::crystal_allowance`, with the crystal country as a stand-in until #300 and #304) |
| `tests/golden.rs` | Hashes of version 7 | Remade with every bump |
| `examples/ring_throughput.rs`, `map_build.rs`, `world_map.rs` | Timings and debug images | The generator bench (µs per brick on one thread on the spawn-ring set) and the new debug images |
| `bins/client/bench-budgets.toml`, `bench/budget.rs`, `bench/realtime.rs` | time to control and spawn ring 2 s; no low-end limit | 5 s and 4.5 s; a low-end time-to-control limit of 15 s |
| `bins/client/src/bench/lookdev/` | #148's recorded shots near the Spawn (`shots.rs`, `finder.rs`) that use `Biome` and `Regions` | The tour (a new `tour.rs`); the recorded shots move to Biome ids and are re-recorded when the Spawn moves |
| `bins/client` start-up | starts at `Planet::spawn` | starts at the Spawn, facing its view |

**Records to update as the build lands:**
- ADR 0008: the world map's build of about 2 minutes, 8 km peaks, rivers made per brick from stored routing.
- ADR 0002: the river tint in the generation rule for coarse Voxels.
- ADR 0012: canyons in the thickening exception.
- `docs/spec.md`: the Terrain row (it still says ±2 km relief, 4 biomes and caves to about 300 m).
- `docs/agents/benchmarking.md`: the new gates and the generator bench.
- #201's acceptance: "reported against #166's numbers" becomes "against #247's budget".

## Build tickets (filed 2026-11-28)

They land in this order, in place on main, each bumping `GENERATOR_VERSION`. Each merges on green CI with its generator cost inside the budget. The 4090 streaming run comes once per group of three or four tickets (owner, 2026-11-28).

**Group A, wave 1 (the show-friends cut):**

- #287 The start-up gates move to 5 s, a generator bench measures µs per brick, and the ground column grows to 12 km
- #288 The look-dev tour finds its own shots on the Planet
- #289 Gradient noise, warps, ridges and splines join the generator with proven bounds
- #290 Plates and splines shape the continents, ranges and coasts on the world map
- #291 Stream-power erosion carves the valleys, lakes fill to their spill height, and MFD routes the rivers
- #292 Rivers and lakes are carved per brick, and narrow rivers and canyons still read from orbit
- *4090 group run and an optimisation pass*
- #293 Climate and the Biome table choose the wave-1 Biomes
- #294 Biome borders blend, and the land takes each Biome's surface, strata and bedrock
- #295 The detail layer chosen in #267 makes ranges crisp from 5 km and on the ground
- #296 The Spawn is a temperate valley with a range in view
- *End of wave 1: 4090 run, the whole tour, an optimisation pass*

**Then** #205 Trees and fallen logs.

**Group B:**

- #297 Formations become one interface, Caves become a carving kind, and Biome allowances replace Regions
- #298 Big chambers, noise caves and ravines open the land to 600 m
- #299 Volcanoes rise on the arcs and hotspots, with calderas, lava and the volcanic Biomes
- *4090 group run and an optimisation pass*
- #300 Cave Biomes, lava tunnels, crystal caves and karst rivers fill the underground
- #301 The ocean floor gets shelves, ridges, trenches, seamounts and reefs
- #302 Spires, arches, leaning cliffs and sea stacks stand where their Biomes allow them
- *4090 group run and an optimisation pass*
- #303 Sky islands, crystal spires and the Landmarks are placed
- #304 The wave-2 Biomes: canyons, plateaus and the rare Biomes
- #285 Ores and Veins in the ground
- *4090 group run and an optimisation pass*

**Then** #273 Ground cover and undergrowth (built: generator 19), and the Plants of [`docs/plants.md`](plants.md) (#522 to #534, which replace #274).

## Decided with the owner (2026-11-28)

1. **Elevation storage.** #246 left the real storage to the spec. **Decided (owner, 2026-11-28):** an `i16` in 25 cm units (±8.19 km), as the prototype had, with the 10 cm noise lattice kept as its own constant. It holds 8 km peaks and 4 km trenches at 25 cm, far finer than a 245 m texel needs, and keeps the texel small. An `i32` would double the field for nothing seen.
2. **The biggest river's width.** #206 says about 100 m at the biggest mouths; #266 says the biggest, about 200 m across, stay visible to Voxels of about 1.6 km. At 100 m and the 1/8 cutoff, a river shows up to level 13 (410 m Voxels), not high orbit. **Decided (owner, 2026-11-28):** build #206's 100 m, and tune the cutoff on the tour so that the main stems still read from high orbit, as #266 allows ("the build ticket tunes the 1/8 cutoff").
3. **Plateau and canyon land before wave 2.** The landform model makes plateaus and canyons in group A, but their Biomes are wave 2. **Decided (owner, 2026-11-28):** until wave 2, a plateau takes the nearest plains Biome and a canyon the nearest valley Biome by Climate, with its shape as built.
4. **Biome counts.** #249's lists give 26 Biomes in wave 1 and 16 in wave 2; its text says 25 and 17. **Decided (owner, 2026-11-28):** build the lists as written, 42 in all.
5. **Uplift for the erosion.** #241 left the uplift source open, and suggested the range belts. **Decided (owner, 2026-11-28):** uplift from the plates' collision belts, so the erosion keeps the ranges where the plates put them.
6. **The lake fill.** The prototype filled lakes with one priority flood over the cube, which is serial (7.5 s a step at full size, #241) and was not deterministic. **Decided (owner, 2026-11-28):** #241's basin graph, which is parallel and gives the same lakes at their spill heights.
7. **The world map's build on the low end.** No gate covers it: about 2 minutes is the dev box's figure, and a 4-thread machine takes longer once, then hits the cache. **Decided (owner, 2026-11-28):** report it on `--profile low-end` from the landform ticket on, and set a limit (about 5 minutes) only if the number calls for one.
8. **What the generator bench measures.** #247 names the spawn ring's bricks. The Spawn moves to a gentle valley in group A, which costs less than the ranges a flight crosses. **Decided (owner, 2026-11-28):** keep the spawn ring as the gated figure, and report two fixed sets beside it, not gated: a range and a coast.
9. **The tour's haze.** **Decided (owner, 2026-11-28):** the tour ticket sets the tour's exposure and atmosphere settings so the ground shots read clear, with no shader change. A shader change, if one is needed, is its own ticket with `needs-benchmark`. *Since #486 the tour draws the game's own air and Camera exposure; only the orbit keeps a fixed exposure and a dimmer sun.*
10. **The determinism job and the full world map.** `tests/golden.rs` builds the full 2048² world map, and the `determinism` job runs it in a debug leg as well as release. That debug leg builds `planet-gen` at `opt-level = 0` on purpose (`.github/workflows/ci.yml`), so that unoptimised code is checked against the same hashes. At about 2 minutes in release, the full map could take an hour or more unoptimised. **Decided (owner, 2026-11-28):** keep the debug leg unoptimised. Have it check a full-radius world map at 512² a face, which runs every stage, plus the brick and cave hashes. The full 2048² map's hash is checked in the release leg only. The landform ticket (#290) measures the debug leg first, and makes the change only if the leg goes past about 20 minutes.
11. **Issue records.** These need editing to match this order: #205's "Blocked by" becomes the last group A ticket, not the last terrain ticket. #285's "Blocked by #274" becomes the wave-2 Biome ticket, since it now lands in group B (owner, 2026-11-28) and #281's resolution placed it after the vegetation. **Decided (owner, 2026-11-28):** edit both when the tickets are filed.
