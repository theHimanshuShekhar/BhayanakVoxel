# Why the far "mountains" at the Spawn look like stacks of tilted cubes (2026-12-16)

Diagnosis of the playtest of main `9ccf113` on the 4090 (hardware RT, default profile, the Spawn, midday). No fix is in this note, only the cause and the options.

## Summary

**The cubes are not far mountains, and they are not how the bands draw the far ground once it is loaded.** They are the far ground and its trees drawn at the **Guard's levels (12–13: 205–410 m Voxels)** while the loader is still filling the bands. The 4090's own real-time bench now takes **725–755 s** to complete the resident set at the Spawn. It took about **140 s** before the trees (#205) landed.

- **There are no mountains near the Spawn.** It is at lat −36.333°, lon 142.981°, in the Meadow, 35 m over the sea. The ground within 30 km rises at most 1.6° above level in any direction. The shapes in the screenshot stand up to about 8°.
- **The loader orders its work by distance only** (`loader.rs`, `impl Ord for Job`: class, then nearest first). So the 1–5 km ring is refined after every nearer brick of every level. Until then it shows the coarse bricks it started with: the Guard's 410 m Voxels, which cover 80–420 px at 1–5 km.
- **Why cubes, and why tilted.** A coarse Voxel is the Planet sampled at its middle, shaded with its flat face normal (smooth normals stop at 30 m). The brick grid is the Planet's one Cartesian frame. At the Spawn its nearest axis is 50° from up, close to the 54.7° of a cube standing on a corner. So each coarse Voxel is a cube balanced on a corner, and its top corner pokes up to 0.86 of its edge above the true ground (352 m for a level 13 Voxel, which is 6.7° at 3 km). Rows of them make the sawtooth "peaks".
- **Once loaded, the far ground is fine by the band rule.** At 1–5 km it is levels 4–6 (0.8–3.2 m Voxels), 0.4–0.8 px each at 1440p.
- **Recommendation:** order the loader's work by how many levels too coarse a brick is drawn, and only then by distance (option A). The fill becomes coarse-to-fine across the whole view, so the far ring reaches a few pixels a Voxel in seconds instead of minutes. It costs no GPU time and no scene memory, and amends one line of ADR 0004. Making the fill itself faster (option B) is the follow-up.

## Evidence

### The Spawn and what is around it

A scratch example (`crates/planet-gen/examples/diag_far.rs`, not committed) loads the client's map (seed `0xB4A7A9AC`, 2048² at 320 km) and asks `Planet::spawn(400)`:

| | |
|---|---|
| Spawn | lat −36.3331°, lon 142.9814°; Meadow; ground 34.7 m over the sea |
| Map face / texel | face 1, texel (1849, 61) of 2048, 50.0° (279 km) from the face's centre, near a cube corner |
| Up against the brick grid | **50.0°** from the nearest axis; the |components| of up are 0.643, 0.592 and 0.485 |
| Spawn camera's heading | bearing 128° (`planet::tangents`), 40° off the nearest axis |
| The highest-looking ground within 30 km, every 10° of bearing | at most **+1.57°** above level, all Meadow, 0.25–3.8 km away |

So nothing at the Spawn should rise 8° above the horizon. A settled look-dev render of the Spawn view (bearing 128°, eye height) shows flat meadow and trees to the horizon, with no ranges and no cubes.

### What the loaded bands draw (Q1)

`lod.rs`: `d0 = f_out / bias` with `f_out` = 1440 / (2·tan 35°) = 1028 px, so **d0 = 51.4 m**. The client fixes this at 1440p whatever the window size. Level L owns [2^L·d0, 2^(L+1)·d0). The bias is 1.0 on any machine with memory to spare (`bias_for`, clamped 1.0–3.0); the 4090 is at 1.0. The memory cap's coarsening (`scene_worker.rs` `COARSENING`) makes the farthest bands at most one level coarser (factor ≤ 2).

| Distance | Level (bias 1) | Voxel | px at 1440p (f = 1028) | px at 1080p (f = 771) | px in the screenshot's window, 1203 high (f = 859) |
|---|---|---|---|---|---|
| 1 km | 4 | 0.8 m | 0.82 | 0.62 | 0.69 |
| 2 km | 5 | 1.6 m | 0.82 | 0.62 | 0.69 |
| 3 km | 5 | 1.6 m | 0.55 | 0.41 | 0.46 |
| 5 km | 6 | 3.2 m | 0.66 | 0.49 | 0.55 |

The worst case is 1 px at a band's near edge at 1440p. A low-memory machine gets up to bias 3 plus one coarsening step, so at most about 6 px. **None of this gives 60–130 px boxes.**

What the fill draws instead, before the ring is refined:

| Level drawn | Voxel | 1 km | 2 km | 3 km | 5 km (px at 1440p) | How far a corner pokes above the ground at the Spawn (0.86·edge) |
|---|---|---|---|---|---|---|
| 13 (Guard) | 409.6 m | 421 | 211 | 140 | 84 | 352 m |
| 12 | 204.8 m | 211 | 105 | 70 | 42 | 176 m |
| 11 | 102.4 m | 105 | 53 | 35 | 21 | 88 m |
| 9 | 25.6 m | 26 | 13 | 9 | 5 | 22 m |

The screenshot's boxes are about 60–130 px wide in a window with f = 859. That fits level 13 at 2.7–5.9 km, or level 12 at 1.4–2.9 km. Their height of up to about 8° fits the 352 m poke of a level 13 corner at 2.5–3 km.

### The fill is 12 minutes long, and the far ring is last (Q1, Q4)

From the 4090's real-time bench reports (`bhayanakvoxel-bench/out/*/run1/report.json`, `streaming_real_time.runs[].cold_start.fill_s`, default profile, three runs each):

| Head | Date | Cold-start fill (s) | Level 0 under the camera (s) |
|---|---|---|---|
| ticket-290 `4b7565d` | 12-02 | 93 / 92 / 93 | 1.1 |
| main `ddb6d64` | 12-10 | 114 / 127 / 100 | 1.8 |
| water beds 367 `340bd74` | 12-11 | 142 / 142 / 142 | 1.5 |
| **trees 205 `632d1e1`** | 12-11 | **648 / 665 / 669** | 3.4 |
| relief drama 383 `c62e71c` | 12-13 | 654 / 674 / 678 | 2.3 |
| ground cover 273 `816b253` | 12-13 | 733 / 715 / 736 | 4.7 |
| formations 302 `edb00da` | 12-16 | 754 / 746 / 755 | 3.0 |
| far-sea specks 392 `a8ff116` | 12-16 | 743 / 755 / 751 | 3.0 |
| sparse bricks 380 `69bc874` (= #410) | 12-16 | **725 / 734 / 737** | 3.1 |

The bench's cold start also averages **3 300–3 400 soft misses a frame** over its 42 000 frames: bricks drawn coarser than their band. The loader queue peaks at 1.13 million jobs.

**What changed:** the trees (#205, PR #376) made the fill about 4.6 times longer. The 4090 makes Plants up to level 8 (`plant_levels_for`: 2 + (threads − 4)·3/4, capped). A level 8 brick's Plants read 10^5 cubes of sites and cost about 2 ms, against 0.09 ms for a ground brick (`planet.rs` docs). Relief drama, ground cover and Formations each added a few percent more. Sparse bricks (#410) did not make it worse (725–737 s against 743–755 s before it). Relief drama and Formations do not change the *shapes* at the Spawn: it is Meadow, with no leaning cliffs (only Glacial peaks and the Rocky cliff coast list them) and no steep ground.

**Why the far ring is last:** `Job::cmp` orders by class (drawn > margin > prefetch), then by distance from the camera. The level a brick is drawn at plays no part. A Guard brick that covers 3 km is split only after every job nearer than its box. The final scene holds about 2.2 million bricks within 1 km (levels 0–3: 621k, 568k, 521k, 501k) and 1.28 million in the 1–5 km ring (levels 4–6). If the time per brick were even, the ring would start refining around 55% of the fill and finish around 85%: **roughly 6 to 11 minutes after control**, with Guard and near-Guard Voxels there before that. This is an estimate from the counts. Coarse bricks with Plants cost more than fine ones, so the real timeline needs the measurement proposed below.

### Reproducing the look (renders)

`client lookdev --at -36.3331,142.9814,2 --look 128,1 --size 640x360 --spp 4` on lavapipe, with a scratch env var (`DIAG_D0_SHIFT=k`, a three-line local change in `tour/shoot.rs`, not committed) that divides `d0` by 2^k. Every level is then drawn k levels coarser, which is the fill's state far out. (The near ground is coarsened too, so the foreground is blockier than in the game.) At 360 px, `d0` = 12.9 m, so 2 km is drawn at level 7 / 10 / 12 / 14 for k = 0 / 3 / 5 / 7.

- `/tmp/diagfar/renders/spawn-b128-settled-primary.png` and `...-settled-reference.png`: the settled Spawn view, meadow and trees, nothing blocky beyond them.
- `/tmp/diagfar/renders/spawn-b128-coarser-by-0-levels.png`: the same, as a control.
- `/tmp/diagfar/renders/spawn-b128-coarser-by-3-levels.png`: tree crowns turn into tilted voxel clusters.
- `/tmp/diagfar/renders/spawn-b128-coarser-by-5-levels.png`: the ground becomes a sea of corner-up triangles; the crowns are tilted cubes.
- `/tmp/diagfar/renders/spawn-b128-coarser-by-7-levels.png`: **the screenshot's look**: big cubes rotated against the horizon, flat faces lit three ways, a sawtooth line of cube corners along the horizon.

The game's real fill state could not be rendered here. The offline flythrough (real loader and scene thread) reserves the full bands' scene (387–605 MiB), which is over lavapipe's 128 MiB buffer limit. The 4090 was not used.

### Why cubes (Q2)

- **Shading.** Hits keep their face normal from `smooth_end()` on (`tracer.rs`): `SMOOTH_UP_TO` = 600 Voxels (30 m), or a little before where level 0 ends. The window that smooths (`common.wgsl` `smooth_normal`, a 5³ cube round the Voxel in front of the face, read by `solid_at`) reads **level 0 only**. Past level 0 it would count the coarser level's bricks, which level 0 does not list, as air, and so give wrong normals (the comment above `SMOOTH_BLEND_FROM`; the test `the_smooth_normals_end_before_level_zero_does` in `crates/render/tests/art_direction.rs`). So every coarse Voxel, at every level, is shaded as an axis-aligned box. At the Spawn no face is near horizontal: the axes are 50–60° from up, so the sun lights each of the three visible faces differently. Hence the "flat faces".
- **Occupancy is not conservative.** It is a point sample, not "any child makes the parent solid". The generator samples a coarse Voxel at its middle (`planet.rs`, `Samples` and the coarse-brick rule), and the pyramid that Edits use takes the majority of the children (ADR 0002). A Voxel whose middle is just under the ground is wholly solid. On a grid this tilted, its top corner stands **s/2·(|ux|+|uy|+|uz|) = 0.86 s** above its middle, and its neighbours step down in the grid's own diagonal directions. The silhouette is therefore a row of corners, not a stair, so blocky outlines come from the tilt even without a conservative rule.
- Once loaded, both effects are under a pixel and invisible. In the fill state they are 20–400 px.

### Why tilted (Q3)

The bricks live in **one Cartesian frame for the whole Planet** (`brick-store/src/coord.rs`, `BrickCoord`/`VoxelCoord`; ADR 0002/0008). The cube-sphere is only the world map's layout, and a map face's centre is a grid axis. "Up" lines up with a grid axis only at the six face centres. The angle grows to 54.7° at the eight cube corners, where a Voxel stands on its corner. The Spawn is at texel (1849, 61) of face 1, near a corner: **50.0° from the nearest axis**. Grid tilt is everywhere on the Planet; this Spawn happens to be near its worst. For scale, about 40% of the sphere is within 30° of an axis and about 18% within 20°.

## Options

Costs are estimates unless marked measured. Scene memory is measured against the scene limit the brief gives (704 MiB). Per the 2026-12-16 note it may now be 4 GiB (2 GiB on the low end); none of these options needs more scene memory either way.

### A. Order the fill by how coarse a brick is drawn, then by distance (recommended)

The loader's key becomes (class, **levels too coarse**, distance). "Levels too coarse" is floor(log2(drawn Voxel × d0 / distance)), which is how many times too big on screen the brick's Voxels are, against the bands. Ties keep nearest first. When everything is within one level of its band (a steady walk or flight), the key is today's. In a fill, the Guard-level ring 3 km out (7 levels too coarse) goes before a level 1 brick at 60 m (1 level too coarse). The view fills coarse-to-fine everywhere at once, the way a progressive JPEG does.

- **Expected look:** within seconds the far ring is a few pixels a Voxel instead of 80–400 px. Bringing every band to within 2 levels of its final level needs about 1/16 of the fill's bricks, and within 3 levels about 1/64. On the 4090 that is very roughly 10–45 s against today's 6–11 minutes for the ring (an estimate: coarse Plant bricks cost more each). After that the view sharpens evenly.
- **Cost:** 0 GPU ms. 0 scene MiB (the final set is the same, and the interim scene is smaller). The loader's total work and the fill's total time are unchanged. One more float per job; the queue's reordering already exists.
- **Risk:** low to medium. Near detail (levels 0–2 beyond the 20 m spawn ring) arrives later in the first seconds of a fill, so keep the class order and use whole levels, so that "1 level behind near the camera" is not starved by "1 level behind far away". The stepped streaming bench's counts golden (`streaming-counts.golden`) changes. Generator goldens and ADR 0003 hashes do not, since this is the order of arrival, not what is made. The stepped loader stays deterministic.
- **ADR:** amends **ADR 0004**'s "by distance from the camera in each" (the loader's classes). ADR 0004 already says the view "sets refinement priority", which the loader does not yet use. View direction could go into the same key later.

### B. Make the fill faster: the far bricks with Plants

The fill went from about 140 s to about 650 s with #205 (measured, table above). The cost is coarse bricks carrying Plants (levels up to 8 on the 4090; about 2 ms a level 8 brick against 0.09 ms of ground). Ways in, cheapest first:

- Generate a coarse brick's ground first and its Plants as a second, lower-priority job. The ground is ready at today's pre-tree speed and the trees fill in after.
- Cache the site lattice's trees per cube across bricks: a level 8 brick reads 10^5 cubes of sites.
- Re-check whether the single scene-thread core still bounds the fill, as `resource-audit.md` (#269) found at 120 s.

**Expected look:** the same order as today, but the far ring arrives in roughly 1–2 minutes instead of 6–11. **Cost:** CPU only, no GPU time or scene memory; the loader's time falls toward the pre-tree ~140 s. **Risk:** medium. A two-pass brick adds a re-upload, and the Plant cache needs a size from `machine::profile()` with a floor and a ceiling. **ADR:** none for caching. A two-pass Plant brick amends ADR 0002's sentence on Plants (#205). Worth doing for its own sake: 12 minutes to a complete scene is also the stall budget of every teleport and Zoom. On its own it does not fix the order.

### C. Smooth normals at coarse levels

Let `smooth_normal` read the hit's **own level** (`solid_at` at level L, the 5³ window in that level's Voxels), and drop the 30 m / level 0 end. The flat three-way lit cube faces become a slope's shading, in the fill and in the loaded far ground. Once loaded the far Voxels are sub-pixel, but their face normals on a corner-up grid read as a fine diagonal texture.

- **Cost:** about 125 occupancy reads per far pixel at half resolution. My estimate on the 4090 is +0.3–1.0 ms at 1440p, to be measured. 0 scene MiB.
- **Risk:** medium. The Reference shades its first hit with the same smooth normal (`pathtrace.wgsl`), so both views change together (ADR 0005), and the FLIP gate (≤ 0.05) has to be re-run. Silhouettes stay blocky, since this changes shading only. Brick borders between two levels need care (a window must not read the other level's bricks as air).
- **ADR:** touches ADR 0005 (the views' contract) and the art-direction stage (#202).

### D. Spawn where the grid is upright (hide the tilt at the Spawn)

Add "within about 20–25° of a grid axis (a map face's centre)" to `Planet::spawn`'s first choice. Coarse Voxels at the Spawn then read as level terraces, not corner-up cubes.

- **Cost:** none at run time.
- **Risk:** low, but it is cosmetic and local: the tilt is the same everywhere else, and the Spawn moves, so the latitude fit, `lookdev-sites` and the Spawn tests follow.
- **ADR:** none. A per-face voxel frame (six grids) would remove tilt everywhere, but it rewrites ADR 0002/0008's brick frame, the Edits and the seams. Not recommended.

### E. Veil what is waiting

*Tried and removed (#432). The veil was built in #456, compared from a cold start with no veil and with a fade to the sky at the horizon, and taken out: the pick was no veil. `client lookdev --cold` makes the cold-start captures.*

The scene knows which bricks are drawn whole while their children are wanted (a soft miss). Fade such a brick toward the haze or the sky colour by how many levels too coarse it is. The far ring then reads as distance haze, not as boxes, until it arrives.

- **Cost:** a bit per brick in the scene's record, so roughly 0 MiB, and about 0.05 ms in the shade pass.
- **Risk:** low. It hides the symptom and is a useful companion to A for the first seconds of a fill or a teleport. #422 is clearing the haze to about 15 km half-fade, which will show the fill state much more than today.
- **ADR:** none (art direction).

### F. Rebuild the coarse surface below a Voxel (rounded coarse Voxels, an in-shader marching-cubes surface or dithering), or a far heightfield/impostor

- **Rebuilding the surface below a Voxel** fixes silhouettes at every level. It is an expensive tracer change in both views, its ms cost is unknown, and it breaks the all-voxel look that ADR 0002 and 0011 rest on.
- **A heightfield or impostor for the far ground** is ruled out by ADR 0002 ("no heightfield or mesh fallback") and would need a new ADR and a second renderer.
- **Dithering coarse Voxels** only adds noise to 100 px cubes.

Not recommended for this problem.

### G. Finer far bands (bias < 1)

The loaded far ground is already at or under 1 px a Voxel. A finer bias costs about 4× the bricks per level step, so more scene memory and a longer fill, which makes the real problem worse. **Rejected.**

### Ranking

1. **A**: fixes the cause of the cubes at no runtime cost. **Recommended.**
2. **B**: makes every fill, teleport and Zoom shorter; do it next.
3. **E**: a cheap veil for the seconds A still leaves.
4. **C**: polish for the loaded far ground; needs a GPU measurement and a FLIP re-run.
5. **D**: cosmetic, Spawn only.
6. **F, G**: no.

## How to measure success

1. **A real-time-bench metric for the fill's look:** seconds from control until the 1–5 km ring is drawn within 1 (and within 2) levels of its band. Add it to `cold_start` in `report.json` next to `fill_s`, from the scene's drawn and wanted levels by distance ring. Today it is estimated at 6–11 minutes; A should bring it to tens of seconds.
2. **Timed shots of the cold start at the Spawn:** the window's Primary at t = 5, 15, 30, 60, 120, 300 and 600 s after control, bearing 128° and level, before and after. (The offline flythrough waits for the streaming, so it cannot show this. The real-time bench's screenshots or the window can.)
3. **The loaded look:** `client lookdev --at -36.3331,142.9814,2 --look 128,1` and `--at ...,500 --look 128,-25`, plus the same at the nearest real range (`lookdev-sites.toml`'s steep face and summit, eye height and 500 m), before and after #422's haze. This checks that nothing blocky remains once loaded.
4. **A quick check of this diagnosis on the 4090:** stand still at the Spawn for about 12 minutes. If the cubes go away by themselves, this is the cause.

## Notes on this run

- Renders are in `/tmp/diagfar/renders/`, made on lavapipe (llvmpipe, 12 threads). The 4090 was not used.
- The scratch example and the `DIAG_D0_SHIFT` hack were local only and were not committed.
- The map cache in the default folder was rebuilt for main's generator version: its earlier entry was another generator version's.
- The shared `target/` directory was rebuilt by another session during this run. The diagnostic binary was built into `/tmp/diagfar/target` instead.
