# Terrain look board (#397 review)

`board.png` compares the terrain look variants at the home 100 km radius against main's 320 km
reference, on the same pinned seed `0xB4A7A9AC`. The board was rendered with the temporary
dev-only `BHAYANAK_TERRAIN_LOOK` switch; **variant C was chosen on 2026-12-17 and is now the only
shipped look** (the switch has been removed), and the C column is the shipped terrain. The singles
beside it are:

- `a-100-{orbit,spawn,range}.png`: variant A, the first cut (heights unchanged).
- `b-100-{orbit,spawn,range}.png`: heights scaled by 0.3007 so the median slope matches main's
  320 km tuning.
- `c-100-{orbit,spawn,range}.png`: heights × `sqrt(r / 320 km)` (the shipped height curve is
  `clamp(u^0.75, 0.60, 1.15) * sqrt(r / 320 km)` with `u = r / 100 km`; at 100 km the clamp is 1).
- `d-100-{orbit,spawn,range}.png`: heights unchanged, relief features run at the Planet's own
  radius so their widths stay metric.
- `main-320-{orbit,spawn,range}.png`: main's 320 km reference (the board's REF320 variant).

The three rows are the look-dev tour's orbit, a Spawn view (`--at lat,lon,2 --look 0,0 --sun 60`),
and a ground view aimed at the highest range (`--at lat,lon,2 --look bearing,pitch --sun 60`).
The orbit and Spawn pictures were rendered at 400×225, 8 spp, with the dev-only
`BHAYANAK_LOOKDEV_RING_M=6`; the range pictures use `BHAYANAK_LOOKDEV_RING_M=1`, all on lavapipe.

| variant | spawn lat, lon | range lat, lon, bearing, pitch |
|---|---|---|
| A, 100 km | -35.141662, -20.545382 | 37.970248, 38.018025, 332.64, 11.53 |
| B, 100 km | -35.393692, -60.234234 | 37.952028, 38.058535, 332.59, 3.97 |
| C, 100 km | -28.072636, -17.455856 | 38.050670, 37.934832, 332.77, 6.91 |
| D, 100 km | 45.305243, 176.599081 | -42.266182, 75.901732, 237.58, 11.12 |
| main, 320 km | -35.141662, -20.545382 | 41.869068, 42.015922, 352.52, 9.44 |

Slope numbers measured with `terrain_board` on pinned-seed 512² maps:

| map | median slope | land steeper than 0.6 | highest peak |
|---|---|---|---|
| A, 100 km | 0.1817 | 11.89% | 7 284 m |
| B, 100 km | 0.0538 | 0.92% | 2 265 m |
| **C, 100 km (chosen)** | **0.0994** | **3.76%** | **4 119 m** |
| D, 100 km | 0.1793 | 14.19% | 6 455 m |
| main, 320 km | 0.0535 | 2.01% | 7 284 m |
