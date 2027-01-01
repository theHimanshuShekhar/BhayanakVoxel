# Research: better light samples for bounce light and many lamps

Ticket #813, part of map #812. Written 2027-01-01. Research only: it changes no code.

**The question.** Which ways of choosing light rays could clearly beat ours, for bounce light and for hundreds of placed lamps?

**Words used here.**

- **Traced pixel:** a pixel of the 1280x720 frame we trace.
- **Lamp:** any glowing Voxel face that the light tree can pick.
- **Shadow ray:** a ray that only asks "can this point see that lamp?".
- **Reuse:** a pixel takes a sample that another pixel, or an earlier frame, found.
- **ReSTIR:** a family of reuse methods. Each pixel keeps one "best so far" sample in a small record (a **reservoir**).
- **Path guiding:** learn where light comes from, then aim more rays there.
- **Bias:** error that does not go away with more samples.
- **Correlated noise:** noise that neighbours share. A denoiser can take it for detail.

## Short answer

- **No method has a measurement that proves it will clearly beat ours in our game.** None was measured on voxels, on a built-in GPU, or with our denoiser.
- **Best first bet for lamps: remember which lamps are visible.** Our light tree picks by strength and distance only. It cannot tell that a wall is in the way. Unreal's MegaLights fixes this with a list of visible lamps per screen tile, with one ray per pixel and no reuse ([slides](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf)).
- **Best bet for cave bounce light: aim the bounce ray**, using what the world cache already learns. This is path guiding ([Alber et al. 2025](https://www.lalber.org/wp-content/uploads/2025/04/alber2025MCPG.pdf)).
- **ReSTIR for bounce light is the third bet.** It has the largest measured gains per ray, but also the largest memory, and it makes correlated noise.
- **More plain rays is the control, not a candidate.** It is already built. In caves, 4 rays cost 7.5 to 10 ms more than 1 (map #812), and the whole frame has 8.6 ms.
- **Do not trial screen probes or whole-path ReSTIR now.** Reasons are below.
- **Wait for #821.** If our grain does not come from the choice of rays, all three bets fail. Each trial below starts with a cheap test of that.

## Ranked shortlist

All costs in this table are our estimates. Nothing here was run.

| Rank | Method | What it should improve | Extra GPU time on the 4090 (our estimate) | Bias | Main risk |
|---|---|---|---|---|---|
| 1 | Visible-lamp lists on top of the light tree | Speckle and flicker near many or hidden lamps | 0.1 to 0.4 ms | None, if every lamp keeps a chance | Lamp choice may not be where the grain comes from |
| 2 | Guided bounce ray, learned per world cache cell | Blotches in caves and rooms lit through gaps | 0.3 to 1 ms | None, if part of the rays stay unguided | Slow to learn after an Edit; cells are coarse |
| 3 | ReSTIR GI for bounce light, on the traced lattice | Blotches in caves, sunlit interiors | 1 to 3 ms | Yes, unless extra rays are spent | Correlated noise, stale light, memory |

### 1. Visible-lamp lists

**What it is.** Each 8x8 screen tile (or each world cache cell face) keeps a short list of lamps that a recent shadow ray reached. Most samples pick from that list. The rest pick from the light tree, so a lamp that becomes visible is still found. MegaLights gives lamps outside its list 20% of the weight, or 50% where the screen history is lost ([slides](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf)).

**Smallest trial that could rule it out.**

1. Change only a setting: take 4 lamp samples instead of 1 in `gi_emitters`. Score the crystal cave, a lava cave and a room with 100 and 1,000 lamps. This is the best that lamp sampling could give. **Rule it out if blotches and flicker do not fall clearly.**
2. Count the share of lamp shadow rays that are blocked. **Rule it out if the share is small (say under a quarter)**: the tree already picks well.
3. Only then build the list, and compare at equal ray count.

### 2. Guided bounce ray

**What it is.** Each world cache cell face stores a rough picture of which directions bring light, for example 8x8 direction bins. The bounce ray picks from it half of the time, and uses the usual cosine spread the other half. The weight accounts for both, so the average stays right.

**Smallest trial that could rule it out.**

1. Change only a setting: 2 bounce rays instead of 1 in caves. **Rule it out if blotches barely fall**: then rays are not the problem.
2. Measure before building. At a few hundred cave points, trace many rays, fill the bins, and compute the noise of one guided ray against one cosine ray. **Rule it out if guiding does not at least halve the variance** (the squared size of the noise), which is what a second ray would do.
3. Only then store the bins in the cache.

### 3. ReSTIR GI for bounce light

**What it is.** Each traced sample keeps the point its bounce ray hit and the light found there. Later frames and neighbours may reuse it ([Ouyang et al. 2021](https://d1qx31qr3h6wln.cloudfront.net/publications/ReSTIR%20GI.pdf)).

**Smallest trial that could rule it out.**

1. Reuse across frames only, no neighbours, on the existing one-per-2x2 lattice.
2. **Rule it out** if blotches and flicker are not clearly below the 2-ray control at equal or lower time; or if the gated views leave FLIP 0.05; or if light stays wrong for a visible moment after an Edit.

## Comparison table

Measured figures are the source's own. "Picture error" is against that source's reference. Times from different cards do not compare.

| Method | Measured gain in picture | Measured time, card, resolution | Caves, leaves, motion, changes | Fit for us | Bias and noise |
|---|---|---|---|---|---|
| **Ours** (light tree, 1 cosine ray per 2x2, world cache) | Tree against the earlier pick: error 0.0785 to 0.0112 at equal work ([PR #448](https://github.com/theHimanshuShekhar/bhayanakvoxel/pull/448), dev box, older lighting) | Bounce 0.27 ms, denoise 0.29 ms, 4090, 720p traced (map #812) | Speckle in the crystal cave (#489) | Built | Primary within 1.2% of Reference mean, 100 to 10,000 lamps (PR #448) |
| **Visible-lamp lists** (MegaLights) | No error figure against ReSTIR | 5.51 ms for all direct lamp light, PS5, 1080p, 941 lamps, 1 sample per pixel; denoise is 1.18 of it ([slides](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf)) | Trouble in fast motion and with many large lamps; has its own handling for light through thin leaves | Good: lists and rays, plain compute | Made for a denoiser; no reuse correlation |
| **ReSTIR DI** (lamps with reuse) | 6 to 60 times faster to equal error; biased form 35 to 65 times ([Bitterli et al. 2020](https://cdn.pharr.org/ReSTIR.pdf)) | Scenes shown at 15 and 50 ms, 1920x1080 (same paper). In Bevy: 1.4 to 2.5 ms, RTX 3080, 1600x900 ([Solari 0.17](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17/)) | Reuse is lost where surfaces appear; leaves do that often (our estimate) | Possible; one reservoir set per traced pixel | Biased form darkens near edges; correlated |
| **ReSTIR GI** (bounce with reuse) | Error (MSE) 9.3 to 166 times lower at 1 sample per pixel ([paper](https://d1qx31qr3h6wln.cloudfront.net/publications/ReSTIR%20GI.pdf)) | 3.2 ms first samples + 4.6 ms reuse, RTX 3080, 1920x1050, one bounce (same) | Needs re-checking rays every 6 frames, or light goes stale | Possible; 48 bytes per reservoir | Biased form mostly in shadows; correlated |
| **ReSTIR PT Enhanced** (whole paths, May 2026) | FLIP 0.321 to 0.263 against the first ReSTIR PT | 37.1 to 12.6 ms in its first scene, RTX 5880 Ada, 1920x1080 ([Lin et al. 2026](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/lin2026restirptenhanced.pdf)) | Better where surfaces appear; still the weak point | Poor: heavy, 265 MB of reservoirs at 1080p | Authors: correlation makes denoising hard |
| **Screen probes** (GI-1.0) | Figures against path tracing, no number we took | 1.9 to 3.4 ms, RX 6900 XT and RTX 3080, 1080p, 1/4 sample per pixel ([Boissé et al.](https://arxiv.org/abs/2310.19855)) | Thin shapes make light wobble; holes in motion | Would replace cache, lattice and part of the denoiser | Biased on purpose; smooth, little grain |
| **Path guiding** (Markov chain) | Smooth and steady frames from 1 ray per pixel; we took no error figure | 13.0 ms mean whole frame, RX 7900 XTX, 1920x1080; 44 MB table ([Alber et al.](https://www.lalber.org/wp-content/uploads/2025/04/alber2025MCPG.pdf)) | Follows moving lamps with one ray; worse than ReSTIR DI with very many lamps | Good in parts: a hash table like our cache | Unbiased; authors report no correlation artefacts |
| **More plain rays** | Noise halves for 4 times the rays (standard Monte Carlo rule) | Caves: 4 rays cost 7.5 to 10 ms more than 1, 4090 (map #812) | Steady; no stale light | Built | None |

## Details

### What we do today

Read from `crates/render/src/shaders/gi.wgsl`, `emitters.wgsl` and `cache.wgsl`.

- One traced pixel in each 2x2 block takes a lamp sample and a bounce ray each frame. Near surfaces get up to all four, if the machine has time.
- The light tree scores each branch by strength over squared distance. It does not know what is blocked. The lamp sample is combined fairly with bounce rays that happen to hit a lamp.
- Later bounces come from the world cache: 40 cm cells per face near the camera, larger farther out.
- The denoiser blends over time and neighbours. It has no test for "the light changed".

### ReSTIR, and why it is not first

**Cost and memory.** ReSTIR GI keeps 48 bytes per reservoir, in five buffers. That is 475 MB at 1080p ([paper](https://d1qx31qr3h6wln.cloudfront.net/publications/ReSTIR%20GI.pdf)). At our 921,600 traced pixels it is about 210 MB, and about a quarter of that on the lattice (our estimate). A built-in GPU also pays for the memory traffic.

**Newest versions.**

- ReSTIR PT Enhanced pairs neighbours so they share work, merges lamp and bounce reservoirs (88 to 64 bytes), and counts copied samples to limit correlation. That last step adds bias: 3.25% on average in a hard scene ([Lin et al. 2026](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/lin2026restirptenhanced.pdf)).
- ReSTIR PG uses the reservoirs to guide new rays, to cut correlation. It traces at about 9 to 38 ms at 1920x1080 on an RTX 6000 Ada in its figures ([Zeng et al. 2025](https://research.nvidia.com/labs/rtr/publication/zeng2025restirpg/zeng2025restirpg_paper.pdf)). That is far over our budget.
- Bevy's renderer, built on the same graphics layer as ours, merged lamp and bounce ReSTIR in 0.20 and turned it **off by default**: its author finds that NVIDIA's neural denoiser often manages without it ([Solari 0.20](https://jms55.github.io/posts/2026-09-18-solari-bevy-0-20/)). We do not have that denoiser, so this says less about us.

**MegaLights argues against reuse for lamps.** Its slides say reuse adds a high fixed cost, needs more rays, and gives the denoiser correlated samples ([slides](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf)). That is one team's view, on consoles.

**Our denoiser.** Our estimate: it will handle reused samples worse than independent ones, because it judges noise by how much values differ. Correlated noise differs too little and stays as slow blotches. That is the fault we most want gone. The denoiser study (#815) may change this ranking.

### Lamps: other options

- **Neural visibility cache.** A small network guesses which lamps are visible. It cut FLIP by about 20% and 45% in two scenes, with 32 lamps. Inference alone is about 1.8 ms at 1920x1080 on an RX 7900 XT, plus about 1.1 ms of training ([Bokšanský and Meister 2025](https://arxiv.org/abs/2506.05930)). Too dear next to a list.
- **Neural sampling of many lights.** Compared at equal times of 5 to 20 seconds on an RTX 4090, not at frame rates ([Figueiredo et al. 2025](https://arxiv.org/abs/2505.11729)). Not for us.
- **Lamp lists in a world grid.** GI-1.0 builds a grid of likely lamps and then resamples from it ([paper](https://arxiv.org/abs/2310.19855)). Our cache cells could hold the same, and also serve second bounces, where a screen tile cannot.

For us, a list per **cache cell** may beat a list per screen tile: it survives camera motion, and caves reuse the same walls (our estimate). It must update in a fixed order, so the same world gives the same picture (ADR 0003).

### Screen probes

A screen probe gathers light once for a small block of pixels, and pixels share it. GI-1.0 is cheap and very steady ([paper](https://arxiv.org/abs/2310.19855)). Two things count against it here:

- You asked that detail must not get softer. Shared probes blur contact shadows. Epic's guide says wider spacing gives blurrier lighting ([Lumen guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)).
- The GI-1.0 paper shows light wobble where a probe lands on thin shapes and loses its history. Dense leaves are made of thin shapes (our estimate).

Lumen budgets 4 ms (60 fps) and 8 ms (30 fps) at 1080p on consoles for bounce light, reflections and fog together ([guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)). AMD's GI-1.2 (November 2025) adds a second bounce to GI-1.0, with no timings on its page ([AMD](https://gpuopen.com/learn/gi-1-2-multibounce-indirect-rendering/)).

Probes could win if #814 or #815 decides to replace the whole light storage. That is a design change, not a better sample.

### Path guiding

- The 2025 Markov chain method keeps a few "good directions" per hash cell, needs no lamp list, and is unbiased ([paper](https://www.lalber.org/wp-content/uploads/2025/04/alber2025MCPG.pdf)). Its times are for a whole frame in the Quake engine, so they do not give the guiding cost alone.
- A screen-space method with learned mixtures cost 1.35 to 1.5 ms on an RTX 2070 at 1080p and cut error up to 4 times at 1 sample per pixel ([Derevyannykh](https://arxiv.org/abs/2112.09728)).
- Our version can be much smaller than either, because surfaces are flat voxel faces and the cache already exists (our estimate).
- Guiding changes where rays go, not how samples are shared. So the noise stays independent, and our denoiser keeps working.

### Caves, leaves, motion, changes (our estimates)

| Method | Caves | Dense leaves | Moving camera | New or removed lamp, Edit |
|---|---|---|---|---|
| Visible-lamp lists | Helps if walls hide lamps | Lists change often; tree share must cover it | Good with lists in the world | Found through the tree share; some frames late |
| Guided bounce | Helps most where light comes through a small gap | Weak: coarse cells mix gap and leaf | Good: stored in the world | Relearns over frames; drop cells on an Edit |
| ReSTIR GI | Large gains likely | Many lost histories | Newly shown surfaces are noisy | Stale without re-check rays |
| More rays | Always helps, costs most | Always helps | Always helps | No lag |

### What each would replace and add

| Method | Replaces | Adds |
|---|---|---|
| Visible-lamp lists | Only how `sample_emitter` picks | A list buffer, a shadow-result update, a combined probability (also used when a bounce ray hits a lamp) |
| Guided bounce | The plain cosine direction in `gi_bounce` | Direction bins per cache cell, a fixed-order update |
| ReSTIR GI | The one-sample output of `gi_samples` | Reservoir buffers, a reuse pass, re-check rays, motion lookup |

All three are plain compute work and need no vendor feature, so they fit WGSL on Vulkan (our estimate).

### A built-in GPU

Every extra ray is dearer there than on the 4090. So the order matters even more: lamp lists add no rays; guiding adds no rays but some memory reads; ReSTIR adds re-check rays and heavy memory traffic. Each trial must be timed on the dev box GPU (map #812).

### Moving things, glass, mist

A world list of lamps also serves glass, mist and moving things, because they can read the cell they are in. Screen-tile lists and screen reservoirs cannot do that without extra work (our estimate).

### Corrections to the earlier notes

- `grain-free-close-shots.md` ranked blue noise second. We tried it: it did not help after the denoiser, and doubled the frame-to-frame noise on bounce light (map #812).
- The same note set ReSTIR DI aside because we have one sun. With hundreds of placed lamps, and at night, lamp choice needs its own answer.
- #489 said not to add ReSTIR or screen probes. That was the limit for that ticket; map #812 opens the question again.

## What we could not find

- **No timing of any method here on a built-in GPU.** One web search for ReSTIR found none. That does not prove none exists.
- No measurement on voxel worlds at 5 cm, and none with a denoiser like ours.
- No equal-time error figure for MegaLights against ReSTIR.
- No cost of guiding alone for the Markov chain method.
- The ACM page of that method refused access; we used the author's PDF.
- The GRIS paper (the theory behind newer ReSTIR) did not download. No claim here rests on it.
- We did not read the Area ReSTIR or reservoir splatting papers.
- Nothing was run. We do not know how much of our grain comes from lamp choice, from bounce direction, or from the sun (#821).

## Sources

- [Bitterli et al. 2020, ReSTIR DI](https://cdn.pharr.org/ReSTIR.pdf)
- [Ouyang et al. 2021, ReSTIR GI](https://d1qx31qr3h6wln.cloudfront.net/publications/ReSTIR%20GI.pdf)
- [Lin, Kettunen, Wyman 2026, ReSTIR PT Enhanced](https://research.nvidia.com/labs/rtr/publication/lin2026restirptenhanced/lin2026restirptenhanced.pdf)
- [Zeng et al. 2025, ReSTIR Path Guiding](https://research.nvidia.com/labs/rtr/publication/zeng2025restirpg/zeng2025restirpg_paper.pdf)
- [Narkowicz and Costa 2025, MegaLights](https://advances.realtimerendering.com/s2025/content/MegaLights_Stochastic_Direct_Lighting_2025.pdf)
- [Boissé et al., GI-1.0](https://arxiv.org/abs/2310.19855)
- [AMD, GI-1.2](https://gpuopen.com/learn/gi-1-2-multibounce-indirect-rendering/)
- [Epic, Lumen performance guide](https://dev.epicgames.com/documentation/en-us/unreal-engine/lumen-performance-guide-for-unreal-engine)
- [Alber, Hanika, Dachsbacher 2025, Markov chain path guiding](https://www.lalber.org/wp-content/uploads/2025/04/alber2025MCPG.pdf)
- [Derevyannykh, real-time path guiding with mixtures](https://arxiv.org/abs/2112.09728)
- [Bokšanský and Meister 2025, Neural visibility cache](https://arxiv.org/abs/2506.05930)
- [Figueiredo et al. 2025, Neural importance sampling of many lights](https://arxiv.org/abs/2505.11729)
- [Bevy Solari 0.17](https://jms55.github.io/posts/2025-09-20-solari-bevy-0-17/) and [0.20](https://jms55.github.io/posts/2026-09-18-solari-bevy-0-20/)
- Our repo: `crates/render/src/shaders/{gi,emitters,cache,denoise}.wgsl`, [PR #448](https://github.com/theHimanshuShekhar/bhayanakvoxel/pull/448), issues #489, #812, #813
