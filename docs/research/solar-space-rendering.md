# Drawing two suns, rings, gas giants and black holes

Research for [#616](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/616), map [#602](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/602). Written 2026-12-27. It feeds [#608](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/608), [#609](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/609) and [#611](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/611). Nothing was built or timed. Trials wait until after the showcase.

Marks used below: **[S]** a source states it, **[C]** calculated here (the sum is shown), **[I]** inferred here.

## Short answer

None of this needs Voxels or new rays through the brick store to be drawn. Every item is a small analytic shape or a table that plugs into one of four places the renderer already has: what a ray sees when it escapes (`sky`), a factor on the sun's weight (where the cloud shadow multiplies it), the atmosphere's tables, and the sky's importance table. **[I]** The exception is a second sun, which is a second shadowed light.

| Item | How | Rough cost | Main need |
|---|---|---|---|
| Two suns | two key lights; split today's two shadow rays, one each | no extra rays; +0.33 ms on the 4090 if each sun keeps two | a second weight channel in the denoiser, a second sky-view and ground-sky table |
| Eclipses | disc-overlap formula per hit point | tiny | a factor on the sun weight |
| Rings, far | ray and plane, a 1D radial profile, single scattering | tiny | the profile in both views' `sky`, a factor on the sun weight |
| Rings, inside | procedural rocks in cells, fading to the far model | **not known**; needs a trial | a marching pass of its own |
| Gas giant, far | a sphere with a banded cube map | tiny; 24 MiB at 6 × 1024² | a bake per seed |
| Gas giant, close | the atmosphere and cloud march with other numbers | about the cloud pass, or more | dense-atmosphere accuracy is unproven |
| Other Planets and Moons | a lit sphere textured from a coarse World map, then voxel LOD | tiny; 6 MiB a body | a terminator (today's Moon disc has none) |
| Black hole | bend the escaping ray with two small tables (Bruneton) | 2.6 to 6 ms on a GTX 960 when it fills a 1080p screen; little when far | 2 MiB of tables; the code is BSD-3 |
| Meteors, comets, far belts | sky-only streaks, fans and points from seed and World clock | tiny | nothing new |

What it means for us:

1. **Two suns are the only real engine change.** Today there is one shadowed key light ([ADR 0005](../adr/0005-reference-view-contract.md)). Twin suns break that rule. Sharing the two rays keeps the ray count, at the price of noisier penumbrae.
2. **ReSTIR is not needed for two lights.** It solves thousands to millions of lights.
3. **A gas giant in a Moon's sky is a night light about 2,800 times our Moon.** **[C]** Night under it would be an overcast day unless we choose otherwise. It has to be able to take the key light.
4. **Black holes should be the non-spinning kind.** It has a real-time method with code. The spinning kind (Interstellar) was rendered offline.
5. **Almost all of it can be exact in the Reference view**, because it is analytic. Only the Primary view's sampling and denoising differ.
6. **The low-end floor** is simple for all the far things (lower table and cube sizes), and unknown for ring interiors and close gas giants. No low-end timings were taken.

## What we have today

Read from the code and docs on `origin/main`, commit `582c654d`.

- One key light, the stronger of the sun and the Moon, with 2 shadow rays a pixel over a 0.03 rad disc ([ADR 0005](../adr/0005-reference-view-contract.md), `shade.wgsl` `shadows`). The two lights are never crossfaded, because that would be two shadows.
- On the 4090 at 1280×720 traced, 2 rays cost 0.332 ms mean and about 0.55 ms p95. First-frame FLIP was 0.062 with 2 rays and 0.074 with 1. These were measured with the old, wider 0.12 rad disc and the old centre-cosine weight, before the denoiser ([ADR 0005](../adr/0005-reference-view-contract.md)).
- Atmosphere tables after [Hillaire 2020](https://sebh.github.io/publications/egsr2020.pdf), all for one `sun_dir`. The sky-view and ground-sky tables are mirrored about the sun's vertical plane (`atmosphere_model.wgsl`).
- One cloud shadow map, from the key light ([ADR 0013](../adr/0013-clouds-are-a-shared-model-both-views-read.md)).
- Light has real strengths, mood comes only from the Grade ([ADR 0017](../adr/0017-real-light-and-a-grade-for-the-mood.md), [look.md](../look.md)). One unit U is about 7,200 cd/m². The full Moon is about 0.65 lux.
- The Moon disc (`sky.wgsl` `moon_light`) has limb darkening and a halo. Its light dims with phase (`daylight.rs`), but no terminator is drawn.

## Two suns

### What the skies would be

For a Planet circling **both** stars (a close pair), [Holman and Wiegert 1999](https://physics.uwo.ca/~pwiegert/papers/1999AJ.117.621.pdf) give the smallest stable orbit as **[S]**

a_c / a_b = 1.60 + 5.10e − 2.22e² + 4.12μ − 4.27eμ − 5.09μ² + 4.61e²μ²

(a_b: the stars' separation, e: their eccentricity, μ: the smaller star's share of the mass.)

- Equal stars on circles (e = 0, μ = 0.5): 1.60 + 2.06 − 1.2725 = **2.39 a_b**. **[C]**
- So they are never more than about 2·atan(0.5 / 2.39) = **23.6° apart** in the sky. **[C]** On a 30-minute day, near the equator one sets at most about 23.6/360 × 30 ≈ **2 minutes** after the other. **[C]**

For a Planet circling **one** star of a wide pair, the same paper gives the largest stable orbit at e = 0 as (0.464 − 0.380μ)·a_b. **[S]** With equal stars that is 0.27 a_b. **[C]**

- The companion is then at least 0.73 a_b away, so it gives at most (0.27/0.73)² ≈ **1/7** of the home sun's light, if the stars are alike. **[C]**
- At a_b = 20 orbit radii it gives 1/400, about 280 lux: a dim second day, and still about 400 times the Moon. **[C]** At 100 orbit radii, about 11 lux. **[C]**
- Over the year it moves round relative to the home sun, so for part of the year there is no dark night. **[I]**

Our bodies move on rails, so stability only matters for what is believable.

### Shadow rays

With suns 1 and 2 giving f₁ and f₂ unshadowed at a point, F = f₁ + f₂, visibilities V₁ and V₂:

- **One ray, pick a sun** with p_i = f_i / F, and take F·V_i. The mean is f₁V₁ + f₂V₂ (unbiased), the variance F²·q(1 − q) with q = p₁V₁ + p₂V₂. **[C]** So there is no added noise where both suns are seen or both are hidden. Where one is seen and one is not, with equal suns, the standard deviation is F/2, as large as the mean. **[C]** With two colours the signal is no longer one weight times a colour; it becomes an RGB signal to denoise. **[I]**
- **One ray per sun** (today's two rays, split). No choice noise, the same ray count, two scalar weights and so a second denoiser channel. Penumbra noise is that of the 1-ray setting, which was measurably worse at 0.12 rad (first-frame FLIP 0.074 against 0.062, edge error about twice as large) and should be milder at today's 0.03 rad with the denoiser. **[I]** This is the first thing to try.
- **Two rays per sun.** 1280 × 720 × 2 = 1.84 million extra rays; at today's rate (1.84 M in 0.332 ms ≈ 5.5 G rays/s) that is **+0.33 ms** on the 4090, against a 0.4 ms `shadows` budget. **[C]**
- Rays are only cast for a sun above the horizon that faces the surface, so most hours cost less than the worst case. **[I]**

**ReSTIR** ([Bitterli et al. 2020](https://research.nvidia.com/publication/2020-07_spatiotemporal-reservoir-resampling-real-time-ray-tracing-dynamic-direct)) reuses samples across pixels and frames to shade up to 3.4 million emissive triangles in under 50 ms with at most 8 rays a pixel, 6× to 60× faster than earlier methods at equal error (35× to 65× in its biased form). **[S]** With two lights there is nothing to find: we can simply sample both. **[I]** The Reference view may not reuse samples in any case (ADR 0005). ReSTIR stays interesting for many emitters, as [voxel-path-tracing.md](voxel-path-tracing.md) already says.

**The second sun cannot just be left unshadowed**, even when faint: it would light the insides of caves and rooms. **[I]** A cheap form is to keep the one-key-light rule for a faint companion (it takes over when the home sun is down, as the Moon does) and, while both are up, give it one ray some of the time.

### The rest of the renderer

- **Atmosphere.** Hillaire's scattering equation is already a sum over N lights, and the transmittance and multiple-scattering tables do not depend on the light's direction or colour. **[S]** ([paper](https://sebh.github.io/publications/egsr2020.pdf), eq. 11). A second sun needs its own sky-view and ground-sky tables and a second term in the aerial volume. **[I]** His sky-view table cost 0.05 ms on a GTX 1080. **[S]**
- **Unreal's engine** allows two atmosphere lights, but does not evaluate multiple scattering for the second ([docs](https://dev.epicgames.com/documentation/en-us/unreal-engine/sky-atmosphere-component-in-unreal-engine)). **[S]** We need not copy that shortcut, since our table serves any light. **[I]**
- **Radiance cache** (`gi_sun`): one sun ray per fill becomes two, or one picked at random and averaged by the cache. **[I]**
- **Clouds:** a second shadow map (the fill cost 0.06 ms on the 4090, [bench history](../perf/bench-history.md)), or only the brighter sun throws cloud shadows. **[I]**
- **Water** glint, leaf light and the **Reference view**'s sun sampling each take the second sun. **[I]**
- **Grade and exposure** follow "the sun's elevation" today. Which sun is a design choice for #608.

### Eclipses

The Moon, a Planet or the other star covering a sun needs no rays. For two discs of angular radius r₁ (the sun) and r₂, centres d apart, the covered area is the usual circle overlap, **[C]**

A = r₁² acos((d² + r₁² − r₂²) / 2dr₁) + r₂² acos((d² + r₂² − r₁²) / 2dr₂) − ½ √((−d+r₁+r₂)(d+r₁−r₂)(d−r₁+r₂)(d+r₁+r₂))

and the seen share is 1 − A/(π r₁²) (ignoring limb darkening; the cases where one disc is inside the other or they miss are separate). Evaluated at each hit point, it gives a moving umbra and penumbra on the land, multiplied in where the cloud shadow is. **[I]** The sky would use the camera's share, which misses the glow that reaches into a total eclipse from outside the umbra. **[I]**

## Rings

### Far

A ring is a flat annulus: intersect the ray with the plane, look up optical depth τ and colour in a 1D radial table made from the seed, and light it as a thin scattering layer. [OpenSpace's ring shader](https://github.com/OpenSpace/OpenSpace/blob/master/modules/globebrowsing/shaders/rings_fs.glsl) (MIT wording) does the simple form: one 1D texture by radius, and a ray-against-planet test for the Planet's shadow. **[S]** [Celestia](https://github.com/CelestiaProject/Celestia) draws rings too (GPL-2.0-or-later, so ideas only).

The better light model is single scattering in a slab. For the lit side, with μ₀ and μ the cosines of the sun's and the eye's angles to the ring's normal: **[S, not checked against the original]**

I/F = (ϖ₀ P / 4) · μ₀/(μ + μ₀) · (1 − exp(−τ(1/μ + 1/μ₀)))

This is the textbook result (Chandrasekhar 1960). [Tiscareno et al.](https://arxiv.org/pdf/astro-ph/0610242) quote only the dependence for the unlit side, exp(−τ/μ) − exp(−τ/μ₀). **[S]** Check the full form before using it. They also warn that Saturn's A ring is not an even sheet but clumps and gaps, so a slab is an approximation. **[S]**

- **Ring shadow on the land:** exp(−τ/|μ₀|) on the sun weight, at the point where the sun ray crosses the ring plane. **[I]**
- **Its softness:** from distance D the sun's disc is about 0.06·D wide. At D = 50 km that is 3 km. **[C]** So shadow detail finer than that can come from a mip of the profile. **[I]**
- **Planet's shadow on the ring:** ray against sphere towards the sun, softened by the same disc. **[I]**
- **Ringshine** on the night side and Planetshine on the ring: a later term; the Reference view gets the first from bounce rays for free, the Primary view needs it in the ground-sky table. **[I]**

### Inside

Saturn's main rings are typically about 10 m thick, made of pieces from dust to house size ([NASA](https://science.nasa.gov/saturn/facts/)). **[S]** So flying through is crossing a thin, busy sheet.

- Divide the sheet into cells in ring coordinates; a hash of seed and cell places rocks; march cells along the ray and intersect the rocks analytically; beyond a few hundred metres fade to the slab. **[I]**
- Match the two by optical depth: τ = n·π·r²·H for n rocks per volume of radius r in a sheet H thick. **[C]** Then the ring does not change brightness as you approach.
- Inner rocks orbit faster than outer ones, so positions must come from the World clock per radial band. **[I]**
- If a player is to gather pieces (#609), a piece must become real Voxels. That is a game and storage matter, not a drawing one. **[I]**

I found no primary source with costs for a real-time ring interior. It needs a trial.

## Gas giants

- **Bands and storms from afar:** a cube map baked from the seed: colour by latitude, stretched by a divergence-free noise field (curl noise, [Bridson et al. 2007](https://www.cs.ubc.ca/~rbridson/docs/bridson-siggraph2007-curlnoise.pdf)), with vortices added as shapes in the field. [gaseous-giganticus](https://github.com/smcameron/gaseous-giganticus) does this kind of thing offline from a strip image to a cube map (GPL-2.0, so ideas only). **[S]** Its page gives no timings.
- **Memory:** 6 × 1024² × 4 bytes = **24 MiB**; 6 × 2048² = 96 MiB. **[C]**
- **Determinism:** like clouds (ADR 0013), the picture only needs to look the same on every machine; nothing in the game world reads it. **[I]**
- **Motion:** turn each band at its own speed from the World clock. **[I]**
- **Close:** an atmosphere (Hillaire's method takes other coefficients) over a march through cloud layers. Hillaire's own paper shows limits when the air gets dense (his figure 12). **[S]** Our cloud pass cost 0.49 ms on the 4090 for broken cumulus ([bench history](../perf/bench-history.md)); a sky full of cloud to the horizon is a different case. **[I]**
- **From space,** Hillaire drops the sky-view table and marches on screen, 0.33 ms on a GTX 1080. **[S]** Every body with air seen close from space pays something like that. **[I]**

## Black holes

### What there is

| Method | What it does | Speed | Licence |
|---|---|---|---|
| [Bruneton 2020](https://arxiv.org/abs/2010.08735), [code](https://github.com/ebruneton/black_hole_shader) | non-spinning; beam tracing through two precomputed tables; thin glowing disc, Doppler, lensed stars | real time | code BSD-3; paper on arXiv's distribution licence |
| [James et al. 2015](https://arxiv.org/abs/1502.03808) (Interstellar) | spinning (Kerr); traces ray bundles | offline: 30 minutes to several hours on 10 CPU cores per IMAX image **[S]** | paper CC BY-NC-SA 3.0 |
| [Starless](https://github.com/rantonels/starless) | non-spinning; integrates each ray | offline program | GPL-3.0, so ideas only |

From Bruneton's paper **[S]**:

- Tables: deflection D at 512 × 512 and inverse radius U at 64 × 32, both two 32-bit floats. That is **2 MiB and 16 KiB**. **[C]** Made in about 11 s on an i5-6500. A further 64 × 32 × 64 RGB table serves Doppler colour.
- On a GTX 960 at 1920×1080: about 150 frames a second (114 in the closest view); lensed stars 2.6 to 4.1 ms, the disc 0.7 to 1.9 ms, bloom about 1.1 ms.
- Marching each ray instead needs 25 steps or fewer to be as fast, and then stars land several degrees off; matching accuracy takes up to 1,000 steps at about 45 frames a second.
- Limits: no spin, no view from inside the horizon, a few stars flicker.
- The disc's inner edge is at 3 horizon radii or more; it glows as a black body.

Interstellar's film disc left out the Doppler colour and brightness changes: the true picture is so lopsided that the hole's shadow is barely seen. **[S]** ([paper](https://arxiv.org/abs/1502.03808), section 4). That is a choice we will face too, and ADR 0017 (real light, mood from the Grade) leans to keeping the physics. **[I]**

### For us

- Bend the direction of an escaping ray before it looks up stars, bodies and the disc. Both views can call the same function. **[I]**
- Our stars are procedural, so we skip Bruneton's star cube maps (6 × 2048² RGB9E5 is 96 MiB each **[C]**). But stars must be stretched and brightened correctly near the hole, or they flicker; that is the part to trial. **[I]**
- Light bends by about 2r_s/b for a ray passing at distance b (r_s: horizon radius), and from far away the dark disc looks as if its radius were 3√3/2 ≈ 2.6 r_s. So a far hole is a small patch of sky and costs little. **[C]**
- **As the sun of a system** (#611): the disc is the key light, approximated by a cone about its middle for shadow rays. **[I]**
- On the low-end class, the numbers above say a full-screen close view is affordable only at the lower traced resolution. No measurement. **[I]**

## Other bodies, from the ground and from space

- **Disc and phase:** ray against sphere in `sky`, lit from each sun by the surface's normal. The phase and terminator come free. The CPU sends direction and angular radius from 64-bit positions, so distance costs no precision. **[I]** Today's Moon disc would gain a terminator this way.
- **Surface:** a small cube map taken down from that body's World map (6 × 512² × 4 bytes = **6 MiB** **[C]**). The other body's World map, or a coarse one, must then be made in the background, which bears on [#551](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/551). **[I]**
- **Where the ball stops being enough:** a pixel at the centre of a 70° vertical view, 1440 rows high, is 2·tan(35°)/1440 = 0.000973 rad. A 77 m World-map texel fills one pixel from about **79 km**. **[C]** Nearer than that, hand over to voxel LOD ([ADR 0002](../adr/0002-brick-store-all-voxel-lod.md)); the loading side is #617.
- **Seen through our air:** L = L_sky + T·L_body (air in front, then the body dimmed by it), as for the Moon. **[I]**
- **Planetshine.** A body at full phase, angular radius θ, geometric albedo p, lights the ground with E = p·E_sun·sin²θ. **[C]** Jupiter's p is 0.538 ([NASA fact sheet](https://nssdc.gsfc.nasa.gov/planetary/factsheet/jupiterfact.html)). **[S]** At θ = 10° (20° across, an example), with the body as far from the sun as we are from ours (E_sun ≈ 113,000 lux, our 4.87 U): 0.538 × 0.030 = 0.016 of sunlight, about **1,800 lux**, near 2,800 times our Moon. **[C]** Under real strengths that is a grey day, not a night. It should be allowed to take the key light, and its 0.17 rad radius gives soft, noisier shadows (we ran a 0.12 rad sun before). **[I]** A giant farther from its sun gets less.
- **Cost:** a handful of ray-and-sphere tests on sky pixels only. **[I]**

## Meteors, comets, asteroid belts

- **Meteors.** [NASA](https://science.nasa.gov/solar-system/meteors-meteorites/facts/): several an hour on any clear night; the strongest showers reach 100 to 150 an hour in ideal conditions; some are brighter than Venus. **[S]** Draw a short streak along the sky, chosen by a hash of seed and World-clock time slot, so every player sees the same one. Showers get a common point they fly from. **[I]**
- **Comets.** A nucleus a few miles across, a coma that may reach hundreds of thousands of kilometres, and two tails blown away from the sun ([NASA](https://science.nasa.gov/solar-system/comets/facts/)). **[S]** The ion tail is straight and points away from the sun ([A&A 2025](https://www.aanda.org/articles/aa/pdf/2025/03/aa53458-24.pdf)); the dust tail is broad and curved, which Finson and Probstein's model explains ([a later thesis](https://discovery.ucl.ac.uk/id/eprint/1541019/7/kim_birkett_phd_thesis_copyright_material_removed.pdf)). **[S, from search excerpts]** For us: a point, a soft glow and two fans in `sky`, shaped by the sun direction and the orbit. **[I]**
- **Asteroid belts.** All asteroids together weigh less than the Moon, spread over more than a million bodies above 1 km ([NASA](https://science.nasa.gov/solar-system/asteroids/facts/)). **[S]** NASA's page does not give the spacing. From a Planet a belt is at most a few moving points, and any visible band is our own invention. Close by, the rocks can share the ring-interior code. **[I]** What they are in the game is [#610](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/610).

## What I did not find

- Any measured cost of two shadowed suns in a tracer like ours, or any low-end timing for the items here.
- A primary source with numbers for a real-time ring interior, or for flying into a gas giant.
- A real-time method for spinning black holes from a primary source. I did not search widely for one.
- The original Finson and Probstein 1968 papers, and a checked original of the ring slab formula.

## To decide later (not now)

- **#608:** one key light as today (only a wide, faint companion), or two true shadows (close pair). The first is much cheaper.
- **#608:** which sun drives the Grade.
- **#609:** whether nights under a gas giant are as bright as real light says.
- **#611:** a disc with Doppler lopsidedness, or an evened one as in the film.
