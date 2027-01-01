# Denoisers of today that run on every card (2027-01-01, #815)

The question: what do the best real-time denoisers do that ours does not, and which of those
steps would fix our grain, blotches, ghosting and lag? Learned denoisers are in #816.

A **denoiser** turns a few random light samples per pixel into a smooth picture. Its **history**
is the light it kept from earlier frames.

## Short answer

- We are missing no single big algorithm. We are missing the **safety parts** around the
  average: a short second history, a repair pass for newly seen pixels, a firefly limit, a test
  for changed light, and movement data for objects.
- Two faults are our own, not missing features (our reading of `denoise.wgsl` and `gi.wgsl`):
  - We store the **unfiltered** average as history. SVGF stores the result of its first filter
    pass instead, to steady the picture.
  - We copy 1 bounce sample over each 2×2 block **before** denoising. The denoiser then treats
    copies as separate samples, so it underestimates the noise. This is a likely cause of
    blotches (not tested).
- **NRD** (NVIDIA's denoiser library) should give us ideas, not code. Its licence does not let
  us translate its shaders, and it is a C++ library that wgpu cannot call directly.
- **Voxels** give us one thing others pay for: our radiance cache already keeps light **per
  face** in world space. It can fill newly seen pixels and survive camera movement.
- Directional light data (SH) and ReSTIR-aware denoising should wait. Neither fixes a fault we
  have now.

## Ranked shortlist

Ranked by expected gain for the work. The order and the gains are our estimate. No entry is
measured in our renderer. Time every trial on the 4090 and on a built-in GPU.

| # | Step | Fixes | Smallest trial (one line) |
|---|---|---|---|
| 1 | Feed the first filter pass back into history | grain, boil | Copy the output of à-trous pass 1 into the history and compare the three scores. |
| 2 | Tell real samples from copies | blotches | Give interpolated pixels zero weight in the spread and a low weight in the average; compare with today. |
| 3 | Fast history, with a clamp to it | lag, ghosting | Add one 6-frame average per signal and clamp the 32-frame one to its mean ± 2 spreads. |
| 4 | History fix for new pixels | blotches and grain after movement | Where history is under 4 frames, run one wide sparse blur before the à-trous passes. |
| 5 | Firefly limit | bright dots, blotches | Clamp each new sample to the brightness of its wider ring, without the centre 3×3. |
| 6 | Own history length for the sun; radius from blocker distance | sun ghosting, penumbra grain | Split the history count in two, capping the sun near 8; then try the radius. |
| 7 | Newly seen pixels read the face cache | blotches after movement (Voxels only) | Where history is under 4 frames, mix in the radiance cache value of the pixel's own face. |
| 8 | Changed-light test (gradients) | lag from lamps, Edits, sun, swaying shadows | Re-trace 1 pixel in 25 with last frame's random numbers; shorten history where light changed. |
| 9 | Movement data for objects | ghosting on moving things | Before the first moving thing: write each pixel's object movement and use it in denoiser and upscaler. |
| 10 | History keyed by face | loss of history under movement (Voxels only) | Log how many rejected pixels would find their face in a world table. |

Yardstick, not a step to ship: run **NRD ReBLUR** on our own frames once, to see how far good
filtering alone can go.

## What our denoiser does today

From `crates/render/src/shaders/denoise.wgsl` and `denoise.rs`:

- Two signals at traced resolution, without surface colour: bounce light and sun shadow.
- History is found by camera movement only. It is rejected by plane distance and normal.
- The history count drops when history is over 2 spreads from the 3×3 neighbourhood. One count
  serves both signals.
- History is clamped at 3 spreads, and the spread includes the history's own noise. This is a
  very loose clamp (our reading).
- At most 32 frames (4 for a short time after an Edit or a new sun).
- 4 à-trous passes (a 5×5 blur repeated with growing gaps), steps 1, 2, 4, 8.
- The history stored is the temporal average, not a filtered one.

Memory, our calculation from the texture formats in `denoise.rs`: 128 bytes per traced pixel,
about 118 MB at 1280×720. Time: 0.29 ms mean on the 4090 (bench flight, 2026-12-30).

Two limits sit outside the denoiser. The **radiance cache** is itself a slow average, so a
denoiser fix cannot remove its lag. The **upscaler** adds up to 16 more frames of history.

## Comparison

"4080" figures are NVIDIA's, on an RTX 4080 at 1440p, for **diffuse and specular together**
([NRD README](https://github.com/NVIDIA-RTX/NRD#readme), v4.18.1). Times marked "est." are our
estimate for our frame on a 4090. No built-in GPU times exist for any entry.

| Step | Source | GPU time | Memory | Extra input | Moving things | Suits Voxels |
|---|---|---|---|---|---|---|
| Filtered feedback | SVGF | est. ~0 | none | none | no change | yes |
| Real vs copied samples | our code; NRD guidance | est. ~0 | 0 to 1 byte/pixel | which pixel was traced | no change | n/a |
| Fast history | ReBLUR, ReLAX | est. +0.03 ms | est. +8 to 16 bytes/pixel | none | helps; no movement data needed | yes |
| History fix | ReBLUR, ReLAX | est. +0.05 ms | none or 1 buffer | none | helps behind movers | yes, faces are flat |
| Firefly limit | NRD | est. +0.02 ms | none | none | no change | yes |
| Blocker distance | SIGMA | NRD's whole SIGMA: 0.40 ms (4080) | 1 value/pixel | shadow-ray hit distance | short history suits leaves | yes |
| Face cache fill | our cache; SHARC | est. +0.02 ms | none (cache exists) | face of each pixel | cache must follow the object | only Voxels |
| Gradients | A-SVGF, NRD | A-SVGF: under 1 ms at 1080p, Titan Xp; est. +0.1 ms for us | small | last frame's random numbers | needed: sees shadows that move | yes |
| Movement data | every source | est. ~0.05 ms | 4 to 8 bytes/pixel | movement per object | required | yes |
| Face-keyed history | SHARC | not known | SHARC: 40 bytes per entry | voxel and face | key in the object's own space | only Voxels |
| SH direction | NRD, Q2RTX | ReBLUR 2.55 → 3.40 ms (4080) | ReBLUR diffuse 135 → 195 MB at 1440p | direction of each ray | no change | weak on flat faces |
| NRD as library | NRD | ReBLUR 2.55, ReLAX 3.25 ms (4080) | ReBLUR diffuse only: 135 MB at 1440p | listed below | needs movement data | yes |

## Details

### 1. Filtered feedback

SVGF keeps the output of its **first** wavelet pass as the history for the next frame. The
authors "empirically found" this the best balance of steadiness against blur
([SVGF paper](https://cg.ivd.kit.edu/publications/2017/svgf/svgf_preprint.pdf), section 4.3).
They also use 5 passes (65×65 pixels); we use 4. SVGF cost 4.4 ms at 1280×720 and 10.2 ms at
1920×1080 on a Titan X (Pascal), so ours is far cheaper. The risk is softer detail, so the
lost-texture score decides.

### 2. Real samples and copies

`gi_reconstruct` fills 3 of each 2×2 pixels from neighbouring traced pixels. The denoiser never
learns which were traced. Copies look alike, so the 3×3 spread looks small.

NRD's own advice for quarter-rate tracing is against picking a different pixel of the block
each frame, as we do. It "bumps entropy of non-noisy inputs, leading to more disocclusions"
([NRD README, best practices](https://github.com/NVIDIA-RTX/NRD#readme)). NRD prefers a fixed
pixel and upsampling **after** denoising. A second trial is therefore: denoise at half the
traced size, then upsample. Our near-camera extra rays make that harder.

### 3. Fast history and anti-lag

A **fast history** is a second average over only a few frames. **Anti-lag** shortens the long
history when it disagrees with current light.

- NRD calls fast history the way to "minimize lags in the main history"
  ([README](https://github.com/NVIDIA-RTX/NRD#readme)).
- Defaults in [NRDSettings.h](https://github.com/NVIDIA-RTX/NRD/blob/master/Include/NRDSettings.h):
  ReBLUR keeps 30 frames, fast 6, and clamps slow to fast at 2 spreads. ReLAX keeps 30 and 6.
  SIGMA (shadows only) keeps at most 7.
- NRD says to set history length by **time**, not frames: seconds × frames per second. Our 32
  frames mean a different time on each machine.
- NRD also warns not to rely on anti-lag alone, and to tune it carefully.

### 4 and 5. History fix and firefly limit

**History fix** fills young pixels from a wide sparse blur that shrinks as history grows.
ReBLUR does it in its first 3 frames with a 14-pixel stride. Its anti-firefly step judges a
pixel against a wide ring without the centre 3×3
([REBLUR_HistoryFix](https://github.com/NVIDIA-RTX/NRD/tree/master/Shaders)). A **firefly** is
one very bright sample. [GI-1.0](https://arxiv.org/pdf/2310.19855) (section 2.4.3) likewise
sets its blur radius from the number of frames a pixel has.

Both work for leaves and creatures: they need no history.

### 6. The sun signal

**SIGMA** is NRD's shadow denoiser. It needs the distance to the blocker, computes the
**penumbra** (soft shadow edge) width from it, and blurs by that width. It skips 16×16 tiles
that are fully lit or fully dark
([shaders](https://github.com/NVIDIA-RTX/NRD/tree/master/Shaders)). It cost 0.40 ms on the
4080. NRD says its ray must not stop at the first hit found, or the distance is wrong.

Our `shadows` pass keeps only a lit/unlit weight. Our sun is small (0.03 rad), so the gain may
be small (our estimate). AMD's
[FidelityFX shadow denoiser](https://gpuopen.com/manuals/fidelityfx_sdk/fidelityfx_sdk-page_techniques_denoiser/)
(MIT licence) is another model: binary disocclusion mask, clamp at ±0.5 spread over 17×17,
3 à-trous passes. Its page gives no timings.

### 7 and 10. Steps that only Voxels allow

**Per-face filtering** means averaging light per voxel face in world space, not per pixel.

- We already do this for later bounces. `cache.wgsl` keys cells by cube, face and wall split.
  Near the camera a cell is 8 Voxels (40 cm) wide.
- NVIDIA's [SHARC](https://github.com/NVIDIA-RTX/SHARC) is the same idea for any scene: a
  world hash of position, level and coarse normal, 8 + 16 + 16 bytes per entry, 160 MiB for
  about 4 million entries ([integration guide](https://github.com/NVIDIA-RTX/SHARC/blob/main/docs/Integration.md)).
  It has a faster "responsive" mode for changing lights. Same NVIDIA licence as NRD.
- [NAADF](https://github.com/cg-tuwien/NAADF) (MIT, [paper](https://onlinelibrary.wiley.com/doi/10.1111/cgf.70413),
  2026) is a voxel path tracer. It keeps 32 past frames of samples and uses the exactness of
  voxel positions and normals. Its spatial filter mixes only pixels with the same coded
  surface and state (our reading of `renderDenoiseSplit.fx`).

Our estimates:

- A face ID as an **edge stop** adds little. Our plane and normal tests already separate flat
  faces almost as well.
- Showing one value per face as the **final** picture would look blocky and lose contact
  shading. Use faces for fill and history, not for the final filter.
- For trial 7, the cache value includes the face's own sun. We must rebuild the part without
  sun from the cache's "surfaces" and sky-share fields. The cache also varies with its own
  noise, and 40 cm is coarse.
- A 5 cm Voxel at 720 rows and 70° field of view covers more than 1 traced pixel up to about
  26 m. So near the camera, one face gathers many samples per frame.
- A falling tree needs keys in **its own** space, so its history moves with it. World-space
  keys would lose it every frame.

### 8. Changed-light test

**A-SVGF** re-shades a few of last frame's surface points with **the same random numbers**.
Any difference is then a real change in light, not noise. History is dropped there
([A-SVGF paper](https://cg.ivd.kit.edu/publications/2018/adaptive_temporal_filtering/adaptive_temporal_filtering.pdf)).

- 1 sample per 3×3 pixels; the gradient work costs under 1 ms and the whole temporal filter
  under 2 ms, at 1920×1080 on a Titan Xp.
- Its evidence: less lag and ghosting than SVGF, shown with a flickering area light.
- NRD asks for the same as a **history confidence** input. It calls it "essential", says 1/5 of
  the resolution each way is enough, and under 5% of frame time. It prefers blurring the
  gradients over averaging them in time ([README](https://github.com/NVIDIA-RTX/NRD#readme)).
- For moving things, A-SVGF moves last frame's points **forward**. Q2RTX maps each old object
  ID to the new one
  ([asvgf_gradient_reproject.comp](https://github.com/NVIDIA/Q2RTX/blob/master/src/refresh/vkpt/shader/asvgf_gradient_reproject.comp)).
  Q2RTX is GPL, so we may read it but not copy it.

`denoise.wgsl` says we skipped this because our random numbers include the frame number. We
can pass last frame's number to the re-trace, so this is not a real barrier (our estimate).
Extra rays: our bounce light already traces 1 pixel in 4, so 1 in 25 adds 16% more bounce
rays. The radiance cache needs the same signal, or it will lag where the denoiser no longer
does.

### 9. Moving things

Today both denoiser and upscaler assume a still world.

- **Swaying leaves:** our [wind note](vegetation-wind.md) gives the movement of a swaying hit
  from a formula. Write it per pixel. Shadows of leaves on still ground move without any object
  movement, so only fast history or gradients help there.
- **Creatures and falling trees:** store an object ID and its last transform; reproject with it.
- **Newly uncovered ground:** history fix (step 4) and the face cache (step 7).
- NRD needs the same data: movement vectors, in screen or world form
  ([README](https://github.com/NVIDIA-RTX/NRD#readme)).

### Directional data (SH)

**SH** (spherical harmonics) or **SG** stores where light comes from, not only how much.

- NRD calls it a "must-have" when it **outputs** below display resolution: the direction lets
  you rebuild detail against full-resolution normals, then add back the sub-pixel jitter
  ([README](https://github.com/NVIDIA-RTX/NRD#readme)). NRD's "SH" is really SG.
- [Q2RTX](https://github.com/NVIDIA/Q2RTX/blob/master/src/refresh/vkpt/shader/asvgf_temporal.comp)
  keeps its low-frequency light as SH.
- Our case: on a flat face all pixels share one normal, so there is little to rebuild. It could
  matter for smooth normals, leaves and glossy light. It raises memory and time. Wait.

### ReSTIR-aware denoising

**ReSTIR** reuses good light samples between pixels and frames. That makes neighbouring pixels
**correlated**, and a denoiser can read this as real detail.

- [ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/)
  (2026) says "artifacts get detected as signal". It lowers the history cap where many nearby
  pixels share one sample.
- [Compatibility-guided neighbour selection](https://dl.acm.org/doi/10.1145/3820024) (2026)
  also targets correlation (search summary only; we did not open it).

We do not use ReSTIR. If we add it for many lamps, choose the denoiser together with it.
Note the link to step 2: our copied samples are correlated too.

### Other work since 2024

- [FAST noise](https://arxiv.org/pdf/2310.15364) (EA, 2024,
  [code](https://github.com/electronicarts/fastnoise)) makes noise patterns to fit a chosen
  denoising filter, including a running average. Blue noise did not help us after the denoiser.
  A pattern fitted to our filter might, but we rank it low.
- [NRD](https://github.com/NVIDIA-RTX/NRD) still changes; we read its source of 2026-12-29.

### Can we use NRD itself?

**Licence** ([LICENSE.txt](https://github.com/NVIDIA-RTX/NRD/blob/master/LICENSE.txt), "NVIDIA
RTX SDKs License"). This is our reading, not legal advice.

- We may ship the library, in object code, inside an application. It must be credited and its
  terms passed on.
- We may modify only its **sample source code**. We may not copy or rewrite the rest, except as
  the licence allows. So we should **not translate NRD's shaders into WGSL**.
- Apps must stay fully interoperable with NVIDIA's cards. The rule that limits use to NVIDIA
  cards names DLSS and NGX, not NRD.
- It may not be combined so that it falls under an open source licence.
- So: take ideas from its documentation; do not paste or port its code.

**From wgpu** (our assessment, not tried):

- NRD makes no graphics calls. It returns a list of compute dispatches, and our code runs them.
  It ships SPIR-V (compiled shaders for Vulkan), DXIL and DXBC.
- We would need: C bindings to a C++ library; wgpu's
  [passthrough shaders](https://docs.rs/wgpu/latest/wgpu/struct.Device.html#method.create_shader_module_passthrough)
  (an unsafe optional feature, on Vulkan, DX12 and Metal); and matching bindings and formats.
- Inputs: movement vectors, normal and roughness (10-10-10-2 format recommended), view depth,
  hit distance for bounce light, blocker distance for SIGMA.
- Verdict: possible as a **throwaway yardstick** on Vulkan. Not a good thing to ship: a C++
  build, unsafe code, a second licence and no control over the shaders.

## What we could not find

- Any timing for one of these denoisers on a built-in GPU.
- NRD timings for diffuse light alone, or at our 1280×720.
- Timings for the FidelityFX denoisers on their documentation page.
- A 2024 to 2027 paper on non-learned denoising keyed on voxel faces. Our searches were short.
- We did not open: the ReBLUR chapter in Ray Tracing Gems II (we used NRD's current source), a
  ReLAX talk, the compatibility-guided ReSTIR paper, or the full NAADF paper.
- Whether wgpu's passthrough can hold NRD's binding layout without changes.

## Sources

- [NRD](https://github.com/NVIDIA-RTX/NRD), commit `11387af`, 2026-12-29: README,
  NRDSettings.h, REBLUR and SIGMA shaders, LICENSE.txt
- [SHARC](https://github.com/NVIDIA-RTX/SHARC), commit `4e21b58`
- [SVGF, HPG 2017](https://cg.ivd.kit.edu/publications/2017/svgf/svgf_preprint.pdf)
- [A-SVGF, 2018](https://cg.ivd.kit.edu/publications/2018/adaptive_temporal_filtering/adaptive_temporal_filtering.pdf)
- [Q2RTX](https://github.com/NVIDIA/Q2RTX)
- [GI-1.0](https://arxiv.org/pdf/2310.19855)
- [ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/)
- [FidelityFX Denoiser 1.3](https://gpuopen.com/manuals/fidelityfx_sdk/fidelityfx_sdk-page_techniques_denoiser/)
- [FAST noise](https://arxiv.org/pdf/2310.15364)
- [NAADF](https://github.com/cg-tuwien/NAADF)
- [wgpu Device docs](https://docs.rs/wgpu/latest/wgpu/struct.Device.html)
- Ours: [voxel-path-tracing.md](voxel-path-tracing.md),
  [grain-free-close-shots.md](grain-free-close-shots.md), [vegetation-wind.md](vegetation-wind.md),
  [look.md](../look.md), `crates/render/src/shaders/` (`denoise`, `gi`, `shade`, `cache`,
  `upscale`)
