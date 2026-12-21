# Physical light, exposure, tone and grade for a crisp look (#465)

Research for #465, part of the look map #462. Branch `research/look-light-chain`, never merged.
Written 2026-12-21. Read-only research: nothing here was rendered or measured on our renderer; every
statement about our code is from reading it, and the numbers marked "to measure" are for the build
tickets to check first.

## The answer in short

1. Both shaderpack references are **not** auto-exposed. Photon ships with auto-exposure off, and its
   own source says the sun and moon constants are a "magic brightness adjustment so that auto exposure
   isn't needed". Complementary Reimagined has per-time-of-day light constants and no metering. The
   brightness of the day comes from the light constants; the camera is fixed.
2. Our post stage does the opposite: it meters the mean log luminance of the pixels to 18 % grey over a
   -3..+5 stop range. That flattens everything toward mid grey: a sunlit scene is darkened, a shaded one
   is lifted, and the sun-to-shade contrast that makes a picture look crisp is reduced. It is the most
   likely cause of "a weird luminance to everything", together with hero light B's non-physical tints.
3. Recommended chain: physical light units (sun by illuminance, sky from Hillaire, moon by
   illuminance) -> a **light-driven** exposure (EV100 from the sky and sun, not from the pixels) with
   only a narrow +-1 stop pixel correction -> AgX -> a Punchy-like look plus a small perceptual grade.
   The mood (golden hour, haze, violet night) comes from the sun's elevation and the air, then the
   grade; never from multipliers on the light.

## 1. What the shaderpacks do

### Photon (sixthsurge/photon, commit `e4b00e3c80c487dc6ee5aa9fb05ec0b216c6b3a6`, 2026-12-12)

All paths below are under `shaders/`.

**Light units** (`include/lighting/colors/light_color.glsl`, `include/sky/atmosphere.glsl`)

- `sunlight_color = vec3(1.051, 0.985, 0.940)`: "Color of sunlight in space, obtained from AM0 solar
  irradiance spectrum" (NREL ASTM E490) with the CIE 2006 2-degree LMS fundamentals. The sun is a
  *normalised colour*, not lux.
- `get_sun_exposure()`: `base_scale = 7.0 * SUN_I`; `daytime_mul = 1 + 0.5 * (time_sunset + time_sunrise)
  + 40 * blue_hour`, with `blue_hour = linear_step(0.05, 1.0, exp(-190 * sqr(sun_dir.y + 0.09604)))`.
  Comment above it: "Magic brightness adjustment so that auto exposure isn't needed". So sun = 7 at
  noon, 10.5 at sunrise and sunset, and a big boost in the blue hour.
- `get_moon_exposure()`: `base_scale = 0.66 * MOON_I`; `time_boost = 1 + 0.33 / clamp01(1.25 *
  max(-sun_dir.y, 0.1))` (so 1.3 to 3.6); times the moon phase. Moon is therefore roughly 1:3 to 1:10 of
  the sun, by fiat, not physical.
- Sun tint: sunrise/sunset `vec3(1.05, 0.84, 0.93) * 1.2` blended in by `sqr(pulse(sun_dir.y, 0.17,
  0.40))`; blue hour `vec3(0.95, 0.80, 1.0)`. Moon tint `from_srgb(0.75, 0.83, 1.0)` (`settings.glsl`
  `MOON_R/G/B`).
- `get_skylight_boost()`: sky light x`1 + 0.5 * early_night`.
- Atmosphere is Hillaire/Bruneton style on a real 6371 km planet, 8.4 km Rayleigh and 1.25 km Mie scale
  heights, `air_mie_g = 0.77` (Henyey-Greenstein) or Klein-Nishina with energy parameter 3000,
  `air_mie_albedo = 0.9`, Rayleigh `(8.059e-6, 1.671e-5, 4.080e-5)` per metre, ozone included
  (`include/sky/atmosphere.glsl`). Sun angular radius 2.0 degrees and moon 3.0 degrees (`settings.glsl`
  `SUN_ANGULAR_RADIUS`, `MOON_ANGULAR_RADIUS`): both are drawn big and soft, as in our own look.
- `atmosphere_post_processing()`: a saturation boost of the sky and the sun's transmitted light,
  `mix(luma, rgb, 1 + ATMOSPHERE_SATURATION_BOOST_INTENSITY * amount)`, intensity default 1.0. This is
  where Photon's "clearer, bluer" sky is bought: a mild chroma push in the sky, not a tint of the
  light.

**Exposure** (`program/c4_taa_exposure.vsh`, `program/c4_taa_exposure.fsh`, `settings.glsl`)

- `AUTO_EXPOSURE` default `AUTO_EXPOSURE_OFF`; `MANUAL_EXPOSURE_VALUE 0.0` (EV).
- When on: `K = 12.5`, `sensitivity = 100`, `calibration = exp2(AUTO_EXPOSURE_BIAS) * K / 100 / 1.2`
  (Lagarde's constants); histogram of 32 bins over a 32 x 18 tile grid, target the **median**
  (`HISTOGRAM_TARGET 0.5`).
- Range `AUTO_EXPOSURE_MIN -1.0`, `AUTO_EXPOSURE_MAX 0.0` EV, i.e. **one stop** of metering.
- Adaptation rates (`blend = exp(-rate * frameTime)`): `RATE_DIM_TO_BRIGHT 2.0` (time constant 0.5 s,
  used when the exposure falls, going outdoors) and `RATE_BRIGHT_TO_DIM 1.0` (1 s).
- The exposure is applied at the start of the grade, before bloom is mixed out of the picture chain:
  `scene_color *= exposure` in `program/c19_color_grading.fsh`.

**Tone and grade** (`program/c19_color_grading.fsh`, `include/post_processing/tonemap_operators.glsl`)

Order, in the same file: bloom mix, exposure, vignette, `grade_input`, tonemap, working-to-display
(Rec.2020 to Rec.709), `grade_output`.

- Bloom: `scene = mix(scene, bloom, 0.12 * BLOOM_INTENSITY)`: a lerp, so it conserves energy, from a
  6-level mip chain.
- Vignette: `0.08 * VIGNETTE_INTENSITY`.
- `grade_input` (in ACEScg, before the tone curve): brightness `0.83`, contrast `1.00` pivoting in log2
  about `0.18`, saturation `0.98`, white balance 6500 K (off by default).
- Tone curve default `#define tonemap tonemap_lottes` (`settings.glsl` line 499): Lottes 2016 with
  `a = 1.5` (contrast), `d = 0.91` (shoulder), `hdr_max = 8`, `mid_in = 0.26`, `mid_out = 0.32`.
  That is a **per-channel** curve with contrast 1.5, which is what makes the Minecraft look saturated
  and crisp. ACES fit, ACES full, Hejl 2015, Hejl-Burgess, Uncharted 2, Reinhard and others are in the
  same file.
- `grade_output` (after the curve, in `sqrt` perceptual space, HSL): orange saturation boost 0.00, teal
  boost `GRADE_TEAL_SAT_BOOST 0.10` (hue 210 degrees, width 20), green boost 0.00 and hue shift 0, then
  `gain(rgb, 1.05)` (a symmetric S-curve about 0.5), then squared back.

### Complementary Reimagined (ComplementaryDevelopment/ComplementaryReimagined, commit `81f5a909e26fbf9e34f89bbfd93fa336d5a29f50`)

`shaders/lib/colors/lightAndAmbientColors.glsl`: the light is a hand-set colour per time of day and
weather, mixed by `noonFactor`, `sunVisibility2` and `rainFactor`. Noon ground light
`vec3(0.65, 0.55, 0.375) * 2.05` (about `1.33, 1.13, 0.77`), sunset `pow(vec3(0.64, 0.45, 0.30), 1.5 +
invNoonFactor) * 5.0`, night ground light `0.9 * vec3(0.15, 0.14, 0.20) * (0.4 + vsBrightness * 0.4)`
(about 1:9 of noon). No metering in the paths I read, and I did not locate its tone mapping file in the
tree; the pack's custom licence also means we read it, we do not copy it. Eclipse's source was not read
(not found as a public repo in the time available).

What both packs agree on: a fixed camera, light constants per time of day, a night about 1:10 of day
(an art ratio, not a physical one), a sky pushed slightly more saturated and bluer than physics, and a
tone curve with real contrast (Photon: Lottes 1.5).

## 2. What engines and papers say about units and the camera

**Frostbite, "Moving Frostbite to PBR", Lagarde and de Rousiers, SIGGRAPH 2014 course notes v3.2**
(`seblagarde.files.wordpress.com/2015/07/course_notes_moving_frostbite_to_pbr_v32.pdf`):

- Table 8 light units: sun in **lux**, sky and image-based light in **cd/m2**, emissives in cd/m2 or EV.
- Sun illuminance, Section 4.2 and footnote 29: the sun's luminance is about 1.6e9 cd/m2, so the sun
  perpendicular to the ground without air is 105,000 to 114,000 lux. Table 11 (measured in Stockholm,
  July): sun perpendicular 106,500 to 123,100 lux, sky horizontal about 19,300 to 29,000 lux; at noon
  sky 19,300 against sun 90,700 horizontal (sky about 0.21 of the sun).
- Camera, Section 5.1: `EV100 = log2(N^2 / t) - log2(S / 100)`; from a metered average luminance
  `EV100 = log2(Lavg * 100 / 12.5)` (K = 12.5); `maxLuminance = 1.2 * 2^EV100`; `exposure =
  1 / maxLuminance`. The 78 factor gives 18 % grey at 12.7 % of saturation, "half a stop of headroom".
  Table 7: EV100 15 is 4096 cd/m2, EV100 0 is 0.125.
- Real scene luminances (Section 4.8): a clear sky about 8,000 cd/m2, overcast 2,000, the **moon disc
  about 2,500 cd/m2**, other things under environment light alone below 1 cd/m2.
- Pre-exposure, Section 5.3: "Light buffer Float16. Exposure is pre-applied." The 30 stops of Float16
  are used as the camera's range by multiplying the lighting by the previous frame's exposure when it is
  written. This is the standard answer to the units problem below.

**Hillaire, "A Scalable and Production Ready Sky and Atmosphere Rendering Technique", EGSR 2020**
(`sebh.github.io/publications/egsr2020.pdf`): works in photometric units "due to the prevalence of
these terms in modern game engines"; Earth coefficients per Mm (1e-6 per metre): Rayleigh scattering
`5.802, 13.558, 33.1`, Mie scattering 3.996 and absorption 4.40, ozone absorption `0.650, 1.881,
0.085`; scale heights 8 km (Rayleigh) and 1.2 km (Mie).

**Unreal** (auto exposure docs, dev.epicgames.com, "Auto Exposure in Unreal Engine"): metering is a
histogram of scene luminance with Low and High Percent (the value with X percent of pixels below it),
Min and Max EV100, Speed Up and Speed Down in **f-stops per second**, and pre-exposure (the previous
frame's exposure applied in the shader before the scene colour is written). **Unity HDRP** (Exposure
override docs, 14.0): metering modes include Center Weighted and Mask Weighted, plus fixed exposure by
EV100 or by physical camera settings. I read only the property lists, not default values, so no
defaults are quoted.

**Tone curves.** Sobotka's AgX (`sobotka/AgX` commit `a66ad4b1e74952531d95634d60fe25de0025462e`):
`AgX_Default_Contrast.spi1d` is the base contrast LUT and `config.ocio` defines looks applied in AgX
Base space as ASC-CDL: **Punchy** `power 1.35 (all channels), sat 1.4`; **Golden** `slope [1, 0.9, 0.5],
power 0.8, sat 1.3`. AgX Base is deliberately plain; the looks are how its contrast and chroma are
raised. Tony McMapface (`h3r2tic/tony-mc-mapface`, commit `0f249d366c9e960aa9828818786a6d5900fd85d9`):
"intentionally boring, does not increase contrast or saturation ... if you need a different look, do it
before and/or after the display transform". Our `post.rs` already has the polynomial AgX (input matrix,
log2 range -12.47 to +4.03 EV, 6th-order contrast polynomial) and Khronos PBR Neutral.

## 3. What our code does today (read, not measured)

- `crates/render/src/post.rs` and `shaders/post.wgsl`: auto-exposure puts the mean log luminance at
  `MIDDLE_GREY = 0.18` over `EXPOSURE_RANGE (0.125, 32.0)` (-3 to +5 stops), `ADAPTATION_TAU = 2.5 s`
  both ways, `NIGHT_GREY_SHARE = 0.3` (the night aims at 30 % of grey), bloom `BLOOM_STRENGTH = 0.05`
  **added** from three Gaussians (sigmas 2.5, 7, 18 px at 640 wide), AgX by default (`Stages` default).
  No grade stage exists.
- `crates/render/src/look.rs`: `Look::HERO_B` is the default: sun `[1.3, 0.80, 0.40]`, a gradient
  zenith/horizon and 1/300 per metre haze; with `Atmosphere::HERO` the gradient is replaced but the sun
  value is the tint's.
- `crates/render/src/atmosphere.rs`: `Atmosphere::PHYSICAL` uses `sun_light = [4.87; 3]` (E/pi as a
  multiple of albedo), Rayleigh `[27.2e-6, 48.0e-6, 83.2e-6]` at 31.25 km top (R:G:B = 1 : 1.76 : 3.06,
  Earth's is 1 : 2.34 : 5.7), Mie `mie_g = 0.0` (isotropic: no forward glow around the sun) in a dense
  35 m layer (10.94 m at home) with scattering 8.96e-3 per metre, ozone nearly zero. `HERO_TINT` then
  multiplies the sky and haze per sun elevation (night `[1.0, 0.45, 1.8]` at the horizon), takes it
  toward grey (`pastel` 0.35 and more) and adds a 1 km exponential haze layer with an 18 to 24 km
  half-fade and a far colour `HAZE_FAR_DAY [0.86, 1.0, 1.42]`; `HERO_NIGHT_FLOOR` adds a lilac floor.
- `crates/render/src/daylight.rs`: `MOON_LIGHT = [0.018, 0.020, 0.038]`, "a twentieth of the sun's"
  by its own comment; against the sun's 4.87 it is 1:130 to 1:270.

## 4. Findings and the numbers behind them

### 4.1 Our light is nearly physical in scale already; the exposure undoes it

Take Frostbite's sun, 110,000 lux perpendicular. A white surface facing it has luminance E/pi, about
35,000 cd/m2. Our `sun_light` is 4.87, so our unit **U = 35,000 / 4.87 = about 7,200 cd/m2**. A fixed
sunny-day camera at EV100 15 has `Lmax = 1.2 * 2^15 = 39,300 cd/m2` = **5.5 U**, so a fixed
`exposure = 1 / 5.5 = 0.18` already puts the sunlit white at about 0.89 and a sunlit 18 % surface at
about 0.16. We do not need to rescale anything on the day side: we need to stop metering the pixels.

Photon's 7.0 noon sun plays the same role as our 4.87 (a sunlit white at 7 against a camera that maps
about 8 to white: `hdr_max = 8` in its Lottes curve).

### 4.2 The sun-to-sky ratio is a number we can check

Frostbite's Table 11 gives sky about 0.2 of the sun on the ground at noon (19,300 against 90,700
horizontal). That is the one cheap, source-backed test for "does the physical base look right": measure
our horizontal sky illuminance over the sun's at noon and expect 0.15 to 0.25. If ours is far outside
that, the Rayleigh coefficients (4.3 below), not the grade, are what to fix. To measure.

### 4.3 The air is the largest physical departure

- Rayleigh is 40 % off Earth's by design (commented "within 40 %, a little redder"), so the blue sky
  is less saturated than Hillaire's Earth values. Photon and Hillaire have R:G:B of about 1 : 2.1 to
  2.3 : 5.1 to 5.7 (Photon's `8.059e-6, 1.671e-5, 4.080e-5` is 1 : 2.07 : 5.06). Ours is 1 : 1.76 : 3.06.
- `mie_g = 0.0` means no forward-scattering around the sun. Hillaire and Photon use about 0.77 to 0.8;
  that glow is a large part of why packs look "sunny", and its absence is a plausible part of "flat".
- The dense 35 m Mie layer plus the 1 km tinted haze layer are two stacked hazes. The map says the day
  should sit between the clear references and today's haze, so keep one thin haze layer, not both.

### 4.4 The night

Frostbite's moon disc is about 2,500 cd/m2. At the moon's true angular radius (0.0045 rad,
omega = 6.4e-5 sr) that is about 0.16 lux (derived from the Frostbite number, not read as a value).
A moonlit white surface is then about 0.05 cd/m2 = **7e-6 U**. Our `MOON_LIGHT` of 0.018 to 0.038 is
about **2,500 to 5,000 times (11 to 12 stops) brighter** than that. So our night is not physical, it is
art-directed (as Photon's and Complementary's are), and the post stage's +5 stops and `NIGHT_GREY_SHARE`
cover the rest.

To show a moonlit 20 % scene at about 12 % grey a camera needs EV100 around **-3.5**; the day camera
is 15. That is an 18 stop span; a physical night with the day's fixed exposure is black. The honest
options are (a) keep an art moon in the light (today), or (b) keep the moon physical and let the
exposure floor carry the "dark adaptation" openly, with a floor a couple of stops above physical so it
stays dark. (b) keeps GI and colour in the right ratio. It needs pre-exposure (4.5) because 7e-6 times
an albedo is at the bottom of Float16's range (smallest normal 6.1e-5, subnormals lose precision).

### 4.5 Float16 and pre-exposure

`HDR_FORMAT` is `Rgba16Float`. With physical light that spans day to night, pre-exposure as in
Frostbite Section 5.3 (multiply by the frame's exposure when the tracer writes) is required to use the
format's 30 stops where the picture is. The Reference view already holds its exposure while it
accumulates (`post.rs`, `REFERENCE_METERED_UP_TO`), which is the same idea. Pre-exposure means
accumulation and denoising see a fixed multiplier per time of day, so a held exposure (no per-frame
metering feeding the accumulator) also helps the "no grain" goal: a changing exposure on the history
buffer is a classic source of shimmer.

### 4.6 Why "crisp" is mostly the curve and the grade

Photon's Lottes has a per-channel contrast of 1.5, which saturates and darkens shadows. AgX Base and
Tony are made to be plain. Our AgX default with no look, plus a sky and sun that are pastel by
construction (`pastel`, `HERO_TINT`), plus a mean-to-grey exposure, is a recipe for low contrast. AgX
with Sobotka's own **Punchy** look (`power 1.35, sat 1.4`) is the closest source-backed way to Photon's
contrast without leaving AgX, and Photon's small output grade (teal +0.10, gain 1.05) is a second,
gentler lever. Both are cheap per-pixel work in the post pass.

## 5. Recommended chain

```
light units  ->  exposure  ->  [bloom]  ->  grade_in  ->  AgX  ->  look (Punchy-like)  ->  grade_out  ->  display
```

### 5.1 Light units (`atmosphere.rs`, `look.rs`, `daylight.rs`)

| Item | Value | Source |
|---|---|---|
| Unit | 1 U = 7,200 cd/m2 so that a surface facing the sun at noon has radiance E/pi = 4.87 U for E = 110,000 lux | Frostbite fn 29, Table 11 |
| Sun | keep `sun_light = 4.87`, white above the air; colour from the air only, not from tints | Hillaire 2020 |
| Sky | from Hillaire's model; check horizontal sky over sun at noon is 0.15 to 0.25 | Frostbite Table 11 |
| Rayleigh | raise toward Earth's ratio 1 : 2.3 : 5.7 (Hillaire 5.802/13.558/33.1 per Mm); today 1 : 1.76 : 3.06 | Hillaire 2020 Table 1 |
| Mie | `mie_g` 0.0 -> about 0.77 (Photon 0.77, Hillaire 0.8) so the sun has a halo | Photon `atmosphere.glsl` |
| Haze | one layer, not the dense 35 m Mie layer plus the tinted 1 km layer; tune the one to the map's "between" | map #462 |
| Moon | physical: about 0.16 lux, about 7e-6 U, cool white; the night gets its floor from exposure, not from the light | Frostbite 4.8 (moon 2,500 cd/m2) |
| Emitters | in cd/m2 or EV like Frostbite, so they bloom at every exposure | Frostbite Section 5.1 |
| Sky chroma | optional Photon-style saturation boost of the sky, `mix(luma, rgb, 1 + 1.0 * amount)`, as a *grade*, not in the light | Photon `atmosphere_post_processing` |

Remove: `HERO_TINT` multipliers, `pastel`, `HERO_NIGHT_FLOOR`, and the `Look` gradient and its HERO_B
constants (`[1.3, 0.80, 0.40]`, `[0.12, 0.18, 0.45]`, `[1.0, 0.55, 0.38]`). The golden-hour warmth and
the violet dusk come from the sun's elevation in the air.

### 5.2 Exposure (`post.rs`, `post.wgsl`)

- **EV100 from the light, not the pixels.** Per frame, from the sun's and the sky's illuminance on a
  horizontal surface: `L_ref = 0.18 * (E_sun * max(sin(elevation), 0) + E_sky) / pi`, then
  `EV100 = log2(L_ref * 100 / 12.5)`, then `exposure = 1 / (1.2 * 2^EV100)` (Frostbite's three lines).
  Noon gives about 15.6; at the horizon it falls with the sun. Add +0.5 EV compensation so grey lands
  near 0.18 rather than Frostbite's 12.7 % (`MIDDLE_GREY` 0.18 stays).
- **Clamp** EV100 to `[night_floor, 15.6]` with `night_floor` about **-1** (a physical moonlit camera
  is about -3.5, so this keeps the night two to three stops darker than a camera would show it, in the
  spirit of the packs' 1:10, and is the one art knob of the night). To tune by eye on the look board.
- **Pixel metering only as a trim**: the existing log-average, limited to **+-1 stop** around the light
  EV (Photon's `-1..0`), for entering caves and interiors. Keep `ADAPTATION_TAU`, but make it
  asymmetric: 0.5 s going to a brighter scene (the exposure falls), 1.0 s going to a darker one
  (Photon `RATE_DIM_TO_BRIGHT 2.0`, `RATE_BRIGHT_TO_DIM 1.0`). Today's symmetric 2.5 s is slow.
- **Pre-exposure** of the tracer output (and the Reference's held exposure) per 4.5.
- Remove `NIGHT_GREY_SHARE` and `grey_share`; the night is now the EV floor.
- **Bloom**: switch from `+ 0.05 * bloom` (adds energy, glow) to `mix(scene, bloom, 0.03)` (Photon uses
  0.12 on a wide mip chain; our map says "no glow", so lower), applied before the tone curve.

### 5.3 Tone and grade (`post.rs`, `post.wgsl`)

1. `grade_in` (linear, before the curve): brightness 1.0 (Photon 0.83 compensates its own exposure;
   we set exposure above), contrast `1.0` pivoting in log2 about 0.18 (start at 1.0, up to 1.1 on the
   look board; this is Photon's `GRADE_CONTRAST`), saturation 1.0.
2. **AgX** (keep the existing polynomial; no change to `agx()`), per Sobotka.
3. **Look**: Punchy-like CDL on the AgX output: `power 1.2 to 1.35`, `sat 1.2 to 1.4` (Sobotka's Punchy
   is 1.35 and 1.4; start at the lower ends because the day should be "between"). Warm mood is the
   Golden look's `slope [1, 0.9, 0.5]` scaled by the sun's elevation, applied only at low sun and
   fading to identity at noon, so haze warmth is a small grade and not a light tint.
4. `grade_out` (after the curve, in sqrt space): teal saturation +0.10, gain 1.05 (Photon values).
5. Keep a **vignette** at Photon's 0.08 intensity or less; not part of the physical chain.
6. Keep the stage switchable (`Stages`) so the look board can A/B grade on and off.

### 5.4 What changes, by file

- `crates/render/src/post.rs` and `shaders/post.wgsl`: add the light-driven EV100 (needs the frame's sun
  elevation and sky illuminance in the post uniform), the +-1 stop trim, asymmetric adaptation, the
  night EV floor, pre-exposure, the energy-conserving bloom mix, `grade_in`, the look and `grade_out`;
  delete `NIGHT_GREY_SHARE`, `grey_share` and the -3..+5 range; update the CPU twins and tests.
- `crates/render/src/look.rs`: delete the HERO_B, HERO_B_UNTINTED, HERO_B_GRADIENT constants and the
  gradient (keep LEGACY while the tests need it); `Look` becomes the sun and the air.
- `crates/render/src/atmosphere.rs`: Rayleigh toward Earth's ratio, `mie_g` toward 0.77, one haze layer,
  delete `HERO_TINT`, `HERO_HAZE_*`, `HERO_NIGHT_FLOOR` and `TintKey`/`Tint` once nothing reads them;
  expose the horizontal sun and sky illuminance the exposure needs (a small read-back of the sky
  tables, or a CPU evaluation of the sun's transmittance and the sky-view mean).
- `crates/render/src/daylight.rs`: `MOON_LIGHT` to the physical value (about `[7e-6 * (0.9, 1.0, 1.15)]`
  in U, cool white) once pre-exposure is in; until then keep it and say so.
- Goldens, FLIP baselines and determinism hashes all change; the Reference becomes the physical yardstick.

## 6. Open items and caveats

- Nothing here was rendered. The recommended grade constants are starting points from sources whose
  looks were tuned for their own light; the look board decides the final values.
- Eclipse's source and a Complementary tonemap file were not found; Complementary's light constants are
  read but its curve is not.
- Unity HDRP and Unreal defaults (percentiles, speeds) were not read, only property lists.
- The moon's 0.16 lux is derived from Frostbite's disc luminance and the true angular size, not
  quoted from a source.
- A physical moon and exposure floor (5.1, 5.2) is a design choice with a cost: it needs pre-exposure
  and touches every golden. If that is too much for one ticket, keep the art moon and still do the
  exposure change; the exposure change alone is the biggest single win we can see from the sources.
- To measure first, on the current build: the sky to sun ratio at noon (4.2), the average and the
  spread of the pixel luminance in a sunlit close shot and a shaded one with today's auto-exposure
  (does the metering lift the shade?), and what EV the metering settles at in the day.

## Sources

- Photon, `github.com/sixthsurge/photon`, commit e4b00e3c80c487dc6ee5aa9fb05ec0b216c6b3a6: `shaders/program/c4_taa_exposure.vsh`, `.fsh`, `shaders/program/c19_color_grading.fsh`, `shaders/include/post_processing/tonemap_operators.glsl`, `shaders/include/lighting/colors/light_color.glsl`, `shaders/include/sky/atmosphere.glsl`, `shaders/settings.glsl`.
- Complementary Reimagined, `github.com/ComplementaryDevelopment/ComplementaryReimagined`, commit 81f5a909e26fbf9e34f89bbfd93fa336d5a29f50: `shaders/lib/colors/lightAndAmbientColors.glsl`.
- Lagarde and de Rousiers, "Moving Frostbite to Physically Based Rendering 3.0", SIGGRAPH 2014 course notes v3.2.
- Hillaire, "A Scalable and Production Ready Sky and Atmosphere Rendering Technique", EGSR 2020.
- Sobotka, AgX, `github.com/sobotka/AgX`, commit a66ad4b1e74952531d95634d60fe25de0025462e (`config.ocio`, `LUTs/AgX_Default_Contrast.spi1d`).
- Tony McMapface, `github.com/h3r2tic/tony-mc-mapface`, commit 0f249d366c9e960aa9828818786a6d5900fd85d9 (README).
- Unreal Engine docs, "Auto Exposure in Unreal Engine"; Unity HDRP 14.0 docs, "Exposure".
- Our code at `origin/main` 5caa78fd: `crates/render/src/post.rs`, `shaders/post.wgsl`, `look.rs`, `atmosphere.rs`, `daylight.rs`.
