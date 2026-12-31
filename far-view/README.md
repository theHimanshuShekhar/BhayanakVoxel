# Far-view session on the 4090 (#786, throwaway branch)

Nothing here has been built or run yet. All times below are guesses.

## Run it (cmd.exe)

```
cd /d C:\Users\hshekhar\bvx-agent
git -C <path to the repo> fetch origin
git -C <path to the repo> worktree add C:\Users\hshekhar\bvx-agent\786-far-view origin/proto/far-view-session
cd 786-far-view
powershell -ExecutionPolicy Bypass -File scripts\far-view-4090.ps1
```

Run the last line again for the next session. Stop the live wallpaper and lock the clocks first, as for a
bench. The script builds once (`cargo build --release -p client -j 8`, in this work tree's `target`).

One setting of one place by hand: `-Settings 0.8 -Places forest -SessionMinutes 58`.

## What you get

`far-view-out\<place>\<setting>\`: `noon.png` and `low-sun.png` (or the flight's `frame_*.png`),
`stats.csv`, `result.txt`, `flythrough.txt`, `log.txt`. `far-view-out\summary.csv` has one line per run:
bricks in the scene, scene memory, first fill time, and whether the view was full.

A folder ending in `-NOT-FULL` shows a half-loaded view. Do not present it as full.

Video from the flight frames: `ffmpeg -framerate 10 -i frame_%06d.png flight.mp4`.

## What "full" means

Full is **what the camera sees**: no brick in view is coarser than its distance asks, no tree pass in view
is waiting, and the memory cap did not make the picture coarser. Ground behind the camera may still be
loading. So shadows at low sun that fall from behind the camera can differ from a fully loaded world.

The frames wait for the loading. They show how each setting looks, not how late detail appears in play.

## Time, and its basis

The one measured full load is 6,970 s on 2026-12-30 (`docs/perf/resource-audit.md`, #551): all round, at
spawn, most likely at bias 0.8. Two guesses turn it into the table: brick count falls with 1 / bias², and
loading only what is in view takes 30 to 60 % of loading all round.

| Setting | First fill of a ground-level place |
| --- | --- |
| 0.8 (today) | 35 to 70 min |
| 1 | 22 to 45 min |
| 2 | 6 to 11 min |
| two-2 | 6 to 12 min |
| 3 | 3 to 5 min |
| two-3 | 4 to 6 min |

Add 1 to 2 min per run to start the client, and 5 to 15 min once for the build. The high view should load
much faster than the table says.

A 55-minute first session should finish the forest at the four cheap settings (two-2, 2, two-3, 3), and
perhaps start the grove. All places and the flight at the cheap settings need about 4 sessions. The
baselines (0.8, then 1) need about one session for each place, and at 0.8 a ground-level place may not be
full within an hour.

## To make it shorter

- Leave out bias 1: 0.8 and 2 are on both sides of it.
- Use three places: forest, grove, mountains.
- Give the 0.8 runs one long session outside the 60-minute limit, if the machine's owner allows it.
- Loading several places at once would not help: one load already uses the whole machine.

## Places

| Folder | Where |
| --- | --- |
| forest | the look-dev tour's "forest edge" (distant forest) |
| grove | the Planet's first redwood grove, from 200 m south and 60 m up |
| mountains | the tour's "greatest range, noon" |
| coast | the tour's "river mouth" |
| high | the tour's "30 km over the continent" |
| flight | at the grove: 30 m walk at eye height, then a climb to 300 m |

Nobody has seen these views yet. A ridge or a tree may block one; look at the first pictures before
spending a slow run on that place.
