# How Voxy and Distant Horizons choose far detail, and how it looks

Date: 2027-01-01. Copied into the repo for [#788](https://github.com/theHimanshuShekhar/bhayanakvoxel/issues/788); only the picture paths changed, to source links. The [Voxyris](https://cdn.modrinth.com/data/zwghPdKt/images/d035c1f7831ce6829e39e47c5914228198de66e3.webp) picture is from a modpack, not from official Voxy.

Static reading of source and web pages. Nothing was built or run.
Labels: [S] source, [C] arithmetic, [I] inference. "User report" means one person's claim.

Versions read:
- Voxy `62d5ef5` (0.2.21-beta, branch dev). All rights reserved. Ideas only.
- Distant Horizons (DH) `7090010`, core `fcd9e51` (3.5.1-dev). LGPL v3.

Link bases:
- V = https://github.com/MCRcortex/voxy/blob/62d5ef5d1c7b9120595c85d3d42fbd846db37a1b/src/main
- C = https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/core/src/main
- A = https://gitlab.com/distant-horizons-team/distant-horizons-core/-/blob/fcd9e51f64bed36ca036e41b5345f71cc7683669/api/src/main/java/com/seibel/distanthorizons/api
- D = https://gitlab.com/distant-horizons-team/distant-horizons/-/blob/70900104e88b4858b3f6eb3af80e8c5a91132f16

J = java/me/cortex/voxy, S = resources/assets/voxy/shaders, CJ = C/java/com/seibel/distanthorizons/core, SH = C/resources/assets/distanthorizons/shaders.

## 1. Voxy

### Levels [S]
- `MAX_LOD_LAYER = 4`: levels 0 to 4. Voxel = 1, 2, 4, 8, 16 blocks. [V/J/common/world/WorldEngine.java#L15]
- A section is 32^3 voxels at its level, so 32 to 512 blocks wide.
- Default render distance `16` top-level sections, shown as 512 chunks (8192 blocks). [V/J/client/config/VoxyConfig.java#L33, VoxyConfigMenu.java#L108-L121]

### Which level is drawn [S]
- Setting "subdivision size": default `64`, range 28 to 256, logarithmic slider. [V/J/client/config/VoxyConfig.java#L35, VoxyConfigMenu.java#L145-L160]
- Threshold = `size^2 / (width*height)`. [V/J/client/core/rendering/hierachical/HierarchicalOcclusionTraverser.java#L209-L211]
- The shader projects the 8 corners of a node box and takes the projected area in screen space. It splits the node if the area is over the threshold. [V/S/lod/hierarchical/screenspace.glsl#L67-L129, #L195-L197]
- So the setting is the side, in pixels, of a square with the same area as one section on screen. It does not depend on resolution or field of view. [C]
- If the children are not loaded, the parent stays on screen and the children are requested. [V/S/lod/hierarchical/traversal_dev.comp#L119-L172]
- An automatic size control (55 to 65 fps) exists, but its call is commented out. [V/J/client/core/VoxyRenderSystem.java#L296, #L429-L447]

### Pixels per voxel [C]
A drawn section has area between about size^2/4 and size^2. Face-on, one voxel side is size/64 to size/32 pixels.

| Setting | Face-on | Seen at a cube corner (divide by 1.32) |
|---|---|---|
| 28 (finest) | 0.44 to 0.88 px | 0.33 to 0.66 px |
| 64 (default) | 1 to 2 px | 0.76 to 1.5 px |
| 256 (coarsest) | 4 to 8 px | 3 to 6 px |

Level 0 near the camera is larger, because no finer level exists.
At 1440p and 70 degrees vertical view, default, face-on [C]: level 0 to about 1030 blocks, level 1 to 2060, level 2 to 4110, level 3 to 8220. At 8192 blocks a level-4 voxel is about 2 px.

### How 8 children become 1 voxel [S]
- [V/J/common/world/other/Mipper.java#L6-L84]
- The non-air child with the highest opacity wins. Ties go by a fixed corner order. The code appears to prefer the upper corner [I].
- Any non-air child beats air. So shapes only grow. There is no majority vote and no colour average.
- Opacity is the block's light dampening. Leaves are forced to 15 (solid). [V/J/common/world/other/Mapper.java#L370-L378]
- If all 8 are air, block light and sky light are averaged.
- Grass and flowers have opacity 0. Any solid sibling beats them. A plant beats air. [C]
- Water has low opacity, so sand or stone in the same 2x2x2 should beat it. Shallow water could turn into shore at far levels. [I, not tested]

### Shading and texture at far levels [S]
- Each block state is baked to 6 face textures of 16x16 from its real model. [V/J/client/core/model/ModelFactory.java#L63]
- Texture mips are averaged in linear light. [V/J/client/core/model/TextureUtils.java#L246-L286]
- Solid leaf textures have their holes filled with the nearest colour, so leaves are solid. [V/J/client/core/model/MipGen.java; ModelFactory.java#L275-L295]
- Colour = texture x biome tint x light. Sky and block light are stored per voxel (4 bits each). Faces have the vanilla-style up/down/side darkening. [V/S/lod/gl46/quads.frag#L198-L230; S/lod/quad_util.glsl#L108-L231]
- A level-4 voxel appears to show one block texture stretched over 16 blocks, mipmapped. [I from quad_util.glsl#L161-L194]
- Ambient occlusion is screen-space: 12 or 24 samples, radius 1.5 blocks. Automatic quality by video memory. [V/S/post/ssao.comp; J/client/core/SSAO.java#L32-L58]
- Fog modes default to fog and fade. Alpha fades out over the last 10% of Voxy's range (the outer edge). [V/J/client/core/NormalRenderPipeline.java#L32-L135]
- Vanilla border: a hard depth mask. [V/S/post/setup_stencil_depth.frag; S/lod/gl46/quads.frag#L248-L252] I found no cross-fade there or between levels. [I]
- Water is meshed as a separate translucent layer.

## 2. Distant Horizons

### Levels and distance rule [S]
- Level n = 2^n blocks per column.
- `level = (int)(log(distance / unit) / log(base))`, using horizontal distance. Zoom raises quality. [CJ/render/QuadTree/LodQuadTree.java#L1360-L1446]
- The tree can draw a section one level finer than expected. [same file #L615-L677]
- Presets (base, unit in chunks; unit is multiplied by 16): LOWEST 2.0/4, LOW 2.0/8, MEDIUM 2.0/12 (default), HIGH 2.2/16, EXTREME 2.2/20. [A/enums/config/EDhApiHorizontalQuality.java; CJ/config/Config.java#L199-L207]
- "Max horizontal resolution" caps the finest level: BLOCK (default), TWO_BLOCKS, FOUR_BLOCKS, HALF_CHUNK, CHUNK.
- Default radius 256 chunks (4096 blocks). [CJ/config/Config.java#L186-L196]

### Pixels per column at 1440p, 70 degrees vertical [C]
Pixels per block = 1028 / distance. Section-centre rounding can shift a band by one level.

| Preset | Levels 1,2,3,4 start at (blocks) | Column size at band start to end |
|---|---|---|
| LOWEST | 128, 256, 512, 1024 | 16 to 8 px |
| LOW | 256, 512, 1024, 2048 | 8 to 4 px |
| MEDIUM | 384, 768, 1536, 3072 | 5.4 to 2.7 px |
| HIGH | 563, 1239, 2726, 5997 | 3.7 to 1.7 px (slowly falling) |
| EXTREME | 704, 1549, 3407, 7496 | 2.9 to 1.3 px (slowly falling) |

| Distance | MEDIUM | EXTREME |
|---|---|---|
| 512 blocks | level 1, 4.0 px | level 0, 2.0 px |
| 1024 | level 2, 4.0 px | level 1, 2.0 px |
| 4096 | level 4, 4.0 px | level 3, 2.0 px |

DH's rule is fixed in blocks. So pixels per column change with resolution and field of view. Voxy's do not.

### Vertical detail [S]
Each column is a list of coloured vertical runs. Maximum runs by level [A/enums/config/EDhApiVerticalQuality.java]:
HEIGHT_MAP 1; LOW 4,4,4,3...1; MEDIUM (default) 6,6,6,4...1; HIGH 16,16,12,12,8...; VERY_HIGH 32,16,12...; EXTREME 64,32,32,32,16...; PIXEL_ART 512,256,128,64...

### Colour [S]
- 2x2 columns merge per height slice. The most common block id of the 4 wins. Air never wins. Light is averaged over the winners only. [CJ/dataObjects/fullData/sources/FullDataSourceV2.java#L712-L1056]
- When runs are squeezed, a merged run keeps its top block's colour. [CJ/dataObjects/transformers/FullDataToRenderDataTransformer.java#L306]
- A block's flat colour is the linear-light average of its texture, weighted by alpha. Empty pixels are skipped. Leaf pixels count as fully opaque. Flower petals get extra weight. [D/common/src/main/java/com/seibel/distanthorizons/common/wrappers/block/ClientBlockStateColorCache.java#L605-L675]
- Biome tint is per block and biome. [FullDataToRenderDataTransformer.java#L819-L870]
- Ignored plants (default: non-colliding blocks, such as tall grass) tint the block below. Config comment: "a red flower will tint the grass below it red". [Config.java#L950-L975]
- Transparency default is COMPLETE. Water colour is tinted. Kelp and seagrass are replaced; lily pads are handled.

### Looks-related features [S]
- Textured LODs: on, up to level 2 (4-block columns). The atlas stores each texture as a ratio to the flat colour, so the average colour is kept. "distant LODs always use flat colors". [Config.java#L671-L700; SH/terrain/gl/frag.frag#L110-L145]
- Real block shapes: only at level 0. [CJ/dataObjects/render/textures/BlockRenderRegistry.java#L437-L442]
- Noise texture: on, only on untextured faces. 4 steps per block, intensity 0.05, fades out by 1024 blocks. Config says it makes LODs "appear more detailed". [Config.java#L637-L668; frag.frag#L46-L72]
- Shading: vanilla side darkening. SSAO on: 6 samples, radius 4, strength 0.2, minimum light 0.25, fade distance 1600 (Blaze renderer). [D/common/src/main/java/com/seibel/distanthorizons/common/render/blaze/postProcessing/BlazeDhSsaoRenderer.java#L201-L207]
- Fog: exponential squared, density 2.5, start 0.4, end 1.0; optional height fog. [Config.java#L478-L540; SH/fog/gl/fog.frag] The units in the config comment may be stale.
- Vanilla to LOD: a screen-door dither (4x4 Bayer pattern) from the clip distance to 1.5 x that distance. [frag.frag#L153-L172] A second fade pass blends vanilla chunks by distance (default DOUBLE_PASS). [Config.java#L319-L339; SH/fade/gl]
- Overdraw: automatic near clip at 0.2 to 0.9 of the vanilla render distance, less when moving fast. [CJ/util/RenderUtil.java#L136-L200]
- Anti-aliasing: on by default; the vertex shader has TAA jitter. [Config.java#L137; SH/terrain/gl/vert.vert]
- Earth curvature: off by default; 1 = real Earth radius. [Config.java#L980-L995; vert.vert#L98-L110]

Preset bundle (MINIMUM to EXTREME) [CJ/config/eventHandlers/presets/RenderQualityPresetConfigEventHandler.java]: SSAO off,off,on,on,on; block models off,off,on,on,on; biome blend 0,1,3,3,3; cave culling on,on,on,off,off.

## 3. Praise and complaints about the look

No developer statement about far-view looks was found beyond config comments and gallery captions. GitLab comment threads need a login, so only DH issue text was read. Reddit gave no results.

### Voxy (all user reports)
- Moire and shimmer on far slopes, even when still. https://github.com/MCRcortex/voxy/issues/763
- Shimmer on large glass surfaces; a second user blames missing mipmaps/anti-aliasing. https://github.com/MCRcortex/voxy/issues/570
- Flicker on inclines; some users blame moire and AO. https://github.com/MCRcortex/voxy/issues/310
- Chunks flicker between quality levels. https://github.com/MCRcortex/voxy/issues/671
- Gaps at level seams. https://github.com/MCRcortex/voxy/issues/663
- Water colour border against vanilla with fog on. https://github.com/MCRcortex/voxy/issues/658
- Ocean border line, "really doesn't look good" (old, closed). https://github.com/MCRcortex/voxy/issues/13
- Missing far trees in an early rewrite (closed, old). https://github.com/MCRcortex/voxy/issues/89

### Distant Horizons
- Large flat one-colour areas; asks for noise (2022, the noise option now exists). User report. https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/236
- Textured LODs shimmered on cherry canopies due to mip selection (3.3.3, closed; current code uses `textureGrad`). User report with a test. https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1331
- Water colour mismatch with vanilla (closed, title only read). https://gitlab.com/distant-horizons-team/distant-horizons/-/issues/1389

### Praise
Weak evidence only. A comparison page on the unofficial site voxy-mod.com says Voxy keeps far shapes more recognisable and hides the handoff better: https://www.voxy-mod.com/voxy-or-distant-horizons/ (seen through a search summary; who runs it is unknown). I could not read video comments.

## 4. Other micro-voxel and voxel work

- ESVO (Laine and Karras 2010): cubes look acceptable when each voxel projects under one pixel; larger cubes swell silhouettes, so they add "contour" slabs. Traversal stops when the voxel is small enough. https://users.aalto.fi/~laines9/publications/laine2010i3d_paper.pdf (section 3.2 and the traversal text)
- Aokana (2025): builds a coarse voxel if at least 2 of 8 children are filled, and takes their AVERAGE colour. Level choice is `ChunkSize x StreamingFactor - distance`, not a pixel target. https://arxiv.org/pdf/2505.02017 (section 3.4)
- Octo (Douglas Dwyer): lists LOD ray marching; no pixel target found. https://github.com/DouglasDwyer/octo-release
- Teardown: about 10 cm voxels (third-party blog); no distance LOD statement found. https://playqub.it/blog/teardown-voxel-destruction/
- John Lin, Gabe Rundlett/gvox, Ethan Gore, Lay of the Land: no pixels-per-voxel or far-simplification statement found in a few searches. That does not show none exists.

## 5. What the pictures show

Each name below links to the picture at its source. Sizes are estimates by eye. Gallery images do not state quality settings, except where noted. Most are high aerial views, which flatter LOD.

- [voxy-hc9-512rd.png](https://cdn.modrinth.com/data/fxxUqruK/images/4c41eca7952430b00a43f065ddefb0a7eae0ea90.png) (no shaders): sharp to the hard world edge, no haze. Trees are 1 to 3 px speckles. Forests read as grain. Colour variation is high, from real textures and biome tint. Grain looks like aliasing in a still.
- [voxy-hc10.jpeg](https://cdn.modrinth.com/data/fxxUqruK/images/4abc2382f5198157874a19235be49fbcb4db4243.jpeg) (no shaders, 3840 wide): voxels about 5 px near the lower middle, about 1.5 to 3 px far (estimated from a crop). Trees are clumps of small cubes. Black pinholes and thin black lines show in water and land. Stepped water-colour boundary in the foreground. No distance haze on land.
- [voxy-issue763-shimmer.jpeg](https://github.com/user-attachments/assets/ea72839c-f801-4d11-991f-c3762f0472a9) (shaders, 1440p, ground level): far mountain has dense regular stripes from 1-block terraces (moire). Far trees are small but keep round crowns. Shader haze gives depth. This is the closest image to a normal player view.
- [voxyris-pack-2048chunks-shaders.webp](https://cdn.modrinth.com/data/zwghPdKt/images/d035c1f7831ce6829e39e47c5914228198de66e3.webp) (shaders): voxels fine to mid-distance; forests keep a bumpy canopy. Far third melts into warm haze that hides detail.
- [dh-256rd-default.png](https://cdn.modrinth.com/data/uCdwusMi/images/80be8f6d024e322dc5a7538a4a0b187f2bc87210.png) (top-down): flat colour patches, hard borders between shades, snow speckle. Trees are dark and light mottling only.
- [dh-1024rd.jpeg](https://cdn.modrinth.com/data/uCdwusMi/images/8a194aa0cdd60a695550eb53110a6f61d880db57.jpeg): blocky far islands a few px wide, flat saturated water, strong distance fog that hides the last band.
- [dh-variable-detail.webp](https://cdn.modrinth.com/data/uCdwusMi/images/64be1aeaa896ca5a58bce6913889753392243eaa.webp) (level colours on the left): boundaries are straight bands. Near forest is individual bumps; further out canopies become a fine carpet. I could not see a clear break between levels on the normal half.
- [dh-detail-levels.png](https://cdn.modrinth.com/data/uCdwusMi/images/d5f93698471dc707413ec7185a19f3a99aa0b20e.png): same column at 6 levels. Flowers become coloured blocks, caves close or turn black, the tree crown becomes a slab, then it floats above the ground at the coarsest levels. Fine texture turns to flat noise.
- [dh-shader-mountains.jpeg](https://cdn.modrinth.com/data/uCdwusMi/images/04d77db55375ede5d618dcaf681a0ea48b5d9ba0.jpeg) (shaders): conifers keep pointed, stepped shapes well into the distance. Mist and light shafts hide the change in detail. Far mountains read as textured relief.
- [dh-shader-ocean.jpeg](https://cdn.modrinth.com/data/uCdwusMi/images/3f13238c08f630ba2fc444864d1e29a7a15e2aab.jpeg) (shaders): far forest is a soft fine grain in blue haze. No visible level lines.

## 6. Points for a 5 cm, 1 px, path-traced engine [I]

- Both mods are coarser than 1 px by default: Voxy 1 to 2 px, DH 2.7 to 5.4 px. Users still report moire in Voxy. I infer that a 1 px limit does not by itself prevent shimmer. In the one picture, regular 1-voxel terraces are where the stripes show.
- Both pick one winning block and let any solid beat air. Colour stays crisp, but shapes grow and thin things fatten. Aokana averages colour and needs 2 of 8.
- Voxy keeps far colour rich with real textures and mips. DH falls back to flat colour plus noise. One user (2022) asked for noise because large areas looked flat.
- Haze does much of the work in the good-looking shader shots.

## Not verified

- Nothing was built or run. No in-game view, no motion. Popping and swimming cannot be judged from stills.
- No image with a stated DH preset (default against highest), and no DH ground-level daytime image without shaders.
- Shader packs replace much of the mods' own shading, so shader shots show the pack as much as the mod.
- Voxy water behaviour in the mipper and use of its occupancy set for AO were not tested or fully traced.
- DH GitLab replies and Reddit were not read.
