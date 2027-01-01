# Far-view session on the 4090 (#785; #786, #790 to #793). Throwaway branch.

The pictures, clips and GPU times for the far-view decisions come from **two sessions**:

| Session | Runs | Planned | Stops by itself at |
| --- | --- | --- | --- |
| 1 | forest, grove: the far Voxel size against today's | 58 min | 60 min |
| 2 | more places, the bushes past their line, the canopy bricks, the high view | 42 min | 60 min |

**All times here are guesses until the first session has run.**

## Run it (cmd.exe)

```
git -C <path to the repo> fetch origin
git -C <path to the repo> worktree add %USERPROFILE%\bvx-agent\785-far-view origin/proto/far-view-shots
cd /d %USERPROFILE%\bvx-agent\785-far-view

powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -BuildOnly
powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -DryRun
powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -Runs forest,grove -SessionMinutes 58 -HardMinutes 60
```

1. `-BuildOnly` builds the client. Do it before the session. It takes 5 to 15 minutes (guess).
2. `-DryRun` prints the plan. It starts nothing.
3. The last line is session 1. Stop the live wallpaper and lock the clocks first, as for a bench.

Session 2, later, on the branch `proto/far-view-session-2` (fetch, check out and
build again first):

```
powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1 -Runs mountains,coast,forest-cover,forest-canopy,coast-canopy,high -SessionMinutes 50 -HardMinutes 60
```

Run the same line again to go on. A setting that was drawn in full is not drawn again.

The script does not start if `bvx-agent\QUIET` or `bvx-agent\TIMING` exists or a game is open. While it
runs it holds `bvx-agent\TIMING`. It stops if `QUIET` appears or a game starts.

Options: `-Runs forest,grove`, `-Settings two-2,today`, `-Width 1280`. Without `-SessionMinutes` and
`-HardMinutes` the session is planned for 90 minutes and stops at 110.

## What you get

Everything is in `far-view-out\`. Open `far-view-out\index.html`: for each run it has a table of numbers,
the stills with the settings side by side, and the clips (click one to play it).

```
far-view-out\<run>\measures.csv
far-view-out\<run>\<setting>\<look>-noon.png, <look>-low.png
far-view-out\<run>\<setting>\<look>-walk\0000.png ...   (and <look>-flight\)
far-view-out\<run>\log-*.txt
```

A folder ending in `-NOT-FULL` shows a half-loaded view. Do not present it as full.

To make a video of a clip: `ffmpeg -framerate 30 -i %04d.png -pix_fmt yuv420p clip.mp4`.

## How it saves time

- **One load per place.** The world is loaded once. The settings are then drawn from coarse to fine by
  changing the level bands of the loaded world. Each change loads only what is missing. See "Why coarse
  to fine" below.
- **Only the picture is loaded in full.** A brick outside the picture (with a margin of 8 degrees, and
  not within 30 m of the camera) counts as 8 times farther away, so it is about 3 levels coarser.
- **A narrower picture.** 960 of the 2560 columns, with the same 1440 rows, field of view and pixel
  size. It is a strip of the real frame, not a zoom. Every setting uses the same strip.

**What may differ from a full load.** Ground outside the picture is coarser, not missing. So shadows
that fall into the picture from outside (most at low sun), sky light, bounce light and water
reflections from there can differ a little. It is the same for all settings that are compared.

**Checked once, on a Radeon 890M at a coarse detail (bias 2.4, not the session's 0.8), forest, two-2:**
loading all round gave 47,268 bricks and a 27 s fill. Loading the picture gave 14,333 bricks and 9 s.
By eye, no tree, shape or shadow differs, at noon or with the sun 8 degrees up. The pixel differences
are noise in the leaves, and the edge darkening (vignette), which follows the strip's width. Nobody
has checked this at bias 0.8, or at a place with high ground beside the picture.

**One load against a load of its own**, same machine: two-2 and plain-3 after another setting in one load
had 0.9% and 1.4% more bricks than with a load of their own (cause not found), and the pictures of two-2 differ by 0.1% (noon) and
0.5% (low sun) per pixel, on average.

**A small machine.** `--coarser N` multiplies the near bias of every setting, for a proof run where
bias 0.8 does not fit in memory. It is not for the session.

## Why coarse to fine

The first plan was fine to coarse. Coarse to fine is better, for the same total load:

- A brick is made once and stays in memory. The finest setting needs every brick that any setting of the
  run needs, or its parent. So a run makes the same set of bricks in either order. The only extra is the
  coarse parent bricks, which the fine load makes on its way down anyway.
- Nothing is thrown away between settings, unless the memory cap is reached. Then the view is marked
  NOT-FULL.
- The two-part pictures at 3 and 2 exist after a few minutes. Fine to coarse gives nothing until the
  finest view is full, which may be half an hour or more. A slow fill then loses the finest setting only.

**A setting shows its own level of detail, whatever came before it.**

- At each change the scene is selected again **from nothing** (`Scene::set_bands`). No split from the
  setting before is carried over. So a finer brick that is still in memory is not drawn.
- A picture is taken only when no brick in view is coarser than the setting asks, and no Plant pass in
  view is waiting.
- If the memory cap had to make the bands coarser (`cap_steps` above 0), the view is not "full".
- Each still starts the render history again and settles over 32 frames. No pixels of the setting
  before are left in it.

One limit: a flight clip moves the camera and then moves back. As in the game, bricks then keep their
split for a little while (hysteresis). So the clips of the second look of a setting can be very slightly
finer near a level boundary than the clips of the first. Stills are not affected.

## Settings and looks

| Setting | Detail bias up to 100 m, then past it |
| --- | --- |
| two-3 | 0.8, then 3 |
| two-2 | 0.8, then 2 |
| two-1 | 0.8, then 1 |
| today | 0.8 everywhere |
| plain-3, plain-2 | 3 or 2 everywhere |

| Look | What it is |
| --- | --- |
| base | today's shaders |
| fade | the noise fade: Voxel colour variation fades out as a pixel covers more ground |
| haze1, haze2, haze3 | a low distance haze in three strengths |

## The pictures

Each look listed has a noon still, a low-sun still, GPU times and a shimmer number. "walk" is 3 s sideways
at 1.5 m/s. "flight" is 3 s forward at 20 m/s and up at 5 m/s (600 m/s for the high view). Both are 30 fps.

The low-sun still has the sun 24 degrees up in the **morning**, worked out for each camera (in
winter, three quarters of the noon height if that is less). It is not the evening for a reason: in the one place tried (forest), an evening sun at 27 degrees or lower gave
no sunlight on any ground in view, and no tree shadows. A morning sun at 24 degrees, and an evening
sun at 43, did. Loading all round and clearing the clouds did not change the dark picture. The cause
is not found; my shader changes do not touch direct sunlight. **Look at the first low-sun picture of
each place**: a morning sun may be blocked somewhere else.

| Setting | Looks (forest, mountains, coast, high) | Looks (grove) | Clips |
| --- | --- | --- | --- |
| two-3 | base, fade | base, fade | base |
| two-2 | base, fade, haze1, haze2, haze3 | base, fade | base, fade (grove: base only) |
| two-1 (forest and grove only) | base | base | none |
| today (forest and grove only) | base, fade | base, fade | base |
| plain-3, plain-2 | base | base | none |

Why not every look at every setting: haze does not depend on the detail setting, so it is judged at
two-2 only. The noise fade is shown where it matters: far rings (two-3, two-2) and today's look. two-1 and
the plain settings are reference points for the choice of bias.

The high view has a flight only.

| Run | Bricks | Settings |
| --- | --- | --- |
| mountains-mix, coast-mix | `mix` | two-2: base, fade |
| forest-canopy, coast-canopy | `canopy` | two-3 and two-2: base |
| forest-cover | `cover,trunk-leaf` | two-2: base |

The `mix`, `canopy` and `cover` runs need this branch (`proto/far-view-session-2`). Each needs its own load.
The mixes are last because their proof pictures showed next to no gain, and a river lost its water.
The grove has no canopy run: the sea is behind it, so no far forest is in the picture.

## Time budget

This is what `far-view plan` prints.

| Session | Run | Guess | Ends at |
| --- | --- | --- | --- |
| 1 | forest | 30 min | 30 min |
| 1 | grove | 28 min | 58 min |
| 2 | mountains | 9 min | 9 min |
| 2 | coast | 9 min | 19 min |
| 2 | forest-canopy | 6 min | 25 min |
| 2 | coast-canopy | 6 min | 31 min |
| 2 | high | 7 min | 37 min |
| only if wanted | mountains-mix, coast-mix | 6 min each | |

The far Voxel size comes first because other work waits for that decision. Only forest and grove go
on to today's full detail, which is the slowest part. What does not fit is left out from the end.

### Where the numbers come from

| Number | Value | Basis |
| --- | --- | --- |
| Full load all round, bias 0.8 | 6,970 s | measured (`docs/perf/resource-audit.md`, follow-up to #551) |
| Share of that for the strip | 20 % | guess |
| Fill of two-3 | 150 s | guess: brick count falls with 1 / bias² |
| Then two-2 | +120 s | guess, same basis |
| Then two-1 | +630 s | guess, same basis |
| Then today | +500 s | guess, same basis |
| Then plain-3, plain-2 | 5 s each | guess: nothing new to load |
| High view fills | half of the above | guess |
| Start of a run | 60 s | guess |
| Stills and measures of one look | 15 s | guess |
| Clips of one look | 30 s | guess |

The runner protects the order if a guess is wrong:

- A run starts only if its first setting fits before the planned end of the session.
- A run may take 1.5 times its guess. Then its finer settings are cut, so later runs keep their time.
- The script kills the client at the hard end.

A test in `farview.rs` checks this with fills 1.5, 2, 3 and 10 times slower than the guesses.

## The numbers in `measures.csv`

| Column | Meaning |
| --- | --- |
| full | 1 if the view was full and the memory cap did not make it coarser |
| fill_s | time to fill the view **from the setting before**. The first setting of a run is a cold load. |
| bricks, bricks_l0 ... | bricks in the scene, in total and by level |
| scene_mib, ram_peak_mib | scene memory, and the client's highest memory so far in this run |
| cap_steps | above 0: the memory cap made the picture coarser |
| gpu_primary_ms, gpu_frame_ms | median over 120 frames with a still camera at noon |
| shimmer_far | mean brightness change (0 to 255) between settled frames over 32 frames, for pixels farther than 100 m, without sky |
| far_pixels | how many pixels that is |

Compare shimmer between settings and looks. The number alone says little: anti-aliasing and moving water add
to it. The motion score of the benchmark is not used here.

"Full" means full for this session's rule: no brick is coarser than its distance asks, where bricks
outside the picture count as farther away.

## Places

| Run | Where |
| --- | --- |
| forest | "forest hills": the look-dev tour's "forest edge", seen from 2.5 km back and 80 m up |
| grove | the Planet's first redwood grove, from 200 m south and 60 m up |
| mountains | the tour's "greatest range, noon" |
| coast | the tour's "river mouth" |
| high | the tour's "30 km over the continent" |

Nobody has seen these views yet. A ridge or a tree may block one. Look at the first pictures.
