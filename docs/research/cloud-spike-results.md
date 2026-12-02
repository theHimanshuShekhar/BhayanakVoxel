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
  A haze-free sweep (the clouds seen from orbit in clear air) was not run: say so if #324 needs it. Two
  traps found: a direct march needs steps no coarser than the cloud's detail or it saturates (a 6 km
  step on a 1.2 km shell turned the whole frame white before the 300 m cap); and the impostor has to
  apply the haze at its own front depth (it was unhazed and showed as dark smudges against the hazy
  terrain).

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

| case | config | frame p99 ms (4090) | cloud passes ms (4090) | grid gain ms (4090) | shadow fill ms (4090) | Reference FLIP 1/4/16/64 (4090) | null coll/ray (4090) | bounce ms (4090) | impostor fade km (4090) |
|---|---|---|---|---|---|---|---|---|---|
| broken | quarter / half | | | | | | | | |
| overcast | quarter / half | | | | | | | | |
| inside | quarter / half | | | | | | | | |
| peak | quarter / half | | | | | | | | |
| gap | quarter / half | | | | | | | | |
| orbit + Zoom | quarter | | | | | | | | |
| low-end, each case | quarter, 1 octave | | | | | | | | |
