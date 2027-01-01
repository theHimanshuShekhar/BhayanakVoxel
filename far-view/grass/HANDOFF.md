# Handoff: grass grain past 100 m (#785, #790). Throwaway branch `proto/grass-texture`

Written 2027-01-02 on icarus. Work moves to deimos (Windows, RTX 4090). No PR was asked for.

## Task

With far Voxels up to 2 output pixels wide (setting `two-2`), grass at 100 to 250 m looks flat.
Make two trials that give the fine grain back, each behind a switch. Do not change levels 0 and 1
or `GENERATOR_VERSION`. Golden pictures and determinism hashes must not change with the switches off.
Do not work on the thin dark step lines (#806), and do not make them stand out more.
Base branch: `origin/proto/far-view-session-2`.

## State

Done:

- Step 1, measuring today against two-2 (table below).
- Trial A (paint), switch `BHAYANAK_FAR_BRICKS=cover,trunk-leaf,grass`.
- Trial B (shader), switch `BHAYANAK_GRASS_LOOKS=near:shade:far` (hundredths, 0 to 63 each).
- Picture runs `grass` and `grass-paint` in `bins/client/src/showcase/farview.rs`. They write a
  `.gbuf` file (depth and colour of the ground) next to the pictures, for `measure.py`.
- One full picture run of the **first versions** of A and B.

Not done (the second run was cancelled before it started):

- No picture or number exists for the **current** A or the **current** B. Both compile and pass
  tests, but their strengths are guesses from the first run.
- Tune them, check for rings, make the final pictures, measure cost and shimmer, write the report.

## The two trials

**A, paint** (`crates/planet-gen/src/planet/trees/blades.rs`, `painted`, `PAINT`). The ground Voxel
takes a darker grass, its own ground Material, or the tip's, by the column's hash and the clump field.

- First version (pictured): shares dark 0.2, ground 0.2, on levels 2, 3 and 4.
- Current: level 2 uses 0.3 and 0.1, level 3 uses 0.08 and 0.02, level 4 keeps the tip's.

**B, shader** (`crates/render/src/shaders/common.wgsl`, `grass_grain`). A brightness change per
Voxel on grass Materials, from a hash of Voxel and level. It fades where a Voxel is under a pixel.
The Reference path tracer uses the same function.

- First version (pictured): one strength at all distances, plus a fixed darkening.
- Current: `near` strength up to 100 m, easing to `far` strength by 350 m, gone from 500 m to 1 km.
  `shade` darkens, and fades out from 100 to 280 m. Suggested start: `40:15:18`.

## Numbers

Brightness 0 to 255 (`luma`) and grain (`grain3`: spread of brightness after removing a blurred
copy). Open grass only. "today" is the 4090 picture at one Voxel size; "off" is two-2.

| Sun, distance | today luma / grain | off | A first | B first, 0.25 | B first, 0.45 |
| --- | --- | --- | --- | --- | --- |
| noon, 100-150 m | 150.6 / 9.65 | 156.9 / 3.53 | 154.3 / 7.38 | 152.1 / 6.67 | 151.3 / 10.75 |
| noon, 150-250 m | 157.5 / 7.91 | 161.4 / 3.62 | 158.8 / 6.92 | 156.4 / 6.44 | 155.7 / 10.10 |
| noon, 250-400 m | 129.4 / 6.97 | 126.5 / 4.76 | 124.9 / 7.70 | 126.9 / 6.71 | 126.6 / 10.32 |
| noon, 400-900 m | 150.2 / 6.96 | 147.4 / 4.41 | 145.5 / 6.97 | not kept | 146.1 / 9.86 |
| low, 100-150 m | 127.5 / 10.75 | 130.6 / 5.60 | 127.9 / 8.71 | not kept | 124.7 / 12.11 |
| low, 150-250 m | 137.8 / 8.81 | 138.0 / 4.90 | 135.4 / 7.89 | not kept | 132.3 / 11.19 |
| low, 250-400 m | 132.4 / 5.99 | 131.1 / 5.57 | 128.9 / 7.88 | not kept | 126.8 / 10.68 |
| low, 400-900 m | 149.5 / 5.43 | 148.4 / 6.08 | 145.9 / 8.23 | not kept | 142.9 / 11.14 |

"B first" columns use darkening 0.14. The 400-900 m band has only 22 to 38 tiles.

Mean colour at noon, 100-150 m (R, G, B): today 129.8, 164.0, 78.7; off 137.7, 169.9, 85.7;
A first 133.6, 167.4, 85.3. Blue stays about 7 too high with A. B changes brightness only, so it
cannot change the hue either.

**Where today's grain comes from.** At 100 to 250 m today draws real blades (levels 0 and 1), with
several blade colours and shade between blades. Two-2 paints almost every ground Voxel with the one
bright tip Material, so it is flat. I did not separate colour from shade by a test. At 250 to 400 m
today is paint too, but its small Voxel steps and flowers still give grain.

## Recommendation (provisional)

**B.** It can reach today's grain at 100 to 250 m (0.25 is too weak, 0.45 a little too strong). The
first A stays short there (7.4 against 9.65 at noon). B changes no bricks, so it adds no memory and
no generation time. Against B: its distances are fixed in metres, tuned on this one view, and do not
follow the detail bias or the resolution. The current B has not been pictured.

## Cost (first versions, one run each, Radeon 890M)

| Measure | off | A first | B first |
| --- | --- | --- | --- |
| bricks in the scene | 168,637 | 167,934 | 168,637 |
| scene memory, MiB | 1,068.6 | 1,068.6 | 1,068.6 |
| highest RAM, MiB | 10,510 | 10,863 | about 10,600 |
| seconds to a full view | 864.5 | 866.6 | no brick change |
| shimmer past 100 m | 0.357 | 0.381 | 0.384 at 0.25, 0.431 at 0.45 |

GPU frame times from this run are too noisy to use (33 to 44 ms for looks that should cost about the
same). CPU time to make level 2 to 4 bricks with A was not measured. The shader cost of B was not
measured; it adds one hash, one length and three smoothsteps on grass hits at level 2 and above.

## By eye (first versions, noon and low sun)

- Off is flat. Both trials bring grain back. B first at 0.45 is closest in strength; today's grain is
  a little finer and darker.
- At low sun the step lines (#806) show clearly in off. A first hides them a little, B first more.
- I saw no ring in the half-size sheets. This was not measured, and the current versions are unseen.

## Tests

At commit `537bd70d`, all passed: `cargo test -p planet-gen blades` (8), `cargo test -p brick-store
far` (3), `cargo test -p client farview` (7), `cargo test -p render --lib shaders` (43), clippy with
warnings as errors on the four changed crates, `cargo fmt --check`. The commit after it changes only
one comment and adds this folder; it was not built.

**Not run:** golden pictures and determinism hashes with the switches off. By construction nothing
changes then: the shader returns early when the strengths are zero, and A needs `grass`.

## Commands on Windows (PowerShell)

Run them from a worktree of `proto/grass-texture`. First check that `bvx-agent\QUIET` and
`bvx-agent\TIMING` do not exist and that no game is running. `scripts\far-view-4090.ps1` does not
list the grass runs, so start the client directly.

```powershell
git fetch origin
git switch proto/grass-texture
cargo build --release -j 8 -p client
$env:BHAYANAK_LOD_BIAS = '0.8'
Remove-Item Env:\BHAYANAK_LOD_FAR_BIAS -ErrorAction SilentlyContinue

$env:BHAYANAK_FAR_BRICKS = 'cover,trunk-leaf'
$env:BHAYANAK_GRASS_LOOKS = '40:15:18,48:20:20,36:10:16'
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
.\target\release\client.exe far-view run --run grass --shots far-view --out far-view-out\grass1 --soft-end ($now+3000) --hard-end ($now+3600) --no-clips

$env:BHAYANAK_FAR_BRICKS = 'cover,trunk-leaf,grass'
$env:BHAYANAK_GRASS_LOOKS = ''
$now = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
.\target\release\client.exe far-view run --run grass-paint --shots far-view --out far-view-out\grass1 --soft-end ($now+3000) --hard-end ($now+3600) --no-clips
```

- A setting with `done.txt` is not drawn again. Use a new `--out` after each code change.
- `--quick` gives a faster, rougher run. Leave it out for final timings and shimmer.
- The "today" pictures: `powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -Runs
  forest -Settings today` (they are in `far-view-out\forest\today\`). Session 1 may still have them.

Measure and make sheets (needs Python 3 and ImageMagick 7 `magick` on PATH; `sheets.sh` needs Git
Bash):

```powershell
python far-view\grass\measure.py --gbuf far-view-out\grass1\grass\two-2-base.gbuf today=far-view-out\forest\today\base-noon.png off=far-view-out\grass1\grass\two-2\base-noon.png A=far-view-out\grass1\grass-paint\two-2\base-noon.png B=far-view-out\grass1\grass\two-2\g40-s15-f18-noon.png
bash far-view/grass/sheets.sh far-view-out/grass1 noon today=far-view-out/forest/today/base-noon.png off=far-view-out/grass1/grass/two-2/base-noon.png A=far-view-out/grass1/grass-paint/two-2/base-noon.png B=far-view-out/grass1/grass/two-2/g40-s15-f18-noon.png
```

Repeat both with `low`.

## Pictures still needed

For off, current A and current B, at noon and low sun: the full 960 x 1440 strips, one 4x crop sheet
and one lower-half sheet per sun time. Look for rings at 100, 103 and 206 m, and for step lines that
stand out more. A moving check (clips or shimmer) for the chosen trial.

## Files outside git, on icarus (`~` is the account's home folder there)

None is needed to go on; all can be made again with the commands above.

| Path | What it is |
| --- | --- |
| `~/.cache/farview/grass/out1/` (87 MB) | first run: pictures, `.gbuf` files, `measures.csv` |
| `~/.cache/farview/grass/crop4x-{noon,low}.png`, `half-{noon,low}.png` | sheets: today, off, A first, B first (0.45) |
| `~/.cache/farview/grass/tools/` | Linux-only run scripts and logs (`check2.log` has the test results) |
| `~/.cache/farview/session-1/far-view-out/forest/today/` | the "today" pictures used above (made on the 4090) |
| `~/.cache/farview/s2-check/lines-zoom.png` | the picture of the loss that started the task |
