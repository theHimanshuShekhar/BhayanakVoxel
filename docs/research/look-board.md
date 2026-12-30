# Look board: shaderpack frames and photos per scene type

Research for ticket #467 (map #462: a crisp, beautiful look, no grain, no glow, physical base plus a grade). It lists reference frames for nine scene types, with notes on what makes each work. We judge our renders against the targets at the end.

No images are committed here. This file holds links (a video link with a timestamp, or a Wikimedia Commons page with its licence) and notes only. The frames themselves are saved on the dev box in `/home/hshekhar/lookboard/<scene>/`, and `/home/hshekhar/lookboard/index.html` shows them grouped by scene with the same notes. They are for judging only and are never published.

## Sources and caveats

- Frames are 720p downloads. At native size none of them show visible grain; the shaderpacks lean on temporal denoising, which we do not copy, only the clean result.
- The first reference video mixes two packs. On-screen labels say "eclipse" around 5:46 and 6:07 and "comp unbound w/euphoria patches" later. Frames from it are marked as the mixed pair where we cannot tell which pack made them. Two other videos do not name their pack.
- Shaderpacks add art direction (bloom, lens flare, tint). We take structure (colour of shade, haze, contrast) and leave out flare and glow.
- Real photos come from Wikimedia Commons, with licences in the list below. Real dusk and moonlight are used because the shaderpack footage for those two is thin.

### Videos

| Video | Pack | Link |
|---|---|---|
| Photon Ultra via Voxy | Photon Ultra via Voxy (reference video 2) | https://youtu.be/3cSMmX3bTAY |
| Eclipse and Complementary Unbound + Euphoria Patches | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | https://youtu.be/SiUAUMoZzMk |
| Can a RTX 5090 Manage ULTRA REALISTIC Minecraft 4K? Distant Horizon, Photon, Patrix x128 | Photon with Distant Horizons | https://youtu.be/U3juvAFMQow |
| This Minecraft Shader is INSANE! (Eclipse Shader), MinecraftDailyCinematic | Eclipse | https://youtu.be/piNu4uBl4j0 |
| Photon Shader 4K cinematic, CosmicNexus | Photon | https://youtu.be/gMLFZMBK-ZQ |
| Sunset, Complementary Unbound, Mine Frame | Complementary Unbound | https://youtu.be/GSq1wBsMNvY |
| Sunset, Photon, Mine Frame | Photon | https://youtu.be/RYkjva2OvyE |
| This is Minecraft (Distant Horizons 2.0), Memonic | pack not named, Distant Horizons | https://youtu.be/UtTOK15RBrk |
| Minecraft Shaders Day and Night, Talf | pack not named (older shaderpack) | https://youtu.be/6a8zkhsU3ls |

Not used: JBuilds Eclipse + Voxy (https://youtu.be/qTW-iIKAXXY, mostly interiors and settings), Euphoria Patches feature video (https://youtu.be/_iYCwzlGo38, UI screens), Euphoria blocklight clip (https://youtu.be/onb7BZcHu1Y), Cosmic Nexus Bliss clip (https://youtu.be/HaOaUwbsmdc, no usable frames), and a settings video (https://youtu.be/wLvZFy804fw).

### Photos

| Photo | Licence | Page |
|---|---|---|
| Albufeira Twilight (1140676049).jpg | CC BY-SA 2.0 | https://commons.wikimedia.org/wiki/File:Albufeira_Twilight_(1140676049).jpg |
| An island in the twilight (2600404985).jpg | CC BY-SA 2.0 | https://commons.wikimedia.org/wiki/File:An_island_in_the_twilight_(2600404985).jpg |
| Atardecer, nubes y montañas.JPG | CC BY-SA 4.0 | https://commons.wikimedia.org/wiki/File:Atardecer,_nubes_y_monta%C3%B1as.JPG |
| After sunset at Qurum Beach.jpg | CC BY-SA 4.0 | https://commons.wikimedia.org/wiki/File:After_sunset_at_Qurum_Beach.jpg |
| A moonlit night.jpg | CC0 | https://commons.wikimedia.org/wiki/File:A_moonlit_night.jpg |
| Algiers bay lightened by moon light.jpg | CC BY-SA 4.0 | https://commons.wikimedia.org/wiki/File:Algiers_bay_lightened_by_moon_light.jpg |
| 12am photos 22.jpg | CC0 | https://commons.wikimedia.org/wiki/File:12am_photos_22.jpg |

Attribution: CC BY and CC BY-SA need the author credit if we ever reuse a photo; the author is on each Commons page. We only link to them here.

## Frames per scene

### Noon open ground

| Frame | Pack | Notes |
|---|---|---|
| [3cSMmX3bTAY at 2:29](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=149s) | Photon Ultra via Voxy (reference video 2) | Strongest noon frame. Saturated mid-blue sky, dense white cumulus with soft grey-blue bases, red-rock shore, lake reflecting sky and clouds. Contrast: high but with no crushed blacks; shade stays lifted and blue-tinted. Haze: light, only the far ridge fades. Water: clear sky reflection, darker blue in depth. |
| [SiUAUMoZzMk at 0:52](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=52s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Blue lake and mountains under crisp cumulus. Saturation moderate and even (sky high, ground medium). Neutral whites, no yellow cast. Distance fades to pale blue, so depth reads from haze, not from fog. Water: flat blue with soft cloud reflection. |
| [SiUAUMoZzMk at 3:19](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=199s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Tree shade over grass beside a lake. Shadow edges are crisp near the caster and stay hard on flat ground. Shade is dark green-blue, never grey or black, with some bounce from lit grass. |
| [U3juvAFMQow at 5:37](https://www.youtube.com/watch?v=U3juvAFMQow&t=337s) | Photon with Distant Horizons | Grass and tree shadow. Sunlit grass is a rich yellow-green, shadow is a cool deep green. Shows the sun/shade temperature split at noon. |

### Forest floor up close (1-3 m)

| Frame | Pack | Notes |
|---|---|---|
| [3cSMmX3bTAY at 4:13](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=253s) | Photon Ultra via Voxy (reference video 2) | Best close-ground frame. Sunlit grass with dappled shade. Shade is blue-green and roughly a quarter to a third of the lit brightness, so detail is still readable. Shadow edge: crisp, slightly softened at the leaf canopy. Saturation: high in lit patches, medium in shade. |
| [3cSMmX3bTAY at 3:34](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=214s) | Photon Ultra via Voxy (reference video 2) | Canopy light with leaf shadows on the ground. Shows how leaf gaps make small bright patches and the rest stays mid-dark, with colour from bounce, not grey. |
| [U3juvAFMQow at 3:32](https://www.youtube.com/watch?v=U3juvAFMQow&t=212s) | Photon with Distant Horizons | Forest floor and trunks. Dark but not black, warm brown trunks lit from the side, green shade. Little haze at this range. |
| [6a8zkhsU3ls at 0:22](https://www.youtube.com/watch?v=6a8zkhsU3ls&t=22s) | pack not named (older shaderpack) | Close trees and ground in an older pack. Lower detail, but shade is a blue-green tint, again not neutral grey. |

### Cliff or rock face up close

| Frame | Pack | Notes |
|---|---|---|
| [6a8zkhsU3ls at 0:58](https://www.youtube.com/watch?v=6a8zkhsU3ls&t=58s) | pack not named (older shaderpack) | Close cliff faces. Hard shadow edge where the sun grazes the rock, shade is blue-black but still shows the block pattern. Contrast is the highest of any scene. |
| [6a8zkhsU3ls at 1:07](https://www.youtube.com/watch?v=6a8zkhsU3ls&t=67s) | pack not named (older shaderpack) | Second close cliff frame. Sun-lit face is warm tan, shade is cool. Edges stay sharp, no blur at the contact. |
| [3cSMmX3bTAY at 2:55](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=175s) | Photon Ultra via Voxy (reference video 2) | Red canyon under a blue sky. Warm lit rock against saturated blue sky gives strong complementary contrast. Shade side is dark red-brown, not black. Light haze on the far wall. |
| [piNu4uBl4j0 at 3:07](https://www.youtube.com/watch?v=piNu4uBl4j0&t=187s) | Eclipse | Stone texture under soft overcast. The counter-example: no hard shadow, low contrast, desaturated grey. Useful to judge the cloudy case. Shows material variation (cracks, moss tint) carrying the look. |

### Far mountains with haze

| Frame | Pack | Notes |
|---|---|---|
| [SiUAUMoZzMk at 2:16](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=136s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Best haze frame. Layered ridges, each lighter and bluer than the one in front. Saturation falls with distance, value rises, colour goes toward the sky blue. Visibility is long (tens of chunks). |
| [SiUAUMoZzMk at 1:13](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=73s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Valley with snow-topped ridges. Haze is lightly blue-white, shadow side of far peaks is still readable. No fog wall at the edge of the far terrain. |
| [U3juvAFMQow at 4:22](https://www.youtube.com/watch?v=U3juvAFMQow&t=262s) | Photon with Distant Horizons | Snow peak with clouds. Lit snow is near white, shadowed snow is clearly blue. Peak sits against a darker sky near the zenith. |
| [UtTOK15RBrk at 0:23](https://www.youtube.com/watch?v=UtTOK15RBrk&t=23s) | pack not named, Distant Horizons | Backlit golden haze over far terrain. Haze glows warm toward the sun, and the ridge nearest the sun is close to silhouette. |
| [piNu4uBl4j0 at 0:33](https://www.youtube.com/watch?v=piNu4uBl4j0&t=33s) | Eclipse | Eclipse mountain haze. Blue-grey, low saturation, softer than the others. Reads as moist air. |

### Golden hour

| Frame | Pack | Notes |
|---|---|---|
| [3cSMmX3bTAY at 0:19](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=19s) | Photon Ultra via Voxy (reference video 2) | Strongest golden frame. Low golden mist over a lake, warm orange-white sky, glitter column on the water. Shadows long and soft-edged, shade blue-green. Saturation medium, warmth comes from the light and sky, not from a global orange tint. |
| [3cSMmX3bTAY at 0:45](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=45s) | Photon Ultra via Voxy (reference video 2) | Fog with god rays through trees. Rays are soft, thin and bright only near the sun; they do not wash the whole frame. |
| [GSq1wBsMNvY at 0:12](https://www.youtube.com/watch?v=GSq1wBsMNvY&t=12s) | Complementary Unbound | Complementary sunset over a lake. Purple-pink water against orange sky. Water takes the sky colour; shade goes violet. |
| [RYkjva2OvyE at 0:12](https://www.youtube.com/watch?v=RYkjva2OvyE&t=12s) | Photon | Photon sunset over a lake. Warmer and more orange than Complementary, same structure: bright horizon, reflected sky, dark foreground. |
| [SiUAUMoZzMk at 5:04](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=304s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Low sun over forest. Orange rim on lit leaves, blue-green shade, long shadows. |
| [gMLFZMBK-ZQ at 2:28](https://www.youtube.com/watch?v=gMLFZMBK-ZQ&t=148s) | Photon | Cherry tree backlit at sunset. Rim light on leaves, deep shade side. Shows translucent leaves lit from behind. |

### Dusk

| Frame | Pack | Notes |
|---|---|---|
| [Albufeira Twilight (1140676049).jpg (CC BY-SA 2.0)](https://commons.wikimedia.org/wiki/File:Albufeira_Twilight_(1140676049).jpg) | Wikimedia Commons photo | Real photo. Horizon band goes yellow-orange, up to clear blue. Sea reflects the sky; beach and cliff are dark but readable, with small warm artificial lights. |
| [An island in the twilight (2600404985).jpg (CC BY-SA 2.0)](https://commons.wikimedia.org/wiki/File:An_island_in_the_twilight_(2600404985).jpg) | Wikimedia Commons photo | Real photo. Peach-pink sky, far island in blue-violet haze, sea blue-grey. Very low contrast, saturation low, haze heavy. A strong target for distance at dusk. |
| [Atardecer, nubes y montañas.JPG (CC BY-SA 4.0)](https://commons.wikimedia.org/wiki/File:Atardecer,_nubes_y_monta%C3%B1as.JPG) | Wikimedia Commons photo | Real photo. Cumulus lit pink-white from below the horizon, volcanic hills in warm rose, ground still lit. Lit side warm, underside violet-blue. |
| [After sunset at Qurum Beach.jpg (CC BY-SA 4.0)](https://commons.wikimedia.org/wiki/File:After_sunset_at_Qurum_Beach.jpg) | Wikimedia Commons photo | Real photo. Teal-blue after-sunset sky, near-black structure, lamp-lit water streaks. Shade is deep teal, not neutral black. |
| [gMLFZMBK-ZQ at 2:19](https://www.youtube.com/watch?v=gMLFZMBK-ZQ&t=139s) | Photon | Shaderpack. Dark foreground silhouettes, saturated orange sun at the horizon, small orange clouds. The best shaderpack dusk, but foreground detail is lost. |
| [6a8zkhsU3ls at 2:19](https://www.youtube.com/watch?v=6a8zkhsU3ls&t=139s) | pack not named (older shaderpack) | Shaderpack. Purple sun with lens flare. Flare is the part we should not copy (we want no glow). |

### Moonlit night

| Frame | Pack | Notes |
|---|---|---|
| [6a8zkhsU3ls at 2:28](https://www.youtube.com/watch?v=6a8zkhsU3ls&t=148s) | pack not named (older shaderpack) | Blue-black scene, moon disc and stars, low saturation, shapes still readable. Shade is dark blue, not black. No grain. |
| [6a8zkhsU3ls at 1:52](https://www.youtube.com/watch?v=6a8zkhsU3ls&t=112s) | pack not named (older shaderpack) | Moonlit terrain. Terrain edges show against a lighter sky, so silhouette reads. |
| [piNu4uBl4j0 at 6:25](https://www.youtube.com/watch?v=piNu4uBl4j0&t=385s) | Eclipse | Eclipse. Moon with aurora and cloud lit from behind. Clouds carry the structure at night. |
| [UtTOK15RBrk at 0:25](https://www.youtube.com/watch?v=UtTOK15RBrk&t=25s) | pack not named, Distant Horizons | Star trails over terrain. Good star density, black sky, dim blue land. |
| [A moonlit night.jpg (CC0)](https://commons.wikimedia.org/wiki/File:A_moonlit_night.jpg) | Wikimedia Commons photo | Real photo. Moon through branches. Real night has a very dark ground and a bright disc; the moon looks hard-edged with a thin soft halo in thin cloud. |
| [Algiers bay lightened by moon light.jpg (CC BY-SA 4.0)](https://commons.wikimedia.org/wiki/File:Algiers_bay_lightened_by_moon_light.jpg) | Wikimedia Commons photo | Real photo. Moon path on the sea, sky deep blue-violet, dark land. Water has a single bright glitter column. |
| [12am photos 22.jpg (CC0)](https://commons.wikimedia.org/wiki/File:12am_photos_22.jpg) | Wikimedia Commons photo | Real photo. Moon in cloud, silhouetted trees, almost no ground detail. Shows the extreme case: bright disc, near-black shade. |

### Cumulus clouds

| Frame | Pack | Notes |
|---|---|---|
| [3cSMmX3bTAY at 2:16](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=136s) | Photon Ultra via Voxy (reference video 2) | Blue-sky cumulus over a lake. White tops, soft grey-blue bases, sharp upper outlines, gradual lower shading. |
| [SiUAUMoZzMk at 0:10](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=10s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Aerial puffy cumulus. Clear volume and a flat-ish base. Bright rims where thin. |
| [3cSMmX3bTAY at 2:03](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=123s) | Photon Ultra via Voxy (reference video 2) | Golden-hour clouds, pink and orange lit from below, grey-violet bases. |
| [3cSMmX3bTAY at 1:11](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=71s) | Photon Ultra via Voxy (reference video 2) | Clouds at golden hour, warm tops, cooler bases. |
| [Atardecer, nubes y montañas.JPG (CC BY-SA 4.0)](https://commons.wikimedia.org/wiki/File:Atardecer,_nubes_y_monta%C3%B1as.JPG) | Wikimedia Commons photo | Real photo (also under dusk). A single cumulus at dusk: bright pink-white top, deep violet base, sharp cauliflower edge. |

### Lake or sea

| Frame | Pack | Notes |
|---|---|---|
| [3cSMmX3bTAY at 2:29](https://www.youtube.com/watch?v=3cSMmX3bTAY&t=149s) | Photon Ultra via Voxy (reference video 2) | Calm mirror reflection of sky, clouds and shore. Edge of reflection fades with ripple. |
| [SiUAUMoZzMk at 2:58](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=178s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Aerial lake with sun glitter, deep blue. Colour deepens with depth, sparkle sits in a column below the sun. |
| [SiUAUMoZzMk at 4:22](https://www.youtube.com/watch?v=SiUAUMoZzMk&t=262s) | Eclipse and Complementary Unbound + Euphoria Patches (reference video 1; the pack changes mid-video, on-screen labels at 5:46 and 6:07 say Eclipse) | Turquoise shallows over sand, deep blue beyond, green forest on the shore. Colour from depth is the key read. |
| [GSq1wBsMNvY at 0:12](https://www.youtube.com/watch?v=GSq1wBsMNvY&t=12s) | Complementary Unbound | Sunset water carrying sky colour, purple-pink, soft ripples. |
| [piNu4uBl4j0 at 2:01](https://www.youtube.com/watch?v=piNu4uBl4j0&t=121s) | Eclipse | Calm lake reflecting a rainbow. Very smooth surface, clean reflection. |
| [piNu4uBl4j0 at 6:47](https://www.youtube.com/watch?v=piNu4uBl4j0&t=407s) | Eclipse | Eclipse water with fog and glitter. Glitter fine and bright, fog softens the shore. |

## What the references have in common

Targets we can judge renders against, per scene.

### Noon open ground

- Sky: saturated mid-blue, whites neutral (no yellow or pink cast). Cumulus have bright tops and grey-blue bases.
- Sun shadows are hard-edged near the caster. Shade is blue-tinted and readable: about a quarter to a third of the lit value, never black.
- Saturation is moderate and even: sky highest, ground medium, distance lowest.
- Light haze only. Far ridges fade to pale blue; nothing is washed out near the camera.
- No grain and no glow around the sun or bright surfaces.

### Forest floor up close (1-3 m)

- Lit patches are rich yellow-green, shade is cool blue-green. Shade is lifted by bounce, so bark and grass detail still reads in it.
- Dappled shade: crisp shapes, slightly softer where light passes through the canopy. Bright patches stay small.
- No visible haze at 1-3 m. Contrast comes from the sun/shade split, not from fog or bloom.
- Leaves facing the sun are brighter than leaves in shade, and thin leaves glow a little when lit from behind.

### Cliff or rock face up close

- Highest contrast of any scene: a sunlit face next to a hard-edged shadow.
- Shade on rock is cool and dark but still shows the block or crack pattern (a dark blue-grey, not black).
- Lit rock is warm and desaturated for stone, saturated for red or tan rock; the blue sky gives the complementary pop.
- Under overcast, contrast drops and the material variation (cracks, tint, moss) must carry the look; it should stay crisp, not grey mush.

### Far mountains with haze

- Each ridge is lighter, bluer and less saturated than the one in front. Layers should be countable.
- Haze colour follows the sky: blue at noon, warm toward the sun at golden hour. Haze thins with height.
- Shadowed faces of far terrain stay readable; snow in shade is blue, snow in sun is near white.
- Terrain meets the sky with a soft, hazy edge and no hard fog wall or visible cut-off.

### Golden hour

- Warmth comes from the sun and the horizon sky, not a global orange tint. Mid-frame whites stay near neutral.
- Shadows are long and soft-edged. Shade is blue-green or violet, which is the cool partner to the warm light.
- Low mist and thin god rays near the sun; rays are bright only close to the sun and do not wash the whole frame.
- Water carries the sky colour and a glitter column; foreground goes dark and keeps a rim light on leaves and edges.

### Dusk

- Horizon band is saturated (yellow, orange, pink) and fades up through peach and violet to blue. Highest saturation sits at the horizon.
- Foreground is dark but readable: deep teal or violet, not neutral black. Silhouettes keep a lit edge.
- Distance is heavy haze in blue-violet with low contrast. Far hills almost merge with the sea or sky.
- Clouds are lit from below: warm pink-white sides, violet-blue undersides.
- No lens flare or bloom around the sun.

### Moonlit night

- Blue-black overall, low saturation. Shade is deep blue; the sky is slightly lighter than the land so skylines read.
- Moon is a hard-edged bright disc with at most a thin halo in cloud. Stars are small and sharp, not blurred.
- Moonlit water has one bright glitter column below the moon. Land stays near-black with a faint blue edge light.
- Clouds near the moon are rim-lit and carry the structure of the sky.
- No grain at night: dark areas stay clean, not noisy.

### Cumulus clouds

- Bright, sharply outlined tops; soft grey-blue (noon) or violet (dusk) bases with a gradual transition.
- Volume reads from lit and shaded sides, not from outlines. Bases are flatter than tops.
- At golden hour and dusk, undersides are warm-lit and tops are pink-white; the sky behind is darker than the lit cloud.
- Edges are crisp at noon and a little more diffuse in thin or distant clouds.

### Lake or sea

- Water takes the sky colour and reflects clouds and shore; reflection fades with ripples and distance from the shore.
- Colour deepens with depth: turquoise shallows over sand, deep blue beyond.
- Sun glitter is a narrow column of fine, bright points under the sun, with no halo.
- At sunset water goes purple-pink, at night near-black with a moon column. Fog or mist softens the shore only.

### Across all scenes

- Shade is always coloured (blue, blue-green, violet or teal), never neutral grey or black.
- Saturation falls with distance and rises toward the light source and horizon.
- Haze follows the sky colour and is the main depth cue.
- Shadow edges are crisp near the caster and soften with distance from it.
- The frame is clean: no grain, no bloom around lights.
