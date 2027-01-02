# Evening sun, second round (#806): first start with an empty driver cache

RTX 4090, Windows. Each start used a new program name, so the driver had no cached kernels.
A second run of the same name took 0.1 to 0.4 s, which shows the first was cold.
The driver's cache was not cleared. No build ran beside these runs.

Times are for building the pipelines only. Loading the world takes about 40 s more
(about 270 s when pinned to 2 processors).

| program | how | tracer | total s | peak private memory MiB, cold / warm |
|---|---|---|---|---|
| A2 | one at a time, 16 threads | compute | 44.6 | 2502 / 1758 |
| B2 | side by side, 16 threads | compute | 42.3 | 4150 / 1877 |
| B2 | one at a time, 2 processors | compute | 109.5 | 2112 / 1006 |
| A2 | one at a time, 16 threads | hardware rays | 89.6 | 3414 / 2294 |
| B2 | side by side, 16 threads | hardware rays | 69.0 | 6032 / 2602 |
| B2 | one at a time, 2 processors | hardware rays | 176.1 | 3386 / 1803 |

Seconds for each pipeline (B2 one at a time, except where the column says side by side):

| pipeline | A2 compute | B2 compute | B2 compute, side by side | A2 hw | B2 hw | B2 hw, side by side |
|---|---|---|---|---|---|---|
| primary | 0.45 | 0.43 | | 0.55 | 0.55 | |
| reference | 21.66 | 30.98 | 41.3 | 32.26 | 50.26 | 63.5 |
| normals | 0.32 | 0.82 | | 0.33 | 0.98 | |
| shadows | 0.35 | 0.60 | | 0.92 | 1.45 | |
| mist sun | 0.22 | 0.36 | | 0.42 | 0.66 | |
| gi | 3.87 | 18.04 | 29.7 | 12.04 | 29.78 | 43.8 |
| shade | 3.45 | 5.42 | 14.0 | 3.40 | 5.41 | 13.6 |
| water | 11.79 | 32.34 | 42.3 | 26.26 | 54.90 | 69.0 |
| specular | 2.20 | 20.21 | 31.8 | 13.13 | 31.81 | 56.0 |
| sky probe | | 0.14 | | | 0.16 | |

Side by side, the water pipeline alone sets the total. Water, reference, specular and gi are the slow ones.

An earlier measure (place search end to GPU ready) gave 67 s before and 486 to 517 s after.
It is a different measure from the totals above.
