# Showcase capture

How to film the Planet (#364): a scripted fly-through that records itself, and look-dev shots by coordinates. Nothing here gates a merge and nothing in it changes a shader, a pass or the world; it is tooling for the video and for the owner's look at a place.

- `client flythrough PATH.toml`: the camera flies a path written in a file, in the window in real time (for a screen recording) or offline, as numbered PNG frames at a fixed rate and size, each one settled.
- `client lookdev --at LAT,LON[,HEIGHT] ...` or `--shots FILE.toml`: the look-dev tour's images (Primary settled, and the Reference) at any place.
- `showcase.toml` (repo root): the starter path. `lookdev-sites.toml`: a Biome border, the steepest face and the highest summit of the client's Planet.

## Record a showcase video

On the 4090 (Windows), from the PR head's `client-windows` artifact, with the 320 km world map made or read from the cache first (`client.exe map-build`, see `docs/agents/benchmarking.md`):

```
client.exe flythrough showcase.toml --offline --out flythrough-out --warm
```

That writes `flythrough-out/frame_000000.png`, `frame_000001.png`, ... at the script's frame rate and size (60 fps, 1920×1080 in the starter) and `flythrough-out/flythrough.txt`, the log: the run's settings, the warm pass's slow points, each frame drawn with a hole, before the streaming caught up, or with the camera under the ground (with its time on the path), and the totals. The exit status is **2** if any frame was drawn unsettled, with a hole or under the ground, or if the run stopped because the streaming was stuck, and 0 otherwise; read `flythrough.txt` for which.

Then, with ffmpeg:

```
ffmpeg -framerate 60 -i flythrough-out/frame_%06d.png -c:v libx264 -crf 14 -preset slow -pix_fmt yuv420p showcase.mp4
```

(The starter path is 95 s: 5 700 frames. `--from S --to S` draws only the seconds from S to S, `--stride N` every Nth frame (for a look at the whole path in a minute), `--size WxH` and `--fps N` take the place of the script's.)

**Offline is the way to film.** Each frame waits for the streaming to catch up to the camera (`--stall-cap` seconds at most, default 600, so a stall is logged and not hung on; the run stops after `--max-unsettled` frames in a row that did not catch up, default 8, and the warm pass waits `--warm-cap` seconds at most at a point, default 30), then draws over `settle` still frames (32, the look-dev's) so the Primary image is the settled one and not a half-accumulated one. "Caught up" is the real-time bench's rule: the scene is at the camera, no brick waits for the ones under it, and the soft misses, counted now for this camera, are none.

**What is and is not deterministic.** The camera path is a pure function of the time, so the same script gives the same cameras, skies and Weather on every run (ADR 0003, with a test of the spline and the timing); the streaming's order and the machine's speed change when a frame is drawn, never where. What is drawn also depends on the scene that the streaming had made, and on the renderer's own history. The bands' depth for the camera's speed and the exposure are a frame's own (`--from`, `--stride` and `--warm` do not change them), but the GI's radiance cache is the world's and the renderer does not clear it, so a frame drawn after other frames can differ from the same frame drawn first by a few values of 255 (the test allows 6). Two runs of the same flight on the same scene draw the same bytes. The frames are not promised to be the same bytes on two machines.

**Holes** are looked for at **every frame** by default (`--hole-every 1`): the scene thread's look at every split brick for a brick under it that is gone is a pass over the scene (0.3 s at full size, so about 27 minutes on the 5 400 frames of the starter path), and a frame's holes are those it found since the frame before. `--hole-every N` looks at every Nth frame and the last: that is a **sample**, and the log's second line says so; a frame between two looks can have a hole that the log does not name. The log also names every frame whose camera is under the Planet's own ground.

**In the window**, in real time, for a screen recording of what the game itself does:

```
client.exe flythrough showcase.toml --warm --hide-ui
```

The camera flies on the wall clock (a hitch of more than 0.1 s is not caught up, the camera waits). The real loader streams ahead of it; for every second in which the streaming lagged more than 25 m behind the camera the log says so on stderr, with where on the path it was. `--warm` first flies the path in half-second steps, waiting at each for the streaming to be done, so the loader's and the scene's data is made before the take (it wakes the streaming and logs the slow points; the store's budget decides what is still there after a long path). `--hide-ui` starts with the overlay off; **F1** shows and hides it. At the end the camera holds the last key for two seconds and the window closes.

## The script

```toml
[flight]
fps = 60                    # offline frames a second (default 60)
size = [1920, 1080]         # offline frame size (default 1920x1080)
weather = "cumulus"         # cumulus, deck, tower or sea: the clouds that `cover` is of
clearance = 30              # metres the camera keeps over the ground between keys (default 30; 0 for none)
ease = true                 # start and end at rest (default true)
settle = 32                 # frames of a still camera each offline frame is drawn over
scale = 1.0                 # the share of the frame traced; 0.5 is the game's, the upscaler does the rest
date = 3                    # the day of the Year (0 to 15) the sun is of

[[key]]
at = { lat = 12.5, lon = -40.0, height = 2.0 }   # metres over the ground (from = "sea": over sea level)
look = { bearing = 90, pitch = -10 }              # or a place to look at: { lat, lon, height }
time = 0.45                                       # time of day, 0.5 is noon (default: as the key before)
cover = 0.3                                       # cloud cover, 0 to 1 (default: as the key before)
duration = 8                                      # seconds from the key before (not on the first)
```

A **place** (`at`, or a `look` that is a place) is one of:

- `{ lat, lon, height }`: degrees, degrees and metres over the ground (`from = "sea"`: over sea level).
- `{ voxel = [x, y, z] }` or `{ brick = [x, y, z] }`: from the Planet's centre, in the coordinates of the Planet the client draws (a brick is its centre, `×8 + 4` Voxels). The generator's golden bricks (`crates/planet-gen/tests/golden.rs`) are **not** places here: that test makes its Planet from its own seed (`0x5EED_B41A_2024`; the client's is `0xB4A7_A9AC`), and a golden brick's place is sea or a plain on the client's Planet. Here the *direction* counts, with `height` metres over the ground there.
- `{ tour = "greatest range, noon" }`: where the look-dev tour's search of that name put its camera (as a `look`: what it aimed at). It follows the terrain whatever the generator makes. A name matches exactly, or by its only substring. A `height` of its own may be added. A shot the tour cannot find stops the run with its name and why (the tour's `MISSING`).

A **look** is a place, or `{ bearing, pitch }`: degrees clockwise from north and degrees up from the horizon. The bearing is the look-dev tour's, so a bearing means one thing in `flythrough` and in `lookdev --look`; that frame's east (bearing 90) is toward *decreasing* longitude (longitude is `atan2(z, x)`, east is the pole crossed with the position). Looking at a place, which does not depend on it, is the way to look at a named direction.

**How the camera moves.** Not as a spline through x, y, z (that would cut through the Planet on the hop from orbit to the ground). The position is a spline of the direction from the centre (renormalised) and of the height's logarithm (`asinh(height / 10 m)`), so a descent takes the same time for each factor of two; the way it looks is a spline of unit vectors with the horizon levelled to the local up. The direction, the look, the time and the cover are cubic Hermite with Catmull-Rom tangents over the real times of the keys; the height is a **monotone** cubic (it never goes lower between two keys than the lower of them, and is level at a key that it turns round, so a descent to a key 2 m over the ground does not swing under it on the way to the next); with `ease` the first and last key are at rest. Between keys the camera is kept `clearance` metres over the ground (a smooth maximum). Within a second of a key the clearance fades to the key's own height over the ground, at most `clearance`, so a key is drawn exactly where the script put it and the camera comes to a key 2 m over the ground by the ground's own height. Two keys whose looks are more than 150° apart are refused (the look is a spline of unit vectors, and two nearly opposite ones pass through nothing): put a key between them. A look within 2° of straight down (the orbit) is tilted off it so that the heading is defined. The time of day is not wrapped between keys: `0.9` to `1.1` runs through midnight to dawn.

The starter `showcase.toml` is, in order: orbit, down to the continent, along the greatest range, the valley floor, a tilt up to the sky there (the peaks and the river mouth look nearly opposite ways, so the look turns up and over in two keys), a river to its mouth, the cliff coast, the lake, all as tour places. A test builds its `Flight` on the test Planet at every run (the keys that Planet has), and an ignored one on the real Planet checks the camera is over the ground at every frame of 60 a second: `cargo test --release -p client --bin client -- --ignored the_starter_path`.

## Look-dev shots by coordinates

```
client.exe lookdev --out shots-out --at 12.5,-40.0,2 --look 90,0
client.exe lookdev --out shots-out --at-brick 571715,-553954,-92504,500 --look 0,-25
client.exe lookdev --out sites-out --shots lookdev-sites.toml
```

- `--at LAT,LON[,HEIGHT]`: degrees, degrees, metres over the ground (default 2 m); `--from sea` makes it over sea level.
- `--at-brick X,Y,Z[,HEIGHT]`: the place under a brick coordinate of the client's Planet.
- `--look BEARING[,PITCH]`: default north, level under 300 m, 25° down above.
- `--sun DEGREES`: the sun's elevation (default 60, the tour's noon).
- `--shots FILE`: a list of `[[shot]]` with `name`, `at` and `look` as above, and optionally `sun` and `haze`. `--at` and `--shots` may be mixed; each place is a shot. The usual `--size`, `--spp` and `--out` of `lookdev` apply (1280×720, 64 spp on the 4090).
- `--d0-shift LEVELS`: test-only (0 to 10, default 0), divides the bands' `d0` by `2^LEVELS`, drawing every level that many levels coarser: the fill's coarse look in a look-dev image (#433).

It writes, as the tour does, `NN-name/primary-settled.png` and `reference.png` for each shot and `shots.png`, the contact sheet. `lookdev-sites.toml` is three sites of the kinds that #294's goldens name, **found on the client's own map** (`record_the_showcase_sites`, an ignored test of `bench/lookdev/tour/sites.rs`; `the_recorded_sites_are_land_of_the_kind_they_name` holds them to it): a Biome border with another Biome within 150 m, the steepest face of the land (a slope over 30° on the Planet's own ground, 40 m run) and the highest summit (no point within 500 m higher), each at eye height and from 500 m. (The golden bricks themselves are of the golden test's seed and were open sea here; the file once held them.)

## What is not done

- **"A river to its mouth" is a stand-in.** The starter's river key is the tour's `river mouth` shot (120 m up, 1.2 km offshore, looking at the water). A path that follows the river from its source down its course needs the world map's river graph (each node's `receiver`) turned into keys; it is a follow-up, and until then the path's keys are written by hand with `lat`/`lon`.
- **The warm pass wakes and logs; it does not pin.** The store's budget decides what is still there after the warm pass of a long path. The offline mode does not depend on it (each frame waits for its own streaming).
- **The waits are serial by design**: the offline renderer draws one frame, then waits for the streaming to catch up, then the next. The loader's workers, the scene thread and the GPU are all busy during the wait and the draw; nothing is parallel across frames because each frame is the next place of one camera.
