# Research: volumetric cloud rendering from the ground to orbit

Ticket [#317](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/317), under the map [#316](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/316) (Clouds and Weather). It feeds [#322](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/322) (cloud representation and rendering in both views) and the 4090 cost spike that #136 asks for. Written 2026-12-02 on `research/clouds-rendering`; this branch is not merged.

**How to read the claims.** *(stated)* means a source says it, with the source and page or section beside it. *(inferred)* means I worked it out from stated facts or from the renderer's code, and the reasoning is given. *(measured here)* means I ran it for this note (the slab simulation in the appendix). *(gap)* means no source I could reach says it. Source keys are in "Sources and how far each was read" at the end; page numbers are PDF pages, not slide numbers.

## TL;DR

1. **Every shipped real-time cloud renderer is a ray march through a density function with single scattering plus a cheap multiple-scattering stand-in, drawn at a quarter to half resolution and reconstructed over time.** The costs on console-class GPUs are 0.9 to 4 ms *(stated)*: Frostbite 0.91 ms at 720p on Xbox One, Nubis 1.2 ms on PS4, Nubis³ 2.2 to 4 ms. No source gives a per-GPU-tier table; the 4090 spike must produce ours.
2. **Density comes in two families.** Procedural: a weather map shapes a height profile that 3D noise erodes (Nubis 2015 and 2017, Frostbite, the Unreal material graph). Stored: Nubis³ keeps a coarse 8 m voxel grid (profile, detail type, density scale; 16.8 MB for 4 km × 4 km × 512 m) and adds noise on top. Nubis³ says the stored form gives free terrain-cast shadows and flight, and loses true evolution (only "pseudomotion") *(stated, N23 p.187)*.
3. **For a pure function of seed and clock, a procedural density is the natural fit and a grid is a cache of it.** Nubis³'s own numbers say the cache pays where lighting is concerned: summed density stored per voxel cut render time by 40% *(stated, N23 p.151)*.
4. **From orbit nobody documents a cloud LOD.** Unreal says it supports ground-to-space and recommends its quarter-resolution mode and ray-marched shadows for it *(stated, UE docs)*. Nothing says how the march is shortened at the limb. On our 320 km Planet a limb ray crosses about 36 km (0.5 km layer) to 72 km (2 km layer) of cloud shell *(inferred)*, against 319 km for a 2 km layer on Earth. That is 4.5 times shorter than Earth's, and still several hundred steps at Nubis's own step sizes.
5. **Inside a cloud is the least documented case.** Frostbite draws clouds as a layer behind everything and says intersecting geometry needs extra work *(stated, F16 §6.1)*; Nubis³ lists "cloud interior" as a task and shows SDF marching that is negative inside *(stated, N23 p.164, p.191)*. We must test this ourselves.
6. **Clouds touching terrain are a depth problem the sources only half solve.** Our owner wants low clouds that terrain reaches into. Primary already has the first-hit distance in its G-buffer, so the march can stop at it (Unreal's mode 0 does the same; Frostbite 2016 does not).
7. **Cloud shadows and overcast sky light need a shared, cheap model in both views.** The proven forms are a 2D transmittance map projected on the ground (Frostbite), a Beer shadow map holding front depth, mean extinction and maximum optical depth (Unreal), and, for the sky, clouds rendered over black from the ground into the sky tables (Frostbite). All three map onto the Hillaire tables of #53.
8. **The Reference can be unbiased in the clouds, but not under ADR 0005's current path cap if the clouds are thick and bright.** I measured homogeneous slabs *(measured here)*: with albedo 1 and a 256-event cap, 10% (isotropic) to 23% (g = 0.8) of the escaping light comes from paths longer than the cap at optical depth 100, and 4 to 9% at optical depth 30. The cap holds the 1% rule at optical depth 10 or less, or with albedo 0.99 or less (0.52% at most in every case I ran).
9. **Delta tracking and ratio tracking are the unbiased tools, and ray marching is biased by construction** *(stated, NV18 §4.1.3, §5.3.1)*. A shared-model Reference (it path-traces the same single-scatter-plus-octaves model Primary approximates) avoids the cap problem and keeps FLIP meaningful. A full path-traced truth is possible as a non-gated look-dev mode.
10. **The low end has no new hard wall.** Clouds are compute marching through textures and never touch the ray-query scene, so hardware RT versus compute makes no difference. The floor is the quarter-resolution trace, a smaller step budget and no secondary shadow march; the grid is tens of MB against a 4 GB card.

## 1. The approaches, side by side

| | Density | March | Multiple scattering | Shadows and sky light | Temporal and upscaling | From orbit | Measured cost |
|---|---|---|---|---|---|---|---|
| **Nubis 2015 / 2017** (Horizon Zero Dawn; Guerrilla) | Procedural: a "cloud map" (coverage, type) from several octaves of noise, a height-gradient profile by type, low-frequency Perlin-Worley and Worley 3D noise eroded by high-frequency Worley (N17 p.26–36, p.52). Cirrus is a 2D texture lookup (N17 p.50) | Spherical layer, 54 to 96 steps depending on up or horizon; large cheap steps until a sample hits density, then short full-detail steps, back to large after 10 empty samples; 5 light samples in a cone at falling LOD (N17 p.95) | Wrenninge-style: two Beer terms combined with `max`, the second at 0.25 attenuation and 0.7 weight, ramped down toward the sun; an in-scatter probability that darkens edges and bases; dual Henyey-Greenstein with `max` for the silver lining (N17 p.77–92) | Sun shafts as a post process (N17 p.102). Terrain-cast shadows: not in the vertical-profile method (N23 p.187) | Temporal reprojection is what makes 2 ms possible (N17 p.96); Hillaire describes it as one pixel per 4×4 tile, a 16-frame latency that looks full-res (H20 p.25) | Cull the part below the horizon (3.34 → 1.81 ms) (N17 p.98). No orbit case | 22 ms with reprojection only, 8.1 with LOD and adaptive steps, 3.34 lighting only non-zero density, 1.2 ms after horizon cull and depth cull, on a standard PS4 (N17 p.97–98) |
| **Frostbite 2016** (Hillaire) | Procedural: a world-space weather texture, a cloud-type texture indexed by height, Perlin-Worley shape noise, Worley erosion (F16 §5.3–5.4) | One pass; 16 samples a pass; half resolution; the cloud layer only, behind everything (F16 §5.10, §6.1) | Wrenninge's N octaves with σ′s = σs·aⁿ, σ′e = σe·bⁿ, p′(θ) = p(θ·cⁿ), a ≤ b for energy conservation; N = 2 in the benchmark (F16 §5.8, §5.10) | Shadow ray-march toward the sun, four progressive samples with temporal jitter (F16 §5.5.2). A 2D transmittance texture projected on a flat-planet assumption, applied to every opaque and transparent surface and fed to GI (F16 §5.9). Ambient is a single global SH probe with a height gradient, no occlusion (F16 §5.5.1, §6.1). Clouds change the aerial perspective: render them over black from the ground, then `LAP = LAP·Tr_cloud + L_cloud` (F16 §5.9.2) | Exponential moving average over frames with reprojection (F16 §5.5.3) | None | 0.91 ms at 720p, 1.60 ms at 1080p on Xbox One, worst case at the horizon with 3/5 of the screen cloud (F16 §5.10) |
| **RDR2** (Bauer 2019) | *(gap)* the slides are not linked on the course page; only the abstract is | "Unified cloud and fog ray marching, atmosphere composited separately" (H20 p.25) | *(gap)* | *(gap)* uses exponential shadow maps (H20 p.37) | "Trace at quarter resolution with TAA upsampling ⇒ instant result but looks blurrier" (H20 p.25) | *(gap)* | *(gap)* |
| **Unreal 5** (Hillaire; Epic docs) | A volume material graph; a 3D texture is ray-marched; a "conservative density" output is the early-out (UE docs; H20 p.26) | View, reflection and shadow sample-count scales, clamped by cvars; a tracing max distance; tracing from the layer (UE docs) | Wrenninge octaves, 0 to 2, default 0, "at most one for games"; contribution and occlusion controls (UE docs; H20 p.28) | Two modes: ray-marched (sharp, coloured, limited distance, recommended for ground-to-space) or Beer shadow maps (cascaded, grayscale, unlimited length, recommended for console) (UE docs). The BSM stores front depth, mean extinction and max optical depth in R11G11B10f, so transmittance does not fall to 0 with distance as an exponential shadow map's does (H20 p.37–39). Sky light real-time capture time-sliced over 9 frames; its sky-and-cloud part cost 0.6 ms in the page's example (UE docs) | `r.VolumetricRenderTarget.Mode` 0 (recommended, ground-to-space): trace quarter, reconstruct half, upsample full; 1: trace half; 2: full, no opaque intersection (UE docs) | "Seamlessly fly from ground to space" with soft cloud shadows (H20 p.6); no LOD described | No table; shadow-map cvars default to 2048 max resolution, 128 samples (UE console reference, seen through a search snippet) |
| **Nubis³** (Burning Shores, 2023) | Stored: an NVDF at 8 m voxels (dimensional profile, detail type, density scale; 512×512×64 in BC6 at 1 B/texel = 16.8 MB for 4 km × 4 km × 500 m), up-rezzed with 128³ 4-channel noise (4.2 MB) to 0.5 m precision (N23 p.76, p.85, p.94, p.119). Authored from fluid sims, meshes and particles, then composited ("Frankenclouds") (N23 p.68–79) | Hybrid SDF, adaptive and jittered steps: `step = max(sdf_distance, max(1, sqrt(d)·0.08)) + jitter`; the SDF is BC1 at 0.5 B/texel (N23 p.160, p.163) | Ambient and secondary scattering from a summed density stored per voxel (N23 p.141–144, p.151) | Terrain-cast shadows: yes for the voxel method (N23 p.187). Lightning glow from a point-light term (N23 p.147). Summed density stored for light: 0.1 to 0.2 ms every 8 frames, 40% less render time (N23 p.151) | Two passes: under 200 m at 480×270, beyond at 960×540, saves about 50% (N23 p.174) | "Flight-capable": yes (N23 p.187). No orbit | 10 → 6.1 → 2.2 ms, 12 → 8.2 → 4.0, 10 → 8.0 → 4.0 across three scenes as voxel lighting, then adaptive and SDF marching are added; 2.2 to 4 ms overall; 4 ms at 30 Hz and 2.1 ms at 40 and 60 Hz (N23 p.166–172). The platform is not in the slide text (*inferred*: PS5, because Burning Shores shipped on it). The density sampler alone was 10 ms at 960×540 before the optimisations, against 30+ ms for dense grid sampling (N23 p.119) |
| **Microsoft Flight Simulator** (2020/2024) | *(gap)* no first-party rendering talk or paper found. The 2019 reveal coverage reports 32 cloud layers and that clouds form, move and interact with terrain (FSElite, EAA, press reports, not engineering sources); forum posts guess at voxels | *(gap)* | *(gap)* | *(gap)* | *(gap)* | *(gap)* | *(gap)* |

Sources not covered by the table: Schneider's GPU Pro 7 chapter and the 2015 and 2022 ("Nubis, Evolved") decks were not read directly; I only have what N17, N23 and H20 say about them.

### What the sources agree on

- **Beer-Lambert for light along a ray, Henyey-Greenstein for direction** *(stated, N17 p.75; F16 §5.8)*; both treat the rest as artist-tunable approximation.
- **Multiple scattering is a requirement for white clouds, not an option.** Frostbite: "Without multi-scattering cloud would mostly be lit sun and ambient at their edges, and would be very dark anywhere else" *(stated, F16 §5.8)*. Hillaire adds that cloud albedo is close to 1, so light bounces "thousands of times" *(stated, H20 p.4)*. The approximation everybody ships is Wrenninge's octaves *(stated, F16 §5.8; N17 p.84–85; H20 p.28)*.
- **No shipped renderer gets the dark edges from physics.** Hillaire: it is "like ambient occlusion: it is wrong but it works", and a droplet-Mie phase function would give glory and fogbow but is not real time *(stated, H20 p.29–32)*. Nubis uses an in-scatter probability (N17 p.86–92).
- **Resolution and time are what pay for it.** Every source above renders below full resolution and reuses earlier frames *(stated)*.
- **Aerial perspective and clouds depend on each other** (Frostbite §5.9.1, §5.9.2): clouds need haze on them, and the haze under a cloud layer needs the clouds' transmittance and radiance.

## 2. The renderer today, as far as clouds touch it

*(All of this is read from the code and docs of `main` at `0d9a270`.)*

- **The atmosphere** (`crates/render/src/atmosphere.rs`, `shaders/atmosphere*.wgsl`, `sky.wgsl`) is Hillaire 2020 in metres over a 320 km Planet. One set of tables is read by both views through the same functions: the sky-view table (192×108, from the camera's own height, along its local up), the aerial-perspective volumes (32³ slices on a log depth scale out to 400 km, `AERIAL_T_CAP`), and the sun-free ground sky (64×32 equal-solid-angle texels, with a cumulative table the Reference samples by brightness). The air is a thick low shell: Rayleigh height 19.7 km, Mie height 35 m, almost no ozone. The art-direction tint (#135) is *in* the tables.
- **The sun** is one key light: a disc of angular radius 0.12 rad (25 times real) and a moon of 0.06 rad, one shadowed key at a time (`sun.rs`, `daylight.rs`). Its colour on the ground is the sun's light through the air to the camera's height.
- **Primary** is: `primary` (one ray a pixel through `trace()`, G-buffer with hit distance and albedo) → `normals` → GI and sun `shadows` samples → `denoise` (A-SVGF on the light signals, before the surface colour multiplies them) → `shade` (calls `sky(dir)` on a miss and `hazed(light, t, uv, dir)` on a hit) → `post` (exposure, bloom, tone on the linear image) → the TAAU `upscale` pass, which reprojects with the G-buffer's hit distance. The atmosphere's tables are filled first each frame (budget 0.3 ms). The budgets that matter: `primary` 1.0 ms, GI mean 1.5 ms gated, frame p99 16.7 ms gated; the 4090's frame p99 was 9.0 to 9.5 ms on 2026-11-27 (`docs/measurements.md`).
- **`trace()`** has a hardware backend (ray queries over per-brick AABBs, default where the adapter has them) and a compute DDA backend (low end and fallback). Both give the same hit record; the passes after it do not know which ran (`trace_hw.wgsl`, `trace.wgsl`).
- **The Reference** (`pathtrace.wgsl`) is unbiased by ADR 0005: Owen-scrambled Sobol sampling, sun and sky and emitter next-event estimation with MIS, no clamping, filtering, denoising or reprojection, Russian roulette from the third surface, a 256-surface depth cap that is a ledger row with a 1% bound. It does **not** march the air: the camera ray's first hit gets the same `hazed` as Primary, and a bounce ray gets no haze (a ledger row, 0.010% of a pixel measured). Each Still frame takes as many samples as fit 12 ms (at most 16 at 1440p), the world freezes while it accumulates, and the target is FLIP ≤ 0.05 within 0.25 s on the 4090 at 1440p (ADR 0005, "Still frames").
- **Weather and clouds today:** ADR 0005's "Volumetrics (fog, clouds)" row says *absent* and "may enter as approximate, shared model". A PR that adds a lighting feature to Primary must add it to the Reference in the same PR or mark the row; a CI test fails on a shader lighting feature with no row (`crates/render/src/shaders.rs`, "How a feature enters").
- **The machine** (`crates/machine`) is read in one place; a new budget takes `machine::profile()` and has a floor and a ceiling and a test at both; parallel code is deterministic (ADR 0003, `AGENTS.md`). The low-end reference is 4 threads, 8 GB RAM (5 GiB free), 4 GB VRAM and no ray queries.
- **The terrain** reaches 8 000 m at its peaks and 4 000 m below sea level in trenches in the world map's own stretch (`docs/agents/benchmarking.md`, `--peak-m`, `--trench-m`), so the owner's "lower and stylised altitudes" put cloud layers inside the relief.

## 3. Mapping the approaches onto this renderer

### 3.1 Density: a function, a grid, or both

*(inferred, from the sources above and the owner's decisions in #316)*

The owner wants Weather to be a pure function of the seed and the World clock, the same on every client, and wants density to be *allowed* to live on a voxel grid.

- **A grid cannot be the source of truth.** The Planet is 320 km in radius, so its cloud shell has an area of about 1.3 × 10¹² m²; at Nubis³'s 8 m voxels that is 2 × 10¹⁰ columns. Nubis³'s grid covers 4 km × 4 km *(stated, N23 p.76)*, a camera-following window. A grid on this Planet is a **cache around the camera that a function fills**, as the terrain's bricks are.
- **Nubis³ itself says a grid evolves badly:** vertical-profile clouds evolve; the envelope and voxel methods have "pseudomotion only" *(stated, N23 p.187)*. For a clock-driven Weather, the part that has to *evolve* (where it is cloudy, of what kind, how thick, where it rains) belongs to a 2D field in space and time, and the part that has to look good up close (the billows and wisps) is noise. That is the vertical-profile method's split.
- **Candidate split (judgement):**
  1. **The Weather fields, on the CPU, deterministic:** coverage, cloud type, precipitation, wind as functions of seed, Climate and clock on the 245 m world map's texels (`docs/terrain.md` "Climate"). Fixed-size pieces, `machine::par_pieces`, integer or fixed-point where the answer must be bit-exact (ADR 0003). They are small (tens of KB to a few MB) and are uploaded as textures.
  2. **The density, on the GPU, procedural:** a height profile by type shaped by the fields, eroded by tileable 3D noise (Nubis's wispy and billowy composites; Hillaire's `TileableVolumeNoise` generator is the cited open one, N17 p.34).
  3. **An optional camera-following density clipmap** (for example 8 m, 32 m and 128 m levels) that bakes (2) so the light and shadow marches read it cheaply; Nubis³ measured the equivalent as worth 40% of render time *(stated, N23 p.151)*. At Nubis³'s own layout (512 × 512 × 64 voxels, 1 B/texel) one level is 16.8 MB *(stated, N23 p.85)*, so three levels are well inside a 4 GB card next to the scene's 512 MiB gate.
- **Determinism:** the Weather fields are the part another client must reproduce exactly; the noise detail is GPU float and need not be bit-identical across GPUs because Weather has no gameplay effect (#316). Whether "same sky" means bit-identical or visually identical is an open question for #322.

### 3.2 The atmosphere tables (#53)

- **Haze on clouds.** Far clouds need the aerial perspective that surfaces get. Frostbite computes a transmittance-weighted mean front depth of the cloud samples and applies the aerial perspective once, at that depth *(stated, F16 §5.9.1)*. Our `hazed(light, t, uv, dir)` takes a distance, a screen uv and a direction, and the volume reaches 400 km, which covers cloud distances on a 320 km Planet. So the cloud pass can call `hazed` at its front depth unchanged *(inferred)*.
- **Clouds on the sky.** The sky-view table is the clear sky from the camera's height. Under a cloud layer it should be the clear sky seen through the cloud's transmittance plus the cloud's own radiance: Frostbite's `LAP = LAP·Tr_cloud + L_cloud` *(stated, F16 §5.9.2)*. That means the cloud pass runs before or inside the table fill, or the cloud pass writes over the sky pixels and the table stays clear-sky.
- **The sun-free ground sky** is what a bounce ray reads, and the table the Reference *samples by brightness*. Under overcast it must be the overcast sky. Frostbite's recipe (render the clouds over black as seen from the ground, store luminance and transmittance per direction) *(stated, F16 §5.9.2)* maps onto the 64×32 table directly. Two consequences *(inferred)*: (a) the Reference's sky next-event estimate and MIS then sample the cloud's glow with no new code, and (b) one table is the sky at *one* place, so the light under the gap between two clouds and under a cloud's middle is the same. That is a bias to put in a ledger row, and it needs a bound.
- **The tint (#135)** is part of the tables, so clouds lit by the tinted sky pick up the hero look for free; the sun's colour for the cloud march must be the key light's, not a separate one *(inferred)*.
- **Day and night:** the key light is whichever of the sun and moon is stronger and fades through dusk (`KEY_FADE`); the cloud march must read the same key colour or the clouds will not match the ground at dusk *(inferred)*.

### 3.3 The Primary view

- **Where the march goes.** Clouds are neither a surface nor part of the voxel scene. The cheapest fit is a compute pass between `shade` and `post`, on the linear image, at a fraction of the internal resolution: for each pixel, march the cloud shell from the camera to the G-buffer's hit distance (`gbuffer.x`, already there) or to infinity for sky pixels; composite `L = L_cloud + T_cloud · L_surface` *(inferred)*. Unreal's mode 0 supports opaque intersection at quarter resolution *(stated, UE docs)*; Frostbite's does not, and calls it future work *(stated, F16 §6.1)*.
- **It must not go through the existing history.** The TAAU reprojects with the G-buffer's hit distance, which is the *surface's* distance; a cloud in front of a mountain would ghost. Frostbite reprojects the cloud's own result with a transmittance-weighted mean front depth *(stated, F16 §5.5.3, §5.9.1)*; Nubis and Unreal keep a separate cloud buffer and composite it *(stated, N17 p.99–101; UE docs)*. Plan on a separate cloud history *(inferred)*.
- **Inside a cloud, history is weakest.** Flying through a cloud changes the parallax of every sample every frame, so reprojected history is wrong and the pass leans on its current samples. The sources say nothing about this; it is the case the spike has to measure *(gap)*.
- **The denoiser** (#55) runs on the *sun's weight* and the *incident light*, before the albedo, at the traced resolution. It is not the right tool for clouds, and it must not blur them *(inferred)*. What it does touch is a cloud shadow on the ground: the sun weight is denoised with a history that "follows light that changes by a few percent a frame" (`denoise.rs` docs). A cloud shadow's edge moving across the ground is a change of that kind, and may lag; the spike should look for it *(inferred)*.
- **Cloud shadows on the ground.** Add a transmittance term to the sun's weight at the surface from a map both views read. The two proven maps are Frostbite's 2D transmittance texture (a flat-planet projection around the camera, F16 §5.9) and Unreal's Beer shadow map (front depth, mean extinction, max optical depth, with a clamp so long shadows do not go black, H20 p.37–39). On a 320 km Planet the flat-around-the-camera assumption holds near the camera and breaks toward the limb *(inferred)*. A moon key light needs the same map from its direction *(inferred)*.
- **Hardware RT or compute fallback:** no difference. The cloud march reads textures and the G-buffer; it neither casts nor receives rays from the voxel scene *(inferred)*. The surface hit for a camera ray is whatever `trace()` found, and the cloud shadow term is a map lookup, not a shadow ray.
- **Budget:** the cloud pass joins the per-stage budgets (`primary` 1.0 ms, `atmosphere` 0.3 ms, GI 1.5 ms). The sources' costs on consoles (0.9 to 4 ms) were at 540p to 1080p; a 4090 at 1440p is a different regime, hence the spike.

### 3.4 The path-traced Reference

**The contract today** (ADR 0005): the same world in both views; an approximation is allowed in the Reference only with a bound under 1% of a pixel's light, a ledger row and a test; no clamping, filtering or rejection; the row "Volumetrics (fog, clouds)" is *absent* and "may enter as approximate, shared model".

**How a path tracer renders a cloud without bias** *(stated, NV18)*:

- **Ray marching is biased** "even if the stepping is randomly jittered" and misses thin features *(stated, NV18 §4.1.3)*. It is what Primary does; it cannot be the Reference's estimator.
- **Delta tracking** (Woodcock): homogenise the medium with fictitious matter up to a majorant, sample the free path in closed form, and accept a collision as real with probability `μt/μ̄`. It is unbiased for any medium with a bounded extinction, so procedural density works *(stated, NV18 §4.2.1)*. Its costs: the PDF of a collision is unknown, so it cannot be combined with other distance-sampling techniques by MIS *(stated, NV18 §4.2.1)*; and it needs a *tight* majorant or it spends its time on null collisions *(stated, NV18)*. Direction sampling at a collision is a different matter, and MIS between a phase-function sample and next-event estimation still works *(inferred; the estimator's own distance PDF is not in that weight)*.
- **Ratio tracking** estimates transmittance (shadow rays through the cloud) by weighting each null collision by `1 − μt/μ̄` instead of terminating; it never terminates early and is unbiased *(stated, NV18 §5.3.1)*. That is the cloud-shadow estimator for the Reference's sun ray.
- **Spectral and decomposition tracking** handle chromatic media and avoid needing strict majorants *(stated, K17 abstract)*; neither matters for grey clouds with a tinted sky.
- **A newer unbiased ray-marching transmittance estimator** has "variance lower by up to several orders of magnitude at equal cost" and "no variance on rays where extinction is constant" *(stated, KP21 abstract)*; worth a look if ratio tracking's noise on the sun ray is the long pole.
- **Majorants.** A coarse grid of maximum density per cell, walked by a DDA, is the standard way to keep null collisions down; Novák et al. discuss spatial-subdivision schemes for it *(stated, NV18 §4.2.1, §8)*. Our density is procedural, so a *majorant grid* is the one grid the Reference needs *(inferred)*, and a Nubis³-style SDF (the distance to the cloud, negative inside) can double as empty-space skipping *(stated for Nubis³'s SDF, N23 p.163; the double use is inferred)*.

**The cap problem** *(measured here, appendix)*. ADR 0005 caps a path at 256 surfaces and bounds the lost light by `ρ²⁵⁶`. A cloud is a medium whose scattering albedo is close to 1 *(stated, F16 §5.8; H20 p.4)* and whose events do not lose light to a surface's albedo. In a homogeneous slab, the share of the *escaping* light that comes from paths with more than N scattering events is:

| Optical depth | Albedo | g | Mean events | 99th percentile | Light beyond 64 events | Light beyond 256 events |
|---|---|---|---|---|---|---|
| 10 | 1.00 | 0.0 | 24 | 161 | 10.9% | 0.09% |
| 10 | 1.00 | 0.8 | 22 | 81 | 2.8% | 0.00% |
| 30 | 1.00 | 0.0 | 74 | 920 | 20.1% | 9.0% |
| 30 | 1.00 | 0.8 | 72 | 364 | 39.1% | 3.8% |
| 100 | 1.00 | 0.0 | 242 | 5 784 | 19.8% | 9.9% |
| 100 | 1.00 | 0.8 | 251 | 2 404 | 43.6% | 22.9% |
| 30 | 0.99 | 0.8 | 38 | 194 | 18.8% | 0.25% |
| 100 | 0.99 | 0.8 | 32 | 202 | 12.6% | 0.52% |
| 100 | 0.95 | 0.8 | 13 | 59 | 0.7% | 0.00% |

So **with the cap at 256 and albedo 1, the 1% rule holds only for optical depth around 10 or less.** It holds at any optical depth with albedo 0.99 or less. A cloud with a cap of 256 is not a ledger row at 1%; it is a different bound, or a different estimator. The same table says the *Primary-side* cost: a 64-event approximation (the Wrenninge octaves are a handful of terms) leaves 3 to 44% of the light beyond it at optical depth 30 to 100 and albedo 1, which is exactly the light that approximation has to stand in for.

**Three ways to meet the rule** *(inferred; for #322)*:

- **A. Shared model, unbiased integration of it (the ADR's own idiom).** Primary and the Reference both define the cloud's light as *single scattering with N Wrenninge octaves* (a sum of N single-scatter integrals with modified σs, σe and phase, F16 §5.8). The Reference estimates that integral with delta tracking along the camera ray and ratio tracking along each sun ray, with no deep paths. The Reference–Primary difference is then Primary's shortcuts (step count, low resolution, reprojection), which is what the Reference is for. Cheap; the bound is the estimator's own.
- **B. Thin, stylised clouds under the cap.** Keep the cloud's optical depth around 10 or less, or its albedo at or under 0.99 (stylised, soft clouds, pastel look). Then a true path trace of the cloud passes the 1% test with the existing 256 cap and Primary's octaves are judged against physics. The owner's art direction (soft, hazy, pastel) points this way; the cost is that thick towers are off the table.
- **C. Full path-traced truth as a look-dev mode.** An unbounded, uncapped medium estimator (delta tracking with Russian roulette on absorption only), used in the look-dev tour to *judge the model*, never in the gate. It converges slowly where the media are thick (paths of hundreds to thousands of events), so it is not what the 0.25 s target can run.

**Convergence cost** *(gap)*. The ADR's gate is FLIP ≤ 0.05 within 0.25 s at 1440p, at most 16 samples a frame. Delta tracking adds work in proportion to null collisions and tentative steps; the sun's ratio tracking adds one more march. I found no published figure for a GPU volumetric estimator on a layer like ours, and cannot give a convergence time without building it. Under A the added work per sample is about one tracked camera segment and one tracked sun segment per scattering event, with no deep paths; under C it is unbounded. This is what the Reference part of the spike has to measure.

**Other things the Reference needs for clouds** *(inferred)*:

- **Clouds on bounce rays.** The Reference gives bounce rays no haze (a bias row bounded at 0.010% of a pixel). A bounce ray that passes through a low cloud or mist next to terrain is not that case: the ray's segment inside the cloud is long against the cloud's scale. That row cannot be reused as is; either bounce rays are tracked through the cloud (more cost) or the row's bound is re-derived and tested with clouds on.
- **Cloud on the camera ray's first hit.** As `hazed` is applied to the first hit's light, a cloud in front of the surface needs the tracked segment from the camera to the hit, with the surface's light as background.
- **Weather time is held while the view is Still**, like the World clock: the gate that holds the shown sky (`loading_paused_for`, ADR 0005's "Moon and stars" row) can hold the shown Weather time, so the Reference accumulates one fixed sky and the view catches up in one step when it moves. The Planet's wind-driven noise animation must read the *shown* time and not a separate counter *(inferred)*.
- **A shader lighting-feature row** ("Clouds", state *approximate, shared model*), added in the same PR as Primary's, or the CI check fails.

### 3.5 The low-end profile (4 threads, 4 GB VRAM, no ray queries)

*(inferred, from the sources and `AGENTS.md`)*

- **Nothing in the cloud pass needs ray queries.** It marches textures; Primary's hit distance comes from whichever backend ran.
- **The floor is the sources' own quality ladder:** trace at quarter resolution and reconstruct (UE mode 0, RDR2), fewer view samples (Frostbite 16, Nubis 54 to 96), a single Wrenninge octave (UE: "games should use at most one", default 0), Beer shadow maps instead of ray-marched shadows (UE docs recommend them for console-class), no secondary shadow march and no ground-bounce trace (H20 p.41 lists it as optional).
- **The ceiling is higher resolution and more samples** (UE's cinematic quality starts from mode 0 and raises the sample scales), a second octave, per-step atmospheric transmittance (H20 p.42), and the ground-bounce trace.
- **Memory:** the grid cache is tens of MB (3.1), the noise 4.2 MB, the Weather fields a few MB; the budget is derived from `machine::profile()` with the floor at one clipmap level and the ceiling at the full set, and a test at both ends (`AGENTS.md`).
- **CPU:** the Weather fields are computed from seed, Climate and clock with fixed-size pieces (`machine::par_pieces`), reduced in piece order, and tested for the same hash at 1, 4 and all threads (`AGENTS.md`).

### 3.6 From the ground to orbit

- **The geometry of the limb** *(inferred; my arithmetic)*: a ray tangent to a layer's inner surface at radius R crosses `2·√(2Rh + h²)` of a shell of thickness h. For R = 320 km: h = 0.5 km gives 35.8 km, h = 2 km gives 71.7 km. For Earth (R = 6 371 km) and h = 2 km it is 319 km. At Nubis's distance-based step (`3 + 60·d/16384` m, N23 p.40), a 36 km segment that starts at the camera takes about 1 040 steps (the integral of 1/step from 0 to 36 km, my arithmetic); Nubis's budget was 54 to 96 *(stated, N17 p.95)*. A segment that starts far from the camera takes few steps, but they are coarse (the step is over a kilometre at 400 km), so the formula spends detail where the camera is and an orbit view needs its own quality target.
- **Levers the sources do show:** cull the part of the layer below the horizon (N17 p.98); step size that grows with distance (N23 p.40, p.163); a two-resolution split by distance (N23 p.174); a bounded tracing distance (UE docs). None of them is described for a camera outside the atmosphere.
- **What nobody documents (gap):** a cloud LOD for the orbit view. The candidate from the sources' own pieces *(inferred)* is to fade the 3D march into a **column-integrated impostor** beyond a distance: per direction, an analytic or tabulated optical depth through the layer from the coverage and type fields, lit with a single Beer term and the key light, and shaded like the top of a cloud from above. Where the fade begins is a measured trade-off (look against cost).
- **Orbit also needs the Planet's limb lit by clouds**, which the atmosphere tables already do for the clear sky (a lit limb at 10 and 20 Planet radii is a test in `crates/render/tests/atmosphere.rs`); the cloud layer must sit inside the same limb glow instead of in front of it *(inferred)*.
- **Zoom** (the owner's term for the descent from orbit) crosses every regime in one move: the shell is a thin tangent sheet at the limb, then a ceiling overhead, then a volume around the camera. The spike must run the **whole** path, not three snapshots.

### 3.7 "Use the whole machine"

- A serial hot path is a defect: the Weather fields are CPU work and are cut into fixed-size pieces on `machine::par_*`; the cloud march is GPU work sized to the adapter (a trace resolution and a sample count that scale up and down) and never a fixed constant *(inferred)*.
- The Reference part must be timed per thread for the CPU side and per pass for the GPU side, and the numbers put in the PR (`AGENTS.md`).
- Anything not cheap goes on the PR's follow-up list with its measured cost, and `docs/perf/resource-audit.md` is where it is recorded.

## 4. A candidate shape for #322 (judgement, not a decision)

1. **Representation:** Weather fields on the CPU (deterministic, parallel, small), procedural height-profile-and-noise density on the GPU, and an optional camera-following density clipmap as a cache for the light and shadow marches.
2. **Primary:** a compute cloud pass between `shade` and `post`, quarter to half resolution by profile, marching to the G-buffer's hit distance, with its own history and a transmittance-weighted front depth; haze applied once with `hazed` at that depth.
3. **Shadow and sky light:** a Beer shadow map (or a 2D transmittance map) for the key light's cloud shadow, read by both views; clouds rendered over black from the ground into the sun-free ground sky table.
4. **Reference:** option A (shared model, delta and ratio tracking) as the gate, option C as an optional look-dev truth. A "Clouds" row in the ADR 0005 ledger with its bound, and a re-derived bound for bounce rays through low clouds.
5. **Orbit:** the 3D march with horizon cull and growing steps, fading into a column-integrated impostor beyond a measured distance.
6. **Low end:** the same shape at its floor (one octave, quarter resolution, no secondary marches, one clipmap level).

## 5. What the 4090 spike (#136) should measure

The sources give no per-tier figures *(gap)*, so these are the measurements that would fill the table. Each is a pass time in `client bench` terms, on the 4090 and under `--profile low-end`:

- **Cases:** (1) ground, clouds overhead and at the horizon; (2) inside a thick cloud; (3) a low layer around a mountain top, with terrain behind and in front; (4) orbit, a whole-limb view and the descent (Zoom) as one continuous path; (5) camera in the gap between two layers.
- **Primary:** cloud pass time at quarter and half resolution; steps taken per ray (mean and worst) by case; the cost with and without the density clipmap; the cloud history's validity inside a cloud; the effect on the `denoise` and `upscale` passes; cloud shadow edges against the denoiser's history.
- **Reference:** samples a second and the FLIP-against-truth curve at 1, 4, 16, 64 samples with clouds on, with a truth of 8 192 samples (the convergence phase's own recipe) for options A and C, plus the null-collision count a ray with a coarse majorant grid.
- **Both:** the 1% bound on whichever cap or estimator is chosen, tested against a thick and a thin cloud; the same image hash at 1, 4 and all threads for the Weather fields.

## 6. Open questions for #322

1. **Reference option:** A (shared model, no deep paths), B (thin clouds under the cap) or A with C as an optional look-dev mode? What optical depth and albedo does the art direction want, since B's feasibility turns on them?
2. **What does "same sky" mean?** Bit-identical Weather fields with GPU-float noise detail, or bit-identical everything? It decides whether any of the density is GPU-only.
3. **Clouds on bounce rays and on camera rays to nearby terrain:** does the Reference track them (cost) or take a ledger row (bound)? Low clouds on terrain are in the owner's brief, so the existing no-haze-on-bounce row cannot be reused.
4. **One sky table or a field?** The sun-free ground sky is one value per frame; under broken cloud the sky light varies across the ground. Is one table, with a ledger row, enough for the look?
5. **Cloud shadow map:** Beer shadow map or a 2D transmittance map, and how does it behave toward the limb of a 320 km Planet and for the moon's key?
6. **Altitudes and layers:** how many layers, at what heights against 8 km peaks and 4 km trenches, and what thickness? The limb path length (36 to 72 km for 0.5 to 2 km) scales with it.
7. **Orbit LOD:** is the column-integrated impostor acceptable to the art direction, and where does it fade?
8. **Where it sits in the frame:** a separate cloud pass with its own history between `shade` and `post`, against folding it into the TAAU's history. Which pass owns the cloud's front depth?
9. **Evolution:** is "pseudomotion" (advected density, a slowly changing 2D coverage field) enough for storms that "travel", or does the density need a time dimension?
10. **The `needs-benchmark` plan:** which cases are gated, and does the real-time run (`--streaming --real-time`) get a cloud-on variant?

## Sources and how far each was read

| Key | Source | Read |
|---|---|---|
| N17 | Schneider and Vos, "Nubis: Authoring Real-time Volumetric Cloudscapes with the Decima Engine", SIGGRAPH 2017 Advances in Real-Time Rendering. <https://advances.realtimerendering.com/s2017/Nubis%20-%20Authoring%20Realtime%20Volumetric%20Cloudscapes%20with%20the%20Decima%20Engine%20-%20Final%20.pdf> | Slide text and notes, in full (text extracted from the PDF). Slide images and in-slide code not inspected |
| N23 | Schneider, "Nubis³: Methods (and madness) to model and render immersive real-time voxel-based clouds", SIGGRAPH 2023 Advances. <https://advances.realtimerendering.com/s2023/Nubis%20Cubed%20(Advances%202023).pdf>; course page <https://advances.realtimerendering.com/s2023/index.html> | Extracted text of 208 pages. Most slides are images, so numbers in images (the platform and GPU for the costs) are not in my text |
| N15 | Schneider, "The Real-Time Volumetric Cloudscapes of Horizon Zero Dawn", SIGGRAPH 2015. <https://advances.realtimerendering.com/s2015/> | Not read; used only through N17, N23 and H20. Its GPU target of 2 ms is stated in N17 p.10–11 |
| F16 | Hillaire, "Physically Based Sky, Atmosphere and Cloud Rendering in Frostbite", SIGGRAPH 2016 course notes. <https://media.contentapi.ea.com/content/dam/eacom/frostbite/files/s2016-pbs-frostbite-sky-clouds-new.pdf> | Cloud sections (§5), the performance table, the future work |
| H20 | Hillaire, SIGGRAPH 2020 "Physically Based Shading in Theory and Practice" slides, the Unreal sky, atmosphere and cloud talk. <https://blog.selfshadow.com/publications/s2020-shading-course/hillaire/s2020_pbs_hillaire_slides.pdf> | The cloud part (p.24–44), speaker notes included |
| UE | Epic, "Volumetric Clouds" documentation. <https://dev.epicgames.com/documentation/en-us/unreal-engine/volumetric-cloud-component-in-unreal-engine>; the cvar names and defaults come from the component-properties page and the console variables reference, seen through a search result and not read in full: <https://dev.epicgames.com/documentation/unreal-engine/volumetric-cloud-component-properties-in-unreal-engine>, <https://dev.epicgames.com/documentation/unreal-engine/unreal-engine-console-variables-reference> | The main page via a fetch (summarised by the fetch tool); the cvar page not read in full |
| B19 | Bauer, "Creating the Atmospheric World of Red Dead Redemption 2: A Complete and Integrated Solution", SIGGRAPH 2019 Advances. <https://advances.realtimerendering.com/s2019/index.htm> | Abstract only; the course page links no slides for it. What I say about its technique is Hillaire's description (H20 p.25, p.37) |
| W13 | Wrenninge, Kulla and Lundqvist, "Oz: the great and volumetric", SIGGRAPH 2013 Talks. <https://fpsunflower.github.io/ckulla/data/oz_volumes.pdf> | Not read; the technique as F16 §5.8 and N17 p.84–85 describe it |
| NV18 | Novák, Georgiev, Hanika and Jarosz, "Monte Carlo methods for volumetric light transport simulation", Computer Graphics Forum 37(2), 2018. <https://jannovak.info/publications/VolumeSTAR/VolumeSTAR.pdf> | Sections on ray marching, delta tracking, ratio tracking read; the rest skimmed by search |
| K17 | Kutz, Habel, Li and Novák, "Spectral and decomposition tracking for rendering heterogeneous volumes", ACM TOG 36(4), 2017. <https://disneyanimation.com/publications/spectral-and-decomposition-tracking-for-rendering-heterogeneous-volumes/> | Abstract only, through a search result |
| KP21 | Kettunen, d'Eon, Pantaleoni and Novák, "An unbiased ray-marching transmittance estimator", 2021. <https://arxiv.org/abs/2102.10294> | Abstract only |
| MSFS | Microsoft Flight Simulator 2020/2024 | **No first-party rendering source found.** Only press and forum material (an FSElite overview, an EAA preview, AVSIM forum posts), which I did not rely on |
| Repo | `crates/render/src/{atmosphere,tracer,denoise,daylight,sun}.rs`; `shaders/{sky,atmosphere,atmosphere_model,pathtrace,primary,shade,trace,trace_hw,denoise,upscale}.wgsl`; ADR 0005; `AGENTS.md`; `docs/agents/benchmarking.md`; `docs/measurements.md`; `docs/research/{voxel-path-tracing,inspiration-elements-engine,inspiration-john-lin-crystal-islands}.md` | Read for the facts in section 2 |

Not found or not checked: the GPU Pro 7 chapter; Schneider's 2015 and 2022 decks directly; Bauer's slides; any Asobo engineering source; any published orbit LOD for volumetric clouds; any published per-GPU-tier cloud cost beyond the console figures above.

## Appendix: the slab simulation

A plane-parallel homogeneous slab, a path entering at the top going straight down, free paths from `Exp(1)` in optical depth, Henyey-Greenstein scattering, absorption with probability `1 − albedo` at each event, analog (unit weights). The share reported is of the light that *exits*, from paths with more than N scattering events (so it is what a depth cap at N would throw away); paths still alive at the limit of 100 000 events count in the 256 column. 200 000 paths up to optical depth 30, 60 000 at 100, one seed (12345); the standard error of the shares is a fraction of a percentage point at the sizes above. It is a homogeneous slab, not a cloud; it says how the *cap* and the *approximation's order* behave, not how a particular cloud looks.

```python
import numpy as np
rng = np.random.default_rng(12345)

def hg_cos(g, n):
    u = rng.random(n)
    if abs(g) < 1e-3:
        return 1 - 2*u
    s = (1 - g*g) / (1 - g + 2*g*u)
    return (1 + g*g - s*s) / (2*g)

def run(tau, albedo, g, n, cap=256, maxev=100_000):
    z = np.zeros(n); mu = np.ones(n)
    alive = np.ones(n, bool); order = np.zeros(n, np.int64)
    exited = np.zeros(n, bool)
    for _ in range(maxev):
        idx = np.nonzero(alive)[0]
        if idx.size == 0: break
        z[idx] += mu[idx] * -np.log(rng.random(idx.size))
        out = (z[idx] < 0) | (z[idx] > tau)
        exited[idx[out]] = True; alive[idx[out]] = False
        idx = idx[~out]
        ab = rng.random(idx.size) > albedo
        alive[idx[ab]] = False
        idx = idx[~ab]
        order[idx] += 1
        c = hg_cos(g, idx.size); phi = 2*np.pi*rng.random(idx.size)
        m = mu[idx]
        mu[idx] = np.clip(m*c - np.sqrt(np.maximum(0, 1-m*m))*np.sqrt(np.maximum(0, 1-c*c))*np.cos(phi), -1, 1)
    over = ((order > cap) & exited).sum() + alive.sum()
    return exited.mean(), order[exited].mean(), np.percentile(order[exited], 99), \
           ((order > 64) & exited).sum() / n / exited.mean(), over / n / exited.mean()
```
