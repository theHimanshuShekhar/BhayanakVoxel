# Glass, reflections, mist and sunbeams beside the main light

Research for issue #818, part of map #812. Written 2027-01-01. It builds on [`voxel-path-tracing.md`](voxel-path-tracing.md) and [`grain-free-close-shots.md`](grain-free-close-shots.md). The main-light denoiser is issue #815 and is not covered here.

## Short answer

- **Do not give every effect its own denoiser history.** Split signals by **how they move on screen**. Only air (mist and sunbeams) needs a new history.
- **Glass: light the surface behind it.** Replace the first hit with the surface seen through the glass, and denoise that one surface. This is called **primary surface replacement (PSR)**. Add the reflection on the glass as one mirror ray, which has no noise. [NRD](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md) and [RTXPT](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/Design.md) use PSR for mirrors and see-through paths. Flat Voxel faces suit it very well (our estimate).
- **Reflections: no history while they stay as today.** One fixed mirror ray gives no noise. What is missing is the right movement data for the mirrored picture.
- **Mist and sunbeams: a froxel grid** with its own history, added after the denoiser and before the upscaler. A **froxel** is one small box of a 3D grid that follows the camera's view.
- **None of the combined denoisers we read handles air in its one pass.** Plan to denoise air ourselves, whatever denoises the surfaces.
- **Share of the 8.6 ms** (4090, 1440p): reflections 0.7, glass 0.7, air 1.0. These are the lines already in `docs/spec.md`. With today's 2.2 ms mean this gives 4.6 ms. The 2.2 ms is a mean, not the worst view, so the room left is smaller than it looks.

## Ranked shortlist

| # | What | Smallest trial | Expected cost (our estimate) |
|---|---|---|---|
| 1 | **Room in the inputs**: the tracer writes, for each pixel, the *shaded* surface and where that point was last frame. The denoiser and upscaler read it instead of working it out from the camera alone. | Move today's camera reprojection into this buffer. The picture must not change. Measure the time. | 0.05 to 0.15 ms; about 7 MB at 1280x720 |
| 2 | **PSR for glass and perfect mirrors** | One test Material that the camera ray passes straight through. Strafe past it. Count ghosting and measure time with the screen full of glass. | One more ray on glass pixels; no new history |
| 3 | **Froxel air buffer** with its own history | Sun only, 160x90x64 froxels, one shadow ray per froxel per frame, in a forest and a cave mouth. Look at beam sharpness and trails. | 0.3 to 1.0 ms; about 25 MB |
| 4 | **Lamps in air** from the emitter light tree we already have | Add one tree sample per froxel to trial 3, in a scene with many lamps. Only if grain remains, try reuse between froxels ([RTX Remix](https://github.com/NVIDIAGameWorks/dxvk-remix/blob/main/src/dxvk/rtx_render/rtx_global_volumetrics.h) does). | Extra ray per froxel |
| 5 | **A second history for glossy light**, only if reflections ever use random rays | Nothing now. `docs/look.md` says no random rays. | About 17 MB at 1280x720, scaled from [NRD's table](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md) |

## Comparison

| System | Signals and histories | Time measured by its authors | Memory | Glass and mirrors | Mist and sunbeams |
|---|---|---|---|---|---|
| [NRD](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md) (library) | Diffuse, specular, shadow (sun or lamp); each with its own history | RTX 4080, 1440p native: diffuse+specular 2.55 ms (REBLUR), 3.25 (RELAX); shadow 0.40 | 1440p, persistent: diffuse 90 MB, specular 105, both 157.5, shadow 15 | PSR for mirrors; specular movement from hit distance | Its README says it is not designed for volumes or transparency |
| [RTXPT](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/Design.md) (sample) | Up to 3 layers per pixel for surfaces that both reflect and let light through | Not given | With NRD, one denoiser per layer (about 3x) | PSR through flat mirror chains; DLSS RR gets one blended set of guides | Not in the design note |
| [Q2RTX](https://github.com/NVIDIA/Q2RTX/tree/master/src/refresh/vkpt/shader) (game) | Direct diffuse, indirect diffuse, specular; specular has no spatial filter | Not read | Not read | Separate reflect and refract rays, split in a checkerboard; movement corrected for flat surfaces | Half-resolution march of the sun's **shadow map**, then a spatial filter |
| [RTX Remix](https://github.com/NVIDIAGameWorks/dxvk-remix/tree/main/src/dxvk/rtx_render) | Surface denoisers plus a froxel cache | Not given | About 25 MB for the froxel cache at 1280x720 (our estimate from its formats) | PSR passes | Froxels, render size / 8, 64 slices, 20 m, up to 128 frames, reuse of light samples |
| [Unreal MegaLights](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf) | Opaque; and a froxel grid plus a world grid | PS5, 1080p internal, 941 lamps: opaque 4.08 ms, fog and see-through 1.43 ms (our sums of its table) | Not given | Front glass layer by running the whole pipeline again: "can easily end up doubling" the cost | Froxels, lamps sampled per froxel, history |
| [Unreal volumetric fog](https://dev.epicgames.com/documentation/en-us/unreal-engine/volumetric-fog-in-unreal-engine) | Froxels with heavy reuse over frames | PS4, High: 1 ms; GTX 970, Epic: 3 ms | Not given | Not about this | Any number of lamps; fast lights "leave lighting trails" |
| [idTech 8](https://advances.realtimerendering.com/s2025/content/SOUSA_SIGGRAPH_2025_Final.pdf) (games) | A froxel light volume, shared by fog, particles and glass | Not mapped (see below) | 50 MB, 25 on lower machines | Glass is lit from the froxel volume | Froxels, after [Wronski 2014](https://bartwronski.com/publications/) |
| [DLSS Ray Reconstruction](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS-RR%20Integration%20Guide.pdf) | One pass over the finished colour, with upscaling | RTX 4090, 1440p, half the pixels in: 1.24 ms (presets default, F), 1.11 (D, E). RTX 3060: 10.3 ms | Table by preset and size, about 154 to 284 MB at 1440p | Guides: mirrored movement or hit distance; optional see-through layer | We found no input for volumes |
| [FSR Ray Regeneration 1.2.1](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/main/Kits/FidelityFX/docs/techniques/denoising.md) | Separate signals: direct and indirect, diffuse and specular, sun visibility, occlusion. No upscaling | RX 9070 XT, 1440p: four signals 7.15 ms; specular only 5.27; sun only 0.57 | 1440p, persistent: 306 MB for four, 88 for sun | We found no see-through signal | We found no volume signal |
| [MetalFX denoised scaler](https://developer.apple.com/documentation/metalfx/mtlfxtemporaldenoisedscalerdescriptor) | One pass with upscaling | Not given | Not given | Specular hit distance, transparency overlay, reactive mask | We found no volume input |

The times are from different cards, sizes and scenes. Do not compare them directly.

## Details

### What we have today

- The denoiser holds two signals in one history: bounce light and sun weight (`denoise.wgsl`). It finds last frame's pixel from **camera movement only**. The upscaler does the same (`upscale.wgsl`). `docs/spec.md` already says both must take per-pixel object movement for swaying leaves, so row 1 of the shortlist is needed anyway.
- Polished things get at most one mirror ray in a fixed direction, lit from the radiance cache (`shade.wgsl`, `specular.wgsl`). It has no noise, so it needs no denoiser.
- The upscaler reprojects a mirror pixel by the distance to the **mirror**, not to what is seen in it. We infer that mirrored detail smears while you move, limited by the colour clamp. We did not test this.
- The denoiser's buffers add up to about 128 bytes per traced pixel, about 118 MB at 1280x720 (our estimate from the formats in `denoise.rs`). About 74 MB of that is history. A second colour signal of the same kind would add a similar amount.
- Clouds, ground mist and falls' mist are marched in `clouds.wgsl`, with their own history.

### How others split light

**By surface response.** NRD and FSR keep diffuse and specular apart because they blur and move differently. NRD also wants the surface colour divided out before filtering (**demodulation**) and multiplied back after. It keeps lamp and sun glow that you see directly out of the noisy signals. [Q2RTX](https://github.com/NVIDIA/Q2RTX/blob/master/src/refresh/vkpt/shader/asvgf.glsl) uses three channels: sharp direct light, smooth indirect light (filtered at one third resolution) and specular (filtered over time only).

**By layer.** Glass shows two pictures in one pixel: the reflection and what is behind. They move differently. There are three answers:

1. RTXPT stores up to [three layers per pixel](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/Design.md) and denoises each. This is the best and the dearest.
2. [Q2RTX](https://github.com/NVIDIA/Q2RTX/blob/master/src/refresh/vkpt/shader/reflect_refract.rgen) sends reflection from half the pixels and see-through from the other half.
3. [NRD's sample](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md) draws glass with no denoising: light from its cache, plus the already denoised frame.

We can take a mix of 1 and 3 (our proposal). The layer behind becomes the pixel's surface and gets the full light and history. The reflection is our noise-free mirror ray, added on top. There is then one lit surface per pixel and no second history. The weak point: when the reflection is strong, such as at a flat viewing angle, the history follows the wrong picture. The [DLSS guide](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS-RR%20Integration%20Guide.pdf) handles this by blending the guides towards the window when the reflection dominates. We can likewise choose per pixel which of the two gives the movement.

### Following what is seen in a mirror or through glass

- **PSR for a flat mirror** puts a "virtual" point behind the mirror, on the line of sight, and reprojects that point. NRD says it is exact for flat mirrors and can fail on curved ones. Voxel faces are flat and have only six directions. NRD advises a 2 to 10 times looser history test there.
- **Rough reflections** use the **hit distance** (how far the reflected ray went) to estimate the same virtual point. NRD and DLSS both take it. We should keep it from any mirror or glossy ray even before something reads it.
- **Through glass:** for a thin, flat pane the picture behind moves almost like a normal surface at the full path length (our estimate). A bend at the first face only, as issue #678 asks, shifts the picture in a thick block. The DLSS guide says correct movement through refraction is hard and often left out, and that refraction done by resampling the finished colour upsets its one-pass denoiser. Tracing the bent ray, as we would, avoids resampling.
- **Animated water** cannot be followed exactly. RTXPT keeps last frame's positions for moving meshes. For water, the surface's own movement is the usual fallback; we did not find a better one.

### Mist and sunbeams

**Froxels** are what shipped engines use: Unreal, idTech 8, RTX Remix, and the older work of [Wronski](https://bartwronski.com/publications/). Each froxel stores the light scattered towards the camera. The grid is filled, smoothed over frames, summed from near to far, and read by every pixel. Glass and particles can read the same grid, as in idTech 8. Its cost does not depend on screen size in the same way, and it has a natural floor and ceiling (grid size).

We have no shadow maps. So sunbeams need **rays from froxels to the sun**. A 160x90x64 grid is 0.92 million froxels, half as many rays as our sun pass traces today (0.25 ms for 1.84 million). Rays from open air are less alike than rays from surfaces, so we give a wide range: 0.3 to 1.0 ms (our estimate). One froxel covers about 16x16 pixels at 1440p. Thin beams through leaves may look soft. Trial 3 must answer this first.

**Ray marching** each pixel is the other way. Q2RTX marches at half resolution against a shadow map, which we do not have. [Volumetric ReSTIR](https://graphics.cs.utah.edu/research/projects/volumetric-restir/volumetric_restir.pdf) (2021) reuses light samples between pixels and frames. Its Figure 4 shows 4 to 45 ms a frame (RTX 3090, 1920x1080). It is made for smoke and clouds and is too dear for fog here.

**Many lamps.** Our emitter tree picks lamps by power and distance, which works for a point in air with no surface direction (`emitters.wgsl`). Start with one sample per froxel. MegaLights found that air needs **more** samples than surfaces, because light arrives more evenly from many lamps and froxels are large. RTX Remix adds reuse of samples between neighbours and frames, on a grid 4 times coarser in width and height, with 128 slices ([options](https://github.com/NVIDIAGameWorks/dxvk-remix/blob/main/src/dxvk/rtx_render/rtx_global_volumetrics.h)).

We searched for newer work (2025 to 2027) on froxels with sample reuse for many lamps and found no paper that we could read and rely on.

**With the cloud pass.** `docs/clouds.md` puts ground fog and mist in the cloud march. A froxel grid should not draw the same mist twice. One clean split (our proposal): the grid holds **near** air, to some tens of metres, where lamps and sharp beams matter; the cloud march holds everything beyond. Whether sunbeams go in the grid or in the march is still open in the spec and needs a decision.

### What the combined denoisers do in one pass

| | Diffuse | Specular | See-through | Air |
|---|---|---|---|---|
| DLSS Ray Reconstruction | yes | yes, with guides | partly: blended guides or an extra layer | no input found |
| FSR Ray Regeneration | yes | yes | no signal found | no signal found |
| MetalFX denoised scaler | yes | yes, with hit distance | overlay and mask | no input found |
| NRD (not one pass; separate parts) | yes | yes | no | no |

The map allows these only as an optional player setting. To keep that open:

- DLSS wants **independent** random samples. Its guide warns against checkerboard drawing, screen-space dithering and sample patterns shared across the screen, and says ReSTIR's reuse breaks its assumption. A sampler tuned only for our denoiser may work badly there.
- Keep the noisy colour and the guides (depth, movement, normal, roughness, diffuse and specular colour, hit distance) available as buffers.

## Rules for the design

1. **Four signals by movement:** surface light (today's), sun visibility, glossy light (empty until random rays exist), and air. Air has its own buffer and history and is added **after** the surface denoiser. It is never blurred by it.
2. **One lit surface per pixel.** The G-buffer describes the surface being lit, which may be behind glass or in a mirror. It stores the path length, normal, Material and a colour tint for what the light passed through.
3. **Movement is data, not camera maths.** The tracer writes each pixel's last-frame position. Denoiser and upscaler only read it. This covers sway, moving things, mirrors and glass.
4. **Keep hit distance** from bounce and mirror rays.
5. **Filter light, not colour.** Keep surface colour and glass tint out of the history.
6. **Room for a reactive mask:** a per-pixel mark that tells the upscaler to trust history less, for glass, water and changing lamps.
7. **Light sampling works at any point in space,** with or without a surface direction.
8. **Every grid and history is sized from the machine,** with a floor and a ceiling (`machine::profile()`). Low end: no traced mirrors, glass without bending, a coarser air grid.
9. **Random numbers stay independent per pixel and frame.**
10. **The Reference stays the yardstick.** ADR 0005 says glass enters as exact, transparent shadows included, and air may be an approximate model shared by both views.

**One conflict to settle:** issue #678 (from #136) says shadow and bounce rays ignore see-through, so glass casts a full shadow. ADR 0005 says glass must enter with transparent shadows. Decide this before building glass. Transparent shadows also make the sun signal coloured, not one number.

## Share of the 8.6 ms (4090, 1440p, worst view)

| Part | Share | What it must cover (our estimate) |
|---|---|---|
| Room in the inputs (rule 3) | 0.15 ms, from today's budget | Writing and reading the movement buffer |
| Reflections | 0.7 ms (spec) | Mirror rays, including water; directional light for rough metal (#677). No history |
| Glass | 0.7 ms (spec) | Extra ray behind glass and one mirror ray on glass pixels. The surface behind is lit by the normal passes |
| Mist and sunbeams | 1.0 ms (spec) | About 0.7 to fill the grid with sun and lamp rays, 0.3 to smooth, sum and apply |
| A second denoiser history | 0 ms now | Reserve nothing; re-open only with random glossy rays |

The glass share is the least certain. A screen full of glass doubles the camera rays and may turn cheap pixels (sky) into dear ones (lit ground).

## What we could not find or did not read

- Time and memory for Q2RTX's denoiser, and RTXPT's per-pass times.
- The idTech 8 per-pass time table: we could not match its numbers to their rows from the extracted text, so we do not quote them.
- A time for froxel fog with ray-traced sun shadows on an RTX card from a primary source.
- A volume or fog input in any combined vendor denoiser. We searched the documents listed; this is not proof that none exists.
- We did not read material on Unreal Lumen reflections, Cyberpunk 2077's or Alan Wake 2's path tracing, or the Zhang et al. 2025 [sampled shadow map paper](https://onlinelibrary.wiley.com/doi/10.1111/cgf.70059).
- We measured nothing ourselves. Nothing here was run.

## Sources

- [NVIDIA Real-time Denoisers (NRD), README](https://github.com/NVIDIA-RTX/NRD/blob/master/README.md)
- [RTXPT design notes](https://github.com/NVIDIA-RTX/RTXPT/blob/main/Docs/Design.md)
- [Q2RTX shaders](https://github.com/NVIDIA/Q2RTX/tree/master/src/refresh/vkpt/shader) (GPL licence: ideas only, no copied code)
- [RTX Remix renderer source](https://github.com/NVIDIAGameWorks/dxvk-remix/tree/main/src/dxvk/rtx_render)
- [MegaLights, SIGGRAPH 2025 slides](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf)
- [idTech 8 global illumination, SIGGRAPH 2025 slides](https://advances.realtimerendering.com/s2025/content/SOUSA_SIGGRAPH_2025_Final.pdf)
- [Unreal Engine volumetric fog documentation](https://dev.epicgames.com/documentation/en-us/unreal-engine/volumetric-fog-in-unreal-engine)
- [Wronski, publications (volumetric fog, 2014)](https://bartwronski.com/publications/) (cited through idTech 8; we did not read the slides)
- [Lin, Wyman, Yuksel: volumetric ReSTIR, 2021](https://graphics.cs.utah.edu/research/projects/volumetric-restir/volumetric_restir.pdf)
- [DLSS Ray Reconstruction integration guide](https://github.com/NVIDIA/DLSS/blob/main/doc/DLSS-RR%20Integration%20Guide.pdf)
- [FSR Ray Regeneration 1.2.1 documentation](https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/blob/main/Kits/FidelityFX/docs/techniques/denoising.md)
- [MetalFX temporal denoised scaler](https://developer.apple.com/documentation/metalfx/mtlfxtemporaldenoisedscalerdescriptor)
