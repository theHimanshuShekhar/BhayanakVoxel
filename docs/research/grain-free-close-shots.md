# Research: grain-free, crisp close shots in a real-time voxel path tracer

Ticket #468, part of the look map #462. Written 2026-12-21. Research only: this branch is never merged and changes no code.

**The question.** How does a real-time voxel path tracer get close shots with no visible grain, moving and Still, when crisp wins outright over exact in the Primary view (#462), the 4090 may spend more, the low end (4 threads, 4 GB VRAM, GTX 1650-class compute tracer, no ray queries) keeps today's settings as its floor, and the image must stay deterministic (ADR 0003)?

## TL;DR

1. **Most of our grain is a budget and design choice, not a missing algorithm.** Three facts about our own Primary explain it (section 1): the sun is 0.12 rad wide (25 times the real sun) and is sampled by 2 rays; the bounce light gets 1 ray per 16 output pixels per frame; the samples are spatially white, not blue.
2. **Rank 1, almost free: shrink the sun cone for Primary and make the penumbra depend on occluder distance.** A smaller disc turns most shadow pixels from "noisy 0, 1/2 or 1" into a clean binary, and the soft edge becomes the short one the shaderpack references show. This is the only technique here that fixes the grain by removing the variance at its source.
3. **Rank 2, almost free: blue-noise-distributed Owen-scrambled Sobol (Heitz) in place of per-pixel hashed scrambles**, with a short repeating frame pattern for the shadow rays. Cheap, deterministic, and NRD's own docs recommend it for shadows and for use with upscalers.
4. **Rank 3, moderate: a near-field/far-field split for bounce light (kajiya's idea)**: more, short, full-resolution rays close to the camera, and the stable cache everywhere else. This is where the machine's ceiling is spent.
5. **Rank 4, moderate: tune the denoiser the way NRD documents it** (history confidence from a cheap gradient, longer history on strong machines, spatial radius that shrinks as history grows), and **Rank 5, cheap: RCAS-style sharpening after the upscaler plus a higher render scale on the 4090.**
6. **Not recommended now:** ReSTIR DI (one directional light, nothing to resample), ReSTIR GI (reservoir memory and cost, no ray queries on the floor machine), DLSS/FSR ray reconstruction (vendor-locked), linking NRD (C++ library, not wgpu).

## 1. Where our grain comes from (read from the code, 2026-12-21)

| Fact | Where | What it means for grain |
|---|---|---|
| Sun angular radius `0.12` rad, about 6.9 degrees, 25 times the real sun's | `crates/render/src/sun.rs` `DEFAULT_ANGULAR_RADIUS` | A shadow edge is as wide as 0.24 times the distance to the occluder: 24 cm (about 5 Voxels) for an occluder 1 m away. Wide penumbrae need many rays to look smooth. |
| 2 shadow rays per traced pixel, `DEFAULT_SHADOW_RAYS` | `tracer.rs` line 198 | With 2 stratified rays a penumbra pixel takes only the values 0, 1/2, 1 per frame: that is the grain, and it is as wide as the penumbra. |
| 1 bounce ray per 2 by 2 traced pixels, a different pixel each frame, at half render scale | `gi.wgsl` header | Per frame: 1 bounce ray for every 16 output pixels. With the denoiser's history of 32 frames that is about 2 bounce samples per output pixel at best, and fewer after any motion. The temporal average cannot get clean. |
| Samples are Owen-scrambled Sobol with a per-pixel hash seed | `sampling.wgsl`, `gi.wgsl` (`GI_SEED`) | The error is spatially white. Blue-noise-distributed error filters out much better (section 2). |
| Cache cells are 8 Voxels (40 cm) near the camera | `cache.wgsl` line 65 | Bounce light seen by the cache is blurred over 40 cm, 8 times the Voxel size. Stable, but it softens close shots. |
| À-trous: 4 iterations, plane tolerance 0.5 Voxels, history 32 | `denoise.rs`, `denoise.wgsl` | Edge-stopped and tight, which is good for crispness; it has nothing to work with when the input has about 2 samples per pixel. |
| TAAU: render scale 0.5, history 16, jitter period 16 | `upscale.rs`, `upscale.wgsl` | Equivalent to FSR 2's "Performance" ratio (2.0 per axis). The history clamp has slack 1.5, which lets residual noise through. |

The cache itself is deterministic: it is fed with commutative fixed-point integer atomic adds (`cache.wgsl` line 16).

Arithmetic for the second row, so it can be checked: render scale 0.5 gives 1 traced pixel per 4 output pixels; the lattice traces 1 of every 4 traced pixels; so 1 bounce ray per 16 output pixels per frame.

## 2. Sampling

### 2.1 Blue-noise-distributed error (Heitz et al.) and spatiotemporal blue noise (Wolfe et al.)

- **What it fixes.** Not the amount of noise but its shape. Heitz's sampler gives per-pixel Owen-scrambled Sobol sequences whose errors are blue noise in screen space, "implemented with a small texture and two xor operations" ([Heitz et al., "Distributing Monte Carlo Errors as a Blue Noise in Screen Space by Permuting Pixel Seeds Between Frames", HPG 2019 page](https://eheitzresearch.wordpress.com/762-2/)). Blue error is easier for a spatial filter to remove and is less visible to the eye. Wolfe et al. add blue spectra over time as well: "values at a pixel that are well distributed over time, converge rapidly for Monte Carlo integration, and are more stable under TAA" ([arXiv 2112.09629](https://arxiv.org/abs/2112.09629); SDK and textures: [NVIDIA-RTX/STBN](https://github.com/NVIDIA-RTX/STBN)).
- **What NRD says about it** ([NRD README, "Interaction with low discrepancy samplers"](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md)): NRD treats white noise as its baseline, but blue noise "can improve results by ensuring high-frequency error that is easier for spatial kernels to resolve", "may be helpful when NRD works in conjunction with upscalers (since they may amplify noise)", and is "a must" for SIGMA, its shadow denoiser (which "works best if the pattern has a limited number of animated frames (4-8) or it is static on the screen"). Best practices it lists: sequence length about equal to the history length (32 is "a solid baseline"), a tile of at least 64 by 64, and Heitz's Owen-scrambled Sobol preferred over STBN because "its memory usage doesn't depend on spp". It warns that static blobs can appear where sampling is very poor, and that under motion the screen-space grid "scans" the world.
- **Cost.** One small texture fetch and two xors per sample, on any machine. 4090 and floor: negligible (estimate; not measured).
- **wgpu/WGSL fit.** Plain: a tile texture or a storage buffer of ranking and scrambling tables, `u32` xor. No extensions.
- **Determinism.** Fully deterministic. The tables are constants, or a fixed-seed void-and-cluster run at startup (do this on one thread; the table is data). The pixel/frame permutation is a pure function of the pixel and the frame number, like our current hash.
- **Verdict.** Adopt Heitz's scheme for Primary's sun and GI sample dimensions (our `sampling.wgsl` already has Owen-scrambled Sobol, so the change is the per-pixel seed). Keep STBN as the alternative if the Heitz tile shows structure under TAAU. Primary only: the Reference keeps its own sequence (ADR 0005).

### 2.2 More rays near the camera

- **What it fixes.** Close shots are where grain is visible, and where rays are cheap (short DDA walks through few bricks). Adaptive sampling by distance spends the budget where the eye is. GI-1.0 does this with probes: it "spawns" screen probes sparsely and re-balances stochastically, then "adapt[s] the filtering heuristics based on depth to ensure temporally stable lighting at any distance" ([Boissé et al., GI-1.0, section 2.1](https://arxiv.org/html/2310.19855)); its target is as low as 1/4 sample per pixel.
- **Our fit.** Our lattice is fixed at 1 in 4. A distance-dependent lattice (1 in 1 inside a few metres, 1 in 4 beyond) is the same shader with a different dispatch mask. Whether the low-end floor keeps 1 in 4 everywhere is a machine-profile decision (`machine::profile()`), with the ceiling above it.
- **Cost.** Bounce ray count rises up to 4 times for the near pixels only. Not measured; the bench needs a per-pass number before any budget is set.
- **Determinism.** Fine: the mask is a function of pixel and depth.

### 2.3 ReSTIR DI and ReSTIR GI

- **ReSTIR DI** ([Bitterli et al., SIGGRAPH 2020](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/)) is about "millions of dynamic light sources". We have one directional sun, and an emitter list per cell. For the sun there is nothing to resample, the variance is in the visibility, not the light choice. It may help where a cell has many emitters (night, torches). Not a grain fix for daylight. Defer.
- **ReSTIR GI** ([Ouyang et al., HPG 2021](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing)): per the existing summary in [voxel-path-tracing.md](voxel-path-tracing.md) section 3, on an RTX 3080 at 1920 by 1050 the paper reports 3.2 to 4.2 ms for initial sampling plus 4.6 ms for reuse, and says it "may still be too high" for lower-end GPUs. Bevy Solari (wgpu, ray queries) reports for ReSTIR GI initial+temporal 0.33 to 2.75 ms and spatial+shade 0.44 to 0.60 ms at 1600 by 900 on an RTX 3080, with the whole frame (DI, GI, DLSS-RR) at 8.2 to 14.6 ms ([Solari write-up, 2025-09-20](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17/)). Solari relies on DLSS Ray Reconstruction (5.75 to 6.29 ms of that) and says a fallback denoiser is future work.
- **kajiya's experience** ([gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md)): ReSTIR GI is "fairly stable, but very laggy" unless sample validation is added; spatial reuse "erodes detail a bit" so it uses the biased flavour; "newly revealed areas can appear very noisy". All of this is in the same direction as our goal (stable, biased, welcome) but costs reservoir buffers per pixel and extra visibility work.
- **Fit.** wgpu: yes with ray queries (Solari does it), but the floor machine has none; on the compute tracer the visibility rays of spatial reuse are full traces. **Determinism:** spatial reuse is deterministic if neighbours are read from the previous pass's output (ping-pong), but it multiplies the places where an order could leak in.
- **Verdict.** Not now. Revisit only for a 4090-only tier after ranks 1 to 5, and only if a measured need remains.

## 3. Denoising

### 3.1 What the production denoisers do that ours does not (yet)

All from the [NRD README](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md) (v4.18.1, read 2026-12-21) unless noted.

| Idea | Source statement | Our status |
|---|---|---|
| **History confidence** from a cheap gradient, to cut lag while keeping long history | "essential to preserve the responsiveness of the denoised output"; "easy and fast to compute (less than 5% of the frame time)"; history length is multiplied toward the confidence | We have none; `denoise.wgsl` says A-SVGF's gradient needs the same random numbers twice, which our sampling does not give. NRD's confidence input does not need that: it is any per-pixel "how much did this pixel's lighting change" measure. |
| **Longer history when confidence is given** | "NRD history length can be bumped up to 60 frames relatively safely, if History Confidence is provided" | Our `MAX_HISTORY` is 32. |
| **Fast history** to hide lag in the long history | "maxAccumulatedFrameNum > maxFastAccumulatedFrameNum > historyFixFrameNum" | One history only. |
| **History fix / reconstruction** for disocclusions | A pass that fills new pixels from neighbours | We rely on the à-trous widening where the variance is high. kajiya admits "newly revealed areas can appear very noisy". |
| **Anti-firefly** | A clamp on single-pixel energy; "high-energy fireflies in the input signal should be avoided" | Not seen in our denoiser. |
| **Quarter-resolution tracing** | "use pixelPos / 2 as texture coordinates. Using a 'rotated grid' approach (when a pixel gets selected from 2x2 footprint one by one) is not recommended because it significantly bumps entropy of non-noisy inputs, leading to more disocclusions"; "Nearest Z upsampling works best" | We trace one pixel of 2 by 2, a different one each frame (`gi_lattice_offset`), reconstructed bilinearly. NRD advises against exactly this. Worth an A/B before anything else in the denoiser. |
| **Frame-rate-aware accumulation** | `maxAccumulatedFrameNum = accumulationPeriodInSeconds * FPS` | Fixed 32 frames. |
| **Spatial radius that shrinks with history** | REBLUR is "recurrent blur"; GI-1.0 "adapt[s] the filtering radius to the number of accumulated samples" (section 2.4.1) | Ours is variance-guided, which is similar in effect. |

- **Published cost** (RTX 4080, 1440p native, default settings): REBLUR diffuse+specular 2.55 ms, RELAX 3.25 ms, SIGMA shadow 0.40 ms. Our denoiser runs at the traced (half) resolution on two signals, so a quarter of the pixels of a 1440p output.
- **Vendor/fit.** NRD is an API-agnostic C++ library with HLSL shaders and an NRI integration layer; there is no wgpu path and we would need to link C++ and translate its resource model. Not recommended. **Port the ideas** (confidence, fast history, firefly clamp), which are small WGSL changes in `denoise.wgsl`.
- **Determinism.** Fine: all are pure functions of the previous and current textures, with ping-pong storage.

### 3.2 SVGF and A-SVGF (what we are built on)

[SVGF](https://research.nvidia.com/publication/2017-07_spatiotemporal-variance-guided-filtering-real-time-reconstruction-path-traced) (Schied et al., HPG 2017) and [A-SVGF](https://cg.ivd.kit.edu/publications/2018/adaptive_temporal_filtering/adaptive_temporal_filtering.pdf) (Schied, Peters, Dachsbacher, HPG 2018) are the base of our denoiser. I downloaded both PDFs but could not extract their text in this environment, so I rely on the published figures already cited in [voxel-path-tracing.md](voxel-path-tracing.md) section 4 (SVGF about 10 ms at 1080p on 2017 hardware; A-SVGF 2 ms at 1080p, with the gradient pipeline under 1 ms). **Not independently re-verified here.**

### 3.3 Avoiding both grain and smear

The pattern in NRD, kajiya and GI-1.0 is the same: **make the input clean enough that the filter can be tight.** kajiya "uses very little in terms of spatial filtering" and puts its effort into the sample (ReSTIR) and into a near-field split; GI-1.0 gets lighting stable by caching, not by blurring. Our small plane tolerance (0.5 Voxels) is already the right choice for crispness. So the lever is the input's variance (sections 2, 4, 5), not more blur.

## 4. Stable, biased light: caches and probes, with detail on top

| Technique | What it fixes | Published cost | Fit and determinism |
|---|---|---|---|
| **World-space radiance cache** (we have one) | Stable, noise-free later bounces | kajiya irradiance cache 0.55 ms (RX 6800 XT, 1080p) in [gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md); Solari's whole world cache about 0.15 ms on small scenes, 2.4 ms on Bistro ([Solari](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17/)) | Ours exists, with commutative integer atomics, so it is deterministic. kajiya notes its cache "is not temporally stable, and does not provide a spatially-smooth sampling method". |
| **Screen-space probes and radiance caching** (Lumen, GI-1.0) | Smooth per-pixel light from a sparse set of probes placed on the geometry, with a temporal filter and a world cache for later bounces | GI-1.0 total 1.9 to 3.4 ms at 1080p on RX 6900 XT / RTX 3080 including denoise ([Boissé et al.](https://arxiv.org/html/2310.19855)). Lumen: Epic's docs give "around 8 ms on next-generation consoles for global illumination and reflections at 1080p internal resolution" at the Epic level ([Lumen technical details](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine)). | A different pipeline from ours. It would replace `gi_trace`/`gi_reconstruct`. GI-1.0 uses a 8 by 8 octahedral atlas per probe, a hash-grid world cache, and SH for filtering; all compute, so wgpu-possible, but it is a rewrite, not a tweak. The SIGGRAPH 2021 and 2022 Lumen slides (Wright et al.) could not be fetched here, so Lumen details beyond Epic's docs are not verified. |
| **DDGI** (Majercik et al., JCGT 2019) | Cheap stable diffuse GI | "DDGI contributed 1 ms/frame" at 1080p on an RTX 2080 Ti, per the existing summary in [voxel-path-tracing.md](voxel-path-tracing.md) section 3 (primary page not reachable for me) | Blurry at probe resolution; weak for fine Voxel detail, and the close shot is exactly where it fails. Not for the Primary's close range. |
| **kajiya's near-field / far-field split** | Keeps micro-detail (corners, contact darkening) that spatial reuse and caches erode | Cheap: short rays only | See below. |

**kajiya's split** ([gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md)): "the diffuse resolve pass performs a near field - far field split": far hits come from reservoirs and the cache, near hits "from the raw ray data which is traced every frame", blended smoothly, with "nearness" decided by a screen-space metric ("for points near the camera, the near threshold is low; for points far from the camera, the near threshold is high"). Its validation frames "only trace very short rays for the near field". The observation behind it: "corners are not a major source of variance, and don't require all of the ReSTIR machinery".

**Why it fits us.** Our Voxel is 5 cm and our close-range cache cell is 40 cm. A short bounce ray (a metre or two) through a few bricks is cheap and exact for contact light and corners, and its variance is low because nearby surfaces are close to uniform. Beyond that distance, the cache's cell value is the stable, biased light we are welcome to use. It is the rank 3 item.

**Screen-space detail on top.** kajiya adds a short screen-space march between a pixel and a neighbour's hit "to regain micro-shadowing" (max 6 taps in a half-resolution depth buffer, "hugely approximate and lossy, but considerably cheaper than additional ray tracing"). In a Voxel world with exact short rays, the near-field split covers this and no screen-space march is needed.

## 5. Crisp sun shadows with a short soft edge from few rays

This is the heart of "crisp" in the shaderpack references, and the cheapest fix.

### 5.1 The geometry

A disc of angular radius `r` gives a penumbra of width about `2 * tan(r) * d` at an occluder `d` away. Taking `d` = distance from the shaded point to the occluder:

| `r` (rad) | Note | `d` = 0.5 m | `d` = 2 m | `d` = 10 m |
|---|---|---|---|---|
| 0.12 | ours today | 12 cm (2.4 Voxels) | 48 cm (10 Voxels) | 2.4 m |
| 0.03 | about 6 times the real sun | 3 cm (0.6 Voxel) | 12 cm (2.4 Voxels) | 60 cm |
| 0.0047 | the real sun (0.27 degrees, half-angle) | 0.5 cm | 1.9 cm | 9 cm |

(Arithmetic, not a measurement. The real-sun row uses the angular radius of 0.27 degrees, which `sun.rs` also quotes.) Close shots show contacts a metre or less away. At 0.12 the penumbra there is several Voxels wide and noisy; at 0.03 it is under a Voxel to a few Voxels and almost binary.

With `n` stratified rays a penumbra pixel takes `n+1` values per frame. The variance of a pixel's estimate falls with the penumbra's width in pixels, so **a narrower disc gives less noise for the same number of rays**, in the region where the eye looks.

### 5.2 Techniques

- **Smaller sun cone for Primary.** The change is one constant (`DEFAULT_ANGULAR_RADIUS`) and, since ADR 0005 has both views read the same disc, the Reference reads it too, so the two stay comparable and the FLIP gate is judged on the new disc, not worse. The existing [teardown research](inspiration-teardown-rt.md) already recorded this as option H ("a sharper sun option") and the "sharp, contact-hardening shadows" of the Teardown developers' new engine (2025 talk). It is decided with the look, not by this ticket. The gate in `AGENTS.md` ("Primary's FLIP at most 0.05 against the Reference") is about error, and the shared disc keeps that error about the same or lower.
- **Contact-hardening from the occluder distance.** NRD's SIGMA is built on it: it takes, per pixel, a penumbra radius from the shadow ray's hit distance (`SIGMA_FrontEnd_PackPenumbra`, NRD README shadow section) and filters the shadow with a kernel sized to it, so a shadow is sharp at the contact and softer further from the occluder. Our `trace()` already finds the hit; the distance is available at no extra ray. **Our use:** instead of a denoiser kernel, use it to scale the *cone* per ray: the first ray tells the occluder distance, and the cone for the second ray is `r_max` only where the occluder is far. The disc stays one physical disc (the Reference's), but we importance-limit the rays: the penumbra is only sampled where it is wider than a Voxel. Cost: none extra (the distance is a by-product of the trace).
- **Short denoised edge.** kajiya traces one ray per pixel to random points on the disc "(with blue noise)" and denoises with a "modified version of AMD's FidelityFX Shadow Denoiser" ([gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md)): 0.52 ms (RX 6800 XT, 1080p) for the sun shadows. NRD SIGMA: 0.40 ms (RTX 4080, 1440p). Both are for wide penumbrae. With a narrow disc, our existing temporal accumulation plus 4-8 frame blue-noise rotation is already near what SIGMA recommends.
- **Raster shadow maps** (what the shaderpack references use): not used here. A shadow map has a fixed texel size and needs bias; our Voxels are exact and we already trace. Not recommended.
- **Determinism.** The cone scale is a function of the first ray's hit, deterministic. The rays' sample points are our existing Sobol points, rotated by the frame number.
- **Floor machine.** Same shader; the ray count stays 2. The cone shrink lowers the noise without a cost, so the low end gains the most.

## 6. Upscaling and sharpening

- **Render scale vs quality.** FSR 2's named modes are Quality 1.5, Balanced 1.7, Performance 2.0, Ultra performance 3.0 per axis ([FSR 2 docs, scaling modes](https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/README.md)). Our 0.5 is the Performance ratio. The shaderpack references are sharp at native resolution; quality grows with the sample count per output pixel, which scales with the square of the scale. Going to 0.67 (Quality) takes the per-output-pixel ray count up 1.8 times and 1.0 takes it up 4 times, as arithmetic. The cost grows with the pixel count of the traced image: 4 times at scale 1.0, the 4090's budget to decide (the bench records it, per `AGENTS.md`). Floor: stays 0.5.
- **TAAU vs FSR 2/3-style reconstruction.** Our TAAU already has the parts FSR 2 lists (jitter, reprojection, history clamp, depth/plane tests since #399). FSR 2's open source is C++ and HLSL/GLSL, so it is portable by reading, not linkable from wgpu. FSR 3.1/4 and DLSS are vendor or hardware tied (see [voxel-path-tracing.md](voxel-path-tracing.md) section 5). Not recommended to replace TAAU. The exposed tuning point is the history clamp slack (`CLAMP_SLACK` 1.5): a tighter clamp rejects noise at the price of more shimmer; try it only after ranks 1 to 3 have lowered the input noise.
- **Sharpening (RCAS).** [FSR 2 docs](https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/README.md): "RCAS ... a 5-tap filter configured in a cross pattern", solves "for the maximum local sharpness possible before clipping", has "a built-in process to limit the sharpening of what it detects as possible noise", and "should run at presentation resolution". The docs also advise exposing "a sharpening slider". Cost: one cheap pass at output resolution. 4090 and floor: negligible (estimate). WGSL: a 5-tap pass, no extensions. Deterministic. Note it amplifies whatever grain is left, so it comes last, after ranks 1 to 4.
- **Mip/LOD bias with upscaling** (FSR 2 "Mipmap biasing"): not relevant, our colour is per Voxel.

## 7. What John Lin's engine and Teardown do

From our existing research, not re-fetched here:

- **John Lin (Crystal Islands, 2021):** a temporal-only denoiser, which Lin himself says is "lacking a spatial filter"; the dark descent shows fine grain ([inspiration-john-lin-crystal-islands.md](inspiration-john-lin-crystal-islands.md), line 93, inferred, medium confidence). We already have a spatial filter, but the lesson stands: a temporal-only path is grainy in dim areas, and no public source says what Lin did about it after 2021.
- **Teardown (new engine, 2025 talk):** "blue-noise stochastic sampling", separate spatiotemporal denoisers per channel with a spiral pattern, then TAA ([inspiration-teardown-rt.md](inspiration-teardown-rt.md) section on the shipped engine); for the new engine a comparison of Teardown's "soft, blurred shadows" against "sharp, contact-hardening shadows with bounce light under the chairs"; and in 2024 DLSS Ray Reconstruction, with the current choice not stated. The look target is close to the new engine's, and the two published choices that matter for us (blue noise, sharp shadows) are ranks 1 and 2 here.

## 8. Comparison

| Technique | Fixes | 4090 cost | Floor (compute, 1650-class) | wgpu/WGSL, no vendor ext. | Deterministic |
|---|---|---|---|---|---|
| Smaller sun cone | Shadow-edge grain at the source | none | none (it helps) | yes | yes |
| Occluder-distance cone scale | Contact-hard, soft far | none (free hit distance) | none | yes | yes |
| Heitz blue-noise Sobol | Error shape, filterability, TAAU noise amplification | negligible (est.) | negligible (est.) | yes | yes |
| Near-field bounce rays by distance | Close-shot bounce grain, contact light | rays up to 4x for near pixels (not measured) | keep today's lattice; ceiling-only | yes | yes |
| Denoiser: confidence, fast history, firefly clamp, no rotated lattice | Lag and boil with longer history | small (NRD says confidence under 5% of frame time) | small | yes | yes |
| Render scale up | Everything per output pixel | about 1.8x (0.67) to 4x (1.0) of traced work | stays 0.5 | yes | yes |
| RCAS sharpening | Softness from upscaling | negligible (est.) | negligible (est.) | yes | yes |
| Screen-probe GI (Lumen/GI-1.0 style) | Stable per-pixel GI | 1.9 to 3.4 ms at 1080p (GI-1.0, RTX 3080 class) | a rewrite; no ray queries | compute only: possible | possible, large |
| ReSTIR DI | Many-light direct | n/a (one sun) | n/a | yes | n/a |
| ReSTIR GI | Per-pixel bounce | about 3 to 8 ms at 1080p (papers) | not viable | ray queries or full trace | needs care |
| DLSS-RR / FSR Ray Regeneration | All-in-one | 5.75 to 6.29 ms (Solari, 3080) | none | vendor only | no control |
| NRD (REBLUR/SIGMA) as a library | Production denoise | 2.55 ms / 0.40 ms (4080, 1440p) | n/a | C++ library, not wgpu | n/a |

All "est." and "not measured" entries are mine and need a bench number before any budget is set.

## 9. Ranked recommendation for our renderer

Ordered by grain removed per unit of cost and risk.

1. **A smaller sun for Primary, shared with the Reference, with the occluder distance shaping the cone.** One constant plus a few lines in `shade.wgsl`. Removes the largest source of visible grain on every lit surface, helps the floor machine most, and is the look the references show. Needs the look map's decision on the sun's size (try 0.02 to 0.04 rad). The FLIP gate stays comparable because both views read the same disc.
2. **Heitz blue-noise-distributed Owen-Sobol for the sun and GI samples, with a 4 to 8 frame pattern for shadow rays.** Replaces the per-pixel hash seed. Free, deterministic, recommended by NRD for SIGMA-class shadows and for use with upscalers.
3. **Near-field bounce rays by distance, cache for the far field (kajiya's split).** The ceiling-scaled step: densest lattice and longest near range on the 4090, today's lattice on the floor. Add the cache cell size near the camera (40 cm today) as a second knob; a smaller cell near the camera is the stable-and-biased light that stays crisp. Profile per-thread and per-pass before and after, as `AGENTS.md` requires.
4. **Port NRD's documented denoiser practices, in this order:** drop the rotated 2 by 2 lattice for a fixed `pixelPos / 2` plus nearest-Z (A/B first, since it is the cheapest change), add a firefly clamp, add history confidence from a cheap gradient, and only then raise the history length on strong machines.
5. **A higher render scale on the 4090, plus RCAS-style sharpening at presentation resolution, as the last step.** Scale is the 4090's budget; sharpening amplifies leftover grain, so it goes last. The floor keeps 0.5.
6. **Defer:** ReSTIR DI and GI, screen-probe GI (a rewrite for a gain ranks 1 to 4 may make unnecessary), vendor reconstruction, NRD as a library.

**What would change this ranking:** if the close shots are still grainy after ranks 1 to 3, the bounce signal is the limiter, and the next step is rank 4's confidence and fast history. If the low-end machine cannot afford rank 3's near rays even at 1 in 4, the floor keeps today's lattice and relies on ranks 1, 2 and 4. If the 4090's per-pass bench shows the bounce cost is not rays but cache atomics, the near-field split matters more than ray count.

## 10. Open questions and limits of this research

- **No measurements.** Every cost for our renderer is arithmetic or an estimate; the published costs are on other renderers and GPUs (cited above). The bench queue should measure ranks 1 to 3 on the 4090 and the low-end profile.
- **Sources I could not read.** The Lumen SIGGRAPH slides (2021, 2022) and the DDGI JCGT page could not be fetched; the SVGF and A-SVGF PDFs were downloaded but not text-extracted (no PDF tool here). Their figures are taken from the existing [voxel-path-tracing.md](voxel-path-tracing.md) and marked as such.
- **The sun's size is a look decision**, not a rendering one. This note gives the penumbra table; #462's look ticket picks the value.
- **The FLIP gate.** A narrower sun shifts both the Primary and the Reference together, so FLIP should move little; confirm on the 4090 before re-baselining the goldens.
- **Rank 3 interacts with ADR 0003:** per-pixel work at a distance-based mask is deterministic, but the cache feed rate (`GI_FEED_ONE_IN`) should be re-checked so more near rays do not change which cells get fed in an order-dependent way (integer adds commute, so it should not).

## Sources

All read 2026-12-21 unless noted.

- NVIDIA, [NRD README v4.18.1](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md): costs, blue noise, history confidence, quarter-resolution advice, SIGMA notes.
- Heitz et al., [Distributing Monte Carlo errors as a blue noise](https://eheitzresearch.wordpress.com/762-2/) (abstract page).
- Wolfe et al., [Spatiotemporal blue noise masks](https://arxiv.org/abs/2112.09629) (abstract), and [NVIDIA-RTX/STBN](https://github.com/NVIDIA-RTX/STBN) (README).
- Bitterli et al., [ReSTIR](https://research.nvidia.com/labs/rtr/publication/bitterli2020spatiotemporal/) (abstract). Ouyang et al., [ReSTIR GI](https://research.nvidia.com/publication/2021-06_restir-gi-path-resampling-real-time-path-tracing) (figures via [voxel-path-tracing.md](voxel-path-tracing.md)).
- Embark Studios, [kajiya gi-overview](https://github.com/EmbarkStudios/kajiya/blob/main/docs/gi-overview.md): split, shadows, cache, costs.
- Boissé et al., [GI-1.0](https://arxiv.org/html/2310.19855).
- Bevy Solari, [write-up by its author](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17/) and [crate README](https://github.com/bevyengine/bevy/blob/main/crates/bevy_solari/README.md).
- AMD, [FSR 2 README and docs](https://github.com/GPUOpen-Effects/FidelityFX-FSR2/blob/master/README.md): scaling modes, RCAS, sharpening slider.
- Epic Games, [Lumen technical details](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-technical-details-in-unreal-engine).
- Schied et al., [SVGF](https://research.nvidia.com/publication/2017-07_spatiotemporal-variance-guided-filtering-real-time-reconstruction-path-traced) and [A-SVGF](https://cg.ivd.kit.edu/publications/2018/adaptive_temporal_filtering/adaptive_temporal_filtering.pdf) (not text-extracted; see section 10).
- In-repo: `crates/render/src/tracer.rs`, `sun.rs`, `denoise.rs`, `upscale.rs`, `shaders/gi.wgsl`, `shade.wgsl`, `cache.wgsl`, `denoise.wgsl`, `upscale.wgsl`, `sampling.wgsl`; [voxel-path-tracing.md](voxel-path-tracing.md), [inspiration-teardown-rt.md](inspiration-teardown-rt.md), [inspiration-john-lin-crystal-islands.md](inspiration-john-lin-crystal-islands.md), [ADR 0005](../adr/0005-reference-view-contract.md), [ADR 0003](../adr/0003-client-generated-terrain-edit-ops.md).
