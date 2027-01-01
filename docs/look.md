# Look spec: crisp, clear and beautiful

This spec is where the look map, [A crisp and beautiful look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/462), ends. It gathers the decisions of 2026-12-21 and 2026-12-22 into one buildable spec. Why the look rests on real light is [ADR 0017](adr/0017-real-light-and-a-grade-for-the-mood.md). It changes only by PR.

- **Vocabulary:** [`CONTEXT.md`](../CONTEXT.md). Grade, Camera exposure, Golden hour, Moon, World clock, Weather, Material, Primary view, Reference view and Still are defined there.
- **Related specs:** [`clouds.md`](clouds.md) holds the clouds' shapes, Weather and shading targets. [`water.md`](water.md) holds the water's motion, colours and glint. Both take their light, air, Camera exposure and Grade from here.
- **Contracts:** ADR 0003 (determinism), ADR 0005 (the Reference view and its gate) and `AGENTS.md`, "Use the whole machine".
- **Status marks:** a section marked **Decided, not built yet** describes what we will build, not what `main` draws today. Its build ticket removes the mark when it lands, and corrects any number that changed on the way.

| Build ticket | Sections |
| --- | --- |
| [The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486) | The light, The air, Camera exposure, Tone and bloom, The Grade by day, Material brightness |
| [Specular](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/404) | Shine |
| [Clouds and water](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/487) | The look sections of `clouds.md` and `water.md` |
| [Moon precision](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/488) | Pre-exposure, under Night |
| [The night look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/490) | Night |
| [Crisp close shots](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/489) | Crisp close shots |

[A proper night](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/405) makes many lamps cheap to light, and is part of ADR 0005's contract rather than of the look.

## The aim

The Planet looks crisp and beautiful, not photoreal.

- **Clear days.** A blue sky, white clouds, neutral whites at noon, and far hills that turn blue with distance.
- **Real shade.** Ordinary shade (the forest floor, open land) is ¼ to ⅓ as bright on screen as sunlit ground, coloured by the sky. Deep under dense trees it only has to be clearly readable, judged by eye. Nothing glows by itself.
- **Moods come and go.** Golden hour is warm, dusk and night are violet, and mornings are hazy. Soft, pastel days are something the morning and the Weather bring, not the everyday look.
- **No visible grain** up close, moving or Still.
- **Crisp beats exact** in the Primary view: steady, slightly biased light is welcome where it removes grain, inside the FLIP limit below.

The references are shaderpack scenes: [This mod combo is absolutely unreal!](https://youtu.be/SiUAUMoZzMk) and [Pushing Voxy To Its LIMITS](https://youtu.be/3cSMmX3bTAY). Their frames stay local and are never committed.

## The rule: real light, and mood from the Grade

- The sun, the sky, the Moon and the emitters have real strengths relative to each other. One light unit U is about 7,200 cd/m².
- Mood comes from the time of day, the Weather and the Grade, never from a light multiplier or a painted haze colour.
- **One exception:** the night sky keeps a small faint glow, because real starlight would be black at the night limit.
- **Calmer sky light on land (#651):** by day the sky's light on everything but water is mixed 65% toward grey of the same brightness (`CALM_SKY`, `post.rs`), so that pale rock in shade reads as rock and not as water. None with the sun up to 10°, all of it from 30°. The sky itself, the haze, mirrors and water are not changed.
- Both views share all of it, and the whole display chain (Camera exposure, bloom, tone curve, Grade) runs before FLIP compares them.

## The light

- The sun and sky have physical strength. The sun's angular radius is **0.03 rad**, one constant for both views (it was 0.12). On the look sheet it looked the same in every view and cost less.
- The sky is Hillaire's atmosphere with Earth's ratios. It is never tinted.
- The sun's and the Moon's key light fades out as each sets behind the horizon.

## The air

- **Clear air:** Rayleigh 5.802 / 13.558 / 33.1 per Mm, and haze in two parts. The high part is a Mie layer of 3.996 scatter + 4.4 absorb per Mm, 1.2 km high, `mie_g` 0.77. The low part takes 30 per Mm of every colour at sea level, 600 m high, `g` 0.1. Of that it scatters 7 / 13 / 23 per Mm (red, green, blue) and absorbs the rest. A hill on low ground half-fades at about **13 km** (green light, level ground).
- **A light haze on clear days** (decided 2027-01-01, [#792](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/792), from pictures). It is the low part. It veils far ground and leaves the clear sky as it was. It is part of the one air model, so the sky, the sunlight, the clouds and the far ground agree. High ground is clearer than low ground.
  - It takes the same share of every colour from what is behind it, so far ground fades evenly.
  - It scatters blue far more than red, as a fine haze does. So the light it adds has about the colour of the clear sky. A haze that scatters all colours alike adds the sun's own colour in front of a blue sky: the horizon turned grey at noon and pink at golden hour.
  - The amounts are tuned, not measured: they are the ones that change the sky least.
  - Its `g` is low, so there is no glare round the sun. With the high part's 0.77, hills toward a low sun glared.
  - Held by a test: at noon, with a low sun and at golden hour, the sky 3° and more above the horizon keeps its brightness within 10% (5% overhead) and its colour within 3%.
- **Dawn haze:** around sunrise the high part of the haze is up to 3.5 times thicker. It takes the place of about half of the low part, which falls to 47%. A dawn then half-fades at about **12 km**: a third thicker than the dawn before the clear-day haze, and a little thicker than a clear day. It gathers from the sun at −18°, is thickest at sunrise and is clear again once the sun is 25° up. It depends only on the time of day and the sun's elevation, and evenings stay clear.
- **The Weather** thickens the high part (and thins the low part the same way) when it is humid, rainy or foggy (**decided, not built yet:** [Clouds 6a](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/344)). There is one haze model, not two.
- **No painted colour.** The haze's colour comes from what it scatters. Far hills are blue at noon, and the haze glows warm around a low sun by itself.
- **Caves:** the air does not know what is solid, so with little sky in view the air near the camera adds less light (all of it out to 50 m, none past 100 m), by the same weight as the Camera exposure below. Far air is left as it is.

| Share of a hill lost to haze (green, level ground) | 2 km | 5 km | 10 km | 20 km |
| --- | --- | --- | --- | --- |
| Before, noon | 16% | 35% | 58% | 82% |
| Dawn, before the clear-day haze | 8% | 19% | 35% | 58% |
| Clear day, before the clear-day haze | 4% | 10% | 20% | 36% |
| Dawn | 11% | 25% | 44% | 68% |
| Clear day | 10% | 23% | 41% | 65% |

These are computed from the coefficients, on low ground, and ignore the Planet's curvature. "Before, noon" is the older, thicker look.

## Camera exposure

- **Set from the light, not from the picture:**
  - `L_ref = 0.18 · (E_sun · max(sin elevation, 0) + E_sky) / π`
  - `EV100 = log2(L_ref · 100 / 12.5) - 0.5`, at most 15.6
  - `exposure = 1 / (1.2 · 2^EV100)`
  - The look sheet had EV100 14.85 at noon, 11.85 at golden hour and 9.99 at dusk.
- **Eye adaptation:** a trim measured from the picture moves it by at most **5 stops up and 2.5 down** by day, so a walk under the canopy opens up while open land keeps its setting. At 2.5 stops up, shade under trees stayed near black at noon. Once the sun is down it opens by at most **3.5** (fading in as the sun sinks from 6° to 3°): with 5, dusk under dense trees was brighter than noon and night looked like the day's shade. The trim aims the geometric mean luminance of the whole picture (every pixel, the sky too) at middle grey 0.18, and closes in on it with a time constant of 2.5 s. A pixel counts as no darker than 3 stops past the most the camera may open, so a black cave mouth on a quarter of a noon picture opens it by at most 2 stops.
- **A jump of the light** (the sun further than 2 degrees, or the light by more than 2 stops, in one frame; a running clock's light is measured without the twilight's fade, which alone moves it by more than that on the fastest day): nothing gathered under the old light is kept (the radiance cache, the denoiser's and upscaler's histories, the clouds' history and shadow map), and if it is the clock that jumped, the exposure is set at once, as on a first frame. A running clock never does this.
- **From space:** as the camera climbs out of the air, black pixels fade out of the metering, and the trim down grows until the camera can close 2.5 stops below the setting for the Planet's sunlit face (EV100 15), whatever the hour under it.
- **The night limit:** the camera never opens past **EV100 −2**, and the trim cannot go past that. Under a full moon the ground and the trunks can be read, and it is still clearly night.
- **One even evening:** left alone, the camera would make up for the failing light until it met the night limit, so the land stayed day-bright to 12° under and was black 3° later. Instead, from the horizon to 18° below it, the picture's brightness goes in even steps from what the day's metering would show to what the night will show (the light still to go, counted in stops above the night's own). Noon and midnight are unchanged.
- **Lamps do not blow out:** after dusk the camera also closes until the brightest 2% of the picture's pixels sit at 2.0 in linear light (as their geometric mean), by at most 6 stops under the night limit. It comes in over the first 5° of dusk and does nothing by day. It is measured from a histogram of the whole picture, so it moves smoothly as a lamp enters or leaves the view, at the adaptation's own speed.
- **Caves and closed rooms:** 256 rays from the camera measure the share of the sky it sees (water and foliage count as sky). Under a quarter of the sky, the less it sees, the more its setting moves from daylight to the night limit. A cave therefore looks the same at noon and at midnight. Near lamps or lava it darkens as far as it needs to, beyond 2.5 stops if necessary. An unlit cave is black.
- **Under a canopy** (#621): the same rays count the share that ends in foliage. From a fifth of them, and in full from 55%, the camera opens further: by up to **4 stops** by the Moon, by the Moon's share of the night's light, and by **0.35 stops** at the Golden hour, by day. It is the camera only: no light is added. Open land with a tree by it, caves, noon and nights with no Moon are unchanged. The highlights still close it for a lamp, and hold it to at most 4 stops over the night limit. By the Moon the Grade also lifts the darkest tones there, by up to four fifths; the sky's gaps and the bright tones of a lamp's pool keep theirs.

## Tone and bloom

- **Curve:** Lottes, with a 1.5, d 0.91, hdr_max 8, mid_in 0.26 and mid_out 0.32, then one sRGB encode. It replaces AgX as the game's curve.
- **Bloom:** `mix(scene, bloom, 0.03)`.
- **Order:** exposure, the Golden hour's white balance, the curve, the Grade and its vignette, then the sRGB encode.

## The Grade

The Grade changes how the image is shown, never the light.

| Time | The Grade | Status |
| --- | --- | --- |
| Always | Teal +0.10, gain 1.05, a shadow lift of 0.03 where daylight reaches, then a vignette. The lift is `v + 0.03 · (1 − v)⁴` in square-root space, faded out with the sky share, so an unlit cave stays black, and with the camera's height, so from the top of the air up space is black. Night adds to it (see Night) | Built |
| Noon | Neutral: whites stay white | Built |
| Golden hour | Clearly warm, rock in shade too, and no brighter: white balance 0.98 / 1 / 0.95 and slope 1.175 / 0.99 / 0.81 (red, green, blue), fitted to the mock-up we picked. In full with the sun 0° to 10° up, gone above 30° and below −6°, and none in caves | Built |
| Night | Violet in the sky, far haze and water's sky mirror; silver-blue, muted ground where the sky reaches. Both come with the dark, a little behind it: from nothing at the horizon to full with the sun 18° under, as the 1.5 power of the way there (about a fifth at 6°, half at 11°). None by day and none in caves. See Night | Built |

## Material brightness

- Each Material's albedo is the geometric mean of its real-world value and its value before this spec. Over the natural Materials that comes to **1.5 times real**, and over all the changed Materials to 1.46 times. Fully real albedos left the forest floor too dark (shade at 0.10 of sunlit).
- The real values are in [the albedo research](research/material-albedo.md).
- Water's colours are set in [`water.md`](water.md).

## Shine

- **Only polished things shine:** crystals, ice, packed ice, obsidian, marble, the metals and mud. A non-metal's shine fades from roughness **0.4** and is gone by **0.6**, so rock, snow, sand, wood and leaves are matte in both views. Metals keep theirs at any roughness. Glass has none while it is drawn opaque. Lava (0.7) and the molten core (0.8) are matte.
- **Traced mirrors** are for very smooth surfaces only, on machines with ray queries and the video memory for them, fading out between roughness **0.05 and 0.2**. Elsewhere and for rougher surfaces a soft sky shows where the place sees the sky, and the light of the surfaces around where it does not.
- **Steady:** the Primary view uses one fixed mirror ray and a sun highlight from a formula, with no random rays. The Reference view stays exact.
- **Two shortcuts to judge by eye:** how much sky a place sees comes from the light cache, so it changes in blocks and settles over a few frames; and a rough reflection of the sky does not show clouds.
- A rough metal takes one average of the light around it, not the light from the one direction it mirrors, so it is still bluer than the Reference, most at golden hour.
- Water keeps its own mirror (ADR 0014).

## Night

No light is tinted at night either: the violet and the silver-blue are the Grade's. Nothing here has been judged by eye on the GPU PC yet, so the strengths marked *to settle* may move.

- **Dark but readable:** a violet sky over silver-blue ground. The night limit above sets how dark, and the camera counts the night's light as it is.
- **The Moon** gives about **0.65 lux** (2.8e-5 U above the air, neutral), less by its phase. That is brighter than a real one (0.05 to 0.3 lux), so that you can walk by it; twice as much again would move the camera off its night limit. A low Moon lights the ground less and warmer than a high one, as the air makes it. Its radius is 0.03 rad, larger than life, until its orbit sets the size. Its disc is exactly as bright as gives that light, so at night it clips to white and by day it is barely there; a faint halo (0.3% of the disc) goes round it.
- **Twilight ends:** the sun's light leaves the air between 6° and 18° below the horizon, as it does on Earth (16 stops of fade, *to settle*). This Planet has 31 km of air over a 100 km radius, so without the fade the midnight sky stays as bright as Earth's dusk and drowns the Moon and stars. Seen from above the air, the lit limb is not faded.
- **The night sky's glow:** 2e-6 U at the horizon and 1.2e-6 U at the zenith, neutral (*to settle*). Stars are 1e-5 to 9e-5 U.
- **The violet** (*to settle*) multiplies the camera's view of the sky, the haze and water's mirror of the sky by (2.2, 0.35, 3.6), which keeps their luminance. Bounce light does not read it, and glossy reflections are not tinted.
- **The silver-blue ground** (*to settle*): dim pixels (all of it below 0.04 after exposure, none above 0.25) go 65% of the way to (0.83, 1.01, 1.40) times their own luminance, as eyes see by night. Bright things, such as lamp pools, lava and the Moon, keep their colour.
- **Moonlit land is blue** (*to settle*): as more of the night's light is the Moon's, land goes up to 82% of the way instead, to a bluer (0.64, 1.015, 1.92), and ground up to 0.3 after exposure takes all of it (none above 0.9), so that snow under a high full Moon takes it too. The air reddens the Moon's light, so a milder tint left lit ground grey. The sky and the stars do not take it, and nor does land lit warmer than the Moon (arriving red over blue from 1.3 to 2.0 times the key light's), so a warm lamp's pool stays warm. It is the Grade's: the light itself is not changed.
- **Shadows are dark, not black** (*to settle*): the shadow lift above gains up to 0.04 more, as the night comes (the night Grade's own way there, unmuted), as silver-blue as the muting. With a full Moon 25° up, open ground reads about 56 of 255 and a trunk that stands against the Moon about 28 (26 and 19 at new Moon); without the lift such a trunk read 6 under a weaker Moon, which looked like a hole. None by day, none in caves.
- **The shadow's handoff** between the sun and the Moon (ADR 0005) is over a lead of 0.0005 U by day, divided by the pre-exposure scale at night.
- **Pre-exposure** ([Moon precision](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/488)): light this weak loses precision in half-float images, so they store light already scaled by the Camera exposure, by its whole stops, from none by day to at most 10 (×1024). It changes nothing you can see. The handoff above, the denoiser's floors and the light cache's smallest step follow the same scale. At ×1024 an image holds at most about 64 U; the brightest emitter (the molten core, 12 U) is under it.
- **No Moon:** the ground is nearly black, and the skyline shows against the faint starry sky.
- **Forest nights** (#621, *to settle*): under a full Moon a forest is dim, with trunks and the ground close by just visible; with no Moon it stays nearly black, so lamps matter. See Camera exposure.
- **The Moon in water** is a path of flecks on the ripples under it ([`water.md`](water.md)).
- **Emitters** have real strengths, per Material, in U:

| Material | Strength | What it looks like |
| --- | --- | --- |
| Lamps (white, warm and coloured) | 0.17 (about 900 cd/m²) | A 20 cm lamp matches full moonlight at about 7.5 m. Its face clips to white at night |
| Hue crystals | 0.002 | Soft glows that barely show in daylight |
| Crystal | 0.0008 | The same |
| Glowing mushroom | 0.0005 | The same |
| Glowing moss | 0.0002 | The same |
| Lava | 8 | Much brighter than a lamp: clips to white in the open at night, orange in a cave where the camera closes down |
| Molten core | 12 | The same |

## Crisp close shots

**Built** ([Crisp close shots](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/489)): the scores, and more bounce rays near the camera. Where a surface's Voxel covers 2 traced pixels or more, up to every one of them traces a bounce ray, on a machine above the low end and while the GPU has the time. The denoiser no longer loses dim light or leaves dots where few samples are bright, and the upscaled image is sharpened (RCAS at 0.5, after the upscaler, never in its history). Blue-noise sampling was tried and is not used: after the denoiser it made the sun's shadows no better, and on the bounce it doubled the noise from one frame to the next.

- **FLIP stays at most 0.05** in the gated views (ADR 0005), judged through the new display chain. It is not enough alone: a rock face at 0.041 still showed blotches.
- **Three scores beside it:** blotches when Still, lost fine texture, and flicker in motion. They are recorded first. Once you approve the shots by eye, each score plus a small margin blocks merges.
- **Built in this order:** more bounce rays near the camera (up to 1 per traced pixel), denoiser fixes, then sharpening. More shadow rays and a higher render scale are not used, because they barely changed the grain.
- **Budget on the 4090:** at most 4 ms extra at 1440p, with the whole frame under 16.7 ms.

## The low end

The low end draws the same picture: the same light, air, Camera exposure, curve, Grade, caves and night. It saves in these places only:

- bloom gets cheaper first, if the display chain costs too much
- 1 bounce ray per 2×2 traced pixels, so more blotches are accepted, with the same denoiser fixes
- sun highlights and soft reflections, but no traced mirrors
- the 64 × 32 sky table for clouds reflected in water; strong machines use a larger one

## Approved by eye

Each build ticket shows its shots beside the look board before it merges. The frames stay local.

| Ticket | Shots |
| --- | --- |
| [The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486) | The look sheet's seven views at noon (60°), golden hour (6°) and dusk (−2°), plus one far view at dawn |
| [Specular](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/404) | Crystal cave, ice in sun, a metal and marble build, a mud bank, and a mountain range with no sheen, each at noon and golden hour |
| [Clouds and water](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/487) | Cumulus from the ground at noon, sunset and night; clouds from above at noon; far ridges at noon and dawn; a lake at noon; the sea at golden hour |
| [The night look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/490) | Open moonlit land, forest, water with the Moon, warm lamps in the dark, and a crystal cave at noon and midnight |
| [Crisp close shots](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/489) | Rock face, ground half in shade, ground cover, tree trunk with leaves, and forest interior in deep shade, each at noon and golden hour, Still and at a slow walk |

At the new light's landing, shade on the forest floor must be ¼ to ⅓ of sunlit at noon, and shade deep under dense trees must be clearly readable, by eye. If either misses, or FLIP does, the work stops and we decide together.

## Not in this look

- Low mist comes with [Clouds 6a](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/344), and sunbeams with M1b-2's volumetric fog.
- Nothing here changes a Voxel or the generator.

## Where each decision came from

- [The look sheet](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/469): light, exposure, curve, Grade, sun size and albedos
- [Crisp close shots](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/470): the FLIP gate, the scores and the budget
- [Night on the new look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/471): night, the Moon, emitters and caves
- [Specular on the new look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/472): what shines
- [Clouds, haze and water under the new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/473): the air, clouds and water
- [The build plan](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/484): the order, the goldens and the low end
- [Write the look down](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/485): the words, and this document
