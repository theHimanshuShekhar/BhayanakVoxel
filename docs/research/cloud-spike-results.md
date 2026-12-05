# Cloud cost spike (#323): results

SPIKE, throwaway: the code on `spike/clouds-323` never merges. Its job is the numbers below, for the
owner's decision on #324 and the approach of #322. Everything here was measured on the dev box's
**llvmpipe** (a software Vulkan device: its millisecond figures are not a GPU's and only compare
configurations with each other, and counts are exact). The **4090 columns are empty**: they are filled
from the PR's `client-windows` artifact with the commands at the end.

## What was built (behind `--clouds <off|a|b>`; off changes nothing, no golden changes)

- `crates/render/src/shaders/clouds.wgsl`, `crates/render/src/clouds.rs`: procedural Nubis-style density
  (height profile per kind, a 2D weather/cover field with a synoptic modulation, tileable 3D noise
  erosion; low stylised layers, #319): regime A is cumulus 0.6 to 1.8 km, cover 0.42; regime B is a
  stratocumulus deck 0.45 to 1.1 km (cover 0.72) under cirrus at 5 km. Extinction 0.02 per metre.
- Primary: a compute pass between shade and post at quarter or half resolution (Bayer-jittered pixel in
  each block, so a still camera integrates all of them), marching from the camera to the G-buffer hit
  distance or to infinity for sky; `L = L_cloud + T_cloud * L_surface`; its own history (3x3 clamp,
  depth-mismatch rejection) and a depth-aware 2x2 upsample; haze applied once, at the transmittance-
  weighted front depth. It reads textures and the G-buffer only, so it runs on the hardware-RT and the
  compute backend alike. The denoiser never sees it (it is composited after shade).
- Light: Wrenninge multi-octave single scatter (a 0.45, b 0.62, c 0.5; 1 to 4 octaves), a light march of
  up to 8 steps, sky ambient from the atmosphere tables, dimmer at the base, brighter on the tops.
- Density grid cache (one level, 192x192x64 rgba16f, 16 m cells, rebuilt on a move over 512 m or every
  240 frames); Beer shadow map (one cascade, 1024^2, +-6 km, refreshed on a move over 400 m, a light
  change or every 30 frames) multiplying the terrain's sun weights, plus a crude dimming of sky light.
  Both report their refresh cost apart from the frame's.
- Reference: delta tracking along the camera's layer segments with the layer's majorant, ratio tracking
  toward the key light per octave (`prod(1 - a_k sigma / sigma_bar)`), haze at the collision depth,
  the cloud and surface estimators independent (unbiased); null-collision and ratio-step counters;
  FLIP at 1/4/16/64 samples against a truth with and without clouds (the "without" row is the surface's
  own noise floor); the cost of ratio-tracked bounce rays (4 cosine rays per terrain hit) through low
  cloud.
- Orbit and Zoom as one path (2.3 planet radii down to a 1.7 m eye, radial): distance-growing steps
  (12 m + 0.016 x distance, never over 300 m), a column-integrated impostor beyond a distance, swept at
  0/8/16/32/64/128 km against a dense direct march (12 m steps, up to 128 samples) at six keyframes.

**Skipped, and why:** the *coarse majorant grid* for the Reference (the layer-wide majorant is used:
its cost is what the null-collision counts show, 15 to 40 null collisions per ray against 0.2 to 0.7
real ones, which is the number the grid would have to cut, but not the grid itself) and the *ungated
look-dev truth mode* (`CloudSettings::truth` exists but has no shader path): both were cut to finish the
Primary cost numbers and the 4090 artifact; neither changes what #324 has to decide. The grid cache is
one level only, as briefed.

## Method

`client bench --clouds a` builds each case on the real 320 km Planet through the look-dev tour's
finders (valley floor, greatest range at noon, 30 km over the continent, orbit), draws the same camera
for each configuration with the cloud pass on and off, 24 timed frames after 24 warm-up frames at
320x180 internal (640x360 out), and reads the pass times from the GPU timers. Counters come from a
32-word atomic buffer read back after four frames. FLIP is the bench's `convergence::score`. The truth
here is **512 samples** (256 at low-end) to bound the local time; the 4090 runs use the default 8,192.
The orbit path is shot at a fixed exposure and no bloom (the auto-exposure adapts over seconds and made
each configuration inherit its predecessor's exposure: the first orbit images were white for that
reason, not the clouds).

## Local numbers (llvmpipe, 320x180)

Cloud passes mean ms is the sum of `clouds`, `clouds_temporal`, `clouds_composite` and
`cloud_shadow_apply` per frame, with the amortised refresh of the grid and shadow map where they are on.

### full

| case | config | frame p99 ms | cloud passes mean ms | steps/ray mean (worst) | light samples/ray | density evals/ray | grid hit share | cloud px share | grid fill ms (rebuilds) | shadow fill ms (rebuilds) |
|---|---|---|---|---|---|---|---|---|---|---|
| broken | clouds off | 95.50 | 0 | | | | | | | |
| broken | half+grid+shadows | 240.10 | 17.86 | 25.1 (57) | 83.5 | 30.0 | 0.64 | 0.53 | 16.6 (1) | 127.5 (2) |
| broken | half+shadows | 225.50 | 20.73 | 25.1 (57) | 83.5 | 83.5 | 0.00 | 0.53 | – (0) | 135.5 (2) |
| broken | quarter+grid+shadows | 222.05 | 10.28 | 25.0 (56) | 83.4 | 30.0 | 0.64 | 0.53 | 54.6 (1) | 131.6 (2) |
| broken | quarter+shadows | 229.35 | 11.02 | 25.2 (56) | 83.9 | 83.9 | 0.00 | 0.53 | – (0) | 176.5 (2) |
| overcast | clouds off | 87.04 | 0 | | | | | | | |
| overcast | half+grid+shadows | 358.34 | 24.13 | 30.3 (55) | 53.2 | 45.2 | 0.15 | 0.51 | 13.4 (1) | 273.3 (2) |
| overcast | half+shadows | 377.32 | 24.30 | 30.4 (55) | 53.4 | 53.4 | 0.00 | 0.51 | – (0) | 291.3 (2) |
| overcast | quarter+grid+shadows | 419.87 | 17.77 | 30.4 (56) | 53.6 | 45.6 | 0.15 | 0.50 | 30.5 (1) | 417.8 (2) |
| overcast | quarter+shadows | 423.99 | 20.52 | 30.2 (55) | 52.3 | 52.3 | 0.00 | 0.51 | – (0) | 303.4 (2) |
| inside | clouds off | 90.63 | 0 | | | | | | | |
| inside | half+grid+shadows | 266.00 | 21.37 | 13.7 (31) | 82.3 | 0.0 | 1.00 | 1.00 | 21.7 (1) | 159.2 (2) |
| inside | half+shadows | 260.15 | 29.81 | 13.7 (32) | 82.4 | 82.4 | 0.00 | 1.00 | – (0) | 156.4 (2) |
| inside | quarter+grid+shadows | 278.08 | 12.15 | 13.9 (32) | 83.4 | 0.0 | 1.00 | 1.00 | 21.7 (1) | 180.7 (2) |
| inside | quarter+shadows | 258.89 | 13.61 | 13.9 (32) | 83.4 | 83.4 | 0.00 | 1.00 | – (0) | 175.3 (2) |
| peak | clouds off | 74.06 | 0 | | | | | | | |
| peak | half+grid+shadows | 230.68 | 19.00 | 25.3 (49) | 20.5 | 9.3 | 0.55 | 0.39 | 16.7 (1) | 131.5 (2) |
| peak | half+shadows | 223.22 | 19.15 | 25.3 (49) | 20.5 | 20.5 | 0.00 | 0.39 | – (0) | 132.8 (2) |
| peak | quarter+grid+shadows | 196.83 | 9.93 | 25.2 (49) | 20.5 | 9.1 | 0.56 | 0.39 | 13.4 (1) | 135.8 (2) |
| peak | quarter+shadows | 204.89 | 10.36 | 25.5 (50) | 20.6 | 20.6 | 0.00 | 0.39 | – (0) | 145.9 (2) |
| gap | clouds off | 91.93 | 0 | | | | | | | |
| gap | half+grid+shadows | 391.83 | 23.35 | 10.9 (21) | 29.9 | 29.9 | 0.00 | 0.64 | 18.3 (1) | 300.0 (2) |
| gap | half+shadows | 406.56 | 24.16 | 10.9 (21) | 29.9 | 29.9 | 0.00 | 0.64 | – (0) | 309.0 (2) |
| gap | quarter+grid+shadows | 397.41 | 16.76 | 10.9 (20) | 30.0 | 30.0 | 0.00 | 0.65 | 14.1 (1) | 339.6 (2) |
| gap | quarter+shadows | 387.30 | 16.94 | 10.8 (20) | 29.7 | 29.7 | 0.00 | 0.64 | – (0) | 311.9 (2) |

Reference (FLIP mean vs truth at 1/4/16/64 spp; clouds | clouds off):

| case | with clouds | clouds off | cloud ms/sample | null coll/ray | real coll/ray | ratio steps/shadow ray | bounce rays/hit | bounce ms | bounce ratio steps/ray |
|---|---|---|---|---|---|---|---|---|---|
| broken | 0.083 / 0.045 / 0.025 / 0.016 | 0.066 / 0.033 / 0.016 / 0.009 | 61.9 | 25.0 | 0.70 | 28.5 | 4 | 185.1 | 39.8 |
| overcast | 0.088 / 0.048 / 0.027 / 0.016 | 0.066 / 0.033 / 0.016 / 0.009 | 27.0 | 32.9 | 0.22 | 8.8 | 4 | 87.6 | 26.6 |
| inside | 0.022 / 0.018 / 0.013 / 0.008 | 0.065 / 0.033 / 0.017 / 0.010 | 50.1 | 0.5 | 1.00 | 26.7 | 4 | 122.1 | 35.7 |
| peak | 0.062 / 0.034 / 0.020 / 0.012 | 0.060 / 0.031 / 0.016 / 0.010 | 102.0 | 40.3 | 0.23 | 32.5 | 4 | 109.7 | 31.4 |
| gap | 0.067 / 0.038 / 0.022 / 0.014 | 0.062 / 0.033 / 0.017 / 0.010 | 37.3 | 16.4 | 0.34 | 9.5 | 4 | 88.3 | 18.7 |

Orbit/Zoom:

| config | path frame p99 ms | cloud ms mean | error at keyframes (mean abs vs dense) |
|---|---|---|---|
| dense-direct | 264.6 | 90.65 | [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] |
| half+grid+shadows | 288.4 | 105.21 | [0.0003, 0.0009, 0.0013, 0.0028, 0.0035, 0.0022] |
| half+shadows | 274.2 | 94.12 | [0.0003, 0.0009, 0.0013, 0.0028, 0.0035, 0.0023] |
| quarter+grid+shadows | 304.7 | 107.10 | [0.0003, 0.0008, 0.0012, 0.0027, 0.0034, 0.0022] |
| quarter+shadows | 269.8 | 88.99 | [0.0003, 0.0008, 0.0012, 0.0027, 0.0033, 0.0022] |
| quarter+shadows+impostor0km | 253.1 | 87.46 | [0.0003, 0.0008, 0.0013, 0.0028, 0.0035, 0.0023] |
| quarter+shadows+impostor128km | 210.2 | 74.66 | [0.0006, 0.0023, 0.0013, 0.0028, 0.0035, 0.0022] |
| quarter+shadows+impostor16km | 249.4 | 83.23 | [0.0007, 0.0021, 0.002, 0.0034, 0.0042, 0.0026] |
| quarter+shadows+impostor32km | 214.2 | 74.29 | [0.0006, 0.0022, 0.002, 0.0029, 0.0036, 0.0022] |
| quarter+shadows+impostor64km | 242.4 | 79.73 | [0.0007, 0.0021, 0.0016, 0.0029, 0.0035, 0.0023] |
| quarter+shadows+impostor8km | 294.1 | 90.11 | [0.0006, 0.0022, 0.002, 0.0034, 0.0043, 0.0027] |

### lowend

| case | config | frame p99 ms | cloud passes mean ms | steps/ray mean (worst) | light samples/ray | density evals/ray | grid hit share | cloud px share | grid fill ms (rebuilds) | shadow fill ms (rebuilds) |
|---|---|---|---|---|---|---|---|---|---|---|
| broken | clouds off | 151.37 | 0 | | | | | | | |
| broken | quarter | 170.27 | 4.69 | 16.2 (36) | 35.5 | 35.5 | 0.00 | 0.53 | – (0) | – (0) |
| overcast | clouds off | 175.08 | 0 | | | | | | | |
| overcast | quarter | 179.30 | 5.81 | 24.9 (39) | 25.9 | 25.9 | 0.00 | 0.50 | – (0) | – (0) |
| inside | clouds off | 157.67 | 0 | | | | | | | |
| inside | quarter | 196.11 | 6.57 | 9.1 (29) | 36.4 | 36.4 | 0.00 | 1.00 | – (0) | – (0) |
| peak | clouds off | 124.79 | 0 | | | | | | | |
| peak | quarter | 128.39 | 4.25 | 17.4 (45) | 9.5 | 9.5 | 0.00 | 0.41 | – (0) | – (0) |
| gap | clouds off | 257.96 | 0 | | | | | | | |
| gap | quarter | 212.88 | 6.55 | 10.8 (20) | 19.8 | 19.8 | 0.00 | 0.64 | – (0) | – (0) |

Reference (FLIP mean vs truth at 1/4/16/64 spp; clouds | clouds off):

| case | with clouds | clouds off | cloud ms/sample | null coll/ray | real coll/ray | ratio steps/shadow ray | bounce rays/hit | bounce ms | bounce ratio steps/ray |
|---|---|---|---|---|---|---|---|---|---|
| broken | 0.079 / 0.042 / 0.024 / 0.014 | 0.066 / 0.033 / 0.016 / 0.009 | 123.7 | 22.5 | 0.74 | 28.7 | 4 | 264.4 | 39.8 |
| overcast | 0.086 / 0.047 / 0.026 / 0.015 | 0.066 / 0.033 / 0.016 / 0.009 | 52.8 | 30.9 | 0.30 | 9.4 | 4 | 164.6 | 26.6 |
| inside | 0.013 / 0.008 / 0.005 / 0.003 | 0.065 / 0.033 / 0.017 / 0.010 | 79.9 | 0.5 | 1.00 | 26.7 | 4 | 214.1 | 35.7 |
| peak | 0.059 / 0.032 / 0.019 / 0.012 | 0.060 / 0.031 / 0.016 / 0.009 | 158.8 | 35.5 | 0.28 | 32.0 | 4 | 206.8 | 31.4 |
| gap | 0.060 / 0.034 / 0.020 / 0.012 | 0.062 / 0.033 / 0.017 / 0.010 | 80.5 | 15.4 | 0.40 | 9.2 | 4 | 157.6 | 18.7 |

Orbit/Zoom:

| config | path frame p99 ms | cloud ms mean | error at keyframes (mean abs vs dense) |
|---|---|---|---|
| dense-direct | 182.0 | 3.75 | [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] |
| quarter | 177.9 | 1.95 | [0.0003, 0.0008, 0.0012, 0.0027, 0.0034, 0.0022] |
| quarter+impostor0km | 171.5 | 2.19 | [0.0003, 0.0008, 0.0012, 0.0027, 0.0035, 0.0022] |
| quarter+impostor128km | 178.8 | 2.11 | [0.0007, 0.0022, 0.0013, 0.0028, 0.0035, 0.0023] |
| quarter+impostor16km | 241.9 | 4.23 | [0.0006, 0.0024, 0.0021, 0.0034, 0.0042, 0.0026] |
| quarter+impostor32km | 179.5 | 2.38 | [0.0007, 0.0022, 0.0021, 0.0029, 0.0036, 0.0023] |
| quarter+impostor64km | 210.3 | 2.52 | [0.0006, 0.0024, 0.0016, 0.0028, 0.0035, 0.0022] |
| quarter+impostor8km | 264.1 | 4.05 | [0.0007, 0.0022, 0.0021, 0.0034, 0.0044, 0.0028] |



## What the numbers say

- **Resolution:** half costs 1.4 to 2.2 times quarter's cloud pass here (with the grid and shadows on) (a software device does not
  scale like a GPU: the 4090 numbers decide), for 4x the rays. Quarter plus the history is what the
  frame can afford; look at the Primary images (`broken-quarter`, `broken-half` in the output folder)
  before choosing.
- **Grid cache:** without it the light march is the whole cost (84 density evaluations per ray in the
  broken case, 30 with the grid: a hit share of 0.64); the pass time falls 14% at half, 7% at quarter,
  and 28% inside a thick cloud (every sample a hit) and does nothing where the weather is sparse (gap,
  peak). One rebuild is 14 to 55 ms here, once per 240 frames or a 512 m move: amortised about 0.1 to
  0.2 ms. A modest, case-dependent win; it is the first thing to drop on the low-end floor.
- **The Beer shadow map is the expensive piece, not the march:** its fill is 130 to 420 ms here (the
  sum of a 1024^2 column integral through two layers) and lands in one frame on a move or a light change.
  It needs to be spread over frames or made incremental (a clipmap that scrolls), whatever the 4090's
  number is; it is the p99 spike in every frame-time column above.
- **Steps:** 25 steps per ray mean (worst 57) under broken cumulus, 30 under overcast, 11 in the gap
  (rays leave the thin deck early), 14 inside a cloud (T drops under 0.01 fast). Light samples per
  ray dominate: 84 in the broken case at 6 light steps.
- **History inside clouds:** valid on every pixel (no `new` after warm-up). Depth-mismatch rejection is
  17% of pixels inside a cloud (the front depth there is within metres and moves with the jitter) and
  4% under overcast, against under 1% under broken cumulus; the 3x3 clamp rejects 1% or less. So the
  history does not break inside clouds, but inside a cloud it is mostly the resolve's rejection that
  keeps it honest; #322 should reproject at the front depth (as built) and keep the clamp.
- **Reference:** the cloud estimator costs 27 to 102 ms per sample on llvmpipe next to 108 for the
  surface (the peak case is the worst: 40 null collisions per ray for 0.23 real ones, a majorant that is
  the layer's maximum over a thin patch of cloud). FLIP against the 512-sample truth is 0.083 at 1
  sample, 0.045 at 4, 0.025 at 16 and 0.016 at 64 with clouds; the surface alone is 0.066, 0.033,
  0.016, 0.009. So the clouds add a noise that converges at about the same 1/sqrt(n) rate as the
  surface's (it does converge) but at about 1.7x the surface's error at 64 samples; broken cumulus
  and overcast are worst, the opaque inside case is lower than the surface alone (it hides the noisy
  surface). The truth being 512 samples, the 64-sample figures are slightly flattered; the 4090's 8,192
  is the one to read. The null collisions would be cut by a coarse majorant grid (skipped here) in
  proportion to the empty fraction of each layer: most of the 25 to 40 per ray.
- **Bounce rays:** 4 cosine rays per terrain hit through low cloud cost 88 to 185 ms per frame here
  (18 to 40 ratio steps per ray) next to the camera pass's 27 to 102 ms per sample: expect the bounce to
  be affordable only in the Reference, or with one ray per hit and the grid.
- **Orbit and Zoom:** from orbit the aerial perspective takes the clouds almost entirely (the tour's
  orbit look is hazy): the error of any impostor distance against a dense march is at most 0.0045
  mean absolute (0.0003 at 2.3 radii, 0.003 to 0.004 near the ground), which is under what is visible,
  so **under this haze the fade can sit at 8 km** (error 0.002 to 0.004 against the dense march
  at every keyframe). Cost: in a run with the shadow map and grid off (256x144, quarter, no history) the
  dense march is 1.6 ms of cloud passes per frame against 0.8 to 0.9 ms for the distance-growing march
  with or without an impostor: the impostor does not cut the cost here (the growing steps are already
  4 to 7 per ray from space); what it buys is the far field being right when the march is capped. In the
  table above the orbit cloud time is dominated by the shadow map's refresh and says nothing about the
  impostor. The error's differences between fade distances are in the noise (jitter at a still camera)
  at this haze.
  A haze-free sweep (the clouds seen from orbit in clear air) was not run: say so if #324 needs it. One
  trap found: the impostor has to apply the haze at its own front depth (it was unhazed and showed as
  dark smudges against the hazy terrain). The steps are capped at 300 m so that a far march cannot
  saturate on one sample of a thin cloud.

## Trouble that changes #322's approach

1. The shadow map's fill, not the march, is the frame-time risk: plan an incremental or amortised
   scheme (scroll a clipmap, update a slice per frame) from the start.
2. The impostor beyond about 8 km, hazed at its own front depth, is enough: a long distance-growing
   march buys nothing from orbit under the game's haze; keep the direct march to a short range and
   cap the step.
3. Auto-exposure interacts with a bright cloud deck: the exposure adapts over seconds from orbit to the
   ground, so any comparison across configurations must fix it.
4. The Reference's cloud noise converges but is worse than the surface's at the same samples: the Reference's
   cloud FLIP (0.016 at 64 samples against a 512-sample truth) is to be read again against the
   8,192-sample truth on the 4090.

## The 4090 columns (to fill from the PR's `client-windows` artifact)

Run each as one `client.exe` command, once per profile (the default profile, and `--profile low-end`),
then read `clouds/report.json` and the pictures in `--out`:

```
client.exe bench --clouds a --cloud-cases broken   --cloud-reference --out clouds-broken
client.exe bench --clouds a --cloud-cases overcast --cloud-reference --out clouds-overcast
client.exe bench --clouds a --cloud-cases inside   --cloud-reference --out clouds-inside
client.exe bench --clouds a --cloud-cases peak     --cloud-reference --out clouds-peak
client.exe bench --clouds a --cloud-cases gap      --cloud-reference --out clouds-gap
client.exe bench --clouds a --cloud-cases orbit    --out clouds-orbit

client.exe bench --clouds a --profile low-end --cloud-cases broken   --cloud-reference --out clouds-low-broken
client.exe bench --clouds a --profile low-end --cloud-cases overcast --cloud-reference --out clouds-low-overcast
client.exe bench --clouds a --profile low-end --cloud-cases inside   --cloud-reference --out clouds-low-inside
client.exe bench --clouds a --profile low-end --cloud-cases peak     --cloud-reference --out clouds-low-peak
client.exe bench --clouds a --profile low-end --cloud-cases gap      --cloud-reference --out clouds-low-gap
client.exe bench --clouds a --profile low-end --cloud-cases orbit    --out clouds-low-orbit
```

Add `--size 1920x1080` for a full-size frame (the default is the bench's own), and `--cloud-frames 120`
(the default) for the p99. Each case sets its own regime (the gap is regime B), so `--clouds a` serves
all. `--cloud-impostor-km 8` runs the clouds with the
impostor on in the ground cases.

### Measured on the 4090 (2026-12-03, PR head 3789ac9, CI `client-windows` artifact, one run per profile)

Both clocks locked (2520 / 10501 MHz), live wallpaper stopped, GPU at 0% before. 2560x1440 output at the bench's own traced size. Truth for the Reference curve: 8,192 samples. `--profile low-end` on the 4090 caps threads, memory and ray queries but not the GPU's speed: its milliseconds are the floor's *work* on a 4090, not a GTX 1650's time (a 1650 has about 1/12 of the 4090's shader throughput, so read them as roughly 12 times longer there). Raw reports: `report.json` under the orchestrator's bench output, `spike-clouds-323-3789ac9-clouds-{full,lowend}`.

**Primary view, default profile:**

| case | frame p99 ms, clouds off | config | cloud passes ms mean (p99) | frame p99 ms | steps/ray mean (worst) | grid hit share | grid gain | shadow fill ms, max | depth-rejected history px |
|---|---|---|---|---|---|---|---|---|---|
| broken | 3.16 | quarter+grid+shadows | 0.227 (0.422) | 3.46 | 25.1 (57) | 0.64 | 23% | 0.20 | 271 |
| broken | 3.16 | quarter+shadows | 0.296 (0.492) | 3.55 | 25.1 (57) | 0.00 |  | 0.21 | 535 |
| broken | 3.16 | half+grid+shadows | 0.405 (0.605) | 3.63 | 25.1 (57) | 0.64 | 23% | 0.20 | 1414 |
| broken | 3.16 | half+shadows | 0.524 (0.718) | 3.81 | 25.1 (57) | 0.00 |  | 0.20 | 1265 |
| overcast | 3.12 | quarter+grid+shadows | 0.291 (0.715) | 3.73 | 30.4 (57) | 0.15 | -2% | 0.44 | 1926 |
| overcast | 3.12 | quarter+shadows | 0.287 (0.706) | 3.74 | 30.3 (55) | 0.00 |  | 0.44 | 1756 |
| overcast | 3.12 | half+grid+shadows | 0.480 (0.908) | 3.91 | 30.4 (57) | 0.15 | 3% | 0.44 | 5345 |
| overcast | 3.12 | half+shadows | 0.495 (0.914) | 3.89 | 30.4 (57) | 0.00 |  | 0.44 | 5508 |
| inside | 2.29 | quarter+grid+shadows | 0.151 (0.323) | 2.60 | 13.8 (38) | 1.00 | 30% | 0.18 | 9632 |
| inside | 2.29 | quarter+shadows | 0.215 (0.387) | 2.68 | 13.8 (38) | 0.00 |  | 0.18 | 9967 |
| inside | 2.29 | half+grid+shadows | 0.261 (0.433) | 2.68 | 13.8 (38) | 1.00 | 41% | 0.18 | 39730 |
| inside | 2.29 | half+shadows | 0.440 (0.616) | 2.84 | 13.8 (38) | 0.00 |  | 0.18 | 41085 |
| peak | 2.24 | quarter+grid+shadows | 0.227 (0.408) | 2.65 | 24.9 (49) | 0.54 | 8% | 0.18 | 1691 |
| peak | 2.24 | quarter+shadows | 0.247 (0.429) | 2.65 | 24.9 (49) | 0.00 |  | 0.19 | 2057 |
| peak | 2.24 | half+grid+shadows | 0.448 (0.617) | 2.85 | 24.9 (50) | 0.54 | 8% | 0.19 | 7303 |
| peak | 2.24 | half+shadows | 0.485 (0.667) | 2.91 | 24.9 (50) | 0.00 |  | 0.19 | 7022 |
| gap | 2.13 | quarter+grid+shadows | 0.209 (0.585) | 2.70 | 10.9 (21) | 0.00 | 0% | 0.39 | 1132 |
| gap | 2.13 | quarter+shadows | 0.209 (0.586) | 2.73 | 10.9 (21) | 0.00 |  | 0.39 | 1766 |
| gap | 2.13 | half+grid+shadows | 0.446 (0.822) | 2.93 | 10.9 (22) | 0.00 | -0% | 0.39 | 5614 |
| gap | 2.13 | half+shadows | 0.446 (0.820) | 2.95 | 10.9 (22) | 0.00 |  | 0.39 | 5163 |

**Reference, default profile** (FLIP mean against the 8,192-sample truth at 1 / 4 / 16 / 64 samples):

| case | with clouds | clouds off | FLIP p99 at 64, clouds | cloud ms/sample | surface ms/sample | null coll/ray | real coll/ray | worst collisions | bounce ms (4 rays/hit) | bounce ratio steps/ray |
|---|---|---|---|---|---|---|---|---|---|---|
| broken | 0.0826 / 0.0451 / 0.0263 / 0.0168 | 0.0669 / 0.0326 / 0.0166 / 0.0096 | 0.052 | 2.27 | 8.92 | 25.5 | 0.69 | 207 | 7.46 | 40.0 |
| overcast | 0.0881 / 0.0478 / 0.0273 / 0.0170 | 0.0669 / 0.0326 / 0.0166 / 0.0096 | 0.055 | 1.35 | 8.17 | 32.9 | 0.22 | 138 | 6.52 | 26.7 |
| inside | 0.0237 / 0.0195 / 0.0148 / 0.0103 | 0.0638 / 0.0323 / 0.0172 / 0.0103 | 0.033 | 1.82 | 6.88 | 0.5 | 1.00 | 74 | 9.16 | 35.9 |
| peak | 0.0615 / 0.0337 / 0.0201 / 0.0132 | 0.0618 / 0.0310 / 0.0161 / 0.0096 | 0.051 | 3.45 | 7.44 | 40.7 | 0.22 | 793 | 5.64 | 31.6 |
| gap | 0.0664 / 0.0371 / 0.0221 / 0.0143 | 0.0600 / 0.0316 / 0.0172 / 0.0103 | 0.062 | 1.45 | 6.59 | 16.6 | 0.34 | 95 | 5.85 | 19.0 |

**Orbit and a full Zoom descent, default profile** (error: mean absolute against the dense direct march at the six keyframes; the report calls it `mean_abs_error_vs_no_impostor_at_keyframes`):

| config | cloud passes ms mean (p99) | path frame p99 ms | error at keyframes |
|---|---|---|---|
| dense-direct | 0.441 (0.858) | 3.05 | [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] |
| half+grid+shadows | 0.251 (0.464) | 2.87 | [0.0003, 0.0008, 0.0011, 0.0026, 0.0031, 0.001] |
| half+shadows | 0.236 (0.428) | 4.99 | [0.0003, 0.0008, 0.0011, 0.0026, 0.0031, 0.001] |
| quarter+grid+shadows | 0.208 (0.369) | 2.96 | [0.0003, 0.0008, 0.0011, 0.0025, 0.0031, 0.001] |
| quarter+shadows | 0.194 (0.347) | 2.96 | [0.0003, 0.0008, 0.0011, 0.0025, 0.0031, 0.001] |
| quarter+shadows+impostor0km | 0.194 (0.345) | 2.79 | [0.0003, 0.0008, 0.0011, 0.0025, 0.0031, 0.001] |
| quarter+shadows+impostor128km | 0.172 (0.335) | 2.90 | [0.0006, 0.0018, 0.0012, 0.0026, 0.0031, 0.001] |
| quarter+shadows+impostor16km | 0.135 (0.268) | 2.74 | [0.0006, 0.0017, 0.0018, 0.0031, 0.0037, 0.0013] |
| quarter+shadows+impostor32km | 0.151 (0.291) | 2.85 | [0.0006, 0.0018, 0.0018, 0.0027, 0.0032, 0.001] |
| quarter+shadows+impostor64km | 0.155 (0.304) | 2.79 | [0.0006, 0.0017, 0.0013, 0.0026, 0.0031, 0.001] |
| quarter+shadows+impostor8km | 0.128 (0.259) | 2.80 | [0.0006, 0.0018, 0.0018, 0.0032, 0.0039, 0.0014] |

**Orbit and a full Zoom descent, low-end profile** (error: mean absolute against the dense direct march at the six keyframes; the report calls it `mean_abs_error_vs_no_impostor_at_keyframes`):

| config | cloud passes ms mean (p99) | path frame p99 ms | error at keyframes |
|---|---|---|---|
| dense-direct | 0.286 (0.553) | 3.02 | [0.0, 0.0, 0.0, 0.0, 0.0, 0.0] |
| quarter | 0.089 (0.123) | 2.85 | [0.0003, 0.0008, 0.0011, 0.0025, 0.0031, 0.001] |
| quarter+impostor0km | 0.089 (0.127) | 2.81 | [0.0003, 0.0008, 0.0011, 0.0025, 0.0031, 0.001] |
| quarter+impostor128km | 0.071 (0.116) | 2.90 | [0.0006, 0.0018, 0.0012, 0.0025, 0.0031, 0.001] |
| quarter+impostor16km | 0.040 (0.055) | 2.85 | [0.0006, 0.0018, 0.0019, 0.0031, 0.0038, 0.0014] |
| quarter+impostor32km | 0.053 (0.082) | 2.90 | [0.0006, 0.0018, 0.0019, 0.0027, 0.0032, 0.001] |
| quarter+impostor64km | 0.057 (0.093) | 2.91 | [0.0006, 0.0018, 0.0013, 0.0026, 0.0031, 0.001] |
| quarter+impostor8km | 0.036 (0.047) | 3.11 | [0.0006, 0.0018, 0.0019, 0.0032, 0.0039, 0.0015] |

**Primary view and Reference, low-end profile** (quarter, one octave, no grid, no shadow map):

| case | frame p99 ms, clouds off | cloud passes ms mean (p99) | frame p99 ms | steps/ray mean (worst) | Reference FLIP 1/4/16/64 |
|---|---|---|---|---|---|
| broken | 3.11 | 0.149 (0.152) | 3.35 | 16.1 (37) | 0.0788 / 0.0434 / 0.0255 / 0.0161 |
| overcast | 3.19 | 0.181 (0.187) | 3.35 | 24.9 (40) | 0.0854 / 0.0467 / 0.0271 / 0.0171 |
| inside | 2.28 | 0.142 (0.145) | 2.45 | 9.2 (30) | 0.0166 / 0.0106 / 0.0067 / 0.0038 |
| peak | 2.25 | 0.133 (0.138) | 2.40 | 17.1 (48) | 0.0604 / 0.0331 / 0.0199 / 0.0133 |
| gap | 2.12 | 0.173 (0.178) | 2.31 | 10.9 (21) | 0.0602 / 0.0339 / 0.0207 / 0.0137 |

### What the 4090 says

- **The clouds are cheap on the 4090.** The cloud passes cost 0.15 to 0.29 ms mean at quarter resolution with the grid (p99 at most 0.72 ms, under overcast), and 0.26 to 0.48 ms at half. The frame's p99 rises by 0.3 to 0.6 ms at quarter and 0.4 to 0.8 ms at half. The llvmpipe numbers above exaggerated everything by about two orders of magnitude.
- **The shadow map's fill is not a frame-time risk on a GPU.** Its worst fill is 0.44 ms, under overcast and in the gap, against llvmpipe's 130 to 420 ms. A scrolling or spread fill is still worth having for the low end, where a 1650 makes that about 5 ms in one frame, but it doesn't have to be in the first build.
- **The grid cache pays where clouds are dense, and only there.** It saves 23% under broken cumulus and 30 to 41% inside a cloud, and does nothing in the gap or under overcast (8% around the peak). Its rebuild is under 0.04 ms. Keep it as a quality and cost option, one level, sized by the machine.
- **Half against quarter costs 1.7 to 2.1 times the cloud pass.** The history rejects far more pixels at half inside a cloud (39,730 against 9,632; four times the pixels), so quarter plus the history is not losing much there.
- **The Reference with clouds converges.** At 64 samples its FLIP is 0.013 to 0.017 against the surface alone's 0.0096 to 0.0103, which is 1.4 to 1.75 times, at the same rate. Inside a cloud it equals the surface's. p99 at 64 samples is 0.033 to 0.062. The cloud estimator adds 1.3 to 3.5 ms a sample to the surface's 6.6 to 8.9, which is 15 to 46%.
- **A majorant grid is worth building.** There are 16 to 41 null collisions per camera ray against 0.2 to 0.7 real ones, worst 793 in one ray around the peak, whose thin cloud sits under a layer-wide majorant. It is most of the Reference's cloud cost.
- **Bounce rays through low cloud are affordable in the Reference.** Four rays per hit cost 5.6 to 9.2 ms, so the one ray per hit the Reference uses would be about 1.4 to 2.3 ms a sample. Ratio tracking on bounces, as #322 chose, stays; the ledger-row fallback isn't needed.
- **The orbit impostor can take over at 8 to 16 km.** Every distance from 8 km stays within 0.004 mean absolute of the dense march, and the impostor cuts the cloud pass by 34% on the default profile (0.194 to 0.128 ms at 8 km) and 60% on the low-end (0.089 to 0.036 ms).
- **The low-end floor holds.** Quarter, one octave, no grid and no shadow map cost 0.13 to 0.18 ms of cloud passes on the 4090, about 1.6 to 2.2 ms on a GTX 1650 at the same resolution if it scales with shader throughput. That is an estimate, not a measurement.
- **The look is not the board's yet.** The 4090's pictures (`broken-on.png`, `peak-on.png`) show brownish, murky cloud, and broken cumulus reads as overcast: the haze and the ambient term flatten it. The board (#319) is pastel and bright. This is a tuning job for the build, judged against the board in the look-dev tour, and it doesn't change any cost above.
- **Two report quirks.** The ground cases report `camera_alt_above_ground_m` as −8 m (the probe reads a coarser ground column than the one drawn; the pictures are from above the ground), and the orbit error field is named "vs no impostor" when it is against the dense march.
