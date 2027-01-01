# Learned denoisers: the vendors' and our own

Research note for [#816](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/816), part of the map [#812](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/812). Read on 2027-01-01. Hand-written denoisers are left to [#815](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/815). It builds on [voxel-path-tracing.md](voxel-path-tracing.md) and [grain-free-close-shots.md](grain-free-close-shots.md).

**The question.** Can a learned denoiser give us a clearly better picture, and what would it cost?

A **denoiser** removes the grain from light that was computed with few random rays. A **learned** one is a neural network, trained on pairs of noisy and clean images. "Our estimate" marks a number we worked out and did not measure.

## Short answer

- **Of the vendors, only one fits us today: NVIDIA DLSS Ray Reconstruction (DLSS-RR).** It runs on Vulkan and from Rust on wgpu 30. It costs 1.24 ms at 1440p on a 4090, against our 0.66 ms for denoise plus upscale. It needs an RTX card and a closed library under NVIDIA's terms.
- **AMD's FSR Ray Regeneration cannot be used**: DirectX 12 only, and we are Vulkan only. **Intel has no denoiser in XeSS.** Intel's Open Image Denoise 3 is an alpha that so far runs on Intel GPUs only.
- **A large network of our own does not fit.** The published ones with timings take 5 to 53 ms on cards older than a 4090, and our built-in GPU yardstick has no matrix hardware a shader can use.
- **A very small network that only steers our own filter could fit on both.** We found no published timing for exactly that, so it is a trial with a real chance of failing.
- **We cannot say yet that any of them looks better on our picture.** Nobody has published a test on a voxel world like ours.

Recommendations are at the [end](#recommendations).

## Ranked shortlist

| Rank | What | Smallest trial |
|---|---|---|
| 1 | Tiny network of our own that predicts the history blend and filter strength per pixel | Offline, no shader work. Save noisy inputs and Reference frames for a few camera paths, train in Python, and compare blotch, flicker and texture scores with today's denoiser. Stop if it is not clearly better. |
| 2 | DLSS-RR as an optional player setting (NVIDIA only) | A throwaway branch with [`dlss_wgpu`](https://github.com/bevyengine/dlss_wgpu) 6.0.1, fed our buffers. Look at stills and a flight on the 4090 next to our picture. |
| 3 | Watch Open Image Denoise 3 | No work now. Look again at each release: Vulkan, non-Intel support and timings are what is missing. |
| - | FSR Ray Regeneration, a full image-to-image network of our own | Do not trial. |

## Comparison

| | DLSS-RR | FSR Ray Regeneration 1.2.1 | Open Image Denoise 3 alpha | Our tiny network |
|---|---|---|---|---|
| Cards | NVIDIA RTX | AMD RX 9000 and newer | Intel GPUs with matrix units | any |
| APIs | Vulkan, DirectX | DirectX 12, Windows 11 | API lists Vulkan; only SYCL works today | WGSL |
| From wgpu 30 | yes, existing crate | no | no crate found | yes |
| Source | closed binary | closed binary | Apache-2.0 | ours |
| Replaces | denoise and upscale | denoise only | denoise and upscale (1x to 3x) | part of denoise |
| GPU time, 1440p output | 1.24 ms (4090) | 5.27 to 7.15 ms (9070 XT) | not published | 0.05 to 0.1 ms on a 4090 (our estimate) |
| Extra inputs we must make | albedos, normals, roughness, motion vectors, depth | similar | similar | none at first |

## NVIDIA DLSS Ray Reconstruction

All facts in this section are from the [DLSS-RR Integration Guide](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS-RR%20Integration%20Guide.pdf) (August 2026) unless another link is given.

**Cards and driver.** RTX cards only, with driver 580.00 or newer for DLSS 4.5. Windows 10 and Linux.

**From Rust.** [`dlss_wgpu`](https://github.com/bevyengine/dlss_wgpu) (MIT or Apache-2.0) supports Ray Reconstruction on Vulkan. Version 6.0.1 matches wgpu 30 (DLSS 310.9.1); version 7.0.0 needs wgpu 31. Building it needs the DLSS SDK, the Vulkan SDK and clang. The crate says to expect some Vulkan validation errors from a DLSS bug. SDK releases are on [GitHub](https://github.com/NVIDIA/DLSS/releases) (newest: 310.9.16, 2026-10-16).

**Time and memory.** NVIDIA measured the library alone, without a renderer, in Performance mode (the input has half the width and height of the output). At 1440p output that is a 1280x720 input, exactly our case. Default preset:

| Card | 1080p | 1440p | 4K |
|---|---|---|---|
| RTX 4090 | 0.77 | **1.24** | 2.64 |
| RTX 4070 | 1.33 | 2.28 | 4.96 |
| RTX 3080 Ti | 2.34 | 3.97 | 8.75 |
| RTX 3070 | 3.52 | 6.21 | 13.63 |
| RTX 3060 | 5.83 | 10.27 | 22.92 |
| RTX 2080 Ti | 4.39 | 7.20 | 16.37 |

Times are in ms. The older presets D and E are close (4090 at 1440p: 1.11 ms). At 1440p it allocates about 268 to 274 MB of GPU memory. NVIDIA warns that real times depend on the integration.

**What it means for us (our estimate).** Our bench flight of 2026-12-30 had denoise 0.29 ms and upscale 0.37 ms on the 4090. DLSS-RR replaces both, so about +0.6 ms on a 2.2 ms frame, before the cost of writing the extra buffers. On a 3060 it would take 10.27 ms, more than our whole 8.6 ms limit.

**Inputs.** Noisy colour, diffuse albedo, specular albedo, normals, roughness, motion vectors, depth, and for reflections either specular motion vectors or specular hit distance. Guides for transparency, depth of field and responsiveness are optional. Dynamic resolution is not supported. It wants at least 32 jitter positions (the sub-pixel shift of each frame). It takes one combined colour image, so our split of light from surface colour is not used.

**Known faults and fit with fine detail.** We found no list of faults with fine detail from NVIDIA. The guide does say what breaks it, and several points touch us:

- It assumes samples that are independent between pixels and frames. Checkerboard and shared sample patterns are "to be avoided". We trace one bounce ray per 2x2 traced pixels, and our light cache reuses light. Both may cause grain or ghosting. This is untested.
- Noise in the guide buffers gives "grainy or ghosting output".
- White-noise sampling, which we use, is what it asks for.

**Licence.** The [NVIDIA RTX SDKs licence](https://github.com/NVIDIA/DLSS/blob/main/LICENSE.txt) (March 2024):

- You may ship the library in object form inside an application that adds much of its own (1c, 2a). You may not distribute it alone (4b), or use it so that it falls under an open source licence (4e).
- So a public repository must not contain the SDK or the library. Our reading: our own calling code can be public, with the SDK downloaded at build time. The `dlss_wgpu` crate works this way.
- A sold game may ship the library. You must tell NVIDIA before a commercial release, and show NVIDIA's marks on the splash screen, about box and credits (supplement, 4 and 7.1).
- NVIDIA may update the library over the air or switch off a broken integration (6). You indemnify NVIDIA (4g), its liability is capped at 10 US dollars (11), and the licence ends if you sue NVIDIA (12).

Our own [`LICENSE`](../../LICENSE) is a reference-only, proprietary licence, not an open source one, so clause 4e does not clash with it today. Have the terms read again before a sale; this is not legal advice.

## AMD FSR Ray Regeneration

- **Cards and APIs:** RX 9000 series or newer, DirectX 12 with Shader Model 6.6, Windows 11 ([requirements](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/v2.4.0/Kits/FidelityFX/docs/techniques/denoising.md)). The SDK ships only a DirectX 12 denoiser library. **So no Vulkan, no Linux, no wgpu on our backend.**
- **Time**, RX 9070 XT at 1440p, measured by AMD ([page](https://gpuopen.com/amd-fsr-rayregeneration/)): 7.15 ms for four light signals, 6.01 ms for indirect diffuse and specular, 5.27 ms for indirect specular alone, plus 0.57 ms for sun visibility. It does not upscale. This updates the 5.34 to 8.10 ms in our older note.
- **Memory** at 1440p: 519 to 634 MB ([same document](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/v2.4.0/Kits/FidelityFX/docs/techniques/denoising.md)).
- **Licence:** binary form only, copies allowed with the notice, no reverse engineering, liability capped at 10 US dollars ([licence](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/v2.4.0/Kits/FidelityFX/docs/license.md)).

AMD also has research on one network that denoises and upscales ([blog](https://gpuopen.com/learn/neural_supersampling_and_denoising_for_real-time_path_tracing/)). It gives no timings and is not a product.

## Intel

- **XeSS** offers upscaling, frame generation and low latency, no denoiser ([repository](https://github.com/intel/xess)). Its [licence](https://github.com/intel/xess/blob/main/LICENSE.txt) allows binary redistribution without changes.
- **Open Image Denoise (OIDN) 2.5.1** is Apache-2.0 and ships training code ([repository](https://github.com/RenderKit/oidn)). Its filters work on single frames.
- **OIDN 3 alpha** is new and matters. Its [changelog](https://github.com/RenderKit/oidn/blob/oidn3/CHANGELOG.md) adds a temporal denoiser that also upscales 1x to 3x, for real-time use, with a network that predicts filter weights. Its [README](https://github.com/RenderKit/oidn/blob/oidn3/README.md) describes a Vulkan device that records into your own command buffers, but also says **only Intel GPUs with XMX matrix units work today**. NVIDIA, AMD and CPU support is to come, with supported architectures "still to be determined". No timings are published. The branch was read at commit `b5a6e46` (2026-12-24).

If it reaches AMD and NVIDIA, it is the one vendor-made option that is open source and could be retrained on our own images. We would not count on it for built-in GPUs.

## A network of our own

### Published real-time networks

| Network | Measured time | Card, resolution | What it predicts |
|---|---|---|---|
| Thomas et al. 2022, joint denoise and upscale ([paper](https://cdrdv2.intel.com/v1/dl/getContent/736982)) | 5.19 ms | RTX 3070, 720p to 1440p, 8-bit integers on matrix units through TensorRT | filter weights and history blend |
| Fan et al. 2021, weight-sharing kernel prediction ([paper](https://arxiv.org/pdf/2202.05977)) | 6.6 ms (small), 12.9 ms (larger) | RTX 2080 Ti, 720p, 1 sample per pixel | filter weights |
| Neural bilateral grid, as re-timed in the same paper | 14.0 ms | RTX 2080 Ti, 720p | a filter grid |
| Işık et al. 2021 ([paper](https://www.mustafaisik.net/pdfs/isik2021-anf.pdf)) | 52.74 ms | RTX 2080 Ti, 1920x1024, 4 samples per pixel | features that give filter weights, and a history blend |

None of them fits 1 to 2 ms as published. The nearest is Thomas et al. Its paper also reports less ghosting than conventional denoisers, thanks to the predicted blend weight, and expects a hand-tuned version to be faster. Scaled to a 4090 we expect 1 to 2.5 ms (our estimate, a wide range). We would not reach that from WGSL: it uses 8-bit matrix math, and wgpu 30 offers matrices only in 16-bit and 32-bit floats.

Newer work on a learned "how much can I trust the history" value exists for a different renderer ([arXiv 2609.25604](https://arxiv.org/abs/2609.25604), Gaussian splats). Its abstract gives no timing.

### What wgpu 30 can do

Checked in the wgpu source at [v30.0.1](https://github.com/gfx-rs/wgpu/tree/v30.0.1), the version in our `Cargo.lock`.

- **16-bit floats:** yes (`SHADER_F16`), if the card has 16-bit shader math and storage ([adapter.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-hal/src/vulkan/adapter.rs)).
- **Subgroups** (threads that share values directly): yes (`SUBGROUP`, `SUBGROUP_BARRIER`, [features.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/wgpu-types/src/features.rs)). Choosing the subgroup size came in wgpu 31 ([changelog](https://github.com/gfx-rs/wgpu/blob/trunk/CHANGELOG.md)).
- **Cooperative matrices** (the shader's way to use matrix hardware): yes, but **experimental**. The feature's own comment says only 8x8 32-bit floats work. The code says otherwise: the WGSL parser accepts 8x8 and 16x16 in 16-bit or 32-bit floats ([conv.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/front/wgsl/parse/conv.rs), [type.rs](https://github.com/gfx-rs/wgpu/blob/v30.0.1/naga/src/valid/type.rs)). A program can ask which shapes a card supports (`cooperative_matrix_properties`). Only load, store and multiply-add exist.
- **Vendor libraries:** wgpu exposes the raw Vulkan objects and lets a program add device extensions (`as_hal`, `open_with_callback`). This is what makes a DLSS integration possible.

### The built-in GPU

We ran `vulkaninfo` on the dev box (AMD Renoir, Mesa 25.0.7): 16-bit shader math and storage yes, subgroup size 64, **no cooperative matrix extension**, and no accelerated 4x8-bit dot product. So on our yardstick a network is plain shader arithmetic. A public report says Mesa's AMD driver offers cooperative matrices from the RDNA 3 generation on ([Phoronix](https://www.phoronix.com/news/RADV-VK_KHR_cooperative_matrix), a secondary source).

### What a network would cost (all our estimates)

A network's cost is about (multiply-adds per pixel) x (pixels). We trace 921,600 pixels. We **assume**, without measurement, that a plain WGSL shader reaches 0.5 to 1 trillion operations a second on the Renoir GPU and 10 to 20 trillion on a 4090. One multiply-add is two operations.

| Network | Multiply-adds per pixel | 4090 | Renoir |
|---|---|---|---|
| Per-pixel net: 12 inputs, two layers of 16, 4 outputs | 512 | 0.05 to 0.1 ms | 1 to 2 ms |
| The same at half width and height | 128 per traced pixel | about 0.02 ms | 0.25 to 0.5 ms |
| Small image network | 10,000 | 1 to 2 ms | 18 to 37 ms |

Reading the inputs from memory is not counted and could double the small rows. The conclusion holds anyway: **an image network does not fit the built-in GPU; a per-pixel one might.** The map asks that built-in GPUs use the same method with fewer rays, so this decides it.

### Predicting only weights or the history blend

This is the better shape, for three reasons.

1. The published real-time networks above mostly do this: they predict weights and blend factors, not colours. OIDN 3 moved to weight prediction too.
2. The output is still a mix of our own samples. It cannot invent texture.
3. Our denoiser already works on light with surface colour removed, so the network never touches texture ([`denoise.wgsl`](../../crates/render/src/shaders/denoise.wgsl)).

Inputs we already have: variance, history length, moments, depth and normal, and the sun signal. Outputs: how much history to keep, and how strongly each filter pass stops at edges. Today the history is capped at 32 frames, and the denoiser does not compare new light with old light to spot a gradual change. That is where a learned value could cut lag and ghosting. We found no published timing or test of a network this small, so we do not know that it will beat a well-tuned rule.

### Training data

The Reference view can make the clean half of each pair. By [ADR 0005](../adr/0005-reference-view-contract.md) it is unbiased, sees the same world as the Primary view, and may never clamp or denoise. The offscreen renderer can already take Reference samples (`reference_batch` in `crates/render/src/offscreen.rs`). For training we would still need:

- a saved set of the noisy inputs for each frame of a camera path, and the Reference of the same frame with the world frozen;
- many scenes: caves, shore, forest, night, emitters;
- our own weights, so that no outside licence applies.

Limits: the Reference traces the loaded scene only, and its clouds are not there yet (same ADR). We have not measured how long one clean training frame takes. Thomas et al. trained on six scenes with 64 to 128 samples per pixel and 256 jitter positions, so thousands of samples per pixel are normal.

Room for later work: moving things need motion vectors, which our denoiser does not have yet. Glass and mist are absent from both views today, so a network trained now would have to be trained again.

## Recommendations

**1. A vendor denoiser as a setting: not now; try it once, cheaply, later.** Only DLSS-RR is usable. It is worth one throwaway trial to see how it looks on voxel edges and our correlated samples, because it also shows how far our own picture is from a strong learned one. Offer it as a setting only if you judge it clearly better. It costs an NVIDIA agreement, marks on screen, new guide buffers, a Vulkan interop path and a second picture to test. It helps no AMD, Intel or built-in GPU.

**2. A small network of our own: yes, an offline trial; no shader work before it passes.** Train the per-pixel net that steers our filter, and compare it offline with the current denoiser on the #812 guards (FLIP, lost texture, blotches, flicker). It wins only if you find it clearly better. Compare it also with the best hand-written result from #815. The trial needs Reference frames, so it should start after GPU-made ground is merged.

## What we could not find or did not check

- Any published test of these denoisers on voxel worlds, or a list of fine-detail faults for DLSS-RR.
- DLSS-RR time on laptop cards, and its cost inside a renderer.
- Which cooperative matrix shapes a 4090 reports, and whether they pass wgpu 30. We ran nothing on the 4090.
- Any measured time for a denoising network on a built-in GPU.
- Timings for OIDN 3, or a date we could confirm from Intel for non-Intel support.
- AMD's upcoming research network's timings; the ACM paper was not opened.
- Arm's neural denoiser: we saw only press reports, no timing, and it targets phone hardware.
- We did not run any network, DLSS or training code.

## Sources

Linked next to each claim. Main ones: [DLSS-RR guide](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS-RR%20Integration%20Guide.pdf), [DLSS licence](https://github.com/NVIDIA/DLSS/blob/main/LICENSE.txt), [`dlss_wgpu`](https://github.com/bevyengine/dlss_wgpu), [FidelityFX SDK 2.4.0](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/tree/v2.4.0), [XeSS](https://github.com/intel/xess), [OIDN](https://github.com/RenderKit/oidn), [wgpu 30.0.1](https://github.com/gfx-rs/wgpu/tree/v30.0.1), [Thomas et al.](https://cdrdv2.intel.com/v1/dl/getContent/736982), [Fan et al.](https://arxiv.org/pdf/2202.05977), [Işık et al.](https://www.mustafaisik.net/pdfs/isik2021-anf.pdf).
