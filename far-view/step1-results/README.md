# #790 step 1: today against step 1

In every picture **today's look is on the left and step 1 is on the right**. Step 1 lets far Voxels be up to 2 output pixels large from about 500 m (with a gradual ramp), draws bushes, shrubs and grass tint further out, and gives far trunks leaf colour.

Status: 2027-01-02, about 15:30 IST. **Forest is complete up to 4 km. Mountains has step 1 only.**

## Files

| File | What it shows |
|---|---|
| `forest-noon-sheet.jpg`, `forest-low-sheet.jpg` | The whole picture, both looks |
| `forest-noon-crop.jpg`, `forest-low-crop.jpg` | Full size, only the rows with ground |
| `forest-noon-difference.jpg` | Brightness difference, made 6 times stronger. Blue: nearer than 500 m. Red: farther. Green line: 500 m |
| `forest-approach-full-size.mp4` | The flight, 10 s, every pixel kept (102 MiB, not in git) |
| `forest-approach-small.mp4` | The same flight for showing in a chat (13 MB): cut to the ground being compared, same pixel size, some fine grain lost. Judge popping from the full-size file |

In the sheets, ground nearer than 400 m is darkened. It is not part of the comparison.

## Camera place

- **Forest:** the look-dev place "forest hills" (about 45.4° N, 173.5° W).
- **Mountains:** the look-dev place "greatest range, noon".
- The camera stands 930 m from the ground in the middle of that place's picture, 220 m above that ground. The stills are taken from there.
- The clip flies 150 m straight toward that point in 10 s, so ground crosses the 500 m line.

## Settings

Both looks use the same camera, sun, weather and program.

- Picture: a strip 640 columns wide and 1440 rows high from the middle of a 2560 x 1440 view, at the same pixel size. Render scale 0.5.
- Noon sun, and a low morning sun 24° above the horizon. Cumulus weather, cloud cover 0.15.
- `BHAYANAK_LOD_BIAS=0.8`, `--gpu-regions off`.
- Today: `BHAYANAK_FAR_BRICKS` unset. Step 1: `BHAYANAK_FAR_BRICKS=cover,trunk-leaf`, with step 1's far Voxel size.
- Loading, equal for both: ground nearer than 350 m is loaded no finer than at 350 m (the two looks are the same there by design). Only ground inside the picture is asked for. "Fully loaded" is judged from 400 m outward.
- Branch `proto/far-step1-shots-2`.

## Limits of each pair

"View limit" is how far out the ground is loaded in full detail. "Coarse bricks left" are pieces of the world still drawn rougher than they should be when the picture was taken.

### Forest

| | Today | Step 1 |
|---|---|---|
| View limit | 4.2 km | 80 km |
| Loaded | in full, after 294 s | not in full after 600 s: 835 coarse bricks left |
| Clip frames not fully loaded | 0 of 300 | 0 of 300 |

- **Compare only up to 4 km.** Farther out, the two halves have different view limits.
- Step 1's coarse bricks are all beyond 4 km: nearer than that, its picture matches an earlier, fully loaded step 1 picture (mean difference at most 0.13 of 255).

### Mountains

| | Today | Step 1 |
|---|---|---|
| View limit | not drawn yet | 80 km |
| Loaded | | in full, after 244 s |

## What the forest pictures show

- Nearer than 500 m the two looks are the same.
- No line shows at 500 m, and no Voxels pop in clip frames half a second apart.
- From 500 to 750 m step 1 is very slightly darker, too little to see.
- Past about 750 m step 1 is paler, mostly from 1 km on, with fewer dark conifer tips and less shade between trees.
- Today's look turns pale at about 2 km. Step 1 moves that to about 1 to 1.5 km. This is the main thing to judge.

## Not done

- Today's mountain picture (run 1 below).
- Today's forest picture with an 80 km view limit, so the forest pair matches beyond 4 km too (run 2 below).
- Giant grove and coast.
- The load times above are not a benchmark: other work used this PC during the day.

## The two runs that are left

For the Windows PC with the 4090, in PowerShell, from a checkout of `proto/far-step1-shots-2`. Python with Pillow and `ffmpeg` must be on the path. The earlier pictures are in `%USERPROFILE%\bvx-agent\790-step1`.

The script takes `bvx-agent\TIMING` itself and removes it when it ends. It starts nothing while `TIMING` or `QUIET` exists, a game or client is open, or the GPU is busy. While it draws, it stops early if `QUIET` appears or a game or another client opens.

Build once, at low priority, when no `TIMING` is up:

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -BuildOnly -Name far-view-790-build -Minutes 15
```

**Run 1: today's mountain picture** (about 14 minutes):

```powershell
$out = "$env:USERPROFILE\bvx-agent\790-step1\out-final3"
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -SkipBuild -Runs mountains-today -AtHill -Width 640 -FillCap 600 -LimitKm 80 -NoClips -Out $out -Name far-view-790-mountains-today -Minutes 14 -SessionMinutes 40 -HardMinutes 30
```

**Run 2: today's forest at 80 km, with its clip** (about 20 minutes):

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -SkipBuild -Runs forest-today -AtHill -Width 640 -FillCap 600 -LimitKm 80 -Out $out -Name far-view-790-forest-today -Minutes 20 -SessionMinutes 60 -HardMinutes 40
```

**Check each run** before you show it. The script prints either "view full" or "view NOT FULL" with the count of coarse bricks.

- **Mountains:** if it is not full, do not put it beside step 1 unless the count is near 0. There is no full mountain picture of today's look to check it against. Today's look stopped at 11,844 coarse bricks after 259 s in a run that was cut short.
- **Forest:** if it is not full, compare it with the full 4.2 km picture of today's look. Use it only if the mean difference is near 0 in every band up to 4 km. If not, keep the forest files as they are.

```powershell
$old = "$env:USERPROFILE\bvx-agent\790-step1\out-final\step1-forest\today"
$new = "$out\step1-forest\today-NOT-FULL"
python scripts\far-view-same.py "$old\base-noon.png" "$new\base-noon.png" "$new\noon-distance.png"
```

**Make the sheets and the clip** (no GPU). Leave out `forest` and the `clip` line if run 2 is not usable.

```powershell
$results = "$env:USERPROFILE\bvx-agent\790-step1\results"
python scripts\far-view-sheets.py hill-stills $out $results forest mountains
python scripts\far-view-sheets.py clip $out $results forest
```

Then update the tables above and look at every picture.
