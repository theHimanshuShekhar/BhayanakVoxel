# far-view session 2 (#785)

Open `index.html` for the tables, the stills and the clips.

- Engine: commit `955e5b09`, release build, RTX 4090. GPU clocks were not locked. The live wallpaper was stopped during the runs.
- Runs: forest-cover, mountains, coast, forest-canopy, coast-canopy, high. All 17 settings reached a full view.
- One change to the harness, not to the engine: `run-slack.patch` (a run's time limit is 3 times its guessed time, not 1.5 times).
  The first try of forest-cover stopped at 466 s with the view not full. It is not in this branch. The second try was full after 560 s.
- Left out: the 1530 raw clip frames (17 clips of 90 frames). Each clip is an MP4 file instead (30 frames a second, H.264,
  drawn at twice the size without smoothing so that single-pixel colours stay). The stills are the original PNG files.
  Video compression is lossy: judge fine detail on the stills.
- `index.html` differs from the harness output in one way: it plays the MP4 files instead of the raw frames.
