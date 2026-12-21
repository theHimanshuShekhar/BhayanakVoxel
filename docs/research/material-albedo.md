# Real-world albedo, roughness and metalness for every Material (#466)

Research for the map #462 (a crisp and beautiful look on a physical base plus a grade). Branch `research/material-albedo`, never merged. `crates/materials/materials.toml` is **not** edited; the numbers below are proposals for the build tickets.

## Gist

- `colour` is documented as linear RGB, and it is used that way. Read as linear, today's natural Materials average a luminance of **0.40** and the building ones **0.53**. Measured surfaces sit at 0.05 to 0.35 for nearly everything except snow, sand, pale limestone and white things.
- Proposed values cut the natural Materials' luminance by about **0.47x at the median** (mean 0.40 to 0.22) and the building ones by about 0.53x (mean 0.53 to 0.38). 47 of the 79 Materials are flagged FAR below (my judgement: outside the measured range by roughly 1.5x or more).
- Biggest offenders: **soil** (green, grass-coloured, 0.44 luminance; real soil is brown, 0.08 to 0.25), **rock** and the stones (0.45 against 0.10 to 0.35), **sand** and **red sand** (0.67 against about 0.35), **vegetation** (grass, leaves, moss, cactus at 2 to 4x the visible albedo), **wood and planks**, **lava and molten core** (a bright orange albedo under a bright emission; the crust is nearly black), **clay and brick**.
- Close to reality already: snow, water, copper, iron, glass tints, coal, obsidian, conifer needles (relatively), the saturated flowers' peak channel.
- Why it matters for the glow (#462): a closed multi-bounce light field scales by about 1/(1 - rho). At a mean rho of 0.40 that is 1.66x; at 0.22 it is 1.28x. High albedos feed every bounce, so shade is lit by lit neighbours and the image looks flat and self-lit.
- Trap: broadband albedo tables (green grass 0.25, conifer forest 0.08 to 0.11, deciduous 0.15 to 0.18) include near-infrared, where leaves reflect 40 to 60 percent. An RGB renderer needs the **visible** albedo, which is 3 to 5 times lower for vegetation. Using Lagarde's grass 0.25 as an RGB value is the likely cause of today's too-bright greens.

## Sources and confidence

Fetched and read this session (primary or close to it):

- **S1** physicallybased.info, via its public API `https://api.physicallybased.info/materials` (86 measured or curated entries, linear base colour, metalness, roughness). Used for Sand [0.44, 0.386, 0.231], Snow 0.85 grey, Concrete 0.51, Brick [0.262, 0.095, 0.061], Marble [0.83, 0.791, 0.753], Charcoal 0.02, Iron [0.53, 0.513, 0.494], Copper [0.932, 0.623, 0.522], Stainless Steel [0.669, 0.639, 0.598], Office Paper [0.794, 0.834, 0.884], Bone [0.793, 0.793, 0.664], Gray Card 0.18. Caveat: its roughness is 0 for most entries (not a measured roughness), so roughness picks below are art picks guided by the DONTNOD chart, not copied from it.
- **S2** Sebastien Lagarde, "Feeding a physically based shading model" (2011): linear albedos charcoal 0.04, fresh asphalt 0.04, worn asphalt 0.12, bare soil 0.17, green grass 0.25, desert sand 0.40, new concrete 0.55, ocean ice 0.5 to 0.7, fresh snow 0.8 to 0.9; recommends an sRGB diffuse range of 50 to 240 (linear 0.03 to 0.87); metal reflectance sRGB 186 to 255; warns that artists author albedo too dark. (Those are broadband figures, see the trap above.)
- **S3** Lagarde, "DONTNOD physically based rendering chart for Unreal Engine 4" (2014): non-metal base colour 50 to 243 sRGB, metal reflectance 186 to 255 sRGB; values taken from calibrated photos with specular lowered.
- **S4** Wikipedia "Albedo" table (secondary; I followed it to the cited works): Markvart (bare soil 0.17, grass 0.25, new concrete 0.55, sea ice 0.5 to 0.7), Betts and Ball 1997 (conifer forest 0.08 to 0.11), Tetzlaff (desert sand 0.40), Perovich and Polashenski 2012 (snow, sea ice), Hall and Martinec (snow 0.9 fresh, 0.4 melting, 0.2 dirty). I did not open those papers.

**Not fetched, from the published literature as I know it, flagged "S5" and lower confidence:** USGS Spectral Library v7 (Kokaly et al. 2017) and ASTER/ECOSTRESS spectral library (Baldridge et al. 2009) for rock, soil and mineral reflectance; Gates et al. 1965 and Knipling 1970 for leaf spectra (visible green peak 0.10 to 0.20, red and blue 0.03 to 0.06, NIR 0.4 to 0.6); Lobell and Asner 2002 for soil getting 2 to 3x darker when wet; Post et al. 2000 for soil colour and albedo. The S5 ranges are my reading of those, rounded; **verify with a pass over the USGS and ASTER downloads before locking any S5-only row** (rock, soil, wood, bark, vegetation, cloth, rope, thatch). Rows resting on S1 to S4 (sand, snow, concrete, brick, marble, charcoal, iron, steel, copper, ice) are solid.

## Table

All colours are linear RGB. "x lum" is proposed luminance over today's (Rec.709 weights). The roughness column shows the pick, with today's value in brackets where it changes. Metalness is 0 for everything but the three metals; for those, `colour` is the specular F0 colour, as the header says. FAR marks a Material whose luminance is outside or well away from the measured range.

| id | Material | today (lin RGB) | measured range (luminance / band) | proposed (lin RGB) | rough. | metal | x lum | src |
|--:|--|--|--|--|--:|--:|--:|--|
| 1 | rock **FAR** | 0.45, 0.43, 0.4 | 0.10-0.35 | 0.22, 0.21, 0.19 | 0.9 | 0 | 0.49 | S2,S5 |
| 2 | soil **FAR** | 0.3, 0.5, 0.2 | 0.08-0.25 (dry), 0.05-0.12 (moist) | 0.17, 0.12, 0.08 | 1.0 | 0 | 0.29 | S2,S4,S5 |
| 3 | grassy soil **FAR** | 0.22, 0.42, 0.12 | vis. 0.04-0.12 (broadband 0.20-0.26 incl. NIR) | 0.08, 0.17, 0.035 | 1.0 | 0 | 0.40 | S2,S4,S5 |
| 4 | clay **FAR** | 0.55, 0.38, 0.28 | 0.12-0.30 | 0.29, 0.16, 0.1 | 0.85 | 0 | 0.45 | S5 |
| 5 | gravel **FAR** | 0.5, 0.48, 0.45 | 0.15-0.30 | 0.25, 0.24, 0.22 | 0.95 | 0 | 0.50 | S5 |
| 6 | sand **FAR** | 0.76, 0.65, 0.4 | 0.30-0.50 | 0.42, 0.36, 0.22 | 0.9 (1.0) | 0 | 0.55 | S1,S2,S4 |
| 7 | sandstone **FAR** | 0.68, 0.52, 0.32 | 0.20-0.40 | 0.38, 0.25, 0.14 | 0.9 | 0 | 0.50 | S5 |
| 8 | limestone **FAR** | 0.78, 0.75, 0.66 | 0.30-0.60 | 0.45, 0.43, 0.37 | 0.85 | 0 | 0.57 | S5 |
| 9 | shale **FAR** | 0.3, 0.31, 0.34 | 0.08-0.20 | 0.12, 0.12, 0.13 | 0.85 | 0 | 0.39 | S5 |
| 10 | granite **FAR** | 0.62, 0.55, 0.52 | 0.15-0.35 | 0.27, 0.22, 0.2 | 0.75 (0.7) | 0 | 0.41 | S5 |
| 11 | basalt **FAR** | 0.18, 0.18, 0.2 | 0.05-0.12 | 0.08, 0.08, 0.085 | 0.8 | 0 | 0.44 | S5 |
| 12 | obsidian | 0.05, 0.05, 0.07 | 0.02-0.05 | 0.02, 0.02, 0.025 | 0.1 | 0 | 0.40 | S5 |
| 13 | deep rock **FAR** | 0.25, 0.23, 0.24 | stylised (dark rock) | 0.12, 0.11, 0.115 | 0.9 | 0 | 0.48 | S5 |
| 14 | snow | 0.92, 0.94, 0.98 | 0.80-0.90 fresh, 0.4-0.6 old, 0.2 dirty | 0.82, 0.84, 0.87 | 0.7 (1.0) | 0 | 0.89 | S1,S2,S4 |
| 15 | ice **FAR** | 0.65, 0.8, 0.92 | 0.30-0.60 (bare ice 0.3-0.5) | 0.55, 0.7, 0.8 | 0.1 | 0 | 0.87 | S1,S4,S5 |
| 16 | molten core **FAR** | 0.8, 0.2, 0.04 | crust 0.03-0.08; colour is emission | 0.05, 0.03, 0.025 | 0.8 (0.6) | 0 | 0.11 | S5 |
| 17 | crystal | 0.35, 0.6, 0.95 | stylised (gem body colour) | 0.3, 0.52, 0.85 | 0.1 (0.05) | 0 | 0.87 | S5 |
| 18 | bark **FAR** | 0.28, 0.19, 0.12 | vis. 0.06-0.20 | 0.09, 0.06, 0.04 | 0.9 (1.0) | 0 | 0.32 | S5 |
| 19 | wood **FAR** | 0.55, 0.38, 0.22 | 0.15-0.45 (fresh pine to oak) | 0.32, 0.2, 0.1 | 0.8 (0.85) | 0 | 0.54 | S5 |
| 20 | leaves **FAR** | 0.16, 0.38, 0.1 | leaf vis. R 0.03-0.06, G 0.10-0.20, B 0.03-0.05 | 0.05, 0.13, 0.03 | 0.7 (0.95) | 0 | 0.34 | S2,S5 |
| 21 | dry grass **FAR** | 0.6, 0.52, 0.25 | 0.20-0.40 | 0.3, 0.23, 0.09 | 1.0 | 0 | 0.45 | S2,S5 |
| 22 | moss **FAR** | 0.15, 0.35, 0.12 | vis. 0.03-0.10 | 0.04, 0.1, 0.025 | 1.0 | 0 | 0.28 | S5 |
| 23 | flowers | 0.85, 0.25, 0.4 | petal peak 0.4-0.7 in its band | 0.55, 0.1, 0.2 | 0.8 (0.95) | 0 | 0.52 | S5 |
| 24 | cactus **FAR** | 0.18, 0.45, 0.22 | vis. 0.04-0.12 | 0.05, 0.13, 0.05 | 0.6 (0.9) | 0 | 0.29 | S5 |
| 25 | glowing mushroom | 0.3, 0.55, 0.6 | stylised | 0.15, 0.28, 0.3 | 0.8 | 0 | 0.51 | - |
| 26 | glowing moss | 0.2, 0.45, 0.15 | stylised (as moss) | 0.04, 0.1, 0.03 | 1.0 | 0 | 0.22 | - |
| 27 | water | 0.016, 0.0648, 0.0953 | irradiance refl. 0.02-0.10, red ~0.001 | 0.016, 0.0648, 0.0953 | 0.02 | 0 | 1.00 | S5 |
| 28 | lava **FAR** | 0.8, 0.18, 0.03 | crust 0.03-0.08; colour is emission | 0.05, 0.03, 0.025 | 0.7 (0.5) | 0 | 0.11 | S5 |
| 29 | red sand **FAR** | 0.7, 0.35, 0.2 | 0.25-0.45 | 0.38, 0.17, 0.08 | 1.0 | 0 | 0.50 | S5 |
| 30 | coal | 0.06, 0.06, 0.07 | 0.02-0.08 | 0.04, 0.04, 0.045 | 0.6 (0.7) | 0 | 0.66 | S1,S2 |
| 31 | mud **FAR** | 0.25, 0.18, 0.12 | 0.05-0.12 (wet soil) | 0.07, 0.05, 0.035 | 0.4 | 0 | 0.28 | S5 |
| 32 | peat **FAR** | 0.14, 0.1, 0.07 | 0.04-0.10 | 0.045, 0.03, 0.02 | 1.0 | 0 | 0.31 | S5 |
| 33 | planks **FAR** | 0.62, 0.45, 0.26 | 0.25-0.50 (fresh pine/spruce) | 0.38, 0.25, 0.12 | 0.8 | 0 | 0.57 | S5 |
| 34 | dark planks **FAR** | 0.3, 0.2, 0.12 | 0.05-0.20 (dark oak, walnut) | 0.1, 0.06, 0.035 | 0.8 | 0 | 0.31 | S5 |
| 35 | stone bricks **FAR** | 0.5, 0.5, 0.52 | 0.15-0.40 | 0.25, 0.25, 0.26 | 0.85 | 0 | 0.50 | S5 |
| 36 | clay bricks **FAR** | 0.6, 0.28, 0.2 | 0.20-0.35 | 0.27, 0.1, 0.065 | 0.9 | 0 | 0.39 | S1,S5 |
| 37 | concrete **FAR** | 0.58, 0.58, 0.58 | 0.20-0.55 (aged to new) | 0.36, 0.36, 0.35 | 0.85 (0.9) | 0 | 0.62 | S1,S2,S4 |
| 38 | marble | 0.88, 0.87, 0.85 | 0.50-0.85 | 0.75, 0.73, 0.7 | 0.2 (0.25) | 0 | 0.84 | S1,S5 |
| 39 | iron | 0.56, 0.57, 0.58 | F0 0.50-0.60 | 0.53, 0.51, 0.49 | 0.45 (0.4) | 1 | 0.90 | S1,S2,S3 |
| 40 | steel | 0.7, 0.72, 0.75 | F0 0.55-0.70 | 0.67, 0.64, 0.6 | 0.3 (0.25) | 1 | 0.90 | S1,S3 |
| 41 | copper | 0.95, 0.64, 0.54 | F0 0.93,0.62,0.52 | 0.93, 0.62, 0.52 | 0.3 | 1 | 0.97 | S1,S2 |
| 42 | clear glass | 0.9, 0.95, 0.95 | tint only; F0 0.04 from ior | 0.9, 0.95, 0.95 | 0.02 | 0 | 1.00 | S2 |
| 43 | blue glass | 0.3, 0.5, 0.9 | stylised tint | 0.3, 0.5, 0.9 | 0.02 | 0 | 1.00 | - |
| 44 | amber glass | 0.9, 0.6, 0.15 | stylised tint | 0.9, 0.6, 0.15 | 0.02 | 0 | 1.00 | - |
| 45 | roof tiles **FAR** | 0.55, 0.22, 0.15 | 0.20-0.40 (terracotta) | 0.28, 0.1, 0.06 | 0.75 | 0 | 0.47 | S1,S5 |
| 46 | white cloth | 0.88, 0.88, 0.84 | 0.60-0.80 | 0.7, 0.7, 0.66 | 1.0 | 0 | 0.79 | S1,S5 |
| 47 | red cloth **FAR** | 0.65, 0.1, 0.1 | peak 0.3-0.5 | 0.38, 0.03, 0.03 | 1.0 | 0 | 0.48 | S5 |
| 48 | rope **FAR** | 0.6, 0.5, 0.32 | 0.20-0.40 | 0.3, 0.22, 0.12 | 1.0 | 0 | 0.45 | S5 |
| 49 | thatch **FAR** | 0.65, 0.55, 0.28 | 0.15-0.35 | 0.28, 0.21, 0.1 | 1.0 | 0 | 0.39 | S5 |
| 50 | white light | 1, 1, 1 | housing; emission dominates | 0.8, 0.8, 0.8 | 0.5 | 0 | 0.80 | S5 |
| 51 | warm light | 1, 0.75, 0.45 | housing; emission dominates | 0.8, 0.6, 0.36 | 0.5 | 0 | 0.80 | S5 |
| 52 | red light | 1, 0.2, 0.15 | housing; emission dominates | 0.8, 0.16, 0.12 | 0.5 | 0 | 0.80 | S5 |
| 53 | green light | 0.25, 1, 0.3 | housing; emission dominates | 0.2, 0.8, 0.24 | 0.5 | 0 | 0.80 | S5 |
| 54 | blue light | 0.25, 0.45, 1 | housing; emission dominates | 0.2, 0.36, 0.8 | 0.5 | 0 | 0.80 | S5 |
| 55 | purple light | 0.65, 0.25, 1 | housing; emission dominates | 0.52, 0.2, 0.8 | 0.5 | 0 | 0.80 | S5 |
| 56 | crystal blue | 0.08, 0.2, 0.75 | stylised (gem body colour) | 0.08, 0.2, 0.75 | 0.15 | 0 | 1.00 | - |
| 57 | crystal cyan | 0.05, 0.55, 0.65 | stylised (gem body colour) | 0.05, 0.55, 0.65 | 0.15 | 0 | 1.00 | - |
| 58 | crystal green | 0.1, 0.6, 0.12 | stylised (gem body colour) | 0.1, 0.6, 0.12 | 0.15 | 0 | 1.00 | - |
| 59 | crystal magenta | 0.65, 0.08, 0.55 | stylised (gem body colour) | 0.65, 0.08, 0.55 | 0.15 | 0 | 1.00 | - |
| 60 | crystal red | 0.7, 0.06, 0.06 | stylised (gem body colour) | 0.7, 0.06, 0.06 | 0.15 | 0 | 1.00 | - |
| 61 | crystal amber | 0.75, 0.38, 0.04 | stylised (gem body colour) | 0.75, 0.38, 0.04 | 0.15 | 0 | 1.00 | - |
| 62 | crystal white | 0.85, 0.85, 0.9 | stylised (gem body colour) | 0.85, 0.85, 0.9 | 0.15 | 0 | 1.00 | - |
| 63 | crystal violet | 0.35, 0.1, 0.75 | stylised (gem body colour) | 0.35, 0.1, 0.75 | 0.15 | 0 | 1.00 | - |
| 64 | podzol **FAR** | 0.33, 0.27, 0.22 | 0.08-0.20 | 0.11, 0.09, 0.07 | 1.0 | 0 | 0.33 | S5 |
| 65 | packed ice **FAR** | 0.55, 0.72, 0.88 | 0.30-0.60 | 0.5, 0.62, 0.7 | 0.3 | 0 | 0.86 | S1,S4,S5 |
| 66 | reef **FAR** | 0.82, 0.45, 0.4 | 0.15-0.50 | 0.4, 0.2, 0.17 | 0.9 | 0 | 0.46 | S5 |
| 67 | conifer needles **FAR** | 0.05, 0.17, 0.09 | vis. 0.02-0.06 | 0.03, 0.075, 0.03 | 0.75 (0.95) | 0 | 0.45 | S4,S5 |
| 68 | jungle leaves **FAR** | 0.05, 0.27, 0.06 | vis. 0.02-0.06 | 0.035, 0.1, 0.02 | 0.7 (0.95) | 0 | 0.39 | S4,S5 |
| 69 | savanna leaves **FAR** | 0.3, 0.34, 0.1 | vis. 0.05-0.15 | 0.12, 0.15, 0.04 | 0.8 (0.95) | 0 | 0.43 | S4,S5 |
| 70 | dry leaves **FAR** | 0.33, 0.4, 0.08 | 0.15-0.35 | 0.19, 0.2, 0.04 | 0.9 (0.95) | 0 | 0.51 | S5 |
| 71 | grass tuft **FAR** | 0.13, 0.34, 0.07 | vis. 0.04-0.12 | 0.07, 0.16, 0.03 | 0.8 (0.95) | 0 | 0.48 | S2,S5 |
| 72 | dry grass tuft **FAR** | 0.58, 0.5, 0.22 | 0.20-0.40 | 0.3, 0.23, 0.09 | 0.9 (0.95) | 0 | 0.47 | S5 |
| 73 | fern **FAR** | 0.06, 0.27, 0.09 | vis. 0.03-0.08 | 0.035, 0.12, 0.04 | 0.75 (0.95) | 0 | 0.45 | S5 |
| 74 | yellow flowers | 0.9, 0.72, 0.1 | peak 0.6-0.8 in R,G | 0.65, 0.42, 0.03 | 0.9 (0.95) | 0 | 0.62 | S5 |
| 75 | white flowers | 0.88, 0.88, 0.82 | 0.70-0.90 | 0.75, 0.75, 0.7 | 0.9 (0.95) | 0 | 0.85 | S5 |
| 76 | blue flowers **FAR** | 0.28, 0.34, 0.82 | peak 0.2-0.5 in B | 0.12, 0.15, 0.5 | 0.9 (0.95) | 0 | 0.47 | S5 |
| 77 | mushroom stem **FAR** | 0.8, 0.76, 0.66 | 0.50-0.70 | 0.55, 0.5, 0.4 | 0.9 (0.95) | 0 | 0.66 | S1,S5 |
| 78 | red cap **FAR** | 0.68, 0.08, 0.06 | peak 0.3-0.5 in R | 0.4, 0.03, 0.025 | 0.85 (0.95) | 0 | 0.53 | S5 |
| 79 | brown cap **FAR** | 0.4, 0.25, 0.13 | 0.10-0.25 | 0.16, 0.09, 0.05 | 0.9 (0.95) | 0 | 0.37 | S5 |

Source key: S1 physicallybased.info, S2 Lagarde 2011, S3 Lagarde/DONTNOD 2014, S4 Wikipedia Albedo table and its citations, S5 published spectral and albedo literature (not re-read), "-" stylised or fantasy (no real analogue).

## Notes by group

- **Soil.** Today's `soil` [0.3, 0.5, 0.2] and `grassy soil` are green; they are grass colours on a Material called soil. If the generator places `soil` as the ground (ADR 0003), then the Planet's dominant ground is grass-green and 2x too bright, and bare patches never look like earth. Proposed: `soil` is a mid brown loam, `grassy soil` carries the green (visible albedo about 0.14 luminance, not Lagarde's broadband 0.25).
- **Rock and stone.** Most rocks are 0.10 to 0.35; only fresh chalk, white marble and light limestone go above 0.5. Rock at 0.45 reads as concrete or snow-dusted limestone. Basalt 0.18 and shale 0.3 are also too bright; dark rocks are the cheapest way to give relief and contrast back to the scene.
- **Sand, red sand.** Sand is one of the few natural surfaces that is genuinely bright (0.35 to 0.5; S1 0.44, 0.386, 0.231 and S2 0.40). Today's 0.76, 0.65, 0.4 is nearly 2x, clipping after any exposure. Wet sand is 2 to 3x darker (S5), which a Weather or shoreline wetness term could use later.
- **Vegetation.** Leaves are green-dominant and dark: peak 0.10 to 0.20 in green, 0.03 to 0.06 in red and blue. Canopy-level visible albedo is 0.03 to 0.08. Today's leaves [0.16, 0.38, 0.1] are 2.5x too bright and too saturated for a single leaf. Foliage `transmission` of 0.26 to 0.30 is also high for visible light (green leaf transmittance is about 0.05 to 0.15 in visible bands, higher in NIR); consider 0.10 to 0.18 unless the look wants the glow-through of a shaderpack. The energy rule `max(colour)*(1+transmission)+transmission <= 1` holds with the proposed colours.
- **Wood and bark.** Fresh pine is 0.3 to 0.5, weathered or dark woods 0.05 to 0.2, bark 0.06 to 0.2. Planks at 0.62, 0.45, 0.26 behave like pale unfinished pine in direct light only; dark planks and bark are 2 to 3x too bright.
- **Lava and molten core.** Today's albedo [0.8, 0.2, 0.04] on top of an emission of 8 to 12x the sun's radiance double-counts: the visible colour should come from the emission (a blackbody at about 1100 C), and the cooling crust is almost black basalt (0.03 to 0.08). The proposal keeps emission untouched.
- **Metals.** Iron, copper are already at the measured F0 (S1, S2, S3); steel is bluish today and measures neutral to slightly warm. Roughness 0.25 to 0.45 is right for worn engineered metal; polished 0.05 to 0.15.
- **Water, glass, ice, obsidian.** Water's `colour` is the in-water reflectance and is within the measured range; its specular comes from ior 1.33 (F0 0.02). Glass specular comes from ior 1.5 (F0 0.04); the `colour` only tints transmission. Ice ior 1.31 is correct (S1). Obsidian is glassy: low albedo, roughness 0.05 to 0.2.
- **Crystals, glowing Materials, stained glass, lights.** Fantasy; no measurement applies. Gem body colours stay saturated and are kept. Glowing mushroom and moss are scaled with their natural analogues. Light housings keep hue, with the peak channel at 0.8 so the fixture is not brighter than a white wall in its own light.
- **Cloth, rope, thatch.** White cotton and paper are 0.6 to 0.8 (S1 office paper 0.79). Dyed cloth peaks at 0.3 to 0.5 in its band; today's red cloth 0.65 peak is saturated far beyond a dye.
- **Roughness.** Most today values are fine. Changes: leaves and needles 0.95 to 0.7 or 0.75 (waxy cuticle gives a visible specular lobe), grass tufts 0.8, snow 0.7 (S1 0.5, but fresh snow is not glossy), sand 0.9, wood 0.8, steel 0.3, concrete 0.85 (S1's 0.5 is a smoothed slab, not weathered).

## Where the shaderpack look keeps things brighter or more saturated than measured, and why

1. **Vegetation saturation and value.** Shaderpack frames (Eclipse, Complementary, Photon) show lush, luminous greens. Their textures keep Minecraft's grass colormap (about sRGB 121, 192, 90, linear about 0.19, 0.52, 0.10) which is 3x the visible albedo of real grass. The look they achieve is a grade (saturation, vibrance, a lifted green) on top of lighting, not albedo. Proposed handling: keep the physical albedos in the Material table and push saturation in the grade or, for vegetation only, accept a mild lift (for example 1.3x on the green channel) via a per-Material look factor. Do not raise leaf albedo above about 0.2 in green; it is what brings back the self-lit glow.
2. **Snow and white things.** Packs keep snow at 0.9+ and clip to white at noon because their exposure is set so snow reads as bright against a blue sky. Real fresh snow is already 0.8 to 0.9 (we are at 0.92, 0.94, 0.98); keep it at 0.82 to 0.88 and let exposure and bloom do the rest.
3. **Sand and warm stone.** Packs run sand and sandstone warm and bright because golden-hour grading pushes warm tones; measured values are lower, and sand at 0.42 already looks bright in noon sun. Saturation lives in the grade.
4. **Multi-bounce is missing in most packs.** Shaderpacks usually have 1 bounce or screen-space GI; indirect light is therefore weaker than real, and artists lift ambient and albedo to compensate. This engine has real multi-bounce GI, so it does not need that compensation, and keeping albedo high here makes the bounce too strong (the 1/(1-rho) effect above).
5. **Minecraft palette legibility.** Block faces must stay readable at 1 m cells and at distance. A slightly raised floor on the darkest Materials (nothing under about 0.03 luminance outside obsidian, coal, lava crust) keeps dark Materials from crushing to black in shade; real black materials exist (S1 charcoal 0.02) but are rare in nature.
6. **Cloud, haze and sun tuning.** Exposure is set from the mid-grey (0.18 reflectance), so real albedos only look right once the sun and sky are in physical units (a map goal). With today's light, the first test will look dark; do not raise albedos back to compensate, raise exposure.

## Suggested use

A first build ticket sets the table above (or a reviewed subset) behind the physical-light switch, re-records goldens in one pass (every golden changes with the light, as the map notes). Keep a `look_boost` per Material (default 1.0) for the few cases in note 1, rather than editing albedo. The S5-only rows need the USGS and ASTER verification pass before they are locked.
