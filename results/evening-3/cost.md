# Evening sun, third round (#806): frame cost

Before (A2): `1b340669`. First version (B2): `24c5a388`. Repaired (B3): `5bd32401`.
All with the timing patch `timing-only.patch`.

## Conditions

- RTX 4090, Windows, 2560x1440 output at 0.5 scale, `--gpu-regions off`.
- Programs ran in turn. Each value is a 120-frame average.
- Each view loaded for 45 s. No view finished loading.
- **Compute tracer: one run of each program** (four views, four sun heights).
- **Hardware rays: two pairs of A2 and B3** (three views, no sand, `views-three.toml`; sun 66 and 11 degrees). The values are the medians. B2 was not timed on hardware rays.
- The PC was shared. No run in the tables was measured beside a build.

## Result against the targets

Added frame time, B3 against A2, in ms.

| place | target | compute: B2 | compute: B3 | hardware rays: B3 | met? |
|---|---|---|---|---|---|
| inside the forest | +1 | +10.0 to +10.5 | +0.69 to +0.99 | +1.12 (sun 66), -0.45 (sun 11, noisy) | compute yes; hardware 0.1 over at sun 66 |
| meadow | +1.5 | +4.0 to +4.8 | +0.33 to +0.87 | -0.34, -0.48 | yes |
| hills, high sun | +1 | +2.8 | +0.27 | +0.20 | yes |
| hills, low sun | +3 | +5.5 (28), +5.2 (11) | +0.98 (28), **+3.59 (11)** | +0.64 (11) | no on compute at sun 11 |
| sand | none | +0.55 to +0.64 | +0.01 to +0.97 | not timed | - |

- Bounce light (`gi`) was the largest part of B2. In B3 it costs what it cost before (0.1 ms more at most on compute, 0.24 ms on hardware rays).
- What is left on the hills at sun 11 is `shadows`: +3.07 ms on compute. B2 had +2.92 there. These are the tree shadows that A2 did not draw.
- A value below zero is noise. It is not a saving that I can claim.
- **Seen, not caused by this change:** inside the forest, hardware rays are slower than the compute tracer on this card. A2: 27 ms against 15 to 17 ms at sun 66, and 64 ms against 18 ms at sun 11. Most of it is `shadows` (42 ms at sun 11).

## Cheaper choice

Bounce light keeps the old rule (`part = 0.0` in `gi.wgsl`), so only direct light changes.

- Not timed. The most it can save is what B3 adds to `gi`: 0.1 ms on compute, 0.24 ms on hardware rays. **It is not worth it.**
- Pictures (hills at sun 11, forest): I saw no difference from B3. They were made from `793f8672`, which differs from `5bd32401` only on dune sand.
- I found no cheaper choice that keeps the look of the hills.

## Not measured

- Compute tracer: second and third runs. Sand on hardware rays. Sun 36 and 28 on hardware rays.
- B2 on hardware rays.
- Cold first start, on both tracers.
- FLIP of Primary against the Reference on the game views.

## Runs repeated or thrown away

- Compute A2 run 1, 12:25: a script I had stopped still started it, and a build ran beside it. Done again.
- Compute A2 run 1, 12:33 to 12:38: the #790 build and tests ran beside it. Done again.
- Hardware A2 run 1, 13:33 to 13:43: it ran beside another thread's timing, a fault in my script. Thrown away.
- Hardware B2 run 1, 13:49 to 13:58: a time limit stopped its memory sampler. Pictures kept, time not used.
- Compute B3 before the repairs, 12:50 to 12:57: a build ran beside it. Done again.
- **Compute B3 run 2, 15:36 to 15:38: the hills view did not load, and its picture is empty sky.** The loader said it was done at once. I did not find the cause. The whole run is thrown away.
- Compute A2 run 2, 15:38 to 15:42: its partner is the thrown away run, so it is not in the table.
- The last hardware A2 run ended at 15:50:45, 45 s after the weekly runs were due to take the PC. Its values match the first run.
- All B3 runs of earlier commits (`5949d48f`, `b8ebb58c`, `793f8672`) are not in the tables.

## All values

### Compute tracer

#### frame
| view | sun | A2 ms | B2 - A2 | B3 - A2 | runs (A2; B2; B3) |
|---|---|---|---|---|---|
| forest hills | 66 | 7.58 | +2.76 | +0.27 | 7.58; 10.34; 7.86 |
| forest hills | 36 | 6.90 | +3.50 | +0.92 | 6.90; 10.40; 7.82 |
| forest hills | 28 | 7.41 | +5.53 | +0.98 | 7.41; 12.94; 8.39 |
| forest hills | 11 | 8.41 | +5.21 | +3.59 | 8.41; 13.62; 12.00 |
| sand | 57 | 5.85 | +0.58 | +0.01 | 5.85; 6.43; 5.86 |
| sand | 35 | 5.84 | +0.56 | +0.97 | 5.84; 6.40; 6.81 |
| sand | 28 | 5.90 | +0.55 | +0.05 | 5.90; 6.44; 5.94 |
| sand | 14 | 5.98 | +0.64 | +0.15 | 5.98; 6.62; 6.13 |
| forest grass | 67 | 14.79 | +10.23 | +0.99 | 14.79; 25.01; 15.77 |
| forest grass | 36 | 14.51 | +9.95 | +0.82 | 14.51; 24.46; 15.33 |
| forest grass | 28 | 15.55 | +10.09 | +0.84 | 15.55; 25.64; 16.39 |
| forest grass | 11 | 17.76 | +10.47 | +0.69 | 17.76; 28.23; 18.46 |
| meadow | 66 | 9.62 | +3.97 | +0.33 | 9.62; 13.59; 9.95 |
| meadow | 36 | 11.87 | +4.19 | +0.37 | 11.87; 16.05; 12.23 |
| meadow | 28 | 13.07 | +4.47 | +0.46 | 13.07; 17.53; 13.53 |
| meadow | 11 | 17.54 | +4.84 | +0.87 | 17.54; 22.39; 18.41 |

#### gi
| view | sun | A2 ms | B2 - A2 | B3 - A2 | runs (A2; B2; B3) |
|---|---|---|---|---|---|
| forest hills | 66 | 0.96 | +1.93 | +0.02 | 0.96; 2.89; 0.99 |
| forest hills | 36 | 0.99 | +1.92 | +0.03 | 0.99; 2.90; 1.01 |
| forest hills | 28 | 1.03 | +1.90 | +0.03 | 1.03; 2.93; 1.06 |
| forest hills | 11 | 1.12 | +1.94 | +0.06 | 1.12; 3.06; 1.18 |
| sand | 57 | 0.22 | +0.40 | +0.00 | 0.22; 0.63; 0.22 |
| sand | 35 | 0.22 | +0.39 | +0.01 | 0.22; 0.61; 0.24 |
| sand | 28 | 0.23 | +0.36 | +0.00 | 0.23; 0.58; 0.23 |
| sand | 14 | 0.23 | +0.37 | +0.01 | 0.23; 0.60; 0.24 |
| forest grass | 67 | 2.79 | +8.23 | +0.00 | 2.79; 11.03; 2.80 |
| forest grass | 36 | 2.82 | +8.30 | +0.01 | 2.82; 11.12; 2.83 |
| forest grass | 28 | 2.89 | +8.53 | +0.03 | 2.89; 11.42; 2.92 |
| forest grass | 11 | 3.01 | +9.04 | +0.09 | 3.01; 12.05; 3.10 |
| meadow | 66 | 1.59 | +3.08 | +0.01 | 1.59; 4.67; 1.60 |
| meadow | 36 | 1.62 | +3.28 | +0.01 | 1.62; 4.90; 1.63 |
| meadow | 28 | 1.70 | +3.43 | +0.01 | 1.70; 5.12; 1.70 |
| meadow | 11 | 1.75 | +3.76 | +0.03 | 1.75; 5.50; 1.77 |

#### shadows
| view | sun | A2 ms | B2 - A2 | B3 - A2 | runs (A2; B2; B3) |
|---|---|---|---|---|---|
| forest hills | 66 | 1.56 | +0.45 | +0.48 | 1.56; 2.01; 2.03 |
| forest hills | 36 | 0.89 | +1.06 | +1.13 | 0.89; 1.95; 2.02 |
| forest hills | 28 | 1.35 | +2.15 | +1.15 | 1.35; 3.49; 2.50 |
| forest hills | 11 | 2.22 | +2.92 | +3.07 | 2.22; 5.14; 5.29 |
| sand | 57 | 0.52 | +0.22 | +0.23 | 0.52; 0.74; 0.75 |
| sand | 35 | 0.56 | +0.23 | +0.24 | 0.56; 0.79; 0.80 |
| sand | 28 | 0.60 | +0.23 | +0.24 | 0.60; 0.84; 0.84 |
| sand | 14 | 0.66 | +0.28 | +0.31 | 0.66; 0.95; 0.97 |
| forest grass | 67 | 7.61 | +1.57 | +0.81 | 7.61; 9.18; 8.42 |
| forest grass | 36 | 7.29 | +1.23 | +0.66 | 7.29; 8.52; 7.95 |
| forest grass | 28 | 8.26 | +1.14 | +0.64 | 8.26; 9.40; 8.90 |
| forest grass | 11 | 10.34 | +1.01 | +0.44 | 10.34; 11.35; 10.78 |
| meadow | 66 | 3.36 | +0.60 | +0.28 | 3.36; 3.96; 3.64 |
| meadow | 36 | 5.57 | +0.62 | +0.34 | 5.57; 6.19; 5.91 |
| meadow | 28 | 6.69 | +0.74 | +0.42 | 6.69; 7.43; 7.12 |
| meadow | 11 | 11.13 | +0.79 | +0.84 | 11.13; 11.92; 11.97 |

#### normals
| view | sun | A2 ms | B2 - A2 | B3 - A2 | runs (A2; B2; B3) |
|---|---|---|---|---|---|
| forest hills | 66 | 1.62 | +0.35 | -0.23 | 1.62; 1.97; 1.40 |
| forest hills | 36 | 1.63 | +0.35 | -0.23 | 1.63; 1.98; 1.40 |
| forest hills | 28 | 1.58 | +0.74 | -0.18 | 1.58; 2.32; 1.40 |
| forest hills | 11 | 1.63 | +0.34 | -0.23 | 1.63; 1.97; 1.40 |
| sand | 57 | 1.30 | -0.08 | -0.19 | 1.30; 1.22; 1.11 |
| sand | 35 | 1.29 | -0.07 | -0.10 | 1.29; 1.22; 1.20 |
| sand | 28 | 1.29 | -0.07 | -0.18 | 1.29; 1.23; 1.11 |
| sand | 14 | 1.30 | -0.07 | -0.18 | 1.30; 1.22; 1.12 |
| forest grass | 67 | 1.56 | +0.40 | +0.08 | 1.56; 1.96; 1.64 |
| forest grass | 36 | 1.56 | +0.40 | +0.09 | 1.56; 1.96; 1.65 |
| forest grass | 28 | 1.56 | +0.40 | +0.09 | 1.56; 1.96; 1.65 |
| forest grass | 11 | 1.56 | +0.40 | +0.09 | 1.56; 1.95; 1.65 |
| meadow | 66 | 1.27 | +0.26 | -0.02 | 1.27; 1.53; 1.25 |
| meadow | 36 | 1.28 | +0.25 | -0.03 | 1.28; 1.53; 1.25 |
| meadow | 28 | 1.27 | +0.26 | -0.02 | 1.27; 1.53; 1.25 |
| meadow | 11 | 1.27 | +0.26 | -0.02 | 1.27; 1.53; 1.25 |

### Hardware rays

#### frame
| view | sun | A2 ms | B3 - A2 | runs (A2; B3) |
|---|---|---|---|---|
| forest hills | 66 | 7.09 | +0.20 | 7.18 / 7.00; 7.53 / 7.05 |
| forest hills | 11 | 8.49 | +0.64 | 7.73 / 9.24; 8.93 / 9.32 |
| forest grass | 67 | 27.08 | +1.12 | 27.05 / 27.11; 28.13 / 28.28 |
| forest grass | 11 | 64.26 | -0.45 | 63.07 / 65.45; 59.23 / 68.38 |
| meadow | 66 | 11.04 | -0.34 | 11.91 / 10.17; 10.72 / 10.67 |
| meadow | 11 | 13.75 | -0.48 | 14.54 / 12.96; 13.29 / 13.26 |

#### gi
| view | sun | A2 ms | B3 - A2 | runs (A2; B3) |
|---|---|---|---|---|
| forest hills | 66 | 1.17 | -0.05 | 1.18 / 1.16; 1.13 / 1.11 |
| forest hills | 11 | 1.22 | -0.06 | 1.22 / 1.22; 1.17 / 1.15 |
| forest grass | 67 | 10.17 | +0.08 | 10.20 / 10.14; 10.10 / 10.39 |
| forest grass | 11 | 17.83 | +0.24 | 18.03 / 17.62; 16.94 / 19.19 |
| meadow | 66 | 4.73 | +0.13 | 4.81 / 4.65; 4.84 / 4.88 |
| meadow | 11 | 4.87 | +0.13 | 4.94 / 4.80; 4.98 / 5.02 |

#### shadows
| view | sun | A2 ms | B3 - A2 | runs (A2; B3) |
|---|---|---|---|---|
| forest hills | 66 | 1.33 | +0.30 | 1.35 / 1.32; 1.66 / 1.61 |
| forest hills | 11 | 2.34 | +0.87 | 1.86 / 2.82; 3.26 / 3.16 |
| forest grass | 67 | 11.95 | +0.78 | 11.85 / 12.06; 12.87 / 12.60 |
| forest grass | 11 | 41.58 | -1.01 | 40.18 / 42.97; 37.28 / 43.86 |
| meadow | 66 | 1.94 | -0.37 | 2.51 / 1.36; 1.57 / 1.55 |
| meadow | 11 | 4.51 | -0.51 | 5.02 / 4.00; 3.99 / 4.01 |

#### normals
| view | sun | A2 ms | B3 - A2 | runs (A2; B3) |
|---|---|---|---|---|
| forest hills | 66 | 1.59 | -0.20 | 1.64 / 1.53; 1.45 / 1.33 |
| forest hills | 11 | 1.69 | -0.18 | 1.64 / 1.75; 1.44 / 1.59 |
| forest grass | 67 | 1.54 | +0.23 | 1.55 / 1.54; 1.74 / 1.81 |
| forest grass | 11 | 1.50 | +0.28 | 1.49 / 1.51; 1.64 / 1.92 |
| meadow | 66 | 1.30 | +0.02 | 1.35 / 1.25; 1.32 / 1.32 |
| meadow | 11 | 1.30 | +0.02 | 1.35 / 1.25; 1.33 / 1.33 |
