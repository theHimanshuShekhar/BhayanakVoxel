# Notes saved from icarus before shutdown (2 January 2027)

Text files have the home folder written as `~`.

| Folder | What is in it |
|---|---|
| `sea-tools/` | Scripts for the #562 sea work: tests, tile timing, load timing (`load2.sh`), pictures (`pics2.sh`), place finder (`sea_places.rs`). |
| `sea-out/` | Their logs and outputs, brick dumps, small picture crops, shot files. |
| `673-tests/` | #673: `bisect.py` (run script), `bisect.out` (first failing merge for each ground test), `ground-bisect/` logs. |
| `tmp-562/` | Test lists, count-tool edit scripts and memory watcher from `/tmp`. |
| `memory/` | Agent memory notes for this project. |

## #673 test results

- The full run on lavapipe was stopped by hand after 3 of 2886 tests had finished. Its log (`full-lvp.log`) and the script that started it were no longer on the laptop, so they are not here.
- The one real failure in that run: `bench::convergence::views::tests::every_world_view_has_its_camera_in_air_at_its_height_over_the_ground` (the `night_emitters` camera is 3.98 m above the ground, not 1.7 m).
- Seven ground tests fail on `5ac6b62e` and `abdd52fb`. See `673-tests/bisect.out`. River cliffs: 19 cliffs in 19490 profiles, steepest 5.50, limit 5.
- Render: shader text test and ray clipping fixed in PR #799. The orbit picture test is not fixed (the test sun is about 19 degrees below the horizon).
- The findings are also on issue #673.

## Timing numbers

- The #562 load timing did not run. There are no load times.
- One tile on inland ground, on main only, at load 16: level 0 / 3 / 5 = 135.3 / 116.8 / 128.9 microseconds.
- Processor microseconds a brick at the Coast, levels 0 to 8:
  - main `c89cdba5`: 194, 243, 238, 250, 262, 281, 451, 1571, 7642
  - sea branch: 84, 89, 90, 78, 101, 128, 293, 1298, 8196
