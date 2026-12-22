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
- **Real shade.** Shade is ¼ to ⅓ as bright as sunlit ground, coloured by the sky. Nothing glows by itself.
- **Moods come and go.** Golden hour is warm, dusk and night are violet, and mornings are hazy. Soft, pastel days are something the morning and the Weather bring, not the everyday look.
- **No visible grain** up close, moving or Still.
- **Crisp beats exact** in the Primary view: steady, slightly biased light is welcome where it removes grain, inside the FLIP limit below.

The references are shaderpack scenes: [This mod combo is absolutely unreal!](https://youtu.be/SiUAUMoZzMk) and [Pushing Voxy To Its LIMITS](https://youtu.be/3cSMmX3bTAY). Their frames stay local and are never committed.

## The rule: real light, and mood from the Grade

- The sun, the sky, the Moon and the emitters have real strengths relative to each other. One light unit U is about 7,200 cd/m².
- Mood comes from the time of day, the Weather and the Grade, never from a light multiplier or a painted haze colour.
- **One exception:** the night sky keeps a small faint glow, because real starlight would be black at the night limit.
- Both views share all of it, and the whole display chain (Camera exposure, bloom, tone curve, Grade) runs before FLIP compares them.

## The light

**Decided, not built yet** ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)).

- The sun and sky have physical strength. The sun's angular radius is **0.03 rad**, one constant for both views (it was 0.12). On the look sheet it looked the same in every view and cost less.
- The sky is Hillaire's atmosphere with Earth's ratios. It is never tinted.

## The air

**Decided, not built yet** ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)).

- **Clear air:** Rayleigh 5.802 / 13.558 / 33.1 per Mm, and one Mie layer of 3.996 scatter + 4.4 absorb per Mm, 1.2 km high, `mie_g` 0.77. A hill half-fades at about **32 km** (green light, level ground).
- **Dawn haze:** around sunrise the same Mie layer is about 3.5 times thicker, for a half-fade of about **16 km**. It is clear again once the sun is about 25° up. It is a pure function of the time of day, and evenings stay clear.
- **The Weather** thickens the same layer when it is humid, rainy or foggy ([Clouds 6a](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/344)). There is one haze model, not two.
- **No painted colour.** Far hills are blue at noon, and the haze glows warm around a low sun by itself.

| Share of a hill lost to haze (green, level ground) | 2 km | 5 km | 10 km | 20 km |
| --- | --- | --- | --- | --- |
| Before, noon | 16% | 35% | 58% | 82% |
| Dawn | 8% | 19% | 35% | 58% |
| Clear day | 4% | 10% | 20% | 36% |

These are computed from the coefficients and ignore the Planet's curvature.

## Camera exposure

**Decided, not built yet** ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)).

- **Set from the light, not from the picture:**
  - `L_ref = 0.18 · (E_sun · max(sin elevation, 0) + E_sky) / π`
  - `EV100 = log2(L_ref · 100 / 12.5) + 0.5`
  - `exposure = 1 / (1.2 · 2^EV100)`
  - The look sheet had EV100 14.85 at noon, 11.85 at golden hour and 9.99 at dusk.
- **Eye adaptation:** a trim measured from the picture moves it by at most **±2.5 stops**, so a walk under the canopy opens up while open land keeps its setting.
- **The night limit:** the camera never opens past **EV100 −1**, and the trim cannot go past that.
- **Caves and closed rooms:** the less sky reaches the camera, the more its setting moves from daylight to the night limit. A cave therefore looks the same at noon and at midnight. Near lamps or lava it darkens as far as it needs to, beyond 2.5 stops if necessary. An unlit cave is black.

## Tone and bloom

**Decided, not built yet** ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)).

- **Curve:** Lottes, with a 1.5, d 0.91, hdr_max 8, mid_in 0.26 and mid_out 0.32, then one sRGB encode. It replaces AgX as the game's curve.
- **Bloom:** `mix(scene, bloom, 0.03)`.

## The Grade

The Grade changes how the image is shown, never the light.

| Time | The Grade | Status |
| --- | --- | --- |
| Always | Teal +0.10, gain 1.05, then a vignette | Decided, not built yet ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)) |
| Noon | Neutral: whites stay white | Decided, not built yet ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)) |
| Golden hour | A warm white balance and slope, scaled by the sun's elevation and strongest below about 10° | Decided, not built yet ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)) |
| Night | Violet in the sky, far haze and reflections; silver-blue, muted ground, scaled by the sun's elevation | Decided, not built yet ([The night look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/490)) |

## Material brightness

**Decided, not built yet** ([The new light](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/486)).

- Each Material's albedo is the geometric mean of its real-world value and its value before this spec, about **1.35 times real**. Fully real albedos left the forest floor too dark (shade at 0.10 of sunlit).
- The real values are in [the albedo research](https://github.com/theHimanshuShekhar/bhayanakvoxel/blob/research/material-albedo/docs/research/material-albedo.md).
- Water's colours are set in [`water.md`](water.md).

## Shine

**Decided, not built yet** ([Specular](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/404)).

- **Only polished things shine:** crystals, ice, packed ice, obsidian, marble, the metals and mud. The shine is gone by roughness **0.6**, so rock, snow, sand, wood and leaves are matte in both views. Metals keep theirs at any roughness.
- **Traced mirrors** are for very smooth surfaces only, fading out between roughness **0.05 and 0.2**. Rougher ones reflect a soft sky and the bounce light.
- **Steady:** the Primary view uses one fixed mirror ray and a sun highlight from a formula, with no random rays. The Reference view stays exact.
- Water keeps its own mirror (ADR 0014).

## Night

**Decided, not built yet** ([The night look](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/490), after [Moon precision](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/488)). No night has been rendered under the new light, so these are starting points to settle by eye.

- **Dark but readable:** a violet sky over silver-blue ground. The night limit above sets how dark.
- **The Moon** gives about **0.16 lux** (about 7e-6 U). Its radius is 0.03 rad, larger than life, until its orbit sets the size.
- **Pre-exposure:** light this weak loses precision in half-float images, so they store light already scaled by the Camera exposure.
- **No Moon:** the ground is nearly black, and the skyline shows against the faint starry sky.
- **Emitters** have real strengths, per Material:
  - a 20 cm lamp matches full moonlight at about 15 m (about 900 cd/m²)
  - a torch matches it at about 10 m (about 15 cd)
  - lava is much brighter than lamps
  - crystals, mushrooms and moss are soft glows that barely show in daylight

## Crisp close shots

**Decided, not built yet** ([Crisp close shots](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/489)).

- **FLIP stays at most 0.05** in the gated views (ADR 0005), judged through the new display chain. It is not enough alone: a rock face at 0.041 still showed blotches.
- **Three scores beside it:** blotches when Still, lost fine texture, and flicker in motion. They are recorded first. Once you approve the shots by eye, each score plus a small margin blocks merges.
- **Built in this order:** more bounce rays near the camera (up to 1 per traced pixel), blue-noise sampling, denoiser fixes, then sharpening. More shadow rays and a higher render scale are not used, because they barely changed the grain.
- **Budget on the 4090:** at most 4 ms extra at 1440p, with the whole frame under 16.7 ms.

## The low end

The low end draws the same picture: the same light, air, Camera exposure, curve, Grade, caves and night. It saves in these places only:

- bloom gets cheaper first, if the display chain costs too much
- 1 bounce ray per 2×2 traced pixels, so more blotches are accepted, with the same blue noise and denoiser fixes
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

At the new light's landing, shade on the forest floor and under the canopy must be ¼ to ⅓ of sunlit at noon. If it misses, or FLIP does, the work stops and we decide together.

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
